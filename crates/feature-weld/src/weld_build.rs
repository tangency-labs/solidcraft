//! Every weld type built from its saved settings (T293, #15130): one entry point, [`build_weld`],
//! reads a weld's settings (its type, picks and sizes, [`WeldSettings`]) and the parts its picks
//! name, hands them to that type's builder and gives back the weld's bodies and what the user is
//! told, or the builder's refusal (which names the size that fits where the builder finds one).
//! Nothing else dispatches on the weld type: the app's `weld.create` and a weld rebuilt after its
//! parts changed both come here.
//!
//! The record's types are fillet, butt, edge, plug, spot, seam, stud, surfacing and tack. The ISO
//! 4063 process picks among the welds a spot or a seam can be: none or 2x a resistance weld, 23 a
//! projection weld, 1x (arc), 51 (electron beam) and 52 (laser) a fusion weld, tapered for the
//! beams and straight for arc (Q132–Q134); a fusion seam on a skin over a web is a stake weld.
//! Passes are shown on straight grooves; on other welds the weld builds with
//! [`WeldNotice::PassesNotShown`].
//!
//! How each type reads its picks (an edge or face pick names its part, the part's record index
//! and the point picked; a fixed point names none):
//!
//! | Type      | Picks                                                                                    |
//! |-----------|------------------------------------------------------------------------------------------|
//! | fillet    | `line`: edge picks, or face picks in pairs (the first leg's face first); the parts named   |
//! | butt      | `groove`: faces or edges of the two plates, any order (a plate's top face alone: its groove face is found); `area`: a plate's arrow-side faces where they are not found (several on a bent part); `backing`: the strip's face; a flare groove (`flare_bevel`, `flare_v`): `groove`, a face pick on the round and one on the plate or the other round, on the side welded |
//! | spot      | `point`: a face pick per spot on the top sheet, or fixed points on it; `area`: the other sheets, else they are found under the place |
//! | seam      | `line`: face picks on the picked sheet, the path's corners in order; `area`: the other sheets |
//! | plug      | `hole`: the hole's wall in the top part; `area`: the part below, else it is found under the hole |
//! | tack      | `line` / `area`: faces of the two parts (the joint is found between them); `point`: fixed points (points mode) |
//! | edge      | `area` / `line`: faces of the two plates (the flush joint is found between them)          |
//!
//! A butt or edge weld whose two picks are the tops of a tab through a slot, flush with the plate
//! (T264), runs all round the slot ([`crate::weld_tab_slot`]): the butt weld fills the clearance
//! through the plate (with none, a flat mark round the tab), the edge weld caps it on top.
//! | surfacing | `area`: face picks on the one part surfaced                                              |
//! | stud      | `ring`: the stud's foot edge or side face (none: a stud of size `d` at the point); `point` / `area`: the face it stands on |

use solidcraft_kernel::bead::End;
use solidcraft_kernel::{Body, Contour, FillOptions, KernelError};

use crate::up_to;
use crate::weld::{WeldPick, WeldRecord, WeldSettings};
use crate::weld_edge::{EdgeAsked, EdgeCorner, EdgeEnd, EdgeFace, EdgeNotice, EdgeRefusal, EdgeSide, edge_weld_found_as};
use crate::weld_fillet::{Fillet, FilletFace, FilletNotice, FilletPick, FilletSize, FilletWeld, Row, TubeZone, fillet_weld};
use crate::weld_fillet_apart::{fillet_weld_between, fillet_weld_between_joints};
use crate::weld_flare::{FlareRefusal, rod_on_plate, rounds_side_by_side};
use crate::weld_fusion::{FusionRefusal, FusionShape, FusionWeld, fusion_seam_site, fusion_weld};
use crate::weld_groove::{Backing, GroovePick, GrooveRefusal, MARK_HEIGHT, NoGroove, WeldNote, groove_weld_on_backing, groove_weld_to_part_end};
use crate::weld_groove_bent::{BentPick, BentRefusal, bent_groove_weld};
use crate::weld_groove_revolved::{RevolvedRefusal, revolved_groove_weld};
use crate::weld_joints::{DEFAULT_REACH_MM, FoundJoint, JointKind, find_joints};
use crate::weld_passes::{PassRefusal, weld_passes};
use crate::weld_plug::{PROPOSED_CROWN, PlugFace, PlugFill, PlugRefusal, PlugStyle, gap_below, plug_weld};
use crate::weld_projection::{Projection, ProjectionRefusal, ProjectionShape, projection_weld_as_found};
use crate::weld_seam::{NUGGET_DEPTH, SeamNotice, SeamPiece, SeamRefusal, SeamShows, seam_site_as_found, seam_weld_fitted};
use crate::weld_spot::{
    SpotFound, SpotLook, SpotNotice, SpotRefusal, SpotSide, SpotSite, SpotWeld, apart_on_curved, spot_site, spot_site_as_found, spot_site_curved,
    spot_weld_fitted, spot_weld_on,
};
use crate::weld_stake::{StakeNotice, StakeRefusal, StakeTolerances, StakeWeld, stake_site, stake_weld};
use crate::weld_stud::{StudNotice, StudProcess, StudRefusal, stud_site_at_point, stud_site_from_edge, stud_site_from_side};
use crate::weld_surfacing::{LayerEdges, Rows, SurfacingNotice, SurfacingRefusal, SurfacingStyle, surfacing};
use crate::weld_tab_slot::{SlotRefusal, TabInSlot, slot_cap, slot_groove, tab_in_slot};
use crate::weld_tack::{TackJoint, TackNotice, TackPlacement, TackRefusal, tack_weld};
use crate::weld_tolerance::{Deviation, Family, Joint, Level, Sizes};

/// A fusion weld's depth into the lower sheet when nothing else is given: half of it (Q134).
const FUSION_DEPTH: f64 = 0.5;
/// A convex or concave face's height when the weld gives no `h`: 1 mm (decided for fillet and
/// plug welds).
const FACE_HEIGHT: f64 = 1.0;
/// A half's face height when none is saved, on a fillet whose face is two halves (design owner,
/// #29353).
const HALF_FACE_HEIGHT: f64 = 0.5;
/// A surfacing row's overlap when the weld gives none: half a bead (Q197).
const ROW_OVERLAP: f64 = 0.5;
/// A point this near a part lies on it (mm).
pub const TOUCH: f64 = 0.05;
/// How far along a spot's line into the stack its sheets are looked for when none is picked (mm).
pub const STACK_REACH: f64 = 10.0;
/// How far under a plug's hole, down the hole from its rim, the part below may be when it is not
/// picked (mm).
const BELOW_REACH: f64 = 2.0;

/// A weld built: its bodies, for display, and what the user is told.
pub struct BuiltWeld {
    pub bodies: Vec<Body>,
    pub notices: Vec<WeldNotice>,
}

/// Something about a weld that builds the user should know, in its builder's words.
#[derive(Debug, Clone, PartialEq)]
pub enum WeldNotice {
    Fillet(crate::weld_fillet::FilletNotice),
    /// A fillet across a gap between two parts.
    FilletApart(crate::weld_fillet_apart::FilletNotice),
    Groove(WeldNote),
    /// A resistance seam's, a fusion weld's or a stake weld's path.
    Seam(SeamNotice),
    Stake(StakeNotice),
    Edge(EdgeNotice),
    Stud(StudNotice),
    Surfacing(SurfacingNotice),
    Tack(TackNotice),
    /// The part below a plug weld lies `gap` under the hole: the gap is not filled.
    PlugGap {
        gap: f64,
    },
    /// A hole lies under a toe of joint `joint`'s bead in the part named `part`, without crossing
    /// the joint: the bead is built over it (#24180 W19 item 2).
    HoleUnderToe {
        joint: usize,
        part: String,
    },
    /// The weld asks for its passes, which are shown on straight grooves only for now.
    PassesNotShown,
    /// A resistance spot's, seam's or projection's sheets as found (#24180 W24): part `part` (its
    /// name among the weld's parts) lies apart from or is pressed into the sheet before it along
    /// the weld's line, or one of its faces (a record face of that part) is tilted off square to
    /// it, past the zone tolerance, by the size `notice` gives. The weld builds, its marks on the
    /// faces where they are. `projection` names a projection weld's projection.
    FitUp {
        part: String,
        projection: Option<usize>,
        notice: SpotNotice,
    },
    /// The weld saves intermittent lengths ([`crate::weld::WeldSpans`]), which only a fillet
    /// builds for now (T345): it is built whole. A butt, edge or seam weld could take them once
    /// its builder lays its bead along a span; a spot, plug, stud or surfacing weld has no length
    /// to lay them along, and a tack weld is laid out by its own length and pitch or count.
    SpansNotShown,
    /// A fillet's cap height given as its default (`FACE_HEIGHT`, 1 mm), taken down to `got` because
    /// the bead the joint allows stands no higher (#29974): `wanted` is the default and `got` the
    /// height the bead was rebuilt at, at or just under the largest the refusal's own note names.
    /// A cap height given as `h` is never taken down: a bead too large for it stays refused.
    CapHeight {
        wanted: f64,
        got: f64,
    },
}

/// The path's sharp corner at joint `joint` by `angle` radians, in the builder's words (a seam's
/// notice; an edge weld's [`EdgeNotice::Path`] says how its cap was built there instead).
fn corner_words(joint: usize, angle: f64) -> String {
    format!("the path turns a sharp corner at joint {joint} by {:.1}°: a seam wheel cannot follow it, the band is rounded there", angle.to_degrees())
}

/// Where round a tube on a tube an angle notice lies, as words after the angle (none off a tube).
fn zone_words(zone: Option<TubeZone>) -> &'static str {
    match zone {
        None => "",
        Some(TubeZone::Heel) => " (the tube joint's heel)",
        Some(TubeZone::Side) => " (the tube joint's side)",
        Some(TubeZone::Toe) => " (the tube joint's toe)",
    }
}

/// What a weld's builder had to say about it, in its words: sizes in mm to two decimals, angles in
/// degrees. The one source of these words: `weld.status` reports them (#24180 W83). The Weld panel
/// still words its notices itself; its half of W83, showing these words, is to come.
impl std::fmt::Display for WeldNotice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Fillet(n) => match n {
                FilletNotice::OtherSideIsAnotherEdge { joint } => {
                    write!(f, "joint {joint} was picked as a solid's edge: its other side is another edge, so the bead lies on the side picked")
                }
                FilletNotice::ConvexityPastStandard { joint, height, limit, source, half } => {
                    let whose = match half {
                        None => "the convex face's",
                        Some(1) => "the first half's convex face's",
                        Some(2) => "the second half's convex face's",
                        Some(_) => "a half's convex face's",
                    };
                    write!(f, "joint {joint}: {whose} height {height:.2} mm passes {source}'s limit of {limit:.2} mm for this weld's face width")
                }
                FilletNotice::AngleOutsideStandard { joint, degrees, band, source, zone } => write!(
                    f,
                    "the faces of joint {joint} meet at {degrees:.1}°{}, outside the {:.0} to {:.0}° {source} gives for a fillet weld: \
                     the bead builds on the real faces all the same",
                    zone_words(*zone),
                    band[0],
                    band[1]
                ),
                FilletNotice::AngleOutsidePreparation { joint, degrees, band, source, zone } => write!(
                    f,
                    "the faces of joint {joint} meet at {degrees:.1}°{}, outside the {:.0} to {:.0}° {source} recommends for a T welded \
                     from one side: advice on the preparation, not a strength problem",
                    zone_words(*zone),
                    band[0],
                    band[1]
                ),
                FilletNotice::BranchPastPrequalified { joint, beta, limit, source } => write!(
                    f,
                    "joint {joint} is a branch tube on a main tube with a diameter ratio of {beta:.2}, past the {limit:.2} {source} \
                     prequalifies a fillet weld for: the weld builds all the same"
                ),
                FilletNotice::StopsPastFilletAngle { joint, degrees, zone, source } => write!(
                    f,
                    "the bead on joint {joint} stops where the tubes' faces open past {degrees:.1}°{}: beyond it a groove weld is \
                     needed ({source})",
                    zone_words(Some(*zone))
                ),
                FilletNotice::StopsWhereLegLeavesFace { joint, degrees, zone } => write!(
                    f,
                    "the bead on joint {joint} stops where a leg runs off its face, the faces meeting at {degrees:.1}°{}",
                    zone_words(Some(*zone))
                ),
                FilletNotice::StopsAtPartEnd { joint, length, edge_length } => write!(
                    f,
                    "on joint {joint} an edge runs past the end of the part it lies on: the bead stops where that part ends, \
                     {length:.2} mm of the edge's {edge_length:.2} mm"
                ),
                FilletNotice::RowPastJoint { joint, length, built, saved } => write!(
                    f,
                    "the intermittent lengths reach past the end of joint {joint}, {length:.2} mm long: {built} of the {saved} are \
                     built, the last one cut at the joint's end where it runs past"
                ),
                FilletNotice::ThroatUnderMinimum { joint, throat, minimum, source } => write!(
                    f,
                    "joint {joint}'s effective throat {throat:.2} mm is under the {minimum:.2} mm {source} gives for a fillet weld: \
                     the weld builds all the same"
                ),
                FilletNotice::LegUnderMinimum { joint, leg, minimum, thickness, source } => write!(
                    f,
                    "joint {joint}'s smaller leg {leg:.2} mm is under the {minimum:.2} mm {source} gives for its thicker part \
                     ({thickness:.2} mm): the weld builds all the same"
                ),
                FilletNotice::StopsAtGap { joint, stretches, length } => write!(
                    f,
                    "the bead on joint {joint} stops at a gap in the joint (a hole, cope or notch): built in {stretches} stretches, \
                     {length:.2} mm in all"
                ),
                FilletNotice::HoleUnderToe { joint, part } => {
                    write!(f, "a hole lies under a toe of joint {joint}'s bead in part {part}, without crossing the joint: the bead is built over it")
                }
                FilletNotice::ConcavityPastStandard { joint, throat, size, source } => write!(
                    f,
                    "joint {joint}: the concave face takes the throat to {throat:.2} mm, under the {size:.2} mm throat its legs give: \
                     a throat short along the whole weld is a long imperfection, not permitted by {source}"
                ),
                FilletNotice::LegPastEdge { joint, leg, limit, thickness, source } => write!(
                    f,
                    "on joint {joint} the leg {leg:.2} mm runs up the edge of a plate {thickness:.2} mm thick and passes {source}'s \
                     limit of {limit:.2} mm: the toe reaches the plate's corner, where the edge melts away"
                ),
            },
            Self::FilletApart(n) => write!(f, "{n}"),
            Self::Groove(n) => write!(f, "{}", n.text),
            Self::Seam(n) => match n {
                SeamNotice::Corner { joint, angle } => write!(f, "{}", corner_words(*joint, *angle)),
            },
            Self::Stake(n) => match n {
                StakeNotice::Moved { by } => write!(f, "the line was moved {by:.2} mm onto the web's middle"),
                StakeNotice::Gap { gap } => {
                    write!(f, "the web stands {gap:.2} mm under the top sheet at the start: the zone bridges it")
                }
                StakeNotice::Overlap { by } => {
                    write!(f, "the web reaches {by:.2} mm up into the top sheet at the start: the zone is cut to each part's metal, overlap and all")
                }
                StakeNotice::SkinUneven { piece, by } => write!(
                    f,
                    "under piece {piece} the top sheet is not whole and even: a pocket, a step or a hole in its underside comes \
                     {by:.2} mm nearer its middle than half its thickness"
                ),
                StakeNotice::WebNotAlong { piece, by } => write!(
                    f,
                    "under piece {piece} the web does not run whole along the path: it turns off, ends or has a hole or a gap there, \
                     coming {by:.2} mm nearer the path than at the start"
                ),
            },
            Self::Edge(n) => match n {
                EdgeNotice::Path(SeamNotice::Corner { joint, angle }, corner) => {
                    let degrees = angle.to_degrees();
                    match corner {
                        EdgeCorner::Material => write!(
                            f,
                            "the path turns a corner at joint {joint} by {degrees:.1}°: the cap is mitred there, covering the plates' corner"
                        ),
                        EdgeCorner::Wrap => write!(
                            f,
                            "the path turns a corner at joint {joint} by {degrees:.1}°: the cap rounds the corner on its outer side, \
                             leaving the plates' corner bare"
                        ),
                    }
                }
                EdgeNotice::Step { by, outside } => match outside {
                    Some(source) => {
                        write!(f, "the plates' ends lie {by:.2} mm apart: the cap stands on the lowest and fills the step, past {source}'s limit")
                    }
                    None => write!(f, "the plates' ends lie {by:.2} mm apart: the cap stands on the lowest and fills the step"),
                },
                EdgeNotice::Gap { by } => write!(f, "the plates stand {by:.2} mm apart: the cap bridges the gap"),
                EdgeNotice::Overlap { by } => write!(f, "the plates reach {by:.2} mm into each other: the cap stands on the outer faces"),
                EdgeNotice::Tilt { degrees } => {
                    write!(f, "an end leans {degrees:.1}° off the first plate's: the cap meets each end where it is")
                }
                EdgeNotice::Drift { by } => {
                    write!(f, "the stack's width changes by up to {by:.2} mm along the path: each piece takes the width at its start")
                }
                EdgeNotice::Wider { asked, spans } => {
                    write!(f, "the cap was asked {asked:.2} mm wide, wider than the plates' stack: it spans the stack, {spans:.2} mm wide")
                }
            },
            Self::Stud(n) => match n {
                StudNotice::Tilted { degrees } => {
                    write!(f, "the stud's axis leans {degrees:.1}° off the face's normal: the collar is built round the stud's axis")
                }
                StudNotice::Gap { by } => write!(f, "the stud's foot stands {by:.2} mm above the face: the collar bridges the gap"),
                StudNotice::Sunk { by } => write!(f, "the stud's foot lies {by:.2} mm into the face: the collar is built round the stud's axis"),
            },
            Self::Surfacing(n) => match n {
                SurfacingNotice::EdgesSquare { why } => {
                    write!(f, "the edges asked for were refused by the kernel ({why}): they stay square")
                }
                SurfacingNotice::RegionSnapped { within } => {
                    write!(f, "the region came within {within:.2} mm of the picked faces' edges all round: the whole faces were laid")
                }
            },
            Self::Tack(n) => match n {
                TackNotice::Cut { tack, length } => {
                    write!(f, "tack {tack} ran past an end of the joint and was cut there to {length:.2} mm")
                }
                TackNotice::Overlap { tack } => write!(f, "tack {tack} overlaps another tack"),
                TackNotice::Moved { tack, distance } => {
                    write!(f, "tack {tack}'s point lay {distance:.2} mm off the joint and was moved onto it")
                }
                TackNotice::Gap { tack, gap } => {
                    write!(f, "at tack {tack} the parts stand {gap:.2} mm apart: the tack bridges it")
                }
            },
            Self::PlugGap { gap } => write!(f, "the part below the plug weld lies {gap:.2} mm under the hole: the gap is not filled"),
            Self::CapHeight { wanted, got } => {
                write!(f, "the cap height was taken down from its default {wanted:.2} mm to {got:.2} mm, the most the joint allows")
            }
            Self::HoleUnderToe { joint, part } => {
                write!(f, "a hole lies under a toe of joint {joint}'s bead in {part}, without crossing the joint: the bead is built over it")
            }
            Self::PassesNotShown => write!(f, "the weld's passes are drawn on straight grooves only for now"),
            Self::FitUp { part, projection, notice } => {
                let (sheet, what) = match notice {
                    SpotNotice::Gap { sheet, gap } => (*sheet, format!("stands {gap:.2} mm off the sheet before it")),
                    SpotNotice::Overlap { sheet, overlap } => (*sheet, format!("is pressed {overlap:.2} mm into the sheet before it")),
                    SpotNotice::Tilted { sheet, angle, .. } => {
                        (*sheet, format!("has a face tilted {:.1}° off square to the line", angle.to_degrees()))
                    }
                };
                let who = if part.is_empty() { format!("sheet {sheet}") } else { part.clone() };
                match projection {
                    Some(i) => write!(f, "{who} (projection {i}): {what}"),
                    None => write!(f, "{who}: {what}"),
                }
            }
            Self::SpansNotShown => write!(f, "the weld saves intermittent lengths, which only a fillet builds for now: it is built whole"),
        }
    }
}

/// A notice as the user is told it ([`WeldNotice::told`]): a stable code the panel words, and the
/// numbers its words take, by name.
#[derive(Debug, Clone, PartialEq)]
pub struct Told {
    pub code: &'static str,
    pub values: Vec<(&'static str, f64)>,
    /// The words its text takes, by name (a part's name).
    pub words: Vec<(&'static str, String)>,
}

impl WeldNotice {
    /// This notice as the user is told it, for the notices the weld panel words (#24180 W19);
    /// `None` for the others, which `weld.status` leaves out of its notes (they stay in the
    /// weld's build result, in the builder's words).
    pub fn told(&self) -> Option<Told> {
        match self {
            WeldNotice::Fillet(crate::weld_fillet::FilletNotice::StopsAtGap { joint, stretches, length }) => Some(Told {
                code: "stops_at_gap",
                values: vec![("joint", *joint as f64), ("stretches", *stretches as f64), ("length", *length)],
                words: Vec::new(),
            }),
            WeldNotice::Fillet(crate::weld_fillet::FilletNotice::ConcavityPastStandard { joint, throat, size, source }) => Some(Told {
                code: "concavity_past_standard",
                values: vec![("joint", *joint as f64), ("throat", *throat), ("size", *size)],
                words: vec![("source", (*source).to_owned())],
            }),
            // A bead round a tube on a tube stopped short of the joint's whole length (#28999): a
            // design saved before the stop builds its weld shorter, so the panel says why.
            WeldNotice::Fillet(crate::weld_fillet::FilletNotice::StopsPastFilletAngle { joint, degrees, source, .. }) => Some(Told {
                code: "stops_past_fillet_angle",
                values: vec![("joint", *joint as f64), ("degrees", *degrees)],
                words: vec![("source", (*source).to_owned())],
            }),
            WeldNotice::Fillet(crate::weld_fillet::FilletNotice::StopsWhereLegLeavesFace { joint, degrees, .. }) => {
                Some(Told { code: "stops_where_leg_leaves_face", values: vec![("joint", *joint as f64), ("degrees", *degrees)], words: Vec::new() })
            }
            WeldNotice::HoleUnderToe { joint, part } => {
                Some(Told { code: "hole_under_toe", values: vec![("joint", *joint as f64)], words: vec![("part", part.clone())] })
            }
            _ => None,
        }
    }
}

/// Why a weld does not build: its picks, or its builder's refusal.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum WeldBuildRefusal {
    #[error("the weld's picks do not say where it goes: {0}")]
    Picks(&'static str),
    #[error("the weld names a part that is not there: {0}")]
    PartMissing(String),
    #[error("the weld has no size {0}")]
    NoSize(&'static str),
    #[error("not built yet: {0}")]
    NotBuiltYet(&'static str),
    #[error(transparent)]
    Fillet(#[from] crate::weld_fillet::FilletRefusal),
    #[error(transparent)]
    FilletApart(#[from] crate::weld_fillet_apart::FilletRefusal),
    #[error(transparent)]
    Groove(#[from] GrooveRefusal),
    #[error(transparent)]
    Flare(#[from] FlareRefusal),
    #[error(transparent)]
    Revolved(#[from] RevolvedRefusal),
    #[error(transparent)]
    Bent(#[from] BentRefusal),
    #[error(transparent)]
    Passes(#[from] PassRefusal),
    #[error(transparent)]
    Spot(#[from] SpotRefusal),
    #[error(transparent)]
    Seam(#[from] SeamRefusal),
    #[error(transparent)]
    Projection(#[from] ProjectionRefusal),
    #[error(transparent)]
    Fusion(#[from] FusionRefusal),
    #[error(transparent)]
    Stake(#[from] StakeRefusal),
    #[error(transparent)]
    Plug(#[from] PlugRefusal),
    #[error(transparent)]
    Tack(#[from] TackRefusal),
    #[error(transparent)]
    Edge(#[from] EdgeRefusal),
    #[error(transparent)]
    Surfacing(#[from] SurfacingRefusal),
    #[error(transparent)]
    Stud(#[from] StudRefusal),
    /// A weld round a tab in a slot (T264).
    #[error(transparent)]
    Slot(#[from] SlotRefusal),
    #[error(transparent)]
    Kernel(#[from] KernelError),
}

type Result<T> = std::result::Result<T, WeldBuildRefusal>;

/// Builds the weld `settings` describe (a [`crate::weld::WeldRecord`]'s settings) among `parts`,
/// each with the name its picks give it. The parts are only read.
///
/// # Errors
/// [`WeldBuildRefusal::Picks`] for picks that do not say where the weld goes,
/// [`WeldBuildRefusal::PartMissing`] for a pick naming a part not among `parts`,
/// [`WeldBuildRefusal::NoSize`] for a size the type needs, [`WeldBuildRefusal::NotBuiltYet`] for
/// what no builder takes yet; the builder's refusal otherwise.
pub fn build_weld(settings: &WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
    Ok(build(settings, parts)?.0)
}

/// [`build_weld`], saving in `settings` the start its intermittent lengths chose afresh (T345): a
/// `start` pick, the face of a part at the joint's end they start from, which follows its part by
/// name (`solidcraft_doc::weld_follow`) so the lengths keep their end through rebuilds and moves.
///
/// # Errors
/// As [`build_weld`]'s; `settings` is then left as it was.
pub fn build_saving_start(settings: &mut WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
    let (built, start) = build(settings, parts)?;
    if let Some(start) = start {
        settings.picks.insert("start".to_owned(), vec![start]);
    }
    Ok(built)
}

/// [`build_weld`], and the `start` pick a fillet's intermittent lengths chose afresh.
fn build(settings: &WeldSettings, parts: &[(&str, &Body)]) -> Result<(BuiltWeld, Option<WeldPick>)> {
    let s = settings;
    let level = level(s);
    let mut start = None;
    let mut built = match s.weld_type.as_str() {
        "fillet" => {
            let (built, chosen) = fillet(s, parts, level)?;
            start = chosen;
            built
        }
        "butt" => {
            let mut built = butt(s, parts)?;
            if s.spans.is_some() {
                built.notices.push(WeldNotice::SpansNotShown);
            }
            return Ok((built, None));
        }
        "spot" => spot(s, parts)?,
        "seam" => seam(s, parts)?,
        "plug" => plug(s, parts)?,
        "tack" => tack(s, parts)?,
        "edge" => edge(s, parts, level)?,
        "surfacing" => surfaced(s, parts, level)?,
        "stud" => stud(s, parts, level)?,
        _ => return Err(WeldBuildRefusal::NotBuiltYet("a weld of an unknown type")),
    };
    if wants_passes(s) {
        built.notices.push(WeldNotice::PassesNotShown);
    }
    if s.spans.is_some() && s.weld_type != "fillet" {
        built.notices.push(WeldNotice::SpansNotShown);
    }
    Ok((built, start))
}

/// Builds weld `record` as [`build_weld`] does, then gives it the all-around mark where it runs
/// closed round its joint (T326; the panel feedback on #21664: all-around is added by itself): a
/// fillet, butt or edge weld whose every bead is a ring ([`rings`]), as round a rod standing on a
/// plate or round a pocket's floor. The mark goes in its settings and its saved symbol, unless the
/// user keeps it off ([`WeldSettings::all_around_kept_off`]). A weld made and a weld rebuilt from
/// its record both come here. A mark once set stays when the weld no longer runs closed.
///
/// # Errors
/// As [`build_weld`]'s; the record is then left as it was.
pub fn build_record(record: &mut WeldRecord, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
    let built = build_saving_start(&mut record.settings, parts)?;
    let along_a_joint = ["fillet", "butt", "edge"].contains(&record.settings.weld_type.as_str());
    if along_a_joint && !record.settings.all_around_kept_off && rings(&built.bodies) {
        record.settings.all_around = true;
        if let Some(symbol) = &mut record.symbol {
            symbol.all_round = true;
        }
    }
    Ok(built)
}

/// Whether `bodies` are rings: there is a face shell, and each has a hole through it (genus 1 or
/// more). Read from the topology alone ([`Body::topology`]) by Euler–Poincaré: one closed shell of
/// genus `g` has `V − E + F − (L − F) = 2 − 2g`, `L` its faces' loops (an annular face has two), so
/// `g ≥ 1` where `V + 2F ≤ E + L`. A shell is the faces joined through the edges they share.
fn rings(bodies: &[Body]) -> bool {
    use solidcraft_kernel::topology::TopoLoop;
    use std::collections::{BTreeMap, BTreeSet};
    let mut any = false;
    for body in bodies {
        let t = body.topology();
        let mut shell: Vec<usize> = (0..t.face_count()).collect();
        for e in 0..t.edge_count() {
            for pair in t.edge_faces(e).windows(2) {
                if pair.iter().any(|&f| f >= shell.len()) {
                    return false;
                }
                let (a, b) = (root(&mut shell, pair[0]), root(&mut shell, pair[1]));
                shell[a] = b;
            }
        }
        // per shell: its vertices, its edges, how many faces and how many loops
        let mut counts: BTreeMap<usize, (BTreeSet<u32>, BTreeSet<u32>, usize, usize)> = BTreeMap::new();
        for f in 0..shell.len() {
            let Some(loops) = t.face_loops(f) else {
                return false;
            };
            let (vertices, edges, faces, loop_count) = counts.entry(root(&mut shell, f)).or_default();
            *faces += 1;
            *loop_count += loops.len();
            for l in loops {
                match l {
                    TopoLoop::Edges(run) => {
                        for (e, _) in run {
                            edges.insert(e);
                            vertices.extend(t.edge_vertices(e as usize).into_iter().flatten());
                        }
                    }
                    TopoLoop::Vertex(v) => {
                        vertices.insert(v);
                    }
                }
            }
        }
        for (vertices, edges, faces, loop_count) in counts.values() {
            if vertices.len() + 2 * faces > edges.len() + loop_count {
                return false;
            }
            any = true;
        }
    }
    any
}

/// The face `f`'s shell in `shell` (each face pointing on to one of its shell, a root to itself).
fn root(shell: &mut [usize], mut f: usize) -> usize {
    while shell[f] != f {
        shell[f] = shell[shell[f]];
        f = shell[f];
    }
    f
}

/// One edge or face pick, read: the part (its place in `parts`), its record index, the point
/// picked on it and whether it is an edge.
#[derive(Clone, Copy)]
struct Picked {
    part: usize,
    index: usize,
    at: Option<[f64; 3]>,
    edge: bool,
}

/// The edge and face picks of group `kind`.
fn picked(s: &WeldSettings, kind: &str, parts: &[(&str, &Body)]) -> Result<Vec<Picked>> {
    let group = s.picks.get(kind).map_or(&[][..], Vec::as_slice);
    group
        .iter()
        .filter(|p| p.point.is_none())
        .map(|p| {
            let name = p.body.as_deref().ok_or(WeldBuildRefusal::Picks("an edge or face pick names no part"))?;
            let part = parts.iter().position(|(n, _)| *n == name).ok_or_else(|| WeldBuildRefusal::PartMissing(name.to_owned()))?;
            let index = p.index.ok_or(WeldBuildRefusal::Picks("an edge or face pick has no index"))?;
            // a face's point snapped onto the face: a click a hair off it (a part moved, a file
            // read back) is on it within the weld tolerance (Q135)
            let on_face = |q: [f64; 3]| parts[part].1.point_lies_on_face(index, q.into(), TOUCH).ok().flatten().map(|v| [v.x, v.y, v.z]);
            let at = match (p.edge, p.face) {
                (Some(q), _) => Some(q),
                (None, Some(q)) => Some(on_face(q).unwrap_or(q)),
                (None, None) => None,
            };
            Ok(Picked { part, index, at, edge: p.edge.is_some() })
        })
        .collect()
}

/// The fixed points of group `kind`.
fn fixed(s: &WeldSettings, kind: &str) -> Vec<[f64; 3]> {
    s.picks.get(kind).map_or(&[][..], Vec::as_slice).iter().filter_map(|p| p.point).collect()
}

/// The parts the picks name, each once, in the order first named.
fn named(picks: &[&[Picked]]) -> Vec<usize> {
    let mut out = Vec::new();
    for p in picks.iter().copied().flatten() {
        if !out.contains(&p.part) {
            out.push(p.part);
        }
    }
    out
}

fn at(p: &Picked) -> Result<[f64; 3]> {
    p.at.ok_or(WeldBuildRefusal::Picks("a pick needs the point picked on it"))
}

fn size(s: &WeldSettings, key: &'static str) -> Result<f64> {
    s.size.get(key).copied().ok_or(WeldBuildRefusal::NoSize(key))
}

/// The weld's quality level (`ISO 5817-B`), C when it names none (BS EN 1090-2:2008+A1:2011
/// 4.1.2: no execution class given is EXC2; 7.6: EXC2 takes level C). The standard it names picks
/// the rows ([`Family::of_weld`]).
fn level(s: &WeldSettings) -> Level {
    match s.quality.as_deref().and_then(|q| q.rsplit_once('-')).map(|(_, l)| l) {
        Some("B") => Level::B,
        Some("D") => Level::D,
        _ => Level::C,
    }
}

/// "Passes shown" is on; a weld with no layout saved shows one pass.
fn wants_passes(s: &WeldSettings) -> bool {
    s.passes_shown
}

/// A fillet weld's size `key` (z, a, z1 or z2) taken up to `target` (T355, the "Up to" button under
/// the Size tab): a straight edge, a point (a vertex) or a flat face the leg reaches. Measured once
/// from the weld's settings as they stand: the caller writes the number into the size; nothing is
/// saved and the size does not follow the pick. The joint is one edge pick or two face picks in
/// `line`; both its faces flat. The leg lies on the joint face that holds the edge or the point (a
/// face: parallel to the other one, touching the leg's face) and reaches as far as the target lies in front of the face the
/// weld rises against; `a` is the throat of two such legs; `z1` and `z2` each the leg on its own
/// face, with two face picks.
///
/// # Errors
/// [`WeldBuildRefusal::NotBuiltYet`] for a weld other than a fillet; [`WeldBuildRefusal::Picks`] in
/// words where the picks give no one size; [`WeldBuildRefusal::PartMissing`] for a part not among
/// `parts`.
pub fn size_up_to(settings: &WeldSettings, parts: &[(&str, &Body)], key: &str, target: &WeldPick) -> Result<f64> {
    use WeldBuildRefusal::Picks;
    let s = settings;
    if s.weld_type != "fillet" {
        return Err(WeldBuildRefusal::NotBuiltYet("a size taken up to a pick on a weld other than a fillet"));
    }
    if !["z", "a", "z1", "z2"].contains(&key) {
        return Err(Picks("a fillet's size up to a pick is z, a, z1 or z2"));
    }
    let line = picked(s, "line", parts)?;
    // the joint's two faces: its two face picks, or the faces of its one edge pick (a pick of a
    // part and an index alone, no point, is an edge in `line`)
    let face_pick = |p: &Picked| !p.edge && p.at.is_some();
    let (faces, pairs) = match line.as_slice() {
        [a, b] if face_pick(a) && face_pick(b) => ([(a.part, a.index), (b.part, b.index)], true),
        [e] if !face_pick(e) => {
            let list = parts[e.part].1.edge_faces_and_points();
            let (on, _) = list.get(e.index).ok_or(Picks("the joint's edge is not on its part"))?;
            let &[f, g] = on.as_slice() else {
                return Err(Picks("the joint's edge does not lie between two faces"));
            };
            ([(e.part, f as usize), (e.part, g as usize)], false)
        }
        _ => return Err(Picks("a size up to a pick is for one joint: one edge or two faces in `line`")),
    };
    let plane = |(part, face): (usize, usize)| -> Result<up_to::Plane> {
        let p = parts[part].1.planar_face(face).ok_or(Picks("the joint's faces are not flat: no one size reaches the pick"))?;
        Ok([p.origin, p.x, p.y].map(|v| [v.x, v.y, v.z]))
    };
    let planes = [plane(faces[0])?, plane(faces[1])?];
    let one = |on: [bool; 2], why: &'static str| -> Result<usize> {
        match on {
            [true, false] => Ok(0),
            [false, true] => Ok(1),
            _ => Err(Picks(why)),
        }
    };
    // the joint face the leg lies on, and how far the target lies in front of the other one
    let (lying, offset) = if let Some(q) = target.point {
        let on = faces.map(|(part, face)| parts[part].1.point_lies_on_face(face, q.into(), TOUCH).ok().flatten().is_some());
        let lying = one(on, "the point the size goes up to is not on one of the joint's faces")?;
        (lying, up_to::point_off_plane(&planes[1 - lying], q))
    } else {
        let name = target.body.as_deref().ok_or(Picks("the pick the size goes up to names no part"))?;
        let part = parts.iter().position(|(n, _)| *n == name).ok_or_else(|| WeldBuildRefusal::PartMissing(name.to_owned()))?;
        let index = target.index.ok_or(Picks("the pick the size goes up to has no index"))?;
        let body = parts[part].1;
        if let Some(picked_at) = target.face {
            let face = body.planar_face(index).ok_or(Picks("the face the size goes up to is not flat"))?;
            let face = [face.origin, face.x, face.y].map(|v| [v.x, v.y, v.z]);
            // parallel to the face the weld rises against: the leg lies on the other one
            let off = planes.map(|p| up_to::plane_off_plane(&p, &face));
            let rising = one(off.map(|d| d.is_some()), "the face the size goes up to is not parallel to, and in front of, one of the joint's faces")?;
            let lying = 1 - rising;
            // and it reaches that face where it is picked, else the leg ends nowhere: straight down
            // the face from the pick onto the leg's face, or straight across the leg's face from the
            // joint's pick onto the face, the point met lying on both (exact, on the faces' trims)
            let (lp, lf) = faces[lying];
            let leg_face = parts[lp].1;
            let picked_at = body.point_lies_on_face(index, picked_at.into(), TOUCH).ok().flatten().map_or(picked_at, |v| [v.x, v.y, v.z]);
            let from_target = meets_both(picked_at, up_to::across_to(&face, &planes[lying]), (leg_face, lf), (body, index));
            let joint_at = if pairs { line[lying].at } else { line.first().and_then(|e| e.at) };
            let from_joint = joint_at.is_some_and(|q| meets_both(q, up_to::across_to(&planes[lying], &face), (body, index), (leg_face, lf)));
            if !(from_target || from_joint) {
                return Err(Picks(
                    "the face the size goes up to does not reach the face the leg lies on where it is picked: pick it where it touches",
                ));
            }
            (lying, off[rising])
        } else {
            // an edge pick, or a part and an index alone (an edge, as in `line`)
            let edges = body.edge_faces_and_points();
            let (on, _) = edges.get(index).ok_or(Picks("the edge the size goes up to is not on its part"))?;
            let holds = faces.map(|(p, f)| p == part && on.iter().any(|&g| g as usize == f));
            let lying = one(holds, "the edge the size goes up to is not an edge of one of the joint's faces")?;
            let (at, along) = solidcraft_kernel::datum::edge_line(body, index).map_err(|_| Picks("the edge the size goes up to is not straight"))?;
            (lying, up_to::edge_off_plane(&planes[1 - lying], [at.x, at.y, at.z], [along.x, along.y, along.z]))
        }
    };
    let offset = offset.ok_or(Picks("the pick does not run along the joint in front of the face the weld rises against"))?;
    let (rising, lying_plane) = (&planes[1 - lying], &planes[lying]);
    let leg = up_to::leg_along(offset, rising, lying_plane).ok_or(Picks("the joint's faces meet at no corner"))?;
    match key {
        "z" => Ok(leg),
        "a" => up_to::throat_of_legs(leg, rising, lying_plane).ok_or(Picks("the joint's faces meet at no corner")),
        _ if !pairs => Err(Picks("z1 and z2 up to a pick need the joint picked as two faces")),
        "z1" if lying == 0 => Ok(leg),
        "z2" if lying == 1 => Ok(leg),
        _ => Err(Picks("the pick lies on the other leg's face")),
    }
}

/// Whether the line from `from` running `along` meets the face `hit` at a point that also lies on
/// the face `then`: both exact, on the faces' surfaces and trims. False with no direction.
fn meets_both(from: [f64; 3], along: Option<[f64; 3]>, hit: (&Body, usize), then: (&Body, usize)) -> bool {
    along
        .and_then(|d| hit.0.face_line_hit(hit.1, from.into(), d.into()).ok().flatten())
        .is_some_and(|p| then.0.point_lies_on_face(then.1, p, TOUCH).ok().flatten().is_some())
}

/// The groove fill's face: the weld's face, its height `h` (else [`FACE_HEIGHT`]).
fn contour(s: &WeldSettings) -> Contour {
    let h = s.size.get("h").copied().unwrap_or(FACE_HEIGHT);
    match s.face.as_str() {
        "convex" => Contour::Convex { height: h },
        "concave" => Contour::Concave { depth: h },
        _ => Contour::Flat,
    }
}

/// A flare groove (T350, Q277): `flare_bevel` a round bar lying on a plate, `flare_v` two round
/// bars side by side, one face pick on each in `groove`, on the side welded (Q275). Bars apart are
/// filled to where they come nearest and closed flat across the gap, with a notice past the butt
/// weld's gap band (Q276). An added fillet and a backing strip are refused: not built for flare
/// grooves yet.
fn flare(s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
    let groove = picked(s, "groove", parts)?;
    let [p, q] = groove[..] else {
        return Err(WeldBuildRefusal::Picks("a flare groove needs one face pick on each part in `groove`"));
    };
    if p.edge || q.edge || p.part == q.part {
        return Err(WeldBuildRefusal::Picks("a flare groove needs one face pick on each part in `groove`"));
    }
    if s.add_fillet {
        return Err(WeldBuildRefusal::NotBuiltYet("a flare groove's added fillet"));
    }
    if crate::weld::BACKING_ROOTS.contains(&s.root.as_str()) || s.picks.get("backing").is_some_and(|b| !b.is_empty()) {
        return Err(WeldBuildRefusal::NotBuiltYet("a flare groove on a backing strip"));
    }
    let depth = if s.penetration == "partial" { Some(size(s, "s")?) } else { None };
    let options = FillOptions { face: contour(s), second_face: None, depth };
    let (bp, bq) = (parts[p.part].1, parts[q.part].1);
    let mut notices = Vec::new();
    let body = if s.groove == "flare_v" {
        let v = rounds_side_by_side([bp, bq], [at(&p)?, at(&q)?], &options)?;
        let sizes = Sizes { t: 2.0 * v.radii[0].min(v.radii[1]), ..Sizes::default() };
        let zone = solidcraft_kernel::profiles::zone_tolerance().map_err(|e| KernelError::Failed(format!("zone tolerance: {e}")))?;
        if let Some(band) = s.tolerance(Joint::Butt, Deviation::Gap, sizes, level(s))
            && v.gap > band.silent.max(zone)
        {
            let past = if band.outside.is_some_and(|o| v.gap > o) { format!(", outside {}", band.source) } else { String::new() };
            let text = format!(
                "the rounds stand {:.2} mm apart, past {:.2} mm{past}: filled to where they come nearest and closed flat across the gap",
                v.gap, band.silent
            );
            notices.push(WeldNotice::Groove(WeldNote { text, warning: false }));
        }
        v.bead.body
    } else {
        // the round is either pick: the plate's face is not a bar's side
        match rod_on_plate(bp, at(&p)?, bq, at(&q)?, &options) {
            Err(FlareRefusal::NotRound) => rod_on_plate(bq, at(&q)?, bp, at(&p)?, &options)?.body,
            got => got?.body,
        }
    };
    if wants_passes(s) {
        notices.push(WeldNotice::PassesNotShown);
    }
    Ok(BuiltWeld { bodies: vec![body], notices })
}

/// A fillet weld, and the `start` pick its intermittent lengths chose afresh.
fn fillet(s: &WeldSettings, parts: &[(&str, &Body)], level: Level) -> Result<(BuiltWeld, Option<WeldPick>)> {
    // intermittent lengths, from the end of the joint the saved start's face touches (T345)
    let row = s.spans.as_ref().map(|r| Row { count: r.count, length: r.length_mm, pitch: r.pitch_mm, offset: 0.0 });
    let start = match row {
        Some(_) => picked(s, "start", parts)?.first().map(|p| (parts[p.part].1, p.index)),
        None => None,
    };
    let line = picked(s, "line", parts)?;
    let mut picks = Vec::new();
    // each pick's entries in `line`, to find its joint by when the parts stand apart
    let mut groups = Vec::new();
    let mut first_face = None;
    for (i, p) in line.iter().enumerate() {
        let point = at(p)?;
        match (p.edge, first_face.take()) {
            (true, None) => {
                picks.push(FilletPick::Edge(point));
                groups.push(i..i + 1);
            }
            (false, None) => first_face = Some(point),
            (false, Some(first)) => {
                picks.push(FilletPick::Faces([first, point]));
                groups.push(i - 1..i + 1);
            }
            (true, Some(_)) => return Err(WeldBuildRefusal::Picks("a fillet's face picks come in pairs")),
        }
    }
    if first_face.is_some() || picks.is_empty() {
        return Err(WeldBuildRefusal::Picks("a fillet needs edge picks or pairs of face picks in `line`"));
    }
    let order = named(&[&line]);
    // the size the weld is given by (`size_by_leg`: z, else a), the other one when only it is saved
    let (z, a) = (s.size.get("z").map(|&z| FilletSize::Legs([z, z])), s.size.get("a").map(|&a| FilletSize::Throat(a)));
    let size = match (s.size.get("z1"), s.size.get("z2")) {
        (Some(&z1), Some(&z2)) => FilletSize::Legs([z1, z2]),
        _ => {
            let given = if s.size_by_leg { z.or(a) } else { a.or(z) };
            given.ok_or(WeldBuildRefusal::NoSize("a or z"))?
        }
    };
    let face_of = |face: &str, h: f64| match face {
        "convex" => FilletFace::Convex { height: h },
        "concave" => FilletFace::Concave { depth: h },
        _ => FilletFace::Flat,
    };
    // each half its own face (W23), only when a second half is saved: the first at `h`, the
    // second `face2` (else the first's shape) at `h2` (else the first's height), each
    // HALF_FACE_HEIGHT when none is saved; `different_halves` alone builds the one arc
    let h = s.size.get("h").copied();
    let halves = s.different_halves && (s.face2.is_some() || s.size.contains_key("h2"));
    let (face, second) = if halves {
        let h = h.unwrap_or(HALF_FACE_HEIGHT);
        (face_of(&s.face, h), Some(face_of(s.face2.as_deref().unwrap_or(&s.face), s.size.get("h2").copied().unwrap_or(h))))
    } else {
        (face_of(&s.face, h.unwrap_or(FACE_HEIGHT)), None)
    };
    let end = match s.ends.as_str() {
        "tapered" => End::Taper,
        "rounded" => End::Round,
        _ => End::Square,
    };
    let weld = FilletWeld {
        part: parts[order[0]].1,
        others: order[1..].iter().map(|&i| parts[i].1).collect(),
        picks,
        size,
        face,
        other_side: s.side == "other",
        spans: Vec::new(),
        row,
        start,
        ends: [end; 2],
        family: Family::of_weld(&s.symbol_standard, s.quality.as_deref()),
        level,
        concavity: s.tolerances.get(crate::weld_tolerance::Deviation::Concavity.key()).copied(),
        second,
    };
    // chain or staggered intermittent lengths on both sides of a web (#24180 W22): each of the
    // two joints picked gets its own row
    if let Some(row) = row
        && s.both_sides
        && weld.picks.len() == 2
    {
        return both_sides_rows(&weld, row, s.staggered, parts, &order);
    }
    use crate::weld_fillet::FilletRefusal as R;
    // The cap height is this weld's default, not the designer's (#29974), and a bead on thin wall
    // or sheet stands lower than the fixed 1 mm: where the refusal names the largest height that
    // builds, retry once with the face taken down to it. A refusal still comes back when even
    // that does not build — a leg too long for its face names a leg, which taking the cap down
    // does not shorten — and a cap height given as `h` is the designer's and is never taken down.
    let mut built = fillet_weld(&weld);
    // floored to the micrometre, so the retry never stands above the fit the note names
    let fit = match &built {
        Err(R::Kernel(why)) if !s.size.contains_key("h") => why.largest_fit().map(|fit| (fit * 1e6).floor() / 1e6).filter(|fit| *fit > 0.0),
        _ => None,
    };
    let mut clamped_to = None;
    if let Some(fit) = fit {
        let mut smaller = weld.clone();
        smaller.face = match smaller.face {
            FilletFace::Convex { height } => FilletFace::Convex { height: height.min(fit) },
            FilletFace::Concave { depth } => FilletFace::Concave { depth: depth.min(fit) },
            FilletFace::Flat => FilletFace::Flat,
        };
        built = fillet_weld(&smaller);
        if built.is_ok() {
            clamped_to = Some(fit);
        }
    }
    match built {
        Ok(f) => {
            let (mut built, start) = fillet_built(f, parts, &order);
            if let Some(fit) = clamped_to {
                built.notices.push(WeldNotice::CapHeight { wanted: FACE_HEIGHT, got: fit });
            }
            Ok((built, start))
        }
        // two parts apart: the fillet across the gap between them along each joint picked (flat
        // faces only for now), the joints' beads one body wrapped round the corners they meet at
        Err(e @ (R::FacesApart { .. } | R::NoCorner { .. } | R::NoFace { .. })) if order.len() == 2 => {
            if row.is_some() {
                return Err(WeldBuildRefusal::NotBuiltYet("intermittent lengths on a fillet across a gap between two parts"));
            }
            if second.is_some() {
                return Err(WeldBuildRefusal::NotBuiltYet("a face set on each half, across a gap between two parts"));
            }
            let pair = [parts[order[0]].1, parts[order[1]].1];
            let legs = match size {
                FilletSize::Legs([z1, z2]) if z1 == z2 => z1,
                // shortcut: the legs of a throat taken at a right angle; the gap's joints are planar
                FilletSize::Throat(a) => a * std::f64::consts::SQRT_2,
                FilletSize::Legs(_) => return Err(e.into()),
            };
            let joints = find_joints(pair, DEFAULT_REACH_MM)?;
            let mut chosen: Vec<FoundJoint> = Vec::new();
            for g in &groups {
                // the faces picked must be the joint's own two: two picks on one face name no corner
                let group = &line[g.clone()];
                let found = nearest(&joints, Some(JointKind::InsideCorner), group, order[0]).filter(|j| names_joint(j, group, order[0]));
                let Some(joint) = found else {
                    return Err(e.into());
                };
                if !chosen.contains(joint) {
                    chosen.push(joint.clone());
                }
            }
            let options = FillOptions { face: contour(s), second_face: None, depth: None };
            let f = match chosen.as_slice() {
                [joint] => fillet_weld_between(pair, joint, legs, &options, s, level)?,
                _ => fillet_weld_between_joints(pair, &chosen, legs, &options, s, level)?,
            };
            Ok((BuiltWeld { bodies: vec![f.body], notices: f.notices.into_iter().map(WeldNotice::FilletApart).collect() }, None))
        }
        Err(e) => Err(e.into()),
    }
}

/// A fillet built on one part or among parts, as the weld has it: its body and notices, and the
/// start its row chose afresh as a face pick on its part, named when the weld follows its parts.
/// `order` is the parts' places in `parts`, the fillet's part first.
fn fillet_built(f: Fillet, parts: &[(&str, &Body)], order: &[usize]) -> (BuiltWeld, Option<WeldPick>) {
    let start = f.start.and_then(|st| {
        let (name, _) = parts.get(*order.get(st.part)?)?;
        Some(WeldPick {
            point: None,
            edge: None,
            face: Some(st.at),
            body: Some((*name).to_owned()),
            index: Some(st.face),
            name: None,
            from_edges: None,
            source: None,
        })
    });
    // a hole under a toe named by its part's name, as the weld knows it
    let named = |at: usize| order.get(at).and_then(|&i| parts.get(i)).map(|(name, _)| (*name).to_owned()).unwrap_or_default();
    let notices = f
        .notices
        .into_iter()
        .map(|n| match n {
            crate::weld_fillet::FilletNotice::HoleUnderToe { joint, part } => WeldNotice::HoleUnderToe { joint, part: named(part) },
            n => WeldNotice::Fillet(n),
        })
        .collect();
    (BuiltWeld { bodies: vec![f.body], notices }, start)
}

/// A fillet's intermittent lengths on both sides of a web (#24180 W22): each of `weld`'s two
/// joints built on its own with `row`, both from the same start: chain, the lengths opposite each
/// other, or `staggered`, the second joint's half a pitch on. Each joint's notices and refusals
/// keep its own number.
fn both_sides_rows(weld: &FilletWeld, row: Row, staggered: bool, parts: &[(&str, &Body)], order: &[usize]) -> Result<(BuiltWeld, Option<WeldPick>)> {
    let own: Vec<&Body> = std::iter::once(weld.part).chain(weld.others.iter().copied()).collect();
    let mut start = weld.start;
    let mut chosen = None;
    let mut built = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
    for (i, &pick) in weld.picks.iter().enumerate() {
        let joint = i + 1;
        let offset = if staggered && i > 0 { row.pitch / 2.0 } else { 0.0 };
        let side = FilletWeld { picks: vec![pick], row: Some(Row { offset, ..row }), start, ..weld.clone() };
        let mut f = fillet_weld(&side).map_err(|e| e.for_joint(joint))?;
        for n in &mut f.notices {
            *n.joint_mut() = joint;
        }
        // the second side starts where the first chose to
        if let Some(st) = f.start {
            start = own.get(st.part).map(|&part| (part, st.face));
        }
        let (one, picked) = fillet_built(f, parts, order);
        chosen = chosen.or(picked);
        built.bodies.extend(one.bodies);
        built.notices.extend(one.notices);
    }
    Ok((built, chosen))
}

/// The joint of `kind` found between two parts that the picks name best: the most picked faces
/// among its own, then nearest the first point picked. `first` is the part found as part 0.
fn nearest<'j>(joints: &'j [FoundJoint], kind: Option<JointKind>, picks: &[Picked], first: usize) -> Option<&'j FoundJoint> {
    let point = picks.iter().find_map(|p| p.at);
    let score = |j: &FoundJoint| {
        let hits = picks.iter().filter(|p| !p.edge && j.faces.iter().any(|f| (f.part == 0) == (p.part == first) && f.face == p.index)).count();
        let far = point.map_or(0.0, |q| to_segment(q, j.path));
        (hits, -far)
    };
    // A run round a bend is not built from a saved weld yet: straight runs only.
    joints.iter().filter(|j| j.arc.is_none() && kind.is_none_or(|k| j.kind == k)).max_by(|a, b| {
        let (ha, fa) = score(a);
        let (hb, fb) = score(b);
        ha.cmp(&hb).then(fa.total_cmp(&fb))
    })
}

/// Whether every face picked in `picks` is one of `joint`'s two faces, and two face picks its two
/// different faces. `first` is the part found as part 0.
fn names_joint(joint: &FoundJoint, picks: &[Picked], first: usize) -> bool {
    let of = |p: &Picked| joint.faces.iter().position(|f| (f.part == 0) == (p.part == first) && f.face == p.index);
    let at: Vec<Option<usize>> = picks.iter().filter(|p| !p.edge).map(of).collect();
    at.iter().all(Option::is_some) && !matches!(at[..], [a, b] if a == b)
}

fn to_segment(q: [f64; 3], [a, b]: [[f64; 3]; 2]) -> f64 {
    let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let w = [q[0] - a[0], q[1] - a[1], q[2] - a[2]];
    let dd = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
    let t = if dd > 0.0 { ((w[0] * d[0] + w[1] * d[1] + w[2] * d[2]) / dd).clamp(0.0, 1.0) } else { 0.0 };
    let r = [w[0] - t * d[0], w[1] - t * d[1], w[2] - t * d[2]];
    (r[0] * r[0] + r[1] * r[1] + r[2] * r[2]).sqrt()
}

/// The tab through a slot, its top flush with the plate's, that two top faces picked name (T264),
/// and which part is the plate; None for any other picks. A read that fails is not a tab in a slot:
/// the weld builds as it would anyway.
fn slot_of(parts: &[(&str, &Body)], picks: &[Picked]) -> Option<(TabInSlot, usize)> {
    let faces: Vec<&Picked> = picks.iter().filter(|p| !p.edge).collect();
    let [a, b] = faces[..] else {
        return None;
    };
    if a.part == b.part {
        return None;
    }
    [(a, b), (b, a)].into_iter().find_map(|(plate, tab)| {
        let slot = tab_in_slot(parts[plate.part].1, plate.index, plate.at?, parts[tab.part].1, tab.index).ok()??;
        Some((slot, plate.part))
    })
}

fn butt(s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
    if crate::weld::FLARE_GROOVES.contains(&s.groove.as_str()) {
        return flare(s, parts);
    }
    let groove = picked(s, "groove", parts)?;
    let passes_not_shown = || if wants_passes(s) { vec![WeldNotice::PassesNotShown] } else { Vec::new() };
    // a flush tab in a slot: the clearance filled all round, or with none a flat mark round it
    if let Some((slot, plate)) = slot_of(parts, &groove) {
        if s.add_fillet {
            return Err(WeldBuildRefusal::NotBuiltYet("a butt weld's added fillet from the saved weld"));
        }
        let depth = if s.penetration == "partial" { Some(size(s, "s")?) } else { None };
        let body = match slot_groove(&slot, depth)? {
            Some(body) => body,
            None => slot_cap(&slot, parts[plate].1, None, Some(EdgeFace::Flush), corner_of(s))?,
        };
        return Ok(BuiltWeld { bodies: vec![body], notices: passes_not_shown() });
    }
    let area = picked(s, "area", parts)?;
    let order = named(&[&groove]);
    let [a, b] = order[..] else {
        return Err(WeldBuildRefusal::Picks("a butt weld needs faces or edges of two plates in `groove`"));
    };
    let outer = |part: usize| area.iter().filter(|p| p.part == part).map(|p| p.index).collect::<Vec<_>>();
    let ((oa, fa), (ob, fb)) = (plate(parts[a].1, &groove, a, outer(a), parts[b].1)?, plate(parts[b].1, &groove, b, outer(b), parts[a].1)?);
    if s.add_fillet {
        return Err(WeldBuildRefusal::NotBuiltYet("a butt weld's added fillet from the saved weld"));
    }
    let depth = if s.penetration == "partial" { Some(size(s, "s")?) } else { None };
    let options = FillOptions { face: contour(s), second_face: None, depth };
    let groove_notes = |notes: Vec<WeldNote>| notes.into_iter().map(WeldNotice::Groove).chain(passes_not_shown()).collect();
    // a joint with no groove (square ends touching): its flat mark on each side it has
    let unmarked = |ng: Box<NoGroove>| -> Result<BuiltWeld> {
        let mut bodies = vec![ng.mark(&ng.arrow, ng.arrow.mark_width(), MARK_HEIGHT)?];
        if let Some(other) = &ng.other {
            bodies.push(ng.mark(other, other.mark_width(), MARK_HEIGHT)?);
        }
        Ok(BuiltWeld { bodies, notices: groove_notes(ng.notes) })
    };
    let backing = picked(s, "backing", parts)?;
    if oa.len() > 1 || ob.len() > 1 {
        if !backing.is_empty() {
            return Err(WeldBuildRefusal::NotBuiltYet("a bent groove on a backing strip"));
        }
        let picks = [&BentPick { part: parts[a].1, faces: &fa, outer: &oa }, &BentPick { part: parts[b].1, faces: &fb, outer: &ob }];
        let g = bent_groove_weld(picks, &options)?;
        let notices = groove_notes(g.notes());
        return Ok(BuiltWeld { bodies: vec![g.body], notices });
    }
    let [Some(&oa0), Some(&ob0)] = [oa.first(), ob.first()] else {
        return Err(WeldBuildRefusal::Picks("a butt weld needs each plate's face on the arrow side"));
    };
    let (left, right) = (GroovePick { part: parts[a].1, faces: &fa, outer: oa0 }, GroovePick { part: parts[b].1, faces: &fb, outer: ob0 });
    let mut touching = vec![parts[a].1, parts[b].1];
    let g = match backing.first() {
        Some(strip) => {
            touching.push(parts[strip.part].1);
            match groove_weld_on_backing([&left, &right], &options, Backing { part: parts[strip.part].1, face: strip.index }) {
                Ok(g) => g,
                Err(GrooveRefusal::NoGroove(ng)) => return unmarked(ng),
                Err(e) => return Err(e.into()),
            }
        }
        // a plate that ends before the other: welded up to its end, with a note (T208)
        None => match groove_weld_to_part_end([&left, &right], &options) {
            Ok(g) => g,
            Err(GrooveRefusal::NoGroove(ng)) => return unmarked(ng),
            // round tubes end to end: the groove turned about their axis
            Err(e @ (GrooveRefusal::OuterFaceNotPlane { .. } | GrooveRefusal::GrooveFaceNotStraight { .. })) => {
                let r = match revolved_groove_weld([&left, &right], &options) {
                    Ok(r) => r,
                    // the turned groove's fill refused: its words, with the size that builds
                    Err(fill @ RevolvedRefusal::Groove(GrooveRefusal::Fill { .. })) => return Err(fill.into()),
                    Err(_) => return Err(e.into()),
                };
                let notices = groove_notes(r.notes());
                return Ok(BuiltWeld { bodies: vec![r.body], notices });
            }
            Err(e) => return Err(e.into()),
        },
    };
    let notices = g.notes().into_iter().map(WeldNotice::Groove).collect();
    if wants_passes(s) {
        // no layout saved: one pass
        let layout: &[u32] = if s.passes.is_empty() { &[1] } else { &s.passes };
        let bodies = weld_passes(&g.body, &g.frame, &touching, layout)?.into_iter().map(|p| p.body).collect();
        return Ok(BuiltWeld { bodies, notices });
    }
    Ok(BuiltWeld { bodies: vec![g.body], notices })
}

/// One plate of a groove, part `part`, from its picks in `groove` (faces or edges, any order) and
/// its arrow-side faces picked in `area` (`outer`): its arrow-side faces and its groove faces.
/// With no `area` pick the face farthest from the `other` plate is the arrow side; a plate with
/// only its top face picked has its groove face found across its edge nearest the other plate
/// (picking rules, 30 Nov). Both are measured by the kernel exactly: each edge's middle on its own
/// curve, and that point's distance from the other plate's trimmed faces; a face reaches as far as
/// its farthest edge.
fn plate(body: &Body, groove: &[Picked], part: usize, outer: Vec<usize>, other: &Body) -> Result<(Vec<usize>, Vec<usize>)> {
    let adjacency = body.edge_faces_and_points();
    let mut faces: Vec<usize> = Vec::new();
    for p in groove.iter().filter(|p| p.part == part) {
        let found: Vec<usize> =
            if p.edge { adjacency.get(p.index).map(|(fs, _)| fs.iter().map(|&f| f as usize).collect()).unwrap_or_default() } else { vec![p.index] };
        faces.extend(found.into_iter().filter(|f| !outer.contains(f)));
    }
    let mut seen = Vec::new();
    faces.retain(|f| {
        if seen.contains(f) {
            false
        } else {
            seen.push(*f);
            true
        }
    });
    if !outer.is_empty() {
        return Ok((outer, faces));
    }
    // each edge's middle, exact on its curve, and its exact distance from the other plate
    let offset_of = |e: usize| solidcraft_kernel::edge_middle_offset(body, e, other).ok().flatten().unwrap_or(f64::INFINITY);
    let offsets: Vec<f64> = (0..adjacency.len()).map(offset_of).collect();
    let offset = |e: usize| offsets.get(e).copied().unwrap_or(f64::INFINITY);
    let edges_of = |f: usize| adjacency.iter().enumerate().filter(move |(_, (fs, _))| fs.iter().any(|&g| g as usize == f));
    // how far a face reaches from the other plate: its farthest edge's middle
    let far = |f: usize| edges_of(f).map(|(e, _)| offset(e)).filter(|d| d.is_finite()).fold(f64::NEG_INFINITY, f64::max);
    let neighbours = |f: usize| {
        let mut out: Vec<usize> = Vec::new();
        for g in edges_of(f).flat_map(|(_, (fs, _))| fs.iter().map(|&g| g as usize)) {
            if g != f && !out.contains(&g) {
                out.push(g);
            }
        }
        out
    };
    let (outer, groove) = match faces[..] {
        [] => return Err(WeldBuildRefusal::Picks("a butt weld needs a face or an edge picked on each plate")),
        // the top face: its groove face is across its edge nearest the other plate
        [f] if neighbours(f).into_iter().any(|g| far(g) < far(f)) => {
            let nearest = edges_of(f).map(|(e, (fs, _))| (offset(e), fs)).filter(|(d, _)| d.is_finite()).min_by(|x, y| x.0.total_cmp(&y.0));
            (f, nearest.map(|(_, fs)| fs.iter().map(|&g| g as usize).filter(|&g| g != f).collect()).unwrap_or_default())
        }
        // the face across the gap: the arrow side is its largest neighbour
        [f] => {
            let area = |g: usize| body.face_area(g).ok().flatten().unwrap_or(0.0);
            let outer = neighbours(f).into_iter().max_by(|x, y| area(*x).total_cmp(&area(*y)));
            (outer.ok_or(WeldBuildRefusal::Picks("the face picked in the gap has no neighbour"))?, vec![f])
        }
        [first, ..] => {
            let outer = faces.iter().copied().max_by(|x, y| far(*x).total_cmp(&far(*y))).unwrap_or(first);
            (outer, faces.iter().copied().filter(|&g| g != outer).collect())
        }
    };
    if groove.is_empty() {
        return Err(WeldBuildRefusal::Picks("no groove face found on a plate: pick its face in the gap too"));
    }
    Ok((vec![outer], groove))
}

/// How far `p` is from `body`.
fn distance(body: &Body, p: [f64; 3]) -> f64 {
    body.nearest_face(p.into()).map_or(f64::INFINITY, |(d, _)| d)
}

/// What a spot's or a seam's process makes of it (ISO 4063).
enum Heat {
    Resistance,
    Projection,
    Fusion(FusionShape),
}

fn heat(s: &WeldSettings) -> Result<Heat> {
    match s.process.as_deref() {
        None => Ok(Heat::Resistance),
        Some(p) if p.starts_with("23") => Ok(Heat::Projection),
        Some(p) if p.starts_with('2') => Ok(Heat::Resistance),
        Some(p) if p.starts_with("51") || p.starts_with("52") => Ok(Heat::Fusion(FusionShape::Tapered)),
        Some(p) if p.starts_with('1') => Ok(Heat::Fusion(FusionShape::Straight)),
        Some(_) => Err(WeldBuildRefusal::NotBuiltYet("a spot or seam weld of this process")),
    }
}

fn spot_look(s: &WeldSettings) -> SpotLook {
    match s.spot_look.as_str() {
        "ball" => SpotLook::Ball,
        "marks_ball" => SpotLook::MarksSmallBall,
        "marks_pin" => SpotLook::MarksThinPin,
        "pin" => SpotLook::MarksPinConcaveEnds,
        "dent" => SpotLook::Dent,
        _ => SpotLook::Marks,
    }
}

/// What a resistance seam shows, from the look saved for spots and seams alike (T353): `ball` the
/// nugget alone, `marks_ball` the marks and the nugget, anything else the marks; the nugget's depth
/// is `nugget_depth`, else [`NUGGET_DEPTH`].
fn seam_shows(s: &WeldSettings) -> SeamShows {
    let depth = s.nugget_depth.unwrap_or(NUGGET_DEPTH);
    match s.spot_look.as_str() {
        "ball" => SeamShows::Nugget { depth },
        "marks_ball" => SeamShows::MarksAndNugget { depth },
        _ => SeamShows::Marks,
    }
}

/// The sheets a spot or a seam goes through, from its picks in `own` and `area`, and where each
/// part is among them.
fn stack<'a>(own: &[Picked], area: &[Picked], parts: &[(&str, &'a Body)]) -> (Vec<usize>, Vec<&'a Body>) {
    let order = named(&[own, area]);
    let sheets = order.iter().map(|&i| parts[i].1).collect();
    (order, sheets)
}

fn place(order: &[usize], part: usize) -> usize {
    order.iter().position(|&i| i == part).unwrap_or(0)
}

/// The sheets of a spot at `at` on face `face` of `top`, `top` first: the other sheets the weld
/// names, else the parts the spot's line meets within [`STACK_REACH`] going into the stack,
/// nearest first, found by the kernel's exact ray from the place along the face's inward normal
/// (picking rules: one click on the top sheet is enough).
fn spot_stack(top: usize, face: usize, named_sheets: &[usize], at: [f64; 3], parts: &[(&str, &Body)]) -> Result<Vec<usize>> {
    let mut order: Vec<usize> = named_sheets.iter().copied().filter(|&i| i != top).collect();
    if order.is_empty() {
        let out = parts[top].1.face_normal_at(face, at.into())?.ok_or(WeldBuildRefusal::Picks("the spot's place is not on the face picked"))?;
        let inward = [-out.x, -out.y, -out.z];
        let mut hits: Vec<(f64, usize)> = Vec::new();
        for i in (0..parts.len()).filter(|&i| i != top) {
            let near = parts[i].1.face_hits_by_ray(at, inward)?.into_iter().map(|h| h.distance).min_by(f64::total_cmp);
            if let Some(d) = near
                && d <= STACK_REACH
            {
                hits.push((d, i));
            }
        }
        hits.sort_by(|x, y| x.0.total_cmp(&y.0));
        order = hits.into_iter().map(|(_, i)| i).collect();
    }
    order.insert(0, top);
    Ok(order)
}

/// `resolve` on the sheets of a spot at `at` on face `face` of `top` ([`spot_stack`]), and the
/// parts they are, `top` first; on sheets found (not picked), the nearest one only when the stack
/// does not take it.
fn on_stack<T>(
    top: usize,
    face: usize,
    named_sheets: &[usize],
    picked_below: bool,
    at: [f64; 3],
    parts: &[(&str, &Body)],
    resolve: impl Fn(&[&Body]) -> Result<T>,
) -> Result<(T, Vec<usize>)> {
    let order = spot_stack(top, face, named_sheets, at, parts)?;
    if order.len() < 2 {
        return Err(WeldBuildRefusal::Picks("no sheet found under the spot: pick a face of the sheet below too"));
    }
    let sheets: Vec<&Body> = order.iter().map(|&i| parts[i].1).collect();
    match resolve(&sheets) {
        Ok(t) => Ok((t, order)),
        Err(_) if !picked_below && sheets.len() > 2 => Ok((resolve(&sheets[..2])?, order[..2].to_vec())),
        Err(e) => Err(e),
    }
}

/// A resistance spot's site.
enum SpotOn {
    /// Where the sheets touch along the spot's line (flush, a face tilted, or curved):
    /// [`spot_site_curved`]'s, built exactly on the faces, with the tilts told.
    Exact { site: SpotSite, notices: Vec<SpotNotice> },
    /// On flat sheets apart or pressed together (W24): [`spot_site_as_found`]'s.
    Found(SpotFound),
}

/// Whether `notices` put a sheet past the stack's second apart from or pressed into the one
/// before it: on sheets found by the spot's line (not picked), that sheet is another part, not
/// one of the stack.
fn apart_past_second(notices: &[SpotNotice]) -> bool {
    notices.iter().any(|n| matches!(*n, SpotNotice::Gap { sheet, .. } | SpotNotice::Overlap { sheet, .. } if sheet >= 2))
}

/// The site of a resistance spot of `d` at `at` on face `face` of the first of `sheets`: as found
/// (#24180 W24) on flat sheets, where the agreed rule is that inside the zone tolerance the joint
/// counts as flush, beyond it the spot builds with a notice: where the sheets touch (a face tilted
/// at most) on [`spot_site_curved`]'s site, built exactly on the faces, else fitted across the
/// gaps; on curved sheets [`spot_site_curved`]'s, a gap or an overlap there refused with the size
/// measured and the fix.
fn resistance_spot_site(sheets: &[&Body], face: usize, at: [f64; 3], d: f64) -> Result<SpotOn> {
    match spot_site_as_found(sheets, 0, face, at, d) {
        // touching, square or tilted: the curved site builds on the faces exactly
        Ok(found) => match spot_site_curved(sheets, 0, face, at, d) {
            Ok(site) => Ok(SpotOn::Exact { site, notices: found.notices }),
            Err(SpotRefusal::SheetsApart { .. } | SpotRefusal::SheetsOverlap { .. }) => Ok(SpotOn::Found(found)),
            Err(e) => Err(e.into()),
        },
        Err(SpotRefusal::FaceNotFlat { .. }) => match spot_site_curved(sheets, 0, face, at, d) {
            Ok(site) => Ok(SpotOn::Exact { site, notices: Vec::new() }),
            Err(refused @ (SpotRefusal::SheetsApart { .. } | SpotRefusal::SheetsOverlap { .. })) => {
                Err(apart_on_curved(sheets, 0, face, at, d)?.unwrap_or(refused).into())
            }
            Err(e) => Err(e.into()),
        },
        Err(e) => Err(e.into()),
    }
}

/// `notice` (sheets by their place in `order`) as the weld's notice, naming the part.
fn fit_up(notice: SpotNotice, projection: Option<usize>, order: &[usize], parts: &[(&str, &Body)]) -> WeldNotice {
    let sheet = match notice {
        SpotNotice::Gap { sheet, .. } | SpotNotice::Overlap { sheet, .. } | SpotNotice::Tilted { sheet, .. } => sheet,
    };
    let part = order.get(sheet).and_then(|&i| parts.get(i)).map_or_else(String::new, |(name, _)| (*name).to_string());
    WeldNotice::FitUp { part, projection, notice }
}

fn spot(s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
    let points = picked(s, "point", parts)?;
    let area = picked(s, "area", parts)?;
    if points.iter().any(|p| p.edge) {
        return Err(WeldBuildRefusal::Picks("a spot is picked on a face or at a point, not on an edge"));
    }
    let fixed = fixed(s, "point");
    // the top sheet: the first part picked, else the part the first point lies on
    let top = match (points.first(), fixed.first()) {
        (Some(p), _) => p.part,
        (None, Some(&q)) => (0..parts.len())
            .find(|&i| distance(parts[i].1, q) <= TOUCH)
            .ok_or(WeldBuildRefusal::Picks("the point picked for a spot is on no part"))?,
        (None, None) => return Err(WeldBuildRefusal::Picks("a spot weld needs a place on the top sheet in `point`")),
    };
    let body = parts[top].1;
    // the places: points picked (vertices, sketch points) replace the clicks on the top sheet
    let places: Vec<(usize, [f64; 3])> = if fixed.is_empty() {
        points.iter().filter(|p| p.part == top).map(|p| Ok((p.index, at(p)?))).collect::<Result<_>>()?
    } else {
        fixed
            .iter()
            .map(|&q| {
                let on = points
                    .iter()
                    .find(|p| p.part == top)
                    .map(|p| p.index)
                    .filter(|&f| body.point_lies_on_face(f, q.into(), TOUCH).ok().flatten().is_some());
                let face = on.or_else(|| body.face_within(q.into(), TOUCH).ok().flatten());
                let face = face.ok_or(WeldBuildRefusal::Picks("a point picked for a spot is not on the top sheet"))?;
                // the point taken onto the face, as the builder checks it there
                let onto = body.point_lies_on_face(face, q.into(), TOUCH).ok().flatten().map_or(q, |v| [v.x, v.y, v.z]);
                Ok((face, onto))
            })
            .collect::<Result<_>>()?
    };
    let named_sheets = named(&[&points, &area]);
    let picked_below = named_sheets.iter().any(|&i| i != top);
    let d = size(s, "d")?;
    let mut built = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
    match heat(s)? {
        Heat::Resistance => {
            for &(face, at) in &places {
                // as found (W24) on flat sheets, else on curved ones; on sheets found (not picked),
                // one apart past the second is not of the stack
                let (on, order) = on_stack(top, face, &named_sheets, picked_below, at, parts, |sheets| {
                    let on = resistance_spot_site(sheets, face, at, d)?;
                    match &on {
                        SpotOn::Found(found) if !picked_below && apart_past_second(&found.notices) => {
                            Err(WeldBuildRefusal::Picks("a sheet found under the spot lies apart from the stack"))
                        }
                        _ => Ok(on),
                    }
                })?;
                let sheets: Vec<&Body> = order.iter().map(|&i| parts[i].1).collect();
                match on {
                    SpotOn::Exact { site, notices } => {
                        let style = spot_look(s).style().within(d, site.room);
                        built.bodies.extend(spot_weld_on(&sheets, &site, d, style)?.into_iter().map(|x| x.body));
                        built.notices.extend(notices.iter().map(|&n| fit_up(n, None, &order, parts)));
                    }
                    SpotOn::Found(found) => {
                        let style = spot_look(s).style().within(d, found.site.room);
                        let thicknesses = found.site.sheets.iter().map(|x| x.thickness).collect();
                        let spot = SpotWeld { at: found.site.at, normal: found.site.normal, thicknesses, diameter: d, style };
                        built.bodies.extend(spot_weld_fitted(&spot, &found.fit)?.into_iter().map(|x| x.body));
                        built.notices.extend(found.notices.iter().map(|&n| fit_up(n, None, &order, parts)));
                    }
                }
            }
        }
        Heat::Fusion(shape) => {
            for &(face, at) in &places {
                let (site, _) = on_stack(top, face, &named_sheets, picked_below, at, parts, |sheets| Ok(spot_site(sheets, 0, face, at, d)?))?;
                let thicknesses = site.sheets.iter().map(|x| x.thickness).collect();
                let weld = FusionWeld { start: site.at, path: Vec::new(), normal: site.normal, thicknesses, width: d, shape, depth: FUSION_DEPTH };
                let f = fusion_weld(&weld)?;
                built.bodies.extend(f.pieces.into_iter().map(|x| x.body));
                built.notices.extend(f.notices.into_iter().map(WeldNotice::Seam));
            }
        }
        Heat::Projection => {
            let [(face, first), ..] = places[..] else {
                return Err(WeldBuildRefusal::Picks("a projection weld needs its projections picked"));
            };
            if places.iter().any(|(f, _)| *f != face) {
                return Err(WeldBuildRefusal::Picks("a projection weld's projections are picked on one face"));
            }
            let projections = places.iter().map(|&(_, at)| Projection { at, shape: ProjectionShape::Round { d1: d } }).collect::<Vec<_>>();
            let mut order = spot_stack(top, face, &named_sheets, first, parts)?;
            // the dimple on the picked face, the first sheet's outer face; as found (W24)
            let weld = |order: &[usize]| {
                let sheets: Vec<&Body> = order.iter().map(|&i| parts[i].1).collect();
                projection_weld_as_found(&sheets, 0, face, &projections, Some(SpotSide::Lower))
            };
            let mut found = weld(&order)?;
            // on sheets found (not picked), one apart past the second is not of the stack
            if !picked_below && order.len() > 2 && apart_past_second(&found.notices.iter().map(|n| n.notice).collect::<Vec<_>>()) {
                order.truncate(2);
                found = weld(&order)?;
            }
            built.bodies.extend(found.pieces.into_iter().flatten().map(|x| x.body));
            built.notices.extend(found.notices.iter().map(|n| fit_up(n.notice, Some(n.projection), &order, parts)));
        }
    }
    if built.bodies.is_empty() {
        return Err(WeldBuildRefusal::Picks("a spot weld needs a place on the top sheet in `point`"));
    }
    Ok(built)
}

fn seam(s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
    let line = picked(s, "line", parts)?;
    let area = picked(s, "area", parts)?;
    let [first, rest @ ..] = &line[..] else {
        return Err(WeldBuildRefusal::Picks("a seam weld needs its path's corners as face picks in `line`"));
    };
    if rest.is_empty() || line.iter().any(|p| p.edge || p.part != first.part || p.index != first.index) {
        return Err(WeldBuildRefusal::Picks("a seam weld's path is two or more points picked on one face"));
    }
    let start = at(first)?;
    let path = rest.iter().map(|p| Ok(SeamPiece::Line { to: at(p)? })).collect::<Result<Vec<_>>>()?;
    let (order, sheets) = stack(&line, &area, parts);
    let picked_sheet = place(&order, first.part);
    let w = size(s, "w")?;
    match heat(s)? {
        Heat::Resistance => {
            // as found (W24) on flat sheets, on curved sheets (T343) where a face under it is not
            // flat
            let found = seam_site_as_found(&sheets, picked_sheet, first.index, start, &path, w)?;
            let seam = seam_weld_fitted(&sheets, &found, w, seam_shows(s))?;
            let fit = found.notices.iter().map(|&n| fit_up(n, None, &order, parts));
            Ok(BuiltWeld {
                bodies: seam.pieces.into_iter().map(|x| x.body).collect(),
                notices: seam.notices.into_iter().map(WeldNotice::Seam).chain(fit).collect(),
            })
        }
        Heat::Fusion(shape) => match fusion_seam_site(&sheets, picked_sheet, first.index, start, &path, w) {
            Ok(site) => {
                let thicknesses = site.sheets.iter().map(|x| x.thickness).collect();
                let weld = FusionWeld { start: site.start, path: site.path, normal: site.normal, thicknesses, width: w, shape, depth: FUSION_DEPTH };
                let f = fusion_weld(&weld)?;
                Ok(BuiltWeld {
                    bodies: f.pieces.into_iter().map(|x| x.body).collect(),
                    notices: f.notices.into_iter().map(WeldNotice::Seam).collect(),
                })
            }
            // no sheet lapped under the path: a stake weld into the web standing under the skin
            Err(e) if sheets.len() == 2 => {
                let (skin, web) = (sheets[picked_sheet], sheets[1 - picked_sheet]);
                let Ok(site) = stake_site(skin, first.index, web, start, &path, w, StakeTolerances::DEFAULT) else {
                    return Err(e.into());
                };
                let weld = StakeWeld { start: site.start, path: site.path, normal: site.normal, skin: site.skin, depth: site.skin, width: w, shape };
                let stake = stake_weld(&weld, skin, web)?;
                let notices = site.notices.into_iter().map(WeldNotice::Stake).chain(stake.notices.into_iter().map(WeldNotice::Seam)).collect();
                Ok(BuiltWeld { bodies: stake.pieces.into_iter().map(|x| x.body).collect(), notices })
            }
            Err(e) => Err(e.into()),
        },
        Heat::Projection => Err(WeldBuildRefusal::NotBuiltYet("a projection weld along a seam's path")),
    }
}

fn plug(s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
    let hole = picked(s, "hole", parts)?;
    let area = picked(s, "area", parts)?;
    if hole.iter().any(|p| p.edge) {
        return Err(WeldBuildRefusal::Picks("a plug weld is picked on its hole's wall (a face), not an edge"));
    }
    // the wall: the first curved face picked, else the first face
    let wall = *hole
        .iter()
        .find(|p| parts[p.part].1.planar_face(p.index).is_none())
        .or(hole.first())
        .ok_or(WeldBuildRefusal::Picks("a plug weld needs its hole's wall in `hole`"))?;
    let top = parts[wall.part].1;
    // the part below: the other part picked, else the part the hole looks down onto first, by the
    // kernel's exact ray down the hole from its rim, as the weld finds its floor (the wall alone is
    // enough)
    let below = match hole.iter().chain(&area).find(|p| p.part != wall.part) {
        Some(p) => p.part,
        None => {
            let mut nearest: Option<(f64, usize)> = None;
            for (i, (_, part)) in parts.iter().enumerate().filter(|(i, _)| *i != wall.part) {
                let Ok(Some(gap)) = gap_below(top, part, wall.index) else { continue };
                if gap <= BELOW_REACH && nearest.is_none_or(|(g, _)| gap < g) {
                    nearest = Some((gap, i));
                }
            }
            nearest.map(|(_, i)| i).ok_or(WeldBuildRefusal::Picks("no part found under the hole: pick a face of the part below too"))?
        }
    };
    let h = s.size.get("h").copied().unwrap_or(PROPOSED_CROWN);
    let face = match s.face.as_str() {
        "convex" => PlugFace::Convex { height: h, shape: None },
        "concave" => PlugFace::Concave { depth: h, shape: None },
        _ => PlugFace::Flush,
    };
    let p = plug_weld(top, parts[below].1, wall.index, &PlugStyle { face, fill: PlugFill::Full })?;
    Ok(BuiltWeld { bodies: vec![p.body], notices: p.gap.map(|gap| WeldNotice::PlugGap { gap }).into_iter().collect() })
}

/// The two parts a tack or an edge weld joins, and the joint of `kind` found between them that
/// its picks name.
fn joint_between<'a>(
    s: &WeldSettings,
    parts: &[(&str, &'a Body)],
    kind: Option<JointKind>,
    what: &'static str,
) -> Result<([&'a Body; 2], FoundJoint)> {
    let line = picked(s, "line", parts)?;
    let area = picked(s, "area", parts)?;
    let order = named(&[&line, &area]);
    let [a, b] = order[..] else {
        return Err(WeldBuildRefusal::Picks(what));
    };
    let pair = [parts[a].1, parts[b].1];
    let all: Vec<Picked> = line.into_iter().chain(area).collect();
    let joints = find_joints(pair, DEFAULT_REACH_MM)?;
    let joint = nearest(&joints, kind, &all, a).cloned().ok_or(WeldBuildRefusal::Picks("no joint found between the two parts picked"))?;
    Ok((pair, joint))
}

fn tack(s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
    let (pair, joint) = joint_between(s, parts, None, "a tack weld needs faces of the two parts it joins")?;
    let length = size(s, "l")?;
    let placement = match s.tack_mode.as_str() {
        "count" => {
            let n = size(s, "n")?;
            // validated a whole number; at most what a tack weld takes
            TackPlacement::Count { count: n.clamp(0.0, 1e6) as usize, length }
        }
        "points" => TackPlacement::Points { length, points: fixed(s, "point") },
        _ => TackPlacement::Pitch { length, pitch: size(s, "e")? },
    };
    let t = tack_weld(&TackJoint::found(pair, &joint)?, &placement)?;
    Ok(BuiltWeld { bodies: t.bodies, notices: t.notices.into_iter().map(WeldNotice::Tack).collect() })
}

/// How an edge weld's cap turns its path's corners: following the material (a mitre at a square
/// corner) unless the user asked to wrap them round.
fn corner_of(s: &WeldSettings) -> EdgeCorner {
    if s.wrap_corners { EdgeCorner::Wrap } else { EdgeCorner::Material }
}

fn edge(s: &WeldSettings, parts: &[(&str, &Body)], level: Level) -> Result<BuiltWeld> {
    let what = "an edge weld from the saved weld joins two plates: faces of both in `area`";
    // `h` and `c` together: `h` the face's height at its highest, `c` its bulge (convex) or dip
    // (concave) from its toes. `h` alone keeps its older meaning: a convex face's height, a concave
    // face's dip below its toes with the flush mark in its middle; `c` alone is the same. Neither:
    // a convex cap at a quarter of its width (Q169), a concave dip of 1 mm.
    let (h, c) = (s.size.get("h").copied(), s.size.get("c").copied());
    let face = match (s.face.as_str(), h, c) {
        ("flat", ..) => Some(EdgeFace::Flush),
        ("concave", Some(height), Some(c)) => Some(EdgeFace::Crowned { height, crown: -c }),
        ("concave", h, c) => Some(EdgeFace::Concave { depth: h.or(c).unwrap_or(FACE_HEIGHT) }),
        (_, Some(height), Some(crown)) => Some(EdgeFace::Crowned { height, crown }),
        (_, h, c) => h.or(c).map(|height| EdgeFace::Convex { height }),
    };
    // a flush tab in a slot: a cap round it on top, with the face asked
    let tops: Vec<Picked> = picked(s, "line", parts)?.into_iter().chain(picked(s, "area", parts)?).collect();
    if let Some((slot, plate)) = slot_of(parts, &tops) {
        let body = slot_cap(&slot, parts[plate].1, s.size.get("w").copied(), face, corner_of(s))?;
        return Ok(BuiltWeld { bodies: vec![body], notices: Vec::new() });
    }
    let (pair, joint) = joint_between(s, parts, Some(JointKind::Flush), what)?;
    let end = match s.ends.as_str() {
        "tapered" => EdgeEnd::Taper,
        "rounded" => EdgeEnd::Round,
        _ => EdgeEnd::Square,
    };
    let side = match (s.both_sides, s.side.as_str()) {
        (true, _) => EdgeSide::Both,
        (false, "other") => EdgeSide::Other,
        _ => EdgeSide::Arrow,
    };
    let width = s.size.get("w").copied();
    let welds = edge_weld_found_as(pair, &joint, &EdgeAsked { face, ends: [end; 2], side, width }, s, level)?;
    let (mut bodies, mut notices) = (Vec::new(), Vec::new());
    for e in welds {
        bodies.push(e.body);
        notices.extend(e.notices.into_iter().map(WeldNotice::Edge));
    }
    Ok(BuiltWeld { bodies, notices })
}

fn surfaced(s: &WeldSettings, parts: &[(&str, &Body)], level: Level) -> Result<BuiltWeld> {
    let area = picked(s, "area", parts)?;
    let [part] = named(&[&area])[..] else {
        return Err(WeldBuildRefusal::Picks("a surfacing weld needs face picks on one part in `area`"));
    };
    let points = area.iter().map(at).collect::<Result<Vec<_>>>()?;
    let rows = s.size.get("w").map(|&width| Rows { width, overlap: s.overlap.map_or(ROW_OVERLAP, |o| o / width), along: None });
    let style = SurfacingStyle { thickness: size(s, "t")?, layers: 1, edges: LayerEdges::Rounded, rows };
    let f = surfacing(parts[part].1, &points, None, &style, s, level)?;
    Ok(BuiltWeld { bodies: f.layers, notices: f.notices.into_iter().map(WeldNotice::Surfacing).collect() })
}

fn stud(s: &WeldSettings, parts: &[(&str, &Body)], level: Level) -> Result<BuiltWeld> {
    let ring = picked(s, "ring", parts)?;
    let base = picked(s, "point", parts)?.into_iter().chain(picked(s, "area", parts)?).find(|p| !p.edge && ring.iter().all(|r| r.part != p.part));
    let Some(base) = base else {
        return Err(WeldBuildRefusal::Picks("a stud weld needs the face it stands on in `point` or `area`"));
    };
    let process = match s.process.as_deref() {
        Some(p) if p.starts_with("784") => StudProcess::ShortCycle,
        Some(p) if p.starts_with("786") => StudProcess::TipIgnition,
        _ => StudProcess::DrawnArc,
    };
    let plate = parts[base.part].1;
    let stud = match ring[..] {
        [r] if r.edge => stud_site_from_edge(parts[r.part].1, r.index, plate, base.index, process, None, s, level)?,
        [r] => stud_site_from_side(parts[r.part].1, r.index, plate, base.index, process, None, s, level)?,
        [] => stud_site_at_point(plate, base.index, at(&base)?, size(s, "d")?, process, None, s, level)?,
        _ => return Err(WeldBuildRefusal::Picks("a stud weld takes one pick of its stud in `ring`")),
    };
    Ok(BuiltWeld { bodies: vec![stud.body], notices: stud.notices.into_iter().map(WeldNotice::Stud).collect() })
}

#[cfg(test)]
#[path = "weld_build_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
