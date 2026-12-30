//! The body-making operations: primitives, extrude and revolve, booleans, blends and offsets
//! ([`Modelling`]), with their inputs.

use serde::{Deserialize, Serialize};
use solidcraft_values::{Plane, Seg2, Vec2, Vec3};

/// Which boolean: the names are saved in designs, so they never change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoolOp {
    /// Material in either body.
    Union,
    /// The first body with the second taken away.
    Cut,
    /// Material in both bodies.
    Intersect,
}

/// How two rounds turn where they meet at a sharp side edge on a face they share, such as the
/// rounds along a boss's base at its upright edges.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FilletTurn {
    /// The rounds run on to where they cross and meet in a mitre.
    #[default]
    Mitre,
    /// The rounds end at the side edge and the corner is their section revolved about it, a
    /// torus tangent to both: the rolling ball kept on the side edge. Refused where it is not
    /// built, with the reason: a side edge of the rounds' own convexity (the ball cannot pass
    /// it), unequal or variable rounds, a curved or tangent side edge, a corner of four edges.
    Swept,
    /// Each turn swept where it is built, as [`FilletTurn::Swept`], and mitred where it is not:
    /// decided per corner before anything is built, so never refused where a mitre is made.
    Auto,
    /// Every turn mitred, as [`FilletTurn::Mitre`]; only where that does not build, each turn as
    /// [`FilletTurn::Auto`] turns it. Where the mitre builds it is the mitre, as fast.
    MitreFirst,
}

/// How constant-radius rounds close where two or more of them meet at a vertex.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CornerStyle {
    /// The corner each kind of corner builds by default: a ball's sphere where three equal
    /// rounds meet, a mitre where two rounds turn about a sharp edge, a patch where nothing
    /// simpler fits. What every fillet built before the choice existed.
    #[default]
    Auto,
    /// Each round stops short of the corner and one smooth patch, tangent to every round and
    /// face, fills the gap; a sharp edge entering the corner ends smoothly at the patch.
    Setback,
    /// The surface a ball of the rounds' radius leaves where it rolls through the corner.
    /// Refused, with the reason named, where no single ball rounds the corner: rounds of unequal
    /// radii (but the suitcase, a round at least twice the radius of the equal pair square to it,
    /// builds), or a sharp edge entering the corner that the ball would carry on as a crease.
    RollingBall,
}

/// The corner styles of one blend: `all` for every corner, and `at`, a style for the corner at
/// the vertex nearest each point, which wins there.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CornerStyles {
    /// The style of every corner not listed in `at`.
    pub all: CornerStyle,
    /// Per-corner styles: a point at the corner's vertex, and its style.
    pub at: Vec<(Vec3, CornerStyle)>,
}

impl CornerStyles {
    /// Whether every corner takes [`CornerStyle::Auto`]: the blend is built as before the choice.
    pub fn is_auto(&self) -> bool {
        self.all == CornerStyle::Auto && self.at.iter().all(|(_, s)| *s == CornerStyle::Auto)
    }
}

/// What a constant-radius round bigger than a face beside its edge does at that face's far edge
/// (#30466).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FilletOverflow {
    /// The round keeps the far edge: the ball stays tangent to the other face and passes
    /// through the edge, so the edge and the face beyond it stay where they are.
    #[default]
    KeepEdges,
    /// As [`FilletOverflow::KeepEdges`] read before behaviour decision 214, for a fillet saved then: a
    /// blend of one edge keeps an outside far edge, and one of several edges rolls past it.
    KeepAlone,
    /// As [`FilletOverflow::RollPast`], for a pattern's or mirror's copy of a fillet saved before
    /// behaviour decision 214: its copies rolled past whatever the fillet kept, and still do, saying so where
    /// keeping an edge would have changed them.
    CopyRollsPast,
    /// The round rolls past the far edge on the face continued and is trimmed where it meets
    /// the face beyond, swallowing the edge (how fillets were built before #30466).
    RollPast,
    /// As [`FilletOverflow::KeepEdges`], and a round filling an inner corner whose contact line
    /// leaves its face partway across a sharp edge and comes back across it rolls on that edge
    /// between the two crossings. Only to build again a round that was refused (#16948).
    RideEdges,
}

/// How equal chamfers close a corner where every edge meeting it is chamfered (#14244).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChamferCorner {
    /// The chamfer faces run on until they meet in a point (how chamfers were built before the
    /// choice).
    #[default]
    Mitre,
    /// The corner is cut off by a flat face through the points where the chamfers' edges cross:
    /// a triangle where three chamfers meet.
    Facet,
}

/// What two chamfers of one feature leave of a flat they are together wider than, chamfered on
/// both its edges (scx PF8849).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChamfersMeet {
    /// Each chamfer stands as asked, and the two meet in a ridge.
    #[default]
    Ridge,
    /// One plane in the flat's place, where the two are equal and the walls beside the flat lean
    /// towards each other; between parallel walls the ridge.
    OnePlane,
}

/// How a round ends on a curved face that stops at the wall under it (scx PF6136).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RoundEnd {
    /// On the face's tangent plane at the wall, straight on from it.
    Tangent,
    /// On the face carried on under the round; refused where the face ends or turns upright before
    /// the round is covered.
    Follow,
    /// As [`RoundEnd::Follow`], but flat where the face is level at the wall: the end every round had
    /// before the choice (scx PF9502). Nobody chooses it; it is [`RoundEnd::UNSAID`].
    #[default]
    FollowUnlessLevel,
}

impl RoundEnd {
    /// How a round ends where nobody chose: one of a design saved before the choice, or one a feature
    /// other than a Fillet makes. As every round was built before the choice.
    pub const UNSAID: RoundEnd = RoundEnd::FollowUnlessLevel;
}

/// What the flat top of a block standing on a plate does where Transform Face tilts it below the
/// plate's face (scx PF11756). A move without a turn is no tilt, and the choice has no say in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AtPlate {
    /// It goes on into the plate, and out of its other side if it reaches that.
    CutIn,
    /// It ends at the plate's face, and the plate stays whole.
    Stop,
    /// As every tilt was built before the choice: it cuts in, but stops where the axis is on or over
    /// the top and only a corner of the block's foot goes below the plate. Nobody chooses it; it is
    /// [`AtPlate::UNSAID`].
    #[default]
    AsBefore,
}

impl AtPlate {
    /// What a tilt does where nobody chose: one of a design saved before the choice, or one a feature
    /// other than Transform Face makes.
    pub const UNSAID: AtPlate = AtPlate::AsBefore;
}

/// How a blend ends at the end of a picked edge past which the part goes on (scx PF9234).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EndStyle {
    /// As every blend ended before the choice: it stops at the end, or runs on past it, by what is
    /// beside it there.
    #[default]
    AsBefore,
    /// It stops at the end of the picked edge.
    Square,
    /// It goes on past the end: straight along the edge until the stock it is in ends, or, where a
    /// wall ends the edge and the opening widens behind it, over the opening to the wall there.
    RunOn,
    /// It stops where a wall ends the edge, and ends as [`Self::AsBefore`] where the part goes on
    /// smoothly past it: a new blend's rule.
    StopAtWall,
}

/// The rule for one end of a blend.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EndRule {
    /// The point the edge ends at, or a pick near it. In millimetres.
    pub at: Vec3,
    /// The unit direction the edge leaves its end in, where the end was built before: such a rule
    /// follows its end as the part changes. `None` for one just picked.
    pub along: Option<Vec3>,
    pub style: EndStyle,
    /// Whether the user chose it for this end, rather than a build recording the rule it used.
    pub picked: bool,
}

/// The rules a feature's blends end by: `all`, and `at` for single ends.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EndRules {
    pub all: EndStyle,
    pub at: Vec<EndRule>,
}

impl EndRules {
    /// Whether any end asks anything but the rule from before the choice. Where none does, the blend
    /// is built as before the choice.
    #[must_use]
    pub fn asks_a_style(&self) -> bool {
        self.all != EndStyle::AsBefore || self.at.iter().any(|r| r.style != EndStyle::AsBefore)
    }
}

/// What the blends made under a feature's [`EndRules`] built.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BuiltEnds {
    /// Each end with the rule it was built by, for the feature to save and pass again.
    pub ends: Vec<EndRule>,
    /// Whether each of [`EndRules::at`] had an end.
    pub used: Vec<bool>,
}

/// An end of a blend that has a choice of style.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OfferedEnd {
    /// Where the edge ends. In millimetres.
    pub at: Vec3,
    /// The unit direction it leaves its end in.
    pub along: Vec3,
    /// Whether a wall ends the edge there, rather than the part going on smoothly past it.
    pub at_wall: bool,
    /// The style that gives what [`EndStyle::AsBefore`] builds there; `None` where neither does, or
    /// it isn't known.
    pub before: Option<EndStyle>,
}

impl OfferedEnd {
    /// Which of [`EndStyle::Square`] and [`EndStyle::RunOn`] an end set to `style` is built by here;
    /// `None` where it has a shape neither gives.
    #[must_use]
    pub fn built_by(&self, style: EndStyle) -> Option<EndStyle> {
        match style {
            EndStyle::Square | EndStyle::RunOn => Some(style),
            EndStyle::StopAtWall if self.at_wall => Some(EndStyle::Square),
            EndStyle::AsBefore | EndStyle::StopAtWall => self.before,
        }
    }
}

/// The second side of an unequal chamfer: a distance along the other face, or the angle the
/// chamfer makes with the first face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ChamferSide {
    /// The setback along the other face, in millimetres.
    Distance(f64),
    /// The angle the chamfer makes with the first face, in radians.
    Angle(f64),
}

/// Which sides of a surface that stops short of another it is extended at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShortSides {
    /// Every one that comes to the other: along a line the other is cut on, or down on the other
    /// itself where the surface cuts it only as far as it reaches.
    Every,
    /// The one nearest the other alone.
    Nearest,
}

/// What of the other surface is at a [`FurtherSide`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OtherThere {
    /// A line it is cut along: the surface lies on one surface, which cuts with all of itself,
    /// extended, also where its sides stop short.
    Cut,
    /// The other as it was: the surface's faces lie on several surfaces, and it cuts only where it
    /// reaches.
    Uncut,
}

/// A side of a surface besides the one nearest another ([`ShortSides::Nearest`]) that stops short
/// of the other: what a trim that extends every side made of it.
#[derive(Clone, Debug, PartialEq)]
pub struct FurtherSide {
    /// Which of the two surfaces it is a side of, as the trim's messages name it (`first`,
    /// `second`).
    pub surface: &'static str,
    /// The middle of the side (of the first, where there are several); `None` where they couldn't
    /// be told.
    pub at: Option<Vec3>,
    /// Why the surface is not extended there; `None` where it is.
    pub left_short: Option<String>,
    /// Whether the surface is not extended at its side nearest the other: that side can't be, or
    /// would come down beside the other and meet nothing, so extended there alone the two don't
    /// meet.
    pub nearest_let_go: bool,
    /// What of the other is there.
    pub there: OtherThere,
}

impl FurtherSide {
    /// What a feature says where the surface is left short at this side: which side and why, and
    /// where the other is cut there, that the two don't meet. `None` where it is extended.
    #[must_use]
    pub fn note(&self) -> Option<String> {
        let why = self.left_short.as_ref()?;
        let at = self.at.map_or_else(|| "another side".to_string(), |p| format!("its side at ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z));
        Some(match self.there {
            OtherThere::Cut => format!(
                "the {} surface is extended at one side only: {at} stops short of the other too, where the other is cut, but is left short: {why}; \
                 the other's cut there has no edge to meet",
                self.surface
            ),
            OtherThere::Uncut => {
                format!("the {} surface is not extended at every side: {at} heads toward the other too, but is left short: {why}", self.surface)
            }
        })
    }
}

/// Which of an edge's two faces an unequal chamfer's first size is along: the one whose outward
/// normal, at the middle of the edge, leans most along a direction, or the one sewn from a surface.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FirstFace {
    /// The direction, in the body's coordinates. `None`: their +Z, and where the two faces lean
    /// alike but for rounding, rounding says which. One that is given was carried there from
    /// another frame, so leans that differ by rounding alone count as alike, and on a body sewn
    /// from two surfaces the one sewn first takes the size (the one the rest of the seam has, on a
    /// seam across several faces), however the two were drawn.
    pub along: Option<Vec3>,
    /// The other face instead, also where the two lean alike.
    pub flip: bool,
    /// On a body sewn from two surfaces, the one (the stitch's operand) whose face takes the size
    /// at every edge between them, whichever way the faces lean: `along` is not read.
    pub sewn_from: Option<usize>,
}

impl From<bool> for FirstFace {
    /// The face that looks most along the body's +Z, the other with `flip`.
    fn from(flip: bool) -> Self {
        FirstFace { flip, ..Self::default() }
    }
}

/// The chamfer of a thread's end, as the thread knows it: the cone through the circle
/// `distance` in from the crest's circle on the end's flat face (out from it in a `bore`) and the
/// circle `depth` down the crest's wall. Millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EndChamfer {
    /// The crest's circle's centre, on the end's flat face.
    pub centre: Vec3,
    /// The end face's outward normal: the way out of the part along the thread's axis.
    pub axis: Vec3,
    /// The crest's radius at the end: a shaft's major, a hole's minor.
    pub radius: f64,
    /// How far the chamfer's foot on the end face lies in from the crest (out from it in a bore).
    pub distance: f64,
    /// How far down the crest's wall the chamfer reaches from the end face.
    pub depth: f64,
    /// Whether the thread is a hole's (the material outside the crest), not a shaft's.
    pub bore: bool,
    /// How far the crest's wall runs on from the end face, along the axis (`f64::INFINITY` where
    /// it does not matter): the cone's cut stays within it, short of a shallow hole's bottom.
    pub wall: f64,
}

/// A primitive solid, in millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Primitive {
    /// The axis-aligned box between two opposite corners.
    Box {
        /// One corner.
        a: Vec3,
        /// The opposite corner.
        b: Vec3,
    },
    /// A cylinder standing on `base`, along `axis`, `height` long.
    Cylinder {
        /// The centre of its base.
        base: Vec3,
        /// The direction it stands along.
        axis: Vec3,
        /// Its radius.
        radius: f64,
        /// Its length along `axis`.
        height: f64,
    },
    /// A sphere about `center`.
    Sphere {
        /// Its centre.
        center: Vec3,
        /// Its radius.
        radius: f64,
    },
    /// A ring torus about the z axis through `center`.
    Torus {
        /// Its centre.
        center: Vec3,
        /// The radius of the ring's centre line.
        major: f64,
        /// The radius of the ring's section.
        minor: f64,
    },
}

/// The axis a profile turns about, in the profile plane's coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Axis2 {
    /// A point on the axis.
    pub origin: Vec2,
    /// The axis's direction.
    pub dir: Vec2,
}

/// Whether two neighbouring free-form segments of a profile (conics, Béziers) are pieces of one
/// curve, such as an ellipse's quarters or a spline's spans.
pub type OneCurve<'a> = &'a dyn Fn(&Seg2, &Seg2) -> bool;

/// How an extrusion's side faces follow its profile's segments.
#[derive(Clone, Copy)]
pub enum ExtrudeSides<'a> {
    /// A side face per segment.
    AsDrawn,
    /// Each run of lines that continue one another in a straight line swept into one side face,
    /// and each run of free-form segments the predicate calls one curve swept as that curve into
    /// one wall; the side's history lists every piece under it.
    Whole(OneCurve<'a>),
}

impl std::fmt::Debug for ExtrudeSides<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ExtrudeSides::AsDrawn => "AsDrawn",
            ExtrudeSides::Whole(_) => "Whole",
        })
    }
}

/// How a revolution's faces follow its profile's segments.
#[derive(Clone, Copy)]
pub enum RevolveSides<'a> {
    /// A face per segment.
    AsDrawn,
    /// Contiguous pieces of one circle joined before the profile turns.
    JoinArcs,
    /// Each run of free-form segments the predicate calls one curve turned as that curve into
    /// one face.
    JoinFreeForm(OneCurve<'a>),
    /// Both at once: pieces of one circle joined, and each run of free-form segments the predicate
    /// calls one curve turned as that curve into one face.
    JoinArcsAndFreeForm(OneCurve<'a>),
}

impl std::fmt::Debug for RevolveSides<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            RevolveSides::AsDrawn => "AsDrawn",
            RevolveSides::JoinArcs => "JoinArcs",
            RevolveSides::JoinFreeForm(_) => "JoinFreeForm",
            RevolveSides::JoinArcsAndFreeForm(_) => "JoinArcsAndFreeForm",
        })
    }
}

/// How a tapered extrusion closes the gap its offset opens at a sharp corner of the profile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DraftCorner {
    /// Each wall continues as itself (a line's plane, an arc's cone) until it meets its
    /// neighbour: every section is the profile's curves offset and continued as themselves.
    #[default]
    PreserveCurvature,
    /// Each offset curve continues straight along its end tangent (a flat face each side).
    Tangent,
    /// An arc about the corner (a cone about it).
    Round,
}

impl DraftCorner {
    /// The three rules, in the order a dialog offers them.
    pub const ALL: [DraftCorner; 3] = [DraftCorner::PreserveCurvature, DraftCorner::Tangent, DraftCorner::Round];
}

/// How Surface Offset moves picked faces that turn sharply across an edge they share
/// (tangency-labs/solidcraft#32027).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OffsetCorners {
    /// The faces move as one sheet: across the edge each is extended until the offsets meet, or
    /// trimmed where they cross, so they keep sharing the edge.
    Extended,
    /// Each face moves on its own: across the edge the offsets come apart (or cross). Designs
    /// saved before the choice existed build this way.
    Apart,
}

/// `v` to the micrometre, without trailing zeros.
pub fn trimmed_mm(v: f64) -> String {
    let s = format!("{v:.6}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// A wall Shell left thicker than asked: a feature of the body whose faces cannot be offset by
/// the wall stays solid, and is wider than two walls (tangency-labs/solidcraft#36479). Said with
/// the result, never silently. Shown with the face's number counted from 1 (behaviour decision 98).
#[derive(Clone, Debug, PartialEq)]
pub struct ThickWall {
    /// The feature's face over the place measured, by index in the body's face order; none where
    /// the body does not say which.
    pub face: Option<usize>,
    /// The point of the hollow's wall where the wall was measured.
    pub at: Vec3,
    /// How thick the wall is there: the distance from `at` to the outside of the body.
    pub thickness: f64,
    /// The wall asked for.
    pub asked: f64,
}

impl std::fmt::Display for ThickWall {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // to a hundredth: a place to look at, not a number to model with
        let place = |v: f64| trimmed_mm((v * 100.0).round() / 100.0 + 0.0);
        let asked = trimmed_mm(self.asked);
        let face = self.face.map_or_else(|| "a face".to_owned(), |i| format!("face {}", solidcraft_values::numbering::shown(i)));
        write!(
            f,
            "the wall under {face} is {:.2} mm thick at ({}, {}, {}), not {asked} mm: that face cannot be moved in by {asked} mm, so the body stays solid under it",
            self.thickness,
            place(self.at.x),
            place(self.at.y),
            place(self.at.z)
        )
    }
}

/// Two faces Surface Offset moved through each other (tangency-labs/solidcraft#40106): they share no
/// edge, so nothing trims their offsets where they cross, and the new sheet passes through itself.
/// Said with the result, which is built as asked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OffsetsCross {
    /// The two faces whose offsets cross, by index in the face order of the body they were picked
    /// on, ascending.
    pub faces: [usize; 2],
    /// A point where the offsets cross.
    pub at: Vec3,
}

/// Picked faces Surface Offset moved apart though [`OffsetCorners::Extended`] asked them
/// joined (tangency-labs/solidcraft#32027): the joined offset could not be made of them (it
/// could not be closed, would leave a face out, or the faces cannot be joined as they are: they
/// face different ways, or three share an edge), so these faces are offset each on its own, as
/// [`OffsetCorners::Apart`] moves them. Said with the result, never silently, and never a
/// refusal of what the face-by-face offset builds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OffsetKeptApart {
    /// The picked faces moved apart, by index in the body's face order.
    pub faces: Vec<usize>,
    /// What the joined construction found, in its own words: a gap's kind (`CurveOffSheet`,
    /// `EndpointMismatch`, ...), those of a step of it that failed, or
    /// [`Self::FACE_VANISHES`] (a face its neighbours' offsets trim away, or one turned inside
    /// out). The note's text says it in the user's.
    pub defect: String,
    /// The step of the construction that could not join them ("the raw offset surface (S2)",
    /// "the arrangement (S3)", ...); none for a face it would leave nothing of.
    pub stage: Option<String>,
    /// The kind of the kernel error that step stopped on (`failed`, `not_converged`, ...);
    /// none for a gap S2's closedness check found, or a face left with nothing. For
    /// [`Self::JOIN_FAILED`], the error's own words.
    pub cause: Option<String>,
    /// Beside a gap S2's closedness check found: the kind of the failure that left an unmoved
    /// copy of a face there unextended (`offset_folds`, ...). Context, not the gap's proved
    /// cause.
    pub unextended: Option<String>,
    /// A face of the body beside the gap (the face trimmed away), where the construction names
    /// one.
    pub face: Option<usize>,
    /// The body's edge at the gap, where the construction names one.
    pub edge: Option<usize>,
}

impl OffsetKeptApart {
    /// [`Self::defect`] for a face its neighbours' offsets would leave nothing of (the
    /// construction's `SheetFaceVanishes`).
    pub const FACE_VANISHES: &'static str = "SheetFaceVanishes";
    /// [`Self::defect`] for neighbours that face different ways across the edge they share
    /// ([`Self::edge`]); which of the two is turned is the user's to say, so no face is named.
    pub const FACING_APART: &'static str = "FacesFacingApart";
    /// [`Self::defect`] for an edge ([`Self::edge`]) three or more of the faces share (the
    /// construction's `SheetNonManifold`), so which offsets meet across it is not decided.
    pub const EDGE_OF_THREE: &'static str = "SheetNonManifold";
    /// [`Self::defect`] for a closed set of the faces beside an open sheet of them (the
    /// construction's `SheetClosedBesideOpen`): [`Self::face`] is in the closed set.
    pub const CLOSED_BESIDE_OPEN: &'static str = "SheetClosedBesideOpen";
    /// [`Self::defect`] for faces whose offsets would every one be trimmed away by their
    /// neighbours' (the construction's `SheetOffsetEmpty`).
    pub const NOTHING_LEFT: &'static str = "SheetOffsetEmpty";
    /// [`Self::defect`] for a joined offset that stopped on an error of its own, not a stop or a
    /// cancel: [`Self::cause`] holds the error's words.
    pub const JOIN_FAILED: &'static str = "JoinFailed";
}

impl std::fmt::Display for OffsetKeptApart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Faces and edges by their numbers counted from 1 (behaviour decision 98); the fields keep
        // their indices from 0.
        let shown = solidcraft_values::numbering::shown;
        let faces: Vec<String> = self.faces.iter().map(|&i| shown(i).to_string()).collect();
        let named = |what: &str, i: Option<usize>| i.map_or_else(|| format!("one {what}"), |i| format!("{what} {}", shown(i)));
        write!(f, "faces {} kept apart: ", faces.join(", "))?;
        match self.defect.as_str() {
            Self::FACE_VANISHES => return write!(f, "joined, nothing of {}'s offset would be left", named("face", self.face)),
            Self::FACING_APART => {
                return match self.edge {
                    Some(edge) => write!(f, "the faces either side of edge {} face different ways", shown(edge)),
                    None => write!(f, "two neighbouring faces face different ways"),
                }
                .and_then(|()| write!(f, ", so their offsets cannot be joined there; Reverse Normal on one of them joins them"));
            }
            Self::EDGE_OF_THREE => {
                return write!(f, "{} bounds three or more of them, so which offsets meet across it is not decided", named("edge", self.edge));
            }
            Self::CLOSED_BESIDE_OPEN => {
                return write!(
                    f,
                    "{} is in a closed set of them beside an open sheet of them, which are not joined as one",
                    named("face", self.face)
                );
            }
            Self::NOTHING_LEFT => return write!(f, "joined, every face's offset would be trimmed away by its neighbours'"),
            Self::JOIN_FAILED => {
                return match &self.cause {
                    Some(words) => write!(f, "the joined offset could not be made ({words})"),
                    None => write!(f, "the joined offset could not be made"),
                };
            }
            _ => {}
        }
        write!(f, "the joined offset could not be closed")?;
        match (self.face, self.edge) {
            (Some(face), Some(edge)) => write!(f, " at edge {} of face {}", shown(edge), shown(face))?,
            (Some(face), None) => write!(f, " at face {}", shown(face))?,
            (None, Some(edge)) => write!(f, " at edge {}", shown(edge))?,
            (None, None) => {}
        }
        // the construction's own name for what it found, in the user's words where it has
        // some, with the step, its own name and the kernel error's kind; else the step, the
        // kernel error's kind and where it came from
        let found = match self.defect.as_str() {
            "CurveOffSheet" => Some("an edge could not be proved to lie on its faces"),
            "EndpointMismatch" => Some("an edge does not reach its corner"),
            defect if defect.contains("collapsed") => Some("a face closes to nothing there"),
            defect if defect.contains("turns over") => Some("the neighbouring faces' offsets meet past that edge"),
            defect if defect.contains("lamina convention") => Some("a corner at a free edge could not be solved"),
            _ => None,
        };
        let stage = self.stage.as_deref().unwrap_or("the construction");
        match (found, &self.cause) {
            (Some(words), Some(kind)) => write!(f, ": {words} (in {stage}: {}, {kind})", self.defect)?,
            (Some(words), None) => write!(f, ": {words} (in {stage}: {})", self.defect)?,
            (None, Some(kind)) => write!(f, ": {stage} stopped ({kind}, in {})", self.defect)?,
            (None, None) => write!(f, ": {stage} found {}", self.defect)?,
        }
        match &self.unextended {
            Some(failure) => write!(f, "; beside it a face's unmoved copy was not extended ({failure})"),
            None => Ok(()),
        }
    }
}

/// The inner loops (holes) Untrim takes away from a face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum UntrimHoles<'a> {
    /// Every inner loop of the face.
    All,
    /// The inner loops nearest these points (on or near their edges); none keeps every hole.
    At(&'a [Vec3]),
}

/// What Untrim does with a face's outer boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UntrimOuter {
    /// Kept as it is.
    Kept,
    /// Back on the surface's natural bounds: a free-form surface's own, an analytic surface's the
    /// face's own span.
    Span,
    /// As [`UntrimOuter::Span`], and a surface of revolution (a cylinder, cone, sphere, torus)
    /// grown past the face's span to its full turn, and to its poles, wherever it closes; a
    /// direction that doesn't close (a cylinder's height) keeps the span (#34053).
    Full,
}

impl From<bool> for UntrimOuter {
    /// `true`: [`UntrimOuter::Span`] (what `outer` asked before [`UntrimOuter::Full`]); `false`:
    /// [`UntrimOuter::Kept`].
    fn from(outer: bool) -> Self {
        if outer { Self::Span } else { Self::Kept }
    }
}

/// A tapered extrusion of one region: from `from` to `to` along `dir_sign` × the plane's normal,
/// the region being the section at 0, its sides sloping by `angle` (radians, positive grows the
/// section). With a `foot` (a height, less than `to - from`) the sides stand straight for that
/// height above `from` and only then slope.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Taper {
    /// Where the solid starts, along the direction.
    pub from: f64,
    /// Where it ends.
    pub to: f64,
    /// The straight height above `from` before the sides slope.
    pub foot: f64,
    /// `1` along the plane's normal, `-1` against it.
    pub dir_sign: f64,
    /// The sides' slope, in radians.
    pub angle: f64,
    /// How sharp corners close.
    pub corner: DraftCorner,
}

/// What splits a body's faces, with `F` the kernel's body.
pub enum SplitTool<'a, F> {
    /// A plane (unbounded).
    Plane(Plane),
    /// The surface of another body's face (`face` in that body's face order), extended. Split
    /// Body by a face of a surface body joined tangentially to others cuts with their smooth
    /// sheet as it is, or with the whole sheet where that does not cut through.
    Face {
        /// The body the face is on.
        body: &'a F,
        /// The face, in that body's face order.
        face: usize,
    },
    /// Sketch curves (chains of segments in `plane`) swept along `along` (none: the plane's
    /// normal); each curve splits on its own, an open one extended past its ends.
    Curves {
        /// The sketch plane.
        plane: Plane,
        /// The chains of segments.
        curves: Vec<Vec<Seg2>>,
        /// The direction they are swept along.
        along: Option<Vec3>,
        /// For each chain, for each of its segments, whether it is a span of the same spline or
        /// ellipse as the segment before it (a closed chain's last comes before its first): such
        /// a run cuts flat faces as one curve, where it does not meet itself. A chain or segment
        /// with no entry is its own.
        one_curve: Vec<Vec<bool>>,
    },
    /// Curves in space (3D sketch curves), each its exact segments end to end swept along its
    /// own direction; each splits on its own, an open one extended past its ends along its end
    /// tangents.
    Curves3d {
        /// The curves, each with its sweep direction.
        wires: Vec<SweptCurve>,
    },
}

/// A piece of a curve in space.
#[derive(Clone, Debug, PartialEq)]
pub enum SpaceSeg {
    /// A straight line from `a` to `b`.
    Line {
        /// Where it starts.
        a: Vec3,
        /// Where it ends.
        b: Vec3,
    },
    /// An arc about `center`, turning by `angle` (radians) about `axis` (right hand) from `a`.
    Arc {
        /// Where it starts.
        a: Vec3,
        /// Its centre.
        center: Vec3,
        /// The axis it turns about.
        axis: Vec3,
        /// How far it turns.
        angle: f64,
    },
    /// A free-form sketch segment (a Bézier or conic piece): `seg` on `plane`.
    Curve {
        /// The sketch plane.
        plane: Plane,
        /// The segment in that plane.
        seg: Seg2,
    },
    /// A rational Bézier span on 0…1, its homogeneous control points `(x·w, y·w, z·w, w)`.
    Bezier(Vec<[f64; 4]>),
}

/// A curve in space as a split tool: its segments end to end, and the unit direction its sheet
/// is swept along.
#[derive(Clone, Debug, PartialEq)]
pub struct SweptCurve {
    /// The segments, end to end.
    pub segs: Vec<SpaceSeg>,
    /// The unit direction the sheet is swept along.
    pub along: Vec3,
    /// The heights along `along`, below and above the curve, that its sheet spans: a closed curve
    /// lying on the faces cuts them there only, not where its sweep meets them again (the far
    /// side of a cylinder). `None`: the sheet runs on without end.
    pub span: Option<[f64; 2]>,
}

impl<F> Clone for SplitTool<'_, F> {
    fn clone(&self) -> Self {
        match self {
            SplitTool::Plane(p) => SplitTool::Plane(*p),
            SplitTool::Face { body, face } => SplitTool::Face { body, face: *face },
            SplitTool::Curves { plane, curves, along, one_curve } => {
                SplitTool::Curves { plane: *plane, curves: curves.clone(), along: *along, one_curve: one_curve.clone() }
            }
            SplitTool::Curves3d { wires } => SplitTool::Curves3d { wires: wires.clone() },
        }
    }
}

impl<F: std::fmt::Debug> std::fmt::Debug for SplitTool<'_, F> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SplitTool::Plane(p) => f.debug_tuple("Plane").field(p).finish(),
            SplitTool::Face { body, face } => f.debug_struct("Face").field("body", body).field("face", face).finish(),
            SplitTool::Curves { plane, curves, along, one_curve } => {
                f.debug_struct("Curves").field("plane", plane).field("curves", curves).field("along", along).field("one_curve", one_curve).finish()
            }
            SplitTool::Curves3d { wires } => f.debug_struct("Curves3d").field("wires", wires).finish(),
        }
    }
}

/// What a trim keeps.
#[derive(Clone, Copy, Debug)]
pub enum TrimKeep<'a> {
    /// Every piece on the side of the tool this point is on. A tool of several sketch curves
    /// has no one side: the region the point picks is kept.
    Side(Vec3),
    /// The regions the points pick (a region: the pieces that hang together once the tool has
    /// cut the body, each picked by the piece nearest a point).
    Regions(&'a [Vec3]),
    /// [`TrimKeep::Regions`] at the points `at`, of a body the tool has to cut whole: its corners
    /// `off` from what is kept. A bounded tool face that parts less (it cuts one of several walls
    /// through and ends on that wall's rim) is continued to the others. This asks for the
    /// continuation and promises no more: where the tool misses a wall altogether, that wall comes
    /// back whole if a point picks it, so the caller checks how far the result reaches.
    CutOff {
        /// The points that pick what is kept, on the body itself.
        at: &'a [Vec3],
        /// Corners of the body, on it as well.
        off: &'a [Vec3],
    },
}

impl TrimKeep<'_> {
    /// The points that pick what is kept.
    pub fn points(&self) -> &[Vec3] {
        match self {
            TrimKeep::Side(p) => std::slice::from_ref(p),
            TrimKeep::Regions(at) | TrimKeep::CutOff { at, .. } => at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The notes for faces the joined offset cannot take as they are (#32959: kept apart, never
    /// refused) say why in the user's words, naming the face or edge, and point at nothing the
    /// Surface Offset window lacks.
    ///
    /// Test change (port, behaviour decision 98, APP-1): main's words named the faces and edges
    /// by their indices from 0 ("faces 0, 1, 2", "edge 3", "face 2"). Messages name them by their
    /// numbers counted from 1, so the same fields (faces 0, 1, 2; edge 3 or 4; face 2) read
    /// "faces 1, 2, 3", "edge 4" or "edge 5", "face 3"; the note's data keeps the indices.
    #[test]
    fn kept_apart_notes_for_faces_that_cannot_be_joined_say_why() {
        let note = |defect: &str, face: Option<usize>, edge: Option<usize>, cause: Option<&str>| {
            OffsetKeptApart {
                faces: vec![0, 1, 2],
                defect: defect.to_owned(),
                stage: None,
                cause: cause.map(str::to_owned),
                unextended: None,
                face,
                edge,
            }
            .to_string()
        };
        assert_eq!(
            note(OffsetKeptApart::FACING_APART, None, Some(3), None),
            "faces 1, 2, 3 kept apart: the faces either side of edge 4 face different ways, so their offsets cannot be joined \
             there; Reverse Normal on one of them joins them"
        );
        assert_eq!(
            note(OffsetKeptApart::EDGE_OF_THREE, None, Some(4), None),
            "faces 1, 2, 3 kept apart: edge 5 bounds three or more of them, so which offsets meet across it is not decided"
        );
        assert_eq!(
            note(OffsetKeptApart::CLOSED_BESIDE_OPEN, Some(2), None, None),
            "faces 1, 2, 3 kept apart: face 3 is in a closed set of them beside an open sheet of them, which are not joined as one"
        );
        assert_eq!(
            note(OffsetKeptApart::NOTHING_LEFT, None, None, None),
            "faces 1, 2, 3 kept apart: joined, every face's offset would be trimmed away by its neighbours'"
        );
        assert_eq!(
            note(OffsetKeptApart::JOIN_FAILED, None, None, Some("the operation failed: SMLib offset: check")),
            "faces 1, 2, 3 kept apart: the joined offset could not be made (the operation failed: SMLib offset: check)"
        );
        for defect in [OffsetKeptApart::FACING_APART, OffsetKeptApart::EDGE_OF_THREE, OffsetKeptApart::CLOSED_BESIDE_OPEN] {
            assert!(!note(defect, None, None, None).contains("apart\""), "no option the window lacks");
        }
    }

    /// A kept-apart note the construction's defect is recognised for keeps the readable words
    /// and adds the defect itself and the kernel error's kind (#33080: the stage and the cause
    /// are reported), and a failure found beside the gap as context after them.
    ///
    /// Test change (port, behaviour decision 98, APP-1): faces 0, 1, edge 4 and face 1 by their
    /// numbers counted from 1: "faces 1, 2", "edge 5 of face 2" (main: "faces 0, 1", "edge 4 of
    /// face 1"); the data is unchanged.
    #[test]
    fn a_recognised_kept_apart_note_keeps_its_defect_cause_and_context() {
        let note = |defect: &str, cause: Option<&str>, unextended: Option<&str>| OffsetKeptApart {
            faces: vec![0, 1],
            defect: defect.to_owned(),
            stage: Some("the raw offset surface (S2)".to_owned()),
            cause: cause.map(str::to_owned),
            unextended: unextended.map(str::to_owned),
            face: Some(1),
            edge: Some(4),
        };
        assert_eq!(
            note("trim_curve_between_points collapsed a line onto a zero-length span", Some("failed"), None).to_string(),
            "faces 1, 2 kept apart: the joined offset could not be closed at edge 5 of face 2: a face closes to nothing there \
             (in the raw offset surface (S2): trim_curve_between_points collapsed a line onto a zero-length span, failed)"
        );
        let mut gap = note("CurveOffSheet", None, Some("offset_folds"));
        gap.stage = Some("the closedness check (S2)".to_owned());
        assert_eq!(
            gap.to_string(),
            "faces 1, 2 kept apart: the joined offset could not be closed at edge 5 of face 2: an edge could not be proved to \
             lie on its faces (in the closedness check (S2): CurveOffSheet); beside it a face's unmoved copy was not extended \
             (offset_folds)"
        );
    }
}
