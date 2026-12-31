//! The body-making operations: primitives, extrude and revolve, booleans, blends and offsets
//! ([`Modelling`]), with their inputs.

use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use solidcore_record::brep::history::FaceProv;

use crate::Backend;
use crate::assembly::Assembly;
use crate::sweep::{Helix, PathSpan, PointPath, RailFit, SolidMotion, SweepOptions};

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

/// What a lone constant-radius round bigger than a face beside its edge does at that face's far
/// edge (#30466).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FilletOverflow {
    /// The round keeps the far edge: the ball stays tangent to the other face and passes
    /// through the edge, so the edge and the face beyond it stay where they are.
    #[default]
    KeepEdges,
    /// The round rolls past the far edge on the face continued and is trimmed where it meets
    /// the face beyond, swallowing the edge (how fillets were built before #30466).
    RollPast,
    /// As [`FilletOverflow::KeepEdges`], and a round filling an inner corner whose contact line
    /// leaves its face partway across a sharp edge and comes back across it rolls on that edge
    /// between the two crossings, or up to the point where its face closes at the end of the
    /// picked edges. Only to build again a round that was refused (#16948).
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

/// What a feature chose for its rounds and chamfers besides their edges and sizes, handed to each
/// method of [`HeldKernel`](crate::HeldKernel) that rounds or chamfers edges. The default is how
/// blends were built before there were choices, and what a call outside a feature gets.
///
/// A kernel that would build a shape otherwise than chosen says so (`None`, or
/// [`BackendError::Unsupported`](crate::BackendError::Unsupported) naming the choice) instead of
/// building it: a saved design would change without a word. A choice that makes no difference to
/// the shape asked (a corner's type where no chamfers meet) needs no answer. To be told of a
/// choice added later, take the struct apart by all its fields, without `..`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlendChoices {
    /// What a round or chamfer bigger than a face beside its edge does at that face's far edge.
    pub overflow: FilletOverflow,
    /// How equal chamfers close a corner where every edge meeting it is chamfered.
    pub chamfer_corner: ChamferCorner,
    /// A blend that reaches a closed cavity is refused rather than opening it: the caller answers
    /// the refusal with a smaller or a tapered blend.
    pub voids_kept: bool,
    /// A chamfer of a knife edge (two faces tangent along it, folded back on each other) is the
    /// chord between the contacts of the ball of radius the distance, as chamfers saved before
    /// their sizes were measured exactly were built; `false`: its distances are measured along its
    /// faces, as on any other edge.
    pub chamfers_as_before: bool,
}

impl Default for BlendChoices {
    fn default() -> Self {
        Self { overflow: FilletOverflow::RollPast, chamfer_corner: ChamferCorner::Mitre, voids_kept: false, chamfers_as_before: false }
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
    /// The axis-aligned box `size` from `corner`, its face at y = `size.y` spanning x in `top_x`
    /// and z in `top_z` (each `[low, high]`, from `corner`). A span past the box flares that face
    /// outward; a collapsed span makes it an edge; both collapsed is a pyramid, refused.
    Wedge {
        /// The box's corner at its lowest x, y and z.
        corner: Vec3,
        /// The box's lengths along x, y and z.
        size: Vec3,
        /// The x span of the face at y = `size.y`.
        top_x: [f64; 2],
        /// The z span of the face at y = `size.y`.
        top_z: [f64; 2],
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
    /// [`RevolveSides::JoinArcs`] and [`RevolveSides::JoinFreeForm`] together: contiguous pieces
    /// of one circle joined, and each run of free-form segments the predicate calls one curve
    /// turned as that curve into one face.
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

/// A wall Shell left thicker than asked: a feature of the body whose faces cannot be offset by
/// the wall stays solid, and is wider than two walls (tangency-labs/solidcraft#36479). Said with
/// the result, never silently.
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
    /// How far in the face had to move for it: the whole wall, or the part of it on that side.
    pub moved: f64,
}

impl ThickWall {
    /// This wall with `more` grown on its other side, as asked: a shell to both sides.
    #[must_use]
    pub fn grown_by(self, more: f64) -> Self {
        Self { thickness: self.thickness + more, asked: self.asked + more, ..self }
    }
}

impl std::fmt::Display for ThickWall {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // to a hundredth: a place to look at, not a number to model with
        let place = |v: f64| crate::fit::trimmed_mm((v * 100.0).round() / 100.0 + 0.0);
        let (asked, moved) = (crate::fit::trimmed_mm(self.asked), crate::fit::trimmed_mm(self.moved));
        let face = self.face.map_or_else(|| "a face".to_owned(), |i| format!("face {i}"));
        write!(
            f,
            "the wall under {face} is {:.2} mm thick at ({}, {}, {}), not {asked} mm: that face cannot be moved in by {moved} mm, so the body stays solid under it",
            self.thickness,
            place(self.at.x),
            place(self.at.y),
            place(self.at.z)
        )
    }
}

/// An outer round whose inside corner Shell left sharp: the wall leaves its inside round a radius
/// smaller than any the kernel builds (tangency-labs/solidcraft#30027).
#[derive(Clone, Debug, PartialEq)]
pub struct SharpInside {
    /// The round's face, by index in the face order of the body shelled; none where the body does not
    /// say which.
    pub face: Option<usize>,
    /// A point of the round; none where the kernel found none.
    pub at: Option<Vec3>,
    /// The radius left for the inside round (mm): the outer round's less the wall.
    pub radius: f64,
    /// The least radius the kernel builds a round with on the body (mm).
    pub least: f64,
}

/// What Shell made otherwise than asked, to say with the result, never silently: nothing for most
/// shells.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShellNotes {
    /// Each place where the wall is thicker than asked.
    pub walls: Vec<ThickWall>,
    /// The outer rounds whose inside corner is sharp. A round no larger than the wall is not one
    /// of them: its inside corner is sharp in any shell.
    pub sharp_inside: Vec<SharpInside>,
}

impl ShellNotes {
    /// The most faces the note of the sharp corners lists.
    const LISTED: usize = 12;

    /// The notes in the user's words: one for each wall, and one for all the sharp corners.
    pub fn said(&self) -> Vec<String> {
        self.walls.iter().map(ToString::to_string).chain(self.sharp_corners_said()).collect()
    }

    fn sharp_corners_said(&self) -> Option<String> {
        let first = self.sharp_inside.first()?;
        let radii = self.sharp_inside.iter().map(|c| c.radius);
        let (low, high) = radii.fold((first.radius, first.radius), |(low, high), v| (low.min(v), high.max(v)));
        let least = self.sharp_inside.iter().map(|c| c.least).fold(first.least, f64::min);
        let mm = |v: f64, digits: usize| {
            let text = format!("{v:.digits$}");
            text.trim_end_matches('0').trim_end_matches('.').to_owned()
        };
        // six decimals, or as many as show that something is left, that it is below the limit, and
        // the limit itself: rounded down it would not be enough
        let whole = |v: f64, d: usize| mm(v, d).parse::<f64>().is_ok_and(|said| (said - v).abs() <= 1e-6 * v);
        let digits = (6..15).find(|&d| mm(low, d) != "0" && mm(high, d) != mm(least, d) && whole(least, d)).unwrap_or(15);
        let (low, high, least) = (mm(low, digits), mm(high, digits), mm(least, digits));
        let radius = if low == high { low } else { format!("{low} to {high}") };
        let mut said = format!(
            "Some inside corners were left sharp because their remaining round radius ({radius} mm) is below the supported limit ({least} mm). Make the outer round equal to the wall, or larger than it by at least the limit."
        );
        let faces: std::collections::BTreeSet<usize> = self.sharp_inside.iter().filter_map(|c| c.face).collect();
        if !faces.is_empty() {
            let listed = faces.iter().take(Self::LISTED).map(ToString::to_string).collect::<Vec<_>>().join(", ");
            let more = match faces.len().saturating_sub(Self::LISTED) {
                0 => String::new(),
                n => format!(" and {n} more"),
            };
            let word = if faces.len() == 1 { "face" } else { "faces" };
            said.push_str(&format!(" Outer rounds: {word} {listed}{more} of the body before the shell."));
        }
        Some(said)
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
        let faces: Vec<String> = self.faces.iter().map(ToString::to_string).collect();
        let named = |what: &str, i: Option<usize>| i.map_or_else(|| format!("one {what}"), |i| format!("{what} {i}"));
        write!(f, "faces {} kept apart: ", faces.join(", "))?;
        match self.defect.as_str() {
            Self::FACE_VANISHES => return write!(f, "joined, nothing of {}'s offset would be left", named("face", self.face)),
            Self::FACING_APART => {
                return match self.edge {
                    Some(edge) => write!(f, "the faces either side of edge {edge} face different ways"),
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
            (Some(face), Some(edge)) => write!(f, " at edge {edge} of face {face}")?,
            (Some(face), None) => write!(f, " at face {face}")?,
            (None, Some(edge)) => write!(f, " at edge {edge}")?,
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
            defect if defect.contains("runs on past") => {
                Some("its offset runs through another face's offset and out past that face, so where it ends is not decided")
            }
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
    /// The surface of another body's face (`face` in that body's face order), extended: a plane,
    /// a cylinder or a cone runs on by itself; a bounded surface (a spline's) is continued
    /// straight past the edges of its box where its cut would end inside what it cuts. A side
    /// that can't be continued there (a round, a sweep or a ball patch is never continued)
    /// leaves the face as it reaches: a cut that then stops short is refused with the reason.
    /// Split Body by a face of a surface body joined tangentially to others cuts with their
    /// smooth sheet as it is, or with the whole sheet where that does not cut through. Only
    /// then, and only for a face alone (a one-face surface body, or a solid's face), does it
    /// cut with the face continued; a face of a sheet of several surfaces (smooth, or joined
    /// across a crease) is never continued. Where the continued stage is not tried, or is
    /// needed and the face can't be continued, Split Body returns what the earlier stages gave:
    /// the body whole where they left it whole, as for a tool that misses it, or the error of
    /// the cut by the face as it reaches where that failed. Work stopped (cancelled, or out of
    /// fuel) is passed on as stopped either way. `split_body_not_continued` (the kernel's
    /// unrouted call) says why a face alone wasn't continued, and the Split Body command
    /// refuses with it.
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

/// The body-making operations of one kernel ([`crate::OpKind`]'s primitives, `Extrude` to
/// `Split`).
///
/// Edges and faces are picked by points, as the application picks them: the edge or face nearest
/// each point.
pub trait Modelling: Backend {
    /// A primitive solid.
    fn primitive(&self, p: &Primitive) -> Result<Self::Form, Self::Error>;
    /// `regions` on `plane`, extruded from `start` to `end` along its normal: one body per
    /// region that stays apart, with side faces as `sides` says.
    fn extrude(&self, plane: &Plane, regions: &[Region2], start: f64, end: f64, sides: ExtrudeSides<'_>) -> Result<Vec<Self::Form>, Self::Error>;
    /// The material of `regions` on `plane` (overlapping ones merged) extruded from `start` to
    /// `end` along its normal, as one body.
    fn extrude_material(&self, plane: &Plane, regions: &[Region2], start: f64, end: f64) -> Result<Self::Form, Self::Error>;
    /// One region on `plane` extruded with sloping sides ([`Taper`]).
    fn extrude_tapered(&self, plane: &Plane, region: &Region2, taper: &Taper) -> Result<Self::Form, Self::Error>;
    /// `regions` on `plane`, turned by `angle` (radians) about `axis`. `whole` asks for the whole
    /// revolution's form where the angle is a full turn; `sides` how the faces follow the profile.
    fn revolve(
        &self,
        plane: &Plane,
        regions: &[Region2],
        axis: Axis2,
        angle: f64,
        whole: bool,
        sides: RevolveSides<'_>,
    ) -> Result<Vec<Self::Form>, Self::Error>;
    /// Whether the material of the solids `parts`, placed in one frame, is its own mirror image
    /// in the plane through `origin` square to `normal`, decided on their faces and edges.
    /// `None` from a kernel that does not decide this.
    fn mirror_symmetric(&self, _parts: &[&Self::Form], _origin: Vec3, _normal: Vec3) -> Result<Option<bool>, Self::Error> {
        Ok(None)
    }
    /// `a` with `b` by `op`. `None` when nothing is left.
    fn boolean(&self, a: &Self::Form, b: &Self::Form, op: BoolOp) -> Result<Option<Self::Form>, Self::Error>;
    /// Constant-radius rounds of the edges nearest `edges`, turning at side edges as `turn` says.
    fn fillet(&self, body: &Self::Form, edges: &[Vec3], radius: f64, turn: FilletTurn) -> Result<Self::Form, Self::Error>;
    /// [`Modelling::fillet`], with the picks whose edges are gone: where some rounds overflow
    /// their faces those are built first, and a picked edge one of them removes whole is not
    /// rounded; a single concave round running off the flat face it rolls on carries that face
    /// on. The picks left out come back with the body.
    fn fillet_removing(&self, body: &Self::Form, edges: &[Vec3], radius: f64, turn: FilletTurn) -> Result<(Self::Form, Vec<Vec3>), Self::Error>;
    /// Each edge nearest `edges` rounded at its own radius (`radii` in `edges`' order), in one
    /// blend.
    fn fillet_each(&self, body: &Self::Form, edges: &[Vec3], radii: &[f64], turn: FilletTurn) -> Result<Self::Form, Self::Error>;
    /// Constant-radius rounds set back from the corners at the vertices nearest each point by
    /// its distance, with a patch between the rounds there.
    fn fillet_setback(&self, body: &Self::Form, edges: &[Vec3], radius: f64, setbacks: &[(Vec3, f64)]) -> Result<Self::Form, Self::Error>;
    /// An equal chamfer of the edges nearest `edges`.
    fn chamfer(&self, body: &Self::Form, edges: &[Vec3], distance: f64) -> Result<Self::Form, Self::Error>;
    /// [`Modelling::chamfer`], and where a single concave chamfer runs off the flat face it
    /// rolls on, that face carried on.
    fn chamfer_carrying_face(&self, body: &Self::Form, edges: &[Vec3], distance: f64) -> Result<Self::Form, Self::Error>;
    /// An unequal chamfer: `d1` along the first face (the one facing up most, the other with
    /// `flip`), the second side by distance or angle.
    fn chamfer_sides(&self, body: &Self::Form, edges: &[Vec3], d1: f64, side: ChamferSide, flip: bool) -> Result<Self::Form, Self::Error>;
    /// A thread's end chamfered ([`EndChamfer`]): the same construction as an equal chamfer of a
    /// rim a modelled thread's groove crosses, so a thread's chamfered end and a chamfer of its
    /// rim after it are one result.
    fn chamfer_end(&self, body: &Self::Form, end: &EndChamfer) -> Result<Self::Form, Self::Error>;
    /// [`Modelling::chamfer_sides`], carrying a flat face on as [`Modelling::chamfer_carrying_face`].
    fn chamfer_sides_carrying_face(
        &self,
        body: &Self::Form,
        edges: &[Vec3],
        d1: f64,
        side: ChamferSide,
        first: impl Into<FirstFace>,
    ) -> Result<Self::Form, Self::Error>;
    /// The body hollowed to `thickness`, open at the faces nearest `open`.
    fn shell(&self, body: &Self::Form, open: &[Vec3], thickness: f64) -> Result<Self::Form, Self::Error>;
    /// [`Modelling::shell`], with what it made otherwise than asked. A kernel that does not say
    /// gives none.
    fn shell_noted(&self, body: &Self::Form, open: &[Vec3], thickness: f64) -> Result<(Self::Form, ShellNotes), Self::Error> {
        self.shell(body, open, thickness).map(|made| (made, ShellNotes::default()))
    }
    /// The body hollowed with walls of `thickness` grown out of its faces, open at the faces nearest
    /// `open`. Its history is over the body twice: the walls' outside and what is left of the opened
    /// faces from the first, the walls' inside, where the faces were, from the second. With each
    /// place where it left the wall thicker than asked, in a hollow of the body. A kernel without
    /// such a shell gives none.
    #[allow(clippy::type_complexity)]
    fn shell_outward(&self, _body: &Self::Form, _open: &[Vec3], _thickness: f64) -> Result<Option<(Self::Form, Vec<ThickWall>)>, Self::Error> {
        Ok(None)
    }
    /// A sheet thickened to `thickness`, to both sides when `symmetric`.
    fn thicken(&self, sheet: &Self::Form, thickness: f64, symmetric: bool) -> Result<Self::Form, Self::Error>;
    /// The faces nearest `at` moved `distance` along their normals.
    fn offset_faces(&self, body: &Self::Form, at: &[Vec3], distance: f64) -> Result<Self::Form, Self::Error>;
    /// Rotate one face's support by `angle` radians about the axis through `origin`, then
    /// translate it (mm). Adjacent faces stay on their own supports.
    fn transform_face(&self, body: &Self::Form, at: Vec3, translate: Vec3, origin: Vec3, axis: Vec3, angle: f64) -> Result<Self::Form, Self::Error>;
    /// The faces nearest `faces` tilted by `angle` about their line on the `neutral` plane, so
    /// that they lean in (positive angle) going along `pull`.
    fn draft(&self, body: &Self::Form, faces: &[Vec3], neutral: &Plane, pull: Vec3, angle: f64) -> Result<Self::Form, Self::Error>;
    /// The faces `faces` (in the body's face order) split where `tool` meets them, the solid
    /// unchanged, with the body face each face of the result came from.
    fn split_faces(&self, body: &Self::Form, faces: &[usize], tool: &SplitTool<'_, Self::Form>) -> Result<(Self::Form, Vec<usize>), Self::Error>;
    /// The body split into the closed parts on either side of `tool`, those on its back first.
    fn split_body(&self, body: &Self::Form, tool: &SplitTool<'_, Self::Form>) -> Result<Vec<Self::Form>, Self::Error>;
    /// The body split by `sheet`'s faces `faces` exactly as they are, never extended, `face`
    /// giving the sides; refused unless they cut it into closed solids.
    fn split_body_by_faces(&self, body: &Self::Form, sheet: &Self::Form, face: usize, faces: &[usize]) -> Result<Vec<Self::Form>, Self::Error>;
    /// The body split by every face of the surface body `sheet` exactly as it is, where that
    /// cuts it into closed solids (`None` where it doesn't), `face` giving the sides.
    fn split_body_by_sheet_where_it_cuts(&self, body: &Self::Form, sheet: &Self::Form, face: usize) -> Result<Option<Vec<Self::Form>>, Self::Error>;
    /// A surface body cut where `tool` meets it, keeping what `keep` says.
    fn trim_keep(&self, body: &Self::Form, tool: &SplitTool<'_, Self::Form>, keep: TrimKeep<'_>) -> Result<Self::Form, Self::Error>;
    /// A planar region on `plane` swept along `path` (segments end to end), as `options` say,
    /// its walls following the profile's segments as `sides` says, as an extrusion's do (a
    /// profile placed at stations along the path, by a twist, an end scale, rails or a direction,
    /// may keep its own walls).
    fn sweep(
        &self,
        plane: &Plane,
        region: &Region2,
        path: &[PathSpan],
        options: &SweepOptions,
        sides: ExtrudeSides<'_>,
    ) -> Result<Self::Form, Self::Error>;
    /// A planar region swept along a path through 3D sketch curves, as `options` say.
    fn sweep_points(&self, plane: &Plane, region: &Region2, path: &PointPath, options: &SweepOptions) -> Result<Self::Form, Self::Error>;
    /// A planar region's outer loop swept along a helix.
    fn sweep_helix(&self, plane: &Plane, region: &Region2, helix: &Helix<'_>) -> Result<Self::Form, Self::Error>;
    /// Everything `body` passes through as `motion` carries it (its swept volume), the body
    /// unchanged. A cut, a join or a new body is the caller's boolean on the result.
    fn swept_volume(&self, body: &Self::Form, motion: &SolidMotion) -> Result<Self::Form, Self::Error>;
    /// [`Modelling::swept_volume`] where the kernel joins it directly, refused where only a slower
    /// way round would: for asking what the motion meets, with [`Modelling::swept_parts`] where it
    /// is refused. By default the swept volume itself.
    fn swept_volume_direct(&self, body: &Self::Form, motion: &SolidMotion) -> Result<Self::Form, Self::Error> {
        self.swept_volume(body, motion)
    }
    /// Bodies that together are [`Modelling::swept_volume`], not joined: for asking what the
    /// motion meets where they do not join into one solid. By default the swept volume itself.
    fn swept_parts(&self, body: &Self::Form, motion: &SolidMotion) -> Result<Vec<Self::Form>, Self::Error> {
        self.swept_volume(body, motion).map(|swept| vec![swept])
    }
    /// Everything `body` passes through as it is carried along `path` without turning (its
    /// swept volume), the body unchanged: `path` is the motion of the body's points, a chain of
    /// spans end to end. A kernel builds what it can exactly (a ball's canal, a solid of
    /// revolution upright along a planar path) and refuses the rest by name, and refuses a path
    /// that would carry the body back through its own swept volume rather than build it so.
    fn swept_volume_along(&self, body: &Self::Form, path: &[PathSpan]) -> Result<Self::Form, Self::Error>;
    /// A solid through closed planar sections in order, following 0 to 16 guide `rails`
    /// (polylines from the first section to the last), `fit` saying how they reshape the
    /// sections between.
    fn loft(&self, sections: &[(Plane, Loop2)], rails: &[Vec<Vec3>], fit: RailFit) -> Result<Self::Form, Self::Error>;
    /// A loft through regions with matching hole counts: the hole walls share the end caps.
    fn loft_regions(&self, sections: &[(Plane, Region2)]) -> Result<Self::Form, Self::Error>;
    /// A solid from a planar loop to an apex off its plane, following 0 to 16 guide `rails`.
    fn loft_to_point(&self, plane: &Plane, section: &Loop2, apex: Vec3, rails: &[Vec<Vec3>], fit: RailFit) -> Result<Self::Form, Self::Error>;
    /// A solid from a planar loop to an apex off its plane that closes in a dome instead of a
    /// point: its walls reach the apex tangent to the plane through it parallel to the section's.
    fn loft_to_point_tangent(&self, plane: &Plane, section: &Loop2, apex: Vec3) -> Result<Self::Form, Self::Error>;
    /// The body `assembly` builds ([`crate::assembly`]), finished into a record in canonical order:
    /// with the history over its one operand when `from` gives it and the provenance of each of
    /// the assembly's faces (in its face order, taken-away faces skipped), each kept edge the
    /// operand edge it is, each re-made one the operand edges it is a piece of, and each new one
    /// where its two faces meet; with none otherwise.
    fn assemble(&self, assembly: &Assembly, from: Option<(&Self::Form, Vec<FaceProv>)>) -> Result<Self::Form, Self::Error>;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shell's note of the sharp inside corners (#30027) says a radius just under the limit, or next
    /// to nothing, with the digits that tell it from both, gives several radii as a range, and lists
    /// each round once, twelve at most, by its face before the shell. Without a face it names none, and without a corner it is
    /// not said.
    #[test]
    fn the_note_of_sharp_inside_corners_tells_the_radius_from_the_limit() {
        let under = |least: f64, corners: &[(f64, Option<usize>)]| {
            let sharp_inside = corners.iter().map(|&(radius, face)| SharpInside { face, at: None, radius, least });
            ShellNotes { walls: Vec::new(), sharp_inside: sharp_inside.collect() }.said()
        };
        let said = |corners: &[(f64, Option<usize>)]| under(0.00008, corners);
        let note_under = |least: &str, radius: &str, faces: &str| {
            vec![format!(
                "Some inside corners were left sharp because their remaining round radius ({radius} mm) is below the supported limit ({least} mm). \
                 Make the outer round equal to the wall, or larger than it by at least the limit.{faces}"
            )]
        };
        let note = |radius: &str, faces: &str| note_under("0.00008", radius, faces);
        assert_eq!(said(&[]), Vec::<String>::new());
        assert_eq!(said(&[(0.00002, None)]), note("0.00002", ""));
        assert_eq!(said(&[(0.0000799, Some(4))]), note("0.0000799", " Outer rounds: face 4 of the body before the shell."));
        assert_eq!(said(&[(0.0000000004, Some(4))]), note("0.0000000004", " Outer rounds: face 4 of the body before the shell."));
        assert_eq!(
            said(&[(0.00005, Some(9)), (0.00001, Some(4)), (0.00001, Some(4))]),
            note("0.00001 to 0.00005", " Outer rounds: faces 4, 9 of the body before the shell.")
        );
        // a limit of more digits is not said rounded down
        assert_eq!(under(0.0000104, &[(0.000005, None)]), note_under("0.0000104", "0.000005", ""));
        let many: Vec<_> = (0..14).map(|face| (0.00002, Some(face))).collect();
        assert_eq!(
            said(&many),
            note("0.00002", " Outer rounds: faces 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11 and 2 more of the body before the shell.")
        );
    }

    /// A shell of 6 to both sides is 3 each way: a wall one half left 5.5 thick is 8.5 with the other
    /// half, not 6, and its face had to move by 3.
    #[test]
    fn a_thick_wall_of_a_shell_to_both_sides_counts_both_halves() {
        let half = ThickWall { face: Some(4), at: Vec3::new(0.0, 1.0, -3.0), thickness: 5.5, asked: 3.0, moved: 3.0 };
        let said = half.grown_by(3.0).to_string();
        assert!(said.starts_with("the wall under face 4 is 8.50 mm thick at (0, 1, -3), not 6 mm: that face cannot be moved in by 3 mm"), "{said}");
    }

    /// The notes for faces the joined offset cannot take as they are (#32959: kept apart, never
    /// refused) say why in the user's words, naming the face or edge, and point at nothing the
    /// Surface Offset window lacks.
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
            "faces 0, 1, 2 kept apart: the faces either side of edge 3 face different ways, so their offsets cannot be joined \
             there; Reverse Normal on one of them joins them"
        );
        assert_eq!(
            note(OffsetKeptApart::EDGE_OF_THREE, None, Some(4), None),
            "faces 0, 1, 2 kept apart: edge 4 bounds three or more of them, so which offsets meet across it is not decided"
        );
        assert_eq!(
            note(OffsetKeptApart::CLOSED_BESIDE_OPEN, Some(2), None, None),
            "faces 0, 1, 2 kept apart: face 2 is in a closed set of them beside an open sheet of them, which are not joined as one"
        );
        assert_eq!(
            note(OffsetKeptApart::NOTHING_LEFT, None, None, None),
            "faces 0, 1, 2 kept apart: joined, every face's offset would be trimmed away by its neighbours'"
        );
        assert_eq!(
            note(OffsetKeptApart::JOIN_FAILED, None, None, Some("the operation failed: SMLib offset: check")),
            "faces 0, 1, 2 kept apart: the joined offset could not be made (the operation failed: SMLib offset: check)"
        );
        for defect in [OffsetKeptApart::FACING_APART, OffsetKeptApart::EDGE_OF_THREE, OffsetKeptApart::CLOSED_BESIDE_OPEN] {
            assert!(!note(defect, None, None, None).contains("apart\""), "no option the window lacks");
        }
    }

    /// A kept-apart note the construction's defect is recognised for keeps the readable words
    /// and adds the defect itself and the kernel error's kind (#33080: the stage and the cause
    /// are reported), and a failure found beside the gap as context after them.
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
            "faces 0, 1 kept apart: the joined offset could not be closed at edge 4 of face 1: a face closes to nothing there \
             (in the raw offset surface (S2): trim_curve_between_points collapsed a line onto a zero-length span, failed)"
        );
        let mut gap = note("CurveOffSheet", None, Some("offset_folds"));
        gap.stage = Some("the closedness check (S2)".to_owned());
        assert_eq!(
            gap.to_string(),
            "faces 0, 1 kept apart: the joined offset could not be closed at edge 4 of face 1: an edge could not be proved to \
             lie on its faces (in the closedness check (S2): CurveOffSheet); beside it a face's unmoved copy was not extended \
             (offset_folds)"
        );
    }
}
