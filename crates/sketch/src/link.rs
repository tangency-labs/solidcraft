//! Linked (associative) reference geometry: curves and points projected into a sketch from
//! model edges, faces, bodies, other sketches and the origin. The sketch only stores the link
//! (what it refers to) and the geometry it produced last time; resolving a link against the
//! model happens in the document crate, which hands the new geometry to [`Sketch::update_link`].
//!
//! Linked points are fixed and linked circles keep their radius, so the solver treats them as
//! constants; they still bound profiles and take constraints and dimensions like any curve.

use cad_geom::det::DetMath;
use cad_geom::edge_ends::same_place;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::f64::consts::TAU;

use cad_values::{Seg2, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use solidcraft_geom::Aabb2;
use solidcraft_geom::prelude::*;

use crate::model::{Curve, CurveKind, Result, Sketch, SketchBatch, SketchError, in_range, radius_in_range};

/// Points of one link closer than this are merged into one point.
const MERGE_TOL: f64 = 1e-7;

#[path = "link_earlier.rs"]
mod earlier;
#[path = "link_kept.rs"]
mod kept;
#[path = "link_loops.rs"]
mod loops;
#[path = "link_rebuild.rs"]
mod rebuild;

pub use kept::NameNow;

/// Most entities a single link may produce.
pub const MAX_LINK_ENTITIES: usize = 20_000;

/// Which normal a [`LinkSource::OnSurface`] curve is projected along onto its face.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SurfaceDirection {
    /// The normal of the sketch that holds the link (designs saved before #6994 mean this).
    #[default]
    Sketch,
    /// The normal of the sketch the projected curve is drawn in.
    Curve,
    /// The face's own normal: each point of the curve goes to its foot on the face's surface,
    /// its nearest point there.
    FaceNormal,
}

impl SurfaceDirection {
    /// The default, which a design does not save.
    pub fn is_sketch(&self) -> bool {
        *self == Self::Sketch
    }
}

/// The side of its source curve a [`LinkSource::FaceOffset`] goes to, seen along the curve's
/// direction with the normal of the face's surface pointing up.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FaceOffsetSide {
    Left,
    Right,
}

/// The side a [`LinkSource::FaceOffset`] keeps, with the face point it was picked by. An older
/// version that picks another point leaves this as it was, so it counts only while the link still
/// has that point.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PickedSide {
    pub side: FaceOffsetSide,
    pub at: Vec3,
}

/// Where a [`LinkSource::WrappedOnFace`] lays its flat sketch on the face. Only the command that
/// makes or edits the link writes it: a rebuild reads it, so the sketch does not wander as the face
/// changes and changes back.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WrapPlace {
    /// What the place on the face follows, a `Vertex`, an `Edge` or a `SketchPoint`. An edge that
    /// runs round the face gives how far along the face, one that runs along it how far round. What it
    /// does not give, and with none everything, comes from where the wrapped sketch stands: level
    /// with its origin, on the side `side` says. A vertex or an edge is found by the link's
    /// `vertex_name` or `edge_name`, never by the point in it, which is only where it was picked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<Box<LinkSource>>,
    /// The point of the flat sketch that lies there.
    pub from: Vec2,
    /// The turn of the sketch's x axis from the way round the face, in degrees, counter-clockwise as
    /// the sketch is read.
    #[serde(default)]
    pub angle: f64,
    /// Read from the face's other side: a mirror image from this one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip: bool,
    /// What was chosen of the way it is laid when the wrap was made.
    pub sense: WrapSense,
}

/// The choices a wrap makes when its picks are made, and keeps: worked out again on a rebuild, each
/// would jump to its other answer as the model turns past a limit (#43476).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WrapSense {
    /// The way up along the face: the sense of the face's axis that agrees with this. On a spline face, whose
    /// straight lines need not be parallel, the sense of their mean direction, and so of all of them.
    pub up: Vec3,
    /// What says which side of the face the sketch is on, where its place on the face does not.
    pub side: WrapSide,
    /// Whether the face looks toward its axis, as a hole's wall does. A pin and the hole it cut have sides
    /// of one name, each on its own body: only one that looks this way is the face picked.
    pub inward: bool,
}

/// The sketch curves one 3D curve of a wrap runs along, from its start to its end. A curve deleted or
/// drawn since can leave the chain to be found from another curve, which may run the other way: by
/// this the 3D curve still runs the way it did, so its start and its end stay where they were, and what is held to them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WrapRun {
    /// Their ids, in the order they come; none for an outline of a text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub along: Vec<String>,
    /// Those of them it runs along from their end to their start.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub back: Vec<String>,
    /// It ends where it starts.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub closed: bool,
}

impl WrapRun {
    fn runs_back(&self, curve: &str) -> bool {
        self.back.iter().any(|c| c == curve)
    }

    /// Where it starts and where it ends: a curve, and whether that is the curve's own end.
    fn ends(&self) -> Option<[(&str, bool); 2]> {
        let (first, last) = (self.along.first()?, self.along.last()?);
        Some([(first.as_str(), self.runs_back(first)), (last.as_str(), !self.runs_back(last))])
    }

    /// Whether `now`, the same 3D curve found again, runs the other way: its start is where this one
    /// ended, or its end where this one started. Where neither end of this one is an end any more, the
    /// first curve they share says it. The one point where a closed one starts and ends counts as its
    /// start.
    #[must_use]
    pub fn runs_against(&self, now: &WrapRun) -> bool {
        let (Some([start, end]), Some([new_start, new_end])) = (self.ends(), now.ends()) else { return false };
        if !now.closed {
            let was_start = |at: (&str, bool)| at == start || self.closed && at == end;
            if was_start(new_start) || !self.closed && new_end == end {
                return false;
            }
            if was_start(new_end) || !self.closed && new_start == end {
                return true;
            }
        }
        let shared = self.along.iter().find(|curve| now.along.contains(curve));
        shared.is_some_and(|curve| self.runs_back(curve) != now.runs_back(curve))
    }

    /// Which of the curves of `now` it starts with to start where this one did, both the way this one runs
    /// ([`Self::runs_against`]). Only a closed one can start with another than it does. It starts with
    /// this one's first curve; where that is gone, where this one's last curve ends, which for a closed
    /// one is the same point; without that, with the first curve left.
    #[must_use]
    pub fn starts_in(&self, now: &WrapRun) -> usize {
        if !now.closed {
            return 0;
        }
        let at = |curve: &String| now.along.iter().position(|c| c == curve);
        let after_last = || {
            let last = self.along.last()?;
            let i = at(last)? + usize::from(self.runs_back(last) == now.runs_back(last));
            Some(if i < now.along.len() { i } else { 0 })
        };
        self.along.first().and_then(at).or_else(after_last).or_else(|| self.along.iter().find_map(at)).unwrap_or(0)
    }

    /// The same curves the other way.
    #[must_use]
    pub fn reversed(&self) -> WrapRun {
        let along: Vec<String> = self.along.iter().rev().cloned().collect();
        let back = along.iter().filter(|curve| !self.runs_back(curve)).cloned().collect();
        WrapRun { along, back, closed: self.closed }
    }

    /// The sketch curve `curve` now runs the other way along the same path, and this 3D curve does not.
    /// False where it is not one of these.
    pub fn turn_curve(&mut self, curve: &str) -> bool {
        if !self.along.iter().any(|c| c == curve) {
            return false;
        }
        if self.runs_back(curve) {
            self.back.retain(|c| c != curve);
        } else {
            self.back.push(curve.to_string());
        }
        true
    }
}

/// Which of a wrapped sketch's directions says the side of the face it is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WrapSide {
    /// The way it faces: the side where the face looks that way too.
    Front,
    /// Its x axis: the side where that runs to the right as the face is read.
    Right,
}

/// What a [`LinkSource::Helix`] is given besides where it starts and ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HelixInput {
    /// The turns: the helix runs the face's height (or to its end point), the pitch follows.
    #[default]
    Turns,
    /// The pitch: the helix runs the face's height (or to its end point), the turns follow.
    Pitch,
    /// Both: the height is the turns times the pitch; the helix ends at an angle.
    TurnsAndPitch,
}

/// Where a [`LinkSource::Helix`] starts or ends: at an angle about the face's axis (degrees), or
/// at a point (in the frame of the link's `at`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HelixEnd {
    Angle(f64),
    Point(Vec3),
}

impl Default for HelixEnd {
    fn default() -> Self {
        HelixEnd::Angle(0.0)
    }
}

/// Which way a [`LinkSource::Helix`] winds, seen from its start looking along the face's axis
/// toward its end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HelixDirection {
    /// Clockwise: a right-hand helix.
    #[default]
    Clockwise,
    /// Counter-clockwise: a left-hand helix.
    Counterclockwise,
}

/// What a [`LinkSource::Helix`] asks of its helix. `turns` is read with [`HelixInput::Turns`]
/// and [`HelixInput::TurnsAndPitch`], `pitch` (mm per turn) with [`HelixInput::Pitch`] and
/// [`HelixInput::TurnsAndPitch`]. The turns are a target: the helix makes the nearest number of
/// turns that ends at its end angle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HelixSpec {
    #[serde(default)]
    pub input: HelixInput,
    #[serde(default)]
    pub turns: f64,
    #[serde(default)]
    pub pitch: f64,
    #[serde(default)]
    pub start: HelixEnd,
    #[serde(default)]
    pub end: HelixEnd,
    #[serde(default)]
    pub direction: HelixDirection,
}

/// How the geometry was brought in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    /// Projected onto the sketch plane along its normal.
    #[default]
    Project,
    /// Included as is (curves in the sketch plane; others are flattened onto it).
    Include,
    /// Section curves of a body or face with the sketch plane.
    Intersect,
    /// Text outlines (drawn like normal geometry; edit the text to change them).
    Text,
}

/// What a link refers to. Model geometry is referenced by a point on it plus the body name and
/// re-found on every recompute (like fillet edges), so it follows upstream edits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LinkSource {
    /// A body edge through `at`.
    Edge { body: String, at: Vec3 },
    /// The boundary loops of the body face through `at` (Intersect: the face's section).
    Face { body: String, at: Vec3 },
    /// A whole body: its silhouette (Project) or its section (Intersect).
    Body { body: String },
    /// Every live body of an upstream feature, tracked across rebuilds as its body count changes:
    /// their silhouettes (Project) or sections (Intersect).
    FeatureBodies { feature: u64 },
    /// A body vertex at `at`.
    Vertex { body: String, at: Vec3 },
    /// A model edge as a drawing view draws it, named as the drawing names edges (its fields are
    /// the drawing's edge reference): only in that view's sketch.
    ViewEdge {
        body: String,
        origin_feature: u64,
        name: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        path: Vec<u64>,
    },
    /// A curve of another sketch.
    SketchCurve { sketch: u64, curve: String },
    /// A point of another sketch.
    SketchPoint { sketch: u64, point: String },
    /// The model origin.
    Origin,
    /// A construction point, by feature id (#12075, #28953).
    ConstructionPoint { feature: u64 },
    /// A construction axis, by feature id (#28953).
    ConstructionAxis { feature: u64 },
    /// An origin axis (`X`, `Y`, `Z`) or a component origin's axis, by its datum key.
    Axis { name: String },
    /// One of the sketch's own axes (`x` or `y`): the line through the sketch origin along it,
    /// whatever plane the sketch is on (see [`sketch_axis_geom`]).
    SketchAxis { name: String },
    /// An origin plane (`XY`, `XZ`, `YZ`) or a component origin's plane, by its datum key: its
    /// trace on the sketch plane.
    Plane { name: String },
    /// A construction plane, by feature id (#28953): its trace on the sketch plane.
    ConstructionPlane { feature: u64 },
    /// A curve of a sketch projected onto a body face (through `at`): a 3D curve. It is projected
    /// along the normal of the sketch that holds the link, or along the normal of the curve's
    /// own sketch (`direction`, #6994). With `past_edge`, a curve that runs past the face's edge
    /// goes on along the face's surface continued until the curve ends (#34823); without, it
    /// stops at the edge. `whole`: a curve that runs on round the face is kept or left out whole,
    /// not cut to the side the projection meets first (a design saved by 0.69.0 or before, whose
    /// line across a whole cylinder is a closed ring and stays one); `past_edge` goes before it. `fitted_turns`: where the curve
    /// turns behind the face is told on the fitted projection alone, which can lose a part of it
    /// (a design saved by 0.70.0, whose curves stay as they were made).
    OnSurface {
        sketch: u64,
        curve: String,
        body: String,
        at: Vec3,
        #[serde(default, skip_serializing_if = "SurfaceDirection::is_sketch")]
        direction: SurfaceDirection,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        past_edge: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        whole: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        fitted_turns: bool,
    },
    /// Where two bodies or faces (`Body` / `Face` sources) meet: 3D curves.
    Intersection { a: Box<LinkSource>, b: Box<LinkSource> },
    /// An isoparametric curve of the face through `at`: `dir` is `u` (around a curved face),
    /// `v` (along it) or an explicit direction `[x, y, z]` (as text).
    Iso { body: String, at: Vec3, dir: String },
    /// A helix wound on the cylinder or cone face through `at`, about its axis: where it starts
    /// and ends, its turns or pitch and which way it winds are `helix`'s. A 3D curve.
    Helix { body: String, at: Vec3, helix: Box<HelixSpec> },
    /// The flat curves of a sketch wrapped at their true size round a cylinder or cone face, or
    /// a spline face that unrolls, as
    /// `place` lays them: 3D curves, one for each chain of curves that meet end to end. `curves`
    /// lists them; none listed: every curve that is not construction, those drawn later too. The
    /// face is the one the link's `face_name` names; `at` is where it was picked, and finds
    /// nothing. `made` is the sketch curves each 3D curve came from when it was last made, by which
    /// it keeps its id; a text's outline is named by the text and its place in it (`k3_2`: new
    /// words are drawn with new curves). `runs` is the way each of them ran along those curves, which it
    /// keeps.
    WrappedOnFace {
        sketch: u64,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        curves: Vec<String>,
        body: String,
        at: Vec3,
        place: Box<WrapPlace>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        made: Vec<Vec<String>>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        runs: Vec<WrapRun>,
    },
    /// The curve on the face through `at` lying `distance` mm from `from` measured along the face,
    /// on the side of `from` that `at` is on: `from` is an `Edge` of that face or a `SketchCurve`
    /// lying on it. Fitted within `tolerance` mm (none: [`FACE_OFFSET_TOLERANCE`]). 3D curves.
    /// `flip`: from a `SketchCurve`, to the other side of it than `at` (an edge's offset always
    /// goes into the face).
    /// `side`: from a `SketchCurve`, the side of it that `at` was on when it was picked. The
    /// offset stays on that side when the curve moves past `at` (#37146). None, or kept for
    /// another point than `at`: the side `at` is on now, as in a design saved before `side` was.
    FaceOffset {
        body: String,
        at: Vec3,
        from: Box<LinkSource>,
        distance: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tolerance: Option<f64>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        flip: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        side: Option<PickedSide>,
    },
    /// The outline of a body spun about an axis (world line), laid into the sketch plane.
    Spun { body: String, origin: Vec3, dir: Vec3 },
    /// Text: baseline start `at` (sketch coordinates), capital height and angle (radians), in
    /// `font` (a font file path or an installed family name; none: the built-in font).
    Text {
        text: String,
        at: Vec2,
        height: f64,
        #[serde(default)]
        angle: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        font: Option<String>,
        /// Custom text colour in RGB (none: use the current theme colour).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<[u8; 3]>,
        /// Bold or italic, alignment, spacing and the curve the text follows.
        #[serde(default, skip_serializing_if = "crate::text::TextStyle::is_plain")]
        style: crate::text::TextStyle,
        /// The expressions behind the values above (boxed so other links stay small).
        #[serde(default, skip_serializing_if = "TextExprs::is_empty")]
        exprs: Box<TextExprs>,
    },
}

/// Expressions behind a text's position, height, angle, spacing, words and font family.
/// `LinkSource::Text` keeps the last values. The document evaluates the expressions against
/// its parameters before rebuilding the outlines (`Document::apply_text_values`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TextExprs {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub letter_spacing: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_spacing: Option<String>,
    /// The width of the box the text is laid out in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<String>,
    /// The words: text parameters and quoted texts joined by `+` (`Label + '-L'`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Name of the text parameter that supplies the font family.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
}

impl TextExprs {
    pub fn is_empty(&self) -> bool {
        *self == TextExprs::default()
    }

    /// Whether only the font family follows a parameter (position, size, angle, spacing and words
    /// are all stored literally).
    pub fn has_only_font(&self) -> bool {
        matches!(
            self,
            Self { x: None, y: None, height: None, angle: None, letter_spacing: None, line_spacing: None, width: None, text: None, font: Some(_) }
        )
    }

    /// The numeric expressions and the values they control.
    pub fn list(&self) -> Vec<(&'static str, &String)> {
        [
            ("Text X", &self.x),
            ("Text Y", &self.y),
            ("Text height", &self.height),
            ("Text angle", &self.angle),
            ("Text letter spacing", &self.letter_spacing),
            ("Text line spacing", &self.line_spacing),
            ("Text width", &self.width),
        ]
        .into_iter()
        .filter_map(|(what, e)| e.as_ref().map(|e| (what, e)))
        .collect()
    }

    pub fn list_mut(&mut self) -> Vec<&mut String> {
        [&mut self.x, &mut self.y, &mut self.height, &mut self.angle, &mut self.letter_spacing, &mut self.line_spacing, &mut self.width]
            .into_iter()
            .filter_map(Option::as_mut)
            .collect()
    }
}

impl LinkSource {
    /// Short description for messages and the browser. A construction feature is named by its
    /// id; [`Self::describe_with`] names it as the design does.
    pub fn describe(&self) -> String {
        self.describe_with(&|id| format!("#{id}"))
    }

    /// [`Self::describe`], with `feature` naming a construction feature from its id.
    pub fn describe_with(&self, feature: &dyn Fn(u64) -> String) -> String {
        match self {
            LinkSource::Edge { body, .. } => of_body("edge", body),
            LinkSource::Face { body, .. } => of_body("face", body),
            LinkSource::Body { body } => body.clone(),
            LinkSource::FeatureBodies { feature: id } => format!("bodies of {}", feature(*id)),
            LinkSource::Vertex { body, .. } => of_body("vertex", body),
            LinkSource::ViewEdge { body, .. } => of_body("edge", body),
            LinkSource::SketchCurve { curve, .. } => format!("sketch curve {curve}"),
            LinkSource::SketchPoint { point, .. } => format!("sketch point {point}"),
            LinkSource::Origin => "origin".into(),
            LinkSource::ConstructionPoint { feature: id } => format!("point {}", feature(*id)),
            LinkSource::ConstructionAxis { feature: id } => format!("{} axis", feature(*id)),
            LinkSource::Axis { name } => format!("{name} axis"),
            LinkSource::SketchAxis { name } => format!("sketch {name} axis"),
            LinkSource::Plane { name } => format!("{name} plane"),
            LinkSource::ConstructionPlane { feature: id } => format!("{} plane", feature(*id)),
            LinkSource::OnSurface { curve, .. } => format!("{curve} on a face"),
            LinkSource::Intersection { a, b } => format!("intersection of {} and {}", a.describe_with(feature), b.describe_with(feature)),
            LinkSource::Spun { body, .. } => of_body("spun profile", body),
            LinkSource::Iso { body, .. } => of_body("isoparametric curve", body),
            LinkSource::Helix { body, .. } => of_body("helix", body),
            LinkSource::WrappedOnFace { body, .. } => of_body("wrapped sketch", body),
            LinkSource::FaceOffset { body, distance, .. } => of_body(&format!("offset curve {distance} mm along a face"), body),
            LinkSource::Text { text, .. } => format!("text \"{}\"", text.chars().take(20).collect::<String>()),
        }
    }

    /// The bodies this source reads geometry from (an intersection reads two).
    pub fn bodies(&self) -> Vec<&str> {
        match self {
            LinkSource::Edge { body, .. }
            | LinkSource::Face { body, .. }
            | LinkSource::Body { body }
            | LinkSource::Vertex { body, .. }
            | LinkSource::OnSurface { body, .. }
            | LinkSource::Iso { body, .. }
            | LinkSource::Helix { body, .. }
            | LinkSource::Spun { body, .. }
            | LinkSource::ViewEdge { body, .. } => vec![body.as_str()],
            LinkSource::Intersection { a, b } => {
                let mut bodies = a.bodies();
                bodies.extend(b.bodies());
                bodies
            }
            LinkSource::FaceOffset { body, from, .. } => {
                let mut bodies = vec![body.as_str()];
                bodies.extend(from.bodies().into_iter().filter(|b| *b != body.as_str()));
                bodies
            }
            LinkSource::WrappedOnFace { body, place, .. } => {
                let mut bodies = vec![body.as_str()];
                bodies.extend(place.anchor.iter().flat_map(|anchor| anchor.bodies()).filter(|b| *b != body.as_str()));
                bodies
            }
            LinkSource::SketchCurve { .. }
            | LinkSource::SketchPoint { .. }
            | LinkSource::FeatureBodies { .. }
            | LinkSource::Origin
            | LinkSource::ConstructionPoint { .. }
            | LinkSource::ConstructionAxis { .. }
            | LinkSource::Axis { .. }
            | LinkSource::SketchAxis { .. }
            | LinkSource::Plane { .. }
            | LinkSource::ConstructionPlane { .. }
            | LinkSource::Text { .. } => Vec::new(),
        }
    }
}

/// Does `link` read the same reference as `source` read at the occurrence path `placement`, for
/// Intersect's check of the points a sketch already holds. For a pick through a placement, only a
/// link through the same placement with the same source: two placements of one part share their
/// bodies' and sketches' names, a link with no placement (one made while the part was placed
/// once, or of a root body) is another reference, and two edges of one body are two references.
/// For a pick with no placement, a source with no body (a plane, an axis, a sketch curve, a
/// construction feature) matches any link at that spot, and a source on bodies matches links on
/// the same bodies (another pick of the same edge has another `at`), whatever their placement.
fn same_reference(link: &Link, source: &LinkSource, placement: Option<&[u64]>) -> bool {
    match placement {
        Some(placement) => link.placement.as_ref().map(|p| p.source.as_slice()) == Some(placement) && link.source == *source,
        None => {
            let bodies = source.bodies();
            bodies.is_empty() || link.source.bodies() == bodies
        }
    }
}

/// The description of a source that names a body: "face of Body1", or the kind alone when the
/// reference names no body (a picked face is found by its geometry, and the body it belongs
/// to is not named in the reference).
fn of_body(kind: &str, body: &str) -> String {
    if body.is_empty() { kind.to_string() } else { format!("{kind} of {body}") }
}

/// How far (mm) a [`LinkSource::FaceOffset`]'s fitted curve may stray from the true offset when
/// the link names no tolerance.
pub const FACE_OFFSET_TOLERANCE: f64 = 0.01;

/// Half length of the line a sketch axis link produces.
pub const SKETCH_AXIS_HALF: f64 = 100.0;

/// The geometry of sketch axis `name` (`x` or `y`, sketch coordinates); `None` for any other name.
pub fn sketch_axis_geom(name: &str) -> Option<LinkGeom> {
    let u = match name {
        "x" => Vec2::X,
        "y" => Vec2::Y,
        _ => return None,
    };
    Some(LinkGeom::Line(Vec2::ZERO - u * SKETCH_AXIS_HALF, u * SKETCH_AXIS_HALF))
}

/// A source sketch's component frame relative to the author when a link was made.
/// The document keeps source geometry live while assembly motion leaves this relationship fixed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SketchPlacement {
    pub sketch: u64,
    pub placement: [[f64; 4]; 4],
}

/// How the curves of a section link (an `Intersect` of a body or a face) are read from the model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SectionReading {
    /// From the exact faces, as every link made since 0.69.0.
    #[default]
    Exact,
    /// As up to 0.68.0: lines, arcs and circles fitted to the cut display mesh, where a face has no
    /// section by its axis. The link keeps the curves later features name (#40999).
    Sampled,
    /// Saved by a release that did not say which: its next reading tells, and the session stores the
    /// answer before the design's first edit.
    Unsettled,
}

impl SectionReading {
    fn is_exact(&self) -> bool {
        *self == Self::Exact
    }
}

/// One link and its state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub id: String,
    #[serde(default)]
    pub kind: LinkKind,
    pub source: LinkSource,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sketch_placements: Vec<SketchPlacement>,
    /// Persistent model face identity, resolved by the document before geometry refresh.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face_name: Option<String>,
    /// Persistent model edge identity of an `Edge` source, resolved by the document before
    /// geometry refresh. None: the edge is the one nearest the source's point.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge_name: Option<String>,
    /// Persistent model vertex identity of a `Vertex` source, resolved by the document before
    /// geometry refresh. None: the vertex is the one nearest the source's point.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertex_name: Option<String>,
    /// The persistent name of the model edge each of the link's curves was projected from, in
    /// the order of its curves ([`Sketch::link_curves`]), empty for a curve no edge names
    /// exactly. A face read again after a parameter moved it is matched to its curves by these
    /// names, whatever order the face's edges come back in (#18711). Empty for a link saved
    /// before, or one whose curves do not stand one for one for named edges: such a link is
    /// matched by its geometry, as before.
    ///
    /// For an `Intersect` link the names are those of the model faces its section curves lie on
    /// (empty where no one face holds a curve exactly): a curve keeps its id with its face when
    /// the section comes back in another order. The pieces of one face share its name and keep
    /// the order they had among themselves.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub curve_edges: Vec<String>,
    /// Complete single-loop boundary saved before exact whole-body projection. Only the
    /// design-format migration sets this: downstream curve picks keep naming this source's
    /// entire region when rebuilding the projection changes its curves and identifiers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profile_boundary: Vec<String>,
    /// Automatically projected borders owned by a durable sketch face attachment.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_face: bool,
    /// The reference could not be found on the last recompute; the geometry is the last good one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lost: bool,
    /// The design dropped the vertex or edge name this link saved as it opened, a name an older
    /// build guessed (#17229): the link is found by its point, and the session stores the name
    /// of what it was found on, as an edit of its sketch would, then clears this.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub name_dropped: bool,
    /// For geometry of another component: the exact placement it is read from and the placement
    /// of the sketch's own component it was made in (see [`LinkPlacement`]). None: the source is
    /// read where the sketch's component sees it (its own component, or a design without a
    /// recorded placement).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<LinkPlacement>,
    /// Frozen: the geometry stays as it is and the source is not read until the link is resumed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub frozen: bool,
    /// Hidden: its curves and points are not drawn or picked. Nothing else changes: they still
    /// bound profiles, keep their constraints and follow their source.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// Members of a face link that were deleted, by the persistent names of the source edges
    /// they came from: the next update leaves those edges out (and nothing else) instead of
    /// bringing them back, wherever the edges went and however their faces were resized. A
    /// name no edge has any more makes the link lost.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub omit_edges: Vec<String>,
    /// A section linked to a flat-shaded mesh after scan-aware arc fitting was introduced
    /// (#34018): its loose fit keeps rounded corners as arcs. Absent (`false`) on sections linked
    /// before this change, which keep the older fit so saved curves and downstream features still
    /// follow edits.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub scan_fit: bool,
    /// How the link's section is read.
    #[serde(default, skip_serializing_if = "SectionReading::is_exact")]
    pub section: SectionReading,
    /// A projection of a closed control-point spline made after closed control-point projections
    /// kept their closed mode (#41738). Absent (`false`) on links saved before this change, which
    /// keep the older open reading (including edge-on) so saved curves and downstream features
    /// built from them continue to follow edits.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub closed_control_spline: bool,
    /// For a numbered edge link: a digest of the sketch planes that placed its source when the
    /// link was last read, set only when nothing in the history turns a body. While the design
    /// still gives the same digest, the direction the link holds tells which edge its number
    /// meant (#37144). None: the edge is taken by its number alone, as in an older design.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_planes: Option<String>,
    /// For an edge link whose name holds a numbered face (`F2:top#2`): the body had that very piece
    /// when the link was read, so an arc the link holds was all of its edge (#41339). Absent
    /// (`false`) on a link an older build saved, whose number can be one it gave the halves of a
    /// whole circle: such a link keeps its arc on the whole circle.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub numbered_piece: bool,
}

/// Most members one link may leave out.
pub const MAX_LINK_OMIT: usize = 4096;

/// Most occurrences one placement path may pass through.
pub const MAX_PLACEMENT_PATH: usize = 64;

/// The two placements a link to another component's geometry is resolved between: `source`,
/// the occurrence path (from the root; empty for the root) of the placement the geometry is
/// read from, and `author`, the occurrence path of the placement of the sketch's component it
/// was made in (empty for the root). The geometry is the source moved by
/// `inverse(author) · source`, so moving the source placement moves it, moving another
/// placement of the same part does not, and moving both together leaves it where it is. A
/// source point the link keeps is in the source body's own frame, so it stays on the body
/// wherever that placement goes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkPlacement {
    pub source: Vec<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub author: Vec<u64>,
    /// The transform from the source's frame into the sketch's (column-major 4×4) that the
    /// link's geometry was read with. When the source has since turned or moved within the
    /// sketch plane, the new geometry is matched to the old one there, so the link keeps its
    /// curve ids (and the constraints on them) however far it turned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<[[f64; 4]; 4]>,
}

impl LinkPlacement {
    /// Paths a design file or a command may give: at most [`MAX_PLACEMENT_PATH`] ids each, no
    /// zero and no id twice.
    pub fn validate(&self) -> Result<()> {
        let ok = |path: &[u64]| {
            path.len() <= MAX_PLACEMENT_PATH
                && path.iter().all(|id| *id != 0)
                && path.iter().enumerate().all(|(i, id)| !path.get(..i).unwrap_or_default().contains(id))
        };
        if !ok(&self.source) || !ok(&self.author) {
            return Err(SketchError::Invalid("invalid link placement path".into()));
        }
        Ok(())
    }
}

impl Link {
    /// A live link with no stored identity yet.
    pub fn new(id: String, kind: LinkKind, source: LinkSource) -> Self {
        Link {
            id,
            kind,
            source,
            sketch_placements: Vec::new(),
            face_name: None,
            edge_name: None,
            vertex_name: None,
            curve_edges: Vec::new(),
            profile_boundary: Vec::new(),
            auto_face: false,
            lost: false,
            name_dropped: false,
            placement: None,
            frozen: false,
            hidden: false,
            omit_edges: Vec::new(),
            scan_fit: false,
            section: SectionReading::Exact,
            closed_control_spline: false,
            read_planes: None,
            numbered_piece: false,
        }
    }
}

/// For the pieces of one face read twice, the fresh piece each held one is (as indices into
/// `fresh`): the pairing whose spots lie closest once each reading is taken about its own middle,
/// so a face that moved keeps its pieces' places on it. The order read wins a tie, and stands
/// for more pieces than are worth trying every way.
fn pair_by_place(held: &[Vec2], fresh: &[Vec2]) -> Vec<usize> {
    let given: Vec<usize> = (0..fresh.len()).collect();
    if held.len() != fresh.len() || held.len() < 2 || held.len() > 6 {
        return given;
    }
    let middle = |v: &[Vec2]| v.iter().fold(Vec2::default(), |m, p| m + *p) * (1.0 / v.len() as f64);
    let (hm, fm) = (middle(held), middle(fresh));
    let cost =
        |order: &[usize]| -> f64 { held.iter().zip(order).map(|(h, k)| fresh.get(*k).map_or(f64::INFINITY, |f| (*h - hm).dist(*f - fm))).sum() };
    let mut best = (cost(&given), given.clone());
    let mut order = given;
    // Heap's algorithm: every other order, one swap at a time.
    let mut c = vec![0usize; order.len()];
    let mut i = 1;
    while i < order.len() {
        let ci = c.get(i).copied().unwrap_or(i);
        if ci < i {
            order.swap(if i % 2 == 0 { 0 } else { ci }, i);
            let here = cost(&order);
            if here < best.0 - 1e-9 {
                best = (here, order.clone());
            }
            if let Some(slot) = c.get_mut(i) {
                *slot += 1;
            }
            i = 1;
        } else {
            if let Some(slot) = c.get_mut(i) {
                *slot = 0;
            }
            i += 1;
        }
    }
    best.1
}

impl LinkGeom {
    /// A point that stands for the curve when it is matched by place: a line's midpoint, a
    /// circle's point at angle 0, an arc's middle, a conic's middle, an ellipse's major end, a
    /// spline's middle point.
    pub fn spot(&self) -> Vec2 {
        match self {
            LinkGeom::Point(p) => *p,
            LinkGeom::Line(a, b) => (*a + *b) * 0.5,
            LinkGeom::Circle(c, r) => *c + Vec2::X * *r,
            LinkGeom::Arc { c, a, b } => {
                let (a0, sweep) = ((*a - *c).angle(), ((*b - *c).angle() - (*a - *c).angle()).rem_euclid(std::f64::consts::TAU));
                let t = a0 + sweep * 0.5;
                *c + Vec2::new(t.det_cos(), t.det_sin()) * c.dist(*a)
            }
            LinkGeom::Conic { a, apex, b, .. } => (*a + *b) * 0.25 + *apex * 0.5,
            LinkGeom::Ellipse { major, .. } => *major,
            LinkGeom::Spline { pts, .. } => pts.get(pts.len() / 2).copied().unwrap_or_default(),
        }
    }

    /// A point lying on the curve near its middle, used to identify the exact model face an
    /// Intersect section piece lies on (for a control-point spline, evaluating the curve at
    /// `t = 0.5` rather than taking an off-curve control point). `None` for a lone point or a
    /// degenerate curve.
    pub fn curve_middle(&self) -> Option<Vec2> {
        match self {
            LinkGeom::Point(_) => None,
            LinkGeom::Line(a, b) => Some(a.lerp(*b, 0.5)),
            LinkGeom::Circle(c, r) => Some(*c + Vec2::new(*r, 0.0)),
            LinkGeom::Arc { c, a, b } => crate::arc_middle(*c, *a, *b),
            LinkGeom::Ellipse { major, .. } => Some(*major),
            LinkGeom::Conic { a, apex, b, rho } => {
                (*rho > 0.0 && *rho < 1.0).then(|| Seg2::Conic { a: *a, apex: *apex, b: *b, w: *rho / (1.0 - *rho) }.point_at(0.5))
            }
            LinkGeom::Spline { pts, control, degree, periodic, nurbs } => {
                if *control && let Some(n) = nurbs {
                    return n.point(pts, *degree, 0.5);
                }
                let poly = crate::curves::spline_polyline_mode(pts, *control, *degree, *periodic, nurbs.as_ref());
                poly.get(poly.len() / 2).copied()
            }
        }
    }
}

/// Geometry a link produces, in sketch coordinates.
#[derive(Clone, Debug, PartialEq)]
pub enum LinkGeom {
    Point(Vec2),
    Line(Vec2, Vec2),
    Circle(Vec2, f64),
    /// Counter-clockwise arc around `c` from `a` to `b`.
    Arc {
        c: Vec2,
        a: Vec2,
        b: Vec2,
    },
    /// Conic from `a` to `b` with control `apex` (rho 0.5: a quadratic Bézier).
    Conic {
        a: Vec2,
        apex: Vec2,
        b: Vec2,
        rho: f64,
    },
    /// Full ellipse: centre, end of the major axis, minor radius.
    Ellipse {
        c: Vec2,
        major: Vec2,
        minor: f64,
    },
    /// Spline through (`control == false`) or over (`control`) the points; a control spline
    /// with its own knots and weights where it has them ([`crate::Nurbs`]).
    Spline {
        pts: Vec<Vec2>,
        control: bool,
        degree: u8,
        periodic: bool,
        nurbs: Option<crate::Nurbs>,
    },
}

impl LinkGeom {
    /// A boundary segment as the link geometry of the same curve: an arc counter-clockwise
    /// whichever way it was swept, a conic of weight `w` as rho `w / (1 + w)`, a Bézier as its
    /// control spline. `None` for a Bézier whose degree is past its control points.
    pub fn from_seg(s: &Seg2) -> Option<LinkGeom> {
        Some(match *s {
            Seg2::Line { a, b } => LinkGeom::Line(a, b),
            Seg2::Arc { center, radius, sweep, .. } if sweep.abs() >= TAU - 1e-9 => LinkGeom::Circle(center, radius),
            Seg2::Arc { center, radius, start, sweep } => {
                let at = |t: f64| center + Vec2::new(t.det_cos(), t.det_sin()) * radius;
                let (a, b) = if sweep > 0. { (at(start), at(start + sweep)) } else { (at(start + sweep), at(start)) };
                LinkGeom::Arc { c: center, a, b }
            }
            Seg2::Conic { a, apex, b, w } => LinkGeom::Conic { a, apex, b, rho: w / (1. + w) },
            Seg2::Cubic { p0, p1, p2, p3 } => LinkGeom::Spline { pts: vec![p0, p1, p2, p3], control: true, degree: 3, periodic: false, nurbs: None },
            Seg2::Bezier { n, p } => {
                LinkGeom::Spline { pts: p.get(..=usize::from(n))?.to_vec(), control: true, degree: n, periodic: false, nurbs: None }
            }
        })
    }

    fn finite(&self) -> bool {
        let ok = |p: &Vec2| in_range(*p);
        match self {
            LinkGeom::Point(p) => ok(p),
            LinkGeom::Line(a, b) => ok(a) && ok(b) && a.dist(*b) > MERGE_TOL,
            LinkGeom::Circle(c, r) => ok(c) && radius_in_range(*r),
            LinkGeom::Arc { c, a, b } => ok(c) && ok(a) && ok(b) && c.dist(*a) > 1e-9 && a.dist(*b) > MERGE_TOL,
            LinkGeom::Conic { a, apex, b, rho } => ok(a) && ok(apex) && ok(b) && a.dist(*b) > MERGE_TOL && *rho > 1e-6 && *rho < 1.0 - 1e-6,
            LinkGeom::Ellipse { c, major, minor } => ok(c) && ok(major) && c.dist(*major) > 1e-9 && radius_in_range(*minor),
            LinkGeom::Spline { pts, control, degree, periodic, nurbs } => {
                (!*periodic
                    || if *control {
                        crate::validate_closed_control(pts.len(), *degree).is_ok()
                    } else {
                        *degree == 3 && crate::periodic_beziers(pts).is_ok()
                    })
                    && nurbs.as_ref().is_none_or(|k| *control && !*periodic && k.check(pts.len(), *degree).is_ok())
                    && (2..=crate::curves::MAX_SPLINE_POINTS).contains(&pts.len())
                    && pts.iter().all(ok)
                    && (1..=cad_values::MAX_BEZIER_DEGREE as u8).contains(degree)
            }
        }
    }
}

/// How exact face names paired an Intersect link's pieces with the held ones.
#[derive(Clone, Copy)]
enum FaceMatch<'a> {
    /// Not paired by face names.
    None,
    /// Paired by face names, each piece in its old place: the link is still updated in place where
    /// its shape is the same, and a rebuild (a spline with another number of points) keeps the pairs.
    Paired,
    /// Paired by face names, and some piece is out of its old place: the pairs stand over the match
    /// by place. The held pieces listed are paired by their order alone, not by a face.
    Moved(&'a std::collections::BTreeSet<usize>),
}

impl FaceMatch<'_> {
    fn moved(self) -> bool {
        matches!(self, FaceMatch::Moved(_))
    }
}

/// Link geometry as merged points plus curves over them (indices into the point list).
struct Layout {
    pts: Vec<Vec2>,
    /// Free-standing points (not owned by a curve).
    lone: Vec<usize>,
    curves: Vec<LCurve>,
}

#[derive(Clone, Debug, PartialEq)]
enum LCurve {
    Line(usize, usize),
    Circle(usize, f64),
    Arc(usize, usize, usize),
    Conic(usize, usize, usize, f64),
    Ellipse(usize, usize, f64),
    /// Start, end, first interior point and interior count (interior points are consecutive
    /// and never shared), control flag, degree, periodic, own knots and weights.
    Spline(usize, usize, usize, usize, bool, u8, bool, Option<crate::Nurbs>),
}

/// Coordinate bound beyond which [`PointIndex`] falls back to a linear scan so
/// `(coord * GRID_INV_CELL).floor() as i64` can never saturate. At `1e11`, adjacent `f64` values
/// are `> 7.6e-6` apart (`>> MERGE_TOL`), so grid points and fallback points can never merge.
const GRID_MAX_COORD: f64 = 1e11;

/// `2^23`: multiplying by a power of two is bit-exact in IEEE-754 `f64`, and the cell width
/// `2^-23 ≈ 1.192e-7` exceeds `MERGE_TOL` (`1e-7`), so any two points within `MERGE_TOL` with
/// `|x|, |y| < GRID_MAX_COORD` fall within a 3x3 cell neighbourhood with zero rounding drift.
const GRID_INV_CELL: f64 = 8_388_608.0;

fn grid_cell(p: Vec2) -> Option<(i64, i64)> {
    if !p.x.is_finite() || !p.y.is_finite() || p.x.abs() >= GRID_MAX_COORD || p.y.abs() >= GRID_MAX_COORD {
        return None;
    }
    Some(((p.x * GRID_INV_CELL).floor() as i64, (p.y * GRID_INV_CELL).floor() as i64))
}

fn exact_point_key(p: Vec2) -> Option<(u64, u64)> {
    if p.x.is_nan() || p.y.is_nan() {
        return None;
    }
    // Canonicalize `-0.0` to `+0.0` so hash lookup matches `Vec2 ==` (`-0.0 == +0.0`).
    Some(((p.x + 0.0).to_bits(), (p.y + 0.0).to_bits()))
}

/// Spatial hash grid + exact-point map for `O(1)` amortized point welding in [`layout`].
/// Preserves the exact minimum-index semantics of `pts.iter().position(...)`.
struct PointIndex {
    pts: Vec<Vec2>,
    /// Most recently inserted point index in each grid cell (head of intrusive list).
    grid_head: HashMap<(i64, i64), usize>,
    /// Previous point index in the same grid cell, or `usize::MAX` at end of chain.
    grid_next: Vec<usize>,
    /// Minimum point index per canonicalized `(x, y)` bit pattern, built lazily on first spline.
    exact: Option<HashMap<(u64, u64), usize>>,
}

impl PointIndex {
    fn with_capacity(cap: usize) -> Self {
        Self { pts: Vec::with_capacity(cap), grid_head: HashMap::with_capacity(cap), grid_next: Vec::with_capacity(cap), exact: None }
    }

    fn len(&self) -> usize {
        self.pts.len()
    }

    fn push(&mut self, p: Vec2) -> usize {
        let idx = self.pts.len();
        self.pts.push(p);
        let prev = grid_cell(p).and_then(|cell| self.grid_head.insert(cell, idx)).unwrap_or(usize::MAX);
        self.grid_next.push(prev);
        if let Some(exact) = &mut self.exact
            && let Some(key) = exact_point_key(p)
        {
            exact.entry(key).or_insert(idx);
        }
        idx
    }

    fn pt(&mut self, p: Vec2) -> usize {
        if let Some((cx, cy)) = grid_cell(p) {
            let mut best: Option<usize> = None;
            for dx in -1..=1 {
                for dy in -1..=1 {
                    let mut cur = self.grid_head.get(&(cx + dx, cy + dy)).copied().unwrap_or(usize::MAX);
                    while cur != usize::MAX {
                        if best.is_none_or(|b| cur < b) && self.pts.get(cur).is_some_and(|q| q.dist(p) <= MERGE_TOL) {
                            best = Some(cur);
                        }
                        cur = self.grid_next.get(cur).copied().unwrap_or(usize::MAX);
                    }
                }
            }
            if let Some(i) = best {
                return i;
            }
        } else if let Some(i) = self.pts.iter().position(|q| q.dist(p) <= MERGE_TOL) {
            return i;
        }
        self.push(p)
    }

    fn spline_point(&mut self, p: Vec2) -> usize {
        // A nearby endpoint is a different control and changes the curve. Native edge
        // topology has already supplied shared vertices before the geometry reaches us.
        if self.exact.is_none() {
            let mut map = HashMap::with_capacity(self.pts.len());
            for (i, q) in self.pts.iter().enumerate() {
                if let Some(key) = exact_point_key(*q) {
                    map.entry(key).or_insert(i);
                }
            }
            self.exact = Some(map);
        }
        if let Some(key) = exact_point_key(p)
            && let Some(&i) = self.exact.as_ref().and_then(|map| map.get(&key))
        {
            return i;
        }
        self.push(p)
    }
}

fn layout(geom: &[LinkGeom], kind: LinkKind) -> Result<Layout> {
    if geom.len() > MAX_LINK_ENTITIES {
        return Err(SketchError::TooLarge);
    }
    let mut points = PointIndex::with_capacity(geom.len());
    let mut lone: Vec<usize> = Vec::new();
    let mut seen_lone: HashSet<usize> = HashSet::new();
    let mut curves: Vec<LCurve> = Vec::with_capacity(geom.len());
    // A face seen edge-on projects its edges onto one another; one line stands for them.
    let mut seen_lines: HashSet<(usize, usize)> = HashSet::new();
    for g in geom.iter().filter(|g| g.finite()) {
        match g {
            LinkGeom::Point(p) => {
                let i = points.pt(*p);
                if seen_lone.insert(i) {
                    lone.push(i);
                }
            }
            LinkGeom::Line(a, b) => {
                let (a, b) = (points.pt(*a), points.pt(*b));
                if a != b && seen_lines.insert((a.min(b), a.max(b))) {
                    curves.push(LCurve::Line(a, b));
                }
            }
            LinkGeom::Circle(c, r) => {
                let c = points.pt(*c);
                curves.push(LCurve::Circle(c, *r));
            }
            LinkGeom::Arc { c, a, b } => {
                let r = c.dist(*a);
                let b = *c + (*b - *c).normalized().unwrap_or(Vec2::X) * r;
                let (c, a, b) = (points.pt(*c), points.pt(*a), points.pt(b));
                if a != b && c != a {
                    curves.push(LCurve::Arc(c, a, b));
                }
            }
            LinkGeom::Conic { a, apex, b, rho } => {
                let (a, b, x) = (points.pt(*a), points.pt(*b), points.pt(*apex));
                if a != b && x != a && x != b {
                    curves.push(LCurve::Conic(a, b, x, *rho));
                }
            }
            LinkGeom::Ellipse { c, major, minor } => {
                let (c, m) = (points.pt(*c), points.pt(*major));
                if c != m {
                    curves.push(LCurve::Ellipse(c, m, *minor));
                }
            }
            LinkGeom::Spline { pts, control, degree, periodic, nurbs } => {
                let (Some(first), Some(last)) = (pts.first(), pts.last()) else { continue };
                let s0 = points.spline_point(*first);
                let first_in = points.len();
                let inner = pts.get(1..pts.len() - 1).unwrap_or_default();
                for p in inner {
                    points.push(*p);
                }
                let s1 = points.spline_point(*last);
                curves.push(LCurve::Spline(s0, s1, first_in, inner.len(), *control, *degree, *periodic, nurbs.clone()));
            }
        }
    }
    // Lone points that a curve also uses are not lone.
    if !lone.is_empty() {
        let mut used = vec![false; points.pts.len()];
        let mut mark = |idx: usize| {
            if let Some(slot) = used.get_mut(idx) {
                *slot = true;
            }
        };
        for c in &curves {
            match *c {
                LCurve::Line(a, b) => {
                    mark(a);
                    mark(b);
                }
                LCurve::Circle(c, _) => mark(c),
                LCurve::Arc(c, a, b) => {
                    mark(c);
                    mark(a);
                    mark(b);
                }
                LCurve::Conic(a, b, x, _) => {
                    mark(a);
                    mark(b);
                    mark(x);
                }
                LCurve::Ellipse(c, m, _) => {
                    mark(c);
                    mark(m);
                }
                LCurve::Spline(a, b, f, n, ..) => {
                    mark(a);
                    mark(b);
                    for i in f..f + n {
                        mark(i);
                    }
                }
            }
        }
        lone.retain(|i| !used.get(*i).copied().unwrap_or(false));
    }
    let mut l = Layout { pts: points.pts, lone, curves };
    // A round wall that goes only part of the way round, seen along its axis: both its rims fall
    // on one arc, which stands for them.
    if kind != LinkKind::Intersect && l.lone.is_empty() && one_arc(&l.curves) {
        l.curves.truncate(1);
    }
    // A face seen edge-on: every edge falls on one line, and one line end to end stands for
    // them all (its vertices can be projected one by one). A section is not a projection: pieces
    // on one line with a gap between them (a ring cut through its hole) stay apart (#14282).
    if kind != LinkKind::Intersect && l.lone.is_empty() && l.curves.len() > 1 && flat(&l.curves, &l.pts) {
        let (a, b) = extent(&l.pts);
        l = Layout { pts: vec![a, b], lone: Vec::new(), curves: vec![LCurve::Line(0, 1)] };
    }
    Ok(l)
}

/// The two points farthest apart.
fn extent(pts: &[Vec2]) -> (Vec2, Vec2) {
    let farthest = |from: Vec2| pts.iter().copied().max_by(|p, q| p.dist(from).total_cmp(&q.dist(from))).unwrap_or(from);
    let a = farthest(pts.first().copied().unwrap_or(Vec2::ZERO));
    (a, farthest(a))
}

/// Whether the link's geometry is a closed boundary, whose identity the loop analysis reads.
/// A face taken with `Intersect` is the face's section with the sketch plane: an open chain of
/// segments, which no closed boundary describes (#13471).
fn closed_boundary(link: &Link) -> bool {
    matches!(link.source, LinkSource::Face { .. }) && link.kind != LinkKind::Intersect
}

/// Whether the curves are one arc, once or twice (the two rims of a wall).
fn one_arc(curves: &[LCurve]) -> bool {
    match curves {
        [LCurve::Arc(..)] => true,
        [first @ LCurve::Arc(..), second] => first == second,
        _ => false,
    }
}

/// Straight pieces along one line, or one arc: a face seen edge-on, whose silhouette encloses nothing.
fn flat(curves: &[LCurve], pts: &[Vec2]) -> bool {
    if one_arc(curves) {
        return true;
    }
    if !curves.iter().all(|c| matches!(c, LCurve::Line(..))) {
        return false;
    }
    let (a, b) = extent(pts);
    let Some(dir) = (b - a).normalized() else { return true };
    let tol = MERGE_TOL.max(1e-9 * a.dist(b));
    pts.iter().all(|p| (*p - a).cross(dir).abs() <= tol)
}

fn same_shape(a: &LCurve, b: &LCurve) -> bool {
    matches!(
        (a, b),
        (LCurve::Line(..), LCurve::Line(..))
            | (LCurve::Circle(..), LCurve::Circle(..))
            | (LCurve::Arc(..), LCurve::Arc(..))
            | (LCurve::Conic(..), LCurve::Conic(..))
            | (LCurve::Ellipse(..), LCurve::Ellipse(..))
            | (LCurve::Spline(..), LCurve::Spline(..))
    )
}

/// Whether two readings of a linked point are the same point: within [`same_geometry`]'s tolerance.
fn near_point(p: Vec2, q: Vec2) -> bool {
    same_place(p, q, SAME_TOL)
}

/// How far (relative) a re-read link may move and still be the same geometry.
const SAME_TOL: f64 = 1e-6;

/// Whether two radii are told apart: by more than [`MERGE_TOL`] times one plus the larger.
fn radii_apart(r: f64, s: f64) -> bool {
    (r - s).abs() > MERGE_TOL * (1.0 + r.abs().max(s.abs()))
}

/// Most concentric circles a side that [`pair_by_radius`] pairs other than by rank.
const MAX_FAMILY: usize = 512;

/// Concentric circles `old` (an index, a radius and whether the sketch holds it) and `new` (an
/// index and a radius) paired by radius so that their order by radius is kept, the inner one
/// stays the inner one: as many of each pair by rank; else by the pairings that leave the fewest
/// held old circles unpaired, then the fewest circles, then move the radii the least, an old
/// circle with the new one it has in each of them (none where they differ: a radius halfway
/// between two). A circle whose radius is not apart from a neighbour's on its side by more than
/// [`MERGE_TOL`] times one plus the larger radius, or is not a number, is paired with none. None
/// past [`MAX_FAMILY`] circles a side, unless as many of each pair by rank.
fn pair_by_radius(old: &[(usize, f64, bool)], new: &[(usize, f64)]) -> Option<Vec<(usize, usize)>> {
    let (mut a, mut b) = (old.to_vec(), new.to_vec());
    a.sort_by(|x, y| x.1.total_cmp(&y.1));
    b.sort_by(|x, y| x.1.total_cmp(&y.1));
    // A circle whose radius is not a number, or not apart by more than MERGE_TOL from a
    // neighbour's on its side, cannot be told apart: it is paired with none.
    let blurred = |rs: Vec<f64>| -> Vec<bool> {
        let close = |r: f64, s: f64| r.is_finite() && s.is_finite() && !radii_apart(r, s);
        (0..rs.len())
            .map(|i| {
                let at = |k: Option<usize>| k.and_then(|k| rs.get(k)).copied();
                let r = rs.get(i).copied().unwrap_or(f64::NAN);
                !r.is_finite() || at(i.checked_sub(1)).is_some_and(|q| close(q, r)) || at(Some(i + 1)).is_some_and(|q| close(r, q))
            })
            .collect()
    };
    let (blur_a, blur_b) = (blurred(a.iter().map(|x| x.1).collect()), blurred(b.iter().map(|x| x.1).collect()));
    let clear = !blur_a.contains(&true) && !blur_b.contains(&true);
    if a.len() == b.len() && clear {
        return Some(a.iter().zip(&b).map(|(x, y)| (x.0, y.0)).collect());
    }
    if a.len().max(b.len()) > MAX_FAMILY {
        return None;
    }
    // A pairing's cost: (held old circles unpaired, circles unpaired, radius moved). Two costs
    // are as good where the radius moved differs by no more than the radii are told apart by.
    type Cost = (usize, usize, f64);
    let largest = a.iter().map(|x| x.1.abs()).chain(b.iter().map(|x| x.1.abs())).fold(0.0, f64::max);
    let same = |x: Cost, y: Cost| x.0 == y.0 && x.1 == y.1 && (x.2 - y.2).abs() <= MERGE_TOL * (1.0 + largest);
    let add = |x: Cost, y: Cost| (x.0.saturating_add(y.0), x.1.saturating_add(y.1), x.2 + y.2);
    let least = |x: Cost, y: Cost| if (x.0, x.1).cmp(&(y.0, y.1)).then(x.2.total_cmp(&y.2)).is_le() { x } else { y };
    let unpaired = |i: usize| a.get(i).map_or((0, 0, 0.0), |x| (usize::from(x.2), 1, 0.0));
    // A pair of circles one of which cannot be told apart costs more than any pairing, so none has it.
    let paired = |i: usize, k: usize| {
        let told = !blur_a.get(i).copied().unwrap_or(true) && !blur_b.get(k).copied().unwrap_or(true);
        a.get(i).zip(b.get(k)).filter(|_| told).map_or((usize::MAX, usize::MAX, f64::INFINITY), |(x, y)| (0, 0, (x.1 - y.1).abs()))
    };
    // `before[i][k]`: the least cost of the first i old and k new circles; `after[i][k]`, that of
    // those from old circle i and new circle k on, is the same table over the circles in reverse.
    let (n, m, w) = (a.len(), b.len(), b.len() + 1);
    let none: Cost = (usize::MAX, usize::MAX, f64::INFINITY);
    let at = |v: &[Cost], i: usize, k: usize| v.get(i * w + k).copied().unwrap_or(none);
    let least_costs = |unpaired: &dyn Fn(usize) -> Cost, paired: &dyn Fn(usize, usize) -> Cost| {
        let mut table = vec![none; (n + 1) * w];
        for i in 0..=n {
            for k in 0..=m {
                let cost = match (i.checked_sub(1), k.checked_sub(1)) {
                    (None, _) => (0, 0, 0.0),
                    (Some(p), None) => add(at(&table, p, k), unpaired(p)),
                    (Some(p), Some(q)) => least(least(add(at(&table, p, k), unpaired(p)), at(&table, i, q)), add(at(&table, p, q), paired(p, q))),
                };
                if let Some(c) = table.get_mut(i * w + k) {
                    *c = cost;
                }
            }
        }
        table
    };
    let before = least_costs(&unpaired, &paired);
    let reversed = least_costs(&|i| unpaired(n.saturating_sub(i + 1)), &|i, k| paired(n.saturating_sub(i + 1), m.saturating_sub(k + 1)));
    let after = |i: usize, k: usize| at(&reversed, n.saturating_sub(i), m.saturating_sub(k));
    let best = at(&before, n, m);
    // Old circle i keeps the one new circle it has in every least pairing.
    let pairs = (0..n).filter_map(|i| {
        let mut with = (0..m).filter(|&k| same(add(add(at(&before, i, k), paired(i, k)), after(i + 1, k + 1)), best));
        let alone = (0..=m).any(|k| same(add(add(at(&before, i, k), unpaired(i)), after(i + 1, k)), best));
        match (with.next(), with.next(), alone) {
            (Some(k), None, false) => Some((a.get(i)?.0, b.get(k)?.0)),
            _ => None,
        }
    });
    Some(pairs.collect())
}

/// Do two curve sets describe the same geometry, regardless of the order the curves come in or
/// the direction a loop was walked? Lines match with either end first; circles by centre and
/// radius; arcs by centre and their (start, end) pair; conics by all their points and rho.
fn same_geometry(a: &[(LCurve, Vec<Vec2>)], b: &[(LCurve, Vec<Vec2>)]) -> bool {
    same_geometry_map(a, b).is_some()
}

/// How far, relative to their size, a spline's points, knots and weights read again may lie from
/// the ones a link holds and still be the same spline. A face's edge is fitted afresh on every
/// reading, so the numbers move by rounding (#22919: 5.5e-12 mm at 380 mm from the origin, knots
/// by 1e-11 over a 34 mm span) and by nothing more while the face is unchanged; a spline that
/// really changed moves by far more than this.
const SPLINE_SAME_TOL: f64 = 1e-9;

fn close_within(x: f64, y: f64, scale: f64) -> bool {
    (x - y).abs() <= SPLINE_SAME_TOL * (1.0 + scale)
}

/// The same knot vector and weights, up to rounding ([`SPLINE_SAME_TOL`]).
fn same_nurbs(a: Option<&crate::Nurbs>, b: Option<&crate::Nurbs>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            let span = a.knots.iter().chain(&b.knots).fold(0.0f64, |m, k| m.max(k.abs()));
            a.knots.len() == b.knots.len()
                && a.weights.len() == b.weights.len()
                && a.knots.iter().zip(&b.knots).all(|(x, y)| close_within(*x, *y, span))
                // A weight only means anything relative to the others: compare it to its own size.
                && a.weights.iter().zip(&b.weights).all(|(x, y)| (x - y).abs() <= SPLINE_SAME_TOL * x.abs().max(y.abs()))
        }
        _ => false,
    }
}

impl CurveKind {
    /// Whether two curves of one kind on the same points are the same curve: what the points do
    /// not say (a circle's or ellipse's radius, a conic's rho, a spline's knots and weights)
    /// agrees, as [`same_geometry`] reads it. Curves of two kinds are not.
    pub fn same_values(&self, other: &CurveKind) -> bool {
        let close = |x: f64, y: f64| (x - y).abs() <= SAME_TOL * (1.0 + x.abs().max(y.abs()));
        match (self, other) {
            (CurveKind::Line { .. }, CurveKind::Line { .. }) | (CurveKind::Arc { .. }, CurveKind::Arc { .. }) => true,
            (CurveKind::Circle { r: a, .. }, CurveKind::Circle { r: b, .. }) | (CurveKind::Ellipse { r: a, .. }, CurveKind::Ellipse { r: b, .. }) => {
                close(*a, *b)
            }
            (CurveKind::Conic { rho: a, .. }, CurveKind::Conic { rho: b, .. }) => close(*a, *b),
            (
                CurveKind::Spline { control: ca, degree: da, periodic: pa, nurbs: ka, .. },
                CurveKind::Spline { control: cb, degree: db, periodic: pb, nurbs: kb, .. },
            ) => ca == cb && da == db && pa == pb && same_nurbs(ka.as_ref(), kb.as_ref()),
            _ => false,
        }
    }
}

/// Whether two laid-out curves (with their point coordinates) describe the same curve.
fn same_curve((ca, pa): &(LCurve, Vec<Vec2>), (cb, pb): &(LCurve, Vec<Vec2>)) -> bool {
    let near = near_point;
    let close = |x: f64, y: f64| (x - y).abs() <= SAME_TOL * (1.0 + x.abs().max(y.abs()));
    if pa.len() != pb.len() {
        return false;
    }
    let all = || pa.iter().zip(pb).all(|(p, q)| near(*p, *q));
    match (ca, cb) {
        (LCurve::Line(..), LCurve::Line(..)) => {
            all() || matches!((pa.as_slice(), pb.as_slice()), ([a0, a1], [b0, b1]) if near(*a0, *b1) && near(*a1, *b0))
        }
        (LCurve::Circle(_, ra), LCurve::Circle(_, rb)) => all() && close(*ra, *rb),
        (LCurve::Arc(..), LCurve::Arc(..)) => all(),
        (LCurve::Conic(.., ra), LCurve::Conic(.., rb)) => all() && close(*ra, *rb),
        (LCurve::Ellipse(.., ra), LCurve::Ellipse(.., rb)) => all() && close(*ra, *rb),
        (LCurve::Spline(.., ca, da, periodic_a, ka), LCurve::Spline(.., cb, db, periodic_b, kb)) => {
            ca == cb
                && da == db
                && periodic_a == periodic_b
                && same_nurbs(ka.as_ref(), kb.as_ref())
                && pa.iter().zip(pb).all(|(p, q)| p.dist(*q) <= SPLINE_SAME_TOL * (1.0 + p.len().max(q.len())))
        }
        _ => false,
    }
}

/// Strict unscaled geometry match for Pass B of partial-name ordering: two curves are considered
/// stationary only when every coordinate and radius agrees within `EXACT_TOL` in absolute units,
/// regardless of distance from the origin (#29086).
fn exact_curve(a: &(LCurve, Vec<Vec2>), b: &(LCurve, Vec<Vec2>)) -> bool {
    const EXACT_TOL: f64 = 1e-9;
    let (ca, pa) = a;
    let (cb, pb) = b;
    if pa.len() != pb.len() {
        return false;
    }
    let near = |p: Vec2, q: Vec2| p.dist(q) <= EXACT_TOL;
    let close = |x: f64, y: f64| (x - y).abs() <= EXACT_TOL;
    let all = || pa.iter().zip(pb).all(|(p, q)| near(*p, *q));
    match (ca, cb) {
        (LCurve::Line(..), LCurve::Line(..)) => {
            all() || matches!((pa.as_slice(), pb.as_slice()), ([a0, a1], [b0, b1]) if near(*a0, *b1) && near(*a1, *b0))
        }
        (LCurve::Circle(_, ra), LCurve::Circle(_, rb)) => all() && close(*ra, *rb),
        (LCurve::Arc(..), LCurve::Arc(..)) => all(),
        (LCurve::Conic(.., ra), LCurve::Conic(.., rb)) => all() && close(*ra, *rb),
        (LCurve::Ellipse(.., ra), LCurve::Ellipse(.., rb)) => all() && close(*ra, *rb),
        (LCurve::Spline(.., ca, da, periodic_a, ka), LCurve::Spline(.., cb, db, periodic_b, kb)) => {
            ca == cb && da == db && periodic_a == periodic_b && same_nurbs(ka.as_ref(), kb.as_ref()) && all()
        }
        _ => false,
    }
}

/// [`same_geometry`], and for each curve of `a` the index of the curve of `b` it is.
fn same_geometry_map(a: &[(LCurve, Vec<Vec2>)], b: &[(LCurve, Vec<Vec2>)]) -> Option<Vec<usize>> {
    if a.len() != b.len() {
        return None;
    }
    // Unchanged ordered links are common; avoid a quadratic permutation scan.
    if a.iter().zip(b).all(|(x, y)| same_curve(x, y)) {
        return Some((0..a.len()).collect());
    }
    if a.len() > 512 {
        return None;
    }
    let mut used = vec![false; b.len()];
    a.iter()
        .map(|x| {
            let j = b.iter().enumerate().find(|(j, y)| !used.get(*j).copied().unwrap_or(true) && same_curve(x, y)).map(|(j, _)| j)?;
            *used.get_mut(j)? = true;
            Some(j)
        })
        .collect()
}

/// Boundary endpoints of an open layout curve (`None` for closed curves such as circles,
/// ellipses and periodic splines).
fn boundary_ends(c: &LCurve) -> Option<[usize; 2]> {
    match *c {
        LCurve::Line(a, b) | LCurve::Arc(_, a, b) | LCurve::Conic(a, b, ..) => Some([a, b]),
        LCurve::Spline(a, b, _, _, _, _, false, _) => Some([a, b]),
        _ => None,
    }
}

/// Short kind tag matching [`same_shape`], for indexing curves in buckets.
fn shape_tag(c: &LCurve) -> u8 {
    match c {
        LCurve::Line(..) => 0,
        LCurve::Circle(..) => 1,
        LCurve::Arc(..) => 2,
        LCurve::Conic(..) => 3,
        LCurve::Ellipse(..) => 4,
        LCurve::Spline(..) => 5,
    }
}

/// Given a one-to-one curve correspondence `cur[i] <-> fresh[i]` (where `cur` and `fresh` are in
/// the same order by persistent edge name), find the unique point bijection `old_point -> fresh_point`
/// that maps every curve's points onto its counterpart (allowing lines to reverse end-for-end).
/// Splines and conics require matching parameters and an explicit forward orientation witness from
/// endpoint adjacency or endpoint positions; otherwise returns `None` so the caller rebuilds.
fn named_point_map(cur: &[LCurve], old_pos: &[Vec2], fresh: &[LCurve], fresh_pos: &[Vec2]) -> Option<Vec<usize>> {
    const TOL: f64 = 1e-6;
    let (old_pts, fresh_pts) = (old_pos.len(), fresh_pos.len());
    if cur.len() != fresh.len() || old_pts != fresh_pts || !cur.iter().zip(fresh).all(|(a, b)| same_shape(a, b)) {
        return None;
    }
    // Splines must keep their control count, degree, control flag and periodicity to update in place.
    for (a, b) in cur.iter().zip(fresh) {
        if let (LCurve::Spline(_, _, _, na, ca, da, pa, _), LCurve::Spline(_, _, _, nb, cb, db, pb, _)) = (a, b)
            && (na != nb || ca != cb || da != db || pa != pb)
        {
            return None;
        }
    }
    let mut mapping: Vec<Option<usize>> = vec![None; old_pts];
    let mut used = vec![false; fresh_pts];
    let assign = |mapping: &mut [Option<usize>], used: &mut [bool], old_p: usize, fresh_p: usize| -> bool {
        match mapping.get(old_p).copied() {
            Some(Some(existing)) => existing == fresh_p,
            Some(None) => {
                if used.get(fresh_p).copied().unwrap_or(true) {
                    return false;
                }
                if let (Some(slot), Some(u)) = (mapping.get_mut(old_p), used.get_mut(fresh_p)) {
                    *slot = Some(fresh_p);
                    *u = true;
                    true
                } else {
                    false
                }
            }
            None => false,
        }
    };
    // Canonically oriented curves (CCW arcs, circles, ellipses) fix every one of their points directly.
    for (a, b) in cur.iter().zip(fresh) {
        match (a, b) {
            (LCurve::Arc(..), LCurve::Arc(..)) | (LCurve::Circle(..), LCurve::Circle(..)) | (LCurve::Ellipse(..), LCurve::Ellipse(..)) => {
                let (pa, pb) = (curve_points(a), curve_points(b));
                if pa.len() != pb.len() {
                    return None;
                }
                for (op, fp) in pa.into_iter().zip(pb) {
                    if !assign(&mut mapping, &mut used, op, fp) {
                        return None;
                    }
                }
            }
            (LCurve::Conic(_, _, apex_a, _), LCurve::Conic(_, _, apex_b, _)) if !assign(&mut mapping, &mut used, *apex_a, *apex_b) => {
                return None;
            }
            _ => {}
        }
    }
    // Two open curves sharing one unique endpoint fix that shared vertex directly (handles pure-line
    // and mixed line/conic/spline loops).
    let open_pairs: Vec<(usize, usize, usize, usize)> = cur
        .iter()
        .zip(fresh)
        .filter_map(|(a, b)| match (boundary_ends(a), boundary_ends(b)) {
            (Some([a0, a1]), Some([b0, b1])) if a0 != a1 && b0 != b1 => Some((a0, a1, b0, b1)),
            _ => None,
        })
        .collect();
    for (idx, &(a0, a1, u0, u1)) in open_pairs.iter().enumerate() {
        for &(b0, b1, v0, v1) in open_pairs.iter().skip(idx + 1) {
            let shared_old = [a0, a1].into_iter().filter(|p| *p == b0 || *p == b1).collect::<Vec<_>>();
            let shared_fresh = [u0, u1].into_iter().filter(|p| *p == v0 || *p == v1).collect::<Vec<_>>();
            if let ([op], [fp]) = (shared_old.as_slice(), shared_fresh.as_slice())
                && !assign(&mut mapping, &mut used, *op, *fp)
            {
                return None;
            }
        }
    }
    let lines: Vec<(usize, usize, usize, usize)> = cur
        .iter()
        .zip(fresh)
        .filter_map(|(a, b)| match (a, b) {
            (&LCurve::Line(a0, a1), &LCurve::Line(b0, b1)) => Some((a0, a1, b0, b1)),
            _ => None,
        })
        .collect();
    let propagate_lines = |mapping: &mut [Option<usize>], used: &mut [bool]| -> bool {
        loop {
            let mut progress = false;
            for &(a0, a1, u0, u1) in &lines {
                let (m0, m1) = (mapping.get(a0).copied().flatten(), mapping.get(a1).copied().flatten());
                match (m0, m1) {
                    (Some(x), Some(y)) => {
                        if !((x == u0 && y == u1) || (x == u1 && y == u0)) {
                            return false;
                        }
                    }
                    (Some(x), None) => {
                        let other = if x == u0 {
                            u1
                        } else if x == u1 {
                            u0
                        } else {
                            return false;
                        };
                        if !assign(mapping, used, a1, other) {
                            return false;
                        }
                        progress = true;
                    }
                    (None, Some(y)) => {
                        let other = if y == u0 {
                            u1
                        } else if y == u1 {
                            u0
                        } else {
                            return false;
                        };
                        if !assign(mapping, used, a0, other) {
                            return false;
                        }
                        progress = true;
                    }
                    (None, None) => {}
                }
            }
            if !progress {
                return true;
            }
        }
    };
    if !propagate_lines(&mut mapping, &mut used) {
        return None;
    }
    // Splines and conics require an explicit forward orientation witness (from mapped endpoints or
    // endpoint positions, or control-polygon turn for closed splines) before mapping their points.
    let forward_witnessed = |a0: usize, a1: usize, b0: usize, b1: usize, mapping: &[Option<usize>]| -> bool {
        let (m0, m1) = (mapping.get(a0).copied().flatten(), mapping.get(a1).copied().flatten());
        match (m0, m1) {
            (Some(x), Some(y)) => x == b0 && y == b1,
            (Some(x), None) => x == b0,
            (None, Some(y)) => y == b1,
            (None, None) => {
                let (Some(&p0), Some(&p1), Some(&q0), Some(&q1)) = (old_pos.get(a0), old_pos.get(a1), fresh_pos.get(b0), fresh_pos.get(b1)) else {
                    return false;
                };
                let fwd = solidcraft_kernel::curves::ordered_nearby_points(&[p0, p1], &[q0, q1], TOL, 16).unwrap_or(false);
                let rev = solidcraft_kernel::curves::ordered_nearby_points(&[p0, p1], &[q1, q0], TOL, 16).unwrap_or(false);
                fwd && !rev
            }
        }
    };
    for (a, b) in cur.iter().zip(fresh) {
        match (a, b) {
            (&LCurve::Spline(a0, a1, _, _, _, _, pa, _), &LCurve::Spline(b0, b1, _, _, _, _, pb, _)) => {
                let closed = (a0 == a1 && b0 == b1) || (pa && pb);
                if closed {
                    let turn_ok = rebuild::spline_turn(a, old_pos).zip(rebuild::spline_turn(b, fresh_pos)).is_some_and(|(w, n)| w * n > 0.0);
                    if !turn_ok {
                        return None;
                    }
                } else if !forward_witnessed(a0, a1, b0, b1, &mapping) {
                    return None;
                }
                let (pa, pb) = (curve_points(a), curve_points(b));
                if pa.len() != pb.len() {
                    return None;
                }
                for (op, fp) in pa.into_iter().zip(pb) {
                    if !assign(&mut mapping, &mut used, op, fp) {
                        return None;
                    }
                }
            }
            (&LCurve::Conic(a0, a1, ..), &LCurve::Conic(b0, b1, ..)) => {
                if !forward_witnessed(a0, a1, b0, b1, &mapping) {
                    return None;
                }
                if !assign(&mut mapping, &mut used, a0, b0) || !assign(&mut mapping, &mut used, a1, b1) {
                    return None;
                }
            }
            _ => {}
        }
    }
    if !propagate_lines(&mut mapping, &mut used) {
        return None;
    }
    let resolved: Vec<usize> = mapping.into_iter().collect::<Option<Vec<_>>>()?;
    // Final check: every curve maps onto its counterpart.
    let ok = cur.iter().zip(fresh).all(|(a, b)| {
        let mapped: Option<Vec<usize>> = curve_points(a).into_iter().map(|i| resolved.get(i).copied()).collect();
        let fresh_pts = curve_points(b);
        mapped.is_some_and(|p| p == fresh_pts || matches!(a, LCurve::Line(..)) && p.iter().rev().copied().collect::<Vec<_>>() == fresh_pts)
    });
    ok.then_some(resolved)
}

/// The point indices a layout curve uses, in order.
/// Is `fresh` the boundary `old` was, with only the stations along its straight lines gone
/// (#1049: straight edges that booleans left split at vertices nothing else used are now one
/// edge)? Every old line lies along exactly one fresh line and the old pieces cover it end to
/// end; every other curve is unchanged. A link saved with the stations keeps its pieces then:
/// the region they bound is the same, and the features that name them by id still find them.
fn only_stations_gone(old: &[(LCurve, Vec<Vec2>)], fresh: &[(LCurve, Vec<Vec2>)]) -> bool {
    const TOL: f64 = 1e-6;
    let is_line = |c: &&(LCurve, Vec<Vec2>)| matches!(c.0, LCurve::Line(..));
    let ends = |c: &(LCurve, Vec<Vec2>)| match c.1.as_slice() {
        [a, b] => Some((*a, *b)),
        _ => None,
    };
    let (old_lines, old_rest): (Vec<_>, Vec<_>) = old.iter().partition(is_line);
    let (fresh_lines, fresh_rest): (Vec<_>, Vec<_>) = fresh.iter().partition(is_line);
    if fresh_lines.len() >= old_lines.len() || old_lines.len() > 512 {
        return false;
    }
    let rest = |xs: Vec<&(LCurve, Vec<Vec2>)>| xs.into_iter().cloned().collect::<Vec<_>>();
    if !same_geometry(&rest(old_rest), &rest(fresh_rest)) {
        return false;
    }
    let Some(fresh_segs) = fresh_lines.iter().map(|c| ends(c)).collect::<Option<Vec<_>>>() else { return false };
    let mut covered = vec![0.0; fresh_segs.len()];
    for c in &old_lines {
        let Some((p, q)) = ends(c) else { return false };
        let on = |x: Vec2, (a, b): (Vec2, Vec2)| {
            let ab = b - a;
            let t = ((x - a).dot(ab) / ab.dot(ab).max(f64::MIN_POSITIVE)).clamp(0.0, 1.0);
            x.dist(a + ab * t) <= TOL * (1.0 + a.len().max(b.len()))
        };
        let Some(k) = fresh_segs.iter().position(|seg| on(p, *seg) && on(q, *seg)) else { return false };
        if let Some(slot) = covered.get_mut(k) {
            *slot += p.dist(q);
        }
    }
    fresh_segs.iter().zip(&covered).all(|((a, b), len)| (a.dist(*b) - len).abs() <= TOL * (1.0 + a.len().max(b.len())))
}

fn curve_points(c: &LCurve) -> Vec<usize> {
    match *c {
        LCurve::Line(a, b) => vec![a, b],
        LCurve::Circle(c, _) => vec![c],
        LCurve::Arc(c, a, b) => vec![c, a, b],
        LCurve::Conic(a, b, x, _) => vec![a, b, x],
        LCurve::Ellipse(c, m, _) => vec![c, m],
        LCurve::Spline(a, b, f, n, ..) => {
            let mut v = vec![a];
            v.extend(f..f + n);
            v.push(b);
            v
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Points looked up by `first_use_order` on this thread (tests count them).
    static ORDER_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The layout's points in first-use order, curves first and then lone points, exactly as
/// `build_link` creates them, and each point's place in that order. One table lookup per use
/// gives the order and places the linear `contains` and `position` scans gave.
fn first_use_order(lay: &Layout) -> (Vec<usize>, HashMap<usize, usize>) {
    let mut order = Vec::new();
    let mut place = HashMap::new();
    for i in lay.curves.iter().flat_map(curve_points).chain(lay.lone.iter().copied()) {
        #[cfg(test)]
        ORDER_LOOKUPS.with(|n| n.set(n.get() + 1));
        if let std::collections::hash_map::Entry::Vacant(slot) = place.entry(i) {
            slot.insert(order.len());
            order.push(i);
        }
    }
    (order, place)
}

/// Which of `circles`, all of one size, the circle that was about `centre` is now: the only one, or
/// the one less than half as far as any other, when none of the `others`, the rest of the circles
/// of that size that moved, was within twice that distance of it either. Holes that change places
/// or move far are not told apart.
fn clearly_nearest(centre: Vec2, circles: &[(usize, Vec2)], others: &[Vec2]) -> Option<usize> {
    if let ([(only, _)], []) = (circles, others) {
        return Some(*only);
    }
    let (i, at) = *circles.iter().min_by(|x, y| x.1.dist(centre).total_cmp(&y.1.dist(centre)))?;
    let apart = 2.0 * at.dist(centre);
    let clear = circles.iter().all(|(j, c)| *j == i || c.dist(centre) > apart) && others.iter().all(|c| c.dist(at) > apart);
    clear.then_some(i)
}

/// Which fresh point each of `count` held points is, where `nearest` tells for the ends of the
/// curves but not for every arc's centre: the centre of a shallow arc moves far when the arc
/// changes a little (#15447), so it is the centre of the one fresh arc with the same two ends,
/// turning the same way. `None` when an end is not found, or an arc's ends don't settle its centre.
fn centres_by_ends(held: &[LCurve], fresh: &[LCurve], count: usize, nearest: impl Fn(usize) -> Option<usize>) -> Option<Vec<usize>> {
    let mut centre = vec![false; count];
    for curve in held {
        if let LCurve::Arc(c, ..) = *curve {
            *centre.get_mut(c)? = true;
        }
    }
    // A point that is also the end of a curve is placed as one.
    for curve in held {
        let own_centre = if let LCurve::Arc(c, ..) = *curve { Some(c) } else { None };
        for p in curve_points(curve).into_iter().filter(|p| Some(*p) != own_centre) {
            *centre.get_mut(p)? = false;
        }
    }
    let mut map: Vec<Option<usize>> = Vec::with_capacity(count);
    for (i, is_centre) in centre.iter().enumerate() {
        map.push(if *is_centre { None } else { Some(nearest(i)?) });
    }
    for curve in held {
        let LCurve::Arc(c, a, b) = *curve else { continue };
        if !*centre.get(c)? {
            continue;
        }
        let (a, b) = ((*map.get(a)?)?, (*map.get(b)?)?);
        let mut centres = fresh.iter().filter_map(|f| match *f {
            LCurve::Arc(c, x, y) if (x, y) == (a, b) => Some(c),
            _ => None,
        });
        let (Some(found), None) = (centres.next(), centres.next()) else { return None };
        let slot = map.get_mut(c)?;
        if slot.is_some_and(|known| known != found) {
            return None;
        }
        *slot = Some(found);
    }
    let map: Vec<usize> = map.into_iter().collect::<Option<_>>()?;
    let mut used = std::collections::BTreeSet::new();
    map.iter().all(|i| used.insert(*i)).then_some(map)
}

/// Incidence roles distinguish nearby arc centres, endpoints and hole centres during a
/// resize. Spatial proximity alone can select a different kind of point in a dense rim.
fn point_roles(curves: &[LCurve], point_count: usize) -> Vec<[usize; 10]> {
    let mut roles = vec![[0; 10]; point_count];
    let mut add = |point: usize, role: usize| {
        if let Some(count) = roles.get_mut(point).and_then(|r| r.get_mut(role)) {
            *count += 1;
        }
    };
    for curve in curves {
        match *curve {
            LCurve::Line(a, b) => {
                add(a, 0);
                add(b, 0);
            }
            LCurve::Circle(c, _) => add(c, 1),
            LCurve::Arc(c, a, b) => {
                add(c, 2);
                add(a, 3);
                add(b, 3);
            }
            LCurve::Conic(a, b, x, _) => {
                add(a, 4);
                add(b, 4);
                add(x, 5);
            }
            LCurve::Ellipse(c, m, _) => {
                add(c, 6);
                add(m, 7);
            }
            LCurve::Spline(a, b, first, count, ..) => {
                add(a, 8);
                add(b, 8);
                for i in first..first + count {
                    add(i, 9);
                }
            }
        }
    }
    roles
}

/// What [`Sketch::update_link_detail`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkUpdate {
    /// The link changed shape and its entities were made again.
    pub rebuilt: bool,
    /// Constraints on geometry the rebuild took away (their ids); they were removed.
    pub dropped: Vec<String>,
}

impl Sketch {
    pub fn link(&self, id: &str) -> Option<&Link> {
        self.links.iter().find(|l| l.id == id)
    }

    /// The expressions of the sketch's texts, of its points placed by parameters and of its
    /// equation curves, each with what it sets (`Text height`, `Point X`, `Curve Y`…). An equation
    /// curve's own variable (`t` or `x`) is among the names its formulas refer to.
    pub fn text_exprs(&self) -> Vec<(&'static str, &String)> {
        self.links
            .iter()
            .filter_map(|l| match &l.source {
                LinkSource::Text { exprs, .. } => Some(exprs.list()),
                _ => None,
            })
            .flatten()
            .chain(self.points.iter().filter_map(|p| p.exprs.as_deref()).flat_map(crate::PointExprs::list))
            .chain(self.equations.iter().flat_map(crate::EquationCurve::list))
            .chain(self.wire_point_exprs())
            .collect()
    }

    /// Text expressions for the words and font families of the sketch's texts.
    pub fn text_word_exprs(&self) -> Vec<&String> {
        self.links
            .iter()
            .filter_map(|l| match &l.source {
                LinkSource::Text { exprs, .. } => Some(exprs),
                _ => None,
            })
            .flat_map(|e| e.text.iter().chain(&e.font))
            .collect()
    }

    /// Mutable view of [`Sketch::text_word_exprs`], for renaming the parameters they refer to.
    pub fn text_word_exprs_mut(&mut self) -> Vec<&mut String> {
        self.links
            .iter_mut()
            .filter_map(|l| match &mut l.source {
                LinkSource::Text { exprs, .. } => Some(exprs),
                _ => None,
            })
            .flat_map(|e| e.text.iter_mut().chain(&mut e.font))
            .collect()
    }

    /// Mutable view of [`Sketch::text_exprs`], for renaming the parameters they refer to. An
    /// equation curve's formulas are not in it: [`Sketch::equation_exprs_mut`] gives them with the
    /// variable a rename must leave alone.
    pub fn text_exprs_mut(&mut self) -> Vec<&mut String> {
        self.links
            .iter_mut()
            .filter_map(|l| match &mut l.source {
                LinkSource::Text { exprs, .. } => Some(exprs.list_mut()),
                _ => None,
            })
            .flatten()
            .chain(self.points.iter_mut().filter_map(|p| p.exprs.as_deref_mut()).flat_map(crate::PointExprs::list_mut))
            .chain(
                self.wire_constraints
                    .iter_mut()
                    .filter_map(|c| match &mut c.kind {
                        crate::WireConstraintKind::Fix { exprs: Some(e), .. } => Some(e.list_mut()),
                        _ => None,
                    })
                    .flatten(),
            )
            .collect()
    }

    /// Curves owned by a link, in creation order.
    pub fn link_curves(&self, id: &str) -> Vec<usize> {
        self.curves.iter().enumerate().filter(|(_, c)| c.link.as_deref() == Some(id)).map(|(i, _)| i).collect()
    }

    /// Curve `ci` as link geometry (where its points are now), for matching it by place.
    pub fn curve_link_geom(&self, ci: usize) -> Option<LinkGeom> {
        let p = |i: &usize| self.point(*i);
        Some(match &self.curves.get(ci)?.kind {
            CurveKind::Line { a, b } => LinkGeom::Line(p(a)?, p(b)?),
            CurveKind::Circle { c, r } => LinkGeom::Circle(p(c)?, *r),
            CurveKind::Arc { c, a, b } => LinkGeom::Arc { c: p(c)?, a: p(a)?, b: p(b)? },
            CurveKind::Conic { a, b, apex, rho } => LinkGeom::Conic { a: p(a)?, apex: p(apex)?, b: p(b)?, rho: *rho },
            CurveKind::Ellipse { c, m, r } => LinkGeom::Ellipse { c: p(c)?, major: p(m)?, minor: *r },
            CurveKind::Spline { pts, control, degree, periodic, nurbs, .. } => LinkGeom::Spline {
                pts: pts.iter().map(p).collect::<Option<_>>()?,
                control: *control,
                degree: *degree,
                periodic: *periodic,
                nurbs: nurbs.clone(),
            },
        })
    }

    /// Curve `ci` as a link layout reads it: its kind with the numbers that are not points, and
    /// its points where they are now, for comparing two readings of the same curve.
    fn curve_reading(&self, ci: usize) -> Option<(LCurve, Vec<Vec2>)> {
        let p = |i: &usize| self.point(*i);
        Some(match &self.curves.get(ci)?.kind {
            CurveKind::Line { a, b } => (LCurve::Line(0, 0), vec![p(a)?, p(b)?]),
            CurveKind::Circle { c, r } => (LCurve::Circle(0, *r), vec![p(c)?]),
            CurveKind::Arc { c, a, b } => (LCurve::Arc(0, 0, 0), vec![p(c)?, p(a)?, p(b)?]),
            CurveKind::Conic { a, b, apex, rho } => (LCurve::Conic(0, 0, 0, *rho), vec![p(a)?, p(b)?, p(apex)?]),
            CurveKind::Ellipse { c, m, r } => (LCurve::Ellipse(0, 0, *r), vec![p(c)?, p(m)?]),
            CurveKind::Spline { pts, control, degree, periodic, nurbs, .. } => {
                (LCurve::Spline(0, 0, 0, 0, *control, *degree, *periodic, nurbs.clone()), pts.iter().map(p).collect::<Option<Vec<_>>>()?)
            }
        })
    }

    /// The ids of the curves the sketch's offsets are made from.
    pub fn offset_sources(&self) -> BTreeSet<String> {
        let analytic = self.offsets.iter().flat_map(|o| &o.sources).map(|(source, _)| source);
        let chains = self.freeform_chain_offsets.iter().flat_map(|o| &o.sources).map(|(source, _)| source);
        analytic.chain(chains).chain(self.freeform_offsets.iter().map(|o| &o.source)).cloned().collect()
    }

    /// The ids of the curves of link `id` that read differently in `fresh`, the same sketch read
    /// again (where the link's source is now, say): a curve `fresh` no longer has, or one whose
    /// geometry differs by more than a link read again tolerates (the tolerance that keeps its
    /// curves when it is updated). Other links and unlinked geometry are not looked at.
    pub fn link_curves_differing(&self, fresh: &Sketch, id: &str) -> Vec<String> {
        self.link_curves(id)
            .into_iter()
            .filter_map(|ci| {
                let held = self.curve_reading(ci)?;
                let curve = self.curves.get(ci)?;
                let same = fresh
                    .curve_index(&curve.id)
                    .and_then(|fi| fresh.curve_reading(fi))
                    .is_some_and(|now| same_geometry(std::slice::from_ref(&held), std::slice::from_ref(&now)));
                (!same).then(|| curve.id.clone())
            })
            .collect()
    }

    /// Points owned by a link, in creation order.
    pub fn link_points(&self, id: &str) -> Vec<usize> {
        self.points.iter().enumerate().filter(|(_, p)| p.link.as_deref() == Some(id)).map(|(i, _)| i).collect()
    }

    /// Is this curve linked reference geometry?
    pub fn is_linked_curve(&self, ci: usize) -> bool {
        self.curves.get(ci).is_some_and(|c| c.link.is_some())
    }

    /// Does any sketch-owned piece name this curve as the linked curve it was cut from (#8979)?
    /// Such a source stays in its link but is hidden, construction and never cut again.
    pub fn cut_source_of(&self, ci: usize) -> bool {
        self.curves.get(ci).is_some_and(|src| src.link.is_some() && self.curves.iter().any(|c| c.cut_from.as_deref() == Some(src.id.as_str())))
    }

    /// Which curves are hidden sources of cut pieces (#8979), by index: [`Self::cut_source_of`]
    /// for every curve at once, for a loop over the sketch's curves.
    pub fn cut_sources(&self) -> Vec<bool> {
        let named: std::collections::BTreeSet<&str> = self.curves.iter().filter_map(|c| c.cut_from.as_deref()).collect();
        self.curves.iter().map(|c| c.link.is_some() && named.contains(c.id.as_str())).collect()
    }

    /// Is this curve text outline (linked, but drawn like normal geometry)?
    pub fn is_text_curve(&self, ci: usize) -> bool {
        self.curves.get(ci).and_then(|c| c.link.as_deref()).and_then(|l| self.link(l)).is_some_and(|l| l.kind == LinkKind::Text)
    }

    /// Is the curve's link lost (its reference no longer found)?
    pub fn is_lost_curve(&self, ci: usize) -> bool {
        self.curves.get(ci).and_then(|c| c.link.as_deref()).and_then(|l| self.link(l)).is_some_and(|l| l.lost)
    }

    /// The line of sketch axis `name` (`x` or `y`) when the sketch already has one (see
    /// [`Sketch::sketch_axis_line`]).
    pub fn sketch_axis_curve(&self, name: &str) -> Option<usize> {
        self.links
            .iter()
            .filter(|l| matches!(&l.source, LinkSource::SketchAxis { name: n } if n == name))
            .find_map(|l| self.link_curves(&l.id).into_iter().find(|c| matches!(self.curves.get(*c).map(|c| &c.kind), Some(CurveKind::Line { .. }))))
    }

    /// The line of sketch axis `name` (`x` or `y`) that constraints can refer to: a linked
    /// construction line on the axis (it stays there and is left out of profiles), shared by
    /// every reference to that axis and added on first use. `None` when `name` is not a sketch
    /// axis.
    pub fn sketch_axis_line(&mut self, name: &str) -> Result<Option<usize>> {
        let Some(geom) = sketch_axis_geom(name) else { return Ok(None) };
        if let Some(c) = self.sketch_axis_curve(name) {
            return Ok(Some(c));
        }
        let id = self.add_link(LinkKind::Project, LinkSource::SketchAxis { name: name.into() }, &[geom])?;
        let curves = self.link_curves(&id);
        for c in &curves {
            if let Some(cu) = self.curves.get_mut(*c) {
                cu.construction = true;
            }
        }
        curves.first().copied().map(Some).ok_or_else(|| SketchError::Invalid(format!("sketch {name} axis")))
    }

    /// Is all of `geom` already linked into this sketch: the border of the face the sketch was
    /// put on, or an edge projected before? Linking it again would lay a second copy over the
    /// first. Lines match with either end first, circles by centre and radius, arcs by centre
    /// and ends; other curves, and points on their own (the origin, a vertex), never count as
    /// present.
    pub fn link_geometry_present(&self, geom: &[LinkGeom]) -> bool {
        self.geometry_present(geom, LinkKind::Project, None)
    }

    /// [`Sketch::link_geometry_present`] for Intersect cutting `source`, where a point on its own
    /// counts too when a linked point on its own already sits there: cutting the same curve or
    /// edge again would stack a second point on the first. The end of a linked curve (a corner of
    /// the face's border) does not count. A linked curve counts wherever it came from, as for
    /// Project. A linked point counts only when its link reads the same reference as `source`
    /// (see [`same_reference`]; `placement` is the occurrence path of the copy `source` is read
    /// from, `None` when it is not read through one): another body's edge, or another copy's,
    /// crossing the plane at the same spot is a reference of its own, which must follow that body
    /// (#30182).
    pub fn link_geometry_or_points_present(&self, geom: &[LinkGeom], source: &LinkSource, placement: Option<&[u64]>) -> bool {
        self.geometry_present(geom, LinkKind::Intersect, Some((source, placement)))
    }

    /// The links whose curves already show the curves of `geom`, laid out as a new link of `kind`
    /// would be, each once in the order first met: the references a Project or Intersect refused
    /// as already in the sketch names, so the user finds the outline there (#34593). Curves match
    /// as in [`Sketch::link_geometry_present`]; points on their own name no link.
    pub fn links_showing(&self, geom: &[LinkGeom], kind: LinkKind) -> Vec<String> {
        let Ok(lay) = layout(geom, kind) else { return Vec::new() };
        let mut out: Vec<String> = Vec::new();
        for c in &lay.curves {
            if let Some(link) = self.linked_curve_on(&lay, c).and_then(|i| self.curves.get(i)).and_then(|k| k.link.clone())
                && !out.contains(&link)
            {
                out.push(link);
            }
        }
        out
    }

    /// The index of the first linked curve lying on `c` of `lay`: lines with either end first,
    /// circles by centre and radius, arcs by centre and ends; other curves never match. What is only
    /// kept for a dimension ([`Link::kept_from`]) shows nothing.
    fn linked_curve_on(&self, lay: &Layout, c: &LCurve) -> Option<usize> {
        let at = |i: usize| self.points.get(i).map(|p| p.pos);
        let near = |i: usize, q: Option<Vec2>| lay.pts.get(i).zip(q).is_some_and(|(p, q)| p.dist(q) <= MERGE_TOL);
        let kept: Vec<&str> = self.links.iter().filter(|l| l.kept_from().is_some()).map(|l| l.id.as_str()).collect();
        self.curves.iter().position(|k| {
            k.link.as_deref().is_some_and(|link| !kept.contains(&link))
                && match (c, &k.kind) {
                    (&LCurve::Line(a, b), CurveKind::Line { a: p, b: q }) => {
                        (near(a, at(*p)) && near(b, at(*q))) || (near(a, at(*q)) && near(b, at(*p)))
                    }
                    (&LCurve::Circle(c, r), CurveKind::Circle { c: p, r: s }) => near(c, at(*p)) && (r - s).abs() <= MERGE_TOL,
                    (&LCurve::Arc(c, a, b), CurveKind::Arc { c: p, a: q, b: e }) => near(c, at(*p)) && near(a, at(*q)) && near(b, at(*e)),
                    _ => false,
                }
        })
    }

    /// `kind` lays `geom` out as a new link of that kind would be (see [`layout`]). With
    /// `source` (Intersect), points on their own count, and only those of links that read the
    /// same reference as `source` (see [`same_reference`]).
    fn geometry_present(&self, geom: &[LinkGeom], kind: LinkKind, source: Option<(&LinkSource, Option<&[u64]>)>) -> bool {
        let points = source.is_some();
        let Ok(lay) = layout(geom, kind) else { return false };
        if lay.curves.is_empty() && lay.lone.is_empty() {
            return false;
        }
        // Without `points`, a point on its own never counts as present (see above).
        if !points && (lay.curves.is_empty() || !lay.lone.is_empty()) {
            return false;
        }
        let near = |i: usize, q: Option<Vec2>| lay.pts.get(i).zip(q).is_some_and(|(p, q)| p.dist(q) <= MERGE_TOL);
        if !lay.curves.iter().all(|c| self.linked_curve_on(&lay, c).is_some()) {
            return false;
        }
        // Only a linked point on its own counts: the end or centre of a linked curve (the border
        // of the sketch's face, an edge projected before) is not a cut an earlier Intersect left.
        let on_curves: std::collections::HashSet<usize> = self.curves.iter().filter(|k| k.link.is_some()).flat_map(|k| k.kind.point_ids()).collect();
        // A point of a link counts when no source is given, or when its link reads the same
        // reference (the ids of those links, worked out once).
        let same: Option<std::collections::HashSet<&str>> =
            source.map(|(src, placement)| self.links.iter().filter(|l| same_reference(l, src, placement)).map(|l| l.id.as_str()).collect());
        let from_source = |link: Option<&str>| link.is_some_and(|l| same.as_ref().is_none_or(|ids| ids.contains(l)));
        let point_present = |i: usize| {
            self.points.iter().enumerate().any(|(pi, p)| near(i, Some(p.pos)) && !on_curves.contains(&pi) && from_source(p.link.as_deref()))
        };
        lay.lone.iter().all(|i| point_present(*i))
    }

    /// Add linked geometry. Returns the link id; the new curve and point ids are
    /// [`Sketch::link_curves`] / [`Sketch::link_points`] of it.
    pub fn add_link(&mut self, kind: LinkKind, source: LinkSource, geom: &[LinkGeom]) -> Result<String> {
        let lay = layout(geom, kind)?;
        if lay.curves.is_empty() && lay.lone.is_empty() {
            return Err(SketchError::Invalid("the reference projects to nothing on this sketch plane".into()));
        }
        if self.points.len().saturating_add(lay.pts.len()) > crate::limits::max_points() {
            return Err(SketchError::TooLarge);
        }
        let id = self.fresh("j")?;
        self.links.push(Link::new(id.clone(), kind, source));
        self.build_link(&id, &lay)?;
        Ok(id)
    }

    /// Make the entities of link `id` for `lay`. Returns the point each layout point became.
    /// The ids come from a [`SketchBatch`]: the same ids, without a search of the whole sketch
    /// for each entity.
    fn build_link(&mut self, id: &str, lay: &Layout) -> Result<Vec<Option<usize>>> {
        if self.curves.len().saturating_add(lay.curves.len()) > crate::limits::max_curves() {
            return Err(SketchError::TooLarge);
        }
        let mut idx: Vec<Option<usize>> = vec![None; lay.pts.len()];
        let mut point = |sk: &mut SketchBatch<'_>, li: usize| -> Result<usize> {
            if let Some(Some(i)) = idx.get(li) {
                return Ok(*i);
            }
            let p = lay.pts.get(li).copied().ok_or_else(|| SketchError::Invalid("link point".into()))?;
            let i = sk.add_link_point(p, id)?;
            if let Some(slot) = idx.get_mut(li) {
                *slot = Some(i);
            }
            Ok(i)
        };
        let mut sk = self.batch();
        for c in &lay.curves {
            let (kind, prefix) = match *c {
                LCurve::Line(a, b) => (CurveKind::Line { a: point(&mut sk, a)?, b: point(&mut sk, b)? }, "l"),
                LCurve::Circle(c, r) => (CurveKind::Circle { c: point(&mut sk, c)?, r }, "c"),
                LCurve::Arc(c, a, b) => (CurveKind::Arc { c: point(&mut sk, c)?, a: point(&mut sk, a)?, b: point(&mut sk, b)? }, "a"),
                LCurve::Conic(a, b, x, rho) => {
                    (CurveKind::Conic { a: point(&mut sk, a)?, b: point(&mut sk, b)?, apex: point(&mut sk, x)?, rho }, "n")
                }
                LCurve::Ellipse(c, m, r) => (CurveKind::Ellipse { c: point(&mut sk, c)?, m: point(&mut sk, m)?, r }, "e"),
                LCurve::Spline(a, b, f, n, control, degree, periodic, ref nurbs) => {
                    let mut pts = vec![point(&mut sk, a)?];
                    for i in f..f + n {
                        pts.push(point(&mut sk, i)?);
                    }
                    pts.push(point(&mut sk, b)?);
                    (CurveKind::Spline { pts, control, degree, periodic, nurbs: nurbs.clone(), handles: Vec::new() }, "s")
                }
            };
            let cid = sk.fresh(prefix)?;
            sk.push_curve(Curve {
                id: cid,
                kind,
                construction: false,
                reversed: false,
                link: Some(id.to_string()),
                centerline: false,
                fixed: false,
                infinite: false,
                spline_handle_of: None,
                spline_control_polygon_of: None,
                cut_from: None,
            });
        }
        for li in &lay.lone {
            point(&mut sk, *li)?;
        }
        Ok(idx)
    }

    // A kernel seam may repartition a projected circular face without changing its outline.
    // Old unnamed links must retain their curve IDs: timeline profiles name those IDs.
    fn saved_circle_partition(&self, id: &str, geom: &[LinkGeom]) -> Option<Vec<LinkGeom>> {
        let link = self.link(id)?;
        if link.kind != LinkKind::Project
            || !matches!(link.source, LinkSource::Face { .. })
            || !link.omit_edges.is_empty()
            || !link.curve_edges.is_empty()
        {
            return None;
        }
        let held = self.link_curves(id).into_iter().map(|i| self.curve_link_geom(i)).collect::<Option<Vec<_>>>()?;
        let circle = |edges: &[LinkGeom]| {
            let arcs = edges
                .iter()
                .map(|g| match g {
                    LinkGeom::Arc { c, a, b } => Some((*c, *a, *b)),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?;
            Some(arcs)
        };
        cad_geom::sketch::same_closed_arc_circle(&circle(&held)?, &circle(geom)?).then_some(held)
    }

    /// `geom` with each whole circle that link `id` holds as arcs given back as those arcs,
    /// split where they were. A closed circular edge was once projected as its two halves and
    /// a fresh projection gives one circle now (#17175). A saved sketch's halves are named by
    /// id from outside the link: an offset's sources, a feature's profile loop. Folding them
    /// into one circle loses the second half and everything built on it (#18250), so a saved
    /// link keeps its halves. `None` when no circle is kept in pieces. With them comes, for each
    /// curve of the link, which of the answered ones it is, where it is one of those arcs and the
    /// holes can be told apart.
    fn saved_halves(&self, id: &str, geom: &[LinkGeom]) -> Option<(Vec<LinkGeom>, Vec<Option<usize>>)> {
        // The link's arcs by centre point and radius: (centre, centre at, radius, arcs as
        // (from, to, place among the link's curves), total sweep).
        let mut groups: Vec<(usize, Vec2, f64, Vec<(Vec2, Vec2, usize)>, f64)> = Vec::new();
        let held = self.link_curves(id);
        for (place, &ci) in held.iter().enumerate() {
            let Some(curve) = self.curves.get(ci) else { continue };
            let CurveKind::Arc { c, a, b } = curve.kind else { continue };
            let (Some(cp), Some(ap), Some(bp)) = (self.point(c), self.point(a), self.point(b)) else { continue };
            let (r, sweep) = (cp.dist(ap), ((bp - cp).angle() - (ap - cp).angle()).rem_euclid(std::f64::consts::TAU));
            match groups.iter_mut().find(|g| g.0 == c && (g.2 - r).abs() <= 1e-6 * (1.0 + r)) {
                Some(g) => {
                    g.3.push((ap, bp, place));
                    g.4 += sweep;
                }
                None => groups.push((c, cp, r, vec![(ap, bp, place)], sweep)),
            }
        }
        // Only arcs that close into one whole circle, of the same radius throughout.
        groups.retain(|g| {
            let tol = 1e-6 * (1.0 + g.2);
            g.3.len() >= 2
                && (g.4 - std::f64::consts::TAU).abs() <= 1e-6
                && g.3.iter().all(|(a, b, _)| (g.1.dist(*a) - g.2).abs() <= tol && (g.1.dist(*b) - g.2).abs() <= tol)
        });
        if groups.is_empty() {
            return None;
        }
        let circles: Vec<usize> = geom.iter().enumerate().filter(|(_, g)| matches!(g, LinkGeom::Circle(..))).map(|(i, _)| i).collect();
        let mut pieces: std::collections::BTreeMap<usize, Vec<(LinkGeom, usize)>> = std::collections::BTreeMap::new();
        let mut placed = std::collections::BTreeMap::new();
        let mut moved: Vec<usize> = (0..groups.len()).collect();
        // Every circle still about its old centre first, then those that clearly moved, then a circle
        // that is the only one of its size to have moved: it goes to the nearest hole left over.
        #[derive(PartialEq)]
        enum Pass {
            Stayed,
            Moved,
            OnlyOne,
        }
        let mut stayed = std::collections::BTreeSet::new();
        for pass in [Pass::Stayed, Pass::Moved, Pass::OnlyOne] {
            if pass == Pass::Moved {
                stayed = pieces.keys().copied().collect();
            }
            for k in std::mem::take(&mut moved) {
                let Some(g) = groups.get(k) else { continue };
                let tol = 1e-6 * (1.0 + g.2);
                let free: Vec<(usize, Vec2, f64)> = circles
                    .iter()
                    .filter(|i| !pieces.contains_key(*i))
                    .filter_map(|i| match geom.get(*i) {
                        Some(&LinkGeom::Circle(c, r)) => Some((*i, c, r)),
                        _ => None,
                    })
                    .collect();
                // The circle where it was; else the one about the same centre, nearest in size (a
                // hole made larger); else the only one of the same size (a hole moved), or of
                // several the clearly nearest one (two holes moved, #15447); else the one circle an
                // edge link is.
                let at = if pass == Pass::Stayed {
                    let same_centre = free.iter().filter(|(_, c, _)| c.dist(g.1) <= tol);
                    same_centre.min_by(|x, y| (x.2 - g.2).abs().total_cmp(&(y.2 - g.2).abs())).map(|x| x.0)
                } else {
                    let same_size: Vec<(usize, Vec2)> = free.iter().filter(|(_, _, r)| (r - g.2).abs() <= tol).map(|x| (x.0, x.1)).collect();
                    let others: Vec<Vec2> = groups
                        .iter()
                        .enumerate()
                        .filter(|(j, o)| *j != k && !placed.contains_key(j) && (o.2 - g.2).abs() <= tol)
                        .map(|(_, o)| o.1)
                        .collect();
                    if pass == Pass::Moved {
                        clearly_nearest(g.1, &same_size, &others)
                    } else {
                        let of_size = |i: &usize| matches!(geom.get(*i), Some(LinkGeom::Circle(_, r)) if (r - g.2).abs() <= tol);
                        let one_moved = circles.iter().filter(|i| !stayed.contains(*i) && of_size(i)).count() == 1;
                        match same_size[..] {
                            [(i, at)] if one_moved && others.iter().all(|o| o.dist(at) >= g.1.dist(at)) => Some(i),
                            _ if geom.len() == 1 && groups.len() == 1 => circles.first().copied(),
                            _ => None,
                        }
                    }
                };
                let Some(at) = at else {
                    moved.push(k);
                    continue;
                };
                let Some(&LinkGeom::Circle(c, r)) = geom.get(at) else { continue };
                let on = |p: Vec2| (p - g.1).normalized().map(|d| c + d * r);
                let arcs: Option<Vec<_>> = g.3.iter().map(|(a, b, place)| Some((LinkGeom::Arc { c, a: on(*a)?, b: on(*b)? }, *place))).collect();
                if let Some(arcs) = arcs {
                    pieces.entry(at).or_insert(arcs);
                    placed.insert(k, at);
                }
            }
        }
        if pieces.is_empty() {
            return None;
        }
        let (mut split, mut now) = (Vec::new(), vec![None; held.len()]);
        for (i, g) in geom.iter().enumerate() {
            let Some(arcs) = pieces.remove(&i) else {
                split.push(g.clone());
                continue;
            };
            for (arc, place) in arcs {
                if let Some(is) = now.get_mut(place) {
                    *is = Some(split.len());
                }
                split.push(arc);
            }
        }
        // Which circle is which is told only where every one saved as halves, and every whole one as
        // large as one of those, kept its size and has not moved or has one of that size clearly
        // nearest to it, and none of another size nearer: of holes that moved together one can come
        // close to where another was, the rim of a ring can become as large as its hole, and two holes
        // can trade their sizes.
        let whole = held.iter().filter_map(|&i| match self.curves.get(i)?.kind {
            CurveKind::Circle { c, r } if groups.iter().any(|g| (g.2 - r).abs() <= 1e-6 * (1.0 + r)) => Some((self.point(c)?, r, None)),
            _ => None,
        });
        let was: Vec<(Vec2, f64, Option<usize>)> = groups.iter().enumerate().map(|(k, g)| (g.1, g.2, placed.get(&k).copied())).chain(whole).collect();
        let fresh: Vec<(usize, Vec2, f64)> = geom
            .iter()
            .enumerate()
            .filter_map(|(i, g)| match g {
                LinkGeom::Circle(c, r) => Some((i, *c, *r)),
                _ => None,
            })
            .collect();
        let told = was.iter().enumerate().all(|(k, &(centre, radius, at))| {
            let tol = 1e-6 * (1.0 + radius);
            let of_size: Vec<(usize, Vec2)> = fresh.iter().filter(|x| (x.2 - radius).abs() <= tol).map(|x| (x.0, x.1)).collect();
            if of_size.iter().any(|(i, c)| c.dist(centre) <= tol && at.is_none_or(|at| at == *i)) {
                return true;
            }
            let others: Vec<Vec2> = was.iter().enumerate().filter(|(j, o)| *j != k && (o.1 - radius).abs() <= tol).map(|(_, o)| o.0).collect();
            let Some(i) = clearly_nearest(centre, &of_size, &others) else { return false };
            let moved = of_size.iter().find(|x| x.0 == i).map_or(0.0, |x| x.1.dist(centre));
            at.is_none_or(|at| at == i) && fresh.iter().all(|x| x.1.dist(centre) + tol >= moved)
        });
        if !told {
            now.fill(None);
        }
        Some((split, now))
    }

    /// A saved face boundary may split circular edges at vertices inside them that the current body
    /// no longer has: a circle was two halves once, so a slot through a ring left its inner and
    /// outer edge in three pieces each, which are one arc each now (#37119). Keep the sketch's
    /// pieces where they run head to tail over exactly the same arcs, so saved profiles can still
    /// name all of them. `None` when that does not account for every curve the link holds.
    fn keep_saved_arc_split(&self, id: &str, geom: &[LinkGeom]) -> Option<Vec<LinkGeom>> {
        let curves = self.link_curves(id);
        if curves.len() <= geom.len() || curves.len() > MAX_FAMILY {
            return None;
        }
        let saved_arcs: Vec<_> = curves
            .iter()
            .filter_map(|&index| {
                let CurveKind::Arc { c, a, b } = self.curves.get(index)?.kind else { return None };
                Some((self.point(c)?, self.point(a)?, self.point(b)?))
            })
            .collect();
        // The points between the saved pieces that cover the arc from `a` to `b` about `c`.
        let joins = |c: Vec2, a: Vec2, b: Vec2| -> Option<Vec<Vec2>> {
            let radius = c.dist(a);
            let tolerance = MERGE_TOL * (1.0 + radius);
            let on_circle = |p: Vec2| (p.dist(c) - radius).abs() <= tolerance;
            if !radius.is_finite() || radius <= tolerance || !on_circle(b) || a.dist(b) <= tolerance {
                return None;
            }
            let angle_from_start = |p: Vec2| ((p - c).angle() - (a - c).angle()).rem_euclid(TAU);
            let (sweep, slack) = (angle_from_start(b), tolerance / radius);
            let (mut at, mut reached, mut joins) = (a, 0.0, Vec::new());
            loop {
                let mut next = saved_arcs.iter().filter(|(center, start, _)| center.dist(c) <= tolerance && start.dist(at) <= tolerance);
                let (Some(&(_, _, end)), None) = (next.next(), next.next()) else { return None };
                if end.dist(b) <= tolerance {
                    return Some(joins);
                }
                // Every piece goes on toward `b`, so the walk ends.
                let angle = angle_from_start(end);
                if !on_circle(end) || angle <= reached + slack || angle + slack >= sweep {
                    return None;
                }
                joins.push(c + (end - c).normalized()? * radius);
                (at, reached) = (end, angle);
            }
        };
        let mut expanded = Vec::with_capacity(curves.len());
        for edge in geom {
            let LinkGeom::Arc { c, a, b } = *edge else {
                expanded.push(edge.clone());
                continue;
            };
            let mut from = a;
            for join in joins(c, a, b).unwrap_or_default() {
                expanded.push(LinkGeom::Arc { c, a: from, b: join });
                from = join;
            }
            expanded.push(LinkGeom::Arc { c, a: from, b });
        }
        (expanded.len() == curves.len()).then_some(expanded)
    }

    /// `geom` with each spline that runs between the ends of an arc link `id` holds, and stays
    /// on that arc within a thousandth of its radius, given back as that arc. A shelled wall's
    /// rim of more than half a turn is held by the kernel as a spline that only follows its
    /// circle to a few thousandths of a millimetre, and reads back as a spline: a sketch saved
    /// with the rim as an arc names that arc from outside the link (an offset's sources), and
    /// lost it on reopening (#21018). `None` when no spline is given back as an arc.
    fn saved_arcs(&self, id: &str, geom: &[LinkGeom]) -> Option<Vec<LinkGeom>> {
        let arcs: Vec<(Vec2, Vec2, Vec2)> = self
            .link_curves(id)
            .into_iter()
            .filter_map(|ci| match self.curves.get(ci)?.kind {
                CurveKind::Arc { c, a, b } => Some((self.point(c)?, self.point(a)?, self.point(b)?)),
                _ => None,
            })
            .collect();
        if arcs.is_empty() {
            return None;
        }
        let mut used = vec![false; arcs.len()];
        let mut changed = false;
        let mut out = geom.to_vec();
        for g in &mut out {
            let LinkGeom::Spline { pts, control, degree, periodic: false, nurbs } = &*g else { continue };
            let along = crate::curves::spline_polyline_mode(pts, *control, *degree, false, nurbs.as_ref());
            let (Some(&p0), Some(&p1)) = (along.first(), along.last()) else { continue };
            let found = arcs.iter().enumerate().find_map(|(k, &(c, a, b))| {
                let r = c.dist(a);
                let dev = 1e-3 * r;
                if used[k] || r <= 0.0 || !r.is_finite() || (c.dist(b) - r).abs() > dev {
                    return None;
                }
                // The spline's ends are the arc's, whichever way it runs.
                let (na, nb) = if p0.dist(a) <= dev && p1.dist(b) <= dev {
                    (p0, p1)
                } else if p0.dist(b) <= dev && p1.dist(a) <= dev {
                    (p1, p0)
                } else {
                    return None;
                };
                // Every point of it on the arc: at its radius, within its sweep.
                let start = (a - c).angle();
                let sweep = ((b - c).angle() - start).rem_euclid(TAU);
                let slack = dev / r;
                let on = |p: Vec2| {
                    let turn = ((p - c).angle() - start).rem_euclid(TAU);
                    (c.dist(p) - r).abs() <= dev && (turn <= sweep + slack || turn >= TAU - slack)
                };
                if !along.iter().all(|p| on(*p)) {
                    return None;
                }
                // About the point on the new ends' bisector nearest the old centre.
                let mid = na.lerp(nb, 0.5);
                let across = (nb - na).normalized()?.perp();
                Some((k, LinkGeom::Arc { c: mid + across * (c - mid).dot(across), a: na, b: nb }))
            });
            if let Some((k, arc)) = found {
                used[k] = true;
                *g = arc;
                changed = true;
            }
        }
        changed.then_some(out)
    }

    /// Replace a link's geometry with a newly resolved one. When the shape is the same (same
    /// curve kinds sharing the same points) the entities keep their ids and only move, so
    /// constraints and dimensions on them survive; otherwise the link is rebuilt, and the
    /// sketch's own curves and constraints on it move to the new entities that match the old
    /// ones (`rebuild_link`). Returns `true` when it was rebuilt.
    pub fn update_link(&mut self, id: &str, geom: &[LinkGeom]) -> Result<bool> {
        self.update_link_detail(id, geom).map(|u| u.rebuilt)
    }

    /// [`Sketch::update_link`], also reporting constraints removed by a rebuild.
    pub fn update_link_detail(&mut self, id: &str, geom: &[LinkGeom]) -> Result<LinkUpdate> {
        self.update_link_read_checked(id, geom, false, &[], FaceMatch::None, None, false).map(|(update, _)| update)
    }

    /// Record which model edge each curve of link `id` stands for: `names[i]` is the persistent
    /// name of the edge `geom[i]` was projected from, `geom` the geometry the link was just made
    /// or refreshed from. Only a link whose curves are `geom` one for one keeps them; any other
    /// keeps none (see [`Link::curve_edges`]).
    pub fn set_link_curve_edges(&mut self, id: &str, geom: &[LinkGeom], names: &[String]) {
        let one_for_one = self.link(id).is_some_and(|l| layout(geom, l.kind).is_ok_and(|lay| lay.curves.len() == geom.len() && lay.lone.is_empty()))
            && names.len() == geom.len()
            && self.link_curves(id).len() == geom.len();
        if let Some(link) = self.links.iter_mut().find(|l| l.id == id) {
            link.curve_edges = if one_for_one { names.to_vec() } else { Vec::new() };
        }
    }

    /// [`Sketch::update_link`] with `names`, the persistent name of the edge each piece of `geom`
    /// was projected from. When the link's curves were recorded with their edges' names
    /// ([`Link::curve_edges`]) and `geom` has the same names, each one exact and none twice, the
    /// fresh pieces are taken in the order of the link's curves: the same curve is the same edge,
    /// wherever the face moved and whatever order its edges came back in, and its points keep
    /// their ids as long as each stays on the same loop of the face (an outer rim is never taken
    /// for a hole) (#18711). Otherwise as [`Sketch::update_link`]. Either way the link records
    /// the names of the edges its curves stand for now, where it knows them.
    /// A unique whole edge also keeps its curve id across representation changes,
    /// when its endpoints certify the same extent and an unambiguous direction.
    pub fn update_link_named(&mut self, id: &str, geom: &[LinkGeom], names: &[String]) -> Result<bool> {
        self.update_link_named_detail(id, geom, names).map(|u| u.rebuilt)
    }

    /// [`Sketch::update_link_named`], also reporting constraints removed by a rebuild.
    pub fn update_link_named_detail(&mut self, id: &str, geom: &[LinkGeom], names: &[String]) -> Result<LinkUpdate> {
        self.update_link_named_pieces(id, geom, names, &[])
    }

    /// [`Sketch::update_link_named_detail`], with `pieces` saying which held curve of the link
    /// each of some pieces of `geom` is (held curve index in [`Sketch::link_curves`] order, piece
    /// index): the pieces a saved link holds one edge in, given back cut where it held them,
    /// share that edge's name, which alone cannot tell them apart.
    pub fn update_link_named_pieces(&mut self, id: &str, geom: &[LinkGeom], names: &[String], pieces: &[(usize, usize)]) -> Result<LinkUpdate> {
        self.update_link_from(id, geom, names, pieces, false)
    }

    /// [`Sketch::update_link_named_detail`] for a source picked on purpose to replace the link's
    /// old one. A face boundary that can't be told to be the old one is no reason to refuse the
    /// pick: the link is rebuilt on it, and the constraints that found no match are reported.
    pub fn relink(&mut self, id: &str, geom: &[LinkGeom], names: &[String]) -> Result<LinkUpdate> {
        self.update_link_from(id, geom, names, &[], true)
    }

    /// [`Sketch::update_link_named_pieces`]; with `picked`, [`Sketch::relink`].
    fn update_link_from(&mut self, id: &str, geom: &[LinkGeom], names: &[String], pieces: &[(usize, usize)], picked: bool) -> Result<LinkUpdate> {
        let before = self.curves_by_edge(id);
        let update = self.read_link_from(id, geom, names, pieces, picked)?;
        // An edge picked in place of the link's old one is another edge.
        let replaced = picked && self.link(id).is_some_and(|l| matches!(l.source, LinkSource::Edge { .. }));
        if update.rebuilt && !replaced {
            self.note_earlier_curves(id, &before);
        }
        Ok(update)
    }

    fn read_link_from(&mut self, id: &str, geom: &[LinkGeom], names: &[String], pieces: &[(usize, usize)], picked: bool) -> Result<LinkUpdate> {
        // An exact Edge link predates per-curve edge names. One curve on each
        // reading covers that link's entire named edge, just as a face's pieces do.
        let edge = self
            .link(id)
            .filter(|l| l.kind == LinkKind::Project && matches!(l.source, LinkSource::Edge { .. }))
            .and_then(|l| l.edge_name.clone())
            .filter(|_| geom.len() == 1 && self.link_curves(id).len() == 1);
        let names = if names.is_empty() { edge.as_ref().map(std::slice::from_ref).unwrap_or(names) } else { names };
        let unique = |v: &[String]| {
            let mut seen = std::collections::BTreeSet::new();
            !v.is_empty() && v.iter().all(|n| !n.is_empty() && seen.insert(n.as_str()))
        };
        let stored = self.link(id).map(|l| l.curve_edges.clone()).filter(|v| !v.is_empty()).unwrap_or_else(|| edge.iter().cloned().collect());
        let mut precomputed_lay: Option<Layout> = None;
        let by_name: Option<Vec<usize>> = if names.len() == geom.len() && stored.len() == geom.len() && self.link_curves(id).len() == stored.len() {
            if unique(&stored) && unique(names) {
                stored.iter().map(|n| names.iter().position(|m| m == n)).collect::<Option<Vec<usize>>>()
            } else if let Some((order, lay)) = self.order_by_partial_names(id, &stored, geom, names) {
                precomputed_lay = Some(lay);
                Some(order)
            } else {
                None
            }
        } else {
            None
        };
        // A section some of whose pieces share a face (a boss's two sides, a top face cut in two,
        // or a tilted cylinder's two splines) cannot be matched by unique name alone, but the
        // pieces of each face can still be paired with the held ones by their places about the
        // face's middle. When some paired piece moved out of its old place (`FaceMatch::Moved`),
        // any remaining pieces take the left-over slots and the face pairing overrides the
        // in-place/nearest-place matchers. When none moved (`FaceMatch::Paired`), the fast
        // in-place path still runs for unchanged topology, and the face pairs stand if a rebuild
        // is needed (such as a spline whose control-point count changed, #41430).
        let by_face: Option<(Vec<(usize, usize)>, Option<std::collections::BTreeSet<usize>>)> = (by_name.is_none()
            && self.link(id).is_some_and(|l| l.kind == LinkKind::Intersect)
            && names.len() == geom.len()
            && stored.len() == geom.len()
            && self.link_curves(id).len() == stored.len())
        .then(|| {
            let group = |v: &[String]| {
                let mut g: std::collections::BTreeMap<String, Vec<usize>> = std::collections::BTreeMap::new();
                for (i, n) in v.iter().enumerate().filter(|(_, n)| !n.is_empty()) {
                    g.entry(n.clone()).or_default().push(i);
                }
                g
            };
            let (held, fresh) = (group(&stored), group(names));
            let curves = self.link_curves(id);
            let mut pairs: Vec<(usize, usize)> = Vec::new();
            for (n, h) in &held {
                if let Some(f) = fresh.get(n).filter(|f| f.len() == h.len()) {
                    let held_spots: Option<Vec<Vec2>> = h.iter().map(|i| Some(self.curve_link_geom(*curves.get(*i)?)?.spot())).collect();
                    let fresh_spots: Option<Vec<Vec2>> = f.iter().map(|j| Some(geom.get(*j)?.spot())).collect();
                    let order = match (held_spots, fresh_spots) {
                        (Some(a), Some(b)) => pair_by_place(&a, &b),
                        _ => (0..f.len()).collect(),
                    };
                    pairs.extend(h.iter().copied().zip(order.iter().filter_map(|k| f.get(*k).copied())));
                }
            }
            // A section read face by face (exact) keeps each face's pieces at their indices while
            // they move along it, so a piece is also out of its old place when another fresh
            // piece lies nearer its held spot than the one its face gives it.
            let spots: Option<Vec<Vec2>> = geom.iter().map(LinkGeom::spot).map(Some).collect();
            let nearer_elsewhere = |&(i, j): &(usize, usize)| -> bool {
                let (Some(held), Some(spots)) = (curves.get(i).and_then(|c| self.curve_link_geom(*c)).map(|g| g.spot()), spots.as_ref()) else {
                    return false;
                };
                let Some(own) = spots.get(j).map(|s| s.dist(held)) else { return false };
                spots.iter().enumerate().any(|(k, s)| k != j && s.dist(held) < own - 1e-9)
            };
            let moved = pairs.iter().any(|(i, j)| i != j) || pairs.iter().any(nearer_elsewhere);
            let by_order = moved.then(|| {
                let (mut free_held, mut free_fresh): (Vec<usize>, Vec<usize>) = ((0..geom.len()).collect(), (0..geom.len()).collect());
                free_held.retain(|i| !pairs.iter().any(|(h, _)| h == i));
                free_fresh.retain(|j| !pairs.iter().any(|(_, f)| f == j));
                let by_order = free_held.iter().copied().collect();
                pairs.extend(free_held.into_iter().zip(free_fresh));
                by_order
            });
            pairs.sort_unstable();
            (!pairs.is_empty()).then_some((pairs, by_order))
        })
        .flatten();
        let (geom, names): (Vec<LinkGeom>, Vec<String>) = match &by_name {
            Some(order) => order.iter().filter_map(|j| Some((geom.get(*j)?.clone(), names.get(*j)?.clone()))).unzip(),
            None => (geom.to_vec(), names.to_vec()),
        };
        // A missing or split neighbour does not erase another edge's identity.
        // Only a name occurring once in each reading covers one whole edge.
        let indices = |names: &[String]| {
            let mut map = std::collections::BTreeMap::new();
            for (i, name) in names.iter().enumerate().filter(|(_, n)| !n.is_empty()) {
                map.entry(name.clone()).and_modify(|index| *index = None).or_insert(Some(i));
            }
            map
        };
        let mut identities = if stored.len() == self.link_curves(id).len() && names.len() == geom.len() {
            let (old, fresh) = (indices(&stored), indices(&names));
            old.iter().filter_map(|(name, i)| Some(((*i)?, fresh.get(name).copied().flatten()?))).collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        // The cut pieces of one held edge are known by place along it (only when `geom` was not
        // reordered by name, which keeps the given piece indices).
        if by_name.is_none() {
            let held = self.link_curves(id).len();
            for &(old, fresh) in pieces {
                if old < held && fresh < geom.len() && !identities.iter().any(|(o, f)| *o == old || *f == fresh) {
                    identities.push((old, fresh));
                }
            }
        }
        let face_match = match &by_face {
            Some((pairs, Some(by_order))) => {
                identities.clone_from(pairs);
                FaceMatch::Moved(by_order)
            }
            Some((pairs, None)) => {
                // (the cut pieces of a held edge stay beside the pairs)
                identities.retain(|(i, j)| !pairs.iter().any(|(h, f)| h == i || f == j));
                identities.extend(pairs);
                identities.sort_unstable();
                FaceMatch::Paired
            }
            None => FaceMatch::None,
        };
        let (update, read) = self.update_link_read_checked(id, &geom, by_name.is_some(), &identities, face_match, precomputed_lay, picked)?;
        let edges: Vec<String> = match read {
            Some(read) if names.len() == geom.len() => read.iter().filter_map(|j| names.get(*j).cloned()).collect(),
            _ => Vec::new(),
        };
        let keep = edges.len() == self.link_curves(id).len();
        if let Some(link) = self.links.iter_mut().find(|l| l.id == id) {
            link.curve_edges = if keep { edges } else { Vec::new() };
        }
        Ok(update)
    }

    /// Link `id` made again from `geom`, a fresh reading of its source, with new points and
    /// curves: for a reading [`Sketch::update_link_named`] cannot match to the held one, when
    /// nothing in the sketch holds the link's entities (no constraint names them, no curve of the
    /// sketch's own ends on them, no text runs along one, none was made construction, and the
    /// sketch has no pattern, group, offset or 3D constraint that could), so nothing is lost. `names` as there. `Err` when something may hold
    /// them, or for a face boundary whose loops cross; the sketch is then as it was.
    pub fn renew_unheld_link(&mut self, id: &str, geom: &[LinkGeom], names: &[String]) -> Result<LinkUpdate> {
        let Some(link) = self.link(id) else {
            return Err(SketchError::Unknown(id.into()));
        };
        let closed = closed_boundary(link) && link.omit_edges.is_empty();
        let kind = link.kind;
        let points = self.link_points(id);
        let curves = self.link_curves(id);
        let held = !self.patterns.is_empty()
            || !self.groups.is_empty()
            || !self.offsets.is_empty()
            || !self.freeform_offsets.is_empty()
            || !self.freeform_chain_offsets.is_empty()
            || !self.wire_constraints.is_empty()
            || self.curves.iter().filter(|c| c.link.as_deref() != Some(id)).any(|c| c.kind.point_ids().iter().any(|p| points.contains(p)))
            // A curve made construction keeps that choice only through a matched rebuild.
            || curves.iter().any(|c| self.curves.get(*c).is_some_and(|c| c.construction))
            // A text laid along one of them would lose its path.
            || self.links.iter().any(|other| {
                matches!(&other.source, LinkSource::Text { style, .. }
                    if style.path.as_ref().is_some_and(|path| curves.iter().any(|c| self.curves.get(*c).is_some_and(|c| &c.id == path))))
            })
            || self.constraints.iter().any(|k| {
                let (ps, cs) = k.kind.indices();
                ps.iter().any(|p| points.contains(p)) || cs.iter().any(|c| curves.contains(c))
            });
        if held {
            return Err(SketchError::Invalid("the projection's curves are held by the sketch; last geometry retained".into()));
        }
        let lay = layout(geom, kind)?;
        if closed && lay.lone.is_empty() && !flat(&lay.curves, &lay.pts) && !loops::valid(&lay.curves, &lay.pts) {
            return Err(SketchError::Invalid("projected face boundaries cross, touch or have ambiguous topology; last geometry retained".into()));
        }
        let before = self.curves_by_edge(id);
        self.rebuild_link(id, &lay, &points, &curves, None, &[], false, None)?;
        self.set_link_curve_edges(id, geom, names);
        self.note_earlier_curves(id, &before);
        self.set_link_lost(id, false);
        Ok(LinkUpdate { rebuilt: true, dropped: Vec::new() })
    }

    /// When a link's `curve_edges` has unique persistent names for some edges and empty names for
    /// the rest (#29086), match the named edges by name and resolve the remaining unnamed edges
    /// unambiguously by endpoint adjacency to matched curves (propagated to fixed point) and exact
    /// unchanged geometry for isolated curves. Returns `(order, reordered_layout)` reusing the
    /// single welded point graph built from the caller's original order, or `None` if any named
    /// edge is duplicated or missing, or if any unnamed edge cannot be uniquely identified.
    fn order_by_partial_names(&self, id: &str, stored: &[String], geom: &[LinkGeom], names: &[String]) -> Option<(Vec<usize>, Layout)> {
        let n = geom.len();
        if n == 0 || n > 512 || stored.len() != n || names.len() != n {
            return None;
        }
        let kind = self.link(id)?.kind;
        let curves = self.link_curves(id);
        let points = self.link_points(id);
        if curves.len() != n {
            return None;
        }
        // Every non-empty name must be unique on each side and present on both sides.
        let mut old_by_name = std::collections::BTreeMap::new();
        for (i, name) in stored.iter().enumerate() {
            if !name.is_empty() && old_by_name.insert(name.as_str(), i).is_some() {
                return None;
            }
        }
        let mut fresh_by_name = std::collections::BTreeMap::new();
        for (j, name) in names.iter().enumerate() {
            if !name.is_empty() && fresh_by_name.insert(name.as_str(), j).is_some() {
                return None;
            }
        }
        if old_by_name.is_empty() || old_by_name.len() != fresh_by_name.len() {
            return None;
        }
        let mut order: Vec<Option<usize>> = vec![None; n];
        let mut used_fresh = vec![false; n];
        for (name, old_i) in &old_by_name {
            let &fresh_j = fresh_by_name.get(name)?;
            *order.get_mut(*old_i)? = Some(fresh_j);
            *used_fresh.get_mut(fresh_j)? = true;
        }
        let fresh_lay = layout(geom, kind).ok()?;
        if fresh_lay.curves.len() != n || !fresh_lay.lone.is_empty() {
            return None;
        }
        // Keep the first index of each point, matching `Iterator::position`.
        let mut point_index = std::collections::BTreeMap::new();
        for (i, p) in points.iter().enumerate() {
            point_index.entry(*p).or_insert(i);
        }
        let local = |p: usize| point_index.get(&p).copied();
        let cur: Vec<LCurve> = curves
            .iter()
            .map(|ci| match self.curves.get(*ci).map(|c| &c.kind) {
                Some(CurveKind::Line { a, b }) => Some(LCurve::Line(local(*a)?, local(*b)?)),
                Some(CurveKind::Circle { c, r }) => Some(LCurve::Circle(local(*c)?, *r)),
                Some(CurveKind::Arc { c, a, b }) => Some(LCurve::Arc(local(*c)?, local(*a)?, local(*b)?)),
                Some(CurveKind::Conic { a, b, apex, rho }) => Some(LCurve::Conic(local(*a)?, local(*b)?, local(*apex)?, *rho)),
                Some(CurveKind::Ellipse { c, m, r }) => Some(LCurve::Ellipse(local(*c)?, local(*m)?, *r)),
                Some(CurveKind::Spline { pts, control, degree, periodic, nurbs, handles }) if handles.is_empty() => {
                    let (a, b) = (local(*pts.first()?)?, local(*pts.last()?)?);
                    let inner: Vec<usize> =
                        pts.get(1..pts.len().saturating_sub(1)).unwrap_or_default().iter().map(|q| local(*q)).collect::<Option<_>>()?;
                    let f = inner.first().copied().unwrap_or(0);
                    if inner.iter().enumerate().any(|(k, x)| *x != f + k) {
                        return None;
                    }
                    Some(LCurve::Spline(a, b, f, inner.len(), *control, *degree, *periodic, nurbs.clone()))
                }
                _ => None,
            })
            .collect::<Option<Vec<_>>>()?;

        // Pass A: match unnamed curves uniquely by endpoint adjacency to already-matched curves.
        // An `Arc` is always CCW from start to end, so its start (0) and end (1) vertices are
        // orientation-invariant and distinguish two unnamed end-arcs bridging the same pair of
        // named concentric arcs; lines, conics and splines use an undirected end role (2).
        // Build endpoint-to-incident-curves indices once so each round only inspects incident edges.
        let old_ends: Vec<Option<[usize; 2]>> = cur.iter().map(boundary_ends).collect();
        let fresh_ends: Vec<Option<[usize; 2]>> = fresh_lay.curves.iter().map(boundary_ends).collect();
        let build_incidence = |ends: &[Option<[usize; 2]>], curves_list: &[LCurve]| -> std::collections::BTreeMap<usize, Vec<(usize, u8)>> {
            let mut inc: std::collections::BTreeMap<usize, Vec<(usize, u8)>> = std::collections::BTreeMap::new();
            for (k, e) in ends.iter().enumerate() {
                let Some([a, b]) = *e else { continue };
                let oriented = curves_list.get(k).is_some_and(|c| matches!(c, LCurve::Arc(..)));
                inc.entry(a).or_default().push((k, if oriented { 0 } else { 2 }));
                if b != a {
                    inc.entry(b).or_default().push((k, if oriented { 1 } else { 2 }));
                }
            }
            inc
        };
        let old_inc = build_incidence(&old_ends, &cur);
        let fresh_inc = build_incidence(&fresh_ends, &fresh_lay.curves);
        let mut inv_fresh: Vec<Option<usize>> = vec![None; n];
        for (old_i, slot) in order.iter().enumerate() {
            if let Some(fresh_j) = *slot
                && let Some(back) = inv_fresh.get_mut(fresh_j)
            {
                *back = Some(old_i);
            }
        }
        let sig_of = |ends: &[Option<[usize; 2]>],
                      inc: &std::collections::BTreeMap<usize, Vec<(usize, u8)>>,
                      idx: usize,
                      matched_id: &dyn Fn(usize) -> Option<usize>|
         -> Option<[Vec<(usize, u8)>; 2]> {
            let [e0, e1] = (*ends.get(idx)?)?;
            let at = |p: usize| -> Vec<(usize, u8)> {
                let mut v: Vec<(usize, u8)> =
                    inc.get(&p).into_iter().flatten().filter(|(k, _)| *k != idx).filter_map(|&(k, role)| Some((matched_id(k)?, role))).collect();
                v.sort_unstable();
                v
            };
            let (a, b) = (at(e0), at(e1));
            if a.is_empty() && b.is_empty() {
                return None;
            }
            Some(if a <= b { [a, b] } else { [b, a] })
        };
        loop {
            let mut fresh_buckets: std::collections::BTreeMap<(u8, [Vec<(usize, u8)>; 2]), Vec<usize>> = std::collections::BTreeMap::new();
            for j in 0..n {
                if used_fresh.get(j).copied().unwrap_or(true) {
                    continue;
                }
                if let (Some(fc), Some(sig)) = (fresh_lay.curves.get(j), sig_of(&fresh_ends, &fresh_inc, j, &|k| inv_fresh.get(k).copied().flatten()))
                {
                    fresh_buckets.entry((shape_tag(fc), sig)).or_default().push(j);
                }
            }
            let mut proposals: Vec<(usize, usize)> = Vec::new();
            let mut fresh_counts: std::collections::BTreeMap<usize, usize> = std::collections::BTreeMap::new();
            for (old_i, slot) in order.iter().enumerate() {
                if slot.is_some() {
                    continue;
                }
                let Some(sig) = sig_of(&old_ends, &old_inc, old_i, &|k| order.get(k).copied().flatten().map(|_| k)) else {
                    continue;
                };
                let Some(old_c) = cur.get(old_i) else { continue };
                if let Some(candidates) = fresh_buckets.get(&(shape_tag(old_c), sig))
                    && let [j] = candidates.as_slice()
                {
                    proposals.push((old_i, *j));
                    *fresh_counts.entry(*j).or_default() += 1;
                }
            }
            let mut progress = false;
            for (old_i, fresh_j) in proposals {
                if fresh_counts.get(&fresh_j).copied().unwrap_or(0) == 1
                    && let (Some(slot), Some(used), Some(back)) = (order.get_mut(old_i), used_fresh.get_mut(fresh_j), inv_fresh.get_mut(fresh_j))
                {
                    *slot = Some(fresh_j);
                    *used = true;
                    *back = Some(old_i);
                    progress = true;
                }
            }
            if !progress {
                break;
            }
        }

        // Pass B: match any remaining isolated unnamed curves by exact unscaled unchanged geometry.
        if order.iter().any(Option::is_none) {
            let pos = |pi: usize| self.points.get(pi).map(|p| p.pos);
            let old_geom: Vec<(LCurve, Vec<Vec2>)> = cur
                .iter()
                .map(|c| {
                    curve_points(c).into_iter().map(|li| points.get(li).and_then(|pi| pos(*pi))).collect::<Option<Vec<_>>>().map(|ps| (c.clone(), ps))
                })
                .collect::<Option<Vec<_>>>()?;
            let fresh_geom: Vec<(LCurve, Vec<Vec2>)> = fresh_lay
                .curves
                .iter()
                .map(|c| curve_points(c).into_iter().map(|li| fresh_lay.pts.get(li).copied()).collect::<Option<Vec<_>>>().map(|ps| (c.clone(), ps)))
                .collect::<Option<Vec<_>>>()?;
            let mut proposals: Vec<(usize, usize)> = Vec::new();
            let mut fresh_counts: std::collections::BTreeMap<usize, usize> = std::collections::BTreeMap::new();
            for (old_i, slot) in order.iter().enumerate() {
                if slot.is_some() {
                    continue;
                }
                let Some(og) = old_geom.get(old_i) else { continue };
                let mut matches =
                    (0..n).filter(|&j| !used_fresh.get(j).copied().unwrap_or(true) && fresh_geom.get(j).is_some_and(|fg| exact_curve(og, fg)));
                if let (Some(j), None) = (matches.next(), matches.next()) {
                    proposals.push((old_i, j));
                    *fresh_counts.entry(j).or_default() += 1;
                }
            }
            for (old_i, fresh_j) in proposals {
                if fresh_counts.get(&fresh_j).copied().unwrap_or(0) == 1
                    && let (Some(slot), Some(used)) = (order.get_mut(old_i), used_fresh.get_mut(fresh_j))
                {
                    *slot = Some(fresh_j);
                    *used = true;
                }
            }
        }

        let resolved: Vec<usize> = order.into_iter().collect::<Option<Vec<_>>>()?;
        let reordered_curves: Vec<LCurve> = resolved.iter().map(|&j| fresh_lay.curves.get(j).cloned()).collect::<Option<Vec<_>>>()?;
        let reordered_lay = Layout { pts: fresh_lay.pts, curves: reordered_curves, lone: fresh_lay.lone };
        Some((resolved, reordered_lay))
    }

    /// [`Sketch::update_link`], and for each curve of the link after it (in [`Sketch::link_curves`]
    /// order), the piece of `geom` it stands for, where that is known (the link's curves are
    /// `geom` one for one). `in_name_order`: `geom` was put in the order of the link's curves by
    /// their edges' names ([`Sketch::update_link_named`]). `picked`: `geom` is a new source picked
    /// on purpose, so a boundary that can't be matched is rebuilt, not refused ([`Sketch::relink`]).
    fn update_link_read_checked(
        &mut self,
        id: &str,
        geom: &[LinkGeom],
        in_name_order: bool,
        identities: &[(usize, usize)],
        face_match: FaceMatch<'_>,
        precomputed_lay: Option<Layout>,
        picked: bool,
    ) -> Result<(LinkUpdate, Option<Vec<usize>>)> {
        // A closed group's replacement outline and captured frame are one edit, including
        // same-shape updates that keep their IDs and bypass rebuild_link's transaction.
        let saved = self.is_closed_group_text_link(id).then(|| self.clone());
        let result = self.update_link_read(id, geom, in_name_order, identities, face_match, precomputed_lay, picked);
        let result = result.and_then(|updated| {
            if saved.is_some() && !updated.0.rebuilt && !self.try_recapture_group_text(id) {
                return Err(SketchError::Invalid("updated text cannot be captured by its group".into()));
            }
            Ok(updated)
        });
        if result.is_err()
            && let Some(saved) = saved
        {
            *self = saved;
        }
        result
    }

    fn update_link_read(
        &mut self,
        id: &str,
        geom: &[LinkGeom],
        in_name_order: bool,
        identities: &[(usize, usize)],
        face_match: FaceMatch<'_>,
        precomputed_lay: Option<Layout>,
        picked: bool,
    ) -> Result<(LinkUpdate, Option<Vec<usize>>)> {
        let Some(kind) = self.link(id).map(|l| l.kind) else {
            return Err(SketchError::Unknown(id.into()));
        };
        let pieces = geom.len();
        let partition = self.saved_circle_partition(id, geom);
        let geom = partition.as_deref().unwrap_or(geom);
        let (halves, halves_now) = self.saved_halves(id, geom).unzip();
        let geom = halves.as_deref().unwrap_or(geom);
        // Beside a hole kept as its halves, the other edges may have been saved in pieces too (#38882).
        let split = if identities.is_empty()
            && self.link(id).is_some_and(|link| {
                link.kind == LinkKind::Project
                    && matches!(link.source, LinkSource::Face { .. })
                    && link.omit_edges.is_empty()
                    && link.curve_edges.is_empty()
            }) {
            self.keep_saved_arc_split(id, geom)
        } else {
            None
        };
        let geom = split.as_deref().unwrap_or(geom);
        let arcs = self.saved_arcs(id, geom);
        let geom = arcs.as_deref().unwrap_or(geom);
        let lay = match precomputed_lay.filter(|_| halves.is_none() && split.is_none() && arcs.is_none()) {
            Some(lay) => lay,
            None => layout(geom, kind)?,
        };
        // Each curve of the layout is the piece of `geom` of the same index.
        let one_for_one = partition.is_none() && split.is_none() && halves.is_none() && lay.curves.len() == pieces && lay.lone.is_empty();
        // The halves given back are told among them the same way.
        let halves_now = halves_now.filter(|_| split.is_none() && arcs.is_none() && lay.curves.len() == geom.len());
        let read = |map: Vec<usize>| one_for_one.then_some(map);
        let in_order = || read((0..lay.curves.len()).collect());
        // A projected face boundary is a closed loop: crossings make its identity ambiguous,
        // and the link keeps the geometry it had. Loops touching at a shared vertex or a point of
        // tangency do not (`loops::valid`). A face taken with
        // `Intersect` is a section: an open chain, which no closed boundary describes. One with
        // members deleted on purpose (`omit_edges`) is open, and is matched like any other geometry.
        if self.link(id).is_some_and(|l| closed_boundary(l) && l.omit_edges.is_empty())
            && lay.lone.is_empty()
            && lay.curves.len() <= 512
            && lay.pts.len() <= 512
            && lay.curves.iter().all(|c| matches!(c, LCurve::Line(..) | LCurve::Arc(..) | LCurve::Circle(..)))
            && !flat(&lay.curves, &lay.pts)
            && !loops::valid(&lay.curves, &lay.pts)
        {
            self.set_link_lost(id, true);
            return Err(SketchError::Invalid("projected face boundaries cross, touch or have ambiguous topology; last geometry retained: pick the face again to update the projection".into()));
        }
        let curves = self.link_curves(id);
        let points = self.link_points(id);
        // Current layout of the link, in the same terms. `link_points` is in increasing index
        // order without repeats, so a binary search finds the place a scan would.
        let local = |p: usize| points.binary_search(&p).ok();
        let cur: Option<Vec<LCurve>> = curves
            .iter()
            .map(|ci| match self.curves.get(*ci).map(|c| &c.kind) {
                Some(CurveKind::Line { a, b }) => Some(LCurve::Line(local(*a)?, local(*b)?)),
                Some(CurveKind::Circle { c, r }) => Some(LCurve::Circle(local(*c)?, *r)),
                Some(CurveKind::Arc { c, a, b }) => Some(LCurve::Arc(local(*c)?, local(*a)?, local(*b)?)),
                Some(CurveKind::Conic { a, b, apex, rho }) => Some(LCurve::Conic(local(*a)?, local(*b)?, local(*apex)?, *rho)),
                Some(CurveKind::Ellipse { c, m, r }) => Some(LCurve::Ellipse(local(*c)?, local(*m)?, *r)),
                Some(CurveKind::Spline { pts, control, degree, periodic, nurbs, handles }) if handles.is_empty() => {
                    let (a, b) = (local(*pts.first()?)?, local(*pts.last()?)?);
                    let inner: Vec<usize> =
                        pts.get(1..pts.len().saturating_sub(1)).unwrap_or_default().iter().map(|q| local(*q)).collect::<Option<_>>()?;
                    let f = inner.first().copied().unwrap_or(0);
                    // Interior points were made one after another.
                    if inner.iter().enumerate().any(|(k, x)| *x != f + k) {
                        return None;
                    }
                    Some(LCurve::Spline(a, b, f, inner.len(), *control, *degree, *periodic, nurbs.clone()))
                }
                _ => None,
            })
            .collect();
        // The new layout numbers points in first-use order (see `first_use_order`).
        let (order, place) = first_use_order(&lay);
        let renum = |i: usize| place.get(&i).copied().unwrap_or(usize::MAX);
        let new: Vec<LCurve> = lay
            .curves
            .iter()
            .map(|c| match *c {
                LCurve::Line(a, b) => LCurve::Line(renum(a), renum(b)),
                LCurve::Circle(c, r) => LCurve::Circle(renum(c), r),
                LCurve::Arc(c, a, b) => LCurve::Arc(renum(c), renum(a), renum(b)),
                LCurve::Conic(a, b, x, r) => LCurve::Conic(renum(a), renum(b), renum(x), r),
                LCurve::Ellipse(c, m, r) => LCurve::Ellipse(renum(c), renum(m), r),
                LCurve::Spline(a, b, f, n, ct, d, periodic, ref k) => LCurve::Spline(renum(a), renum(b), renum(f), n, ct, d, periodic, k.clone()),
            })
            .collect();
        let same = match &cur {
            Some(cur) => {
                cur.len() == new.len()
                    && order.len() == points.len()
                    && cur.iter().zip(&new).all(|(a, b)| {
                        same_shape(a, b)
                            && match (a, b) {
                                (LCurve::Line(a0, a1), LCurve::Line(b0, b1)) => a0 == b0 && a1 == b1,
                                (LCurve::Circle(a0, _), LCurve::Circle(b0, _)) => a0 == b0,
                                (LCurve::Arc(a0, a1, a2), LCurve::Arc(b0, b1, b2)) => a0 == b0 && a1 == b1 && a2 == b2,
                                (LCurve::Conic(a0, a1, a2, _), LCurve::Conic(b0, b1, b2, _)) => a0 == b0 && a1 == b1 && a2 == b2,
                                (LCurve::Ellipse(a0, a1, _), LCurve::Ellipse(b0, b1, _)) => a0 == b0 && a1 == b1,
                                (LCurve::Spline(a0, a1, a2, a3, a4, a5, a6, a7), LCurve::Spline(b0, b1, b2, b3, b4, b5, b6, b7)) => {
                                    a0 == b0
                                        && a1 == b1
                                        && (a2 == b2 || *a3 == 0)
                                        && a3 == b3
                                        && a4 == b4
                                        && a5 == b5
                                        && a6 == b6
                                        && a7.is_some() == b7.is_some()
                                }
                                _ => false,
                            }
                    })
            }
            None => false,
        };
        // Pieces that exact face names pair with others than the ones in the same place are not
        // the same entities read again: they are taken to their faces' curves by the rebuild.
        let same = same && !(face_match.moved() && one_for_one);
        if let Some(l) = self.links.iter_mut().find(|l| l.id == id) {
            l.lost = false;
        }
        // Which fresh curve each held curve is, when the reading is the same geometry curve for
        // curve: the pieces of a face's edge can be numbered afresh (#22919: 0.49.1 numbers a
        // cut rim's pieces by their exact centroids), so the names may call the held curves by
        // each other's names while the curves are where they were. Their places decide then.
        let mut geometric: Option<Vec<usize>> = None;
        // The same geometry walked in another order or direction (e.g. a face loop re-read after
        // a rollback) is not a change: keep the entities, and the constraints on them.
        if let Some(cur) = &cur {
            let pos = |pi: usize| self.points.get(pi).map(|p| p.pos);
            let old: Option<Vec<(LCurve, Vec<Vec2>)>> = cur
                .iter()
                .map(|c| {
                    curve_points(c).into_iter().map(|li| points.get(li).and_then(|pi| pos(*pi))).collect::<Option<Vec<_>>>().map(|ps| (c.clone(), ps))
                })
                .collect();
            let fresh: Option<Vec<(LCurve, Vec<Vec2>)>> = lay
                .curves
                .iter()
                .map(|c| curve_points(c).into_iter().map(|li| lay.pts.get(li).copied()).collect::<Option<Vec<_>>>().map(|ps| (c.clone(), ps)))
                .collect();
            let lone_old: Vec<Vec2> = points.iter().filter_map(|pi| pos(*pi)).collect();
            if let (Some(old), Some(fresh)) = (&old, &fresh)
                && lay.lone.is_empty()
            {
                geometric = same_geometry_map(old, fresh);
            }
            if let (Some(old), Some(fresh)) = (old, fresh)
                && lay.lone.is_empty()
                && lone_old.len() == points.len()
                && (points.len() == lay.pts.len() && geometric.is_some() || only_stations_gone(&old, &fresh))
            {
                // Read with the same curves in the same order, each point where it was: the
                // fresh reading is the same entities where the model puts them now, which a
                // saved projection fitted near its curve (#12920: a hole's rim 1.3e-6 off) takes.
                if same && points.len() == lay.pts.len() && points.len() == order.len() {
                    let fresh_pos: Option<Vec<Vec2>> = order.iter().map(|li| lay.pts.get(*li).copied()).collect();
                    if let Some(fresh_pos) = fresh_pos
                        && points.iter().zip(&fresh_pos).all(|(pi, q)| self.points.get(*pi).is_some_and(|p| near_point(p.pos, *q)))
                    {
                        // A face whose loops meet at a corner has coincident duplicate edges and
                        // vertices in the model there, and what a later feature makes of them
                        // depends on coordinates well below any tolerance (#15049). Such a link
                        // was never moved by a re-read before the corner was accepted (#20621),
                        // so a re-read that agrees to within one point's merge distance leaves
                        // its points as saved. Radii and conic shapes still follow the face.
                        let keep_points = loops::meets_at_corner(&lay.curves, lay.pts.len())
                            && points.iter().zip(&fresh_pos).all(|(pi, q)| self.points.get(*pi).is_some_and(|p| p.pos.dist(*q) <= MERGE_TOL));
                        if !keep_points {
                            for (pi, q) in points.iter().zip(fresh_pos) {
                                if let Some(p) = self.points.get_mut(*pi) {
                                    p.pos = q;
                                }
                            }
                        }
                        for (ci, c) in curves.iter().zip(&lay.curves) {
                            match (self.curves.get_mut(*ci).map(|c| &mut c.kind), c) {
                                (Some(CurveKind::Circle { r, .. }), LCurve::Circle(_, value))
                                | (Some(CurveKind::Ellipse { r, .. }), LCurve::Ellipse(.., value)) => *r = *value,
                                (Some(CurveKind::Conic { rho, .. }), LCurve::Conic(.., value)) => *rho = *value,
                                // A spline read again takes its fresh knots and weights, as its
                                // points take their fresh places.
                                (Some(CurveKind::Spline { nurbs, .. }), LCurve::Spline(.., value)) => nurbs.clone_from(value),
                                _ => {}
                            }
                        }
                    }
                }
                return Ok((LinkUpdate { rebuilt: false, dropped: Vec::new() }, if same { in_order() } else { geometric.clone().and_then(read) }));
            }
        }
        // A resized face can enumerate the same boundary in another order. Match the
        // shared-point graph in normalized sketch space before discarding its identity.
        // Large links skip the quadratic loop matcher. The sharing graph must still agree,
        // and the kernel must witness a unique nearby point for every ordered point. This
        // establishes identity only: the changed coordinates are applied below.
        let mut same_order_agrees = if same && (points.len() > 512 || curves.len() > 512) && self.link(id).is_some_and(closed_boundary) {
            let parameters_agree = cur.as_ref().is_some_and(|cur| {
                cur.iter().zip(&new).all(|(a, b)| match (a, b) {
                    (LCurve::Circle(_, a), LCurve::Circle(_, b))
                    | (LCurve::Conic(.., a), LCurve::Conic(.., b))
                    | (LCurve::Ellipse(.., a), LCurve::Ellipse(.., b)) => a == b,
                    _ => true,
                })
            });
            let old: Option<Vec<Vec2>> = points.iter().map(|i| self.point(*i)).collect();
            let fresh: Option<Vec<Vec2>> = order.iter().map(|i| lay.pts.get(*i).copied()).collect();
            parameters_agree
                && old
                    .zip(fresh)
                    .is_some_and(|(old, fresh)| solidcraft_kernel::curves::ordered_nearby_points(&old, &fresh, 1e-6, 4_000_000).unwrap_or(false))
        } else {
            false
        };
        let mut ambiguous = false;
        if let Some(cur) = &cur
            && points.len() == lay.pts.len()
            && cur.len() == lay.curves.len()
            && points.len() <= 512
            && cur.len() <= 512
        {
            let old: Vec<Vec2> = points.iter().filter_map(|i| self.point(*i)).collect();
            let normalized = |ps: &[Vec2]| -> Vec<Vec2> {
                let b: Aabb2 = ps.iter().copied().collect();
                ps.iter().map(|p| b.relative(*p)).collect()
            };
            let loop_roles_required = self.link(id).is_some_and(|l| closed_boundary(l) && l.omit_edges.is_empty())
                && cur.iter().chain(&lay.curves).all(|c| matches!(c, LCurve::Line(..) | LCurve::Arc(..) | LCurve::Circle(..)))
                && lay.lone.is_empty()
                && !flat(cur, &old)
                && !flat(&lay.curves, &lay.pts);
            // Which fresh curve each held one is: by the names of their edges, or as the halves of a
            // hole found again.
            let now = if in_name_order && one_for_one { (0..cur.len()).map(Some).collect() } else { halves_now.unwrap_or_default() };
            let loop_roles = loop_roles_required.then(|| loops::roles(cur, &old, &lay.curves, &lay.pts, &now)).flatten();
            ambiguous = loop_roles_required && loop_roles.is_none();
            if ambiguous && !picked {
                self.set_link_lost(id, true);
                return Err(SketchError::Invalid(
                    "projected face boundary identity is ambiguous; last geometry retained: pick the face again to update the projection".into(),
                ));
            }
            // Put in the order of the link's curves by the names of their edges, the same reading
            // is the same edges: each point is where the same edges meet wherever they went, so it
            // need only be on the same loops (#18711). Check this before geometric proximity
            // matching so a rotated named rectangle cannot map each corner onto its opposite edge.
            let named_order_agrees = in_name_order
                && one_for_one
                && same
                && loop_roles.as_ref().is_some_and(|roles| {
                    (0..points.len())
                        .all(|k| order.get(k).is_some_and(|fresh| roles.old.get(k).is_some_and(|old| roles.fresh.get(*fresh) == Some(old))))
                });
            if named_order_agrees {
                same_order_agrees = true;
            } else if in_name_order
                && one_for_one
                && let Some(mapping) = named_point_map(cur, &old, &lay.curves, &lay.pts)
                && loop_roles.as_ref().is_none_or(|roles| {
                    (0..points.len())
                        .all(|k| mapping.get(k).is_some_and(|fresh| roles.old.get(k).is_some_and(|old| roles.fresh.get(*fresh) == Some(old))))
                })
            {
                for (pi, li) in points.iter().zip(mapping) {
                    if let (Some(p), Some(q)) = (self.points.get_mut(*pi), lay.pts.get(li)) {
                        p.pos = *q;
                    }
                }
                for (ci, c) in curves.iter().zip(&lay.curves) {
                    if let (Some(Curve { kind: CurveKind::Circle { r, .. }, .. }), LCurve::Circle(_, value)) = (self.curves.get_mut(*ci), c) {
                        *r = *value;
                    }
                    if let (Some(Curve { kind: CurveKind::Conic { rho, .. }, .. }), LCurve::Conic(.., value)) = (self.curves.get_mut(*ci), c) {
                        *rho = *value;
                    }
                    if let (Some(Curve { kind: CurveKind::Ellipse { r, .. }, .. }), LCurve::Ellipse(.., value)) = (self.curves.get_mut(*ci), c) {
                        *r = *value;
                    }
                    if let (
                        Some(Curve { kind: CurveKind::Spline { control, degree, periodic, nurbs, .. }, .. }),
                        LCurve::Spline(_, _, _, _, ct, d, closed, value),
                    ) = (self.curves.get_mut(*ci), c)
                    {
                        *control = *ct;
                        *degree = *d;
                        *periodic = *closed;
                        nurbs.clone_from(value);
                    }
                }
                return Ok((LinkUpdate { rebuilt: false, dropped: Vec::new() }, in_order()));
            } else if !ambiguous {
                let (a, b) = match &loop_roles {
                    Some(roles) => (roles.old_normal.clone(), roles.fresh_normal.clone()),
                    None => (normalized(&old), normalized(&lay.pts)),
                };
                let (old_roles, fresh_roles) = (point_roles(cur, old.len()), point_roles(&lay.curves, lay.pts.len()));
                // The fresh point an old one clearly is: the nearest of its role on its loop.
                let nearest = |old_i: usize| -> Option<usize> {
                    let p = a.get(old_i)?;
                    let mut candidates: Vec<(usize, f64)> = b
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| {
                            old_roles.get(old_i) == fresh_roles.get(*i)
                                && loop_roles.as_ref().is_none_or(|roles| {
                                    roles.old.get(old_i) == roles.fresh.get(*i)
                                        && roles.old_lines.get(old_i).zip(roles.fresh_lines.get(*i)).is_some_and(|(a, b)| loops::same_lines(a, b))
                                })
                        })
                        .map(|(i, q)| (i, p.dist(*q)))
                        .collect();
                    candidates.sort_by(|x, y| x.1.total_cmp(&y.1));
                    let (i, d) = *candidates.first()?;
                    (d < 0.1 && candidates.get(1).is_none_or(|(_, second)| d < *second * 0.5)).then_some(i)
                };
                let mut mapping: Vec<usize> = Vec::new();
                for old_i in 0..a.len() {
                    match nearest(old_i).filter(|i| !mapping.contains(i)) {
                        Some(i) => mapping.push(i),
                        None => break,
                    }
                }
                if mapping.len() < points.len()
                    && let Some(by_ends) = centres_by_ends(cur, &lay.curves, points.len(), nearest)
                {
                    mapping = by_ends;
                }
                let mut used = Vec::new();
                let mut curve_map = Vec::new();
                if mapping.len() == points.len() {
                    for (curve_i, c) in cur.iter().enumerate() {
                        let mapped: Option<Vec<usize>> = curve_points(c).iter().map(|i| mapping.get(*i).copied()).collect();
                        let candidates: Vec<usize> = lay
                            .curves
                            .iter()
                            .enumerate()
                            .filter_map(|(i, fresh)| {
                                if !same_shape(c, fresh) {
                                    return None;
                                }
                                let fresh_pts = curve_points(fresh);
                                mapped
                                    .as_ref()
                                    .is_some_and(|p| {
                                        *p == fresh_pts || matches!(c, LCurve::Line(..)) && p.iter().rev().copied().collect::<Vec<_>>() == fresh_pts
                                    })
                                    .then_some(i)
                            })
                            .collect();
                        let found = if candidates.len() == 1 {
                            candidates.first().copied()
                        } else if let LCurve::Circle(center, _) = c {
                            // Concentric circular boundaries share a point graph. Their radius
                            // order identifies the inner/outer rings through an upstream resize.
                            let previous: Vec<(usize, f64)> = cur
                                .iter()
                                .enumerate()
                                .filter_map(|(i, x)| match x {
                                    LCurve::Circle(p, r) if p == center => Some((i, *r)),
                                    _ => None,
                                })
                                .collect();
                            let incoming: Vec<(usize, f64)> = candidates
                                .iter()
                                .filter_map(|i| match lay.curves.get(*i) {
                                    Some(LCurve::Circle(_, r)) => Some((*i, *r)),
                                    _ => None,
                                })
                                .collect();
                            (previous.len() == incoming.len())
                                .then(|| pair_by_radius(&previous.iter().map(|&(i, r)| (i, r, false)).collect::<Vec<_>>(), &incoming))
                                .flatten()
                                .filter(|pairs| pairs.len() == previous.len())
                                .and_then(|pairs| pairs.into_iter().find(|(i, _)| *i == curve_i).map(|(_, j)| j))
                        } else {
                            None
                        };
                        let found = found.filter(|i| !used.contains(i));
                        if let Some(i) = found {
                            used.push(i);
                            curve_map.push(i);
                        } else {
                            break;
                        }
                    }
                }
                if curve_map.len() == cur.len()
                    && mapping.len() == points.len()
                    && (!(in_name_order && one_for_one) || curve_map.iter().enumerate().all(|(i, &j)| i == j))
                    // Pieces paired by their faces keep their faces: a nearest place that puts a curve on
                    // another face's piece (two faces that swapped by a small move) does not stand.
                    && (!(face_match.moved() && one_for_one) || identities.iter().all(|&(i, j)| curve_map.get(i) == Some(&j)))
                {
                    for (pi, li) in points.iter().zip(mapping) {
                        if let (Some(p), Some(q)) = (self.points.get_mut(*pi), lay.pts.get(li)) {
                            p.pos = *q;
                        }
                    }
                    let kept = curve_map.clone();
                    for (ci, li) in curves.iter().zip(curve_map) {
                        if let (Some(Curve { kind: CurveKind::Circle { r, .. }, .. }), Some(LCurve::Circle(_, value))) =
                            (self.curves.get_mut(*ci), lay.curves.get(li))
                        {
                            *r = *value;
                        }
                        if let (Some(Curve { kind: CurveKind::Conic { rho, .. }, .. }), Some(LCurve::Conic(.., value))) =
                            (self.curves.get_mut(*ci), lay.curves.get(li))
                        {
                            *rho = *value;
                        }
                        if let (Some(Curve { kind: CurveKind::Ellipse { r, .. }, .. }), Some(LCurve::Ellipse(.., value))) =
                            (self.curves.get_mut(*ci), lay.curves.get(li))
                        {
                            *r = *value;
                        }
                        if let (
                            Some(Curve { kind: CurveKind::Spline { control, degree, periodic, nurbs, .. }, .. }),
                            Some(LCurve::Spline(_, _, _, _, ct, d, closed, value)),
                        ) = (self.curves.get_mut(*ci), lay.curves.get(li))
                        {
                            *control = *ct;
                            *degree = *d;
                            *periodic = *closed;
                            nurbs.clone_from(value);
                        }
                    }
                    return Ok((LinkUpdate { rebuilt: false, dropped: Vec::new() }, read(kept)));
                }
                // A face resized by more than the match above allows (#9001: an angle's wall made
                // thicker moves the inner corner by more than a tenth of the face) is still the
                // same boundary when two witnesses agree: the new boundary was read in the same
                // order with the same curves, and each point read in that order is, among the
                // points on the same loop with lines leaving them the same ways, clearly the
                // nearest to where it was. The two end corners of a thin arm have the same lines;
                // the lines leave them in opposite senses, which tells them apart when the box the
                // points are compared in shrinks with the face (#12086).
                same_order_agrees = same
                    && loop_roles.as_ref().is_some_and(|roles| {
                        (0..points.len()).all(|k| {
                        let (Some(&fresh_i), Some(p)) = (order.get(k), a.get(k)) else { return false };
                        let mut candidates: Vec<(usize, f64)> = b
                            .iter()
                            .enumerate()
                            .filter(|(i, _)| {
                                old_roles.get(k) == fresh_roles.get(*i)
                                    && roles.old.get(k) == roles.fresh.get(*i)
                                    && roles.old_lines.get(k).zip(roles.fresh_lines.get(*i)).is_some_and(|(x, y)| loops::same_lines(x, y))
                                    && roles.old_leaving.get(k).zip(roles.fresh_leaving.get(*i)).is_some_and(|(x, y)| loops::same_leaving(x, y))
                            })
                            .map(|(i, q)| (i, p.dist(*q)))
                            .collect();
                        candidates.sort_by(|x, y| x.1.total_cmp(&y.1));
                        matches!(candidates.first(), Some((i, d)) if *i == fresh_i && candidates.get(1).is_none_or(|(_, second)| *d < *second * 0.75))
                    })
                    });
            }
        }
        // Equal topology alone does not identify a face boundary: an outer rim and a
        // hole can have identical point graphs. Never move saved curve ids between them
        // when the geometric match is ambiguous; the document reports a lost link.
        // A source picked on purpose is rebuilt below instead.
        let unmatched = same && !same_order_agrees && self.link(id).is_some_and(|l| closed_boundary(l) && l.omit_edges.is_empty());
        if unmatched && !picked {
            self.set_link_lost(id, true);
            return Err(SketchError::Invalid(
                "projected face boundary identity is ambiguous; last geometry retained: pick the face again to update the projection".into(),
            ));
        }
        if same && !unmatched {
            for (k, pi) in points.iter().enumerate() {
                let p = order.get(k).and_then(|li| lay.pts.get(*li)).copied();
                if let (Some(p), Some(sp)) = (p, self.points.get_mut(*pi)) {
                    sp.pos = p;
                }
            }
            for (ci, c) in curves.iter().zip(&new) {
                if let (LCurve::Circle(_, r), Some(Curve { kind: CurveKind::Circle { r: slot, .. }, .. })) = (c, self.curves.get_mut(*ci)) {
                    *slot = *r;
                }
                if let (LCurve::Conic(.., r), Some(Curve { kind: CurveKind::Conic { rho, .. }, .. })) = (c, self.curves.get_mut(*ci)) {
                    *rho = *r;
                }
                if let (LCurve::Ellipse(.., r), Some(Curve { kind: CurveKind::Ellipse { r: slot, .. }, .. })) = (c, self.curves.get_mut(*ci)) {
                    *slot = *r;
                }
                if let (LCurve::Spline(.., k), Some(Curve { kind: CurveKind::Spline { nurbs, .. }, .. })) = (c, self.curves.get_mut(*ci)) {
                    nurbs.clone_from(k);
                }
            }
            return Ok((LinkUpdate { rebuilt: false, dropped: Vec::new() }, in_order()));
        }
        // A face seen edge-on was once saved as two lines on the same two points, one each way;
        // it is one line now. Keep the first line (an offset or a constraint may name it) and
        // drop only the second, instead of rebuilding both under new ids.
        if let Some([LCurve::Line(0, 1), LCurve::Line(1, 0)]) = cur.as_deref()
            && let [LCurve::Line(0, 1)] = new.as_slice()
            && let [_, second] = curves[..]
            && let [p0, p1] = points[..]
            && lay.lone.is_empty()
            && let Some(a) = order.first().and_then(|li| lay.pts.get(*li)).copied()
            && let Some(b) = order.get(1).and_then(|li| lay.pts.get(*li)).copied()
        {
            if let Some(p) = self.points.get_mut(p0) {
                p.pos = a;
            }
            if let Some(p) = self.points.get_mut(p1) {
                p.pos = b;
            }
            let before: Vec<String> = self.constraints.iter().map(|c| c.id.clone()).collect();
            self.remove_curves(&[second]);
            // Constraints on the dropped line go with it, and are reported as a rebuild's are.
            let dropped = before.into_iter().filter(|c| !self.constraints.iter().any(|k| &k.id == c)).collect();
            self.release_cut_pieces();
            return Ok((LinkUpdate { rebuilt: true, dropped }, None));
        }
        // Rebuild: new entities, and what the sketch held on the old ones moves to them. A curve
        // that was switched to construction stays construction: a curve that takes an old one's
        // id takes its line type, and each other new curve that of the old curve of its kind
        // nearest it.
        let was: Vec<(std::mem::Discriminant<CurveKind>, Vec2, bool)> = curves
            .iter()
            .filter_map(|ci| {
                Some((std::mem::discriminant(&self.curves.get(*ci)?.kind), self.curve_link_geom(*ci)?.spot(), self.curves.get(*ci)?.construction))
            })
            .collect();
        let before: std::collections::BTreeSet<String> = self.constraints.iter().map(|c| c.id.clone()).collect();
        let old_ids: std::collections::BTreeSet<String> = curves.iter().filter_map(|ci| self.curves.get(*ci).map(|c| c.id.clone())).collect();
        // Curves that are the same geometry as held ones are those (a junction the reading left
        // open is still made again, #20280), whatever their names say.
        let by_place: Vec<(usize, usize)> = geometric.iter().flat_map(|map| map.iter().copied().enumerate()).collect();
        let identities = if geometric.is_some() { by_place.as_slice() } else { identities };
        // A spline follows its face only: one paired by order alone is left to how the section's
        // curves are joined.
        let faced: Vec<(usize, usize)> = match face_match {
            FaceMatch::Moved(by_order) if geometric.is_none() => {
                let spline = |j: &usize| matches!(lay.curves.get(*j), Some(LCurve::Spline(..)));
                identities.iter().copied().filter(|(i, j)| !(by_order.contains(i) && spline(j))).collect()
            }
            _ => identities.to_vec(),
        };
        // A picked face can have a hole where the old one had its outer side: outer sides only
        // become outer sides. Where the loops of a boundary taken only because it was picked can't
        // be told apart, nothing is matched, and the constraints on it are reported.
        let depths = cur.as_ref().filter(|_| picked && self.link(id).is_some_and(closed_boundary)).and_then(|cur| {
            let old: Vec<Vec2> = points.iter().map(|i| self.point(*i)).collect::<Option<_>>()?;
            loops::depths(cur, &old).zip(loops::depths(&lay.curves, &lay.pts))
        });
        let cur = cur.as_deref().filter(|_| depths.is_some() || !(ambiguous || unmatched));
        self.rebuild_link(
            id,
            &lay,
            &points,
            &curves,
            cur,
            if one_for_one { &faced } else { &[] },
            !matches!(face_match, FaceMatch::None) && geometric.is_none(),
            depths.as_ref(),
        )?;
        // What the rebuild could not move to a matching new entity went: those constraints are
        // reported, so the sketch's warning can name them.
        let kept: std::collections::BTreeSet<&str> = self.constraints.iter().map(|c| c.id.as_str()).collect();
        let dropped: Vec<String> = before.into_iter().filter(|c| !kept.contains(c.as_str())).collect();
        if was.iter().any(|(.., construction)| *construction) && was.len() <= 4096 {
            // A curve that took an old curve's id took its line type with it; only new ones look.
            let new: Vec<usize> =
                self.link_curves(id).into_iter().filter(|ci| self.curves.get(*ci).is_some_and(|c| !old_ids.contains(&c.id))).collect();
            for ci in new {
                let Some(spot) = self.curve_link_geom(ci).map(|g| g.spot()) else { continue };
                let Some(kind) = self.curves.get(ci).map(|c| std::mem::discriminant(&c.kind)) else { continue };
                let nearest = was.iter().filter(|(k, ..)| *k == kind).min_by(|a, b| a.1.dist(spot).total_cmp(&b.1.dist(spot)));
                if let (Some((.., construction)), Some(curve)) = (nearest, self.curves.get_mut(ci)) {
                    curve.construction = *construction;
                }
            }
        }
        self.release_cut_pieces();
        Ok((LinkUpdate { rebuilt: true, dropped }, in_order()))
    }

    /// Where this sketch's points were in `stored`, the same sketch before its links were
    /// moved to where their sources are now ([`Sketch::update_link`]): point by point, as
    /// [`crate::solve_after_edit`] takes them. Points are matched by id (a rebuilt link has
    /// new ones where no old one matches); a point `stored` does not have is where it is now.
    /// `None` when none moved.
    pub fn positions_in(&self, stored: &Sketch) -> Option<Vec<Vec2>> {
        let aligned = self.points.len() == stored.points.len() && self.points.iter().zip(&stored.points).all(|(p, q)| p.id == q.id);
        let was: Vec<Vec2> = if aligned {
            stored.points.iter().map(|p| p.pos).collect()
        } else {
            let by_id: std::collections::BTreeMap<&str, Vec2> = stored.points.iter().map(|p| (p.id.as_str(), p.pos)).collect();
            self.points.iter().map(|p| by_id.get(p.id.as_str()).copied().unwrap_or(p.pos)).collect()
        };
        self.points.iter().zip(&was).any(|(p, w)| p.pos != *w).then_some(was)
    }

    /// `stored` as this sketch has its entities, when they differ only by texts built anew
    /// since (other words, from an expression, are other outlines with new points and curves):
    /// those texts' entities as this sketch has them, every other point where `stored` has it,
    /// every other circle and ellipse with its stored radius, arcs with their stored turn and
    /// constraints with their stored values. Paired so entity by entity, a solve after the links
    /// moved can walk from the stored state as it does when no text changed. `None` when the
    /// two are the same entities or differ in anything else.
    pub fn stored_with_rebuilt_texts(&self, stored: &Sketch) -> Option<Sketch> {
        let texts: Vec<&str> = self.links.iter().filter(|l| matches!(l.source, LinkSource::Text { .. })).map(|l| l.id.as_str()).collect();
        let (self_copy_groups, stored_copy_groups) = (text_copy_groups(self, &texts), text_copy_groups(stored, &texts));
        let self_copy_curves: std::collections::HashSet<&str> =
            self.groups.iter().filter(|b| self_copy_groups.contains(b.id.as_str())).flat_map(|b| b.curves.iter().map(String::as_str)).collect();
        let stored_copy_curves: std::collections::HashSet<&str> =
            stored.groups.iter().filter(|b| stored_copy_groups.contains(b.id.as_str())).flat_map(|b| b.curves.iter().map(String::as_str)).collect();
        let self_copy_points: std::collections::HashSet<&str> = self
            .groups
            .iter()
            .filter(|b| self_copy_groups.contains(b.id.as_str()))
            .flat_map(|b| b.points.iter().map(|(id, _)| id.as_str()))
            .collect();
        let stored_copy_points: std::collections::HashSet<&str> = stored
            .groups
            .iter()
            .filter(|b| stored_copy_groups.contains(b.id.as_str()))
            .flat_map(|b| b.points.iter().map(|(id, _)| id.as_str()))
            .collect();
        let in_self_text_pt =
            |p: &crate::model::SPoint| p.link.as_deref().is_some_and(|l| texts.contains(&l)) || self_copy_points.contains(p.id.as_str());
        let in_stored_text_pt =
            |p: &crate::model::SPoint| p.link.as_deref().is_some_and(|l| texts.contains(&l)) || stored_copy_points.contains(p.id.as_str());
        let in_self_text_cu = |c: &Curve| c.link.as_deref().is_some_and(|l| texts.contains(&l)) || self_copy_curves.contains(c.id.as_str());
        let in_stored_text_cu = |c: &Curve| c.link.as_deref().is_some_and(|l| texts.contains(&l)) || stored_copy_curves.contains(c.id.as_str());
        let same = self.points.len() == stored.points.len()
            && self.curves.len() == stored.curves.len()
            && self.points.iter().zip(&stored.points).all(|(p, q)| p.id == q.id)
            && self.curves.iter().zip(&stored.curves).all(|(c, d)| c.id == d.id);
        let ids = |sk: &Sketch| sk.links.iter().map(|l| l.id.clone()).collect::<Vec<_>>();
        if same
            || texts.is_empty()
            || ids(self) != ids(stored)
            || !self.points.iter().filter(|p| !in_self_text_pt(p)).map(|p| &p.id).eq(stored
                .points
                .iter()
                .filter(|p| !in_stored_text_pt(p))
                .map(|p| &p.id))
            || !self.curves.iter().filter(|c| !in_self_text_cu(c)).map(|c| &c.id).eq(stored
                .curves
                .iter()
                .filter(|c| !in_stored_text_cu(c))
                .map(|c| &c.id))
            || !self.constraints.iter().map(|c| &c.id).eq(stored.constraints.iter().map(|c| &c.id))
        {
            return None;
        }
        let mut out = self.clone();
        let points: std::collections::BTreeMap<&str, Vec2> =
            stored.points.iter().filter(|p| !in_stored_text_pt(p)).map(|p| (p.id.as_str(), p.pos)).collect();
        for p in out.points.iter_mut().filter(|p| !in_self_text_pt(p)) {
            if let Some(pos) = points.get(p.id.as_str()) {
                p.pos = *pos;
            }
        }
        let curves: std::collections::BTreeMap<&str, &Curve> =
            stored.curves.iter().filter(|c| !in_stored_text_cu(c)).map(|c| (c.id.as_str(), c)).collect();
        for c in out.curves.iter_mut().filter(|c| !in_self_text_cu(c)) {
            let Some(d) = curves.get(c.id.as_str()) else { continue };
            match (&mut c.kind, &d.kind) {
                (CurveKind::Circle { r, .. }, CurveKind::Circle { r: s, .. }) | (CurveKind::Ellipse { r, .. }, CurveKind::Ellipse { r: s, .. }) => {
                    *r = *s
                }
                (CurveKind::Conic { rho, .. }, CurveKind::Conic { rho: s, .. }) => *rho = *s,
                _ => {}
            }
            c.reversed = d.reversed;
        }
        for (c, d) in out.constraints.iter_mut().zip(&stored.constraints) {
            if let Some(v) = d.kind.value() {
                c.kind.set_value(v);
            }
        }
        Some(out)
    }

    /// Whether a text of this sketch has other words, place, height or angle than `stored`
    /// has for it (they follow parameters).
    pub fn texts_follow_other_values(&self, stored: &Sketch) -> bool {
        self.links.iter().filter(|l| matches!(l.source, LinkSource::Text { .. })).any(|l| stored.link(&l.id).is_some_and(|d| d.source != l.source))
    }

    /// Take from `solved` what the texts of this stored sketch came to since: a text's words,
    /// place, height and angle that follow parameters (its source), and its outlines where
    /// other words made other points and curves. Nothing else is taken. `false` where that
    /// cannot be done entity by entity (the sketches differ in more than texts).
    pub fn adopt_texts(&mut self, solved: &Sketch) -> bool {
        let changed: Vec<usize> = self
            .links
            .iter()
            .enumerate()
            .filter(|(_, l)| matches!(l.source, LinkSource::Text { .. }))
            .filter(|(_, l)| solved.link(&l.id).is_some_and(|d| d.source != l.source))
            .map(|(i, _)| i)
            .collect();
        if changed.is_empty() {
            return true;
        }
        let same = self.points.len() == solved.points.len()
            && self.curves.len() == solved.curves.len()
            && self.points.iter().zip(&solved.points).all(|(p, q)| p.id == q.id)
            && self.curves.iter().zip(&solved.curves).all(|(c, d)| c.id == d.id);
        let texts: Vec<&str> = changed.iter().filter_map(|i| self.links.get(*i)).map(|l| l.id.as_str()).collect();
        let (self_copy_groups, solved_copy_groups) = (text_copy_groups(self, &texts), text_copy_groups(solved, &texts));
        if self_copy_groups != solved_copy_groups {
            return false;
        }
        let self_copy_curves: std::collections::HashSet<&str> =
            self.groups.iter().filter(|b| self_copy_groups.contains(b.id.as_str())).flat_map(|b| b.curves.iter().map(String::as_str)).collect();
        let solved_copy_curves: std::collections::HashSet<&str> =
            solved.groups.iter().filter(|b| solved_copy_groups.contains(b.id.as_str())).flat_map(|b| b.curves.iter().map(String::as_str)).collect();
        let self_copy_points: std::collections::HashSet<&str> = self
            .groups
            .iter()
            .filter(|b| self_copy_groups.contains(b.id.as_str()))
            .flat_map(|b| b.points.iter().map(|(id, _)| id.as_str()))
            .collect();
        let solved_copy_points: std::collections::HashSet<&str> = solved
            .groups
            .iter()
            .filter(|b| solved_copy_groups.contains(b.id.as_str()))
            .flat_map(|b| b.points.iter().map(|(id, _)| id.as_str()))
            .collect();
        let in_self_text_pt =
            |p: &crate::model::SPoint| p.link.as_deref().is_some_and(|l| texts.contains(&l)) || self_copy_points.contains(p.id.as_str());
        let in_self_text_cu = |c: &Curve| c.link.as_deref().is_some_and(|l| texts.contains(&l)) || self_copy_curves.contains(c.id.as_str());
        // Other words are other outlines, with other points and curves. An offset that follows
        // one of them would lose it: only then is the sketch not adopted.
        if !same {
            let text_curves: std::collections::HashSet<&str> = self.curves.iter().filter(|c| in_self_text_cu(c)).map(|c| c.id.as_str()).collect();
            let text_points: std::collections::HashSet<&str> = self.points.iter().filter(|p| in_self_text_pt(p)).map(|p| p.id.as_str()).collect();
            let curve = |id: &String| text_curves.contains(id.as_str());
            let point = |id: &String| text_points.contains(id.as_str());
            if self.offsets.iter().any(|o| {
                o.sources.iter().any(|(id, _)| curve(id))
                    || o.outputs.iter().any(curve)
                    || o.topology.as_ref().is_some_and(|t| t.roles.iter().any(|r| curve(&r.output) || point(&r.start) || point(&r.end)))
            }) || self.freeform_offsets.iter().any(|o| curve(&o.source) || curve(&o.output))
                || self.freeform_chain_offsets.iter().any(|o| o.sources.iter().any(|(id, _)| curve(id)) || o.outputs.iter().any(curve))
            {
                return false;
            }
        }
        // The constraints are then the solved sketch's, with the values stored.
        let constraints = if same { None } else { Some(solved.stored_with_rebuilt_texts(self).map(|rebuilt| rebuilt.constraints)) };
        // The texts' entities come from the solved sketch, every other one stays as stored,
        // its curves' points renumbered to where the adopted points have them (by id).
        let stored_points: std::collections::HashMap<&str, &crate::model::SPoint> = self.points.iter().map(|p| (p.id.as_str(), p)).collect();
        let stored_curves: std::collections::HashMap<&str, &Curve> = self.curves.iter().map(|c| (c.id.as_str(), c)).collect();
        let solved_copy_text_pts = text_copy_points(solved, &texts);
        let solved_copy_text_curves = text_copy_curves(solved, &texts);
        let adopted_at: std::collections::HashMap<&str, usize> = solved.points.iter().enumerate().map(|(i, p)| (p.id.as_str(), i)).collect();
        let points: Option<Vec<_>> = solved
            .points
            .iter()
            .map(|q| {
                let is_direct_text = q.link.as_deref().is_some_and(|l| texts.contains(&l));
                let is_rebuilt_copy = solved_copy_text_pts.contains(q.id.as_str())
                    || (solved_copy_points.contains(q.id.as_str()) && !stored_points.contains_key(q.id.as_str()));
                if is_direct_text || is_rebuilt_copy { Some(q.clone()) } else { stored_points.get(q.id.as_str()).map(|p| (*p).clone()) }
            })
            .collect();
        let unmapped = std::cell::Cell::new(false);
        let renumber = |i: usize| match self.points.get(i).and_then(|p| adopted_at.get(p.id.as_str())) {
            Some(n) => *n,
            None => {
                unmapped.set(true);
                0
            }
        };
        let curves: Option<Vec<_>> = solved
            .curves
            .iter()
            .map(|d| {
                let is_direct_text = d.link.as_deref().is_some_and(|l| texts.contains(&l));
                let is_rebuilt_copy = solved_copy_text_curves.contains(d.id.as_str())
                    || (solved_copy_curves.contains(d.id.as_str()) && !stored_curves.contains_key(d.id.as_str()));
                if is_direct_text || is_rebuilt_copy {
                    return Some(d.clone());
                }
                let mut c = (*stored_curves.get(d.id.as_str())?).clone();
                c.kind.map_points(&renumber);
                Some(c)
            })
            .collect();
        let (Some(points), Some(curves)) = (points, curves) else { return false };
        let constraints = match constraints {
            None => None,
            Some(Some(c)) => Some(c),
            Some(None) => return false,
        };
        if unmapped.get() {
            return false;
        }
        let changed_links: Vec<String> = texts.iter().map(|s| (*s).to_string()).collect();
        let adopted_copy_groups: std::collections::HashSet<String> = solved_copy_groups.iter().map(|s| (*s).to_string()).collect();
        self.points = points.into();
        self.curves = curves.into();
        if let Some(c) = constraints {
            self.constraints = c;
        }
        for i in changed {
            let Some(source) = self.links.get(i).and_then(|l| solved.link(&l.id)).map(|d| d.source.clone()) else { continue };
            if let Some(l) = self.links.get_mut(i) {
                l.source = source;
            }
        }
        for group in &mut self.groups {
            if group.is_open()
                && let Some(sg) = solved.groups.iter().find(|g| g.id == group.id && g.is_open())
            {
                group.curves.clone_from(&sg.curves);
                group.open.clone_from(&sg.open);
            }
            if !group.is_open()
                && (group.texts.iter().any(|t| changed_links.contains(&t.link)) || adopted_copy_groups.contains(&group.id))
                && let Some(sg) = solved.groups.iter().find(|g| g.id == group.id && !g.is_open())
            {
                group.curves.clone_from(&sg.curves);
                group.points.clone_from(&sg.points);
                group.radii.clone_from(&sg.radii);
                group.texts.clone_from(&sg.texts);
                group.patterns.clone_from(&sg.patterns);
                group.loose.clone_from(&sg.loose);
                group.length = sg.length;
            }
        }
        let adopted_seed_groups: std::collections::HashSet<String> =
            self.groups.iter().filter(|b| !b.is_open() && b.texts.iter().any(|t| changed_links.contains(&t.link))).map(|b| b.id.clone()).collect();
        if !adopted_copy_groups.is_empty() || !adopted_seed_groups.is_empty() {
            for pat in &mut self.patterns {
                if (pat.groups.iter().any(|g| adopted_seed_groups.contains(g))
                    || pat.instances.iter().any(|inst| inst.groups.iter().any(|(_, c)| adopted_copy_groups.contains(c))))
                    && let Some(sp) = solved.patterns.iter().find(|p| p.id == pat.id)
                    && pat.instances.len() == sp.instances.len()
                {
                    pat.entities.clone_from(&sp.entities);
                    pat.instances.clone_from(&sp.instances);
                }
            }
        }
        true
    }

    /// Mark a link as lost (its reference was not found); its geometry stays as it was.
    pub fn set_link_lost(&mut self, id: &str, lost: bool) {
        if let Some(l) = self.links.iter_mut().find(|l| l.id == id) {
            l.lost = lost;
        }
    }

    /// Freeze a link (its geometry stays as it is and its source is not read) or resume it.
    pub fn set_link_frozen(&mut self, id: &str, frozen: bool) -> Result<()> {
        let link = self.links.iter_mut().find(|l| l.id == id).ok_or_else(|| SketchError::Unknown(id.into()))?;
        link.frozen = frozen;
        Ok(())
    }

    /// Store an updated reference (e.g. the point on an edge after an upstream edit).
    pub fn set_link_source(&mut self, id: &str, source: LinkSource) {
        if let Some(l) = self.links.iter_mut().find(|l| l.id == id) {
            l.source = source;
        }
    }

    /// Turn linked geometry into normal sketch geometry: the link goes, the curves and points
    /// stay where they are and become free.
    pub fn break_link(&mut self, id: &str) -> Result<()> {
        if self.link(id).is_none() {
            return Err(SketchError::Unknown(id.into()));
        }
        // The hidden sources of cut pieces (#8979) go: the pieces stand for them, and become
        // ordinary geometry where they lie.
        let cut = self.cut_sources();
        let sources: Vec<usize> = (0..self.curves.len())
            .filter(|&i| self.curves.get(i).is_some_and(|c| c.link.as_deref() == Some(id)) && cut.get(i).copied().unwrap_or(false))
            .collect();
        if !sources.is_empty() {
            let gone: Vec<String> = sources.iter().filter_map(|&i| self.curves.get(i).map(|c| c.id.clone())).collect();
            for c in &mut self.curves {
                if c.cut_from.as_ref().is_some_and(|f| gone.contains(f)) {
                    c.cut_from = None;
                }
            }
            self.remove_curves(&sources);
        }
        for c in &mut self.curves {
            if c.link.as_deref() == Some(id) {
                c.link = None;
            }
        }
        for p in &mut self.points {
            if p.link.as_deref() == Some(id) {
                p.link = None;
                p.fixed = false;
            }
        }
        for w in &mut self.wires {
            if w.link.as_deref() == Some(id) {
                w.link = None;
                if w.pts.len() == 1 && w.fit.is_empty() {
                    w.fit = w.pts.clone();
                }
            }
        }
        self.links.retain(|l| l.id != id);
        for b in &mut self.groups {
            b.texts.retain(|t| t.link != id);
        }
        Ok(())
    }

    /// Pieces cut from a linked curve that a rebuild took away (#8979) become ordinary curves of
    /// the sketch where they lie: they no longer name a source.
    pub(crate) fn release_cut_pieces(&mut self) {
        let linked: std::collections::BTreeSet<String> = self.curves.iter().filter(|c| c.link.is_some()).map(|c| c.id.clone()).collect();
        for c in &mut self.curves {
            if c.cut_from.as_ref().is_some_and(|f| !linked.contains(f)) {
                c.cut_from = None;
            }
        }
    }

    /// Remove links that no longer own any curve or point.
    pub(crate) fn prune_links(&mut self) {
        if self.links.is_empty() {
            return;
        }
        let used = |id: &str, sk: &Sketch| {
            sk.curves.iter().any(|c| c.link.as_deref() == Some(id))
                || sk.points.iter().any(|p| p.link.as_deref() == Some(id))
                || sk.wires.iter().any(|w| w.link.as_deref() == Some(id))
        };
        let keep: Vec<bool> = self.links.iter().map(|l| used(&l.id, self)).collect();
        let mut k = keep.iter();
        self.links.retain(|_| k.next().copied().unwrap_or(true));
    }
}

fn text_copy_groups<'a>(sk: &'a Sketch, texts: &[&str]) -> std::collections::HashSet<&'a str> {
    let mut seed_groups: Vec<&str> =
        sk.groups.iter().filter(|b| !b.is_open() && b.texts.iter().any(|t| texts.contains(&t.link.as_str()))).map(|b| b.id.as_str()).collect();
    let mut copies: std::collections::HashSet<&str> = std::collections::HashSet::new();
    let mut head = 0;
    while head < seed_groups.len() {
        let seed = seed_groups[head];
        head += 1;
        for pat in &sk.patterns {
            for inst in &pat.instances {
                for (s, c) in &inst.groups {
                    if s == seed && copies.insert(c.as_str()) {
                        seed_groups.push(c.as_str());
                    }
                }
            }
        }
    }
    copies
}

/// Copy-group points whose seed originates from one of `texts` (transitively across chained
/// group patterns).
fn text_copy_points<'a>(sk: &'a Sketch, texts: &[&str]) -> std::collections::HashSet<&'a str> {
    let mut from_text: std::collections::HashSet<&str> =
        sk.points.iter().filter(|p| p.link.as_deref().is_some_and(|l| texts.contains(&l))).map(|p| p.id.as_str()).collect();
    let mut out: std::collections::HashSet<&str> = std::collections::HashSet::new();
    let mut changed = true;
    while changed {
        changed = false;
        for pat in &sk.patterns {
            for inst in &pat.instances {
                if inst.groups.is_empty() {
                    continue;
                }
                for (seed_pid, copy_pid) in &inst.points {
                    if from_text.contains(seed_pid.as_str()) && from_text.insert(copy_pid.as_str()) {
                        out.insert(copy_pid.as_str());
                        changed = true;
                    }
                }
            }
        }
    }
    out
}

/// Copy-group curves whose seed originates from one of `texts` (transitively across chained
/// group patterns).
fn text_copy_curves<'a>(sk: &'a Sketch, texts: &[&str]) -> std::collections::HashSet<&'a str> {
    let curve_ids: std::collections::HashSet<&str> = sk.curves.iter().map(|c| c.id.as_str()).collect();
    let mut from_text: std::collections::HashSet<&str> =
        sk.curves.iter().filter(|c| c.link.as_deref().is_some_and(|l| texts.contains(&l))).map(|c| c.id.as_str()).collect();
    let mut out: std::collections::HashSet<&str> = std::collections::HashSet::new();
    let mut changed = true;
    while changed {
        changed = false;
        for pat in &sk.patterns {
            if !pat.patterns_groups() {
                continue;
            }
            let seed_curves: Vec<&str> = pat.entities.iter().filter(|e| curve_ids.contains(e.as_str())).map(String::as_str).collect();
            for inst in &pat.instances {
                if inst.groups.is_empty() {
                    continue;
                }
                for (&seed_cid, copy_cid) in seed_curves.iter().zip(&inst.curves) {
                    if from_text.contains(seed_cid) && from_text.insert(copy_cid.as_str()) {
                        out.insert(copy_cid.as_str());
                        changed = true;
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "link_identity_tests.rs"]
mod identity_tests;

#[cfg(test)]
#[path = "link_side_tests.rs"]
mod side_tests;

#[cfg(test)]
mod layout_tests {
    use super::*;

    fn layout_reference(geom: &[LinkGeom], kind: LinkKind) -> Result<Layout> {
        if geom.len() > MAX_LINK_ENTITIES {
            return Err(SketchError::TooLarge);
        }
        let mut l = Layout { pts: Vec::new(), lone: Vec::new(), curves: Vec::new() };
        fn pt(pts: &mut Vec<Vec2>, p: Vec2) -> usize {
            if let Some(i) = pts.iter().position(|q| q.dist(p) <= MERGE_TOL) {
                return i;
            }
            pts.push(p);
            pts.len() - 1
        }
        fn spline_point(pts: &mut Vec<Vec2>, p: Vec2) -> usize {
            if let Some(i) = pts.iter().position(|q| *q == p) {
                return i;
            }
            pts.push(p);
            pts.len() - 1
        }
        let same_line =
            |cs: &[LCurve], a: usize, b: usize| cs.iter().any(|k| matches!(*k, LCurve::Line(x, y) if (x, y) == (a, b) || (x, y) == (b, a)));
        for g in geom.iter().filter(|g| g.finite()) {
            match g.clone() {
                LinkGeom::Point(p) => {
                    let i = pt(&mut l.pts, p);
                    if !l.lone.contains(&i) {
                        l.lone.push(i);
                    }
                }
                LinkGeom::Line(a, b) => {
                    let (a, b) = (pt(&mut l.pts, a), pt(&mut l.pts, b));
                    if a != b && !same_line(&l.curves, a, b) {
                        l.curves.push(LCurve::Line(a, b));
                    }
                }
                LinkGeom::Circle(c, r) => {
                    let c = pt(&mut l.pts, c);
                    l.curves.push(LCurve::Circle(c, r));
                }
                LinkGeom::Arc { c, a, b } => {
                    let r = c.dist(a);
                    let b = c + (b - c).normalized().unwrap_or(Vec2::X) * r;
                    let (c, a, b) = (pt(&mut l.pts, c), pt(&mut l.pts, a), pt(&mut l.pts, b));
                    if a != b && c != a {
                        l.curves.push(LCurve::Arc(c, a, b));
                    }
                }
                LinkGeom::Conic { a, apex, b, rho } => {
                    let (a, b, x) = (pt(&mut l.pts, a), pt(&mut l.pts, b), pt(&mut l.pts, apex));
                    if a != b && x != a && x != b {
                        l.curves.push(LCurve::Conic(a, b, x, rho));
                    }
                }
                LinkGeom::Ellipse { c, major, minor } => {
                    let (c, m) = (pt(&mut l.pts, c), pt(&mut l.pts, major));
                    if c != m {
                        l.curves.push(LCurve::Ellipse(c, m, minor));
                    }
                }
                LinkGeom::Spline { pts, control, degree, periodic, nurbs } => {
                    let (Some(first), Some(last)) = (pts.first(), pts.last()) else { continue };
                    let s0 = spline_point(&mut l.pts, *first);
                    let first_in = l.pts.len();
                    let inner = pts.get(1..pts.len() - 1).unwrap_or_default();
                    l.pts.extend(inner.iter().copied());
                    let s1 = spline_point(&mut l.pts, *last);
                    l.curves.push(LCurve::Spline(s0, s1, first_in, inner.len(), control, degree, periodic, nurbs));
                }
            }
        }
        let used = |i: usize, cs: &[LCurve]| {
            cs.iter().any(|c| match *c {
                LCurve::Line(a, b) => a == i || b == i,
                LCurve::Circle(c, _) => c == i,
                LCurve::Arc(c, a, b) => c == i || a == i || b == i,
                LCurve::Conic(a, b, x, _) => a == i || b == i || x == i,
                LCurve::Ellipse(c, m, _) => c == i || m == i,
                LCurve::Spline(a, b, f, n, ..) => a == i || b == i || (i >= f && i < f + n),
            })
        };
        let curves = l.curves.clone();
        l.lone.retain(|i| !used(*i, &curves));
        if kind != LinkKind::Intersect && l.lone.is_empty() && l.curves.len() > 1 && flat(&l.curves, &l.pts) {
            let (a, b) = extent(&l.pts);
            l = Layout { pts: vec![a, b], lone: Vec::new(), curves: vec![LCurve::Line(0, 1)] };
        }
        Ok(l)
    }

    fn assert_layout_bit_identical(actual: &Layout, expected: &Layout) {
        assert_eq!(actual.pts.len(), expected.pts.len(), "point count differs");
        for (i, (&a, &b)) in actual.pts.iter().zip(&expected.pts).enumerate() {
            assert_eq!(a.x.to_bits(), b.x.to_bits(), "pts[{i}].x bits differ: {a:?} vs {b:?}");
            assert_eq!(a.y.to_bits(), b.y.to_bits(), "pts[{i}].y bits differ: {a:?} vs {b:?}");
        }
        assert_eq!(actual.lone, expected.lone, "lone points differ");
        assert_eq!(actual.curves, expected.curves, "curves differ");
    }

    #[test]
    fn layout_spatial_grid_matches_reference_on_edge_cases() {
        let cell_w = 1.0 / GRID_INV_CELL;
        let big_edge = (1e8 * GRID_INV_CELL).floor() * cell_w;

        // 1. Points within MERGE_TOL across positive, negative, diagonal, and large in-range cell boundaries,
        //    plus points just outside MERGE_TOL across a boundary.
        let boundary_geom = vec![
            LinkGeom::Point(Vec2::new(cell_w - 0.3 * MERGE_TOL, cell_w - 0.3 * MERGE_TOL)),
            LinkGeom::Point(Vec2::new(cell_w + 0.3 * MERGE_TOL, cell_w + 0.3 * MERGE_TOL)),
            LinkGeom::Point(Vec2::new(-cell_w - 0.3 * MERGE_TOL, -cell_w + 0.3 * MERGE_TOL)),
            LinkGeom::Point(Vec2::new(-cell_w + 0.3 * MERGE_TOL, -cell_w - 0.3 * MERGE_TOL)),
            LinkGeom::Point(Vec2::new(3.0 * cell_w - 0.6 * MERGE_TOL, 0.0)),
            LinkGeom::Point(Vec2::new(3.0 * cell_w + 0.6 * MERGE_TOL, 0.0)),
            LinkGeom::Point(Vec2::new(big_edge - 0.3 * MERGE_TOL, -big_edge + 0.3 * MERGE_TOL)),
            LinkGeom::Point(Vec2::new(big_edge + 0.3 * MERGE_TOL, -big_edge - 0.3 * MERGE_TOL)),
            // Out-of-range coordinate (>= 1e11) filtered identically by finite().
            LinkGeom::Point(Vec2::new(GRID_MAX_COORD, 0.0)),
        ];
        let actual = layout(&boundary_geom, LinkKind::Project).unwrap();
        let expected = layout_reference(&boundary_geom, LinkKind::Project).unwrap();
        assert_layout_bit_identical(&actual, &expected);
        assert_eq!(actual.pts.len(), 5);
        assert_eq!(actual.lone, vec![0, 1, 2, 3, 4]);

        // 2. Minimum-index selection when multiple points are within MERGE_TOL across adjacent cells
        //    (both forward and reverse spatial ordering relative to (-1..=1) cell scan).
        let edge_a = 1000.0 * cell_w;
        let edge_b = 2000.0 * cell_w;
        let anchor = Vec2::new(50.0, 50.0);
        let min_index_geom = vec![
            // Forward spatial order: p_low (idx 0, cell 999) < p_high (idx 1, cell 1000);
            // p_mid lands in cell 1000 (same cell as p_high) within MERGE_TOL of both -> must pick 0.
            LinkGeom::Point(Vec2::new(edge_a - 0.2 * MERGE_TOL, 0.0)),
            LinkGeom::Point(Vec2::new(edge_a + 1.0 * MERGE_TOL, 0.0)),
            LinkGeom::Line(Vec2::new(edge_a + 0.4 * MERGE_TOL, 0.0), anchor),
            // Reverse spatial order: q_first (idx 3, cell 2000) < q_second (idx 4, cell 1999);
            // q_mid lands in cell 1999 (visited before cell 2000) within MERGE_TOL of both -> must pick 3.
            LinkGeom::Point(Vec2::new(edge_b + 0.2 * MERGE_TOL, 0.0)),
            LinkGeom::Point(Vec2::new(edge_b - 1.0 * MERGE_TOL, 0.0)),
            LinkGeom::Line(Vec2::new(edge_b - 0.4 * MERGE_TOL, 0.0), anchor),
        ];
        let actual = layout(&min_index_geom, LinkKind::Project).unwrap();
        let expected = layout_reference(&min_index_geom, LinkKind::Project).unwrap();
        assert_layout_bit_identical(&actual, &expected);
        assert_eq!(actual.curves, vec![LCurve::Line(0, 2), LCurve::Line(3, 2)]);
        assert_eq!(actual.lone, vec![1, 4]);

        // 3. `-0.0` vs `+0.0` in `spline_point` (before first spline, on interior points, and after splines),
        //    duplicate/reversed lines, and `lone` point filtering across ALL curve kinds.
        let line_a = Vec2::new(-0.0, 5.0);
        let line_b = Vec2::new(10.0, 5.0);
        let circle_c = Vec2::new(20.0, 0.0);
        let arc_c = Vec2::new(30.0, 0.0);
        let arc_a = Vec2::new(35.0, 0.0);
        let arc_b = Vec2::new(30.0, 5.0);
        let conic_a = Vec2::new(40.0, 0.0);
        let conic_apex = Vec2::new(42.0, 4.0);
        let conic_b = Vec2::new(45.0, 0.0);
        let ell_c = Vec2::new(60.0, 0.0);
        let ell_m = Vec2::new(66.0, 0.0);
        let sp_start = Vec2::new(-0.0, 2.0);
        let sp_inner = Vec2::new(1.0, -0.0);
        let sp_end = Vec2::new(2.0, 0.0);
        let kept_lone_1 = Vec2::new(-50.0, -50.0);
        let kept_lone_2 = Vec2::new(-60.0, -60.0);
        let mixed_geom = vec![
            // Line before any spline (exercises lazy `exact` map initialization with `-0.0`).
            LinkGeom::Line(line_a, line_b),
            // Duplicate reversed and perturbed-within-MERGE_TOL lines (must all collapse to one).
            LinkGeom::Line(line_b, line_a),
            LinkGeom::Line(line_a + Vec2::new(0.2 * MERGE_TOL, 0.0), line_b - Vec2::new(0.2 * MERGE_TOL, 0.0)),
            LinkGeom::Line(line_b + Vec2::new(0.0, 0.2 * MERGE_TOL), line_a - Vec2::new(0.0, 0.2 * MERGE_TOL)),
            // Lone points kept + duplicate lone point.
            LinkGeom::Point(kept_lone_1),
            LinkGeom::Point(kept_lone_1 + Vec2::new(0.2 * MERGE_TOL, -0.2 * MERGE_TOL)),
            // Spline 1: starts at `(+0.0, 5.0)` (must match `line_a` with `-0.0`), has `-0.0` interior.
            LinkGeom::Spline { pts: vec![Vec2::new(0.0, 5.0), sp_inner, sp_end], control: false, degree: 3, periodic: false, nurbs: None },
            // Spline 2: starts at `sp_start` (`-0.0`), ends at `(1.0, +0.0)` (must match `sp_inner`).
            LinkGeom::Spline {
                pts: vec![sp_start, Vec2::new(0.5, 3.0), Vec2::new(1.0, 0.0)],
                control: true,
                degree: 2,
                periodic: false,
                nurbs: None,
            },
            // Spline 3: starts at `(+0.0, 2.0)` (must match `sp_start`), ends `0.5 * MERGE_TOL` away (must NOT merge in `spline_point`).
            LinkGeom::Spline {
                pts: vec![Vec2::new(0.0, 2.0), Vec2::new(0.5, 1.0), Vec2::new(2.0 + 0.5 * MERGE_TOL, 0.0)],
                control: true,
                degree: 2,
                periodic: false,
                nurbs: None,
            },
            // Line AFTER splines (exercises eager `exact` map update) followed by spline matching its `-0.0` endpoint.
            LinkGeom::Line(Vec2::new(3.0, -0.0), Vec2::new(4.0, 1.0)),
            LinkGeom::Spline {
                pts: vec![Vec2::new(3.0, 0.0), Vec2::new(3.5, 2.0), Vec2::new(4.0, 1.0)],
                control: true,
                degree: 2,
                periodic: false,
                nurbs: None,
            },
            // Remaining curve kinds.
            LinkGeom::Circle(circle_c, 3.0),
            LinkGeom::Arc { c: arc_c, a: arc_a, b: arc_b },
            LinkGeom::Conic { a: conic_a, apex: conic_apex, b: conic_b, rho: 0.5 },
            LinkGeom::Ellipse { c: ell_c, major: ell_m, minor: 2.0 },
            // Lone points coinciding with every curve kind's points (must all be filtered out of `lone`).
            LinkGeom::Point(line_a),
            LinkGeom::Point(line_b),
            LinkGeom::Point(circle_c),
            LinkGeom::Point(arc_c),
            LinkGeom::Point(arc_a),
            LinkGeom::Point(arc_b),
            LinkGeom::Point(conic_a),
            LinkGeom::Point(conic_apex),
            LinkGeom::Point(conic_b),
            LinkGeom::Point(ell_c),
            LinkGeom::Point(ell_m),
            LinkGeom::Point(sp_start),
            LinkGeom::Point(sp_inner),
            LinkGeom::Point(sp_end),
            // Second truly lone point after curves.
            LinkGeom::Point(kept_lone_2),
        ];
        let actual = layout(&mixed_geom, LinkKind::Project).unwrap();
        let expected = layout_reference(&mixed_geom, LinkKind::Project).unwrap();
        assert_layout_bit_identical(&actual, &expected);
        assert_eq!(actual.lone.len(), 2);
        assert_eq!(actual.pts[actual.lone[0]], kept_lone_1);
        assert_eq!(actual.pts[actual.lone[1]], kept_lone_2);
        // Only two unique lines (the first one + the post-spline line).
        assert_eq!(actual.curves.iter().filter(|c| matches!(c, LCurve::Line(..))).count(), 2);

        // 4. Flat-face collapse behaves identically for Project vs Intersect.
        let collinear = vec![
            LinkGeom::Line(Vec2::new(0.0, 0.0), Vec2::new(5.0, 0.0)),
            LinkGeom::Line(Vec2::new(5.0 + 0.2 * MERGE_TOL, 0.0), Vec2::new(10.0, 0.0)),
        ];
        for kind in [LinkKind::Project, LinkKind::Intersect] {
            let actual = layout(&collinear, kind).unwrap();
            let expected = layout_reference(&collinear, kind).unwrap();
            assert_layout_bit_identical(&actual, &expected);
        }
    }

    #[test]
    fn point_index_handles_large_coords_nan_and_signed_zero() {
        let mut idx = PointIndex::with_capacity(8);
        let mut ref_pts: Vec<Vec2> = Vec::new();
        let ref_pt = |pts: &mut Vec<Vec2>, p: Vec2| -> usize {
            if let Some(i) = pts.iter().position(|q| q.dist(p) <= MERGE_TOL) {
                return i;
            }
            pts.push(p);
            pts.len() - 1
        };
        let ref_spline = |pts: &mut Vec<Vec2>, p: Vec2| -> usize {
            if let Some(i) = pts.iter().position(|q| *q == p) {
                return i;
            }
            pts.push(p);
            pts.len() - 1
        };

        // Large coordinates >= GRID_MAX_COORD (1e11) exercise the linear fallback without i64 saturation.
        let large_a = Vec2::new(GRID_MAX_COORD, -GRID_MAX_COORD);
        let large_b = Vec2::new(1e15, 2e15);
        let large_neg_zero = Vec2::new(GRID_MAX_COORD, -0.0);
        let large_pos_zero = Vec2::new(GRID_MAX_COORD, 0.0);
        for p in [large_a, large_b, large_a, large_neg_zero, large_pos_zero] {
            assert_eq!(idx.pt(p), ref_pt(&mut ref_pts, p));
        }

        // Spline exact match on large coordinate with -0.0 vs +0.0, plus infinity and NaN.
        let inf_neg_zero = Vec2::new(f64::INFINITY, -0.0);
        let inf_pos_zero = Vec2::new(f64::INFINITY, 0.0);
        let nan_pt = Vec2::new(f64::NAN, 1.0);
        for p in [large_pos_zero, inf_neg_zero, inf_pos_zero, nan_pt, nan_pt] {
            assert_eq!(idx.spline_point(p), ref_spline(&mut ref_pts, p));
        }

        // Non-finite points in `pt` never merge with NaN or finite points.
        assert_eq!(idx.pt(nan_pt), ref_pt(&mut ref_pts, nan_pt));
        assert_eq!(idx.pt(Vec2::new(f64::INFINITY, 0.0)), ref_pt(&mut ref_pts, Vec2::new(f64::INFINITY, 0.0)));

        assert_eq!(idx.pts.len(), ref_pts.len());
        for (&a, &b) in idx.pts.iter().zip(&ref_pts) {
            if a.x.is_nan() {
                assert!(b.x.is_nan());
            } else {
                assert_eq!(a.x.to_bits(), b.x.to_bits());
            }
            if a.y.is_nan() {
                assert!(b.y.is_nan());
            } else {
                assert_eq!(a.y.to_bits(), b.y.to_bits());
            }
        }
    }

    #[test]
    #[ignore = "benchmark: run explicitly with -- --ignored --nocapture"]
    fn bench_sketch_link_layout_scaling() {
        let vertex = |k: usize| {
            let row = k / 100;
            let col = if row.is_multiple_of(2) { k % 100 } else { 99 - (k % 100) };
            Vec2::new(col as f64 * 10.0, row as f64 * 10.0)
        };
        let mut geom = Vec::with_capacity(11_000);
        // 8,000 connected segments with coincident endpoints perturbed within MERGE_TOL.
        for k in 0..8_000 {
            let a = if k == 0 { vertex(k) } else { vertex(k) + Vec2::new(0.2 * MERGE_TOL, -0.2 * MERGE_TOL) };
            let b = vertex(k + 1);
            geom.push(LinkGeom::Line(a, b));
        }
        // 2,000 duplicate reversed lines within MERGE_TOL (10,000 lines total).
        for k in 0..2_000 {
            let idx = k * 4;
            let a = vertex(idx + 1) + Vec2::new(-0.15 * MERGE_TOL, 0.15 * MERGE_TOL);
            let b = vertex(idx) + Vec2::new(0.15 * MERGE_TOL, 0.15 * MERGE_TOL);
            geom.push(LinkGeom::Line(a, b));
        }
        // 400 points coinciding with line vertices (filtered out of `lone`).
        for k in 0..400 {
            geom.push(LinkGeom::Point(vertex(k * 20) + Vec2::new(0.1 * MERGE_TOL, -0.1 * MERGE_TOL)));
        }
        // 300 unique lone points + 300 duplicate lone points within MERGE_TOL (1,000 points total).
        for k in 0..300 {
            let p = Vec2::new(-100.0 - k as f64, -100.0 - k as f64);
            geom.push(LinkGeom::Point(p));
        }
        for k in 0..300 {
            let p = Vec2::new(-100.0 - k as f64 + 0.2 * MERGE_TOL, -100.0 - k as f64 - 0.2 * MERGE_TOL);
            geom.push(LinkGeom::Point(p));
        }

        // Warmup run.
        let warmup = layout(std::hint::black_box(&geom), LinkKind::Project).unwrap();
        assert_eq!(warmup.pts.len(), 8_301);
        assert_eq!(warmup.curves.len(), 8_000);
        assert_eq!(warmup.lone.len(), 300);

        let runs = 5usize;
        let started = std::time::Instant::now();
        let mut last = warmup;
        for _ in 0..runs {
            last = std::hint::black_box(layout(std::hint::black_box(&geom), LinkKind::Project).unwrap());
        }
        let elapsed_ms = started.elapsed().as_secs_f64() * 1_000.0;
        let avg_ms = elapsed_ms / runs as f64;
        println!(
            "bench_sketch_link_layout_scaling: runs={runs} total_ms={elapsed_ms:.3} avg_ms={avg_ms:.3} pts={} curves={} lone={}",
            last.pts.len(),
            last.curves.len(),
            last.lone.len(),
        );
    }
}
