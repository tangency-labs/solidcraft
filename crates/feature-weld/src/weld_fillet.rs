//! Fillet welds (T244): one weld's beads along joints picked on one part, or among separate
//! parts (T289), as one body of their own, built by the kernel's exact bead through
//! solidcraft-kernel's [`bead`] calls. The parts are only read.
//!
//! - A joint is picked as an edge (a point on it), or as two faces (a point on each): the bead
//!   lies between them, along every edge they share.
//! - An edge picked alone takes its inside corner. An edge with two (a T of sheets: three faces at
//!   one edge) takes the corner of its first flange in the part's face order, and the other side
//!   ([`FilletWeld::other_side`]) the other (Q281). A solid's edge has one corner: its other side
//!   is another edge, so the weld builds on the edge picked and says so.
//! - The size is the throat `a` or the legs `z1`, `z2` (`z1` along the corner's first face); a
//!   throat's legs come from the angle between the faces, read by the kernel (Q279).
//! - The face is flat, convex or concave by its height `h` (Q282); a convex face higher than ISO
//!   5817 or AWS D1.1 allow for the weld's size still builds, with a notice.
//! - Spans and end shapes as the kernel lays them (Q280). A saved weld's intermittent lengths in
//!   millimetres ([`Row`], T345) start at the end of the joint its saved start touches, else at
//!   the joint's start, and are built on a weld along one edge; lengths past the joint's end are
//!   cut there, with a notice.
//! - The bead follows the real faces at any angle between them under 180 degrees, very sharp
//!   (20 degrees) or very open (160 degrees) as at a right angle (T207); a joint whose faces meet
//!   outside the fusion faces' 60 to 120 degrees builds with a notice ([`FUSION_FACES`]), and a
//!   size past its faces is refused with the leg that fits, as at any angle. A T joint (the
//!   web's foot ends inside the base's face, not at its edge) outside 70 to 100 degrees is told
//!   too that it is outside the recommended preparation angle ([`T_PREPARATION`]); a corner
//!   joint has only the 60 to 120 degrees. The angle never refuses a weld.
//! - Among separate parts ([`FilletWeld::others`]): an edge or a face point is looked up on the
//!   weld's part, then on the others in order. Two faces of different parts are welded along
//!   every edge of one that lies on the other in an inside corner, straight or curved (a web on a
//!   base along its foot's line, a rod or a tube standing on a plate round its foot's circle),
//!   with the same size, face, spans, ends and notices; all the beads are one body, joined where
//!   their ends meet. An edge that runs past the end of the part it lies on (a web longer than its
//!   plate) is welded up to that end, with a notice (T208).
//! - The size against the standards, with a notice, never a refusal: in ISO documents a throat
//!   under EN 1993-1-8's 3 mm ([`MIN_THROAT`]); in AWS documents a leg under D1.1 Table 7.7's
//!   minimum for the thicker part ([`AWS_MIN_SIZE`]) and a leg along a plate's edge past D1.1
//!   4.5.2.9's maximum ([`AWS_EDGE`]). The plates are read on the exact faces at each joint
//!   ([`plate`]).

use cad_geom::det::DetMath;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::bead::{self, BeadFace, BeadStop, Between, JointRead, Meet, Placed, Run, Size, StopCause, ToeUnproved};
pub use solidcraft_kernel::bead::{CornerRead, End, OutsideCorner, OutsideCorners};
use solidcraft_kernel::{Body, KernelError, affine, profiles};

use crate::weld_tolerance::{FILLET_CORNER_DEGREES, FILLET_T_DEGREES, Family, Level, READ};

mod behind;
pub(crate) mod openings;

/// The default height of a convex or concave fillet face when none was used before (Q282).
pub const DEFAULT_HEIGHT: f64 = 1.0;

/// Where the fusion faces' band ([`FILLET_CORNER_DEGREES`], 60 to 120 degrees) comes from: EN
/// 1993-1-8:2005 4.3.2.1 (a fillet weld connects parts whose fusion faces form 60 to 120 degrees;
/// under 60 it counts as a partial penetration butt weld, over 120 its strength is found by
/// testing), EN 1993-1-8:2024 6.3.2.1 (the same band; under 60 it no longer counts as a partial
/// penetration butt weld, see [`ANGLE_UNDER_EDITIONS`]) and ISO 9692-1 Table 3 row 3.1.3 (a corner
/// joint's fillet, 60 to 120 degrees). AWS documents use the same (D1.1's skewed-T limits not read).
pub const FUSION_FACES: &str = "EN 1993-1-8:2005 4.3.2.1, EN 1993-1-8:2024 6.3.2.1 and ISO 9692-1 Table 3 row 3.1.3: fusion faces at 60° to 120°";

/// The sentence added to a fillet angle under the fusion faces' band ([`FILLET_CORNER_DEGREES`]):
/// the two editions of EN 1993-1-8 differ on such a weld.
pub const ANGLE_UNDER_EDITIONS: &str = "EN 1993-1-8:2005 counts a fillet weld at such an angle as a partial penetration butt weld. EN 1993-1-8:2024 \
     no longer does: the weld's strength may be found by testing.";

/// Where the preparation band of a T joint ([`FILLET_T_DEGREES`], 70 to 100 degrees) comes from:
/// ISO 9692-1 Table 3, a T joint's fillet welded from one side. Advice on how the joint is
/// prepared, not on its strength (that is [`FUSION_FACES`]); a corner joint has no such band.
pub const T_PREPARATION: &str = "ISO 9692-1 Table 3: recommended preparation angle of a T joint's fillet welded from one side, 70° to 100°";

/// Where an ISO document's least fillet throat ([`MIN_THROAT_MM`]) comes from: EN 1993-1-8:2005
/// 4.5.2(2) and EN 1993-1-8:2024 6.5.2(2). Read only where the faces meet within the fusion faces' band (4.3.2.1: outside it the
/// weld is no fillet weld in its sense, and says so) and on parts at least [`MIN_THROAT_PARTS`]
/// thick (4.1(1): the clause covers structural steel 4 mm and over; thinner material is EN
/// 1993-1-3's).
pub const MIN_THROAT: &str = "EN 1993-1-8:2005 4.5.2(2), EN 1993-1-8:2024 6.5.2(2): a fillet weld's effective throat is at least 3 mm";

/// Where the zones round a tube on a tube come from ([`TubeZone`]): AWS D1.1:2025 Figure 10.5
/// details a tubular connection's fillet by the local dihedral angle Ψ round the joint, the heel
/// under 60 degrees, the toe over 120 and the sides between (#24180 W20).
pub const TUBE_ZONES: &str = "AWS D1.1:2025 Figure 10.5: zones round a tubular connection by the local dihedral angle Ψ";

/// Where the largest branch-to-main diameter ratio for prequalified fillet details comes from
/// ([`MAX_FILLET_BETA`]).
pub const TUBE_FILLET_BETA: &str = "AWS D1.1:2025 10.5.2.2: prequalified fillet details on a round tube for β = d/D up to 1/3";

/// The largest `β = d/D` of a branch tube on a main tube [`TUBE_FILLET_BETA`] prequalifies a
/// fillet for.
pub const MAX_FILLET_BETA: f64 = 1.0 / 3.0;

/// Where a fillet weld round a tube on a tube stops ([`MAX_TUBE_FILLET_DEGREES`]): AWS
/// D1.1:2025 Table A.1 gives fillet legs for the local dihedral angle Ψ only up to 135 degrees,
/// and Table 10.6 details 135 to 180 degrees as detail A, a complete joint penetration groove
/// weld (#24180 W20).
pub const TUBE_FILLET_STOP: &str = "AWS D1.1:2025 Table A.1 (fillet legs up to Ψ = 135°) and Table 10.6 detail A (Ψ over 135°: a groove weld)";

/// The largest local dihedral angle Ψ (degrees) a fillet weld round a tube on a tube runs to
/// ([`TUBE_FILLET_STOP`]): past it the bead stops.
pub const MAX_TUBE_FILLET_DEGREES: f64 = 135.0;

/// Where round a tube on a tube an angle lies ([`TUBE_ZONES`]), by the local dihedral angle Ψ.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TubeZone {
    /// Ψ under 60 degrees.
    Heel,
    /// Ψ from 60 to 120 degrees.
    Side,
    /// Ψ over 120 degrees.
    Toe,
}

impl TubeZone {
    /// The zone of an angle of `degrees`, the bands' ends in the sides.
    #[must_use]
    pub fn of(degrees: f64) -> Self {
        if degrees < 60.0 - ANGLE_SLACK {
            Self::Heel
        } else if degrees > 120.0 + ANGLE_SLACK {
            Self::Toe
        } else {
            Self::Side
        }
    }
}

/// The least effective throat of a fillet weld in an ISO document (mm, [`MIN_THROAT`]).
pub const MIN_THROAT_MM: f64 = 3.0;

/// The thinnest part [`MIN_THROAT`] is read on (mm): EN 1993-1-8:2005 4.1(1).
pub(crate) const MIN_THROAT_PARTS: f64 = 4.0;

/// Where an AWS document's least fillet size comes from ([`aws_min_leg`]).
pub const AWS_MIN_SIZE: &str = "AWS D1.1:2025 7.13, Table 7.7: minimum fillet weld size by the thicker part";

/// Where an AWS document's largest leg along a plate's edge comes from ([`aws_edge_leg`]).
pub const AWS_EDGE: &str = "AWS D1.1:2025 4.5.2.9, Figure 4.7: maximum fillet weld size along an edge";

/// How far past a band an angle may read and still be within it (degrees): an angle read exactly
/// at a band's end is within.
const ANGLE_SLACK: f64 = 1e-9;

/// How a joint of a fillet weld is picked.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FilletPick {
    /// A point on the joint's edge.
    Edge([f64; 3]),
    /// A point on each of the two faces the bead lies between, the first leg's face first.
    Faces([[f64; 3]; 2]),
}

/// A fillet weld's size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FilletSize {
    /// The throat `a`, the legs equal.
    Throat(f64),
    /// The legs `z1`, `z2`.
    Legs([f64; 2]),
}

/// A fillet weld's face.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FilletFace {
    Flat,
    /// Convex, `height` over the chord between the toes.
    Convex {
        height: f64,
    },
    /// Concave, `depth` under the chord between the toes.
    Concave {
        depth: f64,
    },
}

/// Two places on a closed path, the second less than half round from the first in the order its lengths run, and what share
/// of the path lies between its start and the first.
pub type PathWay = ([[f64; 3]; 2], f64);

/// One fillet weld on one part, or among it and `others`.
#[derive(Debug, Clone)]
pub struct FilletWeld<'a> {
    pub part: &'a Body,
    /// Further separate parts the weld runs among (T289); none: one part.
    pub others: Vec<&'a Body>,
    pub picks: Vec<FilletPick>,
    pub size: FilletSize,
    pub face: FilletFace,
    /// The other side of each joint picked as an edge (Q281).
    pub other_side: bool,
    /// The spans of each edge, as fractions of its length from its start, in order; none: the
    /// whole edge.
    pub spans: Vec<[f64; 2]>,
    /// Intermittent lengths in millimetres, as a saved weld gives them (T345), in place of
    /// `spans`: built on a weld along one edge ([`Row`]).
    pub row: Option<Row>,
    /// Where the row starts, as the weld saves it: a face of a part, the end of the joint it
    /// touches (T345). None, or a face touching neither end alone: the joint's start, chosen
    /// afresh ([`Fillet::start`]).
    pub start: Option<(&'a Body, usize)>,
    /// The saved start's point (#24180 W10): where round a closed path, which has no end to
    /// start from, the row starts ([`bead::chain_place`]).
    pub start_at: Option<[f64; 3]>,
    /// The way round of each path of the weld's arrow side: the row round a closed path runs the way of the one nearest
    /// it, and one after the first starts where that starts. None: as the path's edges run.
    pub way: Option<Vec<PathWay>>,
    /// The ends of each span: at its start and at its end.
    pub ends: [End; 2],
    /// How two beads meet round an outside corner of the path: wrapped round it or mitred, single
    /// corners as picked, and whether the corners are read back ([`Fillet::corners`]).
    pub corner: OutsideCorners,
    /// The document's standard family and the weld's quality level, for the notices.
    pub family: Family,
    pub level: Level,
    /// The user's own Concavity band for this weld (Q135), in place of the standard's silent
    /// value; none: the standard's.
    pub concavity: Option<f64>,
    /// The same for a convex face's height over the line between its toes.
    pub convexity: Option<f64>,
    /// The second half's face, the half from the chord's middle to the second toe (W23); none:
    /// `face` is one arc between the toes. Some: `face` is the first half's.
    pub second: Option<FilletFace>,
}

/// An intermittent fillet weld's lengths, as a saved weld gives them in millimetres (T345,
/// [`crate::weld::WeldSpans`]): `count` lengths of `length`, `pitch` apart centre to centre, the
/// first starting at the joint's start, at the exact pitch (layout A): the end the weld's saved
/// start touches ([`FilletWeld::start`]), else the start of the joint's curve as the kernel's
/// spans count it.
/// Lengths past the joint's end are cut there, with a notice ([`FilletNotice::RowPastJoint`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub count: u32,
    pub length: f64,
    pub pitch: f64,
    /// Where the first length starts, in millimetres from the joint's start (a weld's From/To:
    /// [`crate::weld::WeldSettings::extent`]); 0 for the joint's start.
    pub offset: f64,
    /// Where the lengths stop, in millimetres from the joint's start (the end of a weld's
    /// From/To), cut there without a notice; None: the joint's end.
    pub reach: Option<f64>,
    /// Lengths set on their own or left out (6d).
    pub sections: Vec<RowSection>,
}

/// One length of a [`Row`] set on its own (6d, [`crate::weld::WeldSection`]): its number in the
/// row (1 the first), its start (mm from the joint's start) and length where set, its end shapes
/// where set, and whether it is left out.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RowSection {
    pub number: u32,
    pub start: Option<f64>,
    pub length: Option<f64>,
    pub ends: [Option<End>; 2],
    pub skip: bool,
}

/// One length of a [`Row`] as laid ([`row_spans`]): its number in the row, its span as fractions
/// of the joint from its start, its own end shapes where set, and whether it is left out (built
/// by no one, laid for the Weld panel to show).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Laid {
    pub number: u32,
    pub span: [f64; 2],
    pub ends: [Option<End>; 2],
    pub skip: bool,
}

/// A length of a row in space, for the Weld panel to show and pick (6d): its number in the row,
/// its ends along the joint, whether it is left out, and whether it is the other side's row.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PlacedSection {
    pub number: u32,
    /// Its ends, the one nearer the row's start first.
    pub ends: [[f64; 3]; 2],
    pub skip: bool,
    pub other_side: bool,
    /// Where it starts and ends along the weld's path, in millimetres from the row's start.
    pub along: [f64; 2],
}

/// What a fillet weld says while it builds.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum FilletNotice {
    /// A convex face asked on a joint the kernel proves it only flat on (the inside of a curved
    /// face, FJ20): built flat, the user told (A6: build with a notice, not refuse).
    ConvexBuiltFlat,
    /// Joint `joint` (1-based) was picked as a solid's edge: its other side is another edge, so
    /// the bead lies on the side picked.
    OtherSideIsAnotherEdge { joint: usize },
    /// The convex face's height `height` passes `limit`, the largest `source` allows for this weld's
    /// face width on joint `joint`: the one arc's (`half` none), or the first or second half's
    /// (`half` 1 or 2, W23), each held to the whole face's limit. Within the standard, but past the
    /// value the user set for the weld (W31): that value, and [`OWN_TOLERANCE`] as `source`.
    ConvexityPastStandard {
        joint: usize,
        height: f64,
        limit: f64,
        #[serde(deserialize_with = "crate::weld_build::read_fixed")]
        source: crate::weld_build::Fixed,
        half: Option<u8>,
    },
    /// The convex face leaves a part at `degrees` at its toe on joint `joint`, the least of its toes,
    /// under the `least` that `source` asks at the weld's level (`half` as for the height). Told only: the
    /// weld is not changed for its level (W376, 22 Dec).
    ToeAngleUnderStandard {
        joint: usize,
        degrees: f64,
        least: f64,
        #[serde(deserialize_with = "crate::weld_build::read_fixed")]
        source: crate::weld_build::Fixed,
        half: Option<u8>,
    },
    /// The faces of joint `joint` meet at `degrees`, outside `band`, the fusion faces' angles
    /// `source` gives for a fillet weld (T207): the bead builds on the real faces all the same.
    /// The angle is the least or the greatest round the joint, where it changes along it (a tube
    /// on a tube), each told where it is outside; `zone` is where round a tube on a tube it lies.
    AngleOutsideStandard {
        joint: usize,
        degrees: f64,
        band: [f64; 2],
        #[serde(deserialize_with = "crate::weld_build::read_fixed")]
        source: crate::weld_build::Fixed,
        zone: Option<TubeZone>,
    },
    /// Joint `joint` is a T (the web's foot ends inside the base's face) whose faces meet at
    /// `degrees`, outside `band`, the recommended preparation angle `source` gives for a T welded
    /// from one side (T207): advice on the preparation, not a strength problem; the bead builds on
    /// the real faces all the same.
    AngleOutsidePreparation {
        joint: usize,
        degrees: f64,
        band: [f64; 2],
        #[serde(deserialize_with = "crate::weld_build::read_fixed")]
        source: crate::weld_build::Fixed,
        zone: Option<TubeZone>,
    },
    /// Joint `joint` is a branch tube on a main tube whose diameters' ratio `beta` passes `limit`,
    /// the largest `source` prequalifies a fillet for: outside the prequalified fillet details;
    /// the weld builds all the same (#24180 W20).
    BranchPastPrequalified {
        joint: usize,
        beta: f64,
        limit: f64,
        #[serde(deserialize_with = "crate::weld_build::read_fixed")]
        source: crate::weld_build::Fixed,
    },
    /// Round the tube on a tube of joint `joint` the faces open past `degrees`, the largest
    /// angle `source` gives a fillet weld, in `zone`: the bead stops where they do, ended as
    /// the weld's spans are ([`FilletWeld::ends`]), and a groove weld is needed beyond (#24180
    /// W20).
    StopsPastFilletAngle {
        joint: usize,
        degrees: f64,
        zone: TubeZone,
        #[serde(deserialize_with = "crate::weld_build::read_fixed")]
        source: crate::weld_build::Fixed,
    },
    /// Round the tube on a tube of joint `joint` a leg runs off its face where the faces meet at
    /// `degrees`, in `zone`, before the angle a fillet runs to: the bead stops there, ended as
    /// the weld's spans are ([`FilletWeld::ends`]) (#24180 W20).
    StopsWhereLegLeavesFace { joint: usize, degrees: f64, zone: TubeZone },
    /// On joint `joint` an edge runs past the end of the part it lies on: the bead stops where that
    /// part ends, `length` of the edge's `edge_length` (T208). Given only where the weld's spans
    /// reach that end (spans are fractions of the joint, the stretch the faces meet along).
    StopsAtPartEnd { joint: usize, length: f64, edge_length: f64 },
    /// Joint `joint` runs in `stretches` stretches with gaps between them (a hole, cope or notch in
    /// the joint's path, #24180 W19): the bead stops at each gap and restarts past it, `length` in
    /// all. Of a row ([`Row`]) told only where a gap cuts one of its lengths: the pieces of bead laid.
    StopsAtGap { joint: usize, stretches: usize, length: f64 },
    /// A hole lies under a toe of joint `joint`'s bead, in part `part` (0 the weld's part, then its
    /// others in order), without crossing the joint: the root and the throat are whole, so the bead
    /// is built over it (#24180 W19 item 2).
    HoleUnderToe { joint: usize, part: usize },
    /// The bead on joint `joint` is built, but the kernel does not find a toe of it on its face all along:
    /// near `at` it runs over an edge of the part, a notch or a cut, or may (W27). One for each such
    /// place; with no place where the kernel's proof did not get so far, or failed.
    ToeNotProved { joint: usize, at: Option<[f64; 3]> },
    /// The intermittent lengths ([`Row`]) reach past the end of joint `joint`, `length` long
    /// (T345): `built` of the `saved` lengths are built, the last one cut at the joint's end where
    /// it runs past; none of them on a joint that ends before the first one starts, beside others
    /// they reach.
    RowPastJoint { joint: usize, length: f64, built: usize, saved: usize },
    /// The effective throat `throat` of joint `joint` is under `minimum`, the least `source` gives
    /// a fillet weld (ISO documents, [`MIN_THROAT`]); the weld builds all the same.
    ThroatUnderMinimum {
        joint: usize,
        throat: f64,
        minimum: f64,
        #[serde(deserialize_with = "crate::weld_build::read_fixed")]
        source: crate::weld_build::Fixed,
    },
    /// The parts of joint `joint` open wider along it and the legs stay the same: the throat is `throat` at the point
    /// `at`, where it is least, for the `asked` one (W598).
    ThroatThinner { joint: usize, throat: f64, asked: f64, at: [f64; 3] },
    /// The parts of joint `joint` stand `gap` apart at the point `at`, on a part's own edge, and the legs do not make up for
    /// it: from there to the bead's face the throat is `throat`, the least along the joint, for the `asked` one (W641).
    ThroatAcrossGap { joint: usize, throat: f64, asked: f64, gap: f64, at: [f64; 3] },
    /// The smaller leg `leg` of joint `joint` is under `minimum`, the least fillet size `source`
    /// gives for its thicker part, `thickness` thick, and no more than its thinner part (AWS
    /// documents, [`AWS_MIN_SIZE`]); the weld builds all the same.
    LegUnderMinimum {
        joint: usize,
        leg: f64,
        minimum: f64,
        thickness: f64,
        #[serde(deserialize_with = "crate::weld_build::read_fixed")]
        source: crate::weld_build::Fixed,
    },
    /// On joint `joint` the leg `leg` runs up the edge of a plate `thickness` thick and passes
    /// `limit`, the largest `source` gives along an edge (AWS documents, [`AWS_EDGE`]): the toe
    /// reaches the plate's corner, where the edge melts away; the weld builds all the same.
    LegPastEdge {
        joint: usize,
        leg: f64,
        limit: f64,
        thickness: f64,
        #[serde(deserialize_with = "crate::weld_build::read_fixed")]
        source: crate::weld_build::Fixed,
    },
    /// Lengths `numbers` of a row, set on their own (6d), overlap: built as one.
    SectionsJoined { numbers: [u32; 2] },
    /// Length `number` of a row is set on its own (6d), but the row has fewer lengths: the edit
    /// is kept, not built.
    SectionNotInRow { number: u32 },
    /// The concave face takes joint `joint`'s throat to `throat`, under `size`, the throat of its
    /// legs without the dip, by more than the accuracy `source`'s band allows a fillet (a short
    /// throat along the whole weld, #24180 W21); the weld builds all the same.
    ConcavityPastStandard {
        joint: usize,
        throat: f64,
        size: f64,
        #[serde(deserialize_with = "crate::weld_build::read_fixed")]
        source: crate::weld_build::Fixed,
    },
}

/// Why a fillet weld is refused.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum FilletRefusal {
    /// A size, height, span or pick the weld cannot take.
    #[error("{0}")]
    Invalid(&'static str),
    /// Joint `joint` (1-based) has no inside corner to lie in: an outside or flat edge.
    #[error("joint {joint} has no inside corner: a fillet weld lies in the corner between two faces")]
    NoCorner { joint: usize },
    /// A face point of joint `joint` lies on no face of the part (or of the weld's parts).
    #[error("a point of joint {joint} lies on no face of the part")]
    NoFace { joint: usize },
    /// The two faces of joint `joint` share no edge.
    #[error("the two faces of joint {joint} meet at no edge: pick two faces that touch")]
    FacesApart { joint: usize },
    /// Intermittent lengths ([`Row`]) are built on two parts' faces that meet along one joint for
    /// now (T345); these meet along `joints` (an opening in one part under the other, or several
    /// edges).
    #[error(
        "intermittent lengths are built where two faces meet along one stretch for now; these faces meet along {joints} stretches: weld each stretch on its own"
    )]
    RowOnSeveralJoints { joints: usize },
    /// Intermittent lengths and From/To are laid along joints that meet end to end (#24180 W10);
    /// these `joints` make no one path (a gap or a branch between them).
    #[error("intermittent lengths and From/To follow joints that meet end to end; these {joints} joints make no one path: weld each run on its own")]
    RowNotOnePath { joints: usize },
    /// Every length of the weld's intermittent row is left out (6d).
    #[error("every length of the intermittent weld is skipped: untick one in Instances to skip")]
    AllSectionsSkipped,
    /// None of the weld lies within [`MAX_TUBE_FILLET_DEGREES`]: no fillet weld runs there
    /// (#24180 W20).
    #[error(
        "the weld lies wholly where its faces open past 135°, where a fillet weld ends: a groove weld is needed there (AWS D1.1:2025 Table 10.6 detail A)"
    )]
    PastFilletAngle,
    #[error(transparent)]
    Profile(#[from] profiles::ProfileRefused),
    #[error(transparent)]
    Kernel(#[from] KernelError),
    /// The kernel's refusal of two beads of two halves meeting at an outside corner with
    /// different halves on a face they share (its `WeldGap::HalvesDifferAtCorner`): each half is
    /// its own face's, and the joints' faces were picked in other orders.
    #[error("{0}: pick each joint's faces in the same order")]
    HalvesDifferAtCorner(KernelError),
}

/// The words the kernel's refusal of halves differing at a corner reaches this layer in (as text
/// only, inside [`KernelError::Failed`]).
const HALVES_DIFFER: &str = "with different halves on a face they share";

/// The kernel's refusal of stops that leave a weld none of its joints (#24180 W20): every joint's
/// stretch within the angle misses the weld's spans.
const NO_STRETCH_HOLDS: &str = "stretch holds any of the weld";

/// The kernel's refusal `e` of a bead, with the hint on picking where the halves differ at a
/// corner.
/// The words the kernel's refusal of a convex face it cannot prove off a curved face reaches
/// this layer in (its `WeldGap::ConvexNotProved`, as text inside [`KernelError::Failed`]).
const CONVEX_UNPROVED: &str = "is built only on planes and on the outside of";

/// A joint a fillet was laid along: its own part or two, the joint as the kernel is given it among them, and the face
/// built on it.
#[derive(Clone)]
pub struct LaidJoint {
    parts: Vec<Body>,
    joint: Placed,
    face: BeadFace,
}

/// A joint laid on a flat floor at a flat wall, at a corner with another one: how its bead stands there.
pub(crate) struct AtCorner {
    /// The way out of the wall.
    pub(crate) out: [f64; 3],
    /// The corners of the wall.
    pub(crate) wall: Vec<[f64; 3]>,
    /// Its legs up the wall, where that stands square on the floor, and out on the floor, and how high its face arches.
    pub(crate) legs: [f64; 2],
    pub(crate) bow: f64,
}

/// The joints `a` and `b` of two beads on one flat floor, each at a flat wall: the floor's place and normal and how each of them stands
/// there. `None` for others.
pub(crate) fn on_one_floor(a: &LaidJoint, b: &LaidJoint) -> Option<([f64; 3], [f64; 3], [AtCorner; 2])> {
    let (fa, fb) = (faces_of(&a.joint)?, faces_of(&b.joint)?);
    let same = |(p, f): (usize, usize), (q, g): (usize, usize)| f == g && a.parts.get(p).zip(b.parts.get(q)).is_some_and(|(p, q)| p.same_shape(q));
    let (i, k) = [(0, 0), (0, 1), (1, 0), (1, 1)].into_iter().find(|&(i, k)| same(fa[i], fb[k]))?;
    // (a flat face: its corners, and the way out of it)
    let flat = |j: &LaidJoint, (part, face): (usize, usize)| {
        let body = j.parts.get(part)?;
        let edges = body.edge_faces_and_points().into_iter().filter(|(faces, _)| faces.contains(&(face as u32)));
        let corners: Vec<[f64; 3]> = edges.flat_map(|(_, points)| points).map(|p| [p.x, p.y, p.z]).collect();
        let plane = matches!(solidcraft_kernel::face_surface(body, face), Some(solidcraft_kernel::FaceSurface::Plane { .. }));
        let (_, out) = crate::weld_build::on_face(body, face, *corners.first()?, 1e-6).filter(|_| plane)?;
        Some((corners, out))
    };
    let side = |j: &LaidJoint, on: [(usize, usize); 2], floor: usize| {
        let (wall, out) = flat(j, on[1 - floor])?;
        let size = match j.joint {
            Placed::Run { run, .. } => run.size,
            Placed::Meet(meet) => meet.size,
            Placed::Between(between) => between.size,
            _ => return None,
        };
        let BeadFace::Arc(bow) = j.face else { return None };
        let (legs, _) = bead::legs_and_throat(size, std::f64::consts::FRAC_PI_2, j.face)?;
        Some(AtCorner { out, wall, legs: [legs[1 - floor], legs[floor]], bow })
    };
    let (floor, up) = flat(a, fa[i])?;
    Some((*floor.first()?, up, [side(a, fa, i)?, side(b, fb, k)?]))
}

thread_local! {
    /// The joints laid on this thread, while [`joints_laid`] asks for them.
    static LAID: std::cell::RefCell<Option<Vec<LaidJoint>>> = const { std::cell::RefCell::new(None) };
}

/// What `build` gives, and the joints the fillets built in it on this thread were laid along: those of beads built and
/// then dropped too, so what is laid at one is held against the beads that stand.
pub fn joints_laid<R>(build: impl FnOnce() -> R) -> (R, Vec<LaidJoint>) {
    LAID.set(Some(Vec::new()));
    let built = build();
    (built, LAID.take().unwrap_or_default())
}

fn note_joints(parts: &[&Body], joints: &[Placed], face: BeadFace) {
    // (its own parts alone: the kernel copies all it is given)
    let one = |joint: &Placed| {
        let mut own = faces_of(joint)?.map(|(part, _)| part).to_vec();
        own.dedup();
        let joint = placed_at(*joint, |part| own.iter().position(|known| *known == part))?;
        let parts = own.iter().map(|&part| parts.get(part).map(|part| (*part).clone())).collect::<Option<Vec<Body>>>()?;
        Some(LaidJoint { parts, joint, face })
    };
    LAID.with_borrow_mut(|laid| {
        if let Some(laid) = laid {
            laid.extend(joints.iter().filter_map(one));
        }
    });
}

/// [`note_joints`] for joints the direct build makes (`weld_build`'s `quick_fillet`), which has no [`FilletWeld`]: each
/// `([(part, face); 2], size, face)` a whole joint between two faces of `parts`, or of one of them.
pub(crate) fn note_direct(parts: &[(&str, &Body)], joints: impl Iterator<Item = ([(usize, usize); 2], FilletSize, FilletFace)>) {
    if LAID.with_borrow(Option::is_none) {
        return;
    }
    let parts: Vec<&Body> = parts.iter().map(|(_, body)| *body).collect();
    for ([(a, f), (b, g)], size, face) in joints {
        let size = match size {
            FilletSize::Throat(a) => Size::Throat(a),
            FilletSize::Legs(legs) => Size::Legs(legs),
        };
        let face = match face {
            FilletFace::Flat => 0.0,
            FilletFace::Convex { height } => height,
            FilletFace::Concave { depth } => -depth,
        };
        let placed: Vec<Placed> = if a == b {
            let run = |edge| Placed::Run { part: a, run: Run { edge, faces: Some([f, g]), size } };
            shared_edges(parts[a], f, g).into_iter().map(run).collect()
        } else {
            vec![Placed::Meet(Meet { parts: [a, b], faces: [f, g], size })]
        };
        note_joints(&parts, &placed, BeadFace::Arc(face));
    }
}

/// `joint` with each of its parts at the place `at` gives for it.
fn placed_at(joint: Placed, at: impl Fn(usize) -> Option<usize>) -> Option<Placed> {
    let two = |[p, q]: [usize; 2]| Some([at(p)?, at(q)?]);
    Some(match joint {
        Placed::Run { part, run } => Placed::Run { part: at(part)?, run },
        Placed::Meet(meet) => Placed::Meet(Meet { parts: two(meet.parts)?, ..meet }),
        Placed::Between(between) => Placed::Between(Between { parts: two(between.parts)?, ..between }),
        _ => return None,
    })
}

/// The piece round the sharp outside corner where the beads along `a` and `b` end, its section growing from the one's to
/// the other's. None where they end at no such corner, or the kernel does not build it.
pub(crate) fn corner_between(a: &LaidJoint, b: &LaidJoint) -> Option<Body> {
    // (a part of both once: the kernel takes none twice)
    let mut parts = a.parts.clone();
    let mut places = Vec::with_capacity(b.parts.len());
    for part in &b.parts {
        let place = parts.iter().position(|known| known.same_shape(part)).unwrap_or(parts.len());
        if place == parts.len() {
            parts.push(part.clone());
        }
        places.push(place);
    }
    let joint = placed_at(b.joint, |part| places.get(part).copied())?;
    let parts: Vec<&Body> = parts.iter().collect();
    bead::corner_between(&parts, [(a.joint, a.face), (joint, b.face)], None).ok()
}

/// `build` with `face`; where the kernel cannot prove a convex face on the joint (FJ20), built
/// flat once more and `flat` set.
fn convex_or_flat<T>(
    face: BeadFace,
    flat: &std::cell::Cell<bool>,
    build: impl Fn(BeadFace) -> std::result::Result<T, KernelError>,
) -> std::result::Result<T, KernelError> {
    match build(face) {
        Err(e) if face.sagittas().iter().any(|&s| s > 0.0) && e.to_string().contains(CONVEX_UNPROVED) => {
            flat.set(true);
            build(BeadFace::Arc(0.0))
        }
        made => made,
    }
}

/// The words the kernel's refusal of a toe it cannot prove on its face reaches this layer in (its
/// `WeldGap::StripNotProved`, as text only).
const TOE_UNPROVED: &str = "strip from the root to the toe is proved on the face";

/// How much shorter (mm) a leg that ends right on its face's edge is built: a sheet's own thickness,
/// a plate's rim. The kernel's proof does not finish on the edge itself where the bead ends or turns
/// at the face's corner; the rounding two numbers read off the parts for one place may differ by.
const TOE_HAIR: f64 = 1e-4;

/// `build` at the legs asked (0), or, where the kernel cannot prove a toe on its face,
/// [`TOE_HAIR`] shorter. Too little to tell: a hundredth of what a bead is fitted to.
fn or_a_hair_less<T>(build: impl Fn(f64) -> std::result::Result<T, KernelError>) -> std::result::Result<T, KernelError> {
    match build(0.0) {
        Err(e) if e.to_string().contains(TOE_UNPROVED) => build(TOE_HAIR).map_err(|_| e),
        made => made,
    }
}

/// `joints` with every leg (or throat) `by` shorter.
fn legs_less(joints: &[Placed], by: f64) -> Vec<Placed> {
    let less = |size: Size| match size {
        Size::Legs(legs) => Size::Legs(legs.map(|z| z - by)),
        Size::Throat(a) => Size::Throat(a - by),
        size => size,
    };
    joints
        .iter()
        .map(|&joint| match joint {
            Placed::Run { part, run } => Placed::Run { part, run: Run { size: less(run.size), ..run } },
            Placed::Meet(m) => Placed::Meet(Meet { size: less(m.size), ..m }),
            Placed::Between(b) => Placed::Between(Between { size: less(b.size), ..b }),
            joint => joint,
        })
        .collect()
}

/// The words the kernel's refusal of a length shorter than its two shaped ends reaches this layer in
/// (as text only).
const ENDS_TOO_LONG: &str = "a span shorter than its two ends need";

/// Lengths laid as one bead: their end shapes, their spans of the one joint, each joint's stretches.
type LaidGroup = ([End; 2], Vec<[f64; 2]>, Stretches);

/// Told where [`shaped_or_square`] shaped the ends of a length within what there is of it.
pub(crate) const ENDS_SHORTENED: &str =
    "Lengths too short for whole tapered or rounded ends at this size: their ends are shorter and meet in the middle.";
/// Told where it left them square.
const ENDS_SQUARED: &str = "Lengths too short for their tapered or rounded ends are built with square ends.";

/// What `build` makes of each of `groups`, and what to tell of lengths too short for their shaped ends: where
/// the kernel finds one, the shortest ones are moved to a group of their own until the rest build. That
/// group keeps the size, its ends shaped shorter by `shortened` (B10-11), or square where that makes none.
// shortcut: not for a row over several joints (its stretches are each joint's own); upgrade when a
// row's last length is seen to spoil such a weld.
fn shaped_or_square<B>(
    groups: &mut Vec<LaidGroup>,
    build: impl Fn(&LaidGroup) -> Result<B>,
    shortened: impl Fn(&LaidGroup) -> Option<B>,
) -> Result<(Vec<B>, Vec<&'static str>)> {
    let (mut made, mut told) = (Vec::with_capacity(groups.len()), Vec::new());
    while let Some(group) = groups.get(made.len()).cloned() {
        match build(&group) {
            Err(FilletRefusal::Kernel(e)) if group.0 != [End::Square; 2] && group.2.is_empty() && e.to_string().contains(ENDS_TOO_LONG) => {
                let long = |s: &[f64; 2]| (s[1] - s[0]).abs();
                let least = group.1.iter().map(long).fold(f64::INFINITY, f64::min);
                let (rest, short): (Vec<[f64; 2]>, Vec<[f64; 2]>) = group.1.iter().copied().partition(|s| long(s) > least + 1e-9);
                let Some(slot) = groups.get_mut(made.len()) else { break };
                if !rest.is_empty() {
                    slot.1 = rest;
                    groups.push((group.0, short, Vec::new()));
                    continue;
                }
                let words = if let Some(body) = shortened(&group) {
                    made.push(body);
                    ENDS_SHORTENED
                } else {
                    slot.0 = [End::Square; 2];
                    ENDS_SQUARED
                };
                if !told.contains(&words) {
                    told.push(words);
                }
            }
            got => made.push(got?),
        }
    }
    Ok((made, told))
}

fn bead_refusal(e: KernelError) -> FilletRefusal {
    if e.to_string().contains(HALVES_DIFFER) { FilletRefusal::HalvesDifferAtCorner(e) } else { FilletRefusal::Kernel(e) }
}

/// The kernel's refusal `e` of a weld among parts ([`bead_refusal`]): where stops were asked
/// (`stopped`) of joints that open past the fillet's angle (`angles`) and none of the weld is left
/// within them, refused as on one part ([`only_past_fillet_angle`]), naming the groove weld.
fn among_refusal(e: KernelError, stopped: bool, angles: &[JointAngle]) -> FilletRefusal {
    let past = angles.iter().any(|a| a.beta.is_some() && a.range[1].to_degrees() > MAX_TUBE_FILLET_DEGREES + ANGLE_SLACK);
    if stopped && past && e.to_string().contains(NO_STRETCH_HOLDS) { FilletRefusal::PastFilletAngle } else { bead_refusal(e) }
}

type Result<T> = std::result::Result<T, FilletRefusal>;

/// A fillet weld's body and its notices.
#[derive(Debug)]
pub struct Fillet {
    pub body: Body,
    pub notices: Vec<FilletNotice>,
    /// The start a row chose afresh, for the weld to save (T345); none where the saved start
    /// held, or the weld has no row.
    pub start: Option<RowStart>,
    /// The length of the weld's path (mm), its runs' together; none where a joint has no length
    /// of its own (faces met along several stretches).
    pub length: Option<f64>,
    /// The lengths of the paths that make up `length`, where the weld's joints make several apart, in the
    /// order a row is laid on them, and whether the longest runs closed; none for one path.
    pub paths: Option<(Vec<f64>, bool)>,
    /// The joint a row is laid along, from the end it starts at (6a: the From/To drag arrows
    /// stand on it); none where the weld has no row.
    pub run: Option<[[f64; 3]; 2]>,
    /// The bodies of a row's lengths set to other end shapes than `body`'s (6d), one per set.
    pub more: Vec<Body>,
    /// A row's lengths in space (6d); none where the weld has no row.
    pub sections: Vec<PlacedSection>,
    /// The row is laid over several joints meeting end to end (#24180 W10): `run` is the path's
    /// two ends (one point where it closes), not a straight run to drag From/To along.
    pub chained: bool,
    /// Points along the row's path from where it starts, with how far along each is (mm), where
    /// the path bends or closes: the panel's From/To arrows slide on them. Of several paths apart,
    /// the first. Empty for a straight one.
    pub course: Course,
    /// The path's outside corners of two beads, as `body` turns them (pg2 W2).
    pub corners: Vec<CornerRead>,
    /// Lengths too short for their tapered or rounded ends were built with square ones.
    /// (in words, for the user)
    pub short_ends: Vec<&'static str>,
}

/// Points along a path with how far along each is (mm).
pub type Course = Vec<(f64, [f64; 3])>;

/// The [`Course`] of a joint through `points`, `length` long, from its start (`turned`: its end);
/// empty for a straight one, whose two ends say it all.
fn bent_course(points: &[[f64; 3]], length: f64, turned: bool) -> Course {
    let apart = |a: [f64; 3], b: [f64; 3]| (0..3).map(|i| (a[i] - b[i]).det_powi(2)).sum::<f64>().sqrt();
    let points: Vec<[f64; 3]> = if turned { points.iter().rev().copied().collect() } else { points.to_vec() };
    let mut run = 0.0;
    let mut course = Course::new();
    for (i, &p) in points.iter().enumerate() {
        run += i.checked_sub(1).and_then(|k| points.get(k)).map_or(0.0, |&q| apart(q, p));
        course.push((run, p));
    }
    let chord = points.first().zip(points.last()).map_or(0.0, |(&a, &b)| apart(a, b));
    if run - chord <= 0.01 {
        return Course::new();
    }
    // (read off points on the joint, a hair shorter than it is)
    course.iter().map(|&(s, p)| (s * length / run, p)).collect()
}

/// Where a row starts: face `face` of the weld's part `part` (0 its part, then its others in
/// order) touches the joint's end `at` there, and not its other end.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RowStart {
    pub part: usize,
    pub face: usize,
    pub at: [f64; 3],
}

fn positive(v: f64) -> bool {
    v.is_finite() && v > 0.0
}

/// The body of `weld`.
///
/// # Errors
/// [`FilletRefusal::Invalid`] for no picks, a size, height or span that is not usable;
/// [`FilletRefusal::NoCorner`], [`FilletRefusal::NoFace`], [`FilletRefusal::FacesApart`] for picks
/// that name no joint; the kernel's refusals (a size past its faces names the size that fits).
pub fn fillet_weld(weld: &FilletWeld) -> Result<Fillet> {
    if weld.picks.is_empty() {
        return Err(FilletRefusal::Invalid("a fillet weld needs at least one joint"));
    }
    let size = match weld.size {
        FilletSize::Throat(a) if positive(a) => Size::Throat(a),
        FilletSize::Legs([z1, z2]) if positive(z1) && positive(z2) => Size::Legs([z1, z2]),
        _ => return Err(FilletRefusal::Invalid("a fillet weld size that is not finite and positive")),
    };
    let face = bead_face(weld.face, weld.second)?;
    if !weld.spans.iter().all(|&[from, to]| from.is_finite() && to.is_finite() && from < to) {
        return Err(FilletRefusal::Invalid("a fillet weld span whose ends are not finite and in order"));
    }
    if weld.row.is_some() && !weld.spans.is_empty() {
        return Err(FilletRefusal::Invalid("a fillet weld with both spans and intermittent lengths"));
    }
    if !weld.others.is_empty() {
        return among(weld, size, face);
    }
    let mut runs = Vec::new();
    let mut joints = Vec::new();
    let mut notices = Vec::new();
    // each face pick's pieces of joint: their ends and lengths
    let mut pieces: Vec<(usize, Vec<JointRead>)> = Vec::new();
    // the edges a face pick's gaps were told from
    let mut counted: Vec<usize> = Vec::new();
    for (i, pick) in weld.picks.iter().enumerate() {
        let joint = i + 1;
        match *pick {
            FilletPick::Edge(p) => {
                let edges = bead::edges_at(weld.part, &[p])?;
                let Some(&edge) = edges.first() else {
                    return Err(FilletRefusal::NoCorner { joint });
                };
                // an edge an earlier face pick already welds (past a notch) is welded once
                if runs.iter().any(|r: &Run| r.edge == edge) {
                    continue;
                }
                let faces = corner(weld.part, edge, weld.other_side, joint, &mut notices)?;
                runs.push(Run { edge, faces: Some(faces), size });
                joints.push(joint);
            }
            FilletPick::Faces([p, q]) => {
                let reach = profiles::zone_tolerance()?;
                let face = |at: [f64; 3]| -> Result<usize> { weld.part.face_within(at.into(), reach)?.ok_or(FilletRefusal::NoFace { joint }) };
                let (f, g) = (face(p)?, face(q)?);
                if f == g {
                    return Err(FilletRefusal::FacesApart { joint });
                }
                let mut shared = picked_joint(weld, weld.part, f, g)?;
                if shared.is_empty() {
                    return Err(FilletRefusal::FacesApart { joint });
                }
                // the joint's gaps from all its edges, even one an earlier edge pick welds; once
                // where an earlier face pick told them
                let edges: Vec<usize> = shared.iter().map(|&(e, _)| e).collect();
                if !edges.iter().all(|e| counted.contains(e)) {
                    pieces.push((joint, edge_pieces(weld.part, &edges)?));
                    counted.extend(&edges);
                }
                // an edge an earlier pick found (the joint runs on past a notch to it) is welded
                // once, as that pick has it: faces in its order, its joint's
                shared.retain(|&(e, _)| !runs.iter().any(|r| r.edge == e));
                for (edge, faces) in shared {
                    runs.push(Run { edge, faces: Some(faces), size });
                    joints.push(joint);
                }
            }
        }
    }
    gap_notices(weld, &pieces, &mut notices)?;
    let mut angles = Vec::with_capacity(runs.len());
    let mut sides = Vec::with_capacity(runs.len());
    for (run, &joint) in runs.iter().zip(&joints) {
        let angle = bead::angle(weld.part, run.edge, run.faces)?;
        let range = run_range(weld.part, run, angle);
        let tee = range.iter().any(|a| outside(FILLET_T_DEGREES, a.to_degrees())) && run_is_tee(weld.part, run);
        let beta = run.faces.and_then(|[f, g]| tube_beta(weld.part, f, weld.part, g));
        angles.push(JointAngle { angle, range, joint, tee, beta });
        notices.extend(run_thinner(weld.part, run, face, joint, [angle, range[1]]));
        if let Some((at, faces)) = run_sides(weld.part, run) {
            sides.push(JointSides { joint, angle, at, faces });
        }
    }
    angle_notices(weld, size, face, &angles, &mut notices);
    size_notices(weld, size, face, &sides, &mut notices);
    // each span's end shapes, the start's at the end the row is laid from (6c), a length's own
    // where set (6d)
    let mut course = Course::new();
    let mut opened: Option<openings::Paths> = None;
    let mut several = None;
    let (groups, start, from, sections) = match weld.row.as_ref() {
        None if weld.ends[0] == weld.ends[1] || !weld.spans.is_empty() => (vec![(weld.ends, weld.spans.clone(), Vec::new())], None, None, Vec::new()),
        // (none: a whole weld whose two ends differ, one length from its start)
        row => {
            let no_ends = || FilletRefusal::Invalid("the joint's edge has no ends to start intermittent lengths from");
            let mut each = Vec::with_capacity(runs.len());
            for run in &runs {
                let ends = edge_ends(weld.part, run.edge).ok_or_else(no_ends)?;
                each.push((ends, edge_length(weld.part, run.edge)?, edge_points(weld.part, run.edge, ends)));
            }
            let joint = joints.first().copied().unwrap_or(1);
            let reach = profiles::zone_tolerance()?;
            // (a joint's pieces beside an opening: one path over it, B14-6)
            let path = opened.insert(openings::Paths::over(each, joints.clone(), reach));
            several = several_paths(&path.each, reach);
            // one joint that is not a ring: laid from its saved end; a ring or several joints: over them
            match path.each.as_slice() {
                [(ends, length, points)] if !closes(ends_of(*ends), reach) => {
                    let laid = laid_on(row, *length, joint, &mut notices)?;
                    let (laid, start, from, turned) = from_start(weld.start, &[weld.part], laid, *ends)?;
                    let shapes = if turned { [weld.ends[1], weld.ends[0]] } else { weld.ends };
                    let groups = by_shapes(&laid, shapes).into_iter().map(|(s, spans)| (s, spans, Vec::new())).collect();
                    course = bent_course(points, *length, turned);
                    (groups, start, Some(from), placed_sections(&laid, *ends, *length, turned))
                }
                _ => {
                    let (groups, start, from, sections, along_path) = row_over(weld, &[weld.part], row, &path.each, &path.numbers(), &mut notices)?;
                    course = along_path;
                    (groups.into_iter().map(|(s, along)| (s, Vec::new(), along)).collect(), start, Some(from), sections)
                }
            }
        }
    };
    // round a tube on a tube each edge stops past the fillet's angle or where a leg runs off its
    // face (#24180 W20); told where any length laid reaches the stop
    let spans: Vec<[f64; 2]> = groups.iter().flat_map(|(_, spans, _)| spans.iter().copied()).collect();
    let (within, leg_cut) = tube_stops(weld.part, &runs, &angles, face, &spans, &mut notices)?;
    if !leg_cut && only_past_fillet_angle(&within, &angles, &spans) {
        return Err(FilletRefusal::PastFilletAngle);
    }
    let length: Option<f64> = runs.iter().map(|run| edge_length(weld.part, run.edge).ok()).sum();
    // (the path runs on over the joint's openings: a From/To is measured along all of it)
    let reach = profiles::zone_tolerance()?;
    let length = length.map(|length| length + pieces.iter().map(|(_, each)| openings::open_length(each, reach)).sum::<f64>());
    let chained = groups.iter().any(|(_, _, along)| !along.is_empty());
    let opened = opened.filter(openings::Paths::opened);
    let groups = match &opened {
        Some(path) => path.on_pieces(groups, weld.row.is_some(), &mut notices)?,
        None => groups,
    };
    let placed: Vec<Placed> = runs.iter().map(|&run| Placed::Run { part: 0, run }).collect();
    let _span = solidcraft_profile::span("weld", "fillet_bead");
    // a row over several edges: each edge's own stretches, within its stops where it has some
    let flat = std::cell::Cell::new(false);
    let unproved = std::cell::RefCell::new(Vec::<ToeUnproved>::new());
    let mut groups = groups;
    let build = |(shapes, spans, along): &LaidGroup| {
        let within = if along.is_empty() { within.clone() } else { stretches_within(along, &within) };
        if let [Run { edge, faces: Some([f, g]), .. }] = runs.as_slice()
            && along.is_empty()
            && let Some(ends) = edge_ends(weld.part, *edge)
            && let Some(body) = laid_directly(weld, &[weld.part], [(0, *f), (0, *g)], &lines_on(ends, spans), *shapes)
        {
            return Ok((body, Vec::new()));
        }
        if let [Run { edge, faces: Some([f, g]), .. }] = runs.as_slice()
            && !along.is_empty()
            && let Some(ends) = edge_ends(weld.part, *edge)
            && let Some(body) = laid_round(weld, &[weld.part], [(0, *f), (0, *g)], &edge_points(weld.part, *edge, ends), along, *shapes)
        {
            return Ok((body, Vec::new()));
        }
        if let Some(path) = &opened
            && let Some(on) = one_corner(&placed)
            && let Some(body) = laid_directly(weld, &[weld.part], on, &path.lines(along), *shapes)
        {
            return Ok((body, Vec::new()));
        }
        convex_or_flat(face, &flat, |face| bead::weld(weld.part, &runs, face, spans, &within, *shapes, &weld.corner))
            .map(|(body, corners, toes)| {
                unproved.borrow_mut().extend(toes);
                (body, corners)
            })
            .map_err(bead_refusal)
    };
    let shortened = |(shapes, spans, _): &LaidGroup| {
        let [Run { edge, faces: Some([f, g]), .. }] = runs.as_slice() else { return None };
        let body = laid_shortened(weld, &[weld.part], [(0, *f), (0, *g)], edge_ends(weld.part, *edge)?, spans, *shapes)?;
        Some((body, Vec::new()))
    };
    let (bodies, short_ends) = shaped_or_square(&mut groups, build, shortened)?;
    note_joints(&[weld.part], &placed, if flat.get() { BeadFace::Arc(0.0) } else { face });
    let mut bodies = bodies.into_iter();
    let (body, corners) = bodies.next().ok_or(FilletRefusal::AllSectionsSkipped)?;
    let more = bodies.map(|(body, _)| body).collect::<Vec<Body>>();
    let (body, more) = rejoined(body, more, &groups);
    if flat.get() {
        notices.push(FilletNotice::ConvexBuiltFlat);
    }
    toe_notices(unproved.take(), &joints, &mut notices);
    match &opened {
        Some(_) => hole_notices_each(&[weld.part], &placed, &joints, face, &groups, &mut notices),
        None => hole_notices(&[weld.part], &placed, &joints, face, &hole_spans(spans), &mut notices),
    }
    Ok(Fillet { body, notices, start, length, paths: several, run: from.map(ends_of), more, sections, chained, course, corners, short_ends })
}

/// Whether none of the weld lies where a fillet runs: every run a tube on a tube opening past
/// [`MAX_TUBE_FILLET_DEGREES`], and none of the stretches [`tube_stops`] gave it (`within`) meets
/// the weld's `spans` (none: the whole edge). Built, the bead would hold nothing.
// shortcut: a run cut short by a leg off its face as well counts as past the angle here; tell
// the two apart if a weld is found that only the leg stops.
fn only_past_fillet_angle(within: &[Option<Vec<[f64; 2]>>], angles: &[JointAngle], spans: &[[f64; 2]]) -> bool {
    let meets = |&[from, to]: &[f64; 2]| spans.is_empty() || spans.iter().any(|&[a, b]| a < to && from < b);
    !within.is_empty()
        && angles.iter().all(|a| a.range[1].to_degrees() > MAX_TUBE_FILLET_DEGREES + ANGLE_SLACK)
        && within.iter().all(|w| w.as_ref().is_some_and(|stretches| !stretches.iter().any(meets)))
}

/// Each edge's stretches `along` (#24180 W10) within its stretches `stops` (one per edge, or none;
/// `None`: the whole edge), as [`bead::weld`]'s `within`.
fn stretches_within(along: &[Option<Vec<[f64; 2]>>], stops: &[Option<Vec<[f64; 2]>>]) -> Vec<Option<Vec<[f64; 2]>>> {
    along
        .iter()
        .enumerate()
        .map(|(i, own)| match (own, stops.get(i).cloned().flatten()) {
            (Some(own), Some(stop)) => {
                Some(own.iter().flat_map(|&[a, b]| stop.iter().map(move |&[c, d]| [a.max(c), b.min(d)])).filter(|[from, to]| from < to).collect())
            }
            (own, stop) => own.clone().or(stop),
        })
        .collect()
}

/// The lengths of `laid` that are built, each with its end shapes (`shapes` where it sets none),
/// grouped by them in the order their first length is laid: one bead each (6d).
pub(crate) fn by_shapes(laid: &[Laid], shapes: [End; 2]) -> Vec<([End; 2], Vec<[f64; 2]>)> {
    let mut groups: Vec<([End; 2], Vec<[f64; 2]>)> = Vec::new();
    for l in laid.iter().filter(|l| !l.skip) {
        let own = [l.ends[0].unwrap_or(shapes[0]), l.ends[1].unwrap_or(shapes[1])];
        match groups.iter_mut().find(|(s, _)| *s == own) {
            Some((_, spans)) => spans.push(l.span),
            None => groups.push((own, vec![l.span])),
        }
    }
    groups
}

/// Each joint's stretches, as [`bead::weld`]'s `within`.
type Stretches = Vec<Option<Vec<[f64; 2]>>>;

/// One length on `chain`, on the stretches `spans` of its path (the one it starts in last, where it
/// runs over a closed path's start), with the end shapes `shapes` along the path: each joint's
/// stretches, with the shapes at the joints' own starts and ends (W123). The kernel shapes every
/// joint's stretch from that joint's own start, and the path may run against it. A length that
/// starts on a joint the path runs along and ends on one it runs against (or the other way round)
/// has no two shapes that are right for both: its shaped ends are laid as pieces of their own, cut
/// off half way along their joints' stretches ([`rejoined`] makes them one bead again), what is
/// between them first.
fn end_shaped(chain: &bead::Chain, lengths: &[f64], spans: &[[f64; 2]], shapes: [End; 2]) -> Vec<([End; 2], Stretches)> {
    let along = bead::chain_stretches(chain, lengths, spans);
    if shapes[0] == shapes[1] {
        return vec![(shapes, along)];
    }
    // the joint the length starts on, or ends on: its place, whether the path runs against it, and
    // the length's stretch of it
    let on = |span: Option<&[f64; 2]>, last: bool| -> Option<(usize, bool, [f64; 2])> {
        let own = bead::chain_stretches(chain, lengths, &[*span?]);
        let mut found = chain.order.iter().filter_map(|&(i, back)| Some((i, back, *own.get(i)?.as_ref()?.first()?)));
        if last { found.next_back() } else { found.next() }
    };
    let (Some(first), Some(last)) = (on(spans.last(), false), on(spans.first(), true)) else { return vec![(shapes, along)] };
    if first.1 == last.1 {
        return vec![(if first.1 { [shapes[1], shapes[0]] } else { shapes }, along)];
    }
    let mut rest = along;
    let mut tips = Vec::new();
    for ((joint, back, [from, to]), shape, start) in [(first, shapes[0], true), (last, shapes[1], false)] {
        if shape == End::Square {
            continue;
        }
        let half = 0.5 * (from + to);
        // whether the length's end is where the stretch starts on its joint
        let at_start = start != back;
        let (tip, left, own) =
            if at_start { ([from, half], [half, to], [shape, End::Square]) } else { ([half, to], [from, half], [End::Square, shape]) };
        let mut only: Stretches = vec![Some(Vec::new()); lengths.len()];
        if let (Some(only), Some(rest)) = (only.get_mut(joint), rest.get_mut(joint)) {
            (*only, *rest) = (Some(vec![tip]), Some(vec![left]));
        }
        tips.push((own, only));
    }
    let mut out = vec![([End::Square; 2], rest)];
    out.extend(tips);
    out
}

/// A weld's bodies, one for each of `groups`, those of a length laid in pieces ([`end_shaped`])
/// joined into the first where two groups' stretches touch; one the kernel does not join stays a
/// body of its own.
fn rejoined(body: Body, more: Vec<Body>, groups: &[([End; 2], Vec<[f64; 2]>, Stretches)]) -> (Body, Vec<Body>) {
    let touch = |a: &Stretches, b: &Stretches| {
        a.iter().zip(b).any(|(a, b)| a.iter().flatten().any(|s| b.iter().flatten().any(|t| s[1] == t[0] || s[0] == t[1])))
    };
    if !groups.iter().enumerate().any(|(i, (_, _, a))| groups.iter().skip(i + 1).any(|(_, _, b)| touch(a, b))) {
        return (body, more);
    }
    let (mut one, mut apart) = (body, Vec::new());
    for piece in more {
        match solidcraft_kernel::boolean(&one, &piece, solidcraft_kernel::BoolOp::Union) {
            Ok(Some(whole)) => one = whole,
            _ => apart.push(piece),
        }
    }
    (one, apart)
}

/// The lengths of `row` along a path `length` long ([`row_spans`]); no row: the whole path as one.
fn laid_on(row: Option<&Row>, length: f64, joint: usize, notices: &mut Vec<FilletNotice>) -> Result<Vec<Laid>> {
    match row {
        Some(row) => row_spans(row, length, joint, notices),
        None => Ok(vec![Laid { number: 1, span: [0.0, 1.0], ends: [None; 2], skip: false }]),
    }
}

/// The lengths of `laid`, spans of the joint `ends` (its first end first) `length` long, in space
/// and along it from the end the row is laid from, its last end when `turned` (shortcut: on the
/// chord between the joint's ends, which a curved edge's lengths are shown on too; upgrade when
/// the Weld panel picks lengths of curved joints).
pub(crate) fn placed_sections(laid: &[Laid], [a, b]: [Vec3; 2], length: f64, turned: bool) -> Vec<PlacedSection> {
    let at = |t: f64| {
        let p = a + (b - a) * t;
        [p.x, p.y, p.z]
    };
    let from_row = |t: f64| if turned { 1.0 - t } else { t };
    laid.iter()
        .map(|l| {
            let [s, e] = if turned { [l.span[1], l.span[0]] } else { l.span };
            PlacedSection {
                number: l.number,
                ends: [at(s), at(e)],
                skip: l.skip,
                other_side: false,
                along: [from_row(s) * length, from_row(e) * length],
            }
        })
        .collect()
}

/// The path each of the joints `each` (as [`row_over`] has them) belongs to: the lowest joint it reaches
/// end to end, through others.
fn paths_apart(each: &[([Vec3; 2], f64, Vec<[f64; 3]>)], reach: f64) -> Vec<usize> {
    let tips: Vec<[[f64; 3]; 2]> = each.iter().map(|(e, ..)| ends_of(*e)).collect();
    let meet = |i: usize, j: usize| tips[i].iter().any(|&p| tips[j].iter().any(|&q| closes([p, q], reach)));
    let mut path: Vec<usize> = (0..each.len()).collect();
    let mut changed = true;
    while changed {
        changed = false;
        for i in 0..each.len() {
            for j in 0..each.len() {
                if path[j] < path[i] && meet(i, j) {
                    path[i] = path[j];
                    changed = true;
                }
            }
        }
    }
    path
}

/// [`Fillet::paths`] of the joints `each`.
fn several_paths(each: &[([Vec3; 2], f64, Vec<[f64; 3]>)], reach: f64) -> Option<(Vec<f64>, bool)> {
    let path = paths_apart(each, reach);
    let mut firsts = path.clone();
    firsts.sort_unstable();
    firsts.dedup();
    if firsts.len() < 2 {
        return None;
    }
    let (mut lengths, mut longest, mut closed) = (Vec::with_capacity(firsts.len()), 0.0, false);
    for first in firsts {
        let mine = || each.iter().zip(&path).filter(|(_, path)| **path == first).map(|(joint, _)| joint);
        let own: Vec<f64> = mine().map(|(_, length, _)| *length).collect();
        let length: f64 = own.iter().sum();
        if length > longest {
            let ends: Vec<[[f64; 3]; 2]> = mine().map(|(e, ..)| ends_of(*e)).collect();
            (longest, closed) = (length, bead::chain(&ends, &own, reach).is_some_and(|chain| closes(chain.ends, reach)));
        }
        lengths.push(length);
    }
    Some((lengths, closed))
}

/// A row laid over joints `each` (their ends, each its curve's start first, lengths and points
/// from their start) that meet end to end, carried over their corners, or round a closed path
/// (#24180 W10): each group of end shapes with every joint's stretches
/// ([`bead::chain_stretches`]), the start chosen afresh, the path's ends from the end the row is
/// laid from, and its lengths in space. `joints`: the number the row's notices name each joint by.
/// Joints that make several paths apart (SM37: two stiffeners in one weld) get a row each, its
/// lengths numbered on from the last path's, the saved start the first path's; the others start at
/// their end nearest the first's start, whichever way their edges run, so that a fillet's other
/// side lays each of its rows from the same end (W114). A path that ends before the first length
/// starts is told, and the others laid (B11-5). `row` none: the paths whole.
#[allow(clippy::type_complexity)]
fn row_over(
    weld: &FilletWeld,
    parts: &[&Body],
    row: Option<&Row>,
    each: &[([Vec3; 2], f64, Vec<[f64; 3]>)],
    joints: &[usize],
    notices: &mut Vec<FilletNotice>,
) -> Result<(Vec<([End; 2], Vec<Option<Vec<[f64; 2]>>>)>, Option<RowStart>, [Vec3; 2], Vec<PlacedSection>, Course)> {
    let path = paths_apart(each, profiles::zone_tolerance()?);
    let mut firsts: Vec<usize> = path.clone();
    firsts.sort_unstable();
    firsts.dedup();
    let mut out: (Vec<([End; 2], Vec<Option<Vec<[f64; 2]>>>)>, Option<RowStart>, [Vec3; 2], Vec<PlacedSection>, Course) =
        (Vec::new(), None, [Vec3::ZERO; 2], Vec::new(), Vec::new());
    let (mut numbered, mut along) = (0, 0.0);
    let mut used = vec![false; row.map_or(0, |row| row.sections.len())];
    // where the first path starts, laid or not; whether one is laid; the ones none of the lengths
    // reach, and the first one's refusal
    let (mut lead, mut laid, mut missed, mut refused) = (None::<Vec3>, false, Vec::new(), None);
    for &first in &firsts {
        let mine: Vec<usize> = (0..each.len()).filter(|&i| path[i] == first).collect();
        let own: Vec<([Vec3; 2], f64, Vec<[f64; 3]>)> = mine.iter().filter_map(|&i| each.get(i).cloned()).collect();
        // the panel numbers the lengths on across the paths: this path's own settings, numbered
        // from 1 (shortcut: a length the last path left out past its end shares its number with
        // this path's first; upgrade if a setting on such a length is seen to land on both)
        let path_row = row.map(|row| {
            let mine = |(s, used): (&RowSection, &mut bool)| {
                let number = s.number.checked_sub(numbered).filter(|n| (1..=row.count).contains(n))?;
                *used = true;
                Some(RowSection { number, ..*s })
            };
            Row { sections: row.sections.iter().zip(used.iter_mut()).filter_map(mine).collect(), ..row.clone() }
        });
        let number = mine.first().and_then(|&i| joints.get(i)).copied().unwrap_or(1);
        let (groups, start, from, sections, course) = match row_one(weld, parts, path_row.as_ref(), &own, number, lead, notices) {
            Err(why) if starts_past(&why) => {
                // (the others start at the end nearest its start all the same: the weld's other side,
                // or its next rebuild, may reach it)
                let (_, start, from, ..) = row_one(weld, parts, None, &own, number, lead, &mut Vec::new())?;
                if lead.is_none() {
                    (out.1, lead) = (start.filter(|_| weld.start.is_none()), Some(from[0]));
                }
                let length: f64 = own.iter().map(|(_, l, _)| *l).sum();
                let saved = path_row.as_ref().map_or(0, |row| row.count as usize);
                missed.push(FilletNotice::RowPastJoint { joint: number, length, built: 0, saved });
                refused.get_or_insert(why);
                along += length;
                continue;
            }
            // (a whole weld whose joints branch: each joint shaped as it runs)
            Err(FilletRefusal::RowNotOnePath { .. }) if row.is_none() => {
                (vec![(weld.ends, vec![None; own.len()])], None, [Vec3::ZERO; 2], Vec::new(), Course::new())
            }
            made => made?,
        };
        for (shapes, stretches) in groups {
            let mut all = vec![Some(Vec::new()); each.len()];
            for (&i, s) in mine.iter().zip(stretches) {
                all[i] = s;
            }
            out.0.push((shapes, all));
        }
        if lead.is_none() {
            (out.1, lead) = (start, Some(from[0]));
        }
        if !laid {
            (laid, out.2, out.4) = (true, from, course);
        }
        let length: f64 = own.iter().map(|(_, l, _)| *l).sum();
        let count = sections.iter().map(|s| s.number).max().unwrap_or(0);
        out.3.extend(sections.into_iter().map(|s| PlacedSection { number: s.number + numbered, along: s.along.map(|a| a + along), ..s }));
        (numbered, along) = (numbered + count, along + length);
    }
    if let Some(why) = refused.filter(|_| !laid) {
        return Err(why);
    }
    notices.extend(missed);
    for (s, _) in row.iter().flat_map(|row| &row.sections).zip(used).filter(|(_, used)| !used) {
        notices.push(FilletNotice::SectionNotInRow { number: s.number });
    }
    Ok(out)
}

/// Whether lengths are refused because all of them start at or past their joint's end ([`row_spans`]).
pub(crate) fn starts_past(why: &FilletRefusal) -> bool {
    matches!(why, FilletRefusal::Invalid(words) if words.starts_with("the weld starts past the end of its joint"))
}

/// [`row_over`] on joints `each` that make one path; `after`: where the weld's first path starts,
/// for one after it (none: this is the first, the one its saved start is laid from).
#[allow(clippy::type_complexity)]
fn row_one(
    weld: &FilletWeld,
    parts: &[&Body],
    row: Option<&Row>,
    each: &[([Vec3; 2], f64, Vec<[f64; 3]>)],
    joint: usize,
    after: Option<Vec3>,
    notices: &mut Vec<FilletNotice>,
) -> Result<(Vec<([End; 2], Vec<Option<Vec<[f64; 2]>>>)>, Option<RowStart>, [Vec3; 2], Vec<PlacedSection>, Course)> {
    let saved = if after.is_none() { weld.start } else { None };
    let ends: Vec<[[f64; 3]; 2]> = each.iter().map(|(e, ..)| ends_of(*e)).collect();
    let lengths: Vec<f64> = each.iter().map(|(_, l, _)| *l).collect();
    let paths: Vec<Vec<[f64; 3]>> = each.iter().map(|(.., p)| p.clone()).collect();
    let reach = profiles::zone_tolerance()?;
    let chain = bead::chain(&ends, &lengths, reach).ok_or(FilletRefusal::RowNotOnePath { joints: each.len() })?;
    let laid = match row {
        Some(row) => {
            let closed = closes(chain.ends, reach);
            let mut laid = row_round(row, chain.length, closed, joint, notices)?;
            if closed {
                on_over_start(row, chain.length, joint, &mut laid, notices);
            }
            laid
        }
        None => laid_on(None, chain.length, joint, notices)?,
    };
    let [first, last] = chain.ends.map(Vec3::from);
    // a closed path has no end to start from: the row starts at the saved start's point, else
    // at the path's start, saved (Weld Bead Geometry p60); one length may then run over the
    // path's start (shortcut: built there as two pieces that touch, upgrade if the seam shows)
    let round = closes(chain.ends, reach);
    let off = |from: Vec3, p: Vec3| solidcraft_kernel::points::point_distance(from.into(), p.into()).map_or(f64::INFINITY, |d| d.value);
    let (laid, start, from, turned, phase) = if round {
        let place = |p: [f64; 3]| bead::chain_place(&chain, &paths, &lengths, p);
        let point = |t: f64| Vec3::from(bead::chain_point(&chain, &paths, &lengths, t));
        // (a tube's bore may run the other way round than its outside, by how the tube was made: each its own tube's way)
        let by = |way: &PathWay| off(point(place(way.0[0])), Vec3::from(way.0[0]));
        let way = weld.way.iter().flatten().min_by(|a, b| by(a).total_cmp(&by(b)));
        let back = way.is_some_and(|([a, b], _)| (place(*b) - place(*a)).rem_euclid(1.0) > 0.5);
        let (phase, start) = match (saved.and(weld.start_at), way.filter(|_| after.is_some())) {
            // (a whole one has no lengths to start anywhere)
            (Some(p), _) if row.is_some() => (place(p), None),
            // (a second tube's bore starts where its outside does; a hair off the path's own start is that start)
            (_, Some(([a, _], on))) if row.is_some() => {
                let from = (if back { place(*a) + on } else { place(*a) - on }).rem_euclid(1.0);
                (if from.min(1.0 - from) * chain.length <= reach { 0.0 } else { from }, None)
            }
            _ => (0.0, ring_start(parts, first)?),
        };
        let at = point(phase);
        let mut laid = if back { turned_round(&laid) } else { laid };
        // (a From/To that runs on over the start, turned round, starts before it: once round further on)
        for l in laid.iter_mut().filter(|l| l.span[0] < 0.0) {
            l.span = l.span.map(|t| t + 1.0);
        }
        (laid, start, [at, at], back, phase)
    } else {
        let (laid, start, from, turned) = match after {
            Some(p) if off(last, p) + reach < off(first, p) => (turned_round(&laid), None, [last, first], true),
            _ => from_start(saved, parts, laid, [first, last])?,
        };
        (laid, start, from, turned, 0.0)
    };
    // fractions of the row to fractions of the path from its start
    let shift = |t: f64| if t + phase > 1.0 { t + phase - ((t + phase).ceil() - 1.0) } else { t + phase };
    let over = |spans: Vec<[f64; 2]>| -> Vec<[f64; 2]> {
        let mut out = Vec::new();
        for [a, b] in spans {
            // (a From/To that runs on over the row's start may start past the path's as well)
            let on = if a + phase >= 1.0 { phase - 1.0 } else { phase };
            match (a + on, b + on) {
                (a, b) if b > 1.0 => out.extend([[a, 1.0], [0.0, b - 1.0]]),
                (a, b) => out.push([a, b]),
            }
        }
        out.sort_by(|x, y| x[0].total_cmp(&y[0]));
        out
    };
    let shapes = if turned { [weld.ends[1], weld.ends[0]] } else { weld.ends };
    // the lengths built, grouped by their end shapes as [`by_shapes`] groups them on one joint
    let mut groups: Vec<([End; 2], Stretches)> = Vec::new();
    for l in laid.iter().filter(|l| !l.skip) {
        let own = [l.ends[0].unwrap_or(shapes[0]), l.ends[1].unwrap_or(shapes[1])];
        // (all the way round, wherever it starts: one piece)
        let whole = round && l.span[1] - l.span[0] >= 1.0 - 1e-9;
        let spans = if whole { vec![[0.0, 1.0]] } else { over(vec![l.span]) };
        let made = if whole {
            // (all round: no end to shape)
            vec![(own, bead::chain_stretches(&chain, &lengths, &spans))]
        } else {
            end_shaped(&chain, &lengths, &spans, own)
        };
        for (own, along) in made {
            let Some((_, all)) = groups.iter_mut().find(|(s, _)| *s == own) else {
                groups.push((own, along));
                continue;
            };
            for (mine, new) in all.iter_mut().zip(along) {
                if let (Some(mine), Some(new)) = (mine.as_mut(), new) {
                    mine.extend(new);
                    mine.sort_by(|x, y| x[0].total_cmp(&y[0]));
                }
            }
        }
    }
    let at = |t: f64| bead::chain_point(&chain, &paths, &lengths, shift(t));
    let from_row = |t: f64| if turned { 1.0 - t } else { t };
    let sections = laid
        .iter()
        .map(|l| {
            let [s, e] = if turned { [l.span[1], l.span[0]] } else { l.span };
            PlacedSection {
                number: l.number,
                ends: [at(s), at(e)],
                skip: l.skip,
                other_side: false,
                along: [from_row(s) * chain.length, from_row(e) * chain.length],
            }
        })
        .collect();
    // (fine enough for the arrows' heads to stand on the path; a corner between two points is cut)
    let steps = 144;
    let course = (0..=steps).map(|k| f64::from(k) / f64::from(steps)).map(|t| (t * chain.length, at(from_row(t)))).collect();
    Ok((groups, start, from, sections, course))
}

/// Tells joint `joint`'s bead stopped at `stop`: past [`MAX_TUBE_FILLET_DEGREES`] once per
/// joint ([`FilletNotice::StopsPastFilletAngle`]), where a leg runs off its face once per joint
/// and angle ([`FilletNotice::StopsWhereLegLeavesFace`]).
fn tell_stop(joint: usize, stop: BeadStop, notices: &mut Vec<FilletNotice>) {
    let told = match stop.cause {
        StopCause::Angle => FilletNotice::StopsPastFilletAngle {
            joint,
            degrees: MAX_TUBE_FILLET_DEGREES,
            zone: TubeZone::of(MAX_TUBE_FILLET_DEGREES),
            source: TUBE_FILLET_STOP,
        },
        // `StopCause` is the kernel's and may grow: any other stop is a leg's
        _ => {
            let degrees = stop.angle.to_degrees();
            FilletNotice::StopsWhereLegLeavesFace { joint, degrees, zone: TubeZone::of(degrees) }
        }
    };
    let seen = notices.iter().any(|n| match (n, &told) {
        (FilletNotice::StopsPastFilletAngle { joint: j, .. }, FilletNotice::StopsPastFilletAngle { .. }) => *j == joint,
        (FilletNotice::StopsWhereLegLeavesFace { joint: j, degrees: d, .. }, FilletNotice::StopsWhereLegLeavesFace { degrees, .. }) => {
            *j == joint && (d - degrees).abs() <= SAME_STOP_DEGREES
        }
        _ => false,
    });
    if !seen {
        notices.push(told);
    }
}

/// How near two stops' angles are told as one ([`tube_stops`]): the stops of a symmetric
/// joint read their angle each from its own edge, apart by the crossings' placing (some 1e-4
/// degrees).
const SAME_STOP_DEGREES: f64 = 0.1;

/// Each run's stretches where it is a tube on a tube and its bead stops: where the faces open
/// past [`MAX_TUBE_FILLET_DEGREES`], told once per joint
/// ([`FilletNotice::StopsPastFilletAngle`]), and where a leg runs off its face before that,
/// told once per joint and angle ([`FilletNotice::StopsWhereLegLeavesFace`]), each only where
/// the weld's `spans` (fractions of each edge; none: the whole edge) reach the stop. `None`
/// for a run the bead runs the whole of, and for one whose toes are off all along (refused as
/// the build refuses a leg past its face, with the size that fits); no stretch for a run past
/// the limit all along; none at all where no run stops. With them, whether any stretch ends
/// where a leg runs off its face ([`StopCause::Angle`] is the only stop past the angle).
fn tube_stops(
    part: &Body,
    runs: &[Run],
    angles: &[JointAngle],
    face: BeadFace,
    spans: &[[f64; 2]],
    notices: &mut Vec<FilletNotice>,
) -> Result<(Vec<Option<Vec<[f64; 2]>>>, bool)> {
    // where along an edge the weld's spans reach (none: the whole edge)
    let reached = |at: f64| spans.is_empty() || spans.iter().any(|&[from, to]| from <= at && at <= to);
    let mut within = Vec::with_capacity(runs.len());
    let mut leg_cut = false;
    for (run, a) in runs.iter().zip(angles) {
        if a.beta.is_none() {
            within.push(None);
            continue;
        }
        let found = bead::run_stretches(part, run, face, MAX_TUBE_FILLET_DEGREES.to_radians())?;
        let whole = matches!(found.as_slice(), [one] if one.stops == [None, None]);
        // no stretch: an edge past the limit all along is left out; one whose toes are off all
        // along is refused as the build refuses a leg past its face
        if found.is_empty() && a.range[0].to_degrees() > MAX_TUBE_FILLET_DEGREES + ANGLE_SLACK {
            tell_stop(a.joint, BeadStop { angle: MAX_TUBE_FILLET_DEGREES.to_radians(), cause: StopCause::Angle }, notices);
            within.push(Some(Vec::new()));
            continue;
        }
        if whole || found.is_empty() {
            within.push(None);
            continue;
        }
        leg_cut |= found.iter().flat_map(|s| s.stops).flatten().any(|stop| !matches!(stop.cause, StopCause::Angle));
        let ends = found.iter().flat_map(|s| [(s.span[0], s.stops[0]), (s.span[1], s.stops[1])]);
        for stop in ends.filter(|&(at, _)| reached(at)).filter_map(|(_, stop)| stop) {
            tell_stop(a.joint, stop, notices);
        }
        within.push(Some(found.iter().map(|s| s.span).collect()));
    }
    if within.iter().all(Option::is_none) {
        within.clear();
    }
    Ok((within, leg_cut))
}

/// `spans` laid from a joint's other end: turned round, each length's own end shapes with it.
fn turned_round(spans: &[Laid]) -> Vec<Laid> {
    spans.iter().rev().map(|l| Laid { span: [1.0 - l.span[1], 1.0 - l.span[0]], ends: [l.ends[1], l.ends[0]], ..*l }).collect()
}

/// `spans`, fractions of a joint with ends `ends` from its first, laid from the end the weld's
/// saved start `start` touches ([`FilletWeld::start`]): turned round when that is the joint's last
/// end (each length's own end shapes swapped with it). A start that touches neither end alone (the other
/// side of a joint round a bend, a sheet's thickness off) lays them from the end nearest it, the first
/// where both are as near, and is chosen afresh there, with a face of
/// `parts` touching it and not the other end, for the weld to save. With the joint's ends from
/// the one the spans are laid from, and whether that is the joint's last end (the spans turned).
pub(crate) fn from_start(
    start: Option<(&Body, usize)>,
    parts: &[&Body],
    spans: Vec<Laid>,
    ends: [Vec3; 2],
) -> Result<(Vec<Laid>, Option<RowStart>, [Vec3; 2], bool)> {
    let reach = profiles::zone_tolerance()?;
    if let Some((part, face)) = start {
        let touches = |p: Vec3| -> Result<bool> { Ok(part.point_lies_on_face(face, p, reach)?.is_some()) };
        match (touches(ends[0])?, touches(ends[1])?) {
            (true, false) => return Ok((spans, None, ends, false)),
            (false, true) => return Ok((turned_round(&spans), None, [ends[1], ends[0]], true)),
            _ => {}
        }
    }
    let off = |p: Vec3| {
        let (part, face) = start?;
        part.closest_to_point(&[face], &[], [p.x, p.y, p.z]).ok().flatten().map(|c| c.distance)
    };
    let turned = off(ends[0]).zip(off(ends[1])).is_some_and(|(first, last)| last + reach < first);
    let (spans, ends) = if turned { (turned_round(&spans), [ends[1], ends[0]]) } else { (spans, ends) };
    let [at, far] = ends;
    for (place, part) in parts.iter().enumerate() {
        for (face, _) in part.faces_within(at, reach)? {
            if part.point_lies_on_face(face, far, reach)?.is_none() {
                return Ok((spans, Some(RowStart { part: place, face, at: [at.x, at.y, at.z] }), ends, turned));
            }
        }
    }
    Ok((spans, None, ends, turned))
}

/// The joint of `each` nearest the picks `at` (the sum of their distances from its chord), where it
/// is straight: its chord as long as it, within `reach`.
fn nearest_straight(each: &[JointRead], at: [[f64; 3]; 2], reach: f64) -> Option<JointRead> {
    let gap = |[a, b]: [[f64; 3]; 2], p: [f64; 3]| {
        let d = affine::translated_point(b, a.map(|v| -v));
        let whole = affine::distance_along(a, d, b);
        let s = if whole > 0.0 { (affine::distance_along(a, d, p) / whole).clamp(0.0, 1.0) } else { 0.0 };
        solidcraft_kernel::points::point_distance(affine::parallelogram_point(a, d, [0.0; 3], s, 0.0), p).map_or(f64::INFINITY, |d| d.value)
    };
    let near = |j: &JointRead| at.iter().map(|&p| gap(j.ends, p)).sum::<f64>();
    let one = *each.iter().min_by(|x, y| near(x).total_cmp(&near(y)))?;
    let chord = solidcraft_kernel::points::point_distance(one.ends[0], one.ends[1]).ok()?.value;
    ((chord - one.length).abs() <= reach).then_some(one)
}

/// Whether a path with ends `[a, b]` closes: its ends within `reach`.
fn closes([a, b]: [[f64; 3]; 2], reach: f64) -> bool {
    (0..3).map(|i| (a[i] - b[i]).det_powi(2)).sum::<f64>().sqrt() <= reach
}

/// The start of a row round a closed path chosen afresh at its start `at` (#24180 W10), for the
/// weld to save: a face of `parts` there, the first found; none where no face is.
pub(crate) fn ring_start(parts: &[&Body], at: Vec3) -> Result<Option<RowStart>> {
    let reach = profiles::zone_tolerance()?;
    for (place, part) in parts.iter().enumerate() {
        if let Some((face, _)) = part.faces_within(at, reach)?.into_iter().next() {
            return Ok(Some(RowStart { part: place, face, at: [at.x, at.y, at.z] }));
        }
    }
    Ok(None)
}

/// `ends` as coordinates.
fn ends_of(ends: [Vec3; 2]) -> [[f64; 3]; 2] {
    ends.map(|p| [p.x, p.y, p.z])
}

/// Why lengths that all start at or past their joint's end are refused ([`row_spans`]).
pub(crate) const PAST_END: &str = "the weld starts past the end of its joint: give it a start inside the joint's length";

/// The lengths of `row` along a joint `length` long, as fractions of it from its start (T345), in
/// order, the ones left out too (6d): lengths starting at or past its end are left out, one
/// running past it is cut there, with [`FilletNotice::RowPastJoint`]. A length set on its own
/// takes its own start and length; built lengths that then overlap are built as one, with
/// [`FilletNotice::SectionsJoined`].
pub(crate) fn row_spans(row: &Row, length: f64, joint: usize, notices: &mut Vec<FilletNotice>) -> Result<Vec<Laid>> {
    if row.count == 0 || !positive(row.length) || !positive(row.pitch) || !positive(length) {
        return Err(FilletRefusal::Invalid("intermittent lengths need a count, a length and a pitch, finite and positive"));
    }
    if row.count > 1 && row.pitch <= row.length {
        return Err(FilletRefusal::Invalid("intermittent lengths whose pitch is no longer than they are leave no gap: weld the joint whole"));
    }
    if !(row.offset.is_finite() && row.offset >= 0.0) || row.reach.is_some_and(|r| !(r.is_finite() && r > row.offset)) {
        return Err(FilletRefusal::Invalid("a weld's From/To needs a start of 0 or more and a positive length"));
    }
    for section in row.sections.iter().filter(|e| e.number > row.count) {
        notices.push(FilletNotice::SectionNotInRow { number: section.number });
    }
    // each length where it is set to start and how long, in millimetres, in the order laid
    let mut lengths: Vec<(f64, f64, RowSection)> = (1..=row.count)
        .map(|number| {
            let own = row.sections.iter().find(|e| e.number == number).copied().unwrap_or(RowSection { number, ..RowSection::default() });
            let from = own.start.unwrap_or(row.offset + f64::from(number - 1) * row.pitch);
            (from, from + own.length.unwrap_or(row.length), own)
        })
        .collect();
    lengths.sort_by(|x, y| x.0.total_cmp(&y.0));
    // a length ending within a hair of the joint's end ends there (the panel writes lengths to a
    // millionth of a millimetre)
    let slack = (length * 1e-9).max(1e-5_f64.min(length * 1e-3));
    let stop = row.reach.map_or(length, |r| r.min(length));
    let mut laid: Vec<Laid> = Vec::new();
    let mut cut = false;
    for (from, to, own) in lengths {
        if from >= stop - slack {
            cut |= stop >= length - slack && !own.skip;
            continue;
        }
        let to = to.min(row.reach.unwrap_or(f64::INFINITY));
        cut |= to > length + slack && !own.skip;
        let span = [from / length, if to >= length - slack { 1.0 } else { to / length }];
        // built lengths set on their own that overlap the one before are built with it
        if !own.skip
            && let Some(last) = laid.iter_mut().rev().find(|l| !l.skip)
            && span[0] < last.span[1]
        {
            notices.push(FilletNotice::SectionsJoined { numbers: [last.number, own.number] });
            if span[1] > last.span[1] {
                (last.span[1], last.ends[1]) = (span[1], own.ends[1]);
            }
            continue;
        }
        laid.push(Laid { number: own.number, span, ends: own.ends, skip: own.skip });
    }
    let built = laid.iter().filter(|l| !l.skip).count();
    if built == 0 {
        if laid.is_empty() || row.sections.iter().all(|e| !e.skip) {
            return Err(FilletRefusal::Invalid(PAST_END));
        }
        return Err(FilletRefusal::AllSectionsSkipped);
    }
    if cut {
        notices.push(FilletNotice::RowPastJoint { joint, length, built, saved: row.count as usize });
    }
    Ok(laid)
}

/// [`row_spans`] on a path that may run `closed`: round one the last length keeps the row's gap from
/// the first too, so N lengths take N pitches there (B27-10). One that would not is cut there or left
/// out, told as on an open path's end; a length set on its own stays as it is set.
pub(crate) fn row_round(row: &Row, length: f64, closed: bool, joint: usize, notices: &mut Vec<FilletNotice>) -> Result<Vec<Laid>> {
    let before = notices.len();
    let mut laid = row_spans(row, length, joint, notices)?;
    if !closed || row.count < 2 {
        return Ok(laid);
    }
    let stop = row.offset + length - (row.pitch - row.length);
    let slack = (length * 1e-9).max(1e-5_f64.min(length * 1e-3));
    let as_set = |number: u32| number == 1 || row.sections.iter().any(|e| e.number == number && (e.start.is_some() || e.length.is_some()));
    let past = |l: &Laid| !as_set(l.number) && l.span[1] * length > stop + slack;
    if !laid.iter().any(|l| past(l) && !l.skip) {
        return Ok(laid);
    }
    laid.retain(|l| !past(l) || l.span[0] * length < stop - slack);
    for l in &mut laid {
        if past(l) {
            l.span[1] = stop / length;
        }
    }
    let now = laid.iter().filter(|l| !l.skip).count();
    if now == 0 {
        return Err(FilletRefusal::AllSectionsSkipped);
    }
    // (told once, with what is built now)
    let mut told = false;
    for notice in notices.iter_mut().skip(before) {
        if let FilletNotice::RowPastJoint { built, .. } = notice {
            (*built, told) = (now, true);
        }
    }
    if !told {
        notices.push(FilletNotice::RowPastJoint { joint, length, built: now, saved: row.count as usize });
    }
    Ok(laid)
}

/// Round a closed path `length` long the lengths of `row` within a From/To that ends past the path's start run on over it:
/// `laid` ([`row_round`]) anew, a span past 1 where a length lies over the start. At most once round, the last keeping the
/// row's gap from the first; one cut or left out for that is told at joint `joint`, one past the From/To's own end is not.
/// Lengths set on their own stay as they are.
pub(crate) fn row_over_start(row: &Row, length: f64, joint: usize, laid: &mut Vec<Laid>, notices: &mut Vec<FilletNotice>) {
    // (the panel writes lengths to a millionth of a millimetre: [`row_spans`]'s slack)
    const SLACK: f64 = 1e-5;
    let Some(reach) = row.reach.filter(|reach| *reach > length + SLACK) else { return };
    if row.sections.iter().any(|e| e.start.is_some() || e.length.is_some()) {
        return;
    }
    let round = row.offset + length - if row.count > 1 { row.pitch - row.length } else { 0.0 };
    let stop = reach.min(round);
    let mut cut = false;
    laid.clear();
    for number in 1..=row.count {
        let own = row.sections.iter().find(|e| e.number == number).copied().unwrap_or_default();
        let from = row.offset + f64::from(number - 1) * row.pitch;
        let to = from + row.length;
        cut |= round < reach - SLACK && to > round + SLACK && from < reach - SLACK && !own.skip;
        if from >= stop - SLACK {
            break;
        }
        let back = if from >= length - SLACK { length } else { 0.0 };
        let span = [(from - back).max(0.0) / length, (to.min(stop) - back) / length];
        laid.push(Laid { number, span, ends: own.ends, skip: own.skip });
    }
    notices.retain(|n| !matches!(n, FilletNotice::RowPastJoint { joint: at, .. } if *at == joint));
    if cut {
        let built = laid.iter().filter(|l| !l.skip).count();
        notices.push(FilletNotice::RowPastJoint { joint, length, built, saved: row.count as usize });
    }
}

/// Round a closed path `length` long a From/To alone (`row`) runs on over its start: its one length among
/// `laid` ([`row_round`]) then ends past 1, at most once round, and is not told as cut at joint `joint`'s end. Its
/// intermittent lengths do as well ([`row_over_start`]).
pub(crate) fn on_over_start(row: &Row, length: f64, joint: usize, laid: &mut Vec<Laid>, notices: &mut Vec<FilletNotice>) {
    row_over_start(row, length, joint, laid, notices);
    let alone = row.count == 1 && row.reach.is_none() && row.sections.is_empty();
    let to = row.offset + row.length.min(length);
    // (the panel writes lengths to a millionth of a millimetre: [`row_spans`]'s slack)
    if alone
        && to > length + 1e-5
        && let [one] = &mut laid[..]
    {
        one.span[1] = to / length;
        // (a length typed longer than once round stays told: the bead ends where it began)
        if row.length <= length + 1e-5 {
            notices.retain(|n| !matches!(n, FilletNotice::RowPastJoint { joint: at, .. } if *at == joint));
        }
    }
}

/// The exact length of record edge `edge` of `part`, along its own curve.
pub(crate) fn edge_length(part: &Body, edge: usize) -> Result<f64> {
    let e = part.edge_exact(edge).ok_or(FilletRefusal::Invalid("the joint's edge is not in the part"))?;
    solidcraft_kernel::curves::arc_length(e.parameters(), Some(e.interval))
        .ok()
        .filter(|l| positive(*l))
        .ok_or(FilletRefusal::Invalid("the joint's edge has no length to lay intermittent lengths along"))
}

/// The two ends of record edge `edge` of `part` on its exact curve, start first.
pub(crate) fn edge_ends(part: &Body, edge: usize) -> Option<[Vec3; 2]> {
    let curve = part.edge_curve(edge)?;
    let [t0, t1] = curve.interval();
    Some([curve.point(t0)?, curve.point(t1)?])
}

/// How many equal steps of its parameter an edge's points take ([`edge_points`]), as many as a
/// joint between parts takes ([`bead::MeetRead::points`]).
const EDGE_STEPS: usize = 64;

/// Record edge `edge` of `part`'s points on its exact curve, start first, at [`EDGE_STEPS`] equal
/// steps of its parameter, for placing along it ([`bead::chain_place`]); `ends` alone where the
/// curve does not evaluate.
fn edge_points(part: &Body, edge: usize, ends: [Vec3; 2]) -> Vec<[f64; 3]> {
    let n = EDGE_STEPS;
    let points = part.edge_curve(edge).and_then(|curve| {
        let [t0, t1] = curve.interval();
        (0..=n).map(|i| curve.point(t0 + (t1 - t0) * i as f64 / n as f64).map(|p| [p.x, p.y, p.z])).collect::<Option<Vec<_>>>()
    });
    points.unwrap_or_else(|| ends_of(ends).to_vec())
}

/// The corner a bead on `edge` of `part` lies in: the only one, or on a T of sheets the first
/// flange's (the other with `other_side`, Q281); a solid's edge picked for its other side says so.
fn corner(part: &Body, edge: usize, other_side: bool, joint: usize, notices: &mut Vec<FilletNotice>) -> Result<[usize; 2]> {
    let corners = bead::corners(part, edge)?;
    Ok(match (corners.as_slice(), other_side) {
        ([], _) => return Err(FilletRefusal::NoCorner { joint }),
        ([only], other) => {
            if other {
                notices.push(FilletNotice::OtherSideIsAnotherEdge { joint });
            }
            *only
        }
        ([first, _, ..], false) => *first,
        ([_, second, ..], true) => *second,
    })
}

/// The joint's pieces along record edges `edges` of `part`: each edge's ends and its length.
fn edge_pieces(part: &Body, edges: &[usize]) -> Result<Vec<JointRead>> {
    edges
        .iter()
        .map(|&edge| {
            let ends = edge_ends(part, edge).ok_or(FilletRefusal::Invalid("the joint's edge has no ends"))?;
            Ok(JointRead { ends: ends.map(<[f64; 3]>::from), length: edge_length(part, edge)? })
        })
        .collect()
}

/// [`FilletNotice::HoleUnderToe`] for each toe of the beads `placed` among `parts` (the joint each
/// is of in `joints`) that lies over a hole of its face, over `spans` (#24180 W19 item 2), once
/// per joint and part. Asked once the weld has built: a notice never decides whether a weld
/// builds, so a query that fails tells nothing (the kernel's cancel arrives as a failure too, and
/// the weld is built by then).
fn hole_notices(parts: &[&Body], placed: &[Placed], joints: &[usize], face: BeadFace, spans: &[[f64; 2]], notices: &mut Vec<FilletNotice>) {
    // (a hole anywhere in a part, a tube's open end, has the kernel find every joint again)
    if !placed.iter().any(|p| hole_near(parts, p)) {
        return;
    }
    let Ok(holes) = bead::holes_under(parts, placed, face, spans) else {
        return;
    };
    for hole in holes {
        let (Some(&joint), Some(one)) = (joints.get(hole.joint), placed.get(hole.joint)) else {
            continue;
        };
        if !hole_there(parts, one, hole.part, face, spans) {
            continue;
        }
        let notice = FilletNotice::HoleUnderToe { joint, part: hole.part };
        if !notices.contains(&notice) {
            notices.push(notice);
        }
    }
}

/// [`FilletNotice::ToeNotProved`] once for each place of `toes`, where the kernel built a toe but could not
/// prove it on its face; `joints` the joint each bead asked is of.
fn toe_notices(toes: Vec<ToeUnproved>, joints: &[usize], notices: &mut Vec<FilletNotice>) {
    for toe in toes {
        let Some(&joint) = joints.get(toe.joint) else { continue };
        let told = FilletNotice::ToeNotProved { joint, at: toe.at };
        if !notices.contains(&told) {
            notices.push(told);
        }
    }
}

/// Whether the hole the kernel told under a toe of `one` in part `part` is there: asked again over
/// each stretch in two parts. The kernel tells a hole too where its proof does not finish, and it
/// halves the hole's rim and the joint to prove them apart: a rim that runs beside the root from the
/// joint's one end to its other (a cap's side over a tube's bore, B17-10) is halved at the joint's own
/// places for ever, whichever side of the root it is on. Cut at the golden section the two never fall
/// on the same places. `true` where the kernel gives no answer: told, as it was.
fn hole_there(parts: &[&Body], one: &Placed, part: usize, face: BeadFace, spans: &[[f64; 2]]) -> bool {
    const GOLDEN: f64 = 0.618_033_988_749_895;
    let whole = [[0.0, 1.0]];
    let asked = if spans.is_empty() { &whole[..] } else { spans };
    let cut = |[from, to]: [f64; 2]| from + GOLDEN * (to - from);
    let first: Vec<[f64; 2]> = asked.iter().map(|&s| [s[0], cut(s)]).collect();
    let last: Vec<[f64; 2]> = asked.iter().map(|&s| [cut(s), s[1]]).collect();
    [first, last].iter().any(|spans| {
        bead::holes_under(parts, std::slice::from_ref(one), face, spans).map_or(true, |found| found.iter().any(|hole| hole.part == part))
    })
}

/// [`hole_notices`] for each of `placed` over its own stretches in `groups`.
fn hole_notices_each(
    parts: &[&Body],
    placed: &[Placed],
    joints: &[usize],
    face: BeadFace,
    groups: &[([End; 2], Vec<[f64; 2]>, Stretches)],
    notices: &mut Vec<FilletNotice>,
) {
    for (i, (one, joint)) in placed.iter().zip(joints).enumerate() {
        let own = groups.iter().filter_map(|(_, _, along)| along.get(i));
        let spans: Vec<[f64; 2]> = own.flat_map(|own| own.clone().unwrap_or_else(|| vec![[0.0, 1.0]])).collect();
        if !spans.is_empty() {
            hole_notices(parts, std::slice::from_ref(one), std::slice::from_ref(joint), face, &hole_spans(spans), notices);
        }
    }
}

/// Whether a hole may lie under a toe of the bead `placed`: a face of its joint, or one flat with it
/// that the toe may run on onto, has more than one loop. `true` where that is not read.
fn hole_near(parts: &[&Body], placed: &Placed) -> bool {
    use solidcraft_kernel::{FaceSurface, face_surface};
    let faces = match placed {
        Placed::Run { part, run } => match run.faces {
            Some([f, g]) => [(*part, f), (*part, g)],
            None => return true,
        },
        Placed::Meet(Meet { parts: [a, b], faces: [f, g], .. }) | Placed::Between(Between { parts: [a, b], faces: [f, g], .. }) => {
            [(*a, *f), (*b, *g)]
        }
        _ => return true,
    };
    faces.into_iter().any(|(part, f)| {
        let Some(&body) = parts.get(part) else { return true };
        let Some(FaceSurface::Plane { normal, .. }) = face_surface(body, f) else { return true };
        let n = normal.vec();
        (0..body.face_count()).filter(|&h| body.topology().face_loops(h).is_none_or(|loops| loops.len() > 1)).any(|h| match face_surface(body, h) {
            Some(FaceSurface::Plane { normal, .. }) => cad_geom::about_line::lean(normal.vec(), n) > 1.0 - 1e-6,
            Some(_) => false,
            None => true,
        })
    })
}

/// The lengths of `weld` that run along `lines`, pieces of its one joint between the flat faces `on`,
/// made without the kernel's bead ([`crate::weld_build::direct::straight_lengths`]). `None` for shaped
/// ends, a face on each half, a whole joint (no lines), and wherever they are not made so.
fn laid_directly(weld: &FilletWeld, parts: &[&Body], on: [(usize, usize); 2], lines: &[[[f64; 3]; 2]], shapes: [End; 2]) -> Option<Body> {
    if lines.is_empty() || shapes != [End::Square; 2] || weld.second.is_some() {
        return None;
    }
    crate::weld_build::direct::straight_lengths(parts, on, weld.size, weld.face, lines)
}

/// Lengths `spans` of the straight joint `ends` too short for their two shaped ends, each end as long as there
/// is room for ([`crate::weld_build::direct::lengths_ended`]); the whole joint without spans.
fn laid_shortened(
    weld: &FilletWeld,
    parts: &[&Body],
    on: [(usize, usize); 2],
    ends: [Vec3; 2],
    spans: &[[f64; 2]],
    shapes: [End; 2],
) -> Option<Body> {
    if weld.second.is_some() {
        return None;
    }
    let lines = lines_on(ends, if spans.is_empty() { &[[0.0, 1.0]] } else { spans });
    crate::weld_build::direct::lengths_ended(parts, on, weld.size, weld.face, &lines, shapes)
}

/// [`laid_directly`] round one closed joint (a rod or a tube on a plate, B11-8): the lengths `along`
/// it, fractions of the path `points` from its start.
// shortcut: one joint in one piece; a foot read as two half circles, or two rods in one weld, are the
// kernel's: join their pieces here when such a weld is seen to be slow
fn laid_round(
    weld: &FilletWeld,
    parts: &[&Body],
    on: [(usize, usize); 2],
    points: &[[f64; 3]],
    along: &[Option<Vec<[f64; 2]>>],
    shapes: [End; 2],
) -> Option<Body> {
    let [Some(spans)] = along else { return None };
    if shapes != [End::Square; 2] || weld.second.is_some() {
        return None;
    }
    crate::weld_build::direct::ring_lengths(parts, on, weld.size, weld.face, points, spans)
}

/// Where `spans` (fractions of the straight joint `ends` from its first end) start and end.
fn lines_on(ends: [Vec3; 2], spans: &[[f64; 2]]) -> Vec<[[f64; 3]; 2]> {
    let at = |t: f64| {
        let p = ends[0] + (ends[1] - ends[0]) * t;
        [p.x, p.y, p.z]
    };
    spans.iter().map(|span| span.map(at)).collect()
}

/// The two faces (each its part's place and its own) that all of `placed` lie between; `None` where
/// they lie between several pairs.
fn one_corner(placed: &[Placed]) -> Option<[(usize, usize); 2]> {
    let first = faces_of(placed.first()?)?;
    placed.iter().all(|one| faces_of(one) == Some(first)).then_some(first)
}

/// The two faces (part, face) joint `one` lies between.
fn faces_of(one: &Placed) -> Option<[(usize, usize); 2]> {
    match one {
        Placed::Run { part, run } => run.faces.map(|on| on.map(|f| (*part, f))),
        Placed::Meet(Meet { parts: [a, b], faces: [f, g], .. }) | Placed::Between(Between { parts: [a, b], faces: [f, g], .. }) => {
            Some([(*a, *f), (*b, *g)])
        }
        _ => None,
    }
}

/// Whether faces `faces` of `parts` (in order) are flat and neither has an edge that runs along the
/// other's plane: a joint of two flat faces runs along an edge of one of them, so these have none.
/// `false` where that is not plain.
pub(crate) fn no_edge_between(parts: [&Body; 2], faces: [usize; 2]) -> bool {
    use solidcraft_kernel::{EdgeCurveKind, FaceSurface, face_surface};
    let plane = |i: usize| match face_surface(parts[i], faces[i]) {
        Some(FaceSurface::Plane { normal, point }) => Some((normal.vec(), point)),
        _ => None,
    };
    let (Some(one), Some(two)) = (plane(0), plane(1)) else { return false };
    [(0, two), (1, one)].into_iter().all(|(i, (n, at))| {
        // (`Body::edge_faces_and_points` runs its lines this close to a curved edge)
        let chord = (parts[i].size() * 1e-3).max(1e-4);
        let edges = parts[i].edge_faces_and_points();
        !edges.iter().enumerate().filter(|(_, (of, _))| of.contains(&(faces[i] as u32))).any(|(e, (_, points))| {
            let line = matches!(parts[i].edge_curve_kind(e), EdgeCurveKind::Line);
            let near = crate::weld_build::TOUCH + if line { 0.0 } else { chord };
            let on = |p: &Vec3| cad_geom::about_line::lean(*p - at, n).abs() <= near;
            points.len() < 2 || points.windows(2).any(|w| w.iter().all(on))
        })
    })
}

/// Whether [`among`] refuses `parts` for `pick` because it names no joint: an edge with no inside
/// corner ([`FilletRefusal::NoCorner`]), or two flat faces of two parts that meet along no edge
/// ([`FilletRefusal::FacesApart`]). `false` where that is not plain, for [`among`] to find out.
pub(crate) fn names_no_joint(pick: &FilletPick, parts: &[&Body]) -> bool {
    match *pick {
        FilletPick::Edge(p) => parts.iter().all(|part| match bead::edge_near(part, p) {
            Ok(None) => true,
            Ok(Some(edge)) => bead::corners(part, edge).is_ok_and(|corners| corners.is_empty()),
            Err(_) => false,
        }),
        FilletPick::Faces(points) => {
            let Ok(reach) = profiles::zone_tolerance() else { return false };
            // the first part that holds each point, as [`among`] has it
            let on = points.map(|p| {
                for (at, part) in parts.iter().enumerate() {
                    if let Some(f) = part.face_within(p.into(), reach).ok()? {
                        return Some((at, f));
                    }
                }
                None
            });
            matches!(on, [Some((a, f)), Some((b, g))] if a != b && no_edge_between([parts[a], parts[b]], [f, g]))
        }
    }
}

/// `spans` in order along the joint, as [`bead::holes_under`] takes them: a row's lengths come
/// grouped by their end shapes ([`by_shapes`]).
fn hole_spans(mut spans: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    spans.sort_by(|a, b| a[0].total_cmp(&b[0]));
    spans
}

/// [`FilletNotice::StopsAtGap`] for each joint of `pieces` (a face pick's joint and its pieces) in
/// more than one stretch ([`bead::stretches`]), when `weld` is whole (its spans, if any, cover
/// the whole joint; no intermittent lengths).
fn gap_notices(weld: &FilletWeld, pieces: &[(usize, Vec<JointRead>)], notices: &mut Vec<FilletNotice>) -> Result<()> {
    if !covers_whole(&weld.spans) || weld.row.is_some() {
        return Ok(());
    }
    let reach = profiles::zone_tolerance()?;
    for (joint, pieces) in pieces {
        let (count, length) = bead::stretches(pieces, reach);
        if count > 1 {
            notices.push(FilletNotice::StopsAtGap { joint: *joint, stretches: count, length });
        }
    }
    Ok(())
}

/// The joint a face pick of faces `f` and `g` of one body `part` welds: run on past a notch
/// ([`joint_edges`]), for a whole weld and for a row, which is laid along the whole joint (its opening
/// cut out: B14-6, where a row used to keep to the stretch picked and the rest of the joint could not be
/// reached); with spans, fractions of the stretch picked, the edges the two faces share. Spans that cover
/// the whole joint ([`covers_whole`]) are a whole weld.
fn picked_joint(weld: &FilletWeld, part: &Body, f: usize, g: usize) -> Result<Vec<(usize, [usize; 2])>> {
    if !covers_whole(&weld.spans) {
        return Ok(shared_edges(part, f, g).into_iter().map(|e| (e, [f, g])).collect());
    }
    joint_edges(part, f, g)
}

/// Whether `spans` (fractions of a joint) cover all of it: none, or spans that leave no stretch
/// of it out, in any order.
fn covers_whole(spans: &[[f64; 2]]) -> bool {
    let mut sorted = spans.to_vec();
    sorted.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut reach = 0.0_f64;
    for [from, to] in sorted {
        if from > reach {
            return false;
        }
        reach = reach.max(to);
    }
    spans.is_empty() || reach >= 1.0
}

/// The joint between faces `f` and `g` of one body `part`: the edges `f` shares with `g`, with
/// each other face beside `f` flush with `g` past a notch, and with each other face beside `g`
/// flush with `f` past a notch (one plane, facing the same way: [`Body::faces_flush_with`],
/// #24180 W19; past a notch: [`run_on`]). A notch or slot that splits either picked face in two
/// leaves the joint's stretch past it on another face, as two parts' joint runs on past it,
/// whichever face was picked first. Each edge with its two faces, `f`'s side first.
pub(crate) fn joint_edges(part: &Body, f: usize, g: usize) -> Result<Vec<(usize, [usize; 2])>> {
    let edges = part.edge_faces_and_points();
    let beside = |a: usize| -> Vec<usize> {
        edges
            .iter()
            .filter(|(faces, _)| faces.contains(&(a as u32)))
            .flat_map(|(faces, _)| faces.iter().map(|&h| h as usize))
            .filter(|&h| h != f && h != g)
            .collect::<std::collections::BTreeSet<usize>>()
            .into_iter()
            .collect()
    };
    let mut found: Vec<(usize, [usize; 2])> = shared_edges(part, f, g).into_iter().map(|e| (e, [f, g])).collect();
    for h in part.faces_flush_with(g, &beside(f))? {
        found.extend(run_on(part, &edges, f, g, h)?.into_iter().map(|e| (e, [f, h])));
    }
    for h in part.faces_flush_with(f, &beside(g))? {
        found.extend(run_on(part, &edges, g, f, h)?.into_iter().map(|e| (e, [h, g])));
    }
    Ok(found)
}

/// The edges between face `c` of `part` and face `h`, flush with face `o`, that the joint between
/// `c` and `o` runs on to past a notch (#28970 review): where, in the gap between the joint and
/// `h`'s edges, `c` stops at the joint line, as a wall's side stops at its foot over a notch cut
/// in the plate under it, so the stretch past the gap is the same joint, as on two parts the
/// wall's one edge runs on past the notch. Where `c` runs on across the line in the gap, as a
/// plate's top does between two ribs in line, `h` is another wall: welded only when picked, as on
/// two parts. Read at the middle of the gap, just past the line on `o`'s
/// inner side (a quarter of the gap's length at most). `edges` are `part`'s ([`Body::edge_faces_and_points`]).
fn run_on(part: &Body, edges: &[(Vec<u32>, Vec<Vec3>)], c: usize, o: usize, h: usize) -> Result<Vec<usize>> {
    let reach = profiles::zone_tolerance()?;
    let ends = |list: &[usize]| -> Vec<[f64; 3]> {
        list.iter().filter_map(|&e| edges.get(e)).flat_map(|(_, p)| p.first().into_iter().chain(p.last()).map(|&q| q.into())).collect()
    };
    let past = shared_edges(part, c, h);
    let (Some(normal), joint, there) = (part.face_plane_normal(o)?, ends(&shared_edges(part, c, o)), ends(&past)) else {
        return Ok(Vec::new());
    };
    // just past the line, where the face that runs on across it is met however narrow it is
    let Some(probe) = cad_geom::chain::gap_probe(&joint, &there, normal.value, 100.0 * reach) else {
        return Ok(Vec::new());
    };
    if part.point_lies_on_face(c, probe.into(), reach)?.is_some() {
        return Ok(Vec::new());
    }
    Ok(past)
}

/// The record edges of `part` between its faces `f` and `g`.
fn shared_edges(part: &Body, f: usize, g: usize) -> Vec<usize> {
    part.edge_faces_and_points()
        .iter()
        .enumerate()
        .filter(|(_, (faces, _))| faces.contains(&(f as u32)) && faces.contains(&(g as u32)))
        .map(|(e, _)| e)
        .collect()
}

/// The bead's face for a fillet's `face`, or its two halves' with a `second`: each a sagitta,
/// `> 0` convex, `< 0` concave, 0 flat.
fn bead_face(face: FilletFace, second: Option<FilletFace>) -> Result<BeadFace> {
    let sagitta = |face: FilletFace| match face {
        FilletFace::Flat => Ok(0.0),
        FilletFace::Convex { height } if positive(height) => Ok(height),
        FilletFace::Concave { depth } if positive(depth) => Ok(-depth),
        _ => Err(FilletRefusal::Invalid("a fillet weld face height that is not finite and positive")),
    };
    // two flat halves are the chord: one arc, with no ridge where they meet
    Ok(match second {
        None => BeadFace::Arc(sagitta(face)?),
        Some(second) => match [sagitta(face)?, sagitta(second)?] {
            [0.0, 0.0] => BeadFace::Arc(0.0),
            halves => BeadFace::Halves(halves),
        },
    })
}

/// The least and the greatest angle (radians) between the faces of each joint `picks` name among
/// `parts`, read as the build reads them; `other_side` as [`FilletWeld::other_side`].
pub(crate) fn joint_angles(parts: &[&Body], picks: &[FilletPick], other_side: bool) -> Result<Vec<[f64; 2]>> {
    let reach = profiles::zone_tolerance()?;
    let along = |part: &Body, edge: usize, faces: [usize; 2]| -> Result<[f64; 2]> {
        // (the size does not enter the angle)
        let run = Run { edge, faces: Some(faces), size: Size::Throat(1.0) };
        Ok(run_range(part, &run, bead::angle(part, edge, run.faces)?))
    };
    let mut angles = Vec::with_capacity(picks.len());
    for (i, pick) in picks.iter().enumerate() {
        let joint = i + 1;
        match *pick {
            FilletPick::Edge(p) => {
                let mut found = None;
                for part in parts {
                    if let Some(edge) = bead::edge_near(part, p)?
                        && !bead::corners(part, edge)?.is_empty()
                    {
                        found = Some((*part, edge));
                        break;
                    }
                }
                let (part, edge) = found.ok_or(FilletRefusal::NoCorner { joint })?;
                angles.push(along(part, edge, corner(part, edge, other_side, joint, &mut Vec::new())?)?);
            }
            FilletPick::Faces(pair) => {
                let mut on = [(0, 0); 2];
                for (on, point) in on.iter_mut().zip(pair) {
                    let mut face = None;
                    for (at, part) in parts.iter().enumerate() {
                        if let Some(f) = part.face_within(point.into(), reach)? {
                            face = Some((at, f));
                            break;
                        }
                    }
                    *on = face.ok_or(FilletRefusal::NoFace { joint })?;
                }
                let [(a, f), (b, g)] = on;
                if a == b {
                    let edges = joint_edges(parts[a], f, g)?;
                    if edges.is_empty() {
                        return Err(FilletRefusal::FacesApart { joint });
                    }
                    for (edge, faces) in edges {
                        angles.push(along(parts[a], edge, faces)?);
                    }
                } else {
                    let meet = Meet { parts: [a, b], faces: [f, g], size: Size::Throat(1.0) };
                    let read = bead::meet_read(parts, &meet)?.ok_or(FilletRefusal::FacesApart { joint })?;
                    angles.push([read.range.least.0, read.range.most.0]);
                }
            }
        }
    }
    Ok(angles)
}

/// The equal leg whose bead has the throat `throat` with this face at every one of `angles` (the
/// least and the greatest of each joint): `None` where they need different legs, or the kernel
/// has no bead at one of them.
pub(crate) fn leg_for_throat(throat: f64, face: FilletFace, second: Option<FilletFace>, angles: &[[f64; 2]]) -> Option<f64> {
    let face = bead_face(face, second).ok()?;
    let zone = profiles::zone_tolerance().ok()?;
    let mut leg: Option<f64> = None;
    for &angle in angles.iter().flatten() {
        let ([here, _], _) = bead::legs_and_throat(Size::Throat(throat), angle, face)?;
        match leg {
            Some(leg) if (leg - here).abs() > zone => return None,
            Some(_) => {}
            None => leg = Some(here),
        }
    }
    leg
}

/// One bead's joint as the angle notices read it: the angle between its faces (radians) at the
/// middle and the least and greatest along it, its joint (1-based), whether it is a T joint
/// ([`is_tee`]), and where it is a branch tube on a main tube their diameters' ratio.
#[derive(Debug, Clone, Copy)]
struct JointAngle {
    angle: f64,
    range: [f64; 2],
    joint: usize,
    tee: bool,
    beta: Option<f64>,
}

/// The least and the greatest angle along the bead `run` of `part`, or `[angle, angle]` (the
/// angle at its middle) where the kernel reads no range: the joints the planar bead builds on
/// are straight between planes, the angle the same all along.
fn run_range(part: &Body, run: &Run, angle: f64) -> [f64; 2] {
    bead::angle_range(part, run.edge, run.faces).map_or([angle, angle], |r| [r.least.0, r.most.0])
}

/// Where faces `f` of `a` and `g` of `b` are two round tubes whose axes cross or skew (a branch
/// on a main tube), the ratio of the smaller diameter to the larger: `β = d/D`.
fn tube_beta(a: &Body, f: usize, b: &Body, g: usize) -> Option<f64> {
    use solidcraft_kernel::FaceSurface::Cylinder;
    let (Some(Cylinder { axis: u, radius: r1, .. }), Some(Cylinder { axis: v, radius: r2, .. })) =
        (solidcraft_kernel::face_surface(a, f), solidcraft_kernel::face_surface(b, g))
    else {
        return None;
    };
    // parallel axes are two tubes side by side, not a branch
    let parallel = cad_geom::affine::directions_parallel(u.vec().into(), v.vec().into(), cad_geom::affine::PARALLEL_ANGLE);
    (!parallel && r1 > 0.0 && r2 > 0.0).then(|| r1.min(r2) / r1.max(r2))
}

/// Whether `degrees` lies outside `band`, its ends within.
fn outside([low, high]: [f64; 2], degrees: f64) -> bool {
    degrees < low - ANGLE_SLACK || degrees > high + ANGLE_SLACK
}

/// The notices the angles between each joint's faces give, once per joint each: the fusion faces'
/// angle outside its band ([`FilletNotice::AngleOutsideStandard`]); on a T joint, the angle
/// outside the preparation band too ([`FilletNotice::AngleOutsidePreparation`]); a branch tube too
/// wide for its main ([`FilletNotice::BranchPastPrequalified`]). None refuses.
fn angles_told(angles: &[JointAngle], notices: &mut Vec<FilletNotice>) {
    // each joint's least and greatest angle over all its runs (a saddle split into several
    // edges), a T where any of them is one
    let mut joints: Vec<JointAngle> = Vec::new();
    for a in angles {
        match joints.iter_mut().find(|j| j.joint == a.joint) {
            Some(j) => {
                j.range = [j.range[0].min(a.range[0]), j.range[1].max(a.range[1])];
                j.tee |= a.tee;
                j.beta = j.beta.or(a.beta);
            }
            None => joints.push(*a),
        }
    }
    for &JointAngle { range: [least, most], joint, tee, beta, .. } in &joints {
        let zone = |degrees: f64| beta.map(|_| TubeZone::of(degrees));
        // the least where it is under a band, the greatest where it is over: once each per joint
        for (band, source, asked) in [(FILLET_CORNER_DEGREES, FUSION_FACES, true), (FILLET_T_DEGREES, T_PREPARATION, tee)] {
            let (least, most) = (least.to_degrees(), most.to_degrees());
            for (degrees, past) in [(least, least < band[0] - ANGLE_SLACK), (most, most > band[1] + ANGLE_SLACK)] {
                if !asked || !past {
                    continue;
                }
                notices.push(if source == FUSION_FACES {
                    FilletNotice::AngleOutsideStandard { joint, degrees, band, source, zone: zone(degrees) }
                } else {
                    FilletNotice::AngleOutsidePreparation { joint, degrees, band, source, zone: zone(degrees) }
                });
            }
        }
        let told = notices.iter().any(|n| matches!(n, FilletNotice::BranchPastPrequalified { joint: j, .. } if *j == joint));
        if let Some(beta) = beta
            && beta > MAX_FILLET_BETA + ANGLE_SLACK
            && !told
        {
            notices.push(FilletNotice::BranchPastPrequalified { joint, beta, limit: MAX_FILLET_BETA, source: TUBE_FILLET_BETA });
        }
    }
}

/// [`angles_told`] of each joint a tube makes with a tube among `roots`: each root the part and the
/// face of its two sides (the standing part's first) and the least and greatest angle (degrees)
/// along it. The roots between the same two parts are one joint; one that runs on over another face
/// (a box section's rounded edge) is no tube's.
pub(crate) fn tubes_told(parts: &[&Body], roots: &[([(usize, usize); 2], [f64; 2])]) -> Vec<FilletNotice> {
    let mut joints: Vec<[usize; 2]> = Vec::new();
    let mut angles = Vec::new();
    let beta = |[(a, f), (b, g)]: [(usize, usize); 2]| tube_beta(parts.get(a)?, f, parts.get(b)?, g);
    for &(on, _) in roots {
        let pair = on.map(|(part, _)| part);
        if joints.contains(&pair) || !roots.iter().all(|(other, _)| other.map(|(part, _)| part) != pair || beta(*other).is_some()) {
            continue;
        }
        joints.push(pair);
        for (other, open) in roots.iter().filter(|(other, _)| other.map(|(part, _)| part) == pair) {
            let range = open.map(f64::to_radians);
            angles.push(JointAngle { angle: range[1], range, joint: joints.len(), tee: false, beta: beta(*other) });
        }
    }
    let mut notices = Vec::new();
    angles_told(&angles, &mut notices);
    notices
}

/// [`angles_told`]; then a convex face (an arc's or a half's sagitta `> 0`) past the standard for the
/// weld's size at that angle, each half on its own, or a concave one (an arc or a half `< 0`) that
/// takes the throat below it ([`concavity`]). None refuses.
fn angle_notices(weld: &FilletWeld, size: Size, face: BeadFace, angles: &[JointAngle], notices: &mut Vec<FilletNotice>) {
    angles_told(angles, notices);
    crowns((weld.family, weld.level), weld.convexity, size, face, angles, notices);
    let concave = match face {
        BeadFace::Arc(s) => s < 0.0,
        BeadFace::Halves(halves) => halves.iter().any(|&s| s < 0.0),
    };
    if concave {
        for &JointAngle { angle, joint, .. } in angles {
            let told = notices.iter().any(|n| matches!(n, FilletNotice::ConcavityPastStandard { joint: j, .. } if *j == joint));
            if !told {
                concavity(weld, size, face, angle, joint, notices);
            }
        }
    }
}

/// [`angle_notices`]' of a convex face, or of each convex half of one, at the `level` of a weld's standard
/// (`own`: as [`FilletWeld::convexity`]).
fn crowns(standard: (Family, Level), own: Option<f64>, size: Size, face: BeadFace, angles: &[JointAngle], notices: &mut Vec<FilletNotice>) {
    let heights = match face {
        BeadFace::Arc(s) => vec![(s, None)],
        BeadFace::Halves([first, second]) => vec![(first, Some(1)), (second, Some(2))],
    };
    for (height, half) in heights.into_iter().filter(|&(h, _)| h > 0.0) {
        for &JointAngle { angle, joint, .. } in angles {
            convexity(standard, own, built_width(size, face, angle), height, half, joint, notices);
        }
        notices.dedup();
        toes(standard, size, face, (height, half), angles, notices);
    }
}

/// [`crowns`] of a bead laid across a gap ([`crate::weld_fillet_apart`]), as joint 1: its faces `angle` (radians)
/// apart, `legs` as laid and a face, or two halves on them in their order, as laid.
pub(crate) fn crown_told(standard: (Family, Level), own: Option<f64>, legs: [f64; 2], faces: &[FilletFace], angle: f64) -> Vec<FilletNotice> {
    let sagitta = |face: &FilletFace| match *face {
        FilletFace::Flat => 0.0,
        FilletFace::Convex { height } => height,
        FilletFace::Concave { depth } => -depth,
    };
    let face = match faces {
        [first, second] => BeadFace::Halves([sagitta(first), sagitta(second)]),
        _ => BeadFace::Arc(faces.first().map_or(0.0, sagitta)),
    };
    let mut notices = Vec::new();
    crowns(standard, own, Size::Legs(legs), face, &[JointAngle { angle, range: [angle; 2], joint: 1, tee: false, beta: None }], &mut notices);
    notices
}

/// Whether the bead `run` of `part` lies in a T joint ([`is_tee`]), read at the middle of its edge
/// on its exact curve ([`solidcraft_kernel::edge_middle`]).
fn run_is_tee(part: &Body, run: &Run) -> bool {
    let Some(faces) = run.faces else { return false };
    let Ok(Some(p)) = solidcraft_kernel::edge_middle(part, run.edge) else { return false };
    is_tee(&[part], [0, 0], faces, p)
}

/// One bead's joint as the size notices read it: its joint (1-based), the angle between its faces
/// (radians), a point on it, and the faces its legs lie on, each on its part, the first leg's
/// first.
#[derive(Debug, Clone, Copy)]
struct JointSides<'a> {
    joint: usize,
    angle: f64,
    at: Vec3,
    faces: [(&'a Body, usize); 2],
}

/// [`JointSides`]' point and faces for the bead `run` of `part`: the middle of its edge on its
/// exact curve and its corner's faces. `None` where a read fails.
fn run_sides<'a>(part: &'a Body, run: &Run) -> Option<(Vec3, [(&'a Body, usize); 2])> {
    let [f, g] = run.faces?;
    let at = solidcraft_kernel::edge_middle(part, run.edge).ok().flatten()?;
    Some((at, [(part, f), (part, g)]))
}

/// [`JointSides`]' point and faces for the joint `meet` between two of `parts`, at `middle`: the
/// middle of the joint the kernel found ([`bead::MeetRead::middle`]), on the stretch the faces
/// really meet along where one part ends before the other's edge does.
fn meet_sides<'a>(parts: &[&'a Body], meet: &Meet, middle: Vec3) -> Option<(Vec3, [(&'a Body, usize); 2])> {
    let (Some(&a), Some(&b)) = (parts.get(meet.parts[0]), parts.get(meet.parts[1])) else { return None };
    Some((middle, [(a, meet.faces[0]), (b, meet.faces[1])]))
}

/// A plate under one leg of a fillet, read on the exact faces: how thick it is there, and whether
/// the leg's face is the plate's edge (the plate reaches less far from the joint along that face
/// than it is through under it: the end of a lap joint's top plate, say).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Plate {
    thickness: f64,
    edge: bool,
}

/// How many times [`plate`] doubles its distance from the joint looking for the plate's other
/// side: from half a leg to 64 legs out.
const PLATE_TRIES: usize = 8;

/// How far from -1 the cosine between a plate's face and the face its ray leaves by may be for
/// [`plate`] to take that face as the plate's other side (parallel faces read -1 to rounding).
const PLATE_PARALLEL: f64 = 1e-6;

/// The plate under the leg `leg` on face `face` of `part`, at the point `at` of the joint, the
/// face's outward normal `n` there and the other face's `m`. Half the leg along the face from the
/// joint (square to it, away from it), the kernel's rays read the plate: through it, in along
/// `-n` from 1 mm over the face, from the face to the plate's other side; across it, from the
/// middle of that thickness on along the face, to the plate's far end. The thinner is the plate's
/// thickness; the face is its edge where across is the thinner. A ray that leaves by a face not
/// parallel to `face` has met the plate's end at the joint (a plate leaning on another, its end
/// cut square to the other): the read goes twice as far from the joint and tries again
/// ([`PLATE_TRIES`]), so the thickness is the plate's, whatever the joint's angle. `None` where a
/// ray misses, the first face met over the point is not `face` (a very sharp corner, or past the
/// plate's far end), no try reaches the other side, or a read fails.
fn plate(part: &Body, face: usize, leg: f64, at: [f64; 3], n: [f64; 3], m: [f64; 3], zone: f64) -> Option<Plate> {
    let o = [0.0; 3];
    // along the face, square to the joint, away from it: the other face's normal less its part along n
    let away = affine::directed_unit(affine::parallelogram_point(m, n, o, -affine::distance_along(o, n, m), 0.0))?;
    let inward = affine::parallelogram_point(o, n, o, -1.0, 0.0);
    let mut along = leg / 2.0;
    for _ in 0..PLATE_TRIES {
        let on = affine::parallelogram_point(at, away, o, along, 0.0);
        let hits = part.face_hits_by_ray(affine::parallelogram_point(on, n, o, 1.0, 0.0), inward).ok()?;
        let [top, under, ..] = hits.as_slice() else { return None };
        if top.face != face {
            return None;
        }
        let through = under.distance - top.distance;
        let back = part.face_normal_at(under.face, Vec3::from(under.point)).ok().flatten()?;
        if through > zone && affine::distance_along(o, n, [back.x, back.y, back.z]) <= PLATE_PARALLEL - 1.0 {
            let middle = affine::parallelogram_point(on, n, o, -through / 2.0, 0.0);
            let across = along + part.face_hits_by_ray(middle, away).ok()?.first()?.distance;
            return Some(Plate { thickness: through.min(across), edge: across < through });
        }
        along *= 2.0;
    }
    None
}

/// Half the tenth of a millimetre the Weld panel gives a leg to: the leg of a 3 mm throat, 4.243, is
/// 4.2 there, and is no short throat (B8-12).
const LEG_ROUNDING: f64 = 0.05;

/// The least of how far each of the `plates` under the legs of the joint `s` runs along the joint, both
/// ways from its middle. [`plate`] reads a plate in from its face and across it: behind the end of a
/// thin wall that is the wall's length and its height, and the wall is as thick as the joint there is
/// long (B32-11). Read half way into the plate under half the leg. `None` where neither is read.
fn least_along(s: &JointSides, legs: [f64; 2], plates: [Option<Plate>; 2]) -> Option<f64> {
    let normal = |(part, face): (&Body, usize)| part.face_normal_at(face, s.at).ok().flatten();
    let normals = [normal(s.faces[0])?, normal(s.faces[1])?];
    let way = cad_geom::space_points::square_to_both(normals[0], normals[1])?;
    let along = |i: usize| -> Option<f64> {
        let (part, n, m) = (s.faces[i].0, normals[i], normals[1 - i]);
        let away = cad_geom::about_line::less_along(m, n, 1.0)?;
        let inside = s.at + away * (legs[i] / 2.0) - n * (plates[i]?.thickness / 2.0);
        if !matches!(part.classify_point(inside), Ok(solidcraft_kernel::PointClass::Inside)) {
            return None;
        }
        let out = |way: Vec3| -> Option<f64> {
            let hits = part.face_hits_by_ray([inside.x, inside.y, inside.z], [way.x, way.y, way.z]).ok()?;
            hits.iter().map(|hit| hit.distance).filter(|d| *d > 1e-6).min_by(f64::total_cmp)
        };
        Some(out(way)? + out(way * -1.0)?)
    };
    [along(0), along(1)].into_iter().flatten().min_by(f64::total_cmp)
}

/// The joints of one weld whose throats fall short of the least by the same, told at the first of them
/// only (B8-12: a channel all around was told eight times).
pub(crate) fn short_throat_told_once(notices: &mut Vec<FilletNotice>) {
    let mut told: Vec<f64> = Vec::new();
    notices.retain(|n| {
        let FilletNotice::ThroatUnderMinimum { throat, .. } = n else { return true };
        let new = !told.iter().any(|t| (t - throat).abs() < 1e-6);
        if new {
            told.push(*throat);
        }
        new
    });
}

/// AWS D1.1:2025 Table 7.7's minimum fillet weld size (leg, mm) for base metal `t` thick, in the column of
/// `family`: 1/8 in [3 mm] to 1/4 in [6 mm], 3/16 [5] to 1/2 [12], 1/4 [6] to 3/4 [20], 5/16 [8] over it (each band holds its upper end). The
/// table's 5 mm for cyclic loading up to 6 mm is not read: the document does not say how a part is
/// loaded.
fn aws_min_leg(family: Family, t: f64) -> f64 {
    let to = |sixteenths: f64, mm: f64| t <= family.aws_size(sixteenths, mm) + READ;
    if to(4.0, 6.0) {
        family.aws_size(2.0, 3.0)
    } else if to(8.0, 12.0) {
        family.aws_size(3.0, 5.0)
    } else if to(12.0, 20.0) {
        family.aws_size(4.0, 6.0)
    } else {
        family.aws_size(5.0, 8.0)
    }
}

/// AWS D1.1:2025 4.5.2.9's largest leg of a fillet weld along the edge of base metal `t` thick
/// (mm): the plate's thickness under 1/4 in (6 mm); 1/16 in [2 mm] less from there on,
/// in the unit of `family`, as [`crate::weld_tolerance`] takes D1.1's. A weld the drawing builds out to full throat is not told apart.
pub(crate) fn aws_edge_leg(family: Family, t: f64) -> f64 {
    if t < family.aws_size(4.0, 6.0) - READ { t } else { t - family.aws_size(1.0, 2.0) }
}

/// What is told of joint `joint`, whose legs are a throat's where its faces are `angle` apart (radians), at the place
/// they open widest, `most`: the legs stay, the throat is less there (W598). `None` for a weld sized by its legs.
fn thinner_along(size: Size, face: BeadFace, joint: usize, angle: f64, (most, at): (f64, [f64; 3])) -> Option<FilletNotice> {
    let Size::Throat(asked) = size else { return None };
    let (legs, _) = bead::legs_and_throat(size, angle, face)?;
    let (_, throat) = bead::legs_and_throat(Size::Legs(legs), most, face)?;
    (asked - throat > crate::weld_build::GAP_SLACK).then_some(FilletNotice::ThroatThinner { joint, throat, asked, at })
}

/// [`thinner_along`] for the bead `run` of `part`, its faces `angle` apart at its middle and `widest` at most. Not past
/// the angle a fillet runs to: the bead stops there, which is told.
fn run_thinner(part: &Body, run: &Run, face: BeadFace, joint: usize, [angle, widest]: [f64; 2]) -> Option<FilletNotice> {
    if !matches!(run.size, Size::Throat(_)) || widest <= angle || widest.to_degrees() > MAX_TUBE_FILLET_DEGREES + ANGLE_SLACK {
        return None;
    }
    let range = bead::angle_range(part, run.edge, run.faces).ok()?;
    thinner_along(run.size, face, joint, angle, range.most)
}

/// The size notices of each joint in `sides`, once per joint ([`FilletNotice::ThroatUnderMinimum`]
/// in ISO documents, none for ISO 10042 (aluminium) welds, [`FilletNotice::LegUnderMinimum`] and [`FilletNotice::LegPastEdge`] in AWS
/// ones), the legs and throat of `size` with the face `face` at the joint's angle, as the
/// kernel builds the bead ([`bead::legs_and_throat`]: a concave face's dip counted). Each plate is
/// read on its own: one under 4 mm keeps the ISO notice back even where the other cannot be read,
/// and plates that cannot be read do not keep it back; AWS notices need both. None refuses.
fn size_notices(weld: &FilletWeld, size: Size, face: BeadFace, sides: &[JointSides], notices: &mut Vec<FilletNotice>) {
    let Ok(zone) = profiles::zone_tolerance() else { return };
    let mut told: Vec<usize> = Vec::new();
    for s in sides {
        if told.contains(&s.joint) {
            continue;
        }
        told.push(s.joint);
        let Some((legs, throat)) = bead::legs_and_throat(size, s.angle, face) else { continue };
        let at = [s.at.x, s.at.y, s.at.z];
        let plates = || -> [Option<Plate>; 2] {
            let normal = |(part, face): (&Body, usize)| part.face_normal_at(face, s.at).ok().flatten().map(|v| [v.x, v.y, v.z]);
            let [first, second] = s.faces;
            let (Some(n), Some(m)) = (normal(first), normal(second)) else { return [None, None] };
            [plate(first.0, first.1, legs[0], at, n, m, zone), plate(second.0, second.1, legs[1], at, m, n, zone)]
        };
        match weld.family {
            Family::Iso => {
                let within = !outside(FILLET_CORNER_DEGREES, s.angle.to_degrees());
                let rounding = match size {
                    Size::Legs(_) => LEG_ROUNDING * throat / legs[0].min(legs[1]),
                    _ => 0.0,
                };
                if within && throat < MIN_THROAT_MM - zone.max(rounding) {
                    let plates = plates();
                    let under = |t: f64| t < MIN_THROAT_PARTS - zone;
                    let thin = plates.iter().flatten().any(|p| under(p.thickness)) || least_along(s, legs, plates).is_some_and(under);
                    if !thin {
                        notices.push(FilletNotice::ThroatUnderMinimum { joint: s.joint, throat, minimum: MIN_THROAT_MM, source: MIN_THROAT });
                    }
                }
            }
            // The 3 mm least throat is EN 1993-1-8's, a steel rule: aluminium welds get no throat notice.
            Family::IsoAluminium => {}
            Family::Aws | Family::AwsInch => {
                let [Some(a), Some(b)] = plates() else { continue };
                let thicker = a.thickness.max(b.thickness);
                let minimum = aws_min_leg(weld.family, thicker).min(a.thickness.min(b.thickness));
                let leg = legs[0].min(legs[1]);
                if leg < minimum - zone {
                    notices.push(FilletNotice::LegUnderMinimum { joint: s.joint, leg, minimum, thickness: thicker, source: AWS_MIN_SIZE });
                }
                for (under, leg) in [a, b].into_iter().zip(legs) {
                    let limit = aws_edge_leg(weld.family, under.thickness);
                    if under.edge && leg > limit + zone {
                        notices.push(FilletNotice::LegPastEdge { joint: s.joint, leg, limit, thickness: under.thickness, source: AWS_EDGE });
                    }
                }
            }
        }
    }
}

/// A straight side of a foot welded all around by a bead of its own (`weld_build`'s foot builder), as
/// the notices read a joint: the cosine of the angle between its wall and the floor, a point on it,
/// and the wall and the floor, each a part (0 the weld's, then its others) and a face.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FootJoint {
    pub(crate) lean: f64,
    pub(crate) at: [f64; 3],
    pub(crate) bodies: [usize; 2],
    pub(crate) faces: [usize; 2],
}

/// A root of a bead another builder makes, as the notices read a joint: the joint it is of (1-based),
/// the angle between its faces (radians) at its middle, a point `at` on it, and the least and greatest
/// along it, its two faces as [`FootJoint`]'s, and whether it is a T joint ([`is_tee`]).
#[derive(Debug, Clone, Copy)]
pub(crate) struct RootJoint {
    pub(crate) joint: usize,
    pub(crate) angle: f64,
    pub(crate) range: [f64; 2],
    pub(crate) at: [f64; 3],
    pub(crate) bodies: [usize; 2],
    pub(crate) faces: [usize; 2],
    pub(crate) tee: bool,
}

/// The angle and size notices [`fillet_weld`] gives, for `weld` along `joints`, the first of them
/// numbered `after` + 1.
pub(crate) fn foot_told(weld: &FilletWeld, joints: &[FootJoint], after: usize) -> Vec<FilletNotice> {
    let parts: Vec<&Body> = std::iter::once(weld.part).chain(weld.others.iter().copied()).collect();
    let root = |(i, j): (usize, &FootJoint)| {
        let angle = j.lean.clamp(-1.0, 1.0).det_acos();
        let tee = outside(FILLET_T_DEGREES, angle.to_degrees()) && is_tee(&parts, j.bodies, j.faces, Vec3::from(j.at));
        RootJoint { joint: after + i + 1, angle, range: [angle; 2], at: j.at, bodies: j.bodies, faces: j.faces, tee }
    };
    roots_told(weld, &joints.iter().enumerate().map(root).collect::<Vec<_>>())
}

/// The angle and size notices [`fillet_weld`] gives, for `weld` along `roots`: those of one joint number
/// are one joint, its size read at the first of them.
pub(crate) fn roots_told(weld: &FilletWeld, roots: &[RootJoint]) -> Vec<FilletNotice> {
    let size = match weld.size {
        FilletSize::Throat(a) => Size::Throat(a),
        FilletSize::Legs(legs) => Size::Legs(legs),
    };
    let face = BeadFace::Arc(match weld.face {
        FilletFace::Flat => 0.0,
        FilletFace::Convex { height } => height,
        FilletFace::Concave { depth } => -depth,
    });
    let parts: Vec<&Body> = std::iter::once(weld.part).chain(weld.others.iter().copied()).collect();
    let (mut angles, mut sides, mut notices) = (Vec::new(), Vec::new(), Vec::new());
    for j in roots {
        let RootJoint { joint, angle, range, tee, .. } = *j;
        let at = Vec3::from(j.at);
        angles.push(JointAngle { angle, range, joint, tee, beta: None });
        if let [Some(&a), Some(&b)] = j.bodies.map(|k| parts.get(k)) {
            sides.push(JointSides { joint, angle, at, faces: [(a, j.faces[0]), (b, j.faces[1])] });
        }
    }
    angle_notices(weld, size, face, &angles, &mut notices);
    size_notices(weld, size, face, &sides, &mut notices);
    short_throat_told_once(&mut notices);
    notices
}

/// Whether face `faces[0]` of `parts[bodies[0]]` and face `faces[1]` of `parts[bodies[1]]` meet at
/// `p` as a T joint (T207): the web's foot ends inside the base's face, either face being the
/// base's; at a corner joint the base ends there. The kernel reads it on the parts' exact faces
/// and material ([`bead::is_tee`]). A joint the reads cannot settle counts as no T: it is told
/// only the fusion faces' band.
fn is_tee(parts: &[&Body], bodies: [usize; 2], faces: [usize; 2], p: Vec3) -> bool {
    let Ok(reach) = profiles::zone_tolerance() else { return false };
    bead::is_tee(parts, bodies, faces, [p.x, p.y, p.z], reach).unwrap_or(false)
}

/// The width of the face the kernel builds for `size` with the face `face` at `angle` (radians):
/// [`face_width`], but for halves with a concave one, whose dip a throat's legs grow by
/// ([`bead::legs_and_throat`]): the width between the legs built.
fn built_width(size: Size, face: BeadFace, angle: f64) -> f64 {
    match (face, bead::legs_and_throat(size, angle, face)) {
        (BeadFace::Halves(_), Some((legs, _))) if face.any_concave() => face_width(Size::Legs(legs), angle),
        _ => face_width(size, angle),
    }
}

/// What a notice names in place of a standard where only the value the user set for the weld is passed.
pub(crate) const OWN_TOLERANCE: crate::weld_build::Fixed = "the weld's own tolerance";

/// The notice for a convex face (or its half `half`) of `height` past the standard for a face
/// `width` wide on joint `joint`, or past the user's `own` value where set.
fn convexity(
    (family, level): (Family, Level),
    own: Option<f64>,
    width: f64,
    height: f64,
    half: Option<u8>,
    joint: usize,
    notices: &mut Vec<FilletNotice>,
) {
    let (limit, source) = convexity_limit(family, level, width);
    let silent = own.unwrap_or(limit);
    if height > silent {
        // (past both, the standard's limit is told)
        let (limit, source) = if height > limit { (limit, source) } else { (silent, OWN_TOLERANCE) };
        notices.push(FilletNotice::ConvexityPastStandard { joint, height, limit, source, half });
    }
}

/// The notice, once a joint, for a convex face (or its half) of `height` that leaves a part at less than
/// the angle the weld's level asks at the toe ([`toe_limit`]), read where the joint's faces are closest.
fn toes(
    (family, level): (Family, Level),
    size: Size,
    face: BeadFace,
    (height, half): (f64, Option<u8>),
    angles: &[JointAngle],
    notices: &mut Vec<FilletNotice>,
) {
    let Some((least, source)) = toe_limit(family, level) else { return };
    for &JointAngle { range, joint, .. } in angles {
        let Some((legs, _)) = bead::legs_and_throat(size, range[0], face) else { continue };
        let share = if half.is_some() { 0.5 } else { 1.0 };
        let Some([first, second]) = cad_geom::crowned_face::toe_angles(legs, range[0], height, share) else { continue };
        let degrees = match half {
            Some(1) => first,
            Some(_) => second,
            None => first.min(second),
        }
        .to_degrees();
        if degrees >= least - ANGLE_SLACK {
            continue;
        }
        let told = notices.iter_mut().find_map(|n| match n {
            FilletNotice::ToeAngleUnderStandard { joint: j, half: h, degrees, .. } if *j == joint && *h == half => Some(degrees),
            _ => None,
        });
        if let Some(told) = told {
            *told = (*told).min(degrees);
            continue;
        }
        notices.push(FilletNotice::ToeAngleUnderStandard { joint, degrees, least, source, half });
    }
}

/// The least angle (degrees) between a fillet weld's face and a part at the toe, and its source: ISO
/// 5817:2023 Table 1 no. 1.12 (505, fillet welds): 110 at level B, 100 at C, 90 at D. A whole arc is lowered
/// to keep the 90 where it is laid, a half on parts too, a floating weld's half is not. ISO 10042:2018 Table 1 has no such row, and AWS
/// documents take none.
fn toe_limit(family: Family, level: Level) -> Option<(f64, &'static str)> {
    match (family, level) {
        (Family::Iso, Level::B) => Some((110.0, "ISO 5817:2023 level B (Table 1 no. 1.12)")),
        (Family::Iso, Level::C) => Some((100.0, "ISO 5817:2023 level C (Table 1 no. 1.12)")),
        (Family::Iso, Level::D) => Some((90.0, "ISO 5817:2023 level D (Table 1 no. 1.12)")),
        _ => None,
    }
}

/// The notice for a concave face (an arc or a half `< 0`) that takes joint `joint`'s throat below the
/// weld's size by more than the Concavity band allows (#24180 W21): the size is the throat of the
/// legs without the dip, the throat built counts it, both as the kernel builds the bead at `angle`
/// ([`bead::legs_and_throat`]). A throat given keeps itself (its legs take the dip), so in practice
/// only legs are told. The band is the user's own where they set one ([`FilletWeld::concavity`]).
fn concavity(weld: &FilletWeld, size: Size, face: BeadFace, angle: f64, joint: usize, notices: &mut Vec<FilletNotice>) {
    notices.extend(concavity_band(weld.family, weld.level, weld.concavity, size, face, angle, joint));
}

/// [`concavity`] for a joint the direct build makes (`weld_build`'s `quick_fillet`), which has no
/// [`FilletWeld`]: a concave face only, one arc `depth` under its chord.
pub(crate) fn concavity_told(
    family: Family,
    level: Level,
    own: Option<f64>,
    size: FilletSize,
    face: FilletFace,
    angle: f64,
    joint: usize,
) -> Option<FilletNotice> {
    let FilletFace::Concave { depth } = face else { return None };
    let size = match size {
        FilletSize::Throat(a) => Size::Throat(a),
        FilletSize::Legs(legs) => Size::Legs(legs),
    };
    concavity_band(family, level, own, size, BeadFace::Arc(-depth), angle, joint)
}

/// [`hole_notices`] for joints the direct build makes (`weld_build`'s `quick_fillet`), which has
/// no [`FilletWeld`]: each `(joint, [(part, face); 2], size)` a whole joint between two faces of
/// `parts`, with one arc `face`. A joint of two faces of one part is not asked.
// shortcut: a corner of one part (a Run, which needs its edge) tells no hole here; upgrade when
// the direct build welds such corners with holes near them
pub(crate) fn holes_told(parts: &[&Body], joints: &[(usize, [(usize, usize); 2], FilletSize)], face: FilletFace) -> Vec<FilletNotice> {
    let face = match face {
        FilletFace::Flat => BeadFace::Arc(0.0),
        FilletFace::Convex { height } => BeadFace::Arc(height),
        FilletFace::Concave { depth } => BeadFace::Arc(-depth),
    };
    let (numbers, placed): (Vec<usize>, Vec<Placed>) = joints
        .iter()
        .filter(|(_, [(a, _), (b, _)], _)| a != b)
        .map(|&(joint, [(a, f), (b, g)], size)| {
            let size = match size {
                FilletSize::Throat(t) => Size::Throat(t),
                FilletSize::Legs(legs) => Size::Legs(legs),
            };
            (joint, Placed::Meet(Meet { parts: [a, b], faces: [f, g], size }))
        })
        .unzip();
    let mut notices = Vec::new();
    if !placed.is_empty() {
        hole_notices(parts, &placed, &numbers, face, &[], &mut notices);
    }
    notices
}

fn concavity_band(family: Family, level: Level, own: Option<f64>, size: Size, face: BeadFace, angle: f64, joint: usize) -> Option<FilletNotice> {
    use crate::weld_tolerance::{Deviation, Joint, Sizes, tolerance};
    // the user's own band where set (Q135), as `Weld::tolerance` gives it
    let band = tolerance(family, Joint::Fillet, Deviation::Concavity, Sizes::default(), level).map(|b| b.with_override(own))?;
    let (Some((_, throat)), Some((_, whole))) = (bead::legs_and_throat(size, angle, face), bead::legs_and_throat(size, angle, 0.0)) else {
        return None;
    };
    let zone = profiles::zone_tolerance().unwrap_or(0.0);
    (whole - throat > band.silent.max(zone)).then_some(FilletNotice::ConcavityPastStandard { joint, throat, size: whole, source: band.source })
}

/// [`fillet_weld`] among `weld.part` and `weld.others` (T289): each pick on the first part that
/// holds it, two faces of different parts along the inside corner where they meet.
fn among(weld: &FilletWeld, size: Size, face: BeadFace) -> Result<Fillet> {
    let _span = solidcraft_profile::span("weld", "fillet_among");
    let parts: Vec<&Body> = std::iter::once(weld.part).chain(weld.others.iter().copied()).collect();
    let reach = profiles::zone_tolerance()?;
    // each joint, its pick, and the faces' angle and the joint's middle where the pick's
    // resolution read them
    let mut placed: Vec<(Placed, usize, Option<(f64, Vec3, [f64; 2])>)> = Vec::new();
    let mut notices = Vec::new();
    // the ends a part cuts on each meet's joints, told where the bead reaches them
    let mut cut_ends: Vec<([bool; 2], FilletNotice)> = Vec::new();
    // each meet's first joint as the kernel reads it (its count of joints, its length and its
    // ends), in order, which a row's spans are laid along (over several joints: #24180 W10)
    let mut reads: Vec<(usize, f64, [Vec3; 2], Vec<[f64; 3]>)> = Vec::new();
    let mut pieces: Vec<(usize, Vec<JointRead>)> = Vec::new();
    // the edges (part, edge) a face pick's gaps were told from
    let mut counted: Vec<(usize, usize)> = Vec::new();
    for (i, pick) in weld.picks.iter().enumerate() {
        let joint = i + 1;
        match *pick {
            FilletPick::Edge(p) => {
                // the first part with an edge at the point that has an inside corner; a lookup that
                // fails is the call's error, and a point near edges with no corner refuses as on one
                let mut found = None;
                for (at, part) in parts.iter().enumerate() {
                    let Some(edge) = bead::edge_near(part, p)? else {
                        continue;
                    };
                    if !bead::corners(part, edge)?.is_empty() {
                        found = Some((at, edge));
                        break;
                    }
                }
                let Some((at, edge)) = found else {
                    return Err(FilletRefusal::NoCorner { joint });
                };
                // an edge of this part an earlier face pick already welds is welded once
                if placed.iter().any(|(p, ..)| matches!(p, Placed::Run { part, run } if *part == at && run.edge == edge)) {
                    continue;
                }
                let faces = corner(parts[at], edge, weld.other_side, joint, &mut notices)?;
                placed.push((Placed::Run { part: at, run: Run { edge, faces: Some(faces), size } }, joint, None));
            }
            FilletPick::Faces([p, q]) => {
                let on = |point: [f64; 3]| -> Result<(usize, usize)> {
                    for (at, part) in parts.iter().enumerate() {
                        if let Some(f) = part.face_within(point.into(), reach)? {
                            return Ok((at, f));
                        }
                    }
                    Err(FilletRefusal::NoFace { joint })
                };
                let ((a, f), (b, g)) = (on(p)?, on(q)?);
                if a == b {
                    if f == g {
                        return Err(FilletRefusal::FacesApart { joint });
                    }
                    let mut shared = picked_joint(weld, parts[a], f, g)?;
                    if shared.is_empty() {
                        return Err(FilletRefusal::FacesApart { joint });
                    }
                    // the joint's gaps from all its edges, even one an earlier edge pick welds; once
                    // where an earlier face pick told them
                    let edges: Vec<usize> = shared.iter().map(|&(e, _)| e).collect();
                    if !edges.iter().all(|&e| counted.contains(&(a, e))) {
                        pieces.push((joint, edge_pieces(parts[a], &edges)?));
                        counted.extend(edges.iter().map(|&e| (a, e)));
                    }
                    // an edge of this part an earlier pick found is welded once, as that pick has it
                    shared.retain(|&(e, _)| !placed.iter().any(|(p, ..)| matches!(p, Placed::Run { part, run } if *part == a && run.edge == e)));
                    for (edge, faces) in shared {
                        placed.push((Placed::Run { part: a, run: Run { edge, faces: Some(faces), size } }, joint, None));
                    }
                    continue;
                }
                // along every edge of one face lying on the other, straight or curved
                let meet = Meet { parts: [a, b], faces: [f, g], size };
                let read = {
                    let _span = solidcraft_profile::span("weld", "fillet_meet_read");
                    bead::meet_read(&parts, &meet)?
                };
                let Some(read) = read else {
                    return Err(FilletRefusal::FacesApart { joint });
                };
                // a row over faces meeting along several stretches (an opening under a web, a notch in
                // its foot) is laid along the line of the stretch picked, each stretch on it a joint of
                // its own here (T345, B14-6)
                // shortcut: straight stretches only (a curved one is still refused); upgrade when a
                // Meet takes a stretch
                let reach = profiles::zone_tolerance()?;
                let picked = if weld.row.is_some() && read.joints > 1 { nearest_straight(&read.each, [p, q], reach) } else { None };
                let on_line = picked.map_or_else(Vec::new, |one| openings::on_line(&read.each, one.ends, reach));
                let laid_on_it = |length: f64| on_line.iter().any(|one| (length - one.length).abs() <= reach);
                // a round foot cut once lies in two pieces that meet at its seam: one stretch, whose ends
                // face no other
                if let [cut, _, ..] = read.cut_short.as_slice() {
                    let (count, length) = bead::stretches(&read.each, reach);
                    if count == 1 && read.cut_short.iter().all(|c| c.ends == c.gaps) {
                        cut_ends.push(([true; 2], FilletNotice::StopsAtPartEnd { joint, length, edge_length: cut.edge_length }));
                    }
                }
                // an end at a gap in the joint is told as the gap, not as the part's end
                for cut in read.cut_short.iter().filter(|c| picked.is_none() || laid_on_it(c.length)) {
                    let ends = [0, 1].map(|i| cut.ends[i] && !cut.gaps[i]);
                    if ends.contains(&true) {
                        cut_ends.push((ends, FilletNotice::StopsAtPartEnd { joint, length: cut.length, edge_length: cut.edge_length }));
                    }
                }
                let range = [read.range.least.0, read.range.most.0];
                notices.extend(thinner_along(size, face, joint, read.angle, read.range.most));
                let middle = match picked {
                    Some(one) => {
                        pieces.push((joint, on_line.clone()));
                        reads.extend(on_line.iter().map(|one| (1, one.length, one.ends.map(Vec3::from), one.ends.to_vec())));
                        let [a, b] = one.ends;
                        Vec3::from(affine::parallelogram_point(a, affine::translated_point(b, a.map(|v| -v)), [0.0; 3], 0.5, 0.0))
                    }
                    None => {
                        pieces.push((joint, read.each.clone()));
                        reads.push((read.joints, read.length, read.ends.map(Vec3::from), read.points.clone()));
                        Vec3::from(read.middle)
                    }
                };
                let told = Some((read.angle, middle, range));
                if on_line.is_empty() {
                    placed.push((Placed::Meet(meet), joint, told));
                }
                placed
                    .extend(on_line.iter().map(|one| (Placed::Between(Between { parts: [a, b], faces: [f, g], line: one.ends, size }), joint, told)));
            }
        }
    }
    // lengths, or a start and an end to tell apart, follow the path round a corner with another part
    if weld.row.is_some() || weld.ends[0] != weld.ends[1] {
        behind::cut_back(&parts, &mut placed, &mut reads, &mut pieces, reach);
    }
    let mut angles = Vec::with_capacity(placed.len());
    let mut sides = Vec::with_capacity(placed.len());
    for (joint_placed, joint, read) in &placed {
        let (angle, range, tee, on, beta) = match (joint_placed, read) {
            (&(Placed::Meet(Meet { parts: of, faces, .. }) | Placed::Between(Between { parts: of, faces, .. })), Some((angle, middle, range))) => {
                let tee = range.iter().any(|a| outside(FILLET_T_DEGREES, a.to_degrees())) && is_tee(&parts, of, faces, *middle);
                let [a, b] = of;
                let [f, g] = faces;
                (*angle, *range, tee, meet_sides(&parts, &Meet { parts: of, faces, size }, *middle), tube_beta(parts[a], f, parts[b], g))
            }
            (Placed::Run { part, run }, None) => {
                let p = parts[*part];
                let angle = bead::angle(p, run.edge, run.faces)?;
                let range = run_range(p, run, angle);
                let tee = range.iter().any(|a| outside(FILLET_T_DEGREES, a.to_degrees())) && run_is_tee(p, run);
                let beta = run.faces.and_then(|[f, g]| tube_beta(p, f, p, g));
                notices.extend(run_thinner(p, run, face, *joint, [angle, range[1]]));
                (angle, range, tee, run_sides(p, run), beta)
            }
            _ => continue,
        };
        angles.push(JointAngle { angle, range, joint: *joint, tee, beta });
        if let Some((at, faces)) = on {
            sides.push(JointSides { joint: *joint, angle, at, faces });
        }
    }
    angle_notices(weld, size, face, &angles, &mut notices);
    size_notices(weld, size, face, &sides, &mut notices);
    // each span's end shapes, the start's at the end the row is laid from (6c)
    let mut course = Course::new();
    let numbers: Vec<usize> = placed.iter().map(|(_, joint, _)| *joint).collect();
    let mut opened: Option<openings::Paths> = None;
    let mut several = None;
    let (groups, start, from, sections) = match weld.row.as_ref() {
        None if weld.ends[0] == weld.ends[1] || !weld.spans.is_empty() => (vec![(weld.ends, weld.spans.clone(), Vec::new())], None, None, Vec::new()),
        // (none: a whole weld whose two ends differ, one length from its start)
        row => {
            let no_ends = || FilletRefusal::Invalid("the joint has no ends to start intermittent lengths from");
            // each joint's ends and length: the joint the kernel found, its length where a part
            // ends first only the stretch the faces meet along; faces meeting along several
            // stretches or edges are refused, not laid out by one stretch's length
            let mut each = Vec::with_capacity(placed.len());
            let mut meets = reads.iter();
            for (one, ..) in &placed {
                each.push(match one {
                    Placed::Run { part, run } => {
                        let (p, ends) = (parts[*part], edge_ends(parts[*part], run.edge).ok_or_else(no_ends)?);
                        (ends, edge_length(p, run.edge)?, edge_points(p, run.edge, ends))
                    }
                    Placed::Meet(_) | Placed::Between(_) => match meets.next() {
                        // shortcut: a whole weld along several stretches is laid by its first
                        // one's direction; upgrade when another is seen to run against it
                        Some((n, length, ends, points)) if *n == 1 || row.is_none() => (*ends, *length, points.clone()),
                        Some(&(joints, ..)) => return Err(FilletRefusal::RowOnSeveralJoints { joints }),
                        None => return Err(no_ends()),
                    },
                    _ => return Err(FilletRefusal::Invalid("intermittent lengths on a joint of this kind")),
                });
            }
            let joint = placed.first().map_or(1, |p| p.1);
            let reach = profiles::zone_tolerance()?;
            // (a joint's stretches beside an opening: one path over it, B14-6)
            let on: Vec<Option<[(usize, usize); 2]>> = placed.iter().map(|(one, ..)| faces_of(one)).collect();
            let path = opened.insert(openings::Paths::among(&parts, &on, each, numbers.clone(), reach));
            several = several_paths(&path.each, reach);
            // one joint that is not a ring: laid from its saved end; a ring or several joints: over them
            match path.each.as_slice() {
                [(ends, length, points)] if !closes(ends_of(*ends), reach) => {
                    let laid = laid_on(row, *length, joint, &mut notices)?;
                    let (laid, start, from, turned) = from_start(weld.start, &parts, laid, *ends)?;
                    let shapes = if turned { [weld.ends[1], weld.ends[0]] } else { weld.ends };
                    let groups = by_shapes(&laid, shapes).into_iter().map(|(s, spans)| (s, spans, Vec::new())).collect();
                    course = bent_course(points, *length, turned);
                    (groups, start, Some(from), placed_sections(&laid, *ends, *length, turned))
                }
                _ => {
                    let (groups, start, from, sections, along_path) = row_over(weld, &parts, row, &path.each, &path.numbers(), &mut notices)?;
                    course = along_path;
                    (groups.into_iter().map(|(s, along)| (s, Vec::new(), along)).collect(), start, Some(from), sections)
                }
            }
        }
    };
    // only where the bead reaches the end the part cuts: spans are fractions of the joint (none:
    // the whole joint)
    // shortcut: a row over several joints is told as a whole weld here (its spans are each
    // joint's own); upgrade when these notices read each joint's stretches
    let spans: Vec<[f64; 2]> = groups.iter().flat_map(|(_, spans, _)| spans.iter().copied()).collect();
    let reaches = |[start, end]: [bool; 2]| spans.is_empty() || spans.iter().any(|&[from, to]| (start && from <= 0.0) || (end && to >= 1.0));
    let told: Vec<FilletNotice> = cut_ends.into_iter().filter(|(ends, _)| reaches(*ends)).map(|(_, n)| n).collect();
    notices.splice(0..0, told);
    let notices_span = solidcraft_profile::span("weld", "fillet_notices");
    gap_notices(weld, &pieces, &mut notices)?;
    // each meet's own length (every one's, #24180 W10), none for one along several stretches with no
    // opening between them on one line
    let mut meets = reads.iter();
    let open = |each: &[JointRead]| openings::open_length(each, reach);
    let length: Option<f64> = placed
        .iter()
        .map(|(p, joint, _)| match p {
            Placed::Run { part, run } => edge_length(parts[*part], run.edge).ok(),
            Placed::Meet(_) | Placed::Between(_) => match meets.next() {
                Some(&(1, length, ..)) => Some(length),
                _ => {
                    let each = pieces.iter().find(|(j, each)| j == joint && open(each) > 0.0);
                    each.map(|(_, each)| each.iter().map(|one| one.length).sum())
                }
            },
            _ => None,
        })
        .sum();
    // (the path runs on over the joint's openings: a From/To is measured along all of it)
    let length = length.map(|length| length + pieces.iter().map(|(_, each)| open(each)).sum::<f64>());
    let chained = groups.iter().any(|(_, _, along)| !along.is_empty());
    let opened = opened.filter(openings::Paths::opened);
    let groups = match &opened {
        Some(path) => path.on_pieces(groups, weld.row.is_some(), &mut notices)?,
        None => groups,
    };
    let length = length.map(|length| length + opened.as_ref().map_or(0.0, openings::Paths::slits));
    // round a tube on a tube each joint stops past the fillet's angle or where a leg runs off
    // its face (#24180 W20); told where the weld's spans reach the stop, once per stop
    let stops: Vec<Option<f64>> = placed
        .iter()
        .map(|(_, joint, _)| angles.iter().any(|a| a.joint == *joint && a.beta.is_some()).then(|| MAX_TUBE_FILLET_DEGREES.to_radians()))
        .collect();
    let stops = if stops.iter().all(Option::is_none) { Vec::new() } else { stops };
    let joints: Vec<Placed> = placed.into_iter().map(|(j, ..)| j).collect();
    drop(notices_span);
    let mut bodies = Vec::with_capacity(groups.len());
    let mut stopped = Vec::new();
    let mut corners = Vec::new();
    let flat = std::cell::Cell::new(false);
    let unproved = std::cell::RefCell::new(Vec::<ToeUnproved>::new());
    let mut groups = groups;
    // the one joint's faces and ends, where it is one stretch
    let straight = match (joints.as_slice(), reads.as_slice()) {
        (
            [Placed::Meet(Meet { parts: [a, b], faces: [f, g], .. }) | Placed::Between(Between { parts: [a, b], faces: [f, g], .. })],
            [(1, _, ends, _)],
        ) => Some(([(*a, *f), (*b, *g)], *ends)),
        ([Placed::Run { part, run }], _) => run.faces.zip(edge_ends(parts[*part], run.edge)).map(|(on, ends)| (on.map(|f| (*part, f)), ends)),
        _ => None,
    };
    let build = |(shapes, group, along): &LaidGroup| {
        let _span = solidcraft_profile::span("weld", "fillet_bead_among");
        let among = |face: BeadFace| {
            or_a_hair_less(|by| bead::weld_among(&parts, &legs_less(&joints, by), face, group, *shapes, &stops, along, &weld.corner))
        };
        let direct = match &opened {
            Some(path) => one_corner(&joints).and_then(|on| laid_directly(weld, &parts, on, &path.lines(along), *shapes)),
            None => straight.and_then(|(on, ends)| {
                if along.is_empty() {
                    return laid_directly(weld, &parts, on, &lines_on(ends, group), *shapes);
                }
                let points = match (joints.as_slice(), reads.as_slice()) {
                    ([Placed::Run { part, run }], _) => edge_points(parts[*part], run.edge, ends),
                    (_, [(.., points)]) => points.clone(),
                    _ => return None,
                };
                laid_round(weld, &parts, on, &points, along, *shapes)
            }),
        };
        match direct {
            Some(body) => Ok((body, Vec::new(), Vec::new())),
            None => convex_or_flat(face, &flat, among)
                .map(|(body, at, corners, toes)| {
                    unproved.borrow_mut().extend(toes);
                    (body, at, corners)
                })
                .map_err(|e| among_refusal(e, !stops.is_empty(), &angles)),
        }
    };
    let shortened = |(shapes, group, _): &LaidGroup| {
        let (on, ends) = straight?;
        Some((laid_shortened(weld, &parts, on, ends, group, *shapes)?, Vec::new(), Vec::new()))
    };
    let asked = groups.clone();
    let mut stops_told: Vec<FilletNotice> = Vec::new();
    let (made, short_ends) = match shaped_or_square(&mut groups, build, shortened) {
        // a hole or slot that comes to the joint between the places the kernel reads it at: the bead stops
        // there and starts again past it, as a straight one laid directly does. Asked only of a bead refused,
        // so no other changes; lengths are cut from the whole bead ([`crate::weld_build`]'s `lengths`)
        Err(FilletRefusal::Kernel(why)) if weld.row.is_none() && !matches!(why, KernelError::Stopped(_)) => {
            let mut got = Err(FilletRefusal::Kernel(why));
            for short in openings::SHORT_OF {
                let left = left_of_joints(&parts, &joints, &reads, short);
                if left.iter().all(Option::is_none) {
                    break;
                }
                let on: Vec<Option<Vec<[f64; 2]>>> = left.iter().map(|one| one.as_ref().map(|(_, left)| left.clone())).collect();
                groups = openings::cut_to(&asked, &on);
                unproved.borrow_mut().clear();
                got = shaped_or_square(&mut groups, build, shortened);
                if got.is_ok() {
                    let laid = left.into_iter().zip(&numbers).filter_map(|(one, &joint)| one.map(|(length, left)| (joint, length, left)));
                    stops_told.extend(laid.filter(|_| covers_whole(&weld.spans)).map(|(joint, length, left)| FilletNotice::StopsAtGap {
                        joint,
                        stretches: left.len(),
                        length: left.iter().map(|[from, to]| (to - from) * length).sum(),
                    }));
                    break;
                }
            }
            got?
        }
        made => made?,
    };
    let past_openings = !stops_told.is_empty();
    notices.extend(stops_told);
    note_joints(&parts, &joints, if flat.get() { BeadFace::Arc(0.0) } else { face });
    for (body, at, read) in made {
        // the first body's corners: the one `body` below
        if bodies.is_empty() {
            corners = read;
        }
        bodies.push(body);
        for s in at {
            if !stopped.contains(&s) {
                stopped.push(s);
            }
        }
    }
    let spans = hole_spans(spans);
    if flat.get() {
        notices.push(FilletNotice::ConvexBuiltFlat);
    }
    toe_notices(unproved.take(), &numbers, &mut notices);
    if opened.is_some() || past_openings {
        hole_notices_each(&parts, &joints, &numbers, face, &groups, &mut notices);
    } else {
        hole_notices(&parts, &joints, &numbers, face, &spans, &mut notices);
    }
    let reached = |at: f64| spans.is_empty() || spans.iter().any(|&[from, to]| from <= at && at <= to);
    for s in stopped {
        if let Some(&joint) = numbers.get(s.placed)
            && s.at.is_none_or(reached)
        {
            tell_stop(joint, s.stop, &mut notices);
        }
    }
    let mut bodies = bodies.into_iter();
    let body = bodies.next().ok_or(FilletRefusal::AllSectionsSkipped)?;
    let (body, more) = rejoined(body, bodies.collect(), &groups);
    Ok(Fillet { body, notices, start, length, paths: several, run: from.map(ends_of), more, sections, chained, course, corners, short_ends })
}

/// What openings leave of each of `joints` that is one straight stretch between two of `parts`
/// ([`openings::left_by`], `short` of each opening), with the joint's length; `reads`: the joints between two
/// parts as [`among`] read them, in order.
fn left_of_joints(
    parts: &[&Body],
    joints: &[Placed],
    reads: &[(usize, f64, [Vec3; 2], Vec<[f64; 3]>)],
    short: f64,
) -> Vec<Option<(f64, Vec<[f64; 2]>)>> {
    let mut reads = reads.iter();
    let left = |one: &Placed| {
        if matches!(one, Placed::Run { .. }) {
            return None;
        }
        let (stretches, length, ends, _) = reads.next()?;
        let [(a, f), (b, g)] = faces_of(one)?;
        let ends = ends_of(*ends);
        if *stretches != 1 || (openings::far(ends[0], ends[1]) - length).abs() > crate::weld_build::TOUCH {
            return None;
        }
        let left = openings::left_by([*parts.get(a)?, *parts.get(b)?], [f, g], ends, short)?;
        Some((*length, left))
    };
    joints.iter().map(left).collect()
}

/// The width of a fillet's face, between its toes, at the angle `angle` (radians) between its
/// faces: equal legs `z` from a throat `a`, `z = a / cos(angle / 2)`, give `2 a tan(angle / 2)`;
/// legs `z1`, `z2` the third side of their triangle.
fn face_width(size: Size, angle: f64) -> f64 {
    match size {
        Size::Throat(a) => 2.0 * a * (angle / 2.0).det_tan(),
        Size::Legs([z1, z2]) => (z1 * z1 + z2 * z2 - 2.0 * z1 * z2 * angle.det_cos()).max(0.0).sqrt(),
        _ => 0.0,
    }
}

/// The largest convex height a fillet weld's face of width `width` may have, and its source: the
/// weld tolerance table's convexity of a fillet.
fn convexity_limit(family: Family, level: Level, width: f64) -> (f64, &'static str) {
    use crate::weld_tolerance::{Deviation, Joint, Sizes, tolerance};
    let sizes = Sizes { b: Some(width), ..Sizes::default() };
    // (every family has the row for a face of any width)
    tolerance(family, Joint::Fillet, Deviation::Convexity, sizes, level).map_or((f64::INFINITY, ""), |band| (band.silent, band.source))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;
    use solidcraft_kernel::api::Vec3;
    use solidcraft_kernel::{BoolOp, box_solid};

    /// A web 10 thick and 50 high standing on a base plate 100 wide and 10 thick, 100 long along
    /// y: inside corners along y at x = 45 and x = 55, z = 10.
    fn tee() -> Body {
        let base = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 100.0, 10.0)).unwrap();
        let web = box_solid(Vec3::new(45.0, 0.0, 10.0), Vec3::new(55.0, 100.0, 60.0)).unwrap();
        solidcraft_kernel::boolean(&base, &web, BoolOp::Union).unwrap().unwrap()
    }

    fn weld<'a>(part: &'a Body, picks: Vec<FilletPick>, size: FilletSize, face: FilletFace) -> FilletWeld<'a> {
        FilletWeld {
            part,
            others: Vec::new(),
            picks,
            size,
            face,
            other_side: false,
            spans: Vec::new(),
            row: None,
            start: None,
            start_at: None,
            way: None,
            ends: [End::Square; 2],
            corner: OutsideCorner::Wrap.into(),
            family: Family::Iso,
            level: Level::C,
            concavity: None,
            convexity: None,
            second: None,
        }
    }

    fn close(got: f64, want: f64, what: &str) {
        assert!((got - want).abs() <= 1e-6 * want, "{what}: {got} against {want}");
    }

    /// A flat fillet of throat `a` along the edge of `on` through `at`: its beads, and the joints noted.
    fn laid_alone(parts: &[(&str, &Body)], on: &str, at: [f64; 3], a: f64) -> (Vec<Body>, Vec<LaidJoint>) {
        laid_shaped(parts, on, at, &[("a", a)], "flat")
    }

    /// [`laid_alone`] of a `size` and a `face`.
    fn laid_shaped(parts: &[(&str, &Body)], on: &str, at: [f64; 3], size: &[(&str, f64)], face: &str) -> (Vec<Body>, Vec<LaidJoint>) {
        use crate::weld::{WeldPick, WeldSettings};
        let body = parts.iter().find(|(name, _)| *name == on).unwrap().1;
        let index = Some(body.nearest_edge(at.into(), 1e-6).unwrap().unwrap().0);
        let pick = WeldPick { point: None, edge: Some(at), face: None, body: Some(on.into()), index, name: None, from_edges: None, source: None };
        let settings = WeldSettings {
            weld_type: "fillet".into(),
            face: face.into(),
            size: size.iter().map(|(name, mm)| ((*name).to_owned(), *mm)).collect(),
            picks: [("line".to_owned(), vec![pick])].into(),
            ..WeldSettings::default()
        };
        let (built, laid) = joints_laid(|| crate::weld_build::build_weld(&settings, parts));
        (built.unwrap().bodies, laid)
    }

    /// W622c: a straight run between two flat faces is a prism laid directly, not by [`fillet_weld`]: its joint is noted
    /// too, with its own two parts of the three, its size and its two faces; on one part its edge.
    #[test]
    fn a_run_laid_directly_has_its_joint_noted_w622c() {
        let block = |lo: [f64; 3], hi: [f64; 3]| box_solid(Vec3::from(lo), Vec3::from(hi)).unwrap();
        let (plate, bar) = (block([-50.0, -50.0, -10.0], [50.0, 50.0, 0.0]), block([-20.0, -5.0, 0.0], [20.0, 5.0, 30.0]));
        let far = block([0.0, 200.0, 0.0], [10.0, 210.0, 10.0]);
        let at = [0.0, -5.0, 0.0];
        let (beads, laid) = laid_alone(&[("Far", &far), ("Bar", &bar), ("Plate", &plate)], "Bar", at, 5.0);
        close(beads[0].volume_at(1e-9).unwrap(), 1000.0, "25 mm2 x 40");
        assert!(!laid.is_empty());
        for LaidJoint { parts, joint, face } in &laid {
            let Placed::Meet(meet) = joint else { panic!("two parts meet there") };
            assert!(parts.len() == 2 && [&bar, &plate].iter().all(|own| parts.iter().any(|part| part.same_shape(own))));
            assert!(matches!(meet.size, Size::Throat(5.0)) && matches!(face, BeadFace::Arc(0.0)));
            for (part, face) in meet.parts.into_iter().zip(meet.faces) {
                assert!(parts[part].point_lies_on_face(face, at.into(), 1e-6).unwrap().is_some());
            }
        }
        let one = solidcraft_kernel::boolean(&plate, &bar, BoolOp::Union).unwrap().unwrap();
        let (_, laid) = laid_alone(&[("One", &one)], "One", at, 5.0);
        let edge = one.nearest_edge(at.into(), 1e-6).unwrap().unwrap().0;
        assert!(!laid.is_empty() && laid.iter().all(|one| matches!(one.joint, Placed::Run { part: 0, run } if run.edge == edge)));
    }

    /// W622c: an a5 along a bar's front and an a3 at its end, 9 mm2 x 10: the a5 goes round the corner and comes down over 4 of the end's 10
    /// (W246). By hand with L = 5 √2, l = 3 √2 and Δ = 2 √2: a quarter cone, π L³ / 12 = 92.560060, and beside the a3
    /// 4 ((l² + l Δ + 13/35 Δ²) / 2 - 9) = 29.942857, 122.502917 together. (47.657741 where the corner grew from the one to the other.)
    /// A post whose corner stands 2 mm off the bar's both ways keeps its place: 22.144785 of the cone lie in it (integrated apart, the height
    /// L - r over the post's foot). The joint of an a4 is not the a3's: no piece is laid with it.
    #[test]
    fn a_corner_between_two_sizes_fits_the_beads_and_stays_out_of_a_post_w622c() {
        let block = |lo: [f64; 3], hi: [f64; 3]| box_solid(Vec3::from(lo), Vec3::from(hi)).unwrap();
        let (plate, bar) = (block([-50.0, -50.0, -10.0], [50.0, 50.0, 0.0]), block([-20.0, -5.0, 0.0], [20.0, 5.0, 30.0]));
        let post = block([22.0, -17.0, 0.0], [32.0, -7.0, 30.0]);
        let all = [("Bar", &bar), ("Plate", &plate), ("Post", &post)];
        for (what, parts, noted, corner) in
            [("alone", &all[..2], 3.0, 122.502_917), ("beside a post", &all[..], 3.0, 122.502_917 - 22.144_785), ("of an a4", &all[..2], 4.0, 0.0)]
        {
            let (first, theirs) = laid_alone(parts, "Bar", [0.0, -5.0, 0.0], 5.0);
            let (mut drawn, _) = laid_alone(parts, "Bar", [20.0, 0.0, 0.0], 3.0);
            let (_, mine) = laid_alone(parts, "Bar", [20.0, 0.0, 0.0], noted);
            let pieces = crate::weld_build::smooth_corners(&mut drawn, &first, &mine, &theirs, parts);
            let volume = drawn[0].volume_at(1e-9).unwrap();
            assert!((volume - 90.0 - corner).abs() < 1e-3, "{what}: {volume}, by hand {}", 90.0 + corner);
            assert_eq!(pieces.is_empty(), corner == 0.0, "{what}");
        }
    }

    /// A block under the outline `points`, 60 high on z 0.
    fn standing(points: &[[f64; 2]]) -> Body {
        use solidcraft_kernel::profiles::{ProfileCurve, extrude_curves};
        let at = |k: usize| {
            let [x, y] = points[k % points.len()];
            [x, y, 0.0]
        };
        let outline: Vec<ProfileCurve> = (0..points.len()).map(|k| ProfileCurve::Line { start: at(k), end: at(k + 1) }).collect();
        extrude_curves(&outline, [0.0, 0.0, 1.0], 60.0, true).unwrap()
    }

    /// W246: where an a5 and an a3 end at a corner of a part, the a5 goes round it at its full size and comes down to the a3 along the side
    /// behind it, whichever of them is the later one. By hand: round the corner, by the angle θ, its section's moment about the edge, flat
    /// θ L³ / 6 with L = 5 √2. Down the side, over the 7.071 the a5 is high, its legs and its face ease to the a3's with 3 t² - 2 t³: less
    /// the a3's own metal there, flat 7.071 (l² + l Δ + 13/35 Δ²) / 2 - 9 x 7.071 with l = 3 √2 and Δ = 2 √2, 52.932; the arched ones summed
    /// up over their sections. On a side of 8 it takes 3.2 of it. No line from the floor up has a crease (11 to 60 degrees before), the
    /// kernel finds both beads sound, and it joins them with the parts.
    #[test]
    fn the_larger_of_two_fillets_goes_round_the_corner_and_comes_down_w246() {
        let plate = box_solid(Vec3::new(-150.0, -150.0, -10.0), Vec3::new(150.0, 150.0, 0.0)).unwrap();
        // (a side along x from the corner at the origin, and one 60 long that the part's own angle parts from it)
        let part = |degrees: f64| {
            let (x, y) = (60.0 * degrees.to_radians().det_cos(), 60.0 * degrees.to_radians().det_sin());
            (standing(&[[0.0, 0.0], [60.0, 0.0], [60.0 + x.min(0.0).abs(), y], [x, y]]), [0.5 * x, 0.5 * y, 0.0])
        };
        let side_8 = (standing(&[[0.0, 0.0], [60.0, 0.0], [60.0, 8.0], [0.0, 8.0]]), [0.0, 4.0, 0.0]);
        let flat = |a: f64| ("flat", vec![("a", a)]);
        let arched = |face: &'static str, a: f64, h: f64| (face, vec![("a", a), ("h", h)]);
        for (what, (part, other), large, small, corner) in [
            ("flat", part(90.0), flat(5.0), flat(3.0), 145.4921),
            ("a sharp corner", part(60.0), flat(5.0), flat(3.0), 176.3454),
            ("a wide corner", part(120.0), flat(5.0), flat(3.0), 114.6387),
            ("a short side", side_8, flat(5.0), flat(3.0), 116.5143),
            ("convex", part(90.0), arched("convex", 5.0, 0.8), arched("convex", 3.0, 0.5), 188.2807),
            ("concave", part(90.0), arched("concave", 5.0, 0.6), arched("concave", 3.0, 0.4), 166.8049),
            ("flat to convex", part(90.0), flat(5.0), arched("convex", 3.0, 0.6), 138.5058),
            ("concave to flat", part(90.0), arched("concave", 5.0, 1.2), flat(3.0), 192.2557),
            ("one leg alike", part(90.0), ("flat", vec![("z1", 7.0), ("z2", 7.0)]), ("flat", vec![("z1", 7.0), ("z2", 4.0)]), 126.5472),
        ] {
            let parts = [("Part", &part), ("Plate", &plate)];
            let along = [30.0, 0.0, 0.0];
            let (a, theirs) = laid_shaped(&parts, "Part", along, &large.1, large.0);
            let (b, mine) = laid_shaped(&parts, "Part", other, &small.1, small.0);
            let v = |body: &Body| body.volume_at(1e-9).unwrap();
            for later in ["the smaller one", "the larger one"] {
                let what = format!("{what}, {later} later");
                let (mut drawn, first, own) = if later == "the smaller one" { (b.clone(), &a, &b) } else { (a.clone(), &b, &a) };
                let joints = if later == "the smaller one" { (&mine, &theirs) } else { (&theirs, &mine) };
                let pieces = crate::weld_build::smooth_corners(&mut drawn, first, joints.0, joints.1, &parts);
                assert_eq!((pieces.len(), drawn.len()), (1, 1), "{what}");
                let got = v(&drawn[0]) - v(&own[0]);
                assert!((got - corner).abs() < 1e-3 && (v(&pieces[0]) - corner).abs() < 1e-3, "{what}: {got}, by hand {corner}");
                assert!(solidcraft_kernel::validity(&drawn[0]).ok(), "{what}: not sound");
                let join = |a: &Body, b: &Body| solidcraft_kernel::boolean(a, b, BoolOp::Union).unwrap().unwrap();
                let both = join(&first[0], &drawn[0]);
                let all = join(&join(&both, &part), &plate);
                let sum: f64 = [&first[0], &drawn[0], &part, &plate].map(v).iter().sum();
                assert!(all.lumps().unwrap().len() == 1 && (v(&all) - sum).abs() < 1e-6 * sum, "{what}: {} joined, {sum} apart", v(&all));
                no_crease(&what, &both);
            }
        }
    }

    /// That no line of `bead` from the floor on z 0 up to the part has a crease.
    fn no_crease(what: &str, bead: &Body) {
        use solidcraft_geom::Vec3Geom as _;
        let mut lines = 0;
        for e in 0..bead.edge_count() {
            let (Some(curve), Some([f, g])) = (bead.edge_curve(e), bead.topology().edge_face_pair(e)) else { continue };
            let [a, b] = curve.interval();
            let place = |t: f64| curve.point(a + (b - a) * t).unwrap();
            let high = [place(0.0).z, place(1.0).z];
            let own = (1..10).map(|k| place(f64::from(k) / 10.0));
            // (not along the floor, nor round the far ends of the two beads, flush with the part's)
            let faces = own.clone().map(|p| [f, g].map(|f| bead.face_normal_at(f as usize, p).unwrap().unwrap())).collect::<Vec<_>>();
            let upright = faces.iter().any(|pair| pair.iter().any(|n| n.z.abs() < 1e-6));
            if high[0].min(high[1]) > 1e-6 || high[0].max(high[1]) < 1.0 || upright {
                continue;
            }
            lines += 1;
            for ([n, m], p) in faces.into_iter().zip(own) {
                let crease = n.dot(m).clamp(-1.0, 1.0).det_acos().to_degrees();
                assert!(crease < 0.01, "{what}: a crease of {crease} at {p:?}");
            }
        }
        assert_eq!(lines, 3, "{what}: the turn's two lines, and where the way down ends");
    }

    /// An edge picked alone, sized by its throat or its legs, and the same joint picked by its
    /// two faces: the bead is the triangle along the edge (legs `a sqrt 2` at 90 degrees), two
    /// joints give one body with both, and the part is unchanged.
    #[test]
    fn a_fillet_weld_is_its_triangle_along_each_joint_and_leaves_the_part() {
        let part = tee();
        let before = part.try_record().unwrap().clone();
        let leg = 6.0;
        let one = 0.5 * leg * leg * 100.0;
        let left = FilletPick::Edge([45.0, 50.0, 10.0]);
        let right = FilletPick::Edge([55.0, 50.0, 10.0]);
        let faces = FilletPick::Faces([[45.0, 50.0, 30.0], [30.0, 50.0, 10.0]]);
        for (picks, size, want) in [
            (vec![left], FilletSize::Legs([leg, leg]), one),
            (vec![left], FilletSize::Throat(leg / 2.0_f64.sqrt()), one),
            (vec![faces], FilletSize::Legs([leg, leg]), one),
            (vec![left, right], FilletSize::Legs([leg, leg]), 2.0 * one),
        ] {
            let got = fillet_weld(&weld(&part, picks.clone(), size, FilletFace::Flat)).unwrap();
            close(got.body.volume_at(1e-9).unwrap(), want, &format!("{picks:?} {size:?}"));
            assert!(got.notices.is_empty(), "{:?}", got.notices);
        }
        assert!(part.try_record().unwrap() == &before, "the part changed");
    }

    /// A convex face within ISO 5817 level C builds silently; one past it builds with the notice
    /// naming the limit; the other side of a solid's edge builds on the edge picked and says so.
    #[test]
    fn a_convex_face_past_the_standard_and_a_solid_s_other_side_build_with_notices() {
        let part = tee();
        let pick = vec![FilletPick::Edge([45.0, 50.0, 10.0])];
        let legs = FilletSize::Legs([6.0, 6.0]);
        // face width 6 sqrt 2 = 8.49: level C allows 1 + 0.15 * 8.49 = 2.27
        let fine = fillet_weld(&weld(&part, pick.clone(), legs, FilletFace::Convex { height: 1.0 })).unwrap();
        assert!(fine.notices.is_empty(), "{:?}", fine.notices);
        let high = fillet_weld(&weld(&part, pick.clone(), legs, FilletFace::Convex { height: 2.5 })).unwrap();
        assert!(
            matches!(high.notices.as_slice(), [FilletNotice::ConvexityPastStandard { joint: 1, limit, half: None, .. }, FilletNotice::ToeAngleUnderStandard { .. }]
                if (limit - (1.0 + 0.15 * 72.0_f64.sqrt())).abs() < 1e-9),
            "{:?}",
            high.notices
        );
        let mut other = weld(&part, pick, legs, FilletFace::Flat);
        other.other_side = true;
        let got = fillet_weld(&other).unwrap();
        assert_eq!(got.notices, vec![FilletNotice::OtherSideIsAnotherEdge { joint: 1 }]);
    }

    /// W27, 24 Dec: a notch 1 mm wide in the base's edge comes to 30 mm from the web's left foot, once between
    /// two of the places the kernel reads a toe at (every 3.125 mm along the 100 mm joint) and once over the
    /// one at 50. With legs of 35 on both feet both beads are built whole, 2 x 35 x 35 / 2 along 100 mm =
    /// 122500 mm3, and the left one, the second picked, is told with a place in the notch. With legs of 29
    /// nothing is told.
    #[test]
    fn a_toe_over_a_notch_keeps_its_legs_wherever_the_notch_lies_and_is_told_k027() {
        for from in [51.0, 49.5] {
            let notch = box_solid(Vec3::new(-1.0, from, -1.0), Vec3::new(15.0, from + 1.0, 11.0)).unwrap();
            let part = solidcraft_kernel::boolean(&tee(), &notch, BoolOp::Cut).unwrap().unwrap();
            let picks = vec![FilletPick::Edge([55.0, 60.0, 10.0]), FilletPick::Edge([45.0, 60.0, 10.0])];
            let toes = |leg: f64| {
                let got = fillet_weld(&weld(&part, picks.clone(), FilletSize::Legs([leg; 2]), FilletFace::Flat)).unwrap();
                close(got.body.volume_at(1e-9).unwrap(), leg * leg * 100.0, &format!("a notch at {from}, legs of {leg}"));
                got.notices.into_iter().filter(|n| matches!(n, FilletNotice::ToeNotProved { .. })).collect::<Vec<_>>()
            };
            let told = toes(35.0);
            // (for the message: which of the two faces, the web's or the base's, a place not known is told for)
            let by_legs = |legs: [f64; 2]| {
                let got = fillet_weld(&weld(&part, picks.clone(), FilletSize::Legs(legs), FilletFace::Flat));
                got.map(|got| got.notices)
            };
            let near = from - 1e-3..from + 1.001;
            assert!(
                matches!(told.as_slice(), [FilletNotice::ToeNotProved { joint: 2, at: Some([x, y, z]) }]
                    if (10.0..15.001).contains(x) && near.contains(y) && (z - 10.0).abs() < 1e-3),
                "a notch at {from}: {told:?}; legs of 35 and 20: {:?}, of 20 and 35: {:?}",
                by_legs([35.0, 20.0]),
                by_legs([20.0, 35.0])
            );
            assert_eq!(toes(29.0), []);
        }
    }

    /// W376 (22 Dec): the toe angle of ISO 5817 level B (110 degrees) and C (100) is told, never built to.
    /// 1 high on legs of 6 leaves the parts at 135 - 2 atan(1 / (3 √2)) = 108.475 degrees, on legs of 4 at
    /// 135 - 2 atan(1 / (2 √2)) = 96.058, over level D's 90. Nothing for aluminium or in an AWS document. A half
    /// 1 high spans half the chord: 135 - 2 atan(1 / (1.5 √2)) = 84.521 on legs of 6, told at D too (W516).
    #[test]
    fn a_convex_face_s_toe_angle_is_told_at_levels_b_and_c_w504() {
        let part = tee();
        let laid = |leg: f64, family, level| {
            let pick = vec![FilletPick::Edge([45.0, 50.0, 10.0])];
            let mut w = weld(&part, pick, FilletSize::Legs([leg, leg]), FilletFace::Convex { height: 1.0 });
            (w.family, w.level) = (family, level);
            let got = fillet_weld(&w).unwrap();
            let toes = got.notices.iter().filter_map(|n| match n {
                FilletNotice::ToeAngleUnderStandard { joint: 1, degrees, least, half: None, .. } => Some((*degrees, *least)),
                _ => None,
            });
            (toes.collect::<Vec<_>>(), got.body.volume_at(1e-9).unwrap())
        };
        let same = |got: &[(f64, f64)], want: &[(f64, f64)]| {
            got.len() == want.len() && got.iter().zip(want).all(|(g, w)| (g.0 - w.0).abs() < 0.01 && (g.1 - w.1).abs() < 1e-9)
        };
        for (leg, level, want) in [
            (6.0, Level::B, vec![(108.475, 110.0)]),
            (6.0, Level::C, vec![]),
            (4.0, Level::B, vec![(96.058, 110.0)]),
            (4.0, Level::C, vec![(96.058, 100.0)]),
            (4.0, Level::D, vec![]),
        ] {
            let (told, volume) = laid(leg, Family::Iso, level);
            assert!(same(&told, &want), "legs {leg}, level {level:?}: {told:?}");
            close(volume, laid(leg, Family::Iso, Level::D).1, "the same bead at every level");
        }
        for family in [Family::IsoAluminium, Family::Aws] {
            assert!(laid(4.0, family, Level::B).0.is_empty(), "{family:?}");
        }
        let pick = vec![FilletPick::Edge([45.0, 50.0, 10.0])];
        let mut half = weld(&part, pick, FilletSize::Legs([6.0, 6.0]), FilletFace::Convex { height: 1.0 });
        (half.second, half.family, half.level) = (Some(FilletFace::Flat), Family::Iso, Level::D);
        let got = fillet_weld(&half).unwrap();
        assert!(
            matches!(got.notices.as_slice(), [FilletNotice::ToeAngleUnderStandard { joint: 1, degrees, least, half: Some(1), .. }]
                if (degrees - 84.521).abs() < 0.01 && (least - 90.0).abs() < 1e-9),
            "{:?}",
            got.notices
        );
    }

    /// W23: a face whose first half is convex and second flat builds, its section between the
    /// chord's triangle and the one convex arc's.
    #[test]
    fn a_fillet_with_a_convex_and_a_flat_half_builds_between_the_arc_and_the_chord() {
        let part = tee();
        let pick = vec![FilletPick::Edge([45.0, 50.0, 10.0])];
        let legs = FilletSize::Legs([6.0, 6.0]);
        let volume = |face, second| {
            let mut w = weld(&part, pick.clone(), legs, face);
            w.second = second;
            fillet_weld(&w).unwrap().body.volume_at(1e-9).unwrap()
        };
        let convex = FilletFace::Convex { height: 1.0 };
        let (flat, arc, halves) = (volume(FilletFace::Flat, None), volume(convex, None), volume(convex, Some(FilletFace::Flat)));
        assert!(flat < halves && halves < arc, "flat {flat}, halves {halves}, arc {arc}");
    }

    /// W23: the kernel's refusal of halves differing at a corner says how to pick; its other
    /// refusals pass as they are.
    #[test]
    fn halves_differing_at_a_corner_are_told_how_to_pick() {
        let kernel = format!("weld bead: the blend failed (status 1001): two beads of two halves meet here {HALVES_DIFFER}");
        let told = bead_refusal(KernelError::Failed(kernel.clone())).to_string();
        assert!(told.contains(&kernel) && told.ends_with("pick each joint's faces in the same order"), "{told}");
        let other = KernelError::Failed("weld bead: something else".into());
        assert_eq!(bead_refusal(other.clone()), FilletRefusal::Kernel(other));
    }

    /// W23: two flat halves build the flat face's body, the chord with no ridge between them.
    #[test]
    fn two_flat_halves_build_the_flat_face() {
        let part = tee();
        let mut w = weld(&part, vec![FilletPick::Edge([45.0, 50.0, 10.0])], FilletSize::Legs([6.0, 6.0]), FilletFace::Flat);
        let flat = fillet_weld(&w).unwrap().body;
        w.second = Some(FilletFace::Flat);
        let halves = fillet_weld(&w).unwrap().body;
        assert_eq!(halves.volume_at(1e-9).unwrap(), flat.volume_at(1e-9).unwrap());
        assert_eq!(halves.face_count(), flat.face_count());
    }

    /// W23: each convex half is held to the whole face's limit on its own, the notice naming the
    /// half: legs 6 at ISO 5817 level B allow 1 + 0.1 * 6 sqrt 2 = 1.85; the first half at 1 is
    /// within it, the second at 2 past it.
    #[test]
    fn a_convex_half_past_the_standard_names_its_half() {
        let part = tee();
        let mut w = weld(&part, vec![FilletPick::Edge([45.0, 50.0, 10.0])], FilletSize::Legs([6.0, 6.0]), FilletFace::Convex { height: 1.0 });
        w.second = Some(FilletFace::Convex { height: 2.0 });
        w.level = Level::B;
        let got = fillet_weld(&w).unwrap();
        assert!(
            matches!(got.notices.as_slice(), [
                FilletNotice::ToeAngleUnderStandard { half: Some(1), .. },
                FilletNotice::ConvexityPastStandard { joint: 1, height, limit, half: Some(2), .. },
                FilletNotice::ToeAngleUnderStandard { half: Some(2), .. },
            ]
                if (limit - (1.0 + 0.1 * 72.0_f64.sqrt())).abs() < 1e-9 && (height - 2.0).abs() < 1e-12),
            "{:?}",
            got.notices
        );
    }

    /// Spans lay their share of the edge; tapered and rounded ends build.
    #[test]
    fn spans_and_shaped_ends_build() {
        let part = tee();
        let mut w = weld(&part, vec![FilletPick::Edge([45.0, 50.0, 10.0])], FilletSize::Legs([6.0, 6.0]), FilletFace::Flat);
        w.spans = vec![[0.1, 0.4], [0.6, 0.9]];
        let got = fillet_weld(&w).unwrap();
        close(got.body.volume_at(1e-9).unwrap(), 18.0 * 100.0 * 0.6, "spans");
        for ends in [[End::Taper; 2], [End::Round; 2]] {
            w.ends = ends;
            w.face = FilletFace::Convex { height: 1.0 };
            assert!(fillet_weld(&w).unwrap().body.volume_at(1e-9).unwrap() > 0.0, "{ends:?}");
        }
    }

    /// W123: a path along a joint 10 long and then against one 20 long, tapered at its start and
    /// rounded at its last end. Both free ends are their joints' own starts, so no two shapes are
    /// right for both: the square middle from half way along each, then each end half a joint long
    /// with its own shape. Along two joints that run its way, one piece; against both, the shapes
    /// swapped.
    #[test]
    fn a_length_over_a_corner_takes_its_ends_by_the_way_its_joints_run_w123() {
        let chain = |back: [bool; 2]| bead::Chain { order: vec![(0, back[0]), (1, back[1])], length: 30.0, ends: [[0.0; 3], [10.0, 20.0, 0.0]] };
        let made = |back: [bool; 2]| end_shaped(&chain(back), &[10.0, 20.0], &[[0.0, 1.0]], [End::Taper, End::Round]);
        let whole = || vec![Some(vec![[0.0, 1.0]]), Some(vec![[0.0, 1.0]])];
        let near = |got: &Stretches, want: &Stretches| {
            got.len() == want.len()
                && got.iter().zip(want).all(|(a, b)| {
                    let flat = |s: &Option<Vec<[f64; 2]>>| s.iter().flatten().flatten().copied().collect::<Vec<f64>>();
                    let (a, b) = (flat(a), flat(b));
                    a.len() == b.len() && a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-9)
                })
        };
        for (back, want) in [([false; 2], [End::Taper, End::Round]), ([true; 2], [End::Round, End::Taper])] {
            let got = made(back);
            assert!(matches!(&got[..], [(shapes, along)] if *shapes == want && near(along, &whole())), "{back:?}: {got:?}");
        }
        let got = made([false, true]);
        let want: [([End; 2], Stretches); 3] = [
            ([End::Square; 2], vec![Some(vec![[0.5, 1.0]]), Some(vec![[0.5, 1.0]])]),
            ([End::Taper, End::Square], vec![Some(vec![[0.0, 0.5]]), Some(Vec::new())]),
            ([End::Round, End::Square], vec![Some(Vec::new()), Some(vec![[0.0, 0.5]])]),
        ];
        assert!(got.len() == 3 && got.iter().zip(&want).all(|(g, w)| g.0 == w.0 && near(&g.1, &w.1)), "{got:?}");
    }

    /// W357: a saved start whose face touches neither end of a joint lays the lengths from the end nearest
    /// it: the tee's end at y = 100, 5 off one end and 95 off the other.
    #[test]
    fn lengths_start_at_the_end_nearest_a_start_that_touches_neither_w357() {
        let part = tee();
        let ends = [Vec3::new(60.0, 5.0, 10.0), Vec3::new(60.0, 95.0, 10.0)];
        for (y, turned, span) in [(100.0, true, [0.7, 0.9]), (0.0, false, [0.1, 0.3])] {
            let face = part.nearest_face(Vec3::new(50.0, y, 5.0)).unwrap().1;
            let laid = vec![Laid { number: 1, span: [0.1, 0.3], ends: [None; 2], skip: false }];
            let (laid, _, from, back) = from_start(Some((&part, face)), &[&part], laid, ends).unwrap();
            assert_eq!(back, turned, "from y = {y}");
            close(from[0].y, if turned { 95.0 } else { 5.0 }, "the end laid from");
            close(laid[0].span[0], span[0], "its start");
            close(laid[0].span[1], span[1], "its end");
        }
    }

    /// No picks, sizes and heights that are not positive, spans out of order, an outside edge, a
    /// face point off the part and two faces that do not touch are refused.
    #[test]
    fn picks_and_sizes_that_name_no_weld_are_refused() {
        let part = tee();
        let edge = vec![FilletPick::Edge([45.0, 50.0, 10.0])];
        let legs = FilletSize::Legs([6.0, 6.0]);
        let flat = FilletFace::Flat;
        let invalid = |w: FilletWeld| matches!(fillet_weld(&w), Err(FilletRefusal::Invalid(_)));
        assert!(invalid(weld(&part, Vec::new(), legs, flat)));
        assert!(invalid(weld(&part, edge.clone(), FilletSize::Throat(0.0), flat)));
        assert!(invalid(weld(&part, edge.clone(), FilletSize::Legs([6.0, f64::NAN]), flat)));
        assert!(invalid(weld(&part, edge.clone(), legs, FilletFace::Convex { height: -1.0 })));
        let mut spans = weld(&part, edge, legs, flat);
        spans.spans = vec![[0.5, 0.2]];
        assert!(invalid(spans));
        // the base's outer top edge at x = 0 is an outside edge
        let outside = weld(&part, vec![FilletPick::Edge([0.0, 50.0, 10.0])], legs, flat);
        assert_eq!(fillet_weld(&outside).unwrap_err(), FilletRefusal::NoCorner { joint: 1 });
        let off = weld(&part, vec![FilletPick::Faces([[45.0, 50.0, 30.0], [45.0, 50.0, 500.0]])], legs, flat);
        assert_eq!(fillet_weld(&off).unwrap_err(), FilletRefusal::NoFace { joint: 1 });
        // the web's left side and the base's bottom do not touch
        let apart = weld(&part, vec![FilletPick::Faces([[45.0, 50.0, 30.0], [50.0, 50.0, 0.0]])], legs, flat);
        assert_eq!(fillet_weld(&apart).unwrap_err(), FilletRefusal::FacesApart { joint: 1 });
    }

    /// The tee of [`tee`] as two separate parts: the web standing on the base.
    fn web_and_base() -> (Body, Body) {
        let web = box_solid(Vec3::new(45.0, 0.0, 10.0), Vec3::new(55.0, 100.0, 60.0)).unwrap();
        let base = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 100.0, 10.0)).unwrap();
        (web, base)
    }

    /// A fillet weld between two separate parts (T289): two faces of different parts picked are
    /// welded along the inside corner where they meet, sized by legs or throat, both sides of the
    /// web in one body; neither part changes. An edge picked on a part and a joint between parts
    /// are one weld.
    #[test]
    fn a_fillet_weld_between_two_parts_is_its_triangle_along_each_corner_and_leaves_both() {
        let (web, base) = web_and_base();
        let before = (web.try_record().unwrap().clone(), base.try_record().unwrap().clone());
        let leg = 6.0;
        let one = 0.5 * leg * leg * 100.0;
        let left = FilletPick::Faces([[45.0, 50.0, 30.0], [30.0, 50.0, 10.0]]);
        let right = FilletPick::Faces([[55.0, 50.0, 30.0], [70.0, 50.0, 10.0]]);
        for (picks, size, want) in [
            (vec![left], FilletSize::Legs([leg, leg]), one),
            (vec![left], FilletSize::Throat(leg / 2.0_f64.sqrt()), one),
            (vec![left, right], FilletSize::Legs([leg, leg]), 2.0 * one),
        ] {
            let mut w = weld(&web, picks.clone(), size, FilletFace::Flat);
            w.others = vec![&base];
            let got = fillet_weld(&w).unwrap();
            close(got.body.volume_at(1e-9).unwrap(), want, &format!("{picks:?} {size:?}"));
            assert!(got.notices.is_empty(), "{:?}", got.notices);
        }
        assert!(web.try_record().unwrap() == &before.0 && base.try_record().unwrap() == &before.1, "a part changed");
    }

    /// Between two parts, unequal legs run their first leg along the first face picked: legs 3 and 6
    /// with the web's side picked first reach 3 up the web and 6 along the base (to x = 39, z = 13);
    /// the picks the other way round, 6 up the web and 3 along the base (x = 42, z = 16).
    #[test]
    fn unequal_legs_between_two_parts_follow_the_face_picked_first() {
        let (web, base) = web_and_base();
        let (side, top) = ([45.0, 50.0, 30.0], [30.0, 50.0, 10.0]);
        for (picks, reach) in [([side, top], [39.0, 13.0]), ([top, side], [42.0, 16.0])] {
            let mut w = weld(&web, vec![FilletPick::Faces(picks)], FilletSize::Legs([3.0, 6.0]), FilletFace::Flat);
            w.others = vec![&base];
            let got = fillet_weld(&w).unwrap();
            close(got.body.volume_at(1e-9).unwrap(), 0.5 * 3.0 * 6.0 * 100.0, "unequal legs");
            let b = got.body.exact_bounds().unwrap();
            assert!((b.min.x - reach[0]).abs() < 1e-6 && (b.max.z - reach[1]).abs() < 1e-6, "{picks:?}: {b:?}");
            assert!((b.max.x - 45.0).abs() < 1e-6 && (b.min.z - 10.0).abs() < 1e-6, "{picks:?}: {b:?}");
        }
    }

    /// Between two parts: a convex face past ISO 5817 level B builds with the notice, read at the
    /// angle between the parts' faces; spans lay their share; faces of two parts that do not touch
    /// are refused as apart, a point on neither part as on no face.
    #[test]
    fn a_fillet_weld_between_two_parts_takes_notices_spans_and_refusals() {
        let (web, base) = web_and_base();
        let left = vec![FilletPick::Faces([[45.0, 50.0, 30.0], [30.0, 50.0, 10.0]])];
        let legs = FilletSize::Legs([6.0, 6.0]);
        // legs 10: face width 10 sqrt 2 = 14.14, level B allows 1 + 0.1 * 14.14 = 2.41; 2.6 is past
        // it and under the kernel's overhang bound for these legs between parts (2.93)
        let mut high = weld(&web, left.clone(), FilletSize::Legs([10.0, 10.0]), FilletFace::Convex { height: 2.6 });
        high.others = vec![&base];
        high.level = Level::B;
        let got = fillet_weld(&high).unwrap();
        assert!(
            matches!(got.notices.as_slice(), [FilletNotice::ConvexityPastStandard { joint: 1, limit, .. }, FilletNotice::ToeAngleUnderStandard { .. }]
                if (limit - (1.0 + 0.1 * 200.0_f64.sqrt())).abs() < 1e-9),
            "{:?}",
            got.notices
        );
        let mut spans = weld(&web, left, legs, FilletFace::Flat);
        spans.others = vec![&base];
        spans.spans = vec![[0.1, 0.4], [0.6, 0.9]];
        close(fillet_weld(&spans).unwrap().body.volume_at(1e-9).unwrap(), 18.0 * 100.0 * 0.6, "spans");
        // the web's top and the base's bottom do not touch
        let mut apart = weld(&web, vec![FilletPick::Faces([[50.0, 50.0, 60.0], [50.0, 50.0, 0.0]])], legs, FilletFace::Flat);
        apart.others = vec![&base];
        assert_eq!(fillet_weld(&apart).unwrap_err(), FilletRefusal::FacesApart { joint: 1 });
        let mut off = weld(&web, vec![FilletPick::Faces([[45.0, 50.0, 30.0], [45.0, 50.0, 500.0]])], legs, FilletFace::Flat);
        off.others = vec![&base];
        assert_eq!(fillet_weld(&off).unwrap_err(), FilletRefusal::NoFace { joint: 1 });
    }

    /// A part that ends mid-weld (T208): a web 140 long standing on a base 100 long, their faces
    /// picked. The bead stops at the base's ends (the triangle of legs 6 along 100) and the weld
    /// says so: 100 of the edge's 140, each end inside the base by a few zone tolerances. Neither part
    /// changes.
    #[test]
    fn a_fillet_weld_past_a_part_s_end_stops_there_with_a_notice() {
        let web = box_solid(Vec3::new(45.0, -20.0, 10.0), Vec3::new(55.0, 120.0, 60.0)).unwrap();
        let base = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 100.0, 10.0)).unwrap();
        let before = (web.try_record().unwrap().clone(), base.try_record().unwrap().clone());
        let mut w = weld(&web, vec![FilletPick::Faces([[45.0, 50.0, 30.0], [30.0, 50.0, 10.0]])], FilletSize::Legs([6.0, 6.0]), FilletFace::Flat);
        w.others = vec![&base];
        let got = fillet_weld(&w).unwrap();
        let v = got.body.volume_at(1e-9).unwrap();
        assert!((v - 18.0 * 100.0).abs() <= 1e-3, "{v}");
        assert!(
            matches!(got.notices.as_slice(), [FilletNotice::StopsAtPartEnd { joint: 1, length, edge_length }]
                if (length - 100.0).abs() <= 1e-4 && (edge_length - 140.0).abs() <= 1e-9),
            "{:?}",
            got.notices
        );
        assert!(web.try_record().unwrap() == &before.0 && base.try_record().unwrap() == &before.1, "a part changed");
        // spans that stop short of both ends the base cuts: no notice
        w.spans = vec![[0.25, 0.75]];
        let got = fillet_weld(&w).unwrap();
        assert!(got.notices.is_empty(), "{:?}", got.notices);
        // a span that runs to the joint's end does reach it
        w.spans = vec![[0.5, 1.0]];
        let got = fillet_weld(&w).unwrap();
        assert!(matches!(got.notices.as_slice(), [FilletNotice::StopsAtPartEnd { joint: 1, .. }]), "{:?}", got.notices);
    }

    /// A gap in the joint (#24180 W19): a web 100 long on a base, with a slot through the base under
    /// the web's foot (y from 30 to 50) or a cope in the web's foot over the same stretch, the
    /// web's side and the base's top picked. The bead stops at the gap and restarts past it (the
    /// triangle of legs 6 along 30 and 50) and says so: two stretches, 80 in all, and not that a
    /// part ends there. The same on one body (the two welded into one), and with spans that cover
    /// the whole joint. A weld of spans short of it is not whole: its spans say where it runs, and
    /// no gap is told.
    #[test]
    fn a_fillet_weld_over_a_gap_in_the_joint_says_it_stops_there() {
        let cut = |a: Body, lo: [f64; 3], hi: [f64; 3]| {
            let tool = box_solid(Vec3::from(lo), Vec3::from(hi)).unwrap();
            solidcraft_kernel::boolean(&a, &tool, BoolOp::Cut).unwrap().unwrap()
        };
        let web = || box_solid(Vec3::new(45.0, 0.0, 10.0), Vec3::new(55.0, 100.0, 60.0)).unwrap();
        let base = || box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 100.0, 10.0)).unwrap();
        let cases = [
            ("slot", web(), cut(base(), [40.0, 30.0, -1.0], [60.0, 50.0, 11.0])),
            ("cope", cut(web(), [44.0, 30.0, 9.0], [56.0, 50.0, 20.0]), base()),
        ];
        let picks = vec![FilletPick::Faces([[45.0, 10.0, 30.0], [30.0, 10.0, 10.0]])];
        let legs = FilletSize::Legs([6.0, 6.0]);
        let told = |name: &str, got: &Fillet| {
            let v = got.body.volume_at(1e-9).unwrap();
            assert!((v - 18.0 * 80.0).abs() <= 1e-2, "{name}: {v}");
            assert!(
                matches!(got.notices.as_slice(), [FilletNotice::StopsAtGap { joint: 1, stretches: 2, length }] if (length - 80.0).abs() <= 1e-3),
                "{name}: {:?}",
                got.notices
            );
        };
        for (name, web, base) in &cases {
            let mut two = weld(web, picks.clone(), legs, FilletFace::Flat);
            two.others = vec![base];
            told(name, &fillet_weld(&two).unwrap());
            let one = solidcraft_kernel::boolean(web, base, BoolOp::Union).unwrap().unwrap();
            told(&format!("{name}, one body"), &fillet_weld(&weld(&one, picks.clone(), legs, FilletFace::Flat)).unwrap());
            // spans that cover the whole joint are the whole weld
            for spans in [vec![[0.0, 1.0]], vec![[0.0, 0.5], [0.5, 1.0]]] {
                two.spans = spans.clone();
                told(&format!("{name}, spans {spans:?}"), &fillet_weld(&two).unwrap());
            }
            two.spans = vec![[0.2, 0.8]];
            let got = fillet_weld(&two).unwrap();
            assert!(!got.notices.iter().any(|n| matches!(n, FilletNotice::StopsAtGap { .. })), "{name}: {:?}", got.notices);
        }
    }

    /// The slot of [`a_fillet_weld_over_a_gap_in_the_joint_says_it_stops_there`] only 1 wide, y from
    /// 31.4 to 32.4, between two of the places the joint is read at (31.25 and 32.8125): the bead
    /// stops at it and goes on past it, the triangle of legs 6 (18 mm2) along 31.4 and 67.6, 99 in all
    /// (1782 mm3), and says so.
    #[test]
    fn a_fillet_weld_stops_at_a_slot_narrower_than_the_joint_is_read() {
        let web = box_solid(Vec3::new(45.0, 0.0, 10.0), Vec3::new(55.0, 100.0, 60.0)).unwrap();
        let base = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 100.0, 10.0)).unwrap();
        let slot = box_solid(Vec3::new(40.0, 31.4, -1.0), Vec3::new(60.0, 32.4, 11.0)).unwrap();
        let base = solidcraft_kernel::boolean(&base, &slot, BoolOp::Cut).unwrap().unwrap();
        let picks = vec![FilletPick::Faces([[45.0, 10.0, 30.0], [30.0, 10.0, 10.0]])];
        let mut two = weld(&web, picks, FilletSize::Legs([6.0, 6.0]), FilletFace::Flat);
        two.others = vec![&base];
        let got = fillet_weld(&two).unwrap();
        let v = got.body.volume_at(1e-9).unwrap();
        assert!((v - 18.0 * 99.0).abs() <= 1e-2, "{v}");
        assert!(
            matches!(got.notices.as_slice(), [FilletNotice::StopsAtGap { joint: 1, stretches: 2, length }] if (length - 99.0).abs() <= 1e-3),
            "{:?}",
            got.notices
        );
    }

    /// The slot of [`a_fillet_weld_stops_at_a_slot_narrower_than_the_joint_is_read`] moved under the
    /// web, x from 45, level with the face welded: the base is whole under the bead, so it is one
    /// bead, the triangle of legs 6 (18 mm2) along all 100 (1800 mm3), and nothing says it stops.
    #[test]
    fn a_fillet_weld_goes_on_past_a_slot_under_the_web() {
        let web = box_solid(Vec3::new(45.0, 0.0, 10.0), Vec3::new(55.0, 100.0, 60.0)).unwrap();
        let base = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 100.0, 10.0)).unwrap();
        let slot = box_solid(Vec3::new(45.0, 31.4, -1.0), Vec3::new(55.0, 32.4, 11.0)).unwrap();
        let base = solidcraft_kernel::boolean(&base, &slot, BoolOp::Cut).unwrap().unwrap();
        let picks = vec![FilletPick::Faces([[45.0, 10.0, 30.0], [30.0, 10.0, 10.0]])];
        let mut two = weld(&web, picks, FilletSize::Legs([6.0, 6.0]), FilletFace::Flat);
        two.others = vec![&base];
        let got = fillet_weld(&two).unwrap();
        let v = got.body.volume_at(1e-9).unwrap();
        assert!((v - 18.0 * 100.0).abs() <= 1e-2, "{v}");
        let stops = |n: &FilletNotice| matches!(n, FilletNotice::StopsAtGap { .. } | FilletNotice::StopsAtPartEnd { .. });
        assert!(!got.notices.iter().any(stops), "{:?}", got.notices);
    }

    /// A hole under the bead's toe (#24180 W19 item 2): a web on a base with a hole through the base
    /// under its leg (x from 40 to 44, y from 41 to 49), the web's side and the base's top picked,
    /// legs 6. The hole doesn't cross the joint: the bead is built over it (the triangle along 100)
    /// and says so, naming the part the hole is in: the base (part 1) on two parts, the one body
    /// (part 0) when they are welded into one.
    #[test]
    fn a_fillet_weld_over_a_hole_under_its_toe_says_so() {
        let web = box_solid(Vec3::new(45.0, 0.0, 10.0), Vec3::new(55.0, 100.0, 60.0)).unwrap();
        let base = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 100.0, 10.0)).unwrap();
        let hole = box_solid(Vec3::new(40.0, 41.0, -1.0), Vec3::new(44.0, 49.0, 11.0)).unwrap();
        let base = solidcraft_kernel::boolean(&base, &hole, BoolOp::Cut).unwrap().unwrap();
        let picks = vec![FilletPick::Faces([[45.0, 10.0, 30.0], [30.0, 10.0, 10.0]])];
        let legs = FilletSize::Legs([6.0, 6.0]);
        let mut two = weld(&web, picks.clone(), legs, FilletFace::Flat);
        two.others = vec![&base];
        let got = fillet_weld(&two).unwrap();
        let v = got.body.volume_at(1e-9).unwrap();
        assert!((v - 1800.0).abs() <= 1e-2, "{v}");
        assert_eq!(got.notices, [FilletNotice::HoleUnderToe { joint: 1, part: 1 }]);
        let one = solidcraft_kernel::boolean(&web, &base, BoolOp::Union).unwrap().unwrap();
        let got = fillet_weld(&weld(&one, picks, legs, FilletFace::Flat)).unwrap();
        assert_eq!(got.notices, [FilletNotice::HoleUnderToe { joint: 1, part: 0 }]);
    }

    /// A notch on one welded body (#24180 W19): a web on a base, welded into one body, with a notch
    /// cut from the base's edge to under the web's foot (y from 45 to 55) that splits the base's top
    /// beside the web into two faces. Picking the web's side and one of them, in either order, takes
    /// the joint past the notch too, as on two parts: the triangle of legs 6 along 45 and 45, in two
    /// stretches.
    #[test]
    fn a_fillet_weld_on_one_body_runs_on_past_a_notch() {
        let web = box_solid(Vec3::new(45.0, 0.0, 10.0), Vec3::new(55.0, 100.0, 60.0)).unwrap();
        let base = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 100.0, 10.0)).unwrap();
        let one = solidcraft_kernel::boolean(&web, &base, BoolOp::Union).unwrap().unwrap();
        let notch = box_solid(Vec3::new(-1.0, 45.0, -1.0), Vec3::new(47.0, 55.0, 11.0)).unwrap();
        let one = solidcraft_kernel::boolean(&one, &notch, BoolOp::Cut).unwrap().unwrap();
        // Either face picked first: the web's side, or the base's top beside it.
        for faces in [[[45.0, 20.0, 30.0], [30.0, 20.0, 10.0]], [[30.0, 20.0, 10.0], [45.0, 20.0, 30.0]]] {
            let got = fillet_weld(&weld(&one, vec![FilletPick::Faces(faces)], FilletSize::Legs([6.0, 6.0]), FilletFace::Flat)).unwrap();
            let v = got.body.volume_at(1e-9).unwrap();
            assert!((v - 18.0 * 90.0).abs() <= 1e-2, "{faces:?}: {v}");
            assert!(
                matches!(got.notices.as_slice(), [FilletNotice::StopsAtGap { joint: 1, stretches: 2, length }] if (length - 90.0).abs() <= 1e-3),
                "{faces:?}: {:?}",
                got.notices
            );
        }
    }

    /// The notch of [`a_fillet_weld_on_one_body_runs_on_past_a_notch`] picked by both its
    /// stretches, as a weld saved before the joint ran on past the notch picks it: each pick finds
    /// the whole joint, and its edges are welded once, by the first pick that finds them. The
    /// triangle along 45 and 45 in two stretches, told once; the same with another part beside
    /// it (a block well away), where the weld is built among its parts.
    #[test]
    fn a_notch_picked_by_both_stretches_is_welded_once() {
        let web = box_solid(Vec3::new(45.0, 0.0, 10.0), Vec3::new(55.0, 100.0, 60.0)).unwrap();
        let base = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 100.0, 10.0)).unwrap();
        let one = solidcraft_kernel::boolean(&web, &base, BoolOp::Union).unwrap().unwrap();
        let notch = box_solid(Vec3::new(-1.0, 45.0, -1.0), Vec3::new(47.0, 55.0, 11.0)).unwrap();
        let one = solidcraft_kernel::boolean(&one, &notch, BoolOp::Cut).unwrap().unwrap();
        let away = box_solid(Vec3::new(300.0, 0.0, 0.0), Vec3::new(310.0, 10.0, 10.0)).unwrap();
        let picks = vec![FilletPick::Faces([[45.0, 20.0, 30.0], [30.0, 20.0, 10.0]]), FilletPick::Faces([[45.0, 80.0, 30.0], [30.0, 80.0, 10.0]])];
        for among in [false, true] {
            let mut w = weld(&one, picks.clone(), FilletSize::Legs([6.0, 6.0]), FilletFace::Flat);
            if among {
                w.others = vec![&away];
            }
            let got = fillet_weld(&w).unwrap_or_else(|e| panic!("among {among}: {e}"));
            let v = got.body.volume_at(1e-9).unwrap();
            assert!((v - 18.0 * 90.0).abs() <= 1e-2, "among {among}: {v}");
            assert!(
                matches!(got.notices.as_slice(), [FilletNotice::StopsAtGap { joint: 1, stretches: 2, length }] if (length - 90.0).abs() <= 1e-3),
                "among {among}: {:?}",
                got.notices
            );
        }
    }

    /// A hole query that fails tells nothing and fails nothing (#29090 review): asked over a span
    /// turned round, which the query refuses (checked here, so the test reaches that branch), it
    /// gives no notice and keeps those told.
    #[test]
    fn a_hole_query_that_fails_tells_nothing() {
        let part = tee();
        let placed = [Placed::Run { part: 0, run: Run { edge: 0, faces: None, size: Size::Legs([6.0; 2]) } }];
        let turned = [[0.8, 0.2]];
        assert!(bead::holes_under(&[&part], &placed, BeadFace::Arc(0.0), &turned).is_err(), "the query answers");
        let told = FilletNotice::StopsAtGap { joint: 1, stretches: 2, length: 30.0 };
        let mut notices = vec![told.clone()];
        hole_notices(&[&part], &placed, &[1], BeadFace::Arc(0.0), &turned, &mut notices);
        assert_eq!(notices, [told]);
    }

    /// The notched one-body tee of [`a_fillet_weld_on_one_body_runs_on_past_a_notch`].
    fn notched_tee() -> Body {
        let web = box_solid(Vec3::new(45.0, 0.0, 10.0), Vec3::new(55.0, 100.0, 60.0)).unwrap();
        let base = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 100.0, 10.0)).unwrap();
        let one = solidcraft_kernel::boolean(&web, &base, BoolOp::Union).unwrap().unwrap();
        let notch = box_solid(Vec3::new(-1.0, 45.0, -1.0), Vec3::new(47.0, 55.0, 11.0)).unwrap();
        solidcraft_kernel::boolean(&one, &notch, BoolOp::Cut).unwrap().unwrap()
    }

    /// On the notched tee (y from 0 to 45 and 55 to 100) intermittent lengths are laid along the whole
    /// joint from one of its ends, the notch cut out (B14-6), in either pick order, the same among parts
    /// (a block well away). A row used to keep to the stretch picked, so its lengths could not reach the rest
    /// of the joint. 3 of 20 at a pitch of 40 are 0 to 20, 40 to 45 with 55 to 60 (the notch between)
    /// and 80 to 100, 50 mm of the triangle of 18, told as 4 pieces, on a path of 100. Two of 10 at 25
    /// lie on the first stretch alone, no gap told. A span of the stretch picked (0.2 to 0.8 of its 45) keeps to it.
    #[test]
    fn intermittent_lengths_run_on_past_a_notch_and_spans_keep_to_the_stretch_picked() {
        let one = notched_tee();
        let away = box_solid(Vec3::new(300.0, 0.0, 0.0), Vec3::new(310.0, 10.0, 10.0)).unwrap();
        for faces in [[[45.0, 20.0, 30.0], [30.0, 20.0, 10.0]], [[30.0, 20.0, 10.0], [45.0, 20.0, 30.0]]] {
            for among in [false, true] {
                let mut w = weld(&one, vec![FilletPick::Faces(faces)], FilletSize::Legs([6.0, 6.0]), FilletFace::Flat);
                if among {
                    w.others = vec![&away];
                }
                w.row = Some(Row { count: 3, length: 20.0, pitch: 40.0, offset: 0.0, reach: None, sections: Vec::new() });
                let got = fillet_weld(&w).unwrap_or_else(|e| panic!("{faces:?} among {among}: {e}"));
                close(got.body.volume_at(1e-9).unwrap(), 18.0 * 50.0, &format!("row {faces:?} among {among}"));
                let b = got.body.exact_bounds().unwrap();
                assert!(b.min.y <= 1e-6 && b.max.y >= 100.0 - 1e-6, "row {faces:?} among {among}: {b:?}");
                assert!(got.length.is_some_and(|l| (l - 100.0).abs() <= 1e-6), "row {faces:?} among {among}: {:?}", got.length);
                let told = |n: &FilletNotice| matches!(n, FilletNotice::StopsAtGap { stretches: 4, length, .. } if (length - 50.0).abs() <= 1e-6);
                assert!(got.notices.iter().any(told), "row {faces:?} among {among}: {:?}", got.notices);
                w.row = Some(Row { count: 2, length: 10.0, pitch: 25.0, offset: 0.0, reach: None, sections: Vec::new() });
                let got = fillet_weld(&w).unwrap_or_else(|e| panic!("{faces:?} among {among}: {e}"));
                close(got.body.volume_at(1e-9).unwrap(), 18.0 * 20.0, &format!("short row {faces:?} among {among}"));
                assert!(!got.notices.iter().any(|n| matches!(n, FilletNotice::StopsAtGap { .. })), "short row {faces:?}: {:?}", got.notices);
                w.row = None;
                w.spans = vec![[0.2, 0.8]];
                let got = fillet_weld(&w).unwrap_or_else(|e| panic!("{faces:?} among {among}: {e}"));
                close(got.body.volume_at(1e-9).unwrap(), 18.0 * 45.0 * 0.6, &format!("spans {faces:?} among {among}"));
                let b = got.body.exact_bounds().unwrap();
                assert!(b.min.y >= 9.0 - 1e-6 && b.max.y <= 36.0 + 1e-6, "spans {faces:?} among {among}: {b:?}");
            }
        }
    }

    /// A face pick and an edge pick of the same joint on the notched tee (#28970 review): the face
    /// pick takes the edge past the notch too, so the edge pick of that edge adds nothing, in
    /// either order and among parts: the triangle along 45 and 45, once, and the face pick's
    /// joint told its gap once.
    #[test]
    fn an_edge_pick_an_earlier_face_pick_welds_is_welded_once() {
        let one = notched_tee();
        let away = box_solid(Vec3::new(300.0, 0.0, 0.0), Vec3::new(310.0, 10.0, 10.0)).unwrap();
        let faces = FilletPick::Faces([[45.0, 20.0, 30.0], [30.0, 20.0, 10.0]]);
        let edge = FilletPick::Edge([45.0, 80.0, 10.0]);
        for picks in [vec![faces, edge], vec![edge, faces]] {
            for among in [false, true] {
                let mut w = weld(&one, picks.clone(), FilletSize::Legs([6.0, 6.0]), FilletFace::Flat);
                if among {
                    w.others = vec![&away];
                }
                let got = fillet_weld(&w).unwrap_or_else(|e| panic!("{picks:?} among {among}: {e}"));
                close(got.body.volume_at(1e-9).unwrap(), 18.0 * 90.0, &format!("{picks:?} among {among}"));
                // the face pick's joint is told its gap in either order (CodeRabbit on #29090)
                let gaps = got.notices.iter().filter(|n| matches!(n, FilletNotice::StopsAtGap { .. })).count();
                assert_eq!(gaps, 1, "{picks:?} among {among}: {:?}", got.notices);
            }
        }
    }

    /// Two ribs in line on one base, one body (#28970 review): picking one rib's side and the base
    /// welds that rib only, as two parts do. The other rib's side is flush with the picked one, but
    /// nothing of the picked faces runs on over the space between them, so it is no notch: legs 6
    /// along the picked rib's 30, and no gap told; so too on a base only 1 past the ribs, where a
    /// probe deep past the joint line would leave the base (CodeRabbit on #29090).
    #[test]
    fn a_rib_in_line_with_another_is_welded_alone() {
        let base = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 100.0, 10.0)).unwrap();
        let first = box_solid(Vec3::new(45.0, 10.0, 10.0), Vec3::new(55.0, 40.0, 60.0)).unwrap();
        let second = box_solid(Vec3::new(45.0, 60.0, 10.0), Vec3::new(55.0, 90.0, 60.0)).unwrap();
        let one = solidcraft_kernel::boolean(&base, &first, BoolOp::Union).unwrap().unwrap();
        let one = solidcraft_kernel::boolean(&one, &second, BoolOp::Union).unwrap().unwrap();
        for faces in [[[45.0, 25.0, 30.0], [30.0, 25.0, 10.0]], [[30.0, 25.0, 10.0], [45.0, 25.0, 30.0]]] {
            let got = fillet_weld(&weld(&one, vec![FilletPick::Faces(faces)], FilletSize::Legs([6.0, 6.0]), FilletFace::Flat)).unwrap();
            close(got.body.volume_at(1e-9).unwrap(), 18.0 * 30.0, &format!("{faces:?}"));
            assert!(!got.notices.iter().any(|n| matches!(n, FilletNotice::StopsAtGap { .. })), "{faces:?}: {:?}", got.notices);
        }
        // on a base only 1 past the ribs, a probe a quarter of the 20 gap past the line would
        // leave the base and read it as stopping there: the rib alone still, legs 0.5 along 30
        let base = box_solid(Vec3::new(44.0, 0.0, 0.0), Vec3::new(48.0, 100.0, 10.0)).unwrap();
        let first = box_solid(Vec3::new(45.0, 10.0, 10.0), Vec3::new(47.0, 40.0, 60.0)).unwrap();
        let second = box_solid(Vec3::new(45.0, 60.0, 10.0), Vec3::new(47.0, 90.0, 60.0)).unwrap();
        let narrow = solidcraft_kernel::boolean(&base, &first, BoolOp::Union).unwrap().unwrap();
        let narrow = solidcraft_kernel::boolean(&narrow, &second, BoolOp::Union).unwrap().unwrap();
        for faces in [[[45.0, 25.0, 30.0], [44.5, 25.0, 10.0]], [[44.5, 25.0, 10.0], [45.0, 25.0, 30.0]]] {
            let got = fillet_weld(&weld(&narrow, vec![FilletPick::Faces(faces)], FilletSize::Legs([0.5, 0.5]), FilletFace::Flat)).unwrap();
            close(got.body.volume_at(1e-9).unwrap(), 0.125 * 30.0, &format!("narrow {faces:?}"));
        }
        // ribs far apart on a plate narrower than the gap (bherbruck's case on #28970): the
        // first rib alone, legs 6 along its 30, one stretch and no gap told
        let plate = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 400.0, 10.0)).unwrap();
        let first = box_solid(Vec3::new(45.0, 10.0, 10.0), Vec3::new(55.0, 40.0, 60.0)).unwrap();
        let second = box_solid(Vec3::new(45.0, 300.0, 10.0), Vec3::new(55.0, 330.0, 60.0)).unwrap();
        let apart = solidcraft_kernel::boolean(&plate, &first, BoolOp::Union).unwrap().unwrap();
        let apart = solidcraft_kernel::boolean(&apart, &second, BoolOp::Union).unwrap().unwrap();
        for faces in [[[45.0, 25.0, 30.0], [30.0, 25.0, 10.0]], [[30.0, 25.0, 10.0], [45.0, 25.0, 30.0]]] {
            let got = fillet_weld(&weld(&apart, vec![FilletPick::Faces(faces)], FilletSize::Legs([6.0, 6.0]), FilletFace::Flat)).unwrap();
            close(got.body.volume_at(1e-9).unwrap(), 18.0 * 30.0, &format!("apart {faces:?}"));
            assert!(!got.notices.iter().any(|n| matches!(n, FilletNotice::StopsAtGap { .. })), "apart {faces:?}: {:?}", got.notices);
        }
    }

    /// Unequal legs past the notch (#28970 review): legs 6 and 4, the first on the face picked
    /// first, stay each on its own part along both stretches, in either pick order: web first, the
    /// web's leg 6 up to z = 16 and the base's 4 out to x = 41; base first, the base's 6 out to
    /// x = 39 and the web's 4 up to z = 14. The bead's bounds over both stretches show a leg
    /// swapped on either.
    #[test]
    fn unequal_legs_past_a_notch_stay_each_on_its_own_face() {
        let one = notched_tee();
        let web_first = [[45.0, 20.0, 30.0], [30.0, 20.0, 10.0]];
        let base_first = [[30.0, 20.0, 10.0], [45.0, 20.0, 30.0]];
        for (faces, [x_min, z_max]) in [(web_first, [41.0, 16.0]), (base_first, [39.0, 14.0])] {
            let got = fillet_weld(&weld(&one, vec![FilletPick::Faces(faces)], FilletSize::Legs([6.0, 4.0]), FilletFace::Flat)).unwrap();
            close(got.body.volume_at(1e-9).unwrap(), 12.0 * 90.0, &format!("{faces:?}"));
            let b = got.body.exact_bounds().unwrap();
            assert!((b.min.x - x_min).abs() <= 1e-6 && (b.max.z - z_max).abs() <= 1e-6, "{faces:?}: {b:?}");
            assert!(b.min.y <= 1e-6 && b.max.y >= 100.0 - 1e-6, "{faces:?}: {b:?}");
        }
    }

    /// A rod of radius 10 on a plate with a slot 4 wide under one side of its foot: the bead goes
    /// round all but the slot, 20 (pi - asin 0.2) = 58.805 long and 18 mm2 at radius 12, 1270 mm3 (up
    /// to 15 more where its ends follow the slot's sides), and the length left is told.
    #[test]
    fn a_fillet_weld_round_a_rod_over_a_slot_stops_at_it_and_says_so() {
        let rod = solidcraft_kernel::cylinder(Vec3::new(50.0, 50.0, 10.0), Vec3::new(0.0, 0.0, 1.0), 10.0, 50.0).unwrap();
        let plate = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 100.0, 10.0)).unwrap();
        let slot = box_solid(Vec3::new(25.0, 48.0, -1.0), Vec3::new(45.0, 52.0, 11.0)).unwrap();
        let plate = solidcraft_kernel::boolean(&plate, &slot, BoolOp::Cut).unwrap().unwrap();
        let picks = vec![FilletPick::Faces([[60.0, 50.0, 35.0], [30.0, 20.0, 10.0]])];
        let mut w = weld(&rod, picks, FilletSize::Legs([6.0, 6.0]), FilletFace::Flat);
        w.others = vec![&plate];
        let got = fillet_weld(&w).unwrap();
        let v = got.body.volume_at(1e-9).unwrap();
        assert!((1269.0..=1286.0).contains(&v), "{v}");
        let told = |n: &FilletNotice| match n {
            FilletNotice::StopsAtPartEnd { length, .. } | FilletNotice::StopsAtGap { length, .. } => (length - 58.805).abs() <= 1e-2,
            _ => false,
        };
        assert_eq!(got.notices.iter().filter(|n| told(n)).count(), 1, "{:?}", got.notices);
    }

    /// A fillet weld round a rod standing on a plate, two separate parts (T289): the rod's side and
    /// the plate's top picked, the bead runs round the rod's foot; Pappus, the triangle of legs 6
    /// (area 18) round its centroid's circle at radius 17, to the fitted face's deviation.
    #[test]
    fn a_fillet_weld_round_a_rod_on_a_plate_follows_its_foot() {
        let rod = solidcraft_kernel::cylinder(Vec3::new(50.0, 50.0, 10.0), Vec3::new(0.0, 0.0, 1.0), 15.0, 50.0).unwrap();
        let plate = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 100.0, 10.0)).unwrap();
        let before = (rod.try_record().unwrap().clone(), plate.try_record().unwrap().clone());
        let mut w = weld(&rod, vec![FilletPick::Faces([[65.0, 50.0, 35.0], [30.0, 50.0, 10.0]])], FilletSize::Legs([6.0, 6.0]), FilletFace::Flat);
        w.others = vec![&plate];
        let got = fillet_weld(&w).unwrap();
        let pappus = 18.0 * std::f64::consts::TAU * 17.0;
        let v = got.body.volume_at(1e-9).unwrap();
        assert!((v - pappus).abs() <= 1e-3 * pappus, "{v} against {pappus}");
        assert!(rod.try_record().unwrap() == &before.0 && plate.try_record().unwrap() == &before.1, "a part changed");
    }

    /// A branch rod of radius `r` along `d` from the axis of a main rod of radius 20 along z, as
    /// one part, and the points picking the branch's side (40 out along its axis, beside it along
    /// y) and the main's (on its far side) (#24180 W20).
    fn branch_on_main(r: f64, d: Vec3) -> (Body, [[f64; 3]; 2]) {
        branch_of_length(r, d, 60.0)
    }

    /// [`branch_on_main`] with the branch `length` long from the main's axis, its side picked
    /// halfway between the main's surface and its end.
    fn branch_of_length(r: f64, d: Vec3, length: f64) -> (Body, [[f64; 3]; 2]) {
        let main = solidcraft_kernel::cylinder(Vec3::new(0.0, 0.0, -60.0), Vec3::new(0.0, 0.0, 1.0), 20.0, 120.0).unwrap();
        let branch = solidcraft_kernel::cylinder(Vec3::new(0.0, 0.0, 0.0), d, r, length).unwrap();
        let part = solidcraft_kernel::boolean(&main, &branch, BoolOp::Union).unwrap().unwrap();
        let on_branch = d * (0.5 * (20.0 + length)) + Vec3::new(0.0, r, 0.0);
        (part, [[on_branch.x, on_branch.y, on_branch.z], [-20.0, 0.0, -30.0]])
    }

    /// The notices of a fillet weld of throat 1.5 round [`branch_on_main`]'s joint.
    fn branch_notices(r: f64, d: Vec3) -> Vec<FilletNotice> {
        let (part, picks) = branch_on_main(r, d);
        fillet_weld(&weld(&part, vec![FilletPick::Faces(picks)], FilletSize::Throat(1.5), FilletFace::Flat)).unwrap().notices
    }

    /// Round a branch tube on a main tube (a saddle) the faces' angle changes all the way round,
    /// and the notices read the least and the greatest (#24180 W20). Square on the main, a branch
    /// half its diameter opens from 90 degrees (where the plane of the axes cuts the joint) to 120
    /// (at the sides: the normals `acos(1/2)` apart), within the fusion faces' band; its `β = d/D`
    /// of 1/2 is past the 1/3 AWS D1.1 prequalifies a fillet for, which is told.
    #[test]
    fn a_fillet_weld_round_a_square_branch_tube_is_told_its_diameters() {
        let square = branch_notices(10.0, Vec3::new(1.0, 0.0, 0.0));
        assert!(!square.iter().any(|n| matches!(n, FilletNotice::AngleOutsideStandard { .. })), "{square:?}");
        assert!(
            square.iter().any(|n| matches!(n, FilletNotice::BranchPastPrequalified { joint: 1, beta, limit, source }
                if (beta - 0.5).abs() < 1e-9 && *limit == MAX_FILLET_BETA && *source == TUBE_FILLET_BETA)),
            "{square:?}"
        );
    }

    /// W598: a throat of 3 has legs of 3 root 2 at a right angle; where the faces open to 110 degrees those leave
    /// 3 root 2 cos 55 = 2.4335. Nothing is told where they close, nor of a weld sized by its legs.
    #[test]
    fn a_throat_is_less_where_the_legs_stay_in_a_wider_corner_w598() {
        let right = std::f64::consts::FRAC_PI_2;
        let told = |size: Size, degrees: f64| thinner_along(size, BeadFace::Arc(0.0), 2, right, (degrees.to_radians(), [1.0, 2.0, 3.0]));
        let Some(FilletNotice::ThroatThinner { joint: 2, throat, asked, at }) = told(Size::Throat(3.0), 110.0) else { panic!("not told") };
        assert!((throat - 2.4335).abs() < 1e-4 && asked == 3.0 && at == [1.0, 2.0, 3.0], "{throat}");
        assert!(told(Size::Throat(3.0), 90.0).is_none() && told(Size::Throat(3.0), 70.0).is_none());
        assert!(told(Size::Legs([3.0 * std::f64::consts::SQRT_2; 2]), 110.0).is_none());
    }

    /// A branch a quarter of the main's diameter leaning 50 degrees from it: the plane of the
    /// axes cuts the joint at 50 degrees on one side (the heel) and 130 on the other (the toe),
    /// the joint's least and greatest angle, both outside the fusion faces' band and each told
    /// with its zone; `β` 1/4 is within the prequalified fillet details. Read on the joint and
    /// told as the weld tells it, not built: the bead round this joint is not certified yet.
    #[test]
    fn a_leaning_branch_tube_is_told_its_heel_and_toe() {
        let lean = 50.0_f64.to_radians();
        let (part, [p, q]) = branch_on_main(5.0, Vec3::new(lean.det_sin(), 0.0, lean.det_cos()));
        let reach = profiles::zone_tolerance().unwrap();
        let (f, g) = (part.face_within(p.into(), reach).unwrap().unwrap(), part.face_within(q.into(), reach).unwrap().unwrap());
        let beta = tube_beta(&part, f, &part, g);
        assert!(beta.is_some_and(|b| (b - 0.25).abs() < 1e-9), "{beta:?}");
        let mut angles = Vec::new();
        for edge in shared_edges(&part, f, g) {
            let run = Run { edge, faces: Some([f, g]), size: Size::Throat(1.5) };
            let angle = bead::angle(&part, edge, run.faces).unwrap();
            angles.push(JointAngle { angle, range: run_range(&part, &run, angle), joint: 1, tee: false, beta });
        }
        let w = weld(&part, vec![FilletPick::Faces([p, q])], FilletSize::Throat(1.5), FilletFace::Flat);
        let mut notices = Vec::new();
        angle_notices(&w, Size::Throat(1.5), BeadFace::Arc(0.0), &angles, &mut notices);
        let told: Vec<(f64, Option<TubeZone>)> = notices
            .iter()
            .filter_map(|n| match n {
                FilletNotice::AngleOutsideStandard { joint: 1, degrees, band, zone, .. } if *band == FILLET_CORNER_DEGREES => Some((*degrees, *zone)),
                _ => None,
            })
            .collect();
        let [(heel, Some(TubeZone::Heel)), (toe, Some(TubeZone::Toe))] = told.as_slice() else {
            panic!("{notices:?}");
        };
        assert!((heel - 50.0).abs() < 0.5 && (toe - 130.0).abs() < 0.5, "{heel} {toe}");
        assert!(!notices.iter().any(|n| matches!(n, FilletNotice::BranchPastPrequalified { .. })), "{notices:?}");
    }

    /// A branch of the main's own diameter, square on it: its faces open from 90 degrees (where
    /// the plane of the axes cuts the joint) to 180 (at the sides, where the tubes touch), past
    /// the 135 a fillet runs to (AWS D1.1:2025 Table A.1): the bead stops short of both sides,
    /// told once with the toe zone and the groove weld beyond. Every edge of the joint that
    /// opens past 135 keeps stretches inside it, and the joint keeps some of the weld. Read as
    /// the weld reads it, not built: [`a_fillet_weld_round_a_branch_of_the_mains_diameter_builds_short_of_its_sides`].
    #[test]
    fn a_fillet_weld_round_a_branch_of_the_mains_diameter_stops_at_135_degrees() {
        let (part, [p, q]) = branch_on_main(20.0, Vec3::new(1.0, 0.0, 0.0));
        let reach = profiles::zone_tolerance().unwrap();
        let (f, g) = (part.face_within(p.into(), reach).unwrap().unwrap(), part.face_within(q.into(), reach).unwrap().unwrap());
        let beta = tube_beta(&part, f, &part, g);
        assert!(beta.is_some_and(|b| (b - 1.0).abs() < 1e-9), "{beta:?}");
        let (mut runs, mut angles) = (Vec::new(), Vec::new());
        for edge in shared_edges(&part, f, g) {
            let run = Run { edge, faces: Some([f, g]), size: Size::Throat(1.5) };
            let angle = bead::angle(&part, edge, run.faces).unwrap();
            angles.push(JointAngle { angle, range: run_range(&part, &run, angle), joint: 1, tee: false, beta });
            runs.push(run);
        }
        let mut notices = Vec::new();
        let (within, _) = tube_stops(&part, &runs, &angles, BeadFace::Arc(0.0), &[], &mut notices).unwrap();
        assert!(
            matches!(notices.as_slice(), [FilletNotice::StopsPastFilletAngle { joint: 1, degrees, zone: TubeZone::Toe, source }]
                if *degrees == MAX_TUBE_FILLET_DEGREES && *source == TUBE_FILLET_STOP),
            "{notices:?}"
        );
        assert_eq!(within.len(), runs.len());
        let mut kept = 0;
        for (a, stretches) in angles.iter().zip(&within) {
            let past = a.range[1].to_degrees() > MAX_TUBE_FILLET_DEGREES + ANGLE_SLACK;
            assert_eq!(stretches.is_some(), past, "{a:?} {stretches:?}");
            for &[from, to] in stretches.iter().flatten() {
                assert!(0.0 <= from && from < to && to <= 1.0 && to - from < 1.0, "{stretches:?}");
            }
            kept += stretches.as_ref().map_or(1, Vec::len);
        }
        assert!(kept > 0, "{within:?}");
    }

    /// A fillet weld none of which lies within the 135 a fillet runs to (AWS D1.1:2025 Table
    /// A.1): on [`branch_on_main`]'s branch of the main's diameter, an edge of the joint that
    /// opens past 135 towards where the tubes touch, picked by itself, its span only on the part
    /// past 135. No fillet weld runs there: refused, naming the groove weld it needs (Table 10.6
    /// detail A), not built with nothing in it (#24180 W20).
    #[test]
    fn a_fillet_weld_only_past_135_degrees_is_refused_naming_a_groove_weld() {
        let (part, [p, q]) = branch_on_main(20.0, Vec3::new(1.0, 0.0, 0.0));
        let reach = profiles::zone_tolerance().unwrap();
        let (f, g) = (part.face_within(p.into(), reach).unwrap().unwrap(), part.face_within(q.into(), reach).unwrap().unwrap());
        let lines = part.edge_polylines(1e-3).unwrap();
        let far = solidcraft_kernel::cylinder(Vec3::new(200.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 5.0, 10.0).unwrap();
        let mut refused = 0;
        for edge in shared_edges(&part, f, g) {
            let run = Run { edge, faces: Some([f, g]), size: Size::Throat(1.5) };
            let angle = bead::angle(&part, edge, run.faces).unwrap();
            let range = run_range(&part, &run, angle);
            let a = JointAngle { angle, range, joint: 1, tee: false, beta: tube_beta(&part, f, &part, g) };
            let (within, leg_cut) = tube_stops(&part, &[run], &[a], BeadFace::Arc(0.0), &[], &mut Vec::new()).unwrap();
            assert!(!leg_cut, "edge {edge}: {within:?}");
            // the edge's one stretch within 135, and the weld's span on the rest of it
            let Some(Some([[from, to]])) = within.first().map(|w| w.as_deref().and_then(|w| <&[[f64; 2]; 1]>::try_from(w).ok().copied())) else {
                continue;
            };
            let span = if from > 0.2 {
                [0.0, from / 2.0]
            } else if to < 0.8 {
                [(to + 1.0) / 2.0, 1.0]
            } else {
                continue;
            };
            let at = lines[edge][lines[edge].len() / 2];
            let mut w = weld(&part, vec![FilletPick::Edge([at.x, at.y, at.z])], FilletSize::Throat(1.5), FilletFace::Flat);
            w.spans = vec![span];
            let e = fillet_weld(&w).unwrap_err();
            assert!(matches!(e, FilletRefusal::PastFilletAngle), "edge {edge} {range:?} {from}..{to}, span {span:?}: {e}");
            assert!(e.to_string().contains("groove weld"), "{e}");
            // the same weld with another part, far off, goes through the weld among parts: refused
            // alike, not with the kernel's words (#28999 review)
            w.others = vec![&far];
            let e = fillet_weld(&w).unwrap_err();
            assert!(matches!(e, FilletRefusal::PastFilletAngle), "among: edge {edge}, span {span:?}: {e}");
            refused += 1;
        }
        assert!(refused > 0, "no edge has a part past 135 to span");
    }

    /// [`a_fillet_weld_round_a_branch_of_the_mains_diameter_stops_at_135_degrees`] built: the bead
    /// between the stops, the tubes unchanged. The kernel builds it on the joint as two
    /// half-ellipses (solidcore's `blend_bead_section` test of a tube on a tube of its diameter),
    /// and here on this part's joint, split in five (certified since #24180 W80's first fix).
    #[test]
    fn a_fillet_weld_round_a_branch_of_the_mains_diameter_builds_short_of_its_sides() {
        let (part, picks) = branch_on_main(20.0, Vec3::new(1.0, 0.0, 0.0));
        let before = part.record().clone();
        let got = fillet_weld(&weld(&part, vec![FilletPick::Faces(picks)], FilletSize::Throat(1.5), FilletFace::Flat)).unwrap();
        assert!(got.notices.iter().any(|n| matches!(n, FilletNotice::StopsPastFilletAngle { joint: 1, .. })), "{:?}", got.notices);
        assert!(got.body.volume_at(1e-6).is_some_and(|v| v > 0.0));
        assert!(part.record() == &before, "the tubes changed");
    }

    /// A branch of half the main's diameter, square on it, ending 21.5 from the main's axis: at
    /// legs of 2 the toe up the branch reaches past its end where the plane of the axes cuts the
    /// joint (the joint there 20 from the axis, the toe 2 further at 90 degrees) and stays on it
    /// at the sides (the joint 17.3 out, 120 degrees). So the bead stops where the toe meets the
    /// end, at one angle all four times by symmetry, between 90 and 120 (the sides' zone), told
    /// once; never at 135, which this joint does not reach. Read as the weld reads it, then built.
    #[test]
    fn a_fillet_weld_round_a_short_branch_stops_where_its_leg_runs_off_it() {
        let (part, [p, q]) = branch_of_length(10.0, Vec3::new(1.0, 0.0, 0.0), 21.5);
        let reach = profiles::zone_tolerance().unwrap();
        let (f, g) = (part.face_within(p.into(), reach).unwrap().unwrap(), part.face_within(q.into(), reach).unwrap().unwrap());
        let beta = tube_beta(&part, f, &part, g);
        let (mut runs, mut angles) = (Vec::new(), Vec::new());
        for edge in shared_edges(&part, f, g) {
            let run = Run { edge, faces: Some([f, g]), size: Size::Legs([2.0, 2.0]) };
            let angle = bead::angle(&part, edge, run.faces).unwrap();
            angles.push(JointAngle { angle, range: run_range(&part, &run, angle), joint: 1, tee: false, beta });
            runs.push(run);
        }
        let mut notices = Vec::new();
        let (within, leg_cut) = tube_stops(&part, &runs, &angles, BeadFace::Arc(0.0), &[], &mut notices).unwrap();
        // a stretch a leg cuts short is never taken for one past the angle (#28999 review)
        assert!(leg_cut, "{within:?}");
        let [FilletNotice::StopsWhereLegLeavesFace { joint: 1, degrees, zone: TubeZone::Side }] = notices.as_slice() else {
            panic!("{notices:?}");
        };
        assert!(90.0 < *degrees && *degrees < 120.0, "{degrees}");
        assert!(within.iter().flatten().flatten().all(|&[from, to]| 0.0 <= from && from < to && to <= 1.0), "{within:?}");
        let before = part.record().clone();
        let got = fillet_weld(&weld(&part, vec![FilletPick::Faces([p, q])], FilletSize::Legs([2.0, 2.0]), FilletFace::Flat)).unwrap();
        assert_eq!(got.notices.iter().filter(|n| matches!(n, FilletNotice::StopsWhereLegLeavesFace { .. })).count(), 1, "{:?}", got.notices);
        assert!(got.body.volume_at(1e-6).is_some_and(|v| v > 0.0));
        assert!(part.record() == &before, "the tubes changed");
    }

    /// A fillet weld of `size` round [`branch_on_main`]'s joint (radius `r` along `d`) builds,
    /// the tubes unchanged: what the saddles the bead is not certified round yet are switched on
    /// with (#24180 W80).
    fn branch_builds(r: f64, d: Vec3, size: FilletSize) {
        let (part, picks) = branch_on_main(r, d);
        let before = part.record().clone();
        let got = fillet_weld(&weld(&part, vec![FilletPick::Faces(picks)], size, FilletFace::Flat)).unwrap();
        assert!(got.body.volume_at(1e-6).is_some_and(|v| v > 0.0));
        let unsound = got.body.validity();
        assert!(unsound.is_empty(), "{unsound:?}");
        assert!(part.record() == &before, "the tubes changed");
    }

    /// A 36 mm branch square on a 40 mm main (largest angle 154°, so stopped at 135°), throat 1.5.
    #[test]
    fn a_fillet_weld_round_a_36_mm_branch_on_40_builds() {
        branch_builds(18.0, Vec3::new(1.0, 0.0, 0.0), FilletSize::Throat(1.5));
    }

    /// A 38 mm branch square on a 40 mm main (largest angle 162°, so stopped at 135°), throat 1.5:
    /// built since its throat's legs are read where the bead is (#28999 review).
    #[test]
    fn a_fillet_weld_round_a_38_mm_branch_on_40_builds() {
        branch_builds(19.0, Vec3::new(1.0, 0.0, 0.0), FilletSize::Throat(1.5));
    }

    /// A 20 mm branch square on a 40 mm main at throat 3 (it builds at 1.5).
    #[test]
    fn a_fillet_weld_of_throat_3_round_a_20_mm_branch_on_40_builds() {
        branch_builds(10.0, Vec3::new(1.0, 0.0, 0.0), FilletSize::Throat(3.0));
    }

    /// A 20 mm branch square on a 40 mm main at legs of 4.
    #[test]
    fn a_fillet_weld_of_legs_4_round_a_20_mm_branch_on_40_builds() {
        branch_builds(10.0, Vec3::new(1.0, 0.0, 0.0), FilletSize::Legs([4.0, 4.0]));
    }

    /// A 10 mm branch on a 40 mm main leaning 50 degrees from it (heel 50°, toe 130°), throat 1.5.
    #[test]
    #[ignore = "#24180 W80: the bead round a 10 mm branch leaning 50 degrees on a 40 mm main is not certified"]
    fn a_fillet_weld_round_a_leaning_10_mm_branch_on_40_builds() {
        let lean = 50.0_f64.to_radians();
        branch_builds(5.0, Vec3::new(lean.det_sin(), 0.0, lean.det_cos()), FilletSize::Throat(1.5));
    }

    /// A branch rod of radius `r` along x from the axis of a main rod of radius 20 along z, as two
    /// parts: the main, and the branch cut back by it, so its end is the saddle. The points pick
    /// the branch's side and the main's far side (#24180 W20).
    fn branch_apart(r: f64, length: f64) -> (Body, Body, [[f64; 3]; 2]) {
        let main = solidcraft_kernel::cylinder(Vec3::new(0.0, 0.0, -60.0), Vec3::new(0.0, 0.0, 1.0), 20.0, 120.0).unwrap();
        let rod = solidcraft_kernel::cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), r, length).unwrap();
        let branch = solidcraft_kernel::boolean(&rod, &main, BoolOp::Cut).unwrap().unwrap();
        (main, branch, [[0.5 * (20.0 + length), r, 0.0], [-20.0, 0.0, -30.0]])
    }

    /// A fillet weld of `size` between [`branch_apart`]'s two parts, the branch picked first.
    fn apart_weld(r: f64, length: f64, size: FilletSize) -> (Result<Fillet>, bool) {
        let (main, branch, picks) = branch_apart(r, length);
        let before = (main.record().clone(), branch.record().clone());
        let mut w = weld(&branch, vec![FilletPick::Faces(picks)], size, FilletFace::Flat);
        w.others = vec![&main];
        let got = fillet_weld(&w);
        (got, main.record() == &before.0 && branch.record() == &before.1)
    }

    /// The stops between two separate tubes, as on one part
    /// ([`a_fillet_weld_round_a_short_branch_stops_where_its_leg_runs_off_it`]): a 20 mm branch on
    /// a 40 mm main, ending 21.5 from the main's axis, at legs of 2 stops where its toe meets the
    /// branch's end, told once, in the sides' zone; 60 long it never stops. The parts are
    /// unchanged.
    #[test]
    fn a_fillet_weld_between_a_main_tube_and_a_short_branch_stops_where_its_leg_runs_off_it() {
        let (long, same) = apart_weld(10.0, 60.0, FilletSize::Legs([2.0, 2.0]));
        let long = long.unwrap();
        assert!(same, "a part changed");
        assert!(
            !long.notices.iter().any(|n| matches!(n, FilletNotice::StopsWhereLegLeavesFace { .. } | FilletNotice::StopsPastFilletAngle { .. })),
            "{:?}",
            long.notices
        );
        let (short, same) = apart_weld(10.0, 21.5, FilletSize::Legs([2.0, 2.0]));
        assert!(same, "a part changed");
        let short = short.unwrap();
        let left: Vec<&FilletNotice> = short.notices.iter().filter(|n| matches!(n, FilletNotice::StopsWhereLegLeavesFace { .. })).collect();
        let [FilletNotice::StopsWhereLegLeavesFace { joint: 1, degrees, zone: TubeZone::Side }] = left.as_slice() else {
            panic!("{:?}", short.notices);
        };
        assert!(90.0 < *degrees && *degrees < 120.0, "{degrees}");
        assert!(short.body.volume_at(1e-6).is_some_and(|v| v > 0.0) && short.body.volume_at(1e-6) < long.body.volume_at(1e-6));
    }

    /// A 38 mm branch on a 40 mm main as two parts opens to `180° - acos(19/20)` = 161.8° at the
    /// sides, so the bead stops past 135, told once with the toe zone (solidcore-ops' test of a
    /// weld round a branch tube builds it on the kernel's own tubes).
    #[test]
    fn a_fillet_weld_between_a_main_tube_and_a_38_mm_branch_stops_at_135_degrees() {
        let (near, same) = apart_weld(19.0, 60.0, FilletSize::Legs([2.0, 2.0]));
        assert!(same, "a part changed");
        let near = near.unwrap();
        let stops: Vec<_> = near.notices.iter().filter(|n| matches!(n, FilletNotice::StopsPastFilletAngle { .. })).collect();
        assert!(
            matches!(stops.as_slice(), [FilletNotice::StopsPastFilletAngle { joint: 1, degrees, zone: TubeZone::Toe, .. }] if *degrees == MAX_TUBE_FILLET_DEGREES),
            "{:?}",
            near.notices
        );
        assert!(near.body.volume_at(1e-6).is_some_and(|v| v > 0.0));
        let unsound = near.body.validity();
        assert!(unsound.is_empty(), "{unsound:?}");
    }

    /// Between two separate tubes (#28999 review): a span along the 38 mm branch on 40 either
    /// builds, within 135, or is refused naming the groove weld, never with the kernel's own
    /// refusal. SolidCraft's tubes meet in three curves here, and a weld's spans are fractions of
    /// each alike, so every one of these spans keeps some bead within 135 on one of them.
    #[test]
    fn spans_round_two_tubes_build_or_name_the_groove_weld() {
        let (main, branch, [p, q]) = branch_apart(19.0, 60.0);
        for i in 0..10 {
            let from = f64::from(i) / 10.0;
            let mut w = weld(&branch, vec![FilletPick::Faces([p, q])], FilletSize::Legs([2.0, 2.0]), FilletFace::Flat);
            w.others = vec![&main];
            w.spans = vec![[from, from + 0.1]];
            match fillet_weld(&w) {
                Ok(_) | Err(FilletRefusal::PastFilletAngle) => {}
                Err(e) => panic!("{from}: {e}"),
            }
        }
    }

    /// A throat round a saddle takes its legs where the bead is built (#28999 review): at the
    /// middle of each edge's longest stretch within 135, not at the edge's middle, which may open
    /// past it (154 on an edge of the 36 mm branch on 40), where legs of 1.5 / cos 77 = 6.7 would
    /// be built and none is. The weld builds a sound solid, on one part (less than one with the
    /// legs of 135 all round) and between two (where the legs of the middle fail to build).
    #[test]
    fn a_throat_round_a_saddle_takes_its_legs_where_the_bead_is_built() {
        let a = 1.5;
        let (part, [p, q]) = branch_on_main(18.0, Vec3::new(1.0, 0.0, 0.0));
        let reach = profiles::zone_tolerance().unwrap();
        let (f, g) = (part.face_within(p.into(), reach).unwrap().unwrap(), part.face_within(q.into(), reach).unwrap().unwrap());
        let past = shared_edges(&part, f, g)
            .into_iter()
            .filter(|&e| bead::angle(&part, e, Some([f, g])).unwrap().to_degrees() > MAX_TUBE_FILLET_DEGREES)
            .count();
        assert!(past > 0, "no edge's middle opens past 135");
        let one = fillet_weld(&weld(&part, vec![FilletPick::Faces([p, q])], FilletSize::Throat(a), FilletFace::Flat)).unwrap();
        let unsound = one.body.validity();
        assert!(one.body.volume_at(1e-6).is_some_and(|v| v > 0.0) && unsound.is_empty(), "{unsound:?}");
        // no leg past those of 135 (`a / cos 67.5` = 3.92): less than a weld of those legs all round
        let most = a / (MAX_TUBE_FILLET_DEGREES.to_radians() / 2.0).det_cos();
        let widest = fillet_weld(&weld(&part, vec![FilletPick::Faces([p, q])], FilletSize::Legs([most; 2]), FilletFace::Flat)).unwrap();
        let (v, w) = (one.body.volume_at(1e-6).unwrap_or(f64::NAN), widest.body.volume_at(1e-6).unwrap_or(f64::NAN));
        assert!(v < w, "{v} against {w}");
        let (two, same) = apart_weld(19.0, 60.0, FilletSize::Throat(a));
        assert!(same, "a part changed");
        let two = two.unwrap();
        let unsound = two.body.validity();
        assert!(two.body.volume_at(1e-6).is_some_and(|v| v > 0.0) && unsound.is_empty(), "{unsound:?}");
    }

    /// A concave half too deep round a saddle, sized by its throat, is refused naming the half's
    /// sagitta that fits at that throat (the retry at it reuses the stretches found at the larger
    /// legs), and a weld at that sagitta builds a sound solid (#28999 review): on one part (the
    /// 36 mm branch on 40) and between two tubes (38 on 40), for a shallow and a deep half.
    #[test]
    fn a_concave_half_round_a_saddle_builds_at_the_sagitta_it_is_refused_with() {
        let fits = |w: &FilletWeld| -> f64 {
            let e = fillet_weld(w).unwrap_err().to_string();
            e.rsplit("fits is ").next().and_then(|f| f.trim().parse().ok()).unwrap_or_else(|| panic!("{e}"))
        };
        let (part, picks) = branch_on_main(18.0, Vec3::new(1.0, 0.0, 0.0));
        let (main, branch, apart) = branch_apart(19.0, 60.0);
        for depth in [0.3, 1.2] {
            let mut one = weld(&part, vec![FilletPick::Faces(picks)], FilletSize::Throat(1.5), FilletFace::Flat);
            let mut two = weld(&branch, vec![FilletPick::Faces(apart)], FilletSize::Throat(1.5), FilletFace::Flat);
            two.others = vec![&main];
            for w in [&mut one, &mut two] {
                w.second = Some(FilletFace::Concave { depth });
                let fit = fits(w);
                assert!(0.0 < fit && fit < depth, "{depth}: {fit}");
                w.second = Some(FilletFace::Concave { depth: fit });
                let built = fillet_weld(w).unwrap_or_else(|e| panic!("{depth} at {fit}: {e}"));
                let unsound = built.body.validity();
                assert!(built.body.volume_at(1e-6).is_some_and(|v| v > 0.0) && unsound.is_empty(), "{depth} at {fit}: {unsound:?}");
            }
        }
    }

    /// The kernel's refusal of stops that leave a weld nothing, on joints that open past 135,
    /// names the groove weld (#28999 review); with no stops asked, on joints within 135, or for
    /// another refusal, the kernel's own words stand.
    #[test]
    fn a_weld_its_stops_leave_nothing_names_the_groove_weld() {
        let none_left = KernelError::Failed(format!("a weld bead: no joint's {NO_STRETCH_HOLDS}"));
        let past = JointAngle { angle: 1.6, range: [1.6, 2.8], joint: 1, tee: false, beta: Some(0.95) };
        let within = JointAngle { range: [1.6, 2.0], ..past };
        assert!(matches!(among_refusal(none_left.clone(), true, &[past]), FilletRefusal::PastFilletAngle));
        assert!(matches!(among_refusal(none_left.clone(), false, &[past]), FilletRefusal::Kernel(_)));
        assert!(matches!(among_refusal(none_left, true, &[within]), FilletRefusal::Kernel(_)));
        let other = KernelError::Failed("a weld bead: something else".into());
        assert!(matches!(among_refusal(other, true, &[past]), FilletRefusal::Kernel(_)));
    }

    /// The prequalified fillet details end at `β = d/D` = 1/3 (AWS D1.1:2025 10.5.2.2): a branch
    /// of diameter 14 on 40 (0.35) is told, one of 12 (0.3) is not.
    #[test]
    fn a_branch_tube_just_past_a_third_of_the_main_is_told() {
        let past = branch_notices(7.0, Vec3::new(1.0, 0.0, 0.0));
        assert!(
            past.iter().any(|n| matches!(n, FilletNotice::BranchPastPrequalified { joint: 1, beta, .. } if (beta - 0.35).abs() < 1e-9)),
            "{past:?}"
        );
        let within = branch_notices(6.0, Vec3::new(1.0, 0.0, 0.0));
        assert!(!within.iter().any(|n| matches!(n, FilletNotice::BranchPastPrequalified { .. })), "{within:?}");
    }

    /// How far a plate leans over its base in [`leaning`] (degrees), T207's very sharp angle; its
    /// other side meets the base at 180 less it, the very open one.
    const LEAN: f64 = 20.0;

    /// Half the foot of [`leaning`]'s plate along x: 4 / sin(LEAN).
    fn half_foot() -> f64 {
        half_foot_at(LEAN)
    }

    /// Half the foot along x of a plate 8 thick leaning `lean` degrees over its base.
    fn half_foot_at(lean: f64) -> f64 {
        4.0 / lean.to_radians().det_sin()
    }

    /// A plate 8 thick leaning left at [`LEAN`] over a base 120 wide (x from -60 to 60) and 8
    /// thick, both 40 long along y; the plate's foot is cut flat on the base's top (z = 0) between
    /// x = -h and x = h ([`half_foot`]) and its top at z = 40. Its lower side meets the base at
    /// x = -h at LEAN, its upper side at x = h at 180 less LEAN. Apart: (plate, base).
    fn leaning() -> (Body, Body) {
        leaning_at(LEAN, [-60.0, 60.0])
    }

    /// [`leaning`]'s plate at `lean` degrees, its base from x = `base[0]` to `base[1]`: a T joint
    /// where the base runs past both sides of the foot, a corner joint where it ends at x = h.
    fn leaning_at(lean: f64, base: [f64; 2]) -> (Body, Body) {
        let slab = box_solid(Vec3::new(-4.0, -20.0, -30.0), Vec3::new(4.0, 20.0, 150.0)).unwrap();
        // turned about y until its axis, straight up, leans to the left (-x), `lean` above the base
        let about_y = |a: f64| solidcraft_kernel::affine::rotation([0.0; 3], [0.0, 1.0, 0.0], a).unwrap();
        let mut turn = (90.0 - lean).to_radians();
        if solidcraft_kernel::affine::apply_point(&about_y(turn), [0.0, 0.0, 1.0])[0] > 0.0 {
            turn = -turn;
        }
        let zero = Vec3::new(0.0, 0.0, 0.0);
        let leant = solidcraft_kernel::transform(&slab, zero, zero, Vec3::new(0.0, 1.0, 0.0), turn).unwrap();
        let keep = box_solid(Vec3::new(-150.0, -30.0, 0.0), Vec3::new(150.0, 30.0, 40.0)).unwrap();
        let plate = solidcraft_kernel::boolean(&leant, &keep, BoolOp::Intersect).unwrap().unwrap();
        let base = box_solid(Vec3::new(base[0], -20.0, -8.0), Vec3::new(base[1], 20.0, 0.0)).unwrap();
        (plate, base)
    }

    /// The two joints of [`leaning`]: its angle (degrees), a point on the foot's edge, a point on
    /// the plate's side 20 up from it, a point on the base 40 out from x = 0 on that side.
    fn leaning_joints() -> [(f64, [f64; 3], [f64; 3], [f64; 3]); 2] {
        let (h, (s, c)) = (half_foot(), LEAN.to_radians().det_sin_cos());
        let up = |x: f64| [x - 20.0 * c, 0.0, 20.0 * s];
        [(LEAN, [-h, 0.0, 0.0], up(-h), [-40.0, 0.0, 0.0]), (180.0 - LEAN, [h, 0.0, 0.0], up(h), [40.0, 0.0, 0.0])]
    }

    /// The largest leg a refusal as too large names.
    fn fit_named(e: &FilletRefusal) -> f64 {
        let FilletRefusal::Kernel(KernelError::TooLarge(why)) = e else {
            panic!("not refused as too large: {e:?}");
        };
        let (_, rest) = why.split_once("that fits is ").unwrap_or_else(|| panic!("names no size: {why}"));
        let number: String = rest.chars().take_while(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | '-' | '+')).collect();
        number.parse().unwrap_or_else(|_| panic!("no size in: {why}"))
    }

    /// T207: a plate leaning 20° over its base, two separate parts. Each side's bead lies in its
    /// corner, 20° on one side and 160° on the other: legs z, z give the triangle z² sin(θ) / 2,
    /// a throat a the legs a / cos(θ / 2) and the triangle a² tan(θ / 2); both build with the
    /// notice that the fusion faces are outside 60° to 120°, and, the base running past both sides
    /// of the plate's foot (a T), outside the T's preparation angle. Neither part changes.
    #[test]
    fn fillet_welds_at_20_and_160_degrees_between_parts_build_with_the_angle_notice() {
        let (plate, base) = leaning();
        let before = (plate.try_record().unwrap().clone(), base.try_record().unwrap().clone());
        for (degrees, _, side, on_base) in leaning_joints() {
            let t = degrees.to_radians();
            for (size, area) in [
                (FilletSize::Legs([6.0, 6.0]), 18.0 * t.det_sin()),
                (FilletSize::Throat(2.0), 4.0 * (t / 2.0).det_tan()),
                (FilletSize::Legs([3.0, 6.0]), 9.0 * t.det_sin()),
            ] {
                let mut w = weld(&plate, vec![FilletPick::Faces([side, on_base])], size, FilletFace::Flat);
                w.others = vec![&base];
                let got = fillet_weld(&w).unwrap_or_else(|e| panic!("{degrees}° {size:?}: {e}"));
                close(got.body.volume_at(1e-9).unwrap(), area * 40.0, &format!("{degrees}° {size:?}"));
                assert!(
                    matches!(got.notices.as_slice(), [
                        FilletNotice::AngleOutsideStandard { joint: 1, degrees: d, band, .. },
                        FilletNotice::AngleOutsidePreparation { joint: 1, degrees: e, band: t, .. },
                    ] if (d - degrees).abs() < 1e-6 && *band == FILLET_CORNER_DEGREES && (e - degrees).abs() < 1e-6 && *t == FILLET_T_DEGREES),
                    "{degrees}° {size:?}: {:?}",
                    got.notices
                );
            }
        }
        assert!(plate.try_record().unwrap() == &before.0 && base.try_record().unwrap() == &before.1, "a part changed");
    }

    /// T207: the leaning plate and its base as one part, each foot edge picked alone: the bead in
    /// the 20° and the 160° corner, with both angle notices (a T); a convex face builds too.
    #[test]
    fn fillet_welds_at_20_and_160_degrees_on_one_part_build_with_the_angle_notice() {
        let (plate, base) = leaning();
        let part = solidcraft_kernel::boolean(&plate, &base, BoolOp::Union).unwrap().unwrap();
        for (degrees, foot, _, _) in leaning_joints() {
            let got = fillet_weld(&weld(&part, vec![FilletPick::Edge(foot)], FilletSize::Legs([6.0, 6.0]), FilletFace::Flat))
                .unwrap_or_else(|e| panic!("{degrees}°: {e}"));
            close(got.body.volume_at(1e-9).unwrap(), 18.0 * degrees.to_radians().det_sin() * 40.0, &format!("{degrees}°"));
            assert!(
                matches!(
                    got.notices.as_slice(),
                    [FilletNotice::AngleOutsideStandard { joint: 1, .. }, FilletNotice::AngleOutsidePreparation { joint: 1, .. }]
                ),
                "{degrees}°: {:?}",
                got.notices
            );
            let convex = fillet_weld(&weld(&part, vec![FilletPick::Edge(foot)], FilletSize::Legs([6.0, 6.0]), FilletFace::Convex { height: 0.5 }))
                .unwrap_or_else(|e| panic!("{degrees}° convex: {e}"));
            assert!(convex.body.volume_at(1e-9).unwrap() > 0.0, "{degrees}° convex");
        }
    }

    /// T207: legs past the base's edge (60 - h of room on each side) at 20° and at 160° are
    /// refused naming the leg that fits, which is no more than that room; a retry at it builds.
    #[test]
    fn fillet_welds_at_20_and_160_degrees_too_large_are_refused_with_the_leg_that_fits() {
        let (plate, base) = leaning();
        let room = 60.0 - half_foot();
        for (degrees, _, side, on_base) in leaning_joints() {
            let mut w = weld(&plate, vec![FilletPick::Faces([side, on_base])], FilletSize::Legs([55.0, 55.0]), FilletFace::Flat);
            w.others = vec![&base];
            let fit = fit_named(&fillet_weld(&w).map(|_| ()).unwrap_err());
            assert!(fit > 0.0 && fit <= room + 0.01, "{degrees}°: fits {fit}, room {room}");
            w.size = FilletSize::Legs([fit, fit]);
            let got = fillet_weld(&w).unwrap_or_else(|e| panic!("{degrees}° at the fit {fit}: {e}"));
            close(got.body.volume_at(1e-9).unwrap(), 0.5 * fit * fit * degrees.to_radians().det_sin() * 40.0, &format!("{degrees}° at the fit"));
        }
    }

    /// T207 with T216's motion: the leaning plate and its base turned 37° about (1, 2, 3), moved,
    /// and read back from their records as a saved document holds them, welded on both sides (20°
    /// and 160°) by a throat, give the weld here moved, with the same angle notices.
    #[test]
    fn fillet_welds_at_20_and_160_degrees_follow_parts_turned_and_read_back() {
        use crate::weld_motion_tests::{at, moved_read_back, same_moved};
        let build = |there: bool| -> (Vec<Body>, Vec<FilletNotice>) {
            let (plate, base) = leaning();
            let (plate, base) = if there { (moved_read_back(&plate), moved_read_back(&base)) } else { (plate, base) };
            let picks = leaning_joints().iter().map(|&(_, _, side, on_base)| FilletPick::Faces([at(side, there), at(on_base, there)])).collect();
            let mut w = weld(&plate, picks, FilletSize::Throat(2.0), FilletFace::Flat);
            w.others = vec![&base];
            let got = fillet_weld(&w).unwrap_or_else(|e| panic!("there {there}: {e}"));
            (vec![got.body], got.notices)
        };
        let (here, told_here) = build(false);
        let (there, told_there) = build(true);
        same_moved(&here, &there, "fillet at 20° and 160°");
        let joints = |told: &[FilletNotice]| -> Vec<usize> {
            told.iter().filter_map(|n| if let FilletNotice::AngleOutsideStandard { joint, .. } = n { Some(*joint) } else { None }).collect()
        };
        assert_eq!(joints(&told_here), vec![1, 2], "{told_here:?}");
        assert_eq!(joints(&told_there), vec![1, 2], "{told_there:?}");
    }

    /// The fusion faces' band holds its ends: 60° and 120° are within, a hair past them outside;
    /// the right-angled tee gives no angle notice (the tests above).
    #[test]
    fn the_fusion_faces_band_holds_60_and_120_degrees() {
        let part = tee();
        let w = weld(&part, vec![FilletPick::Edge([45.0, 50.0, 10.0])], FilletSize::Legs([6.0, 6.0]), FilletFace::Flat);
        for (degrees, told) in [(60.0, false), (120.0, false), (59.9, true), (120.1, true), (90.0, false)] {
            let mut notices = Vec::new();
            let angle = f64::to_radians(degrees);
            let joint = JointAngle { angle, range: [angle; 2], joint: 1, tee: false, beta: None };
            angle_notices(&w, Size::Legs([6.0, 6.0]), BeadFace::Arc(0.0), &[joint, joint], &mut notices);
            assert_eq!(notices.len(), usize::from(told), "{degrees}°: {notices:?}");
        }
    }

    /// A joint split into several edges is told its own least and greatest angle, over all of
    /// them: wholly over the band ([125°, 128°] and [122°, 130°]) it is told 130°, the greatest,
    /// once; wholly under ([55°, 58°] and [50°, 59°]) 50°, the least, once (#24180 W20).
    #[test]
    fn a_joint_of_several_edges_is_told_its_own_extreme_angles() {
        let part = tee();
        let w = weld(&part, vec![FilletPick::Edge([45.0, 50.0, 10.0])], FilletSize::Legs([6.0, 6.0]), FilletFace::Flat);
        for (ranges, want) in [([[125.0, 128.0], [122.0, 130.0]], 130.0), ([[55.0, 58.0], [50.0, 59.0]], 50.0)] {
            let angles = ranges.map(|[a, b]: [f64; 2]| JointAngle {
                angle: a.to_radians(),
                range: [a.to_radians(), b.to_radians()],
                joint: 1,
                tee: false,
                beta: None,
            });
            let mut notices = Vec::new();
            angle_notices(&w, Size::Legs([6.0, 6.0]), BeadFace::Arc(0.0), &angles, &mut notices);
            let [FilletNotice::AngleOutsideStandard { joint: 1, degrees, .. }] = notices.as_slice() else {
                panic!("{ranges:?}: {notices:?}");
            };
            assert!((degrees - want).abs() < 1e-9, "{ranges:?}: {degrees}");
        }
    }

    /// W230: the fusion faces' band and the least throat are cited from both editions of EN 1993-1-8.
    #[test]
    fn the_fillet_sources_name_both_editions_w230() {
        for (source, clauses) in [(FUSION_FACES, ["4.3.2.1", "6.3.2.1"]), (MIN_THROAT, ["4.5.2(2)", "6.5.2(2)"])] {
            let named = ["EN 1993-1-8:2005 ", "EN 1993-1-8:2024 "]
                .iter()
                .zip(clauses)
                .all(|(edition, clause)| source.contains(&format!("{edition}{clause}")));
            assert!(named, "{source}");
        }
    }

    /// T207 (7 Dec): a T joint's preparation band holds its ends: 70° and 100° are within, 69.9°
    /// and 100.1° outside (told once per joint); a corner joint at the same angles is never told it.
    #[test]
    fn the_tee_preparation_band_holds_70_and_100_degrees() {
        let part = tee();
        let w = weld(&part, vec![FilletPick::Edge([45.0, 50.0, 10.0])], FilletSize::Legs([6.0, 6.0]), FilletFace::Flat);
        for (degrees, told) in [(70.0, false), (100.0, false), (69.9, true), (100.1, true), (90.0, false)] {
            for tee in [true, false] {
                let mut notices = Vec::new();
                let angle = f64::to_radians(degrees);
                let joint = JointAngle { angle, range: [angle; 2], joint: 1, tee, beta: None };
                angle_notices(&w, Size::Legs([6.0, 6.0]), BeadFace::Arc(0.0), &[joint, joint], &mut notices);
                let preparation = notices.iter().filter(|n| matches!(n, FilletNotice::AngleOutsidePreparation { .. })).count();
                assert_eq!(preparation, usize::from(told && tee), "{degrees}° tee {tee}: {notices:?}");
                assert!(!notices.iter().any(|n| matches!(n, FilletNotice::AngleOutsideStandard { .. })), "{degrees}°: {notices:?}");
            }
        }
    }

    /// T207 (7 Dec): a plate leaning over its base, two separate parts, welded on its sharp side.
    /// A T (the base runs past both sides of the foot) at 65° is told it is outside the T's
    /// preparation angle (70° to 100°) but not the fusion faces' band (60° to 120°); the same 65° as
    /// a corner joint (the base ends at the plate's far side) is told neither; a T at 50° is told
    /// both. Each builds its triangle.
    #[test]
    fn a_tee_and_a_corner_at_65_and_50_degrees_are_told_their_own_bands() {
        for (lean, corner, want) in [(65.0, false, vec!["preparation"]), (65.0, true, vec![]), (50.0, false, vec!["fusion faces", "preparation"])] {
            let h = half_foot_at(lean);
            let (plate, base) = leaning_at(lean, [-60.0, if corner { h } else { 60.0 }]);
            let (s, c) = f64::to_radians(lean).det_sin_cos();
            let side = [-h - 20.0 * c, 0.0, 20.0 * s];
            let mut w = weld(&plate, vec![FilletPick::Faces([side, [-40.0, 0.0, 0.0]])], FilletSize::Legs([6.0, 6.0]), FilletFace::Flat);
            w.others = vec![&base];
            let what = format!("{lean}° corner {corner}");
            let got = fillet_weld(&w).unwrap_or_else(|e| panic!("{what}: {e}"));
            close(got.body.volume_at(1e-9).unwrap(), 18.0 * f64::to_radians(lean).det_sin() * 40.0, &what);
            let told: Vec<&str> = got
                .notices
                .iter()
                .map(|n| match n {
                    FilletNotice::AngleOutsideStandard { joint: 1, band, .. } if *band == FILLET_CORNER_DEGREES => "fusion faces",
                    FilletNotice::AngleOutsidePreparation { joint: 1, band, source, .. } if *band == FILLET_T_DEGREES && *source == T_PREPARATION => {
                        "preparation"
                    }
                    _ => "other",
                })
                .collect();
            assert_eq!(told, want, "{what}: {:?}", got.notices);
        }
    }

    /// AWS D1.1's convexity bands by face width W, in its metric values: 2 mm up to and at 8 mm, 3 mm
    /// past it and under 25 mm, 5 mm from 25 mm on. A face exactly 25 mm wide is in the
    /// widest band (W >= 1 in), one just under it in the middle band.
    #[test]
    fn the_aws_convexity_bands_change_just_past_8_mm_and_at_25_mm() {
        let aws = |w: f64| convexity_limit(Family::Aws, Level::C, w).0;
        for (w, want) in [(8.0, 2.0), (8.001, 3.0), (24.999, 3.0), (25.0, 5.0), (40.0, 5.0)] {
            let got = aws(w);
            assert!((got - want).abs() < 1e-12, "W {w}: {got}, want {want}");
        }
        // ISO 10042 row 1.12: 1.5 mm + k b (C 0.15, D 0.3), named in the notice
        let (limit, source) = convexity_limit(Family::IsoAluminium, Level::C, 10.0);
        assert!((limit - 3.0).abs() < 1e-12 && source.starts_with("ISO 10042"), "{limit} {source}");
        assert!((convexity_limit(Family::IsoAluminium, Level::D, 10.0).0 - 4.5).abs() < 1e-12);
    }

    /// W23 (#29353): a convex half is held to the limit of the face the kernel builds. Sized by a
    /// 3.9 mm throat at 90 degrees, a concave second half's dip of 0.8 grows the legs to about 6.17, so
    /// the face is about 8.73 wide, past AWS's 8 mm band: 2.05 is within its 3 mm limit. With a
    /// flat second half the face is 7.8 wide (the symmetric width, unchanged): limit 2, told.
    #[test]
    fn a_convex_half_is_held_to_the_width_a_concave_half_builds() {
        let part = tee();
        let mut w = weld(&part, vec![FilletPick::Edge([45.0, 50.0, 10.0])], FilletSize::Throat(3.9), FilletFace::Flat);
        w.family = Family::Aws;
        let right = std::f64::consts::FRAC_PI_2;
        let joint = JointAngle { angle: right, range: [right; 2], joint: 1, tee: false, beta: None };
        let told = |face: BeadFace| {
            let mut notices = Vec::new();
            angle_notices(&w, Size::Throat(3.9), face, &[joint], &mut notices);
            notices
        };
        assert!(told(BeadFace::Halves([2.05, -0.8])).is_empty(), "the face built is past 8 mm");
        assert!(
            matches!(told(BeadFace::Halves([2.05, 0.0])).as_slice(), [FilletNotice::ConvexityPastStandard { half: Some(1), limit, .. }] if (limit - 2.0).abs() < 1e-12),
            "{:?}",
            told(BeadFace::Halves([2.05, 0.0]))
        );
        // one arc keeps the width it always had, bit for bit
        assert_eq!(built_width(Size::Throat(3.9), BeadFace::Arc(-0.5), joint.angle).to_bits(), face_width(Size::Throat(3.9), joint.angle).to_bits());
    }

    /// A web `web` thick and 40 high standing on the middle of a base `base` thick, 100 by 100,
    /// as one part: its left foot edge at x = 50 - web / 2, z = base.
    fn tee_of(web: f64, base: f64) -> (Body, FilletPick) {
        let b = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 100.0, base)).unwrap();
        let w = box_solid(Vec3::new(50.0 - web / 2.0, 0.0, base), Vec3::new(50.0 + web / 2.0, 100.0, base + 40.0)).unwrap();
        let part = solidcraft_kernel::boolean(&b, &w, BoolOp::Union).unwrap().unwrap();
        (part, FilletPick::Edge([50.0 - web / 2.0, 50.0, base]))
    }

    /// ISO documents: a throat under EN 1993-1-8:2005 4.5.2(2)'s and 2024 6.5.2(2)'s 3 mm builds with the notice; 3 mm
    /// itself is silent, and so is a throat 2 on parts 3 thick (EN 1993-1-8 starts at 4 mm, 4.1(1)).
    /// Unequal legs 3 and 6 at 90° have the throat 18 / sqrt 45 = 2.68. Faces outside 60° to 120°
    /// are not told it (the 20° and 160° tests above: their notices are the angle's only).
    #[test]
    fn a_throat_under_3_mm_is_told_on_parts_4_mm_and_over() {
        let (part, edge) = tee_of(10.0, 10.0);
        let throat = |size| fillet_weld(&weld(&part, vec![edge], size, FilletFace::Flat)).unwrap().notices;
        assert!(
            matches!(throat(FilletSize::Throat(2.5)).as_slice(), [FilletNotice::ThroatUnderMinimum { joint: 1, throat, minimum, source }]
                if (throat - 2.5).abs() < 1e-12 && *minimum == MIN_THROAT_MM && *source == MIN_THROAT),
            "{:?}",
            throat(FilletSize::Throat(2.5))
        );
        assert!(throat(FilletSize::Throat(3.0)).is_empty(), "{:?}", throat(FilletSize::Throat(3.0)));
        let unequal = throat(FilletSize::Legs([3.0, 6.0]));
        assert!(
            matches!(unequal.as_slice(), [FilletNotice::ThroatUnderMinimum { throat, .. }] if (throat - 18.0 / 45.0_f64.sqrt()).abs() < 1e-9),
            "{unequal:?}"
        );
        let (thin, edge) = tee_of(3.0, 3.0);
        let got = fillet_weld(&weld(&thin, vec![edge], FilletSize::Throat(2.0), FilletFace::Flat)).unwrap();
        assert!(got.notices.is_empty(), "{:?}", got.notices);
    }

    /// ISO 10042 (aluminium) welds: EN 1993-1-8's 3 mm least throat is a steel rule, so a 2.5 mm
    /// throat on parts 10 thick builds with no notice.
    #[test]
    fn an_iso_10042_throat_under_3_mm_is_not_told() {
        let (part, edge) = tee_of(10.0, 10.0);
        let mut w = weld(&part, vec![edge], FilletSize::Throat(2.5), FilletFace::Flat);
        w.family = Family::IsoAluminium;
        let got = fillet_weld(&w).unwrap().notices;
        assert!(got.is_empty(), "{got:?}");
    }

    /// AWS documents, D1.1:2025 Table 7.7 by the thicker part: a web and base 10 thick ask 5 mm
    /// legs (4 told, 5 silent); a web 4 thick on a base 25 thick asks 8 mm, but no more than the
    /// thinner part, so 4 (3.9 told, 4 silent). The thicknesses are read on the exact faces.
    #[test]
    fn an_aws_fillet_under_table_7_7_s_minimum_is_told() {
        for (web, base, legs, want) in
            [(10.0, 10.0, 4.0, Some((5.0, 10.0))), (10.0, 10.0, 5.0, None), (4.0, 25.0, 3.9, Some((4.0, 25.0))), (4.0, 25.0, 4.0, None)]
        {
            let (part, edge) = tee_of(web, base);
            let mut w = weld(&part, vec![edge], FilletSize::Legs([legs, legs]), FilletFace::Flat);
            w.family = Family::Aws;
            let got = fillet_weld(&w).unwrap().notices;
            let what = format!("web {web} base {base} legs {legs}: {got:?}");
            match want {
                Some((minimum, thicker)) => assert!(
                    matches!(got.as_slice(), [FilletNotice::LegUnderMinimum { joint: 1, leg, minimum: m, thickness, source }]
                        if (leg - legs).abs() < 1e-12 && (m - minimum).abs() < 1e-6 && (thickness - thicker).abs() < 1e-6 && *source == AWS_MIN_SIZE),
                    "{what}"
                ),
                None => assert!(got.is_empty(), "{what}"),
            }
        }
        for (t, want) in [(6.0, 3.0), (6.001, 5.0), (12.0, 5.0), (20.0, 6.0), (20.001, 8.0)] {
            let got = aws_min_leg(Family::Aws, t);
            assert!((got - want).abs() < 1e-12, "{t}: {got}");
        }
        // the inch column, in inches: a plate of 1/4 takes 1/8, where 6.35 mm is past the metric 6
        for (t, want) in [(0.25, 0.125), (0.251, 0.1875), (0.5, 0.1875), (0.75, 0.25), (1.0, 0.3125)] {
            let got = aws_min_leg(Family::AwsInch, t * 25.4) / 25.4;
            assert!((got - want).abs() < 1e-12, "{t} in: {got}");
        }
    }

    /// AWS documents, D1.1:2025 4.5.2.9: a lap joint, a top plate 10 thick lying on a bottom plate
    /// as two parts, welded along the top plate's end. Legs 9 run up its end past 10 - 2 = 8:
    /// told, naming the top plate's thickness; legs 8 are silent. The bottom plate's face is no
    /// edge. Under 6 mm the plate's own thickness is the limit.
    #[test]
    fn an_aws_fillet_along_a_plate_s_edge_past_4_5_2_9_is_told() {
        let bottom = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 100.0, 10.0)).unwrap();
        let top = box_solid(Vec3::new(50.0, 0.0, 10.0), Vec3::new(150.0, 100.0, 20.0)).unwrap();
        let picks = vec![FilletPick::Faces([[50.0, 50.0, 15.0], [30.0, 50.0, 10.0]])];
        for (legs, told) in [(9.0, true), (8.0, false)] {
            let mut w = weld(&top, picks.clone(), FilletSize::Legs([legs, legs]), FilletFace::Flat);
            w.others = vec![&bottom];
            w.family = Family::Aws;
            let got = fillet_weld(&w).unwrap().notices;
            if told {
                assert!(
                    matches!(got.as_slice(), [FilletNotice::LegPastEdge { joint: 1, leg, limit, thickness, source }]
                        if (leg - legs).abs() < 1e-12 && (limit - 8.0).abs() < 1e-6 && (thickness - 10.0).abs() < 1e-6 && *source == AWS_EDGE),
                    "legs {legs}: {got:?}"
                );
            } else {
                assert!(got.is_empty(), "legs {legs}: {got:?}");
            }
        }
        for (t, want) in [(5.0, 5.0), (5.999, 5.999), (6.0, 4.0), (10.0, 8.0)] {
            let got = aws_edge_leg(Family::Aws, t);
            assert!((got - want).abs() < 1e-9, "{t}: {got}");
        }
        for (t, want) in [(0.24, 0.24), (0.25, 0.1875), (0.5, 0.4375)] {
            let got = aws_edge_leg(Family::AwsInch, t * 25.4) / 25.4;
            assert!((got - want).abs() < 1e-9, "{t} in: {got}");
        }
    }

    /// The throat notices of `got`, as (joint, throat).
    fn throats_told(got: &[FilletNotice]) -> Vec<(usize, f64)> {
        got.iter()
            .filter_map(|n| if let FilletNotice::ThroatUnderMinimum { joint, throat, .. } = n { Some((*joint, *throat)) } else { None })
            .collect()
    }

    /// #28032 review: the size notices read the plates where the parts really meet. A web 10 thick
    /// on a base 10 thick that starts at y = 80, so the web's foot meets it only along y = 80 to
    /// 100 (the middle of the web's whole edge, y = 50, is off the base): a throat 2.5 is told.
    #[test]
    fn a_throat_under_3_mm_is_told_where_one_part_ends_before_the_other_s_edge() {
        let web = box_solid(Vec3::new(45.0, 0.0, 10.0), Vec3::new(55.0, 100.0, 60.0)).unwrap();
        let base = box_solid(Vec3::new(0.0, 80.0, 0.0), Vec3::new(100.0, 180.0, 10.0)).unwrap();
        let mut w = weld(&web, vec![FilletPick::Faces([[45.0, 90.0, 30.0], [30.0, 90.0, 10.0]])], FilletSize::Throat(2.5), FilletFace::Flat);
        w.others = vec![&base];
        let got = fillet_weld(&w).unwrap().notices;
        assert!(matches!(throats_told(&got).as_slice(), [(1, t)] if (t - 2.5).abs() < 1e-12), "{got:?}");
    }

    /// #28032 review: a plate 8 thick leaning 60° on a base 8 thick, welded on its 120° side by a
    /// throat 2 (legs 4). The ray square into the plate half a leg up from the joint leaves by the
    /// plate's cut foot (3.46 in), not its far side; the read goes further up, finds 8, and the
    /// throat is told (a plate read as 3.46 would keep it back).
    #[test]
    fn a_leaning_plate_s_thickness_is_read_past_its_cut_foot() {
        let lean: f64 = 60.0;
        let (plate, base) = leaning_at(lean, [-60.0, 60.0]);
        let (h, (s, c)) = (half_foot_at(lean), lean.to_radians().det_sin_cos());
        let side = [h - 20.0 * c, 0.0, 20.0 * s];
        let mut w = weld(&plate, vec![FilletPick::Faces([side, [40.0, 0.0, 0.0]])], FilletSize::Throat(2.0), FilletFace::Flat);
        w.others = vec![&base];
        let got = fillet_weld(&w).unwrap().notices;
        assert!(matches!(throats_told(&got).as_slice(), [(1, t)] if (t - 2.0).abs() < 1e-12), "{got:?}");
    }

    /// #28032 review: a concave face's dip counts, as the kernel builds the bead. ISO: legs 4.5 at
    /// 90° on 10 mm parts, concave 0.5, have the throat 4.5 / sqrt 2 - 0.5 = 2.68 (flat: 3.18):
    /// told. AWS: a throat 3.2, concave 0.5, builds legs (3.2 + 0.5) sqrt 2 = 5.23 (flat: 4.53),
    /// past Table 7.7's 5 for 10 mm: silent.
    #[test]
    fn a_concave_fillet_s_dip_counts_in_its_size_notices() {
        let (part, edge) = tee_of(10.0, 10.0);
        let concave = FilletFace::Concave { depth: 0.5 };
        let iso = fillet_weld(&weld(&part, vec![edge], FilletSize::Legs([4.5, 4.5]), concave)).unwrap().notices;
        let want = 4.5 / 2.0_f64.sqrt() - 0.5;
        assert!(matches!(throats_told(&iso).as_slice(), [(1, t)] if (t - want).abs() < 1e-6), "{iso:?}");
        let mut w = weld(&part, vec![edge], FilletSize::Throat(3.2), concave);
        w.family = Family::Aws;
        let aws = fillet_weld(&w).unwrap().notices;
        assert!(!aws.iter().any(|n| matches!(n, FilletNotice::LegUnderMinimum { .. })), "{aws:?}");
        let flat = fillet_weld(&weld(&part, vec![edge], FilletSize::Legs([4.5, 4.5]), FilletFace::Flat)).unwrap().notices;
        assert!(throats_told(&flat).is_empty(), "{flat:?}");
    }

    /// A 20 mm branch tube from the axis of a 40 mm main tube along x, as one part, the branch
    /// turned `turn` degrees about its own axis first (its seam elsewhere, the same tubes), and
    /// points picking the branch's side and the main's far side.
    fn tube_branch(turn: f64) -> (Body, [[f64; 3]; 2]) {
        let (o, x) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0));
        let main = solidcraft_kernel::cylinder(Vec3::new(0.0, 0.0, -60.0), Vec3::new(0.0, 0.0, 1.0), 20.0, 120.0).unwrap();
        let branch = solidcraft_kernel::cylinder(o, x, 10.0, 60.0).unwrap();
        let branch = solidcraft_kernel::transform(&branch, o, o, x, turn.to_radians()).unwrap();
        let part = solidcraft_kernel::boolean(&main, &branch, BoolOp::Union).unwrap().unwrap();
        (part, [[40.0, 10.0, 0.0], [-20.0, 0.0, -30.0]])
    }

    /// #24180 W80: round a 20 mm branch on a 40 mm main a fillet weld of constant legs builds at
    /// the sizes whose feet cross a tube's seam: 2.5 and 4 as the branch is made, 3 and 4 with
    /// it turned 90 degrees. Before, a foot just past the seam did not converge, so the weld
    /// failed at those sizes and built at the ones between.
    #[test]
    fn a_fillet_weld_round_a_branch_tube_builds_where_its_feet_cross_a_seam() {
        for (turn, legs) in [(0.0, 2.5), (0.0, 4.0), (90.0, 3.0), (90.0, 4.0)] {
            let (part, picks) = tube_branch(turn);
            let before = part.try_record().unwrap().clone();
            let got = fillet_weld(&weld(&part, vec![FilletPick::Faces(picks)], FilletSize::Legs([legs, legs]), FilletFace::Flat))
                .unwrap_or_else(|e| panic!("turned {turn}, legs {legs}: {e}"));
            assert!(got.body.volume_at(1e-6).is_some_and(|v| v > 0.0), "turned {turn}, legs {legs}");
            assert!(part.try_record().unwrap() == &before, "the tubes changed");
        }
    }

    /// The joint, built throat and size of each [`FilletNotice::ConcavityPastStandard`] in `got`, and
    /// its source.
    fn concavities_told(got: &[FilletNotice]) -> Vec<(usize, f64, f64, &'static str)> {
        got.iter()
            .filter_map(|n| match *n {
                FilletNotice::ConcavityPastStandard { joint, throat, size, source } => Some((joint, throat, size, source)),
                _ => None,
            })
            .collect()
    }

    /// The Concavity band's source for `family`, as the notice names it.
    fn concavity_source(family: Family) -> &'static str {
        let band = crate::weld_tolerance::tolerance(
            family,
            crate::weld_tolerance::Joint::Fillet,
            crate::weld_tolerance::Deviation::Concavity,
            crate::weld_tolerance::Sizes::default(),
            Level::C,
        );
        band.map(|b| b.source).unwrap_or_default()
    }

    /// #24180 W21: a concave face whose legs are given takes the throat below the legs' own (ISO
    /// 5817 1.20, ISO 10042 1.13, AWS D1.1 Table 8.1): legs 4.5 at 90°, concave 0.5, build the
    /// throat 4.5 / sqrt 2 - 0.5 = 2.68 under the size 3.18, told once with the band's source in
    /// each family. A throat given keeps itself (the dip goes on the legs), and a dip within the
    /// band's accuracy (0.1), a flat face or a convex one (0.5 proud) is silent. A face in two
    /// halves is told when a half dips (concave beside flat), not when neither does (flat beside
    /// convex). Never a refusal: the weld builds.
    #[test]
    fn a_concave_face_that_takes_the_throat_below_the_size_is_told() {
        let (part, edge) = tee_of(10.0, 10.0);
        let concave = FilletFace::Concave { depth: 0.5 };
        let (want_throat, want_size) = (4.5 / 2.0_f64.sqrt() - 0.5, 4.5 / 2.0_f64.sqrt());
        for family in [Family::Iso, Family::IsoAluminium, Family::Aws] {
            let mut w = weld(&part, vec![edge], FilletSize::Legs([4.5, 4.5]), concave);
            w.family = family;
            let got = fillet_weld(&w).unwrap().notices;
            let source = concavity_source(family);
            // the standards only: the reason is in the notice's translated words
            assert!(!source.is_empty() && !source.contains("imperfection"), "{source}");
            assert!(
                matches!(concavities_told(&got).as_slice(), [(1, t, s, src)]
                    if (t - want_throat).abs() < 1e-6 && (s - want_size).abs() < 1e-6 && *src == source),
                "{family:?}: {got:?}"
            );
        }
        // the user's own band (Q135): 0.6 takes in the 0.5 the dip costs, 0.4 does not
        let mut own = weld(&part, vec![edge], FilletSize::Legs([4.5, 4.5]), concave);
        own.concavity = Some(0.6);
        let wide = fillet_weld(&own).unwrap().notices;
        assert!(concavities_told(&wide).is_empty(), "{wide:?}");
        own.concavity = Some(0.4);
        let narrow = fillet_weld(&own).unwrap().notices;
        assert_eq!(concavities_told(&narrow).len(), 1, "{narrow:?}");
        let throat = fillet_weld(&weld(&part, vec![edge], FilletSize::Throat(3.2), concave)).unwrap().notices;
        assert!(concavities_told(&throat).is_empty(), "{throat:?}");
        let shallow = FilletFace::Concave { depth: 0.05 };
        let within = fillet_weld(&weld(&part, vec![edge], FilletSize::Legs([4.5, 4.5]), shallow)).unwrap().notices;
        assert!(concavities_told(&within).is_empty(), "{within:?}");
        let flat = fillet_weld(&weld(&part, vec![edge], FilletSize::Legs([4.5, 4.5]), FilletFace::Flat)).unwrap().notices;
        assert!(concavities_told(&flat).is_empty(), "{flat:?}");
        let convex = FilletFace::Convex { height: 0.5 };
        let proud = fillet_weld(&weld(&part, vec![edge], FilletSize::Legs([4.5, 4.5]), convex)).unwrap().notices;
        assert!(concavities_told(&proud).is_empty(), "{proud:?}");
        // one half concave, the other flat: the half's dip takes the throat below the size too
        let mut halves = weld(&part, vec![edge], FilletSize::Legs([4.5, 4.5]), concave);
        halves.second = Some(FilletFace::Flat);
        let half = fillet_weld(&halves).unwrap().notices;
        assert!(matches!(concavities_told(&half).as_slice(), [(1, t, s, _)] if *t < *s - 0.1 && (s - want_size).abs() < 1e-6), "{half:?}");
        halves.second = Some(convex);
        halves.face = FilletFace::Flat;
        let no_dip = fillet_weld(&halves).unwrap().notices;
        assert!(concavities_told(&no_dip).is_empty(), "{no_dip:?}");
    }
}
