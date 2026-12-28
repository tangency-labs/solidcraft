//! Every weld type built from its saved settings (T293, #15130): one entry point, [`build_weld`],
//! reads a weld's settings (its type, picks and sizes, [`WeldSettings`]) and the parts its picks
//! name, hands them to that type's builder and gives back the weld's bodies and what the user is
//! told, or the builder's refusal (which names the size that fits where the builder finds one).
//! Nothing else dispatches on the weld type: the app's `weld.create` and a weld rebuilt after its
//! parts changed both come here.
//!
//! The record's types are fillet, butt, edge, plug, spot, seam, stud, surfacing and tack. The ISO
//! 4063 process picks among the welds a spot or a seam can be: none, 2x or 41 (ultrasonic) a
//! resistance weld, 23 a projection weld (spots only), 1x (arc), 43 (friction stir), 51 (electron
//! beam) and 52 (laser) a fusion weld, tapered for the beams and the friction stir pin and straight
//! for arc (Q132–Q134); a fusion seam on a skin over a web is a stake weld.
//! Passes are shown on straight grooves, on fillet beads along straight joints (in lengths, on
//! both sides, the far side all around) and on fillet rings round a tube or a stud; on other
//! welds the weld builds with [`WeldNotice::PassesNotShown`]. A weld taller than
//! one pass lays is laid in passes by itself ([`WeldNotice::PassesByThemselves`]).
//!
//! How each type reads its picks (an edge or face pick names its part, the part's record index
//! and the point picked; a fixed point names none):
//!
//! | Type      | Picks                                                                                    |
//! |-----------|------------------------------------------------------------------------------------------|
//! | fillet    | `line`: edge picks, or face picks in pairs (the first leg's face first); the parts named   |
//! | butt      | `groove`: faces or edges of the two plates, any order (a plate's top face alone: its groove face is found); `area`: a plate's arrow-side faces where they are not found (several on a bent part); `backing`: the strip's face; a flare groove (`flare_bevel`, `flare_v`): `groove`, a face pick on the round and one on the plate or the other round, on the side welded |
//! | spot    | `point`: a face pick per spot on the top sheet, or fixed points on it; `area`: the other sheets, else they are found under the place |
//! | seam      | `line`: face picks on the picked sheet, the path's corners in order; `area`: the other sheets |
//! | plug      | `hole`: the hole's wall or rim, or the plate's face round it (of several holes the one nearest the click); `area` or `hole`: a face of the part below, else it is found under the hole |
//! | tack      | `line` / `area`: faces of the two parts (the joint is found between them); `point`: fixed points (points mode) |
//! | edge      | `area` / `line`: faces or edges of the two plates (each pick's flush joint is found between them; runs that meet end to end are one weld round the plates' corner) |
//! | surfacing | `area`: face picks on the one part surfaced                                              |
//! | stud      | `ring`: the stud's foot edge or side face (none: a stud of size `d` at the point); `point` / `area`: the face it stands on |
//!
//! A butt or edge weld whose two picks are the tops of a tab through a slot, flush with the plate
//! (T264), runs all round the slot ([`crate::weld_tab_slot`]): the butt weld fills the clearance
//! through the plate (with none, a flat mark round the tab), the edge weld caps it on top.

use crate::weld_plug::{is_bore, is_bore_round, walled_by};
use crate::weld_tab_slot::slot_crowned;
use cad_geom::bend_end::{EndSection, ReliefCorner};
use cad_geom::circle_points;
use cad_geom::det::DetMath;
use cad_geom::section_points::counter_clockwise;
use cad_geom::track::{self, Track};
use cad_geom::turned_wall::{Rim, TurnedWall, circles};
use solidcraft_geom::PlaneGeom;
use solidcraft_kernel::api::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::bead::End;
use solidcraft_kernel::{
    Body, BoolOp, Contour, EdgeCurveKind, FaceSurface, FillOptions, KernelError, PathSeg, extrude_planar_regions, face_surface, fill_channel, revolve,
};

mod arc;
mod arrow_side;
mod behind;
mod bends;
mod beside;
mod blended_run;
mod box_corner;
mod broken_ring;
mod broken_round;
mod broken_seam;
mod carried;
mod clear;
mod contact;
mod corner_fill;
mod corner_look;
mod corners;
mod covered;
mod crossing;
pub mod curved;
mod deep;
pub(crate) mod direct;
mod edge_break;
mod edge_corner;
mod edge_round;
mod edge_stack;
mod face_fit;
mod fitted;
mod float_fill;
mod floor_slits;
mod flush_corner;
mod folded;
mod foot;
mod foot_picks;
mod gapped;
mod heels;
mod hem;
mod hollow;
mod leaning;
mod lengths;
mod lying;
mod lying_ring;
mod meant;
mod mitre;
mod on_round;
mod one_by_one;
mod one_face;
mod one_foot;
mod open_corner;
mod open_foot;
mod over_corner;
mod over_round;
mod partly_off;
mod pieces;
pub(crate) mod plate_edge;
mod relief;
mod rolled;
mod round_groove;
mod round_joint;
mod round_lap;
mod run_into;
mod sawn;
mod seam;
mod seam_face;
mod seam_openings;
mod shell;
mod side_by_side;
mod side_foot;
mod size_side;
mod sized;
mod slits;
mod slots;
mod square_seam;
mod stack;
mod steps;
mod sunk;
mod surfaces;
mod through;
mod tight_bends;
mod told;
mod touching;
mod tube_groove;
mod walls;
mod whole_faces;

mod through_foot;
mod tilted_edge;
mod toe_openings;
pub use toe_openings::in_words;
pub(crate) mod toe_runs;

#[cfg(test)]
pub(crate) use contact::boundary_points;
pub use contact::{WeldEdit, WeldTask, build_weld_with, curved_joint_ends, curved_joint_roots, fillet_joint_roots};
pub(crate) use deep::thickness as thick_beside;
pub(crate) use float_fill::in_halves;
pub use foot_picks::{chain_face_picks, on_one_side, open_edges};
pub use hollow::on_hollow;
pub(crate) use leaning::NO_ROOT_IN_THE_BORE;
pub use mitre::on_mitre;
pub use one_foot::one_foot_clicked;
pub(crate) use partly_off::grows;
pub use side_by_side::rods_as_flare;
pub use size_side::fillet_legs_per_throat;
pub(crate) use whole_faces::asked as asked_whole;
pub use whole_faces::{one_in_halves, one_in_pieces};

pub(crate) use corner_fill::clicked_from;
pub use corner_fill::{CornerMeet, corner_sides, corner_sides_kept, corners_meet};
pub(crate) use side_foot::as_edges;

use crate::up_to;
use crate::weld::{WeldPick, WeldRecord, WeldSettings};
use crate::weld_edge::{
    EDGE_MELT, EdgeAsked, EdgeCorner, EdgeCorners, EdgeEnd, EdgeFace, EdgeNotice, EdgeRefusal, EdgeSide, edge_weld_found_as, proposed_height,
};
use crate::weld_fillet::{
    FilletFace, FilletNotice, FilletPick, FilletSize, FilletWeld, OutsideCorner, OutsideCorners, Row as LengthRow, RowSection, fillet_weld, openings,
};

/// A fillet's corner as saved (`corners`): mitred, else wrapped (rounded is wrapped on a fillet,
/// whose root runs on the corner).
fn fillet_corner(saved: &str) -> OutsideCorner {
    if saved == "mitred" { OutsideCorner::Mitre } else { OutsideCorner::Wrap }
}
use crate::weld_fillet_apart::{fillet_weld_between_joints_shaped, fillet_weld_between_shaped};
use crate::weld_flare::{FlareRefusal, round_and_flat, rounds_side_by_side};
use crate::weld_float::{
    FloatPath, FloatSection, edge_section, exact_path, float_layer, float_region, float_tacks, float_weld_ended, groove_sections, path_course,
    path_length, station, sub_path, up_at,
};
use crate::weld_fusion::{FusionRefusal, FusionShape, FusionWeld, fusion_seam_site, fusion_weld};
use crate::weld_groove::{
    Backing, GroovePick, GrooveRefusal, GrooveWeld, MARK_HEIGHT, NoGroove, Stretch, TFillet, WeldNote, groove_fillet_weld, groove_weld_on_backing,
    groove_weld_over, groove_weld_to_part_end_at_gap, joint_run, lowest, weld_note,
};
use crate::weld_groove_bent::{BentPick, BentRefusal, bent_back_run, bent_groove_weld, bent_one_way};
use crate::weld_groove_revolved::{RevolvedRefusal, revolved_groove_fillet_fill};
use crate::weld_joints::{DEFAULT_REACH_MM, FoundJoint, JointKind, cut, find_joints, find_sunk_joints};
use crate::weld_mitre::{MITRE_TOES, MitreFace, MitreRefusal, MitreRun, mitre_weld, touching_mitre};
use crate::weld_passes::{PassRefusal, Section, auto_layout, check_layout, pass_limits};
use crate::weld_plug::{PROPOSED_CROWN, PlugFace, PlugFill, PlugRefusal, PlugStyle, gap_below, shut_weld};
use crate::weld_projection::{Projection, ProjectionRefusal, ProjectionShape, projection_weld_as_found};
use crate::weld_seam::{NUGGET_DEPTH, SeamNotice, SeamPiece, SeamRefusal, SeamShows, Turn, seam_site_as_found, seam_weld_fitted};
use crate::weld_spot::{
    SpotFound, SpotLook, SpotNotice, SpotRefusal, SpotSide, SpotSite, SpotWeld, apart_on_curved, spot_site, spot_site_as_found, spot_site_curved,
    spot_weld_fitted, spot_weld_on,
};
use crate::weld_stake::{StakeNotice, StakeRefusal, StakeTolerances, StakeWeld, stake_site, stake_weld};
use crate::weld_stud::{StudNotice, StudProcess, StudRefusal, stud_site_at_point, stud_site_from_edge, stud_site_from_side};
use crate::weld_surfacing::{LayerEdges, Rows, SurfacingNotice, SurfacingRefusal, SurfacingStyle, surfacing};
use crate::weld_tab_slot::{SlotRefusal, TabInSlot, slot_cap, slot_cap_told, slot_groove, slot_groove_capped, tab_in_slot, tab_in_slot_by_edge};
use crate::weld_tack::{TackJoint, TackNotice, TackPlacement, TackRefusal, tack_spans, tack_weld};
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
/// How far under a plug's hole, down the hole from its rim, a part not picked is of its stack, and the
/// part below whichever of the plate's holes was clicked; farther off as [`plug_site`] says (mm).
pub(crate) const BELOW_REACH: f64 = 2.0;

/// A weld built: its bodies, for display, and what the user is told.
pub struct BuiltWeld {
    pub bodies: Vec<Body>,
    pub notices: Vec<WeldNotice>,
}

/// A fixed text of the builders (a standard's clause, a corner's kind). Under a name of its own: serde's
/// derive takes a field written `&'static str` for one it can only read from static data.
pub type Fixed = &'static str;

/// The most new [`Fixed`] texts one file may bring, and the longest (bytes): far more than the builders have,
/// and a bound on what a hostile file can make the app keep.
const FIXED_TEXTS: (usize, usize) = (512, 512);

thread_local! {
    /// How many new texts the file being read has brought.
    static NEW_TEXTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Before the notices of another file are read, on the thread that reads them: it may bring its own texts,
/// however many the files before it brought.
pub fn start_reading() {
    NEW_TEXTS.set(0);
}

/// `text`, read from a file, as a [`Fixed`] one: each distinct text is kept once, for good.
fn kept_text<E: serde::de::Error>(text: String) -> std::result::Result<Fixed, E> {
    static KEPT: std::sync::Mutex<std::collections::BTreeSet<Fixed>> = std::sync::Mutex::new(std::collections::BTreeSet::new());
    let mut kept = KEPT.lock().map_err(E::custom)?;
    if let Some(known) = kept.get(text.as_str()) {
        return Ok(*known);
    }
    if NEW_TEXTS.get() >= FIXED_TEXTS.0 || text.len() > FIXED_TEXTS.1 {
        return Err(E::custom("too many texts, or too long a one"));
    }
    let text: Fixed = Box::leak(text.into_boxed_str());
    kept.insert(text);
    NEW_TEXTS.set(NEW_TEXTS.get() + 1);
    Ok(text)
}

/// Reads a [`Fixed`] text of a saved notice.
pub(crate) fn read_fixed<'de, D: serde::Deserializer<'de>>(from: D) -> std::result::Result<Fixed, D::Error> {
    kept_text(serde::Deserialize::deserialize(from)?)
}

/// [`read_fixed`], where there may be none.
pub(crate) fn fixed_or_none<'de, D: serde::Deserializer<'de>>(from: D) -> std::result::Result<Option<Fixed>, D::Error> {
    <Option<String> as serde::Deserialize>::deserialize(from)?.map(kept_text).transpose()
}

/// [`read_fixed`], of a limit and the table that gives it.
fn fixed_limit<'de, D: serde::Deserializer<'de>>(from: D) -> std::result::Result<Option<(f64, Fixed)>, D::Error> {
    let read = <Option<(f64, String)> as serde::Deserialize>::deserialize(from)?;
    read.map(|(limit, table)| kept_text(table).map(|table| (limit, table))).transpose()
}

/// Something about a weld that builds the user should know, in its builder's words. Saved with the weld's
/// finished beads (W206): its symbol and `weld.status` read it, so a weld opened with them needs no build.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum WeldNotice {
    Fillet(crate::weld_fillet::FilletNotice),
    /// A fillet across a gap between two parts.
    FilletApart(crate::weld_fillet_apart::FilletNotice),
    Groove(WeldNote),
    /// A resistance seam's, a fusion weld's or a stake weld's path.
    Seam(SeamNotice),
    Stake(StakeNotice),
    Edge(EdgeNotice),
    /// All around a foot whose ends are flush with the part it stands on (FO25): nothing past its
    /// ends to weld round them, so a bead lies along each side only.
    AroundEndsFlush,
    /// All around a foot with `sides` sides that have no corner for a fillet (flush with the other
    /// part's edge, or past it): the bead goes round the others (B14-8).
    AroundSidesFlush {
        sides: usize,
    },
    Stud(StudNotice),
    Surfacing(SurfacingNotice),
    Tack(TackNotice),
    /// No part lies under a plug weld's hole within reach: it is filled shut from end to end (W135),
    /// told as the part below may be missing or moved by mistake.
    PlugShut,
    /// No hole of a plug weld is filled as asked: `full`, each to its top though a depth was asked;
    /// `flat`, each flush though a curved face was. Its symbol follows ([`WeldSettings::as_built`]).
    PlugDrawn {
        full: bool,
        flat: bool,
    },
    /// The part below a plug weld lies `gap` under the hole: the gap is not filled.
    PlugGap {
        gap: f64,
    },
    /// `count` of a spot weld's spots find no sheet under them (none picked below, none within
    /// [`STACK_REACH`]): each is drawn as its mark on the picked sheet and joins nothing, so the
    /// weld does not count as built (`weld.status` says failed, with these words; WW3, 18 Dec).
    SpotJoinsNothing {
        count: usize,
    },
    /// An edge weld's runs close a loop round the plates: it runs all around and has no ends.
    AllAround,
    /// A hole lies under a toe of joint `joint`'s bead in the part named `part`, without crossing
    /// the joint: the bead is built over it (#24180 W19 item 2).
    HoleUnderToe {
        joint: usize,
        part: String,
    },
    /// The weld asks for its passes, which are shown on straight grooves, straight fillets and
    /// fillet rings only for now.
    PassesNotShown,
    /// The weld is taller than one pass lays, so it is laid in `passes` passes without being
    /// asked: past `limit` mm (a groove's root bead, a fillet's leg) as `table` gives it (12 Dec).
    PassesByThemselves {
        passes: u32,
        limit: f64,
        #[serde(deserialize_with = "read_fixed")]
        table: Fixed,
    },
    /// The weld is drawn as its passes, `layout` (passes per layer, root first): the one saved or
    /// the one laid by itself. For the weld list (`weld.export`), so it has no text of its own.
    PassLayout {
        layout: Vec<u32>,
    },
    /// The same of the other side of a weld laid in passes on both sides: its layout, and, where it is
    /// laid so by itself, the limit and the table [`WeldNotice::PassesByThemselves`] gives.
    OtherSidePasses {
        layout: Vec<u32>,
        #[serde(deserialize_with = "fixed_limit")]
        limit: Option<(f64, Fixed)>,
    },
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
    /// The weld saves intermittent lengths ([`crate::weld::WeldSpans`]), which fillet, butt, edge
    /// and seam welds along one straight run or one edge build (T345, 6b): it is built whole. A
    /// spot, plug, stud or surfacing weld has no length to lay them along, and a tack weld is laid
    /// out by its own length and pitch or count.
    SpansNotShown,
    /// The weld saves a From/To ([`crate::weld::WeldSettings::extent`]), which fillet, butt, edge
    /// and seam welds along one straight run or one edge build for now: it is built whole.
    ExtentNotShown,
    /// The weld's From/To runs past the end of its path, `length` long: the weld ends there.
    ExtentPastEnd {
        length: f64,
    },
    /// A From/To or an intermittent length ends square where the bead was cut to it, though the weld
    /// asks for tapered or rounded ends (W126).
    LengthEndsSquare,
    /// A length asked to end inside a corner of the weld's path, nearer it than the bead is wide,
    /// ends at the corner, in the mitre there (W126).
    LengthToCorner,
    /// The weld fills one place (a box corner's relief) and runs along no path: From/To and lengths
    /// mean nothing on it. For the Weld panel, which then does not show them, so it has no text.
    NoPath,
    /// The weld's path is `length` long (mm): the Weld panel shows it with From/To, so it has no
    /// text of its own. Told where From/To can be laid along the path (fillet, butt, edge, seam).
    PathLength {
        length: f64,
    },
    /// The bead lies on one foot of its joint, `length` long, in one piece: on the one clicked, the others told
    /// beside it (W501); or a bead on each wall round a hopper, `length` long together (W590). For the weld list; the
    /// bead stops at no gap, so it has no text of its own.
    FootLaid {
        length: f64,
    },
    /// A hole or a notch leaves `beads` pieces of bead of the weld or of its lengths, `length` long together. For the
    /// weld list and the symbol: the words are told beside it, with the parts' names, so it has none of its own.
    BeadsLaid {
        beads: usize,
        length: f64,
    },
    /// From where to where along the course told just before (mm) a hole or a notch takes it: its lengths run on over
    /// them, one row. Read where the lengths are laid, so it has no text of its own.
    PathOpen {
        stretches: Vec<[f64; 2]>,
    },
    /// The path length told just before is several paths' together, `lengths` in the order lengths are laid
    /// on them (joints that do not meet end to end); `closed`, whether the longest runs closed. Lengths
    /// are measured and counted anew on each, so the Weld panel goes by the longest: no text of its own.
    JointPaths {
        lengths: Vec<f64>,
        closed: bool,
    },
    /// The runs of a weld that are not all of one size: the picks of a joint of each, and the share of the size
    /// asked it is laid at. Each has a symbol of its own in the view ([`WeldSettings::runs_of_sizes`]), so it has no
    /// text of its own.
    RunSizes {
        runs: Vec<(Vec<WeldPick>, f64)>,
    },
    /// The path of a weld built whole runs closed (a ring): the Weld panel counts intermittent
    /// lengths round it, so it has no text of its own.
    PathCloses,
    /// The straight run a From/To is laid along, from the end its start is measured from: the
    /// Weld panel's drag arrows stand on it (6a), so it has no text of its own.
    PathRun {
        ends: [[f64; 3]; 2],
    },
    /// A corner of the weld's path at `at`, turned as `corners` (one of [`crate::weld::CORNERS`]),
    /// and whether it can turn another way (`swaps`), rounded among them (`rounds`, W128): the Weld
    /// panel draws it to be clicked (pg2 W2), so it has no text of its own.
    Corner {
        at: [f64; 3],
        #[serde(deserialize_with = "read_fixed")]
        corners: Fixed,
        swaps: bool,
        rounds: bool,
    },
    /// The path of a floating weld that turns (arcs, corners), as points along it with how far
    /// along each is (mm): the Weld panel's From/To arrows slide on it, so it has no text of its
    /// own. A straight path tells its [`WeldNotice::PathRun`] instead.
    PathCourse {
        points: Vec<(f64, [f64; 3])>,
    },
    /// The lengths of an intermittent row in space, with the run they are laid along from the end
    /// they are measured from (6d): the Weld panel shows, picks and drags them, so it has no
    /// text of its own.
    Sections {
        run: [[f64; 3]; 2],
        sections: Vec<crate::weld_fillet::PlacedSection>,
    },
    /// The size asked for does not fit the joint: the weld is built at `share` of it (0 to 1).
    SizeReduced {
        share: f64,
    },
    /// Of a weld on both sides, one side's size was made smaller and the other's was not, or not as
    /// much: the share of the size asked that each is built at (told beside [`WeldNotice::SizeReduced`]).
    SidesDiffer {
        arrow: f64,
        other: f64,
    },
    /// The root bead asked for is too high for the root opening: it is drawn `height` high, or
    /// not at all (the joint is closed at the root).
    RootBead {
        height: Option<f64>,
    },
    /// A fillet's penetration is kept with the weld but not drawn, or not on all of it: a floating weld, passes on a
    /// curved joint, the kernel's own other side, or a root the kernel did not make.
    PenetrationNotDrawn,
    /// A fillet's penetration is drawn under its sides, not in the pieces that carry the bead round sharp corners.
    PenetrationNotAtCorners,
    /// A fillet's throat with penetration (s) is not larger than its throat `throat`: there is
    /// no penetration to draw.
    PenetrationTooSmall {
        throat: f64,
    },
    /// `count` of a fillet's or an edge weld's picks name no joint: left out, the rest built.
    PicksSkipped {
        count: usize,
    },
    /// `count` of a fillet's joints take no leg of the size asked (a sliver of face where three
    /// parts meet): left out, the rest built at the size asked; `fits`, the largest leg the first
    /// of them takes, where the kernel names it (item 26); 0 where a face ends right beside the joint,
    /// with room for none (W893).
    JointsTooNarrow {
        count: usize,
        fits: Option<f64>,
    },
    /// `count` of the weld's picks, each a joint of its own, are gone with the part, face or edge
    /// they were picked on (`why`: the first, in words): left out, the rest built (WW1, a frame
    /// member deleted). They come back with their part.
    JointsLost {
        count: usize,
        why: String,
    },
    /// `count` of the places the weld was clicked at have been cut off their face, edge or part: each is at the
    /// nearest place left of it (W660).
    ClickCutOff {
        count: usize,
    },
    /// The weld asked for on the other side cannot be built on these parts (`why`, its builder's
    /// words): the arrow side is built, and the symbol keeps both sides.
    OtherSideNotBuilt {
        why: String,
    },
    /// Of a weld on both sides, the arrow side does not fit its joint (`why`, its builder's words): the other
    /// side alone is built, and the symbol and the weld list show that side only (W560).
    ArrowSideNotBuilt {
        why: String,
    },
    /// A fillet all around a foot whose bead round the foot cannot be built (`why`, its builder's
    /// words): only the sides picked are drawn, not silently one side (item 24).
    AroundNotBuilt {
        why: String,
    },
    /// A convex face asked `asked` high is too high for its narrow weld (a fillet in a sharp corner,
    /// a butt weld in a seam's slit): drawn `height` high, the most that fits (Q135).
    FaceHeightReduced {
        asked: f64,
        height: f64,
    },
    /// A concave face asked `asked` deep would leave no weld metal under it (a relief corner's fill,
    /// as thin as its sheet): drawn `depth` deep, the most that fits; 0 is drawn flat (W340).
    FaceDepthReduced {
        asked: f64,
        depth: f64,
    },
    /// Blended toes all around a leaning foot: the wall toe of a side beside a higher one, which would end
    /// `asked` over the floor, runs up to `built` to meet it at their corner. The side that differs most
    /// (W502b).
    WallToeRaised {
        asked: f64,
        built: f64,
    },
    /// Blended toes all around a leaning foot: round a corner the throat, with the floor toe as far out as
    /// it goes, or the `leg` on the wall comes to `built`, less than `asked`. The corner that differs most
    /// (W502b). `legs_asked`: the weld is asked by its legs, and a throat `asked` is the one they give.
    CornerUnderSize {
        leg: bool,
        legs_asked: bool,
        asked: f64,
        built: f64,
    },
    /// A face asked over a folded corner's fill that does not come out there: laid flush with the
    /// sheets (W112).
    CornerFaceFlush,
    /// The cutout a folded corner's weld fills goes `past` the bends into the sheet, farther than
    /// the sheet is thick (`sheet`): filled all the same (W112).
    WideCornerCut {
        past: f64,
        sheet: f64,
    },
    /// A concave face lying up to `depth` below the sheets' outside, deeper than `limit`, the most the
    /// weld's own `level` allows, over short lengths only (`None`: at no depth), by `source`
    /// ([`sagging`](crate::weld_tolerance::sagging), W340).
    FaceBelowSheets {
        depth: f64,
        level: Level,
        limit: Option<f64>,
        #[serde(deserialize_with = "read_fixed")]
        source: Fixed,
    },
    /// A fillet's legs `asked` run past the edge of a face of the part named `part` (`rising`: the
    /// face rising from the joint, else the face along it): built with legs `legs`, the largest
    /// that fits there (Q135).
    LegCapped {
        part: String,
        rising: bool,
        asked: f64,
        legs: f64,
    },
    /// The throat with penetration `asked` (s) of a fillet would come out at the back of the part named
    /// `part`: `built` is the one it is built with, `None` where no penetration fits.
    PenetrationHeld {
        asked: f64,
        built: Option<f64>,
        part: String,
    },
    /// A fillet's legs `legs` are longer than the thinner of its parts is thick (`thinner`, mm),
    /// which no standard on hand asks of a fillet (AWS D1.1:2025 Table 7.7 note b): built as asked.
    LargerThanParts {
        legs: f64,
        thinner: f64,
    },
    /// A floating weld's unusual corner (T79, Q199).
    Float(crate::weld_float::FloatNote),
    /// Why the joint built takes no concave face (its seam has no groove): the Weld panel greys that
    /// finish with it, so it has no text of its own.
    NoHollow {
        #[serde(deserialize_with = "read_fixed")]
        why: Fixed,
    },
    /// What the curved bead builder left out or could not do ([`curved`]), in words.
    Curved(String),
}

impl WeldNotice {
    /// The notice in words, for the ones the weld tool shows next to its preview; `None` for the
    /// rest (they have no text yet).
    pub fn text(&self) -> Option<String> {
        match self {
            Self::SizeReduced { share } => {
                Some(format!("The size is too large for this joint: the weld is drawn at {:.0} % of it, the largest that fits.", share * 100.0))
            }
            Self::SidesDiffer { arrow, other } if *arrow >= 1.0 => Some(format!(
                "Only the other side's bead is made smaller ({:.0} % of the size asked): the arrow side's has the size asked.",
                other * 100.0
            )),
            Self::SidesDiffer { arrow, other } if *other >= 1.0 => Some(format!(
                "Only the arrow side's bead is made smaller ({:.0} % of the size asked): the other side's has the size asked.",
                arrow * 100.0
            )),
            Self::SidesDiffer { arrow, other } => Some(format!(
                "The arrow side's bead is drawn at {:.0} % of the size asked, the other side's at {:.0} %.",
                arrow * 100.0,
                other * 100.0
            )),
            Self::RootBead { height: Some(height) } => {
                Some(format!("The root opening is too narrow for the root bead asked for: it is drawn {height:.1} mm high."))
            }
            Self::RootBead { height: None } => Some(
                "No root bead is drawn: the joint is closed at the root, or too narrow there for one. Open the gap between the plates.".to_owned(),
            ),
            Self::AroundSidesFlush { sides } => Some(format!(
                "All around: {sides} side(s) of the foot have no corner for a fillet (flush with the other part's edge, or past it). \
                 The bead goes round the others."
            )),
            Self::AroundEndsFlush => Some(
                "All around: the foot's ends are flush with the part it stands on, so nothing is welded round them; a bead lies along each side.".to_owned(),
            ),
            Self::PenetrationNotDrawn => {
                Some("The penetration is kept with the weld, but it is not drawn on this joint, or not on all of it.".to_owned())
            }
            Self::PenetrationNotAtCorners => {
                Some("The penetration is drawn under the sides of this weld, but not round its sharp corners.".to_owned())
            }
            Self::PenetrationTooSmall { throat } => Some(format!(
                "No penetration is drawn: the throat with penetration (s) has to be larger than the weld's throat ({throat:.1} mm). It is the throat plus the depth fused past the corner."
            )),
            Self::PicksSkipped { count } => Some(format!("{count} of the picks name no joint for this weld and were left out.")),
            Self::JointsTooNarrow { count, fits: Some(fits) } if *fits <= 0.0 => {
                let (joints, was) = if *count == 1 { ("joint", "was") } else { ("joints", "were") };
                Some(format!("{count} {joints} {was} left out: a face ends right beside the joint, with no room for a fillet's leg of any size."))
            }
            Self::JointsTooNarrow { count, fits } => Some(match fits {
                Some(fits) => format!("{count} of the joints are too narrow for this size and were left out: the largest leg that fits there is {fits:.2} mm."),
                None => format!("{count} of the joints are too narrow for this size and were left out."),
            }),
            Self::ClickCutOff { count } => Some(format!(
                "{count} of the places clicked for this weld are no longer on their part, which was cut or has another shape now: the weld uses the nearest place on it. Check it."
            )),
            Self::JointsLost { count, why } => {
                Some(format!("{count} of the weld's joints are gone and were left out ({why}): the rest is built. They come back with their part."))
            }
            Self::FaceHeightReduced { asked, height } => Some(format!(
                "A convex face {asked:.2} mm high does not fit on this narrow weld: it is drawn {height:.2} mm high, the most that fits."
            )),
            Self::FaceDepthReduced { asked, depth } if *depth > 0.0 => Some(format!(
                "A concave face {asked:.2} mm deep does not fit in this weld: it is drawn {depth:.2} mm deep, the most that leaves weld metal under it."
            )),
            Self::FaceDepthReduced { asked, .. } => {
                Some(format!("A concave face {asked:.2} mm deep does not fit in this weld: the sheet is too thin for one, so it is drawn flat."))
            }
            Self::WallToeRaised { asked, built } => Some(format!(
                "Blended toes: the top edge of a side beside a higher one is built {built:.2} mm high instead of the {asked:.2} mm asked, to meet that side at the corner. No other side differs more."
            )),
            Self::CornerUnderSize { leg, legs_asked, asked, built } => {
                let size = match (leg, legs_asked) {
                    (true, _) => format!("the leg on the wall is built {built:.2} mm instead of the {asked:.2} mm asked"),
                    (false, false) => format!("the throat is built {built:.2} mm instead of the {asked:.2} mm asked"),
                    (false, true) => format!("the throat is built {built:.2} mm, under the {asked:.2} mm that the legs asked give"),
                };
                Some(format!("Blended toes: round a corner of the foot {size}, the most that fits there. No other corner differs more."))
            }
            Self::CornerFaceFlush => Some(
                "The weld fills this corner flush with the sheets: a convex, concave or blended face could not be laid on it."
                    .to_owned(),
            ),
            Self::WideCornerCut { past, sheet } => Some(format!(
                "The cutout in this corner goes {past:.2} mm past the bends, more than the sheet is thick ({sheet:.2} mm): it is filled with weld all the way."
            )),
            Self::FaceBelowSheets { depth, level, limit, source } => {
                let allowed = match limit {
                    Some(limit) => format!("deeper than the {limit:.2} mm that level {level:?} allows, and that over short lengths only"),
                    None => format!("which level {level:?} does not allow on a sheet this thin, and other levels over short lengths only"),
                };
                Some(format!(
                    "The concave face lies up to {depth:.2} mm below the sheets' outside, {allowed} ({source}): a notice only, the weld is not changed for it."
                ))
            }
            Self::LegCapped { part, rising, asked, legs } => {
                let face = if *rising { "the face rising from the joint" } else { "the face along the joint" };
                Some(format!(
                    "Legs of {asked:.2} mm run past the edge of {part} ({face}): the fillet is built with legs of {legs:.2} mm, {short:.2} mm short, the largest that fit there.",
                    short = asked - legs
                ))
            }
            Self::LargerThanParts { legs, thinner } => Some(format!(
                "Legs of {legs:.2} mm are longer than the thinner part is thick ({thinner:.2} mm): no fillet needs to be larger than that (AWS D1.1:2025 Table 7.7 note b). Built as asked."
            )),
            Self::PassesNotShown => {
                Some("Passes are shown on straight and round grooves, straight fillets and fillet rings only for now: this weld is drawn whole.".to_owned())
            }
            Self::PassesByThemselves { passes, limit, table } => Some(format!(
                "One pass lays at most {limit:.0} mm here ({table}): the weld is laid in {passes} passes. Set the passes under Multiple passes."
            )),
            Self::OtherSidePasses { layout, limit: Some((limit, table)) } => Some(format!(
                "The other side is laid in {} passes: one pass lays at most {limit:.0} mm there ({table}).",
                layout.iter().sum::<u32>()
            )),
            Self::OtherSidePasses { layout, limit: None } if layout[..] == [1] => Some("The other side is laid in one pass.".to_owned()),
            Self::PlugDrawn { full, flat } => {
                let asked = match (full, flat) {
                    (true, true) => "the depth and the curved face",
                    (true, false) => "the depth",
                    _ => "the curved face",
                };
                Some(format!("The symbol shows the plug as it is drawn, without {asked} asked; you can change it in the symbol editor."))
            }
            Self::PlugShut => Some(format!("No part lies under the hole within {NEIGHBOUR_REACH:.0} mm: the hole is filled from end to end.")),
            Self::PlugGap { gap } => Some(format!("The part below lies {gap:.2} mm under the hole: the gap is not filled.")),
            Self::SpotJoinsNothing { count } => Some(format!(
                "{count} spot(s) find no sheet under them within {STACK_REACH:.0} mm: each is drawn as its mark on this sheet only and joins nothing. Bring the sheets together, or pick a face of the sheet below too."
            )),
            Self::AllAround => Some("The picked edges close a loop: the weld runs all around and has no ends.".to_owned()),
            Self::OtherSideNotBuilt { why } => Some(format!(
                "The other side's weld cannot be built on these parts ({why}): only the arrow side is drawn. The symbol keeps both sides."
            )),
            Self::ArrowSideNotBuilt { why } => Some(format!("The arrow side's weld is not built ({why}): only the other side is drawn.")),
            Self::AroundNotBuilt { why } => {
                Some(format!("The weld cannot be built all around this part's foot ({why}): the bead is drawn only on the sides where it builds."))
            }
            Self::SpansNotShown => {
                Some("Intermittent lengths could not be laid along this weld's path: it is built whole.".to_owned())
            }
            Self::ExtentNotShown => Some("From/To could not be laid along this weld's path: it is built whole.".to_owned()),
            Self::LengthEndsSquare => {
                Some("The ends of this weld's lengths are cut square: tapered and rounded ends are not built on lengths along this path yet.".to_owned())
            }
            Self::LengthToCorner => {
                Some("A length that would end inside a corner of the weld's path ends at the corner.".to_owned())
            }
            Self::ExtentPastEnd { length } => {
                Some(format!("From/To runs past the end of the weld's path ({length:.1} mm long): the weld ends there."))
            }
            Self::Fillet(crate::weld_fillet::FilletNotice::ToeAngleUnderStandard { degrees, least, source, .. }) => Some(format!(
                "The convex face meets the part at {degrees:.1}° at its toe, under the {least:.0}° {source} asks of a fillet weld: \
                 a notice only, the weld is not changed for it. A lower face or a larger weld opens that angle."
            )),
            Self::Fillet(FilletNotice::ThroatThinner { throat, asked, at: [x, y, z], .. }) => Some(format!(
                "The throat is {throat:.2} mm where it is least, near [{x:.1}, {y:.1}, {z:.1}], not the {asked:.2} mm asked: the parts open \
                 wider there and the legs stay the same all along."
            )),
            Self::Fillet(FilletNotice::ThroatAcrossGap { throat, asked, gap, at: [x, y, z], .. }) => Some(format!(
                "The throat is {throat:.2} mm where it is least, near [{x:.1}, {y:.1}, {z:.1}], not the {asked:.2} mm asked: the parts stand \
                 {gap:.2} mm apart there and the legs do not make up for it."
            )),
            Self::Fillet(crate::weld_fillet::FilletNotice::SectionsJoined { numbers: [a, b] }) => {
                Some(format!("Sections {a} and {b} overlap: they are welded as one."))
            }
            Self::Fillet(crate::weld_fillet::FilletNotice::SectionNotInRow { number }) => {
                Some(format!("Section {number} is set on its own, but the row has fewer lengths now: it is kept, not welded."))
            }
            Self::Fillet(crate::weld_fillet::FilletNotice::ToeNotProved { joint, at: Some([x, y, z]) }) => Some(format!(
                "Near x {x:.1} mm, y {y:.1} mm, z {z:.1} mm the weld on joint {joint} runs, or may run, over an edge of its face: a notch \
                 or a cut. The weld is not made smaller for it; look at that place."
            )),
            Self::Fillet(crate::weld_fillet::FilletNotice::ToeNotProved { joint, at: None }) => Some(format!(
                "It could not be checked all along joint {joint} that the weld lies on its faces, and the place is not known. It is \
                 built all the same; look for a notch or a cut under its edge."
            )),
            Self::Float(crate::weld_float::FloatNote::UTurn { .. }) => {
                Some("The path doubles back on itself: the weld is split there into two.".to_owned())
            }
            Self::Float(crate::weld_float::FloatNote::CornerOutOfPlane { angle, .. }) => Some(format!(
                "The path turns {:.0}° out of the sketch's plane: the weld's section is carried round the corner.",
                angle.to_degrees()
            )),
            Self::Curved(what) => Some(what.clone()),
            // the fit-up notices the builders give in their own words (pg-guide-s2: FG07, FG08,
            // BF06, BF09, ED29, ST14, ST15 built with nothing said)
            Self::Groove(note) => {
                let mut text = note.text.clone();
                if let Some(first) = text.get(..1) {
                    text.replace_range(..1, &first.to_uppercase());
                }
                Some(format!("{text}."))
            }
            Self::FilletApart(crate::weld_fillet_apart::FilletNotice::Gap { smallest, largest, band, standard, asked, legs }) => Some(format!(
                "The parts stand {smallest:.2} to {largest:.2} mm apart along the joint, past {band:.2} mm ({standard}): both legs grow by the gap, from {asked:.2} to {legs:.2} mm."
            )),
            Self::FilletApart(crate::weld_fillet_apart::FilletNotice::Overlap { by }) => {
                Some(format!("One part reaches {by:.2} mm into the other: the fillet is built on the outer faces."))
            }
            Self::FilletApart(crate::weld_fillet_apart::FilletNotice::CutAway { cut, kept }) => Some(format!(
                "A part is cut away under the bead (a notch or a cut-out) over {cut:.1} mm of the joint: the fillet is built on the rest, {kept:.1} mm."
            )),
            Self::FilletApart(crate::weld_fillet_apart::FilletNotice::HalfLowered(text)) => Some(text.clone()),
            Self::FilletApart(crate::weld_fillet_apart::FilletNotice::StopsAtLimit { bare, length, gap, limit, standard, kept }) => {
                let size = if *kept { " and keeps the size asked" } else { "" };
                Some(format!(
                    "{bare:.0} mm of the joint's {length:.0} mm carries no bead: the parts stand up to {gap:.2} mm apart there, past the {limit:.2} mm {standard} allows. The bead stops there{size}. Close the gap to weld the rest."
                ))
            }
            Self::FilletApart(crate::weld_fillet_apart::FilletNotice::SizeHeld { gap, band, standard, asked, legs }) => Some(format!(
                "The parts stand up to {gap:.2} mm apart along one joint, past {band:.2} mm ({standard}): its legs would grow to {asked:.2} mm, but are {legs:.2} mm, as its bead runs round a corner into the one that stops. Weld that joint by itself to get {asked:.2} mm."
            )),
            Self::Stud(StudNotice::Tilted { degrees }) => {
                Some(format!("The stud leans {degrees:.1}° off square to the face: the collar is built round its axis."))
            }
            Self::Stud(StudNotice::Gap { by }) => Some(format!("The stud's foot stands {by:.2} mm off the face: the collar bridges the gap.")),
            Self::Stud(StudNotice::Sunk { by }) => Some(format!("The stud's foot is sunk {by:.2} mm into the face: the collar is built on the face.")),
            Self::Edge(EdgeNotice::Step { by, outside }) => Some(match outside {
                Some(source) => format!("The plates' ends lie {by:.2} mm apart, past {source}: the cap stands on the lowest and fills the step."),
                None => format!("The plates' ends lie {by:.2} mm apart: the cap stands on the lowest and fills the step."),
            }),
            Self::Edge(EdgeNotice::Gap { by }) => Some(format!(
                "The plates stand {by:.2} mm apart, more than a tenth of the sheet (TWI's band for thin-sheet fusion joints): the weld bridges the gap."
            )),
            Self::Edge(EdgeNotice::Overlap { by }) => Some(format!("The plates reach {by:.2} mm into each other.")),
            Self::Edge(EdgeNotice::Tilt { degrees }) => Some(format!("An end leans {degrees:.1}° off the first plate's: the cap meets each end where it is.")),
            Self::Edge(EdgeNotice::Drift { by }) => {
                Some(format!("The plates' stack gets wider or narrower along the weld, by up to {by:.2} mm: each straight piece of the cap takes the width at its start."))
            }
            Self::Edge(EdgeNotice::Wider { asked, spans }) => {
                Some(format!("The cap asked {asked:.2} mm wide is wider than the plates' stack: it spans the stack, {spans:.2} mm."))
            }
            Self::Tack(TackNotice::Cut { tack, length }) => Some(format!("Tack {} runs past the end of the joint: cut there, {length:.1} mm long.", tack + 1)),
            Self::Tack(TackNotice::Overlap { tack }) => Some(format!("Tack {} overlaps another tack.", tack + 1)),
            Self::Tack(TackNotice::Moved { tack, distance }) => Some(format!("Tack {}'s point lay {distance:.2} mm off the joint: moved onto it.", tack + 1)),
            Self::Tack(TackNotice::Gap { tack, gap }) => Some(format!("At tack {} the parts stand {gap:.2} mm apart: the tack bridges the gap.", tack + 1)),
            Self::Stake(StakeNotice::OneHalf) => Some(
                "The ends lie opposite each other on the round web: the stake weld runs the half counterclockwise seen from the top sheet. Click a point on the other half to run there."
                    .to_owned(),
            ),
            _ => None,
        }
    }
}

/// The path's sharp corner at joint `joint` by `angle` radians, in the builder's words (a seam's
/// notice; an edge weld's [`EdgeNotice::Path`] says how its cap was built there instead).
fn corner_words(joint: usize, angle: f64) -> String {
    format!("the path turns a sharp corner at joint {joint} by {:.1}°: a seam wheel cannot follow it, the band is rounded there", angle.to_degrees())
}

/// What a weld's builder had to say about it, in its words: sizes in mm to two decimals, angles in
/// degrees. The one source of these words: `weld.status` reports them (#24180 W83). The Weld panel
/// still words its notices itself; its half of W83, showing these words, is to come.
impl std::fmt::Display for WeldNotice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Fillet(n) => match n {
                FilletNotice::ConvexBuiltFlat => {
                    write!(f, "a convex face was asked on a joint whose bead can only be flat there (the inside of a curved face): it is built flat")
                }
                FilletNotice::SectionsJoined { numbers: [a, b] } => write!(f, "lengths {a} and {b} of the row overlap: they are built as one"),
                FilletNotice::SectionNotInRow { number } => {
                    write!(f, "length {number} of the row is set on its own, but the row has fewer lengths: the edit is kept, not built")
                }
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
                FilletNotice::ToeAngleUnderStandard { joint, degrees, least, source, half } => {
                    let whose = match half {
                        None => "the convex face",
                        Some(1) => "the first half's convex face",
                        Some(_) => "the second half's convex face",
                    };
                    write!(f, "joint {joint}: {whose} meets the part at {degrees:.1}° at its toe, under the {least:.0}° {source} asks for")
                }
                FilletNotice::AngleOutsideStandard { joint, degrees, band, source, .. } => write!(
                    f,
                    "the faces of joint {joint} meet at {degrees:.1}°, outside the {:.0} to {:.0}° {source} gives for a fillet weld: \
                     the bead builds on the real faces all the same",
                    band[0], band[1]
                ),
                FilletNotice::AngleOutsidePreparation { joint, degrees, band, source, .. } => write!(
                    f,
                    "the faces of joint {joint} meet at {degrees:.1}°, outside the {:.0} to {:.0}° {source} recommends for a T welded \
                     from one side: advice on the preparation, not a strength problem",
                    band[0], band[1]
                ),
                FilletNotice::BranchPastPrequalified { joint, beta, limit, source } => write!(
                    f,
                    "joint {joint} is a branch tube on a main tube with a diameter ratio of {beta:.2}, past the {limit:.2} {source} \
                     prequalifies a fillet weld for: the weld builds all the same"
                ),
                FilletNotice::StopsPastFilletAngle { joint, degrees, source, .. } => write!(
                    f,
                    "the bead on joint {joint} stops where the tubes' faces open past {degrees:.1}°: beyond it a groove weld is \
                     needed ({source})"
                ),
                FilletNotice::StopsWhereLegLeavesFace { joint, degrees, .. } => {
                    write!(f, "the bead on joint {joint} stops where a leg runs off its face, the faces meeting at {degrees:.1}°")
                }
                FilletNotice::StopsAtPartEnd { joint, length, edge_length } => write!(
                    f,
                    "on joint {joint} an edge runs past the end of the part it lies on: the bead stops where that part ends, \
                     {length:.2} mm of the edge's {edge_length:.2} mm"
                ),
                FilletNotice::RowPastJoint { joint, length, built: 0, .. } => {
                    write!(f, "joint {joint}, {length:.2} mm long, ends before the weld's first length starts: no bead is laid on it")
                }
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
                FilletNotice::ThroatAcrossGap { throat, asked, gap, at: [x, y, z], .. } => write!(
                    f,
                    "the throat is {throat:.2} mm where it is least, near [{x:.1}, {y:.1}, {z:.1}], not the {asked:.2} mm asked: the parts \
                     stand {gap:.2} mm apart there and the legs do not make up for it"
                ),
                FilletNotice::ThroatThinner { throat, asked, at: [x, y, z], .. } => write!(
                    f,
                    "the throat is {throat:.2} mm where it is least, near [{x:.1}, {y:.1}, {z:.1}], not the {asked:.2} mm asked: the parts \
                     open wider there and the legs stay the same all along"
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
                FilletNotice::ToeNotProved { joint, at: Some([x, y, z]) } => write!(
                    f,
                    "a toe of joint {joint}'s bead is not proved to lie on its face near x {x:.1} mm, y {y:.1} mm, z {z:.1} mm: \
                     the bead is built all the same"
                ),
                FilletNotice::ToeNotProved { joint, at: None } => write!(
                    f,
                    "a toe of joint {joint}'s bead is not proved to lie on its face all along, the place is not known: the bead is built \
                     all the same"
                ),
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
                StakeNotice::OneHalf => write!(
                    f,
                    "the two clicks lie so nearly opposite each other on the round web that either half is as near: the weld runs the half \
                     counterclockwise as seen from the top sheet"
                ),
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
                        EdgeCorner::Round => write!(
                            f,
                            "the path turns a corner at joint {joint} by {degrees:.1}°: the cap is bent round the corner, its outside \
                             an arc as wide as the cap"
                        ),
                    }
                }
                // where a corner is, for the Weld panel to draw: no words of its own
                EdgeNotice::Corner { .. } | EdgeNotice::Sharp { .. } => Ok(()),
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
            Self::HoleUnderToe { joint, part } => {
                write!(f, "a hole lies under a toe of joint {joint}'s bead in {part}, without crossing the joint: the bead is built over it")
            }
            Self::PassesNotShown => write!(f, "the weld's passes are not drawn on this joint for now: it is drawn whole"),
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
            // the weld tool's words; the notices it draws or lists (a path's length and course,
            // its corners, its passes and lengths) have none
            other => other.text().map_or(Ok(()), |text| f.write_str(&text)),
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
            WeldNotice::JointsLost { count, why } => {
                Some(Told { code: "joints_lost", values: vec![("count", *count as f64)], words: vec![("why", why.clone())] })
            }
            // the faces meeting outside the standard's fillet band, or a T's outside its
            // preparation band (FJ14, FJ15: a 160° open side built with no word)
            WeldNotice::Fillet(crate::weld_fillet::FilletNotice::AngleOutsideStandard { joint, degrees, band, source, .. }) => Some(Told {
                code: "angle_outside_standard",
                values: vec![("joint", *joint as f64), ("degrees", *degrees), ("least", band[0]), ("most", band[1])],
                words: vec![("source", (*source).to_owned())],
            }),
            WeldNotice::Fillet(crate::weld_fillet::FilletNotice::AngleOutsidePreparation { joint, degrees, band, source, .. }) => Some(Told {
                code: "angle_outside_preparation",
                values: vec![("joint", *joint as f64), ("degrees", *degrees), ("least", band[0]), ("most", band[1])],
                words: vec![("source", (*source).to_owned())],
            }),
            // intermittent lengths past the joint's end (FO33: the 6th dropped with no word)
            WeldNotice::Fillet(crate::weld_fillet::FilletNotice::RowPastJoint { joint, length, built, saved }) => Some(Told {
                code: "row_past_joint",
                values: vec![("joint", *joint as f64), ("length", *length), ("built", *built as f64), ("saved", *saved as f64)],
                words: Vec::new(),
            }),
            WeldNotice::ExtentPastEnd { length } => Some(Told { code: "extent_past_end", values: vec![("length", *length)], words: Vec::new() }),
            WeldNotice::AroundEndsFlush => Some(Told { code: "around_ends_flush", values: Vec::new(), words: Vec::new() }),
            WeldNotice::AroundSidesFlush { sides } => {
                Some(Told { code: "around_sides_flush", values: vec![("sides", *sides as f64)], words: Vec::new() })
            }
            WeldNotice::AroundNotBuilt { why } => Some(Told { code: "around_not_built", values: Vec::new(), words: vec![("why", why.clone())] }),
            WeldNotice::Fillet(crate::weld_fillet::FilletNotice::ConvexBuiltFlat) => {
                Some(Told { code: "convex_built_flat", values: Vec::new(), words: Vec::new() })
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
    /// A floating weld's path does not chain in the model (its sketch or a curve is gone, or the
    /// curves do not join), in the model's words.
    #[error("the weld's path: {0}")]
    Path(String),
    /// A floating weld's path or section refused (T79).
    #[error(transparent)]
    Float(#[from] crate::weld_float::FloatRefusal),
    /// The joint picked cannot take this weld, in words that say what would (BT01).
    #[error("{0}")]
    WrongJoint(&'static str),
    /// A fillet's size does not fit its joint (a leg running off its face): `fits` is the largest
    /// of its size `key` (z or a) that does, rounded down to 0.1 (FG11).
    #[error("size {key} {asked} does not fit this joint: the largest that fits is {fits}")]
    TooLarge { key: &'static str, asked: f64, fits: f64 },
    /// The parts are farther apart than the weld may bridge ([`crate::weld_joints::max_gap`]):
    /// no bead across open space.
    // (not `source`: thiserror takes a field so named for the error's cause)
    #[error("the parts are {} mm apart; {what} allows at most {} mm ({standard})", told_apart(.gap, .max), told_apart(.max, .gap))]
    TooFarApart { gap: f64, max: f64, what: &'static str, standard: &'static str },
    /// A fillet no joint of which takes its size, nor any smaller size tried: the largest leg the
    /// kernel found to fit (item 26: in the kernel's words this was "not supported yet").
    #[error("the weld is too large for this joint: the largest leg that fits is {fits:.2} mm; set a smaller size")]
    LegTooLarge { fits: f64 },
    /// A wall's end stands farther off the other wall of its part than an outside corner weld
    /// bridges ([`notch_fill`]).
    #[error("a wall's end stands {gap:.1} mm off the other wall; {what} bridges at most {max:.1} mm ({standard}): close the corner")]
    NotchTooWide { gap: f64, max: f64, what: &'static str, standard: &'static str },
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
    Mitre(#[from] MitreRefusal),
    #[error(transparent)]
    Passes(#[from] PassRefusal),
    #[error(transparent)]
    Spot(#[from] SpotRefusal),
    /// A spot's or a seam's refusal that numbers a sheet of its stack: `said` with that part's name.
    #[error("{said}")]
    OnSheets { why: Box<WeldBuildRefusal>, said: String },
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
    /// An end of a From/To or an intermittent length the kernel did not cut, in the words of [`lengths::NOT_CUT`], and why.
    #[error("{}", lengths::NOT_CUT)]
    NotCut(#[source] KernelError),
    #[error(transparent)]
    Kernel(#[from] KernelError),
}

type Result<T> = std::result::Result<T, WeldBuildRefusal>;

/// `why`, for a notice: the kernel's own text (its status and issue numbers, B14-U5) in plain words.
fn in_plain_words(why: &WeldBuildRefusal) -> String {
    match why {
        WeldBuildRefusal::Kernel(_)
        | WeldBuildRefusal::Fillet(crate::weld_fillet::FilletRefusal::Kernel(_))
        | WeldBuildRefusal::FilletApart(crate::weld_fillet_apart::FilletRefusal::Kernel(_))
        | WeldBuildRefusal::Groove(GrooveRefusal::Kernel(_)) => {
            "a bead of this size and shape does not build along its faces and corners there".to_owned()
        }
        why => why.to_string(),
    }
}

/// Told where a tack weld asked for all around finds no second side to go round to.
fn tacks_not_around() -> WeldNotice {
    WeldNotice::AroundNotBuilt { why: "the picks name no foot or splice with another side for tacks".to_owned() }
}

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

/// The shape a click on each corner `(at, turns to)` would give (pg2 W2, the Weld panel's ghost
/// corner): the weld built once more with those corners turned so, and of it only the pieces in a
/// cube round each corner, as wide each way as the bead's leg and face height (so it holds a
/// mitre's sharp point; wider where that runs out farther, [`EdgeNotice::Sharp`]). Exact pieces, cut by the
/// kernel. Empty where that build fails: the
/// corners are then clicked without a ghost.
pub fn corner_ghosts(settings: &WeldSettings, parts: &[(&str, &Body)], turned: &[([f64; 3], &str)]) -> Vec<([f64; 3], Body)> {
    if turned.is_empty() {
        return Vec::new();
    }
    let same = |a: &[f64; 3], b: &[f64; 3]| (0..3).all(|k| (a[k] - b[k]).abs() <= CORNER_SAME_MM);
    let mut other = settings.clone();
    other.corners_at.retain(|c| !turned.iter().any(|(at, _)| same(at, &c.at)));
    other.corners_at.extend(turned.iter().map(|(at, corners)| crate::weld::CornerAt { at: *at, corners: (*corners).to_owned() }));
    let Ok(built) = build_weld(&other, parts) else { return Vec::new() };
    let size = |k: &str| settings.size.get(k).copied().unwrap_or(0.0);
    // (an edge weld: its width, else the melt each side of the joint, whose mitre's point lies
    // √2 times the melt out)
    let leg = ["z", "z1", "z2", "w"].map(size).into_iter().fold(size("a") * std::f64::consts::SQRT_2, f64::max);
    // a hair over the leg, so no face of the cube lies on the bead's
    let reach = 1.05 * (leg.max(2.0 * crate::weld_edge::EDGE_MELT) + size("h"));
    let mut ghosts = Vec::new();
    for (at, _) in turned {
        let low = Vec3::new(at[0] - reach, at[1] - reach, at[2] - reach);
        let high = Vec3::new(at[0] + reach, at[1] + reach, at[2] + reach);
        let Ok(cube) = solidcraft_kernel::box_solid(low, high) else { continue };
        for bead in &built.bodies {
            if let Ok(Some(piece)) = solidcraft_kernel::boolean(bead, &cube, BoolOp::Intersect) {
                ghosts.push((*at, piece));
            }
        }
    }
    ghosts
}

/// How near (mm) a corner clicked in the Weld panel is taken as the same corner.
pub const CORNER_SAME_MM: f64 = 1e-3;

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
    build_with(settings, parts, None, false)
}

/// [`build`], for an open weld editor's `task`: the joints [`curved::chosen`] gives the curved bead
/// builder are built by it, and with `curved` every joint it can take at all (tests). A fillet's beads are kept out of the parts
/// ([`out_of_parts`]) and, with `merge_crossing`, those that cross are one ([`crossings_joined`]).
///
/// A weld's From/To and intermittent lengths are laid along its path here, whatever its builder
/// ([`lengths`], W126).
fn build_with(settings: &WeldSettings, parts: &[(&str, &Body)], task: Option<&WeldTask>, curved: bool) -> Result<(BuiltWeld, Option<WeldPick>)> {
    // a surface body is read as a thin solid behind the bead (FO55)
    if let Some(built) = surfaces::fillet(settings, parts, task, curved) {
        return built;
    }
    // a picked face or edge a later feature split, no metal taken, is one again (w535)
    if let Some(whole) = whole_faces::whole(settings, parts) {
        let (built, start) = build_with(&whole.asked, &whole.parts(parts), task, curved)?;
        return Ok((built, start.map(|pick| whole.back(pick, parts))));
    }
    // a foot edge rounded or chamfered is welded as the sharp one, its notch filled (B15-9)
    let far = settings.both_sides || settings.all_around || settings.side == "other";
    if let Some(sharp) = edge_break::sharp(settings, parts, far) {
        let (built, start) = build_with(&sharp.asked, &sharp.parts(parts), task, curved)?;
        let built = sharp.filled(built, parts);
        return if built.bodies.is_empty() { Err(NO_METAL) } else { Ok((built, start.map(|pick| sharp.back(pick, parts)))) };
    }
    // so are parts and a weld laid flush in them (B42-1); where that does not build, the parts alone
    if let Some(filled) = beside::filled(settings, parts)
        && let Ok((built, start)) = build_with(&filled.asked, &filled.parts(parts), task, curved)
    {
        return Ok((built, start.map(|pick| filled.back(pick, parts))));
    }
    // a round side picked for the foot it stands on: that foot's edges (W372)
    if let Some(by_edges) = as_edges(settings, parts) {
        return build_with(&by_edges, parts, task, curved);
    }
    // lengths on one round foot run on past the notch to the next (W677)
    if let Some(run) = meant::past_round_notch(settings, parts) {
        return build_with(&run, parts, task, curved);
    }
    // the bend between two walls picked is on their run (B11-9)
    if let Some(run) = meant::with_bends(settings, parts) {
        return build_with(&run, parts, task, curved);
    }
    // a wall and one piece of the face under it clicked mean every piece
    if crate::weld_joints::EVERY_PIECE
        && let Some(run) = meant::every_piece(settings, parts)
    {
        return build_with(&run, parts, task, curved);
    }
    // plates flush side by side under a fillet's edge are one plate to it (B14-5)
    if let Some((asked, [a, b], one)) = beside::as_one(settings, parts) {
        let joined: Vec<(&str, &Body)> =
            parts.iter().enumerate().filter(|(i, _)| *i != b).map(|(i, &(name, body))| (name, if i == a { &one } else { body })).collect();
        let (built, start) = build_with(&asked, &joined, task, curved)?;
        return Ok((built, start.map(|pick| beside::back(pick, parts, &[a, b]))));
    }
    // over a curved floor they run on over every foot, the ones a gap off carried on to it (W617)
    if let Some(row) = one_foot::row_over_curved(settings, parts) {
        let (mut built, _) = build_with(&row.asked, &row.parts(parts), task, curved)?;
        built.notices.extend(row.told);
        return Ok((built, None));
    }
    // a From/To and lengths run on past a notch that cuts their joint in two, whichever piece is clicked (W519)
    if let Some(built) = meant::row_past_notch(settings, parts, |run| build_with(run, parts, task, curved)) {
        return built;
    }
    if other_side_closed(settings, parts) {
        return Err(NO_OTHER_GROOVE);
    }
    // (what the build read of the picks is asked again below)
    let _asking = Asking::start(parts);
    let one_side = arrow_side_only(settings, parts);
    let asked = one_side.as_ref().unwrap_or(settings);
    let (mut built, start) = folded::built_in_full(asked, parts, |s| lengths::build(s, parts, task, curved))?;
    toe_openings::told(asked, parts, &mut built);
    plate_edge::told(asked, parts, &mut built);
    least_throat_told(asked, &mut built.notices);
    if built.bodies.is_empty() { Err(NO_METAL) } else { Ok((built, start)) }
}

/// Every bead of a weld cut away by the parts ([`out_of_parts`]): it was saved as built with nothing
/// in it (B33-3).
const NO_METAL: WeldBuildRefusal = WeldBuildRefusal::Picks(
    "no weld metal is left here: the parts already fill the place of the bead. Check that the parts only touch, or pick another edge",
);

/// A fillet on both sides, in lengths, whose picks name a joint and its other side as well: without
/// the second of the two (W114). Both sides lays each joint picked and the one behind it, so each
/// was laid twice, staggered into its own gaps. `None` for every other weld.
fn arrow_side_only(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<WeldSettings> {
    if s.weld_type != "fillet" || !s.both_sides || s.all_around || (s.spans.is_none() && s.extent.is_none()) {
        return None;
    }
    let line = picked(s, "line", parts).ok()?;
    let key = |pick: &FilletPick| {
        joint_faces(pick, parts).map(|(_, on)| {
            let mut key = [(on[0].0, on[0].1), (on[1].0, on[1].1)];
            key.sort_unstable();
            key
        })
    };
    let (mut kept, mut dropped) = (Vec::new(), Vec::new());
    for pick in fillet_joints(&line, parts).0 {
        let Some(own) = key(&pick) else { continue };
        let behind = far_pick(&pick, parts).and_then(|far| key(&far));
        if behind.is_some_and(|far| kept.contains(&far)) { dropped.push(own) } else { kept.push(own) }
    }
    if dropped.is_empty() {
        return None;
    }
    // the picks that name only the joints left out: an edge by its joint, a face none of the rest
    // lie on
    let mut gone = line
        .iter()
        .map(|p| {
            if p.edge {
                fillet_joints(&[*p], parts).0.first().and_then(key).is_some_and(|k| dropped.contains(&k))
            } else {
                let on = |joints: &[[(usize, usize); 2]]| joints.iter().flatten().any(|f| *f == (p.part, p.index));
                on(&dropped) && !on(&kept)
            }
        })
        .collect::<Vec<bool>>()
        .into_iter();
    let mut one = s.clone();
    // (`picked` passes over the fixed points)
    one.picks.get_mut("line")?.retain(|p| p.point.is_some() || !gone.next().unwrap_or(false));
    Some(one)
}

/// [`build_with`] by the weld's own builder, which lays its lengths or tells that it does not.
fn build_as_set(settings: &WeldSettings, parts: &[(&str, &Body)], task: Option<&WeldTask>, curved: bool) -> Result<(BuiltWeld, Option<WeldPick>)> {
    let (mut built, start) = one_by_one::mended(build_any(settings, parts, task, curved), settings, parts, curved)?;
    if settings.weld_type == "fillet" {
        // (deep penetration's fused roots lie inside the parts on purpose)
        if !settings.size.contains_key("s") {
            built.bodies = out_of_parts(built.bodies, parts);
        }
        if settings.merge_crossing {
            built.bodies = crossings_joined(built.bodies);
        }
        if let Some(told) = meant::past_notch(settings, parts, &built)
            && !built.notices.contains(&told)
        {
            built.notices.push(told);
        }
    } else if settings.weld_type == "butt" {
        built.bodies = out_of_parts(built.bodies, &across_a_butt(settings, parts));
    }
    // (once: the arrow side of a weld with its own other side was told it here already)
    if let Some(told) = one_by_one::level_told(settings, parts)
        && !built.notices.contains(&told)
    {
        built.notices.push(told);
    }
    Ok((built, start))
}

/// How much of a stretch of a bead (a share of its volume) may lie inside a part before that part is cut out
/// of it ([`out_of_parts`]): a bead only touches the parts it lies on, and a curved one's fitted
/// faces may dip a hair into them.
const INSIDE_SHARE: f64 = 0.01;

/// Whether the boxes of `a` and `b` overlap by more than [`TOUCH`] every way: a bead lying on a
/// part's face only touches its box.
fn boxes_cross(a: &Body, b: &Body) -> bool {
    let (Ok(x), Ok(y)) = (a.exact_bounds(), b.exact_bounds()) else { return false };
    let depth = |lo: f64, hi: f64, lo2: f64, hi2: f64| hi.min(hi2) - lo.max(lo2);
    depth(x.min.x, x.max.x, y.min.x, y.max.x) > TOUCH
        && depth(x.min.y, x.max.y, y.min.y, y.max.y) > TOUCH
        && depth(x.min.z, x.max.z, y.min.z, y.max.z) > TOUCH
}

/// What `a` and `b` share; `None` where they only touch or the kernel cannot say.
fn shared_body(a: &Body, b: &Body) -> Option<Body> {
    if !boxes_cross(a, b) {
        return None;
    }
    solidcraft_kernel::boolean(a, b, BoolOp::Intersect).ok().flatten()
}

/// The volume `a` and `b` share; 0 where they only touch or the kernel cannot say.
fn shared_volume(a: &Body, b: &Body) -> f64 {
    shared_body(a, b).and_then(|common| common.volume_at(1e-9)).unwrap_or(0.0)
}

/// `beads` with what runs inside a part cut away: a run carried through a web or a gusset
/// standing on its joint, or into the wall at its end or beside it (FO42, FJ33, FJ35). Only a part
/// holding more than [`INSIDE_SHARE`] of the bead there is cut ([`run_into`]), and a run cut through
/// is a bead each side; a bead wholly inside one is dropped.
fn out_of_parts(beads: Vec<Body>, parts: &[(&str, &Body)]) -> Vec<Body> {
    let mut pieces = beads;
    for (_, part) in parts {
        let mut next = Vec::with_capacity(pieces.len());
        for piece in pieces {
            if known_clear(&piece, part) {
                next.push(piece);
                continue;
            }
            // (a bead clear of the part's box shares nothing with it: its volume, an exact
            // integration, is not measured; item 20)
            if !boxes_cross(&piece, part) {
                next.push(piece);
                continue;
            }
            // (nor one proved clear of it: a leaning part's box always crosses the bead's, W202)
            if clear::clear(&piece, part) {
                next.push(piece);
                continue;
            }
            next.extend(run_into::without(piece, part, parts));
        }
        pieces = next;
    }
    pieces
}

/// The parts a butt weld runs across that are none of its own: a web standing on the seam, which a
/// proud cap ran through (B42-11). Its plates hold its bead on purpose, and so does a backing strip.
/// None where its two plates are not both known.
fn across_a_butt<'a>(s: &WeldSettings, parts: &[(&'a str, &'a Body)]) -> Vec<(&'a str, &'a Body)> {
    let (Ok(mut groove), Ok(area), Ok(backing)) = (picked(s, "groove", parts), picked(s, "area", parts), picked(s, "backing", parts)) else {
        return Vec::new();
    };
    if let Some((part, index)) = plate_across(&groove, parts) {
        groove.push(Picked { part, index, at: None, edge: false });
    }
    let own = named(&[&groove, &area, &backing]);
    if own.len() < 2 || crate::weld::BACKING_ROOTS.contains(&s.root.as_str()) {
        return Vec::new();
    }
    parts.iter().enumerate().filter(|(i, _)| !own.contains(i)).map(|(_, part)| *part).collect()
}

/// `beads` with those that cross (share some volume: beads of one weld meeting in a corner or
/// across each other, FO42, FO43) joined into one body each; beads that only touch stay apart, and
/// so do the passes of one bead ([`bead_of`]), which are not compared: they are cells of one section,
/// each less the ones laid after it. A pass that crosses another bead is one with it, and that body
/// with every pass the other bead runs through. A union the kernel refuses leaves the two apart.
fn crossings_joined(beads: Vec<Body>) -> Vec<Body> {
    // (each with the bead it is a pass of: none once it is one with another bead)
    let mut joined: Vec<(Body, Option<usize>)> = Vec::with_capacity(beads.len());
    for mut bead in beads {
        let mut own = bead_of(&bead);
        let mut k = 0;
        while k < joined.len() {
            let (other, its) = &joined[k];
            // (beads whose boxes do not cross share nothing: no volume measured)
            if (own.is_some() && own == *its) || !boxes_cross(&bead, other) {
                k += 1;
                continue;
            }
            let (smaller, larger) = match (bead.volume_at(1e-9), other.volume_at(1e-9)) {
                (Some(u), Some(v)) => (u.min(v), u.max(v)),
                _ => (0.0, 0.0),
            };
            let shared = if smaller > 0.0 { shared_volume(&bead, other) } else { 0.0 };
            if shared > 1e-3 * smaller
                && let Ok(Some(one)) = solidcraft_kernel::boolean(other, &bead, BoolOp::Union)
            {
                // (a union may come back without one of the two, K360: a corner of three plates lost its upright
                // run. What it adds to the larger one tells; then what the other has past it stays a body)
                if one.volume_at(1e-9).is_none_or(|all| all > larger + 0.5 * (smaller - shared) - 1e-3 * smaller) {
                    joined.swap_remove(k);
                    (bead, own) = (one, None);
                    k = 0;
                    continue;
                }
                if let Ok(Some(rest)) = solidcraft_kernel::boolean(&bead, other, BoolOp::Cut) {
                    bead = rest;
                }
            }
            k += 1;
        }
        joined.push((bead, own));
    }
    joined.into_iter().map(|(bead, _)| bead).collect()
}

/// Whether `why` may be a refusal of a face of its own on each half alone: not built with one yet, refused by the
/// kernel, which alone lays such faces on parts that touch, or, across a
/// gap, beads with such a face that the kernel does not make or join, or a half that runs past its toe.
fn halves_refused(why: &WeldBuildRefusal) -> bool {
    use crate::weld_fillet_apart::FilletRefusal as Apart;
    // (nor round a ring that an opening cuts: the direct ring stops there, with one face; a cancelled build is no refusal)
    let kernel = matches!(why, WeldBuildRefusal::Fillet(crate::weld_fillet::FilletRefusal::Kernel(e)) if !matches!(e, KernelError::Stopped(_)));
    kernel || matches!(why, WeldBuildRefusal::NotBuiltYet(_) | WeldBuildRefusal::FilletApart(Apart::Invalid(_) | Apart::Kernel(_)))
}

/// [`build_with`] before a fillet's beads are kept out of the parts and joined.
fn build_any(settings: &WeldSettings, parts: &[(&str, &Body)], task: Option<&WeldTask>, curved: bool) -> Result<(BuiltWeld, Option<WeldPick>)> {
    let _span = solidcraft_profile::span("weld", "build_weld");
    let _asking = Asking::start(parts);
    let s = settings;
    // a floating weld reads its sketch, which only the model has ([`build_floating`])
    if s.path.is_some() {
        return Err(WeldBuildRefusal::NotBuiltYet("a floating weld without the model its sketch is in"));
    }
    // a weld on both sides with its own weld on the other side: each side built as a weld of its
    // own, the other side's bead cut back where the arrow side's already fills
    if let Some((arrow, other)) = s.sides_apart() {
        let mut built = build_weld(&arrow, parts)?;
        // (a mitre's seam that closes on itself is both sides: one bead, not a second in its place)
        if matches!(other.weld_type.as_str(), "edge" | "butt") && mitre::one_ring(&arrow, parts) {
            built.notices.push(WeldNotice::OtherSideNotBuilt { why: "the seam runs all the way round, so both sides are one bead".to_owned() });
            return Ok((built, None));
        }
        // (the root of a single V is this weld's backing run: not refused as a weld on the other
        // side alone is, [`other_side_closed`])
        let far = lengths::build(&other, parts, None, false).map(|(far, _)| far);
        let far = one_foot::freed(&other, parts, far.map(|far| (far, None))).and_then(|(mut far, _)| {
            // (whole beside lengths on the arrow side: those run on past a notch, this one stays on the foot clicked;
            // elsewhere both sides are cut to it together, [`build_with`])
            if one_foot::on_whole_joint(s) {
                one_foot::only_clicked(&other, parts, &mut far)?;
            }
            Ok(far)
        });
        other_side_added(&mut built, far, true);
        // shortcut: no start saved for a weld on both sides apart, until its sides save their own
        return Ok((built, None));
    }
    // two half shells clicked at both their seams: each is welded, not the one nearest all the clicks
    if let Some(seams) = shell::each_seam(s, parts) {
        return Ok((shell::laid(&seams, parts, task, curved)?, None));
    }
    // a fillet on two plates' outer edges or faces at an open corner lies in the corner of their ends: by
    // the edges it was drawn at 75 % of its size, by the faces refused
    let ends = open_corner::by_outer_picks(s, parts);
    let s = ends.as_ref().unwrap_or(s);
    // a fillet over a groove (guide BT08, BT09): picked on the bevelled part's face above the
    // groove and the other part, which touch at the groove's root: on the groove weld's flush
    // face, in the corner of the faces' planes, not down in the groove; on both sides (guide
    // BT10, a K under the stem) the same in the corner behind the standing part
    // (not a face over a bend or a rounded edge lying on the other part, whose fillet lies in the
    // bend's curve: SM26, B5)
    if s.weld_type == "fillet"
        && two_parts_faces(s, parts)
        && bends_for_face(s, parts).is_none()
        && let Some(mut built) = planes_fillet(s, parts)
    {
        // (it was the arrow side's bead, without a word)
        if s.side == "other" && !s.both_sides {
            match far_planes_fillet(s, parts) {
                Some(far) => built = far,
                None => other_side_added(&mut built, Err(WeldBuildRefusal::WrongJoint(NO_FAR_CORNER_PICK)), false),
            }
        }
        if s.all_around {
            built.notices.push(WeldNotice::AroundNotBuilt { why: "the bead over the gap in this joint lies along the picked face only".to_owned() });
        }
        if s.both_sides {
            let far = far_planes_fillet(s, parts).ok_or(WeldBuildRefusal::Picks("no corner behind the standing part for the other side's fillet"));
            other_side_added(&mut built, far, false);
        }
        return Ok((built, None));
    }
    // the two walls' ends at the open seam over a folded corner: that corner's face, without it (W848)
    if matches!(s.weld_type.as_str(), "fillet" | "edge" | "butt")
        && let Some(built) = corner_fill::rip_alone(s, parts)
    {
        return Ok((built?, None));
    }
    // the two ends of bends stopping at a box corner's relief picked (F2, F3, AlexanderMech 19 Dec):
    // the relief filled as if it were not cut, one body, read first: otherwise the fillet in the
    // corner of the ends' planes lays a triangular block in the relief ([`planes_fillet`])
    if matches!(s.weld_type.as_str(), "fillet" | "edge" | "butt")
        && !corner_fill::walls_clicked(s, parts)
        && let Some(built) = corner_fill::by_itself(s, parts)
            .map(Ok)
            .or_else(|| corner_fill::picked_corners(s, parts, task, curved))
            .or_else(|| corner_fill::sharp(s, parts).map(Ok))
            .or_else(|| corner_fill::unlike_sheets(s, parts).then_some(Err(WeldBuildRefusal::WrongJoint(corner_fill::UNLIKE_SHEETS))))
    {
        // (or by any of its edges, by one pick, several corners at once, or with the walls' ends, W112)
        let mut built = built?;
        // (it runs along no path a length could be laid on, but for one with the seam over it, which tells its own)
        if !built.notices.iter().any(|n| matches!(n, WeldNotice::PathCourse { .. })) {
            built.notices.push(WeldNotice::NoPath);
        }
        // (a flush fill is one from either side; a face or a root bead asked inside the corner is not
        // laid yet: said, not dropped)
        // (a butt weld on the side clicked: Other side of a click on the inside is the outside, where the face is laid)
        let faced = relief_face(s).is_some() && relief::depth_asked(s).is_none();
        let inside = if s.weld_type == "butt" { faced && corner_fill::asked_inside(s, parts) } else { s.side == "other" };
        if faced && inside && !s.both_sides && s.side != "other" {
            built.notices.push(WeldNotice::Curved(relief::FLAT_INSIDE.to_owned()));
        }
        let faced_inside = faced && (s.both_sides || (s.side == "other" && inside));
        if faced_inside || (s.weld_type == "butt" && s.root != "as_welded") {
            let why = "a filled corner is flush on its inside for now".to_owned();
            built.notices.push(WeldNotice::OtherSideNotBuilt { why });
        }
        return Ok((built, None));
    }
    // two separate sheets that end short of each other round an open corner (B1-10, B1-16): read as one
    // folded part they bound the same notch. Two faces turned to each other lie on no edge weld's flush
    // ends, and the joint search took a joint anywhere else on the two parts: the notch is asked first
    let sheets_corner = |s: &WeldSettings| {
        let (name, asked, one) = seam::as_one_part(s, parts)?;
        notch_fill(&asked, &[(name, &one)], task, curved)
    };
    if s.weld_type == "edge"
        && seam::turned_faces(s, parts)
        && let Some(Ok(built)) = sheets_corner(s)
    {
        return Ok((built, None));
    }
    // a butt weld there fills the whole square, as in one folded part (AlexanderMech, 22 Dec): the groove
    // builder drew the triangle between the outer edges, which is a fillet's
    // (from the other side and from both it is the same square, right through the corner)
    // (partial penetration the lowest part of the same corner, w566; with a root bead, a root gap, an added fillet or
    // the other side it stays the groove builder's, which lays those or says why not)
    let plain = !s.both_sides && s.side != "other" && !s.add_fillet && s.root == "as_welded" && s.root_gap.is_none();
    if s.weld_type == "butt"
        && (s.penetration != "partial" || plain)
        && let Some((name, asked, one)) = seam::as_one_part(s, parts)
        && seam::open_corner(&asked, &one)
        && let Some(Ok(built)) = notch_fill(&asked, &[(name, &one)], task, curved)
    {
        return Ok((built, None));
    }
    // the other side, or both, of an open corner whose sheets do not touch: the inside and the outside corner each a
    // weld of its own. The arrow side is built for the other side alone too: a gap too wide is refused for both alike
    // (asked before the arrow side is built: that alone passed for both, the other side told as not built)
    if (s.both_sides || s.side == "other")
        && let Some(far) = open_corner::across_a_gap(s, parts)
    {
        let near = WeldSettings { both_sides: false, side: "arrow".to_owned(), ..s.clone() };
        let (mut built, _) = build_any(&near, parts, task, curved)?;
        let far = build_any(&far, parts, task, curved).map(|(far, _)| far);
        if !s.both_sides {
            return Ok((far?, None));
        }
        other_side_added(&mut built, far, false);
        return Ok((built, None));
    }
    let whole = build_parts(s, parts, task, curved);
    // a seam between two walls of one part (a folded box's corner, a rolled tube's closing seam):
    // where the part alone names no joint, the weld is built between its two halves either side
    // of the seam, the part cut through the middle of the gap between the picks (pg-merge, SM01)
    if whole.as_ref().is_ok_and(|(b, _)| !b.bodies.is_empty()) {
        return whole;
    }
    // (what a butt weld round a flush tab is refused for stands)
    if s.weld_type == "butt" && picked(s, "groove", parts).is_ok_and(|picks| !round_groove::butt_slots(parts, &picks).0.is_empty()) {
        return whole;
    }
    // a rolled part lapped over itself, a duct's or a tube's own ends (W683): each end on the round skin of the
    // other layer. Cut in halves between two clicks, both layers were cut through
    if let Some(built) = round_lap::fillet(s, parts, task, curved) {
        return built.map(|built| (built, None));
    }
    // a face of its own on each half where it is not built (with blended toes, a corner no wall reaches over):
    // the first half's on both, the user told
    // shortcut: one face; upgrade when the builders of those corners draw two
    if s.weld_type == "fillet"
        && let (_, Some(_)) = fillet_faces(s)
        && whole.as_ref().is_err_and(halves_refused)
    {
        let mut one = s.clone();
        (one.different_halves, one.face2) = (false, None);
        one.size.remove("h2");
        one.size.entry("h".to_owned()).or_insert(HALF_FACE_HEIGHT);
        let (mut built, start) = build_any(&one, parts, task, curved)?;
        built.notices.push(WeldNotice::Curved("A face of its own on each half is not drawn on this joint: the first half's is on both.".to_owned()));
        return Ok((built, start));
    }
    // the picks lie on a mitre with another part, no seam of one part: cut in halves between two
    // picks, the part's ring opened there and the bead ran the wrong way round it (W119)
    if s.weld_type == "edge" && matches!(whole, Err(WeldBuildRefusal::Mitre(_))) {
        return whole;
    }
    // two flat faces whose planes make an inside corner, neither reaching the other (a notched
    // corner of a folded box): the fillet in the corner of their planes, over the notch
    if s.weld_type == "fillet"
        && let Some(built) = planes_fillet(s, parts)
    {
        return Ok((folded::sided(s, built, || folded_far(s, parts)), None));
    }
    // the same open corner between two separate sheets: neither reaches the other, so the gap builder found
    // no edge over a face and took the joint for a curved one (B1-10). Its refusal of too wide a gap stands
    if s.weld_type == "fillet"
        && !s.both_sides
        && !s.all_around
        && s.side != "other"
        && matches!(whole, Err(WeldBuildRefusal::NotBuiltYet(_)))
        && let Some((name, asked, one)) = seam::as_one_part(s, parts)
        && let Some(built) = seam::over_its_gap(&asked, name, &one)
            .and_then(|(grown, told)| {
                let mut built = planes_fillet(&grown, &[(name, &one)])?;
                built.notices.push(told);
                Some(built)
            })
            .or_else(|| planes_fillet(&asked, &[(name, &one)]))
    {
        return Ok((built, None));
    }
    // and an edge weld on it by the sheets' edges
    if s.weld_type == "edge" && matches!(whole, Err(WeldBuildRefusal::Picks(_))) {
        match sheets_corner(s) {
            Some(Ok(built)) => return Ok((built, None)),
            Some(Err(why @ WeldBuildRefusal::NotchTooWide { .. })) => return Err(why),
            _ => {}
        }
    }
    // the same corner from outside: an edge or butt weld fills the notch between the walls' ends,
    // and a slit between two walls is cut and filled at the slit: clicks on the walls' sides are
    // read at the seam between them (from the sides themselves the notch was the whole inside of the
    // box, and the cut halfway between the clicks went through a wall)
    let at_seam = matches!(s.weld_type.as_str(), "edge" | "butt").then(|| seam::seam_picks(s, parts)).flatten();
    let s = at_seam.as_ref().unwrap_or(s);
    // a slit's two end faces: the cap lies along their outer edges. By the faces the joint search took the
    // sheet's underside, where the flange's bend was read as uneven ends (B1-11, B31-9)
    let at_slit = (s.weld_type == "edge").then(|| seam::slit_picks(s, parts)).flatten();
    let s = at_slit.as_ref().unwrap_or(s);
    if matches!(s.weld_type.as_str(), "edge" | "butt")
        && let Some(built) = notch_fill(s, parts, task, curved)
    {
        // (no seam of this part: what the parts together were refused for says more)
        if matches!((&built, &whole), (Err(WeldBuildRefusal::Picks(_)), Err(why)) if !matches!(why, WeldBuildRefusal::Picks(_))) {
            return whole;
        }
        return Ok((built?, None));
    }
    // a wall's side with another wall's end across the slit (a closed corner): no two plates' ends,
    // which the halves' groove reader needs
    if s.weld_type == "butt"
        && let Some(built) = slit_weld(s, parts, true)
    {
        return built;
    }
    // a hem's leg clicked on its end, or on the sheet beside it (B39-10)
    let at_leg = hem::leg_picks(s, parts);
    let s = at_leg.as_ref().unwrap_or(s);
    if let Some((name, halves, split)) = one_part_halves(s, parts) {
        let mut all: Vec<(&str, &Body)> = parts.iter().copied().filter(|(n, _)| *n != name).collect();
        all.extend(halves.iter().map(|(n, b)| (n.as_str(), b)));
        let halved = build_parts(&split, &all, task, curved);
        // the part alone named no joint: what keeps the joint between its halves from building is
        // the true reason (WS3: not "pick an edge at their flush ends" on the flush ends picked)
        if let (Err(WeldBuildRefusal::Picks(_)), Err(why)) = (&whole, &halved)
            && !matches!(why, WeldBuildRefusal::Picks(_))
        {
            // a slit between two flat ends of the part that its halves refuse (a folded box's
            // return flanges meeting in a mitre at the rim, SM13, F15): the slit filled below
            if s.weld_type == "butt"
                && let Some(built) = slit_weld(s, parts, false)
            {
                return built;
            }
            return Err(why.clone());
        }
        if let Ok((built, start)) = halved
            && !built.bodies.is_empty()
        {
            let whole_body = parts.iter().find(|(n, _)| *n == name).map(|(_, b)| *b);
            let start = start.map(|mut p| {
                if p.body.as_deref().is_some_and(|b| halves.iter().any(|(h, _)| h == b)) {
                    p.body = Some(name.to_owned());
                    p.name = None;
                    if let (Some(q), Some(b)) = (p.face, whole_body) {
                        p.index = b.nearest_face(q.into()).map(|(_, f)| f);
                    }
                }
                p
            });
            return Ok((built, start));
        }
    }
    // the same seam where its ends' outer faces are curved (a round rolled tube: SM40)
    if s.weld_type == "butt"
        && let Some(built) = slit_weld(s, parts, false)
    {
        return built;
    }
    whole
}

/// `face` as high (or deep) as fits, and the notice telling it, where a fill refused it (`why`, `fit`)
/// as higher than half a circle over the groove's mouth (Q135: 1 mm over a tube's 0.8 mm seam, SM39),
/// or as dipping into the groove's sides; a dip a little less than that, so no wall ends in a thin
/// lip. No notice where the two sizes read the same (1 mm over a gap a rounding under 2, B22-10).
fn lowered_face(face: Contour, why: &solidcraft_kernel::FillFailure, fit: Option<f64>) -> Option<(Contour, Option<WeldNotice>)> {
    use solidcraft_kernel::FillFailure;
    let fits = fit.filter(|f| *f > 0.0)?;
    let (low, asked, used) = match (face, why) {
        (Contour::Convex { height }, FillFailure::ConvexFaceTooHigh { .. }) => (Contour::Convex { height: fits }, height, fits),
        (Contour::ConvexBlended { height, overlap }, FillFailure::ConvexFaceTooHigh { .. }) => {
            (Contour::ConvexBlended { height: fits, overlap }, height, fits)
        }
        (Contour::Concave { depth }, FillFailure::ConcaveFaceCrossesWall { .. } | FillFailure::ConcaveFaceTooDeep { .. }) => {
            (Contour::Concave { depth: 0.98 * fits }, depth, 0.98 * fits)
        }
        _ => return None,
    };
    let told = (format!("{asked:.2}") != format!("{used:.2}")).then_some(match low {
        Contour::Concave { .. } => WeldNotice::Curved(format!(
            "A concave face {asked:.2} mm deep does not fit on this narrow weld: it is drawn {used:.2} mm deep, the most that fits."
        )),
        _ => WeldNotice::FaceHeightReduced { asked, height: used },
    });
    (used < asked).then_some((low, told))
}

/// Why the fill of a straight, bent or turned groove, or of a flare groove, was refused, and the
/// size that builds; `None` for any other refusal.
fn fill_refusal(refused: &WeldBuildRefusal) -> Option<(&solidcraft_kernel::FillFailure, Option<f64>)> {
    match refused {
        WeldBuildRefusal::Groove(GrooveRefusal::Fill { why, fit })
        | WeldBuildRefusal::Bent(BentRefusal::Groove(GrooveRefusal::Fill { why, fit }))
        | WeldBuildRefusal::Revolved(RevolvedRefusal::Groove(GrooveRefusal::Fill { why, fit }))
        | WeldBuildRefusal::Flare(FlareRefusal::Fill { why, fit }) => Some((why, *fit)),
        _ => None,
    }
}

/// [`flare`], with a face too high (or deep) for the rounds built as high as fits, the user told.
fn flare_to_fit(s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
    let refused = match flare(s, parts) {
        Err(refused) => refused,
        done => return done,
    };
    let low = fill_refusal(&refused).and_then(|(why, fit)| lowered_face(contour(s), why, fit));
    // (a dip that reads as none is a flat face)
    let low = low.filter(|(face, _)| !matches!(face, Contour::Concave { depth } if *depth < 0.005));
    if let Some((Contour::Convex { height: h } | Contour::Concave { depth: h }, told)) = low {
        let mut lower = s.clone();
        lower.size.insert("h".to_owned(), h);
        if let Ok(mut built) = flare(&lower, parts) {
            built.notices.extend(told);
            return Ok(built);
        }
    }
    flare_less_blended(s, parts).or_else(|| flare_flat(s, parts)).ok_or(refused)
}

/// What the user is told of blended toes that do not fit beside a flare groove at all (the notice adds the stop).
pub(crate) const TOES_PLAIN: &str = "Blended toes do not fit here: a part ends at the weld's edge, or falls away from it. The toes are drawn plain";
/// A flare weld whose blended toes do not fit as asked, the user told: run out half or a quarter as far (a
/// thin round falls away from the face too soon for more), else with plain toes. `None` where that is not why.
fn flare_less_blended(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<BuiltWeld> {
    if !s.blend_toes {
        return None;
    }
    let asked = s.overlap.unwrap_or(BLEND_OVERLAP);
    let told = |mut built: BuiltWeld, text: String| {
        built.notices.push(WeldNotice::Groove(WeldNote { text, warning: false }));
        built
    };
    for o in [asked / 2.0, asked / 4.0] {
        if let Ok(built) = flare(&WeldSettings { overlap: Some(o), ..s.clone() }, parts) {
            return Some(told(built, format!("The blended toes run out {o:.2} mm here, not {asked:.2} mm: more does not fit beside the round.")));
        }
    }
    let plain = flare_to_fit(&WeldSettings { blend_toes: false, ..s.clone() }, parts).ok()?;
    Some(told(plain, "Blended toes do not fit here: a part ends at the weld's edge, or falls away from it. The toes are drawn plain.".to_owned()))
}

/// A flare weld asked with a concave face laid flat, the user told: its toes lie where the rounds run
/// level with the face, so any dip cuts into them (B19-14). `None` for another face, or where it does not
/// build flat either.
fn flare_flat(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<BuiltWeld> {
    if s.face != "concave" {
        return None;
    }
    let mut built = flare(&WeldSettings { face: "flat".to_owned(), ..s.clone() }, parts).ok()?;
    let text = "A concave face does not fit here: the rounds run level with the weld's face at its edges, so a dip would cut into them. The weld is drawn flat.";
    built.notices.push(WeldNotice::Curved(text.to_owned()));
    Some(built)
}

/// [`slit_fill`] in the lengths asked, with the start chosen afresh ([`butt_extent`]).
fn slit_weld(s: &WeldSettings, parts: &[(&str, &Body)], closed: bool) -> Option<Result<(BuiltWeld, Option<WeldPick>)>> {
    let built = slit_fill(s, parts, closed)?;
    Some(built.and_then(|mut built| butt_extent(s, parts, &mut built).map(|start| (built, start))))
}

/// A butt weld on a straight seam of one part, its two ends' flat faces facing each other across
/// a slit (a round rolled tube's seam, SM40), whose outer faces are curved, so the groove reader
/// (plane outer faces only) refuses it, or whose halves the groove reader refuses (a folded box's
/// return flanges meeting in a mitre at the rim, SM13, F15): the slit filled as asked (its face
/// and depth, the butt gap band as [`notch_pair`]'s) and carried along the seam where both ends stand. Each pick is an
/// end's flat face or an edge of it; a picked edge along the seam names the arrow side, else the
/// arrow side is the one farther from the part's middle. One end's flat face picked alone names the
/// end across the slit too ([`end_across`]), and so does one edge of it along the seam ([`seam::end_beside`]). `None` where the picks name no two ends of one part
/// bounding such a slit; with `closed`, only where they are two edges, of a wall's side and
/// of another wall's end across from it (a folded box's closed corner), else `None`.
/// A root bead asked is laid as high as the slit takes, told, as in any narrow groove (B6-U2).
/// The other side is the one across the sheet; from both it is one bead with the face asked on each, or, filled only partly,
/// a bead at each face, its depth inwards (W681). Laid in the passes asked, or its own, from the root up.
/// Built whole, the seam's run told for [`slit_weld`], which lays it in its lengths.
/// shortcut: straight (no backing strip or end shapes);
/// upgrade when a rolled seam is asked for with them.
fn slit_fill(s: &WeldSettings, parts: &[(&str, &Body)], closed: bool) -> Option<Result<BuiltWeld>> {
    let groove = picked(s, "groove", parts).ok()?;
    let [a, b] = match groove[..] {
        [a, b] if !closed || (a.edge && b.edge) => [a, b],
        [a] if !a.edge && !closed => {
            let body = parts[a.part].1;
            let (index, at) = end_across(body, a.index, a.at?)?;
            // (a hem's leg under its panel is no seam: as `slit_across`)
            let large = two_largest(body);
            if large.contains(&a.index) || large.contains(&index) {
                return None;
            }
            [a, Picked { part: a.part, index, at: Some(at), edge: false }]
        }
        // (one edge of the seam: the side of the sheet it lies on is the arrow side, as with both edges)
        [a] if !closed => [a, seam::end_beside(parts[a.part].1, &a)?],
        _ => return None,
    };
    // (an edge of either side of the sheet: the two ends ran opposite ways, B31-5)
    let [a, b] = if a.edge || b.edge { seam::slit_edges(parts[a.part].1, &a, &b).unwrap_or([a, b]) } else { [a, b] };
    let (pa, pb) = (a.at?, b.at?);
    if a.part != b.part {
        return None;
    }
    let body = parts[a.part].1;
    let edges = body.edge_faces_and_points();
    let normal = |f: usize| body.face_plane_normal(f).ok().flatten().map(|n| n.value);
    // each end's flat face: the one picked, or of the picked edge's flat faces the one facing the other pick
    let end_face = |p: &Picked, towards: [f64; 3]| -> Option<usize> {
        if !p.edge {
            return normal(p.index).map(|_| p.index);
        }
        let facing = |f: &usize| normal(*f).map_or(f64::NEG_INFINITY, |n| dot(n, towards));
        edges.get(p.index)?.0.iter().map(|&f| f as usize).filter(|&f| normal(f).is_some()).max_by(|x, y| facing(x).total_cmp(&facing(y)))
    };
    let ab = vunit(vsub(pb, pa))?;
    let (fa, fb) = (end_face(&a, ab)?, end_face(&b, vscale(ab, -1.0))?);
    let (na, nb) = (normal(fa)?, normal(fb)?);
    // (ends facing each other within 20°, as notch_pair's butt seam; cos 20°)
    if dot(na, nb) > -0.939_692_620_785_908_4 {
        return None;
    }
    // each end face's straight edges, as (edge, first point, last point)
    let lines = |f: usize| -> Vec<(usize, [f64; 3], [f64; 3])> {
        edges
            .iter()
            .enumerate()
            .filter(|(_, (fs, ps))| fs.contains(&(f as u32)) && ps.len() > 1)
            .filter_map(|(e, (_, ps))| {
                let (p, q) = (ps.first()?, ps.last()?);
                let (p, q) = ([p.x, p.y, p.z], [q.x, q.y, q.z]);
                let u = vunit(vsub(q, p))?;
                let straight = ps.iter().all(|v| {
                    let w = vsub([v.x, v.y, v.z], p);
                    let off = vsub(w, vscale(u, dot(w, u)));
                    dot(off, off) < 1e-10
                });
                straight.then_some((e, p, q))
            })
            .collect()
    };
    let (la, lb) = (lines(fa), lines(fb));
    let long = |l: &(usize, [f64; 3], [f64; 3])| dot(vsub(l.2, l.1), vsub(l.2, l.1));
    let way = |l: &(usize, [f64; 3], [f64; 3])| vunit(vsub(l.2, l.1));
    // (the longest way both ends run: a wall's side facing another wall's end across a closed
    // corner is longer along the wall than up the seam)
    let both = |x: &(usize, [f64; 3], [f64; 3])| {
        let beside = lb.iter().filter(|y| way(x).zip(way(y)).is_some_and(|(u, v)| dot(u, v).abs() > 1.0 - 1e-6));
        beside.map(|y| long(x).min(long(y))).fold(0.0, f64::max)
    };
    let d = la.iter().max_by(|x, y| both(x).total_cmp(&both(y))).and_then(way)?;
    let flat = |p: [f64; 3]| vsub(p, vscale(d, dot(p, d)));
    let middle = body.exact_bounds().ok().map(|r| flat(arr((r.min + r.max) / 2.0)))?;
    // each end's toe and root: its two lines along the seam, the toe the picked edge, else the
    // line farther from the part's middle; and the stretch along the seam both lines span, and the
    // toe alone
    let ends = |l: &[(usize, [f64; 3], [f64; 3])], p: &Picked| -> Option<([f64; 3], [f64; 3], [f64; 2], [f64; 2])> {
        let along: Vec<_> = l.iter().filter(|(_, u0, u1)| vunit(vsub(*u1, *u0)).is_some_and(|u| dot(u, d).abs() > 1.0 - 1e-6)).collect();
        let [x, y] = along[..] else { return None };
        let far = |t: &(usize, [f64; 3], [f64; 3])| dot(vsub(flat(t.1), middle), vsub(flat(t.1), middle));
        let picked_toe = |t: &(usize, [f64; 3], [f64; 3])| p.edge && t.0 == p.index;
        let (toe, root) = if picked_toe(y) || (!picked_toe(x) && far(y) > far(x)) { (y, x) } else { (x, y) };
        let span = |t: &(usize, [f64; 3], [f64; 3])| [dot(t.1, d).min(dot(t.2, d)), dot(t.1, d).max(dot(t.2, d))];
        let (st, sr) = (span(toe), span(root));
        Some((flat(toe.1), flat(root.1), [st[0].max(sr[0]), st[1].min(sr[1])], st))
    };
    let ((ta, mut ra, mut sa, toe_a), (tb, mut rb, mut sb, toe_b)) = (ends(&la, &a)?, ends(&lb, &b)?);
    // a wall's side facing the other wall's end bounds the slit only as deep as that end stands
    let depth_to = |t: [f64; 3], r: [f64; 3], other: [f64; 3]| {
        let u = vunit(vsub(r, t))?;
        Some(vadd(t, vscale(u, dot(vsub(other, t), u))))
    };
    let deep = |t: [f64; 3], r: [f64; 3]| dot(vsub(r, t), vsub(r, t)).sqrt();
    if deep(ta, ra) > deep(tb, rb) + TOUCH {
        (ra, sa) = (depth_to(ta, ra, rb)?, toe_a);
    } else if deep(tb, rb) > deep(ta, ra) + TOUCH {
        (rb, sb) = (depth_to(tb, rb, ra)?, toe_b);
    } else if closed {
        return None;
    }
    let (t0, t1) = (sa[0].max(sb[0]), sa[1].min(sb[1]));
    if t1 - t0 < 1e-6 {
        return None;
    }
    let len = |v: [f64; 3]| dot(v, v).sqrt();
    let sheet = len(vsub(ta, ra)).min(len(vsub(tb, rb)));
    let gap = len(vsub(tb, ta)).max(len(vsub(rb, ra)));
    if let Some(band) = s.tolerance(Joint::Butt, Deviation::Gap, Sizes { t: sheet, reach: Some(sheet), ..Sizes::default() }, level(s))
        && let Some(past) = band.refused_past
        && gap > past + GAP_SLACK
    {
        return Some(Err(WeldBuildRefusal::TooFarApart { gap, max: past, what: "a butt weld", standard: band.source }));
    }
    // (from the other side the section is turned over: the root is its toe)
    let ([ta, ra], [tb, rb]) = if s.side == "other" && !s.both_sides { ([ra, ta], [rb, tb]) } else { ([ta, ra], [tb, rb]) };
    // the section square to the seam: x across from a's end to b's, y out of the part
    let mid = vscale(vadd(ta, tb), 0.5);
    let x = vunit(vsub(tb, ta))?;
    let mut y = vunit(cross(d, x))?;
    if dot(y, vsub(ta, ra)) < 0.0 {
        y = vscale(y, -1.0);
    }
    let v = |p: [f64; 3]| Vec2::new(dot(vsub(p, mid), x), dot(vsub(p, mid), y));
    let face = if s.blend_toes {
        Contour::ConvexBlended { height: s.size.get("h").copied().unwrap_or(FACE_HEIGHT), overlap: s.overlap.unwrap_or(BLEND_OVERLAP) }
    } else {
        contour(s)
    };
    let depth = if s.penetration == "partial" {
        match size(s, "s") {
            Ok(depth) => Some(depth),
            Err(e) => return Some(Err(e)),
        }
    } else {
        None
    };
    let (left, right, up) = ([Seg2::Line { a: v(ta), b: v(ra) }], [Seg2::Line { a: v(tb), b: v(rb) }], Some(Vec2::new(0.0, 1.0)));
    // (a depth from the bottom up, as in every gap open right through)
    // (but one of a weld on both sides from its own face, flat across the slit at its depth, as between plates: W620)
    let hung = depth.is_some() && s.far_welded;
    let under = hung.then_some(Contour::Flat);
    let low = |options: &FillOptions| lowest([&left, &right], up, options, 1e-6);
    let sharp = low(&FillOptions { run_out: None, face, second_face: under, depth }).and_then(|low| low.told);
    let filled_with = |face: Contour, second_face: Option<Contour>| {
        let options = FillOptions { run_out: None, face, second_face, depth };
        match low(&options) {
            Some(low) => {
                let [left, right] = low.walls();
                fill_channel(left, right, up, &low.options)
            }
            None => fill_channel(&left, &right, up, &options),
        }
    };
    let frame = Plane { origin: Vec3::from(vadd(mid, vscale(d, t0))), x: Vec3::from(x), y: Vec3::from(y) };
    // the frame's normal (x × y) runs along d or against it
    let (start, end) = if dot(cross(x, y), d) > 0.0 { (0.0, t1 - t0) } else { (t0 - t1, 0.0) };
    // (from the same end whichever side it is welded from, as [`groove_run`])
    let turned = d.into_iter().find(|c| c.abs() > 1e-3).is_some_and(|c| c < 0.0);
    let run = if turned { [t1, t0] } else { [t0, t1] }.map(|t| vadd(mid, vscale(d, t)));
    let in_passes = |body: Body, mut notices: Vec<WeldNotice>| -> Result<BuiltWeld> {
        let laid = passes_of(s, &frame, &|frame| Section::straight(&body, frame), None, &mut notices)?;
        notices.push(WeldNotice::PathRun { ends: run });
        Ok(BuiltWeld { bodies: laid.filter(|passes| !passes.is_empty()).unwrap_or_else(|| vec![body]), notices })
    };
    if s.both_sides {
        // (its root lies inside the weld, with no bead of its own, as between plates)
        let through = |face: Contour, second_face: Option<Contour>| -> Result<BuiltWeld> {
            match filled_with(face, second_face)? {
                Ok(fill) => {
                    let body = extrude_planar_regions(&frame, &[fill.region], start, end)?;
                    in_passes(body, Vec::new())
                }
                Err(r) => Err(GrooveRefusal::Fill { why: r.why, fit: r.fit }.into()),
            }
        };
        if depth.is_none()
            && let Ok(built) = butt_faces(s, true, false, &|_| None, &through)
        {
            return Some(Ok(built));
        }
        let one = |side: &str| {
            let root = if depth.is_none() { "as_welded".to_owned() } else { s.root.clone() };
            WeldSettings { both_sides: false, far_welded: true, side: side.to_owned(), root, ..s.clone() }
        };
        let mut built = match slit_fill(&one("arrow"), parts, closed)? {
            Ok(built) => built,
            Err(why) => return Some(Err(why)),
        };
        if let Some(far) = slit_fill(&one("other"), parts, closed) {
            other_side_added(&mut built, far, true);
        }
        return Some(Ok(built));
    }
    let filled = |face: Contour| filled_with(face, under);
    let mut told = None;
    let mut laid_face = face;
    let fill = match filled(face) {
        Ok(Ok(fill)) => fill,
        Ok(Err(r)) => match lowered_face(face, &r.why, r.fit).map(|(low, notice)| (filled(low), low, notice)) {
            Some((Ok(Ok(fill)), low, notice)) => {
                (told, laid_face) = (notice, low);
                fill
            }
            _ => return Some(Err(GrooveRefusal::Fill { why: r.why, fit: r.fit }.into())),
        },
        Err(e) => return Some(Err(e.into())),
    };
    let (fill, root_told) = match touching::root_height(s) {
        None => (fill, None),
        Some(_) if hung => (fill, (s.side != "other").then(|| WeldNotice::Curved(BOTH_WELDS_THE_BACK.to_owned()))),
        Some(height) => {
            let mut lower = touching::LOWER.into_iter().map(|k| k * height);
            let rooted = lower.find_map(|h| Some((filled_with(laid_face, Some(Contour::Convex { height: h })).ok()?.ok()?, h)));
            match rooted {
                Some((fill, h)) => (fill, (h < height).then_some(WeldNotice::RootBead { height: Some(h) })),
                None => (fill, Some(WeldNotice::RootBead { height: None })),
            }
        }
    };
    let body = match extrude_planar_regions(&frame, &[fill.region], start, end) {
        Ok(body) => body,
        Err(e) => return Some(Err(e.into())),
    };
    let told = told.into_iter().chain(sharp.map(|note| WeldNotice::Groove(weld_note(&note, 1e-6)))).chain(whole_depth(depth, sheet));
    Some(in_passes(body, told.chain(root_told).collect()))
}

/// What the user is told where the `depth` of a partial penetration weld is all of the `thickness` there is.
fn whole_depth(depth: Option<f64>, thickness: f64) -> Option<WeldNotice> {
    depth
        .filter(|d| *d >= thickness - 1e-6)
        .map(|d| WeldNotice::Curved(format!("The depth asked, {d:.2} mm, is all of the {thickness:.2} mm thickness: the weld goes right through.")))
}

/// A fillet in the inside corner of the planes of the two flat faces picked in `line`, where
/// neither face reaches the other (no joint is found between them), or over a groove between two
/// parts ([`corner_fillet`]). `None` where the picks name no two flat faces making such a corner.
fn planes_fillet(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<BuiltWeld> {
    let line = picked(s, "line", parts).ok()?;
    let (size, look) = (|k: &str| s.size.get(k).copied(), corner_look::Look { s, parts });
    let faces = match line[..] {
        [a, b] if !a.edge && !b.edge => [(a.part, a.index, a.at?), (b.part, b.index, b.at?)],
        // an open corner of one folded part, by its inside edges or one wall (B31-6), or several of them
        _ => return folded_fillet(s, parts, &line, false),
    };
    // a tab through its slot whose shoulders touch the plate: the gap builder's, with its ends, lengths
    // and the leg that fits (B7-1). shortcut: both sides and all around stay here, as the gap builder
    // takes the shoulders' side for the other one; upgrade when it reads the tab's
    if faces[0].0 != faces[1].0 && !s.both_sides && !s.all_around && covered::across_a_slit(parts, faces) {
        return None;
    }
    // (a folded part's two outside faces: the corner of the ends between them)
    corner_fillet(parts, faces, &size, &look, true).or_else(|| folded_fillet(s, parts, &line, false))
}

/// The fillet `s` in the open corners of one folded part that the picks `line` name, on the side clicked;
/// `far`: on the other one, outside for a click inside.
fn folded_fillet(s: &WeldSettings, parts: &[(&str, &Body)], line: &[Picked], far: bool) -> Option<BuiltWeld> {
    let (size, look) = (|k: &str| s.size.get(k).copied(), corner_look::Look { s, parts });
    folded::fillets(s, parts, line, far, |walls| corner_fillet(parts, walls, &size, &look, true))
}

/// The other side of the fillet `s` in a folded part's open corners ([`folded_fillet`]).
fn folded_far(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<BuiltWeld> {
    folded_fillet(s, parts, &picked(s, "line", parts).ok()?, true)
}

/// [`planes_fillet`] behind the standing part, for a fillet on both sides (guide BT10: a K under
/// a stem): of the part a line into it from its picked face comes out of at a flat face looking
/// the other way, that face with the other part's picked face, over the far groove where there is
/// one, else in their plain inside corner. `None` where no such corner is found.
fn far_planes_fillet(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<BuiltWeld> {
    let line = picked(s, "line", parts).ok()?;
    let [a, b] = line[..] else { return None };
    let (size, look) = (|k: &str| s.size.get(k).copied(), corner_look::Look { s, parts });
    for (wall, base, turned) in [(a, b, false), (b, a, true)] {
        let body = parts[wall.part].1;
        let (Some(at), Some(on)) = (wall.at, base.at) else { continue };
        let Some(n) = body.face_plane_normal(wall.index).ok().flatten().map(|n| n.value) else { continue };
        let into = vscale(n, -1.0);
        let Ok(hits) = body.face_hits_by_ray(vadd(at, vscale(into, 0.01)), into) else { continue };
        let Some(hit) = hits.iter().find(|h| h.distance > 0.01) else { continue };
        // the standing part's other face, flat and looking the other way (not a K's root face)
        if !body.face_plane_normal(hit.face).ok().flatten().is_some_and(|m| dot(m.value, into) > 0.999) {
            continue;
        }
        let mut faces = [(wall.part, hit.face, hit.point), (base.part, base.index, on)];
        // (z1 on the part picked first here too)
        if turned {
            faces.swap(0, 1);
        }
        let fillet = corner_fillet(parts, faces, &size, &look, true).or_else(|| corner_fillet(parts, faces, &size, &look, false));
        if fillet.is_some() {
            return fillet;
        }
    }
    None
}

/// Whether the picks in `line` are a flat face of each of two parts: a fillet that may lie over
/// a groove between them ([`corner_fillet`]).
fn two_parts_faces(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    picked(s, "line", parts).is_ok_and(|line| matches!(line[..], [a, b] if a.part != b.part && !a.edge && !b.edge))
}

/// The fillet in the inside corner of the planes of the flat faces `faces` (each its part, its
/// face and a point on its plane), sized by `size` (`z`, or a throat `a` at the corner's own
/// angle; `z1`, `z2`) and shaped by `look`: the section of its legs from the line the planes meet in,
/// along the stretches both faces lie beside. On one part the corner's sides are where the points lie,
/// each in front of the other's plane. On two parts it is the planes' own inside corner, each
/// face reaching into it; with `over_groove`, only where the parts touch (a groove's root) but
/// the corner lies off one of them, across the groove's mouth (guide BT08: the fillet on the
/// groove weld's flush face, not down in the groove), parts apart being the gap builder's, whose
/// refusals stand. `None` where the faces make no such corner or span no common stretch.
/// One straight bead, whole: its lengths are cut from it ([`lengths`]).
fn corner_fillet(
    parts: &[(&str, &Body)],
    faces: [(usize, usize, [f64; 3]); 2],
    size: &dyn Fn(&str) -> Option<f64>,
    look: &corner_look::Look<'_>,
    over_groove: bool,
) -> Option<BuiltWeld> {
    let [(ia, fa, pa), (ib, fb, pb)] = faces;
    let normal = |i: usize, f: usize| parts[i].1.face_plane_normal(f).ok().flatten().map(|n| n.value);
    let (n1, n2) = (normal(ia, fa)?, normal(ib, fb)?);
    let d = vunit(cross(n1, n2))?;
    // the line the planes meet in, at the points' middle
    let (h1, h2) = (dot(n1, pa), dot(n2, pb));
    let den = dot(n1, cross(n2, d));
    if den.abs() < 1e-9 {
        return None;
    }
    let p0 = vscale(vadd(vscale(cross(n2, d), h1), vscale(cross(d, n1), h2)), 1.0 / den);
    let m = vscale(vadd(pa, pb), 0.5);
    let r = vadd(p0, vscale(d, dot(vsub(m, p0), d)));
    // each face's edge points
    let points = |i: usize, f: usize| -> Vec<[f64; 3]> {
        let f = f as u32;
        parts[i].1.edge_faces_and_points().into_iter().filter(|(fs, _)| fs.contains(&f)).flat_map(|(_, pts)| pts).map(|v| [v.x, v.y, v.z]).collect()
    };
    let (qa, qb) = (points(ia, fa), points(ib, fb));
    let (u1, u2) = if ia == ib {
        let across = |p: [f64; 3]| vunit(vsub(vsub(p, r), vscale(d, dot(vsub(p, r), d))));
        let (u1, u2) = (across(pa)?, across(pb)?);
        // an inside corner: each face in front of the other's plane
        if dot(u1, n2) <= 1e-6 || dot(u2, n1) <= 1e-6 {
            return None;
        }
        (u1, u2)
    } else {
        // the planes' inside corner: in each plane, square to the line, towards the other's front
        let u1 = vunit(vsub(n2, vscale(n1, dot(n1, n2))))?;
        let u2 = vunit(vsub(n1, vscale(n2, dot(n1, n2))))?;
        let reaches = |qs: &[[f64; 3]], u: [f64; 3]| qs.iter().any(|&q| dot(vsub(q, r), u) > TOUCH);
        if !reaches(&qa, u1) || !reaches(&qb, u2) {
            return None;
        }
        (u1, u2)
    };
    // the stretch along the corner both faces span
    let span = |qs: &[[f64; 3]]| {
        let ts = qs.iter().map(|&q| dot(vsub(q, r), d));
        let lo = ts.clone().fold(f64::INFINITY, f64::min);
        let hi = ts.fold(f64::NEG_INFINITY, f64::max);
        (lo < hi).then_some((lo, hi))
    };
    let ((lo1, hi1), (lo2, hi2)) = (span(&qa)?, span(&qb)?);
    let (t0, t1) = (lo1.max(lo2), hi1.min(hi2));
    if t1 - t0 < 1e-6 {
        return None;
    }
    // over a groove: the corner off one part (cheap, first: a T's corner lies on both), the parts
    // touching. Read along the stretch, not at the clicks: one past the standing part's end made a T
    // a fillet over a groove, its side, ends and All around lost (B11-2)
    if over_groove && ia != ib {
        let (ba, bb) = (parts[ia].1, parts[ib].1);
        let on_both = |k: f64| {
            let p = vadd(r, vscale(d, t0 + (t1 - t0) * k));
            distance(ba, p).max(distance(bb, p)) <= TOUCH
        };
        if [0.5, 0.25, 0.75].into_iter().any(on_both) || apart(ba, bb) > TOUCH {
            return None;
        }
        // nor where the part off the corner ends there cut square: a web leaning on its foot's other edge, a
        // bar short of the face it runs up to. That is a gap, for the gap builder to judge (B9-5, B34-8)
        let middle = vadd(r, vscale(d, (t0 + t1) / 2.0));
        if !faces.iter().any(|&(i, f, _)| distance(parts[i].1, middle) > TOUCH && bevelled_beside(parts[i].1, f, middle, d)) {
            return None;
        }
    }
    // equal legs from a throat at the corner's own angle, as the gap builder takes them
    let half = ((1.0 - dot(n1, n2)) / 2.0).max(0.0).sqrt();
    let equal = size("z").or_else(|| size("a").filter(|_| half > 1e-6).map(|a| a / half));
    // (two legs given need no equal one)
    let asked = [size("z1").or(equal)?, size("z2").or(equal)?];
    let (mut told, [z1, z2]) = look.legs(faces, r, [u1, u2], asked);
    // where both faces lie beside the corner under the legs, not each face's whole reach along it: a
    // wall's far end, or a relief at the corner, is no seam (B1-1, B1-2)
    let sides = [(ia, fa, u1, z1), (ib, fb, u2, z2)].map(|(i, face, way, leg)| covered::Side { body: parts[i].1, face, way, leg });
    let runs = covered::shared(&sides, r, d, [t0, t1])?;
    let longest = runs.iter().copied().max_by(|p, q| (p[1] - p[0]).total_cmp(&(q[1] - q[0])))?;
    // each face comes within its leg of the corner, halfway along: a leg over a window cut in the
    // face (SM29's tongue) or over open space under a face standing off the other part (SM26: a
    // wall 4 mm over the plate) lies on nothing. Over a groove (BT08) the face starts above the
    // leg's reach, the part's own bevel lying under the leg instead: a line into the part from
    // half way up the leg meets that part within two legs, at a quarter, half and three quarters
    // along the corner
    let at = |t: f64| vadd(r, vscale(d, t0 + (t1 - t0) * t));
    let mid = vadd(r, vscale(d, 0.5 * (longest[0] + longest[1])));
    let leg_on = |(part, index): (usize, usize), n: [f64; 3], u: [f64; 3], z: f64| {
        // (right beside the corner too: an opening under the leg may come near it)
        let on = (1..=8)
            .map(|k| z * f64::from(k) / 8.0)
            .chain([direct::BESIDE])
            .any(|far| parts[part].1.point_lies_on_face(index, Vec3::from(vadd(mid, vscale(u, far))), 1e-3).ok().flatten().is_some());
        let over_bevel = || {
            [0.25, 0.5, 0.75].iter().all(|&t| {
                let from = vadd(at(t), vscale(u, z / 2.0));
                parts[part].1.face_hits_by_ray(from, vscale(n, -1.0)).is_ok_and(|hits| hits.first().is_some_and(|h| h.distance <= 2.0 * z))
            })
        };
        on || (ia != ib && over_bevel())
    };
    if !leg_on((ia, fa), n1, u1, z1) || !leg_on((ib, fb), n2, u2, z2) {
        return None;
    }
    // (the faces meet along their own joint: the corner is off a part only over an opening in it, no
    // groove, and the fillet along that joint stops there, B14-11)
    let [a, b] = faces.map(|(part, index, p)| (Picked { part, index, at: Some(p), edge: false }, p));
    if over_groove && ia != ib && faces_meet((&a.0, a.1), (&b.0, b.1), parts).is_some() {
        return None;
    }
    let y = vunit(vsub(u2, vscale(u1, dot(u1, u2))))?;
    let toe2 = vscale(u2, z2);
    let toes = [Vec2::new(z1, 0.0), Vec2::new(dot(toe2, u1), dot(toe2, y))];
    // (a blended toe runs out on its face as the toe does)
    let on = |i: usize, far: f64| covered::rests(&sides[i], r, d, &runs, far);
    let section = look.section(toes, [&|run: f64| on(0, z1 + run), &|run: f64| on(1, z2 + run)], &mut told)?;
    let frame = Plane { origin: Vec3::from(r), x: Vec3::from(u1), y: Vec3::from(y) };
    // the frame's normal (x × y) runs along d or against it
    let with = dot(cross(u1, y), d) > 0.0;
    let mut pieces = Vec::with_capacity(runs.len());
    for &[from, to] in &runs {
        let ends = look.ends([from, to].map(|t| vadd(r, vscale(d, t))));
        let (run, ends) = if with { ([from, to], ends) } else { ([-to, -from], [ends[1], ends[0]]) };
        pieces.push(look.prism(&frame, &section, toes, run, ends, &mut told)?);
    }
    let body = solidcraft_kernel::ops::join_pieces(pieces).ok()??;
    let length: f64 = runs.iter().map(|[from, to]| to - from).sum();
    told.insert(0, WeldNotice::PathLength { length });
    Some(BuiltWeld { bodies: vec![body], notices: told })
}

/// Whether flat face `f` of `body` ends in a bevel or a round at its edge nearest the line through `r` along
/// `d`: the face beyond that edge leans back from it, as a groove's does. One cut square there does not.
fn bevelled_beside(body: &Body, f: usize, r: [f64; 3], d: [f64; 3]) -> bool {
    // the edges running along the line: how far off it their middle is, that point, the face beyond
    let along = |(faces, points): &(Vec<u32>, Vec<Vec3>)| -> Option<(f64, [f64; 3], usize)> {
        let beyond = faces.iter().map(|&g| g as usize).find(|&g| g != f).filter(|_| faces.contains(&(f as u32)))?;
        let (first, last) = (arr(*points.first()?), arr(*points.last()?));
        vunit(vsub(last, first)).filter(|way| dot(*way, d).abs() > std::f64::consts::FRAC_1_SQRT_2)?;
        let middle = vscale(vadd(arr(points[(points.len() - 1) / 2]), arr(points[points.len() / 2])), 0.5);
        let w = vsub(middle, r);
        let off = vsub(w, vscale(d, dot(w, d)));
        Some((dot(off, off), middle, beyond))
    };
    let nearest = body.edge_faces_and_points().iter().filter_map(along).min_by(|x, y| x.0.total_cmp(&y.0));
    nearest.is_some_and(|(_, at, beyond)| {
        let normals = on_face(body, f, at, TOUCH).zip(on_face(body, beyond, at, TOUCH));
        normals.is_some_and(|((_, n), (_, m))| dot(n, m) > SQUARE_FACE)
    })
}

/// The end of a sheet-metal bend ([`bend_end`]).
#[derive(Clone)]
struct BendEnd {
    /// The face's outward unit normal (into the relief beside it) and a point on it.
    normal: [f64; 3],
    point: [f64; 3],
    /// A point on the bend's axis and its unit direction.
    origin: [f64; 3],
    axis: [f64; 3],
    /// The bend's inside and outside radius.
    radii: [f64; 2],
    /// The points of the face's edges.
    edges: Vec<[f64; 3]>,
}

/// Face `face` of `body` as a bend's end: flat, every cylinder beside it of one axis square
/// through it, of two radii (the bend's inside and outside). `None` otherwise.
fn bend_end(body: &Body, face: usize) -> Option<BendEnd> {
    let Some(FaceSurface::Plane { normal, point }) = face_surface(body, face) else { return None };
    let n = [normal.vec().x, normal.vec().y, normal.vec().z];
    let f = u32::try_from(face).ok()?;
    let mut line: Option<([f64; 3], [f64; 3])> = None;
    let (mut radii, mut edges): (Vec<f64>, Vec<[f64; 3]>) = (Vec::new(), Vec::new());
    for (fs, ps) in body.edge_faces_and_points().iter().filter(|(fs, _)| fs.contains(&f)) {
        edges.extend(ps.iter().map(|v| [v.x, v.y, v.z]));
        for &g in fs.iter().filter(|&&g| g != f) {
            let Some(FaceSurface::Cylinder { origin, axis, radius }) = face_surface(body, g as usize) else { continue };
            let (o, d) = ([origin.x, origin.y, origin.z], [axis.vec().x, axis.vec().y, axis.vec().z]);
            if dot(d, n).abs() < SMOOTH_JOIN {
                return None;
            }
            match line {
                // the same axis: the other cylinder's origin on it
                Some((o0, d0)) => {
                    let w = vsub(o, o0);
                    let off = vsub(w, vscale(d0, dot(w, d0)));
                    if dot(off, off) > 1e-6 {
                        return None;
                    }
                }
                None => line = Some((o, d)),
            }
            if !radii.iter().any(|r| (r - radius).abs() < 1e-6) {
                radii.push(radius);
            }
        }
    }
    let (origin, axis) = line?;
    let [r1, r2] = radii[..] else { return None };
    Some(BendEnd { normal: n, point: [point.x, point.y, point.z], origin, axis, radii: [r1.min(r2), r1.max(r2)], edges })
}

/// The face asked over a relief corner (Flat: none), its height or depth `h` (else
/// [`FACE_HEIGHT`]).
#[derive(Clone, Copy, Debug, PartialEq)]
enum ReliefFace {
    Convex(f64),
    Concave(f64),
    Blended(f64),
}

fn relief_face(s: &WeldSettings) -> Option<ReliefFace> {
    let h = s.size.get("h").copied().filter(|h| h.is_finite() && *h > 0.0).unwrap_or(FACE_HEIGHT);
    match s.face.as_str() {
        _ if s.blend_toes => Some(ReliefFace::Blended(h)),
        "convex" => Some(ReliefFace::Convex(h)),
        "concave" => Some(ReliefFace::Concave(h)),
        _ => None,
    }
}

/// One bend's half of a relief corner between two bends alike, up to the mitre plane between them,
/// under a Convex (`rise` > 0), Concave (< 0) or `blended` face (#24180 W104, W105): the bend's outer
/// cylinder (radius `r`, its axis through `c` along `n`, the bend's end `toe` along it) raised by
/// `rise · f(u) · g(φ)`. `u` runs from the toe (0) to the crease on the mitre (1), `f = 2u - u²`, or
/// blended `3u² - 2u³`, tangent to the bend at the toe too (ISO 2553:2019 Table 3 No. 4 note c);
/// `φ` runs round the axis from where the wall starts to the base, `g` half a sine
/// wave over it: flush at the toe and at the wall's start, `rise` halfway along the crease. The
/// skin is one cubic spline face through a grid of its points, run on past the half on every side
/// to cut it through. `dirs`: `n`, the other bend's `n`, and square to both axes towards the bends.
/// Each half has its own side of the mitre, for near the crease's end one Convex skin runs under
/// the other's before the crease, so the metal inside both skins would lose some of the crown.
/// `None` where the kernel makes no such half.
/// `rise` is one that fits ([`relief::fitted`]), `turn` how far the bends turn.
fn relief_half(c: [f64; 3], dirs: [[f64; 3]; 3], r: f64, toe: f64, rise: f64, blended: bool, turn: f64) -> Option<Body> {
    use solidcraft_geom::bspline::{HPoint, NurbsSurface};
    use solidcraft_geom::spline_space::{Cond, Interpolant};
    let [n, other, up] = dirs;
    // the half: a wedge from the ends' corner between the bend's end and the mitre, past the skin
    let far = 2.0 * r;
    let half = corner_fill::half_corner(c, dirs, toe, far, turn)?;
    // the skin's point `s` along the axis from `c`, at the angle `phi` from the wall's start
    let skin = |s: f64, phi: f64| {
        // (at the crease's end the toe and the crease meet: a hair before it, `u` has a limit)
        let f = phi.min(turn * (1.0 - 1e-6));
        let g = (std::f64::consts::PI * f / turn).det_sin();
        let crease = (r + rise * g) * (turn - f).det_sin();
        let u = ((s - toe) / (crease - toe).max(1e-9)).min(1.0);
        let lift = if blended { u.max(0.0) * u.max(0.0) * (3.0 - 2.0 * u) } else { u * (2.0 - u.max(0.0)) };
        let radius = r + rise * g * lift;
        let across = vadd(vscale(other, radius * (turn - phi).det_sin()), vscale(up, radius * (turn - phi).det_cos()));
        Vec3::from(vadd(c, vadd(vscale(n, s), across)))
    };
    let steps = |from: f64, to: f64, n: u32| (0..=n).map(move |k| from + (to - from) * f64::from(k) / f64::from(n));
    // (ends that stop short of each other's base: as many more points as the half is longer)
    let last = 1.05 * r + rise.max(0.0);
    let many = if toe < -0.5 * r { 24 } else { 12 };
    let along: Vec<f64> = std::iter::once(toe - 0.1 * r).chain(steps(toe, last, many)).collect();
    let round: Vec<f64> = std::iter::once(-0.1).chain(steps(0.0, turn, 12)).chain([turn + 0.1]).collect();
    let spline = |at: &[f64]| Interpolant::lowest(at.iter().map(|&t| Cond { t, der: 0 }).collect(), *at.first()?, *at.last()?).ok();
    let (by_s, by_phi) = (spline(&along)?, spline(&round)?);
    let nets: Vec<Vec<Vec3>> =
        along.iter().map(|&s| by_phi.fit(&round.iter().map(|&phi| skin(s, phi)).collect::<Vec<_>>()).ok()).collect::<Option<_>>()?;
    let mut ctrl = Vec::new();
    for j in 0..round.len() {
        let row: Vec<Vec3> = nets.iter().map(|net| net[j]).collect();
        ctrl.extend(by_s.fit(&row).ok()?.into_iter().map(|p| HPoint::weighted(p, 1.0)));
    }
    let knots = [by_s.space().knots().to_vec(), by_phi.space().knots().to_vec()];
    let sheet = solidcraft_kernel::nurbs_sheet(&NurbsSurface::from_homogeneous([3, 3], knots, ctrl).ok()?).ok()?;
    let pieces = solidcraft_kernel::split_body_by_sheet_where_it_cuts(&half, &sheet, 0).ok()??;
    // the piece under the skin: the one at the wedge's corner on the axes' plane
    let corner = vadd(c, vscale(vadd(n, other), toe.max(0.0)));
    pieces.into_iter().min_by(|a, b| distance(a, corner).total_cmp(&distance(b, corner)))
}

/// The two bends' ends picked for a [`relief_fill`], where their axes cross, and the unit way from
/// there to the bends, square to both axes.
fn relief_ends(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<([BendEnd; 2], [f64; 3], [f64; 3])> {
    let line = ["line", "groove"].into_iter().find_map(|g| picked(s, g, parts).ok().filter(|l| l.len() == 2))?;
    let [a, b] = line[..] else { return None };
    if a.edge || b.edge || a.part != b.part || a.index == b.index {
        return None;
    }
    let body = parts[a.part].1;
    let (p, q) = (bend_end(body, a.index)?, bend_end(body, b.index)?);
    if !corner_fill::only_the_bends(body, [a.index, b.index]) {
        return None;
    }
    // the axes square, crossing at `c` (the nearest points of two square lines)
    if dot(p.axis, q.axis).abs() > 1e-6 {
        return None;
    }
    let w = vsub(p.origin, q.origin);
    let (on_p, on_q) = (vadd(p.origin, vscale(p.axis, -dot(p.axis, w))), vadd(q.origin, vscale(q.axis, dot(q.axis, w))));
    let apart = vsub(on_p, on_q);
    if dot(apart, apart) > TOUCH * TOUCH {
        return None;
    }
    let c = vscale(vadd(on_p, on_q), 0.5);
    let reach = p.radii[1].max(q.radii[1]);
    // each end faces the other bend's end across the relief, the crossing in front of it, near
    let facing = |e: &BendEnd, other: &BendEnd| {
        let ahead = dot(vsub(c, e.point), e.normal);
        (-TOUCH..=reach).contains(&ahead) && other.edges.iter().all(|&x| dot(vsub(x, e.point), e.normal) >= -TOUCH)
    };
    if !facing(&p, &q) || !facing(&q, &p) {
        return None;
    }
    // both bends on one side of the plane through the axes (a ring round its axis is no bend's end)
    let m = vunit(cross(p.axis, q.axis))?;
    let side = |e: &BendEnd| e.edges.iter().map(|&x| dot(vsub(x, c), m)).fold(0.0, |most: f64, h| if h.abs() > most.abs() { h } else { most });
    let up = side(&p).signum();
    if side(&p).abs() <= TOUCH || p.edges.iter().chain(&q.edges).any(|&x| up * dot(vsub(x, c), m) < -TOUCH) {
        return None;
    }
    Some(([p, q], c, vscale(m, up)))
}

/// An outside corner weld on a notched corner of one part (a folded box whose two walls stop
/// short of each other's outer faces): the notch between the walls' flat end faces filled flush
/// with the walls' outer faces, wherever both walls' ends stand: each wall's end, whatever
/// outline a relief cut it to and in however many flat pieces, is carried straight across the
/// notch (and over the gap beside it, as far as its inner edge stands), and the fill is where
/// both walls' carried ends meet. The picks are the two end faces, or an edge of
/// each wall's end (of the faces round each edge, the pair making the smallest notch is taken).
/// `None` where the picks are not two of one part, or no pair of their flat faces bounds a notch.
/// A gap between a wall's end and the other wall past the joint's band (edge: 10 % of the sheet,
/// refused from the sheet's own thickness; butt: refused past twice the sheet) is told or refused.
/// The face, width, depth and ends asked are laid on the fill ([`seam_face`]); From/To and lengths
/// are cut from it ([`lengths`]).
fn notch_fill(s: &WeldSettings, parts: &[(&str, &Body)], task: Option<&WeldTask>, curved: bool) -> Option<Result<BuiltWeld>> {
    const GROUPS: [&str; 3] = ["line", "area", "groove"];
    // each pick read, with its group and its saved record (a pair that is no notch is built from them)
    let mut picks: Vec<(&str, &WeldPick, Picked)> = Vec::new();
    for k in GROUPS {
        let Ok(read) = picked(s, k, parts) else { continue };
        let saved = s.picks.get(k).map_or(&[][..], Vec::as_slice).iter().filter(|p| p.point.is_none());
        picks.extend(saved.zip(read).map(|(w, p)| (k, w, p)));
    }
    if picks.len() < 2 || picks.len() % 2 == 1 || picks.iter().any(|p| p.2.part != picks[0].2.part) {
        return None;
    }
    // several notched corners of one part in one weld (a seam up a wall and a mitre at the rim:
    // SM13): the picks paired, each with the nearest one left, and each pair's notch filled; a
    // pair that bounds no notch (SM13's mitre, which the edge builder fills) built as a weld of its own
    let mut built = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
    let mut length = 0.0;
    let mut others = Vec::new();
    // (a corner that is not filled, too wide a gap say, keeps none of the others open: told, W683)
    let mut refused: Vec<WeldBuildRefusal> = Vec::new();
    while !picks.is_empty() {
        let a = picks.remove(0);
        let gap = |p: &(&str, &WeldPick, Picked)| p.2.at.zip(a.2.at).map_or(f64::INFINITY, |(p, q)| dot(vsub(p, q), vsub(p, q)));
        let k = (0..picks.len()).min_by(|&i, &j| gap(&picks[i]).total_cmp(&gap(&picks[j])))?;
        let b = picks.remove(k);
        let one = match notch_pair(s, parts, a.2, b.2) {
            Some(Ok(one)) => one,
            Some(Err(e)) => {
                refused.push(e);
                continue;
            }
            None => {
                others.push([a, b]);
                continue;
            }
        };
        built.bodies.extend(one.bodies);
        for n in one.notices {
            match n {
                WeldNotice::PathLength { length: l } => length += l,
                n if !built.notices.contains(&n) => built.notices.push(n),
                _ => {}
            }
        }
    }
    // (no pair a notch: not this builder's weld)
    if built.bodies.is_empty() {
        return refused.into_iter().next().map(Err);
    }
    built.notices.extend(refused.iter().map(|why| WeldNotice::Curved(format!("One of the corners picked is left out: {}.", in_plain_words(why)))));
    for pair in others {
        let mut one = s.clone();
        for k in GROUPS {
            one.picks.remove(k);
        }
        for (k, w, _) in pair {
            one.picks.entry(k.to_owned()).or_default().push(w.clone());
        }
        let (got, _) = match build_with(&one, parts, task, curved) {
            Ok(got) => got,
            Err(e) => return Some(Err(e)),
        };
        built.bodies.extend(got.bodies);
        for n in got.notices {
            match n {
                WeldNotice::PathLength { length: l } => length += l,
                n if !built.notices.contains(&n) => built.notices.push(n),
                _ => {}
            }
        }
    }
    built.notices.push(WeldNotice::PathLength { length });
    Some(Ok(built))
}

/// [`notch_fill`] on one notched corner, picked by `a` and `b` (of one part).
fn notch_pair(s: &WeldSettings, parts: &[(&str, &Body)], a: Picked, b: Picked) -> Option<Result<BuiltWeld>> {
    let body = parts[a.part].1;
    let [a, b] = seam::seam_edges(body, &a, &b).unwrap_or([a, b]);
    let edges = body.edge_faces_and_points();
    let faces = |p: &Picked| -> Vec<usize> {
        if p.edge { edges.get(p.index).map_or(Vec::new(), |(fs, _)| fs.iter().map(|&f| f as usize).collect()) } else { vec![p.index] }
    };
    // (the walls' ends mitred together: a seam on each side of the sheet and no notch, W610)
    if a.edge && b.edge && faces(&a).iter().any(|&f| faces(&b).iter().any(|&g| touching_mitre(body, f, body, g))) {
        return None;
    }
    let points = |f: usize| -> Vec<[f64; 3]> {
        edges.iter().filter(|(fs, _)| fs.contains(&(f as u32))).flat_map(|(_, ps)| ps.iter().map(|v| [v.x, v.y, v.z])).collect()
    };
    let normal = |f: usize| body.face_plane_normal(f).ok().flatten().map(|n| n.value);
    let range = |ps: &[[f64; 3]], n: [f64; 3]| {
        let ts = ps.iter().map(|p| dot(*p, n));
        (ts.clone().fold(f64::INFINITY, f64::min), ts.fold(f64::NEG_INFINITY, f64::max))
    };
    // a wall's end, not its side or the inside of a corner (a box's two inner walls, its floor and a
    // wall, a plate's cutout), which was filled whole
    let end = |f: usize, n: [f64; 3], other: [f64; 3], at: Option<[f64; 3]>| {
        let wide = vunit(vsub(other, vscale(n, dot(other, n)))).map(|u| range(&points(f), u));
        at.zip(wide).is_none_or(|(at, (lo, hi))| seam::wall_end(body, f, n, hi - lo, at))
    };
    // each candidate: (area, the notch's bounds along each end face's normal, the stretch along the corner, the normals)
    // and the faces
    let mut best: Option<(f64, [f64; 4], [f64; 2], [[f64; 3]; 3], [usize; 2])> = None;
    for fa in faces(&a) {
        for fb in faces(&b) {
            let (Some(na), Some(nb)) = (normal(fa), normal(fb)) else { continue };
            // ends facing each other within 20° (a rolled tube's seam, its ends a degree off
            // parallel) are a butt seam, not a corner: its sheet came out a hair and the gap was
            // refused past 0.1 (SM40)
            // (cos 20°)
            if dot(na, nb) < -0.939_692_620_785_908_4 {
                continue;
            }
            // (a V's bevels on a rolled sheet's seam are a groove, no corner: filled between its halves, B6-3)
            if s.weld_type == "butt" && seam::grooved(body, &edges, [fa, fb]) {
                continue;
            }
            let Some(d) = vunit(cross(na, nb)) else { continue };
            let (pa, pb) = (points(fa), points(fb));
            if pa.is_empty() || pb.is_empty() {
                continue;
            }
            // from each end face's plane out to the other wall's outer face
            let ((ha, _), (_, ma)) = (range(&pa, na), range(&pb, na));
            let ((hb, _), (_, mb)) = (range(&pb, nb), range(&pa, nb));
            if ma - ha < 1e-6 || mb - hb < 1e-6 {
                continue;
            }
            // a wall reaching past the other's end leaves no gap: no notch, unless its end stands over
            // that wall's side, no farther off than the thinner sheet (a corner partly overlapped, B1-5)
            let (back_a, back_b) = (range(&pb, na).0, range(&pa, nb).0);
            let past = [back_a < ha - 1e-6, back_b < hb - 1e-6];
            if past != [false; 2] {
                let slit = if past[0] { back_b - hb } else { back_a - ha };
                let sheet = (ma - back_a).min(mb - back_b);
                if past == [true; 2] || slit > sheet || !end(fa, na, nb, a.at) || !end(fb, nb, na, b.at) {
                    continue;
                }
            }
            let ((lo1, hi1), (lo2, hi2)) = (range(&pa, d), range(&pb, d));
            let (t0, t1) = (lo1.max(lo2), hi1.min(hi2));
            if t1 - t0 < 1e-6 {
                continue;
            }
            let area = (ma - ha) * (mb - hb);
            if best.as_ref().is_none_or(|(x, ..)| area < *x) {
                best = Some((area, [ha, ma, hb, mb], [t0, t1], [na, nb, d], [fa, fb]));
            }
        }
    }
    let no_seam = || {
        Some(Err(WeldBuildRefusal::Picks(
            "the picks lie in an inside corner of one part, not at a seam between two of its walls: pick the edges or faces where the walls end, or weld the corner with a fillet",
        )))
    };
    // two flat faces that meet in an inside corner of one metal (a tray's floor and a wall standing on it):
    // no seam, and nothing to weld between the part's halves either side of the clicks
    let solid_corner = || {
        let (n, m) = (normal(a.index)?, normal(b.index)?);
        let d = vunit(cross(n, m))?;
        let (pa, pb) = (points(a.index), points(b.index));
        let rises = |ps: &[[f64; 3]], over: &[[f64; 3]], n: [f64; 3]| range(ps, n).1 > range(over, n).1 + TOUCH;
        (rises(&pb, &pa, n) && rises(&pa, &pb, m) && seam::one_metal(&edges, [a.index, b.index], d, TOUCH)).then_some(())
    };
    if best.is_none() && !a.edge && !b.edge && solid_corner().is_some() {
        return no_seam();
    }
    let (_, [ha, ma, hb, mb], [t0, t1], [na, nb, d], [fa, fb]) = best?;
    let cutout = (ma - ha).max(mb - hb) > t1 - t0 && seam::one_metal(&edges, [fa, fb], d, t1 - t0);
    if cutout || !end(fa, na, nb, a.at) || !end(fb, nb, na, b.at) {
        return no_seam();
    }
    // every flat piece of each wall's end in its end plane, beside this notch: a relief of any
    // shape (round, square, slanted, torn, drawn in pieces) leaves the wall's end whatever
    // outline it cut, and the fill follows those outlines
    let all_faces: std::collections::BTreeSet<usize> = edges.iter().flat_map(|(fs, _)| fs.iter().map(|&f| f as usize)).collect();
    let pieces = |n: [f64; 3], h: f64, across: [f64; 3], lo: f64, hi: f64| -> Vec<(usize, Vec<[f64; 3]>)> {
        all_faces
            .iter()
            .filter(|&&f| normal(f).is_some_and(|m| dot(m, n) > 1.0 - 1e-9))
            .map(|&f| (f, points(f)))
            .filter(|(_, ps)| {
                let (p0, p1) = range(ps, n);
                let (q0, q1) = range(ps, across);
                !ps.is_empty() && (p0 - h).abs() < 1e-6 && (p1 - h).abs() < 1e-6 && q0 > lo - 1e-6 && q1 < hi + 1e-6
            })
            .collect()
    };
    // (an end over the other wall's side reaches back past that wall's end)
    let (back_a, back_b) = (ha.min(range(&points(fb), na).0), hb.min(range(&points(fa), nb).0));
    let (ends_a, ends_b) = (pieces(na, ha, nb, back_b, mb), pieces(nb, hb, na, back_a, ma));
    // the stretches along the corner where both walls' ends stand
    let spans = |ends: &[(usize, Vec<[f64; 3]>)]| merged(ends.iter().map(|(_, ps)| range(ps, d)).collect());
    let stretches = crossing(&spans(&ends_a), &spans(&ends_b));
    // the walls' sheets: how far each wall's end reaches across the notch, and the gaps between
    // each wall's end and the other wall
    let reach = |ends: &[(usize, Vec<[f64; 3]>)], n: [f64; 3]| ends.iter().map(|(_, ps)| range(ps, n).0).fold(f64::INFINITY, f64::min);
    let (gap_b, gap_a) = (reach(&ends_a, nb), reach(&ends_b, na));
    // the gap as the walls stand: read across the ends halfway along the longest stretch where
    // both stand. Over the whole end the base's cutout side, in the end's plane, reached the
    // other wall and read 0 where the walls stood 13 mm apart (SM19: a 15 mm square corner cutout)
    let mid = stretches.iter().max_by(|x, y| (x[1] - x[0]).total_cmp(&(y[1] - y[0]))).map(|[t0, t1]| (t0 + t1) / 2.0);
    let reach_at_ends = |ends: &[(usize, Vec<[f64; 3]>)], n: [f64; 3]| {
        let Some(t) = mid else { return f64::INFINITY };
        let mut reach = f64::INFINITY;
        for outline in ends.iter().filter_map(|(f, _)| face_outline(&edges, *f)) {
            for (i, &p) in outline.iter().enumerate() {
                let q = outline[(i + 1) % outline.len()];
                let (a, b) = (dot(p, d) - t, dot(q, d) - t);
                if a * b <= 0.0 && (a - b).abs() > 1e-12 {
                    reach = reach.min(dot(vadd(p, vscale(vsub(q, p), a / (a - b))), n));
                }
            }
        }
        reach
    };
    let wall = |r: f64, whole: f64| if r.is_finite() { r.max(whole) } else { whole };
    let (wall_b, wall_a) = (wall(reach_at_ends(&ends_a, nb), gap_b), wall(reach_at_ends(&ends_b, na), gap_a));
    // the wider gap, and the thinner wall's sheet
    let gap = (wall_a - ha).max(wall_b - hb).max(0.0);
    let sheet = (ma - wall_a).min(mb - wall_b);
    let edge = s.weld_type == "edge";
    let joint = if edge { Joint::Edge } else { Joint::Butt };
    let band = s.tolerance(joint, Deviation::Gap, Sizes { t: sheet, reach: Some(sheet), ..Sizes::default() }, level(s));
    let mut notices = Vec::new();
    // a cutout in the corner wider than a weld bridges is filled all the same, never refused (W112 Q4, AlexanderMech, 21 Dec)
    let mut wide = false;
    if let Some(band) = band {
        if let Some(past) = band.refused_past
            && gap > past + GAP_SLACK
        {
            let (what, standard) = if edge {
                ("an edge weld", "proposed: the walls' own sheet; a wider gap is filled wider than the walls it joins")
            } else {
                ("a butt weld", band.source)
            };
            // (two separate sheets so far apart are no one folded corner)
            if !body.lumps().is_ok_and(|pieces| pieces.len() == 1) {
                return Some(Err(WeldBuildRefusal::NotchTooWide { gap, max: past, what, standard }));
            }
            wide = true;
            notices.push(WeldNotice::Curved(format!(
                "The walls' ends stand {gap:.2} mm off each other at this corner, more than the {past:.2} mm {what} bridges ({standard}): both walls are \
                 carried on to the corner in weld, as thick as they are."
            )));
        }
        if edge && !wide && gap > band.silent.max(crate::weld_tolerance::ACCURACY) {
            notices.push(WeldNotice::Edge(EdgeNotice::Gap { by: gap }));
        }
    }
    // the point at `alpha` along na, `beta` along nb, `t` along d
    let den = dot(na, cross(nb, d));
    let at = |alpha: f64, beta: f64, t: f64| {
        vscale(vadd(vadd(vscale(cross(nb, d), alpha), vscale(cross(d, na), beta)), vscale(cross(na, nb), t)), 1.0 / den)
    };
    let y = vunit(vsub(nb, vscale(na, dot(na, nb))))?;
    // the notch's section from alpha a0 to a1 and beta b0 to b1, extruded over t0..t1
    let prism = |[a0, a1, b0, b1]: [f64; 4], t0: f64, t1: f64| -> Option<Body> {
        let origin = at(ha, hb, t0);
        let flat = |p: [f64; 3]| Vec2::new(dot(vsub(p, origin), na), dot(vsub(p, origin), y));
        let corners = [at(a0, b0, t0), at(a1, b0, t0), at(a1, b1, t0), at(a0, b1, t0)].map(flat);
        let section = Region2 { outer: Loop2::polygon(&counter_clockwise(corners.to_vec())), holes: Vec::new() };
        // the frame's normal (x × y) runs along d: na × nb is d's own direction
        let frame = Plane { origin: Vec3::from(origin), x: Vec3::from(na), y: Vec3::from(y) };
        extrude_planar_regions(&frame, &[section], 0.0, t1 - t0).ok()
    };
    // the way each wall runs past its end: along its length, as its rim and bend line run (the
    // longest straight edge of its sheet's faces that is not along the seam), so the fill keeps
    // flush with its rim, its foot and its outer face. A wall leaning out has its end square to
    // the slanted seam: carried along the end's normal it dipped under its foot (SM11)
    let way = |ends: &[(usize, Vec<[f64; 3]>)], n: [f64; 3]| -> [f64; 3] {
        let faces: std::collections::BTreeSet<u32> = ends.iter().map(|(f, _)| *f as u32).collect();
        // the wall's sheet: the faces beside its end with normals square to the seam
        let sheet: std::collections::BTreeSet<u32> = edges
            .iter()
            .filter(|(fs, _)| fs.iter().any(|f| faces.contains(f)))
            .flat_map(|(fs, _)| fs.iter().copied().filter(|f| !faces.contains(f)).collect::<Vec<_>>())
            .filter(|&f| normal(f as usize).is_some_and(|m| dot(m, d).abs() < 1e-6 && dot(m, n).abs() < 1.0 - 1e-6))
            .collect();
        let long = edges
            .iter()
            .filter(|(fs, ps)| ps.len() > 1 && fs.iter().any(|f| sheet.contains(f)))
            .filter_map(|(_, ps)| {
                let (a, b) = (ps.first()?, ps.last()?);
                let chord = arr(*b - *a);
                let u = vunit(chord)?;
                let straight = ps.iter().all(|p| {
                    let q = arr(*p - *a);
                    let off = vsub(q, vscale(u, dot(q, u)));
                    dot(off, off) < 1e-10
                });
                (straight && dot(u, d).abs() < 1.0 - 1e-6).then_some((dot(chord, chord), u))
            })
            .max_by(|x, y| x.0.total_cmp(&y.0));
        let w = long.map(|(_, u)| if dot(u, n) < 0.0 { vscale(u, -1.0) } else { u });
        w.filter(|w| dot(*w, n) > 1e-3).unwrap_or(n)
    };
    // past the notch's far side, so a wall carried at a slant or a strip still reaches the other
    // wall's outer face; the fill is clipped to the walls themselves
    // (the outer faces of walls under 90 degrees to each other cross as much farther out)
    let past = ((ma - ha) + (mb - hb) + 1.0) / (1.0 - dot(na, nb).max(0.0));
    // each piece of a wall's end carried across the notch, past the other wall's outer face
    let carried = |outline: &[[f64; 3]], w: [f64; 3], n: [f64; 3]| -> Option<Body> {
        let origin = *outline.first()?;
        // seen along w, the outline as the carried wall's section (behind the end, cut off by `front`)
        let x = vunit(vsub(d, vscale(w, dot(d, w))))?;
        let yy = cross(w, x);
        let flat: Vec<Vec2> = outline.iter().map(|p| Vec2::new(dot(vsub(*p, origin), x), dot(vsub(*p, origin), yy))).collect();
        let along: Vec<f64> = outline.iter().map(|p| dot(vsub(*p, origin), w)).collect();
        let (s0, s1) = (along.iter().copied().fold(f64::INFINITY, f64::min), along.iter().copied().fold(f64::NEG_INFINITY, f64::max));
        let section = Region2 { outer: Loop2::polygon(&counter_clockwise(flat)), holes: Vec::new() };
        // x × y = x × (w × x) = w: out of the wall's end, into the notch
        let frame = Plane { origin: Vec3::from(origin), x: Vec3::from(x), y: Vec3::from(yy) };
        extrude_planar_regions(&frame, &[section], s0, s1 + past / dot(w, n)).ok()
    };
    let join = |a: Option<Body>, b: Body| match a {
        Some(a) => solidcraft_kernel::boolean(&a, &b, BoolOp::Union).ok().flatten(),
        None => Some(b),
    };
    // where a wall's end stands, carried across the notch: each piece of it, and over the gap
    // between its inner edge and the other wall's end (`to` along `across`), that edge swept
    // across the gap in the end plane and carried the same way, so the gap's fill keeps the
    // wall's rim and foot (a strip cut square to a slanted seam stood proud of a leaning rim: SM11).
    // Between walls under 90 degrees to each other the edge is swept on inwards as far as the end of the
    // `other` wall leans there: a wedge stayed open beside that end (w566)
    type Ends = [(usize, Vec<[f64; 3]>)];
    let standing = |ends: &Ends, n: [f64; 3], across: [f64; 3], inner: f64, to: f64, other: &Ends| -> Option<Body> {
        let w = way(ends, n);
        // in the end plane, square to the seam, toward the other wall's end
        let v = vunit(vsub(vsub(across, vscale(n, dot(across, n))), vscale(d, dot(across, d)))).map(|v| vscale(v, -1.0));
        let mut all = None;
        for (f, ps) in ends {
            if let Some(piece) = face_outline(&edges, *f).and_then(|outline| carried(&outline, w, n)) {
                all = join(all, piece);
            }
            let edge: Vec<[f64; 3]> = ps.iter().copied().filter(|p| (dot(*p, across) - inner).abs() < 1e-6).collect();
            let low = edge.iter().copied().min_by(|p, q| dot(*p, d).total_cmp(&dot(*q, d)));
            let high = edge.iter().copied().max_by(|p, q| dot(*p, d).total_cmp(&dot(*q, d)));
            let (Some(v), Some(p0), Some(p1)) = (v, low, high) else { continue };
            if dot(v, across) > -1e-9 || dot(vsub(p1, p0), d) < 1e-6 {
                continue;
            }
            let leans = other.iter().filter(|_| dot(na, nb) > 1e-6).flat_map(|(_, ps)| ps).map(|q| dot(vsub(*q, p0), v));
            let on = leans.fold((inner - to) / -dot(v, across), f64::max);
            if on < 1e-6 {
                continue;
            }
            let shift = vscale(v, on);
            if let Some(over) = carried(&[p0, p1, vadd(p1, shift), vadd(p0, shift)], w, n) {
                all = join(all, over);
            }
        }
        all
    };
    let side_a = standing(&ends_a, na, nb, gap_b, hb, &ends_b)?;
    let side_b = standing(&ends_b, nb, na, gap_a, ha, &ends_a)?;
    // the fill: where both walls' ends stand, in front of both walls' ends
    let both = solidcraft_kernel::boolean(&side_a, &side_b, BoolOp::Intersect).ok().flatten()?;
    let all_t: Vec<[f64; 3]> = ends_a.iter().chain(&ends_b).flat_map(|(_, ps)| ps.iter().copied()).collect();
    let (tlo, thi) = range(&all_t, d);
    let front = prism([ha, ma + past, hb, mb + past], tlo - past, thi + past)?;
    let mut fill = solidcraft_kernel::boolean(&both, &front, BoolOp::Intersect).ok().flatten()?;
    // where one wall's end stands over the other wall's side (B1-5), the slit between them too, as deep as
    // that end reaches: as a closed corner's slit is filled
    for (side, [a0, a1, b0, b1]) in [(&side_b, [gap_a, ha, hb, wall_b]), (&side_a, [ha, wall_a, gap_b, hb])] {
        if a1 - a0 < 1e-6 || b1 - b0 < 1e-6 {
            continue;
        }
        for &[t0, t1] in &stretches {
            let slab = prism([a0, a1, b0, b1], t0, t1)?;
            let slit = solidcraft_kernel::boolean(side, &slab, BoolOp::Intersect).ok().flatten()?;
            fill = solidcraft_kernel::boolean(&fill, &slit, BoolOp::Union).ok().flatten()?;
        }
    }
    // nowhere past a wall's rim: the face beside a wall's end at the far end of the seam, facing
    // on along it, cuts off what stands beyond its plane (SM11, walls leaning 30°: the gap strips,
    // swept square to the slanted seam, overlapped 0.08 over the rims)
    let end_faces: std::collections::BTreeSet<u32> = ends_a.iter().chain(&ends_b).map(|(f, _)| *f as u32).collect();
    let rims: std::collections::BTreeSet<u32> = edges
        .iter()
        .filter(|(fs, _)| fs.iter().any(|f| end_faces.contains(f)))
        .flat_map(|(fs, _)| fs.iter().copied().filter(|f| !end_faces.contains(f)).collect::<Vec<_>>())
        .collect();
    let out = past + (thi - tlo) + 10.0;
    // a face beside a wall's end at the seam's upper end (along d) or its lower end, facing on
    // along it: a rim
    let rim_at = |f: u32, upper: bool| -> bool {
        let Some(m) = normal(f as usize) else { return false };
        let (lo, hi) = range(&points(f as usize), d);
        let k = dot(m, d);
        if upper { k > 0.3 && hi > thi - 1e-6 } else { k < -0.3 && lo < tlo + 1e-6 }
    };
    let far_rim = |f: u32| rim_at(f, true) || rim_at(f, false);
    // what of the fill stands beyond the plane through `origin` square to `m`, cut off; `None`
    // where the kernel refuses the cut
    let cut_beyond = |fill: Body, origin: [f64; 3], m: [f64; 3]| -> Option<Body> {
        // (a fill whose bounds keep behind the plane needs no cut: a box's level rim)
        let Ok(b) = fill.exact_bounds() else { return Some(fill) };
        let corners = [b.min.x, b.max.x].map(|x| [b.min.y, b.max.y].map(|y| [b.min.z, b.max.z].map(|z| dot([x, y, z], m))));
        if corners.iter().flatten().flatten().all(|&c| c <= dot(origin, m) + 1e-6) {
            return Some(fill);
        }
        let other = if m[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
        let Some(x) = vunit(cross(m, other)) else { return Some(fill) };
        // the slab square round the fill's middle, on the plane, wider than the fill: about the
        // plane's own point it missed a fill 60 mm along the rim (SM11's tip, the edge's point at
        // the wall's far end)
        let (lo, hi) = ([b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z]);
        let middle = vscale(vadd(lo, hi), 0.5);
        let on_plane = vsub(middle, vscale(m, dot(vsub(middle, origin), m)));
        let out = out.max(dot(vsub(hi, lo), vsub(hi, lo)).sqrt() + 1.0);
        // x × y = x × (m × x) = m: the slab lies beyond the plane
        let plane = Plane { origin: Vec3::from(on_plane), x: Vec3::from(x), y: Vec3::from(cross(m, x)) };
        let square = Loop2::polygon(&[Vec2::new(-out, -out), Vec2::new(out, -out), Vec2::new(out, out), Vec2::new(-out, out)]);
        let Ok(beyond) = extrude_planar_regions(&plane, &[Region2 { outer: square, holes: Vec::new() }], 0.0, out) else { return Some(fill) };
        solidcraft_kernel::boolean(&fill, &beyond, BoolOp::Cut).ok().flatten()
    };
    // across a wide cutout the two walls alone, each as thick as it is, up to the other's outside: what lies between
    // them inside the corner is open
    let mut hollow = None;
    if wide {
        let op = |a: &Body, b: &Body, op: BoolOp| solidcraft_kernel::boolean(a, b, op).ok().flatten();
        // the outside of a wall, the face beside its end that looks as the other wall's end does
        let outside = |ends: &Ends, other: [f64; 3]| -> Option<([f64; 3], [f64; 3])> {
            let at_end = |fs: &[u32]| ends.iter().any(|(f, _)| fs.contains(&(*f as u32)));
            // (both ends may share the base's own edge at the cutout's corner: the other end is no outside)
            let faces = edges.iter().filter(|(fs, _)| at_end(fs)).flat_map(|(fs, _)| fs.iter().copied());
            let beside = faces.filter(|f| !end_faces.contains(f)).map(|f| f as usize);
            let looks = beside.filter_map(|f| normal(f).map(|m| (f, m))).filter(|(_, m)| dot(*m, other) > 0.5);
            let (f, m) = looks.max_by(|x, y| dot(x.1, other).total_cmp(&dot(y.1, other)))?;
            Some((*points(f).first()?, m))
        };
        let mut room = prism([ha, ma, hb, mb], tlo, thi)?;
        for (at, out) in [outside(&ends_a, nb)?, outside(&ends_b, na)?] {
            room = cut_beyond(room, at, out)?;
        }
        let walls = op(&standing(&ends_a, na, nb, gap_b, gap_b, &[])?, &standing(&ends_b, nb, na, gap_a, gap_a, &[])?, BoolOp::Union)?;
        fill = op(&room, &walls, BoolOp::Intersect)?;
        hollow = Some(op(&room, &walls, BoolOp::Cut)?);
    }
    for rim in rims {
        let (Some(m), Some(&origin)) = (normal(rim as usize), points(rim as usize).first()) else { continue };
        if far_rim(rim) {
            fill = cut_beyond(fill, origin, m)?;
        }
    }
    // the tip of the fill past both walls' inner faces (the inner corner of the gap between the
    // walls' ends) has no rim over it: carried on along both rims' planes it rose over the walls
    // (SM11, walls leaning out 30°: the ends stand 0.141 past the other wall's inner face, the tip
    // 0.08 over the box's highest point). It is kept under the plane through both rims' inner
    // edges, where neither rim stands over that plane (walls level or leaning out)
    // each wall's rim at the seam's `upper` or lower end and its edge on the wall's inner face (the
    // sheet face beside its end that looks away from the other wall's end, `other`): that edge's
    // point, direction and the rim. Each end on its own: a flange's foot past its bend faces down
    // the seam too, and taken for the rim it left the tip at the top uncut (SM11 in the guide's box)
    let inner_edge = |ends: &[(usize, Vec<[f64; 3]>)], other: [f64; 3], upper: bool| -> Option<([f64; 3], [f64; 3], u32)> {
        let own: std::collections::BTreeSet<u32> = ends.iter().map(|(f, _)| *f as u32).collect();
        let beside: std::collections::BTreeSet<u32> = edges
            .iter()
            .filter(|(fs, _)| fs.iter().any(|f| own.contains(f)))
            .flat_map(|(fs, _)| fs.iter().copied().filter(|f| !end_faces.contains(f)).collect::<Vec<_>>())
            .collect();
        let rim = beside.iter().copied().find(|&f| rim_at(f, upper))?;
        let inner = beside
            .iter()
            .copied()
            .filter_map(|f| normal(f as usize).map(|m| (f, dot(m, other))))
            .filter(|&(_, k)| k < -0.5)
            .min_by(|x, y| x.1.total_cmp(&y.1))?
            .0;
        let (_, ps) = edges.iter().find(|(fs, ps)| fs.contains(&rim) && fs.contains(&inner) && ps.len() > 1)?;
        let (a, b) = (ps.first()?, ps.last()?);
        Some((arr(*a), vunit(arr(*b - *a))?, rim))
    };
    for upper in [true, false] {
        if let (Some((pa, ea, rim_a)), Some((pb, eb, rim_b))) = (inner_edge(&ends_a, nb, upper), inner_edge(&ends_b, na, upper))
            && let (Some(c), Some(m)) = (vunit(cross(ea, eb)), normal(rim_a as usize))
        {
            // out past the rims
            let c = if dot(c, m) < 0.0 { vscale(c, -1.0) } else { c };
            let origin = if dot(pa, c) <= dot(pb, c) { pa } else { pb };
            let level = dot(origin, c);
            if points(rim_a as usize).iter().chain(&points(rim_b as usize)).all(|p| dot(*p, c) <= level + 1e-6) {
                fill = cut_beyond(fill, origin, c)?;
            }
        }
    }
    let length = stretches.iter().map(|[t0, t1]| t1 - t0).sum();
    let all = |ends: &[(usize, Vec<[f64; 3]>)]| ends.iter().flat_map(|(_, ps)| ps.iter().copied()).collect::<Vec<_>>();
    let corner = seam_face::Corner {
        axes: [na, y, d],
        normals: [na, nb],
        ends: [all(&ends_a), all(&ends_b)],
        inner: [at(ha, wall_b, 0.0), at(wall_a, hb, 0.0)],
        ways: [way(&ends_a, na), way(&ends_b, nb)],
        stretches,
        sheet,
        past,
    };
    let across = wide.then(|| seam_face::across_wide(s, sheet, &mut notices));
    let s = across.as_ref().unwrap_or(s);
    let mut fill = match corner.faced(s, fill, &cut_beyond, &mut notices) {
        Ok(fill) => fill,
        Err(e) => return Some(Err(e)),
    };
    if let Some(hollow) = hollow {
        // (a raised face is drawn down to the line between both ends)
        if s.blend_toes || s.face == "convex" {
            fill = solidcraft_kernel::boolean(&fill, &hollow, BoolOp::Cut).ok().flatten()?;
        }
        // (the bends they stand on are the cutout's own fill)
        for (foot, down) in corner_fill::wall_feet(body, [fa, fb]).into_iter().flatten() {
            fill = cut_beyond(fill, foot, down)?;
        }
    }
    notices.push(WeldNotice::PathLength { length });
    let built = seam_face::ended(s, parts, BuiltWeld { bodies: vec![fill], notices }, d, [na, nb]);
    if wide {
        return Some(built);
    }
    Some(built.and_then(|built| seam_face::in_passes(s, built, d, [na, nb])))
}

/// `spans` merged where they touch or overlap, in order.
fn merged(mut spans: Vec<(f64, f64)>) -> Vec<[f64; 2]> {
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<[f64; 2]> = Vec::new();
    for (lo, hi) in spans {
        match out.last_mut() {
            Some(last) if lo <= last[1] + 1e-6 => last[1] = last[1].max(hi),
            _ => out.push([lo, hi]),
        }
    }
    out
}

/// Where the spans of `a` and of `b` both run, each stretch longer than a hair.
fn crossing(a: &[[f64; 2]], b: &[[f64; 2]]) -> Vec<[f64; 2]> {
    a.iter().flat_map(|x| b.iter().map(move |y| [x[0].max(y[0]), x[1].min(y[1])])).filter(|[lo, hi]| hi - lo > 1e-6).collect()
}

/// The outer outline of flat face `face`, its edges' exact points chained into one closed loop
/// (`edges` as [`Body::edge_faces_and_points`] gives them): of several loops, the longest.
/// shortcut: a hole in the face is not kept; upgrade when a wall's end with a hole is welded.
fn face_outline(edges: &[(Vec<u32>, Vec<Vec3>)], face: usize) -> Option<Vec<[f64; 3]>> {
    let mut left: Vec<Vec<[f64; 3]>> = edges
        .iter()
        .filter(|(fs, ps)| fs.contains(&(face as u32)) && ps.len() > 1)
        .map(|(_, ps)| ps.iter().map(|v| [v.x, v.y, v.z]).collect())
        .collect();
    let near = |p: [f64; 3], q: [f64; 3]| dot(vsub(p, q), vsub(p, q)) < 1e-10;
    let mut best: Option<(f64, Vec<[f64; 3]>)> = None;
    while let Some(mut chain) = left.pop() {
        while let (Some(&first), Some(&last)) = (chain.first(), chain.last()) {
            if chain.len() > 2 && near(first, last) {
                break;
            }
            let Some(i) = left.iter().position(|e| e.first().is_some_and(|&p| near(p, last)) || e.last().is_some_and(|&p| near(p, last))) else {
                break;
            };
            let mut next = left.swap_remove(i);
            if !next.first().is_some_and(|&p| near(p, last)) {
                next.reverse();
            }
            chain.extend(next.into_iter().skip(1));
        }
        if chain.len() > 3 && chain.first().zip(chain.last()).is_some_and(|(&a, &b)| near(a, b)) {
            chain.pop();
            let long: f64 = (0..chain.len()).map(|i| vsub(chain[(i + 1) % chain.len()], chain[i])).map(|v| dot(v, v).sqrt()).sum();
            if best.as_ref().is_none_or(|(l, _)| long > *l) {
                best = Some((long, chain));
            }
        }
    }
    best.map(|(_, chain)| chain)
}

/// What a half of a part cut for a one-part seam ([`one_part_halves`]) is called among the parts.
fn half_name(name: &str, k: usize) -> String {
    format!("{name} (side {k})")
}

/// `body` either side of `plane`: `None` where one side is empty or the cut fails. The last cut is
/// kept: a preview cuts a part twice (its groove's shape, then the bead: W141), and [`read_plate`]
/// knows the plates it has read by the bodies themselves.
fn cut_in_halves(body: &Body, plane: &Plane) -> Option<[Body; 2]> {
    type Cut = (Body, Plane, Option<[Body; 2]>);
    thread_local!(static CUT: std::cell::RefCell<Option<Cut>> = const { std::cell::RefCell::new(None) });
    if let Some(halves) = CUT.with_borrow(|cut| cut.as_ref().filter(|(b, p, _)| b.same(body) && p == plane).map(|c| c.2.clone())) {
        return halves;
    }
    let _span = solidcraft_profile::span("weld", "cut_in_halves");
    let half = |positive| solidcraft_kernel::half_space(body, plane, positive).ok().and_then(|(h, _)| h);
    let halves = half(true).zip(half(false)).map(|(a, b)| [a, b]);
    CUT.with_borrow_mut(|cut| *cut = Some((body.clone(), *plane, halves.clone())));
    halves
}

/// For a weld whose edge and face picks all lie on one part, two or more of them apart: that
/// part's name, its two halves either side of the plane through the middle of the two picks
/// farthest apart (square to the line between them), and the settings with each pick moved to
/// the half it lies on. `None` where the picks name several parts, lie together, or the cut
/// leaves a pick on no half.
fn one_part_halves<'p>(s: &WeldSettings, parts: &[(&'p str, &Body)]) -> Option<(&'p str, [(String, Body); 2], WeldSettings)> {
    let picks: Vec<&WeldPick> = s.picks.values().flatten().filter(|p| p.point.is_none()).collect();
    let at = |p: &WeldPick| p.edge.or(p.face);
    let first = picks.first()?;
    let name = first.body.as_deref()?;
    if picks.iter().any(|p| p.body.as_deref() != Some(name) || at(p).is_none()) {
        return None;
    }
    let (part_name, body) = parts.iter().find(|(n, _)| *n == name).copied()?;
    let dist = |x: [f64; 3], y: [f64; 3]| dot(vsub(x, y), vsub(x, y)).sqrt();
    let a = at(first)?;
    let b = picks.iter().filter_map(|p| at(p)).max_by(|x, y| dist(*x, a).total_cmp(&dist(*y, a)))?;
    // a part folded back on itself (a hem, its leg under its panel: WS3): cut in the middle of the
    // gap between a picked face and the face of the part standing face to face with it, one pick
    // or several
    let reach = crate::weld_joints::max_gap(s, None).map_or(DEFAULT_REACH_MM, |g| g.mm.max(DEFAULT_REACH_MM));
    let plane = match picks.iter().find_map(|p| folded_gap(body, p, reach)) {
        Some(plane) => plane,
        // (two clicks on one face are the ends of a seam weld's run, not the sides of a seam between them: read so, each half
        // had one end, and what refused the run was lost, W674)
        None if s.weld_type == "seam" && picks.iter().all(|p| p.face.is_some() && p.index.is_some() && p.index == first.index) => return None,
        // two picks less than a sheet's gap apart name no seam
        None if dist(a, b) < 0.05 => return None,
        None => Plane::from_normal(Vec3::from(vscale(vadd(a, b), 0.5)), Vec3::from(vunit(vsub(b, a))?))?,
    };
    let [h1, h2] = cut_in_halves(body, &plane)?;
    let halves = [(half_name(name, 1), h1), (half_name(name, 2), h2)];
    let mut split = s.clone();
    for p in split.picks.values_mut().flatten().filter(|p| p.point.is_none()) {
        let q = Vec3::from(at(p)?);
        let (k, index) = if p.edge.is_some() {
            halves
                .iter()
                .enumerate()
                .filter_map(|(k, (_, h))| h.nearest_edge(q, PICK_SNAP).ok().flatten().map(|(e, d)| (k, e, d)))
                .min_by(|x, y| x.2.total_cmp(&y.2))
                .map(|(k, e, _)| (k, e))?
        } else {
            halves
                .iter()
                .enumerate()
                .filter_map(|(k, (_, h))| h.nearest_face(q).map(|(d, f)| (k, f, d)))
                .min_by(|x, y| x.2.total_cmp(&y.2))
                .map(|(k, f, _)| (k, f))?
        };
        p.body = Some(halves[k].0.clone());
        p.index = Some(index);
        p.name = None;
    }
    Some((part_name, halves, split))
}

/// The plane halfway across the gap between a flat face of `pick` (the face, or a face of the
/// edge) on `body` and the nearest flat face of the same body standing face to face with it, at
/// most `reach` across and lying over the pick (a hem's leg under its panel). `None` where no face
/// of the part stands so.
fn folded_gap(body: &Body, pick: &WeldPick, reach: f64) -> Option<Plane> {
    let index = pick.index?;
    let q = pick.edge.or(pick.face)?;
    let faces: Vec<usize> =
        if pick.edge.is_some() { body.edge_faces_and_points().get(index)?.0.iter().map(|&f| f as usize).collect() } else { vec![index] };
    let (gap, n, level, _) = facing_across(body, &faces, q, reach)?;
    Plane::from_normal(Vec3::from(vscale(n, level + gap / 2.0)), Vec3::from(n))
}

/// Of the flat `faces` of `body` (picked at `q`), the nearest flat face of the same body standing
/// face to face with one of them across a gap of at most `reach`, its metal over `q`: (the gap,
/// the picked face's unit normal and its plane's level along it, the face across). `None` where
/// no face of the part stands so.
fn facing_across(body: &Body, faces: &[usize], q: [f64; 3], reach: f64) -> Option<(f64, [f64; 3], f64, usize)> {
    // a flat face's unit normal and its plane's level along it
    let flat = |f: usize| -> Option<([f64; 3], f64)> {
        let n = body.face_plane_normal(f).ok().flatten()?.value;
        let o = body.planar_face(f)?.origin;
        Some((n, dot(n, [o.x, o.y, o.z])))
    };
    // nearer than touching parts (a closed hem's 0.01, B39-9) the pick itself is as near as that
    // metal: there the pick must lie over the face across
    let least = solidcraft_kernel::profiles::zone_tolerance().unwrap_or(TOUCH);
    let over = |g: usize, at: [f64; 3], gap: f64| {
        if gap > TOUCH { distance(body, at) <= TOUCH } else { body.point_lies_on_face(g, at.into(), 1e-3).ok().flatten().is_some() }
    };
    let mut best: Option<(f64, [f64; 3], f64, usize)> = None;
    for (n, level) in faces.iter().filter_map(|&f| flat(f)) {
        for (g, (m, other)) in (0..body.face_count()).filter_map(|g| Some((g, flat(g)?))) {
            // looking back at it from in front of it, the part's metal over the pick across the gap
            let gap = -other - level;
            if dot(n, m) < -SMOOTH_JOIN && gap > least && gap <= reach && best.is_none_or(|(b, ..)| gap < b) && over(g, vadd(q, vscale(n, gap)), gap)
            {
                best = Some((gap, n, level, g));
            }
        }
    }
    best
}

/// Whether a fillet's picks name two crossing round bars, its bead running closed round the crossing
/// (W142), a round bar sawn off against a round one (B30-3) or a ring lying on a flat face (B19-13), whole.
pub fn crossing_runs_closed(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    crossing::closed_round(s, parts) || sawn::closed_round(s, parts) || lying_ring::closed_round(s, parts)
}

/// [`build_with`] once a weld on both sides apart is split: the weld on `parts` as they are. The
/// joints [`curved::chosen`] gives the curved bead builder go to it first (chosen up front from the
/// picks); where it refuses one, the builders before it build it as they did, so a weld they built
/// is not refused now (it takes planes and cylinders only). Where they refuse it too, its refusal
/// is told. With `curved` (tests) only the curved builder builds what it takes.
fn build_parts(settings: &WeldSettings, parts: &[(&str, &Body)], task: Option<&WeldTask>, curved: bool) -> Result<(BuiltWeld, Option<WeldPick>)> {
    let s = settings;
    // two round bars crossing: round the point where they touch (W142)
    if let Some(round) = crossing::fillet_round(s, parts) {
        return round.map(|built| (built, None));
    }
    // a ring lying on a flat face, a round bar sawn off square against the side of a round one: each its
    // own builder's (B19-13, B30-3)
    if let Some(built) = lying_ring::fillet(s, parts).or_else(|| sawn::fillet(s, parts, curved)) {
        return built.map(|built| (built, None));
    }
    // both sides of a curved joint: each side as it is alone (B16-2, B16-4)
    if let Some(built) = round_joint::both(s, parts, task, curved) {
        return built;
    }
    // round a part in an opening it fills or nearly fills: on the parts with the opening closed (B17-3)
    if let Some(built) = through::fillet(s, parts, task, curved) {
        return built;
    }
    // all around, or round a tube or a bar, across a gap: on the parts with the joint closed (B14-3)
    if let Some(built) = carried::over_gap(s, parts, task, curved) {
        return built;
    }
    // or a little inside the other part: as if it stood on that one's face (W129)
    if let Some(built) = sunk::around(s, parts, curved) {
        return Ok(built);
    }
    let built = build_touching(s, parts, task, curved);
    // refused, or stopped short, round a foot that stands off the rounded edge beside its face (B17-7)
    let short = |n: &WeldNotice| {
        use crate::weld_fillet::FilletNotice::{StopsAtGap, StopsAtPartEnd};
        matches!(n, WeldNotice::Fillet(StopsAtGap { .. } | StopsAtPartEnd { .. }))
    };
    if built.as_ref().is_ok_and(|(built, _)| !built.notices.iter().any(short)) {
        return built;
    }
    match (partly_off::fillet(s, parts), built) {
        (Some(Ok(laid)), _) => Ok((laid, None)),
        (Some(Err(why)), Err(WeldBuildRefusal::Fillet(_))) => Err(why),
        (_, built) => built,
    }
}

/// [`build_parts`] of parts as they stand, no joint closed for the builder ([`carried`]).
fn build_touching(s: &WeldSettings, parts: &[(&str, &Body)], task: Option<&WeldTask>, curved: bool) -> Result<(BuiltWeld, Option<WeldPick>)> {
    let behind = round_joint::from_behind(s, parts);
    let s = behind.as_ref().unwrap_or(s);
    // all around a foot with a corner on a narrow slit in its floor: with the slit filled there (B1-17)
    if let Some(slits) = floor_slits::under_corners(s, parts) {
        let laid = slits.filled(s, parts).and_then(|(asked, under, floor)| {
            let now: Vec<(&str, &Body)> = parts.iter().enumerate().map(|(i, &(name, body))| (name, if i == under { &floor } else { body })).collect();
            let _asking = Asking::start(&now);
            build_touching(&asked, &now, None, curved).ok().map(|(built, _)| built)
        });
        // (no closed ring on it all the same, its corners left open: the foot's own bead, over the slits)
        let closed = laid.as_ref().is_some_and(|built| rings(&built.bodies));
        let own = if closed { None } else { foot::over_slits(s, parts, slits.wide) };
        if let Some(built) = own.or(laid) {
            return Ok((built, None));
        }
    }
    // all around walls that close a box without joining: round that box (B32-1)
    if let Some(built) = walls::around(s, parts, curved) {
        return built;
    }
    build_as_is(s, parts, task, curved)
}

/// [`build_touching`] of parts whose walls are not closed for the builder ([`walls`]).
fn build_as_is(s: &WeldSettings, parts: &[(&str, &Body)], task: Option<&WeldTask>, curved: bool) -> Result<(BuiltWeld, Option<WeldPick>)> {
    if (curved || curved::chosen(s, parts))
        && let Some(joint) = curved::joint(s, parts, task)
    {
        // a leg longer than a flat face of the joint stands high (a sheet's end) made at that
        // height, the user told, as the other builders make it (the joint read does not change)
        let capped = curved_sheet_cap(s, parts);
        let got = curved::build(capped.as_ref().map_or(s, |(c, _)| c), parts, &joint, task).map(|mut built| {
            if let Some(share) = capped.as_ref().map(|c| c.1).filter(|share| *share < 1.0) {
                built.notices.push(WeldNotice::SizeReduced { share });
                sized::told(s, false, &mut built.notices);
            }
            built
        });
        match got {
            Ok(built) => return Ok((round_joint::in_passes(s, parts, &joint, built)?, None)),
            Err(refused) if curved => return Err(refused),
            Err(refused) => {
                return match round_joint::current(s, parts, task, true) {
                    // (never a piece of the foot told as the whole weld: B44-8)
                    Ok((built, _)) if side_foot::left_out_on_a_curved_seat(s, parts, &built) => Err(refused),
                    Ok(built) => Ok(built),
                    Err(_) => Err(refused),
                };
            }
        }
    }
    round_joint::current(s, parts, task, false)
}

/// A fillet's settings for the curved bead builder with its legs no longer than a flat face of
/// its joint stands high across it (a sheet's end on a curved sheet: a longer leg runs off the
/// end), the throat's legs the end's height itself as [`fillet_side`] makes them (W111), and the
/// share of the size kept, 1 where they differ by no more than a sheet's thickness is read to. A leg that
/// ends right on the sheet's edge is a hair shorter: the faces under it could not be followed along that edge
/// (B5-14). `None` where the legs fit.
fn curved_sheet_cap(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<(WeldSettings, f64)> {
    let largest = fillet_leg(s)?;
    let line = picked(s, "line", parts).ok()?;
    const EDGE_HAIR: f64 = 1e-4;
    let end = sheet_read(&fillet_joints(&line, parts).0, parts, true).map(|t| t - EDGE_HAIR).filter(|t| *t > 0.0 && *t < largest)?;
    let k = end / largest;
    let legs = match fillet_size(s).ok()? {
        FilletSize::Throat(_) => [end; 2],
        FilletSize::Legs([z1, z2]) => [z1 * k, z2 * k],
    };
    let mut capped = s.clone();
    for key in ["a", "z", "z1", "z2"] {
        capped.size.remove(key);
    }
    capped.size.insert("z1".to_owned(), legs[0]);
    capped.size.insert("z2".to_owned(), legs[1]);
    Some((capped, if largest - end > END_FIT { k } else { 1.0 }))
}

/// [`build_parts`] by the builders of each weld type, the curved bead builder aside.
fn build_current(s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<(BuiltWeld, Option<WeldPick>)> {
    let level = level(s);
    let mut start = None;
    // a weld whose passes are drawn (or told why not) has no "not shown" notice
    let mut passes_done = false;
    let mut built = match s.weld_type.as_str() {
        "fillet" => {
            // a penetration deeper than its parts are thick: as deep as they hold, the user told (B10-8)
            let held = deep::held_in_parts(s, parts);
            let s = held.as_ref().map_or(s, |(held, _)| held);
            let (mut built, chosen) = fillet(s, parts, level)?;
            larger_than_parts(s, parts, &mut built);
            start = chosen;
            passes_done = if s.size.contains_key("s") && laid_in_passes(s, parts) {
                deep_fillet_passes(s, parts, level, &mut built)?
            } else {
                fillet_passes(s, parts, &mut built, Vec::new())?
            };
            beside::told(s, parts, &mut built);
            // (not where no penetration is drawn at all, which is told itself)
            let bare = |n: &WeldNotice| matches!(n, WeldNotice::PenetrationNotDrawn | WeldNotice::PenetrationTooSmall { .. });
            if !built.notices.iter().any(bare) {
                built.notices.extend(held.as_ref().map(|(_, told)| told.clone()));
            }
            built
        }
        "butt" => {
            let mut built =
                butt(s, parts).and_then(|built| butt_to_stretch(s, parts, built)).or_else(|why| flush_corner::butt(s, parts).unwrap_or(Err(why)))?;
            let chosen = butt_extent(s, parts, &mut built)?;
            return Ok((built, chosen));
        }
        "spot" => spot(s, parts)?,
        "seam" => {
            let (built, chosen) = seam(s, parts)?;
            start = chosen;
            built
        }
        "plug" => plug(s, parts)?,
        "tack" => tack(s, parts)?,
        "edge" => {
            // a touching mitre picked (F1, 19 Dec): the butt's mitre bead (B18) round the whole
            // seam, read first: the edge builder lays only the one edge picked there (FT11: the
            // upright's corner, not round the bend and along the bottom)
            let (built, chosen) = match mitre_picked(s, parts) {
                Some(picks) => (edge_mitre(s, parts, picks)?, None),
                None => match rolled::caps(s, parts, level) {
                    Some(built) => built?,
                    None => edge(s, parts, level)?,
                },
            };
            start = chosen;
            built
        }
        "surfacing" => surfaced(s, parts, level)?,
        "stud" => stud(s, parts, level)?,
        _ => return Err(WeldBuildRefusal::NotBuiltYet("a weld of an unknown type")),
    };
    if s.extent.is_some() && !matches!(s.weld_type.as_str(), "fillet" | "seam" | "edge") {
        built.notices.push(WeldNotice::ExtentNotShown);
    }
    if wants_passes(s) && !passes_done && !built.notices.contains(&WeldNotice::PassesNotShown) {
        built.notices.push(WeldNotice::PassesNotShown);
    }
    if s.spans.is_some() && !matches!(s.weld_type.as_str(), "fillet" | "seam" | "edge") {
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

/// Builds the floating weld `s` describes (T79) along its sketch path, with no part (`path`: what it
/// follows, which `solidcraft_doc::weld_path` reads from the model):
/// - a fillet ([`float_weld_ended`]): its legs from its size, its first leg in the sketch's plane on
///   the path's left (Q181), on its right for the other side, its second at its `angle` (90° by
///   default, Q183) above the sketch, below it with `flip_up`;
/// - a groove (a butt weld, [`groove_sections`]) in plates `t` thick (`s` deep, partial), opening
///   on the sketch and running up off it, hanging below it with `flip_up`, with its root bead
///   ([`float_fill`]);
/// - an edge weld ([`edge_section`]): a cap `w` wide over plate edges whose tops are the sketch,
///   melted [`EDGE_MELT`] into them, its convex face [`proposed_height`] high unless `h` is given,
///   its concave one as deep, but no deeper than [`FACE_HEIGHT`];
/// - a tack weld ([`float_tacks`]): domes laid out as on parts (its length `l`, pitch `e` or
///   count `n`), standing on the sketch;
/// - a surfacing weld ([`float_layer`], [`float_region`]): a layer `t` thick for each of its `n`
///   layers on the closed profile its curves make, and on each contour picked whole.
///
/// Each of its paths (its curves chained, the outline of each contour) is welded on its own. A
/// fillet, a groove and an edge weld take From/To and intermittent lengths along each, from its
/// start, a fillet and an edge weld their end shapes, as on parts.
///
/// Spot and seam welds join sheets and plug and stud welds stand on a part: a sketch only guides
/// them on their parts (AlexanderMech, 14 Dec 2026), so they do not float.
///
/// # Errors
/// [`WeldBuildRefusal::Picks`] for a spot, seam, plug or stud weld, [`WeldBuildRefusal::NoSize`]
/// for a size the type needs, [`WeldBuildRefusal::NotBuiltYet`] for tacks at points,
/// [`WeldBuildRefusal::Float`] and [`WeldBuildRefusal::Tack`] for what the builder refuses.
pub fn build_floating(s: &WeldSettings, path: FloatPath) -> Result<BuiltWeld> {
    let _span = solidcraft_profile::span("weld", "build_floating");
    let FloatPath { paths, regions, up } = path;
    let flip_side = s.side == "other";
    let lift = if s.flip_up { -1.0 } else { 1.0 };
    let standing = up.map(|v| v * lift);
    let mut notices = Vec::new();
    let mut options = FillOptions { run_out: None, face: contour(s), second_face: None, depth: None };
    let sections = match s.weld_type.as_str() {
        "fillet" => {
            let angle = s.angle.unwrap_or(90.0).to_radians();
            let legs = match fillet_size(s)? {
                FilletSize::Legs(legs) => legs,
                // equal legs z about the angle θ have the throat z cos(θ / 2)
                FilletSize::Throat(a) => [a / (angle / 2.0).det_cos(); 2],
            };
            vec![FloatSection::Fillet { legs, angle, flip_side, flip_up: s.flip_up }]
        }
        "butt" => {
            // an added fillet sits in the corner of a T's plates; a floating groove lies between
            // plates in line, with no corner, so it is refused rather than dropped (guide FW19)
            if s.add_fillet {
                return Err(WeldBuildRefusal::NotBuiltYet(
                    "an added fillet on a floating groove weld: it lies between plates in line, with no corner for a fillet; add a floating fillet weld beside it",
                ));
            }
            // full penetration: the plates' thickness t; partial: the depth s it reaches
            let depth =
                s.float_depth().ok_or(WeldBuildRefusal::NoSize("t (or s, partial): a floating groove has no plates to read its depth from"))?;
            groove_sections(&s.groove, depth, &s.groove_asked(), flip_side, s.flip_up)?
        }
        "edge" => {
            let w = *s.size.get("w").ok_or(WeldBuildRefusal::NoSize("w: a floating edge weld has no plates to take its width from"))?;
            let h = s.size.get("h").copied().unwrap_or_else(|| proposed_height(w));
            options.face = match s.face.as_str() {
                "convex" => Contour::Convex { height: h },
                "concave" => Contour::Concave { depth: h },
                _ => Contour::Flat,
            };
            vec![edge_section(w, EDGE_MELT, s.flip_up)?]
        }
        "tack" => {
            let length = size(s, "l")?;
            let placement = match s.tack_mode.as_str() {
                // validated a whole number; at most what a tack weld takes
                "count" => TackPlacement::Count { count: size(s, "n")?.clamp(0.0, 1e6) as usize, length },
                "points" => return Err(WeldBuildRefusal::NotBuiltYet("floating tacks at points: lay them by pitch or count")),
                _ => TackPlacement::Pitch { length, pitch: size(s, "e")? },
            };
            // the tacks numbered in the order laid, over every path; the ones left out are not built
            let skipped = left_out(s);
            let (mut bodies, mut places) = (Vec::new(), Vec::new());
            for path in &paths {
                let path = exact_path(path)?;
                let (spans, told) = tack_spans(path_length(&path)?, &placement)?;
                notices.extend(told.into_iter().map(WeldNotice::Tack));
                let mut kept = Vec::new();
                for &span in &spans {
                    places.push(span_ends(&path, span)?);
                    if !skipped.contains(&u32::try_from(places.len()).unwrap_or(u32::MAX)) {
                        kept.push(span);
                    }
                }
                bodies.extend(float_tacks(&path, standing, &kept, crate::weld_tack::RADIUS)?);
            }
            if bodies.is_empty() && !places.is_empty() {
                return Err(WeldBuildRefusal::Picks("every tack is left out: untick one in Instances to skip"));
            }
            notices.extend(instances_told(&places, &skipped));
            return Ok(BuiltWeld { bodies, notices });
        }
        "surfacing" => {
            // shortcut: one flat slab of every layer, rows not split; split them as on parts when
            // a floating layer needs its rows
            let thickness = size(s, "t")? * s.size.get("n").copied().unwrap_or(1.0);
            // the contours' outlines are the last of the paths: what is before them is the curves
            let chained = paths.len().saturating_sub(regions.len());
            let mut bodies = Vec::new();
            for path in paths.iter().take(chained) {
                bodies.push(float_layer(path, standing, thickness)?);
            }
            for (plane, region) in &regions {
                bodies.push(float_region(plane, region, thickness, s.flip_up)?);
            }
            return Ok(BuiltWeld { bodies, notices });
        }
        "spot" | "seam" => {
            return Err(WeldBuildRefusal::Picks("a spot or seam weld joins sheets: pick them (sketch points or curves guide it on them)"));
        }
        _ => return Err(WeldBuildRefusal::Picks("a plug or stud weld stands on a part: pick it")),
    };
    // (a groove weld's ends are square, as on parts)
    let shapes = if s.weld_type == "butt" { [End::Square; 2] } else { end_shapes(s) };
    let mut bodies = Vec::new();
    for (k, path) in paths.iter().enumerate() {
        let lengths = float_lengths(s, path, up, k == 0, shapes, &mut notices)?;
        for (j, (part, up, ends)) in lengths.iter().enumerate() {
            for (i, section) in sections.iter().enumerate() {
                let built = float_weld_ended(part, *up, section, &options, *ends)?;
                bodies.extend(built.welds);
                // a groove prepared from both faces, and each length, turn the same corners: told once
                if i == 0 && j == 0 {
                    notices.extend(built.notes.into_iter().map(WeldNotice::Float));
                }
            }
        }
    }
    Ok(BuiltWeld { bodies, notices })
}

/// The lengths of `path` a floating weld is built along (T79), each with the section's up where it
/// starts (`up` at the path's start) and its end shapes: the whole of it, or its From/To and
/// intermittent lengths ([`row_of`]) from the path's start, as a weld's on parts are. `tell`: for the
/// weld's first path, what the Weld panel shows of them.
// shortcut: a weld round several contours lays the same row along each, and the panel shows and
// edits the first one's; number them on when someone edits a later one's lengths
fn float_lengths(
    s: &WeldSettings,
    path: &[PathSeg],
    up: [f64; 3],
    tell: bool,
    shapes: [End; 2],
    notices: &mut Vec<WeldNotice>,
) -> Result<Vec<(Vec<PathSeg>, [f64; 3], [End; 2])>> {
    let exact = exact_path(path)?;
    let length = path_length(&exact)?;
    if tell {
        notices.push(WeldNotice::PathLength { length });
    }
    let Some(row) = row_of(s, 0.0, false) else { return Ok(vec![(path.to_vec(), up, shapes)]) };
    let mut told = Vec::new();
    let laid = crate::weld_fillet::row_spans(&row, length, 1, &mut told)?;
    let mm = |span: [f64; 2]| span.map(|f| f * length);
    if tell {
        let run = span_ends(&exact, [0.0, length])?;
        // what the panel's From/To arrows stand on
        if s.extent.is_some() {
            notices.push(match exact[..] {
                [PathSeg::Line { .. }] => WeldNotice::PathRun { ends: run },
                _ => WeldNotice::PathCourse { points: path_course(&exact)? },
            });
        }
        if s.spans.is_some() {
            let placed = |l: &crate::weld_fillet::Laid| -> Result<crate::weld_fillet::PlacedSection> {
                let along = mm(l.span);
                Ok(crate::weld_fillet::PlacedSection { number: l.number, ends: span_ends(&exact, along)?, skip: l.skip, other_side: false, along })
            };
            notices.push(sections_told(run, laid.iter().map(placed).collect::<Result<_>>()?, false));
            notices.extend(told.into_iter().map(WeldNotice::Fillet));
        } else if !told.is_empty() {
            notices.push(WeldNotice::ExtentPastEnd { length });
        }
    }
    let shaped = |own: [Option<End>; 2]| [0, 1].map(|k| own[k].filter(|_| s.weld_type != "butt").unwrap_or(shapes[k]));
    let part = |l: &crate::weld_fillet::Laid| -> Result<(Vec<PathSeg>, [f64; 3], [End; 2])> {
        let along = mm(l.span);
        Ok((sub_path(&exact, along)?, up_at(&exact, up, along[0], true)?, shaped(l.ends)))
    };
    laid.iter().filter(|l| !l.skip).map(part).collect()
}

/// The points of `path` (lines and arcs) where `span`, in mm along it, starts and ends.
fn span_ends(path: &[PathSeg], span: [f64; 2]) -> Result<[[f64; 3]; 2]> {
    let at = |s: f64| station(path, s).map(|(p, _)| [p.x, p.y, p.z]);
    Ok([at(span[0])?, at(span[1])?])
}

/// The lengths a weld lays along its path: its intermittent lengths (T345, 6b) within its
/// From/To, with the ones set on their own or left out (6d), or its From/To alone as one length;
/// none for a weld built whole. `shift` moves them along the path (mm): a staggered fillet's other
/// side, half a pitch on; `second`: the row of a fillet's other side, which has its own sections.
fn row_of(s: &WeldSettings, shift: f64, second: bool) -> Option<LengthRow> {
    let own = |name: Option<&str>| name.map(end_shape);
    match (s.spans.as_ref(), s.extent) {
        (Some(r), extent) => Some(LengthRow {
            count: r.count,
            length: r.length_mm,
            pitch: r.pitch_mm,
            // (a staggered butt weld's other side, laid as a weld of its own: [`other_side::staggered`])
            offset: extent.map_or(0.0, |e| e[0]) + shift + if s.far_welded && s.staggered { r.pitch_mm / 2.0 } else { 0.0 },
            reach: extent.map(|[o, l]| o + l),
            sections: s
                .sections
                .iter()
                .filter(|e| e.other_side == second)
                .map(|e| RowSection {
                    number: e.number,
                    start: e.start,
                    length: e.length,
                    ends: [own(e.ends.as_deref()), own(e.last_end.as_deref())],
                    skip: e.skip,
                })
                .collect(),
        }),
        (None, Some([offset, length])) => Some(LengthRow { count: 1, length, pitch: length, offset, reach: None, sections: Vec::new() }),
        (None, None) => None,
    }
}

/// The notices of a weld that saves lengths ([`row_of`]) its builder cannot lay: it is built whole.
fn row_not_shown(s: &WeldSettings, told: &mut Vec<WeldNotice>) {
    if s.extent.is_some() {
        told.push(WeldNotice::ExtentNotShown);
    }
    if s.spans.is_some() {
        told.push(WeldNotice::SpansNotShown);
    }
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

/// Which side's size was made smaller, where the arrow side's builder told `near` and the other
/// side's told `far`: the size reduced alone does not say it. `None` where both have the same size.
fn smaller_side(near: &[WeldNotice], far: &[WeldNotice]) -> Option<WeldNotice> {
    let share = |told: &[WeldNotice]| {
        let of = |n: &WeldNotice| match n {
            WeldNotice::SizeReduced { share } => Some(*share),
            WeldNotice::LegCapped { asked, legs, .. } => Some(legs / asked),
            _ => None,
        };
        told.iter().filter_map(of).fold(1.0, f64::min)
    };
    // (a leg capped alone names its face)
    let unnamed = near.iter().chain(far).any(|n| matches!(n, WeldNotice::SizeReduced { .. }));
    let (arrow, other) = (share(near), share(far));
    (unnamed && (arrow - other).abs() > 1e-9).then_some(WeldNotice::SidesDiffer { arrow, other })
}

/// The other side's beads `far` added to the arrow side's `built`, with `cut` cut back where the
/// arrow side's beads already fill (one plate's square face of a K groove is welded from both
/// sides, and the two beads would run through each other). Where the other side does not build,
/// the arrow side stays and the user is told why.
fn other_side_added(built: &mut BuiltWeld, far: Result<BuiltWeld>, cut: bool) {
    let far = match far {
        Ok(far) => far,
        Err(why) => {
            built.notices.push(WeldNotice::OtherSideNotBuilt { why: in_plain_words(&why) });
            return;
        }
    };
    let Some(far) = not_twice(built, far) else { return };
    let differ = smaller_side(&built.notices, &far.notices);
    let mut kept = Vec::new();
    for body in far.bodies {
        let mut left = Some(body);
        for near in built.bodies.iter().filter(|_| cut) {
            let Some(whole) = left.take() else { break };
            // (beads whose boxes only touch, or stand apart, share nothing to cut)
            if boxes_beyond(&whole, near, -1e-6) {
                left = Some(whole);
                continue;
            }
            left = match solidcraft_kernel::boolean(&whole, near, BoolOp::Cut) {
                Ok(cut) => cut,
                Err(_) => Some(whole),
            };
        }
        kept.extend(left);
    }
    built.bodies.extend(kept);
    // (the same face lowered on both sides is told once)
    let told: Vec<String> = built.notices.iter().filter_map(WeldNotice::text).collect();
    built.notices.extend(far.notices.into_iter().filter(|n| {
        !matches!(n, WeldNotice::FaceHeightReduced { .. } | WeldNotice::FaceDepthReduced { .. } | WeldNotice::Curved(_))
            || n.text().is_none_or(|text| !told.contains(&text))
    }));
    built.notices.extend(differ);
}

/// Why a far side found nothing of its own ([`not_twice`]).
const FAR_SIDE_IS_ARROW_SIDE: &str = "the other side found here is the arrow side's corner again: these parts have no other side to weld here";

/// `far` (an other side's or an all-around's far beads) without the beads `built` has already:
/// the same box and volume as one of them, the far side read back onto the arrow side's corner
/// (FJ13, BT10, FT09, TS05: two identical beads in one place). `None`, with the user told, where
/// nothing of its own is left.
fn not_twice(built: &mut BuiltWeld, far: BuiltWeld) -> Option<BuiltWeld> {
    let same = |a: &Body, b: &Body| {
        let (Ok(x), Ok(y)) = (a.exact_bounds(), b.exact_bounds()) else { return false };
        let close = |p: Vec3, q: Vec3| cad_geom::space_points::nearer(p, q, 1e-6);
        close(x.min, y.min)
            && close(x.max, y.max)
            && matches!((a.volume_at(1e-9), b.volume_at(1e-9)), (Some(u), Some(v)) if (u - v).abs() <= 1e-6 * u.abs().max(v.abs()).max(1.0))
    };
    let had = far.bodies.len();
    let bodies: Vec<Body> = far.bodies.into_iter().filter(|f| !built.bodies.iter().any(|b| same(b, f))).collect();
    if bodies.is_empty() && had > 0 {
        built.notices.push(WeldNotice::OtherSideNotBuilt { why: FAR_SIDE_IS_ARROW_SIDE.to_owned() });
        return None;
    }
    Some(BuiltWeld { bodies, notices: far.notices })
}

/// The answers about its parts that one weld build asks again and again, kept while it runs
/// (item 20: each builder step looked up the same joints, corners and faces, most of a reopened
/// frame's time): the joints a fillet's picks name, the inside corner at a point, the face at a
/// point. Kept for one parts slice, known by its bodies' addresses (which stay put while the build
/// holds them), and dropped when the build that opened it ends; asked with other parts, nothing is
/// kept.
#[derive(Default)]
struct Asked {
    parts: (usize, usize),
    joints: std::collections::HashMap<Vec<(usize, usize, bool, Option<[u64; 3]>)>, (Vec<FilletPick>, usize)>,
    corners: std::collections::HashMap<[u64; 3], Option<[[f64; 3]; 2]>>,
    holes: std::collections::HashMap<(usize, usize), Option<std::rc::Rc<Vec<crate::weld_plug::PlugHole>>>>,
    faces: std::collections::HashMap<[u64; 3], Option<(usize, usize, [f64; 3])>>,
    /// A fillet's faces, put at the joint they mean ([`one_face::near_the_joint`]).
    near: std::collections::HashMap<Vec<(usize, usize, Option<[u64; 3]>)>, Vec<Picked>>,
    /// Which of a joint's two faces (part, face) stands on the other ([`one_foot`]).
    standing: std::collections::HashMap<[(usize, usize); 2], [usize; 2]>,
    /// Beads built, each with a part nothing of it lies in ([`keep_clear`]).
    clear: Vec<(Body, Body)>,
    /// The passes laid, each with the number of the bead it is of ([`bead_of`]).
    passes: Vec<(usize, Body)>,
}

thread_local! {
    static ASKED: std::cell::RefCell<Vec<Asked>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Which parts slice an [`Asked`] is for: how many, and their bodies' addresses in order.
fn parts_key(parts: &[(&str, &Body)]) -> (usize, usize) {
    (parts.len(), parts.iter().fold(0usize, |h, (_, b)| h.wrapping_mul(31).wrapping_add(std::ptr::from_ref::<Body>(b) as usize)))
}

/// An [`Asked`] open for one build; a build inside it on the same parts shares it.
struct Asking(bool);

impl Asking {
    fn start(parts: &[(&str, &Body)]) -> Self {
        let key = parts_key(parts);
        ASKED.with(|asked| {
            let mut asked = asked.borrow_mut();
            if asked.last().is_some_and(|a| a.parts == key) {
                return Asking(false);
            }
            asked.push(Asked { parts: key, ..Asked::default() });
            Asking(true)
        })
    }
}

impl Drop for Asking {
    fn drop(&mut self) {
        if self.0 {
            ASKED.with(|asked| {
                asked.borrow_mut().pop();
            });
        }
    }
}

/// `ask`, several questions about welds on `parts`, with what they read of the parts kept between
/// them ([`Asked`]): the Weld panel asks half a dozen for one click, and each read the picked joint
/// again (0.1 to 0.2 s a time on Test_Frame, W108).
pub fn asked_once<R>(parts: &[(&str, &Body)], ask: impl FnOnce() -> R) -> R {
    let _asking = Asking::start(parts);
    ask()
}

/// Keeps that nothing of `bodies` lies in those of `parts` that `clear` marks: their builder cut each
/// bead off there, or read it clear. [`out_of_parts`] then makes no intersection and measures no
/// volume to find that out (W205).
fn keep_clear(bodies: &[Body], parts: &[(&str, &Body)], clear: &[bool]) {
    ASKED.with(|asked| {
        let mut asked = asked.borrow_mut();
        let Some(open) = asked.last_mut().filter(|a| a.parts == parts_key(parts)) else { return };
        for bead in bodies {
            let of = parts.iter().zip(clear).filter(|(_, clear)| **clear);
            open.clear.extend(of.map(|((_, part), _)| (bead.clone(), Body::clone(part))));
        }
    });
}

/// Whether nothing of `bead` lies in `part`, as its builder kept it ([`keep_clear`]).
fn known_clear(bead: &Body, part: &Body) -> bool {
    ASKED.with(|asked| asked.borrow().last().is_some_and(|a| a.clear.iter().any(|(b, p)| b.same_shape(bead) && p.same_shape(part))))
}

/// Keeps that `passes` are the passes of one bead, while the outermost [`Asked`] is open, whatever parts that
/// is for ([`crossings_joined`]).
fn keep_passes(passes: &[Body]) {
    ASKED.with(|open| {
        if let Some(a) = open.borrow_mut().first_mut() {
            let bead = a.passes.len();
            a.passes.extend(passes.iter().map(|pass| (bead, pass.clone())));
        }
    });
}
/// Keeps that `left`, what a cut left of `pass`, is of the bead `pass` is of ([`keep_passes`]).
fn keep_of_bead(pass: &Body, left: &[Body]) {
    let Some(bead) = bead_of(pass) else { return };
    ASKED.with(|open| {
        if let Some(a) = open.borrow_mut().first_mut() {
            a.passes.extend(left.iter().filter(|one| !one.same_shape(pass)).map(|one| (bead, one.clone())));
        }
    });
}
/// The bead `pass` is a pass of, as it was laid ([`keep_passes`]); `None` for any other body.
fn bead_of(pass: &Body) -> Option<usize> {
    ASKED.with(|open| open.borrow().first()?.passes.iter().find(|(_, one)| one.same_shape(pass)).map(|(bead, _)| *bead))
}
/// The answer `make` works out, kept in the open [`Asked`] for `parts` (`get` reads it, `put`
/// keeps it); worked out each time where none is open for them.
fn kept<R: Clone>(parts: &[(&str, &Body)], get: impl FnOnce(&Asked) -> Option<R>, put: impl FnOnce(&mut Asked, R), make: impl FnOnce() -> R) -> R {
    let key = parts_key(parts);
    if let Some(found) = ASKED.with(|asked| asked.borrow().last().filter(|a| a.parts == key).and_then(get)) {
        return found;
    }
    let found = make();
    ASKED.with(|asked| {
        if let Some(a) = asked.borrow_mut().last_mut().filter(|a| a.parts == key) {
            put(a, found.clone());
        }
    });
    found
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

/// The part that a fillet picked by an edge (`true`) or by one face alone, `index` of `part`, clicked at `at`, is welded to,
/// and how far from the click (mm) that joint is: the one [`picked`] reads the click as (W660). `None` where it reads no
/// joint, several parts, or a corner or seam of the part's own.
pub fn welded_to(part: &str, (edge, index): (bool, usize), at: [f64; 3], parts: &[(&str, &Body)]) -> Option<(String, f64)> {
    let own = parts.iter().position(|(name, _)| *name == part)?;
    let clicked = Picked { part: own, index, at: Some(at), edge };
    if edge && corner_as_faces(at, parts).is_some() {
        return None;
    }
    let line = one_face::near_the_joint(side_foot::by_feet(vec![clicked], parts), parts);
    let other = |p: [f64; 3]| face_at(parts, p).map(|(part, ..)| part).filter(|&part| part != own);
    let far = |p: &Picked| p.at.map(|q| to_segment(at, [q, q]));
    let read = |p: &Picked| -> Option<(usize, f64)> {
        if p.edge {
            return Some((edge_as_faces(p, parts)?.into_iter().find_map(other)?, far(p)?));
        }
        let (off, there, _) = joint_face(p.part, p.index, p.at?, parts)?;
        Some((other(there)?, off))
    };
    let (to, away) = if let Some(to) = line.iter().map(|p| p.part).find(|&part| part != own) {
        (to, line.iter().filter(|p| p.part == own).filter_map(far).reduce(f64::min)?)
    } else {
        // (a round side's foot may be several edges, the nearest first: all of them on one part)
        let mut feet = line.iter().map(read);
        let first = feet.next()??;
        feet.all(|foot| foot.is_some_and(|(to, _)| to == first.0)).then_some(first)?
    };
    parts.get(to).map(|(name, _)| ((*name).to_owned(), away))
}

/// The edge and face picks of group `kind`.
fn picked(s: &WeldSettings, kind: &str, parts: &[(&str, &Body)]) -> Result<Vec<Picked>> {
    let found = picked_as_saved(s, kind, parts)?;
    if kind != "line" || s.weld_type != "fillet" {
        return Ok(found);
    }
    Ok(one_face::near_the_joint(side_foot::by_feet(found, parts), parts))
}

/// [`picked`], one for each pick saved, as it was clicked.
fn picked_as_saved(s: &WeldSettings, kind: &str, parts: &[(&str, &Body)]) -> Result<Vec<Picked>> {
    let _span = solidcraft_profile::span("weld", "picked");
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
            // (the face is the one clicked, whatever the point: a click read off the display's
            // facets of a curved face lies a little off the face itself)
            let on_face = |q: [f64; 3]| parts[part].1.point_lies_on_face(index, q.into(), PICK_SNAP).ok().flatten().map(|v| [v.x, v.y, v.z]);
            // an edge's point snapped onto the edge alike: a point a few µm off it (a rounded
            // pick, a file read back) lies on neither of its faces, and the joint read from it was
            // the wrong one (item 24: all around a tube laid one side only)
            let on_edge =
                |q: [f64; 3]| parts[part].1.closest_to_point(&[], &[index], q).ok().flatten().filter(|c| c.distance <= PICK_SNAP).map(|c| c.to);
            let at = match (p.edge, p.face) {
                (Some(q), _) => Some(on_edge(q).unwrap_or(q)),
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
pub fn level(s: &WeldSettings) -> Level {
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
/// The passes weld `s`'s bead is shown as, its section read in `frame` by `section`
/// ([`crate::weld_passes`]), kept to the bead; none where it is one pass. The layout saved with
/// "passes shown" on; else laid out by itself ([`auto_layout`]) from its pass height, or from the
/// standard's single-pass limits where the bead is taller than one pass lays (12 Dec), which
/// `notices` is told (once, for a weld of several beads). `leg`: a fillet's larger leg; none for
/// a groove. A bead whose section cannot be read (it does not run as its frame says) is drawn
/// whole, with the notice.
fn passes_of(
    s: &WeldSettings,
    frame: &Plane,
    section: &dyn Fn(&Plane) -> std::result::Result<Section, PassRefusal>,
    leg: Option<f64>,
    notices: &mut Vec<WeldNotice>,
) -> Result<Option<Vec<Body>>> {
    passes_at(s, frame, section, leg, None, notices)
}

/// [`passes_of`] a bead whose joint's `root` is known: a fillet's passes are counted from the leg the
/// bead has there, where a size that does not fit made it smaller than the `leg` asked (B41-1).
fn passes_at(
    s: &WeldSettings,
    frame: &Plane,
    section: &dyn Fn(&Plane) -> std::result::Result<Section, PassRefusal>,
    leg: Option<f64>,
    root: Option<[f64; 3]>,
    notices: &mut Vec<WeldNotice>,
) -> Result<Option<Vec<Body>>> {
    let mut tell = |notice: WeldNotice| {
        if !notices.contains(&notice) {
            notices.push(notice);
        }
    };
    // layers side by side: the frame turned a quarter about its normal (the normal kept)
    let frame = if s.passes_vertical {
        let x = frame.x;
        Plane::new(frame.origin, frame.y, Vec3::new(-x.x, -x.y, -x.z)).ok_or(WeldBuildRefusal::Picks("a joint whose frame cannot be turned"))?
    } else {
        *frame
    };
    let asked = s.passes_shown && !s.passes.is_empty();
    // (nothing lays this weld in passes: its section is not read to find that out)
    if !asked && s.pass_height.is_none() && pass_limits(s.process.as_deref(), s.position.as_deref(), leg.is_some()).is_none() {
        return Ok(None);
    }
    let section = match section(&frame) {
        Ok(section) => section,
        Err(_) if asked || s.pass_height.is_some() || pass_limits(s.process.as_deref(), s.position.as_deref(), leg.is_some()).is_some() => {
            tell(WeldNotice::PassesNotShown);
            return Ok(None);
        }
        Err(_) => return Ok(None),
    };
    let mut by_themselves = None;
    let layout = if asked {
        s.passes.clone()
    } else {
        let limits = pass_limits(s.process.as_deref(), s.position.as_deref(), leg.is_some());
        let (height, width, area) = section.size()?;
        // (never more than asked: blended toes run out past the legs, a bridged gap adds to them)
        let built = leg.map(|asked| section.longer_leg(root.map(Vec3::from), TOUCH).map_or(asked, |leg| asked.min(leg)));
        let Some(layout) = auto_layout(leg.is_some(), height, width, area, built.unwrap_or(0.0), limits.as_ref(), s.pass_height) else {
            return Ok(None);
        };
        if let (None, Some(l)) = (s.pass_height, limits) {
            let passes = layout.iter().sum::<u32>();
            by_themselves = Some(WeldNotice::PassesByThemselves { passes, limit: if leg.is_some() { l.fillet } else { l.root }, table: l.table });
        }
        layout
    };
    if layout.iter().sum::<u32>() <= 1 {
        return Ok(None);
    }
    match check_layout(&layout).and_then(|()| section.passes(&[], &layout)) {
        Ok(passes) => {
            if let Some(notice) = by_themselves {
                tell(notice);
            }
            tell(WeldNotice::PassLayout { layout });
            Ok(Some(passes.into_iter().map(|p| p.body).collect()))
        }
        // a layout the user saved is refused in its own words; passes laid by themselves, or ones
        // the kernel does not make, never stop the weld: it is drawn whole, with the notice
        Err(e @ (PassRefusal::Invalid(_) | PassRefusal::Covered { .. })) if asked => Err(e.into()),
        Err(_) => {
            tell(WeldNotice::PassesNotShown);
            Ok(None)
        }
    }
}

/// What the two sides of a weld, each laid by itself, tell of their passes, so that it says whose they
/// are: the weld list gave the arrow side's for both, and two limits were told with no side named.
fn sides_in_passes(arrow: &mut Vec<WeldNotice>, other: &mut Vec<WeldNotice>) {
    let layout = |told: &[WeldNotice]| told.iter().find_map(|n| if let WeldNotice::PassLayout { layout } = n { Some(layout.clone()) } else { None });
    let whole = |told: &[WeldNotice]| told.contains(&WeldNotice::PassesNotShown);
    let (near, far) = (layout(arrow), layout(other));
    // (a side low enough for one pass tells none)
    let Some(behind) = far.or_else(|| (near.is_some() && !whole(other)).then(|| vec![1])) else { return };
    if near.is_none() && !whole(arrow) {
        arrow.push(WeldNotice::PassLayout { layout: vec![1] });
    }
    let limit = other.iter().find_map(|n| if let WeldNotice::PassesByThemselves { limit, table, .. } = n { Some((*limit, *table)) } else { None });
    other.retain(|n| !matches!(n, WeldNotice::PassLayout { .. } | WeldNotice::PassesByThemselves { .. }));
    other.push(WeldNotice::OtherSidePasses { layout: behind, limit });
}

/// [`passes_of`] a groove's bead. `root`: the level (along the frame's y) the two sides of a groove
/// welded from both faces of the plates meet at; each side is then laid by itself from there out to
/// its face, in the layout asked or its own, as a K's sides on a T are (B21-3). None for a groove
/// laid from its bottom up, and not read for layers side by side.
fn groove_passes(
    s: &WeldSettings,
    frame: &Plane,
    section: &dyn Fn(&Plane) -> std::result::Result<Section, PassRefusal>,
    root: Option<f64>,
    notices: &mut Vec<WeldNotice>,
) -> Result<Option<Vec<Body>>> {
    let Some(root) = root.filter(|_| !s.passes_vertical) else {
        return passes_of(s, frame, section, None, notices);
    };
    let half = |frame: &Plane, up: bool| section(frame)?.half(root, up);
    let (mut near, mut behind) = (Vec::new(), Vec::new());
    let above = passes_of(s, frame, &|frame| half(frame, true), None, &mut near)?;
    let below = passes_of(s, frame, &|frame| half(frame, false), None, &mut behind)?;
    sides_in_passes(&mut near, &mut behind);
    for notice in near.into_iter().chain(behind) {
        if !notices.contains(&notice) {
            notices.push(notice);
        }
    }
    if above.is_none() && below.is_none() {
        return Ok(None);
    }
    let mut bodies = Vec::new();
    for (laid, up) in [(above, true), (below, false)] {
        match laid {
            Some(laid) => bodies.extend(laid),
            // (a side low enough for one pass)
            None => bodies.push(half(frame, up)?.body()?),
        }
    }
    Ok(Some(bodies))
}

/// The section of the straight groove weld `g` in `frame`: the one it was made from, where it is one
/// section all along read in its own frame; else read from its body.
fn groove_section(g: &crate::weld_groove::GrooveWeld, frame: &Plane) -> std::result::Result<Section, PassRefusal> {
    match g.prism() {
        Some((region, along)) if *frame == g.frame => Ok(Section::prism(frame, region, along)),
        _ => Section::straight(&g.body, frame),
    }
}

/// A joint a fillet's beads lie along, as its passes are read ([`crate::weld_passes`]): the
/// frame (y halving the angle between the faces' outward normals, out of the corner, the way the
/// passes are built up; x across the joint) and a point at the joint's root. A straight joint
/// runs along the frame's normal; a ring turns about `axis` through the frame's origin.
struct PassJoint {
    frame: Plane,
    root: [f64; 3],
    /// A ring's axis and the direction out to the joint from it, square to each other.
    ring: Option<([f64; 3], [f64; 3])>,
}

impl PassJoint {
    /// The joint named by `pair` (its two points, each on the part, face and normal `on`).
    fn of(pair: [[f64; 3]; 2], on: [(usize, usize, [f64; 3]); 2], parts: &[(&str, &Body)]) -> Option<Self> {
        if let Some(ring) = ring_joint(pair, on, parts) {
            // in the plane through the axis and the joint: the flat face's normal is the axis, the
            // round face's normal the way out from it (in to it on a hole's wall)
            let out = vscale(ring.y, ring.out);
            let frame = Plane::new(Vec3::from(ring.centre), Vec3::from(vsub(ring.n, out)), Vec3::from(vadd(ring.n, out)))?;
            return Some(Self { frame, root: vadd(ring.centre, vscale(ring.y, ring.radius)), ring: Some((ring.n, ring.y)) });
        }
        let (n1, n2) = (on[0].2, on[1].2);
        // the root: from the first point along its face, square to the joint, onto the second
        // face's plane (as `quick_fillet` finds it; the picks may lie anywhere on the faces)
        let t1 = vunit(vsub(n2, vscale(n1, dot(n1, n2))))?;
        let slope = dot(t1, n2);
        if slope.abs() < 1e-6 {
            return None;
        }
        let root = vadd(pair[0], vscale(t1, dot(vsub(pair[1], pair[0]), n2) / slope));
        // n1 − n2 and n1 + n2 are square to each other (unit normals), and their cross product
        // runs along the joint; the origin on the root, toward which a shaped end shrinks
        let frame = Plane::new(Vec3::from(root), Vec3::from(vsub(n1, n2)), Vec3::from(vadd(n1, n2)))?;
        Some(Self { frame, root, ring: None })
    }

    /// This ring's joint read `angle` further round its axis; `None` for a straight joint.
    fn turned(&self, angle: f64) -> Option<Self> {
        let (axis, out) = self.ring?;
        let turn = |v: [f64; 3]| rotate_about_m(v, axis, angle);
        let turn_dir = |v: Vec3| Vec3::from(turn([v.x, v.y, v.z]));
        let o = self.frame.origin;
        let centre = [o.x, o.y, o.z];
        let frame = Plane { origin: o, x: turn_dir(self.frame.x), y: turn_dir(self.frame.y) };
        Some(Self { frame, root: vadd(centre, turn(vsub(self.root, centre))), ring: Some((axis, turn(out))) })
    }

    /// Bead `bead`'s section read in `frame` (this joint's, or it turned), as this joint runs.
    fn section(&self, bead: &Body, frame: &Plane) -> std::result::Result<Section, PassRefusal> {
        match self.ring {
            None => Section::straight(bead, frame),
            Some((axis, out)) => {
                let at = |v: [f64; 3]| Vec2::new(dot(v, [frame.x.x, frame.x.y, frame.x.z]), dot(v, [frame.y.x, frame.y.y, frame.y.z]));
                Section::ring(bead, frame, Vec2::new(0.0, 0.0), at(axis), at(out))
            }
        }
    }
}

/// How far round a ring (radians) its section is read again where the first place lies on the
/// bead's seam: no whole part of a turn, so it meets no seam of a bead made in halves or quarters.
const OFF_SEAM: f64 = 0.5;

/// The joints a fillet's beads lie along ([`PassJoint`]): each joint its picks name and, for a
/// weld on the other side, on both sides or all around, each one's far side as well.
fn pass_joints(s: &WeldSettings, parts: &[(&str, &Body)]) -> Vec<PassJoint> {
    let Ok(line) = picked(s, "line", parts) else { return Vec::new() };
    let far = s.both_sides || s.all_around || s.side == "other";
    let mut joints = Vec::new();
    for pick in fillet_joints(&line, parts).0 {
        let picks = [Some(pick), if far { far_pick(&pick, parts) } else { None }];
        for pick in picks.iter().flatten() {
            if let Some(joint) = joint_faces(pick, parts).and_then(|(pair, on)| PassJoint::of(pair, on, parts)) {
                // a ring is also read at another place round it: the kernel gives no section in a
                // plane that runs along the bead's seam
                let turned = joint.turned(OFF_SEAM);
                joints.push(joint);
                joints.extend(turned);
            }
        }
    }
    joints
}

/// A fillet's larger leg (a throat's as its legs).
fn fillet_leg(s: &WeldSettings) -> Option<f64> {
    fillet_size(s).ok().map(|size| match size {
        FilletSize::Throat(a) => a * std::f64::consts::SQRT_2,
        FilletSize::Legs([z1, z2]) => z1.max(z2),
    })
}

/// The throat a fillet's root gap is judged by: its own, or its legs' ([`crate::weld_tolerance::throat_of_legs`]).
pub fn fillet_throat(s: &WeldSettings) -> Option<f64> {
    fillet_size(s).ok().map(|size| match size {
        FilletSize::Throat(a) => a,
        FilletSize::Legs(legs) => crate::weld_tolerance::throat_of_legs(legs),
    })
}

/// [`fillet_leg`] at the angle the joint's faces make: a throat's legs are longer in a wide corner and
/// shorter in a narrow one (B41-8), the longest where the weld is on both sides of a leaning part (W479).
fn fillet_leg_at(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<f64> {
    match fillet_size(s).ok()? {
        // (a square corner's √2 itself, whatever the last digit of the angle read)
        FilletSize::Throat(a) => {
            let k = size_side::longest_leg_per_throat(s, parts);
            k.filter(|k| (k - std::f64::consts::SQRT_2).abs() > 1e-9).map(|k| a * k).or_else(|| fillet_leg(s))
        }
        FilletSize::Legs(_) => fillet_leg(s),
    }
}

/// [`fillet_in_passes`], or the legs a throat has in a wide corner past that single-pass size.
fn laid_in_passes(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    let wide = |l: crate::weld_passes::PassLimits| fillet_leg_at(s, parts).is_some_and(|leg| leg > l.fillet);
    fillet_in_passes(s) || pass_limits(s.process.as_deref(), s.position.as_deref(), true).is_some_and(wide)
}

/// Whether a fillet's bead is laid in passes ([`fillet_passes`]): a layout saved, a pass height,
/// or a leg past the standard's single-pass fillet for its process and position. Else one pass
/// ([`auto_layout`]), nothing to read.
fn fillet_in_passes(s: &WeldSettings) -> bool {
    let asked = s.passes_shown && !s.passes.is_empty();
    let limits = pass_limits(s.process.as_deref(), s.position.as_deref(), true);
    asked || s.pass_height.is_some() || !limits.is_none_or(|l| fillet_leg(s).is_some_and(|leg| leg <= l.fillet + crate::weld_passes::READ_OFF))
}

/// A fillet's beads laid in their passes ([`passes_of`]), each read along the joint it lies on
/// ([`pass_joints`]): one bead or several (intermittent lengths, both sides, the far side all
/// around), straight or a ring; all around a foot with its corners wrapped, swept round the
/// foot's loop ([`around_run`]); along an open run of a foot's edges, swept along them
/// ([`open_run`]). True when every bead lies on one of these; a bead that lies on none (a bar's
/// ends) is drawn whole. `roots`: what a deep penetration fuses under the beads, no part of the
/// section laid in passes: each goes under the root pass of the bead it lies along.
fn fillet_passes(s: &WeldSettings, parts: &[(&str, &Body)], built: &mut BuiltWeld, mut roots: Vec<Body>) -> Result<bool> {
    if !laid_in_passes(s, parts) {
        return Ok(true);
    }
    let Some(leg) = fillet_leg_at(s, parts) else { return Ok(false) };
    let joints = pass_joints(s, parts);
    if joints.is_empty() {
        return Ok(false);
    }
    // all around a foot, its corners wrapped: the passes swept round the loop
    let around = around_run(s, parts);
    let (mut bodies, mut every) = (Vec::new(), true);
    for body in std::mem::take(&mut built.bodies) {
        // each piece on its own: intermittent lengths come as one body of several pieces; a body
        // none of whose pieces is laid in passes stays as it was
        let pieces = match body.lumps() {
            Ok(pieces) if pieces.len() > 1 => pieces,
            _ => vec![body.clone()],
        };
        let mut laid = Vec::new();
        let mut any = false;
        for bead in pieces {
            let (under, others): (Vec<Body>, Vec<Body>) = std::mem::take(&mut roots).into_iter().partition(|root| lies_along(root, &bead));
            roots = others;
            any |= !under.is_empty();
            // a length of a ring: its passes run as far round as it does (B13-3)
            if let Some(length) = joints.iter().find_map(|j| arc::BeadArc::of(j, &bead)) {
                let made =
                    passes_at(s, &length.joint.frame, &|frame| length.section(&bead, frame), Some(leg), Some(length.root()), &mut built.notices)?;
                let made = made.filter(|passes| !passes.is_empty());
                any |= made.is_some();
                laid.extend(over_roots(made.unwrap_or_else(|| vec![bead]), under));
                continue;
            }
            // a bead along several edges meeting tangent (a side and its rounded corner, one bead
            // as its runs are joined) is swept along them, never read as its straight side alone
            let open = open_run(s, parts, &bead);
            let chained = open.as_ref().is_some_and(|run| run.stations.len() > 1);
            // the joint whose root lies on this piece's section
            let on = if chained {
                None
            } else {
                // (never a ring's where the bead is only part of one)
                let along = |j: &&PassJoint| arc::ends_round(j, &bead).is_none();
                joints.iter().filter(along).find(|j| j.section(&bead, &j.frame).is_ok_and(|sec| sec.near(Vec3::from(j.root), OFF_JOINT + 0.1)))
            };
            // (a bead all around whose section is refused is drawn whole, `passes_of` telling why)
            let made = match (on, around.as_ref()) {
                (Some(joint), _) => {
                    passes_at(s, &joint.frame, &|frame| joint.section(&bead, frame), Some(leg), Some(joint.root), &mut built.notices)?
                }
                (None, Some(run)) => {
                    passes_at(s, &run.start.frame, &|frame| run.section(&bead, frame), Some(leg), Some(run.start.root), &mut built.notices)?
                }
                // along an open run of a foot's edges (one curved edge, or edges meeting tangent)
                (None, None) => match open {
                    Some(run) => {
                        passes_at(s, &run.start.frame, &|frame| run.section(&bead, frame), Some(leg), Some(run.start.root), &mut built.notices)?
                    }
                    None => {
                        every = false;
                        laid.extend(over_roots(vec![bead], under));
                        continue;
                    }
                },
            };
            match made {
                Some(passes) if !passes.is_empty() => {
                    any = true;
                    laid.extend(over_roots(passes, under));
                }
                _ => laid.extend(over_roots(vec![bead], under)),
            }
        }
        if any {
            bodies.extend(laid);
        } else {
            bodies.push(body);
        }
    }
    bodies.extend(roots);
    built.bodies = bodies;
    Ok(every)
}

/// [`fillet_passes`] of a fillet with a throat with penetration (s), `built` with its roots fused: the
/// passes are the weld's size, never the depth fused in the parts (W86, AWS D1.1:2025 Tables 5.1 to
/// 5.4), so they are laid in the bead as it is without `s`, and the roots, what the fused beads have
/// over those, go under the root passes.
fn deep_fillet_passes(s: &WeldSettings, parts: &[(&str, &Body)], level: Level, built: &mut BuiltWeld) -> Result<bool> {
    let mut bare = s.clone();
    bare.size.remove("s");
    let (mut laid, _) = fillet(&bare, parts, level)?;
    laid.notices = std::mem::take(&mut built.notices);
    let (mut roots, mut refused) = (Vec::new(), false);
    for bead in &built.bodies {
        let mut root = Some(bead.clone());
        for plain in laid.bodies.iter().filter(|plain| boxes_cross(bead, plain)) {
            let Some(whole) = root.take() else { break };
            match solidcraft_kernel::boolean(&whole, plain, BoolOp::Cut) {
                Ok(left) => root = left,
                Err(_) => refused = true,
            }
        }
        if let Some(root) = root {
            match root.lumps() {
                Ok(lumps) if !lumps.is_empty() => roots.extend(lumps),
                _ => roots.push(root),
            }
        }
    }
    let every = fillet_passes(&bare, parts, &mut laid, roots)?;
    // in one pass after all: the beads as they are, their roots in them
    if !laid.notices.iter().any(|n| matches!(n, WeldNotice::PassLayout { .. })) {
        built.notices = laid.notices;
        return Ok(every);
    }
    if refused && !laid.notices.contains(&WeldNotice::PenetrationNotDrawn) {
        laid.notices.push(WeldNotice::PenetrationNotDrawn);
    }
    *built = laid;
    Ok(every)
}

/// Whether `root`, the metal fused under some bead, lies along `bead`: its edges run along the bead's
/// toes and its corner, so all their ends are on it.
fn lies_along(root: &Body, bead: &Body) -> bool {
    let edges = root.edge_faces_and_points();
    let mut ends = edges.iter().flat_map(|(_, points)| points.first().into_iter().chain(points.last())).peekable();
    ends.peek().is_some() && ends.all(|p| distance_within(bead, arr(*p), TOUCH) <= TOUCH)
}

/// `passes`, the root pass first, over the `roots` fused under them: each in one with the root pass,
/// a body of its own where the kernel does not unite the two.
fn over_roots(mut passes: Vec<Body>, roots: Vec<Body>) -> Vec<Body> {
    for root in roots {
        let one = passes.first().and_then(|first| solidcraft_kernel::boolean(first, &root, BoolOp::Union).ok().flatten());
        if let Some(one) = one
            && let Some(first) = passes.first_mut()
        {
            *first = one;
        } else {
            passes.push(root);
        }
    }
    passes
}

/// A fillet weld's size `key` (z, a, z1 or z2) taken up to `target` (T355, the "Up to" button under
/// the Size tab): an edge, a point (a vertex) or a face, flat or curved, the leg reaches. Measured once
/// from the weld's settings as they stand: the caller writes the number into the size; nothing is
/// saved and the size does not follow the pick. The joint is the edge and face picks in
/// `line`. The target may be on any part (a step standing on the plate, FO26):
/// the leg lies on the joint face in whose plane the edge or the point lies (a face: parallel to
/// the other one, its whole plane counting, B15-11) and reaches as far as the target lies in
/// front of the face the weld rises against; `a` is the throat of two such legs; `z1` and `z2` each the leg on its own
/// face, with two face picks. A curved joint face (a round post's side) is read where the target lies
/// off the joint, as flat as it is there; of several joints the one nearest the target that reaches it
/// tells the size (W864). What has no one distance to give (W136: a curved edge or face, one that
/// leans, a point or an edge off both joint faces) is reached where it is picked: a face where the
/// leg runs into it beside the pick, an edge at its point nearest the pick, the leg on the joint
/// face [`up_to::leg_face`] tells.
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
    // up to one point: on a joint face's plane, on that part or any other (FO26: a step's corner on
    // the plate), or off both (W136)
    let leg_face = |q: [f64; 3]| -> Result<usize> {
        let asked = match key {
            "z1" => Some(0),
            "z2" => Some(1),
            _ => None,
        };
        up_to::leg_face(&planes, q, asked, TOUCH).ok_or(Picks("the pick tells no one leg: pick a place nearer to one of the joint's faces"))
    };
    let up_to_point = |q: [f64; 3]| leg_face(q).map(|lying| (lying, up_to::point_off_plane(&planes[1 - lying], q)));
    // the size of a leg on joint face `lying` whose toe lies `offset` in front of the other one
    let sized = |lying: usize, offset: Option<f64>| -> Result<f64> {
        let offset = offset.ok_or(Picks("the pick does not lie in front of the face the weld rises against"))?;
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
    };
    // the joint face the leg lies on, and how far the target lies in front of the other one
    let (lying, offset) = if let Some(q) = target.point {
        up_to_point(q)?
    } else {
        let name = target.body.as_deref().ok_or(Picks("the pick the size goes up to names no part"))?;
        let part = parts.iter().position(|(n, _)| *n == name).ok_or_else(|| WeldBuildRefusal::PartMissing(name.to_owned()))?;
        let index = target.index.ok_or(Picks("the pick the size goes up to has no index"))?;
        let body = parts[part].1;
        if let Some(picked_at) = target.face {
            let on_face = body.point_lies_on_face(index, picked_at.into(), TOUCH).ok().flatten().map_or(picked_at, |v| [v.x, v.y, v.z]);
            // parallel to the face the weld rises against: the leg lies on the other one
            let flat = body.planar_face(index).map(|face| [face.origin, face.x, face.y].map(|v| [v.x, v.y, v.z]));
            let off = flat.map(|face| planes.map(|p| up_to::plane_off_plane(&p, &face)));
            let Some((face, off)) = flat.zip(off).filter(|(_, off)| off.iter().any(Option::is_some)) else {
                // curved or leaning (W136): where a line along the leg beside the pick runs into it,
                // else (the face ends off the leg's plane, as a rounded rim) the place picked
                let lying = leg_face(on_face)?;
                let met = up_to::foot(&planes[lying], on_face)
                    .zip(up_to::across_to(&planes[lying], &planes[1 - lying]))
                    .and_then(|(q, d)| body.face_line_hit(index, q.into(), d.into()).ok().flatten())
                    .map_or(on_face, |v| [v.x, v.y, v.z]);
                return sized(lying, up_to::point_off_plane(&planes[1 - lying], met));
            };
            let rising = one(off.map(|d| d.is_some()), "the face the size goes up to is not in front of one of the joint's faces alone")?;
            let lying = 1 - rising;
            // and it reaches the plane the leg lies on where it is picked, else the leg ends nowhere:
            // straight down the face from the pick onto that plane, or straight across it from the
            // joint's pick onto the face, the point met on the face (exact, on its trim). The plane,
            // not the joint face's trim: the leg's face may be another part's (FO26: a web's foot
            // edge picked, the step standing on the plate beyond the web's own bottom face)
            let from_target = up_to::across_to(&face, &planes[lying])
                .and_then(|d| up_to::line_meets_plane(on_face, d, &planes[lying]))
                .is_some_and(|q| body.point_lies_on_face(index, q.into(), TOUCH).ok().flatten().is_some());
            let joint_at = if pairs { line[lying].at } else { line.first().and_then(|e| e.at) };
            let from_joint = joint_at
                .zip(up_to::across_to(&planes[lying], &face))
                .is_some_and(|(q, d)| body.face_line_hit(index, q.into(), d.into()).ok().flatten().is_some());
            if !(from_target || from_joint) {
                return Err(Picks(
                    "the face the size goes up to does not reach the face the leg lies on where it is picked: pick it where it touches",
                ));
            }
            (lying, off[rising])
        } else {
            // an edge pick, or a part and an index alone (an edge, as in `line`)
            if body.edge_faces_and_points().get(index).is_none() {
                return Err(Picks("the edge the size goes up to is not on its part"));
            }
            // straight, along the joint and in a joint face's plane, on that part or any other (FO26:
            // a step's foot edge): one distance all along
            let straight = solidcraft_kernel::datum::edge_line(body, index).ok().and_then(|(at, along)| {
                let (at, along) = ([at.x, at.y, at.z], [along.x, along.y, along.z]);
                let holds = planes.map(|p| up_to::on_plane(&p, at, Some(along), TOUCH));
                let lying = usize::from(holds[1]);
                let off = up_to::edge_off_plane(&planes[1 - lying], at, along)?;
                (holds[0] != holds[1]).then_some((lying, Some(off)))
            });
            match (straight, target.edge) {
                (Some(found), _) => found,
                // else its point nearest the pick (W136)
                (None, Some(at)) => {
                    let near = solidcraft_kernel::picks::edge_closest_point(body, index, at.into())?;
                    up_to_point(near.map_or(at, |v| [v.x, v.y, v.z]))?
                }
                (None, None) => return Err(Picks("the edge the size goes up to does not run along the joint: pick a place on it")),
            }
        }
    };
    sized(lying, offset)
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
/// bars side by side, one face pick on each in `groove`, on the side welded (Q275); a box section's
/// rounded corner or a sheet's bend is such a bar, and a flat picked beside it stands for it (W420). Bars apart are
/// filled to where they come nearest and closed flat across the gap, with a notice past the butt
/// weld's gap band (Q276). An added fillet and a backing strip are refused: not built for flare
/// grooves yet. One pick names the other part too: the nearest one a flare lies against (B21-8).
fn flare(s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
    let groove = picked(s, "groove", parts)?;
    let p = match groove[..] {
        [p, q] if p.part != q.part => return flare_between(s, parts, [p, q]),
        [p] => p,
        _ => return Err(WeldBuildRefusal::Picks("a flare groove needs one pick on each part in `groove`")),
    };
    let mut refused = None;
    for q in parts_beside(&p, at(&p)?, parts) {
        match flare_between(s, parts, [p, q]) {
            // (a face that does not fit tells the joint is this one: [`flare_to_fit`] lowers it)
            Err(why) if refused.is_none() || fill_refusal(&why).is_some() => refused = Some(why),
            Err(_) => {}
            built => return built,
        }
    }
    Err(refused.unwrap_or(WeldBuildRefusal::Picks("no part lies beside the one picked: click a face of the other part too")))
}

/// The parts beside the one picked at `p`, nearest the point `from` first, each as a pick at its point
/// nearest `from`.
fn parts_beside(p: &Picked, from: [f64; 3], parts: &[(&str, &Body)]) -> Vec<Picked> {
    let beside = (0..parts.len()).filter(|&o| o != p.part && !boxes_beyond(parts[p.part].1, parts[o].1, NEIGHBOUR_REACH));
    let mut near: Vec<(f64, Picked)> = beside
        .filter_map(|part| nearest_point(parts[part].1, from).map(|(d, on)| (d, Picked { part, index: 0, at: Some(on), edge: false })))
        .collect();
    near.sort_by(|x, y| x.0.total_cmp(&y.0));
    near.into_iter().map(|(_, q)| q).collect()
}

/// [`flare`] between the two parts picked at `p` and `q`.
fn flare_between(s: &WeldSettings, parts: &[(&str, &Body)], [p, q]: [Picked; 2]) -> Result<BuiltWeld> {
    if s.add_fillet {
        return Err(WeldBuildRefusal::NotBuiltYet("a flare groove's added fillet"));
    }
    if crate::weld::BACKING_ROOTS.contains(&s.root.as_str()) || s.picks.get("backing").is_some_and(|b| !b.is_empty()) {
        return Err(WeldBuildRefusal::NotBuiltYet("a flare groove on a backing strip"));
    }
    let depth = if s.penetration == "partial" { Some(size(s, "s")?) } else { None };
    // (blended toes run out along the round and the plate, at any angle to the face, as a fillet's do)
    let face = if s.blend_toes { Contour::Convex { height: s.size.get("h").copied().unwrap_or(FACE_HEIGHT) } } else { contour(s) };
    let run_out = s.blend_toes.then(|| s.overlap.unwrap_or(BLEND_OVERLAP));
    let options = FillOptions { run_out, face, second_face: None, depth };
    let (bp, bq) = (parts[p.part].1, parts[q.part].1);
    // the builders' own gap, not one measured at edge points (a rod lying past its plate's end)
    let too_far = |gap: f64, what: &'static str| match crate::weld_joints::max_gap(s, None) {
        Some(limit) if gap > limit.mm + GAP_SLACK => Some(WeldBuildRefusal::TooFarApart { gap, max: limit.mm, what, standard: limit.source }),
        _ => None,
    };
    // one channel's bead, in its passes where they are shown (B21-10), and its gap notice; `other`: the
    // channel away from the picks
    let side = |other: bool| -> Result<(Vec<Body>, Vec<WeldNotice>)> {
        let mut notices = Vec::new();
        let bead = if s.groove == "flare_v" {
            let v = rounds_side_by_side([bp, bq], [at(&p)?, at(&q)?], &options, other)?;
            if let Some(refused) = too_far(v.gap, "a flare-V groove weld") {
                return Err(refused);
            }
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
            v.bead
        } else {
            // the round is either pick: the plate's face is not a bar's side, though the plate may be
            // a box section with rounds of its own
            let bead = round_and_flat([bp, bq], [at(&p)?, at(&q)?], &options, other)?;
            if let Some(refused) = too_far(bead.gap, "a flare-bevel groove weld") {
                return Err(refused);
            }
            bead
        };
        if let Some(end) = bead.open_end.filter(|end| end.bare > TOUCH) {
            let text = format!(
                "the bead lies under the straight part of the wall; {:.1} mm of its end, at its rounded corners, is not welded: it turns away from the round there",
                end.bare
            );
            notices.push(WeldNotice::Groove(WeldNote { text, warning: false }));
        }
        let mut bead = bead;
        let more = std::mem::take(&mut bead.more);
        let mut bodies = Vec::new();
        for bead in std::iter::once(bead).chain(more) {
            let read = |frame: &Plane| Section::straight(&bead.body, frame);
            let passes = if wants_passes(s) { passes_of(s, &bead.laid, &read, None, &mut notices)? } else { None };
            bodies.extend(passes.unwrap_or_else(|| vec![bead.body]));
        }
        Ok((bodies, notices))
    };
    // all around a round: both its channels, which is all of it that has a groove
    let both = s.both_sides || s.all_around;
    let (bodies, notices) = side(s.side == "other" && !both)?;
    let mut built = BuiltWeld { bodies, notices };
    if s.all_around {
        let text = "All around: a flare weld fills the channel on each side of the round. The ends have no channel and stay open: weld them with a fillet if they need one.";
        built.notices.push(WeldNotice::Groove(WeldNote { text: text.to_owned(), warning: false }));
    }
    if matches!(s.root.as_str(), "melt_through" | "backing_run") {
        let text = "A flare weld has no root side to melt through or to back: past its root lies the channel on the far side of the round. Choose Both to weld that one too.";
        built.notices.push(WeldNotice::Groove(WeldNote { text: text.to_owned(), warning: false }));
    }
    // both sides (a double flare-V or flare-bevel): the channel across too, cut back where the
    // two meet under a gap; its gap notice is this side's again
    if both {
        other_side_added(&mut built, side(true).map(|(bodies, _)| BuiltWeld { bodies, notices: Vec::new() }), true);
    }
    Ok(built)
}

/// A fillet on the side asked for: the arrow side (the joint picked), the other side (the corner
/// on the far side of the standing part), or one bead on each.
/// Also the `start` pick its intermittent lengths chose afresh (T345), from the side picked.
fn fillet(s: &WeldSettings, parts: &[(&str, &Body)], level: Level) -> Result<(BuiltWeld, Option<WeldPick>)> {
    // picked on a wall, or an edge, over a bend lying on the other part: in the bend
    let bent = bends_for_face(s, parts);
    let s = bent.as_ref().unwrap_or(s);
    match gapped::split(s, parts) {
        Some((rest, apart)) => Ok(gapped::added(fillet_joined(&rest, parts, level)?, &apart, parts, level)),
        None => fillet_joined(s, parts, level),
    }
}

/// [`fillet`] but for the joints across a gap beside ones that touch, each built on its own
/// ([`gapped`]).
fn fillet_joined(s: &WeldSettings, parts: &[(&str, &Body)], level: Level) -> Result<(BuiltWeld, Option<WeldPick>)> {
    // a run closed round its joint (a ring round a stud, a rod or a tube)
    let closed = fillet_runs_closed(s, parts);
    // all around a bent sheet lying on its flange or its web: on round the heel of each bend
    let mut open = None;
    if !closed {
        match heels::around(s, parts, level) {
            Some(Ok(built)) => return Ok((built, None)),
            Some(Err(told)) => open = Some(told),
            None => {}
        }
    }
    let (mut built, start) = fillet_of_sides(s, parts, level, closed)?;
    if built.bodies.len() > 1 {
        built.notices.extend(open);
    }
    Ok((built, start))
}

/// [`fillet_joined`] of any joint but the foot of a bent sheet that one bead goes round, heels and all. `closed`: the
/// run is closed round its joint.
fn fillet_of_sides(s: &WeldSettings, parts: &[(&str, &Body)], level: Level, closed: bool) -> Result<(BuiltWeld, Option<WeldPick>)> {
    // all around a part standing on a flat foot: one bead round every edge of the foot, its
    // corners wrapped; where that does not build, a bead on each side as below
    // (`open`: an opening or a flush side in it, the bead round what is left; `flush` such sides)
    // (edges picked all the way round a leaning foot are all around it, ticked or not: B17-12)
    let ringed = || row_of(s, 0.0, false).is_none() && fillet_picks_closed(s, parts) && foot::leans(s, parts);
    let feet = if !closed && (s.all_around || ringed()) { around_feet(s, parts) } else { None };
    // (the other side alone of a foot with no inside: its sides one by one, as below)
    let feet = feet.filter(|f| !f.open || s.both_sides || s.side != "other" || has_inside(&f.picks, parts));
    let (open, flush) = feet.as_ref().map_or((false, 0), |f| (f.open, f.flush));
    let short = feet.as_ref().map(|f| f.short.clone()).unwrap_or_default();
    let mut around = feet.map(|f| f.picks);
    // why the bead all around did not build, told with the sides drawn in its place
    let mut around_why = None;
    // all around a part notched over a step: on both levels and up the step between them (B15-8)
    if s.all_around
        && !closed
        && let Some((joints, flush)) = steps::around(s, parts)
    {
        match fillet_side(s, parts, level, false, Some(joints), 0.0, false) {
            Ok((mut built, start)) => {
                if flush > 0 {
                    let why = format!("{flush} side(s) stand flush with the other part's edge or over its rounded edge, with no corner for a fillet");
                    built.notices.push(WeldNotice::AroundNotBuilt { why });
                }
                return Ok((built, start));
            }
            Err(why) => around_why = Some(why.to_string()),
        }
    }
    // all around, or closed round its joint, it keeps its side (12 Dec): the other side is the
    // inside of a tube or a box section, both is inside and outside
    if closed || around.is_some() {
        let (inside, outside) = (s.both_sides || s.side == "other", s.both_sides || s.side != "other");
        let built = if outside { Some(fillet_side(s, parts, level, false, around.clone(), 0.0, false)) } else { None };
        // all around at a size too large for a side (a narrow face): wrapped at the size that
        // fits, the user told, never laid as separate sides at the size asked (F7)
        let built = match built {
            Some(Err(WeldBuildRefusal::TooLarge { key, asked, fits })) if around.is_some() && fits > 0.0 && fits < asked => {
                let fitted = with_size_share(s, fits / asked);
                Some(match fillet_side(&fitted, parts, level, false, around.clone(), 0.0, false) {
                    Ok((mut got, start)) => {
                        let share = fits / asked;
                        match got.notices.iter_mut().find_map(|n| if let WeldNotice::SizeReduced { share: k } = n { Some(k) } else { None }) {
                            Some(k) => *k *= share,
                            None => got.notices.push(WeldNotice::SizeReduced { share }),
                        }
                        sized::told(s, false, &mut got.notices);
                        Ok((got, start))
                    }
                    Err(_) => Err(WeldBuildRefusal::TooLarge { key, asked, fits }),
                })
            }
            built => built,
        };
        // a bead "all around" that left sides of the foot out (no corner the builder wraps into,
        // the picked side among them: a web leaning 50°) is not all around: refused as such
        // (the picks that name no joint at all are told the same way, and are no sides of it, W348)
        let unread = if around.is_some() { unread_picks(s, parts) } else { 0 };
        let built = built.map(|b| match b {
            Ok((got, _)) if around.is_some() && got.notices.iter().any(|n| matches!(n, WeldNotice::PicksSkipped { count } if *count > unread)) => {
                Err(WeldBuildRefusal::Picks("some sides of the foot have no corner the bead can wrap round"))
            }
            b => b,
        });
        // (a bar with a round side, whose corners come out open at some sizes: B19-19)
        let built = built.map(|b| through_foot::bar_closed(s, parts, around.as_deref(), b));
        // (where the joint all around does not build: a bead on each side, as below)
        let failed = if open { matches!(built, Some(Err(_))) } else { !inside && !built.as_ref().is_some_and(Result::is_ok) };
        let falls_through = around.is_some() && failed;
        if let Some(Err(why)) = &built
            && falls_through
        {
            around_why = Some(in_plain_words(why));
            if open {
                around = None;
            }
        }
        if !falls_through {
            let joints = match &around {
                Some(around) => around.clone(),
                None => fillet_joints(&picked(s, "line", parts)?, parts).0,
            };
            // (inside a tube the lengths keep the pitch of the outside's, half of it on: his ruling, 24 Dec)
            let shift = s.spans.as_ref().filter(|_| s.staggered && s.both_sides).map_or(0.0, |r| r.pitch_mm / 2.0);
            let far = if !inside {
                None
            } else if closed && outside && behind::both_picked(&joints, parts) {
                // (both rims of a tube picked: the arrow side has them both)
                None
            } else if has_inside(&joints, parts) {
                let start = built.iter().flatten().find_map(|(_, start)| start.as_ref());
                Some(fillet_side(&starting_at(s, start), parts, level, true, around, shift, true))
            } else {
                Some(Err(if hollow_foot(&joints, parts) { INSIDE_NOT_BUILT } else { WeldBuildRefusal::Picks(NO_INSIDE) }))
            };
            let done = match (built, far) {
                (Some(built), None) => built,
                (None, Some(far)) => far,
                (Some(built), Some(far)) => {
                    let (mut built, start) = built?;
                    // an inside that does not build: the outside alone, and the user told why
                    match far {
                        Ok((far, _)) => {
                            if let Some(far) = not_twice(&mut built, far) {
                                let differ = smaller_side(&built.notices, &far.notices);
                                built.bodies.extend(far.bodies);
                                built.notices.extend(far.notices);
                                built.notices.extend(differ);
                            }
                        }
                        Err(why) => built.notices.push(WeldNotice::OtherSideNotBuilt { why: in_plain_words(&why) }),
                    }
                    Ok((built, start))
                }
                (None, None) => Err(WeldBuildRefusal::Picks("a fillet needs an edge, or the two faces that meet in its corner")),
            };
            return done.map(|(mut built, start)| {
                let (alone, beads) = beads_alone(s, parts, if outside { &short[..] } else { &[] });
                let flush = flush.saturating_sub(alone);
                if alone > 0 {
                    let why = format!("beside the other part's edge {alone} side(s) have a bead of their own, not joined at every corner");
                    built.notices.push(WeldNotice::AroundNotBuilt { why });
                    built.bodies.extend(beads.bodies);
                    for told in beads.notices {
                        if !built.notices.contains(&told) {
                            built.notices.push(told);
                        }
                    }
                }
                if flush > 0 {
                    built.notices.push(WeldNotice::AroundSidesFlush { sides: flush });
                }
                (built, start)
            });
        }
    }
    // the edges picked close the loop themselves: the beads along them are all around already, and
    // nothing is laid past them (W127)
    if s.all_around && !closed && fillet_picks_closed(s, parts) {
        // (nor has it ends to shape but in lengths, as in [`fillet_side`])
        let mut picks_alone = WeldSettings { all_around: false, ..s.clone() };
        if row_of(s, 0.0, false).is_none() {
            (picks_alone.ends, picks_alone.last_end) = ("square".into(), None);
        }
        return fillet(&picks_alone, parts, level);
    }
    if s.both_sides && !closed {
        let (mut built, start) = fillet_side(s, parts, level, false, None, 0.0, false)?;
        built.notices.extend(around_why.map(|why| WeldNotice::AroundNotBuilt { why }));
        // the far side's lengths laid from the same end as this side's (a start chosen afresh is
        // not saved yet), half a pitch on when staggered (each in the middle of a gap opposite)
        let far_s;
        let s_far = match &start {
            Some(pick) => {
                let mut c = s.clone();
                c.picks.insert("start".to_owned(), vec![pick.clone()]);
                far_s = c;
                &far_s
            }
            None => s,
        };
        let shift = match &s.spans {
            Some(r) if s.staggered => r.pitch_mm / 2.0,
            _ => 0.0,
        };
        let far = far_fillet(s_far, parts, level, shift, true).map(|(mut far, _)| {
            far.notices.extend(far_corners_told(s, parts));
            far
        });
        other_side_added(&mut built, far, false);
        return Ok((built, start));
    }
    let other = s.side == "other" && !closed;
    // the other side alone: its lengths from the end the arrow side's start at (B11-7)
    let lead = if other { arrow_start(s, parts, level) } else { None };
    let from = starting_at(s, lead.as_ref());
    let (mut built, start) =
        if other { far_fillet(&from, parts, level, 0.0, false)? } else { fillet_side(&from, parts, level, false, None, 0.0, false)? };
    let start = start.or(lead);
    built.notices.extend(around_why.map(|why| WeldNotice::AroundNotBuilt { why }));
    if other {
        built.notices.extend(far_corners_told(s, parts));
    }
    // the bead laid closes on itself (round a bar's foot on a ball, a nozzle in a dished head): it is
    // all around, and no side of the foot is left bare (B44-6)
    if s.all_around && !closed && around.is_none() && rings(&built.bodies) {
        return Ok((built, start));
    }
    let picked_only = built.bodies.len();
    // all around a joint that is not closed: the bead on the standing part's other side as
    // well, where it has one to take
    if s.all_around
        && !closed
        && far_side_is_free(s, parts)
        && let Ok((far, _)) = fillet_side(&starting_at(s, start.as_ref()), parts, level, !other, None, 0.0, true)
    {
        let told = built.notices.len();
        if let Some(far) = not_twice(&mut built, far) {
            built.bodies.extend(far.bodies);
            built.notices.extend(far.notices);
        } else {
            // (the other side was not asked for: what stays bare is told below)
            built.notices.truncate(told);
        }
    }
    // all around a foot whose loop does not close (FT07: a branch as wide as the rounded run it
    // stands on; WS6: a lid on walls apart at the notched corners): a bead on every other side of
    // the feet that has a corner, and the sides left told why, never silently the picked one
    let mut sides_told = false;
    let mut ends_laid = false;
    if s.all_around
        && !closed
        // (and round one whose loop closes but whose one bead did not build, told above)
        // (whole beads: not on a weld laid in lengths, which are laid along the whole foot, W126)
        && s.spans.is_none()
        && s.extent.is_none()
        && let Ok(line) = picked(s, "line", parts)
    {
        let size = fillet_size(s)?;
        let reach = match size {
            FilletSize::Legs([z1, z2]) => z1.max(z2),
            FilletSize::Throat(a) => a * std::f64::consts::SQRT_2,
        };
        let key = |pick: &FilletPick| {
            joint_faces(pick, parts).map(|(_, on)| {
                let mut key = [(on[0].0, on[0].1), (on[1].0, on[1].1)];
                key.sort_unstable();
                key
            })
        };
        let picks = fillet_joints(&line, parts).0;
        let mut seen: Vec<[(usize, usize); 2]> = picks.iter().filter_map(&key).collect();
        // (the other side, where it was laid above, is not laid again)
        if built.bodies.len() > picked_only {
            seen.extend(picks.iter().filter_map(|p| far_pick(p, parts)).filter_map(|p| key(&p)));
        }
        let (mut flush, mut misfit) = (0, 0);
        let mut sides = picks.first().and_then(|p| foot_sides(p, parts, reach)).unwrap_or_default();
        // (a side over a face in pieces has a joint on each: B45-U5)
        let pieces = beside::on_each_piece(parts, sides.iter().flatten());
        sides.extend(pieces.into_iter().map(Some));
        for side in sides {
            let Some(mut joint) = side else {
                flush += 1;
                continue;
            };
            if let Some(first) = picks.first() {
                in_order_of(first, &mut joint, parts);
            }
            let Some(k) = key(&joint) else { continue };
            // (nor a side a bead already lies along: the picked joint read from its other face)
            let in_bead = |q: [f64; 3]| built.bodies.iter().any(|b| matches!(b.classify_point(q.into()), Ok(solidcraft_kernel::PointClass::Inside)));
            if seen.contains(&k) || matches!(joint, FilletPick::Faces([a, b]) if in_bead(vscale(vadd(a, b), 0.5))) {
                continue;
            }
            seen.push(k);
            let bead =
                quick_told(&joint, parts, size, fillet_face(s), s.blend_toes.then(|| s.overlap.unwrap_or(BLEND_OVERLAP))).map(|(bead, short)| {
                    let short = short.filter(|short| !built.notices.contains(short));
                    built.notices.extend(short);
                    bead
                });
            let told = bead.as_ref().and_then(|bead| direct::told(s, parts, &joint, bead, size, fillet_face(s), level, seen.len()));
            built.notices.extend(told.and_then(|told| told.gap).map(WeldNotice::Fillet));
            match bead {
                Some(bead) => {
                    built.bodies.push(bead);
                    ends_laid = true;
                }
                None => misfit += 1,
            }
        }
        let mut why = Vec::new();
        if flush > 0 {
            built.notices.push(WeldNotice::AroundSidesFlush { sides: flush });
            sides_told = true;
        }
        if misfit > 0 {
            why.push(format!("on {misfit} side(s) a bead this size does not lie on both faces (a face too short or curved)"));
        }
        if !why.is_empty() {
            let why = why.join("; ");
            match built.notices.iter_mut().find_map(|n| if let WeldNotice::AroundNotBuilt { why } = n { Some(why) } else { None }) {
                Some(told) => *told = format!("{told}; {why}"),
                None => built.notices.push(WeldNotice::AroundNotBuilt { why }),
            }
            sides_told = true;
        }
    }
    // all around a round bar lying on a face: a bead across each of its ends as well, once a bar
    // (both its sides are the joint between the same two faces)
    if s.all_around
        && !closed
        && let Ok(line) = picked(s, "line", parts)
    {
        let size = fillet_size(s)?;
        let before = built.bodies.len();
        let mut seen = Vec::new();
        for pick in fillet_joints(&line, parts).0 {
            let Some((_, on)) = joint_faces(&pick, parts) else { continue };
            let mut key = [(on[0].0, on[0].1), (on[1].0, on[1].1)];
            key.sort_unstable();
            if !seen.contains(&key) {
                seen.push(key);
                built.bodies.extend(bar_ends(&pick, parts, size, fillet_face(s), None));
            }
        }
        // no loop round the foot and no bar's ends: the user told why the ends have no bead
        // (one bead lies along no two sides: why the others have none is told on its own)
        if around.is_none() && before > 1 && !ends_laid && !sides_told && built.bodies.len() == before {
            built.notices.push(WeldNotice::AroundEndsFlush);
        }
    }
    // all around asked, and nothing laid past the joint picked: told, never silently one side
    // (WS6: a lid on a box whose walls do not meet at its notched corners)
    if s.all_around && !closed && around.is_none() && !sides_told && built.bodies.len() == picked_only {
        built.notices.push(WeldNotice::AroundNotBuilt {
            why: "the faces along the picked joint do not meet round a loop (a gap or a notch where they turn)".to_owned(),
        });
    }
    Ok((built, start))
}

fn far_fillet(s: &WeldSettings, parts: &[(&str, &Body)], level: Level, shift: f64, second: bool) -> Result<(BuiltWeld, Option<WeldPick>)> {
    meant::behind_notch(s, parts, |run| fillet_side(run, parts, level, false, None, shift, second))
        .unwrap_or_else(|| fillet_side(s, parts, level, true, None, shift, second))
}

/// The settings of a fillet picked beside a bend that lies along another part (on the wall above it: a
/// sheet's leg standing over a plate, SM26, AlexanderMech 19 Dec, B; or on one of its straight edges), each
/// such pick swapped for one on the bend ([`bends::feet`]), as if the bends had been picked, so the
/// fillet lies in each bend's curve. `None` for any other weld.
fn bends_for_face(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<WeldSettings> {
    // (the clicks themselves, one a saved pick: [`picked`] may read one as two faces)
    let line = picked_as_saved(s, "line", parts).ok()?;
    let feet = bends::feet(&line, parts)?;
    // (`picked` passes over the fixed points)
    let (saved, mut picks): (Vec<WeldPick>, Vec<WeldPick>) = s.picks.get("line")?.iter().cloned().partition(|p| p.point.is_none());
    for (i, foot) in feet {
        let mut pick = saved.get(i)?.clone();
        if line[i].edge != foot.edge || line[i].index != foot.index {
            (pick.index, pick.face, pick.edge, pick.name, pick.from_edges) = (Some(foot.index), foot.at, None, None, None);
        }
        picks.push(pick);
    }
    let mut bent = s.clone();
    bent.picks.insert("line".to_owned(), picks);
    Some(bent)
}

/// Why a fillet all around has no other side: its standing part has no inside.
const NO_INSIDE: &str = "this part has no inside to weld (a solid bar or a single wall): pick the arrow side";

/// Why it has none where the standing part is hollow all the same ([`hollow_foot`]).
/// shortcut: told, no bead; upgrade when the inside of a leaning box section is asked for (its own legs a wall).
const INSIDE_NOT_BUILT: WeldBuildRefusal = WeldBuildRefusal::NotBuiltYet("a bead round the inside of this hollow part");

/// Whether the part standing on `joints` is hollow though [`has_inside`] does not find the hollow behind
/// each of them (behind a box section's rounded corners, where it leans over the bead): its foot has an
/// opening, and the corner behind one of its sides lies in a hollow.
fn hollow_foot(joints: &[FilletPick], parts: &[(&str, &Body)]) -> bool {
    joints.iter().any(|pick| {
        foot_loop(pick, parts).is_some_and(|foot| foot.opening) && behind_standing(pick, parts).is_some_and(|far| enclosed(&[far], parts))
    })
}

/// Whether joints that run all around have another side ([`far_pick`] of each): behind a ring always, for
/// that is another ring; else the hollow of a tube or a box section, the outside where the joints
/// picked lie in the hollow themselves, or a closed run of its own (a nozzle's inside its vessel).
fn has_inside(joints: &[FilletPick], parts: &[(&str, &Body)]) -> bool {
    let Some(far) = joints.iter().map(|pick| behind_standing(pick, parts)).collect::<Option<Vec<FilletPick>>>() else { return false };
    !joints.is_empty()
        && (joints.iter().all(|pick| closed_joint(pick, parts))
            || enclosed(&far, parts)
            || enclosed(joints, parts)
            || behind::runs_closed_behind(joints, parts))
}

/// Whether every joint in `joints` lies in a hollow (a tube's, a box section's): at its root the free sector
/// ([`free_sector`]) is enclosed, its space running along one part into the other one across a
/// hollow. The part the deposit lies on is carried from station to station: every joint must
/// find the same one. False for a solid bar or a web, whose far side is out in the open.
fn enclosed(joints: &[FilletPick], parts: &[(&str, &Body)]) -> bool {
    let mut carried: Option<usize> = None;
    !joints.is_empty()
        && joints.iter().all(|pick| {
            let Some((pair, on)) = joint_faces(pick, parts) else { return false };
            let Some(sector) = free_sector(pair, on, parts) else { return false };
            // along the free ray beside one part, the space runs into the other part (across a
            // tube's or a box's hollow to its far wall); out in the open it runs into nothing
            let floor = (0..2).find(|&i| {
                let wall = sector.labels[1 - i];
                parts[wall].1.face_hits_by_ray(sector.witness, sector.edges[i]).is_ok_and(|hits| hits.iter().any(|h| h.distance > SECTOR_REACH))
            });
            floor.is_some_and(|i| *carried.get_or_insert(sector.labels[i]) == sector.labels[i])
        })
}

/// How many short rays round a joint's root sample its free sector, and how long they are (mm):
/// short against any bead, long against where the root is found.
const SECTOR_RAYS: usize = 72;
const SECTOR_REACH: f64 = 0.25;

/// The free sector at a joint's root ([`free_sector`]).
struct Sector {
    /// A point inside the sector, off the root.
    witness: [f64; 3],
    /// The parts holding its two boundaries, in turning order.
    labels: [usize; 2],
    /// The directions of the free rays next to each boundary.
    edges: [[f64; 3]; 2],
}

/// The free sector at the root of the joint named by `pair` (a point on each of its faces, each
/// on the part, face and normal `on`): short rays round the root in the plane square to the
/// seam, each classed by the part holding its end (on a face counts as held). The wedge comes
/// from the parts' material, never from the angle between the normals, which only place the root
/// and the seam's direction. `None` where the faces are near parallel at the root (under 5°: the
/// seam is not pinned there), a ray cannot be classed, or the rays find no free run or more
/// than one.
fn free_sector(pair: [[f64; 3]; 2], on: [(usize, usize, [f64; 3]); 2], parts: &[(&str, &Body)]) -> Option<Sector> {
    let (na, nb) = (on[0].2, on[1].2);
    let t = cross(na, nb);
    if dot(t, t).sqrt() < 5.0_f64.to_radians().det_sin() {
        return None;
    }
    let t = vunit(t)?;
    // the root: on both faces' tangent planes, from the point on the first
    let u = vunit(vsub(nb, vscale(na, dot(na, nb))))?;
    let slope = dot(u, nb);
    if slope.abs() < 1e-6 {
        return None;
    }
    let root = vadd(pair[0], vscale(u, dot(vsub(pair[1], pair[0]), nb) / slope));
    let v = cross(t, u);
    let ray = |k: usize| {
        let angle = std::f64::consts::TAU * k as f64 / SECTOR_RAYS as f64;
        vadd(vscale(u, angle.det_cos()), vscale(v, angle.det_sin()))
    };
    let ends: Vec<Vec3> = (0..SECTOR_RAYS).map(|k| vadd(root, vscale(ray(k), SECTOR_REACH)).into()).collect();
    // the part holding each ray's end (none: free)
    let mut held: Vec<Option<usize>> = vec![None; SECTOR_RAYS];
    for (i, (_, body)) in parts.iter().enumerate() {
        if body.exact_bounds().is_ok_and(|b| !near_box([b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z], root, 1.0)) {
            continue;
        }
        let classes = body.classify_points(&ends).ok()?;
        for (slot, class) in held.iter_mut().zip(classes) {
            if slot.is_none() && class != solidcraft_kernel::PointClass::Outside {
                *slot = Some(i);
            }
        }
    }
    // the free runs, round the circle from a held ray
    let first_held = held.iter().position(Option::is_some)?;
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for step in 1..=SECTOR_RAYS {
        let k = (first_held + step) % SECTOR_RAYS;
        let before = (k + SECTOR_RAYS - 1) % SECTOR_RAYS;
        match (held[before], held[k]) {
            (Some(_), None) => runs.push((step, step)),
            (None, None) => runs.last_mut()?.1 = step,
            _ => {}
        }
    }
    let [(from, to)] = runs[..] else { return None };
    let at = |step: usize| (first_held + step) % SECTOR_RAYS;
    let labels = [held[at(from - 1)]?, held[at(to + 1)]?];
    Some(Sector { witness: vadd(root, vscale(ray(at((from + to) / 2)), SECTOR_REACH)), labels, edges: [ray(at(from)), ray(at(to))] })
}

/// A bead across each end of a round bar lying on a flat face (a rod on a plate), for a fillet
/// all around: in the corner between the bar's flat end and the face, square to the axis, as
/// wide as the beads along its sides reach out (the bar's width and the leg on the face either way), so the three
/// meet. Only at an end that is a flat face square to the axis, with the face running on under
/// the bead; none for any other joint. `sides`: the toes, on the face and on the bar, of the beads along a
/// bar that lies on a flat side of its own (a half-round one, [`through_foot::bar_closed`]).
fn bar_ends(pick: &FilletPick, parts: &[(&str, &Body)], size: FilletSize, face: FilletFace, sides: Option<[Vec2; 2]>) -> Vec<Body> {
    let Some((pair, on)) = joint_faces(pick, parts) else { return Vec::new() };
    let surface = |i: usize| face_surface(parts[on[i].0].1, on[i].1);
    let (flat, origin, axis, radius) = match (surface(0), surface(1)) {
        (Some(FaceSurface::Plane { .. }), Some(FaceSurface::Cylinder { origin, axis, radius })) => (0, origin, axis, radius),
        (Some(FaceSurface::Cylinder { origin, axis, radius }), Some(FaceSurface::Plane { .. })) => (1, origin, axis, radius),
        _ => return Vec::new(),
    };
    let (bar, plate) = (parts[on[1 - flat].0].1, parts[on[flat].0].1);
    let n = on[flat].2;
    let (o, a) = ([origin.x, origin.y, origin.z], [axis.vec().x, axis.vec().y, axis.vec().z]);
    let height = dot(vsub(o, pair[flat]), n);
    // the bar lies along the face, touching it
    if dot(a, n).abs() >= 1e-6 || radius <= 1e-6 || (sides.is_none() && (height - radius).abs() > TOUCH) {
        return Vec::new();
    }
    let foot = vsub(o, vscale(n, height));
    let dip = match face {
        FilletFace::Concave { depth } => depth,
        _ => 0.0,
    };
    // a throat's legs at the end's right angle
    let [on_flat, on_end] = match size {
        FilletSize::Legs(legs) => [legs[flat], legs[1 - flat]],
        FilletSize::Throat(t) => [(t + dip) * std::f64::consts::SQRT_2; 2],
    };
    // the bar's ends: as far as its round face reaches along the axis
    let round = on[1 - flat].1 as u32;
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for (faces, points) in bar.edge_faces_and_points() {
        if faces.contains(&round) {
            for p in points {
                let t = dot(vsub([p.x, p.y, p.z], foot), a);
                (lo, hi) = (lo.min(t), hi.max(t));
            }
        }
    }
    let mut beads = Vec::new();
    for (t, way) in [(lo, -1.0), (hi, 1.0)] {
        if !t.is_finite() {
            continue;
        }
        let root = vadd(foot, vscale(a, t));
        let x = vscale(a, way);
        // the end: a flat face square to the axis, up from the face under the leg on it
        let up = vadd(root, vscale(n, on_end.min(radius).min(radius + height)));
        let end_is_flat = bar
            .face_within(up.into(), TOUCH)
            .ok()
            .flatten()
            .is_some_and(|f| bar.face_plane_normal(f).ok().flatten().is_some_and(|m| dot(m.value, x) > 1.0 - 1e-6));
        let on_plate = |q: [f64; 3]| plate.face_within(q.into(), TOUCH).ok().flatten().is_some();
        // as wide as the side beads reach out: the bar's width and the leg on the face each side
        let wide = sides.map_or(radius + on_flat, |[toe, _]| toe.x.abs());
        let reaches = [vscale(x, on_flat * 0.98), vadd(vscale(x, on_flat * 0.98), vscale(cross(n, a), wide))];
        if !end_is_flat || !reaches.iter().all(|&d| on_plate(vadd(root, d))) {
            continue;
        }
        let Some(region) = straight_section(Vec2::new(0.0, 0.0), [Vec2::new(on_flat, 0.0), Vec2::new(0.0, on_end)], face, None) else { continue };
        let frame = Plane { origin: Vec3::from(root), x: Vec3::from(x), y: Vec3::from(n) };
        // (wider than it ends up, so the outline alone sets its width: no edges in common)
        let Ok(bead) = extrude_planar_regions(&frame, &[region], -wide - on_flat, wide + on_flat) else { continue };
        // kept inside the side beads' outline seen along the axis, so the three meet with hips
        // and nothing stands above their faces past the end (pg2-1: a 30 mm wall in the air
        // beyond the end disc): from the toes on the face (±wide) to the toes up the bar's side
        // (shortcut: straight sides, exact for a flat face; a convex or concave face leaves the
        // hips a little low or proud, fit its arc here if that shows)
        let of_rod = || {
            let top = on_end.min(2.0 * radius);
            (top, (radius * radius - (top - radius).det_powi(2)).max(0.0).sqrt())
        };
        let (top, half) = sides.map_or_else(of_rod, |[_, toe]| (toe.y, toe.x.abs()));
        if top <= 1e-6 {
            continue;
        }
        // the line from toe to toe each side, run on a little below the face and above the end
        // leg's toe (no face or edge in common with the bead)
        let side_at = |v: f64| (wide - (wide - half) * v / top).max(1e-3);
        let (low, high) = (-0.1 * top, 1.1 * top.max(on_end));
        let outline = Loop2::polygon(&[
            Vec2::new(-side_at(low), low),
            Vec2::new(side_at(low), low),
            Vec2::new(side_at(high), high),
            Vec2::new(-side_at(high), high),
        ]);
        let view = Plane { origin: Vec3::from(root), x: Vec3::from(cross(n, a)), y: Vec3::from(n) };
        let clip = extrude_planar_regions(&view, &[Region2 { outer: outline, holes: Vec::new() }], -2.0 * on_flat, 2.0 * on_flat);
        if let Some(Ok(Some(kept))) = clip.ok().map(|clip| solidcraft_kernel::boolean(&bead, &clip, BoolOp::Intersect)) {
            beads.push(kept);
        }
    }
    beads
}

/// Whether a fillet all around its joints takes the corner behind the standing part as well:
/// every joint picked has one ([`far_pick`]), none of them is picked already (a web picked on
/// both sides, a block picked all the way round), and none lies inside a part (behind a tube's
/// wall, where a weld round the outside does not go).
fn far_side_is_free(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    let Ok(line) = picked(s, "line", parts) else { return false };
    let (picks, _) = fillet_joints(&line, parts);
    // a joint by the two faces it lies between
    let key = |pick: &FilletPick| {
        joint_faces(pick, parts).map(|(_, on)| {
            let mut key = [(on[0].0, on[0].1), (on[1].0, on[1].1)];
            key.sort_unstable();
            key
        })
    };
    let named: Vec<[(usize, usize); 2]> = picks.iter().filter_map(&key).collect();
    // (the other side asked for runs all around by itself: the arrow side is not wanted with it)
    let by_itself = s.side == "other" && has_inside(&picks, parts);
    !picks.is_empty()
        && !by_itself
        && picks.iter().all(|pick| {
            let Some(far) = behind_standing(pick, parts) else { return false };
            let Some((pair, on)) = joint_faces(&far, parts) else { return false };
            // in the open: neither of its faces looks at its own part again
            let open = (0..2).all(|i| {
                let (part, _, n) = on[i];
                let seen = parts[part].1.face_hits_by_ray(vadd(pair[i], vscale(n, 0.01)), n);
                seen.is_ok_and(|hits| !hits.iter().any(|hit| hit.distance > 0.01))
            });
            // (behind a round bar lying on a plate the joint is between the same two faces)
            let picked_already = key(&far).is_none_or(|far| key(pick) != Some(far) && named.contains(&far));
            open && !picked_already
        })
}

/// A quick stand-in for a weld whose exact build takes seconds, for the Weld panel to show while
/// that build runs (#24180 W6, Q4): all around a part's foot, a straight bead or ring on each joint
/// round it, the corners not wrapped; a pass layout, the weld as one bead; a resistance spot, a
/// disc a spot ([`spot_stand_in`]); a resistance seam on a curved sheet, one band a piece of its
/// path ([`seam_stand_in`]). `None` where the weld is not one of these, or no stand-in builds.
pub fn stand_in(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Vec<Body>> {
    let _span = solidcraft_profile::span("weld", "stand_in");
    if wants_passes(s) && s.passes.iter().sum::<u32>() > 1 {
        let mut one = s.clone();
        one.passes.clear();
        return build_weld(&one, parts).ok().map(|built| built.bodies);
    }
    if s.weld_type == "spot" {
        return spot_stand_in(s, parts);
    }
    if s.weld_type == "seam" {
        return seam_stand_in(s, parts);
    }
    if s.weld_type != "fillet" || !s.all_around || fillet_runs_closed(s, parts) {
        return None;
    }
    let (size, face) = (fillet_size(s).ok()?, fillet_face(s));
    let beads: Vec<Body> = around_picks(s, parts)?.iter().filter_map(|pick| quick_fillet(pick, parts, size, face, None)).collect();
    (!beads.is_empty()).then_some(beads)
}

/// A resistance spot weld's stand-in: at each spot's place, its mark on the top sheet
/// ([`spot_mark`], a disc of its diameter on the face along its normal), no zones, no lower marks.
fn spot_stand_in(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Vec<Body>> {
    let _span = solidcraft_profile::span("weld", "spot_stand_in");
    if !matches!(heat(s), Ok(Heat::Resistance)) {
        return None;
    }
    let (_, top, places) = spot_places(s, parts).ok()?;
    let d = size(s, "d").ok()?;
    // the spots left out are not shown (pg2-4)
    let skipped = left_out(s);
    places.iter().zip(1u32..).filter(|(_, n)| !skipped.contains(n)).map(|(&(face, at), _)| spot_mark(parts[top].1, face, at, d).ok()).collect()
}

/// A resistance seam weld's stand-in on a curved top sheet (a flat one builds in well under the
/// stand-in's time): along each straight piece of its path, one band of its width and the marks'
/// height laid on the face, no zones, no lower marks; none where a piece runs round the curve.
/// shortcut: clicks on the face only (no edge picked), no From/To or intermittent lengths, a
/// one-click path along the face's nearest straight edge without the part under it, straight runs
/// along the face only; until the stand-in is wanted there.
fn seam_stand_in(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Vec<Body>> {
    let _span = solidcraft_profile::span("weld", "seam_stand_in");
    if !matches!(heat(s), Ok(Heat::Resistance)) || s.extent.is_some() || s.spans.is_some() {
        return None;
    }
    let line = picked(s, "line", parts).ok()?;
    let lead = line.first().copied()?;
    let sheet = parts[lead.part].1;
    let face = lead.index;
    if lead.edge || sheet.planar_face(face).is_some() {
        return None;
    }
    let w = size(s, "w").ok()?;
    let path_span = solidcraft_profile::span("weld", "seam_stand_in_path");
    let own: Vec<[f64; 3]> = line.iter().filter(|p| p.part == lead.part && !p.edge && p.index == face).filter_map(|p| at(p).ok()).collect();
    let path = if own.len() >= 2 {
        own
    } else {
        let (from, to) = seam_path(sheet, face, at(&lead).ok()?, None, None, w)?;
        vec![from, to]
    };
    drop(path_span);
    path.windows(2).map(|leg| seam_band(sheet, face, [leg[0], leg[1]], w)).collect()
}

/// How far a seam stand-in's straight band may stand off its face along its path (mm): the
/// 0.01 mm weld shapes are held to (12 Dec 2026).
const STAND_IN_SAG: f64 = 0.01;

/// One band of a seam's stand-in: on face `face` of `sheet` from `a` to `b`, `w` wide and
/// [`MARK_HEIGHT`] high, a straight box on the face (no facets); `None` where the face is not
/// found under it or sags under it more than [`STAND_IN_SAG`] (the path runs round the curve).
fn seam_band(sheet: &Body, face: usize, [a, b]: [[f64; 3]; 2], w: f64) -> Option<Body> {
    let _span = solidcraft_profile::span("weld", "seam_stand_in_rays");
    let n = sheet.face_normal_at(face, a.into()).ok()??;
    let length = dot(vsub(b, a), vsub(b, a)).sqrt();
    let along = vunit(vsub(b, a))?;
    let up = vunit(vsub([n.x, n.y, n.z], vscale(along, dot([n.x, n.y, n.z], along))))?;
    // the face under the point `t` along the chord, as (t, its height over the chord)
    let foot_at = |t: f64| -> Option<Vec2> {
        // from above the face, a piece's length up (past any bulge of the face over the chord)
        let from = vadd(vadd(a, vscale(along, t)), vscale(up, length + w));
        let hits = sheet.face_hits_by_ray(from, vscale(up, -1.0)).ok()?;
        let hit = hits.iter().filter(|h| h.face == face).min_by(|x, y| x.distance.total_cmp(&y.distance))?;
        Some(Vec2::new(t, dot(vsub(hit.point, a), up)))
    };
    // a face that sags under the chord would need its band in facets: none, the exact build shows it
    let (first, middle, last) = (foot_at(0.0)?, foot_at(length / 2.0)?, foot_at(length)?);
    if (middle - (first + last) / 2.0).y.abs() > STAND_IN_SAG {
        return None;
    }
    // the band's side (foot along, then its top back: counter-clockwise), swept `w` across
    let corners = [first, last, Vec2::new(last.x, last.y + MARK_HEIGHT), Vec2::new(first.x, first.y + MARK_HEIGHT)];
    let region = Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() };
    let frame = Plane { origin: Vec3::from(a), x: Vec3::from(along), y: Vec3::from(up) };
    extrude_planar_regions(&frame, &[region], -w / 2.0, w / 2.0).ok()
}

/// Whether a fillet's run is closed: every joint its picks name is a ring ([`ring_joint`]: round
/// a stud, a rod or a tube standing on a flat face, a pin in a hole's mouth). Such a weld is all
/// around by itself, with no ends to shape and no other side. False for any other weld.
pub fn fillet_runs_closed(settings: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    if settings.weld_type != "fillet" {
        return false;
    }
    let Ok(line) = picked(settings, "line", parts) else { return false };
    // No ring has a straight edge: with one picked, the parts need not be asked about every pick
    // (1.6 s for six picks on an 18-tube frame).
    let straight = |p: &Picked| {
        p.edge && parts.get(p.part).and_then(|(_, body)| body.edge_curve(p.index)).is_some_and(|c| matches!(c.kind(), EdgeCurveKind::Line))
    };
    if line.iter().any(straight) {
        return false;
    }
    // Every joint has to be a ring: one edge alone mostly says no already, and the others need not
    // be asked about (on a post picked edge by edge they were two thirds of the wait for its beads).
    if line.len() > 1
        && let Some(edge) = line.iter().position(|p| p.edge)
        && fillet_joints(&line[edge..=edge], parts).0.iter().any(|pick| !closed_joint(pick, parts))
    {
        return false;
    }
    let (picks, _) = fillet_joints(&line, parts);
    if !picks.is_empty() && picks.iter().all(|pick| closed_joint(pick, parts)) {
        return true;
    }
    // (a boss whose foot edge is rounded or chamfered, B45-U4)
    edge_break::sharp(settings, parts, false).is_some_and(|sharp| fillet_runs_closed(&sharp.asked, &sharp.parts(parts)))
}

/// Whether every joint a fillet's picks name is a round part standing square over a flat face with a gap
/// all the way round its foot (a tube 0.5 mm off its plate), or runs round once its gap is closed (a rod
/// loose in its hole, a tube tilted on its plate: [`carried::rings`]): no ends and no corners, as one
/// that touches ([`fillet_runs_closed`]), so the Weld panel offers neither.
pub fn fillet_rings_a_gap(settings: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    if settings.weld_type != "fillet" {
        return false;
    }
    let Ok(line) = picked(settings, "line", parts) else { return false };
    let picks = fillet_joints(&line, parts).0;
    !picks.is_empty() && picks.iter().all(|pick| joint_faces(pick, parts).is_some_and(|(pair, on)| ring_over_gap(pair, on, parts)))
}

/// [`ring_joint`]'s question where the round part's foot stands off the flat face.
fn ring_over_gap(pair: [[f64; 3]; 2], on: [(usize, usize, [f64; 3]); 2], parts: &[(&str, &Body)]) -> bool {
    let surface = |i: usize| face_surface(parts[on[i].0].1, on[i].1);
    let (flat, origin, axis, radius) = match (surface(0), surface(1)) {
        (Some(FaceSurface::Plane { .. }), Some(FaceSurface::Cylinder { origin, axis, radius })) => (0, origin, axis, radius),
        (Some(FaceSurface::Cylinder { origin, axis, radius }), Some(FaceSurface::Plane { .. })) => (1, origin, axis, radius),
        _ => return false,
    };
    let (round, n) = (1 - flat, on[flat].2);
    let (o, a) = ([origin.x, origin.y, origin.z], [axis.vec().x, axis.vec().y, axis.vec().z]);
    if dot(a, n).abs() < 1.0 - 1e-6 {
        return false;
    }
    let body = parts[on[round].0].1;
    let height = |p: [f64; 3]| dot(vsub(p, pair[flat]), n);
    let edges = body.edge_faces_and_points().into_iter().filter(|(faces, _)| faces.contains(&(on[round].1 as u32)));
    let foot = edges.flat_map(|(_, points)| points).map(|p| height(arr(p))).fold(f64::INFINITY, f64::min);
    if !(foot > TOUCH && foot <= DEFAULT_REACH_MM) {
        return false;
    }
    let Some(y) = vunit(cross(n, [1.0, 0.0, 0.0])).or_else(|| vunit(cross(n, [0.0, 1.0, 0.0]))) else { return false };
    let z = cross(n, y);
    let ring = |h: f64| ring_feet(vadd(o, vscale(a, (h - height(o)) / dot(a, n))), radius, y, z).map(|(p, _)| p);
    all_touch(body, &ring(foot + 2.0 * TOUCH)) && all_touch(parts[on[flat].0].1, &ring(0.0))
}

/// Whether the edges a fillet's picks name close a loop by themselves (a tangent chain picked all
/// the way round a part, W127): every end of each meets an end of another, or its own other end.
/// False for a weld with a pick that is no edge, or with edges of more than one part.
pub fn fillet_picks_closed(settings: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    if settings.weld_type != "fillet" {
        return false;
    }
    let Ok(line) = picked(settings, "line", parts) else { return false };
    let Some(first) = line.first() else { return false };
    if line.iter().any(|p| !p.edge || p.part != first.part) {
        return false;
    }
    let body = parts[first.part].1;
    let edges: std::collections::BTreeSet<usize> = line.iter().map(|p| p.index).collect();
    let mut ends = Vec::new();
    for edge in edges {
        let Some(curve) = body.edge_curve(edge) else { return false };
        for t in curve.interval() {
            let Some(p) = curve.point(t) else { return false };
            ends.push([p.x, p.y, p.z]);
        }
    }
    ends.iter().all(|&p| ends.iter().filter(|&&q| run_length([p, q]) <= TOUCH).count() > 1)
}

/// Whether `edges` of `body`, each once, close a loop by themselves: every end of each meets an end
/// of another, or its own other end.
fn edges_close(body: &Body, edges: impl IntoIterator<Item = usize>) -> bool {
    edges_close_over(body, edges, TOUCH)
}

/// [`edges_close`] over openings up to `over` wide between ends on one circle: not from a tube's outer rim to its inner one.
fn edges_close_over(body: &Body, edges: impl IntoIterator<Item = usize>, over: f64) -> bool {
    let mut ends = Vec::new();
    for edge in edges {
        let Some(curve) = body.edge_curve(edge) else { return false };
        let circle = (over > TOUCH).then(|| solidcraft_kernel::edge_circle(body, edge)).flatten().map(|c| (arr(c.center), c.radius));
        for t in curve.interval() {
            let Some(p) = curve.point(t) else { return false };
            ends.push(([p.x, p.y, p.z], circle));
        }
    }
    let on_one = |(a, r): ([f64; 3], f64), (b, s): ([f64; 3], f64)| run_length([a, b]) <= TOUCH && (r - s).abs() <= TOUCH;
    let joins = |(p, c): ([f64; 3], Option<([f64; 3], f64)>), (q, d): ([f64; 3], Option<([f64; 3], f64)>)| {
        let off = run_length([p, q]);
        off <= TOUCH || (off <= over && c.zip(d).is_some_and(|(c, d)| on_one(c, d)))
    };
    ends.iter().all(|&p| ends.iter().filter(|&&q| joins(p, q)).count() > 1)
}

/// Whether All around gives a fillet of `s` nothing past the joint picked (W116), so the Weld panel
/// does not offer it: its run is not closed, no loop runs round the standing part's foot, nor has
/// the joint an other side or another side of the foot with a corner. False where that is not read
/// quickly (a joint the curved builder takes).
pub fn no_way_around(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    if s.weld_type != "fillet" || s.path.is_some() || curved::by_picks(s, parts) {
        return false;
    }
    let s = &WeldSettings { all_around: false, ..s.clone() };
    if let Some(sharp) = edge_break::sharp(s, parts, true) {
        return no_way_around(&sharp.asked, &sharp.parts(parts));
    }
    if surfaces::no_ends(s, parts) {
        return true;
    }
    // (a folded part's open corner is one straight seam, though it has an inside and an outside)
    if picked(s, "line", parts).is_ok_and(|line| folded::names_corners(&line, parts)) {
        return true;
    }
    // (most joints have an other side: the foot is not walked for them)
    if no_other_side(s, parts).is_none() || fillet_runs_closed(s, parts) || fillet_picks_closed(s, parts) || around_picks(s, parts).is_some() {
        return false;
    }
    if no_other_side(s, parts).is_none() {
        return ends_bare(s, parts);
    }
    let Ok(line) = picked(s, "line", parts) else { return false };
    let more = |pick: &FilletPick| foot_sides(pick, parts, TOUCH).is_some_and(|sides| sides.iter().flatten().count() > 1);
    !fillet_joints(&line, parts).0.iter().any(more)
}

/// Why a weld of `settings` has no other side on `parts`: the Weld panel leaves Other side and
/// Both out where there is one (pg2 W2, W116). `None` where it has one, where its picks name no joint yet (the
/// preview says why), or for a type whose side the parts do not decide. A fillet's other side is
/// the corner behind the standing part ([`far_pick`], or a T of sheets' second corner at the
/// edge); all around or closed round its joint, the inside of a tube or a box section
/// ([`has_inside`]). An edge weld's is the plates' far ends behind the joint: none for a tab in a
/// slot (capped on top), for a weld all around the plates (every end is welded already), or
/// where a plate has no flat far end.
pub fn no_other_side(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<&'static str> {
    if let Some(told) = surfaces::stands(s, parts) {
        return told;
    }
    if let Some(told) = asked_whole(s, parts, no_other_side) {
        return told;
    }
    match s.weld_type.as_str() {
        "fillet" => {
            // (a ring lying on a flat face has an inside and an outside; a bar sawn off against a round one
            // the inside of a tube alone)
            if let Ok(line) = picked_as_saved(s, "line", parts) {
                if lying_ring::found(&line, parts).is_some() {
                    return None;
                }
                if let Some(told) = sawn::no_other_side(&line, parts) {
                    return told;
                }
                // (a rolled part lapped over itself: the sheet's other end, W683)
                if round_lap::two_ends(&line, parts) {
                    return None;
                }
            }
            // (a rounded foot edge has the side behind it a sharp one has, B45-U2)
            if let Some(sharp) = edge_break::sharp(s, parts, true) {
                return no_other_side(&sharp.asked, &sharp.parts(parts));
            }
            // (round a part in an opening: the opening's far face, B17-3)
            if let Some(why) = through::no_other_side(s, parts) {
                return why;
            }
            if let Some(ends) = open_corner::by_outer_picks(s, parts) {
                return no_other_side(&ends, parts);
            }
            // (a tube standing off its plate has the inside it has when it touches, a plate loose on a bar
            // both its faces)
            let both = WeldSettings { both_sides: true, ..s.clone() };
            let closed = carried::closed_up(&both, parts).and_then(std::result::Result::ok);
            let now = closed.as_ref().map(|c| (&c.asked, c.parts(parts)));
            let (s, parts) = now.as_ref().map_or((s, parts), |(asked, now)| (*asked, now.as_slice()));
            let line = picked(s, "line", parts).ok()?;
            // (a folded part's open corner: the inside, and the outside between the walls' ends)
            if folded_far(s, parts).is_some() {
                return None;
            }
            let (picks, _) = fillet_joints(&line, parts);
            if picks.is_empty() {
                // (two walls of one part, their corner notched away wider than that: one bead in the corner
                // of their planes)
                return planes_fillet(s, parts).map(|_| NO_FAR_CORNER);
            }
            let closed = picks.iter().all(|p| closed_joint(p, parts));
            let around = if s.all_around && !closed { around_picks(s, parts) } else { None };
            // (all around a web or a bar that gets a bead a side: both sides are welded already)
            if closed || s.all_around {
                // (round walls that make a box together: outside and inside that box, B32-U5)
                // (an inside not built yet is still a side: it stays offered, and the bead tells it, W476)
                let joints = around.unwrap_or(picks);
                let sides = has_inside(&joints, parts) || hollow_foot(&joints, parts);
                return (!sides).then_some(NO_INSIDE);
            }
            // (the kernel's own other side: the second corner at a T of sheets' edge)
            let part = named(&[&line]).first().map(|&i| parts[i].1);
            let second_corner = |q: [f64; 3]| {
                part.and_then(|body| Some((body, *solidcraft_kernel::bead::edges_at(body, &[q]).ok()?.first()?)))
                    .is_some_and(|(body, edge)| solidcraft_kernel::bead::corners(body, edge).is_ok_and(|c| c.len() > 1))
            };
            let behind = |pick: &FilletPick| far_pick(pick, parts).is_some() || matches!(*pick, FilletPick::Edge(q) if second_corner(q));
            // (a joint between two faces without one is left out, [`with_far_corner`])
            let offered = picks.iter().any(behind) && picks.iter().all(|p| matches!(p, FilletPick::Faces(_)) || behind(p));
            (!offered && open_corner::across_a_gap(s, parts).is_none()).then_some(NO_FAR_CORNER)
        }
        "butt" if crate::weld::FLARE_GROOVES.contains(&s.groove.as_str()) => {
            let far = WeldSettings { side: "other".into(), both_sides: false, all_around: false, ..s.clone() };
            matches!(flare(&far, parts), Err(WeldBuildRefusal::Flare(FlareRefusal::NoOther))).then_some(NO_FAR_ROUND)
        }
        "edge" => {
            let tops: Vec<Picked> = picked(s, "line", parts).ok()?.into_iter().chain(picked(s, "area", parts).ok()?).collect();
            if !slots::slots_of(parts, &tops, slot_of).0.is_empty() {
                return Some(NO_SLOT_BACK);
            }
            let (pair, joints, _) = joints_between(s, parts, Some(JointKind::Flush), "").ok()?;
            let ends = crate::weld_edge::free_ends(&joints.iter().map(|j| j.path).collect::<Vec<_>>());
            if !joints.is_empty() && ends.iter().all(|e| !e[0] && !e[1]) {
                return Some(NO_BACK_ALL_AROUND);
            }
            joints.iter().find_map(|j| match crate::weld_edge::edge_far_ends(pair, j, s) {
                Err(EdgeRefusal::NoOtherSide { .. }) => Some(NO_FAR_ENDS),
                Err(EdgeRefusal::EndsApart { .. }) => Some(NO_LEVEL_FAR_ENDS),
                _ => None,
            })
        }
        // (a groove cut from one side only keeps its Both, a backing run: [`other_side_closed`])
        "butt" => {
            let groove = picked(s, "groove", parts).ok()?;
            if !slots::slots_of(parts, &groove, round_groove::butt_slot).0.is_empty() {
                return Some(NO_SLOT_GAP_BACK);
            }
            mitre::one_ring(s, parts).then_some(NO_RING_BACK)
        }
        _ => None,
    }
}

/// Whether a butt weld can have the level face alone, no convex, concave or blended one: round a tube about as wide as the
/// round one it stands on (H128).
pub fn butt_face_level_only(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    s.weld_type == "butt" && tube_groove::level_only(s, parts)
}

/// Whether a butt weld's plates are a T whose stem is cut from one face only (a single bevel, a
/// J): its bead lies in that cut whichever side the arrow is on (pg2 W2, 14 Dec), and it has no
/// Both (that is a K, cut from both faces). One plate picked: the other is the part nearest the
/// pick, as [`groove_shape_for`] finds it.
pub fn t_cut_one_face(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    // (a round lying on a plate is no stem: a flare's far side is its other channel)
    if s.weld_type != "butt" || crate::weld::FLARE_GROOVES.contains(&s.groove.as_str()) {
        return false;
    }
    let Ok(groove) = picked(s, "groove", parts) else { return false };
    let near = groove.iter().find_map(|p| p.at);
    let [a, b] = match named(&[&groove])[..] {
        [a, b] => [a, b],
        [a] => {
            let across = near.and_then(|q| {
                (0..parts.len())
                    .filter(|&o| o != a)
                    .map(|o| (nearest_within(parts[o].1, q, NEIGHBOUR_REACH), o))
                    .filter(|(d, _)| *d <= NEIGHBOUR_REACH)
                    .min_by(|x, y| x.0.total_cmp(&y.0))
            });
            let Some((_, b)) = across else { return false };
            [a, b]
        }
        _ => return false,
    };
    // (the through part shows no groove faces)
    let stem = match (read_plate(parts[a].1, parts[b].1), read_plate(parts[b].1, parts[a].1)) {
        (Some(read), None) | (None, Some(read)) => read,
        _ => return false,
    };
    arrow_up(&stem, &stem, near).is_some_and(|up| {
        let [top, _, bottom] = plate_levels(&stem, up);
        top.is_empty() != bottom.is_empty()
    })
}

/// Whether the butt weld `s` is asked on the other side alone of a groove cut from the arrow side
/// only (a single V, bevel, U or J between two plates or tubes, W97): there is no groove there, only the gap at
/// its root. Not a square groove (open both ways), a T cut from one face (its bead lies in the cut whichever
/// side the arrow is on), nor plates whose arrow-side faces are picked.
fn other_side_closed(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    s.weld_type == "butt"
        && s.side == "other"
        && !s.both_sides
        && s.groove != "square"
        && !crate::weld::FLARE_GROOVES.contains(&s.groove.as_str())
        && s.picks.get("area").is_none_or(Vec::is_empty)
        && (matches!(groove_shape_of(s, parts), Some("v" | "bevel" | "u" | "j" | "y" | "hy")) || one_way_round_a_bend(s, parts))
        && !t_cut_one_face(s, parts)
}

/// Whether the butt weld `s` lies between bent sheets in a groove cut from the side clicked only: read
/// across the joint, as it is built (B22-13). A V on the inside of a bend is read as square by its faces'
/// levels, which one flange's direction does not tell for the other.
fn one_way_round_a_bend(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    let Ok(mut groove) = picked(s, "groove", parts) else { return false };
    if let Some((part, index)) = plate_across(&groove, parts) {
        groove.push(Picked { part, index, at: None, edge: false });
    }
    let [a, b] = named(&[&groove])[..] else { return false };
    bent_sides(parts, &groove, [a, b], false).is_some_and(|((oa, fa), (ob, fb))| {
        let (left, right) = (BentPick { part: parts[a].1, faces: &fa, outer: &oa }, BentPick { part: parts[b].1, faces: &fb, outer: &ob });
        bent_one_way([&left, &right]).unwrap_or(false)
    })
}

/// Why a butt weld on the other side alone is refused ([`other_side_closed`]).
const NO_OTHER_GROOVE: WeldBuildRefusal = WeldBuildRefusal::WrongJoint(
    "this V (or bevel, U or J) is open on the other face, so there is nothing to fill from this side. \
     Weld it from the arrow side, or choose Both: that gives the V plus a backing run",
);

/// Why a T cut from one face has no Both ([`t_cut_one_face`]): the Weld panel greys it with this.
pub const NO_BOTH_T: &str = "Both needs the stem cut from both faces (a K): this one is bevelled on one face only.";

/// Why a fillet has no other side: no corner behind its standing part ([`no_other_side`]).
const NO_FAR_CORNER: &str =
    "No other side here: there is no corner behind the standing part for a second bead (it lies on the other part, or runs off it).";
/// Why a fillet between two parts has no other side, and how to weld an outside corner there.
const NO_FAR_CORNER_PICK: &str = "No other side here: there is no corner behind the standing part for a second bead. To weld an outside corner, pick its two faces as a weld of its own.";
/// Why a butt weld round a tab in a slot has no other side ([`no_other_side`]).
const NO_SLOT_GAP_BACK: &str = "No other side here: the weld fills the gap round the tab from its top; weld its underside with a fillet.";
/// Why a butt weld on a mitre's seam that closes on itself has none ([`no_other_side`]).
const NO_RING_BACK: &str = "No other side here: the seam runs all the way round, so both sides are one bead.";
/// Why an edge weld round a tab in a slot has no other side ([`no_other_side`]).
const NO_SLOT_BACK: &str = "No other side here: a tab in a slot is capped on top; weld its underside with a fillet.";
/// Why an edge weld all around the plates has no other side ([`no_other_side`]).
const NO_BACK_ALL_AROUND: &str = "No other side here: the weld runs all around the plates, so every end is welded already.";
/// Why a flare weld has no other side beside a sheet's bend ([`no_other_side`]).
const NO_FAR_ROUND: &str = "No other side here: the part has no round on the far side of the joint.";
/// Why an edge weld has no other side where a plate has no flat far end ([`no_other_side`]).
const NO_FAR_ENDS: &str = "No other side here: the plates have no flat ends behind the joint to weld.";
/// Why an edge weld has no other side where one plate runs on past the other's far end ([`no_other_side`]).
const NO_LEVEL_FAR_ENDS: &str = "No other side here: the plates' far ends do not lie side by side, one plate runs on past the other's.";

/// Whether the joint `pick` names runs closed ([`ring_joint`]).
fn closed_joint(pick: &FilletPick, parts: &[(&str, &Body)]) -> bool {
    joint_faces(pick, parts).is_some_and(|(pair, on)| ring_joint(pair, on, parts).is_some())
}

/// The two points naming a fillet's joint, and for each the part, the face and the face's normal
/// it lies on.
fn joint_faces(pick: &FilletPick, parts: &[(&str, &Body)]) -> Option<([[f64; 3]; 2], [(usize, usize, [f64; 3]); 2])> {
    let pair = match *pick {
        FilletPick::Faces(pair) => pair,
        FilletPick::Edge(q) => corner_as_faces(q, parts)?,
    };
    Some((pair, [face_at(parts, pair[0])?, face_at(parts, pair[1])?]))
}

/// A point of face `face` of `body` at `p` (within `reach` of it) and the face's normal there.
fn on_face(body: &Body, face: usize, p: [f64; 3], reach: f64) -> Option<([f64; 3], [f64; 3])> {
    let v = body.point_lies_on_face(face, p.into(), reach).ok().flatten()?;
    let n = body.face_normal_at(face, v).ok().flatten()?;
    Some(([v.x, v.y, v.z], [n.x, n.y, n.z]))
}

/// The part and the face a point naming a joint lies on, and that face's normal there.
fn face_at(parts: &[(&str, &Body)], p: [f64; 3]) -> Option<(usize, usize, [f64; 3])> {
    let key = p.map(f64::to_bits);
    kept(
        parts,
        |a| a.faces.get(&key).copied(),
        |a, found| {
            a.faces.insert(key, found);
        },
        || face_at_made(parts, p),
    )
}

/// [`face_at`] worked out.
fn face_at_made(parts: &[(&str, &Body)], p: [f64; 3]) -> Option<(usize, usize, [f64; 3])> {
    let _span = solidcraft_profile::span("weld", "face_at");
    let mut best: Option<(f64, (usize, usize, [f64; 3]))> = None;
    for (i, (_, body)) in parts.iter().enumerate() {
        // (a part whose box is clear of the point has no face there: not asked, on a model of
        // many parts the asking was most of a pick's time)
        if body.exact_bounds().is_ok_and(|b| !near_box([b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z], p, 0.1)) {
            continue;
        }
        // the part whose face lies nearest the point, not the first within reach: a rod's face
        // picked a hair above the plate it lies on is the rod's (FJ32)
        if let Some(f) = body.face_within(p.into(), 0.05).ok().flatten()
            && let Some((v, n)) = on_face(body, f, p, 0.1)
        {
            let d = to_segment(p, [v, v]);
            if best.is_none_or(|(b, _)| d < b) {
                best = Some((d, (i, f, n)));
            }
        }
    }
    best.map(|(_, found)| found)
}

/// Whether `p` lies within `reach` of the box from `lo` to `hi`. True for a box that is not
/// finite (an empty body's), so nothing is passed over on its word.
fn near_box(lo: [f64; 3], hi: [f64; 3], p: [f64; 3], reach: f64) -> bool {
    !lo.iter().chain(&hi).all(|v| v.is_finite()) || (0..3).all(|k| p[k] >= lo[k] - reach && p[k] <= hi[k] + reach)
}

fn vadd(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn vsub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn vscale(a: [f64; 3], k: f64) -> [f64; 3] {
    [a[0] * k, a[1] * k, a[2] * k]
}

fn vunit(a: [f64; 3]) -> Option<[f64; 3]> {
    let len = dot(a, a).sqrt();
    (len > 1e-9).then(|| vscale(a, 1.0 / len))
}

/// The two points naming the inside corner at an edge picked at `q`: one on each face of the
/// edge, a little off it. `None` where the edge is not an inside corner of one part.
fn corner_as_faces(q: [f64; 3], parts: &[(&str, &Body)]) -> Option<[[f64; 3]; 2]> {
    let key = q.map(f64::to_bits);
    kept(
        parts,
        |a| a.corners.get(&key).copied(),
        |a, found| {
            a.corners.insert(key, found);
        },
        || corner_as_faces_made(q, parts),
    )
}

/// [`corner_as_faces`] worked out.
fn corner_as_faces_made(q: [f64; 3], parts: &[(&str, &Body)]) -> Option<[[f64; 3]; 2]> {
    let _span = solidcraft_profile::span("weld", "corner_as_faces");
    for (_, body) in parts {
        // (the box round a part's edges: a part clear of the pick has no edge there, and drawing
        // every part's edges was most of an edge pick's time)
        let b = body.outline_bounds();
        if !near_box([b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z], q, 0.5) {
            continue;
        }
        let adjacency = body.edge_faces_and_points();
        let near = adjacency
            .iter()
            .filter(|(fs, pts)| fs.len() == 2 && pts.len() >= 2)
            .map(|(fs, pts)| {
                let d = pts.windows(2).map(|w| to_segment(q, [[w[0].x, w[0].y, w[0].z], [w[1].x, w[1].y, w[1].z]])).fold(f64::INFINITY, f64::min);
                (d, fs)
            })
            .min_by(|x, y| x.0.total_cmp(&y.0));
        let Some((d, fs)) = near else { continue };
        // (an edge's point is read off its display polyline: a little off a curved edge)
        if d > 0.5 {
            continue;
        }
        let (f, g) = (fs[0] as usize, fs[1] as usize);
        let (Some((_, nf)), Some((_, ng))) = (on_face(body, f, q, 0.05), on_face(body, g, q, 0.05)) else { continue };
        // an inside corner: each face runs on from the edge the way the other one looks
        // (stepped along each face itself, so a corner far from square is found as well)
        let (Some(along_f), Some(along_g)) = (vunit(vsub(ng, vscale(nf, dot(nf, ng)))), vunit(vsub(nf, vscale(ng, dot(nf, ng))))) else { continue };
        // (most edges are outside corners: the first face says so, the second is not asked)
        if let Some((a, _)) = on_face(body, f, vadd(q, vscale(along_f, OFF_JOINT)), 0.05)
            && let Some((b, _)) = on_face(body, g, vadd(q, vscale(along_g, OFF_JOINT)), 0.05)
        {
            return Some([a, b]);
        }
    }
    None
}

/// The same joint on the far side of the standing part: for the two points naming a joint (one
/// on each of its faces), the two points naming the corner behind the standing part. That part
/// is the one a line into it from its face comes out of at a face that stands on the other
/// part's face as well (a web on a plate, a plate lapped over another). `None` where there is
/// no such corner.
fn far_side(pair: [[f64; 3]; 2], parts: &[(&str, &Body)]) -> Option<[[f64; 3]; 2]> {
    let _span = solidcraft_profile::span("weld", "far_side");
    let on = [face_at(parts, pair[0])?, face_at(parts, pair[1])?];
    // a round bar lying along a flat face: the joint on the bar's other side
    if let Some(far) = bar_other_side(pair, on, parts) {
        return Some(far);
    }
    // a tube or a half-round bar lying on its foot: across that foot (B19-16)
    if let Some(far) = through_foot::behind(pair, on, parts) {
        return Some(far);
    }
    // (through a solid round bar the line comes out on the joint's own two faces again)
    let another = |far: &[[f64; 3]; 2]| (0..2).any(|i| face_at(parts, far[i]).is_none_or(|(part, face, _)| (part, face) != (on[i].0, on[i].1)));
    let square = (0..2).find_map(|wall| {
        let (_, _, n) = on[wall];
        let (base_part, base_face, m) = on[1 - wall];
        let lean = dot(n, m);
        // square to the joint's face, and where that face leans over a flat one along that one as well:
        // close to the joint the square line leaves through the standing part's own foot
        let flat = lean.abs() > 1e-6 && parts[base_part].1.planar_face(base_face).is_some();
        let along = if flat { vunit(vsub(vscale(m, lean), n)) } else { None };
        [Some(vscale(n, -1.0)), along].into_iter().flatten().find_map(|into| corner_behind(pair, on, wall, into, parts).filter(another))
    });
    square.or_else(|| (0..2).find_map(|wall| behind::from_higher(pair, on, wall, parts).filter(another)))
}

/// The corner a line along `into`, from the point of `pair` on the standing part (`wall`), leads to
/// on that part's far side ([`far_side`]).
fn corner_behind(
    pair: [[f64; 3]; 2],
    on: [(usize, usize, [f64; 3]); 2],
    wall: usize,
    into: [f64; 3],
    parts: &[(&str, &Body)],
) -> Option<[[f64; 3]; 2]> {
    let base = 1 - wall;
    let part = on[wall].0;
    let (base_part, base_face, m) = on[base];
    let (body, below) = (parts[part].1, parts[base_part].1);
    let hits = body.face_hits_by_ray(vadd(pair[wall], vscale(into, 0.01)), into).ok()?;
    let hit = hits.iter().find(|h| h.distance > 0.01)?;
    let (h, out) = on_face(body, hit.face, hit.point, 0.05)?;
    // the standing part's other face looks the other way
    if dot(out, into) < 0.3 {
        return None;
    }
    let flat = below.planar_face(base_face).is_some();
    // (out through the foot itself, coped onto a round part and higher up inside the wall: no wall, and the
    // line is tried again from higher up, [`behind::from_higher`], B44-10)
    if !flat && below.face_within(h.into(), TOUCH).ok().flatten().is_some() {
        return None;
    }
    let foot = if flat {
        // down along that face into the corner, then out along the other part's: square down from a
        // point high on a leaning face lies under the part, or far off the corner
        let lean = dot(out, m);
        // (its foot, which lies on the other part, or its top: no corner between the two)
        if lean.abs() > 0.95 {
            return None;
        }
        let (down, away) = (vunit(vsub(vscale(out, lean), m))?, vunit(vsub(out, vscale(m, lean)))?);
        let corner = vsub(h, vscale(down, dot(vsub(h, pair[base]), m) / dot(down, m)));
        vadd(corner, vscale(away, OFF_JOINT))
    } else {
        // off that face, then down onto the other part's face
        let off = vadd(h, vscale(out, OFF_JOINT));
        vsub(off, vscale(m, dot(vsub(off, pair[base]), m)))
    };
    let near = below.face_within(foot.into(), 0.05).ok().flatten().and_then(|f| on_face(below, f, foot, 0.1));
    // (a curved face runs on behind the standing part off its tangent plane: onto that face)
    // (its own skin there, never its rim: behind a thin nozzle's wall lies the hole, and no corner)
    let skin = |f: usize| {
        on_face(below, f, foot, FAR_SNAP).filter(|(v, up)| {
            let by = vsub(*v, foot);
            let over = dot(by, *up);
            dot(*up, m) > 0.3 && dot(by, by) - over * over <= TOUCH * TOUCH
        })
    };
    let curved = || if flat { None } else { skin(base_face).or_else(|| skin(below.face_within(foot.into(), FAR_SNAP).ok().flatten()?)) };
    // (square to the seat where it was clicked, that point can lie under the standing part, where it names
    // that part's own foot: refused with a false size, B44-5)
    let found = near.or_else(curved);
    let under = !flat && found.is_some_and(|(foot, _)| body.face_within(foot.into(), TOUCH).ok().flatten().is_some());
    let (foot, up) = found.filter(|_| !under).or_else(|| {
        let round = !matches!(face_surface(below, base_face), Some(FaceSurface::Cylinder { .. }));
        let walls = !flat && (under || round || body.planar_face(on[wall].1).is_some() && body.planar_face(hit.face).is_some());
        walls.then(|| on_round::behind(body, below, base_face, pair[base], h, out))?
    })?;
    // another part fills that corner (the wall a gusset stands against): a bead there would join it to
    // the other part, neither of them picked for that
    let filled = |foot: [f64; 3], up: [f64; 3]| {
        let inner = vadd(foot, vscale(up, OFF_JOINT / 2.0));
        let holds = |b: &Body| !box_beyond(b, inner, 0.0) && matches!(b.classify_point(inner.into()), Ok(solidcraft_kernel::PointClass::Inside));
        parts.iter().enumerate().any(|(i, (_, b))| i != part && i != base_part && holds(b))
    };
    let (h, foot) = if !filled(foot, up) {
        (h, foot)
    } else if flat {
        free_beside([body, below], hit.face, foot, [out, m], &filled)?
    } else {
        return None;
    };
    let mut far = pair;
    far[wall] = h;
    far[base] = foot;
    Some(far)
}

/// The corner behind a standing part that is filled at `foot` by another part (a rib against a web's back,
/// opposite the click), at another place along it that is free: a point on the standing part's far face
/// `face` and one on the flat face it stands on. `out` and `m` are the two faces' normals. `None` where
/// every place asked is filled.
/// shortcut: straight corners on a flat face; upgrade when a rib inside a tube, opposite the click, is asked for.
fn free_beside(
    [body, below]: [&Body; 2],
    face: usize,
    foot: [f64; 3],
    [out, m]: [[f64; 3]; 2],
    filled: &dyn Fn([f64; 3], [f64; 3]) -> bool,
) -> Option<([f64; 3], [f64; 3])> {
    let lean = dot(out, m);
    let (rise, away) = (vunit(vsub(m, vscale(out, lean)))?, vunit(vsub(out, vscale(m, lean)))?);
    let corner = vsub(foot, vscale(away, OFF_JOINT));
    body.edge_faces_and_points().iter().filter(|(fs, _)| fs.contains(&(face as u32))).find_map(|(_, points)| {
        let (a, b) = (arr(*points.first()?), arr(*points.last()?));
        // (the far face's foot edges, which lie in that corner)
        let along = vunit(cross(out, m))?;
        let off = |p: [f64; 3]| {
            let v = vsub(p, corner);
            let v = vsub(v, vscale(along, dot(v, along)));
            dot(v, v).sqrt()
        };
        if off(a) > TOUCH || off(b) > TOUCH {
            return None;
        }
        std::iter::once(0.5).chain(open_foot::PLACES).find_map(|k| {
            let at = vadd(a, vscale(vsub(b, a), k));
            let (h, _) = on_face(body, face, vadd(at, vscale(rise, OFF_JOINT)), TOUCH)?;
            let foot = vadd(at, vscale(away, OFF_JOINT));
            let seat = below.face_within(foot.into(), TOUCH).ok().flatten()?;
            let (foot, up) = on_face(below, seat, foot, 2.0 * TOUCH)?;
            (!filled(foot, up)).then_some((h, foot))
        })
    })
}

/// Of the joints picked, those with a corner behind the standing part, for the other side; all of
/// them where none has one, which is refused saying so. A single edge's stays: the kernel looks for
/// its second corner.
fn with_far_corner(picks: Vec<FilletPick>, parts: &[(&str, &Body)]) -> Vec<FilletPick> {
    if picks.len() < 2 {
        return picks;
    }
    let bare: Vec<bool> = picks.iter().map(|p| matches!(p, FilletPick::Faces(_)) && far_pick(p, parts).is_none()).collect();
    if bare.iter().all(|b| *b) {
        return picks;
    }
    picks.into_iter().zip(bare).filter(|(_, bare)| !bare).map(|(pick, _)| pick).collect()
}

/// Told where the other side leaves joints out ([`with_far_corner`]).
const SOME_FAR_CORNERS: &str = "Some of the joints picked have no corner behind the standing part (another part stands there, or it runs off): the other side is welded on the rest.";

/// [`SOME_FAR_CORNERS`], where it is so for the picks of `s`.
fn far_corners_told(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<WeldNotice> {
    let picks = fillet_joints(&picked(s, "line", parts).ok()?, parts).0;
    let all = picks.len();
    (with_far_corner(picks, parts).len() < all).then(|| WeldNotice::Curved(SOME_FAR_CORNERS.to_owned()))
}

/// How far off a curved face the point behind the standing part may lie and still be put on it
/// (mm).
const FAR_SNAP: f64 = 2.0;

/// The joint on the other side of a round bar that lies along a flat face (a rod lying on a
/// plate): the two points naming the joint, mirrored in the plane through the bar's axis that
/// stands square on the face. `None` for any other joint, and where the mirrored points lie off
/// the joint's two faces.
fn bar_other_side(pair: [[f64; 3]; 2], on: [(usize, usize, [f64; 3]); 2], parts: &[(&str, &Body)]) -> Option<[[f64; 3]; 2]> {
    let surface = |i: usize| face_surface(parts[on[i].0].1, on[i].1);
    let (flat, origin, axis, radius) = match (surface(0)?, surface(1)?) {
        (FaceSurface::Plane { .. }, FaceSurface::Cylinder { origin, axis, radius }) => (0, origin, axis, radius),
        (FaceSurface::Cylinder { origin, axis, radius }, FaceSurface::Plane { .. }) => (1, origin, axis, radius),
        _ => return None,
    };
    let n = on[flat].2;
    let (o, a) = ([origin.x, origin.y, origin.z], [axis.vec().x, axis.vec().y, axis.vec().z]);
    // the bar lies along the face, touching it (as in [`bar_ends`]): not a sheet's end standing on
    // a curved sheet, whose axis lies far off the end face's plane (pg2 W2: it was mirrored to
    // the sheet's other end)
    if dot(a, n).abs() >= 1e-6 || (dot(vsub(o, pair[flat]), n) - radius).abs() > TOUCH {
        return None;
    }
    let across = vunit(cross(n, a))?;
    let bar = (Vec3::from(o), Vec3::from(a), radius);
    // the flat face right beside the bar, on the side of `q`, level with either click
    let beside = |q: [f64; 3]| {
        pair.iter().find_map(|&level| {
            let [_, past] = cad_geom::about_line::beside_bar(Vec3::from(level), bar, (Vec3::from(q), Vec3::from(n)), 2.0 * MARK_HEIGHT)?;
            Some(on_face(parts[on[flat].0].1, on[flat].1, arr(past), 0.05)?.0)
        })
    };
    let mut far = pair;
    for i in [0, 1] {
        let mirrored = vsub(pair[i], vscale(across, 2.0 * dot(vsub(pair[i], o), across)));
        let (part, face, _) = on[i];
        let body = parts[part].1;
        // (a round face may be made of several pieces: the one the mirrored point lies on)
        let piece = body.face_within(mirrored.into(), 0.05).ok().flatten().unwrap_or(face);
        far[i] = match on_face(body, piece, mirrored, 0.05) {
            Some((at, _)) => at,
            // (one click on a plate for several bars lies further out than the plate goes behind some of them, W919)
            None if i == flat => beside(mirrored)?,
            None => return None,
        };
    }
    Some(far)
}

/// The joints on the other side of `picks` ([`far_pick`]), each once: two pieces of a joint that a notch cuts may have
/// one joint behind them. `None` where one of them has none.
fn far_joints(picks: &[FilletPick], parts: &[(&str, &Body)]) -> Option<Vec<FilletPick>> {
    let mut seen: Vec<[(usize, usize); 2]> = Vec::new();
    let mut out = Vec::new();
    for pick in picks {
        let far = far_pick(pick, parts)?;
        if let Some((_, on)) = joint_faces(&far, parts) {
            let mut key = on.map(|(part, face, _)| (part, face));
            key.sort_unstable();
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
        }
        out.push(far);
    }
    Some(out)
}

/// A fillet's joint on its other side: behind the standing part, else the other corner of two plates that
/// stand edge to edge ([`open_corner`]).
fn far_pick(pick: &FilletPick, parts: &[(&str, &Body)]) -> Option<FilletPick> {
    behind_standing(pick, parts).or_else(|| open_corner::behind(pick, parts))
}

/// A fillet's joint on the far side of the standing part ([`far_side`]).
fn behind_standing(pick: &FilletPick, parts: &[(&str, &Body)]) -> Option<FilletPick> {
    let pair = match *pick {
        FilletPick::Faces(pair) => pair,
        FilletPick::Edge(q) => match corner_as_faces(q, parts) {
            Some(pair) => pair,
            None => return behind::behind_a_bare_edge(q, parts).map(FilletPick::Faces),
        },
    };
    let on = match pair.map(|p| face_at(parts, p)) {
        [Some(a), Some(b)] => [a, b],
        on => return behind::past_the_rim(pair, on, parts).map(FilletPick::Faces),
    };
    if let Some(ring) = ring_joint(pair, on, parts) {
        return behind::ring_behind(&ring, pair, on, parts).map(FilletPick::Faces);
    }
    far_side(pair, parts)
        .or_else(|| far_side(behind::at_the_joint(on, parts)?, parts))
        .or_else(|| pair.into_iter().find_map(|q| behind::behind_a_bare_edge(q, parts)))
        .map(FilletPick::Faces)
}

/// All around a part standing on a flat foot (a web, a block, a rectangular tube on a plate): the
/// joints at every edge of the foot's loop the picked joint lies on, so the bead runs round the
/// part's ends as well. Only the loop the joint is on (not a tube's inside). `None` where the
/// standing part has no flat face lying on the other part's face next to the joint, or an edge
/// of the loop has no joint there (the foot flush with the other part's end).
fn around_foot(pick: &FilletPick, parts: &[(&str, &Body)]) -> Option<Vec<FilletPick>> {
    foot_loop(pick, parts).map(|l| l.picks)
}

/// The loop of a foot's edges all around ([`around_foot`]): the standing part, the other part's
/// face normal `m` (up off it), each edge of the loop (the side face it meets, its points along
/// it) and its joint.
struct FootLoop {
    part: usize,
    m: [f64; 3],
    edges: Vec<(usize, Vec<[f64; 3]>)>,
    picks: Vec<FilletPick>,
    /// The foot has edges that are not in the loop: a tube's round its bore.
    opening: bool,
}

/// The two faces of a joint (`pair`, `on` as [`joint_faces`] has them), the standing part's first:
/// the part whose flat foot beside its face lies nearest the other face. Read off the joint, not off
/// the order of the clicks: a plate clicked first was taken for the standing part, the edge face at
/// its far side for a foot (B11-1).
fn standing_first(pair: [[f64; 3]; 2], on: [(usize, usize, [f64; 3]); 2], parts: &[(&str, &Body)]) -> [usize; 2] {
    if foot_off(pair, on, 1, parts) + TOUCH < foot_off(pair, on, 0, parts) { [1, 0] } else { [0, 1] }
}

/// How far off the other face of a joint (as [`standing_first`] has it) the flat foot beside its face `wall` lies; infinite
/// where none looks down on that face.
fn foot_off(pair: [[f64; 3]; 2], on: [(usize, usize, [f64; 3]); 2], wall: usize, parts: &[(&str, &Body)]) -> f64 {
    let ((part, side, _), (floor, m)) = (on[wall], (pair[1 - wall], on[1 - wall].2));
    let body = parts[part].1;
    let down = |f: u32| f as usize != side && body.face_plane_normal(f as usize).ok().flatten().is_some_and(|n| dot(n.value, m) < -0.999);
    body.edge_faces_and_points()
        .iter()
        .filter(|(fs, _)| fs.contains(&(side as u32)) && fs.iter().any(|&f| down(f)))
        .flat_map(|(_, pts)| pts)
        .map(|p| dot(vsub(arr(*p), floor), m).abs())
        .fold(f64::INFINITY, f64::min)
}

/// [`around_foot`]'s loop, with its edges.
fn foot_loop(pick: &FilletPick, parts: &[(&str, &Body)]) -> Option<FootLoop> {
    let (pair, on) = joint_faces(pick, parts)?;
    for wall in standing_first(pair, on, parts) {
        let (part, side, _) = on[wall];
        let m = on[1 - wall].2;
        let body = parts[part].1;
        let adjacency = body.edge_faces_and_points();
        let down = |f: usize| body.face_plane_normal(f).ok().flatten().is_some_and(|n| dot(n.value, m) < -0.999);
        // the foot: a face next to the picked side, lying face down on the other part's face
        let Some(foot) = adjacency
            .iter()
            .filter(|(fs, _)| fs.contains(&(side as u32)))
            .flat_map(|(fs, _)| fs.iter().map(|&f| f as usize))
            .find(|&f| f != side && down(f))
        else {
            continue;
        };
        // (a bent sheet's end: a face for each leg and each bend; the lines between them are no sides)
        let feet = open_foot::in_one_plane(body, &adjacency, foot as u32);
        let under = |fs: &[u32]| fs.iter().filter(|f| feet.contains(f)).count() == 1;
        // the foot's edges: the side face each meets, its two ends, its middle and its points
        let edges: Vec<(usize, [[f64; 3]; 2], [f64; 3], Vec<[f64; 3]>)> = adjacency
            .iter()
            .filter(|(fs, pts)| fs.len() == 2 && pts.len() >= 2 && under(fs))
            .filter_map(|(fs, pts)| {
                let g = fs.iter().find(|f| !feet.contains(f)).map(|&f| f as usize)?;
                let pts: Vec<[f64; 3]> = pts.iter().map(|v| [v.x, v.y, v.z]).collect();
                let ends = [*pts.first()?, *pts.last()?];
                let mid = if pts.len() == 2 { vscale(vadd(ends[0], ends[1]), 0.5) } else { *pts.get(pts.len() / 2)? };
                Some((g, ends, mid, pts))
            })
            .collect();
        // the loop of the picked side's edge: the edges meeting end to end from it
        let Some(start) = edges.iter().position(|e| e.0 == side) else { continue };
        let mut chain = vec![start];
        let mut i = 0;
        while let Some(&k) = chain.get(i) {
            let ends = edges[k].1;
            for (j, e) in edges.iter().enumerate() {
                let meets = e.1.iter().any(|a| ends.iter().any(|b| dot(vsub(*a, *b), vsub(*a, *b)) < 1e-6));
                if meets && !chain.contains(&j) {
                    chain.push(j);
                }
            }
            i += 1;
        }
        // each edge's joint: a point up its side face, a point out on the other part's face. Every
        // edge of the loop must have one: a foot flush with the other part's end (a web as long as
        // its base) keeps the bead on each side
        let picks: Option<Vec<FilletPick>> = chain.iter().map(|&k| side_joint(parts, part, edges[k].0, edges[k].2, m)).collect();
        // (two edges closing a loop: a D-shaped post's flat side and its arc, both ends shared)
        let same = |a: &[f64; 3], b: &[f64; 3]| dot(vsub(*a, *b), vsub(*a, *b)) < 1e-6;
        let two_closed = matches!(chain[..], [i, j] if edges[i].1.iter().all(|a| edges[j].1.iter().any(|b| same(a, b))));
        if chain.len() >= 3 || two_closed {
            let opening = chain.len() < edges.len();
            let edges: Vec<(usize, Vec<[f64; 3]>)> = chain.iter().map(|&k| (edges[k].0, edges[k].3.clone())).collect();
            return picks.map(|picks| FootLoop { part, m, edges, picks, opening });
        }
    }
    None
}

/// The joint at a foot's edge of part `part`, from the middle `mid` of the edge on its side face
/// `g`, on a floor of normal `m` (up off it): a point up the side face, a point out along the floor
/// on another part. `None` where no other part lies there (the side flush with the other part's
/// edge, or over its rounded edge).
fn side_joint(parts: &[(&str, &Body)], part: usize, g: usize, mid: [f64; 3], m: [f64; 3]) -> Option<FilletPick> {
    let body = parts[part].1;
    let (_, ng) = on_face(body, g, mid, 0.05)?;
    let up = vunit(vsub(m, vscale(ng, dot(m, ng))))?;
    let (a, _) = on_face(body, g, vadd(mid, vscale(up, OFF_JOINT)), 0.05)?;
    // (out along the floor: a wall leaning over it, a tube standing at a slant, has a normal off
    // the floor's plane, and a point off it named no face)
    let b = vadd(mid, vscale(vunit(vsub(ng, vscale(m, dot(ng, m))))?, OFF_JOINT));
    face_at(parts, b).filter(|(other, ..)| *other != part)?;
    Some(FilletPick::Faces([a, b]))
}

/// All around where the foot's loop does not close ([`foot_loop`] has none): every side of the
/// standing part's feet round joint `pick`, each its joint or `None` (no corner there:
/// [`side_joint`]). The sides: the loop of the picked side's foot edge, and the loops of the
/// part's other faces lying face down level with it whose ends come within `reach` of those (walls
/// apart at a notched corner under one lid, WS6). Not the foot's other loops (a tube's inside).
/// `None` where the joint has no foot.
fn foot_sides(pick: &FilletPick, parts: &[(&str, &Body)], reach: f64) -> Option<Vec<Option<FilletPick>>> {
    let (pair, on) = joint_faces(pick, parts)?;
    for wall in [0, 1] {
        let (part, side, _) = on[wall];
        let (m, floor) = (on[1 - wall].2, pair[1 - wall]);
        let body = parts[part].1;
        let edges = open_foot::level_edges(body, m, floor);
        let lines: Vec<(usize, [[f64; 3]; 2])> = edges.iter().map(|e| (e.1, e.2)).collect();
        let Some(start) = edges.iter().position(|e| e.1 == side) else { continue };
        let near = |a: [f64; 3], b: [f64; 3], d: f64| dot(vsub(a, b), vsub(a, b)) <= d * d;
        // the loop of edge k: the edges of its foot meeting end to end from it
        let loop_of = |k: usize| {
            let mut chain = vec![k];
            let mut i = 0;
            while let Some(&c) = chain.get(i) {
                for (j, e) in edges.iter().enumerate() {
                    if e.0 == edges[c].0 && !chain.contains(&j) && e.2.iter().any(|&a| edges[c].2.iter().any(|&b| near(a, b, 1e-3))) {
                        chain.push(j);
                    }
                }
                i += 1;
            }
            chain
        };
        let mut taken = loop_of(start);
        let mut feet = vec![edges[start].0];
        while let Some(j) = (0..edges.len()).find(|&j| {
            !feet.contains(&edges[j].0) && taken.iter().any(|&k| edges[k].2.iter().any(|&a| edges[j].2.iter().any(|&b| near(a, b, reach))))
        }) {
            feet.push(edges[j].0);
            taken.extend(loop_of(j));
        }
        // (not the walls of an opening through the part: the bead stops there)
        taken.retain(|&k| !open_foot::crosses(body, &lines, k));
        // (a side that starts at a rounded corner lying on the floor has a joint too, B19-U4)
        let joint = |k: usize| {
            let (_, side, _, mid, _) = &edges[k];
            open_foot::joint_at(parts, part, &edges[k], m).or_else(|| through_foot::rounded(parts, part, *side, *mid, m))
        };
        return Some(taken.iter().map(|&k| joint(k)).collect());
    }
    None
}

/// A bead swept along a foot's edges, as its passes are swept ([`Section::swept`]): all around
/// the foot ([`around_run`], its corners wrapped) or along an open run of its edges
/// ([`open_run`]). The frame and root where the path starts; the path, the foot's edges moved
/// `OFF_JOINT` out from the root (each straight edge along itself, each rounded corner about its
/// centre, all around each sharp corner turned about the corner's line up the floor's normal, as
/// the kernel wraps the bead); every station's frame and root, where the bead's section must be
/// the one read; and where it is read when not at the start (an open run's start is the bead's
/// end).
struct SweptRun {
    start: PassJoint,
    path: Vec<solidcraft_kernel::PathSeg>,
    stations: Vec<PassJoint>,
    read: Option<PassJoint>,
}

/// A foot's edge as a swept bead's path runs along it: a line, or an arc about `center`.
enum Span {
    Line([f64; 3], [f64; 3]),
    Arc { a: [f64; 3], center: [f64; 3], angle: f64 },
}

/// The spans of a foot's `edges` (each its side face of `body` and its points, walked end to end)
/// on a floor of normal `m`: a line, or an arc about the centre of the circle through its ends and
/// middle; with the way out from the standing part at its start and its end. `None` for an arc
/// that does not turn one way, or one the standing part lies outside of (an inside curve).
fn spans_of<'a>(edges: impl IntoIterator<Item = (usize, &'a [[f64; 3]])>, body: &Body, m: [f64; 3]) -> Option<Vec<(Span, [f64; 3], [f64; 3])>> {
    let flat = |v: [f64; 3]| vsub(v, vscale(m, dot(v, m)));
    let mut spans = Vec::new();
    for (g, pts) in edges {
        let (a, b) = (*pts.first()?, *pts.last()?);
        let mid = *pts.get(pts.len() / 2)?;
        let out_at = |p: [f64; 3]| on_face(body, g, p, 0.05).and_then(|(_, n)| vunit(flat(n)));
        // the circle through a, mid and b in the floor's plane; none for a line
        let (u, w) = (flat(vsub(mid, a)), flat(vsub(b, a)));
        let uxw = cross(u, w);
        let d = 2.0 * dot(uxw, uxw);
        if pts.len() == 2 || d <= 1e-12 * dot(w, w) * dot(w, w) {
            spans.push((Span::Line(a, b), out_at(a)?, out_at(b)?));
            continue;
        }
        let center = vadd(a, vscale(vadd(vscale(cross(uxw, u), dot(w, w)), vscale(cross(w, uxw), dot(u, u))), 1.0 / d));
        let turn = |from: [f64; 3], to: [f64; 3]| {
            let (p, q) = (flat(vsub(from, center)), flat(vsub(to, center)));
            dot(cross(p, q), m).det_atan2(dot(p, q))
        };
        let (half, rest) = (turn(a, mid), turn(mid, b));
        if half * rest <= 0.0 {
            return None;
        }
        let (oa, ob) = (out_at(a)?, out_at(b)?);
        // an outside corner: out from the standing part is away from the centre
        if dot(oa, flat(vsub(a, center))) <= 0.0 {
            return None;
        }
        spans.push((Span::Arc { a, center, angle: half + rest }, oa, ob));
    }
    Some(spans)
}

/// A foot's edges end to end, each from its start to its end: its side face, its points, its joint.
/// `None` where they do not close.
#[allow(clippy::type_complexity)]
fn walked(foot: &FootLoop) -> Option<Vec<(usize, Vec<[f64; 3]>, FilletPick)>> {
    let close = |a: [f64; 3], b: [f64; 3]| dot(vsub(a, b), vsub(a, b)) < 1e-6;
    let mut left: Vec<usize> = (1..foot.edges.len()).collect();
    let mut walk = vec![(foot.edges[0].0, foot.edges[0].1.clone(), foot.picks[0])];
    while !left.is_empty() {
        let end = *walk.last()?.1.last()?;
        let meets = |k: usize| foot.edges[k].1.first().is_some_and(|&p| close(p, end)) || foot.edges[k].1.last().is_some_and(|&p| close(p, end));
        let k = left.iter().position(|&k| meets(k))?;
        let k = left.remove(k);
        let mut pts = foot.edges[k].1.clone();
        if !close(*pts.first()?, end) {
            pts.reverse();
        }
        walk.push((foot.edges[k].0, pts, foot.picks[k]));
    }
    if !close(*walk.last()?.1.last()?, *walk[0].1.first()?) {
        return None;
    }
    Some(walk)
}

/// The run all around weld `s`'s foot ([`SweptRun`]), when `s` is welded all around a foot whose
/// loop is lines and arcs turning one way (outside corners only); `None` otherwise.
fn around_run(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<SweptRun> {
    use solidcraft_kernel::PathSeg;
    if !s.all_around {
        return None;
    }
    let line = picked(s, "line", parts).ok()?;
    let pick = fillet_joints(&line, parts).0.into_iter().next()?;
    let foot = foot_loop(&pick, parts)?;
    let body = parts[foot.part].1;
    let m = foot.m;
    let walk = walked(&foot)?;
    let spans = spans_of(walk.iter().map(|(g, pts, _)| (*g, pts.as_slice())), body, m)?;
    // the travel's turn about m along each arc and at each sharp corner: all one way, and the
    // way out turning with it (an outside corner)
    let c = OFF_JOINT;
    let moved = |p: [f64; 3], o: [f64; 3]| Vec3::from(vadd(p, vscale(o, c)));
    let mut path = Vec::new();
    let mut sense: Option<bool> = None;
    let mut one_way = |turn: f64| turn.abs() < 1e-9 || *sense.get_or_insert(turn > 0.0) == (turn > 0.0);
    for (i, (span, oa, ob)) in spans.iter().enumerate() {
        match *span {
            Span::Line(a, b) => path.push(PathSeg::Line { a: moved(a, *oa), b: moved(b, *ob) }),
            Span::Arc { a, center, angle } => {
                if !one_way(angle) {
                    return None;
                }
                path.push(arc_about(moved(a, *oa), center, m, angle));
            }
        }
        // the sharp corner to the next edge, turned about the corner's line up m
        let (next, on) = (&spans[(i + 1) % spans.len()], *ob);
        let corner = match *span {
            Span::Line(_, b) => b,
            Span::Arc { a, center, angle } => vadd(center, rotate_about_m(vsub(a, center), m, angle)),
        };
        let angle = dot(cross(on, next.1), m).det_atan2(dot(on, next.1));
        if angle.abs() > 1e-6 {
            if !one_way(angle) {
                return None;
            }
            path.push(arc_about(moved(corner, on), corner, m, angle));
        }
    }
    // the path starts half way along the first straight edge, at its joint's root
    let first = spans.iter().position(|(span, ..)| matches!(span, Span::Line(..)))?;
    let joint = |one: &FilletPick| {
        let mut one = *one;
        in_order_of(&pick, &mut one, parts);
        joint_faces(&one, parts).and_then(|(pair, on)| PassJoint::of(pair, on, parts)).filter(|j| j.ring.is_none())
    };
    let start = joint(&walk[first].2)?;
    // (the path's first line is the first straight edge's: the spans in order, corners between)
    let k = path.iter().position(|p| matches!(p, PathSeg::Line { .. }))?;
    let PathSeg::Line { a, b } = path[k] else { return None };
    let root = moved(start.root, spans[first].1);
    // the line split where the root is: from there round the loop and back to it
    let mut run: Vec<PathSeg> = vec![PathSeg::Line { a: root, b }];
    run.extend(path[k + 1..].iter().copied());
    run.extend(path[..k].iter().copied());
    run.push(PathSeg::Line { a, b: root });
    // leaving the section's plane along its normal
    let n = start.frame.normal();
    if dot(vsub([b.x, b.y, b.z], [a.x, a.y, a.z]), [n.x, n.y, n.z]) < 0.0 {
        run = run.iter().rev().map(PathSeg::reversed).collect();
    }
    let stations =
        walk.iter().zip(&spans).filter(|(_, (span, ..))| matches!(span, Span::Line(..))).filter_map(|((_, _, pick), _)| joint(pick)).collect();
    Some(SweptRun { start, path: run, stations, read: None })
}

/// The run of fillet `s`'s bead `bead` along an open run of a foot's edges ([`SweptRun`]): one
/// curved edge, or a chain of edges meeting tangent that is not closed (a side and a rounded
/// corner). The path runs along the picked edges the bead lies on, from one end, `OFF_JOINT` out
/// as [`around_run`]'s; the section is read half way along the first edge, each edge's middle a
/// station. `None` for any other bead (drawn whole).
fn open_run(s: &WeldSettings, parts: &[(&str, &Body)], bead: &Body) -> Option<SweptRun> {
    use solidcraft_kernel::PathSeg;
    // shortcut: square ends on the arrow side, whole; tapered ends need each pass cut to the bead
    // (as a straight weld's are), the other side and lengths their own edges
    if s.all_around || s.both_sides || s.side == "other" || row_of(s, 0.0, false).is_some() || end_shapes(s) != [End::Square; 2] {
        return None;
    }
    let line = picked(s, "line", parts).ok()?;
    let picks = fillet_joints(&line, parts).0;
    let foot = foot_loop(picks.first()?, parts)?;
    let (body, m) = (parts[foot.part].1, foot.m);
    // the standing part's faces picked, and the foot's edges along them the bead lies on (it
    // touches the root half way along)
    let sides: Vec<usize> =
        picks.iter().filter_map(|p| joint_faces(p, parts)).filter_map(|(_, on)| on.iter().find(|o| o.0 == foot.part).map(|o| o.1)).collect();
    let middle = |pts: &[[f64; 3]]| match pts {
        [a, b] => Some(vscale(vadd(*a, *b), 0.5)),
        _ => pts.get(pts.len() / 2).copied(),
    };
    let mut left: Vec<(usize, Vec<[f64; 3]>)> = foot
        .edges
        .iter()
        .filter(|(g, pts)| sides.contains(g) && middle(pts).is_some_and(|q| distance_within(bead, q, OFF_JOINT) <= OFF_JOINT))
        .cloned()
        .collect();
    // walked end to end from an edge with an end no other edge meets (none: a closed loop)
    let close = |a: [f64; 3], b: [f64; 3]| dot(vsub(a, b), vsub(a, b)) < 1e-6;
    let meets = |e: &[[f64; 3]], p: [f64; 3]| e.first().is_some_and(|&q| close(p, q)) || e.last().is_some_and(|&q| close(p, q));
    let (k, flip) = (0..left.len()).find_map(|k| {
        let free = |p: [f64; 3]| !left.iter().enumerate().any(|(j, (_, e))| j != k && meets(e, p));
        let (a, b) = (*left[k].1.first()?, *left[k].1.last()?);
        if free(a) { Some((k, false)) } else { free(b).then_some((k, true)) }
    })?;
    let (g, mut pts) = left.remove(k);
    if flip {
        pts.reverse();
    }
    let mut walk = vec![(g, pts)];
    while !left.is_empty() {
        let end = *walk.last()?.1.last()?;
        let k = left.iter().position(|(_, e)| meets(e, end))?;
        let (g, mut pts) = left.remove(k);
        if !pts.first().is_some_and(|&p| close(p, end)) {
            pts.reverse();
        }
        walk.push((g, pts));
    }
    let spans = spans_of(walk.iter().map(|(g, pts)| (*g, pts.as_slice())), body, m)?;
    // edges meeting tangent: the way out the same where one ends and the next starts
    if spans.windows(2).any(|w| dot(w[0].2, w[1].1) < 1.0 - 1e-9) {
        return None;
    }
    let moved = |p: [f64; 3], o: [f64; 3]| Vec3::from(vadd(p, vscale(o, OFF_JOINT)));
    let mut path: Vec<PathSeg> = spans
        .iter()
        .map(|(span, oa, ob)| match *span {
            Span::Line(a, b) => PathSeg::Line { a: moved(a, *oa), b: moved(b, *ob) },
            Span::Arc { a, center, angle } => arc_about(moved(a, *oa), center, m, angle),
        })
        .collect();
    // the joint at a point of the foot's edge on side face g: its frame as `PassJoint::of` makes
    // it (the side's normal there, the floor's), its root the point
    let joint_at = |g: usize, p: [f64; 3]| -> Option<PassJoint> {
        let (_, n) = on_face(body, g, p, 0.05)?;
        let frame = Plane::new(Vec3::new(0.0, 0.0, 0.0), Vec3::from(vsub(n, m)), Vec3::from(vadd(n, m)))?;
        Some(PassJoint { frame, root: p, ring: None })
    };
    let (first, last) = (walk.first()?, walk.last()?);
    let mut start = joint_at(first.0, *first.1.first()?)?;
    // leaving the start's plane along its normal; else from the other end, the path reversed
    let along = match spans.first()?.0 {
        Span::Line(a, b) => vsub(b, a),
        Span::Arc { a, center, angle } => vscale(cross(m, vsub(a, center)), angle),
    };
    let n = start.frame.normal();
    if dot(along, [n.x, n.y, n.z]) < 0.0 {
        start = joint_at(last.0, *last.1.last()?)?;
        path = path.iter().rev().map(PathSeg::reversed).collect();
    }
    let stations: Vec<PassJoint> = walk.iter().map(|(g, pts)| joint_at(*g, middle(pts)?)).collect::<Option<_>>()?;
    let read = joint_at(first.0, middle(&first.1)?)?;
    Some(SweptRun { start, path, stations, read: Some(read) })
}

impl SweptRun {
    /// Bead `bead`'s section read in `frame` (the start's, or it turned), swept along the path:
    /// read at the start, or inside the run and laid at the start; refused where the bead's
    /// section at a station is not the one read (to the weld's fit tolerance, area and size).
    fn section(&self, bead: &Body, frame: &Plane) -> std::result::Result<Section, PassRefusal> {
        let margin = OFF_JOINT + 0.1;
        let at = |j: &PassJoint, frame: &Plane| Section::swept(bead, frame, Vec3::from(j.root), self.path.clone(), margin);
        let read = self.read.as_ref().unwrap_or(&self.start);
        // (each station in its own frame, made as the one read: their heights and widths compare)
        let (h, w, area) = at(read, &read.frame)?.size()?;
        for station in &self.stations {
            let (sh, sw, sa) = at(station, &station.frame)?.size()?;
            if (sa - area).abs() > 1e-4 * area.abs().max(1e-9) || (sh - h).abs() > 1e-4 || (sw - w).abs() > 1e-4 {
                return Err(PassRefusal::Invalid("a swept bead whose section changes along it"));
            }
        }
        let Some(read) = &self.read else { return at(&self.start, frame) };
        // `frame` turned from the start's frame as it is, the read frame turned alike
        let s = &self.start.frame;
        let arr = |v: Vec3| [v.x, v.y, v.z];
        let turned = |v: Vec3| Vec3::from(vadd(vscale(arr(read.frame.x), dot(arr(v), arr(s.x))), vscale(arr(read.frame.y), dot(arr(v), arr(s.y)))));
        let there = Plane { origin: read.frame.origin, x: turned(frame.x), y: turned(frame.y) };
        Ok(at(read, &there)?.placed(Plane { origin: Vec3::from(self.start.root), x: frame.x, y: frame.y }))
    }
}

/// A path arc from `a` about `center`, turning `angle` about the unit `m` (right hand), written
/// with a positive angle and the axis flipped for a negative one: the kernel reads an arc's
/// tangents from its axis alone, so an arc going the other way would turn back where the next
/// segment starts (FO44: a rounded corner then its side).
fn arc_about(a: Vec3, center: [f64; 3], m: [f64; 3], angle: f64) -> solidcraft_kernel::PathSeg {
    let axis = if angle < 0.0 { vscale(m, -1.0) } else { m };
    solidcraft_kernel::PathSeg::Arc { a, center: Vec3::from(center), axis: Vec3::from(axis), angle: angle.abs() }
}

/// `v` turned by `angle` about the unit `m` (right hand).
fn rotate_about_m(v: [f64; 3], m: [f64; 3], angle: f64) -> [f64; 3] {
    let (s, c) = angle.det_sin_cos();
    vadd(vadd(vscale(v, c), vscale(cross(m, v), s)), vscale(m, dot(m, v) * (1.0 - c)))
}

/// A fillet's joints all around ([`around_foot`] for each joint picked, each joint once), where
/// a pick runs round a foot (every side of it picked too: pg2, built as one bead so its corners
/// wrap, not a prism a side); `None` otherwise.
fn around_picks(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Vec<FilletPick>> {
    around_feet(s, parts).map(|feet| feet.picks)
}

/// The feet a fillet goes all around: its joints ([`around_picks`]), whether one of them has an
/// opening or a side with no corner ([`open_foot`]), and how many such sides.
struct AroundFeet {
    picks: Vec<FilletPick>,
    open: bool,
    flush: usize,
    /// Of the flush sides, those with no room at a corner alone ([`open_foot::Round`]).
    short: Vec<FilletPick>,
}

/// Whether fillet `s` goes all around a bent sheet standing on a flat face (more flat walls than
/// bends): one bead round it whichever wall, bend or foot edge is clicked. The curved bead builder,
/// which a bend's click asked for, left the insides of the bends bare (B8-5).
fn round_a_bent_sheet(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    if s.weld_type != "fillet" || !s.all_around {
        return false;
    }
    let Some(feet) = around_feet(s, parts).filter(|feet| !feet.open) else { return false };
    let flat = |(part, face): (usize, usize)| parts[part].1.planar_face(face).is_some();
    let (mut walls, mut bends) = (0, 0);
    for pick in &feet.picks {
        let Some((pair, on)) = joint_faces(pick, parts) else { return false };
        let [wall, floor] = standing_first(pair, on, parts).map(|i| flat((on[i].0, on[i].1)));
        if !floor {
            return false;
        }
        if wall { walls += 1 } else { bends += 1 }
    }
    bends > 0 && walls > bends
}

/// [`around_picks`], with what the feet leave out.
fn around_feet(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<AroundFeet> {
    let line = picked(s, "line", parts).ok()?;
    let (picks, _) = fillet_joints(&line, parts);
    let key = |pick: &FilletPick| {
        joint_faces(pick, parts).map(|(_, on)| {
            let mut key = [(on[0].0, on[0].1), (on[1].0, on[1].1)];
            key.sort_unstable();
            key
        })
    };
    let mut seen = Vec::new();
    let mut out = Vec::new();
    let mut round = false;
    let (mut open, mut flush, mut short) = (false, 0, Vec::new());
    let reach = fillet_leg(s).unwrap_or(0.0);
    for pick in &picks {
        let foot = open_foot::round(pick, parts, reach);
        round |= foot.is_some();
        let foot = foot.unwrap_or_else(|| open_foot::Round { picks: vec![*pick], bare: None, short: Vec::new() });
        let (joints, bare) = (foot.picks, foot.bare);
        open |= bare.is_some();
        // (once a foot, however many of its sides are picked)
        if joints.iter().any(|joint| !seen.contains(&key(joint))) {
            flush += bare.unwrap_or(0);
            short.extend(foot.short);
        }
        for joint in joints {
            let k = key(&joint);
            if k.is_none() || !seen.contains(&k) {
                seen.push(k);
                out.push(joint);
            }
        }
    }
    // (a side over a groove or a split right across the floor has a joint on each piece of it; the ring is open there)
    let pieces = if round { beside::on_each_piece(parts, &out) } else { Vec::new() };
    for joint in pieces {
        let k = key(&joint);
        if k.is_some() && !seen.contains(&k) {
            seen.push(k);
            out.push(joint);
            open = true;
        }
    }
    if let Some(first) = picks.first() {
        out.iter_mut().chain(&mut short).for_each(|joint| in_order_of(first, joint, parts));
    }
    round.then_some(AroundFeet { picks: out, open, flush, short })
}

/// The bead of each of the joints `short`, sides of a foot the ring round it leaves out ([`AroundFeet`]), that
/// takes the size asked alone, and how many do: up to the notch or the floor's edge that cuts it off, the root
/// of a penetration (s) under it. Whole beads only.
fn beads_alone(s: &WeldSettings, parts: &[(&str, &Body)], short: &[FilletPick]) -> (usize, BuiltWeld) {
    let mut built = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
    if s.blend_toes || s.spans.is_some() || s.extent.is_some() {
        return (0, built);
    }
    let Ok(size) = fillet_size(s) else { return (0, built) };
    let face = fillet_face(s);
    let mut sides = 0;
    for pick in short {
        let bead = quick_fillet(pick, parts, size, face, None).or_else(|| stopped_fillet(pick, parts, size, face));
        let Some(bead) = bead else { continue };
        sides += 1;
        let (beads, told) = match s.size.get("s") {
            Some(&deep) => with_fused_roots(std::slice::from_ref(pick), parts, vec![bead], size, face, deep, false),
            None => (vec![bead], None),
        };
        built.bodies.extend(beads);
        built.notices.extend(told);
    }
    (sides, built)
}

/// The fillet at a straight corner of two flat faces, stopped at each end where a leg would run off its face
/// (the floor's edge at a slant, a notch): at most 8 mm short there ([`pulled_in`]). `None` for any other
/// joint, and for one with an opening on the way.
fn stopped_fillet(pick: &FilletPick, parts: &[(&str, &Body)], size: FilletSize, face: FilletFace) -> Option<Body> {
    let (pair, on) = joint_faces(pick, parts)?;
    if on.iter().any(|&(part, face, _)| parts[part].1.planar_face(face).is_none()) {
        return None;
    }
    let c = corner_with_openings(pair, on, parts, size, face, None, true)?;
    let bodies = [parts[on[0].0].1, parts[on[1].0].1];
    if !direct::held_along(bodies, &c, [direct::BESIDE; 2], [c.from, c.to]) {
        return None;
    }
    c.prisms(&c.region)
}

/// Whether the foot at each joint of the fillet `s` has a corner along two sides at most that do not meet (a
/// web as long as its plate): what All around gives there Both gives already (B10-U5). Not a bent sheet lying
/// on its bends, nor walls or steps that all around goes on along.
fn ends_bare(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    let Ok(line) = picked(s, "line", parts) else { return false };
    let joints = fillet_joints(&line, parts).0;
    let two = |pick: &FilletPick| foot_sides(pick, parts, TOUCH).is_some_and(|sides| sides.iter().flatten().count() <= 2);
    let round = WeldSettings { all_around: true, ..s.clone() };
    !joints.is_empty()
        && joints.iter().all(two)
        && around_picks(s, parts).is_none()
        && !heels::lies_on_one(&joints, parts)
        && steps::around(&round, parts).is_none()
        && !walls::goes_round(&round, parts)
}

/// A fillet's size: the one it is given by (`size_by_leg`: z, else a), the other one when only it
/// is saved; unequal legs where both are given, or one and the other the equal-leg size (z, or a·√2).
pub(crate) fn fillet_size(s: &WeldSettings) -> Result<FilletSize> {
    let (z, a) = (s.size.get("z").map(|&z| FilletSize::Legs([z, z])), s.size.get("a").map(|&a| FilletSize::Throat(a)));
    let equal = s.size.get("z").copied().or(s.size.get("a").map(|a| a * std::f64::consts::SQRT_2));
    Ok(match (s.size.get("z1").copied(), s.size.get("z2").copied(), equal) {
        (Some(z1), Some(z2), _) => FilletSize::Legs([z1, z2]),
        (Some(z1), None, Some(z2)) | (None, Some(z2), Some(z1)) => FilletSize::Legs([z1, z2]),
        _ => {
            let given = if s.size_by_leg { z.or(a) } else { a.or(z) };
            given.ok_or(WeldBuildRefusal::NoSize("a or z"))?
        }
    })
}

/// `s` with its throat and legs `share` of what they are: the size that fits where the one asked does
/// not, unequal legs as unequal as they were.
fn with_size_share(s: &WeldSettings, share: f64) -> WeldSettings {
    let mut fitted = s.clone();
    for key in ["a", "z", "z1", "z2"] {
        if let Some(size) = fitted.size.get_mut(key) {
            *size *= share;
        }
    }
    fitted
}

/// A fillet's face, its height `h` (else [`FACE_HEIGHT`]); the first half's where it has two
/// ([`fillet_faces`]).
fn fillet_face(s: &WeldSettings) -> FilletFace {
    fillet_faces(s).0
}

/// A fillet's face, and its second half's where each half has its own (W23), only when a second
/// half is saved: the first at `h`, the second `face2` (else the first's shape) at `h2` (else the
/// first's height), each [`HALF_FACE_HEIGHT`] when none is saved; `different_halves` alone builds
/// the one arc, its height `h` (else [`FACE_HEIGHT`]).
fn fillet_faces(s: &WeldSettings) -> (FilletFace, Option<FilletFace>) {
    let face_of = |face: &str, h: f64| match face {
        "convex" => FilletFace::Convex { height: h },
        "concave" => FilletFace::Concave { depth: h },
        _ => FilletFace::Flat,
    };
    let h = s.size.get("h").copied();
    if s.different_halves && (s.face2.is_some() || s.size.contains_key("h2")) {
        let h = h.unwrap_or(HALF_FACE_HEIGHT);
        (face_of(&s.face, h), Some(face_of(s.face2.as_deref().unwrap_or(&s.face), s.size.get("h2").copied().unwrap_or(h))))
    } else {
        (face_of(&s.face, h.unwrap_or(FACE_HEIGHT)), None)
    }
}

/// A fillet on a face that ends right beside the joint, where no size at all is laid (B41-7: size 0 was offered).
const NO_LEDGE: WeldBuildRefusal =
    WeldBuildRefusal::WrongJoint("a face of this joint ends right beside it, with no room for a fillet's leg: weld it as a butt or an edge weld");

/// Told where the beads of runs that meet round an outside corner are laid apart (B42-3).
const CORNER_OPEN: &str = "The beads meet at an outside corner that could not be filled: it stays open between them.";
/// Told where a corner between two runs that do not line up is turned at the smaller one's size.
const CORNER_STEP: &str = "At an outside corner the bead has a step up to its larger run: a smooth corner between the two does not build there.";

/// The refusal of a fillet's blended toes where no direct prism or ring builds them.
const BLEND_NOT_BUILT: WeldBuildRefusal = WeldBuildRefusal::NotBuiltYet(
    "blended toes on a fillet along a curved joint or round a bend or corner, with shaped ends or a face on each half, or with no room beside either toe to run out on",
);

/// How many picks of the fillet `s` are of a kind it does not read (a gap face in `groove`, a hole in
/// `hole`: SY26).
fn other_kinds(s: &WeldSettings) -> usize {
    s.picks.iter().filter(|(kind, _)| !["line", "start"].contains(&kind.as_str())).map(|(_, picks)| picks.len()).sum()
}

/// How many picks of the fillet `s` name no joint, those of other kinds among them.
fn unread_picks(s: &WeldSettings, parts: &[(&str, &Body)]) -> usize {
    picked(s, "line", parts).map_or(0, |line| fillet_joints(&line, parts).1) + other_kinds(s)
}

/// One side of a fillet, and the `start` pick its intermittent lengths chose afresh; its lengths
/// `shift` mm on, the other side's row when `second` ([`row_of`]). `around`: the joints all
/// around ([`around_picks`]) in place of the picks, built as one bead so its corners wrap.
fn fillet_side(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    level: Level,
    far: bool,
    around: Option<Vec<FilletPick>>,
    shift: f64,
    second: bool,
) -> Result<(BuiltWeld, Option<WeldPick>)> {
    let mut no_room = 0;
    let (mut built, start) = fillet_side_built(s, parts, level, far, around, shift, second, &mut no_room)?;
    sized::told(s, far, &mut built.notices);
    // (told already where it was built by way of another such call)
    let left_out = WeldNotice::JointsTooNarrow { count: no_room, fits: Some(0.0) };
    if no_room > 0 && !built.notices.contains(&left_out) {
        built.notices.push(left_out);
    }
    Ok((built, start))
}

/// [`fillet_side`], a size cut to what fits told as its share only, and the joints with no room for any size, left out,
/// counted in `no_room`.
#[allow(clippy::too_many_arguments)]
fn fillet_side_built(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    level: Level,
    far: bool,
    around: Option<Vec<FilletPick>>,
    shift: f64,
    second: bool,
    no_room: &mut usize,
) -> Result<(BuiltWeld, Option<WeldPick>)> {
    let _span = solidcraft_profile::span("weld", "fillet_side");
    // intermittent lengths, from the end of the joint the saved start's face touches (T345)
    // a From/To alone: one length at its start (the row's machinery lays it from the saved start)
    let row = row_of(s, shift, second);
    // (a weld built whole has one where its two ends differ: which end is which, W123)
    let [start_shape, last_shape] = end_shapes(s);
    let saved = if row.is_some() || start_shape != last_shape { picked(s, "start", parts)?.into_iter().next() } else { None };
    // its point: where round a ring the row starts (#24180 W10)
    let (start, start_at) = (saved.as_ref().map(|p| (parts[p.part].1, p.index)), saved.and_then(|p| p.at));
    let line = picked(s, "line", parts)?;
    // the joints picked; `as_faces`: an edge where two separate parts meet (a tube's foot on a
    // plate) as the pair of faces meeting there, which is how a joint between parts is named
    // (`skipped`: the picks that name no joint, left out, and the user is told how many)
    let (found, mut skipped) = fillet_joints(&line, parts);
    // picks a fillet does not read are left out and told as well, never dropped unsaid
    skipped += other_kinds(s);
    let wrapped = around.is_some();
    let picks = match around {
        Some(around) => around,
        None if found.is_empty() => return Err(WeldBuildRefusal::Picks("a fillet needs an edge, or the two faces that meet in its corner")),
        // (the joints left out told by [`far_corners_told`])
        None if far => with_far_corner(found, parts),
        None => found,
    };
    let order_span = solidcraft_profile::span("weld", "fillet_side_order");
    let mut order = named(&[&line]);
    // one part named: the parts touching the picks are the ones it is welded to
    // (edges only are looked for below: no nearest part asked of them, item 20)
    if let [first] = order[..]
        && !line.iter().all(|p| p.edge)
    {
        let points: Vec<[f64; 3]> = line.iter().filter_map(|p| p.at).collect();
        let near = (0..parts.len())
            .filter(|&i| i != first)
            .map(|i| (least_within(parts[i].1, &points, NEIGHBOUR_REACH), i))
            .filter(|(d, _)| *d <= NEIGHBOUR_REACH)
            .min_by(|x, y| x.0.total_cmp(&y.0));
        // (none near the clicks: the part the joints named from further off lie on)
        let named_there = || picks.iter().filter_map(|p| joint_faces(p, parts)).flat_map(|(_, on)| on.map(|(part, ..)| part)).find(|&i| i != first);
        if let Some(i) = near.map(|(_, i)| i).or_else(named_there) {
            order.push(i);
        }
    }
    // edges only: the parts touching them are the ones they are welded to (an edge where two
    // separate parts meet names only the part it was clicked on). Looked for at each edge that
    // touches no other part named: two posts on a plate, an edge of each, name no plate
    if line.iter().all(|p| p.edge) {
        // (or buried in it: SY21, a plate made thicker under its web's foot edge)
        let buried = |i: usize, q: [f64; 3]| holds(parts[i].1, q);
        // (a part under the one the edge is buried in is not touched: a web lying on another plate, W525)
        let touches = |i: usize, q: [f64; 3]| {
            let off = distance_within(parts[i].1, q, BELOW_REACH);
            buried(i, q) || off <= TOUCH || (off <= BELOW_REACH && !(0..parts.len()).any(|k| buried(k, q)))
        };
        let alone: Vec<[f64; 3]> = line.iter().filter_map(|p| p.at.filter(|&q| !order.iter().any(|&i| i != p.part && touches(i, q)))).collect();
        let under: Vec<usize> = (0..parts.len()).filter(|i| !order.contains(i) && alone.iter().any(|&q| touches(*i, q))).collect();
        order.extend(under);
        // (or beside it along the edge, past a slit: every part its joints name, B14-5)
        if !wrapped && picks.len() > line.len() {
            for part in picks.iter().filter_map(|p| joint_faces(p, parts)).flat_map(|(_, on)| on.map(|(part, ..)| part)) {
                if !order.contains(&part) {
                    order.push(part);
                }
            }
        }
        // (or standing further off it, up to the widest gap a fillet bridges: the part its joint
        // names, and that gap judged as one between faces picked is, W93)
        if let [first] = order[..] {
            let across = picks.iter().filter_map(|p| joint_faces(p, parts)).flat_map(|(_, on)| on.map(|(part, ..)| part)).find(|&i| i != first);
            let near = |i: &usize| alone.iter().any(|&q| distance_within(parts[*i].1, q, DEFAULT_REACH_MM) <= DEFAULT_REACH_MM);
            order.extend(across.filter(near));
        }
    }
    drop(order_span);
    // (all around a step: every part its joints stand on, B15-8)
    if wrapped {
        for part in picks.iter().filter_map(|p| joint_faces(p, parts)).flat_map(|(_, on)| on.map(|(part, ..)| part)) {
            if !order.contains(&part) {
                order.push(part);
            }
        }
    }
    // (a joint along a rod or a bend with no room for a leg stops none of the others, W893)
    let picks = if wrapped { picks } else { lying::with_room(s, parts, picks, far, no_room)? };
    let one_pick = picks.len() == 1;
    let size = fillet_size(s)?;
    let (face, second_face) = fillet_faces(s);
    // blended toes (ISO 2553:2019 Table 3 No. 4): each toe run out `overlap` over its part, built
    // on the direct prisms and rings only
    // shortcut: the general builder (curved joints, shaped ends, intermittent, all around, a face
    // on each half) has no run-out; upgrade with a run-out face on the kernel's bead
    // (notes/pg-merge-17-blend-toes-plan.md step 3)
    let run_out = s.blend_toes.then(|| s.overlap.unwrap_or(BLEND_OVERLAP));
    // a run closed round its joint (a ring round a stud, a rod or a tube) has no ends to shape, nor
    // one all around (12 Dec: the Weld panel offers it none); a From/To or a length on it has two
    let whole = row.is_none() && (s.all_around || picks.iter().all(|pick| closed_joint(pick, parts)));
    let ends = if whole { [End::Square; 2] } else { end_shapes(s) };
    // all around a foot whose sides lean, whose leg runs onto a rounded edge, or whose toes are
    // blended: its own builder, chosen from the parts before anything is built (W143)
    if wrapped
        && !far
        && skipped == 0
        && second_face.is_none()
        && let Some(built) = foot::around(s, parts, &picks, size, face, run_out, level)
    {
        return built.map(|built| (built, None));
    }
    // a convex or concave face past what its joints take: as high or deep as fits, the user told (W376)
    if second_face.is_none()
        && let Some((lower, told)) = face_fit::lowered(s, &picks, parts, size, face, far, !wrapped && picks.len() <= MOST_JOINTS_ALONE)
    {
        let around = wrapped.then(|| picks.clone());
        return fillet_side(&lower, parts, level, far, around, shift, second).map(|(mut built, start)| {
            built.notices.push(told);
            (built, start)
        });
    }
    // a weld on the stretch of its joint left where another part stands on it (T241: weld all
    // found joints): along that stretch only, which the gap builder takes as its joint; the
    // direct and kernel builds below run the whole edge, through the other part
    if s.stretch.is_some()
        && !far
        && let [a, b] = order[..]
    {
        let pair = [parts[a].1, parts[b].1];
        if second_face.is_some() && run_out.is_some() {
            return Err(BLEND_NOT_BUILT);
        }
        let joint = crate::weld_joints::joint_of(s, pair, DEFAULT_REACH_MM)?.ok_or(STRETCH_GONE)?;
        let legs = apart_legs(pair, &joint, size, (face, second_face)).ok_or(STRETCH_GONE)?;
        return fillet_apart(s, parts, &order, &joint, legs, level, row.as_ref(), start, second);
    }
    // a straight corner of two flat faces, a round part standing on a flat one, a flat face
    // along a cylinder: the bead made directly as an exact prism or ring with its flat, convex
    // or concave face, in a moment (no blend to build and certify)
    // (the joints it cannot make this way go on to the general builder below, the ones it can
    // are kept and given back with that builder's bead; intermittent lengths go to that builder)
    let mut quick_bodies: Vec<Body> = Vec::new();
    // (how many picks made no prism, where the prisms are only the fallback)
    let mut quick_left: Option<usize> = None;
    // (the picks that made none, the smallest share of the size the prisms made at a sheet's
    // thickness kept, and how many picks named no joint)
    let (mut undone, mut quick_share, mut unread): (Vec<FilletPick>, f64, usize) = (Vec::new(), 1.0, skipped);
    // (every joint the prisms were tried on, for the roots under the ones kept to fall back on)
    let mut joints_asked: Vec<FilletPick> = Vec::new();
    // (told where only some of the prisms had to be made smaller)
    let mut on_some: Option<WeldNotice> = None;
    // the prisms of runs meeting at a corner, left to the general builder
    // (and how many picks made none)
    let (mut met, mut met_left): (Vec<Body>, usize) = (Vec::new(), 0);
    // (some of the runs meet at outside corners, some cross in inside ones; what is told of the prisms;
    // whether the bead is built in rows: [`corners::rows`])
    let (mut crossed, mut told_prisms, mut in_rows): (bool, Vec<WeldNotice>, bool) = (false, Vec::new(), false);
    let mut picks = picks;
    // (all around: the general builder, which wraps the corners the separate prisms leave open;
    // a face on each half is that builder's too, the prisms have one arc)
    // (across a gap the gap builder runs the toes out, whatever the ends and lengths: below)
    let across_gap = run_out.is_some() && order.len() == 2 && !wrapped && second_face.is_none() && picks.iter().all(|pick| stand_apart(pick, parts));
    if run_out.is_some() && !across_gap && !(ends == [End::Square; 2] && row.is_none() && !wrapped && second_face.is_none()) {
        return Err(BLEND_NOT_BUILT);
    }
    // round a foot's corners under walls that lean: the prisms stop short of the corner there or do not
    // meet in it (B12-10, B42-10), so its own builder comes before them
    if !far
        && !wrapped
        && row.is_none()
        && second_face.is_none()
        && corners::under_leaning_walls(&picks, parts)
        && box_corner::vertices(&picks, parts).is_empty()
        && let Some(mut built) =
            foot::along(s, parts, &picks, size, face, run_out, level).or_else(|| foot::along_outside(s, parts, &picks, size, face, run_out, level))
    {
        if skipped > 0 {
            built.notices.push(WeldNotice::PicksSkipped { count: skipped });
        }
        return Ok((built, None));
    }
    // shaped ends and a face on each half along a rod or a bend that touches a flat face: made here too,
    // the parts share no edge there for the general builder (W378); lengths with shaped ends on one
    let shaped = run_out.is_none() && !wrapped && (ends != [End::Square; 2] || second_face.is_some());
    let shaped_lying = shaped && (row.is_none() || (picks.len() == 1 && ends != [End::Square; 2])) && lying::all(&picks, parts, far);
    // (such joints picked beside others: these here, the rest by the general builder)
    let mut lying_told: Vec<WeldNotice> = Vec::new();
    // (and the share of the size asked each of these has)
    let mut lying_sizes: Vec<(FilletPick, f64)> = Vec::new();
    if shaped && !shaped_lying && row.is_none() && !far {
        let (own, others): (Vec<FilletPick>, Vec<FilletPick>) = picks.iter().copied().partition(|pick| lying::lies(pick, parts));
        if !own.is_empty()
            && let Some((built, sizes, rest)) = lying::laid_beside(s, parts, &order, &own, size, (face, second_face), ends, start, second)
        {
            (quick_bodies, lying_told, lying_sizes, picks) = (built.bodies, built.notices, sizes, others);
            picks.extend(rest);
        }
    }
    let quick_span = solidcraft_profile::span("weld", "fillet_side_quick");
    if shaped_lying || (ends == [End::Square; 2] && row.is_none() && !wrapped && second_face.is_none()) {
        // (two halves are laid on the flat face's section below)
        let faces = (face, second_face);
        let face = if second_face.is_some() { FilletFace::Flat } else { face };
        let across = if far { far_joints(&picks, parts) } else { Some(picks.clone()) };
        if let Some(mut quick_picks) = across {
            let scaled = |k: f64| match size {
                FilletSize::Legs([z1, z2]) => FilletSize::Legs([z1 * k, z2 * k]),
                FilletSize::Throat(a) => FilletSize::Throat(a * k),
            };
            // a leg longer than the thinner sheet is thick runs off the sheet's edge (a lap of
            // sheets): the joint made with the sheet's thickness as its size, and the user told
            // (one that runs onto a rounded edge follows it, told by its own notice where it is made smaller)
            let mut over_told: Vec<WeldNotice> = Vec::new();
            // (the joints too narrow for the face asked, each with the one it is laid with)
            let mut own_faces: Vec<(FilletPick, FilletFace)> = Vec::new();
            // (the two halves each lying joint is laid with, W841)
            let mut own_halves: Vec<(FilletPick, [FilletFace; 2])> = Vec::new();
            let quick = |pick: &FilletPick| -> Option<(Body, f64)> {
                if let Some(second) = second_face {
                    let (bead, k, halves, told) = lying::halves_fit(pick, parts, size, [faces.0, second])?;
                    own_halves.push((*pick, halves));
                    for notice in told {
                        if !over_told.contains(&notice) {
                            over_told.push(notice);
                        }
                    }
                    return Some((bead, k));
                }
                if let Some(body) = quick_fillet(pick, parts, size, face, run_out) {
                    return Some((body, 1.0));
                }
                // (round the inside of a bend tighter than the leg: its section up to the bend's axis, W351)
                if run_out.is_none()
                    && let Some(body) = tight_bends::turned(pick, parts, size, face)
                {
                    return Some((body, 1.0));
                }
                // (two flat faces with no edge where they would meet: no size makes a bead there)
                if let Some((_, on)) = joint_faces(pick, parts)
                    && crate::weld_fillet::no_edge_between([parts[on[0].0].1, parts[on[1].0].1], [on[0].1, on[1].1])
                {
                    return None;
                }
                let _span = solidcraft_profile::span("weld", "fillet_quick_sheet");
                // (or at the ledge or low web that ends its face: the largest size that fits, W352)
                if run_out.is_none()
                    && let Some((body, k, told)) = over_round::quick(pick, parts, size, face)
                {
                    over_told.extend(told);
                    return Some((body, k));
                }
                let own = if run_out.is_none() { face_fit::own(pick, parts, size, face) } else { None };
                let face = own.as_ref().map_or(face, |(lower, _)| *lower);
                let (fitted, k) = fitted::largest(pick, parts, size, face, run_out)?;
                let body = quick_fillet(pick, parts, fitted, face, run_out)?;
                if let Some((lower, told)) = own {
                    own_faces.push((*pick, lower));
                    if !over_told.contains(&told) {
                        over_told.push(told);
                    }
                }
                Some((body, k))
            };
            let mut made: Vec<Option<(Body, f64)>> = quick_picks.iter().map(quick).collect();
            let face_of = |pick: &FilletPick| own_faces.iter().find(|(own, _)| own == pick).map_or(face, |(_, lower)| *lower);
            // three beads round the outside of a box's vertex are one there (B42-3); its beads alone are what is told of
            let boxed = if shaped_lying {
                None
            } else {
                let vertices = box_corner::vertices(&quick_picks, parts);
                let sized = |pick: &FilletPick, share: f64| (scaled(share), face_of(pick));
                box_corner::filled(&vertices, &quick_picks, parts, &made, sized, run_out, s.face == "flat")
            };
            if let Some(boxed) = &boxed {
                made.clone_from(&boxed.beads);
            }
            // the angle and size notices of each joint made (EN 1993-1-8 4.3.2.1, ISO 9692-1), as the
            // general builder tells them
            let good = quick_picks.iter().zip(&made).filter_map(|(pick, made)| Some((pick, made.as_ref()?)));
            let told: Vec<Option<direct::Told>> =
                good.enumerate().map(|(i, (pick, (bead, k)))| direct::told(s, parts, pick, bead, scaled(*k), face_of(pick), level, i + 1)).collect();
            // picks that name no joint at all, beside ones that built (a tube's outer edges picked
            // with its foot's): left out here, as the general builder leaves them out, one at a time and
            // reading every joint before them again each time (31 % of a frame's reopening, W202)
            // (not beside a joint that is not read here)
            let mut gone = 0;
            if !far && order.len() > 1 && made.iter().any(Option::is_some) && made.iter().any(Option::is_none) && told.iter().all(Option::is_some) {
                let among: Vec<&Body> = order.iter().map(|&i| parts[i].1).collect();
                let joins: Vec<bool> =
                    quick_picks.iter().zip(&made).map(|(pick, made)| made.is_some() || !crate::weld_fillet::names_no_joint(pick, &among)).collect();
                gone = joins.iter().filter(|joins| !**joins).count();
                for list in [&mut picks, &mut quick_picks] {
                    let mut keep = joins.iter().copied();
                    list.retain(|_| keep.next().unwrap_or(true));
                }
                let mut keep = joins.iter().copied();
                made.retain(|_| keep.next().unwrap_or(true));
                skipped += gone;
                unread += gone;
            }
            let mut told_direct: Vec<WeldNotice> = Vec::new();
            // (toes that run out less than asked, or not at all)
            if run_out.is_some() {
                for (pick, made) in quick_picks.iter().zip(&made) {
                    if let Some((_, k)) = made
                        && let Some((_, Some(short))) = quick_told(pick, parts, scaled(*k), face, run_out)
                        && !told_direct.contains(&short)
                    {
                        told_direct.push(short);
                    }
                }
            }
            if gone > 0 {
                // (what that builder told of such a weld besides: where it stops, and its path, without
                // which the Weld panel offers no From/To)
                told_direct.extend(told.iter().flatten().filter_map(|told| told.stops.clone()).map(WeldNotice::Fillet));
            }
            // (a bead that stops at an opening is not as long as its path)
            let gaps: Vec<WeldNotice> = told.iter().flatten().filter_map(|told| told.gap.clone()).map(WeldNotice::Fillet).collect();
            if gone > 0 || !gaps.is_empty() {
                told_direct.push(WeldNotice::PathLength { length: told.iter().flatten().map(|told| told.length).sum() });
            }
            told_direct.extend(gaps);
            told_direct.extend(told.into_iter().flatten().flat_map(|told| told.notices).map(WeldNotice::Fillet));
            joints_asked.clone_from(&quick_picks);
            undone = quick_picks.iter().zip(&made).filter(|(_, made)| made.is_none()).map(|(pick, _)| *pick).collect();
            quick_share = made.iter().flatten().map(|(_, k)| *k).fold(1.0, f64::min);
            on_some = sized::on_some(made.iter().flatten().map(|(_, k)| *k), fillet_leg(s).unwrap_or(0.0));
            // a concave face taking a joint's throat below its legs' (#24180 W21), told as the
            // general builder tells it (the faces' angle: 180° less the angle of their normals)
            let (family, own) = (Family::of_weld(&s.symbol_standard, s.quality.as_deref()), s.tolerances.get(Deviation::Concavity.key()).copied());
            let concavity_span = solidcraft_profile::span("weld", "fillet_quick_concavity");
            let short: Vec<WeldNotice> = quick_picks
                .iter()
                .zip(&made)
                .enumerate()
                .filter_map(|(i, (pick, made))| {
                    let (_, on) = joint_faces(pick, parts)?;
                    let angle = std::f64::consts::PI - dot(on[0].2, on[1].2).clamp(-1.0, 1.0).det_acos();
                    crate::weld_fillet::concavity_told(family, level, own, scaled(made.as_ref()?.1), face_of(pick), angle, i + 1)
                        .map(WeldNotice::Fillet)
                })
                .collect();
            // a hole under a toe (#24180 W19 item 2), told as the general builder tells it
            let holes = |made: &[Option<(Body, f64)>]| -> Vec<WeldNotice> {
                // the joints' own parts only (`used`), not every part of the model
                let mut used: Vec<usize> = Vec::new();
                let mut local = |part: usize| match used.iter().position(|&u| u == part) {
                    Some(at) => at,
                    None => {
                        used.push(part);
                        used.len() - 1
                    }
                };
                let joints: Vec<(usize, [(usize, usize); 2], FilletSize)> = quick_picks
                    .iter()
                    .zip(made)
                    .enumerate()
                    .filter_map(|(i, (pick, made))| {
                        let size = scaled(made.as_ref()?.1);
                        let (_, on) = joint_faces(pick, parts)?;
                        Some((i + 1, [(local(on[0].0), on[0].1), (local(on[1].0), on[1].1)], size))
                    })
                    .collect();
                let bodies: Vec<&Body> = used.iter().map(|&i| parts[i].1).collect();
                let named = |at: usize| used.get(at).map(|&i| parts[i].0.to_owned()).unwrap_or_default();
                crate::weld_fillet::holes_told(&bodies, &joints, face)
                    .into_iter()
                    .map(|n| match n {
                        crate::weld_fillet::FilletNotice::HoleUnderToe { joint, part } => WeldNotice::HoleUnderToe { joint, part: named(part) },
                        n => WeldNotice::Fillet(n),
                    })
                    .collect()
            };
            drop(concavity_span);
            if let Some(boxed) = boxed {
                let (mut bodies, mut notices) = (boxed.bodies, short);
                notices.extend(holes(&made));
                notices.extend(told_direct);
                notices.extend(over_told);
                if quick_share < 1.0 {
                    notices.push(WeldNotice::SizeReduced { share: quick_share });
                }
                notices.extend(boxed.notices);
                if let Some(&deep) = s.size.get("s") {
                    // each bead's root at the size that bead was made (W865)
                    let beads = quick_picks.iter().zip(&made).filter_map(|(pick, made)| Some((pick, made.as_ref()?.1)));
                    let roots = beads.map(|(pick, k)| FusedRoot::of(pick, parts, scaled(k), face_of(pick), deep)).collect();
                    let (fused, told) = with_roots(roots, parts, bodies, false);
                    bodies = fused;
                    notices.extend(told);
                }
                if skipped + undone.len() > 0 {
                    notices.push(WeldNotice::PicksSkipped { count: skipped + undone.len() });
                }
                return Ok((BuiltWeld { bodies, notices }, None));
            }
            // blended toes on round a bend, which neither the prisms nor the general builder lay (W672)
            if let Some(asked) = run_out
                && made.iter().any(Option::is_none)
                && let Some((mut bodies, length, toes)) = blended_run::laid(&quick_picks, parts, size, face, asked)
            {
                let mut notices = short;
                notices.extend(holes(&made));
                // (the toes as laid here, not as each prism alone would have them)
                let of_toes = |n: &WeldNotice| n.text().is_some_and(|t| t.starts_with("Blended toes:"));
                notices.extend(told_direct.into_iter().filter(|n| !matches!(n, WeldNotice::PathLength { .. }) && !of_toes(n)));
                notices.extend(toes);
                notices.push(WeldNotice::PathLength { length });
                if let Some(&deep) = s.size.get("s") {
                    let (fused, told) = with_fused_roots(&quick_picks, parts, bodies, size, face, deep, false);
                    bodies = fused;
                    notices.extend(told);
                }
                if skipped > 0 {
                    notices.push(WeldNotice::PicksSkipped { count: skipped });
                }
                return Ok((BuiltWeld { bodies, notices }, None));
            }
            // runs meeting at a corner (a cover's edges all round, SM47): the general builder,
            // which closes the corner the square-ended prisms leave open
            // (kept to fall back on where that builder refuses)
            let prisms: Vec<&Body> = made.iter().flatten().map(|(body, _)| body).collect();
            let meeting = corners::meeting(&prisms);
            // straight runs into bends tighter than their legs: one bead, sharp in those corners (W351)
            if made.iter().all(|made| matches!(made, Some((_, k)) if *k >= 1.0))
                && let Some((mut bodies, length)) = tight_bends::joined(&quick_picks, &prisms, &meeting, parts, size, face)
            {
                let mut notices = short;
                notices.extend(holes(&made));
                notices.extend(told_direct.into_iter().filter(|n| !matches!(n, WeldNotice::PathLength { .. })));
                notices.push(WeldNotice::PathLength { length });
                if let Some(&deep) = s.size.get("s") {
                    let (fused, told) = with_fused_roots(&quick_picks, parts, bodies, size, face, deep, false);
                    bodies = fused;
                    notices.extend(told);
                }
                if skipped > 0 {
                    notices.push(WeldNotice::PicksSkipped { count: skipped });
                }
                return Ok((BuiltWeld { bodies, notices }, None));
            }
            let meet = !shaped_lying && !meeting.corners.is_empty();
            crossed = meet && meeting.crosses;
            if meet {
                met_left = made.iter().filter(|m| m.is_none()).count();
                met = prisms.into_iter().cloned().collect();
            }
            let mixed = !shaped_lying && !far && !meet && made.iter().any(Option::is_some) && made.iter().any(Option::is_none);
            if crossed || mixed {
                told_prisms = short.iter().chain(&told_direct).filter(|n| !matches!(n, WeldNotice::PathLength { .. })).cloned().collect();
            }
            if crossed {
                told_prisms.extend(holes(&made));
            }
            if mixed {
                // straight runs with picks no prism takes between them (SM33 B3: a bulkhead's rim
                // round two bends; FO44: a sheet's straight foot into its bend): the general
                // builder for all of them, one bead joining the runs (AlexanderMech 9 Dec: runs that
                // meet are one bead); the prisms kept to fall back on, the picks that made none
                // told as left out
                quick_left = Some(unread + made.iter().filter(|m| m.is_none()).count());
                quick_bodies = made.into_iter().flatten().map(|(body, _)| body).collect();
            } else if (made.iter().all(Option::is_some) || (!far && made.iter().any(Option::is_some))) && !meet {
                let holed = {
                    let _span = solidcraft_profile::span("weld", "fillet_quick_holes");
                    holes(&made)
                };
                let (done, rest): (Vec<(FilletPick, Option<(Body, f64)>)>, Vec<(FilletPick, Option<(Body, f64)>)>) =
                    quick_picks.iter().copied().zip(made).partition(|(_, body)| body.is_some());
                let done_picks: Vec<FilletPick> = done.iter().map(|(pick, _)| *pick).collect();
                let shares: Vec<f64> = done.iter().filter_map(|(_, made)| made.as_ref().map(|(_, k)| *k)).collect();
                let share = shares.iter().copied().fold(1.0, f64::min);
                quick_bodies = done.into_iter().filter_map(|(_, made)| made.map(|(body, _)| body)).collect();
                let mut notices = short;
                notices.extend(holed);
                notices.extend(told_direct);
                if share < 1.0 {
                    notices.push(WeldNotice::SizeReduced { share });
                }
                if let Some(&deep) = s.size.get("s") {
                    // each bead again at the size it was made, its root fused past the corner
                    for ((pick, &k), bead) in done_picks.iter().zip(&shares).zip(&mut quick_bodies) {
                        let fused = quick_fused(pick, parts, scaled(k), face_of(pick), run_out, Some(deep))
                            .or_else(|| over_round::quick_rooted(pick, parts, scaled(k), face_of(pick), deep));
                        let why = match fused {
                            Some(Ok(fused)) => {
                                *bead = fused;
                                continue;
                            }
                            Some(Err(why)) => why,
                            None => WeldNotice::PenetrationNotDrawn,
                        };
                        if !notices.contains(&why) {
                            notices.push(why);
                        }
                    }
                }
                // (a leg made smaller to clear a rounded edge names its face, in place of the share)
                let named = over_told.iter().filter(|n| matches!(n, WeldNotice::LegCapped { .. })).count();
                if named > 0 && shares.iter().filter(|k| **k < 1.0).count() <= named {
                    notices.retain(|n| !matches!(n, WeldNotice::SizeReduced { .. }));
                }
                notices.extend(over_told);
                if notices.iter().any(|n| matches!(n, WeldNotice::SizeReduced { .. })) {
                    notices.extend(on_some.clone());
                    if on_some.is_some() {
                        let runs = done_picks.iter().zip(&shares).filter_map(|(pick, &share)| heels::run_of(pick, share, parts)).collect();
                        notices.push(WeldNotice::RunSizes { runs });
                    }
                }
                // runs along bends ending in reliefs: on round the corners (SM16), each at the size it is laid
                // (sizes a hair apart are one)
                let own = |k: f64| scaled(if on_some.is_some() { k } else { share });
                let mut chosen = None;
                if shaped_lying {
                    let sizes: Vec<FilletSize> = shares.iter().map(|&k| own(k)).collect();
                    // (of one size: the halves of the joint that size is of)
                    let least = done_picks.iter().zip(&shares).min_by(|a, b| a.1.total_cmp(b.1)).map(|(pick, _)| pick);
                    let halves: Vec<(FilletFace, Option<FilletFace>)> = done_picks
                        .iter()
                        .map(|pick| {
                            let of = least.filter(|_| on_some.is_none()).unwrap_or(pick);
                            own_halves.iter().find(|(own, _)| own == of).map_or(faces, |(_, [one, other])| (*one, Some(*other)))
                        })
                        .collect();
                    let (built, start) = lying::laid(s, parts, &order, &done_picks, &sizes, &halves, ends, row.as_ref(), start, second)?;
                    quick_bodies = built.bodies;
                    notices.retain(|n| !built.notices.contains(n));
                    notices.extend(built.notices);
                    chosen = start;
                } else {
                    let laid: Vec<(FilletSize, FilletFace)> = done_picks.iter().zip(&shares).map(|(pick, &k)| (own(k), face_of(pick))).collect();
                    let (closed, told) = relief_corners(&done_picks, parts, &laid, s.size.get("s").copied(), quick_bodies);
                    quick_bodies = closed;
                    notices.extend(told);
                }
                // (on over the slits narrower than the root gap the weld's standard takes)
                if share >= 1.0 {
                    let made = BuiltWeld { bodies: quick_bodies, notices };
                    BuiltWeld { bodies: quick_bodies, notices } = slits::filled(s, parts, &done_picks, (size, face, run_out), made);
                }
                if rest.is_empty() {
                    if skipped > 0 {
                        notices.push(WeldNotice::PicksSkipped { count: skipped });
                    }
                    return Ok((BuiltWeld { bodies: quick_bodies, notices }, chosen));
                }
                picks = rest.into_iter().map(|(pick, _)| pick).collect();
            }
        }
    }
    drop(quick_span);
    // lengths and shaped ends of a bead whose leg runs onto a rounded edge (B8-11)
    if (ends != [End::Square; 2] || row.is_some())
        && !wrapped
        && run_out.is_none()
        && second_face.is_none()
        && let [pick] = picks[..]
        && let Some(pick) = (!far).then_some(pick).or_else(|| far_pick(&pick, parts))
        && let Some(built) = over_round::laid(s, parts, &order, &pick, (size, face), level, row.as_ref(), start, ends, second)
    {
        return built.map(|(mut built, chosen)| {
            if skipped > 0 {
                built.notices.push(WeldNotice::PicksSkipped { count: skipped });
            }
            (built, chosen)
        });
    }
    if run_out.is_some() && !across_gap {
        return Err(BLEND_NOT_BUILT);
    }
    // round a corner of a foot whose wall leans away over its bead there, or along a wall cut at a slant
    // (a channel's end, W133): one bead round the corners, chosen from the parts before anything else
    // is built
    if !far
        && run_out.is_none()
        && !undone.is_empty()
        && let Some(mut built) = foot::along(s, parts, &picks, size, face, None, level)
    {
        if skipped > 0 {
            built.notices.push(WeldNotice::PicksSkipped { count: skipped });
        }
        return Ok((built, None));
    }
    let attempt_faces = |picks: &[FilletPick], size: FilletSize, other_side: bool, face: FilletFace, second: Option<FilletFace>| {
        let past: Vec<_> = if wrapped { Vec::new() } else { picks.iter().filter_map(|p| past_low_end(p, parts, size, face)).collect() };
        if let ([pick], [(_, why)]) = (picks, &past[..])
            && undone.contains(pick)
        {
            return Err(why.clone());
        }
        let built = fillet_weld(&FilletWeld {
            part: parts[order[0]].1,
            others: order[1..].iter().map(|&i| parts[i].1).collect(),
            picks: picks.to_vec(),
            size,
            face,
            other_side,
            spans: Vec::new(),
            row: row.clone(),
            start,
            start_at,
            way: s.near_ways.clone(),
            ends,
            // mitred round outside corners only when asked (pg2: wrapped by default, as rounded is
            // on a fillet, whose root runs on the corner), single corners as clicked (W2), the
            // corners read back for the Weld panel to draw
            corner: OutsideCorners {
                all: fillet_corner(&s.corners),
                at: s.corners_at.iter().map(|c| (c.at, fillet_corner(&c.corners))).collect(),
                read: true,
            },
            family: Family::of_weld(&s.symbol_standard, s.quality.as_deref()),
            level,
            concavity: s.tolerances.get(crate::weld_tolerance::Deviation::Concavity.key()).copied(),
            convexity: s.tolerances.get(crate::weld_tolerance::Deviation::Convexity.key()).copied(),
            second,
        })?;
        // (a length may stop short of such an end, a corner go round it: only where the kernel tells a toe off that wall)
        let hangs = |&(part, f): &(usize, usize)| {
            let on = |p: [f64; 3]| parts[part].1.point_lies_on_face(f, p.into(), TOUCH).is_ok_and(|on| on.is_some());
            built.notices.iter().any(|n| matches!(n, crate::weld_fillet::FilletNotice::ToeNotProved { at: Some(p), .. } if on(*p)))
        };
        let refused = past.into_iter().find(|(wall, _)| hangs(wall));
        refused.map_or(Ok(built), |(_, why)| Err(why))
    };
    let attempt_face =
        |picks: &[FilletPick], size: FilletSize, other_side: bool, face: FilletFace| attempt_faces(picks, size, other_side, face, second_face);
    // (what the last of these builds lowered its halves to, for the user)
    let halves_lowered = std::cell::RefCell::new(Vec::new());
    let attempt_with = |picks: &[FilletPick], size: FilletSize, other_side: bool| {
        halves_to_fit((face, second_face), &halves_lowered, |face, second| attempt_faces(picks, size, other_side, face, second))
    };
    // (the beads round bends tighter than the legs joined on to the bead of the other joints, W351)
    let attempt_sharp = |picks: &[FilletPick], size: FilletSize, other_side: bool| {
        let whole = !other_side && ends == [End::Square; 2] && row.is_none() && second_face.is_none() && run_out.is_none();
        let sharp = if whole { tight_bends::laid(picks, parts, size, face, |rest| attempt_with(rest, size, false).ok()) } else { None };
        sharp.map_or_else(|| attempt_with(picks, size, other_side), Ok)
    };
    use crate::weld_fillet::FilletRefusal as R;
    // (an edge between two separate parts is already named by the two faces meeting there:
    // `fillet_joints`)
    // the other side: the corner on the far side of the standing part, where the parts make
    // one; else the kernel's own other side (a T of sheets: the second corner at one edge)
    // a pick between two parts with no corner behind its standing part: no other side, and the
    // user told how to weld the outside corner, not given the arrow side's bead again (FJ13)
    if far && !wrapped && picks.iter().any(|p| matches!(p, FilletPick::Faces(_)) && far_pick(p, parts).is_none()) {
        return Err(WeldBuildRefusal::WrongJoint(NO_FAR_CORNER_PICK));
    }
    let mut other_side = far;
    if far && let Some(mut across) = far_joints(&picks, parts) {
        // all around: the whole loop behind the wall, a box section's rounded inside corners too
        // (pg2: only the walls opposite the outside's sides were welded, the corners left open)
        if wrapped && let Some(inside) = across.first().and_then(|p| open_foot::round(p, parts, fillet_leg(s).unwrap_or(0.0))).map(|f| f.picks) {
            // bends too tight for the bead to wrap: mitred ([`mitred_folds`]), with one arc only
            if second_face.is_none()
                && let Some(bead) = mitred_folds(&inside, parts, size, face)
            {
                return Ok((BuiltWeld { bodies: vec![bead], notices: Vec::new() }, None));
            }
            // (rounder ones swept at once, as round the outside)
            if skipped == 0
                && second_face.is_none()
                && let Some(Ok(built)) = foot::around(s, parts, &inside, size, face, run_out, level)
            {
                return Ok((built, None));
            }
            across = inside;
        }
        picks = across;
        other_side = false;
    }
    let asked = picks.clone();
    // a gap that grows along the joint (a web touching its plate at one end only) is the gap builder's:
    // the general one reads no gap there, leaves shaped ends out and fails on unequal legs (B14-9)
    let widens = |pick: &FilletPick| matches!(order[..], [a, b] if matches!(growing_joint(pick, parts, [a, b]), Ok(Some(_))));
    let growing = !wrapped && !other_side && picks.iter().all(widens);
    let mut built = if growing {
        Err(R::FacesApart { joint: 1 })
    } else {
        let _span = solidcraft_profile::span("weld", "fillet_try_first");
        attempt_sharp(&picks, size, other_side)
    };
    let asked_joints = picks.clone();
    // a pick that names no corner is left out, as long as another one builds: the kernel says
    // which joint it is before it builds anything
    // (not where all of them are the gap builder's: it takes them together)
    while !growing
        && picks.len() > 1
        && let Err(R::NoCorner { joint } | R::NoFace { joint } | R::FacesApart { joint }) = &built
    {
        let index = joint.saturating_sub(1);
        if index >= picks.len() {
            break;
        }
        picks.remove(index);
        skipped += 1;
        let _span = solidcraft_profile::span("weld", "fillet_try_skip");
        built = attempt_sharp(&picks, size, other_side);
    }
    // shaped ends the kernel refuses on faces that end with the bead (the ends of two plates at an open
    // corner), where the joint takes the size: never a smaller bead, nor "too large" (B33-14)
    if matches!(&built, Err(R::Kernel(_)))
        && ends != [End::Square; 2]
        && !wrapped
        && !other_side
        && run_out.is_none()
        && second_face.is_none()
        && let [pick] = picks[..]
        && let Some((mut built, chosen)) = edge_corner::shaped(s, parts, &order, &pick, (size, face), level, row.as_ref(), start, second)
    {
        if skipped > 0 {
            built.notices.push(WeldNotice::PicksSkipped { count: skipped });
        }
        return Ok((built, chosen));
    }
    // (the kernel's bead has no blended toes: only the gap builder below runs them out)
    if run_out.is_some() && !matches!(built, Err(R::FacesApart { .. } | R::NoCorner { .. } | R::NoFace { .. })) {
        return Err(BLEND_NOT_BUILT);
    }
    // refused as one bead, or crossing beads asked apart: each row of runs that meet round outside
    // corners a bead of its own at the size asked, joined afterwards where they cross. A gusset's upright
    // beside its curved foot shrank both (B43-4)
    let refused = matches!(&built, Err(R::Kernel(_))) || (crossed && (built.is_err() || skipped > unread || !s.merge_crossing));
    if refused
        && (crossed || quick_left.is_some())
        && quick_share >= 1.0
        && let Some(f) = {
            let prisms = if crossed { &met } else { &quick_bodies };
            corners::rows(&joints_asked, &undone, prisms, |row| attempt_with(row, size, false).ok())
        }
    {
        (built, in_rows) = (Ok(f), true);
        (picks, skipped) = (joints_asked.clone(), unread);
    }
    // a joint too narrow for the size (item 26: a sliver of face where three tubes meet, which
    // takes a 1 mm leg) no longer stops the rest: each joint tried on its own, the ones that take
    // the size built together, the others left out and told; where none takes it, the size is
    // shrunk below as before
    // (a joint that takes half of it or more, up to its face's edge: all of them at the size that fits it,
    // below; one that takes less gets a bead of its own size, B12-6)
    let mut narrow: Option<(usize, Option<f64>)> = None;
    let mut narrow_own: Vec<(Body, Vec<WeldNotice>)> = Vec::new();
    if picks.len() > 1
        // (not all around a foot: a side left out is no bead all around, [`fillet_joined`] wraps
        // it at the size that fits)
        && (!wrapped || far)
        && !crossed
        && picks.len() <= MOST_JOINTS_ALONE
        && let Err(R::Kernel(KernelError::TooLarge(_))) = &built
        && !sized::one_size(&picks, parts, size, face)
    {
        let alone: Vec<(FilletPick, std::result::Result<(), Option<f64>>)> =
            picks.iter().map(|&p| (p, attempt_with(&[p], size, other_side).map(|_| ()).map_err(|e| leg_that_fits(&e)))).collect();
        let fit: Vec<FilletPick> = alone.iter().filter(|(_, r)| r.is_ok()).map(|(p, _)| *p).collect();
        if !fit.is_empty() && fit.len() < picks.len() {
            let fits = alone.iter().find_map(|(_, r)| r.err().flatten());
            if ends == [End::Square; 2] && row.is_none() && !wrapped && !other_side && second_face.is_none() && run_out.is_none() {
                let left: Vec<FilletPick> = alone.iter().filter(|(_, r)| r.is_err()).map(|(p, _)| *p).collect();
                narrow_own = sized::each_alone(&left, parts, size, face);
            }
            let bare = picks.len() - fit.len() - narrow_own.len();
            narrow = (bare > 0).then_some((bare, fits));
            picks = fit;
            built = attempt_with(&picks, size, other_side);
        }
    }
    // no joint takes the size, and a wall too low for the leg near an end only (a gusset's nose): the
    // whole bead with the leg that fits there, the user told which face (design rules, #24180)
    let (mut size, mut capped) = (size, None);
    if built.is_err()
        && !undone.is_empty()
        && quick_bodies.is_empty()
        && met.is_empty()
        && let Some((fits, notice)) = legs_at_low_end(&asked_joints, &undone, parts, size, face)
        && let Ok(f) = attempt_with(&asked_joints, fits, other_side)
    {
        (built, size, capped) = (Ok(f), fits, Some(notice));
        (picks, skipped, narrow) = (asked_joints, unread, None);
    }
    let attempt = |size: FilletSize| attempt_sharp(&picks, size, other_side);
    // a convex face too high for a sharp corner's narrow face: the kernel names the highest crest
    // that fits ("the largest Sagitta that fits is 0.1"); built a little under it, the user told
    // (Q135)
    let mut lowered = None;
    let crest = match (&built, face) {
        (Err(e), FilletFace::Convex { height: asked } | FilletFace::Concave { depth: asked }) => {
            e.to_string().split("Sagitta that fits is ").nth(1).and_then(|rest| {
                let number: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
                number.parse::<f64>().ok().map(|fits| (fits, asked))
            })
        }
        _ => None,
    };
    if let Some((fits, asked)) = crest
        && fits > 0.0
        && fits < asked
    {
        let (used, told) = face_fit::under(size, face, fits);
        let _span = solidcraft_profile::span("weld", "fillet_try_crest");
        if let Ok(f) = attempt_face(&picks, size, other_side, used) {
            built = Ok(f);
            lowered = Some(told);
        }
    }
    // runs that cross as well as meet, refused or some left out: their prisms at the size asked, never
    // a smaller bead (the corner between them stays open)
    if crossed && quick_share >= 1.0 && undone.is_empty() && (built.is_err() || skipped > unread) {
        let mut notices = told_prisms;
        let mut bodies = met;
        if let Some(&deep) = s.size.get("s") {
            let (fused, told) = with_fused_roots(&joints_asked, parts, bodies, size, face, deep, false);
            bodies = fused;
            notices.extend(told);
        }
        let (closed, told) = relief_corners(&joints_asked, parts, &vec![(size, face); joints_asked.len()], None, bodies);
        bodies = closed;
        notices.extend(told);
        if unread > 0 {
            notices.push(WeldNotice::PicksSkipped { count: unread });
        }
        return Ok((BuiltWeld { bodies, notices }, None));
    }
    // a deep penetration's roots under prisms that have none yet: the ones kept to fall back on
    let unrooted = quick_left.is_some() || !met.is_empty();
    let rooted = |picks: &[FilletPick], bodies: Vec<Body>, notices: &mut Vec<WeldNotice>| {
        let Some(&deep) = s.size.get("s") else { return bodies };
        let (fused, told) = with_fused_roots(picks, parts, bodies, size, face, deep, false);
        notices.extend(told);
        fused
    };
    // straight joints whose leg runs off its face only at an end (a channel's flanges cut at a
    // slant, W133), refused or left out above: each made with that end stopped where the leg does,
    // at the size asked, with the prisms made of the others
    // (blended toes along a wall that runs out to a point are the gap builder's: these have none)
    let toes_lost = run_out.is_some() && undone.iter().any(|p| foot::runs_out(p, parts) && !foot::on_slanted_wall(p, parts));
    if (built.is_err() || skipped > unread) && !undone.is_empty() && !toes_lost {
        let stopped = |p: &FilletPick| pointed_fillet(p, parts, size, face).or_else(|| cut_back_fillet(p, parts, size, face).map(|bead| (bead, 1.0)));
        let cut_back: Option<Vec<(Body, f64)>> = undone.iter().map(stopped).collect();
        if let Some(cut_back) = cut_back {
            let quick_share = cut_back.iter().map(|(_, k)| *k).fold(quick_share, f64::min);
            let cut_back = cut_back.into_iter().map(|(bead, _)| bead);
            let mut bodies: Vec<Body> = quick_bodies.into_iter().chain(met).chain(cut_back).collect();
            let mut notices = Vec::new();
            bodies = rooted(if unrooted { &joints_asked } else { &undone }, bodies, &mut notices);
            if quick_share < 1.0 {
                notices.push(WeldNotice::SizeReduced { share: quick_share });
            }
            // (its concavity and holes under its toes are not told here: not read for these picks)
            notices.push(WeldNotice::Curved(foot::STOPS_SHORT.to_owned()));
            if unread > 0 {
                notices.push(WeldNotice::PicksSkipped { count: unread });
            }
            return Ok((BuiltWeld { bodies, notices }, None));
        }
    }
    // a size that does not fit: the user is told which size was used, where its legs differ by more
    // than a sheet's thickness is read to (a 4 mm sheet's own a 2.83 asks for legs of 4.002)
    const SHEET_READ: f64 = 0.01;
    let (mut shrunk, mut shrunk_told) = (None, false);
    // a sheet's thickness tried as the size and not built: the size that fits, refused (FG11)
    let mut sheet_refused = None;
    // a size that does not fit the joint: the largest of a few smaller ones that does (weld
    // playground; the joint's own refusals, which the gap builder below takes, are kept, and lengths that
    // this builder does not lay on such a path are no matter of size: B44-11)
    let of_joint =
        |e: &R| matches!(e, R::FacesApart { .. } | R::NoCorner { .. } | R::NoFace { .. } | R::RowOnSeveralJoints { .. } | R::RowNotOnePath { .. });
    if matches!(&built, Err(e) if !of_joint(e)) {
        let smaller = |k: f64| match size {
            FilletSize::Legs([z1, z2]) => FilletSize::Legs([z1 * k, z2 * k]),
            FilletSize::Throat(a) => FilletSize::Throat(a * k),
        };
        // where the kernel says the largest leg that fits: that one, a little under
        let told = built.as_ref().err().and_then(|e| {
            let text = e.to_string();
            // the kernel names the size with a capital ("the largest Leg that fits is 3.2")
            let number: String = text.split("eg that fits is ").nth(1)?.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
            number.parse::<f64>().ok().filter(|v| *v > 0.0)
        });
        let largest = match size {
            FilletSize::Legs([z1, z2]) => z1.max(z2),
            FilletSize::Throat(a) => a * std::f64::consts::SQRT_2,
        };
        // where no smaller size builds either, the refusal names the one a little under the limit, which
        // the Weld panel offers to use
        let too_large = |leg: f64| match size {
            FilletSize::Legs([z1, z2]) if (z1 - z2).abs() < 1e-9 => {
                Some(WeldBuildRefusal::TooLarge { key: "z", asked: z1, fits: (98.0 * leg).floor() / 100.0 })
            }
            FilletSize::Throat(a) => {
                Some(WeldBuildRefusal::TooLarge { key: "a", asked: a, fits: (98.0 * leg / std::f64::consts::SQRT_2).floor() / 100.0 })
            }
            FilletSize::Legs(_) => None,
        };
        // straight runs already made at a sheet's thickness, beside picks no prism takes or meeting
        // at a sharp corner: the joints together with the legs those have, and a face too high for
        // them lowered by the same share, the whole section smaller as the user is told (W134)
        let at_rim = (quick_left.is_some() || !met.is_empty()) && quick_share < 1.0;
        let scaled_try = |k: f64| {
            let legs = smaller(k);
            let lower = match face {
                FilletFace::Convex { height } if at_rim => FilletFace::Convex { height: k * height },
                FilletFace::Concave { depth } if at_rim => FilletFace::Concave { depth: k * depth },
                _ => return attempt(legs),
            };
            attempt(legs).or_else(|_| attempt_face(&picks, legs, other_side, lower))
        };
        // the size that fits, refused only where nothing below builds: as the kernel names it, else (a wrap
        // round a low post's corners, F7: "NoToeAtLeg") the thinner sheet's
        let sheet = thinner_sheet(&picks, parts, false);
        let tries = if at_rim {
            // straight runs already made at a sheet's thickness, picks between them that no prism
            // takes (W134: a tray's 1.5 mm rim round its corners): the joints together at that
            // size, and a little under it, where the kernel takes no leg as high as the rim
            sized::Tries::only(vec![quick_share, 0.98 * quick_share])
        } else {
            sheet_refused = told.or(sheet.filter(|t| *t < largest)).and_then(too_large);
            // (a bead laid whole meets in a sharp line in a tight bend, W351; lengths of one are swept round it)
            let swept = row.is_some() || ends != [End::Square; 2] || second_face.is_some();
            sized::tries(&picks, parts, size, face, told, sheet, (tight_bends::swept(&picks, parts, size, face), swept))
        };
        let _span = solidcraft_profile::span("weld", "fillet_try_smaller");
        if let Some((k, fits)) = tries.largest(|k| scaled_try(k).ok()) {
            built = Ok(fits);
            shrunk = Some(k);
            shrunk_told = (1.0 - k) * largest > SHEET_READ;
        }
    }
    // the joints made directly stand even where the rest make no bead, at any size tried above
    // (a rounded corner next to a straight side, turned and read back, builds only smaller: pg2-5c)
    if built.is_err() && !quick_bodies.is_empty() {
        let count = quick_left.unwrap_or(skipped + picks.len());
        let mut notices = vec![WeldNotice::PicksSkipped { count }];
        if quick_share < 1.0 {
            notices.push(WeldNotice::SizeReduced { share: quick_share });
            notices.extend(on_some);
        }
        notices.extend(lying_told);
        lying::sizes_told(&mut notices, &lying_sizes, parts, fillet_leg(s).unwrap_or(0.0));
        let bodies = if unrooted { rooted(&joints_asked, quick_bodies, &mut notices) } else { quick_bodies };
        return Ok((BuiltWeld { bodies, notices }, None));
    }
    // runs meeting at a corner the general builder refuses: their prisms, square-ended, as before
    // (made at a sheet's thickness: the user told, W134)
    if built.is_err() && !met.is_empty() && quick_share < 1.0 && !s.size.contains_key("s") {
        let mut notices = vec![WeldNotice::SizeReduced { share: quick_share }, WeldNotice::Curved(CORNER_OPEN.to_owned())];
        notices.extend(on_some);
        if unread + met_left > 0 {
            notices.push(WeldNotice::PicksSkipped { count: unread + met_left });
        }
        return Ok((BuiltWeld { bodies: met, notices }, None));
    }
    if built.is_err() && !met.is_empty() {
        // (`unread`: a joint that builder had left out before it gave up has its prism here)
        let mut notices = if unread + met_left > 0 { vec![WeldNotice::PicksSkipped { count: unread + met_left }] } else { Vec::new() };
        let bodies = rooted(&joints_asked, met, &mut notices);
        notices.push(WeldNotice::Curved(CORNER_OPEN.to_owned()));
        return Ok((BuiltWeld { bodies, notices }, None));
    }
    if built.is_err()
        && let Some(refused) = sheet_refused
    {
        let WeldBuildRefusal::TooLarge { asked, fits, .. } = refused else { return Err(refused) };
        if fits <= 0.0 {
            return Err(NO_LEDGE);
        }
        // (one joint on a ledge where [`leg_room`] reads no room for a leg, so that its face was not lowered with
        // the size: built at the size that fits it, which lowers it, B41-7)
        if one_pick && !wrapped && fits <= MARK_HEIGHT && asked > MARK_HEIGHT {
            let share = fits / asked;
            let small = fillet_side_built(&with_size_share(s, share), parts, level, far, None, shift, second, &mut 0);
            return small.map_err(|_| NO_LEDGE).map(|(mut built, start)| {
                built.notices.push(WeldNotice::SizeReduced { share });
                (built, start)
            });
        }
        return Err(refused);
    }
    // edges picked along several joints across a gap (a slot's top edges round the tab, W92): built
    // as the two faces of each joint picked are, one body wrapped round the corners they meet at
    if !far
        && !wrapped
        && !one_pick
        && line.iter().all(|p| p.edge)
        && let [a, b] = order[..]
        && matches!(built, Err(R::FacesApart { .. } | R::NoCorner { .. } | R::NoFace { .. }))
        && let Some(faces) = as_face_picks(&line, parts)
    {
        let mut faced = s.clone();
        faced.picks.insert("line".to_owned(), faces);
        let got = fillet_side(&faced, parts, level, false, None, shift, second);
        if !matches!(got, Err(WeldBuildRefusal::Fillet(_))) {
            return got;
        }
        within_gap(s, [parts[a].1, parts[b].1], "a fillet weld")?;
    }
    // (the other side asked and no corner read behind the standing part: the gap builder below would
    // take the arrow side's)
    if other_side && order.len() == 2 && matches!(built, Err(R::FacesApart { .. } | R::NoCorner { .. } | R::NoFace { .. })) {
        return Err(WeldBuildRefusal::WrongJoint(NO_FAR_CORNER_PICK));
    }
    match built {
        Ok(mut f) => {
            if wrapped {
                crate::weld_fillet::short_throat_told_once(&mut f.notices);
            }
            // a solid's edge has one corner: asked for its other side, it has none to give
            if far && f.notices.iter().any(|n| matches!(n, crate::weld_fillet::FilletNotice::OtherSideIsAnotherEdge { .. })) {
                return Err(WeldBuildRefusal::Picks("this joint has no other side: nothing stands behind the part picked"));
            }
            // a hole under a toe named by its part's name, as the weld knows it
            let named = |at: usize| order.get(at).and_then(|&i| parts.get(i)).map(|(name, _)| (*name).to_owned()).unwrap_or_default();
            let mut notices: Vec<WeldNotice> = f
                .notices
                .into_iter()
                .map(|n| match n {
                    crate::weld_fillet::FilletNotice::HoleUnderToe { joint, part } => WeldNotice::HoleUnderToe { joint, part: named(part) },
                    n => row_told(s, n),
                })
                .collect();
            if in_rows {
                told_prisms.retain(|n| !notices.contains(n));
                notices.extend(told_prisms);
            }
            let crest_lowered = lowered.is_some();
            notices.extend(lowered);
            notices.extend(halves_lowered.take());
            notices.extend(capped);
            if let Some(length) = f.length {
                notices.push(WeldNotice::PathLength { length });
            }
            let corners = |mitred: bool| if mitred { "mitred" } else { "wrapped" };
            notices.extend(f.corners.iter().map(|c| WeldNotice::Corner {
                at: c.at,
                corners: corners(c.mitred),
                swaps: c.mitre_builds,
                rounds: false,
            }));
            // (a row over corners has no straight run for the From/To arrows, #24180 W10)
            if s.extent.is_some() && !f.chained {
                notices.extend(f.run.map(|ends| WeldNotice::PathRun { ends }));
            }
            // (round a pipe, over corners or along a curved edge the arrows slide on the path: W126)
            if s.extent.is_some() && !f.course.is_empty() {
                notices.push(WeldNotice::PathCourse { points: f.course });
            }
            if let Some(run) = f.run.filter(|_| s.spans.is_some()) {
                notices.push(sections_told(run, f.sections, second));
            }
            if let Some(share) = shrunk.filter(|_| shrunk_told) {
                notices.push(WeldNotice::SizeReduced { share });
            }
            notices.extend(f.short_ends.into_iter().map(|words| WeldNotice::Curved(words.to_owned())));
            if skipped > 0 {
                notices.push(WeldNotice::PicksSkipped { count: skipped });
            }
            notices.extend(narrow.map(|(count, fits)| WeldNotice::JointsTooNarrow { count, fits }));
            let mut bodies = vec![f.body];
            bodies.extend(f.more);
            if row.is_none() && !other_side && second_face.is_none() && ends == [End::Square; 2] && shrunk.is_none() && !crest_lowered {
                BuiltWeld { bodies, notices } = slits::filled(s, parts, &picks, (size, face, None), BuiltWeld { bodies, notices });
            }
            // deep penetration (s, larger than the throat): the metal fused past the corner
            if let Some(&deep) = s.size.get("s") {
                let k = shrunk.unwrap_or(1.0);
                let used = match size {
                    FilletSize::Legs([z1, z2]) => FilletSize::Legs([z1 * k, z2 * k]),
                    FilletSize::Throat(a) => FilletSize::Throat(a * k),
                };
                if other_side {
                    notices.push(WeldNotice::PenetrationNotDrawn);
                } else {
                    let (fused, told) = with_fused_roots(&picks, parts, bodies, used, face, deep, ends != [End::Square; 2]);
                    bodies = fused;
                    notices.extend(told);
                }
            }
            for (bead, told) in narrow_own {
                bodies.push(bead);
                notices.extend(told);
            }
            // (the prisms only a fallback where the general builder took every pick)
            if quick_left.is_none() {
                bodies.extend(quick_bodies);
                notices.extend(lying_told);
                if !lying_sizes.is_empty() {
                    let rest = shrunk.filter(|_| shrunk_told).unwrap_or(1.0);
                    lying_sizes.extend(picks.iter().map(|pick| (*pick, rest)));
                    lying::sizes_told(&mut notices, &lying_sizes, parts, fillet_leg(s).unwrap_or(0.0));
                }
            }
            Ok((BuiltWeld { bodies, notices }, f.start.and_then(|st| start_pick(parts, &order, st))))
        }
        // two parts apart, several joints picked as pairs of faces (a tab's four sides through a
        // slot, T264): the fillet across the gap along each, one body wrapped round the corners
        // they meet at; each pair must be its joint's own two faces (two on one face name none)
        // or one part a little inside the other (W129: a plate 2 mm into a channel's web): the
        // joints the picks name, however many faces or edges are picked, each where the rising face
        // comes out of the other part
        Err(e @ (R::FacesApart { .. } | R::NoCorner { .. } | R::NoFace { .. })) if order.len() == 2 && !one_pick => {
            let pair = [parts[order[0]].1, parts[order[1]].1];
            let joints = find_sunk_joints(pair, DEFAULT_REACH_MM, sunk_depth(&asked, parts) + TOUCH)?;
            let named_by = |group: &[Picked]| {
                nearest(&joints, Some(JointKind::InsideCorner), group, order[0]).filter(|j| names_joint(j, group, order[0])).cloned()
            };
            let two_by_two = line.len() % 2 == 0 && line.iter().all(|p| !p.edge);
            // (a pair on one face names no joint: refused across a gap)
            let one_face = two_by_two && line.chunks(2).any(|g| matches!(g, [a, b] if (a.part, a.index) == (b.part, b.index)));
            // (the picks name the arrow side: the other side's joints are the ones asked, B14-2)
            let pairs: Option<Vec<FoundJoint>> = if two_by_two && !far { line.chunks(2).map(&named_by).collect() } else { None };
            let (by_picks, missed) = match pairs {
                Some(pairs) => (pairs, 0),
                None => {
                    let sunk: Vec<FoundJoint> = asked
                        .iter()
                        .filter_map(|pick| {
                            let group = joint_picks(pick, parts)?;
                            group.iter().all(|p| order.contains(&p.part)).then(|| named_by(&group))?
                        })
                        .filter(|j| !one_face || j.gap.iter().all(|g| *g < 0.0))
                        .collect();
                    let missed = unread + asked.len() - sunk.len();
                    (sunk, missed)
                }
            };
            if by_picks.is_empty() {
                return Err(e.into());
            }
            // (each joint picked on all its stretches, where an opening cuts it, B14-4)
            let mut by_joint: Vec<Vec<FoundJoint>> = Vec::new();
            let mut stops = Vec::new();
            for (k, joint) in by_picks.iter().enumerate() {
                let stretches = openings::mates(&joints, joint);
                if by_joint.iter().flatten().any(|one| stretches.contains(one)) {
                    continue;
                }
                stops.extend(openings::stop(k + 1, &openings::runs(&stretches)).map(WeldNotice::Fillet));
                by_joint.push(stretches);
            }
            // (one foot edge, or its wall, over a face in pieces is one joint, as over a face with an opening in it: W569)
            if let Some(one) = by_joint.first().and_then(|own| own.first()).cloned()
                && (line.len() == 1 || line.iter().all(|p| !p.edge))
                && by_joint.len() > 1
            {
                let all = by_joint.concat();
                let own = openings::in_line(&all, &one);
                if own.len() == all.len() {
                    stops = openings::stop(1, &openings::runs(&own)).map(WeldNotice::Fillet).into_iter().collect();
                    by_joint = vec![own];
                }
            }
            let chosen = by_joint.concat();
            let Some(legs) = chosen
                .iter()
                .map(|j| apart_legs(pair, j, size, (face, second_face)))
                .collect::<Option<Vec<f64>>>()
                .and_then(|l| l.into_iter().reduce(f64::min))
            else {
                return Err(e.into());
            };
            // (in the order of each joint's picks, for its root: W865)
            let used = if matches!(size, FilletSize::Throat(_)) { FilletSize::Legs([legs; 2]) } else { size };
            let legs = legs_by_part(size, legs, asked.first(), &order, parts);
            let halves = second_face.map(|second| (first_part(asked.first(), &order, parts), [face, second]));
            let own = if halves.is_some() { Contour::Flat } else { contour(s) };
            let options = FillOptions { run_out, face: own, second_face: None, depth: None };
            // one bead along `joints`, and what is told of it, once
            let bead = |joints: &[FoundJoint], ends: [End; 2], notices: &mut Vec<WeldNotice>| -> Result<Body> {
                let build = |legs: [f64; 2]| fillet_weld_between_joints_shaped(pair, joints, legs, &options, halves, s, level, ends);
                let mut told = Vec::new();
                let mut made = build(legs);
                // a leg past the edge of its face (a sunk plate shows less of its side): built with the
                // legs that end on it, the user told, as along one joint ([`fillet_apart`])
                if let Err(crate::weld_fillet_apart::FilletRefusal::LegPastFace { part, fits: Some(fits), .. }) = made
                    && let Some(on) = joints.first().and_then(|j| j.faces.get(part)).map(|face| face.part)
                {
                    let fitted = if legs[0] == legs[1] { [fits; 2] } else { std::array::from_fn(|k| if k == on { fits } else { legs[k] }) };
                    if let Ok(f) = build(fitted) {
                        let name = order.get(on).map(|&i| parts[i].0.to_owned()).unwrap_or_default();
                        told.push(WeldNotice::LegCapped { part: name, rising: part == 1, asked: legs[on], legs: fits });
                        made = Ok(f);
                    }
                }
                let f = made?;
                told.extend(f.notices.into_iter().map(WeldNotice::FilletApart));
                told.retain(|n| !notices.contains(n));
                notices.extend(told);
                for (at, mut crown) in f.crown {
                    // (the joint this is a stretch of, or a length, as the notices count them)
                    let same = |one: &FoundJoint| joints.get(at).is_some_and(|j| (one.faces, one.edge) == (j.faces, j.edge));
                    let own: Vec<usize> = by_joint.iter().position(|joint| joint.iter().any(same)).into_iter().collect();
                    corners::number(&mut crown, &own);
                    fillet_told(notices, [crown]);
                }
                Ok(f.body)
            };
            // From/To and lengths: each a bead of its own stretches of the joints (W511)
            let mut roots: Vec<Vec<[[f64; 3]; 2]>> = Vec::new();
            for own in &by_joint {
                let lines = own.iter().map(|joint| crate::weld_fillet_apart::root_of(pair, joint));
                roots.push(lines.collect::<std::result::Result<_, _>>()?);
            }
            let along = lengths::on_joints(s, parts, &order, &by_joint, &roots, shift, second)?;
            let (mut bodies, mut notices) = (Vec::new(), Vec::new());
            if row.is_none() {
                notices = stops;
                bodies.push(bead(&chosen, ends, &mut notices)?);
            }
            let mut laid = Vec::new();
            for (stretches, ends) in &along.lengths {
                let own: Vec<FoundJoint> = stretches.iter().filter_map(|&(k, span)| Some(cut(chosen.get(k)?, span))).collect();
                laid.push(bead(&own, *ends, &mut notices));
            }
            bodies.extend(beads_within_limit(laid, &mut notices)?);
            notices.extend(along.notices);
            if missed > 0 {
                notices.push(WeldNotice::PicksSkipped { count: missed });
            }
            // a penetration is fused past each joint's corner and across its opening, as at one joint (W865)
            if let Some(&deep) = s.size.get("s") {
                // (a click that made no joint has no root to miss)
                let made =
                    |pick: &&FilletPick| joint_picks(pick, parts).is_some_and(|group| by_picks.iter().any(|j| names_joint(j, &group, order[0])));
                let roots = asked.iter().filter(made).map(|pick| FusedRoot::of(pick, parts, used, face, deep)).collect();
                let (fused, told) = with_roots(roots, parts, bodies, ends != [End::Square; 2]);
                bodies = fused;
                notices.extend(told);
            }
            Ok((BuiltWeld { bodies, notices }, along.start))
        }
        // two parts apart, one joint picked: the fillet across the gap between them (flat faces
        // only for now); the gap builder takes one joint, so more picks keep the refusal
        Err(e @ (R::FacesApart { .. } | R::NoCorner { .. } | R::NoFace { .. })) if order.len() == 2 && one_pick => {
            let pair = [parts[order[0]].1, parts[order[1]].1];
            // an edge buried in the other part (SY21: the plate made 10 mm thicker under its web)
            // is looked for as deep as it lies: the bead goes where the rising face comes out of
            // that part, the overlap told (his ruling, 18 Dec)
            let depth = line
                .iter()
                .filter_map(|p| p.at)
                .filter(|&q| matches!(pair[1].classify_point(q.into()), Ok(solidcraft_kernel::PointClass::Inside)))
                .map(|q| distance(pair[1], q))
                .fold(0.0, f64::max);
            let joints = find_sunk_joints(pair, DEFAULT_REACH_MM.max(depth + 1.0), sunk_depth(&asked, parts) + TOUCH)?;
            // the picks name the arrow side: the other side is looked for by the two faces of the
            // corner behind the standing part, read above (B14-2: the arrow side's bead was laid again)
            let clicked = line.clone();
            let line = if far {
                let behind = picks.first().and_then(|pick| joint_picks(pick, parts));
                behind.ok_or(WeldBuildRefusal::WrongJoint(NO_FAR_CORNER_PICK))?.to_vec()
            } else {
                line
            };
            // with faces picked, only a corner of every one of them (SM26: a leg's face standing
            // over the plate took a cutout's side 10 mm along, which only the plate's picked face is in)
            let on_picked = |j: &&FoundJoint| {
                let faces: Vec<&Picked> = line.iter().filter(|p| !p.edge).collect();
                faces.iter().all(|p| j.faces.iter().any(|f| (f.part == 0) == (p.part == order[0]) && f.face == p.index))
            };
            // an edge picked names the corner along it: not one on the other side of the part
            // (FJ06: a hole under the picked side's toe gave the bead to the far side unasked)
            let along_edges =
                |j: &FoundJoint| line.iter().filter(|p| p.edge).filter_map(|p| p.at).all(|q| to_segment(q, j.path) <= DEFAULT_REACH_MM + TOUCH);
            let corner = nearest(&joints, Some(JointKind::InsideCorner), &line, order[0]).filter(on_picked).filter(|j| along_edges(j));
            // (of two corners along one edge the one its pick names: B33-11)
            let corner = edge_corner::named(&joints, corner, &line, picks.first(), &order, parts).or(corner);
            // picked where the parts are level with each other (a tube frame's flush sides): no
            // corner for a fillet to lie in, and the user is told which weld goes there
            let point = line.iter().find_map(|p| p.at);
            let off = |j: &FoundJoint| point.map_or(0.0, |q| to_segment(q, j.path));
            if let Some(flush) = nearest(&joints, Some(JointKind::Flush), &line, order[0])
                && corner.is_none_or(|c| off(flush) + 1.0 < off(c) || flush_corner::clicked(flush, &line, [off(flush), off(c)]))
                && (corner.is_none() || names_joint(flush, &line, order[0]))
            {
                // (a flush joint near two faces that are not its own: the outer faces of a corner)
                if !names_joint(flush, &line, order[0]) {
                    return Err(WeldBuildRefusal::Picks(
                        "the two faces picked make no inside corner with each other: click the edge in the corner to weld, or one face on each side of that corner",
                    ));
                }
                // (on a mitred frame's outside corner the nearest flush joint is its top's, a butt weld's)
                let outside = line.iter().any(|p| on_outside_seam(parts, p));
                return Err(WeldBuildRefusal::Picks(if outside || told::edge_joint(pair, flush, &joints) {
                    "the two parts are level with each other here (a flush joint), with no inside corner for a fillet: weld it as an edge weld"
                } else {
                    "the two parts are level with each other here (a flush joint), with no inside corner for a fillet: weld it as a butt weld"
                }));
            }
            // (one end further off than corners are looked for: read by the two faces, so that the gap
            // is told, and a From/To may keep to the end where the parts are close)
            let leaning = match picks.first().filter(|_| corner.is_none()) {
                Some(pick) => growing_joint(pick, parts, [order[0], order[1]])?,
                None => None,
            };
            let Some(joint) = corner.or(leaning.as_ref()) else {
                // no corner found across the gap: the gap named where it is past the standard's
                // (FG06), and the joint named where the gap builder cannot take it (FG09, FO55),
                // not "meet at no edge"
                within_gap(s, pair, "a fillet weld")?;
                // (parts that touch elsewhere: a web leaning on its foot's other edge, B9-5)
                if let Some(refused) = picks.first().map(|pick| foot_too_far(s, pick, parts, [order[0], order[1]])).transpose()?.flatten() {
                    return Err(refused);
                }
                if pair.iter().any(|b| b.is_surface()) {
                    return Err(WeldBuildRefusal::Picks("no edge of one surface body lies on the other part here: pick the edge that stands on it"));
                }
                if apart(pair[0], pair[1]) > GAP_SLACK {
                    if let Some(built) = curved_gap_side(s, parts, [order[0], order[1]], [&clicked, &line], &joints, far) {
                        return built;
                    }
                    // (measured at edge points, two parts touching along a round side read apart)
                    if walked_apart(pair, GAP_SLACK) <= TOUCH {
                        return Err(WeldBuildRefusal::Picks(
                            "the two parts touch along a rounded face, and no fillet can be laid between the two faces picked: pick the faces on the side where a corner is open, or weld it as a butt weld with a flare groove",
                        ));
                    }
                    return Err(WeldBuildRefusal::NotBuiltYet(
                        "a fillet across a gap where a face of the joint is curved (a tube standing off a plate): close the gap, or weld the faces where they touch",
                    ));
                }
                // (an edge wholly inside the other part, a flange pushed into a wall: the reason,
                // not "meet at no edge": B28-4)
                if depth > TOUCH {
                    return Err(WeldBuildRefusal::Picks(
                        "the picked edge lies inside the other part, with no corner in the open for a bead: move the parts so that they only touch",
                    ));
                }
                return Err(e.into());
            };
            let Some(legs) = apart_legs(pair, joint, size, (face, second_face)) else {
                return Err(e.into());
            };
            let stretches = openings::mates(&joints, joint);
            let mut built = fillet_apart_along(s, parts, &order, &stretches, legs, level, row.as_ref(), start, second)?;
            // pg2-1 #6: a penetration on a fillet across a gap, fused past the corner of the two
            // faces' planes as the direct build draws it, across the root opening as well
            if let Some(&deep) = s.size.get("s") {
                if other_side {
                    built.0.notices.push(WeldNotice::PenetrationNotDrawn);
                } else {
                    let beads = std::mem::take(&mut built.0.bodies);
                    let used = if matches!(size, FilletSize::Throat(_)) { FilletSize::Legs([legs; 2]) } else { size };
                    let (fused, told) = with_fused_roots(&picks, parts, beads, used, face, deep, ends != [End::Square; 2]);
                    built.0.bodies = fused;
                    built.0.notices.extend(told);
                }
            }
            Ok(built)
        }
        // edges of one part that no other part touches any more (SY20: a web moved 10 mm off its
        // plate): the nearest part and how far, past the fillet's gap limit, not "a point of joint
        // 1 lies on no face" (a part within DEFAULT_REACH_MM is in `order`, its gap judged above)
        Err(e @ (R::FacesApart { .. } | R::NoCorner { .. } | R::NoFace { .. })) if order.len() == 1 && line.iter().all(|p| p.edge) => {
            let points: Vec<[f64; 3]> = line.iter().filter_map(|p| p.at).collect();
            let gap = (0..parts.len())
                .filter(|&i| i != order[0])
                .map(|i| points.iter().map(|&q| distance_within(parts[i].1, q, NEIGHBOUR_REACH)).fold(f64::INFINITY, f64::min))
                .fold(f64::INFINITY, f64::min);
            match crate::weld_joints::max_gap(s, None) {
                Some(limit) if gap.is_finite() && gap > limit.mm + GAP_SLACK => Err(edge_alone(&points, order[0], gap, limit, parts)),
                _ => Err(e.into()),
            }
        }
        Err(e) => Err(leg_that_fits(&e).map_or_else(|| e.into(), |fits| WeldBuildRefusal::LegTooLarge { fits })),
    }
}

/// Why a fillet picked by edges of part `own` that lie beside no other part is refused; `near`: how far the
/// clicks are from the nearest one. The gap is the parts' own, not the click's: parts that touch elsewhere
/// have none, the edge only runs away from the joint (B37-19: a web's upright edge, "18.0 mm apart").
fn edge_alone(points: &[[f64; 3]], own: usize, near: f64, limit: crate::weld_joints::GapLimit, parts: &[(&str, &Body)]) -> WeldBuildRefusal {
    let gap = (0..parts.len())
        .filter(|&i| i != own && points.iter().any(|&q| !box_beyond(parts[i].1, q, NEIGHBOUR_REACH)))
        .map(|i| apart(parts[own].1, parts[i].1).min(walked_apart([parts[own].1, parts[i].1], limit.mm)))
        .fold(near, f64::min);
    if gap > limit.mm + GAP_SLACK {
        return WeldBuildRefusal::TooFarApart { gap, max: limit.mm, what: "a fillet weld", standard: limit.source };
    }
    WeldBuildRefusal::WrongJoint(
        "no inside corner with another part runs along the edge picked, so a fillet has no place there: pick the edge where one part stands on the other, or one face of each part",
    )
}

/// The most times a face of two halves is lowered to fit: each half once, and once more each where
/// lowering one changes what the other takes.
const MOST_HALVES_LOWERED: usize = 4;

/// A fillet built by `make` with a face of its own on each half: a half too high (or deep) for its
/// half of a narrow face is lowered to a little under the most the kernel says fits there, as the
/// one arc's crest is (Q135), and `told` says so. One arc is built as it is.
fn halves_to_fit<T>(
    (first, second): (FilletFace, Option<FilletFace>),
    told: &std::cell::RefCell<Vec<WeldNotice>>,
    make: impl Fn(FilletFace, Option<FilletFace>) -> std::result::Result<T, crate::weld_fillet::FilletRefusal>,
) -> std::result::Result<T, crate::weld_fillet::FilletRefusal> {
    told.take();
    let mut built = make(first, second);
    let Some(second) = second else { return built };
    let asked = [first, second];
    let mut used = asked;
    for _ in 0..MOST_HALVES_LOWERED {
        let Some((half, fits)) = built.as_ref().err().and_then(|e| half_that_fits(&e.to_string())) else { break };
        let size = 0.98 * fits;
        used[half] = match used[half] {
            FilletFace::Convex { height } if size < height => FilletFace::Convex { height: size },
            FilletFace::Concave { depth } if size < depth => FilletFace::Concave { depth: size },
            _ => break,
        };
        built = make(used[0], Some(used[1]));
    }
    if built.is_ok() {
        let lowered = ["first", "second"].into_iter().zip(asked.into_iter().zip(used)).filter_map(|(half, faces)| {
            let (shape, by, asked, used) = match faces {
                (FilletFace::Convex { height: asked }, FilletFace::Convex { height: used }) => ("convex", "high", asked, used),
                (FilletFace::Concave { depth: asked }, FilletFace::Concave { depth: used }) => ("concave", "deep", asked, used),
                _ => return None,
            };
            (used < asked).then(|| {
                WeldNotice::Curved(format!(
                    "The {half} half's {shape} face, {asked:.2} mm {by}, does not fit on this narrow weld: it is drawn {used:.2} mm {by}, the most that fits."
                ))
            })
        });
        told.borrow_mut().extend(lowered);
    }
    built
}

/// The half (0 the first, 1 the second) whose face the kernel refuses as too high in `why`, and the
/// most that fits there ("the largest first half's sagitta that fits is 0.232").
fn half_that_fits(why: &str) -> Option<(usize, f64)> {
    let (before, rest) = why.split_once(" half's sagitta that fits is ")?;
    let half = usize::from(before.ends_with("second"));
    let number: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    number.parse::<f64>().ok().filter(|v| *v > 0.0).map(|fits| (half, fits))
}

/// The most joints of one fillet tried one by one where the whole is too large for one of them
/// (each try is a build of that joint).
/// shortcut: past this many joints the whole weld is shrunk as before; raise it if a frame's
/// welds of more joints turn up with a sliver among them.
const MOST_JOINTS_ALONE: usize = 8;

/// The largest leg that fits, where `e` is the kernel's refusal of a fillet as too large and names
/// it ("the largest Leg that fits is 0.9999999405964032").
fn leg_that_fits(e: &crate::weld_fillet::FilletRefusal) -> Option<f64> {
    let crate::weld_fillet::FilletRefusal::Kernel(KernelError::TooLarge(why)) = e else { return None };
    let number: String = why.split("eg that fits is ").nth(1)?.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    number.parse::<f64>().ok().filter(|v| *v > 0.0)
}

/// The joint `pick` names between the two parts `pair` where the gap across it grows by more than
/// [`TOUCH`] from one end to the other: as found within a fillet's reach, else, where one end stands
/// further off, the flattest corner of its two faces (not the web's upright edge). `None` for any
/// other joint.
fn growing_joint(pick: &FilletPick, parts: &[(&str, &Body)], pair: [usize; 2]) -> Result<Option<FoundJoint>> {
    let Some(group) = joint_picks(pick, parts) else { return Ok(None) };
    let [p, q] = group;
    if p.part == q.part
        || !group.iter().all(|p| pair.contains(&p.part))
        || !crate::weld_fillet::no_edge_between([parts[p.part].1, parts[q.part].1], [p.index, q.index])
    {
        return Ok(None);
    }
    let bodies = pair.map(|i| parts[i].1);
    let names = |j: &FoundJoint| names_joint(j, &group, pair[0]);
    let joints = find_joints(bodies, DEFAULT_REACH_MM)?;
    let joint = match nearest(&joints, Some(JointKind::InsideCorner), &group, pair[0]).filter(|j| names(j)) {
        Some(joint) => Some(joint.clone()),
        None => {
            let steep = |j: &FoundJoint| (j.gap[1] - j.gap[0]).abs() / run_length(j.path);
            let corners = crate::weld_joints::corners_within(bodies, NEIGHBOUR_REACH)?.into_iter();
            corners.filter(|j| names(j) && j.gap[0].min(j.gap[1]) <= DEFAULT_REACH_MM).min_by(|a, b| steep(a).total_cmp(&steep(b)))
        }
    };
    Ok(joint.filter(|j| (j.gap[1] - j.gap[0]).abs() > TOUCH && j.gap[0].max(j.gap[1]) > TOUCH))
}

/// The refusal naming the gap of the joint `pick` names between the two parts `pair`, where its rising face
/// ends further off the other part than a fillet bridges, all along. `None` for any other joint.
fn foot_too_far(s: &WeldSettings, pick: &FilletPick, parts: &[(&str, &Body)], pair: [usize; 2]) -> Result<Option<WeldBuildRefusal>> {
    let Some(group) = joint_picks(pick, parts).filter(|group| group.iter().all(|p| pair.contains(&p.part))) else { return Ok(None) };
    let Some(limit) = crate::weld_joints::max_gap(s, None) else { return Ok(None) };
    let corners = crate::weld_joints::corners_within(pair.map(|i| parts[i].1), NEIGHBOUR_REACH)?;
    let gap = corners.iter().filter(|j| names_joint(j, &group, pair[0])).map(|j| j.gap[0].min(j.gap[1])).reduce(f64::min);
    Ok(gap
        .filter(|gap| *gap > limit.mm + GAP_SLACK)
        .map(|gap| crate::weld_fillet_apart::FilletRefusal::GapPastStandard { gap, limit: limit.mm, standard: limit.source }.into()))
}

/// The throat of a flat fillet for each mm of its equal legs in the corner θ of two faces with the outward normals `n`
/// and `m`, which open by 180° less θ: cos(θ / 2) = √((1 - n·m) / 2).
pub(crate) fn throat_per_leg(n: [f64; 3], m: [f64; 3]) -> f64 {
    ((1.0 - dot(n, m)) / 2.0).max(0.0).sqrt()
}

/// The equal legs of a fillet of `size` along `joint` between the two parts `pair`, its face one arc or
/// two halves, for the gap builder; None for a joint it cannot take (faces not planar, or parallel).
fn apart_legs(pair: [&Body; 2], joint: &FoundJoint, size: FilletSize, (face, second): (FilletFace, Option<FilletFace>)) -> Option<f64> {
    match size {
        FilletSize::Legs([z, _]) => Some(z),
        // the throat's equal legs at the corner's own angle θ, as the direct build takes them:
        // (a + a concave face's depth) / cos(θ / 2) (a·√2 only at 90°; a sloped frame member
        // stands at 30-60°)
        FilletSize::Throat(a) => {
            let normal = |f: crate::weld_joints::PartFace| pair[f.part].face_plane_normal(f.face).ok().flatten().map(|n| n.value);
            let [on, rising] = joint.faces;
            let (n, m) = (normal(on)?, normal(rising)?);
            let half = throat_per_leg(n, m);
            if half < 1e-6 {
                return None;
            }
            if let Some(second) = second {
                // (a half too high or deep is told by the builder, at the legs it lays)
                let angle = 2.0 * half.min(1.0).det_acos();
                let faces = float_fill::halves_that_fit(size, angle, [face, second], &mut Vec::new());
                return lying::legs_of_halves(size, angle, faces).map(|[leg, _]| leg);
            }
            let dip = if let FilletFace::Concave { depth } = face { depth } else { 0.0 };
            Some((a + dip) / half)
        }
    }
}

/// Whether the two flat faces of joint `pick` meet at no edge (parts standing apart): the gap builder's.
fn stand_apart(pick: &FilletPick, parts: &[(&str, &Body)]) -> bool {
    joint_faces(pick, parts).is_some_and(|(_, on)| crate::weld_fillet::no_edge_between([parts[on[0].0].1, parts[on[1].0].1], [on[0].1, on[1].1]))
}

/// The legs of `size` on the two parts `order` names, for the gap builder: `equal` on both, or the two
/// given, the first on the part of the face `pick` names first ([`FilletPick::Faces`]).
fn legs_by_part(size: FilletSize, equal: f64, pick: Option<&FilletPick>, order: &[usize], parts: &[(&str, &Body)]) -> [f64; 2] {
    let FilletSize::Legs([z1, z2]) = size else { return [equal; 2] };
    if first_part(pick, order, parts) == 1 { [z2, z1] } else { [z1, z2] }
}

/// Which of the two parts `order` names (0 or 1) has the face `pick` names first: z1 and the first half's
/// face lie there.
fn first_part(pick: Option<&FilletPick>, order: &[usize], parts: &[(&str, &Body)]) -> usize {
    let first = pick.and_then(|pick| joint_faces(pick, parts)).map(|(_, on)| on[0].0);
    usize::from(first.is_some() && first == order.get(1).copied())
}

/// The fillet of `legs` (its own two where the weld's are unequal, [`legs_by_part`]), with the weld's
/// blended toes and end shapes, along `joint` between the two parts `order` names, by the gap
/// builder: whole, or in `row`'s intermittent lengths (T345) laid from `start`, each length the
/// joint cut to it (a web longer than its base: the stretch over the base); and the start chosen
/// afresh. `second`: the other side's row.
#[allow(clippy::too_many_arguments)]
fn fillet_apart(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    order: &[usize],
    joint: &FoundJoint,
    legs: f64,
    level: Level,
    row: Option<&LengthRow>,
    start: Option<(&Body, usize)>,
    second: bool,
) -> Result<(BuiltWeld, Option<WeldPick>)> {
    fillet_apart_along(s, parts, order, std::slice::from_ref(joint), legs, level, row, start, second)
}

/// What is said of a weld's lengths left out for the gap there ([`beads_within_limit`]).
const NO_BEAD_ON: &str = "lengths carry no bead";

/// The beads `laid` of a weld's stretches or lengths across a gap. One that lies all along where the gap is
/// past the standard's limit carries none, the user told why, as long as another one does.
fn beads_within_limit(laid: Vec<Result<Body>>, notices: &mut Vec<WeldNotice>) -> Result<Vec<Body>> {
    use crate::weld_fillet_apart::FilletRefusal as Apart;
    let (all, mut bodies, mut past) = (laid.len(), Vec::new(), Vec::new());
    for bead in laid {
        match bead {
            Err(why @ WeldBuildRefusal::FilletApart(Apart::GapPastStandard { .. } | Apart::GapGrowsPast { .. })) => past.push(why),
            bead => bodies.push(bead?),
        }
    }
    let count = past.len();
    let Some(why) = past.into_iter().next() else { return Ok(bodies) };
    if bodies.is_empty() {
        return Err(why);
    }
    notices.push(WeldNotice::Curved(format!("{count} of the weld's {all} {NO_BEAD_ON}: {}", in_plain_words(&why))));
    Ok(bodies)
}

/// [`fillet_apart`] along `stretches` of one joint on one line, in order, an opening between each two
/// ([`openings::mates`]): one path over them all, the bead on the stretches (B14-4).
#[allow(clippy::too_many_arguments)]
fn fillet_apart_along(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    order: &[usize],
    stretches: &[FoundJoint],
    legs: f64,
    level: Level,
    row: Option<&LengthRow>,
    start: Option<(&Body, usize)>,
    second: bool,
) -> Result<(BuiltWeld, Option<WeldPick>)> {
    let pair = match order {
        [a, b, ..] => [parts[*a].1, parts[*b].1],
        _ => return Err(WeldBuildRefusal::Picks("a fillet across a gap needs two parts")),
    };
    let joints = fillet_joints(&picked(s, "line", parts)?, parts).0;
    let legs = legs_by_part(fillet_size(s)?, legs, joints.first(), order, parts);
    let (face, second_face) = fillet_faces(s);
    let halves = second_face.map(|second| (first_part(joints.first(), order, parts), [face, second]));
    let own = if halves.is_some() { Contour::Flat } else { contour(s) };
    let run_out = s.blend_toes.then(|| s.overlap.unwrap_or(BLEND_OVERLAP));
    let shapes = if s.all_around { [End::Square; 2] } else { end_shapes(s) };
    let options = FillOptions { run_out, face: own, second_face: None, depth: None };
    // a convex face too high for a sharp corner's narrow face: built at the height that fits, the
    // user told (Q135)
    use crate::weld_fillet_apart::FilletRefusal as Apart;
    let one = |joint: &FoundJoint, ends: [End; 2], notices: &mut Vec<WeldNotice>| -> Result<Body> {
        let lay = |legs: [f64; 2], options: &FillOptions| fillet_weld_between_shaped(pair, joint, legs, options, halves, s, level, ends);
        let mut used = legs;
        let mut built = lay(used, &options);
        // a leg past the edge of its face (pg2-3: a tab 3 mm proud of its slot, legs of 4.24):
        // built with the legs that end on it, the user told (Q135); of two
        // unequal legs each may run past its own face
        let first = built.as_ref().err().cloned();
        let mut capped: Vec<(usize, WeldNotice)> = Vec::new();
        for _ in 0..2 {
            let Err(Apart::LegPastFace { part, fits: Some(fits), .. }) = &built else { break };
            let (part, fits) = (*part, *fits);
            let Some(on) = joint.faces.get(part).map(|face| face.part) else { break };
            let name = order.get(on).map(|&i| parts[i].0.to_owned()).unwrap_or_default();
            capped.retain(|(at, _)| legs[0] != legs[1] && *at != on);
            capped.push((on, WeldNotice::LegCapped { part: name, rising: part == 1, asked: legs[on], legs: fits }));
            if legs[0] == legs[1] {
                used = [fits; 2];
            } else {
                used[on] = fits;
            }
            built = lay(used, &options);
        }
        if let (Err(Apart::LegPastFace { .. }), Some(first)) = (&built, first) {
            return Err(first.into());
        }
        for (_, notice) in capped {
            if !notices.contains(&notice) {
                notices.push(notice);
            }
        }
        let f = match (built, options.face) {
            (Err(Apart::Fill { fit: Some(height), .. }), Contour::Convex { height: asked }) if height > 0.0 && height < asked => {
                let notice = WeldNotice::FaceHeightReduced { asked, height };
                if !notices.contains(&notice) {
                    notices.push(notice);
                }
                lay(used, &FillOptions { face: Contour::Convex { height }, ..options })?
            }
            (built, _) => built?,
        };
        for n in f.notices.into_iter().map(WeldNotice::FilletApart) {
            if !notices.contains(&n) {
                notices.push(n);
            }
        }
        fillet_told(notices, f.crown.into_iter().map(|(_, n)| n));
        Ok(f.body)
    };
    let runs = openings::runs(stretches);
    let [Some([a, _]), Some([_, b])] = [runs.first(), runs.last()].map(|run| run.map(|run| run.ends)) else {
        return Err(WeldBuildRefusal::Picks("a fillet across a gap needs a joint"));
    };
    let length = run_length([a, b]);
    let path = WeldNotice::PathLength { length };
    let Some(row) = row else {
        let mut notices = Vec::new();
        // two different ends: which is the start's is read from the weld's saved start (W123)
        let (chosen, turned) = if shapes[0] == shapes[1] {
            (None, false)
        } else {
            let (_, chosen, _, turned) = crate::weld_fillet::from_start(start, &pair, Vec::new(), [Vec3::from(a), Vec3::from(b)])?;
            (chosen, turned)
        };
        let shapes = if turned { [shapes[1], shapes[0]] } else { shapes };
        let laid: Vec<Result<Body>> = stretches.iter().map(|joint| one(joint, shapes, &mut notices)).collect();
        let bodies = beads_within_limit(laid, &mut notices)?;
        notices.extend(openings::stop(1, &runs).map(WeldNotice::Fillet));
        notices.push(path);
        return Ok((BuiltWeld { bodies, notices }, chosen.and_then(|st| start_pick(parts, order, st))));
    };
    let mut told = Vec::new();
    let laid = crate::weld_fillet::row_spans(row, length, 1, &mut told)?;
    let ends = [Vec3::from(a), Vec3::from(b)];
    let (laid, chosen, run, turned) = crate::weld_fillet::from_start(start, &pair, laid, ends)?;
    let mut notices: Vec<WeldNotice> = told.into_iter().map(|n| row_told(s, n)).chain([path]).collect();
    let run = run.map(|p| [p.x, p.y, p.z]);
    if s.extent.is_some() {
        notices.push(WeldNotice::PathRun { ends: run });
    }
    if s.spans.is_some() {
        notices.push(sections_told(run, crate::weld_fillet::placed_sections(&laid, ends, length, turned), second));
    }
    let mut beads = Vec::new();
    // each length has the weld's end shapes, or its own where set (6d)
    let shapes = if turned { [shapes[1], shapes[0]] } else { shapes };
    let spans = laid.iter().filter(|l| !l.skip).map(|l| (l.span, [l.ends[0].unwrap_or(shapes[0]), l.ends[1].unwrap_or(shapes[1])]));
    if let [joint] = stretches {
        for (span, ends) in spans {
            beads.push(one(&cut(joint, span), ends, &mut notices));
        }
    } else {
        let (mut pieces, mut shaped, mut asked) = (Vec::new(), Vec::new(), 0.0);
        for (span, ends) in spans {
            asked += (span[1] - span[0]) * length;
            for (joint, own) in stretches.iter().zip(openings::cut(&runs, &[span])) {
                pieces.extend(own.into_iter().map(|span| cut(joint, span)));
            }
            shaped.resize(pieces.len(), ends);
        }
        notices.extend(openings::told(1, asked, &openings::runs(&pieces))?.map(WeldNotice::Fillet));
        for (piece, ends) in pieces.iter().zip(shaped) {
            beads.push(one(piece, ends, &mut notices));
        }
    }
    let bodies = beads_within_limit(beads, &mut notices)?;
    Ok((BuiltWeld { bodies, notices }, chosen.and_then(|st| start_pick(parts, order, st))))
}

/// The start the arrow side's lengths of the fillet `s` would choose, for the other side alone, so that
/// both sides of a joint are measured from the same end: read from a short length laid there. `None`
/// with a start saved, for a weld built whole, and where the arrow side takes no bead.
fn arrow_start(s: &WeldSettings, parts: &[(&str, &Body)], level: Level) -> Option<WeldPick> {
    if s.picks.contains_key("start") || row_of(s, 0.0, false).is_none() {
        return None;
    }
    let short = [0.0, fillet_leg(s)?];
    let one = WeldSettings { extent: Some(short), spans: None, sections: Vec::new(), ends: "square".into(), last_end: None, ..s.clone() };
    fillet_side(&one, parts, level, false, None, 0.0, false).ok()?.1
}

/// `s` with the start `start` one side of the weld chose afresh, not saved yet, for its other side's
/// lengths to be laid from the same end, as they are once it is saved.
fn starting_at(s: &WeldSettings, start: Option<&WeldPick>) -> WeldSettings {
    let mut same = s.clone();
    same.picks.extend(start.map(|pick| ("start".to_owned(), vec![pick.clone()])));
    same
}

/// `more` of a fillet's notices added to `told`, those of a convex face, or of a half of it, once a joint: the gap
/// builder tells them at the legs it lays.
fn fillet_told(told: &mut Vec<WeldNotice>, more: impl IntoIterator<Item = FilletNotice>) {
    let of = |n: &FilletNotice| match n {
        FilletNotice::ConvexityPastStandard { joint, half, .. } => Some((false, *joint, *half)),
        FilletNotice::ToeAngleUnderStandard { joint, half, .. } => Some((true, *joint, *half)),
        _ => None,
    };
    for n in more {
        let again = |told: &WeldNotice| matches!(told, WeldNotice::Fillet(told) if of(told) == of(&n));
        if of(&n).is_none() || !told.iter().any(again) {
            told.push(WeldNotice::Fillet(n));
        }
    }
}

/// A fillet's notice as the weld `s` tells it: a From/To alone is no row of lengths, and running past
/// the path's end is told as the other builders tell it (B11-10); not reaching a joint at all is its own.
fn row_told(s: &WeldSettings, n: crate::weld_fillet::FilletNotice) -> WeldNotice {
    match n {
        crate::weld_fillet::FilletNotice::RowPastJoint { length, built, .. } if s.spans.is_none() && built > 0 => {
            WeldNotice::ExtentPastEnd { length }
        }
        n => WeldNotice::Fillet(n),
    }
}

/// The start a fillet's intermittent lengths chose afresh ([`crate::weld_fillet::RowStart`], its
/// part a place in `order`), as a face pick on its part for the weld to save.
fn start_pick(parts: &[(&str, &Body)], order: &[usize], st: crate::weld_fillet::RowStart) -> Option<WeldPick> {
    let (name, _) = parts[*order.get(st.part)?];
    Some(WeldPick {
        point: None,
        edge: None,
        face: Some(st.at),
        body: Some(name.to_owned()),
        index: Some(st.face),
        name: None,
        from_edges: None,
        source: None,
    })
}

/// What a weld's From/To and intermittent lengths keep of a straight run ([`extent_on`]).
struct Extent {
    /// Each length's start and end, as fractions of the run from its first end; the ones left
    /// out are not here (6d).
    spans: Vec<[f64; 2]>,
    /// Each of `spans`' own end shapes where set (6d), swapped with them when turned.
    ends: Vec<[Option<End>; 2]>,
    /// The start chosen afresh, for the weld to save.
    start: Option<WeldPick>,
    /// The weld starts at the run's last end: the spans are laid from there.
    turned: bool,
    notices: Vec<WeldNotice>,
}

impl Extent {
    /// From the first length's start to the last one's end.
    fn hull(&self) -> [f64; 2] {
        let lo = self.spans.iter().map(|s| s[0]).fold(f64::INFINITY, f64::min);
        let hi = self.spans.iter().map(|s| s[1]).fold(f64::NEG_INFINITY, f64::max);
        if lo < hi { [lo, hi] } else { [0.0, 1.0] }
    }
}

/// The lengths of the straight run `ends` a weld keeps ([`row_of`]: its intermittent lengths
/// within its From/To, or its From/To alone), laid from the end its saved `start` pick touches as
/// an intermittent fillet's lengths are (T345); a start chosen afresh is a face of the parts
/// `order` names. None: the weld is built whole.
fn extent_on(s: &WeldSettings, parts: &[(&str, &Body)], order: &[usize], ends: [[f64; 3]; 2]) -> Result<Option<Extent>> {
    let Some(row) = row_of(s, 0.0, false) else { return Ok(None) };
    let run = run_length(ends);
    let mut told = Vec::new();
    let laid = crate::weld_fillet::row_spans(&row, run, 1, &mut told)?;
    let start = picked(s, "start", parts)?.first().map(|p| (parts[p.part].1, p.index));
    let bodies: Vec<&Body> = order.iter().map(|&i| parts[i].1).collect();
    let ends = [Vec3::from(ends[0]), Vec3::from(ends[1])];
    let (laid, chosen, from, turned) = crate::weld_fillet::from_start(start, &bodies, laid, ends)?;
    let from = from.map(|p| [p.x, p.y, p.z]);
    let mut notices = Vec::new();
    if s.extent.is_some() {
        notices.push(WeldNotice::PathRun { ends: from });
    }
    if s.spans.is_some() {
        notices.push(sections_told(from, crate::weld_fillet::placed_sections(&laid, ends, run, turned), false));
    }
    if s.spans.is_some() {
        notices.extend(told.into_iter().map(WeldNotice::Fillet));
    } else if !told.is_empty() {
        notices.push(WeldNotice::ExtentPastEnd { length: run });
    }
    let built: Vec<&crate::weld_fillet::Laid> = laid.iter().filter(|l| !l.skip).collect();
    Ok(Some(Extent {
        spans: built.iter().map(|l| l.span).collect(),
        ends: built.iter().map(|l| l.ends).collect(),
        start: chosen.and_then(|st| start_pick(parts, order, st)),
        turned,
        notices,
    }))
}

/// The lengths of a row in space as told to the Weld panel (6d), along `run` from the end they
/// are measured from; `second`: the other side's row.
fn sections_told(run: [[f64; 3]; 2], sections: Vec<crate::weld_fillet::PlacedSection>, second: bool) -> WeldNotice {
    WeldNotice::Sections { run, sections: sections.into_iter().map(|p| crate::weld_fillet::PlacedSection { other_side: second, ..p }).collect() }
}

/// Leaves one of the `notices` that the throat is less where the parts open wider or stand apart: the least of the weld's joints and
/// sides, against the throat `s` asks for (a joint closed for its builder was asked for a larger one). None where it has that.
fn least_throat_told(s: &WeldSettings, notices: &mut Vec<WeldNotice>) {
    let own = match fillet_size(s) {
        Ok(FilletSize::Throat(a)) if s.weld_type == "fillet" && s.sides_apart().is_none() => Some(a),
        _ => None,
    };
    let throat = |n: &WeldNotice| match n {
        WeldNotice::Fillet(FilletNotice::ThroatThinner { throat, .. } | FilletNotice::ThroatAcrossGap { throat, .. }) => Some(*throat),
        _ => None,
    };
    let Some(least) = notices.iter().filter_map(throat).min_by(f64::total_cmp) else { return };
    let mut told = false;
    notices.retain_mut(|n| {
        let WeldNotice::Fillet(FilletNotice::ThroatThinner { throat, asked, .. } | FilletNotice::ThroatAcrossGap { throat, asked, .. }) = n else {
            return true;
        };
        *asked = own.unwrap_or(*asked);
        let kept = !told && *throat <= least && *asked - *throat > GAP_SLACK;
        told |= kept;
        kept
    });
}
/// The length of the straight run `[a, b]`.
fn run_length([a, b]: [[f64; 3]; 2]) -> f64 {
    let d = vsub(b, a);
    dot(d, d).sqrt()
}

/// A bead that is one section carried straight from one square end to the other
/// ([`StraightBead::of`]): each length of it is that section carried over the length, where cutting
/// a length out of the bead is two booleans.
struct StraightBead {
    /// The section's plane, square to the bead's run.
    plane: Plane,
    section: Vec<Region2>,
    /// How far along the run (from the model's origin) the plane lies, and the bead's two ends.
    at: f64,
    ends: [f64; 2],
}

impl StraightBead {
    /// `body` as a straight bead along the unit `dir`: each of its faces flat and square to `dir` at
    /// one of its ends, or proved straight along `dir` ([`Body::face_straying`]) from the one end to
    /// the other, one line or arc of the section each. `None` for any other (a shaped end, a notch,
    /// a bend): the kernel cuts that one.
    fn of(body: &Body, dir: [f64; 3]) -> Option<Self> {
        let zone = crate::weld_groove::zone_tolerance().ok()?;
        let edges = body.edge_faces_and_points();
        let along = |p: &Vec3| dot([p.x, p.y, p.z], dir);
        let (lo, hi) =
            edges.iter().flat_map(|(_, pts)| pts.iter().map(along)).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), t| (lo.min(t), hi.max(t)));
        // which ends each face has an edge at, and whether it has one that runs from end to end
        let mut seen = vec![[false; 3]; body.face_count()];
        for (fs, pts) in &edges {
            let at = |end: f64| !pts.is_empty() && pts.iter().all(|p| (along(p) - end).abs() <= zone);
            let run = matches!(pts[..], [p, q] if (along(&p) - along(&q)).abs() >= hi - lo - 2.0 * zone);
            let which = if at(lo) {
                0
            } else if at(hi) {
                1
            } else if run {
                2
            } else {
                return None;
            };
            for &f in fs {
                seen.get_mut(f as usize)?[which] = true;
            }
        }
        let mut sides = 0;
        for (f, seen) in seen.iter().enumerate() {
            let square = || body.face_plane_normal(f).ok().flatten().is_some_and(|n| dot(n.value, dir).abs() > 1.0 - 1e-9);
            let straight = || body.face_straying(f, dir).ok().flatten().is_some_and(|by| by <= zone);
            if matches!(seen, [true, false, false] | [false, true, false]) {
                if !square() {
                    return None;
                }
            } else if straight() {
                sides += 1;
            } else {
                return None;
            }
        }
        let p = edges.iter().find_map(|(_, pts)| pts.first())?;
        let at = (lo + hi) / 2.0;
        let plane = Plane::from_normal(Vec3::from(vadd([p.x, p.y, p.z], vscale(dir, at - along(p)))), Vec3::from(dir))?;
        let section = solidcraft_kernel::plane_section_regions(body, &plane, 1e-6).ok()?;
        // (a section read back in more pieces than the bead has sides would give it more faces)
        let pieces: usize = section.iter().flat_map(|r| std::iter::once(&r.outer).chain(&r.holes)).map(|l| l.segs.len()).sum();
        (pieces == sides && sides > 0).then_some(Self { plane, section, at, ends: [lo, hi] })
    }

    /// The bead from `from` to `to` along its run, held to its ends; `whole` where that is all of it,
    /// `None` where nothing of it lies between.
    fn between(&self, whole: &Body, from: f64, to: f64) -> Result<Option<Body>> {
        // (as the kernel's cut takes a bead that ends on the plane: whole, or none of it)
        const HAIR: f64 = 1e-6;
        let [lo, hi] = self.ends;
        if from <= lo + HAIR && to >= hi - HAIR {
            return Ok(Some(whole.clone()));
        }
        let (from, to) = (from.max(lo), to.min(hi));
        if to - from <= HAIR {
            return Ok(None);
        }
        Ok(Some(extrude_planar_regions(&self.plane, &self.section, from - self.at, to - self.at)?))
    }
}

/// What of `bodies` lies between the planes square to the unit `dir` through the two points of each
/// of `spans` (none: no plane that end), one length after another.
fn lengths_between(bodies: &[Body], dir: [f64; 3], spans: &[[Option<[f64; 3]>; 2]]) -> Result<Vec<Body>> {
    let across = |p: [f64; 3]| {
        Plane::from_normal(Vec3::from(p), Vec3::from(dir)).ok_or(WeldBuildRefusal::NotBuiltYet("a From/To across a run with no direction"))
    };
    let straight: Vec<Option<StraightBead>> = bodies.iter().map(|b| StraightBead::of(b, dir)).collect();
    let mut out = Vec::new();
    for &[from, to] in spans {
        for (body, straight) in bodies.iter().zip(&straight) {
            if let Some(bead) = straight {
                let level = |p: Option<[f64; 3]>, none: f64| p.map_or(none, |p| dot(p, dir));
                out.extend(bead.between(body, level(from, f64::NEG_INFINITY), level(to, f64::INFINITY))?);
                continue;
            }
            let mut kept = Some(body.clone());
            for (end, after) in [(from, true), (to, false)] {
                if let (Some(b), Some(p)) = (&kept, end) {
                    kept = solidcraft_kernel::half_space(b, &across(p)?, after)?.0;
                }
            }
            out.extend(kept);
        }
    }
    Ok(out)
}

/// `bodies` cut across the straight run `ends` to each of `spans`, fractions `[s, e]` of it:
/// intermittent lengths, each a piece of its own.
fn cut_to_spans(bodies: Vec<Body>, ends: [[f64; 3]; 2], spans: &[[f64; 2]]) -> Result<Vec<Body>> {
    let d = vsub(ends[1], ends[0]);
    let Some(dir) = vunit(d) else { return Ok(spans.iter().flat_map(|_| bodies.iter().cloned()).collect()) };
    let at = |t: f64| vadd(ends[0], vscale(d, t));
    let spans: Vec<[Option<[f64; 3]>; 2]> = spans.iter().map(|&[s, e]| [(s > 0.0).then(|| at(s)), (e < 1.0).then(|| at(e))]).collect();
    lengths_between(&bodies, dir, &spans)
}

/// The straight run a bead built whole lies along: its longest straight edge's line, from end to
/// end of `bodies` along it. None where it has no straight edge, or long straight edges that are
/// not parallel (a bent groove, which From/To does not cut yet).
fn bead_run(bodies: &[Body]) -> Option<[[f64; 3]; 2]> {
    let mut points = Vec::new();
    let mut straight = Vec::new();
    for body in bodies {
        for (_, pts) in body.edge_faces_and_points() {
            let p: Vec<[f64; 3]> = pts.iter().map(|v| [v.x, v.y, v.z]).collect();
            if let (Some(&a), Some(&b)) = (p.first(), p.last()) {
                let len = dot(vsub(b, a), vsub(b, a)).sqrt();
                if len > 1e-6 && p.iter().all(|&q| to_segment(q, [a, b]) <= 1e-6 * len.max(1.0)) {
                    straight.push((a, b, len));
                }
            }
            points.extend(p);
        }
    }
    let &(a, b, longest) = straight.iter().max_by(|x, y| x.2.total_cmp(&y.2))?;
    let dir = vunit(vsub(b, a))?;
    // shortcut: a bead shorter than it is wide reads its run across; From/To is set on long welds
    let parallel = |p: [f64; 3], q: [f64; 3]| vunit(vsub(q, p)).is_some_and(|u| dot(u, dir).abs() > 1.0 - 1e-9);
    if !straight.iter().filter(|x| x.2 > 0.5 * longest).all(|&(p, q, _)| parallel(p, q)) {
        return None;
    }
    let (lo, hi) = points.iter().map(|&q| dot(vsub(q, a), dir)).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), t| (lo.min(t), hi.max(t)));
    Some([vadd(a, vscale(dir, lo)), vadd(a, vscale(dir, hi))])
}

/// A butt weld's From/To and intermittent lengths: its bead, built whole, cut to them along the
/// groove's straight run, and the start chosen afresh. A groove with no straight run (round tubes
/// end to end, a bent groove) is built whole, with a notice.
fn butt_extent(s: &WeldSettings, parts: &[(&str, &Body)], built: &mut BuiltWeld) -> Result<Option<WeldPick>> {
    // a ring (round a slot, all around) has no straight run to lay From/To along: built whole
    // (nor has a groove round a bend one, though its longest edges are straight: W126)
    // (a groove whose section changes along the joint is laid in its lengths already and tells the
    // joint's whole run, which they are counted along: [`butt_lengths`])
    let told = built.notices.iter().find_map(|n| if let WeldNotice::PathRun { ends } = n { Some(*ends) } else { None });
    built.notices.retain(|n| !matches!(n, WeldNotice::PathRun { .. }));
    // (nor has one whose course is told, round an axis past a hole: B46-8)
    let course = built.notices.iter().any(|n| matches!(n, WeldNotice::PathCourse { .. }));
    // (a capped one round a slot is no ring by its faces: told by its picks)
    let slot = !round_groove::butt_slots(parts, &picked(s, "groove", parts)?).0.is_empty();
    let straight = || bead_run(&built.bodies).filter(|_| !course && !slot && !rings(&built.bodies) && !lengths::bends(s, parts, &built.bodies));
    let Some(ends) = told.or_else(straight) else {
        row_not_shown(s, &mut built.notices);
        return Ok(None);
    };
    built.notices.push(WeldNotice::PathLength { length: run_length(ends) });
    if row_of(s, 0.0, false).is_none() {
        return Ok(None);
    }
    let order = named(&[&picked(s, "groove", parts)?]);
    let Some(extent) = extent_on(s, parts, &order, ends)? else { return Ok(None) };
    built.bodies = cut_to_spans(std::mem::take(&mut built.bodies), ends, &extent.spans)?;
    built.notices.extend(extent.notices);
    Ok(extent.start)
}

/// The groove faces `faces` of plate `body`, `outer` its arrow side, with its other flat faces in
/// their planes looking the same way and its other round ones on their cylinders (a U's or a J's): a
/// wall that a notch right through the plate cuts in pieces, which share no edge, so that one piece's
/// pick names one (W96). A T's through part, its arrow side its one groove face, as it is.
fn wall_pieces(body: &Body, faces: &[usize], outer: usize) -> Vec<usize> {
    if faces.contains(&outer) {
        return faces.to_vec();
    }
    let flat = |f: usize| -> Option<([f64; 3], [f64; 3])> {
        let o = body.planar_face(f)?.origin;
        Some((body.face_plane_normal(f).ok().flatten()?.value, [o.x, o.y, o.z]))
    };
    let walls: Vec<([f64; 3], [f64; 3])> = faces.iter().filter_map(|&f| flat(f)).collect();
    // (in one plane as a bent plate's end faces are: [`bent_end`])
    let in_line = |f: usize| flat(f).is_some_and(|(n, o)| walls.iter().any(|&(m, p)| dot(n, m) > 1.0 - 1e-9 && dot(vsub(o, p), m).abs() < 1e-6));
    let round = |f: usize| match face_surface(body, f)? {
        FaceSurface::Cylinder { origin, axis, radius } => Some(((origin, axis.vec()), radius)),
        _ => None,
    };
    let skins: Vec<_> = faces.iter().filter_map(|&f| round(f)).collect();
    let same = |a: &((Vec3, Vec3), f64), b: &((Vec3, Vec3), f64)| cad_geom::about_line::same_line(a.0, b.0, 1e-6, 1e-6) && (a.1 - b.1).abs() < 1e-6;
    let on_skin = |f: usize| round(f).is_some_and(|on| skins.iter().any(|skin| same(&on, skin)));
    faces.iter().copied().chain((0..body.face_count()).filter(|f| !faces.contains(f) && (in_line(*f) || on_skin(*f)))).collect()
}

/// The run of the groove between `picks` ([`joint_run`]), from the same end whichever side it is
/// read from (a groove read from the other side runs the other way), and whether that is the end
/// its stretches are not counted from.
fn groove_run(picks: [&GroovePick<'_>; 2]) -> Result<([[f64; 3]; 2], bool)> {
    let [a, b] = joint_run(picks)?;
    // (its first coordinate that is more than a rounding grows)
    let least = 1e-3 * run_length([a, b]);
    let turned = vsub(b, a).into_iter().find(|c| c.abs() > least).is_some_and(|c| c < 0.0);
    Ok(if turned { ([b, a], true) } else { ([a, b], false) })
}

/// The refusal `e` of a groove `length` long with the stretches it names counted from the joint's
/// other end (`turned`), where the weld's From/To is counted from.
fn counted_from(e: GrooveRefusal, length: f64, turned: bool) -> GrooveRefusal {
    match e {
        GrooveRefusal::SectionChanges { stretches } if turned => GrooveRefusal::SectionChanges {
            stretches: stretches.iter().rev().map(|x| Stretch { from: length - x.to, to: length - x.from }).collect(),
        },
        e => e,
    }
}

/// What of the joint's `run`, as distances along it, the lengths of the butt weld `s` are counted along, its seam laid on the
/// stretches `open` alone: all of it, or from the end of a stretch where the face that the saved start is on is nearer that than
/// either end of the run (the plate that ended there is joined into another now, W948).
// shortcut: the depths set along a joint are still counted from its own end; count them from here too when one asks
fn counted_along(s: &WeldSettings, parts: &[(&str, &Body)], run: [[f64; 3]; 2], open: &[Stretch]) -> Result<[f64; 2]> {
    let length = run_length(run);
    // (a weld with no lengths, or a joint read whole: a start that is gone refuses neither)
    if open.is_empty() || row_of(s, 0.0, false).is_none() {
        return Ok([0.0, length]);
    }
    let start = picked(s, "start", parts)?.first().map(|p| (parts[p.part].1, p.index));
    let Some((body, face)) = start else { return Ok([0.0, length]) };
    let off = |at: f64| {
        let p = vadd(run[0], vscale(vsub(run[1], run[0]), at / length));
        body.closest_to_point(&[face], &[], p).ok().flatten().map_or(f64::INFINITY, |c| c.distance)
    };
    let ends = open.iter().flat_map(|x| [(off(x.from), [x.from, length]), (off(x.to), [0.0, x.to])]);
    let nearest = ends.min_by(|a, b| a.0.total_cmp(&b.0)).filter(|(far, _)| far + TOUCH < off(0.0).min(off(length)));
    Ok(nearest.map_or([0.0, length], |(_, along)| along))
}

/// The From/To or the intermittent lengths of the butt weld `s` on a groove whose section changes
/// along the joint (W95), so that it is not built whole and cut: each length built over itself,
/// refused with the stretches that keep one section where it lies in none of them. The joint's
/// whole run is told for [`butt_extent`], which cuts to the lengths what is laid beside them (a
/// back run) and tells the panel about them.
/// With `open`, the stretches a hole or a notch leaves of a joint of one section, each length is
/// laid on what of it lies on them, and the weld with no lengths on all of them (W416).
#[allow(clippy::too_many_arguments)]
fn butt_lengths(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    pair: [usize; 2],
    picks: [&GroovePick<'_>; 2],
    options: &FillOptions,
    double: DoubleGroove,
    unmarked: &dyn Fn(Box<NoGroove>) -> Result<BuiltWeld>,
    open: Option<&[Stretch]>,
) -> Result<BuiltWeld> {
    let (whole, turned) = groove_run(picks)?;
    let length = run_length(whole);
    let along = |x: &Stretch| if turned { Stretch { from: length - x.to, to: length - x.from } } else { *x };
    let [lo, hi] = counted_along(s, parts, whole, &open.unwrap_or_default().iter().map(along).collect::<Vec<_>>())?;
    let at = |t: f64| vadd(whole[0], vscale(vsub(whole[1], whole[0]), t / length));
    let run = if hi - lo < length { [at(lo), at(hi)] } else { whole };
    let mut built = BuiltWeld { bodies: Vec::new(), notices: vec![WeldNotice::PathRun { ends: run }] };
    let extent = extent_on(s, parts, &pair, run)?;
    let spans = match (&extent, open) {
        (Some(extent), _) => extent.spans.clone(),
        (None, Some(_)) => vec![[0.0, 1.0]],
        (None, None) => return Ok(built),
    };
    let from_last = extent.is_some_and(|extent| extent.turned);
    let asked: Vec<Stretch> = spans
        .iter()
        .map(|span| {
            let [from, to] = span.map(|t| lo + t * (hi - lo));
            along(&Stretch { from, to })
        })
        .collect();
    let laid = match open {
        Some(open) => {
            let laid = broken_seam::on_stretches(&asked, open);
            built.notices.extend(broken_seam::told(&asked, &laid)?);
            laid
        }
        None => asked,
    };
    for over in laid {
        let bead = match groove_weld_over(picks, options, over, s.root_gap, double.one_side()) {
            Ok(g) => straight_bead(s, parts, pair, picks, options, double, g)?,
            Err(GrooveRefusal::NoGroove(ng)) => unmarked(ng)?,
            Err(e) => return Err(counted_from(e, length, turned != from_last).into()),
        };
        built.bodies.extend(bead.bodies);
        for notice in bead.notices {
            if !built.notices.contains(&notice) {
                built.notices.push(notice);
            }
        }
    }
    Ok(built)
}

/// The joints a fillet's picks name, and how many picks name none. An edge is its own part's
/// inside corner, else the joint with the part beside it. Faces pair up wherever two of them
/// meet in a corner, in any order; a face left over is the joint it makes with the part beside
/// it, but one of the two faces of a picked edge's joint, clicked anywhere, only names that joint
/// again (W348). The same joint named twice counts once.
fn fillet_joints(line: &[Picked], parts: &[(&str, &Body)]) -> (Vec<FilletPick>, usize) {
    let key: Vec<(usize, usize, bool, Option<[u64; 3]>)> =
        line.iter().map(|p| (p.part, p.index, p.edge, p.at.map(|a| a.map(f64::to_bits)))).collect();
    let again = key.clone();
    kept(
        parts,
        |a| a.joints.get(&key).cloned(),
        |a, found| {
            a.joints.insert(again, found);
        },
        || fillet_joints_made(line, parts),
    )
}

/// The edges picked in `line` as face picks: the two faces of each joint they name. `None` where
/// one of them names no joint.
fn as_face_picks(line: &[Picked], parts: &[(&str, &Body)]) -> Option<Vec<WeldPick>> {
    let (picks, dropped) = fillet_joints(line, parts);
    if dropped > 0 {
        return None;
    }
    let mut faces = Vec::new();
    for pick in &picks {
        let (pair, on) = joint_faces(pick, parts)?;
        for (at, (part, index, _)) in pair.into_iter().zip(on) {
            faces.push(WeldPick {
                point: None,
                edge: None,
                face: Some(at),
                body: Some(parts[part].0.to_owned()),
                index: Some(index),
                name: None,
                from_edges: None,
                source: None,
            });
        }
    }
    Some(faces)
}

/// The two faces of joint `pick`, as face picks.
fn joint_picks(pick: &FilletPick, parts: &[(&str, &Body)]) -> Option<[Picked; 2]> {
    let (at, on) = joint_faces(pick, parts)?;
    Some([0, 1].map(|i| Picked { part: on[i].0, index: on[i].1, at: Some(at[i]), edge: false }))
}

/// Turns joint `pick` round where it names first what `first` names second, or second what that one names
/// first, so z1 and the first half's face lie on the same part all along the weld (B15-1). The parts tell
/// the two sides apart, or the faces where one part has both (a bent sheet).
/// shortcut: an edge picked in one part's own corner ([`FilletPick::Edge`]) keeps the part's order of its
/// faces; upgrade when a chain of those is asked for with unequal legs.
fn in_order_of(first: &FilletPick, pick: &mut FilletPick, parts: &[(&str, &Body)]) {
    let named = |pick: &FilletPick| joint_faces(pick, parts).map(|(_, on)| on.map(|(part, face, _)| (part, face)));
    let FilletPick::Faces([a, b]) = *pick else { return };
    let (Some([one, two]), Some([p, q])) = (named(first), named(pick)) else { return };
    let own = one.0 == two.0;
    let same = |x: (usize, usize), y: (usize, usize)| if own { x == y } else { x.0 == y.0 };
    if (own || p.0 != q.0) && !same(p, one) && !same(q, two) && (same(p, two) || same(q, one)) {
        *pick = FilletPick::Faces([b, a]);
    }
}

/// The corners face `p`, picked at `at`, makes across a gap with the faces of other parts in
/// `picks`, each as the two points naming the joint: the joints the gap builder finds.
fn faces_across(p: &Picked, at: [f64; 3], picks: &[(&Picked, [f64; 3])], parts: &[(&str, &Body)]) -> Vec<[[f64; 3]; 2]> {
    let corner = |o: &Picked| {
        find_joints([parts[p.part].1, parts[o.part].1], DEFAULT_REACH_MM)
            .is_ok_and(|joints| joints.iter().any(|j| j.kind == JointKind::InsideCorner && names_joint(j, &[*p, *o], p.part)))
    };
    picks.iter().filter(|&&(o, _)| o.part != p.part && corner(o)).map(|&(_, q)| [at, q]).collect()
}

/// [`fillet_joints`] worked out.
fn fillet_joints_made(line: &[Picked], parts: &[(&str, &Body)]) -> (Vec<FilletPick>, usize) {
    let _span = solidcraft_profile::span("weld", "fillet_joints");
    let bent: Option<Vec<Picked>> = bends::feet(line, parts).map(|feet| feet.into_iter().map(|(_, p)| p).collect());
    let line = bent.as_deref().unwrap_or(line);
    let beside = over_corner::read(line, parts);
    let line = beside.as_deref().unwrap_or(line);
    let mut joints: Vec<FilletPick> = Vec::new();
    let mut seen: Vec<[(usize, usize); 2]> = Vec::new();
    let mut dropped = 0;
    // the two points of each joint the picked edges name
    let mut by_edges: Vec<[[f64; 3]; 2]> = Vec::new();
    let mut add = |pick: FilletPick, pair: Option<[[f64; 3]; 2]>| {
        let key = pair.and_then(|p| Some([face_at(parts, p[0])?, face_at(parts, p[1])?])).map(|[a, b]| {
            let mut key = [(a.0, a.1), (b.0, b.1)];
            key.sort_unstable();
            key
        });
        if let Some(key) = key {
            if seen.contains(&key) {
                return;
            }
            seen.push(key);
        }
        joints.push(pick);
    };
    for p in line.iter().filter(|p| p.edge) {
        let Some(q) = p.at else {
            dropped += 1;
            continue;
        };
        match (corner_as_faces(q, parts), edge_as_faces(p, parts).or_else(|| on_round::edge_off_round(p, parts))) {
            (Some(pair), _) => {
                add(FilletPick::Edge(q), Some(pair));
                by_edges.push(pair);
            }
            (None, Some(pair)) => {
                add(FilletPick::Faces(pair), Some(pair));
                by_edges.push(pair);
                // the parts the edge stands on beside that one, not the one at the click alone (B14-5)
                for pair in beside::under(parts, p, pair) {
                    add(FilletPick::Faces(pair), Some(pair));
                    by_edges.push(pair);
                }
            }
            // (left to the builder, which knows more corners than are read here)
            (None, None) => add(FilletPick::Edge(q), None),
        }
    }
    let faces: Vec<(&Picked, [f64; 3])> = line.iter().filter(|p| !p.edge).filter_map(|p| Some((p, p.at?))).collect();
    let mut used = vec![false; faces.len()];
    let split = pieces::split(&faces, parts);
    // (two faces alone are one joint below, however they lie)
    let several = faces.iter().map(|(p, _)| (p.part, p.index)).collect::<std::collections::BTreeSet<_>>().len() > 2;
    // whether two faces meet depends on the faces alone, not where on them they were picked: each
    // pair of faces asked once (a weld over 32 joints picks one plate face 32 times: item 20)
    let mut asked: std::collections::BTreeMap<[(usize, usize); 2], bool> = std::collections::BTreeMap::new();
    // the joints between parts first: where both faces of one part's own corner have one (two inside walls
    // of a box section on its plate), the picks name those and not that corner
    let own = |&(i, j): &(usize, usize)| faces[i].0.part == faces[j].0.part;
    let mut pairs: Vec<(usize, usize)> = (0..faces.len()).flat_map(|i| (i + 1..faces.len()).map(move |j| (i, j))).collect();
    pairs.sort_by_key(own);
    let mut between = vec![false; faces.len()];
    // a round bar on two or more of the flat faces picked, a rod in a corner: a joint along each, and none
    // where those faces meet behind it, closed in by the bar (B19-8; TRIAGE 10, AlexanderMech, 22 Dec)
    let behind: Vec<Vec<usize>> = faces.iter().map(|&(p, at)| lies_on(p, at, &faces, parts)).collect();
    let mut behind_gusset: Vec<[usize; 2]> = Vec::new();
    for (rod, on) in behind.iter().enumerate().filter(|(_, on)| on.len() > 1) {
        used[rod] = true;
        for &flat in on {
            used[flat] = true;
            let pair = [faces[rod].1, faces[flat].1];
            add(FilletPick::Faces(pair), Some(pair));
        }
    }
    for (i, j) in pairs {
        if behind.iter().any(|on| on.contains(&i) && on.contains(&j)) {
            continue;
        }
        if own(&(i, j)) && between[i] && between[j] {
            continue;
        }
        let mut key = [(faces[i].0.part, faces[i].0.index), (faces[j].0.part, faces[j].0.index)];
        key.sort_unstable();
        // (nor the floor and the wall behind a gusset picked with them, one it stands a gap off too, W551)
        let meets = |i: usize, j: usize| {
            faces_meet(faces[i], faces[j], parts).is_some() || !faces_across(faces[i].0, faces[i].1, &[faces[j]], parts).is_empty()
        };
        if !asked.contains_key(&key) && one_by_one::past_a_gusset(&faces, [i, j], meets, parts) {
            asked.insert(key, false);
            behind_gusset.push([i, j]);
        }
        let met = match asked.get(&key) {
            Some(&met) => met,
            None => {
                let ((a, _), (b, _)) = (faces[i], faces[j]);
                let pair = faces_meet(faces[i], faces[j], parts)
                    // (a face cut in pieces: the other one's edge runs on past each of them)
                    .or_else(|| {
                        let cut = split[i] || split[j];
                        if a.part == b.part || !(cut || several) {
                            None
                        } else if cut {
                            pieces::meet(a, b, parts)
                        } else {
                            pieces::lap(a, b, parts)
                        }
                    })
                    .map(|pair| pieces::clear(a, b, parts, pair));
                if let Some(pair) = pair {
                    add(FilletPick::Faces(pair), Some(pair));
                }
                asked.insert(key, pair.is_some());
                pair.is_some()
            }
        };
        if met {
            for k in [i, j] {
                used[k] = true;
                between[k] |= !own(&(i, j));
            }
        }
    }
    // the floor or the wall a gusset stands a gap off: it names its joint with the gusset, and not the one of
    // the two behind it again (W551)
    let same = |a: usize, b: usize| (faces[a].0.part, faces[a].0.index) == (faces[b].0.part, faces[b].0.index);
    let held = |a: usize, b: usize| behind_gusset.iter().any(|&[i, j]| (same(a, i) && same(b, j)) || (same(a, j) && same(b, i)));
    for k in (0..faces.len()).filter(|&k| (0..faces.len()).any(|o| held(k, o))) {
        if used[k] {
            continue;
        }
        for o in (0..faces.len()).filter(|&o| !held(k, o)) {
            for pair in faces_across(faces[k].0, faces[k].1, &[faces[o]], parts) {
                add(FilletPick::Faces(pair), Some(pair));
                used[k] = true;
                used[o] = true;
            }
        }
    }
    let left: Vec<(&Picked, [f64; 3])> = faces.iter().zip(&used).filter(|(_, used)| !**used).map(|(face, _)| *face).collect();
    let of_edges: Vec<(usize, usize)> = match left[..] {
        [] => Vec::new(),
        _ => by_edges.iter().flatten().filter_map(|&q| face_at(parts, q)).map(|(part, face, _)| (part, face)).collect(),
    };
    let own = |p: &Picked| of_edges.contains(&(p.part, p.index));
    // (two parallel faces make no corner with each other, but each may with the other's part)
    let alone = match left[..] {
        [a, b] if a.0.part != b.0.part => side_by_side::own_corners([a, b], parts),
        _ => None,
    };
    // (two bars left over that each lie on a flat face picked, taken by another joint: a joint each with that, none together)
    let lying = left.len() == 2 && left.iter().all(|&(p, at)| !lies_on(p, at, &faces, parts).is_empty());
    match left[..] {
        _ if left.iter().all(|(p, _)| own(p)) => {}
        _ if alone.is_some() => alone.into_iter().flatten().for_each(|pair| add(FilletPick::Faces(pair), Some(pair))),
        // two faces of two parts that meet at no edge: one joint all the same (parts standing
        // apart, a round bar lying on a plate), for the builders that take such a joint
        // (the side of the part the bar lies across: the face it lies on)
        [(a, at_a), (b, at_b)] if a.part != b.part && !lying => {
            let on = [on_round::lies_across((a, at_a), (b, at_b), parts), on_round::lies_across((b, at_b), (a, at_a), parts)];
            let pair = [on[0].unwrap_or(at_a), on[1].unwrap_or(at_b)];
            add(FilletPick::Faces(pair), on.iter().any(Option::is_some).then_some(pair));
        }
        _ => {
            // (the other faces still pair up with an edge's own across a gap)
            for &(p, at) in left.iter().filter(|(p, _)| !own(p)) {
                match face_as_faces(p, at, parts) {
                    Some(pair) => add(FilletPick::Faces(pair), Some(pair)),
                    // (clicked too far off the joint to name it alone)
                    None => {
                        let mut across = faces_across(p, at, &left, parts);
                        if across.is_empty() {
                            across.extend(one_face::own(p, at, parts).and_then(|[a, b]| Some([a.at?, b.at?])));
                        }
                        if across.is_empty() {
                            dropped += 1;
                        }
                        for pair in across {
                            add(FilletPick::Faces(pair), Some(pair));
                        }
                    }
                }
            }
        }
    }
    // (a wall clicked over several feet, and the curved floor they stand a gap off: one joint, as one click and the floor is, W617)
    if joints.is_empty()
        && let Some(&(a, at_a)) = left.first()
        && let Some(&(b, at_b)) = left.iter().find(|(b, _)| b.part != a.part)
        && left.iter().all(|(p, _)| [a, b].iter().any(|face| (face.part, face.index) == (p.part, p.index)))
    {
        joints.push(FilletPick::Faces([at_a, at_b]));
        dropped -= left.len();
    }
    if let Some((first, rest)) = joints.split_first_mut() {
        *first = meant::led(*first, line, parts);
        rest.iter_mut().for_each(|joint| in_order_of(first, joint, parts));
    }
    (joints, dropped)
}

/// Which of the faces `picks` are flat ones of other parts that the round bar's side `p`, picked at `at`,
/// lies along, touching. None for a face that is no round bar's.
fn lies_on(p: &Picked, at: [f64; 3], picks: &[(&Picked, [f64; 3])], parts: &[(&str, &Body)]) -> Vec<usize> {
    let Some(FaceSurface::Cylinder { origin, axis, radius }) = face_surface(parts[p.part].1, p.index) else { return Vec::new() };
    let (o, a) = (arr(origin), arr(axis.vec()));
    let touches = |&k: &usize| {
        let (q, on) = picks[k];
        let plate = parts[q.part].1;
        let Some(FaceSurface::Plane { normal, .. }) = face_surface(plate, q.index).filter(|_| q.part != p.part) else { return false };
        let m = arr(normal.vec());
        // (the line they touch along, level with either click)
        dot(a, m).abs() < 1e-6
            && (dot(vsub(o, on), m) - radius).abs() <= TOUCH
            && [at, on].into_iter().any(|level| {
                let foot = vsub(vadd(o, vscale(a, dot(vsub(level, o), a))), vscale(m, radius));
                plate.point_lies_on_face(q.index, foot.into(), 2.0 * TOUCH).ok().flatten().is_some()
            })
    };
    (0..picks.len()).filter(touches).collect()
}

/// Whether `q` lies in the metal of `body`, not on its skin.
fn holds(body: &Body, q: [f64; 3]) -> bool {
    !box_beyond(body, q, 0.0) && matches!(body.classify_point(q.into()), Ok(solidcraft_kernel::PointClass::Inside))
}

/// Whether face `face` of `body` goes on past the plane through `level` that looks `up`.
fn passes(body: &Body, face: usize, level: [f64; 3], up: [f64; 3]) -> bool {
    let edges = body.edge_faces_and_points();
    let mut points = edges.iter().filter(|(faces, _)| faces.contains(&(face as u32))).flat_map(|(_, points)| points);
    points.any(|p| solidcraft_kernel::affine::distance_along(level, up, arr(*p)) > TOUCH)
}

/// How deep face `x` (its part, its face) stands inside another part under that one's flat face `y`, by the
/// edges of its foot, where they lie in that part: `x` comes out through `y`, and nothing but metal lies
/// between the two. `None` where it does not stand so.
fn sunk_under(x: (usize, usize), y: (usize, usize), parts: &[(&str, &Body)]) -> Option<f64> {
    let (body, other) = (parts[x.0].1, parts[y.0].1);
    let up = other.face_plane_normal(y.1).ok().flatten()?.value;
    let level = arr(other.planar_face(y.1)?.origin);
    if !passes(body, x.1, level, up) {
        return None;
    }
    let under = |p: [f64; 3]| solidcraft_kernel::affine::distance_along(p, up, level);
    let half = |a: [f64; 3], b: [f64; 3]| vscale(vadd(a, b), 0.5);
    let buried = |q: [f64; 3]| {
        under(q) > TOUCH && !box_beyond(other, q, 0.0) && other.face_hits_by_ray(q, up).is_ok_and(|hits| hits.first().is_some_and(|h| h.face == y.1))
    };
    // (the face beside a foot's edge looks into the part, as the kernel's inside corners ask: an edge running
    // up through `y`, or a plate's end across a web, is no foot)
    let sole = |f: usize| f != x.1 && body.face_plane_normal(f).ok().flatten().is_some_and(|n| dot(n.value, up) < -1e-6);
    let edges = body.edge_faces_and_points();
    let feet = edges.iter().filter(|(faces, _)| faces.contains(&(x.1 as u32)) && faces.iter().any(|&f| sole(f as usize)));
    feet.filter_map(|(_, points)| {
        let (a, b) = (arr(*points.first()?), arr(*points.last()?));
        if points.len() > 2 {
            let middle = half(arr(points[(points.len() - 1) / 2]), arr(points[points.len() / 2]));
            return buried(middle).then(|| points.iter().map(|p| under(arr(*p))).fold(0.0, f64::max));
        }
        if under(a).max(under(b)) <= TOUCH {
            return None;
        }
        // a straight one in pieces, cut where it goes in and out of the part (it may run on past it, or
        // over a hole)
        let long = run_length([a, b]);
        let mut stops = vec![a];
        stops.extend(other.face_hits_by_ray(a, vsub(b, a)).ok()?.into_iter().map(|h| h.point).filter(|q| run_length([a, *q]) < long));
        stops.push(b);
        let inside = stops.windows(2).filter(|w| run_length([w[0], w[1]]) > TOUCH && buried(half(w[0], w[1])));
        inside.map(|w| under(w[0]).max(under(w[1]))).reduce(f64::max)
    })
    .reduce(f64::max)
}

/// How deep one part stands inside the other at the joints `picks` name, at the deepest; 0 where none does.
/// Where each of a joint's two faces has a foot in the other part, the joint is found by the nearer one.
fn sunk_depth(picks: &[FilletPick], parts: &[(&str, &Body)]) -> f64 {
    let named = picks.iter().filter_map(|pick| joint_faces(pick, parts)).map(|(_, on)| on.map(|(part, face, _)| (part, face)));
    named
        .filter(|[a, b]| a.0 != b.0)
        .filter_map(|[a, b]| [sunk_under(a, b, parts), sunk_under(b, a, parts)].into_iter().flatten().reduce(f64::min))
        .fold(0.0, f64::max)
}

/// Whether two picked faces make an inside corner, as the two points naming that joint. Faces of
/// one part: they share an edge that is an inside corner. Faces of two parts: an edge of one lies
/// on the other, or is buried under it (one part a little inside the other, W129).
fn faces_meet(a: (&Picked, [f64; 3]), b: (&Picked, [f64; 3]), parts: &[(&str, &Body)]) -> Option<[[f64; 3]; 2]> {
    let _span = solidcraft_profile::span("weld", "faces_meet");
    let ((pa, qa), (pb, qb)) = (a, b);
    if pa.part == pb.part {
        if pa.index == pb.index {
            return None;
        }
        let (fa, fb) = (pa.index as u32, pb.index as u32);
        return parts[pa.part]
            .1
            .edge_faces_and_points()
            .iter()
            .filter(|(faces, points)| faces.contains(&fa) && faces.contains(&fb) && !points.is_empty())
            .find_map(|(_, points)| {
                // (a straight edge's points are its two ends, where other edges of the part meet it)
                let middle = match points[..] {
                    [a, b] => vscale(vadd(arr(a), arr(b)), 0.5),
                    _ => arr(points[points.len() / 2]),
                };
                corner_as_faces(middle, parts)
            })
            .map(|_| [qa, qb]);
    }
    // parts whose boxes stand apart meet nowhere (a weld over 32 joints pairs every two of its 64
    // faces: item 20)
    // (the exact boxes, kept with the bodies: a face may bulge past its edges' box)
    if let (Ok(ba), Ok(bb)) = (parts[pa.part].1.exact_bounds(), parts[pb.part].1.exact_bounds())
        && [(ba.min.x, ba.max.x, bb.min.x, bb.max.x), (ba.min.y, ba.max.y, bb.min.y, bb.max.y), (ba.min.z, ba.max.z, bb.min.z, bb.max.z)]
            .iter()
            .any(|&(lo_a, hi_a, lo_b, hi_b)| lo_a > hi_b + TOUCH || lo_b > hi_a + TOUCH)
    {
        return None;
    }
    // two flat faces looking the same way, plates side by side: the edge they share is no corner (B14-5)
    let looks = |p: &Picked| parts[p.part].1.face_plane_normal(p.index).ok().flatten().map(|n| n.value);
    if looks(pa).zip(looks(pb)).is_some_and(|(n, m)| dot(n, m) > 0.999) {
        return None;
    }
    // a pipe's skin in a bore of its own size: one round face lying on the other, no corner (B46-5)
    let round = |p: &Picked| match face_surface(parts[p.part].1, p.index) {
        Some(FaceSurface::Cylinder { origin, axis, radius }) => Some((arr(origin), arr(axis.vec()), radius)),
        _ => None,
    };
    if let (Some((o, along, r)), Some((p, other, q))) = (round(pa), round(pb))
        && (r - q).abs() <= TOUCH
        && vunit(cross(along, other)).is_none()
        && to_segment(from_axis(o, along, p), [[0.0; 3]; 2]) <= TOUCH
    {
        return None;
    }
    let lies = |x: &Picked, y: &Picked| {
        let face = x.index as u32;
        parts[x.part].1.edge_faces_and_points().iter().filter(|(faces, _)| faces.contains(&face)).any(|(_, points)| {
            !points.is_empty() && points.iter().all(|v| parts[y.part].1.point_lies_on_face(y.index, *v, TOUCH).ok().flatten().is_some())
        })
    };
    // the middle of an edge inside the other part, no deeper under the face than joints are looked for;
    // deeper, where the face comes out through the other one (W129: no upper limit)
    let comes_out = |x: &Picked, y: &Picked| {
        let other = parts[y.part].1;
        parts[x.part].1.edge_faces_and_points().iter().any(|(faces, points)| {
            let Some(last) = points.len().checked_sub(1) else { return false };
            let middle = vscale(vadd(arr(points[last / 2]), arr(points[points.len() / 2])), 0.5);
            faces.contains(&(x.index as u32))
                && on_face(other, y.index, middle, DEFAULT_REACH_MM).is_some_and(|(v, n)| dot(vsub(v, middle), n) > TOUCH)
                && matches!(other.classify_point(middle.into()), Ok(solidcraft_kernel::PointClass::Inside))
        })
    };
    let sunk = |x: &Picked, y: &Picked| sunk_under((x.part, x.index), (y.part, y.index), parts).is_some();
    (lies(pa, pb) || lies(pb, pa) || comes_out(pa, pb) || comes_out(pb, pa) || sunk(pa, pb) || sunk(pb, pa)).then_some([qa, qb])
}

/// A fillet's section with straight legs: the root, the two toes, and its face between the toes.
/// `None` where the face cannot be built ([`faced_section`]).
fn straight_section(root: Vec2, toes: [Vec2; 2], face: FilletFace, run_out: Option<f64>) -> Option<Region2> {
    if matches!(face, FilletFace::Flat) && run_out.is_none() {
        let mut corners = [root, toes[0], toes[1]];
        // counter-clockwise
        let area = cad_geom::section_path::cross2(corners[0], corners[1], corners[2]);
        if area < 0.0 {
            corners.swap(1, 2);
        }
        return Some(Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() });
    }
    faced_section(root, toes, [vec![Seg2::Line { a: toes[0], b: root }], vec![Seg2::Line { a: toes[1], b: root }]], face, run_out)
}

/// A fillet's section between two walls, each a chain of lines and arcs from its toe down to
/// the root (in the section's coordinates; `root`: a point at the walls' far ends), closed
/// between the toes by its face: flat, or an arc `height` over or `depth` under the chord from
/// toe to toe, as the kernel's bead has it. `None` where the kernel's fill refuses the face (a
/// convex one past half a circle, a concave one that reaches a wall).
pub(crate) fn faced_section(root: Vec2, toes: [Vec2; 2], walls: [Vec<Seg2>; 2], face: FilletFace, run_out: Option<f64>) -> Option<Region2> {
    let contour = match face {
        FilletFace::Flat => Contour::Flat,
        FilletFace::Convex { height } => Contour::Convex { height },
        FilletFace::Concave { depth } => Contour::Concave { depth },
    };
    // the fill takes its walls left and right of the chord from toe to toe, the root below it:
    // the toe whose turn to the other toe has the root on its right goes first
    let turn = cad_geom::section_path::cross2(toes[0], toes[1], root);
    let [first, second] = walls;
    let (left, right) = if turn < 0.0 { (first, second) } else { (second, first) };
    let options = FillOptions { run_out, face: contour, second_face: None, depth: None };
    fill_channel(&left, &right, None, &options).ok()?.ok().map(|fill| fill.region)
}

/// A joint that runs closed: a round part standing square on a flat face (a stud, a rod or a
/// tube on a plate, a pin in a hole's mouth), the two meeting all the way round its foot.
struct Ring {
    /// The flat face's normal.
    n: [f64; 3],
    /// Where the round part's axis meets the flat face's plane.
    centre: [f64; 3],
    radius: f64,
    /// 1 round a bar or a tube's outside (the bead lies outside the circle), -1 on a hole's wall.
    out: f64,
    /// Two directions in the flat face, square to each other.
    y: [f64; 3],
    z: [f64; 3],
    /// Which of the joint's two faces is the flat one.
    flat: usize,
}

/// The ring the joint named by `pair` (its two points, each on the part, face and normal `on`)
/// runs along; `None` for any other joint, and where the parts do not meet all the way round.
fn ring_joint(pair: [[f64; 3]; 2], on: [(usize, usize, [f64; 3]); 2], parts: &[(&str, &Body)]) -> Option<Ring> {
    ring_at(pair, on, parts).filter(|ring| {
        let bodies = on.map(|(part, ..)| parts[part].1);
        match bare_places(ring, bodies, &[]) {
            0 => true,
            // (a rolled tube's slit, which the bead bridges: looked for only where little is bare)
            1 | 2 => direct::ring_runs([bodies[ring.flat], bodies[1 - ring.flat]], ring)
                .is_some_and(|(_, slits)| !slits.is_empty() && bare_places(ring, bodies, &slits) == 0),
            _ => false,
        }
    })
}

/// [`ring_joint`], whether or not the parts meet all the way round it.
fn ring_at(pair: [[f64; 3]; 2], on: [(usize, usize, [f64; 3]); 2], parts: &[(&str, &Body)]) -> Option<Ring> {
    let surface = |i: usize| face_surface(parts[on[i].0].1, on[i].1);
    let (flat, origin, axis, radius) = match (surface(0)?, surface(1)?) {
        (FaceSurface::Plane { .. }, FaceSurface::Cylinder { origin, axis, radius }) => (0, origin, axis, radius),
        (FaceSurface::Cylinder { origin, axis, radius }, FaceSurface::Plane { .. }) => (1, origin, axis, radius),
        _ => return None,
    };
    let round = 1 - flat;
    let n = on[flat].2;
    let (o, a) = ([origin.x, origin.y, origin.z], [axis.vec().x, axis.vec().y, axis.vec().z]);
    // the cylinder stands square on the face
    if dot(a, n).abs() < 1.0 - 1e-6 || radius <= 1e-6 {
        return None;
    }
    // where its axis meets the face's plane
    let centre = vadd(o, vscale(a, dot(vsub(pair[flat], o), n) / dot(a, n)));
    // out from the axis for a bar or a tube's outside, in towards it for a hole's wall
    let v = vsub(pair[round], centre);
    let out = if dot(on[round].2, vsub(v, vscale(n, dot(v, n)))) >= 0.0 { 1.0 } else { -1.0 };
    let y = vunit(cross(n, [1.0, 0.0, 0.0])).or_else(|| vunit(cross(n, [0.0, 1.0, 0.0])))?;
    Some(Ring { n, centre, radius, out, y, z: cross(n, y), flat })
}

/// At how many of eight places all the way round, those over the `slits` aside, the parts of `ring`
/// (`bodies`, those of the joint's two faces in order) do not meet: the round part's wall read twice [`TOUCH`] up from the foot, so the face
/// found is its wall and not the face it stands on (a rounded corner of a box is not a ring: at 0.02
/// up, its foot answered all the way round, pg2-5c).
fn bare_places(ring: &Ring, bodies: [&Body; 2], slits: &[[f64; 2]]) -> usize {
    let angles = (0..8).map(|k| std::f64::consts::TAU * f64::from(k) / 8.0).filter(|&angle| !direct::over(slits, angle));
    let feet: Vec<([f64; 3], [f64; 3])> = angles.map(|angle| ring_foot(ring.centre, ring.radius, ring.y, ring.z, angle)).collect();
    let bare = |body: &Body, points: Vec<Vec3>| {
        let all = points.len().max(1);
        body.points_within_faces(&points, TOUCH).map_or(all, |on| on.iter().filter(|on| !**on).count())
    };
    let beside = feet.iter().map(|&(foot, radial)| Vec3::from(vadd(foot, vscale(radial, ring.out * 0.02)))).collect();
    let missing = bare(bodies[ring.flat], beside);
    if missing > 2 {
        return missing;
    }
    let above = feet.iter().map(|&(foot, _)| Vec3::from(vadd(foot, vscale(ring.n, 2.0 * TOUCH)))).collect();
    missing + bare(bodies[1 - ring.flat], above)
}

/// Eight places evenly round the circle of `radius` about `centre` in the plane of `y` and `z`, each
/// with the way out from the centre there.
fn ring_feet(centre: [f64; 3], radius: f64, y: [f64; 3], z: [f64; 3]) -> [([f64; 3], [f64; 3]); 8] {
    std::array::from_fn(|k| ring_foot(centre, radius, y, z, std::f64::consts::TAU * k as f64 / 8.0))
}

/// The place at `angle` from `y` round the circle of [`ring_feet`], with the way out from the centre.
fn ring_foot(centre: [f64; 3], radius: f64, y: [f64; 3], z: [f64; 3], angle: f64) -> ([f64; 3], [f64; 3]) {
    let radial = vadd(vscale(y, angle.det_cos()), vscale(z, angle.det_sin()));
    (vadd(centre, vscale(radial, radius)), radial)
}

/// Whether every one of `points` lies on `body` (within [`TOUCH`]): the part asked once for all of
/// them, which prepares each of its faces once (a question a point was most of a fillet's checks).
fn all_touch(body: &Body, points: &[[f64; 3]]) -> bool {
    let points: Vec<Vec3> = points.iter().map(|&p| p.into()).collect();
    body.points_within_faces(&points, TOUCH).is_ok_and(|on| on.iter().all(|on| *on))
}

/// A fillet's prism along a straight corner of two flat faces, before it is made: its section
/// (`region` in `frame`, whose origin is on the root) and how far along `along` from there both
/// faces reach (`from`, `to`). `None` as [`quick_fillet`]'s.
struct StraightCorner {
    frame: Plane,
    region: Region2,
    root: [f64; 3],
    along: [f64; 3],
    from: f64,
    to: f64,
    /// How far both faces reach along the corner: past `from` or `to` where an opening lies at its end.
    ends: [f64; 2],
    /// From the root to each toe, on the two faces in order.
    toes: [[f64; 3]; 2],
    /// The stretches from `from` to `to` that both parts lie along, an opening in one of them between
    /// each two.
    runs: Vec<[f64; 2]>,
    /// How far each toe runs out.
    run_outs: toe_runs::RunOuts,
    /// The plate's sides the corner runs out over at an angle, which the bead is cut along.
    sides: Vec<direct::PlateSide>,
    /// Of each stretch, whether the leg on a plate follows the plate's own edge there: its bead is the curved builder's.
    /// `None` where none does.
    follow: Option<Vec<Option<plate_edge::Follow>>>,
}

impl StraightCorner {
    /// `region` (in `frame`) as a prism on each of the corner's stretches, one body, cut along the plate's sides.
    fn prisms(&self, region: &Region2) -> Option<Body> {
        self.laid(region, None)
    }

    /// [`StraightCorner::prisms`], a stretch where the leg on a plate follows the plate's edge with a throat with penetration `deep`,
    /// as `region` has it.
    fn laid(&self, region: &Region2, deep: Option<f64>) -> Option<Body> {
        let prism = |[from, to]: [f64; 2]| extrude_planar_regions(&self.frame, std::slice::from_ref(region), from, to).ok();
        let follow = |k: usize| self.follow.as_ref()?.get(k)?.as_ref();
        let piece = |(k, &run): (usize, &[f64; 2])| follow(k).map_or_else(|| prism(run), |follow| follow.bead(deep));
        let pieces = self.runs.iter().enumerate().map(piece).collect::<Option<Vec<Body>>>()?;
        direct::cut_along(solidcraft_kernel::ops::join_pieces(pieces).ok()??, &self.sides)
    }
}

/// [`quick_fillet`]'s straight corner of two flat faces, named by `pair` on the faces `on`.
/// `cut_back`: an end where a leg runs off its face is stopped short of it ([`pulled_in`]). `None` for
/// one with an opening in it ([`corner_with_openings`]).
fn straight_corner(
    pair: [[f64; 3]; 2],
    on: [(usize, usize, [f64; 3]); 2],
    parts: &[(&str, &Body)],
    size: FilletSize,
    face: FilletFace,
    run_out: Option<f64>,
    cut_back: bool,
) -> Option<StraightCorner> {
    corner_with_openings(pair, on, parts, size, face, run_out, cut_back)
        .filter(|c| c.runs.len() == 1 && (cut_back || (c.from <= c.ends[0] && c.to >= c.ends[1])))
}

/// [`straight_corner`], openings in its joint and all: in as many stretches as they leave (its `runs`).
fn corner_with_openings(
    pair: [[f64; 3]; 2],
    on: [(usize, usize, [f64; 3]); 2],
    parts: &[(&str, &Body)],
    size: FilletSize,
    face: FilletFace,
    run_out: Option<f64>,
    cut_back: bool,
) -> Option<StraightCorner> {
    let body = |i: usize| parts[on[i].0].1;
    let touches = |i: usize, p: [f64; 3]| body(i).face_within(p.into(), TOUCH).ok().flatten().is_some();
    let dip = match face {
        FilletFace::Concave { depth } => depth,
        _ => 0.0,
    };
    let (na, nb) = (on[0].2, on[1].2);
    let along = vunit(cross(na, nb))?;
    let ta = vunit(vsub(nb, vscale(na, dot(na, nb))))?;
    let tb = vunit(vsub(na, vscale(nb, dot(na, nb))))?;
    let slope = dot(ta, nb);
    if slope < 1e-6 {
        return None;
    }
    let root = vadd(pair[0], vscale(ta, dot(vsub(pair[1], pair[0]), nb) / slope));
    let half = ((1.0 + dot(ta, tb)) / 2.0).max(0.0).sqrt();
    let [z1, z2] = match size {
        FilletSize::Legs(legs) => legs,
        FilletSize::Throat(_) if half < 1e-6 => return None,
        FilletSize::Throat(a) => [(a + dip) / half; 2],
    };
    // how far along the corner each face has an edge lying in it
    let span = |i: usize| -> Option<(f64, f64)> {
        let face = on[i].1 as u32;
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for (faces, points) in body(i).edge_faces_and_points() {
            if !faces.contains(&face) || points.len() < 2 {
                continue;
            }
            let places: Vec<(f64, f64)> = points
                .iter()
                .map(|p| {
                    let v = vsub([p.x, p.y, p.z], root);
                    let t = dot(v, along);
                    let off = vsub(v, vscale(along, t));
                    (t, dot(off, off).sqrt())
                })
                .collect();
            if places.iter().all(|(_, off)| *off <= TOUCH) {
                for (t, _) in places {
                    lo = lo.min(t);
                    hi = hi.max(t);
                }
            }
        }
        (hi - lo > 0.1).then_some((lo, hi))
    };
    // how far along the corner a face reaches at all, its edges' points read along it
    // shortcut: the face's whole outline along the corner, not where the corner crosses it; upgrade
    // if a face whose outline steps along its height is welded across its middle
    let reaches = |i: usize| -> (f64, f64) {
        let face = on[i].1 as u32;
        body(i)
            .edge_faces_and_points()
            .into_iter()
            .filter(|(faces, _)| faces.contains(&face))
            .flat_map(|(_, points)| points)
            .map(|p| dot(vsub([p.x, p.y, p.z], root), along))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), t| (lo.min(t), hi.max(t)))
    };
    // the corner is as long as both faces reach along it (a face the corner crosses the
    // middle of, a plate's top under a standing plate, has no edge there: it is cut to how far
    // that face reaches, SM28's flanges in steps on a bar)
    let spans_span = solidcraft_profile::span("weld", "quick_fillet_edge_spans");
    // (a face with an edge on part of the corner may go on past that edge's end, the corner crossing it
    // from there: a floor whose cutout is flush with the sheet standing on it, B1-14)
    let length = |i: usize| -> Option<(f64, f64)> {
        let ((lo, hi), (least, most)) = (span(i)?, reaches(i));
        let step = 2.0 * direct::BESIDE;
        let goes_on = |t: f64| touches(i, vadd(root, vsub(vscale(along, t), vscale([ta, tb][i], direct::BESIDE))));
        let from = if least < lo - step && goes_on(lo - step) { least } else { lo };
        let to = if most > hi + step && goes_on(hi + step) { most } else { hi };
        Some((from, to))
    };
    let (from, to) = match (length(0), length(1)) {
        (Some(a), Some(b)) => (a.0.max(b.0), a.1.min(b.1)),
        (Some(one), None) => (one.0.max(reaches(1).0), one.1.min(reaches(1).1)),
        (None, Some(one)) => (one.0.max(reaches(0).0), one.1.min(reaches(0).1)),
        (None, None) => return None,
    };
    drop(spans_span);
    // (a plate the corner runs out of at an angle ends at its side, not where the plate ends farther out)
    let ([from, to], sides) = direct::ended_by_sides([body(0), body(1)], [on[0].1, on[1].1], [root, along], [ta, tb], [from, to]);
    if to - from <= 0.1 {
        return None;
    }
    // the stretches between the openings in either part, wherever they lie (B14-1)
    // (an opening at the corner's end shortens it, B1-15; told by [`direct::told`])
    let whole = |runs: &Vec<[f64; 2]>| runs.first().is_some_and(|r| r[0] == from) && runs.last().is_some_and(|r| r[1] == to);
    let mut runs = match direct::straight_runs([body(0), body(1)], root, along, [ta, tb], [from, to]) {
        Some(runs) if !runs.is_empty() && (!cut_back || whole(&runs)) => runs,
        _ if cut_back => vec![[from, to]],
        _ => return None,
    };
    let ends = [from, to];
    // (beside a side at a slight angle the plate comes up to the corner only a little way on)
    for side in &sides {
        side.runs_up(&mut runs, ends);
    }
    // a toe on its part, or in its material where the face rises past the flat (an I-beam web's
    // root radius under the toe, item 23: the bead runs onto it); a toe in the air, past a
    // sheet's edge, is not
    let toe_held = |i: usize, p: [f64; 3]| touches(i, p) || matches!(body(i).classify_point(p.into()), Ok(solidcraft_kernel::PointClass::Inside));
    let touch_span = solidcraft_profile::span("weld", "quick_fillet_touches");
    // the faces meet, and each leg lies on its part, at both ends and in the middle
    let holds = |t: f64| {
        let at = vadd(root, vscale(along, t));
        let on_both = touches(0, vadd(at, vscale(ta, 0.02))) && touches(1, vadd(at, vscale(tb, 0.02)));
        on_both && toe_held(0, vadd(at, vscale(ta, z1 * 0.98))) && toe_held(1, vadd(at, vscale(tb, z2 * 0.98)))
    };
    // (both parts beside the joint at `places`, each asked once for all its points)
    let feet = |places: &[f64]| {
        let beside = |way: [f64; 3]| places.iter().map(|&t| vadd(root, vadd(vscale(along, t), vscale(way, 0.02)))).collect::<Vec<[f64; 3]>>();
        all_touch(body(0), &beside(ta)) && all_touch(body(1), &beside(tb))
    };
    // (the toe `far` out on part `i` rests on it somewhere along `runs`: over an opening beside that the bead runs
    // on. `whole`: but not where the face's own shape takes the toe off it at the joint's end)
    let all: Vec<&Body> = parts.iter().map(|(_, body)| *body).collect();
    let rest = |runs: &[[f64; 2]], i: usize, far: f64, whole: bool| {
        let (way, (_, face, _), (_, _, m)) = ([ta, tb][i], on[i], on[1 - i]);
        let narrow = || plate_edge::narrows(&all, (body(i), face), [root, along, way], ends, far);
        let off = || whole && (direct::runs_off(body(i), face, m, [root, along, way], ends, far) || narrow());
        direct::rests(body(i), [root, along, vscale(way, far)], ends, runs, off) == Some(true)
    };
    let middle = |[a, b]: [f64; 2]| (a + b) / 2.0;
    // (an opening right through the joint, wider under a toe than there: the stretch stops where the leg does,
    // where that is near)
    let count = runs.len();
    for (k, run) in runs.iter_mut().enumerate() {
        let mid = middle(*run);
        if k > 0 {
            run[0] = pulled_in(run[0], 1.0, mid, holds).unwrap_or(run[0]);
        }
        if k + 1 < count {
            run[1] = pulled_in(run[1], -1.0, mid, holds).unwrap_or(run[1]);
        }
    }
    let (first, last) = (runs.first().copied()?, runs.last().copied()?);
    let (from, to) = (first[0], last[1]);
    // where the leg on a plate passes the plate's own edge it follows it; a wall's own shape is [`direct::nose`]'s
    // (nor where an end is stopped short, `cut_back`: such a bead is laid for the whole stretch)
    let mut follow = None;
    for (i, [up, out], legs) in [(0, [tb, ta], [z2, z1]), (1, [ta, tb], [z1, z2])] {
        let ((_, f, n), (_, _, m)) = (on[i], on[1 - i]);
        if cut_back || follow.is_some() || direct::stands(body(i), f, m, [root, along]) {
            continue;
        }
        let one = |&run: &[f64; 2]| plate_edge::straight(&all, (body(i), f, n), [root, along, up, out], run, legs, face);
        let each: Vec<Option<plate_edge::Follow>> = runs.iter().map(one).collect();
        follow = each.iter().any(Option::is_some).then_some((i, each));
    }
    let follows = |i: usize| follow.as_ref().is_some_and(|(plate, _)| *plate == i);
    let toes_rest = |whole: bool| {
        let asked = direct::TOE_ASKED;
        (follows(0) || rest(&runs, 0, asked * z1, whole)) && (follows(1) || rest(&runs, 1, asked * z2, whole))
    };
    let places: Vec<f64> = runs.iter().flat_map(|&[a, b]| [a + 0.05, middle([a, b]), b - 0.05]).collect();
    // (an opening right through the joint at its end: only where the legs hold up to it)
    let square = (from <= ends[0] || holds(from + 0.05)) && (to >= ends[1] || holds(to - 0.05));
    let (from, to) = if cut_back && feet(&[middle(first), middle(last)]) && toes_rest(false) {
        let cut = |end: usize| sides.iter().any(|side| side.is_at(end));
        let from = if cut(0) { from } else { pulled_in(from, 1.0, middle(first), holds)? };
        (from, if cut(1) { to } else { pulled_in(to, -1.0, middle(last), holds)? })
    } else if square && feet(&places) && toes_rest(true) {
        (from, to)
    } else {
        return None;
    };
    if let Some(run) = runs.first_mut() {
        run[0] = from;
    }
    if let Some(run) = runs.last_mut() {
        run[1] = to;
    }
    drop(touch_span);
    // the section: x up the first face from the corner
    let y = cross(along, ta);
    let toes = [Vec2::new(z1, 0.0), Vec2::new(z2 * dot(tb, ta), z2 * dot(tb, y))];
    let section = |run: Option<f64>| straight_section(Vec2::new(0.0, 0.0), toes, face, run);
    let run_outs = match run_out {
        // (a leg that follows the plate's edge has nothing to run out on)
        Some(_) if follow.is_some() => [None; 2],
        Some(asked) => {
            // (each toe's run-out on its part as the toe is)
            toe_runs::fitted(asked, section, [&|run: f64| rest(&runs, 0, z1 + run, true), &|run: f64| rest(&runs, 1, z2 + run, true)])?
        }
        None => [None; 2],
    };
    let region = toe_runs::section(toes, run_outs, section)?;
    let frame = Plane { origin: Vec3::from(root), x: Vec3::from(ta), y: Vec3::from(y) };
    let follow = follow.map(|(_, one)| one);
    Some(StraightCorner { run_outs, ends, frame, region, root, along, from, to, toes: [vscale(ta, z1), vscale(tb, z2)], runs, sides, follow })
}

/// pg2 fold rule: the joints all around the inside of a hollow (a box section's) where every bend
/// turns towards the bead more tightly than the bead reaches into it. A bead swept round a bend
/// folds where 1 − κ·x ≤ 0, κ the bend's curvature (1 / its radius) and x how far the section
/// reaches towards its centre (`Weld Bead Geometry.md`, "Sweep derivatives and a local folding
/// criterion": det DF = 1 − κᵤx − κᵥy; a research write-up, not a standard). So each straight
/// wall's bead runs on to the next wall's plane each way, where the beads meet mitred, and the
/// part's own round is cut out of them. `None` where a bend wraps (the general builder sweeps
/// round it), there is no bend, or a joint is neither a straight corner nor such a bend.
/// shortcut: every bend of the loop must fold (one that wraps leaves the whole loop to the
/// general builder); upgrade to a mitre per bend if a loop with mixed radii is asked for.
fn mitred_folds(picks: &[FilletPick], parts: &[(&str, &Body)], size: FilletSize, face: FilletFace) -> Option<Body> {
    // how far the section reaches from the wall across the floor (its longer leg)
    let reach = match size {
        FilletSize::Legs([z1, z2]) => z1.max(z2),
        FilletSize::Throat(a) => a * std::f64::consts::SQRT_2,
    };
    let mut walls = Vec::new();
    let mut standing = None;
    for pick in picks {
        let (pair, on) = joint_faces(pick, parts)?;
        let (first, second) = (face_surface(parts[on[0].0].1, on[0].1)?, face_surface(parts[on[1].0].1, on[1].1)?);
        match (first, second) {
            (FaceSurface::Plane { .. }, FaceSurface::Plane { .. }) => walls.push(straight_corner(pair, on, parts, size, face, None, false)?),
            (FaceSurface::Plane { .. }, FaceSurface::Cylinder { origin, axis, radius })
            | (FaceSurface::Cylinder { origin, axis, radius }, FaceSurface::Plane { .. }) => {
                let round = usize::from(matches!(first, FaceSurface::Plane { .. }));
                let (o, a) = ([origin.x, origin.y, origin.z], [axis.vec().x, axis.vec().y, axis.vec().z]);
                // the bend turns towards the bead: its round face looks towards its axis
                let off = vsub(pair[round], o);
                let to_axis = vsub(vscale(a, dot(off, a)), off);
                if dot(on[round].2, to_axis) <= 0.0 || 1.0 - reach / radius > 0.0 {
                    return None;
                }
                standing = Some(on[round].0);
            }
            _ => return None,
        }
    }
    let standing = standing?;
    if walls.len() < 2 {
        return None;
    }
    // each wall's prism from the nearest other wall's line before its start to the nearest after
    // its end (lines across the floor; parallel walls never meet)
    let mut bead: Option<Body> = None;
    for (i, c) in walls.iter().enumerate() {
        let (mut from, mut to) = (f64::NEG_INFINITY, f64::INFINITY);
        for (j, d) in walls.iter().enumerate() {
            let w = cross(c.along, d.along);
            let ww = dot(w, w);
            if i == j || ww < 1e-12 {
                continue;
            }
            let t = dot(cross(vsub(d.root, c.root), d.along), w) / ww;
            if t >= c.to - 1e-6 {
                to = to.min(t);
            } else if t <= c.from + 1e-6 {
                from = from.max(t);
            }
        }
        if !(from.is_finite() && to.is_finite()) {
            return None;
        }
        let prism = extrude_planar_regions(&c.frame, std::slice::from_ref(&c.region), from, to).ok()?;
        bead = Some(match bead {
            None => prism,
            Some(so_far) => solidcraft_kernel::boolean(&so_far, &prism, BoolOp::Union).ok()??,
        });
    }
    solidcraft_kernel::boolean(&bead?, parts[standing].1, BoolOp::Cut).ok()?
}

/// One side of a fillet across a gap onto a curved face ([`across_curved_gap`]): the arrow side by
/// the picks `clicked`; with `far` the other side by `line`, the two faces of the corner behind the
/// standing part, else a hollow part's inside. All around, and in lengths on both sides (laid from
/// one end), the arrow side's build lays both, and the other side has nothing to add. `None` where
/// it is not built.
fn curved_gap_side(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    pair: [usize; 2],
    [clicked, line]: [&[Picked]; 2],
    joints: &[FoundJoint],
    far: bool,
) -> Option<Result<(BuiltWeld, Option<WeldPick>)>> {
    if s.all_around || (s.both_sides && row_of(s, 0.0, false).is_some()) {
        if far && (s.both_sides || s.side != "other") {
            // (an arrow side between flat faces was laid alone)
            let flat = fillet_joints(clicked, parts)
                .0
                .iter()
                .filter_map(|pick| joint_picks(pick, parts))
                .any(|group| nearest(joints, Some(JointKind::InsideCorner), &group, pair[0]).is_some_and(|j| names_joint(j, &group, pair[0])));
            return (!flat).then(|| Ok((BuiltWeld { bodies: Vec::new(), notices: Vec::new() }, None)));
        }
        return across_curved_gap(s, parts, pair, clicked);
    }
    let one = WeldSettings { both_sides: false, side: "arrow".into(), ..s.clone() };
    let built = across_curved_gap(&one, parts, pair, line);
    if far && built.is_none() {
        return across_curved_gap(&WeldSettings { side: "other".into(), ..one }, parts, pair, clicked);
    }
    built
}

/// A fillet across a gap onto a curved face (W144: a tube's foot standing off a chord's rounded
/// edge): the standing part's foot is carried on into the other part, for the builder only, and
/// the fillet laid in the corner it makes there. The parts are only read and nothing moves: the
/// bead lies outside the foot's walls, the root under it left open (Q224 a), and past the
/// standard's silent band both legs grow by the gap, the user told, as between flat faces
/// ([`crate::weld_fillet_apart`]). `None` where neither part has a flat foot over the other at
/// the picks, or the kernel does not carry it on. On several feet: the one clicked ([`one_foot::over_curved`]).
fn across_curved_gap(s: &WeldSettings, parts: &[(&str, &Body)], pair: [usize; 2], line: &[Picked]) -> Option<Result<(BuiltWeld, Option<WeldPick>)>> {
    let _span = solidcraft_profile::span("weld", "across_curved_gap");
    let thick = pair.iter().filter_map(|&i| plate_thickness(parts[i].1)).reduce(f64::min);
    let limit = crate::weld_joints::max_gap(s, thick)?;
    let lay = |order, foot, line: &[Picked]| over_curved_gap(s, parts, order, foot, (limit, thick), line);
    one_foot::over_curved(s, parts, pair, line, limit, lay)
}

/// [`across_curved_gap`] on one foot: the flat face `foot` of part `standing`, `gap` off part `other`; `thick` the thinner
/// part's thickness where known.
fn over_curved_gap(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    [standing, other]: [usize; 2],
    (foot, gap): (usize, f64),
    (limit, thick): (crate::weld_joints::GapLimit, Option<f64>),
    line: &[Picked],
) -> Option<Result<(BuiltWeld, Option<WeldPick>)>> {
    // the foot carried on as far as a fillet may bridge, less what then lies in the other part
    let body = parts[standing].1;
    let down = body.face_plane_normal(foot).ok().flatten()?.value;
    let on = crate::weld_plug::inner_point(body, foot).map(Vec3::from)?;
    let reached = solidcraft_kernel::offset_faces(body, &[on], limit.mm + 1.0).ok()?;
    let reached = solidcraft_kernel::boolean(&reached, parts[other].1, BoolOp::Cut).ok().flatten()?;
    let carried: Vec<(&str, &Body)> = parts.iter().enumerate().map(|(i, &(name, b))| (name, if i == standing { &reached } else { b })).collect();
    // the picks: the new foot's outer edges that lie on the other part, on its picked faces
    let named: Vec<usize> = line.iter().filter(|p| p.part == other && !p.edge).map(|p| p.index).collect();
    let clicks: Vec<[f64; 3]> = line.iter().filter(|p| p.part == standing).filter_map(|p| p.at).collect();
    let touching = |p: Vec3| {
        if named.is_empty() {
            return distance_within(parts[other].1, arr(p), TOUCH) <= TOUCH;
        }
        named.iter().any(|&f| parts[other].1.point_lies_on_face(f, p, TOUCH).ok().flatten().is_some())
    };
    // the walls picked, by a face or by a foot's edge under one, each with the faces it runs on into
    // smoothly: they name their own side, the foot itself every side
    let walls: Vec<usize> = line
        .iter()
        .filter(|p| p.part == standing && (p.edge || p.index != foot))
        .filter_map(|p| reached.face_within(p.at?.into(), TOUCH).ok().flatten())
        .flat_map(|f| solidcraft_kernel::tangent_face_chain_of_faces(&reached, &[f], solidcraft_geom::TANGENT_CHAIN).unwrap_or_else(|_| vec![f]))
        .collect();
    let edges = reached.edge_faces_and_points();
    let mut roots: Vec<(f64, usize, [f64; 3])> = Vec::new();
    for (e, (fs, pts)) in edges.iter().enumerate() {
        let Some(middle) = solidcraft_kernel::edge_middle(&reached, e).ok().flatten() else { continue };
        let ends = [pts.first().copied(), pts.last().copied()];
        if !touching(middle) || !ends.into_iter().flatten().all(|p| distance_within(parts[other].1, arr(p), TOUCH) <= TOUCH) {
            continue;
        }
        // the wall over the edge, seen from outside: the inside of a hollow foot looks at itself
        let wall = fs.iter().filter_map(|&f| Some((f as usize, arr(reached.face_normal_at(f as usize, middle).ok().flatten()?))));
        let Some((rising, wall)) = wall.min_by(|a, b| dot(a.1, down).abs().total_cmp(&dot(b.1, down).abs())) else { continue };
        if !s.all_around && !walls.is_empty() && !walls.contains(&rising) {
            continue;
        }
        let out = vadd(vsub(arr(middle), vscale(down, 0.1)), vscale(wall, 0.05));
        if !reached.face_hits_by_ray(out, wall).is_ok_and(|hits| hits.is_empty()) {
            continue;
        }
        let off = clicks.iter().map(|&q| vsub(arr(middle), q)).map(|d| dot(d, d)).fold(f64::INFINITY, f64::min);
        roots.push((off, e, arr(middle)));
    }
    roots.sort_by(|a, b| a.0.total_cmp(&b.0));
    // a face picked on the other part names every edge on it, else the one nearest the click
    if named.is_empty() || s.all_around {
        roots.truncate(1);
    }
    if roots.is_empty() {
        return None;
    }
    let mut asked = s.clone();
    let name = parts[standing].0;
    let picks = roots
        .iter()
        .map(|&(_, e, at)| WeldPick {
            point: None,
            edge: Some(at),
            face: None,
            body: Some(name.to_owned()),
            index: Some(e),
            name: None,
            from_edges: None,
            source: None,
        })
        .collect();
    asked.picks.insert("line".to_owned(), picks);
    let mut told = None;
    let sizes = Sizes { t: thick.unwrap_or(f64::INFINITY), a: fillet_throat(s), ..Sizes::default() };
    if let Some(band) = s.tolerance(Joint::Fillet, Deviation::Gap, sizes, level(s))
        && gap > band.silent + GAP_SLACK
        && let Some(leg) = fillet_leg(s)
    {
        for (key, by) in [("a", gap / std::f64::consts::SQRT_2), ("z", gap), ("z1", gap), ("z2", gap)] {
            if let Some(v) = asked.size.get_mut(key) {
                *v += by;
            }
        }
        told = Some(WeldNotice::FilletApart(crate::weld_fillet_apart::FilletNotice::Gap {
            smallest: gap,
            largest: gap,
            band: band.silent,
            standard: band.source,
            asked: leg,
            legs: leg + gap,
        }));
    }
    Some(build_parts(&asked, &carried, None, false).map(|(mut built, _)| {
        let across = carried::throat_told(s, &asked, parts, [standing, other], &built);
        built.notices.extend(told.into_iter().chain(across));
        (built, None)
    }))
}

/// A fillet made directly, where its joint is simple enough to need no blend: a prism along a
/// straight corner of two flat faces, a ring round a cylinder standing square on a flat face (a
/// tube or a round bar on a plate, a pin in a hole's mouth), a prism along the straight corner
/// of a flat face and a cylinder that lies along it ([`LyingRun`]). The face flat, convex or
/// concave; square ends. Each leg must lie on its part all along, and the faces must meet;
/// `None` otherwise (a leg past its face, a gap, any other joint), which leaves the joint to the
/// general builder. A joint with openings in it (a notch, a hole, a slot) in one piece on each stretch
/// between them, one body ([`direct::straight_runs`], [`direct::ring_runs`]).
/// `run_out`: the toes blended, run out that far past each toe over the parts ([`faced_section`]).
fn quick_fillet(pick: &FilletPick, parts: &[(&str, &Body)], size: FilletSize, face: FilletFace, run_out: Option<f64>) -> Option<Body> {
    quick_fused(pick, parts, size, face, run_out, None)?.ok()
}

/// [`quick_fillet`], and what is told where its toes cannot run out as far as asked ([`toe_runs`]).
fn quick_told(
    pick: &FilletPick,
    parts: &[(&str, &Body)],
    size: FilletSize,
    face: FilletFace,
    run_out: Option<f64>,
) -> Option<(Body, Option<WeldNotice>)> {
    let (body, runs) = quick_run(pick, parts, size, face, run_out, None)?.ok()?;
    Some((body, run_out.and_then(|asked| toe_runs::told(asked, runs))))
}

/// [`quick_fillet`] with the root of a throat with penetration `deep` (s) in one with it
/// ([`fused_section`], W137); the notice where the joint takes the bead but no such root.
fn quick_fused(
    pick: &FilletPick,
    parts: &[(&str, &Body)],
    size: FilletSize,
    face: FilletFace,
    run_out: Option<f64>,
    deep: Option<f64>,
) -> Option<std::result::Result<Body, WeldNotice>> {
    quick_run(pick, parts, size, face, run_out, deep).map(|built| built.map(|(body, _)| body))
}

/// [`quick_fused`], and how far each toe of the bead runs out.
fn quick_run(
    pick: &FilletPick,
    parts: &[(&str, &Body)],
    size: FilletSize,
    face: FilletFace,
    run_out: Option<f64>,
    deep: Option<f64>,
) -> Option<std::result::Result<(Body, toe_runs::RunOuts), WeldNotice>> {
    let fused = |region: Region2, corner: Vec2, toes: [Vec2; 2]| match deep {
        Some(deep) => fused_section(region, corner, toes, face, deep),
        None => Ok(region),
    };
    let _span = solidcraft_profile::span("weld", "quick_fillet");
    let joint_span = solidcraft_profile::span("weld", "quick_fillet_joint_faces");
    let (pair, on) = joint_faces(pick, parts)?;
    drop(joint_span);
    let body = |i: usize| parts[on[i].0].1;
    // a concave face dips towards the root: a throat's legs are that much longer (as the
    // kernel's bead sizes them)
    let dip = match face {
        FilletFace::Concave { depth } => depth,
        _ => 0.0,
    };
    let (first, second) = (face_surface(body(0), on[0].1)?, face_surface(body(1), on[1].1)?);
    match (first, second) {
        (FaceSurface::Plane { .. }, FaceSurface::Plane { .. }) => {
            let c = corner_with_openings(pair, on, parts, size, face, run_out, false)?;
            let toes = c.toes.map(|toe| Vec2::new(dot(toe, arr(c.frame.x)), dot(toe, arr(c.frame.y))));
            match fused(c.region.clone(), Vec2::new(0.0, 0.0), toes) {
                Ok(region) => c.laid(&region, deep).map(|body| Ok((body, c.run_outs))),
                Err(why) => Some(Err(why)),
            }
        }
        (FaceSurface::Plane { .. }, FaceSurface::Cylinder { origin, axis, radius })
        | (FaceSurface::Cylinder { origin, axis, radius }, FaceSurface::Plane { .. }) => {
            let flat = usize::from(!matches!(first, FaceSurface::Plane { .. }));
            let round = 1 - flat;
            let (o, a) = ([origin.x, origin.y, origin.z], [axis.vec().x, axis.vec().y, axis.vec().z]);
            // a cylinder lying along the face: a straight corner, the same section all along
            if dot(a, on[flat].2).abs() < 1e-6 {
                let run = lying_run(pair, on, parts, flat, (o, a, radius), size, (face, None), run_out)?;
                return match run.rooted(face, deep) {
                    Ok(run) => run.prism().map(|body| Ok((body, [run_out; 2]))),
                    Err(why) => Some(Err(why)),
                };
            }
            // a cylinder standing square on the face: a ring
            // (in arcs between the openings under it, B14-1)
            let ring = ring_at(pair, on, parts)?;
            // (over a rolled tube's slit they are one)
            let (mut runs, slits) = direct::ring_runs([body(flat), body(round)], &ring)?;
            let whole = matches!(runs[..], [[a, b]] if b - a >= std::f64::consts::TAU - 1e-9);
            if whole && bare_places(&ring, [body(0), body(1)], &slits) > 0 {
                return None;
            }
            let legs = match size {
                FilletSize::Legs(legs) => legs,
                FilletSize::Throat(a) => [(a + dip) * std::f64::consts::SQRT_2; 2],
            };
            let (on_flat, on_round) = (legs[flat], legs[round]);
            if whole && slits.is_empty() {
                let all: Vec<&Body> = parts.iter().map(|(_, body)| *body).collect();
                let follow = plate_edge::round(&all, body(flat), on[flat].1, &ring, [on_round, on_flat], face);
                // (one that cannot be sewn: the size asked all round, its toe past the edge, told)
                if let Some(body) = follow.and_then(|follow| follow.bead(deep)) {
                    return Some(Ok((body, [None; 2])));
                }
            }
            // on a hole's wall the bead, with its convex face, stays off the axis
            let high = match face {
                FilletFace::Convex { height } => height,
                _ => 0.0,
            };
            if ring.out < 0.0 && on_flat + high >= ring.radius {
                return None;
            }
            let toes = |angle: f64| {
                let (foot, radial) = ring_foot(ring.centre, ring.radius, ring.y, ring.z, angle);
                (vadd(foot, vscale(radial, ring.out * on_flat * 0.98)), vadd(foot, vscale(ring.n, on_round * 0.98)))
            };
            if !whole {
                // (an opening wider under a toe than at the joint: the arc stops where the leg does, where that
                // is near; how far round, in mm at the foot)
                let holds = |far: f64| {
                    let (across, up) = toes(far / ring.radius);
                    all_touch(body(flat), &[across]) && all_touch(body(round), &[up])
                };
                for arc in &mut runs {
                    let [from, to] = arc.map(|t| t * ring.radius);
                    let middle = 0.5 * (from + to);
                    let ends = [pulled_in(from, 1.0, middle, holds).unwrap_or(from), pulled_in(to, -1.0, middle, holds).unwrap_or(to)];
                    *arc = ends.map(|far| far / ring.radius);
                }
            }
            // each toe rests on its part somewhere round the bead: over an opening beside that, which leaves the
            // joint whole, the bead runs on ([`direct::rests`])
            let (centre, n, y, radius) = (ring.centre, ring.n, ring.y, ring.radius);
            let rests_on = |i: usize, line: Track| direct::rests_round(body(i), &line, radius, &runs) == Some(true);
            let rests_across = |far: f64| rests_on(flat, Track::OnFlat { centre, n, y, radius: radius + ring.out * far });
            let rests_up = |far: f64| rests_on(round, Track::OnWall { centre, n, y, radius, up: far });
            if !rests_across(direct::TOE_ASKED * on_flat) || !rests_up(direct::TOE_ASKED * on_round) {
                return None;
            }
            // the section: x up the axis from the face, y the distance from the axis
            let toes = [Vec2::new(0.0, ring.radius + ring.out * on_flat), Vec2::new(on_round, ring.radius)];
            let corner = Vec2::new(0.0, ring.radius);
            let section = |run: Option<f64>| straight_section(corner, toes, face, run);
            let run_outs = match run_out {
                Some(asked) => {
                    let across = |run: f64| (ring.out > 0.0 || on_flat + high + run < ring.radius) && rests_across(on_flat + run);
                    toe_runs::fitted(asked, section, [&across, &|run: f64| rests_up(on_round + run)])?
                }
                None => [None; 2],
            };
            let region = match fused(toe_runs::section(toes, run_outs, section)?, corner, toes) {
                Ok(region) => region,
                Err(why) => return Some(Err(why)),
            };
            if !whole {
                return direct::turned(&ring, &region, &runs, [0.1 * on_round, ring.radius + ring.out * 0.1 * on_flat])
                    .map(|body| Ok((body, run_outs)));
            }
            let frame = Plane { origin: Vec3::from(ring.centre), x: Vec3::from(ring.n), y: Vec3::from(ring.y) };
            let mut made = revolve(&frame, &[region], Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), std::f64::consts::TAU).ok()?;
            match (made.pop(), made.is_empty()) {
                (Some(ring), true) => Some(Ok((ring, run_outs))),
                _ => None,
            }
        }
        _ => None,
    }
}

/// How far apart a flat face and a cylinder that only touches it are where the section of the
/// fillet between them starts (mm): they meet at no angle, so the section has no sharp root.
const ROOT_GAP: f64 = 0.02;

/// How far in from a lying fillet's ends its legs are checked, in turn, where a face is cut back
/// there (mm): the first that holds, then halved to [`END_FIT`] (SM16 B13: a bend ending in round
/// reliefs).
const PULL_IN: [f64; 7] = [0.05, 0.25, 0.5, 1.0, 2.0, 4.0, 8.0];
/// How closely a lying fillet's end is found where a face is cut back (mm).
const END_FIT: f64 = 0.01;

/// The end of a bead at `at` along its joint (`way`: 1 at its start, -1 at its end) where a face
/// is cut back under the legs: where both legs lie on their faces (`holds`), found stepping in
/// towards the `middle` and then halving to [`END_FIT`].
fn pulled_in(at: f64, way: f64, middle: f64, holds: impl Fn(f64) -> bool) -> Option<f64> {
    let i = PULL_IN.iter().take_while(|d| (at + way * **d - middle) * way < 0.0).position(|d| holds(at + way * d))?;
    let mut good = PULL_IN[i];
    let mut bad = if i == 0 { good } else { PULL_IN[i - 1] };
    while good - bad > END_FIT {
        let mid = (bad + good) / 2.0;
        if holds(at + way * mid) {
            good = mid;
        } else {
            bad = mid;
        }
    }
    // (checked PULL_IN[0] in from the bead's end)
    Some(at + way * (good - PULL_IN[0]))
}

/// How far a fillet's leg may reach on the lower of a straight joint's two flat faces ([`leg_room`]).
struct LegRoom {
    /// The share of the weld's size whose leg reaches just that far.
    share: f64,
    /// Which face it is: its part, and whether it is the wall rising from the joint.
    part: usize,
    rising: bool,
    /// The leg asked there, and the longest that stays on the face.
    asked: f64,
    fits: f64,
    /// Both legs asked lie on their faces in the joint's middle.
    middle: bool,
}

/// The room for the legs of a fillet of `size` along the joint `pick`, read off its two flat faces'
/// edges ([`track::ledge`]: a notch, or a corner cut off the face, is no end of it), but for one where a
/// rounding starts: the leg runs on over it ([`over_round`]). At a gusset's low nose only as high as that is
/// ([`direct::nose`]).
/// `None` for any other joint, where the legs asked fit all along, and where a face is cut back
/// from the joint's own line (a channel's end cut at a slant, a knife-edged gusset) or ends within the
/// flush mark's height of it ([`MARK_HEIGHT`]): no leg fits there.
fn leg_room(pick: &FilletPick, parts: &[(&str, &Body)], size: FilletSize, face: FilletFace) -> Option<LegRoom> {
    let (pair, on) = joint_faces(pick, parts)?;
    if on.iter().any(|&(part, f, _)| parts[part].1.planar_face(f).is_none()) {
        return None;
    }
    // (the joint itself, from legs that hardly leave it)
    let c = straight_corner(pair, on, parts, FilletSize::Legs([2.0 * TOUCH; 2]), FilletFace::Flat, None, false)?;
    let (na, nb) = (on[0].2, on[1].2);
    let ways = [arr(c.frame.x), vunit(vsub(na, vscale(nb, dot(na, nb))))?];
    let (half, dip, legs) = corner_legs(ways, size, face)?;
    let mut tight: Option<LegRoom> = None;
    for i in [0, 1] {
        let (part, f, n) = on[i];
        let place = |p: Vec3| {
            let w = vsub(arr(p), c.root);
            [dot(w, c.along), dot(w, ways[i])]
        };
        // (over an opening in the joint no bead follows a rounding)
        let rounding = || over_round::rounding(parts[part].1, (f, n), [c.root, c.along], ways[i], [c.from, c.to]);
        let round = if c.runs.len() == 1 { rounding().map(|[flat, ..]| flat) } else { None };
        let mut outer: Vec<Vec<[f64; 2]>> = Vec::new();
        // (a hole in the face is no end of it: the bead is built over it, and told, #24180 W19)
        let outline = direct::outline(parts[part].1, f, |p| dot(vsub(p, c.root), c.along));
        for (e, (_, points)) in parts[part].1.edge_faces_and_points().iter().enumerate().filter(|(_, (fs, _))| fs.contains(&(f as u32))) {
            let mut ends_it = false;
            for w in points.windows(2) {
                let (p, q) = (place(w[0]), place(w[1]));
                if round.is_some_and(|flat| (p[1] - flat).abs() <= TOUCH && (q[1] - flat).abs() <= TOUCH) {
                    continue;
                }
                // the piece of the edge over the joint; of one that starts on the joint's line, short of
                // the joint's ends, where the face's upright sides rise
                let low = p[1].min(q[1]) <= TOUCH;
                let inset = if low { TOUCH } else { 0.0 };
                let (from, to) = (p[0].min(q[0]).max(c.from + inset), p[0].max(q[0]).min(c.to - inset));
                if from > to {
                    continue;
                }
                let high = |t: f64| if (q[0] - p[0]).abs() < 1e-9 { [p[1], q[1]] } else { [p[1] + (q[1] - p[1]) * (t - p[0]) / (q[0] - p[0]); 2] };
                let highs = [high(from), high(to)].concat();
                if highs.iter().all(|h| *h <= TOUCH) {
                    continue;
                }
                if low {
                    return None;
                }
                if outline.as_ref().is_some_and(|edges| !edges.contains(&(e as u32))) {
                    continue;
                }
                ends_it = true;
            }
            if ends_it {
                outer.push(points.iter().map(|&p| place(p)).collect());
            }
        }
        let (reach, on_joint) = ([c.from, c.to], [c.root, c.along, ways[i]]);
        let nose = direct::nose(parts[part].1, f, on[1 - i].2, on_joint, reach, direct::TOE_ASKED * legs[i]);
        let room = nose.into_iter().fold(track::ledge(&outer, reach, TOUCH), f64::min);
        let share = match size {
            FilletSize::Legs(_) => room / legs[i],
            FilletSize::Throat(a) => (room * half - dip) / a,
        };
        if share < 1.0 && tight.as_ref().is_none_or(|t| share < t.share) {
            tight = Some(LegRoom { share, part, rising: foot::rises(pick, parts, (part, f)), asked: legs[i], fits: room, middle: false });
        }
    }
    let middle = vadd(c.root, vscale(c.along, 0.5 * (c.from + c.to)));
    let held = |i: usize| {
        let toe = vadd(middle, vscale(ways[i], 0.98 * legs[i]));
        parts[on[i].0].1.face_within(toe.into(), TOUCH).ok().flatten().is_some()
    };
    tight.filter(|t| t.share > 0.0 && t.fits > MARK_HEIGHT).map(|t| LegRoom { middle: held(0) && held(1), ..t })
}

/// Of a fillet of `size` in the corner between the unit `ways` up its two faces: the cosine of half its angle, how
/// deep `face` dips, and the legs.
fn corner_legs(ways: [[f64; 3]; 2], size: FilletSize, face: FilletFace) -> Option<(f64, f64, [f64; 2])> {
    let half = Some(((1.0 + dot(ways[0], ways[1])) / 2.0).max(0.0).sqrt()).filter(|h| *h > 1e-6)?;
    let dip = if let FilletFace::Concave { depth } = face { depth } else { 0.0 };
    let legs = match size {
        FilletSize::Legs(legs) => legs,
        FilletSize::Throat(a) => [(a + dip) / half; 2],
    };
    Some((half, dip, legs))
}

/// The refusal of a fillet of `size` along the joint `pick` where a leg runs off a wall that falls to a low end of the
/// joint or to a point there (a gusset, [`direct::nose`]): the wall's own shape, no opening in it. The kernel lays the
/// size asked on over openings and takes such an end for one, with nothing behind the bead (W794). With the wall's
/// part and face. `None` for any other joint.
fn past_low_end(
    pick: &FilletPick,
    parts: &[(&str, &Body)],
    size: FilletSize,
    face: FilletFace,
) -> Option<((usize, usize), crate::weld_fillet::FilletRefusal)> {
    let (pair, on) = joint_faces(pick, parts)?;
    if on.iter().any(|&(part, f, _)| parts[part].1.planar_face(f).is_none()) {
        return None;
    }
    // (the joint itself, as [`pointed_fillet`] reads it)
    let c = straight_corner(pair, on, parts, FilletSize::Legs([HARDLY_OUT; 2]), FilletFace::Flat, None, false)?;
    let ways = [vunit(c.toes[0])?, vunit(c.toes[1])?];
    // (a corner that both faces go out from: the seam two parts only touch along, a mitre's on top, is no fillet's, and
    // the kernel's refusal names the weld that goes there)
    let middle = vadd(c.root, vscale(c.along, 0.5 * (c.from + c.to)));
    let goes_out = |i: usize| all_touch(parts[on[i].0].1, &[vadd(middle, vscale(ways[i], 2.0 * direct::BESIDE))]);
    if !goes_out(0) || !goes_out(1) {
        return None;
    }
    let (_, _, legs) = corner_legs(ways, size, face)?;
    let low = [0, 1].into_iter().filter_map(|i| {
        let ((part, f, _), (_, _, m)) = (on[i], on[1 - i]);
        let (body, leg, ends) = (parts[part].1, direct::TOE_ASKED * legs[i], [c.from, c.to]);
        let low = direct::nose(body, f, m, [c.root, c.along, ways[i]], ends, leg)?;
        // (a wall in several faces may go on where this one falls)
        (direct::rests(body, [c.root, c.along, vscale(ways[i], leg)], ends, &[ends], || true) == Some(false)).then_some((low, (part, f)))
    });
    let (low, wall) = low.min_by(|a, b| a.0.total_cmp(&b.0))?;
    let why = if low > TOUCH {
        KernelError::TooLarge(format!("the largest leg that fits is {low:.3}"))
    } else {
        KernelError::Failed("a wall along the joint runs out to a point at its end, where no leg fits".to_owned())
    };
    Some((wall, crate::weld_fillet::FilletRefusal::Kernel(why)))
}

/// The size of a fillet of `size` along `joints` whose legs stay on the low end of a wall that holds
/// them in the joint's middle (a gusset's nose), a little under it as FG11's, and the notice that names
/// the face. `None` where one of `undone`, the joints not built, has another reason ([`leg_room`]).
/// shortcut: one size for the whole weld; upgrade when joints of one weld are to differ in size.
fn legs_at_low_end(
    joints: &[FilletPick],
    undone: &[FilletPick],
    parts: &[(&str, &Body)],
    size: FilletSize,
    face: FilletFace,
) -> Option<(FilletSize, WeldNotice)> {
    let room = |pick: &FilletPick| leg_room(pick, parts, size, face);
    let rooms: Vec<LegRoom> = joints.iter().filter_map(room).collect();
    if !undone.iter().all(|pick| room(pick).is_some()) || !rooms.iter().any(|r| r.middle) {
        return None;
    }
    let tight = rooms.into_iter().min_by(|a, b| a.share.total_cmp(&b.share))?;
    let k = 0.98 * tight.share;
    let fits = match size {
        FilletSize::Legs([z1, z2]) => FilletSize::Legs([z1 * k, z2 * k]),
        FilletSize::Throat(a) => FilletSize::Throat(a * k),
    };
    // (a concave face's dip is no share of the throat: its leg is that much longer)
    let legs = match (size, face) {
        (FilletSize::Throat(a), FilletFace::Concave { depth }) => tight.asked * (a * k + depth) / (a + depth),
        _ => 0.98 * tight.fits,
    };
    Some((fits, WeldNotice::LegCapped { part: parts[tight.part].0.to_owned(), rising: tight.rising, asked: tight.asked, legs }))
}

/// The fillet at a straight corner of two flat faces, its ends stopped where a leg would run off
/// a wall cut at a slant (W133: a channel's flange) or running out to nothing (a gusset without a
/// nose that has an opening in its joint: without one it is [`pointed_fillet`]'s). `None` as [`quick_fillet`]'s, and for any other joint: along a
/// gusset with a low nose the leg is made to fit ([`legs_at_low_end`]).
fn cut_back_fillet(pick: &FilletPick, parts: &[(&str, &Body)], size: FilletSize, face: FilletFace) -> Option<Body> {
    let (pair, on) = joint_faces(pick, parts)?;
    if on.iter().any(|&(part, face, _)| parts[part].1.planar_face(face).is_none())
        || !(foot::on_slanted_wall(pick, parts) || foot::runs_out(pick, parts))
    {
        return None;
    }
    let c = corner_with_openings(pair, on, parts, size, face, None, true)?;
    c.prisms(&c.region)
}

/// Legs (mm) that hardly leave a joint, to read the joint itself with: a toe that comes off its wall within 0.1 of the
/// joint's end is taken to reach it, so that a slope down to there of more than 1.1 degrees is read (at 0.02, 11).
const HARDLY_OUT: f64 = 0.002;

/// The fillet at a straight corner of two flat faces, one of which runs out to a point at the joint's end
/// (a gusset without a nose), and the share of `size` it has. At the point itself no leg fits, so the size
/// is kept and the bead ends where its leg reaches that face's sloping edge, however far back that is.
/// Where a leg runs off its face all along (a plate too narrow) it is the largest size that fits, and
/// `None` only where none does, for any other joint, and for a leg higher than the face.
/// shortcut: a joint with an opening in it is [`cut_back_fillet`]'s, which stops 8 mm short at most;
/// upgrade when a gusset with a mouse hole and no nose is asked for at a large size.
fn pointed_fillet(pick: &FilletPick, parts: &[(&str, &Body)], size: FilletSize, face: FilletFace) -> Option<(Body, f64)> {
    let (pair, on) = joint_faces(pick, parts)?;
    if on.iter().any(|&(part, f, _)| parts[part].1.planar_face(f).is_none()) || foot::on_slanted_wall(pick, parts) {
        return None;
    }
    // (the joint itself, from legs that hardly leave it)
    let c = straight_corner(pair, on, parts, FilletSize::Legs([HARDLY_OUT; 2]), FilletFace::Flat, None, false)?;
    let ways = [vunit(c.toes[0])?, vunit(c.toes[1])?];
    // the edges that lean in over the joint from its ends: whose face, where each leaves the joint, and
    // how far along the joint it goes for each mm up its face
    let mut slopes: Vec<(usize, f64, f64)> = Vec::new();
    for i in [0, 1] {
        let (part, f, _) = on[i];
        for (_, points) in parts[part].1.edge_faces_and_points().iter().filter(|(fs, _)| fs.contains(&(f as u32))) {
            // (a straight edge has its two ends for points)
            let [a, b] = points[..] else { continue };
            for (p, q) in [(arr(a), arr(b)), (arr(b), arr(a))] {
                let Some(e) = vunit(vsub(q, p)) else { continue };
                let v = vsub(p, c.root);
                let t = dot(v, c.along);
                let off = vsub(v, vscale(c.along, t));
                let (lean, rise) = (dot(e, c.along), dot(e, ways[i]));
                let over = (lean > 1e-6 && t <= c.from + TOUCH) || (lean < -1e-6 && t >= c.to - TOUCH);
                if over && rise > 1e-6 && dot(off, off) <= TOUCH * TOUCH {
                    slopes.push((i, t, lean / rise));
                }
            }
        }
    }
    let half = Some(((1.0 + dot(ways[0], ways[1])) / 2.0).max(0.0).sqrt()).filter(|h| *h > 1e-6)?;
    let dip = if let FilletFace::Concave { depth } = face { depth } else { 0.0 };
    let legs = |k: f64| match over_round::scaled(size, k) {
        FilletSize::Legs(legs) => legs,
        FilletSize::Throat(a) => [(a + dip) / half; 2],
    };
    let ends = |legs: [f64; 2]| {
        slopes.iter().fold((c.from, c.to), |(from, to), &(i, t, per)| {
            let at = t + per * legs[i];
            if per > 0.0 { (from.max(at), to) } else { (from, to.min(at)) }
        })
    };
    let long = |(from, to): (f64, f64)| to - from > 0.1;
    if slopes.is_empty() || !long(ends(legs(1.0))) {
        return None;
    }
    // each toe rests on its face somewhere along the bead, over an opening beside that it runs on ([`direct::rests`]);
    // on the face that leans in, at the bead's ends too
    let held = |k: f64| {
        let legs = legs(k);
        let (from, to) = ends(legs);
        let on_part = |i: usize| {
            let (body, toe) = (parts[on[i].0].1, vscale(ways[i], direct::TOE_ASKED * legs[i]));
            let at = |t: f64| vadd(vadd(c.root, toe), vscale(c.along, t));
            let leans = slopes.iter().any(|slope| slope.0 == i);
            (!leans || all_touch(body, &[at(from + 0.05), at(to - 0.05)]))
                && direct::rests(body, [c.root, c.along, toe], [from, to], &[[from, to]], || false) == Some(true)
        };
        long((from, to)) && on_part(0) && on_part(1)
    };
    let share = if held(1.0) { 1.0 } else { over_round::most(held)? };
    let legs = legs(share);
    let (from, to) = ends(legs);
    let y = arr(c.frame.y);
    let toes = [Vec2::new(legs[0], 0.0), Vec2::new(legs[1] * dot(ways[1], ways[0]), legs[1] * dot(ways[1], y))];
    let region = straight_section(Vec2::new(0.0, 0.0), toes, face, None)?;
    Some((extrude_planar_regions(&c.frame, &[region], from, to).ok()?, share))
}

/// A fillet made directly along the straight corner between a flat face and a cylinder that
/// lies along it (its axis `axis` through `o`, parallel to the face): a round bar lying on a
/// plate, a sheet's straight end on a curved sheet, a web standing along a pipe. The section is
/// the same all along, so it is extruded: the leg on the flat face (`flat`: which of the
/// joint's two faces it is), the leg on the cylinder, and the face. Round a bar that only touches
/// the face the legs run from the corner under its widest point (out along the face, up the
/// side), the groove under it filled; elsewhere (inside a tube, a bar sunk into the face) from
/// the root, the leg on the cylinder along its arc.
/// The side of the cylinder is the one the flat face was picked on.
///
/// Here before it is extruded: its section in its frame (x across the flat face, y
/// off it, the origin on the face under the cylinder's axis, along the axis `x × y`), from `from`
/// to `to` along the axis.
#[derive(Clone)]
struct LyingRun {
    frame: Plane,
    region: Region2,
    from: f64,
    to: f64,
    /// Where the leg on the flat face ends, across from the axis (its sign: the bead's side).
    toe: f64,
    /// Halfway between the axis and the toe, across, where the section lies on the flat face.
    middle: f64,
    /// The part the flat face is on.
    flat_part: usize,
    /// Where the section starts on the flat face, its toes on that face and on the cylinder, and the corner its
    /// legs are measured from.
    root: Vec2,
    toes: [Vec2; 2],
    corner: Vec2,
    /// The angle between its legs there.
    wedge: f64,
    /// How its ends are shaped at `from` and at `to`: square but where [`lying`] shapes them.
    ends: [End; 2],
}

impl LyingRun {
    /// It with the root of a penetration `deep` in its section, where one is asked.
    fn rooted(self, face: FilletFace, deep: Option<f64>) -> std::result::Result<LyingRun, WeldNotice> {
        let Some(deep) = deep else { return Ok(self) };
        let region = deep::beside_round(self.region.clone(), self.toes, self.corner, face, deep)?;
        Ok(LyingRun { region, ..self })
    }

    fn prism(&self) -> Option<Body> {
        extrude_planar_regions(&self.frame, std::slice::from_ref(&self.region), self.from, self.to).ok()
    }

    /// The point on the flat face under the axis at end `e` (0 `from`, 1 `to`), and the way out
    /// of the run there.
    fn end(&self, e: usize) -> ([f64; 3], [f64; 3]) {
        let along = cross(arr(self.frame.x), arr(self.frame.y));
        let (t, way) = if e == 1 { (self.to, 1.0) } else { (self.from, -1.0) };
        (vadd(arr(self.frame.origin), vscale(along, t)), vscale(along, way))
    }

    /// Where end `e` of this run and end `f` of `other`, on the same flat face, meet when carried
    /// on along their axes: how far each is carried and the point, on the face. `None` for runs
    /// in line or on other faces, or ends farther from the point than a few of the bead's widths
    /// (or already that far past it).
    fn meets(&self, e: usize, other: &LyingRun, f: usize) -> Option<(f64, f64, [f64; 3])> {
        let n = arr(self.frame.y);
        if self.flat_part != other.flat_part || dot(n, arr(other.frame.y)) < 1.0 - 1e-9 {
            return None;
        }
        let ((p, d), (q, g)) = (self.end(e), other.end(f));
        if dot(vsub(q, p), n).abs() > TOUCH {
            return None;
        }
        // p + d·s = q + g·u on the face
        let det = dot(cross(d, g), n);
        if det.abs() < RUNS_TURN_LEAST.det_sin() {
            return None;
        }
        let w = vsub(q, p);
        let (s, u) = (dot(cross(w, g), n) / det, dot(cross(w, d), n) / det);
        // shortcut: a reach of a few bead widths (the reliefs and notches met so far, r3 on a1),
        // a measured gap in the parts once reliefs wider than that need joining
        let wide = self.toe.abs().max(other.toe.abs());
        let reach = -wide..=CORNER_REACH * wide;
        (reach.contains(&s) && reach.contains(&u)).then(|| (s, u, vadd(p, vscale(d, s))))
    }

    /// Carries end `e` on by `s` (never back).
    fn carry(&mut self, e: usize, s: f64) {
        if s > 0.0 {
            if e == 1 {
                self.to += s;
            } else {
                self.from -= s;
            }
        }
    }
}

/// The least turn between two lying runs joined at a corner (radians): runs nearer in line are
/// left apart.
const RUNS_TURN_LEAST: f64 = 10.0 * std::f64::consts::PI / 180.0;
/// How many of the bead's widths an end of a lying run may lie from the corner it is carried to.
const CORNER_REACH: f64 = 4.0;

fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// The lying run ([`LyingRun`]) of a fillet pick, where its joint is a flat face and a cylinder
/// lying along it ([`quick_fillet`]'s case for it).
/// (`faces`: the face, and its second half's where it has two.)
fn lying_of(pick: &FilletPick, parts: &[(&str, &Body)], size: FilletSize, faces: (FilletFace, Option<FilletFace>)) -> Option<LyingRun> {
    let (pair, on) = joint_faces(pick, parts)?;
    let surface = |i: usize| face_surface(parts[on[i].0].1, on[i].1);
    let (flat, (origin, axis, radius)) = match (surface(0)?, surface(1)?) {
        (FaceSurface::Plane { .. }, FaceSurface::Cylinder { origin, axis, radius }) => (0, (origin, axis, radius)),
        (FaceSurface::Cylinder { origin, axis, radius }, FaceSurface::Plane { .. }) => (1, (origin, axis, radius)),
        _ => return None,
    };
    let (o, a) = (arr(origin), arr(axis.vec()));
    if dot(a, on[flat].2).abs() >= 1e-6 {
        return None;
    }
    lying_run(pair, on, parts, flat, (o, a, radius), size, faces, None)
}

/// Beads of one fillet along bends that end in reliefs, the runs meeting round a corner (SM16,
/// AlexanderMech 19 Dec: one ring, past the reliefs): two lying runs ([`LyingRun`]) on the same flat
/// face whose ends lie near where their axes cross are each carried on to that point and, at an
/// outside corner, the section is turned round it from the one run's to the other's, the pieces
/// joined into one bead. In the corner the bead lies on the flat face in the relief. `beads[k]`
/// is `picks[k]`'s bead, `laid[k]` its size and face; the beads of other joints are kept as they are. `deep`: the
/// penetration those have. With what to tell of the corners.
fn relief_corners(
    picks: &[FilletPick],
    parts: &[(&str, &Body)],
    laid: &[(FilletSize, FilletFace)],
    deep: Option<f64>,
    beads: Vec<Body>,
) -> (Vec<Body>, Vec<WeldNotice>) {
    let _span = solidcraft_profile::span("weld", "relief_corners");
    if beads.len() < 2 || beads.len() != picks.len() {
        return (beads, Vec::new());
    }
    // (as `quick_run` lays them: bare where the root is not made, which it tells)
    let rooted = |run: LyingRun, face: FilletFace| run.clone().rooted(face, deep).unwrap_or(run);
    let mut runs: Vec<Option<LyingRun>> =
        picks.iter().zip(laid).map(|(pick, &(size, face))| lying_of(pick, parts, size, (face, None)).map(|run| rooted(run, face))).collect();
    if runs.iter().flatten().count() < 2 {
        return (beads, Vec::new());
    }
    let corners = runs_meeting(&mut runs);
    if corners.is_empty() {
        return (beads, Vec::new());
    }
    // the runs carried on, each its own group to begin with
    let mut groups: Vec<Option<Body>> = beads.into_iter().map(Some).collect();
    for (i, run) in runs.iter().enumerate() {
        if corners.iter().any(|c| c.0 == i || c.2 == i)
            && let Some(prism) = run.as_ref().and_then(LyingRun::prism)
        {
            groups[i] = Some(prism);
        }
    }
    let (bodies, turned) = round_corners(&runs, groups, corners);
    (bodies, turned.told(deep.is_some()))
}

/// A corner two lying runs meet at: the one run and its end, the other and its, and the point.
type RunsMeet = (usize, usize, usize, usize, [f64; 3]);

/// The corners `runs` meet at, each end joined to the nearest end it meets and carried on to it.
fn runs_meeting(runs: &mut [Option<LyingRun>]) -> Vec<RunsMeet> {
    let mut used = vec![[false; 2]; runs.len()];
    let mut corners: Vec<RunsMeet> = Vec::new();
    for i in 0..runs.len() {
        for e in 0..2 {
            let mut best: Option<(f64, usize, usize, f64, f64, [f64; 3])> = None;
            for j in (0..runs.len()).filter(|&j| j != i) {
                for f in 0..2 {
                    let (Some(a), Some(b)) = (&runs[i], &runs[j]) else { continue };
                    if used[i][e] || used[j][f] {
                        continue;
                    }
                    if let Some((s, u, p)) = a.meets(e, b, f) {
                        let far = s.abs().max(u.abs());
                        if best.is_none_or(|nearest| far < nearest.0) {
                            best = Some((far, j, f, s, u, p));
                        }
                    }
                }
            }
            if let Some((_, j, f, s, u, p)) = best {
                used[i][e] = true;
                used[j][f] = true;
                corners.push((i, e, j, f, p));
                if let Some(run) = runs[i].as_mut() {
                    run.carry(e, s);
                }
                if let Some(run) = runs[j].as_mut() {
                    run.carry(f, u);
                }
            }
        }
    }
    corners
}

/// How the corners of a ring came out ([`round_corners`]): whether one stays open, has a step, or grows from one
/// size to another.
#[derive(Default)]
struct Turned {
    open: bool,
    stepped: bool,
    grown: bool,
}

impl Turned {
    /// What the user is told of them. `deep`: the runs have a penetration, which a corner that grows has not.
    fn told(&self, deep: bool) -> Vec<WeldNotice> {
        let words = [(self.open, CORNER_OPEN), (self.stepped, CORNER_STEP)];
        let mut told: Vec<WeldNotice> = words.into_iter().filter(|(is, _)| *is).map(|(_, words)| WeldNotice::Curved(words.to_owned())).collect();
        if deep && self.grown {
            told.push(WeldNotice::PenetrationNotAtCorners);
        }
        told
    }
}

/// The beads `groups` of `runs`, one of each, joined at `corners` ([`runs_meeting`]), the section
/// turned round each outside one; and how that came out.
fn round_corners(runs: &[Option<LyingRun>], mut groups: Vec<Option<Body>>, corners: Vec<RunsMeet>) -> (Vec<Body>, Turned) {
    let mut how = Turned::default();
    let mut owner: Vec<usize> = (0..groups.len()).collect();
    let find = |owner: &[usize], mut k: usize| {
        while owner[k] != k {
            k = owner[k];
        }
        k
    };
    let union = |a: &Body, b: &Body| solidcraft_kernel::boolean(a, b, BoolOp::Union).ok().flatten();
    let mut apart: Vec<Body> = Vec::new();
    for (i, e, j, f, p) in corners {
        let (Some(a), Some(b)) = (runs[i].as_ref(), runs[j].as_ref()) else { continue };
        let wedge = corner_between(a, e, b, f, p, &mut how);
        // (on the inside of the turn the two runs overlap at the point: no piece there)
        let outside = dot(b.end(f).1, vscale(arr(a.frame.x), a.toe.signum())) > 0.0;
        how.open |= outside && wedge.is_none();
        let (gi, gj) = (find(&owner, i), find(&owner, j));
        let Some(mut joined) = groups[gi].take() else { continue };
        if let Some(w) = &wedge {
            match union(&joined, w) {
                Some(one) => joined = one,
                None => {
                    how.open = true;
                    apart.push(w.clone());
                }
            }
        }
        if gj != gi
            && let Some(other) = groups[gj].take()
        {
            match union(&joined, &other) {
                Some(one) => {
                    joined = one;
                    owner[gj] = gi;
                }
                None => {
                    how.open = true;
                    groups[gj] = Some(other);
                }
            }
        }
        how.open |= joined.material_region_count() > 1;
        groups[gi] = Some(joined);
    }
    (groups.into_iter().flatten().chain(apart).collect(), how)
}

/// The piece round the corner `p` where run `a`'s end `e` meets end `f` of run `b`: the one section turned round it
/// ([`corner_turn`]), or, of runs of two sizes, grown from the one's to the other's ([`corner_grown`]); where that does
/// not build the smaller one turned, with a step up to the larger, as `how` then says.
fn corner_between(a: &LyingRun, e: usize, b: &LyingRun, f: usize, p: [f64; 3], how: &mut Turned) -> Option<Body> {
    let same = |v: Vec2, w: Vec2| cad_geom::section_points::same_mirrored(v, w, 1e-6);
    if same(a.toes[0], b.toes[0]) && same(a.toes[1], b.toes[1]) {
        return corner_turn(a, e, b, f, p);
    }
    if let Some(grown) = corner_grown(a, e, b, f, p) {
        how.grown = true;
        return Some(grown);
    }
    let turned = if a.toe.abs() <= b.toe.abs() { corner_turn(a, e, b, f, p) } else { corner_turn(b, f, a, e, p) };
    how.stepped |= turned.is_some();
    turned
}

/// The corner that goes over smoothly from run `a`'s size to run `b`'s (AlexanderMech, 24 Dec).
/// shortcut: runs square to each other only, with faces of like parts whose toe lies on the flat face; upgrade when a
/// sheet with another corner asks for one.
fn corner_grown(a: &LyingRun, e: usize, b: &LyingRun, f: usize, p: [f64; 3]) -> Option<Body> {
    let [out_a, out_b] = [a, b].map(|run| vscale(arr(run.frame.x), run.toe.signum()));
    let ends = [a.end(e), b.end(f)];
    // (an outside corner: each run goes on the way the other faces; past the point there is sheet)
    let square = dot(ends[0].1, out_b) > 0.999 && dot(ends[1].1, out_a) > 0.999;
    let past = ends.iter().any(|(q, way)| dot(vsub(*q, p), *way) > TOUCH);
    let on_floor = [a, b].iter().all(|run| run.toes[0].y.abs() <= 1e-6);
    if !square || past || !on_floor {
        return None;
    }
    let section = |run: &LyingRun| EndSection::parts(&run.region.outer.segs, run.toes, run.toe.signum());
    let corner = ReliefCorner { runs: [section(a)?, section(b)?], starts: [a, b].map(|run| 0.5 * run.root.x.abs()) };
    heels::lofted(|t| corner.at(t), p, [out_a, out_b, arr(a.frame.y)])
}

/// The piece that turns run `a`'s section round the corner `p` where its end `e` meets end `f` of
/// run `b`: `a`'s section revolved about the face's normal through `p` until it faces along `b`.
/// `None` at an inside corner (the bead on the inside of the turn: the two runs carried to `p`
/// already overlap there) and where the turn is near a full reversal.
fn corner_turn(a: &LyingRun, e: usize, b: &LyingRun, f: usize, p: [f64; 3]) -> Option<Body> {
    let n = arr(a.frame.y);
    let (d, leave) = (a.end(e).1, vscale(b.end(f).1, -1.0));
    let (out_a, out_b) = (vscale(arr(a.frame.x), a.toe.signum()), vscale(arr(b.frame.x), b.toe.signum()));
    if dot(leave, out_a) >= 0.0 {
        return None;
    }
    let turn = dot(d, leave).clamp(-1.0, 1.0).det_acos();
    if turn > std::f64::consts::PI - RUNS_TURN_LEAST {
        return None;
    }
    let frame = Plane { origin: Vec3::from(p), x: a.frame.x, y: a.frame.y };
    // a point in the turned piece: halfway round, halfway out along the face, just above it
    let inside = vadd(vadd(p, vscale(vunit(vadd(out_a, out_b))?, a.middle.abs())), vscale(n, 0.1));
    // (which way a revolve turns depends on the side of the axis its section lies on: both tried)
    [1.0, -1.0].into_iter().find_map(|sign| {
        let mut made = revolve(&frame, std::slice::from_ref(&a.region), Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), sign * turn).ok()?;
        let piece = made.pop().filter(|_| made.is_empty())?;
        piece.contains(Vec3::from(inside)).then_some(piece)
    })
}

/// The [`LyingRun`] of a joint. `None` where the two do not meet, a leg runs off its part, or the face cannot be built.
fn lying_run(
    pair: [[f64; 3]; 2],
    on: [(usize, usize, [f64; 3]); 2],
    parts: &[(&str, &Body)],
    flat: usize,
    (o, axis, radius): ([f64; 3], [f64; 3], f64),
    size: FilletSize,
    (face, second): (FilletFace, Option<FilletFace>),
    run_out: Option<f64>,
) -> Option<LyingRun> {
    let round = 1 - flat;
    let body = |i: usize| parts[on[i].0].1;
    let touches = |i: usize, p: [f64; 3]| body(i).face_within(p.into(), TOUCH).ok().flatten().is_some();
    let n = on[flat].2;
    // along the corner: the axis, square to the face's normal; across the face, square to both
    let along = vunit(vsub(axis, vscale(n, dot(axis, n))))?;
    let across = cross(n, along);
    // the section: x across the face, y off it, its origin on the face under the axis
    let height = dot(vsub(o, pair[flat]), n);
    let origin = vsub(o, vscale(n, height));
    if radius <= 1e-6 || height.abs() > radius + TOUCH {
        return None;
    }
    // half the width the face cuts the cylinder to (none where the cylinder only touches it)
    let half_width = (radius * radius - height * height).max(0.0).sqrt();
    // a bar's outside, or the inside of a tube
    let v = vsub(pair[round], o);
    let out = if dot(on[round].2, vsub(v, vscale(along, dot(v, along)))) >= 0.0 { 1.0 } else { -1.0 };
    // the side of the axis the joint was picked on: by the flat face's point, else the round one's
    let side_of = |p: [f64; 3]| dot(vsub(p, origin), across);
    let picked = if side_of(pair[flat]).abs() > 1e-6 { side_of(pair[flat]).signum() } else { side_of(pair[round]).signum() };
    // where the bead does not fit on that side, the round face's own pick names the side (SM16:
    // one plate pick for the four bends round a box lies outside only two of them)
    let other = side_of(pair[round]);
    let other = (other.abs() > 1e-6 && other.signum() != picked).then_some(-picked);
    let run = |side: f64| -> Option<LyingRun> {
        // the root, where the face meets the cylinder on that side, and its angle round the axis
        let root_x = side * half_width;
        let root_angle = (-height).det_atan2(root_x);
        // the cosine of half the angle the two legs leave the root at
        let half = ((1.0 + out * height / radius) / 2.0).max(0.0).sqrt();
        let dip = match face {
            FilletFace::Concave { depth } => depth,
            _ => 0.0,
        };
        // a cylinder that only touches the face (a round bar lying on a plate) meets it at no angle:
        // the wedge between them closes to nothing at the line of contact (here under 18°), so legs
        // measured from there leave a sliver (a3 on a 20 mm rod: 1.2 mm high). Round a bar the legs
        // are then read as a leg gauge reads them, from the corner the face makes with the bar's side
        // where it is widest, out along the face and up the side, a throat's legs those of that right
        // angle (a·√2); the groove under that corner, a flare-bevel groove (AWS D1.1:2025 clause 3),
        // is filled flush (4.5.1.4). A bar sunk deeper meets the face at a real angle: legs from its root.
        let touching = out * height / radius > 0.95;
        let gauge = touching && out > 0.0;
        let legs = match size {
            FilletSize::Legs(legs) => legs,
            FilletSize::Throat(a) if gauge => [(a + dip) * std::f64::consts::SQRT_2; 2],
            FilletSize::Throat(_) if half < 1e-6 => return None,
            FilletSize::Throat(a) => [(a + dip) / half; 2],
        };
        let wedge = if gauge { std::f64::consts::FRAC_PI_2 } else { 2.0 * half.min(1.0).det_acos() };
        let legs = match second {
            Some(second) => lying::legs_of_halves(size, wedge, [face, second])?,
            None => legs,
        };
        let (on_flat, on_round) = (legs[flat], legs[round]);
        let on_circle = |angle: f64| Vec2::new(radius * angle.det_cos(), height + radius * angle.det_sin());
        // a sheet's bend ends where the flat wall over it starts: a leg longer than that goes on up the wall,
        // which the bend's circle would leave into the sheet
        let ways = [origin, across, n];
        let centre = Vec2::new(0.0, height);
        let wall = if out > 0.0 { lying::wall_over(body(round), on[round].1, ways, (centre, radius), [root_angle, side]) } else { None };
        let up_wall = wall.and_then(|(face, line)| {
            let reach = if gauge { line.reach_up(on_round) } else { line.reach_along(root_angle, on_round) };
            Some((face, line, reach?))
        });
        // shortcut: not up a wall that leans out over the leg on the flat face (a bend short of a quarter turn), whose
        // legs a gauge does not read from under the bend's side; upgrade to legs from where wall and face meet
        if gauge && up_wall.is_some_and(|(_, line, _)| line.out().y < -1e-6) {
            return None;
        }
        let (toe_flat, toe_angle) = if gauge {
            // the toe up the side: the bar's point that high above the face, below its top
            let up = on_round - height;
            if up_wall.is_none() && up >= radius {
                return None;
            }
            let round_at = || up.det_atan2(side * (radius * radius - up * up).sqrt());
            (Vec2::new(side * (radius + on_flat), 0.0), up_wall.map_or_else(round_at, |(_, line, _)| line.ends))
        } else {
            // the leg on the cylinder runs along its arc, less than a quarter turn; inside a tube the
            // flat leg stays inside it
            let turn = up_wall.map_or(on_round / radius, |(_, line, _)| line.turned(root_angle));
            if turn >= std::f64::consts::FRAC_PI_2 || (out < 0.0 && on_flat >= 2.0 * half_width) {
                return None;
            }
            (Vec2::new(root_x + out * side * on_flat, 0.0), root_angle + side * turn)
        };
        let toe_round = up_wall.map_or(on_circle(toe_angle), |(_, line, reach)| line.at(reach));
        // the flat face ends on a rounded corner short of the toe: the leg goes on round it (B19-20)
        let over = if gauge {
            let dips = [Some(face), second].into_iter().flatten().map(|f| if let FilletFace::Concave { depth } = f { depth } else { 0.0 });
            let ways = [origin, along, vscale(across, side)];
            let at = dot(vsub(pair[round], origin), along);
            over_corner::Over::of(body(flat), (on[flat].1, n), ways, at, (side, radius, on_flat), (toe_round, dips.fold(0.0, f64::max)))
        } else {
            None
        };
        // shortcut: no blended toes there (the run-out would graze the corner)
        if over.is_some() && run_out.is_some() {
            return None;
        }
        let toe_held = over.as_ref().map_or(Vec2::new(toe_flat.x - out * side * on_flat * 0.02, 0.0), |over| over.held);
        let toe_flat = over.as_ref().map_or(toe_flat, |over| over.toe);
        // round a bar the face from toe to toe clears the bar
        let way_out = up_wall.map_or(Vec2::new(toe_round.x, toe_round.y - height), |(_, line, _)| line.out());
        if out > 0.0 && cad_geom::section_points::leaning(toe_flat - toe_round, way_out) < 0.0 {
            return None;
        }
        // where the legs start: at the root, or (a cylinder that only touches the face meets it at
        // no angle) where the two are ROOT_GAP apart
        let (start_flat, start_angle) = if touching {
            if out < 0.0 {
                return None;
            }
            let low = ROOT_GAP - height;
            let gap_x = (radius * radius - low * low).max(0.0).sqrt();
            (Vec2::new(side * gap_x, 0.0), low.det_atan2(side * gap_x))
        } else {
            (Vec2::new(root_x, 0.0), root_angle)
        };
        // the bar's wall from the toe down to where the section starts, the short way round
        let mut sweep = start_angle - toe_angle;
        if sweep > std::f64::consts::PI {
            sweep -= std::f64::consts::TAU;
        } else if sweep <= -std::f64::consts::PI {
            sweep += std::f64::consts::TAU;
        }
        // each leg reaches past where the section starts
        if (toe_flat - start_flat).x * out * side <= 0.05 || -sweep * side * radius <= 0.05 {
            return None;
        }
        // how far along the corner both faces reach
        let reach = |i: usize| -> Option<(f64, f64)> {
            let face = on[i].1 as u32;
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for (faces, points) in body(i).edge_faces_and_points() {
                if !faces.contains(&face) {
                    continue;
                }
                for p in points {
                    let t = dot(vsub([p.x, p.y, p.z], origin), along);
                    lo = lo.min(t);
                    hi = hi.max(t);
                }
            }
            (hi > lo).then_some((lo, hi))
        };
        let ranges = [reach(0)?, reach(1)?];
        let (from, to) = (ranges[0].0.max(ranges[1].0), ranges[0].1.min(ranges[1].1));
        if to - from <= 0.1 {
            return None;
        }
        // the faces meet in the middle and at both ends, and each leg, its run-out too (on along the face past its
        // toe, on round the cylinder past its toe), lies on its part somewhere: over an opening under the rest the
        // bead runs on ([`direct::rests`])
        let place = |p: Vec2, t: f64| vadd(vadd(origin, vscale(along, t)), vadd(vscale(across, p.x), vscale(n, p.y)));
        let feet = |t: f64| {
            touches(flat, place(Vec2::new(root_x + out * side * 0.02, 0.0), t))
                && touches(round, place(on_circle(root_angle + side * 0.02 / radius), t))
        };
        let on_flat_out = |run: f64| Vec2::new(toe_flat.x + out * side * run * 0.98, 0.0);
        let on_round_out = |run: f64| {
            let round_on = || on_circle(toe_angle - sweep.signum() * run * 0.98 / radius);
            up_wall.map_or_else(round_on, |(_, line, reach)| line.at(reach + run * 0.98))
        };
        let round_toe = up_wall.map_or_else(|| on_circle(toe_angle + 0.02 * sweep), |(_, line, reach)| line.at(0.98 * reach));
        let places = |p: Vec2| -> Vec<[f64; 3]> { (0..=32_u32).map(|k| place(p, from + 0.05 + (to - from - 0.1) * f64::from(k) / 32.0)).collect() };
        let on_flat_face = |p: Vec2| direct::some_touch(body(flat), &places(p));
        // (on a round face: on the wrong side of a sheet's bend the toe is inside the sheet, and there the first
        // place lies on the sheet's end face)
        let round_there = |q: [f64; 3]| {
            let face = body(round).face_within(q.into(), TOUCH).ok().flatten();
            face.is_some_and(|f| body(round).planar_face(f).is_none() || up_wall.is_some_and(|(wall, ..)| wall == f))
        };
        let on_round_face = |p: Vec2| places(p).into_iter().any(round_there);
        let middle = (from + to) / 2.0;
        let ran_out = || run_out.is_none_or(|run| on_flat_face(on_flat_out(run)) && on_round_face(on_round_out(run)));
        if !feet(middle) || !on_flat_face(toe_held) || !on_round_face(round_toe) || !ran_out() {
            return None;
        }
        // (nor along a flat face whose own edge runs in under the toe at a slant: the size that fits there)
        let on_joint = [place(Vec2::new(root_x, 0.0), 0.0), along, vscale(across, out * side)];
        if over.is_none() && direct::slants(body(flat), on[flat].1, on_joint, [from, to], (toe_held.x - root_x).abs()) {
            return None;
        }
        // (up the round part to its own end)
        let holds = |t: f64| feet(t) && touches(round, place(round_toe, t)) && run_out.is_none_or(|run| touches(round, place(on_round_out(run), t)));
        // (a bend ending in round reliefs, SM16 B13: the toe up the bend leaves it)
        let (from, to) = (pulled_in(from, 1.0, middle, holds)?, pulled_in(to, -1.0, middle, holds)?);
        let wall_flat = match &over {
            Some(over) => over.wall(start_flat)?,
            None => vec![Seg2::Line { a: toe_flat, b: start_flat }],
        };
        let round_on = || vec![Seg2::Arc { center: centre, radius, start: toe_angle, sweep }];
        let wall_round = up_wall.map_or_else(round_on, |(_, line, reach)| line.back(reach, start_angle));
        let one_arc = if second.is_some() { FilletFace::Flat } else { face };
        let mut region = faced_section(start_flat, [toe_flat, toe_round], [wall_flat, wall_round], one_arc, run_out)?;
        if let Some(second) = second
            && [face, second] != [FilletFace::Flat; 2]
        {
            // (the first half is at the first leg's toe; the bar's outside only: inside a tube none is asked)
            let toes = if flat == 0 { [toe_flat, toe_round] } else { [toe_round, toe_flat] };
            region = lying::halved(&region, toes, [face, second], centre, radius)?;
            if wall.is_some_and(|(_, line)| !lying::off_wall(&region, &line)) {
                return None;
            }
        }
        let frame = Plane { origin: Vec3::from(origin), x: Vec3::from(across), y: Vec3::from(n) };
        Some(LyingRun {
            frame,
            region,
            from,
            to,
            toe: toe_flat.x,
            middle: ((start_flat + toe_flat) / 2.0).x,
            flat_part: on[flat].0,
            root: start_flat,
            toes: [toe_flat, toe_round],
            // (round a bar under its widest point)
            corner: if gauge { Vec2::new(side * radius, 0.0) } else { start_flat },
            wedge,
            ends: [End::Square; 2],
        })
    };
    run(picked).or_else(|| other.and_then(run))
}

/// Where the ray from `from` in `body` along the unit `way` first comes to a face: how far, the point
/// and that face's normal there.
fn comes_out(body: &Body, from: [f64; 3], way: [f64; 3]) -> Option<(f64, [f64; 3], [f64; 3])> {
    let hits = body.face_hits_by_ray(from, way).ok()?;
    let hit = hits.iter().filter(|hit| hit.distance > 1e-6).min_by(|a, b| a.distance.total_cmp(&b.distance))?;
    let (_, out) = on_face(body, hit.face, hit.point, 0.05)?;
    Some((hit.distance, hit.point, out))
}

/// How thick `body` is behind a face with none parallel behind it (a plate's bevelled edge, a cone,
/// W318): the ray from `from` along the unit `way` comes out at a face of the part itself (the plate's
/// underside), and the part is measured from there, farther and farther from the sharp edge, to the
/// face that looks the other way. `long`: how long the face is, past which a bevel ends. `None` where
/// no such face is found (a wedge, a ball).
fn thick_behind(body: &Body, from: [f64; 3], way: [f64; 3], long: Option<f64>) -> Option<f64> {
    const OFF: f64 = 0.05;
    let (_, at, out) = comes_out(body, from, way)?;
    let back = vscale(out, -1.0);
    let on = vunit(vsub(way, vscale(out, dot(way, out))))?;
    let inside = vadd(at, vscale(back, OFF));
    [1.0, 2.0, 4.0, 8.0, 16.0, 32.0].into_iter().chain(long).find_map(|step| {
        let (far, _, out) = comes_out(body, vadd(inside, vscale(on, step)), back)?;
        (dot(out, back) > 0.99).then_some(far + OFF)
    })
}

/// How thick the thinner of the two parts of a fillet's first joint is there (mm, to 0.01): each
/// part measured by rays through it, in from its face of the joint and, from just under that
/// face, along the other face's normal both ways (a sheet picked on its end face is as thick as
/// that face is high). With `ends_only`, only how high each flat face of the joint stands across
/// it (a sheet's end; a web's side stands as high as the web). `None` where it cannot be read.
fn thinner_sheet(picks: &[FilletPick], parts: &[(&str, &Body)], ends_only: bool) -> Option<f64> {
    sheet_read(picks, parts, ends_only).map(|t| (t * 100.0).round() / 100.0).filter(|t| *t > 0.0)
}

/// [`thinner_sheet`] as read, not rounded.
fn sheet_read(picks: &[FilletPick], parts: &[(&str, &Body)], ends_only: bool) -> Option<f64> {
    const OFF: f64 = 0.05;
    let pair = match *picks.first()? {
        FilletPick::Faces(pair) => pair,
        FilletPick::Edge(q) => corner_as_faces(q, parts)?,
    };
    let on = [face_at(parts, pair[0])?, face_at(parts, pair[1])?];
    // how far along `way` from `from` the body's first face is, and whether that face is curved
    let first = |body: &Body, from: [f64; 3], way: [f64; 3]| -> Option<(f64, bool)> {
        let hits = body.face_hits_by_ray(from, way).ok()?;
        let hit = hits.iter().filter(|hit| hit.distance > 1e-6).min_by(|a, b| a.distance.total_cmp(&b.distance))?;
        Some((hit.distance, body.face_plane_normal(hit.face).ok().flatten().is_none()))
    };
    let mut thinnest: Option<f64> = None;
    for i in [0, 1] {
        let (part, _, n) = on[i];
        let (body, across) = (parts[part].1, on[1 - i].2);
        // (along the part's own face, where the other one does not stand square on it: a
        // sheet's end on a curved sheet)
        let across = vunit(vsub(across, vscale(n, dot(across, n)))).unwrap_or(across);
        let inside = vsub(pair[i], vscale(n, OFF));
        // in from the face: from just under it to the face behind. By an end cut at a slant the ray
        // comes out at the cut, not at the face behind (W133: 0.46 mm read on a channel's 6 mm
        // web), so it is read farther from the joint, where the face behind looks the other way
        let back = vscale(n, -1.0);
        let behind = |step: f64| -> Option<f64> {
            let (far, _, out) = comes_out(body, vadd(inside, vscale(across, step)), back)?;
            (dot(out, back) > 0.99).then_some(far + OFF)
        };
        // how high a face is only on a flat one: under a curved face (a rod's side) these rays
        // cut a chord just under it (2·√(2·r·OFF), 2.0 on a 20 mm rod), not the part
        let flat = body.face_plane_normal(on[i].1).ok().flatten().is_some();
        let high_at = |from: [f64; 3]| {
            let ((up, a), (down, b)) = first(body, from, across).zip(first(body, from, vscale(across, -1.0)))?;
            Some((up + down, a || b))
        };
        // (a flat face that ends on a rounding, a rolled angle's toe: the sheet is as thick as it is
        // farther in, past the rounding, not as that face and a chord of the round: B8-8)
        let past_round = |near: f64| {
            let within = |from: &[f64; 3]| matches!(body.classify_point((*from).into()), Ok(solidcraft_kernel::PointClass::Inside));
            let farther = [1.0, 2.0, 4.0, 8.0, 16.0, 32.0].into_iter().map(|d| vadd(inside, vscale(back, d))).take_while(within);
            farther.filter_map(high_at).find(|(_, round)| !round).map_or(near, |(high, _)| high)
        };
        let high = if flat { high_at(inside).map(|(near, round)| if round && !ends_only { past_round(near) } else { near }) } else { None };
        let through = if ends_only {
            None
        } else {
            [0.0, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0].into_iter().find_map(behind).or_else(|| thick_behind(body, inside, back, high))
        };
        for t in [through, high].into_iter().flatten() {
            thinnest = Some(thinnest.map_or(t, |least| least.min(t)));
        }
    }
    thinnest
}

/// The user told where a fillet built at the size asked has legs longer than the thinner of its
/// parts is thick (pg2-1 #2: no upper limit). No standard on hand sets a fillet's largest size
/// away from a part's edge (there: AWS D1.1:2025 4.5.2.9, where the bead is cut back), and none
/// asks for one larger than that part (Table 7.7 note b), so it builds (Q135) with the notice.
fn larger_than_parts(s: &WeldSettings, parts: &[(&str, &Body)], built: &mut BuiltWeld) {
    if built.notices.iter().any(|n| matches!(n, WeldNotice::SizeReduced { .. } | WeldNotice::LegCapped { .. })) {
        return;
    }
    let (Some(legs), Ok(line)) = (fillet_leg_at(s, parts), picked(s, "line", parts)) else { return };
    if let Some(thinner) = thinner_sheet(&fillet_joints(&line, parts).0, parts, false)
        && legs > thinner + TOUCH
    {
        built.notices.push(WeldNotice::LargerThanParts { legs, thinner });
    }
}

/// The edge of the metal a deep penetration fillet fuses past its `corner` (W137): the arc
/// counter-clockwise from the toe `p` to the toe `q` whose point under the throat lies `deep` (the
/// throat with penetration, s) from the weld's `face`. It needs no size but s, and holds both legs
/// whatever the corner's angle and the legs' lengths. `legs`: where the two legs end, which are `p` and `q` but for
/// blended toes, that run out past them: s is the throat a with the penetration added (ISO 2553:2019, 3.19, and
/// Table 6 No. 2.2), so it counts from the face between the legs' ends, as a does.
fn root_arc(p: Vec2, q: Vec2, corner: Vec2, legs: [Vec2; 2], face: FilletFace, deep: f64) -> std::result::Result<Seg2, WeldNotice> {
    // (a concave face dips that much nearer to the corner than the line from toe to toe)
    let dip = if let FilletFace::Concave { depth } = face { depth } else { 0.0 };
    let off = |p: Vec2, q: Vec2| circle_points::off_chord(p, q, corner).ok_or(WeldNotice::PenetrationNotDrawn);
    let (far, throat) = (off(p, q)?, off(legs[0], legs[1])?.abs() - dip);
    if far < 1e-6 || throat < 1e-6 || deep - throat <= 1e-6 {
        return Err(WeldNotice::PenetrationTooSmall { throat });
    }
    circle_points::arc_round(p, q, corner, far + (deep - throat)).ok_or(WeldNotice::PenetrationNotDrawn)
}

/// A fillet's section `region`, whose two legs meet at `corner`, with the root fused past that corner
/// in the legs' place ([`root_arc`]): the bead and its penetration are one body, with nothing between. `toes`: where
/// its legs end, before any run-out.
fn fused_section(region: Region2, corner: Vec2, toes: [Vec2; 2], face: FilletFace, deep: f64) -> std::result::Result<Region2, WeldNotice> {
    use cad_geom::profile::Seg2Geom as _;
    use cad_geom::vec_geom::Vec2Geom as _;
    let at_corner = |p: Vec2| p.dist(corner) <= 1e-6;
    let mut segs = region.outer.segs;
    let into = segs.iter().position(|s| at_corner(s.end())).ok_or(WeldNotice::PenetrationNotDrawn)?;
    // the leg into the corner last, the one out of it first
    let first = (into + 1) % segs.len();
    segs.rotate_left(first);
    let (Some(last), Some(first)) = (segs.last().copied(), segs.first().copied()) else { return Err(WeldNotice::PenetrationNotDrawn) };
    // (a leg whose toe runs out goes on past that toe in a second line: the root is under both, W671)
    let on = |s: &Seg2, toe: Vec2| {
        let near = |p: Vec2| circle_points::off_chord(corner, toe, p).is_some_and(|off| off.abs() <= 1e-6);
        matches!(s, Seg2::Line { .. }) && near(s.start()) && near(s.end())
    };
    let ahead = segs.iter().take_while(|s| on(s, first.end())).count();
    let back = segs.len() - segs.iter().rev().take_while(|s| on(s, last.start())).count();
    if !at_corner(first.start()) || ahead == 0 || back == segs.len() || ahead >= back {
        return Err(WeldNotice::PenetrationNotDrawn);
    }
    let mut outer = vec![root_arc(segs[back].start(), segs[ahead - 1].end(), corner, toes, face, deep)?];
    outer.extend(&segs[ahead..back]);
    Ok(Region2 { outer: Loop2 { segs: outer }, holes: region.holes })
}

/// The section of the root a deep penetration fuses past a corner at the origin ([`root_arc`]), whose legs end at `toes`.
fn root_region([mut p, mut q]: [Vec2; 2], face: FilletFace, deep: f64) -> std::result::Result<Region2, WeldNotice> {
    let corner = Vec2::new(0.0, 0.0);
    if circle_points::off_chord(p, q, corner).is_some_and(|off| off < 0.0) {
        (p, q) = (q, p);
    }
    let arc = root_arc(p, q, corner, [p, q], face, deep)?;
    Ok(Region2 { outer: Loop2 { segs: vec![arc, Seg2::Line { a: q, b: corner }, Seg2::Line { a: corner, b: p }] }, holes: Vec::new() })
}

/// The root a deep penetration fuses past one straight corner of two flat faces, for a bead another
/// builder made: its section past the legs ([`root_arc`]) in `frame`, whose origin `root` is on the
/// corner, and how far `along` it both faces reach.
struct FusedRoot {
    frame: Plane,
    region: Region2,
    root: [f64; 3],
    along: [f64; 3],
    from: f64,
    to: f64,
    /// The longer leg.
    leg: f64,
    /// The two faces' normals.
    normals: [[f64; 3]; 2],
}

/// Whether `one`, the union of `a` and `b`, has both in it: one of the two may be missing (K360). Bodies that lie
/// in each other add only what the smaller has outside the larger.
fn holds_both(one: &Body, a: &Body, b: &Body) -> bool {
    let (Some(u), Some(v), Some(all)) = (a.volume_at(1e-9), b.volume_at(1e-9), one.volume_at(1e-9)) else { return true };
    let (smaller, larger) = (u.min(v), u.max(v));
    all > larger + 0.5 * smaller || all > larger + 0.5 * (smaller - shared_volume(a, b)) - 1e-3 * smaller
}

impl FusedRoot {
    fn of(pick: &FilletPick, parts: &[(&str, &Body)], size: FilletSize, face: FilletFace, deep: f64) -> std::result::Result<Self, WeldNotice> {
        const NOT_DRAWN: WeldNotice = WeldNotice::PenetrationNotDrawn;
        let (pair, on) = joint_faces(pick, parts).ok_or(NOT_DRAWN)?;
        if on.iter().any(|&(part, face, _)| parts[part].1.planar_face(face).is_none()) {
            return Err(NOT_DRAWN);
        }
        let (na, nb) = (on[0].2, on[1].2);
        // along the corner, and up each face from it (towards the air in front of the other face)
        let (Some(along), Some(ta), Some(tb)) =
            (vunit(cross(na, nb)), vunit(vsub(nb, vscale(na, dot(na, nb)))), vunit(vsub(na, vscale(nb, dot(na, nb)))))
        else {
            return Err(NOT_DRAWN);
        };
        let slope = dot(ta, nb);
        if slope < 1e-6 {
            return Err(NOT_DRAWN);
        }
        // the corner: on the first face, where the second face's plane crosses it
        let root = vadd(pair[0], vscale(ta, dot(vsub(pair[1], pair[0]), nb) / slope));
        let half = ((1.0 + dot(ta, tb)) / 2.0).max(0.0).sqrt();
        let dip = if let FilletFace::Concave { depth } = face { depth } else { 0.0 };
        let [z1, z2] = match size {
            FilletSize::Legs(legs) => legs,
            FilletSize::Throat(_) if half < 1e-6 => return Err(NOT_DRAWN),
            FilletSize::Throat(a) => [(a + dip) / half; 2],
        };
        // the section: x up the first face, the corner at its origin
        let y = cross(along, ta);
        let (p, q) = (Vec2::new(z1, 0.0), Vec2::new(z2 * dot(tb, ta), z2 * dot(tb, y)));
        let region = root_region([p, q], face, deep)?;
        // a bead wrapped round the corner's ends runs on past the faces, where its root would stand
        // in the air
        let reach = |(part, face, _): (usize, usize, [f64; 3])| {
            let edges = parts[part].1.edge_faces_and_points().into_iter().filter(|(faces, _)| faces.contains(&(face as u32)));
            let places = edges.flat_map(|(_, points)| points).map(|p| dot(vsub(arr(p), root), along));
            places.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), t| (lo.min(t), hi.max(t)))
        };
        let (a, b) = (reach(on[0]), reach(on[1]));
        let frame = Plane { origin: Vec3::from(root), x: Vec3::from(ta), y: Vec3::from(y) };
        Ok(Self { frame, region, root, along, from: a.0.max(b.0), to: a.1.min(b.1), leg: z1.max(z2), normals: [na, nb] })
    }

    /// Whether this root and `other` end at one outside corner of a foot: the bead goes on round it, neither root does. Not
    /// where none of `parts` lies past the corner, as at a box's vertex: there is nothing to fuse into there.
    fn meets_outside(&self, other: &Self, parts: &[(&str, &Body)]) -> bool {
        let ends = |root: &Self| {
            let at = |t: f64| vadd(root.root, vscale(root.along, t));
            [(at(root.from), root.along), (at(root.to), vscale(root.along, -1.0))]
        };
        // (back from there each runs behind the other's wall; in an inside corner in front of it)
        let behind = |way: [f64; 3], of: &Self| of.normals.iter().any(|n| dot(way, *n) < -1e-6);
        // (just past the corner and just under one of the faces)
        let held = |p: [f64; 3], way: [f64; 3], on: [f64; 3]| {
            let past = vsub(p, vscale(vadd(way, on), 0.5));
            self.normals.iter().any(|n| parts.iter().any(|(_, part)| part.contains(vsub(past, vscale(*n, TOUCH)).into())))
        };
        let one = |(p, way): ([f64; 3], [f64; 3]), (q, on): ([f64; 3], [f64; 3])| {
            dot(vsub(p, q), vsub(p, q)) <= TOUCH * TOUCH && behind(way, other) && behind(on, self) && held(p, way, on)
        };
        ends(self).into_iter().any(|p| ends(other).into_iter().any(|q| one(p, q)))
    }

    /// The root under one piece of bead, `points` along its edges: as long as the piece is there.
    /// `None` where it runs along another corner, or is too short for a root between shaped ends.
    fn under(&self, points: &[[f64; 3]], shaped: bool) -> Option<Body> {
        let near = 1.5 * self.leg + 0.1;
        let (mut from, mut to) = (f64::INFINITY, f64::NEG_INFINITY);
        for &point in points {
            let v = vsub(point, self.root);
            let t = dot(v, self.along);
            let off = vsub(v, vscale(self.along, t));
            if dot(off, off).sqrt() <= near {
                from = from.min(t);
                to = to.max(t);
            }
        }
        let back = if shaped { self.leg } else { 0.0 };
        let (from, to) = (from.max(self.from) + back, to.min(self.to) - back);
        if !(to - from > 0.1) {
            return None;
        }
        extrude_planar_regions(&self.frame, std::slice::from_ref(&self.region), from, to).ok()
    }
}

/// A fillet's `beads` from another builder than [`quick_fillet`], each in one with the metal its deep
/// penetration fuses past its straight corners ([`FusedRoot`]), and what the user is told where a
/// joint has none. `shaped`: the beads' ends are tapered or rounded, so a root stops a leg short of
/// them.
fn with_fused_roots(
    picks: &[FilletPick],
    parts: &[(&str, &Body)],
    beads: Vec<Body>,
    size: FilletSize,
    face: FilletFace,
    deep: f64,
    shaped: bool,
) -> (Vec<Body>, Option<WeldNotice>) {
    with_roots(picks.iter().map(|pick| FusedRoot::of(pick, parts, size, face, deep)).collect(), parts, beads, shaped)
}

/// [`with_fused_roots`], the root of each joint, or why it has none, read already.
fn with_roots(
    made: Vec<std::result::Result<FusedRoot, WeldNotice>>,
    parts: &[(&str, &Body)],
    beads: Vec<Body>,
    shaped: bool,
) -> (Vec<Body>, Option<WeldNotice>) {
    let _span = solidcraft_profile::span("weld", "fused_roots");
    let (mut roots, mut told) = (Vec::new(), None);
    for root in made {
        match root {
            Ok(root) => roots.push(root),
            Err(why) => told = told.or(Some(why)),
        }
    }
    // (a root the kernel does not unite with its bead stays a body of its own)
    let (mut out, mut alone, mut any, mut corners) = (Vec::with_capacity(beads.len()), Vec::new(), false, false);
    for mut bead in beads {
        // intermittent lengths come as one body of several pieces: a root under each
        let pieces = match bead.lumps() {
            Ok(pieces) if pieces.len() > 1 => pieces,
            _ => vec![bead.clone()],
        };
        for piece in &pieces {
            let points: Vec<[f64; 3]> = piece.edge_faces_and_points().into_iter().flat_map(|(_, points)| points).map(arr).collect();
            let under: Vec<(&FusedRoot, Body)> = roots.iter().filter_map(|root| Some((root, root.under(&points, shaped)?))).collect();
            corners |= under.iter().enumerate().any(|(k, (one, _))| under.iter().skip(k + 1).any(|(other, _)| one.meets_outside(other, parts)));
            for (_, made) in under {
                any = true;
                match solidcraft_kernel::boolean(&bead, &made, BoolOp::Union) {
                    Ok(Some(one)) if holds_both(&one, &bead, &made) => bead = one,
                    _ => alone.push(made),
                }
            }
        }
        out.push(bead);
    }
    if !any {
        told = told.or(Some(WeldNotice::PenetrationNotDrawn));
    }
    out.extend(alone);
    (out, told.or(corners.then_some(WeldNotice::PenetrationNotAtCorners)))
}

/// How far off a joint's line the points naming its two faces are put (mm).
const OFF_JOINT: f64 = 0.5;

/// How far off its face a clicked point may lie and still be put on it (mm).
const PICK_SNAP: f64 = 1.0;

/// The face of another part that makes a joint with face `face` of part `part` near `at` (a point
/// on that face): the nearest face of a part within [`NEIGHBOUR_REACH`] that does not lie flat
/// against it. Gives how far it is, a point on it just off the joint, and its normal there.
fn joint_face(part: usize, face: usize, at: [f64; 3], parts: &[(&str, &Body)]) -> Option<(f64, [f64; 3], [f64; 3])> {
    joint_face_read(part, face, at, parts, &mut NearRead::default())
}

/// What [`joint_face_read`] reads of the other parts round one point, kept for another face asked
/// at the same point (an edge's two faces: item 20, each read twice was most of a joint's lookup).
#[derive(Default)]
struct NearRead {
    /// each part's faces within reach, nearest first; none where the kernel gave none
    faces: Vec<(usize, Option<Vec<(usize, f64)>>)>,
    /// each part's face: the point on it nearest the point, and its normal there
    on: Vec<((usize, usize), Option<([f64; 3], [f64; 3])>)>,
}

/// [`joint_face`], with what it reads of the other parts round `at` kept in `read`.
fn joint_face_read(part: usize, face: usize, at: [f64; 3], parts: &[(&str, &Body)], read: &mut NearRead) -> Option<(f64, [f64; 3], [f64; 3])> {
    let _span = solidcraft_profile::span("weld", "joint_face");
    let n = {
        let _span = solidcraft_profile::span("weld", "joint_face_normal");
        parts[part].1.face_normal_at(face, at.into()).ok().flatten()?
    };
    let n = [n.x, n.y, n.z];
    // (whether it touches the point or holds it, how far it is, ...)
    let mut best: Option<(bool, f64, [f64; 3], [f64; 3])> = None;
    for o in (0..parts.len()).filter(|&o| o != part) {
        let other = parts[o].1;
        if box_beyond(other, at, NEIGHBOUR_REACH) {
            continue;
        }
        // the part's faces within reach, nearest first, from one kernel pass: the first that makes
        // the corner is the part's (item 20: asking every face was most of a reopened frame's time)
        let near = match read.faces.iter().find(|(k, _)| *k == o) {
            Some((_, near)) => near.clone(),
            None => {
                let _span = solidcraft_profile::span("weld", "joint_face_within");
                let near = other.faces_within(at.into(), NEIGHBOUR_REACH).ok().map(|mut near| {
                    near.sort_by(|x, y| x.1.total_cmp(&y.1));
                    near
                });
                read.faces.push((o, near.clone()));
                near
            }
        };
        let Some(near) = near else { continue };
        let corner_span = solidcraft_profile::span("weld", "joint_face_corner");
        // face `f` of `other`: the point on it and its normal there, read once a point
        let mut on = |f: usize| -> Option<([f64; 3], [f64; 3])> {
            if let Some((_, got)) = read.on.iter().find(|(k, _)| *k == (o, f)) {
                return *got;
            }
            let got = other.point_lies_on_face(f, at.into(), NEIGHBOUR_REACH).ok().flatten().and_then(|v| {
                let m = other.face_normal_at(f, v).ok().flatten()?;
                Some(([v.x, v.y, v.z], [m.x, m.y, m.z]))
            });
            read.on.push(((o, f), got));
            got
        };
        // lying flat against the picked face: the two touch, they make no corner; behind the
        // picked face (through its own part): the picked face is not at this joint, and the
        // corner would be guessed from where the click was
        let mut corner = |f: usize| {
            let (v, m) = on(f)?;
            (dot(n, m).abs() <= 0.9 && dot(vsub(v, at), n) >= -TOUCH).then(|| (f, to_segment(at, [v, v]), v, m))
        };
        let mut found = near.iter().find_map(|&(f, _)| corner(f));
        // inside that part (a plate 8 mm into a 10 mm web): the face the picked one comes out through, not
        // the flat far side it does not reach, though that is nearer (W525)
        let sunk = found.is_some_and(|(_, _, v, m)| solidcraft_kernel::affine::distance_along(at, m, v) > TOUCH) && holds(other, at);
        if sunk
            && found.is_some_and(|(f, _, v, m)| other.planar_face(f).is_some() && !passes(parts[part].1, face, v, m))
            && let Some(out) = near.iter().filter(|(f, _)| sunk_under((part, face), (o, *f), parts).is_some()).find_map(|&(f, _)| corner(f))
        {
            found = Some(out);
        }
        drop(corner_span);
        if let Some((f, d, v, m)) = found
            // (the part the point lies in before one past it: a web that lies on another plate, W525)
            && best.is_none_or(|(first, b, _, _)| (!(sunk || d <= TOUCH), d) < (!first, b))
        {
            let off = [v[0] + n[0] * OFF_JOINT, v[1] + n[1] * OFF_JOINT, v[2] + n[2] * OFF_JOINT];
            let off = other.point_lies_on_face(f, off.into(), 2.0 * OFF_JOINT).ok().flatten().map_or(off, |w| [w.x, w.y, w.z]);
            best = Some((sunk || d <= TOUCH, d, off, m));
        }
    }
    best.map(|(_, d, off, m)| (d, off, m))
}

/// One face picked for a fillet (`at` on it): the pair of points naming the joint it makes with
/// the part beside it, its own face first.
fn face_as_faces(p: &Picked, at: [f64; 3], parts: &[(&str, &Body)]) -> Option<[[f64; 3]; 2]> {
    joint_face(p.part, p.index, at, parts).map(|(_, other, _)| [at, other]).or_else(|| bar_beside(p, at, parts))
}

/// A round bar's face picked on the line where it lies on a flat face of another part (TA15: a
/// rod on a plate; there the two faces lie flat against each other, so [`joint_face`] finds no
/// corner): the pair of points naming the joint beside the bar on the side of the pick, on the
/// bar's side level with its axis and on the flat face one and a half radii out from the line.
/// `None` for any other face.
fn bar_beside(p: &Picked, at: [f64; 3], parts: &[(&str, &Body)]) -> Option<[[f64; 3]; 2]> {
    let Some(FaceSurface::Cylinder { origin, axis, radius }) = face_surface(parts.get(p.part)?.1, p.index) else { return None };
    let (o, a) = ([origin.x, origin.y, origin.z], [axis.vec().x, axis.vec().y, axis.vec().z]);
    // the axis level with the pick
    let c = vadd(o, vscale(a, dot(vsub(at, o), a)));
    for (_, other) in parts.iter().enumerate().filter(|(i, _)| *i != p.part).map(|(_, part)| part) {
        for f in 0..other.face_count() {
            let Some(FaceSurface::Plane { normal, point }) = face_surface(other, f) else { continue };
            let m = [normal.vec().x, normal.vec().y, normal.vec().z];
            // lying along the face, its axis a radius out on the face's outer side
            let h = dot(vsub(c, [point.x, point.y, point.z]), m);
            if dot(a, m).abs() >= 1e-6 || (h - radius).abs() > TOUCH {
                continue;
            }
            let foot = vsub(c, vscale(m, h));
            if other.point_lies_on_face(f, foot.into(), TOUCH).ok().flatten().is_none() {
                continue;
            }
            let Some(across) = vunit(cross(a, m)) else { continue };
            let side = if dot(vsub(at, c), across) < 0.0 { vscale(across, -1.0) } else { across };
            let on_face = |q: &[f64; 3]| other.point_lies_on_face(f, (*q).into(), TOUCH).ok().flatten().is_some();
            let Some(flat) = [1.5, 1.0].into_iter().map(|k| vadd(foot, vscale(side, k * radius))).find(on_face) else { continue };
            return Some([vadd(c, vscale(side, radius)), flat]);
        }
    }
    None
}

/// An edge picked where two separate parts meet (a tube's foot on a plate): the pair of points
/// naming the joint, on the face of the edge's part that stands off the other part and on the
/// other part's face under it.
fn edge_as_faces(p: &Picked, parts: &[(&str, &Body)]) -> Option<[[f64; 3]; 2]> {
    let _span = solidcraft_profile::span("weld", "edge_as_faces");
    let q = p.at?;
    let body = parts[p.part].1;
    let adjacency = body.edge_faces_and_points();
    let (faces, _) = adjacency.get(p.index)?;
    // (both faces asked at the same point: what is read of the other parts there is read once)
    let mut read = NearRead::default();
    let (_, wall, other, m) = faces
        .iter()
        .filter_map(|&f| joint_face_read(p.part, f as usize, q, parts, &mut read).map(|(d, other, m)| (d, f as usize, other, m)))
        .min_by(|x, y| x.0.total_cmp(&y.0))?;
    // on the wall, off the edge, up along the other part's normal
    let up = [q[0] + m[0] * OFF_JOINT, q[1] + m[1] * OFF_JOINT, q[2] + m[2] * OFF_JOINT];
    let on_wall = body.point_lies_on_face(wall, up.into(), 2.0 * OFF_JOINT).ok().flatten().map_or(up, |w| [w.x, w.y, w.z]);
    Some([on_wall, other])
}

/// Whether every face picked in `picks` is one of `joint`'s two faces, and two face picks its two
/// different faces. `first` is the part found as part 0.
fn names_joint(joint: &FoundJoint, picks: &[Picked], first: usize) -> bool {
    let of = |p: &Picked| joint.faces.iter().position(|f| (f.part == 0) == (p.part == first) && f.face == p.index);
    let at: Vec<Option<usize>> = picks.iter().filter(|p| !p.edge).map(of).collect();
    at.iter().all(Option::is_some) && !matches!(at.as_slice(), [a, b] if a == b)
}

/// The joint of `kind` found between two parts that the picks name best: the most picked faces
/// and edges among its own, then nearest the first point picked. `first` is the part found as
/// part 0. (An edge two corners share, an upright standing on a plate's edge: the corner that
/// edge lies in, not the one under it.)
fn nearest<'j>(joints: &'j [FoundJoint], kind: Option<JointKind>, picks: &[Picked], first: usize) -> Option<&'j FoundJoint> {
    let point = picks.iter().find_map(|p| p.at);
    let score = |j: &FoundJoint| {
        let hits = picks
            .iter()
            .filter(|p| {
                let mine = |part: usize| (part == 0) == (p.part == first);
                if p.edge { mine(j.edge.0) && j.edge.1 == p.index } else { j.faces.iter().any(|f| mine(f.part) && f.face == p.index) }
            })
            .count();
        let far = point.map_or(0.0, |q| to_segment(q, j.path));
        (hits, -far)
    };
    // A run round a bend is built only by an edge weld (a flush joint, ED22): the others take
    // straight runs only.
    let bend_ok = kind == Some(JointKind::Flush);
    joints.iter().filter(|j| (bend_ok || j.arc.is_none()) && kind.is_none_or(|k| j.kind == k)).max_by(|a, b| {
        let (ha, fa) = score(a);
        let (hb, fb) = score(b);
        ha.cmp(&hb).then(fa.total_cmp(&fb))
    })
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
/// or an edge of the gap round it (pg2: the slot's top edge or the tab's), or the tab's top alone
/// (B37-11), and which part is the plate; None for any other picks. Several slots:
/// [`slots::slots_of`]. A read that fails is not a tab in a slot: the weld builds as
/// it would anyway.
fn slot_of(parts: &[(&str, &Body)], picks: &[Picked]) -> Option<(TabInSlot, usize)> {
    let faces: Vec<&Picked> = picks.iter().filter(|p| !p.edge).collect();
    if let [a, b] = faces[..]
        && a.part != b.part
    {
        return [(a, b), (b, a)].into_iter().find_map(|(plate, tab)| {
            let slot = tab_in_slot(parts[plate.part].1, plate.index, plate.at?, parts[tab.part].1, tab.index).ok()??;
            Some((slot, plate.part))
        });
    }
    if let [p] = faces[..] {
        return slot_at_wall(parts, p).or_else(|| slots::slot_at_top(parts, p));
    }
    if !faces.is_empty() {
        return None;
    }
    picks.iter().filter(|p| p.edge).find_map(|p| slot_at_edge(parts, p))
}

/// The tab through a slot whose gap the face `p` looks across (a wall of the slot or a side of the
/// tab, W140), read from that face's edge on the two tops.
fn slot_at_wall(parts: &[(&str, &Body)], p: &Picked) -> Option<(TabInSlot, usize)> {
    let body = parts[p.part].1;
    let (v, n) = on_face(body, p.index, p.at?, PICK_SNAP)?;
    if !(0..parts.len()).any(|o| o != p.part && lies_ahead(parts[o].1, v, n)) {
        return None;
    }
    let edges = body.edge_faces_and_points();
    let of_wall = edges.iter().enumerate().filter(|(_, (fs, _))| fs.contains(&(p.index as u32)));
    of_wall.map(|(index, _)| index).find_map(|index| slot_at_edge(parts, &Picked { index, edge: true, ..*p }))
}

/// Whether the point of `body` nearest `v` lies out along `n` from it, within a pick's reach: past
/// the end of a tab shorter than its slot too, however slant.
fn lies_ahead(body: &Body, v: [f64; 3], n: [f64; 3]) -> bool {
    !box_beyond(body, v, NEIGHBOUR_REACH) && nearest_point(body, v).is_some_and(|(_, w)| dot(n, vsub(w, v)) > TOUCH)
}

/// The weld a wall `p` of a slot with a tab standing in it means (W140): where their tops are level,
/// the butt weld that fills the gap ([`slot_of`]), else the slot filled round the tab (TS07). None
/// for any other face: a round hole's wall round a disc is a groove's, as is a wall not square to
/// the plate.
fn tabbed_slot_wall(parts: &[(&str, &Body)], p: &Picked) -> Option<&'static str> {
    let body = parts[p.part].1;
    let (v, n) = p.at.filter(|_| !p.edge).and_then(|q| on_face(body, p.index, q, PICK_SNAP))?;
    let of_slot = |h: &crate::weld_plug::PlugHole| {
        h.standing && h.faces.contains(&p.index) && h.faces.iter().any(|&f| body.planar_face(f).is_some()) && dot(n, h.up).abs() < SQUARE_FACE
    };
    let stands = |o: usize| crate::weld_plug::plug_holes(body, parts[o].1).ok()?.into_iter().find(of_slot).map(|h| h.up);
    let up = (0..parts.len()).filter(|&o| o != p.part && lies_ahead(parts[o].1, v, n)).find_map(stands)?;
    // (level at the top: a tab level with the plate's underside alone stands in the slot, its top lower)
    let edges = body.edge_faces_and_points();
    let mut of_wall = edges.iter().enumerate().filter(|(_, (fs, _))| fs.contains(&(p.index as u32)));
    let slot = |index: usize| slot_at_edge(parts, &Picked { index, edge: true, ..*p });
    let level = of_wall.any(|(index, _)| slot(index).is_some_and(|(slot, _)| dot(slot.normal(), up) > 0.0));
    Some(if level { "butt" } else { "plug" })
}

/// The tab through a slot whose gap's edge `p` is, read with the part across the gap.
fn slot_at_edge(parts: &[(&str, &Body)], p: &Picked) -> Option<(TabInSlot, usize)> {
    let q = p.at?;
    let body = parts[p.part].1;
    let edges = body.edge_faces_and_points();
    let (faces, points) = edges.get(p.index)?;
    let faces: Vec<usize> = faces.iter().map(|&f| f as usize).collect();
    (0..parts.len()).filter(|&o| o != p.part && distance_within(parts[o].1, q, NEIGHBOUR_REACH) <= NEIGHBOUR_REACH).find_map(|o| {
        let (slot, mine) = tab_in_slot_by_edge(body, &faces, points, q, parts[o].1).ok()??;
        Some((slot, if mine { p.part } else { o }))
    })
}

/// A root bead's height below the plates for a melt-through root (mm); a backing run is twice it.
const ROOT_BEAD: f64 = 1.0;

/// What a partial butt weld round a flush tab tells where its face is flat against what was asked: its symbol
/// follows ([`WeldSettings::as_built`]).
pub(crate) const FLAT_IN_THE_SLOT: &str = "The weld fills the lowest part of the gap round the tab, to the depth asked: its face is drawn flat there, as a convex or blended one does not fit between the slot's walls.";

/// `fill`, the lowest `deep` of `slot` in `plate`, with its face, convex or `blended`, laid between the slot's
/// walls ([`slot_crowned`]): `asked` high, or as high as fits there, `told`. None where none can be laid.
fn crown_in_slot(
    (slot, plate): (&TabInSlot, &Body),
    (fill, deep): (&Body, f64),
    asked: Option<f64>,
    blended: bool,
    told: &mut Vec<WeldNotice>,
) -> Option<Body> {
    let mut notices = Vec::new();
    let body = match (slot_crowned(slot, plate, fill, deep, asked, blended), asked) {
        (Err(SlotRefusal::CrownTooHigh { fits }), Some(asked)) => {
            notices.push(WeldNotice::FaceHeightReduced { asked, height: fits });
            slot_crowned(slot, plate, fill, deep, Some(fits), blended).ok()?
        }
        (body, _) => body.ok()?,
    };
    if blended {
        notices.push(WeldNotice::Curved(
            "The weld lies in the gap round the tab: its blended toes run out at the walls there, not past them.".to_owned(),
        ));
    }
    notices.retain(|notice| !told.contains(notice));
    told.append(&mut notices);
    Some(body)
}

/// The face of the cap of the butt weld `s` round a flush tab: `h` high where typed, else (`None`) as high as the edge
/// weld's own for its width.
fn face_round_a_tab(s: &WeldSettings) -> Option<EdgeFace> {
    let height = s.size.get("h").copied();
    if s.blend_toes {
        // (its toes run out over the plate and the tab, B7-U5)
        Some(EdgeFace::Blended { height: height.unwrap_or(FACE_HEIGHT), overlap: s.overlap.unwrap_or(BLEND_OVERLAP) })
    } else if s.face == "flat" {
        Some(EdgeFace::Flush)
    } else {
        height.filter(|_| s.face == "convex").map(|height| EdgeFace::Convex { height })
    }
}

fn butt(s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
    if crate::weld::FLARE_GROOVES.contains(&s.groove.as_str()) {
        return flare_to_fit(s, parts);
    }
    // a flush tab in a slot: the clearance filled all round, or with none a flat mark round it;
    // as welded (no finish given, or convex) with a cap on top, a flat face flush (pg2, 12 Dec);
    // one in each slot picked (B7-4)
    let (tabs, skipped) = round_groove::butt_slots(parts, &picked(s, "groove", parts)?);
    if !tabs.is_empty() {
        if s.add_fillet {
            return Err(WeldBuildRefusal::NotBuiltYet("a butt weld's added fillet from the saved weld"));
        }
        let depth = if s.penetration == "partial" { Some(size(s, "s")?) } else { None };
        let body = match (s.face.as_str(), slot_groove(&slot, depth)?) {
            ("flat" | "concave", Some(body)) => body,
            ("flat" | "concave", None) => slot_cap(&slot, parts[plate].1, None, Some(EdgeFace::Flush), corner_of(s))?,
            // the cap `h` high where typed, else the edge weld's own height for its width
            (face, _) => {
                let height = s.size.get("h").copied().filter(|_| face == "convex");
                slot_groove_capped(&slot, parts[plate].1, depth, height.map(|height| EdgeFace::Convex { height }), corner_of(s))?
            }
            for body in made.into_iter().chain(caps) {
                slots::lay(&mut bodies, body);
            }
        }
        // (what else stands in one of the slots, not level with its top)
        for (i, (_, part)) in parts.iter().enumerate() {
            if tabs.iter().any(|(_, plate)| *plate == i) {
                continue;
            }
            for body in &mut bodies {
                if shared_body(body, part).is_some()
                    && let Ok(Some(rest)) = solidcraft_kernel::boolean(body, part, BoolOp::Cut)
                {
                    *body = rest;
                }
            }
        }
        let mut notices = if wants_passes(s) { vec![WeldNotice::PassesNotShown] } else { Vec::new() };
        notices.push(WeldNotice::NoHollow { why: touching::NO_HOLLOW_ROUND_A_TAB });
        notices.extend(tabs.iter().map(|(slot, _)| slot.thickness()).reduce(f64::min).and_then(|t| whole_depth(depth, t)));
        notices.append(&mut sunk);
        if faced && flat > 0 {
            notices.push(WeldNotice::Curved(if flat == faces {
                FLAT_IN_THE_SLOT.to_owned()
            } else {
                format!("In {flat} of the slots the face is drawn flat: a convex or blended one does not fit between the slot's walls there.")
            }));
        }
        if ["melt_through", "backing_run"].contains(&s.root.as_str()) {
            notices.push(WeldNotice::Curved(
                "The root is kept with the weld but not drawn: under the plate the tab runs on, and the corner there is a fillet's.".to_owned(),
            ));
        }
        if skipped > 0 {
            notices.push(WeldNotice::PicksSkipped { count: skipped });
        }
        return Ok(BuiltWeld { bodies, notices });
    }
    // on a touching mitre's seam (B18, B23-5): the bead on the seam clicked, read before the plates,
    // whose readers refuse the frames of other angles and sections an edge weld takes (hunt 4)
    if let Some(built) = mitre::butt_on_seam(s, parts) {
        return built.and_then(|built| edge_stack::notched::pieces_too(s, parts, built));
    }
    // on a hollow end whose walls lean, a hopper's (B33-6): each wall's own seam
    if let Some(built) = leaning::butt(s, parts) {
        return built;
    }
    // round the foot of a tube on a round one, of one that leans, or of a hopper (H127, H134): before the hollow ends, whose
    // reader takes the walls of a leaning one that stand upright for all it has
    if let Some(built) = tube_groove::butt(s, parts) {
        return built;
    }
    // on the walls of a hollow section's end (B17-1): its end face goes round the bore, which the plates'
    // readers take for a hole
    if let Some(built) = hollow::butt(s, parts) {
        return built;
    }
    // both sides: one bead through the whole groove with a face on each side where the groove
    // is read from the two plates and filled whole (an X or a K groove is then one section, so
    // the bead's end is one face; a V with a run on its root side), else one bead from each face
    if s.both_sides {
        if s.penetration != "partial"
            && let Ok(built) = butt_from(s, parts, false, true)
        {
            return Ok(built);
        }
        // a groove cut from one side whose root is shut, or too narrow for the face asked there, or
        // filled only partly: its bead with the flat backing run on the back ([`run_behind`]), not the
        // bead twice (W97)
        if opens_one_way(s, parts) {
            return butt_from(s, parts, false, false);
        }
        let mut built = butt_from(s, parts, false, false).map_err(|e| beside_a_bar(s, parts, closed_groove(e)))?;
        let mut far = butt_from(s, parts, true, false);
        if let Ok(far) = &mut far {
            sides_in_passes(&mut built.notices, &mut far.notices);
        }
        other_side_added(&mut built, far, true);
        // (a bead all the way round, as on a mitred box section, is both sides, and a square gap filled
        // flat from one face is flush on the other too, B20-6: nothing to tell)
        let twice = |n: &WeldNotice| matches!(n, WeldNotice::OtherSideNotBuilt { why } if why == FAR_SIDE_IS_ARROW_SIDE);
        let flush = s.penetration != "partial" && !s.blend_toes && !["convex", "concave"].contains(&s.face.as_str());
        if built.notices.iter().any(twice) && (rings(&built.bodies) || (flush && groove_shape_of(s, parts) == Some("square"))) {
            built.notices.retain(|n| !twice(n));
        }
        return Ok(built);
    }
    // the other side: welded from the opposite face. A groove closed there says so, rather than
    // drawing the arrow side's bead again; but a T cut from one face (pg2 W2, 14 Dec: the side
    // follows the model) keeps its bead in that cut, the other side being where the arrow points
    // (the symbol under the line). Picked on the stem's plain face (a fillet's other side made a
    // groove weld of its own, guide BT11), the cut lies behind it: read from there
    let cut_one_face = t_cut_one_face(s, parts);
    let built = match butt_from(s, parts, s.side == "other" && !cut_one_face, false) {
        Err(plain) if cut_one_face => butt_from(s, parts, true, false).map_err(|_| plain),
        got => got,
    };
    let mut built = built.map_err(|e| beside_a_bar(s, parts, closed_groove(e)))?;
    built.notices.extend(square_past_the_table(s, parts));
    Ok(built)
}

/// What is told of a square butt weld from one side that fills a gap between plates thicker than its standard gives one
/// for ([`crate::weld_joints::SQUARE_UP_TO_MM`]): it is laid all the same (W729).
fn square_past_the_table(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<WeldNotice> {
    if s.groove != "square" || s.penetration == "partial" {
        return None;
    }
    let groove = picked(s, "groove", parts).ok()?;
    let mut two = named(&[&groove]);
    two.extend(plate_across(&groove, parts).map(|(part, _)| part));
    let [a, b] = two[..] else { return None };
    let pair = [parts[a].1, parts[b].1];
    let up_to = crate::weld_joints::SQUARE_UP_TO_MM;
    let thick = pair.into_iter().filter_map(plate_thickness).reduce(f64::min).filter(|t| *t > up_to + TOUCH)?;
    let gap = apart(pair[0], pair[1]);
    (gap.is_finite() && gap > GAP_SLACK).then(|| {
        let text = format!(
            "square edges {gap:.2} mm apart on plates {thick:.1} mm thick: ISO 9692-1:2004 Table 1 gives square edges welded from one side a gap only up to {up_to:.0} mm thick (ref. 1.2.2). Bevel the edges for thicker plates"
        );
        WeldNotice::Groove(WeldNote { text, warning: false })
    })
}

/// `e`, or where a butt weld is refused for its curved faces and one picked is a round side that stands or lies on the
/// other part, a bar's, a tube's or a hole's wall, what is laid there instead (W528). A part round over some of the way only, a
/// rolled shell, keeps `e`: its long edges are a butt weld's own.
fn beside_a_bar(s: &WeldSettings, parts: &[(&str, &Body)], e: WeldBuildRefusal) -> WeldBuildRefusal {
    use GrooveRefusal::{DirectionUndetermined, GrooveFaceNotProved, GrooveFaceNotStraight, OuterFaceNotPlane};
    let WeldBuildRefusal::Groove(why) = &e else { return e };
    if !matches!(why, OuterFaceNotPlane { .. } | GrooveFaceNotStraight { .. } | GrooveFaceNotProved { .. } | DirectionUndetermined) {
        return e;
    }
    let Ok(groove) = picked(s, "groove", parts) else { return e };
    // (a skin of two half faces, as in many STEP files, is one)
    let round = |p: &Picked| {
        let body = parts[p.part].1;
        let side = sawn::skin(body, p.index);
        let on_skin = |f: usize| f == p.index || side.is_some_and(|side| sawn::skin(body, f).is_some_and(|on| sawn::same_axis(&on, &side)));
        body.edge_faces_and_points().iter().enumerate().all(|(edge, (faces, _))| {
            let on = faces.iter().filter(|&&f| on_skin(f as usize)).count();
            on == 0 || on == faces.len() || !matches!(body.edge_curve_kind(edge), EdgeCurveKind::Line)
        })
    };
    if over_corner::bar_on_flat(&groove, parts) || groove.iter().any(|p| !side_foot::feet(p, parts).is_empty() && round(p)) {
        return WeldBuildRefusal::WrongJoint(
            "this butt weld cannot be built: a round side picked stands or lies on the other part. Weld the corner there with a fillet, or a stud with Stud; a hole can be filled with a plug weld",
        );
    }
    e
}

/// `e`, or where a groove is closed to nothing (a stem's foot on a plate with no gap: a T) that there is
/// nothing to fill: not in the channel fill's words (BT01), whatever groove is set.
// shortcut: read from the fill's refusal text; upgrade when the groove reader tells a closed groove itself
fn closed_groove(e: WeldBuildRefusal) -> WeldBuildRefusal {
    if e.to_string().contains("two toes at one point") {
        return WeldBuildRefusal::WrongJoint(
            "there is no groove to fill here: the parts meet with no gap. Weld the foot of a T joint with a fillet, or cut a groove (bevel, V, J)",
        );
    }
    e
}

/// The refusal of a weld made on the stretch of a joint (T241) whose parts no longer meet there.
const STRETCH_GONE: WeldBuildRefusal = WeldBuildRefusal::Picks("the two parts no longer meet along the stretch of the joint this weld was made on");

/// The stretch of its joint the weld `s` is made on, found again on the parts as they are.
fn stretch_joint(s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<FoundJoint> {
    let (group, _) = crate::weld_joints::joint_group(&s.weld_type).ok_or(STRETCH_GONE)?;
    let picks = picked(s, group, parts)?;
    let [a, b] = named(&[&picks])[..] else {
        return Err(STRETCH_GONE);
    };
    crate::weld_joints::joint_of(s, [parts[a].1, parts[b].1], DEFAULT_REACH_MM)?.ok_or(STRETCH_GONE)
}

/// A butt weld, or an edge weld on a mitre, `built` on the stretch of its joint left where another part stands on
/// it (T241: weld all found joints): its bodies cut square to the joint at the stretch's ends, not through
/// the other part. `built` itself for a weld on its whole joint.
// shortcut: the groove is built whole and cut, so a stretch's ends are square; upgrade when the
// groove builder takes a stretch (`groove_weld_over` counts mm from its own joint's start)
fn butt_to_stretch(s: &WeldSettings, parts: &[(&str, &Body)], built: BuiltWeld) -> Result<BuiltWeld> {
    if s.stretch.is_none() {
        return Ok(built);
    }
    let [p, q] = stretch_joint(s, parts)?.path;
    let dir = vunit(vsub(q, p)).ok_or(STRETCH_GONE)?;
    let bodies = lengths_between(&built.bodies, dir, &[[Some(p), Some(q)]])?;
    if bodies.is_empty() {
        return Err(STRETCH_GONE);
    }
    // (the whole seam's run told, a mitre's: the stretch's own, from the end nearer the seam's start)
    let own = |n: WeldNotice| match n {
        WeldNotice::PathRun { ends: [a, _] } => WeldNotice::PathRun { ends: if run_length([a, q]) < run_length([a, p]) { [q, p] } else { [p, q] } },
        n => n,
    };
    Ok(BuiltWeld { bodies, notices: built.notices.into_iter().map(own).collect() })
}

/// A butt weld's bead from the arrow side, or from the other side (`other_side`). With `through`
/// (a weld on both sides) it is one bead from the arrow side through every groove face of each
/// plate, closed on the other side by a second face like the first: only where the groove is
/// read from the two plates, refused otherwise. Where the other side is a weld of its own
/// (`other_side` of `s`), the second face is that one's, and the gap a square one ([`other_side::hollow_through`]).
fn butt_from(s: &WeldSettings, parts: &[(&str, &Body)], other_side: bool, through: bool) -> Result<BuiltWeld> {
    // bent plates read round their bends first ([`bent_sides`], BR13-BR16); where that does not
    // build, the plates' ends as they lie (a touching mitre, B18; a channel's end through its
    // bends, B15), that reading's reason standing where neither builds
    match butt_read(s, parts, other_side, through, true) {
        Err(bent) if parts.iter().any(|(_, b)| (0..b.face_count()).any(|f| b.planar_face(f).is_none())) => {
            butt_read(s, parts, other_side, through, false).map_err(|_| bent)
        }
        got => got,
    }
}

/// One plate picked for a butt weld (its bevel, say): the other is the part nearest across the
/// gap, the plate the picked face looks at before a nearer part beside the joint (a backing strip
/// under the root); its index in `parts` and its face nearest the pick. None where picks name
/// other than one part, or nothing lies within reach.
fn plate_across(groove: &[Picked], parts: &[(&str, &Body)]) -> Option<(usize, usize)> {
    let [a] = named(&[groove])[..] else { return None };
    let q = groove.iter().find_map(|p| p.at)?;
    let near: Vec<(usize, f64, usize)> = (0..parts.len())
        .filter(|&i| i != a)
        // (a part whose box lies past the reach is not measured)
        .filter(|&i| !box_beyond(parts[i].1, q, GROOVE_REACH))
        .filter_map(|i| nearest_face_of(parts[i].1, q).map(|(d, f)| (i, d, f)))
        .filter(|&(_, d, _)| d <= GROOVE_REACH)
        .collect();
    let looked = looked_from(groove, parts);
    let facing: Vec<(usize, f64, usize)> = near.iter().copied().filter(|&(i, ..)| looked.is_some_and(|(v, n)| looks_at(parts[i].1, v, n))).collect();
    let across = if facing.is_empty() { &near } else { &facing }.iter().copied().min_by(|x, y| x.1.total_cmp(&y.1));
    across.map(|(part, _, index)| (part, index))
}

/// The other plate of a butt weld picked on one plate's face, as its builder takes it
/// ([`plate_across`]): its index in `parts` and its face's point nearest the pick. For the
/// symbol's tie to the seam (one-click groove).
///
/// # Errors
/// The kernel's failure reading a picked face.
pub(crate) fn groove_other_plate(s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<Option<(usize, [f64; 3])>> {
    let groove = picked(s, "groove", parts)?;
    let Some(q) = groove.iter().find_map(|p| p.at) else { return Ok(None) };
    Ok(plate_across(&groove, parts).and_then(|(part, face)| {
        let body = parts[part].1;
        let reach = body.nearest_face(q.into()).map(|(d, _)| d + 0.01)?;
        on_face(body, face, q, reach).map(|(w, _)| (part, w))
    }))
}

/// [`butt_from`], with `read_bent`: bent plates read round their bends ([`bent_sides`]).
fn butt_read(s: &WeldSettings, parts: &[(&str, &Body)], other_side: bool, through: bool, read_bent: bool) -> Result<BuiltWeld> {
    let _span = solidcraft_profile::span("weld", "butt_from");
    let mut groove = picked(s, "groove", parts)?;
    let area = picked(s, "area", parts)?;
    if let Some((part, index)) = plate_across(&groove, parts) {
        groove.push(Picked { part, index, at: None, edge: false });
    }
    let mut backing = picked(s, "backing", parts)?;
    // a weld on a backing strip with no strip named: the second part picked is the strip where
    // the first plate's face does not look at it but at a third part (the strip was clicked
    // before the other plate); else a third part lying against both plates
    if crate::weld::BACKING_ROOTS.contains(&s.root.as_str())
        && backing.is_empty()
        && let [a, b] = named(&[&groove])[..]
    {
        let looked = looked_from(&groove, parts);
        let plate = looked.filter(|&(v, n)| !looks_at(parts[b].1, v, n)).and_then(|(v, n)| {
            (0..parts.len())
                .filter(|&d| d != a && d != b && looks_at(parts[d].1, v, n))
                .filter_map(|d| parts[d].1.nearest_face(v.into()).map(|(dist, f)| (d, dist, f)))
                .filter(|&(_, dist, _)| dist <= GROOVE_REACH)
                .min_by(|x, y| x.1.total_cmp(&y.1))
        });
        if let Some((part, _, index)) = plate {
            let strip = groove.iter().find(|p| p.part == b && !p.edge).map(|p| p.index).unwrap_or(0);
            groove.retain(|p| p.part != b);
            groove.push(Picked { part, index, at: None, edge: false });
            backing.push(Picked { part: b, index: strip, at: None, edge: false });
        } else if let Some(c) =
            (0..parts.len()).find(|&c| c != a && c != b && lies_against(parts[c].1, parts[a].1) && lies_against(parts[c].1, parts[b].1))
        {
            backing.push(Picked { part: c, index: 0, at: None, edge: false });
        }
    }
    let order = named(&[&groove]);
    let [a, b] = order[..] else {
        return Err(WeldBuildRefusal::Picks("a butt weld needs faces or edges of two plates in `groove`"));
    };
    // plates farther apart than the groove's root gap allows (a far plate found across open
    // space from one plate's pick, say): refused, never a bead across the space (pg2, 14 Dec)
    within_gap(s, [parts[a].1, parts[b].1], groove_name(s))?;
    let outer = |part: usize| area.iter().filter(|p| p.part == part).map(|p| p.index).collect::<Vec<_>>();
    // a groove of several faces a plate (a V with a root face, Y, U, J, X, K): every groove face
    // and each plate's outer face are read from the two plates, whatever was picked
    // bent sheets butted end to end, or a bent sheet's end on a plate (BR13-BR16): each plate's
    // faces along the joint, round the bend, for the groove swept along lines and arcs
    // (through the whole groove too, but for a sheet standing on a plate: its back is the corner behind it)
    // (round pipes a hole interrupts have no bend: read over their edges, B46-8)
    let read_bent = read_bent && area.is_empty() && !shell::interrupted([parts[a].1, parts[b].1]);
    let bent = if read_bent { bent_sides(parts, &groove, [a, b], other_side) } else { None };
    let bent = bent.filter(|(_, (outer, faces))| !through || outer != faces);
    let sides_bent = bent.is_some();
    // (the other plate found, not picked: its side of the groove is read, not told from the face nearest the pick)
    let found = !other_side && !through && groove.iter().any(|p| p.at.is_none());
    // (a part round at the joint, a rolled shell's long seam or a rolled tube's end: read over its edges)
    let rolled = if area.is_empty() && bent.is_none() { shell::read([parts[a].1, parts[b].1], &shell::clicks(&groove, [a, b])) } else { None };
    let over_edges = rolled.is_some();
    // (the two halves of a rolled tube touch across from its slit, where [`read_plate`] finds no gap, W815)
    let apart_there = rolled.as_ref().is_some_and(|r| r.open);
    let read = if area.is_empty() && bent.is_none() {
        rolled
            .map(|r| r.sides)
            .or_else(|| round_groove::flush_in_hole(parts[a].1, parts[b].1))
            .or_else(|| groove_sides(parts[a].1, parts[b].1, groove.iter().find_map(|p| p.at), found))
    } else {
        None
    };
    // both sides of a groove open one way whose picks alone say it (a V, bevel, U or J with no root
    // face): read for one bead through it too, not the same bead laid again from the back (W97)
    // (a face of its own on each side: which side is the arrow side is read as for one side alone, by `slit_sides`)
    let two_faced = through && s.other_side.is_some();
    let read = read.or_else(|| {
        if !through || two_faced {
            return None;
        }
        let near = groove.iter().find_map(|p| p.at);
        // (and a square gap for any face but a flat one: laid from each side in turn, a first bead filled a
        // concave second one's hollow, and the second of two plates clicked on their tops was the first again)
        let sides = one_way_sides(parts[a].1, parts[b].1, near)
            .or_else(|| if s.face == "flat" && !s.blend_toes { None } else { square_gap_sides(parts[a].1, parts[b].1, near) })?;
        let faces = [a, b].map(|part| area.iter().filter(move |p| p.part == part).map(|p| p.index));
        let open = faces.into_iter().zip(&sides).all(|(mut picked, side)| picked.all(|f| matches!(&side[0], Some((outer, _)) if *outer == f)));
        open.then_some(sides)
    });
    // (clicked on its ends alone, which name no side)
    let by_ends = groove.iter().filter(|p| p.at.is_some()).all(|p| !p.edge && !two_largest(parts[p.part].1).contains(&p.index));
    let slit = if area.is_empty() && !over_edges && bent.is_none() && (through || by_ends || partly_from_both(s)) {
        square_seam::slit_sides(parts, &groove, [a, b], by_ends && !through, two_faced)
    } else {
        None
    };
    let in_slit = slit.is_some();
    let read = read.or_else(|| slit.filter(|_| through || by_ends));
    let side = usize::from(other_side);
    // through the whole groove: each plate's arrow side, then the faces only its other side has
    let whole = |sides: &[Option<GrooveSide>; 2]| -> Option<(Vec<usize>, Vec<usize>)> {
        let (outer, arrow) = sides[0].as_ref()?;
        let rest = sides[1].iter().flat_map(|(_, faces)| faces).filter(|f| !arrow.contains(f));
        Some((vec![*outer], arrow.iter().chain(rest).copied().collect()))
    };
    let mut turned = None;
    let ((oa, fa), (ob, fb)) = match read.as_ref().map(|r| (&r[0][side], &r[1][side])) {
        _ if bent.is_some() => bent.unwrap_or_default(),
        // (a V shut at its root is not filled through: its bead from the arrow side, the backing run
        // under it, [`opens_one_way`])
        _ if through && read.as_ref().is_some_and(|r| r.iter().any(|sides| sides[1].is_none())) && root_shut(parts[a].1, parts[b].1) => {
            return Err(WeldBuildRefusal::Picks("this groove is not open on the other side"));
        }
        _ if through => match read.as_ref().map(|r| (whole(&r[0]), whole(&r[1]))) {
            Some((Some(left), Some(right))) => (left, right),
            _ => return Err(WeldBuildRefusal::Picks("this groove is not read through from side to side")),
        },
        Some((Some((oa, fa)), Some((ob, fb)))) => ((vec![*oa], fa.clone()), (vec![*ob], fb.clone())),
        Some(_) if other_side => return Err(WeldBuildRefusal::Picks("this groove is not open on the other side")),
        _ => {
            let mut sides =
                [plate(parts[a].1, &groove, a, outer(a), parts[b].1, other_side)?, plate(parts[b].1, &groove, b, outer(b), parts[a].1, other_side)?];
            if area.is_empty() {
                (sides, turned) = arrow_side::settled(parts, &groove, [a, b], sides, other_side, s.penetration == "partial");
            }
            let [left, right] = sides;
            (left, right)
        }
    };
    let meet = read.as_ref().and_then(|r| between_sides(parts[a].1, &r[0]).or_else(|| between_sides(parts[b].1, &r[1])));
    let double = match meet {
        Some(at) if through => DoubleGroove::Through(at),
        Some(_) => DoubleGroove::OneSide,
        None => DoubleGroove::No,
    };
    // a touching mitre (B18 SM45: two mitred angles, their cut faces touching): one body along
    // the seam, before a bent end takes the cut face for a channel's end
    if !through
        && !over_edges
        && let ([f], [g]) = (fa.as_slice(), fb.as_slice())
        && touching_mitre(parts[a].1, *f, parts[b].1, *g)
        // (a leaning sheet's foot on a plate: a T, with no groove to fill, as an upright one's)
        && !crate::weld_mitre::stands_on_face(parts[a].1, *f, parts[b].1, *g)
        && !mitre::beside_seam(&groove, parts, [(a, *f), (b, *g)])
    {
        let bead = mitre_bead(s, [(parts[a].1, *f), (parts[b].1, *g)], other_side, &[]);
        return bead.map(|built| mitre::with_root(s, parts, [(a, *f), (b, *g)], built));
    }
    // a bent part's end (a channel's: floor, bends, walls): its faces in the end plane and their
    // sides, so the joint runs round the bends as one (B15 SM34); sides already read round the
    // bends by [`bent_sides`] stay as read
    let round_end = |part: usize, side: (Vec<usize>, Vec<usize>)| {
        if through || sides_bent || over_edges { side } else { bent_end(parts[part].1, &side.1, &side.0).unwrap_or(side) }
    };
    let ((oa, fa), (ob, fb)) = (round_end(a, (oa, fa)), round_end(b, (ob, fb)));
    // (an added fillet is built over a T's groove in [`butt_bead`])
    let depth = if s.penetration == "partial" { Some(size(s, "s")?) } else { None };
    let passes_not_shown = || if wants_passes(s) { vec![WeldNotice::PassesNotShown] } else { Vec::new() };
    let groove_notes = |notes: Vec<WeldNote>| -> Vec<WeldNotice> { notes.into_iter().map(WeldNotice::Groove).chain(passes_not_shown()).collect() };
    // a joint with no groove (square ends touching): its flat mark on each side it has, or the face asked
    let unmarked = |ng: Box<NoGroove>| -> Result<BuiltWeld> {
        if two_faced {
            return Err(WeldBuildRefusal::Picks("this groove is not read through from side to side"));
        }
        let mut built = touching::laid(s, parts, [a, b], [oa.as_slice(), ob.as_slice()], through, &ng)?;
        built.notices.extend(groove_notes(ng.notes));
        Ok(built)
    };
    let filled = |face: Contour, second_face: Option<Contour>| -> Result<BuiltWeld> {
        let sides = [(oa.as_slice(), fa.as_slice()), (ob.as_slice(), fb.as_slice())];
        let options = FillOptions { run_out: None, face, second_face, depth };
        butt_bead(s, parts, [a, b], sides, &backing, &options, double, &groove_notes, &unmarked)
    };
    let back = |height: f64| t_back_run(parts, [a, b], groove.iter().find_map(|p| p.at), height);
    let open = || apart_there || read_plate(parts[a].1, parts[b].1).or_else(|| read_plate(parts[b].1, parts[a].1)).is_some();
    let hung = backing.is_empty() && partly_from_both(s) && (in_slit || (hangs_in_gap(s, parts) && open()));
    let mut built = butt_faces(s, through, hung, &back, &filled)?;
    // (told once where both sides are welded)
    if !(other_side && s.both_sides) {
        built.notices.extend(turned.map(WeldNotice::Groove));
        // (between two flat plates: how far they lie off flat, W30)
        if let (&[la], &[lb]) = (oa.as_slice(), ob.as_slice()) {
            let (left, right) = (GroovePick { part: parts[a].1, faces: &fa, outer: la }, GroovePick { part: parts[b].1, faces: &fb, outer: lb });
            built.notices.extend(crate::weld_groove::off_flat_note(s, [&left, &right]).map(WeldNotice::Groove));
        }
    }
    // shortcut: no root bead behind a bent groove shut at its root, told; sweep it round the bends if asked for
    // (a seam with no groove has its run, a body of its own, or is told already)
    let run_known = built.bodies.len() > 1 || built.notices.iter().any(|n| matches!(n, WeldNotice::RootBead { .. }));
    if sides_bent && !run_known && !s.both_sides && ["melt_through", "backing_run"].contains(&s.root.as_str()) && root_shut(parts[a].1, parts[b].1) {
        built.notices.push(WeldNotice::RootBead { height: None });
    }
    Ok(built)
}

/// Whether the butt weld `s` goes only part way into a square gap that is welded from both its sides: each bead lies
/// at its own face, its depth inwards (AlexanderMech, 24 Dec 2026); from one side alone it is filled from the bottom up.
fn hangs_in_gap(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    partly_from_both(s) && groove_shape_of(s, parts) == Some("square")
}

/// Whether the butt weld `s` goes only part way into a joint that is welded from both its sides.
fn partly_from_both(s: &WeldSettings) -> bool {
    s.penetration == "partial" && (s.both_sides || s.far_welded) && !s.add_fillet
}

/// [`butt_faces_as_set`], and where blended toes have no plate beside them to run out on (a bevelled elbow, W683;
/// a low face on a steep cone, W825; plates at two levels) the same bead with plain toes, the user told.
fn butt_faces(
    s: &WeldSettings,
    through: bool,
    hung: bool,
    back: &dyn Fn(f64) -> Option<Body>,
    filled: &dyn Fn(Contour, Option<Contour>) -> Result<BuiltWeld>,
) -> Result<BuiltWeld> {
    let refused = match butt_faces_as_set(s, through, hung, back, filled) {
        Err(why) if s.blend_toes && matches!(fill_refusal(&why), Some((solidcraft_kernel::FillFailure::BlendedToesOffChord { .. }, _))) => why,
        done => return done,
    };
    let plain = WeldSettings { blend_toes: false, face: "convex".to_owned(), ..s.clone() };
    let Ok(mut built) = butt_faces_as_set(&plain, through, hung, back, filled) else { return Err(refused) };
    built.notices.push(WeldNotice::Groove(WeldNote { text: TOES_PLAIN.to_owned(), warning: false }));
    Ok(built)
}

/// The bead of a butt weld with the faces `s` asks for, built by `filled` from its face and the one on its
/// root side: with `through` the other side's own, the same where it has none; else what the root is given. `hung`: a
/// depth from its own
/// face in an open gap ([`hangs_in_gap`]). `back`: the back run of
/// a T joint cut from one face, that high, `None` for any other joint.
fn butt_faces_as_set(
    s: &WeldSettings,
    through: bool,
    hung: bool,
    back: &dyn Fn(f64) -> Option<Body>,
    filled: &dyn Fn(Contour, Option<Contour>) -> Result<BuiltWeld>,
) -> Result<BuiltWeld> {
    // the root side: flat as welded, a root bead for melt-through, a larger one for a backing run (under
    // a partial penetration weld too: it fills the groove from the root up)
    let root_bead = match s.root.as_str() {
        // welded from both sides: the root lies inside the weld, with no bead of its own
        _ if s.both_sides => None,
        "melt_through" => Some(ROOT_BEAD),
        "backing_run" => Some(2.0 * ROOT_BEAD),
        _ => None,
    };
    // blended toes: a convex face running out over the plates by the overlap (T142)
    let face_of = |s: &WeldSettings| {
        if s.blend_toes {
            Contour::ConvexBlended { height: s.size.get("h").copied().unwrap_or(FACE_HEIGHT), overlap: s.overlap.unwrap_or(BLEND_OVERLAP) }
        } else {
            contour(s)
        }
    };
    let face = face_of(s);
    // a face too high (or deep) for a narrow groove: built as high as fits, the user told
    let build = |second_face: Option<Contour>| -> Result<BuiltWeld> {
        let refused = match filled(face, second_face) {
            Err(refused) => refused,
            done => return done,
        };
        use solidcraft_kernel::{FillFailure, FillSide};
        let (mut first, mut second) = (face, second_face);
        let mut told: Vec<WeldNotice> = Vec::new();
        let mut last: Option<WeldBuildRefusal> = None;
        for _ in 0..MOST_HALVES_LOWERED {
            let Some((why, fit)) = fill_refusal(last.as_ref().unwrap_or(&refused)) else { break };
            let at_root = matches!(
                why,
                FillFailure::ConvexFaceTooHigh { side: FillSide::Second, .. }
                    | FillFailure::ConcaveFaceCrossesWall { side: FillSide::Second, .. }
                    | FillFailure::ConcaveFaceTooDeep { side: FillSide::Second, .. }
            );
            // (through the whole groove the root side has the face asked for too; else it has a root
            // bead, lowered in steps of its own below)
            let asked = if at_root { second.filter(|_| through) } else { Some(first) };
            let Some((low, notice)) = asked.and_then(|asked| lowered_face(asked, why, fit)) else { break };
            if at_root {
                second = Some(low);
            } else {
                first = low;
            }
            if let Some(notice) = notice
                && !told.iter().any(|t| t.text() == notice.text())
            {
                told.push(notice);
            }
            match filled(first, second) {
                Ok(mut built) => {
                    built.notices.extend(told);
                    return Ok(built);
                }
                Err(e) => last = Some(e),
            }
        }
        Err(refused)
    };
    if through {
        return build(Some(s.sides_apart().map_or(face, |(_, other)| face_of(&other))));
    }
    if hung {
        let mut built = build(Some(Contour::Flat))?;
        if root_bead.is_some() && s.side != "other" {
            built.notices.push(WeldNotice::Curved(BOTH_WELDS_THE_BACK.to_owned()));
        }
        return Ok(built);
    }
    // a T joint cut from one face: the back run in the corner behind the stem's root (ISO
    // 2553:2019 3.13, ISO 9692-1:2003 Table 2 No. 2.10), not under the plates
    if let Some(height) = root_bead
        && let Some(back) = back(height)
    {
        let mut built = build(None)?;
        built.bodies.push(back);
        return Ok(built);
    }
    let Some(height) = root_bead else { return build(None) };
    let full = build(Some(Contour::Convex { height }));
    let Err(refused) = full else { return full };
    // the groove builds without a root bead: the one asked for is too high for the root opening,
    // so the highest the opening takes (no backing run lower than a melt-through, B22-11), else the
    // highest of a few lower ones that builds, else none, and the user is told
    let Ok(mut plain) = build(None) else { return Err(refused) };
    let highest = match fill_refusal(&refused) {
        Some((solidcraft_kernel::FillFailure::ConvexFaceTooHigh { side: solidcraft_kernel::FillSide::Second, .. }, fit)) => fit,
        _ => None,
    };
    for lower in highest.into_iter().chain([0.6, 0.35, 0.2].map(|k| height * k)).filter(|h| *h > 0.0 && *h < height) {
        if let Ok(mut built) = build(Some(Contour::Convex { height: lower })) {
            built.notices.push(WeldNotice::RootBead { height: Some(lower) });
            return Ok(built);
        }
    }
    plain.notices.push(WeldNotice::RootBead { height: None });
    Ok(plain)
}

/// An added fillet's throat where the weld gives no size: a fillet's opening size (3 mm).
const ADDED_THROAT: f64 = 3.0;

/// The legs of a butt weld's added fillet over a T's groove (Q100): `z` each, else from its
/// throat `a` (else [`ADDED_THROAT`]) as `a √2`.
/// shortcut: the throat read at a square T; read the T's own angle when a slanted T asks for one.
fn added_fillet(s: &WeldSettings) -> TFillet {
    let z = s.size.get("z").copied().unwrap_or_else(|| s.size.get("a").copied().unwrap_or(ADDED_THROAT) * std::f64::consts::SQRT_2);
    TFillet { stem: z, through: z, gap: s.root_gap }
}

/// Why a butt weld on a mitre has no root bead on a section closed behind its seam; its symbol follows
/// ([`WeldSettings::as_built`]).
pub(crate) const NO_MITRE_BACK: &str =
    "No root bead is laid: the back of this seam lies inside the section, where it cannot be welded from. The weld is laid from outside only.";
/// What a butt weld on both sides of a mitre says of a root asked for too.
const BOTH_WELDS_THE_BACK: &str = "Both welds the back of this seam too, so the root asked for is left out.";
/// What a butt weld on one side of a mitre says of a melt-through asked for.
const MITRE_ROOT_NOT_DRAWN: &str =
    "The melt-through is kept with the weld but not drawn: on this mitre the bead lies on the side welded only. A backing run is laid on the back.";

/// The face of `s`'s bead on a touching mitre ([`mitre_bead`]). An edge weld's flush mark is as wide
/// as asked (B23-8), a butt weld's as its walls ask (Q98).
fn mitre_face(s: &WeldSettings) -> Result<MitreFace> {
    let h = s.size.get("h").copied().unwrap_or(FACE_HEIGHT);
    let asked = s.size.get("w").copied();
    let w = asked.unwrap_or(MITRE_TOES);
    let edge = s.weld_type == "edge";
    Ok(match s.face.as_str() {
        _ if s.blend_toes => MitreFace::Blended { h, w, o: s.overlap.unwrap_or(BLEND_OVERLAP) },
        "convex" => MitreFace::Convex { h, w },
        "concave" => {
            return Err(WeldBuildRefusal::WrongJoint(if edge {
                "a concave face is not built on a touching mitre: choose Standard, Flat or Convex"
            } else {
                "a concave face is not built on a touching mitre: choose Standard, Flat, Convex or Blended toes"
            }));
        }
        _ => MitreFace::Mark { w: asked.filter(|_| edge) },
    })
}

/// The bead of a butt weld on a touching mitre (B18 SM45, 18 Dec): Standard and Flat the flush
/// mark, Convex its toes `w` apart (else [`MITRE_TOES`]) and crest `h`, Blended toes run out by the
/// overlap; Concave is not built there (AlexanderMech's call) and the panel does not offer it.
/// `on`: the points picked on the seam's edges ([`mitre_weld`]).
fn mitre_bead(s: &WeldSettings, picks: [(&Body, usize); 2], inside: bool, on: &[[f64; 3]]) -> Result<BuiltWeld> {
    if s.weld_type == "butt" && s.penetration == "partial" {
        size(s, "s")?;
    }
    // (a stretch beside a part standing on it is cut along one straight side of a box section, not its whole round, W118)
    let lay = if s.stretch.is_some() { crate::weld_mitre::mitre_side } else { mitre_weld };
    Ok(mitre_told(s, lay(picks, mitre_face(s)?, inside, on)?))
}

/// What a weld on a sharp box section's mitre says where its bead could not be made in one piece.
pub(crate) const MITRE_SIDES_APART: &str =
    "The bead could not be made in one piece round the sharp corners: each side of the section has a bead of its own, which ends at the corner.";

/// The beads laid on a mitre's or a hopper's seam as the weld `s`, and what is told of them.
fn mitre_told(s: &WeldSettings, (bodies, around): (Vec<Body>, MitreRun)) -> BuiltWeld {
    let mut notices = if wants_passes(s) { vec![WeldNotice::PassesNotShown] } else { Vec::new() };
    if around.ring && s.weld_type == "edge" {
        notices.push(WeldNotice::AllAround);
    }
    // (the seam's own run for [`butt_extent`], which read it off the bead, 0.02 mm short: W556)
    if s.weld_type == "butt" {
        notices.extend(around.run.map(|ends| WeldNotice::PathRun { ends }));
    }
    if around.apart {
        notices.push(WeldNotice::Curved(MITRE_SIDES_APART.to_owned()));
    }
    if let Some(part) = around.uncut {
        notices.push(WeldNotice::Curved(format!("The bead could not be cut back to the {part} part's skin: it runs into that part.")));
    }
    if let Some([asked, height]) = around.lower {
        let drawn = if height > 0.0 { format!("{height:.2} mm high") } else { "hollow".to_owned() };
        notices.push(WeldNotice::Curved(format!(
            "The inside bend leaves no room for a face {asked:.2} mm high: it is drawn {drawn} there, and slopes down to that beside the bend."
        )));
    }
    BuiltWeld { bodies, notices }
}

/// What a bead fills of a groove cut from both faces of a plate (an X, a K, a double U or J).
#[derive(Debug, Clone, Copy, PartialEq)]
enum DoubleGroove {
    /// The groove is not one.
    No,
    /// One of its sides, down to the root.
    OneSide,
    /// Both, as one bead; a point of the level where the two sides meet.
    Through([f64; 3]),
}

impl DoubleGroove {
    fn one_side(self) -> bool {
        self == Self::OneSide
    }

    /// Where the two sides of the one bead through both meet.
    fn root(self) -> Option<[f64; 3]> {
        match self {
            Self::Through(at) => Some(at),
            _ => None,
        }
    }
}

/// A point of the edge between the groove faces of `body`'s arrow side and those of its other side
/// (`sides`, as [`plate_sides`] reads them): where the groove is cut from both faces of the plate.
/// `None` where one side has all of the other's faces (a single groove, a square end).
fn between_sides(body: &Body, sides: &[Option<GrooveSide>; 2]) -> Option<[f64; 3]> {
    let [Some((_, arrow)), Some((_, other))] = sides else { return None };
    let on = |fs: &[u32], mine: &[usize], not: &[usize]| fs.iter().any(|&f| mine.contains(&(f as usize)) && !not.contains(&(f as usize)));
    let edges = body.edge_faces_and_points();
    let (_, points) = edges.iter().find(|(fs, _)| on(fs, arrow, other) && on(fs, other, arrow))?;
    points.first().map(|p| [p.x, p.y, p.z])
}

/// The arrow sides and groove faces `sides` of two parts that run round only a part of one round skin, rolled plates or
/// half pipes end to end, each with every piece the kernel holds it in: half a pipe's skin is two faces, parted where
/// the cylinder closes. `None` for any other, and for tubes, also slit ones or with a hole at the joint ([`shell`]).
fn part_way_round(bodies: [&Body; 2], sides: [(&[usize], &[usize]); 2]) -> Option<[(Vec<usize>, Vec<usize>); 2]> {
    use crate::weld_surfacing::whole_face;
    let one = |body: &Body, (outer, groove): (&[usize], &[usize])| -> Option<(Vec<usize>, Vec<usize>)> {
        let skin = whole_face(body, *outer.first()?);
        let FaceSurface::Cylinder { radius, .. } = face_surface(body, *skin.first()?)? else { return None };
        if !outer.iter().all(|f| skin.contains(f)) {
            return None;
        }
        let mut walls: Vec<usize> = Vec::new();
        for f in groove.iter().flat_map(|&f| whole_face(body, f)) {
            if !walls.contains(&f) {
                walls.push(f);
            }
        }
        let edges = body.edge_faces_and_points();
        let on = |fs: &[u32], faces: &[usize]| fs.iter().any(|&f| faces.contains(&(f as usize)));
        let toe = edges.iter().enumerate().filter(|(_, (fs, _))| on(fs, &skin) && on(fs, &walls));
        // (a rolled shell's long seam is straight: no arc)
        let toe = toe.map(|(edge, _)| solidcraft_kernel::edge_circle(body, edge)).collect::<Option<Vec<_>>>()?;
        let of_skin = edges.iter().enumerate().filter(|(_, (fs, _))| on(fs, &skin));
        let rims: Vec<_> = of_skin.filter_map(|(edge, _)| solidcraft_kernel::edge_circle(body, edge)).collect();
        let turn = |at: Vec3| rims.iter().filter(|rim| run_length([arr(rim.center), arr(at)]) < TOUCH).map(|rim| rim.angle).sum::<f64>();
        // (whole at another place: a tube, a hole at its end)
        if rims.iter().any(|rim| turn(rim.center) > std::f64::consts::TAU - 1e-9) {
            return None;
        }
        let open = (std::f64::consts::TAU - turn(toe.first()?.center)) * radius;
        let beside = |f: &usize| edges.iter().any(|(fs, _)| on(fs, &[*f]) && on(fs, &walls));
        let outer: Vec<usize> = skin.iter().copied().filter(beside).collect();
        (open > crate::weld_tolerance::butt_gap_past(f64::MAX)).then_some((outer, walls))
    };
    let ([a, b], [side_a, side_b]) = (bodies, sides);
    let found = [one(a, side_a)?, one(b, side_b)?];
    shell::read(bodies, &[]).is_none().then_some(found)
}

/// The bead of a butt weld whose plates are read: `sides` is each plate's arrow-side faces and
/// its groove faces, `options` the bead's faces and depth, `double` what it fills of a groove cut
/// from both faces.
#[allow(clippy::too_many_arguments)]
fn butt_bead(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    [a, b]: [usize; 2],
    [(oa, fa), (ob, fb)]: [(&[usize], &[usize]); 2],
    backing: &[Picked],
    options: &FillOptions,
    double: DoubleGroove,
    groove_notes: &dyn Fn(Vec<WeldNote>) -> Vec<WeldNotice>,
    unmarked: &dyn Fn(Box<NoGroove>) -> Result<BuiltWeld>,
) -> Result<BuiltWeld> {
    let _span = solidcraft_profile::span("weld", "butt_bead");
    if oa.len() > 1 || ob.len() > 1 {
        if !backing.is_empty() {
            return Err(WeldBuildRefusal::NotBuiltYet("a bent groove on a backing strip"));
        }
        // shortcut: refused until a bent groove at a root gap asked is wanted
        if s.root_gap.is_some() {
            return Err(WeldBuildRefusal::NotBuiltYet("a root gap on a bent groove"));
        }
        let picks = [&BentPick { part: parts[a].1, faces: fa, outer: oa }, &BentPick { part: parts[b].1, faces: fb, outer: ob }];
        let g = match bent_groove_weld(picks, options) {
            Ok(g) => g,
            // no groove to fill, the ends touching: the seam's marks, or the face asked, as between flat plates
            Err(refused) => {
                // (one weld through both sides has the same face on its second)
                let through = s.both_sides && options.second_face.is_some();
                let Some(mut built) = touching::round_bends(s, parts, [a, b], picks, through)? else { return Err(refused.into()) };
                built.notices.extend(groove_notes(Vec::new()));
                return Ok(built);
            }
        };
        let mut notices = groove_notes(g.notes());
        let flat = matches!(options.face, Contour::Flat) && matches!(options.second_face, Some(Contour::Flat));
        let bare = flat || options.second_face.is_none() || !g.fill.through;
        let mut bodies = vec![g.body];
        // both sides of a groove cut from one side only, with no face at its root that shows: the
        // backing run there, as between flat plates ([`run_behind`])
        if s.both_sides
            && bare
            && let Some(run) = bent_back_run(picks)?
        {
            let others = parts.iter().enumerate().filter(|&(i, _)| i != a && i != b).map(|(_, (_, part))| *part);
            match run {
                Some(run) if !lies_in_any(&run, others)? => bodies.push(run),
                _ => notices.push(WeldNotice::OtherSideNotBuilt { why: NO_BACK_RUN.to_owned() }),
            }
        }
        return Ok(BuiltWeld { bodies, notices });
    }
    let [Some(&oa0), Some(&ob0)] = [oa.first(), ob.first()] else {
        return Err(WeldBuildRefusal::Picks("a butt weld needs each plate's face on the arrow side"));
    };
    let (left, right) = (GroovePick { part: parts[a].1, faces: fa, outer: oa0 }, GroovePick { part: parts[b].1, faces: fb, outer: ob0 });
    // a hole or a notch through a plate at the seam (B35-2, B46-8): the run stops at it and starts
    // again after it (#24198), whichever piece of the wall was read
    // shortcut: as below, not on a backing strip, with an added fillet or on a stretch of the joint
    if backing.is_empty()
        && !s.add_fillet
        && s.stretch.is_none()
        && let Some(built) = broken_seam::laid(s, parts, [a, b], [&left, &right], options, double, unmarked)
    {
        let mut built = built?;
        if s.add_fillet && !backing.is_empty() {
            built.notices.push(WeldNotice::Curved(NO_FILLET_ON_STRIP.to_owned()));
        }
        return Ok(built);
    }
    let straight = match backing.first() {
        Some(strip) => {
            let body = parts[strip.part].1;
            // the strip's face under the root: the one clicked, else its first flat face the root lies on
            // (each try is a whole groove build: the flat faces a plate lies on go first, read in
            // one kernel pass a plate, so the strip's other faces are seldom tried)
            let edges = body.edge_faces_and_points();
            let corners: Vec<Vec3> = edges.iter().flat_map(|(_, pts)| pts.iter().copied()).collect();
            let (da, db) = (parts[a].1.nearest_distances(&corners), parts[b].1.nearest_distances(&corners));
            let mut touched = vec![false; body.face_count()];
            let mut k = 0;
            for (fs, pts) in &edges {
                let hit = (k..k + pts.len()).any(|i| da.get(i).is_some_and(|&d| d <= TOUCH) || db.get(i).is_some_and(|&d| d <= TOUCH));
                k += pts.len();
                for &f in fs.iter().filter(|_| hit) {
                    if let Some(t) = touched.get_mut(f as usize) {
                        *t = true;
                    }
                }
            }
            // the clicked face (else face 0) first where a plate lies on it, else after those that do
            let lying = |f: &usize| touched.get(*f).copied().unwrap_or(false);
            let flat: Vec<usize> = (0..body.face_count()).filter(|&f| f != strip.index && body.planar_face(f).is_some()).collect();
            let first = lying(&strip.index);
            let faces = std::iter::once(strip.index)
                .filter(|_| first)
                .chain(flat.iter().copied().filter(lying))
                .chain(std::iter::once(strip.index).filter(|_| !first))
                .chain(flat.iter().copied().filter(|f| !lying(f)));
            let mut found = None;
            let mut refused = None;
            for face in faces {
                match groove_weld_on_backing([&left, &right], options, Backing { part: body, face }) {
                    Err(e @ GrooveRefusal::BackingNotUnderRoot { .. }) => refused = refused.or(Some(e)),
                    // built, no groove, round parts (a backing ring in a pipe's bore, BR07) or refused
                    done => {
                        found = Some(done);
                        break;
                    }
                }
            }
            match (found, refused) {
                (Some(done), _) => done,
                (None, Some(e)) => Err(e),
                (None, None) => return Err(WeldBuildRefusal::Picks("the backing strip has no flat face")),
            }
        }
        // a fillet added over a T's groove (guide BT08b): one body, the groove filled whole and
        // the fillet on it, its legs from where the stem's side meets the through part (Q23, Q100)
        None if s.add_fillet => groove_fillet_weld([&left, &right], options, added_fillet(s)),
        // a plate that ends before the other: welded up to its end, with a note (T208)
        // the root gap asked built as asked between butt plates (ruling of 18 Dec)
        None => {
            // (both sides of a groove cut from one side, one plate the thicker: the bead closes level with the
            // thinner one's root, the backing run under it, not aslant down the thicker one's side, W97)
            let thicker = || plate_thickness(parts[a].1).zip(plate_thickness(parts[b].1)).is_some_and(|(t, u)| (t - u).abs() > TOUCH);
            let through = double == DoubleGroove::No && s.both_sides && s.root_gap.is_none() && options.second_face.is_some();
            let level = through && thicker() && one_way_sides(parts[a].1, parts[b].1, None).is_some();
            groove_weld_to_part_end_at_gap([&left, &right], options, s.root_gap, double.one_side() || level)
        }
    };
    // a section that changes along the joint, or a wall that a notch cuts in pieces: all the pieces
    // are read, so that the refusal names the stretches on both sides of the notch (W96), and the
    // weld's From/To or lengths are built each in its own stretch (W95)
    // shortcut: not on a backing strip, with an added fillet or on a stretch of the joint (T241),
    // which are refused whole; upgrade when their builders take a stretch
    let straight = match straight {
        Err(plain @ GrooveRefusal::SectionChanges { .. }) if backing.is_empty() && !s.add_fillet && s.stretch.is_none() => {
            let (la, lb) = (wall_pieces(parts[a].1, fa, oa0), wall_pieces(parts[b].1, fb, ob0));
            let (wide_a, wide_b) = (GroovePick { faces: &la, ..left }, GroovePick { faces: &lb, ..right });
            let (picks, got) = match groove_weld_to_part_end_at_gap([&wide_a, &wide_b], options, s.root_gap, double.one_side()) {
                got @ (Ok(_) | Err(GrooveRefusal::SectionChanges { .. } | GrooveRefusal::NoGroove(_))) => ([&wide_a, &wide_b], got),
                Err(fill @ GrooveRefusal::Fill { .. }) => ([&wide_a, &wide_b], Err(fill)),
                // (a face in line that is no piece of the wall: the faces as they were read)
                Err(_) => ([&left, &right], Err(plain)),
            };
            match got {
                Err(e @ GrooveRefusal::SectionChanges { .. }) => {
                    if row_of(s, 0.0, false).is_some() {
                        return butt_lengths(s, parts, [a, b], picks, options, double, unmarked, None);
                    }
                    let (run, turned) = groove_run(picks)?;
                    Err(counted_from(e, run_length(run), turned))
                }
                got => got,
            }
        }
        straight => straight,
    };
    let g = match straight {
        Ok(g) => g,
        Err(GrooveRefusal::NoGroove(ng)) => return unmarked(ng),
        // round parts (tubes end to end, a disc in a ring, BR11): the groove turned about their axis
        Err(
            e @ (GrooveRefusal::OuterFaceNotPlane { .. }
            | GrooveRefusal::GrooveFaceNotStraight { .. }
            | GrooveRefusal::GrooveFaceNotProved { .. }
            | GrooveRefusal::DirectionUndetermined),
        ) => {
            // (a root gap asked on tubes apart: the bead of the two moved to that gap, each half the way, as between plates; the
            // parts stay. Round any other joint the groove's walls alone move)
            if let Some(apart) = s.root_gap.and_then(|gap| round_at_gap(parts, [(a, oa0, fa), (b, ob0, fb)], gap, false)) {
                let mut moved = parts.to_vec();
                for (part, body) in [a, b].into_iter().zip(&apart) {
                    if let Some(own) = moved.get_mut(part) {
                        own.1 = body;
                    }
                }
                let own = WeldSettings { root_gap: None, ..s.clone() };
                return butt_bead(&own, &moved, [a, b], [(oa, fa), (ob, fb)], backing, options, double, groove_notes, unmarked);
            }
            let r = match revolved_groove_fillet_fill([&left, &right], options, s.add_fillet.then(|| added_fillet(s)), s.root_gap) {
                Ok(r) => r,
                // the turned groove's fill refused: its words, with the size that builds
                Err(fill @ RevolvedRefusal::Groove(GrooveRefusal::Fill { .. })) => return Err(fill.into()),
                // tubes out of line (BR09): the face off the axis, not "not a plane"
                Err(off @ RevolvedRefusal::NotAboutTheAxis { .. }) => return Err(off.into()),
                // a pipe on a flange or a plate: what is wrong with it there
                Err(
                    t @ (RevolvedRefusal::ShutT
                    | RevolvedRefusal::Groove(
                        GrooveRefusal::GrooveFaceInterrupted { .. } | GrooveRefusal::LegPastFace { .. } | GrooveRefusal::NoGrooveUnderFillet,
                    )),
                ) => return Err(t.into()),
                Err(RevolvedRefusal::Groove(why @ GrooveRefusal::Invalid(_))) if s.add_fillet => return Err(why.into()),
                Err(_) => return Err(e.into()),
            };
            // ends that touch, with no groove: the face asked on their seam
            let seam = touching::is_mark(&r);
            let (r, seam_told, front) = if seam {
                touching::round(s, [parts[a].1, parts[b].1], [oa, ob], s.both_sides && options.second_face.is_some(), r)?
            } else {
                (r, Vec::new(), None)
            };
            // (turning it is the round groove's time: not done for a weld laid in passes, each of
            // which is turned by itself)
            let whole = || r.turned().map_err(|_| WeldBuildRefusal::from(e.clone()));
            // a backing ring: the turned fill's root lies on it, as a strip's on its face
            if let Some(strip) = backing.first()
                && !lies_against(&whole()?, parts[strip.part].1)
            {
                return Err(GrooveRefusal::BackingNotUnderRoot { face: strip.index }.into());
            }
            // (a depth under an added fillet: the groove is as deep as the stem's wall)
            let under_fillet = options.depth.filter(|_| s.add_fillet);
            let under_fillet = crate::weld_groove::depth_under_fillet(under_fillet, r.seam().thickness, TOUCH);
            let seam_told = seam_told.into_iter().chain(under_fillet.map(WeldNotice::Groove));
            // (whether its passes are shown is told where they are laid: B22-9)
            let mut notices: Vec<WeldNotice> = r.notes().into_iter().map(WeldNotice::Groove).chain(seam_told).collect();
            // in passes as a straight groove is (BR04), each pass a ring: read in the plane
            // through the axis, on the side the fill lies (below the axis in the section's
            // own coordinates for a weld made from the bore); a disc in a ring has the axis
            // along the section's y, the fill beside it along x (BR11)
            // the plane turned a quarter about the axis: the turned fill's seam edges lie in the
            // section plane itself, which the plane's cut does not read (BR04: no section, no
            // passes); the ring is the same all round
            let (sx, sy) = (r.section.x, r.section.y);
            let n = Vec3::from(cross([sx.x, sx.y, sx.z], [sy.x, sy.y, sy.z]));
            let seamless = if r.turn.x == 0.0 { Plane { x: -n, ..r.section } } else { Plane { y: n, ..r.section } };
            let (axis, side, across) =
                if r.turn.x == 0.0 { (seamless.y, seamless.x, Vec2::new(1.0, 0.0)) } else { (seamless.x, seamless.y, Vec2::new(0.0, 1.0)) };
            let below = solidcraft_kernel::affine::region_extent_along(&r.fill.region, across, 1e-9).is_some_and(|(_, hi)| hi <= 0.0);
            let out = if below { -side } else { side };
            let ring = |frame: &Plane| {
                // the ring is the same all round: its section in the turned plane is the fill's own
                if *frame == seamless {
                    return Ok(Section::turned(frame, &r.fill.region, r.turn));
                }
                let Ok(body) = r.turned() else { return Err(PassRefusal::Invalid("a ring the kernel does not turn")) };
                let at = |v: Vec3| {
                    Vec2::new(dot([v.x, v.y, v.z], [frame.x.x, frame.x.y, frame.x.z]), dot([v.x, v.y, v.z], [frame.y.x, frame.y.y, frame.y.z]))
                };
                Section::ring(&body, frame, Vec2::new(0.0, 0.0), at(axis), at(out))
            };
            // (a double groove's root in the section: along the axis, or out from it)
            let root = double.root().map(|at| {
                let o = r.section.origin;
                let (centre, axis) = ([o.x, o.y, o.z], [axis.x, axis.y, axis.z]);
                if r.turn.x == 0.0 {
                    return dot(vsub(at, centre), axis);
                }
                let off = from_axis(centre, axis, at);
                let away = dot(off, off).sqrt();
                if below { -away } else { away }
            });
            let passes = if seam { None } else { groove_passes(s, &seamless, &ring, root, &mut notices)? };
            if seam && wants_passes(s) {
                notices.push(WeldNotice::PassesNotShown);
            }
            let mut bodies = match passes {
                Some(bodies) if !bodies.is_empty() => bodies,
                _ => vec![whole()?],
            };
            // (solid bars, filled to the centre, have no back)
            if !r.to_the_axis() {
                let behind = if seam {
                    touching::round_root(s, &r, [&left, &right], front)?
                } else {
                    run_behind(s, parts, [a, b], options, r.fill.through, &|height| Ok(r.back_run([&left, &right], height)?))?
                };
                bodies.extend(behind.bodies);
                notices.extend(behind.notices);
            }
            return broken_round::stopped(&r, BuiltWeld { bodies, notices });
        }
        Err(e) => return Err(e.into()),
    };
    straight_bead(s, parts, [a, b], [&left, &right], options, double, g)
}
/// Two round parts end to end (each its place in `parts`, its outer face and its groove faces), each moved half the way along
/// their axis so that the grooves' nearest points stand `gap` apart. `None` where they do not lie one after the other
/// on one way round (a pipe on a plate, a disc in a ring, a tube's own slit), and where they touch: root faces that lie on each
/// other are read as no groove faces, and the groove's own walls are moved ([`crate::weld_groove::walls_at_gap`]). `touching`: only
/// where they do.
fn round_at_gap(parts: &[(&str, &Body)], sides: [(usize, usize, &[usize]); 2], gap: f64, touching: bool) -> Option<[Body; 2]> {
    use solidcraft_kernel::affine::distance_along;
    let [(a, outer_a, faces_a), (b, outer_b, faces_b)] = sides;
    let axis = |part: usize, face: usize| match face_surface(parts.get(part)?.1, face)? {
        FaceSurface::Cylinder { axis, .. } => Some(arr(axis.vec())),
        _ => None,
    };
    let (n, m) = (axis(a, outer_a)?, axis(b, outer_b)?);
    if a == b || distance_along([0.0; 3], n, m).abs() < 0.999 {
        return None;
    }
    // where along the axis a part's groove faces begin and end
    let span = |part: usize, faces: &[usize]| {
        let edges = parts[part].1.edge_faces_and_points();
        let own = edges.iter().filter(|(of, _)| of.iter().any(|f| faces.contains(&(*f as usize))));
        let levels = own.flat_map(|(_, points)| points).map(|&p| distance_along([0.0; 3], n, arr(p)));
        levels.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi): (f64, f64), level| (lo.min(level), hi.max(level)))
    };
    let ((a_from, a_to), (b_from, b_to)) = (span(a, faces_a), span(b, faces_b));
    let (now, way) = if a_from + a_to <= b_from + b_to { (b_from - a_to, 1.0) } else { (a_from - b_to, -1.0) };
    if !now.is_finite() || now < -TOUCH || (now <= TOUCH) != touching {
        return None;
    }
    let half = way * (gap - now) / 2.0;
    let moved = |part: usize, by: f64| solidcraft_kernel::transform(parts[part].1, vscale(n, by).into(), Vec3::ZERO, n.into(), 0.0).ok();
    Some([moved(a, -half)?, moved(b, half)?])
}
const NO_FILLET_ON_STRIP: &str = "the added fillet is not laid on a groove with a backing strip: lay it as a fillet weld of its own";

/// Why the back of a groove cut from one side gets no backing run ([`GrooveWeld::back_run`]).
const NO_BACK_RUN: &str = "there is no flat, free underside beside the groove's root to lay a backing run on";

/// What is laid on the back of a groove cut from one side only, between parts `pair`, as a body of its own,
/// and what the user is told of it: the convex root bead asked where the root is shut (`through` false:
/// the groove's fill has no face there), and on both sides the flat backing run (W97), where the bead has
/// no face there that shows: both faces flat, or the root shut or too narrow. Nothing for any other weld.
/// `lay` gives the run, flat or of a height, `None` where it does not fit.
fn run_behind(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    pair: [usize; 2],
    options: &FillOptions,
    through: bool,
    lay: &dyn Fn(Option<f64>) -> Result<Option<Body>>,
) -> Result<BuiltWeld> {
    let mut behind = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
    let one_way = || one_way_sides(parts[pair[0]].1, parts[pair[1]].1, None).is_some();
    let covered = |run: &Body| lies_in_any(run, parts.iter().enumerate().filter(|(i, _)| !pair.contains(i)).map(|(_, (_, part))| *part));
    // (a second face from the arrow side only is the root bead's, [`butt_faces`])
    if let (false, false, Some(Contour::Convex { height })) = (through, s.both_sides, options.second_face) {
        // as high as asked, else the highest of a few lower ones that fits, as for an open root
        for &k in if one_way() { &[1.0, 0.6, 0.35, 0.2][..] } else { &[] } {
            let Some(run) = lay(Some(height * k))? else { continue };
            if covered(&run)? {
                break;
            }
            behind.bodies.push(run);
            if k < 1.0 {
                behind.notices.push(WeldNotice::RootBead { height: Some(height * k) });
            }
            return Ok(behind);
        }
        behind.notices.push(WeldNotice::RootBead { height: None });
        return Ok(behind);
    }
    let flat = matches!(options.face, Contour::Flat) && matches!(options.second_face, Some(Contour::Flat));
    // (from the arrow side only: the root shut or too narrow for a face there, [`opens_one_way`])
    let shut = options.second_face.is_none() && s.both_sides;
    if !(flat || shut) || !one_way() {
        return Ok(behind);
    }
    match lay(None)? {
        Some(run) if !covered(&run)? => behind.bodies.push(run),
        _ => behind.notices.push(WeldNotice::OtherSideNotBuilt { why: NO_BACK_RUN.to_owned() }),
    }
    Ok(behind)
}

/// The bead of the straight groove weld `g` between plates `pair` ([`in_passes`]) and what lies on
/// its back ([`run_behind`]).
fn straight_bead(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    pair: [usize; 2],
    picks: [&GroovePick<'_>; 2],
    options: &FillOptions,
    double: DoubleGroove,
    g: GrooveWeld,
) -> Result<BuiltWeld> {
    // (read from the plates' undersides where the bead has no face at the root)
    let shut = options.second_face.is_none() || !g.fill.through;
    let behind = run_behind(s, parts, pair, options, g.fill.through, &|height| Ok(g.back_run(picks, shut, height)?))?;
    let mut built = in_passes(s, g, double.root())?;
    built.bodies.extend(behind.bodies);
    built.notices.extend(behind.notices);
    Ok(built)
}

/// The bead of the straight groove weld `g`, in its passes where it is laid in more than one, and
/// what the user is told. `root`: where the two sides of a groove welded from both faces meet.
fn in_passes(s: &WeldSettings, g: GrooveWeld, root: Option<[f64; 3]>) -> Result<BuiltWeld> {
    let (o, y) = (g.frame.origin, g.frame.y);
    let root = root.map(|at| dot(vsub(at, [o.x, o.y, o.z]), [y.x, y.y, y.z]));
    let mut notices = g.notes().into_iter().map(WeldNotice::Groove).collect();
    // one pass: the bead itself (one pass drawn as a single round bar through the whole section's
    // corners bulges far out of the groove); each pass kept to the bead: no bulge under the root,
    // over the plates or past the ends
    match groove_passes(s, &g.frame, &|frame| groove_section(&g, frame), root, &mut notices)? {
        Some(bodies) if !bodies.is_empty() => Ok(BuiltWeld { bodies, notices }),
        _ => Ok(BuiltWeld { bodies: vec![g.body], notices }),
    }
}

/// One plate of a groove, part `part`, from its picks in `groove` (faces or edges, any order) and
/// its arrow-side faces picked in `area` (`outer`): its arrow-side faces and its groove faces.
/// With no `area` pick the face farthest from the `other` plate is the arrow side; a plate with
/// only its top face picked has its groove face found across its edge nearest the other plate
/// (picking rules, 30 Nov).
fn plate(body: &Body, groove: &[Picked], part: usize, outer: Vec<usize>, other: &Body, other_side: bool) -> Result<(Vec<usize>, Vec<usize>)> {
    let _span = solidcraft_profile::span("weld", "plate");
    let adjacency = body.edge_faces_and_points();
    let mut faces: Vec<usize> = Vec::new();
    for p in groove.iter().filter(|p| p.part == part) {
        let found: Vec<usize> =
            if p.edge { adjacency.get(p.index).map(|(fs, _)| fs.iter().map(|&f| f as usize).collect()).unwrap_or_default() } else { vec![p.index] };
        // (a bevel's edge at a root with no gap names the root face too, which lies on the other plate: no
        // groove face, as [`read_plate`] has it)
        let at_bevel = p.edge && found.iter().any(|f| bevels(body).contains(f));
        let lies_on_other = |f: usize| {
            let of_face = adjacency.iter().filter(|(fs, _)| fs.iter().any(|&g| g as usize == f));
            let points: Vec<Vec3> = of_face.flat_map(|(_, pts)| pts.iter().copied()).collect();
            distances(other, &points).iter().all(|d| *d <= TOUCH)
        };
        faces.extend(found.into_iter().filter(|f| !outer.contains(f) && !(at_bevel && lies_on_other(*f))));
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
    // a T joint's through part: the other plate stands on the one face picked, touching it or a
    // root opening off it (BT07, BT18: a stem 2 or 4 mm off the plate is a T with a gap, not two
    // butted plates 42 mm apart): a millimetre past the other plate's points over the face, along
    // its normal, is inside the other plate, not beside it as a butted plate's top. That face is
    // its outer face and its only groove face, as [`groove_weld`] reads it (each point measured in
    // one kernel pass: a call a point was most of a square butt's build)
    // (only the other plate's lowest points straight over the face: a point up a butted plate's
    // side, a millimetre past, would lie on that side too)
    let opening = crate::weld_tolerance::butt_gap_past(f64::MAX);
    let over = |f: usize| -> Vec<Vec3> {
        let found: Vec<(f64, [f64; 3], [f64; 3])> = other
            .edge_faces_and_points()
            .iter()
            .flat_map(|(_, pts)| pts.iter())
            .filter_map(|v| {
                let (w, n) = on_face(body, f, [v.x, v.y, v.z], opening + TOUCH)?;
                let d = [v.x - w[0], v.y - w[1], v.z - w[2]];
                let off = d[0] * n[0] + d[1] * n[1] + d[2] * n[2];
                let aside = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2] - off * off).max(0.0).sqrt();
                (off > -TOUCH && off <= opening + TOUCH && aside < TOUCH).then_some((off, w, n))
            })
            .collect();
        let lowest = found.iter().map(|t| t.0).fold(f64::INFINITY, f64::min);
        found
            .into_iter()
            .filter(|t| t.0 < lowest + TOUCH)
            .map(|(off, w, n)| Vec3::from([w[0] + n[0] * (off + 1.0), w[1] + n[1] * (off + 1.0), w[2] + n[2] * (off + 1.0)]))
            .collect()
    };
    // (a flat face whose partner among the two largest is curved is a solid bar's end, which the
    // other bar's end faces across the gap: no plate's side, BR12)
    let largest = two_largest(body);
    let bar_end = |f: usize| body.planar_face(f).is_some() && largest.iter().any(|&g| g != f && body.planar_face(g).is_none());
    if let [f] = faces[..]
        && largest.contains(&f)
        && !bar_end(f)
        && other.nearest_distances(&over(f)).iter().any(|&d| d < 0.5)
    {
        return Ok((vec![f], vec![f]));
    }
    let edges_of = |f: usize| adjacency.iter().filter(move |(fs, _)| fs.iter().any(|&g| g as usize == f));
    let far = |f: usize| mean_distance(other, edges_of(f).flat_map(|(_, pts)| pts.iter().map(|v| [v.x, v.y, v.z])));
    let neighbours = |f: usize| {
        let mut out: Vec<usize> = Vec::new();
        for g in edges_of(f).flat_map(|(fs, _)| fs.iter().map(|&g| g as usize)) {
            if g != f && !out.contains(&g) {
                out.push(g);
            }
        }
        out
    };
    // whether face `f` is a square wall between the plate's two sides
    let square = |f: usize| {
        let way = |g: usize| body.face_plane_normal(g).ok().flatten().map(|n| n.value);
        let beside = neighbours(f);
        let [Some(n), Some(p), Some(q)] = [Some(f), largest.first().copied(), largest.get(1).copied()].map(|g| g.and_then(way)) else { return false };
        dot(p, q) < -0.999 && dot(n, p).abs() < SQUARE_FACE && largest.iter().all(|g| beside.contains(g))
    };
    // whether face `f` faces the other plate (a face in the gap, a bevel) rather than lying beside
    // it (the top): a millimetre's step along its normal changes the distance to the other plate
    // (flat or curved: a tube's bevel is a cone, a U groove's wall a cylinder)
    let faces_other = |f: usize| {
        // (an elbow's bent skin nears the pipe all along it, and is one of its two sides: B22-5; so do a reducer's and a
        // head's, both of whose sides are cones or domes, W681, but not a bar's one bevel)
        let bent = |g: usize| !matches!(face_surface(body, g), Some(FaceSurface::Plane { .. } | FaceSurface::Cylinder { .. }));
        if largest.contains(&f) && (matches!(face_surface(body, f), Some(FaceSurface::Torus { .. })) || largest.iter().all(|&g| bent(g))) {
            return false;
        }
        let pts: Vec<[f64; 3]> = edges_of(f).flat_map(|(_, pts)| pts.iter().map(|v| [v.x, v.y, v.z])).collect();
        if pts.is_empty() {
            return false;
        }
        let k = pts.len() as f64;
        let o = pts.iter().fold([0.0; 3], |s, p| [s[0] + p[0] / k, s[1] + p[1] / k, s[2] + p[2] / k]);
        // (a pipe's bevel wider than the reach round its middle: from its rim nearest the other part, B22-8)
        let rim = || {
            if largest.contains(&f) || !matches!(face_surface(body, f), Some(FaceSurface::Cone { .. })) {
                return None;
            }
            let rims: Vec<Vec3> = pts.iter().map(|&p| Vec3::from(p)).collect();
            let (at, _) = pts.iter().zip(distances(other, &rims)).min_by(|x, y| x.1.total_cmp(&y.1))?;
            on_face(body, f, *at, TOUCH)
        };
        let Some((v, n)) = on_face(body, f, o, GROOVE_REACH).or_else(rim) else { return false };
        // (a leaning sheet standing on the other plate: its skin overhangs that plate, a T's corner and no groove)
        let stands = |g: usize| (0..other.face_count()).any(|h| crate::weld_mitre::stands_on_face(body, g, other, h));
        if largest.contains(&f) && neighbours(f).into_iter().any(stands) {
            return false;
        }
        let step = |v: [f64; 3], t: f64| nearest_face_of(other, vadd(v, vscale(n, t))).map_or(f64::INFINITY, |(d, _)| d);
        let nears = |v: [f64; 3]| (step(v, 1.0) - step(v, -1.0)).abs() > 0.5;
        // (the middle of a plate much longer than the other lies far past that one)
        let across = || nearest_point(other, v).and_then(|(_, w)| on_face(body, f, w, GROOVE_REACH));
        // (a cone shut at its root is stepped from there, which tells nothing: W139)
        nears(v)
            || (square(f) && across().is_some_and(|(w, _)| nears(w)))
            || (body.planar_face(f).is_none() && {
                let ends: Vec<Vec3> = pts.iter().map(|&p| Vec3::from(p)).collect();
                let rims: Vec<([f64; 3], f64)> = pts.iter().copied().zip(distances(other, &ends)).collect();
                shut_bevel(body, f, &rims, other)
            })
    };
    // the mean distance from the other plate of the edge faces `f` and `g` share
    let shared_far = |f: usize, g: usize| {
        let shared = adjacency.iter().filter(|(fs, _)| fs.iter().any(|&x| x as usize == f) && fs.iter().any(|&x| x as usize == g));
        mean_distance(other, shared.flat_map(|(_, pts)| pts.iter().map(|v| [v.x, v.y, v.z])))
    };
    // a square gap's face `f`: the plate's two sides are its largest neighbours; the arrow side is
    // the upper one (Z up), the other side the lower one. Never the last of two sides as large
    // (B16 SM35: two channels' lips 0.2 apart, each lip's sides as large, took opposite sides as
    // their faces came in another order)
    let square_side = |f: usize| {
        // (a notch in the wall's long edge: its faces are no sides, and its corners do not shift the middle of one, W882b)
        let notched = broken_seam::notch_faces(body, &adjacency, &[f]);
        let ns: Vec<usize> = neighbours(f).into_iter().filter(|g| !notched.contains(g)).collect();
        let area = |g: usize| body.face_area(g).ok().flatten().unwrap_or(0.0);
        let largest = ns.iter().map(|&g| area(g)).fold(0.0, f64::max);
        let middle = |g: usize| {
            if !notched.is_empty() {
                let points = || edges_of(g).flat_map(|(_, pts)| pts.iter().map(|v| [v.x, v.y, v.z]));
                return [0, 1, 2].map(|c| {
                    let along = || points().map(|p| p[c]);
                    0.5 * (along().fold(f64::INFINITY, f64::min) + along().fold(f64::NEG_INFINITY, f64::max))
                });
            }
            let (sum, n) = edges_of(g)
                .flat_map(|(_, pts)| pts.iter().map(|v| [v.x, v.y, v.z]))
                .fold(([0.0; 3], 0usize), |(s, n), p| ([s[0] + p[0], s[1] + p[1], s[2] + p[2]], n + 1));
            if n == 0 { [0.0; 3] } else { sum.map(|c| c / n as f64) }
        };
        let mut large: Vec<usize> = ns.iter().copied().filter(|&g| area(g) >= 0.99 * largest).collect();
        // one side as large: the flat faces lying parallel to it as well, a side a fillet or
        // chamfer on a far edge made smaller being still a side (item 20's butt that went to the
        // bottom). Not where two sides are as large: a channel's end has its lips parallel to its
        // floor (B15 SM34)
        if large.len() < 2 {
            let normal = |g: usize| body.face_plane_normal(g).ok().flatten().map(|n| n.value);
            let side = large.first().copied().and_then(normal);
            let parallel = |g: usize| side.zip(normal(g)).is_some_and(|(a, b)| dot(a, b).abs() > 0.999);
            large = ns.iter().copied().filter(|&g| area(g) >= 0.99 * largest || parallel(g)).collect();
        }
        // plates standing upright have no upper side: the first axis of Z, X, Y their two
        // sides differ along, the same one for both plates
        let axis = [2, 0, 1]
            .into_iter()
            .find(|&c| {
                let levels = large.iter().map(|&g| middle(g)[c]);
                levels.clone().fold(f64::NEG_INFINITY, f64::max) - levels.fold(f64::INFINITY, f64::min) > 0.1
            })
            .unwrap_or(2);
        let height = |g: usize| middle(g)[axis];
        let sides = large.iter().copied();
        if other_side { sides.min_by(|x, y| height(*x).total_cmp(&height(*y))) } else { sides.max_by(|x, y| height(*x).total_cmp(&height(*y))) }
    };
    let (outer, groove) = match faces[..] {
        [] => return Err(WeldBuildRefusal::Picks("a butt weld needs a face or an edge picked on each plate")),
        // a bevel or a face in the gap: the arrow side is where the groove opens, across its edge
        // farthest from the other plate; a square face (both edges as far) takes its largest neighbour
        // (a bevel of a 90° V comes no nearer the other plate by that step: told by its lean, W132)
        [f] if (faces_other(f) && !beside_gap(body, f, other)) || bevels(body).contains(&f) => {
            // (the ends beside a square wall are no sides: a longer plate's are the farthest of all)
            let ns = if square(f) { largest.clone() } else { neighbours(f) };
            let fars: Vec<f64> = ns.iter().map(|&g| shared_far(f, g)).filter(|d| d.is_finite()).collect();
            let spread = fars.iter().copied().fold(f64::NEG_INFINITY, f64::max) - fars.iter().copied().fold(f64::INFINITY, f64::min);
            let outer = if spread > 0.1 {
                let sides = ns.iter().copied().filter(|&g| shared_far(f, g).is_finite());
                // (the other side: across the edge nearest the other plate, the groove's root)
                if other_side {
                    sides.min_by(|x, y| shared_far(f, *x).total_cmp(&shared_far(f, *y)))
                } else {
                    sides.max_by(|x, y| shared_far(f, *x).total_cmp(&shared_far(f, *y)))
                }
            } else {
                square_side(f)
            };
            (outer.ok_or(WeldBuildRefusal::Picks("the face picked in the gap has no neighbour"))?, vec![f])
        }
        // the top face: its groove face is across its edge nearest the other plate
        [f] if neighbours(f).into_iter().any(|g| far(g) < far(f)) => {
            let nearest = edges_of(f).filter(|(_, pts)| !pts.is_empty()).min_by(|x, y| {
                let (a, b) = (x.1.iter().map(|v| [v.x, v.y, v.z]), y.1.iter().map(|v| [v.x, v.y, v.z]));
                mean_distance(other, a).total_cmp(&mean_distance(other, b))
            });
            (f, nearest.map(|(fs, _)| fs.iter().map(|&g| g as usize).filter(|&g| g != f).collect()).unwrap_or_default())
        }
        // the face across the gap: the arrow side is its largest neighbour (of two as large, the
        // upper: the other plate inside a 1 mm step reads as near both ways, a thin lip's)
        [f] => (square_side(f).ok_or(WeldBuildRefusal::Picks("the face picked in the gap has no neighbour"))?, vec![f]),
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

/// Whether flat face `f` of `body` lies beside the gap to the plate `other`, as a plate's top does:
/// that plate's middle lies behind it, while the whole plate lies ahead of a face square to it (the
/// plate's end). A step out of the top of a plate 8 thick beside a sheet of 0.5 leaves the sheet, far
/// below it, as a step out of a groove face does (B9-9). An overlap of up to [`DEFAULT_REACH_MM`]
/// counts as ahead.
fn beside_gap(body: &Body, f: usize, other: &Body) -> bool {
    let corners: Vec<[f64; 3]> = other.edge_faces_and_points().iter().flat_map(|(_, pts)| pts.iter().map(|v| [v.x, v.y, v.z])).collect();
    if corners.is_empty() {
        return false;
    }
    let k = corners.len() as f64;
    let middle = corners.iter().fold([0.0; 3], |s, p| [s[0] + p[0] / k, s[1] + p[1] / k, s[2] + p[2] / k]);
    let plane = |g: usize| -> Option<([f64; 3], [f64; 3])> {
        let o = body.planar_face(g)?.origin;
        Some(([o.x, o.y, o.z], body.face_plane_normal(g).ok().flatten()?.value))
    };
    let Some((o, n)) = plane(f) else { return false };
    dot(vsub(middle, o), n) < 0.0
        && faces_beside(body, &[f]).into_iter().filter_map(plane).any(|(q, m)| {
            dot(n, m).abs() < SQUARE_FACE && dot(vsub(middle, q), m) > 0.0 && corners.iter().all(|&p| dot(vsub(p, q), m) > -DEFAULT_REACH_MM)
        })
}

/// How near two faces' unit normals lie where they meet to be one smooth run (a flange and its
/// bend): the cosine of about 1°.
const SMOOTH_JOIN: f64 = 0.9998;

/// One plate's arrow-side faces and groove faces, then the other's.
type BentSides = ((Vec<usize>, Vec<usize>), (Vec<usize>, Vec<usize>));

/// Each plate's arrow-side faces and groove faces along a bent joint (BR13-BR16, Q218): bent
/// sheets butted end to end, or a bent sheet's end standing on a plate, for
/// [`crate::weld_groove_bent`]. A plate's groove faces are the ones it shows across the gap
/// ([`read_plate`]: bevels, a land, a square end), else its picks'. Its arrow-side faces run from
/// the face [`plate`] takes as its arrow side on across every edge where two faces meet smoothly,
/// beside the groove faces: a flange, the bend, the next flange. The second plate's run starts
/// from its face lying as the first plate's does, so both are welded from the same side. The other side
/// of a run clicked is the run across the sheet from it, but at a groove cut from the side clicked, which
/// has none (W592). `None` where the first plate's run does not turn (flat plates) or the picks read no
/// plate: those are straight joints.
fn bent_sides(parts: &[(&str, &Body)], groove: &[Picked], [a, b]: [usize; 2], other_side: bool) -> Option<BentSides> {
    let (pa, pb) = (parts.get(a)?.1, parts.get(b)?.1);
    // (a plate of flat faces only has no bend: not read further)
    if (0..pa.face_count()).all(|f| pa.planar_face(f).is_some()) {
        return None;
    }
    let (oa, ga) = plate(pa, groove, a, Vec::new(), pb, other_side).ok()?;
    let (ob, gb) = plate(pb, groove, b, Vec::new(), pa, other_side).ok()?;
    let gap = |body: &Body, other: &Body, picked: Vec<usize>| -> Vec<usize> {
        let read: Vec<usize> = read_plate(body, other).map(|r| r.gap.into_iter().map(|(f, _)| f).collect()).unwrap_or_default();
        if read.is_empty() { picked } else { read }
    };
    let ga = gap(pa, pb, ga);
    let run_a = smooth_run(pa, *oa.first()?, &ga);
    // a flange and the next one at an angle: two flat faces of the run looking different ways;
    // a run closing on itself (a tube with rounded corners) is a joint all the way round, read
    // as such elsewhere
    let normals: Vec<[f64; 3]> = run_a.iter().filter_map(|&f| pa.face_plane_normal(f).ok().flatten().map(|n| n.value)).collect();
    if !normals.iter().any(|n| normals.iter().any(|m| dot(*n, *m) < SMOOTH_JOIN)) || closes(pa, &run_a) {
        return None;
    }
    // a T joint's through part: the face the sheet stands on, as [`plate`] reads it
    if ob == gb {
        return Some(((run_a, ga), (ob, gb)));
    }
    let gb = gap(pb, pa, gb);
    // (of its faces looking the same way, the one in line with it: not a flange's far end)
    let flat = |body: &Body, f: usize| -> Option<([f64; 3], [f64; 3])> {
        let o = body.planar_face(f)?.origin;
        Some((body.face_plane_normal(f).ok().flatten()?.value, [o.x, o.y, o.z]))
    };
    let lying = |run: &[usize]| {
        let (n, o) = run.iter().find_map(|&f| flat(pa, f))?;
        faces_beside(pb, &gb)
            .into_iter()
            .filter_map(|f| flat(pb, f).filter(|(m, _)| dot(n, *m) > SMOOTH_JOIN).map(|(_, q)| (f, dot(n, vsub(q, o)).abs())))
            .min_by(|x, y| x.1.total_cmp(&y.1))
            .map(|(f, _)| f)
    };
    let run_b = smooth_run(pb, lying(&run_a).or_else(|| ob.first().copied())?, &gb);
    let clicked = || groove.iter().filter(|p| p.part == a).any(|p| arrow_side::faces_of(pa, p).iter().any(|f| run_a.contains(f)));
    if other_side && clicked() {
        let [left, right] = [BentPick { part: pa, faces: &ga, outer: &run_a }, BentPick { part: pb, faces: &gb, outer: &run_b }];
        // the flat face nearest behind one of the run's
        let behind = |f: usize| {
            let (m, q) = flat(pa, f)?;
            let deep = run_a.iter().filter_map(|&r| flat(pa, r)).filter(|(n, _)| dot(*n, m) < -SMOOTH_JOIN).map(|(n, o)| dot(n, vsub(o, q)));
            deep.filter(|d| *d > 0.0).reduce(f64::min)
        };
        let across = || {
            let found = faces_beside(pa, &ga).into_iter().filter_map(|f| Some((f, behind(f)?)));
            found.min_by(|x, y| x.1.total_cmp(&y.1)).map(|(f, _)| smooth_run(pa, f, &ga))
        };
        if !bent_one_way([&left, &right]).unwrap_or(false)
            && let Some(far_a) = across()
            && let Some(far_b) = lying(&far_a).map(|f| smooth_run(pb, f, &gb))
        {
            return Some(((far_a, ga), (far_b, gb)));
        }
    }
    Some(((run_a, ga), (run_b, gb)))
}

/// Whether the faces `run` of `body` close on themselves: each shares an edge with two others of
/// them (a ring), where an open run's two ends share one each.
fn closes(body: &Body, run: &[usize]) -> bool {
    run.len() > 2 && run.iter().all(|&f| faces_beside(body, &[f]).iter().filter(|g| run.contains(g)).count() >= 2)
}

/// The faces of `body` sharing an edge with one of `faces`, none of them.
fn faces_beside(body: &Body, faces: &[usize]) -> Vec<usize> {
    let mut out = Vec::new();
    for (fs, _) in body.edge_faces_and_points() {
        if fs.iter().any(|&f| faces.contains(&(f as usize))) {
            for f in fs.iter().map(|&f| f as usize) {
                if !faces.contains(&f) && !out.contains(&f) {
                    out.push(f);
                }
            }
        }
    }
    out
}

/// `seed` and the faces of `body` joined to it, one after another, across edges where the two
/// faces meet smoothly (their normals within [`SMOOTH_JOIN`] at the edge's middle), among the
/// faces beside `along`: a bent sheet's face along its joint, flange, bend and flange.
fn smooth_run(body: &Body, seed: usize, along: &[usize]) -> Vec<usize> {
    let beside = faces_beside(body, along);
    let adjacency = body.edge_faces_and_points();
    let mut run = vec![seed];
    let mut at = 0;
    while let Some(&f) = run.get(at) {
        at += 1;
        for (fs, pts) in &adjacency {
            let [x, y] = fs[..] else { continue };
            let g = match (x as usize, y as usize) {
                (x, y) if x == f => y,
                (x, y) if y == f => x,
                _ => continue,
            };
            if run.contains(&g) || !beside.contains(&g) {
                continue;
            }
            let Some(&p) = pts.get(pts.len() / 2) else { continue };
            let (Ok(Some(n)), Ok(Some(m))) = (body.face_normal_at(f, p), body.face_normal_at(g, p)) else { continue };
            if dot(arr(n), arr(m)) > SMOOTH_JOIN {
                run.push(g);
            }
        }
    }
    run
}

/// The end of a bent part (B15 SM34: a channel butted end to end) where its groove faces `groove`
/// with its one arrow-side face `outer` lie in one plane with more of its end faces: every face
/// in that plane joined to them through their edges (the bends' ends, the walls'), and each one's
/// side across its edge, joined on from `outer` (the bend's face, then the wall's), as
/// [`bent_groove_weld`] takes them: the sides, then the end faces. One end face for the whole
/// section takes `outer`'s open tangent ring as its sides. `None` for any other plate (a flat
/// plate's end, one face; a face of the chain with no side found) and where no side is curved
/// (a flat end split in pieces stays a straight groove).
fn bent_end(body: &Body, groove: &[usize], outer: &[usize]) -> Option<(Vec<usize>, Vec<usize>)> {
    let [outer] = outer[..] else { return None };
    if groove.contains(&outer) {
        return None;
    }
    let edges = body.edge_faces_and_points();
    let has = |fs: &[u32], f: usize| fs.iter().any(|&g| g as usize == f);
    let touches = |a: usize, b: usize| edges.iter().any(|(fs, _)| has(fs, a) && has(fs, b));
    let neighbours = |f: usize| {
        let mut out: Vec<usize> = Vec::new();
        for (fs, _) in edges.iter().filter(|(fs, _)| has(fs, f)) {
            for g in fs.iter().map(|&g| g as usize).filter(|&g| g != f) {
                if !out.contains(&g) {
                    out.push(g);
                }
            }
        }
        out
    };
    let seed = groove.iter().copied().find(|&f| touches(f, outer))?;
    let n = body.face_plane_normal(seed).ok().flatten()?.value;
    let o = body.planar_face(seed)?.origin;
    let in_plane = |g: usize| {
        body.face_plane_normal(g).ok().flatten().is_some_and(|m| dot(m.value, n) > 1.0 - 1e-9)
            && body.planar_face(g).is_some_and(|p| dot(arr(p.origin - o), n).abs() < 1e-6)
    };
    let mut ends = vec![seed];
    let mut sides = vec![outer];
    let mut at = 0;
    while let Some(&f) = ends.get(at) {
        at += 1;
        for g in neighbours(f) {
            if ends.contains(&g) || !in_plane(g) {
                continue;
            }
            // its side: a face across its edge, out of the plane, joined to a side taken
            let side = neighbours(g).into_iter().find(|&s| !in_plane(s) && sides.iter().any(|&t| t == s || touches(s, t)))?;
            ends.push(g);
            if !sides.contains(&side) {
                sides.push(side);
            }
        }
    }
    // one end face for the whole section (an extruded channel's): its sides are `outer`'s tangent
    // ring where it reaches the end (floor, bends, walls; never past a lip's sharp edge), only
    // while that ring is open (a tube's closed ring keeps its own path)
    let ring = solidcraft_kernel::tangent_face_chain_of_faces(body, &[outer], solidcraft_geom::TANGENT_CHAIN).unwrap_or_default();
    let ring: Vec<usize> = ring.into_iter().filter(|&r| ends.iter().any(|&e| touches(r, e))).collect();
    let open = ring.iter().any(|&r| ring.iter().filter(|&&q| q != r && touches(q, r)).count() < 2);
    if open {
        for r in ring {
            if !sides.contains(&r) {
                sides.push(r);
            }
        }
    }
    let curved = sides.iter().any(|&s| body.planar_face(s).is_none());
    (sides.len() > 1 && curved && groove.iter().all(|f| ends.contains(f))).then_some((sides, ends))
}

/// What a butt weld of `s`'s groove is called in a refusal.
fn groove_name(s: &WeldSettings) -> &'static str {
    match s.groove.as_str() {
        "square" => "a square butt weld",
        "v" => "a single-V butt weld",
        "bevel" => "a single-bevel butt weld",
        "u" => "a single-U butt weld",
        "j" => "a single-J butt weld",
        "y" => "a single-V butt weld with a broad root face",
        "hy" => "a single-bevel butt weld with a broad root face",
        "x" => "a double-V butt weld",
        "k" => "a double-bevel butt weld",
        "uu" => "a double-U butt weld",
        "jj" => "a double-J butt weld",
        _ => "this butt weld",
    }
}

/// How near parts must be to measure as touching, for a gap limit of 0 (mm): the weld tools'
/// 0.01 mm accuracy.
pub(crate) const GAP_SLACK: f64 = 0.01;

/// `Ok` where the two parts `pair` lie no farther apart than the weld `s` may bridge
/// ([`crate::weld_joints::max_gap`], for the thinner part's thickness); else
/// [`WeldBuildRefusal::TooFarApart`], naming the gap, the limit and its standard. A part that
/// cannot be measured (a mesh) is let through, for its builder to refuse.
pub(crate) fn within_gap(s: &WeldSettings, pair: [&Body; 2], what: &'static str) -> Result<()> {
    let thickness = pair.iter().filter_map(|b| plate_thickness(b)).reduce(f64::min);
    let Some(limit) = crate::weld_joints::max_gap(s, thickness) else { return Ok(()) };
    let mut gap = apart(pair[0], pair[1]);
    if gap.is_finite() && gap > limit.mm + GAP_SLACK {
        // (parts crossing between their ends, two round bars: no edge lies near the other part)
        gap = gap.min(walked_apart(pair, limit.mm));
    }
    if gap.is_finite() && gap > limit.mm + GAP_SLACK {
        return Err(WeldBuildRefusal::TooFarApart { gap, max: limit.mm, what, standard: limit.source });
    }
    Ok(())
}

/// `length` in words beside `other`, a gap and its limit: to a tenth, or to a hundredth where a tenth tells them alike ("the
/// parts are 5.0 mm apart; a fillet weld allows at most 5.0 mm", W670).
fn told_apart(length: &f64, other: &f64) -> String {
    let tenth = format!("{length:.1}");
    if tenth == format!("{other:.1}") { format!("{length:.2}") } else { tenth }
}

/// How far apart parts `a` and `b` are: the least exact distance of either's edge points from
/// the other, in one kernel pass each way, a curved edge read at [`EDGE_SAMPLES`] points as
/// [`read_plate`] reads it (every point round a tube's rims was seconds of a pipe groove's read,
/// 50c19993b5); infinite where none is measured.
// shortcut: measured at edge points (a straight edge's two ends, a curved edge's samples), so
// straight edges crossing askew between their ends, or a curved edge nearest the other part
// between two samples, read farther apart than they are (rims facing each other, a pipe butt's,
// read true); measure edge to edge if a joint so placed is ever refused
fn apart(a: &Body, b: &Body) -> f64 {
    let points = |body: &Body| -> Vec<Vec3> { body.edge_faces_and_points().iter().flat_map(|(_, pts)| edge_samples(pts)).collect() };
    least_distance(a, &points(b), least_distance(b, &points(a), f64::INFINITY))
}

/// The points of an edge a plate is measured at: a straight edge's two ends, [`EDGE_SAMPLES`] spread
/// along a curved one.
fn edge_samples(pts: &[Vec3]) -> Vec<Vec3> {
    let n = pts.len();
    if n <= EDGE_SAMPLES { pts.to_vec() } else { (0..EDGE_SAMPLES).filter_map(|k| pts.get(k * (n - 1) / (EDGE_SAMPLES - 1)).copied()).collect() }
}

/// Up to this many points are measured from a part in one kernel pass, all of them; of more, the
/// ones that decide go first, [`MEASURED_AT_ONCE`] a pass (each took about 0.3 ms to search for).
const MEASURED_ALL: usize = 64;
const MEASURED_AT_ONCE: usize = 16;

/// The least of `so_far` and the distances of `points` from `body`: the points nearest its box first,
/// until its box is farther from the next than the least found.
fn least_distance(body: &Body, points: &[Vec3], so_far: f64) -> f64 {
    let least = |points: &[Vec3], so_far: f64| distances(body, points).into_iter().fold(so_far, f64::min);
    let Ok(bounds) = body.exact_bounds() else { return least(points, so_far) };
    if points.len() <= MEASURED_ALL {
        return least(points, so_far);
    }
    let mut near: Vec<(f64, Vec3)> = points.iter().map(|&p| (bounds.distance_to(p), p)).collect();
    near.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut found = so_far;
    for batch in near.chunks(MEASURED_AT_ONCE) {
        if batch.first().is_none_or(|(at_least, _)| *at_least >= found) {
            break;
        }
        found = least(&batch.iter().map(|(_, p)| *p).collect::<Vec<_>>(), found);
    }
    found
}

/// The farthest any of `points` is from `body` (0 for none that is measured): the points farthest
/// from its own edges' points first, until the next is nearer to one of those than the farthest found.
fn farthest_distance(body: &Body, points: &[Vec3]) -> f64 {
    let on_body: Vec<[f64; 3]> = body.edge_faces_and_points().iter().flat_map(|(_, pts)| edge_samples(pts)).map(|p| [p.x, p.y, p.z]).collect();
    let at_most = |p: &Vec3| {
        let to = |q: &[f64; 3]| vsub([p.x, p.y, p.z], *q);
        on_body.iter().map(|q| dot(to(q), to(q))).fold(f64::INFINITY, f64::min).sqrt()
    };
    let mut far: Vec<(f64, Vec3)> = points.iter().map(|p| (at_most(p), *p)).collect();
    far.sort_by(|x, y| y.0.total_cmp(&x.0));
    let mut found: f64 = 0.0;
    for batch in far.chunks(MEASURED_AT_ONCE) {
        if batch.first().is_none_or(|(at_most, _)| *at_most <= found) {
            break;
        }
        let batch: Vec<Vec3> = batch.iter().map(|(_, p)| *p).collect();
        found = distances(body, &batch).into_iter().filter(|d| d.is_finite()).fold(found, f64::max);
    }
    found
}

/// A plate's edges with their points `picked`, each point with its distance from the plate `other`,
/// and the farthest any of them or of `middles` is. Of a plate with many points only those of the
/// faces that may be groove faces by the other plate's box are measured, the rest left infinite: not
/// the two `sides`, nor a face no point of which lies within [`GROOVE_REACH`] of that box, nor one
/// reaching the plate's far end ([`far_margin`]), which [`read_plate`] passes over the same.
fn plate_distances(
    other: &Body,
    adjacency: &[(Vec<u32>, Vec<Vec3>)],
    picked: &[Vec<Vec3>],
    sides: &[usize],
    middles: &[Vec3],
) -> (Vec<Vec<([f64; 3], f64)>>, f64) {
    let every: Vec<Vec3> = picked.iter().flatten().chain(middles).copied().collect();
    let with = |asked: &[bool], read: Vec<f64>| -> Vec<Vec<([f64; 3], f64)>> {
        let mut read = read.into_iter();
        let mut next = |asked: bool| if asked { read.next().unwrap_or(f64::INFINITY) } else { f64::INFINITY };
        picked.iter().zip(asked).map(|(pts, &asked)| pts.iter().map(|v| ([v.x, v.y, v.z], next(asked))).collect()).collect()
    };
    let bounds = other.exact_bounds().ok().filter(|_| every.len() > MEASURED_ALL);
    let Some(bounds) = bounds else {
        let read = distances(other, &every);
        let far = read.iter().copied().filter(|d| d.is_finite()).fold(0.0, f64::max);
        return (with(&vec![true; picked.len()], read), far);
    };
    let far = farthest_distance(other, &every);
    // each face's nearest and farthest point from the other plate's box: no farther than from it
    let mut reach: std::collections::BTreeMap<u32, (f64, f64)> = std::collections::BTreeMap::new();
    for ((fs, _), pts) in adjacency.iter().zip(picked) {
        for d in pts.iter().map(|&p| bounds.distance_to(p)) {
            for &f in fs {
                let (lo, hi) = reach.entry(f).or_insert((f64::INFINITY, f64::NEG_INFINITY));
                (*lo, *hi) = (lo.min(d), hi.max(d));
            }
        }
    }
    let may_be = |f: &u32| !sides.contains(&(*f as usize)) && reach.get(f).is_some_and(|&(lo, hi)| lo <= GROOVE_REACH && hi < far - far_margin(far));
    let asked: Vec<bool> = adjacency.iter().map(|(fs, _)| fs.iter().any(may_be)).collect();
    let points: Vec<Vec3> = picked.iter().zip(&asked).filter(|(_, asked)| **asked).flat_map(|(pts, _)| pts.iter().copied()).collect();
    (with(&asked, distances(other, &points)), far)
}

/// How near its far end (`far` from the other plate) a plate's face reaches to be no groove face.
fn far_margin(far: f64) -> f64 {
    (0.02 * far).max(0.5)
}

/// How far apart the parts `pair` are where a walk from each corner of the first ends that goes to
/// the nearest point of the one part and of the other in turn: never less than they are, and as far
/// as they are between bars. It stops at `enough`. Slow, for parts about to be refused.
/// shortcut: from the ends of the first part's edges, the nearest of them alone; walk from more if
/// a part with hollows is ever refused with too large a gap.
fn walked_apart(pair: [&Body; 2], enough: f64) -> f64 {
    let ends: Vec<Vec3> = pair[0].edge_faces_and_points().iter().flat_map(|(_, pts)| pts.first().copied()).collect();
    let nearest = ends.iter().zip(distances(pair[1], &ends)).min_by(|x, y| x.1.total_cmp(&y.1));
    let Some((from, mut gap)) = nearest.map(|(p, d)| ([p.x, p.y, p.z], d)) else { return f64::INFINITY };
    let mut at = from;
    for step in 0..200 {
        let Some((d, to)) = nearest_point(pair[(step + 1) % 2], at) else { break };
        let closer = gap - d;
        (gap, at) = (gap.min(d), to);
        if gap <= enough || (step > 1 && closer.abs() < 1e-6) {
            break;
        }
    }
    gap
}

/// A plate's thickness: straight through it from its largest face. `None` where it cannot be
/// read (a mesh, a face with no point found).
fn plate_thickness(body: &Body) -> Option<f64> {
    const OFF: f64 = 0.05;
    let f = *two_largest(body).first()?;
    let (sum, n) = body
        .edge_faces_and_points()
        .iter()
        .filter(|(fs, _)| fs.iter().any(|&g| g as usize == f))
        .flat_map(|(_, pts)| pts.iter())
        .fold(([0.0; 3], 0usize), |(s, n), v| ([s[0] + v.x, s[1] + v.y, s[2] + v.z], n + 1));
    if n == 0 {
        return None;
    }
    let (p, normal) = on_face(body, f, sum.map(|c| c / n as f64), GROOVE_REACH)?;
    let inside = vsub(p, vscale(normal, OFF));
    let hits = body.face_hits_by_ray(inside, vscale(normal, -1.0)).ok()?;
    let through = hits.iter().map(|hit| hit.distance).filter(|d| *d > 1e-6).min_by(f64::total_cmp);
    // (to a millionth: the standards part their rows at 3 mm, which a ray may read a rounding over)
    through.map(|d| ((d + OFF) * 1e6).round() / 1e6)
}

/// The first face picked with its point, as the point on that face and the face's normal there.
fn looked_from(picks: &[Picked], parts: &[(&str, &Body)]) -> Option<([f64; 3], [f64; 3])> {
    let p = picks.iter().find(|p| !p.edge && p.at.is_some())?;
    on_face(parts.get(p.part)?.1, p.index, p.at?, 0.1)
}

/// Whether a face with normal `n` at its point `v` looks at `body` across a gap: the way to the
/// body's nearest point runs out of the face.
fn looks_at(body: &Body, v: [f64; 3], n: [f64; 3]) -> bool {
    // (the nearest point of the face as trimmed: across a 90° V it is the other plate's root edge,
    // where a drop onto its face found nothing and a strip under the root was taken for the plate)
    nearest_point(body, v).is_some_and(|(d, w)| d > TOUCH && vunit(vsub(w, v)).is_some_and(|dir| dot(n, dir) > 0.05))
}

/// Whether `body` lies against `other`: one of its corners is on it.
fn lies_against(body: &Body, other: &Body) -> bool {
    // the corners near the other body's box, then all of them in one kernel pass (a distance a
    // corner was most of a backing strip's search)
    let near: Vec<Vec3> =
        body.edge_faces_and_points().iter().flat_map(|(_, pts)| pts.iter().copied()).filter(|v| !box_beyond(other, [v.x, v.y, v.z], TOUCH)).collect();
    !near.is_empty() && other.nearest_distances(&near).iter().any(|&d| d <= TOUCH)
}

/// Whether `body` reaches into any of `parts`: the kernel's common part of the two, for the parts
/// whose boxes overlap its box past [`TOUCH`] (a part only touching it does not count).
fn lies_in_any<'a>(body: &Body, parts: impl Iterator<Item = &'a Body>) -> Result<bool> {
    let bounds = |b: &Body| b.exact_bounds().ok().map(|x| ([x.min.x, x.min.y, x.min.z], [x.max.x, x.max.y, x.max.z]));
    let Some((lo, hi)) = bounds(body) else { return Ok(false) };
    for part in parts {
        let Some((a, b)) = bounds(part) else { continue };
        if (0..3).all(|k| a[k] < hi[k] - TOUCH && b[k] > lo[k] + TOUCH) && solidcraft_kernel::boolean(body, part, BoolOp::Intersect)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// How far `p` is from `body`.
fn distance(body: &Body, p: [f64; 3]) -> f64 {
    body.nearest_face(p.into()).map_or(f64::INFINITY, |(d, _)| d)
}

/// [`distance`] for a test against `reach`: infinite, without measuring, where the body's box
/// lies farther from `p` than `reach` (each part of a large model asked for its exact distance
/// was most of an edge pick's time).
fn distance_within(body: &Body, p: [f64; 3], reach: f64) -> f64 {
    if box_beyond(body, p, reach) {
        return f64::INFINITY;
    }
    distance(body, p)
}

/// The least [`distance_within`] of `points` from `body`, the points within its box's reach
/// asked in one kernel pass ([`Body::nearest_distances`]); infinite where none is.
fn least_within(body: &Body, points: &[[f64; 3]], reach: f64) -> f64 {
    let near: Vec<Vec3> = points.iter().filter(|&&q| !box_beyond(body, q, reach)).map(|&q| Vec3::from(q)).collect();
    if near.is_empty() {
        return f64::INFINITY;
    }
    body.nearest_distances(&near).into_iter().fold(f64::INFINITY, f64::min)
}

/// Whether the box of `body` lies farther than `reach` from `p` along some axis, so the body
/// itself does too: a part no exact distance need be asked of.
fn box_beyond(body: &Body, p: [f64; 3], reach: f64) -> bool {
    body.exact_bounds().is_ok_and(|b| !near_box([b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z], p, reach))
}

/// Whether the boxes of `a` and `b` lie farther than `reach` apart along some axis, so the bodies
/// themselves do too.
fn boxes_beyond(a: &Body, b: &Body, reach: f64) -> bool {
    let (Ok(a), Ok(b)) = (a.exact_bounds(), b.exact_bounds()) else { return false };
    let [a_lo, a_hi, b_lo, b_hi]: [[f64; 3]; 4] = [a.min, a.max, b.min, b.max].map(Into::into);
    (0..3).any(|k| a_lo[k] - b_hi[k] > reach || b_lo[k] - a_hi[k] > reach)
}

/// The mean distance of `points` from `body`; infinite for none.
fn mean_distance(body: &Body, points: impl Iterator<Item = [f64; 3]>) -> f64 {
    // [`distance`] of each, in one kernel pass (a call a point was most of a butt plate's read)
    let points: Vec<Vec3> = points.map(Vec3::from).collect();
    if points.is_empty() {
        return f64::INFINITY;
    }
    distances(body, &points).iter().sum::<f64>() / points.len() as f64
}

/// The faces of a part with round walls, as [`round_nearest`] measures to them.
struct RoundFaces {
    /// Each face turned a whole turn about an axis of its own (a cylinder or cone between two
    /// rims, a disc, a flat ring): measured in closed form.
    turned: Vec<(usize, TurnedWall)>,
    /// Every other face: its box, and the round holes of a flat one.
    others: Vec<(cad_geom::Aabb3, Vec<Rim>)>,
}

/// How near two rims' circles are taken as one, and as about one axis (mm).
const SAME_RIM: f64 = 1e-5;

/// The [`RoundFaces`] of `body`; `None` for a part with no cylinder or cone running all the way
/// round, which the kernel measures.
fn round_faces(body: &Body) -> Option<std::rc::Rc<RoundFaces>> {
    type Read = Option<std::rc::Rc<RoundFaces>>;
    // the last few parts read, held as [`read_plate`] holds its own
    thread_local!(static ROUND: std::cell::RefCell<Vec<(Body, Read)>> = const { std::cell::RefCell::new(Vec::new()) });
    if let Some(read) = ROUND.with_borrow(|kept| kept.iter().find(|(b, _)| b.same(body)).map(|r| r.1.clone())) {
        return read;
    }
    let read = round_faces_afresh(body).map(std::rc::Rc::new);
    ROUND.with_borrow_mut(|kept| {
        if kept.len() >= 2 * READS_KEPT {
            kept.remove(0);
        }
        kept.push((body.clone(), read.clone()));
    });
    read
}

/// [`round_faces`], read afresh: the faces' surfaces and their rims' circles off the record, one
/// kernel call for the boxes.
fn round_faces_afresh(body: &Body) -> Option<RoundFaces> {
    let _span = solidcraft_profile::span("weld", "round_faces");
    if body.is_mesh() {
        return None;
    }
    let wall = |f: usize| matches!(face_surface(body, f), Some(FaceSurface::Cylinder { .. } | FaceSurface::Cone { .. }));
    let walls: Vec<bool> = (0..body.face_count()).map(wall).collect();
    if !walls.contains(&true) {
        return None;
    }
    let edges = body.edge_faces_and_points();
    // each face's rims (a round wall's seam, a line with that one face on both sides, is none);
    // `None` for one that is no circle
    let mut rims: Vec<Vec<(usize, Option<Rim>)>> = vec![Vec::new(); walls.len()];
    let seam = |e: usize, fs: &[u32]| {
        matches!(fs, [f] if walls.get(*f as usize) == Some(&true)) && body.edge_curve(e).is_some_and(|c| matches!(c.kind(), EdgeCurveKind::Line))
    };
    for (e, (fs, _)) in edges.iter().enumerate().filter(|(e, (fs, _))| !seam(*e, fs)) {
        let rim = solidcraft_kernel::edge_circle(body, e).map(|c| Rim {
            center: c.center.into(),
            axis: c.axis.vec().into(),
            radius: c.radius,
            angle: c.angle,
        });
        for &f in fs {
            if let Some(of) = rims.get_mut(f as usize) {
                of.push((e, rim));
            }
        }
    }
    let boxes = body.face_boxes()?;
    let (mut turned, mut others, mut round) = (Vec::new(), Vec::new(), false);
    for (f, (of, bounds)) in rims.iter().zip(boxes).enumerate() {
        let flat = body.planar_face(f).is_some();
        let wall = walls.get(f) == Some(&true);
        let all: Option<Vec<Rim>> = of.iter().map(|(_, r)| *r).collect();
        let all = all.filter(|_| flat || wall);
        if let Some(face) = all.and_then(|all| TurnedWall::between(&circles(&all, SAME_RIM), flat, SAME_RIM)) {
            round |= wall;
            turned.push((f, face));
            continue;
        }
        let mut holes = if flat { circles(&of.iter().filter_map(|(_, r)| *r).collect::<Vec<_>>(), SAME_RIM) } else { Vec::new() };
        if !holes.is_empty() {
            let points: Vec<[f64; 3]> = of.iter().filter_map(|(e, _)| edges.get(*e)).flat_map(|(_, pts)| pts.iter().map(|&p| p.into())).collect();
            holes.retain(|r| r.is_whole() && r.is_hole(&points, SAME_RIM));
        }
        others.push((bounds, holes));
    }
    round.then_some(RoundFaces { turned, others })
}

/// How far `p` is from `body`, the face nearest it and that face's point nearest `p` (none where a
/// whole ring is as near), in closed form: `None` where a face that is not turned about an axis may
/// be nearer, for the kernel to measure.
fn round_nearest(body: &Body, p: [f64; 3]) -> Option<(f64, usize, Option<[f64; 3]>)> {
    // a tie on a shared rim goes to the first face
    const TIE: f64 = 1e-9;
    if !p.iter().all(|c| c.is_finite()) {
        return None;
    }
    let faces = round_faces(body)?;
    let mut best: Option<(f64, usize, Option<[f64; 3]>)> = None;
    for (f, face) in &faces.turned {
        let (d, at) = face.nearest(p);
        if best.is_none_or(|b| d < b.0 - TIE) {
            best = Some((d, *f, at));
        }
    }
    let best = best?;
    let clear = |(bounds, holes): &(cad_geom::Aabb3, Vec<Rim>)| {
        bounds.distance_to(p.into()) >= best.0 || holes.iter().filter_map(|h| h.across_hole(p)).any(|d| d >= best.0 - TIE)
    };
    faces.others.iter().all(clear).then_some(best)
}

/// [`Body::nearest_distances`], the points nearest a face turned about an axis measured in closed
/// form ([`round_nearest`]) and the others in the kernel's one pass: round a disc in a hole each
/// point was a search of every ring face, whose boxes all hold it.
fn distances(body: &Body, points: &[Vec3]) -> Vec<f64> {
    let known: Vec<Option<f64>> = points.iter().map(|&p| round_nearest(body, p.into()).map(|(d, ..)| d)).collect();
    let open: Vec<Vec3> = points.iter().zip(&known).filter(|(_, d)| d.is_none()).map(|(p, _)| *p).collect();
    let mut rest = if open.is_empty() { Vec::new() } else { body.nearest_distances(&open) }.into_iter();
    known.into_iter().map(|d| d.or_else(|| rest.next()).unwrap_or(f64::INFINITY)).collect()
}

/// [`Body::nearest_face`], in closed form where [`round_nearest`] has it.
fn nearest_face_of(body: &Body, p: [f64; 3]) -> Option<(f64, usize)> {
    round_nearest(body, p).map(|(d, f, _)| (d, f)).or_else(|| body.nearest_face(p.into()))
}

/// [`nearest_face_of`]'s distance for a test against `reach`: infinite where the body's box lies
/// farther off ([`distance_within`]).
fn nearest_within(body: &Body, p: [f64; 3], reach: f64) -> f64 {
    if box_beyond(body, p, reach) { f64::INFINITY } else { nearest_face_of(body, p).map_or(f64::INFINITY, |(d, _)| d) }
}

/// The point of `body` nearest `p` and how far it is, on the face as it is trimmed: a rim's where
/// that is nearest, which a drop onto the face's surface ([`on_face`]) misses.
fn nearest_point(body: &Body, p: [f64; 3]) -> Option<(f64, [f64; 3])> {
    if let Some((d, _, Some(at))) = round_nearest(body, p) {
        return Some((d, at));
    }
    let (_, f) = nearest_face_of(body, p)?;
    let near = body.closest_to_point(&[f], &[], p).ok().flatten()?;
    Some((near.distance, near.to))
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
        Some(p) if p.starts_with('2') || p.starts_with("41") => Ok(Heat::Resistance),
        Some(p) if ["43", "51", "52"].iter().any(|beam| p.starts_with(beam)) => Ok(Heat::Fusion(FusionShape::Tapered)),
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
    let _span = solidcraft_profile::span("weld", "spot_stack");
    let mut order: Vec<usize> = named_sheets.iter().copied().filter(|&i| i != top).collect();
    if order.is_empty() {
        let out = parts[top].1.face_normal_at(face, at.into())?.ok_or(WeldBuildRefusal::Picks("the spot's place is not on the face picked"))?;
        let inward = [-out.x, -out.y, -out.z];
        let mut hits: Vec<(f64, usize)> = Vec::new();
        for i in (0..parts.len()).filter(|&i| i != top) {
            // a part the kernel casts no ray through (a mesh body) is no sheet of the stack
            let Ok(found) = parts[i].1.face_hits_by_ray(at, inward) else { continue };
            let near = found.into_iter().map(|h| h.distance).min_by(f64::total_cmp);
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

/// Where the line from `at` on face `face` of `top` into the stack first meets each other part,
/// however far down, the nearest part first.
fn met_under(top: usize, face: usize, at: [f64; 3], parts: &[(&str, &Body)]) -> Result<Vec<(solidcraft_kernel::api::FaceHit, usize)>> {
    let out = parts[top].1.face_normal_at(face, at.into())?.ok_or(WeldBuildRefusal::Picks("the spot's place is not on the face picked"))?;
    let inward = [-out.x, -out.y, -out.z];
    let mut met: Vec<_> = (0..parts.len())
        .filter(|&i| i != top)
        .filter_map(|i| {
            // a part the kernel casts no ray through (a mesh body) is no sheet of the stack
            let hits = parts[i].1.face_hits_by_ray(at, inward).ok()?;
            hits.into_iter().min_by(|x, y| x.distance.total_cmp(&y.distance)).map(|h| (h, i))
        })
        .collect();
    met.sort_by(|x, y| x.0.distance.total_cmp(&y.0.distance));
    Ok(met)
}
/// `resolve` on the sheets of a spot at `at` on face `face` of `top` ([`spot_stack`]), and the
/// parts they are, `top` first; on sheets found (not picked), the nearest one only when the stack
/// does not take it. `under`: that stack, as [`sheets_under`] found it.
fn on_stack<T>(
    under: &Result<Vec<usize>>,
    picked_below: bool,
    parts: &[(&str, &Body)],
    resolve: impl Fn(&[&Body]) -> Result<T>,
) -> Result<(T, Vec<usize>)> {
    let order = under.as_ref().map_err(Clone::clone)?;
    if order.len() < 2 {
        return Err(WeldBuildRefusal::Picks("no sheet found under the spot: pick a face of the sheet below too"));
    }
    let sheets: Vec<&Body> = order.iter().map(|&i| parts[i].1).collect();
    match resolve(&sheets) {
        Ok(t) => Ok((t, order.clone())),
        Err(_) if !picked_below && sheets.len() > 2 => Ok((resolve(&sheets[..2])?, order[..2].to_vec())),
        Err(e) => Err(e),
    }
}

/// [`spot_stack`] under a spot of weld `s`, and where nothing lies within its reach the part nearer the
/// sheet than the sheet is thick, as a seam finds it ([`past_reach`]): a sheet over [`STACK_REACH`]
/// thick has the one it touches past that reach.
fn sheets_under(s: &WeldSettings, top: usize, face: usize, named_sheets: &[usize], at: [f64; 3], parts: &[(&str, &Body)]) -> Result<Vec<usize>> {
    let mut order = spot_stack(top, face, named_sheets, at, parts)?;
    if order.len() < 2
        && let Some(Ok(under)) = past_reach(s, parts, &Picked { part: top, index: face, at: Some(at), edge: false }, at)
    {
        order.push(under);
    }
    Ok(order)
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
    let _span = solidcraft_profile::span("weld", "resistance_spot_site");
    match spot_site_as_found(sheets, 0, face, at, d) {
        Ok(found) if found.notices.iter().any(|n| matches!(n, SpotNotice::Gap { .. } | SpotNotice::Overlap { .. })) => Ok(SpotOn::Found(found)),
        // touching, square or tilted: built on the faces exactly, on this site (the curved one reads
        // the same line through the same flat faces, and proves what flat faces need no proof of)
        Ok(SpotFound { site, notices, .. }) => Ok(SpotOn::Exact { site, notices }),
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

/// A spot weld's picks in `point`, the top sheet (its index in `parts`), and its spots' places on
/// it: each face and point (points picked, vertices or sketch points, replace the clicks).
fn spot_places(s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<(Vec<Picked>, usize, Vec<(usize, [f64; 3])>)> {
    let points = picked(s, "point", parts)?;
    if points.iter().any(|p| p.edge) {
        return Err(WeldBuildRefusal::Picks("a spot is picked on a face or at a point, not on an edge"));
    }
    let fixed = fixed(s, "point");
    // the top sheet: the first part picked, else the part the first point lies on
    let top = match (points.first(), fixed.first()) {
        (Some(p), _) => p.part,
        (None, Some(&q)) => (0..parts.len())
            .find(|&i| distance_within(parts[i].1, q, TOUCH) <= TOUCH)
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
    Ok((points, top, places))
}

fn spot(s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
    let _span = solidcraft_profile::span("weld", "spot");
    let _repeats = crate::weld_repeat::Repeats::start();
    let (points, top, places) = spot_places(s, parts)?;
    let area = picked(s, "area", parts)?;
    let body = parts[top].1;
    // the spots numbered in the order placed; the ones left out are not built (pg2-4)
    let skipped = left_out(s);
    let told = instances_told(&places.iter().map(|&(_, at)| [at, at]).collect::<Vec<_>>(), &skipped);
    let places: Vec<(usize, [f64; 3])> = places.into_iter().zip(1u32..).filter(|(_, n)| !skipped.contains(n)).map(|(p, _)| p).collect();
    if places.is_empty() && told.is_some() {
        return Err(WeldBuildRefusal::Picks("every spot is left out: untick one in Instances to skip"));
    }
    let named_sheets = named(&[&points, &area]);
    let picked_below = named_sheets.iter().any(|&i| i != top);
    let d = size(s, "d")?;
    // a spot presses sheets: a round bar or wire has none (guide SP31); a projection weld of
    // crossed wires is its own process, left to the projection builder
    if !matches!(heat(s)?, Heat::Projection)
        && let Some(radius) = places.iter().find_map(|&(face, at)| round_bar(body, face, at))
    {
        return Err(SpotRefusal::RoundBar { radius }.into());
    }
    let mut built = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
    // where no weld through a stack can be built (one sheet alone, a curved sheet the stack does
    // not take), the spot is its mark on the sheet: a disc of its diameter
    let no_sheet = |under: &Result<Vec<usize>>| under.as_ref().map_or(true, |sheets| sheets.len() < 2);
    let mark_only = |face: usize, under: &Result<Vec<usize>>| body.planar_face(face).is_none() || no_sheet(under);
    // the marks of spots with no sheet under them, which join nothing
    let mut alone = 0;
    match heat(s)? {
        Heat::Resistance => {
            for &(face, at) in &places {
                // as found (W24) on flat sheets, else on curved ones; on sheets found (not picked),
                // one apart past the second is not of the stack
                let under = sheets_under(s, top, face, &named_sheets, at, parts);
                let found = on_stack(&under, picked_below, parts, |sheets| {
                    let on = resistance_spot_site(sheets, face, at, d)?;
                    match &on {
                        SpotOn::Found(found) if !picked_below && apart_past_second(&found.notices) => {
                            Err(WeldBuildRefusal::Picks("a sheet found under the spot lies apart from the stack"))
                        }
                        _ => Ok(on),
                    }
                });
                let (on, order) = match found {
                    Ok(found) => found,
                    Err(_) if mark_only(face, &under) => {
                        built.bodies.push(spot_mark(body, face, at, d)?);
                        alone += usize::from(no_sheet(&under));
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                let sheets: Vec<&Body> = order.iter().map(|&i| parts[i].1).collect();
                match on {
                    SpotOn::Exact { site, notices } => {
                        let style = spot_look(s).style().within(d, site.room);
                        match spot_weld_on(&sheets, &site, d, style) {
                            Ok(spots) => built.bodies.extend(spots.into_iter().map(|x| x.body)),
                            Err(_) if mark_only(face, &under) => built.bodies.push(spot_mark(body, face, at, d)?),
                            Err(e) => return Err(e.into()),
                        }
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
                let under = sheets_under(s, top, face, &named_sheets, at, parts);
                let (site, order) = match on_stack(&under, picked_below, parts, |sheets| Ok(spot_site(sheets, 0, face, at, d)?)) {
                    Ok(found) => found,
                    Err(_) if mark_only(face, &under) => {
                        built.bodies.push(spot_mark(body, face, at, d)?);
                        alone += usize::from(no_sheet(&under));
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                let sheets: Vec<&Body> = order.iter().map(|&i| parts[i].1).collect();
                let thicknesses = site.sheets.iter().map(|x| x.thickness).collect();
                let weld = FusionWeld { start: site.at, path: Vec::new(), normal: site.normal, thicknesses, width: d, shape, depth: FUSION_DEPTH };
                let f = fusion_weld(&weld)?;
                built.bodies.extend(f.pieces.into_iter().map(|x| x.body));
                built.bodies.extend(mark_below(body, face, at, &sheets, d));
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
            let mut order = sheets_under(s, top, face, &named_sheets, first, parts)?;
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
            let sheets: Vec<&Body> = order.iter().map(|&i| parts[i].1).collect();
            built.bodies.extend(places.iter().filter_map(|&(_, at)| mark_below(body, face, at, &sheets, d)));
        }
    }
    if built.bodies.is_empty() {
        return Err(WeldBuildRefusal::Picks("a spot weld needs a place on the top sheet in `point`"));
    }
    if alone > 0 {
        built.notices.push(WeldNotice::SpotJoinsNothing { count: alone });
    }
    built.notices.extend(told);
    Ok(built)
}

/// The spots the spot weld `now` adds to `before`, as a weld of those spots alone, where its beads
/// added to `before`'s are `now`'s (weld playground: each click on a sheet built every spot
/// again): the same weld but for more places clicked on the same top sheet after the ones it had,
/// each spot built on its own (resistance or fusion, not a projection weld's one stack, no point
/// fixed by a sketch, one side). `None` otherwise.
pub fn spots_added(before: &WeldSettings, now: &WeldSettings) -> Option<WeldSettings> {
    if now.weld_type != "spot" || !matches!(heat(now), Ok(Heat::Resistance | Heat::Fusion(_))) || now.sides_apart().is_some() {
        return None;
    }
    // spots left out are numbered over the whole weld (pg2-4): built again with all of them
    if !left_out(now).is_empty() {
        return None;
    }
    let (old, new) = (point_picks(before), point_picks(now));
    let top = old.first()?.body.as_ref()?;
    let added = new.strip_prefix(old).filter(|added| !added.is_empty())?;
    if new.iter().any(|p| p.point.is_some() || p.body.as_ref() != Some(top)) {
        return None;
    }
    let rest = |s: &WeldSettings| {
        let mut s = s.clone();
        s.picks.remove("point");
        s
    };
    if rest(before) != rest(now) {
        return None;
    }
    let mut alone = now.clone();
    alone.picks.insert("point".to_owned(), added.to_vec());
    Some(alone)
}

/// The `point` picks of `s`.
fn point_picks(s: &WeldSettings) -> &[WeldPick] {
    s.picks.get("point").map_or(&[][..], Vec::as_slice)
}

/// A spot's mark under two flat sheets lying one over the other, so the weld is seen from below
/// as well: a thin disc of diameter `d` on the lower sheet's far face, straight under `at` on face
/// `face` of the top sheet `top`. `None` for any other stack (more sheets, a face that is not
/// flat or not parallel to the top sheet's).
fn mark_below(top: &Body, face: usize, at: [f64; 3], sheets: &[&Body], d: f64) -> Option<Body> {
    let _span = solidcraft_profile::span("weld", "mark_below");
    let [_, lower] = sheets else { return None };
    let n = top.face_normal_at(face, at.into()).ok().flatten()?;
    let n = [n.x, n.y, n.z];
    let into = vscale(n, -1.0);
    let hits = lower.face_hits_by_ray(vadd(at, vscale(n, 0.01)), into).ok()?;
    let far = hits.iter().max_by(|x, y| x.distance.total_cmp(&y.distance))?;
    lower.planar_face(far.face)?;
    let (p, out) = on_face(lower, far.face, far.point, 0.05)?;
    if dot(out, into) < 0.999 {
        return None;
    }
    solidcraft_kernel::cylinder(p.into(), out.into(), d / 2.0, MARK_HEIGHT).ok()
}

/// A spot's mark on face `face` of `body` at `at`: a thin disc of diameter `d`.
fn spot_mark(body: &Body, face: usize, at: [f64; 3], d: f64) -> Result<Body> {
    let n = body.face_normal_at(face, at.into())?.ok_or(WeldBuildRefusal::Picks("the spot's place is not on the face picked"))?;
    Ok(solidcraft_kernel::cylinder(at.into(), n, d / 2.0, MARK_HEIGHT)?)
}

/// The radius of the round bar `body` is at `at` on its face `face`, where it is one and not a
/// sheet: the face is convex there and the line in along its normal runs at least the face's
/// radius of curvature before it leaves the part (a curved sheet is thin against its curve, a rod
/// or wire as thick as it is round). Exact: the face's own curvature and the kernel's ray.
fn round_bar(body: &Body, face: usize, at: [f64; 3]) -> Option<f64> {
    if body.planar_face(face).is_some() {
        return None;
    }
    let [k1, _] = body.face_principal_curvatures_at(face, at.into()).ok().flatten()?;
    if k1 <= 0.0 {
        return None;
    }
    let out = body.face_normal_at(face, at.into()).ok().flatten()?;
    let hits = body.face_hits_by_ray(at, [-out.x, -out.y, -out.z]).ok()?;
    let through = hits.iter().map(|h| h.distance).filter(|&d| d > TOUCH).fold(f64::INFINITY, f64::min);
    (through.is_finite() && through >= 1.0 / k1 - TOUCH).then_some(1.0 / k1)
}

/// A seam's straight path from one click on the top sheet's face (`click`), or from one of its
/// edges: through the click, along the nearest straight edge of the face and as long as it, kept
/// `inset` from its ends; an edge picked is moved `inset` onto the face. With a part standing
/// under the sheet (`web`: a stake weld), the path runs along the web's middle instead.
fn seam_path(body: &Body, face: usize, click: [f64; 3], from_edge: Option<usize>, web: Option<&Body>, inset: f64) -> Option<([f64; 3], [f64; 3])> {
    let _span = solidcraft_profile::span("weld", "seam_path");
    let n = body.face_normal_at(face, click.into()).ok().flatten()?;
    let n = [n.x, n.y, n.z];
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let along = |p: [f64; 3], d: [f64; 3], t: f64| [p[0] + d[0] * t, p[1] + d[1] * t, p[2] + d[2] * t];
    let unit = |v: [f64; 3]| {
        let len = dot(v, v).sqrt();
        (len > 1e-9).then(|| v.map(|c| c / len))
    };
    let adjacency = body.edge_faces_and_points();
    // the straight edges of the face: their two ends
    let ends = |e: usize| {
        let (faces, pts) = adjacency.get(e)?;
        let (a, b) = (pts.first()?, pts.last()?);
        faces.contains(&(face as u32)).then_some(([a.x, a.y, a.z], [b.x, b.y, b.z]))
    };
    // a part standing under the sheet: along its longest edge that runs level with the sheet,
    // through the middle of the part
    if let Some(web) = web {
        let pts: Vec<[f64; 3]> = web.edge_faces_and_points().into_iter().flat_map(|(_, pts)| pts.into_iter().map(|v| [v.x, v.y, v.z])).collect();
        let dir = web
            .edge_faces_and_points()
            .iter()
            .filter_map(|(_, pts)| {
                let (a, b) = (pts.first()?, pts.last()?);
                let v = [b.x - a.x, b.y - a.y, b.z - a.z];
                let len = dot(v, v).sqrt();
                (len > 1e-6 && (dot(v, n) / len).abs() < 0.01).then_some((len, v.map(|c| c / len)))
            })
            .max_by(|x, y| x.0.total_cmp(&y.0))
            .map(|(_, d)| d)?;
        let side = cross(n, dir);
        let spread = |d: [f64; 3]| {
            let (lo, hi) = pts.iter().map(|p| dot(sub(*p, click), d)).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), t| (lo.min(t), hi.max(t)));
            (lo, hi)
        };
        let ((u0, u1), (v0, v1), (h0, h1)) = (spread(dir), spread(side), spread(n));
        // standing (deeper than it is thick): a web; lying flat under the sheet it is a lap
        if h1 - h0 > v1 - v0 && u1 - u0 > 2.0 * inset {
            let mid = along(click, side, (v0 + v1) / 2.0);
            return Some((along(mid, dir, u0 + inset), along(mid, dir, u1 - inset)));
        }
    }
    let (a, b) = match from_edge {
        Some(e) => ends(e)?,
        None => (0..adjacency.len())
            .filter_map(ends)
            .filter(|(a, b)| unit(sub(*b, *a)).is_some())
            .min_by(|x, y| to_segment(click, [x.0, x.1]).total_cmp(&to_segment(click, [y.0, y.1])))?,
    };
    let dir = unit(sub(b, a))?;
    let length = dot(sub(b, a), dir);
    if length <= 2.0 * inset {
        return None;
    }
    // off the edge onto the face: through the click, or `inset` in from an edge picked
    let foot = along(a, dir, dot(sub(click, a), dir));
    let off = match from_edge {
        None => sub(click, foot),
        Some(_) => {
            // towards the middle of the face
            let all: Vec<[f64; 3]> = (0..adjacency.len()).filter_map(ends).flat_map(|(a, b)| [a, b]).collect();
            let k = all.len().max(1) as f64;
            let middle = all.iter().fold([0.0; 3], |s, p| [s[0] + p[0] / k, s[1] + p[1] / k, s[2] + p[2] / k]);
            let inward = sub(middle, along(a, dir, dot(sub(middle, a), dir)));
            unit(inward)?.map(|c| c * inset)
        }
    };
    let start = along(a, dir, inset);
    let end = along(a, dir, length - inset);
    Some(([start[0] + off[0], start[1] + off[1], start[2] + off[2]], [end[0] + off[0], end[1] + off[1], end[2] + off[2]]))
}

/// The corners of a seam's path on its sheet, as picked or worked out from one pick, and the picks
/// naming the other sheets.
fn seam_line(s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<(Vec<Picked>, Vec<Picked>)> {
    let all = picked(s, "line", parts)?;
    let mut area = picked(s, "area", parts)?;
    let w = size(s, "w")?;
    // the sheet the seam is on: the first face picked, else the largest flat face at the first
    // edge picked; picks on other parts name the sheets (or the web) under it
    let Some(lead) = all.first().copied() else {
        return Err(WeldBuildRefusal::Picks("a seam weld needs a click on the top sheet (or two for its start and end)"));
    };
    let sheet = parts[lead.part].1;
    let face = if lead.edge {
        let adjacency = sheet.edge_faces_and_points();
        let faces = adjacency.get(lead.index).map(|(fs, _)| fs.clone()).unwrap_or_default();
        faces
            .into_iter()
            .map(|f| f as usize)
            .filter(|&f| sheet.planar_face(f).is_some())
            .max_by(|x, y| sheet.face_area(*x).ok().flatten().unwrap_or(0.0).total_cmp(&sheet.face_area(*y).ok().flatten().unwrap_or(0.0)))
            .ok_or(WeldBuildRefusal::Picks("the edge picked for a seam weld is on no flat face"))?
    } else {
        lead.index
    };
    area.extend(all.iter().filter(|p| p.part != lead.part).copied());
    let own: Vec<Picked> = all.iter().filter(|p| p.part == lead.part && !p.edge && p.index == face).copied().collect();
    let line: Vec<Picked> = if own.len() >= 2 {
        own
    } else {
        // one click, or an edge: the path worked out from it
        let click = at(&lead)?;
        let _path_span = solidcraft_profile::span("weld", "seam_path_found");
        // the part under the click: the one picked, else the first the click's line into the stack meets
        let web = area
            .iter()
            .find(|p| p.part != lead.part)
            .map(|p| parts[p.part].1)
            .or_else(|| spot_stack(lead.part, face, &[], click, parts).ok().and_then(|under| under.get(1).map(|&i| parts[i].1)))
            // a click a little beside a part standing under the sheet: that part
            .or_else(|| web_under(parts, lead.part, face, click).and_then(|(o, _)| parts.get(o).map(|p| p.1)));
        let (from, to) = seam_path(sheet, face, click, lead.edge.then_some(lead.index), web, w)
            .ok_or(WeldBuildRefusal::Picks("no straight run found for the seam: click its start and its end on the top sheet"))?;
        vec![Picked { part: lead.part, index: face, at: Some(from), edge: false }, Picked { part: lead.part, index: face, at: Some(to), edge: false }]
    };
    Ok((line, area))
}

/// Where a seam weld runs, for its symbol and its texture: the corners of its path on the sheet it
/// is picked on, a straight one cut to its From/To, and the way out of that sheet. None where its
/// picks give no path.
pub fn seam_run(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<(Vec<[f64; 3]>, [f64; 3])> {
    let (line, _) = seam_line(s, parts).ok()?;
    let first = line.first()?;
    let mut path = line.iter().map(|p| at(p).ok()).collect::<Option<Vec<_>>>()?;
    let up = parts.get(first.part)?.1.face_normal_at(first.index, (*path.first()?).into()).ok().flatten()?;
    if let [start, end] = path[..]
        && let Ok(Some(extent)) = extent_on(s, parts, &[first.part], [start, end])
    {
        let along = vsub(end, start);
        path = extent.hull().map(|t| vadd(start, vscale(along, t))).to_vec();
    }
    Some((path, [up.x, up.y, up.z]))
}

/// A seam weld, and the start its From/To chose afresh.
fn seam(s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<(BuiltWeld, Option<WeldPick>)> {
    let _span = solidcraft_profile::span("weld", "seam");
    let (line, area) = seam_line(s, parts)?;
    let [first, rest @ ..] = &line[..] else {
        return Err(WeldBuildRefusal::Picks("a seam weld needs a click on the top sheet (or two for its start and end)"));
    };
    let start = at(first)?;
    let path = rest.iter().map(|p| Ok(SeamPiece::Line { to: at(p)? })).collect::<Result<Vec<_>>>()?;
    seam_on(s, parts, &line, &area, start, path)
}

/// A seam weld along a sketch's curves on the top sheet (SE16, AlexanderMech 18 Dec): `segs`, a
/// floating weld's path as the model reads it, laid on the flat face of a part it lies on, the
/// parts picked first, then any. The sheets under it are the ones picked on other parts, else
/// those the path's start lies over. Lines and arcs only.
///
/// # Errors
/// [`WeldBuildRefusal::Picks`] where no flat face of a part carries the path's start, or the path
/// is empty or has a spline; the seam's own refusals.
pub fn seam_along(s: &WeldSettings, parts: &[(&str, &Body)], segs: &[PathSeg]) -> Result<BuiltWeld> {
    let _span = solidcraft_profile::span("weld", "seam_along");
    let Some(first) = segs.first() else { return Err(WeldBuildRefusal::Picks("a seam weld along a sketch needs a curve")) };
    let start = first.start();
    let start = [start.x, start.y, start.z];
    let mut all = picked(s, "line", parts)?;
    all.extend(picked(s, "area", parts)?);
    // the parts picked first: their flat face the path's start lies on (a sketch drawn on it)
    let reach = 0.01;
    let mut order: Vec<usize> = all.iter().map(|p| p.part).collect();
    order.extend(0..parts.len());
    order.dedup();
    let (top, face) = order
        .into_iter()
        .find_map(|k| {
            let body = parts.get(k)?.1;
            let f = body.face_within(start.into(), reach).ok().flatten()?;
            body.planar_face(f).map(|_| (k, f))
        })
        .ok_or(WeldBuildRefusal::Picks("the sketch curve lies on no flat face of a part: draw it on the top sheet's face"))?;
    // into the stack: the face's outward normal turned round
    let out = parts[top].1.face_normal_at(face, start.into())?.ok_or(WeldBuildRefusal::Picks("the sketch curve lies on no flat face of a part"))?;
    let into = [-out.x, -out.y, -out.z];
    let mut path = Vec::with_capacity(segs.len());
    for seg in segs {
        match *seg {
            PathSeg::Line { b, .. } => path.push(SeamPiece::Line { to: [b.x, b.y, b.z] }),
            PathSeg::Arc { a, center, axis, angle } => {
                let (a, center, axis): ([f64; 3], [f64; 3], [f64; 3]) = (a.into(), center.into(), axis.into());
                // a turn about the stack's normal; an arc of half a turn or more in two
                let turn = if angle * dot(axis, into) > 0.0 { Turn::Left } else { Turn::Right };
                let halves = if angle.abs() >= std::f64::consts::PI { 2 } else { 1 };
                let k = vscale(axis, 1.0 / dot(axis, axis).sqrt());
                for i in 1..=halves {
                    // `a` turned about the unit axis `k` through `center` (Rodrigues)
                    let (sin, cos) = cad_geom::det::DetMath::det_sin_cos(angle * f64::from(i) / f64::from(halves));
                    let v = vsub(a, center);
                    let to = vadd(center, vadd(vadd(vscale(v, cos), vscale(cross(k, v), sin)), vscale(k, dot(k, v) * (1.0 - cos))));
                    path.push(SeamPiece::Arc { center, to, turn });
                }
            }
            _ => return Err(WeldBuildRefusal::Picks("a seam weld follows a sketch's lines and arcs only for now: this path has a spline")),
        }
    }
    let line: Vec<Picked> =
        std::iter::once(start).chain(path.iter().map(SeamPiece::to)).map(|p| Picked { part: top, index: face, at: Some(p), edge: false }).collect();
    let area: Vec<Picked> = all.into_iter().filter(|p| p.part != top).collect();
    // a path that turns: laid whole, and cut to its From/To and lengths along it (W126)
    if !matches!(segs, [PathSeg::Line { .. }]) {
        let (built, _) = seam_on(&lengths::whole_of(s), parts, &line, &area, start, path)?;
        return Ok(lengths::along_curves(s, parts, built, segs));
    }
    seam_on(s, parts, &line, &area, start, path).map(|(built, _)| built)
}

/// The part under a seam from `start` on the face `top` picked, where none lies within
/// [`STACK_REACH`] of that face (W98): one of the stack where it is nearer the sheet than the sheet
/// is thick, else the refusal naming how far under the sheet it is. Looked for under the start, then
/// under the click: a path worked out from one click may start beside the web clicked over. `None`
/// where nothing lies under either.
fn past_reach(s: &WeldSettings, parts: &[(&str, &Body)], top: &Picked, start: [f64; 3]) -> Option<Result<usize>> {
    let sheet = parts.get(top.part)?.1;
    let line = picked(s, "line", parts).ok()?;
    let click = line.first().filter(|p| !p.edge && p.part == top.part && p.index == top.index).and_then(|p| p.at);
    let (hit, under, t) = std::iter::once(start).chain(click).find_map(|at| {
        let (hit, under) = met_under(top.part, top.index, at, parts).ok()?.into_iter().next().filter(|(h, _)| h.distance > STACK_REACH)?;
        let out = sheet.face_normal_at(top.index, at.into()).ok().flatten()?;
        let through = sheet.face_hits_by_ray(at, [-out.x, -out.y, -out.z]).ok()?;
        let t = through.iter().map(|h| h.distance).filter(|&d| d > TOUCH).min_by(f64::total_cmp)?;
        Some((hit, under, t))
    })?;
    let (part, gap) = (parts.get(under)?.1, hit.distance - t);
    Some(if gap < t {
        Ok(under)
    } else if two_largest(part).contains(&hit.face) {
        // a sheet lying flat under it, as a fusion seam on picked sheets says it
        let apart = SeamRefusal::AtJoint { joint: 0, why: SpotRefusal::SheetsApart { sheet: 1, gap } };
        Err(WeldBuildRefusal::from(apart))
    } else {
        Err(StakeRefusal::WebApart { gap, reach: t }.into())
    })
}
/// [`seam`] once its path is known: from `start` along `path` on the sheet and face of `line`'s
/// first pick, the other sheets named by `line` and `area`.
fn seam_on(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    line: &[Picked],
    area: &[Picked],
    mut start: [f64; 3],
    mut path: Vec<SeamPiece>,
) -> Result<(BuiltWeld, Option<WeldPick>)> {
    let Some(first) = line.first() else {
        return Err(WeldBuildRefusal::Picks("a seam weld needs a click on the top sheet (or two for its start and end)"));
    };
    // From/To on a straight seam: its path cut to it; intermittent lengths: each a seam of its own
    // with both its ends (shortcut: one straight piece only; a seam through several points builds
    // whole until From/To runs over corners)
    let mut told = Vec::new();
    let mut chosen = None;
    // the lengths within the path cut to the first and last, as fractions of it
    let mut lengths: Option<Vec<[f64; 2]>> = None;
    match path[..] {
        [SeamPiece::Line { to }] => {
            told.push(WeldNotice::PathLength { length: run_length([start, to]) });
            if let Some(extent) = extent_on(s, parts, &[first.part], [start, to])? {
                let d = vsub(to, start);
                let [from, end] = extent.hull();
                path = vec![SeamPiece::Line { to: vadd(start, vscale(d, end)) }];
                start = vadd(start, vscale(d, from));
                if extent.spans.len() > 1 {
                    lengths = Some(extent.spans.iter().map(|&[a, b]| [(a - from) / (end - from), (b - from) / (end - from)]).collect());
                }
                told.extend(extent.notices);
                chosen = extent.start;
            }
        }
        _ => row_not_shown(s, &mut told),
    }
    let (mut order, mut sheets) = stack(line, area, parts);
    let mut picked_sheet = place(&order, first.part);
    // the top sheet alone picked: the sheets (or the web) under the path's start, as for a spot
    if sheets.len() < 2 {
        order = spot_stack(first.part, first.index, &[], start, parts)?;
        sheets = order.iter().map(|&i| parts[i].1).collect();
        picked_sheet = 0;
    }
    let w = size(s, "w")?;
    // no sheet lapped under the path, a web standing under the skin instead: a stake weld into
    // it, whatever the process chosen (`None` where the two parts are no skin on a web)
    let stake = |shape: FusionShape, start: [f64; 3], path: &[SeamPiece]| -> Option<Result<BuiltWeld>> {
        let [one, other] = sheets[..] else { return None };
        let (skin, web) = if picked_sheet == 0 { (one, other) } else { (other, one) };
        let site = match stake_site(skin, first.index, web, start, path, w, StakeTolerances::DEFAULT) {
            Ok(site) => site,
            // a web standing under the skin (a box's wall under its lid, WS6): the stake's refusal
            // is the true reason, not the lapped seam's ("face 42 under the spot is not flat")
            Err(e) if at(first).ok().and_then(|q| web_under(parts, first.part, first.index, q)).is_some_and(|(o, _)| parts[o].1.same(web)) => {
                return Some(Err(e.into()));
            }
            Err(_) => return None,
        };
        // the depth into the web as set (s), else the skin's thickness (Q145)
        let depth = s.size.get("s").copied().filter(|d| d.is_finite() && *d > 0.0).unwrap_or(site.skin);
        let weld = StakeWeld { start: site.start, path: site.path, normal: site.normal, skin: site.skin, depth, width: w, shape };
        Some(match stake_weld(&weld, skin, web) {
            Ok(stake) => {
                let notices = site.notices.into_iter().map(WeldNotice::Stake).chain(stake.notices.into_iter().map(WeldNotice::Seam)).collect();
                Ok(BuiltWeld { bodies: stake.pieces.into_iter().map(|x| x.body).collect(), notices })
            }
            // the zone cut to a web that turns off from under the straight run between the clicks
            // (SE26: a ring web, the run over its hollow): the kernel's failure is that, said so
            Err(StakeRefusal::Kernel(_)) if site.notices.iter().any(|n| matches!(n, StakeNotice::WebNotAlong { .. })) => Err(StakeRefusal::Invalid(
                "the web turns off from under the stake weld, which runs straight from click to click: click its start and end on a straight \
                 stretch of the web, or click a point at each turn so every straight run stays over it",
            )
            .into()),
            Err(e) => Err(e.into()),
        })
    };
    let run = |start: [f64; 3], path: &[SeamPiece]| -> Result<BuiltWeld> {
        match heat(s)? {
            Heat::Resistance => {
                // as found (W24) on flat sheets, on curved sheets (T343) where a face under it is
                // not flat; no sheet lapped under it: a stake weld
                let found = match seam_site_as_found(&sheets, picked_sheet, first.index, start, path, w) {
                    Ok(found) => found,
                    Err(e) => return stake(FusionShape::Tapered, start, path).unwrap_or(Err(e.into())),
                };
                let seam = seam_weld_fitted(&sheets, &found, w, seam_shows(s))?;
                let fit = found.notices.iter().map(|&n| fit_up(n, None, &order, parts));
                Ok(BuiltWeld {
                    bodies: seam.pieces.into_iter().map(|x| x.body).collect(),
                    notices: seam.notices.into_iter().map(WeldNotice::Seam).chain(fit).collect(),
                })
            }
            Heat::Fusion(shape) => match fusion_seam_site(&sheets, picked_sheet, first.index, start, path, w) {
                Ok(site) => {
                    let thicknesses = site.sheets.iter().map(|x| x.thickness).collect();
                    let weld =
                        FusionWeld { start: site.start, path: site.path, normal: site.normal, thicknesses, width: w, shape, depth: FUSION_DEPTH };
                    let f = fusion_weld(&weld)?;
                    Ok(BuiltWeld {
                        bodies: f.pieces.into_iter().map(|x| x.body).collect(),
                        notices: f.notices.into_iter().map(WeldNotice::Seam).collect(),
                    })
                }
                Err(e) => stake(shape, start, path).unwrap_or(Err(e.into())),
            },
            // (ISO 4063 23 joins sheets only at the projections pressed into one of them: spots,
            // never a band along a path)
            Heat::Projection => Err(SeamRefusal::Invalid(
                "projection welding (23) joins sheets only at projections pressed into one of them, never along a seam: \
                 lay it as a spot weld, or seam with a resistance (22) or fusion process",
            )
            .into()),
        }
    };
    let mut built = match (&lengths, &path[..]) {
        (Some(lengths), [SeamPiece::Line { to }]) => {
            let along = vsub(*to, start);
            let on = |t: f64| vadd(start, vscale(along, t));
            let mut all = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
            for &[from, end] in lengths {
                let one = run(on(from), &[SeamPiece::Line { to: on(end) }])?;
                all.bodies.extend(one.bodies);
                // (what is told of the sheets is the same for every length: told once)
                for notice in one.notices {
                    if !all.notices.contains(&notice) {
                        all.notices.push(notice);
                    }
                }
            }
            all
        }
        _ => run(start, &path)?,
    };
    built.notices.extend(told);
    Ok((built, chosen))
}

fn plug(s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
    let _span = solidcraft_profile::span("weld", "plug");
    let hole = picked(s, "hole", parts)?;
    let area = picked(s, "area", parts)?;
    let h = s.size.get("h").copied().unwrap_or(PROPOSED_CROWN);
    let face = match s.face.as_str() {
        "convex" => PlugFace::Convex { height: h, shape: None },
        "concave" => PlugFace::Concave { depth: h, shape: None },
        _ => PlugFace::Flush,
    };
    // (s: the depth of filling, ISO 2553:2019 5.6 and 5.7; left out, the hole is filled)
    let fill = s.size.get("s").map_or(PlugFill::Full, |&depth| PlugFill::Partial { depth });
    let style = PlugStyle { face, fill };
    // the style each hole took
    let drawn = std::cell::RefCell::new(Vec::new());
    let shut = |o: OpenHole, built: &mut BuiltWeld| -> Result<()> {
        let others: Vec<&Body> = parts.iter().enumerate().filter(|(i, _)| *i != o.top).map(|(_, p)| p.1).collect();
        let body = stack::fitted(&style, &mut built.notices, |style| {
            let body = shut_weld(parts[o.top].1, &others, o.wall, o.from, style)?;
            drawn.borrow_mut().push(*style);
            Ok(body)
        })?;
        built.bodies.push(body);
        if !built.notices.contains(&WeldNotice::PlugShut) {
            built.notices.push(WeldNotice::PlugShut);
        }
        Ok(())
    };
    let mut built = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
    if face == PlugFace::Flush && s.size.contains_key("h") {
        built.notices.push(WeldNotice::Curved(format!(
            "This plug is flat: its h, {h:.2} mm, is the height or dip of a curved face and is not used. The depth of filling is s."
        )));
    }
    let (mut sites, open) = stack::plug_asked(&hole, &area, parts)?;
    if sites.is_empty() && open.is_empty() {
        if stack::in_a_tube(parts, &[&hole[..], &area[..]].concat()) {
            return Err(WeldBuildRefusal::Picks(stack::IN_A_TUBE));
        }
        // the picks as they are, for the builder to say what keeps them from naming a hole
        sites.push(plug_as_picked(&hole, &area, parts)?);
    }
    // a plug in each hole (SM27), one through the holes of a stack however many of them were picked
    let mut stacks: Vec<(stack::PlugSite, stack::Stack)> = Vec::new();
    for &site in &sites {
        if stacks.iter().any(|(_, t)| t.fills(parts, site)) {
            continue;
        }
        let stack = stack::fitted(&style, &mut built.notices, |style| {
            let stack = stack::fill_stack(parts, site, style)?;
            drawn.borrow_mut().push(*style);
            Ok(stack)
        })?;
        stacks.retain(|(t, _)| !stack.fills(parts, *t));
        stacks.push((site, stack));
    }
    // a wider hole a plug does not run on into is told, but where another plug fills it (W510)
    let lefts: Vec<stack::LeftOpen> = stacks.iter().flat_map(|(_, t)| t.left.clone()).filter(|l| stacks.iter().any(|(_, t)| t.holds(l))).collect();
    let filled = |l: &stack::LeftOpen| lefts.iter().any(|f| f.sheet == l.sheet && f.at == l.at);
    let tell = |text: String, built: &mut BuiltWeld| {
        let notice = WeldNotice::Curved(text);
        if !built.notices.contains(&notice) {
            built.notices.push(notice);
        }
    };
    let mut laid = Vec::new();
    for (_, mut stack) in stacks {
        for i in stack.others(parts, &sites) {
            tell(format!("Another hole in \"{}\" opens into the wider one this plug is laid in too: it is filled with it.", parts[i].0), &mut built);
        }
        stack.leave_out(&mut laid);
        // (told at any gap, never refused for it: T52, W30 Q2)
        for gap in stack.gaps {
            if !built.notices.contains(&WeldNotice::PlugGap { gap }) {
                built.notices.push(WeldNotice::PlugGap { gap });
            }
        }
        for text in stack.told {
            tell(text, &mut built);
        }
        for l in stack.left.iter().filter(|l| !filled(l)) {
            tell(format!("The hole in \"{}\" {}: it is left open.", parts[l.sheet].0, l.why), &mut built);
        }
        built.bodies.extend(stack.bodies);
    }
    for o in &open {
        for i in stack::wider_beside(parts, o).into_iter().filter(|i| open.iter().all(|q| q.top != *i)) {
            tell(format!("The hole in \"{}\" next to this one is wider, and no part lies under it: it is left open.", parts[i].0), &mut built);
        }
    }
    for o in open {
        shut(o, &mut built)?;
    }
    // (one hole as asked, and the symbol keeps what was asked: a hole filled full on the way is told)
    let drawn = drawn.into_inner();
    let full = fill != PlugFill::Full && drawn.iter().all(|style| style.fill == PlugFill::Full);
    let flat = face != PlugFace::Flush && drawn.iter().all(|style| style.face == PlugFace::Flush);
    if full || flat {
        built.notices.push(WeldNotice::PlugDrawn { full, flat });
    }
    Ok(built)
}
/// A through hole with no part under it, to be filled shut (W135): its part, a face of it and the
/// point clicked, whose side of the part the weld's face is on.
#[derive(Clone, Copy)]
struct OpenHole {
    top: usize,
    wall: usize,
    from: Option<[f64; 3]>,
}
/// The through hole that picks on one part alone name, as [`plug_site`] reads them, with no part
/// straight under either end of it within [`NEIGHBOUR_REACH`] (one there is told by its gap,
/// [`plug_as_picked`]), but for one over the side clicked ([`clicked_from_below`]). None: the picks name no
/// hole so.
fn open_hole(hole: &[Picked], area: &[Picked], parts: &[(&str, &Body)]) -> Result<Option<OpenHole>> {
    let [top] = named(&[hole, area])[..] else { return Ok(None) };
    let body = parts[top].1;
    let Ok(mut holes) = crate::weld_plug::through_holes(body) else { return Ok(None) };
    // (and those through a round tube's wall)
    holes.extend(crate::weld_plug::curved_shut_holes(body).unwrap_or_default());
    let own = faces_named(hole, top, body);
    let Some(k) = hole_named(body, &holes, &own, &[])?.filter(|&k| !is_bore(body, &holes[k])) else { return Ok(None) };
    let Some(&wall) = holes[k].faces.first() else { return Ok(None) };
    let over = |i: usize| {
        let holes = holes_over(parts, top, i);
        holes.is_some_and(|holes| holes.iter().find(|h| h.faces.contains(&wall)).is_some_and(|h| clicked_from_below(&own, h)))
    };
    let under = parts
        .iter()
        .enumerate()
        .filter(|(i, (_, b))| *i != top && !boxes_beyond(body, b, NEIGHBOUR_REACH))
        .any(|(i, (_, b))| matches!(gap_below(body, b, wall), Ok(Some(gap)) if gap <= BELOW_REACH || (gap <= NEIGHBOUR_REACH && !over(i))));
    let from = own.iter().find_map(|(_, p)| p.at);
    Ok((!under).then_some(OpenHole { top, wall, from }))
}
/// The faces each of the picks `hole` on part `top` (its `body`) names, with the pick: its face,
/// or the faces its edge lies between.
fn faces_named<'a>(hole: &'a [Picked], top: usize, body: &Body) -> Vec<(Vec<usize>, &'a Picked)> {
    let adjacency = body.edge_faces_and_points();
    hole.iter()
        .filter(|p| p.part == top)
        .map(|p| {
            let faces: Vec<usize> =
                if p.edge { adjacency.get(p.index).map_or(Vec::new(), |(fs, _)| fs.iter().map(|&f| f as usize).collect()) } else { vec![p.index] };
            (faces, p)
        })
        .collect()
}

/// The holes of part `top` over part `below` ([`crate::weld_plug::plug_holes`]), but for a tube's bore
/// ([`is_bore`], W510), read once while a weld
/// is asked about and built ([`Asked`]): each pick, and each question, read them again (slot TS07, 21
/// Dec: 11 cuts for one bead). `None` where they cannot be read.
fn holes_over(parts: &[(&str, &Body)], top: usize, below: usize) -> Option<std::rc::Rc<Vec<crate::weld_plug::PlugHole>>> {
    kept(
        parts,
        |a| a.holes.get(&(top, below)).cloned(),
        |a, found| {
            a.holes.insert((top, below), found);
        },
        || crate::weld_plug::plug_holes(parts[top].1, parts[below].1).ok().map(std::rc::Rc::new),
    )
}

/// A plug weld's top part, the part below and a face of its hole, found from what was clicked:
/// the hole's wall or a step in it, an edge of the hole (its rim on the plate's top or bottom
/// face too), or the face of the plate the hole opens onto, alone or with a face of the part
/// below (seen through the hole, say), in any order. With no part below picked it is the part
/// nearest under the hole, within [`NEIGHBOUR_REACH`]: past [`BELOW_REACH`] only straight under the
/// hole clicked, or the plate's nearest the click, and on its other side than the one clicked. None: the
/// picks name no hole so.
fn plug_site(hole: &[Picked], area: &[Picked], parts: &[(&str, &Body)]) -> Result<Option<(usize, usize, usize)>> {
    let all: Vec<Picked> = hole.iter().chain(area).copied().collect();
    let named_parts = named(&[&all]);
    for top in named(&[hole]) {
        let body = parts[top].1;
        let own = faces_named(hole, top, body);
        let others: Vec<usize> = named_parts.iter().copied().filter(|&i| i != top).collect();
        let picked_below = !others.is_empty();
        // (a part whose box is farther off than the reach below is under none of the holes)
        let beside = |i: &usize| *i != top && !boxes_beyond(body, parts[*i].1, BELOW_REACH);
        let candidates: Vec<usize> = if picked_below { others } else { (0..parts.len()).filter(beside).collect() };
        let mut best: Option<(f64, usize, usize)> = None;
        for below in candidates {
            // (a part that cannot be read, a mesh say, has no hole over it)
            let Ok(holes) = crate::weld_plug::plug_holes(body, parts[below].1) else { continue };
            let through: Vec<[f64; 3]> = all.iter().filter(|p| p.part == below).filter_map(|p| p.at).collect();
            let Some(k) = hole_named(body, &holes, &own, &through)? else { continue };
            let Some(&wall) = holes[k].faces.first() else { continue };
            let mut gap = if picked_below { 0.0 } else { distance(parts[below].1, holes[k].at) };
            // (a tab in its slot, however far it ends from the point the slot is read at: W140)
            if holes[k].standing {
                gap = gap.min(BELOW_REACH);
            }
            // the hole clicked, else the one nearest the click, before the part nearest under it: a
            // plate's two holes over a part each (B7-5)
            let off = own
                .iter()
                .filter_map(|(faces, p)| {
                    if faces.iter().any(|f| holes[k].faces.contains(f)) {
                        return Some(0.0);
                    }
                    body.closest_to_point(&holes[k].faces, &[], p.at?).ok().flatten().map(|c| c.distance)
                })
                .fold(f64::INFINITY, f64::min);
            if gap > BELOW_REACH {
                // (a shelf over the plate's face clicked: that face is the weld's, W507)
                if clicked_from_below(&own, &holes[k]) {
                    continue;
                }
                // as [`open_hole`] asks it, so a hole is filled over that part or shut, never neither
                let clicked = || off <= TOUCH || names_hole(body, &own, wall);
                match gap_below(body, parts[below].1, wall) {
                    Ok(Some(down)) if down <= NEIGHBOUR_REACH && clicked() => gap = down,
                    _ => continue,
                }
            }
            if best.is_none_or(|(o, d, ..)| off < o - TOUCH || (off <= o + TOUCH && gap < d)) {
                best = Some((off, gap, below, wall));
            }
        }
        if let Some((_, _, below, wall)) = best {
            return Ok(Some(tab_in_hole(parts, (top, below, wall))));
        }
    }
    // the part below alone, clicked through the hole: the hole of another part straight above the
    // click, the click nearer its walls than the plate's sides (a click beside the plate is open
    // straight up too)
    for p in &all {
        let Some(q) = p.at else { continue };
        // (the wall or rim of a hole of its own names that one, which has no part under it: W510)
        let body = parts[p.part].1;
        let own = faces_named(std::slice::from_ref(p), p.part, body);
        let holes = crate::weld_plug::through_holes(body).unwrap_or_default();
        if holes.iter().any(|h| own.iter().any(|(faces, _)| faces.iter().any(|f| h.faces.contains(f)))) {
            continue;
        }
        // (a part that stands in holes: the gap round it nearest the click)
        let gap = gap_at(parts, p, q);
        if let Some((site, true)) = gap {
            return Ok(Some(site));
        }
        // the lowest of the plates with a hole there: those over it are its stack's (W425)
        let mut lowest: Option<(f64, usize, usize)> = None;
        for top in (0..parts.len()).filter(|&i| i != p.part && !box_beyond(parts[i].1, q, NEIGHBOUR_REACH)) {
            let Some(holes) = holes_over(parts, top, p.part) else { continue };
            // (one the part clicked stands in is a gap, asked above)
            let holes: Vec<crate::weld_plug::PlugHole> = holes.iter().filter(|h| !h.standing).cloned().collect();
            let Some((_, k)) = hole_above(parts[top].1, &holes, q) else { continue };
            let Some(&wall) = holes[k].faces.first() else { continue };
            // (seen from the click, not through the part clicked: a tube's bore under its cap plate, W510)
            if covered(body, q, holes[k].up) {
                continue;
            }
            if let Some(&wall) = best.and_then(|(_, k)| holes[k].faces.first()) {
                return Ok(Some((top, p.part, wall)));
            }
        }
    }
    best.map(|([_, out, ..], site)| (site, out <= 0.0))
}

/// Whether `body` itself lies right before the point `q` on it, seen from along `up`.
fn covered(body: &Body, q: [f64; 3], up: [f64; 3]) -> bool {
    let on = vadd(q, vscale(up, 2.0 * TOUCH));
    matches!(body.classify_point(on.into()), Ok(solidcraft_kernel::PointClass::Inside))
}

/// Whether the picks `own` on a plate lie on its face, or on the hole's rim there, that `hole`, read over a part,
/// has towards that part, and none on the other: the weld's face is on the side clicked, so the part is over it.
fn clicked_from_below(own: &[(Vec<usize>, &Picked)], hole: &crate::weld_plug::PlugHole) -> bool {
    let on = |end: usize| own.iter().any(|(faces, _)| faces.contains(&end));
    let [top, bottom] = hole.ends;
    on(bottom) && !on(top)
}

/// Whether the picks `own` on `body` name the hole that face `wall` is of among all its through holes,
/// those with nothing under them too.
fn names_hole(body: &Body, own: &[(Vec<usize>, &Picked)], wall: usize) -> bool {
    let Ok(holes) = crate::weld_plug::through_holes(body) else { return false };
    matches!(hole_named(body, &holes, own, &[]), Ok(Some(k)) if holes[k].faces.contains(&wall))
}

/// Which of `holes` of `body` the point `q` under it is seen through, straight up, and how far it is
/// from that hole's walls: nearer than from the plate's sides (a click beside the plate is open
/// straight up too).
fn hole_above(body: &Body, holes: &[crate::weld_plug::PlugHole], q: [f64; 3]) -> Option<(f64, usize)> {
    let near = |faces: &[usize]| body.closest_to_point(faces, &[], q).ok().flatten().map(|c| c.distance);
    let mut best: Option<(f64, usize)> = None;
    for (k, h) in holes.iter().enumerate() {
        let rest: Vec<usize> = (0..body.face_count()).filter(|f| !h.faces.contains(f) && !h.ends.contains(f)).collect();
        let open = body.face_hits_by_ray(q, h.up).is_ok_and(|hits| hits.is_empty());
        if open
            && let Some(d) = near(&h.faces)
            && near(&rest).is_none_or(|r| d < r)
            && best.is_none_or(|(b, _)| d < b)
        {
            best = Some((d, k));
        }
    }
    best
}

/// Where the hole a plug or slot weld fills opens, and the way up out of it
/// (`weld_plug::mouth_among`): what its symbol points at, wherever the plate was clicked;
/// the first hole of several. None for any other weld, or picks that name no hole.
pub fn plug_mouth(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<([f64; 3], [f64; 3])> {
    if s.weld_type != "plug" {
        return None;
    }
    let (hole, area) = (picked(s, "hole", parts).ok()?, picked(s, "area", parts).ok()?);
    let (sites, open) = stack::plug_asked(&hole, &area, parts).ok()?;
    if let Some(&(top, below, wall)) = sites.first() {
        let others: Vec<&Body> = parts.iter().enumerate().filter(|(i, _)| *i != top && *i != below).map(|(_, p)| p.1).collect();
        return crate::weld_plug::mouth_among(parts.get(top)?.1, parts.get(below)?.1, &others, wall).ok();
    }
    let open = open.first()?;
    crate::weld_plug::shut_mouth(parts.get(open.top)?.1, open.wall, open.from).ok()
}

/// Which of `holes` (of the top part `body`, over one part below) the picks name. `own`: the
/// faces each pick on the top part names, with the pick; `through`: the points picked on the
/// part below. A face of a hole names it. A face of the plate the holes open onto names the one
/// hole there; of several, the one nearest a point of `through` seen straight up through it,
/// else nearest a point picked on the plate. None: the picks name none of them.
///
/// # Errors
/// [`WeldBuildRefusal::Picks`] for a plate with several holes and no point that says which.
fn hole_named(body: &Body, holes: &[crate::weld_plug::PlugHole], own: &[(Vec<usize>, &Picked)], through: &[[f64; 3]]) -> Result<Option<usize>> {
    for (faces, _) in own {
        if let Some(k) = holes.iter().position(|h| faces.iter().any(|f| h.faces.contains(f))) {
            return Ok(Some(k));
        }
    }
    let on_plate = |k: usize, faces: &[usize]| faces.iter().any(|f| holes[k].ends.contains(f));
    let onto: Vec<usize> = (0..holes.len()).filter(|&k| own.iter().any(|(faces, _)| on_plate(k, faces))).collect();
    match onto[..] {
        [] => return Ok(None),
        [k] => return Ok(Some(k)),
        _ => {}
    }
    // how far a point is from a hole: from its walls, by the kernel's closest points
    let near = |k: usize, q: [f64; 3]| body.closest_to_point(&holes[k].faces, &[], q).ok().flatten().map(|c| c.distance);
    let mut best: Option<(f64, usize)> = None;
    for &k in &onto {
        for &q in through {
            // seen through the hole: nothing of the plate straight above the point
            let open = body.face_hits_by_ray(q, holes[k].up).is_ok_and(|hits| hits.is_empty());
            if open
                && let Some(d) = near(k, q)
                && best.is_none_or(|(b, _)| d < b)
            {
                best = Some((d, k));
            }
        }
    }
    if best.is_none() {
        for &k in &onto {
            for (faces, p) in own {
                if on_plate(k, faces)
                    && let Some(q) = p.at
                    && let Some(d) = near(k, q)
                    && best.is_none_or(|(b, _)| d < b)
                {
                    best = Some((d, k));
                }
            }
        }
    }
    match best {
        Some((_, k)) => Ok(Some(k)),
        None => Err(WeldBuildRefusal::Picks("the plate has several holes: click the wall or the rim of the one to fill")),
    }
}

/// A plug weld's parts and wall as its picks give them, when no hole is found from them
/// ([`plug_site`]): the first curved face picked, else the first face, in its part, over the
/// other part picked, else the part nearest that face's rim. The builder then says what keeps
/// the face from being a hole's.
fn plug_as_picked(hole: &[Picked], area: &[Picked], parts: &[(&str, &Body)]) -> Result<(usize, usize, usize)> {
    let no_hole = "no hole found at the picks: click the hole's wall or its rim, or the face of the plate round the hole";
    let faces = || hole.iter().filter(|p| !p.edge);
    let wall = faces().find(|p| parts[p.part].1.planar_face(p.index).is_none()).or(faces().next()).ok_or(WeldBuildRefusal::Picks(no_hole))?;
    let below = match hole.iter().chain(area).find(|p| p.part != wall.part) {
        Some(p) => p.part,
        // the part the hole looks down onto first, by the kernel's exact ray down the hole from its
        // rim, as the weld finds its floor
        None => {
            let top = parts[wall.part].1;
            let mut nearest: Option<(f64, usize)> = None;
            for (i, (_, part)) in parts.iter().enumerate().filter(|(i, (_, b))| *i != wall.part && !boxes_beyond(top, b, NEIGHBOUR_REACH)) {
                let Ok(Some(gap)) = gap_below(top, part, wall.index) else { continue };
                if gap <= NEIGHBOUR_REACH && nearest.is_none_or(|(g, _)| gap < g) {
                    nearest = Some((gap, i));
                }
            }
            nearest.ok_or(WeldBuildRefusal::Picks(no_hole))?.1
        }
    };
    Ok((wall.part, below, wall.index))
}

/// The two parts a tack or an edge weld joins, and the joints of `kind` found between them that
/// its picks name: each pick's joint, each joint once (several edges picked: a bead on each). Also
/// the two parts' places in `parts`.
fn joints_between<'a>(
    s: &WeldSettings,
    parts: &[(&str, &'a Body)],
    kind: Option<JointKind>,
    what: &'static str,
) -> Result<([&'a Body; 2], Vec<FoundJoint>, [usize; 2])> {
    let _span = solidcraft_profile::span("weld", "joints_between");
    let line = picked(s, "line", parts)?;
    let area = picked(s, "area", parts)?;
    // a face in the gap or the V of a butt joint comes as a groove pick (guide TA09, TA10, TA16)
    let groove = picked(s, "groove", parts)?;
    let mut order = named(&[&line, &area, &groove]);
    // three or more sheets side by side ([`edge_stack`]): the joint of two of them, for the symbol and what
    // else is told of one joint
    if order.len() > 2
        && kind == Some(JointKind::Flush)
        && let Some(two) = edge_stack::first_pair(s, parts, &[&line[..], &area[..], &groove[..]].concat())
    {
        order = two.to_vec();
    }
    // one part picked: the part nearest the first pick is the other
    if let [a] = order[..]
        && let Some(q) = line.iter().chain(&area).chain(&groove).find_map(|p| p.at)
        && let Some((_, b)) = (0..parts.len())
            .filter(|&i| i != a)
            .map(|i| (distance_within(parts[i].1, q, NEIGHBOUR_REACH), i))
            .filter(|(d, _)| *d <= NEIGHBOUR_REACH)
            .min_by(|x, y| x.0.total_cmp(&y.0))
    {
        order.push(b);
    }
    let [a, b] = order[..] else {
        return Err(WeldBuildRefusal::Picks(what));
    };
    let pair = [parts[a].1, parts[b].1];
    // joints are looked for at the usual reach, then, where none is found, as far as the weld
    // bridges (an edge weld's 8 mm): searched that far at once, a thin plate's far edges read as
    // joints too (two 3 mm plates side by side, 6 mm apart across them)
    let wide = crate::weld_joints::max_gap(s, None).map_or(DEFAULT_REACH_MM, |g| g.mm.max(DEFAULT_REACH_MM));
    let reaches = if wide > DEFAULT_REACH_MM { vec![DEFAULT_REACH_MM, wide] } else { vec![DEFAULT_REACH_MM] };
    // a weld on the stretch of its joint left where another part stands on it (T241: weld all
    // found joints): that stretch, not the whole run through the other part
    if s.stretch.is_some() {
        for &reach in &reaches {
            if let Some(joint) = crate::weld_joints::joint_of(s, pair, reach)? {
                return Ok((pair, vec![joint], [a, b]));
            }
        }
        return Err(STRETCH_GONE);
    }
    let all: Vec<Picked> = line.into_iter().chain(area).chain(groove).filter(|p| p.part == a || p.part == b).collect();
    // an edge picked lies on its joint: one of its faces is the joint's, or it runs within reach
    // of it; a joint farther off is another one (a hem's edge paired with the sheet's end 60 mm
    // away: SM42)
    let on = |p: &Picked, j: &FoundJoint, reach: f64| {
        let Some(q) = p.at.filter(|_| p.edge) else { return true };
        let edge_faces = parts[p.part].1.edge_faces_and_points().get(p.index).map_or(Vec::new(), |(fs, _)| fs.clone());
        let part = |i: usize| if i == 0 { a } else { b };
        // (a curved edge runs along no straight joint, however near: a plate's rounded corner was
        // welded on the straight edge beside it, B40-6)
        let near = !(s.weld_type == "edge" && edge_round::curved_edge(parts, p));
        j.faces.iter().any(|f| part(f.part) == p.part && edge_faces.iter().any(|&e| e as usize == f.face)) || (near && to_segment(q, j.path) <= reach)
    };
    // the round ends of plates lying one on the other, which no straight joint names (W311)
    let turned = s.weld_type == "edge" && all.iter().any(|p| edge_round::may_be_round(parts, p));
    let mut found: Vec<FoundJoint> = Vec::new();
    for &reach in &reaches {
        let joints = find_joints(pair, reach)?;
        let rounds = if turned { crate::weld_edge::round_joints(pair, reach)? } else { Vec::new() };
        for p in &all {
            let straight = || {
                nearest(&joints, kind, std::slice::from_ref(p), a)
                    .filter(|&j| on(p, j, reach) && !edge_stack::names_corner(s, p, &joints, j, a, reach))
            };
            if let Some(j) = edge_round::of_pick(&rounds, parts, p, a).or_else(straight)
                && !found.iter().any(|f| f.path == j.path)
            {
                found.push(j.clone());
            }
        }
        if !found.is_empty() {
            break;
        }
    }
    if found.is_empty() {
        // parts farther apart than the weld bridges: said so (pg2, 14 Dec)
        within_gap(s, pair, if s.weld_type == "edge" { "an edge weld" } else { "a tack weld" })?;
        let why = if edge_stack::only_corners(s, &all, pair, a) { edge_stack::IN_A_CORNER } else { "no joint found between the two parts picked" };
        return Err(WeldBuildRefusal::Picks(why));
    }
    Ok((pair, found, [a, b]))
}
/// The joints an edge weld runs along, as [`joints_between`] has them: all around, with the edges that run on from
/// the ones picked where they close a loop (B17-9), and whether any were added.
fn edge_joints<'a>(s: &WeldSettings, parts: &[(&str, &'a Body)], what: &'static str) -> Result<([&'a Body; 2], Vec<FoundJoint>, [usize; 2], bool)> {
    let (pair, joints, order) = joints_between(s, parts, Some(JointKind::Flush), what)?;
    if s.all_around && s.stretch.is_none() {
        // (as far as the ones picked were looked for)
        let far = joints.iter().any(|j| j.gap.iter().any(|gap| *gap > DEFAULT_REACH_MM));
        let wide = crate::weld_joints::max_gap(s, None).filter(|_| far).map_or(DEFAULT_REACH_MM, |gap| gap.mm.max(DEFAULT_REACH_MM));
        let all = [find_joints(pair, wide)?, crate::weld_edge::round_joints(pair, wide)?].concat();
        if let Some(round) = edge_round::all_round(&joints, &all) {
            return Ok((pair, round, order, true));
        }
    }
    Ok((pair, joints, order, false))
}
/// What an edge weld all around says where its picks alone close no loop. ([`WeldNotice::AllAround`] is told of picks
/// that do: the Weld panel then ticks All around itself, and takes it off with an edge taken off.)
const ROUND_THE_PLATES: &str = "All around: the weld runs round the plates from the edge picked and has no ends.";

fn tack(s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
    let _span = solidcraft_profile::span("weld", "tack");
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
    // a free curve (a spline edge) takes no tacks yet (guide TA20), rather than a stray tack on a
    // straight joint found near it
    if picked(s, "line", parts)?.iter().any(|p| p.edge && matches!(parts[p.part].1.edge_curve_kind(p.index), EdgeCurveKind::Spline)) {
        return Err(WeldBuildRefusal::NotBuiltYet("tacks along a free curve (a spline edge); pick straight or round edges"));
    }
    let found = joints_between(s, parts, None, "a tack weld needs an edge or a face at the joint of the two parts");
    // tacks anywhere (pg2 task 9): no straight joint found between the parts (a tube or a bar
    // standing on a plate, a bar lying on one, a curved edge): the joint as a fillet reads it
    let (pair, joints, _) = match found {
        Ok(found) => found,
        Err(e) => return tacks_on_curves(s, parts, &placement).unwrap_or(Err(e)),
    };
    let mut built = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
    // the tacks numbered in the order laid, over every joint; the ones left out are not built
    let skipped = left_out(s);
    let mut places = Vec::new();
    let mut all = None;
    for joint in &joints {
        let (at, why) = tack_joint(s, pair, joint, &mut all)?;
        built.notices.extend(why.map(|why| WeldNotice::OtherSideNotBuilt { why: why.to_owned() }));
        let t = tack_weld(&at, &placement)?;
        for (body, place) in t.bodies.into_iter().zip(t.places) {
            places.push(place);
            if !skipped.contains(&u32::try_from(places.len()).unwrap_or(u32::MAX)) {
                built.bodies.push(body);
            }
        }
        built.notices.extend(t.notices.into_iter().map(WeldNotice::Tack));
    }
    if built.bodies.is_empty() && !places.is_empty() {
        return Err(WeldBuildRefusal::Picks("every tack is left out: untick one in Instances to skip"));
    }
    built.notices.extend(instances_told(&places, &skipped));
    Ok(built)
}

/// The joint a tack weld lays its tacks in for the found `joint` its picks name, on the side the
/// weld asks for (pg-guide-s2: TA09, TA10, TA12, SY15), and why the other side asked for is not
/// built where it is not. Between plates whose ends face each other (a butt) the arrow side is
/// the one the groove opens widest to, else the upper one, as a butt weld reads it
/// ([`arrow_up`]): where a plate's end slopes open to that side (a V, a bevel) the tacks lie in
/// the groove, between the two ends' faces opening most that way, else on that side's flush
/// faces. Elsewhere the other side is the joint found behind the one picked between the same
/// parts: across the standing part (a T), or the corner under the same edge. `all`: the joints
/// found between the two parts, read once when first needed.
fn tack_joint<'a>(
    s: &WeldSettings,
    pair: [&'a Body; 2],
    joint: &FoundJoint,
    all: &mut Option<Vec<FoundJoint>>,
) -> Result<(TackJoint<'a>, Option<&'static str>)> {
    let other = s.side == "other";
    if all.is_none() {
        *all = Some(find_joints(pair, DEFAULT_REACH_MM)?);
    }
    let all: &[FoundJoint] = all.as_deref().unwrap_or(&[]);
    let dir = |j: &FoundJoint| vunit(vsub(j.path[1], j.path[0]));
    let parallel = |j: &FoundJoint| matches!((dir(joint), dir(j)), (Some(a), Some(b)) if dot(a, b).abs() > 1.0 - 1e-6);
    let mid = |j: &FoundJoint| vscale(vadd(j.path[0], j.path[1]), 0.5);
    if joint.kind == JointKind::Flush
        && let (Some(ra), Some(rb)) = (read_plate(pair[0], pair[1]), read_plate(pair[1], pair[0]))
        && let Some(up) = arrow_up(&ra, &rb, None)
    {
        let up = match up {
            Up::Along(v) if other => Up::Along(vscale(v, -1.0)),
            Up::Round { origin, axis, sign } if other => Up::Round { origin, axis, sign: -sign },
            up => up,
        };
        let opening = |read: &PlateRead| read.flat.iter().map(|&(f, n, p)| (f, up.facing(n, p))).max_by(|x, y| x.1.total_cmp(&y.1));
        if let (Some((fa, ka)), Some((fb, kb))) = (opening(&ra), opening(&rb))
            && ka.max(kb) > SQUARE_FACE
            && let Some(line) = groove_line(pair, [fa, fb], joint)?
        {
            return Ok((TackJoint { path: vec![line], faces: [(pair[0], fa), (pair[1], fb)] }, None));
        }
        let side = all
            .iter()
            .filter(|j| j.kind == JointKind::Flush && parallel(j))
            .max_by(|x, y| up.facing(x.air, mid(x)).total_cmp(&up.facing(y.air, mid(y))));
        return Ok((TackJoint::found(pair, side.unwrap_or(joint))?, None));
    }
    // two corners along one line (an upright standing on a plate's edge, its foot edge picked: the
    // edge lies on the plate's top and on its end alike, TA12): the arrow side is the corner
    // between the larger faces, the other side the one under the upright
    let area = |j: &FoundJoint| j.faces.iter().filter_map(|f| pair.get(f.part)?.face_area(f.face).ok().flatten()).sum::<f64>();
    if joint.kind == JointKind::InsideCorner
        && let Some(twin) =
            all.iter().find(|j| j.kind == JointKind::InsideCorner && j.faces != joint.faces && parallel(j) && to_segment(mid(j), joint.path) <= TOUCH)
    {
        let (arrow, under) = if area(twin) > area(joint) { (twin, joint) } else { (joint, twin) };
        return Ok((TackJoint::found(pair, if other { under } else { arrow })?, None));
    }
    if !other {
        return Ok((TackJoint::found(pair, joint)?, None));
    }
    let away = |j: &FoundJoint| {
        let d = vsub(mid(j), mid(joint));
        dot(d, d)
    };
    let behind =
        all.iter().filter(|j| j.faces != joint.faces && parallel(j) && dot(j.air, joint.air) < 0.99).min_by(|x, y| away(x).total_cmp(&away(y)));
    match behind {
        Some(j) => Ok((TackJoint::found(pair, j)?, None)),
        None => Ok((TackJoint::found(pair, joint)?, Some("no joint is found between the parts on that side"))),
    }
}

/// The line midway between faces `faces` (one of each part of `pair`, a groove's two sides) along
/// the run of `joint`: their nearest points in sections across it a quarter and three quarters
/// along, carried on to its ends. `None` where a section finds no nearest points.
fn groove_line(pair: [&Body; 2], faces: [usize; 2], joint: &FoundJoint) -> Result<Option<solidcraft_kernel::profiles::ProfileCurve>> {
    let tol = solidcraft_kernel::profiles::zone_tolerance().map_err(|e| KernelError::Failed(format!("zone tolerance: {e}")))?;
    let [p, q] = joint.path;
    let Some(t) = vunit(vsub(q, p)) else { return Ok(None) };
    let mut mids = Vec::new();
    for k in [0.25, 0.75] {
        let on = vadd(p, vscale(vsub(q, p), k));
        match pair[0].nearest_in_section(faces[0], pair[1], faces[1], on, t, tol)? {
            solidcraft_kernel::SectionNearest::Found { points: [a, b], .. } => mids.push(vscale(vadd(a, b), 0.5)),
            _ => return Ok(None),
        }
    }
    let [m, n] = mids[..] else { return Ok(None) };
    // a quarter of the run is half the step between the two
    let half = vscale(vsub(n, m), 0.5);
    Ok(Some(solidcraft_kernel::profiles::ProfileCurve::Line { start: vsub(m, half), end: vadd(n, half) }))
}

/// The numbers of a tack or spot weld's tacks or spots left out (pg2-4: the Weld panel's
/// Instances to skip), counted from 1 in the order laid.
fn left_out(s: &WeldSettings) -> Vec<u32> {
    s.sections.iter().filter(|e| e.skip && !e.other_side).map(|e| e.number).collect()
}

/// A tack or spot weld's tacks or spots at `places` (each its two ends; a spot's centre twice),
/// numbered in that order, for the Weld panel to show and leave out (pg2-4); none for no place.
fn instances_told(places: &[[[f64; 3]; 2]], skipped: &[u32]) -> Option<WeldNotice> {
    let (first, last) = (places.first()?, places.last()?);
    let sections = places
        .iter()
        .zip(1u32..)
        .map(|(&ends, number)| {
            let skip = skipped.contains(&number);
            crate::weld_fillet::PlacedSection { number, ends, skip, other_side: false, along: [0.0; 2] }
        })
        .collect();
    Some(WeldNotice::Sections { run: [first[0], last[1]], sections })
}

/// Tacks along the joints a fillet reads from the picks ([`fillet_joints`]) where no straight
/// joint is found: round a ring (a tube or a bar standing on a plate) a whole circle; along a
/// bar lying on a plate pieces of the fillet beside it, laid out as the tacks; else along the
/// curved edge picked, as its lines and arcs. `None` where the picks name none of these.
fn tacks_on_curves(s: &WeldSettings, parts: &[(&str, &Body)], placement: &TackPlacement) -> Option<Result<BuiltWeld>> {
    use solidcraft_kernel::profiles::ProfileCurve as Curve;
    // a pipe joint's end face clicked in the gap may come as a groove pick (guide TA16)
    let mut line = picked(s, "line", parts).ok()?;
    line.extend(picked(s, "groove", parts).ok()?);
    if let Some(joint) = pipe_ends(&line, parts) {
        let tacks = tack_weld(&joint, placement).map_err(WeldBuildRefusal::from);
        return Some(tacks.map(|t| BuiltWeld { bodies: t.bodies, notices: t.notices.into_iter().map(WeldNotice::Tack).collect() }));
    }
    let (picks, _) = fillet_joints(&line, parts);
    let edge_picked = line.iter().find(|p| p.edge);
    let mut built = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
    for pick in &picks {
        let (pair, on) = joint_faces(pick, parts)?;
        let path = if let Some(ring) = ring_joint(pair, on, parts) {
            vec![Curve::Arc { center: ring.centre, axis: ring.n, reference: ring.y, radius: ring.radius, start: 0.0, end: std::f64::consts::TAU }]
        } else if let Some(run) = bar_contact(pair, on, parts) {
            // a bar lying on a plate: the faces touch at no angle, so a tack's dome cannot be
            // laid in their corner; the fillet beside the bar (its legs a tack's radius), cut to
            // the tacks' lengths
            let r = crate::weld_tack::RADIUS;
            let bead = quick_fillet(pick, parts, FilletSize::Legs([r, r]), FilletFace::Flat, None)?;
            let long = dot(vsub(run[1], run[0]), vsub(run[1], run[0])).sqrt();
            let (spans, told) = crate::weld_tack::tack_spans(long, placement).ok()?;
            let fractions: Vec<[f64; 2]> = spans.iter().map(|[a, b]| [a / long, b / long]).collect();
            match cut_to_spans(vec![bead], run, &fractions) {
                Ok(pieces) => built.bodies.extend(pieces),
                Err(e) => return Some(Err(e)),
            }
            built.notices.extend(told.into_iter().map(WeldNotice::Tack));
            continue;
        } else {
            let p = edge_picked?;
            let edge = parts[p.part].1.edge_exact(p.index)?;
            solidcraft_kernel::profiles::curve_pieces(edge.parameters(), edge.interval).ok()?
        };
        let joint = TackJoint { path, faces: [(parts[on[0].0].1, on[0].1), (parts[on[1].0].1, on[1].1)] };
        match tack_weld(&joint, placement) {
            Ok(t) => {
                built.bodies.extend(t.bodies);
                built.notices.extend(t.notices.into_iter().map(WeldNotice::Tack));
            }
            Err(e) => return Some(Err(e.into())),
        }
    }
    (!built.bodies.is_empty()).then_some(Ok(built))
}

/// Where a round bar lying on a flat face touches it (the joint named by `pair`, its two faces
/// `on`, a plane and a cylinder whose axis lies along it): the line under its axis, on the
/// plate, from one end of the bar to the other. `None` for any other joint.
fn bar_contact(pair: [[f64; 3]; 2], on: [(usize, usize, [f64; 3]); 2], parts: &[(&str, &Body)]) -> Option<[[f64; 3]; 2]> {
    let surface = |i: usize| face_surface(parts[on[i].0].1, on[i].1);
    let (flat, origin, axis) = match (surface(0)?, surface(1)?) {
        (FaceSurface::Plane { .. }, FaceSurface::Cylinder { origin, axis, .. }) => (0, origin, axis),
        (FaceSurface::Cylinder { origin, axis, .. }, FaceSurface::Plane { .. }) => (1, origin, axis),
        _ => return None,
    };
    let n = on[flat].2;
    let (o, a) = ([origin.x, origin.y, origin.z], [axis.vec().x, axis.vec().y, axis.vec().z]);
    if dot(a, n).abs() >= 1e-6 {
        return None;
    }
    // the bar's length along its axis, from its cylinder face's edges
    let bar = parts[on[1 - flat].0].1;
    let face = on[1 - flat].1 as u32;
    let along: Vec<f64> = bar
        .edge_faces_and_points()
        .iter()
        .filter(|(fs, _)| fs.contains(&face))
        .flat_map(|(_, pts)| pts.iter().map(|v| dot(vsub([v.x, v.y, v.z], o), a)))
        .collect();
    let (lo, hi) = (along.iter().copied().fold(f64::INFINITY, f64::min), along.iter().copied().fold(f64::NEG_INFINITY, f64::max));
    if hi - lo <= 0.1 {
        return None;
    }
    // under the axis, on the plate's face
    let under = vsub(o, vscale(n, dot(vsub(o, pair[flat]), n)));
    Some([vadd(under, vscale(a, lo)), vadd(under, vscale(a, hi))])
}

/// Two round tubes or bars end to end on one axis (TA16: a pipe joint), the flat end of one picked
/// (its face or an edge of it), the other's end at most a tack's radius across the gap: the joint
/// round their outer skins, a circle midway across the gap, on the two outer cylinders, for tacks
/// spread round it. `None` for any other pick.
/// Of a skin in several pieces, or opened by a slit, one face is given: [`rolled::Butt`] finds the others.
fn pipe_ends<'a>(line: &[Picked], parts: &[(&str, &'a Body)]) -> Option<TackJoint<'a>> {
    let as_cylinder = |body: &Body, f: usize| match face_surface(body, f) {
        Some(FaceSurface::Cylinder { origin, axis, radius }) => {
            Some(([origin.x, origin.y, origin.z], [axis.vec().x, axis.vec().y, axis.vec().z], radius))
        }
        _ => None,
    };
    let coaxial = |(o, a, _): ([f64; 3], [f64; 3], f64), n: [f64; 3], c: [f64; 3]| {
        let off = vsub(c, vadd(o, vscale(a, dot(vsub(c, o), a))));
        dot(a, n).abs() > 1.0 - 1e-9 && dot(off, off).sqrt() <= TOUCH
    };
    line.iter().find_map(|p| {
        let body = parts.get(p.part)?.1;
        let adjacency = body.edge_faces_and_points();
        let ends: Vec<usize> = if p.edge { adjacency.get(p.index)?.0.iter().map(|&f| f as usize).collect() } else { vec![p.index] };
        ends.into_iter().find_map(|end| {
            let Some(FaceSurface::Plane { normal, point }) = face_surface(body, end) else { return None };
            let (n, q) = ([normal.vec().x, normal.vec().y, normal.vec().z], [point.x, point.y, point.z]);
            // the outer skin: the widest cylinder round the end face, on its normal
            let (own, (o, a, radius)) = adjacency
                .iter()
                .filter(|(fs, _)| fs.contains(&(end as u32)))
                .flat_map(|(fs, _)| fs.iter().map(|&f| f as usize).filter(|&f| f != end))
                .filter_map(|f| Some((f, as_cylinder(body, f)?)))
                .filter(|(_, (_, a, _))| dot(*a, n).abs() > 1.0 - 1e-9)
                .max_by(|x, y| (x.1).2.total_cmp(&(y.1).2))?;
            let centre = vadd(o, vscale(a, dot(vsub(q, o), a)));
            // the other part's skin on the same axis, its end nearest across the gap
            // (the nearest end; of one end, the skin nearest in radius: a thin pipe's bore is not
            // its skin)
            let mut best: Option<(f64, &'a Body, usize, f64)> = None;
            for (_, &(_, other)) in parts.iter().enumerate().filter(|(k, _)| *k != p.part) {
                let mut rims = None;
                for f in 0..other.face_count() {
                    let Some(skin) = as_cylinder(other, f) else { continue };
                    let step = (skin.2 - radius).abs();
                    if !coaxial(skin, n, centre) || step > crate::weld_tack::RADIUS {
                        continue;
                    }
                    let rims: &Vec<(Vec<u32>, Vec<Vec3>)> = rims.get_or_insert_with(|| other.edge_faces_and_points());
                    let gap = rims
                        .iter()
                        .filter(|(fs, _)| fs.contains(&(f as u32)))
                        .flat_map(|(_, pts)| pts.iter().map(|v| dot(vsub([v.x, v.y, v.z], q), n)))
                        .fold(f64::INFINITY, f64::min);
                    let better = |(g, _, _, s): (f64, &Body, usize, f64)| gap < g - TOUCH || (gap <= g + TOUCH && step < s);
                    if (-TOUCH..=crate::weld_tack::RADIUS).contains(&gap) && best.is_none_or(better) {
                        best = Some((gap, other, f, step));
                    }
                }
            }
            let (gap, other, skin, _) = best?;
            let reference = vunit(cross(n, if n[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] }))?;
            let path = vec![solidcraft_kernel::profiles::ProfileCurve::Arc {
                center: vadd(centre, vscale(n, gap.max(0.0) / 2.0)),
                axis: n,
                reference,
                radius,
                start: 0.0,
                end: std::f64::consts::TAU,
            }];
            Some(TackJoint { path, faces: [(body, own), (other, skin)] })
        })
    })
}

/// How many layers a surfacing weld is built in (n; one where none is given).
fn surfacing_layers(s: &WeldSettings) -> usize {
    match s.size.get("n") {
        Some(&n) if n.is_finite() && n >= 1.5 => (n.round().min(crate::weld::MAX_LAYERS)) as usize,
        _ => 1,
    }
}

/// How an edge weld's cap turns its path's corners: as `corners` asks, else (older designs)
/// following the material (a mitre at a square corner) unless `wrap_corners` wraps them round;
/// the corners clicked one by one as they were turned (`corners_at`, pg2 W2). A corner of an edge weld
/// sharper than [`SHARPEST_MITRE`](crate::weld_edge::SHARPEST_MITRE) is mitred only where clicked so.
fn corner_of(s: &WeldSettings) -> EdgeCorners {
    let all = match edge_corner(&s.corners) {
        Some(corner) => corner,
        None if s.wrap_corners => EdgeCorner::Wrap,
        None => EdgeCorner::Material,
    };
    let at = s.corners_at.iter().filter_map(|c| Some((c.at, edge_corner(&c.corners)?))).collect();
    EdgeCorners { all, at, wrap_sharp: s.weld_type == "edge" }
}

/// An edge weld's corner by its saved name (one of [`crate::weld::CORNERS`]).
fn edge_corner(saved: &str) -> Option<EdgeCorner> {
    match saved {
        "mitred" => Some(EdgeCorner::Material),
        "rounded" => Some(EdgeCorner::Round),
        "wrapped" => Some(EdgeCorner::Wrap),
        _ => None,
    }
}

/// An edge weld's notice as the weld tells it: a corner as one the Weld panel draws to be
/// clicked, with how it turns (each of the three shapes builds at it, pg2 W2), the rest as the
/// edge weld's.
fn edge_told(notice: EdgeNotice) -> WeldNotice {
    match notice {
        EdgeNotice::Corner { at, rounds, corner } => {
            let corners = match corner {
                EdgeCorner::Material => "mitred",
                EdgeCorner::Round if rounds => "rounded",
                EdgeCorner::Round | EdgeCorner::Wrap => "wrapped",
            };
            WeldNotice::Corner { at, corners, swaps: true, rounds }
        }
        notice => WeldNotice::Edge(notice),
    }
}

/// The shapes of a weld's start end and last end (`ends`, `last_end`; 6c): each intermittent
/// length's too.
fn end_shapes(s: &WeldSettings) -> [End; 2] {
    [end_shape(&s.ends), end_shape(s.last_end.as_deref().unwrap_or(&s.ends))]
}

/// An end shape by its saved name.
fn end_shape(name: &str) -> End {
    match name {
        "tapered" => End::Taper,
        "rounded" => End::Round,
        _ => End::Square,
    }
}

/// The face an edge weld `s` asks for, `None` where it leaves it to the weld's width.
fn edge_face(s: &WeldSettings) -> Option<EdgeFace> {
    // `h` and `c` together: `h` the face's height at its highest, `c` its bulge (convex) or dip
    // (concave) from its toes; `h` or `c` alone keeps the older meaning (T344)
    let (h, c) = (s.size.get("h").copied(), s.size.get("c").copied());
    match (s.face.as_str(), h, c) {
        ("flat", ..) => Some(EdgeFace::Flush),
        ("concave", Some(height), Some(c)) => Some(EdgeFace::Crowned { height, crown: -c }),
        ("concave", h, c) => Some(EdgeFace::Concave { depth: h.or(c).unwrap_or(FACE_HEIGHT) }),
        (_, Some(height), Some(crown)) => Some(EdgeFace::Crowned { height, crown }),
        (_, h, c) => h.or(c).map(|height| EdgeFace::Convex { height }),
    }
}

/// An edge weld, and the start its From/To chose afresh.
fn edge(s: &WeldSettings, parts: &[(&str, &Body)], level: Level) -> Result<(BuiltWeld, Option<WeldPick>)> {
    let _span = solidcraft_profile::span("weld", "edge");
    let what = "an edge weld joins two plates standing face to face: pick an edge or a face of one at their flush ends";
    let face = edge_face(s);
    let side = match (s.both_sides, s.side.as_str()) {
        (true, _) => EdgeSide::Both,
        (false, "other") => EdgeSide::Other,
        _ => EdgeSide::Arrow,
    };
    // a flush tab in a slot: a cap round it on top, with the face asked (built whole: no From/To
    // round a slot yet), one round each tab picked (B7-4, B7-6)
    let tops: Vec<Picked> = picked(s, "line", parts)?.into_iter().chain(picked(s, "area", parts)?).collect();
    let (tabs, skipped) = slots::slots_of(parts, &tops, slot_of);
    if !tabs.is_empty() {
        let (mut bodies, mut notices) = (Vec::new(), Vec::<WeldNotice>::new());
        for tab in &tabs {
            // (what else stands level in the slot lies beside the tab as the plate does)
            let Some(slot) = slots::tabs_in(parts, tab).into_iter().next() else { continue };
            let cap = slot_cap_told(&slot, parts[tab.1].1, s.size.get("w").copied(), face, corner_of(s))?;
            slots::lay(&mut bodies, cap.body);
            for notice in cap.notices.into_iter().map(edge_told) {
                if !notices.contains(&notice) {
                    notices.push(notice);
                }
            }
        }
        if skipped > 0 {
            notices.push(WeldNotice::PicksSkipped { count: skipped });
        }
        depth_not_drawn(s, "round a part let in another", &mut notices);
        row_not_shown(s, &mut notices);
        return Ok((BuiltWeld { bodies, notices }, None));
    }
    // a lid let in flush between a folded box's walls, asked all round: one cap, as round a slot (W419)
    if let Some((slot, walls)) = let_in::capped(s, parts, &tops) {
        let cap = slot_cap_told(&slot, parts[walls].1, s.size.get("w").copied(), face, corner_of(s))?;
        let mut notices: Vec<WeldNotice> = cap.notices.into_iter().map(edge_told).collect();
        depth_not_drawn(s, "round a part let in another", &mut notices);
        row_not_shown(s, &mut notices);
        return Ok((BuiltWeld { bodies: vec![cap.body], notices }, None));
    }
    // sheets side by side, more than two of them (W396)
    if let Some(caps) = edge_stack::caps(s, parts, &tops) {
        let asked = EdgeAsked { face, ends: end_shapes(s).map(edge_end_of), side, width: None, melt: true };
        return Ok((edge_stack::weld(s, parts, &caps, &asked, level)?, None));
    }
    let found = edge_joints(s, parts, what);
    // ends standing apart (one proud, or leaning) make no flush joint: the picked edge itself
    // (ED25, ED26, ED30)
    let flush = found.as_ref().map_or(&[][..], |(_, joints, ..)| joints.as_slice());
    let whole = EdgeAsked { face, ends: end_shapes(s).map(edge_end_of), side, width: None, melt: true };
    if let Some(built) = edge_on_pick(s, parts, &whole, flush, level) {
        let mut built = built?;
        row_not_shown(s, &mut built.notices);
        return Ok((built, None));
    }
    let (pair, mut joints, order, round) = found?;
    let left_out = edge_round::left_out(&joints, parts, &tops, order[0]);
    // From/To and intermittent lengths on one joint: the joint cut to each (shortcut: one joint
    // only, as an intermittent fillet's row; several joints round a corner build whole until
    // From/To runs over corners)
    // (a notch cuts it in pieces: its lengths are one row over them all, W587)
    let row = row_of(s, 0.0, false).and_then(|_| edge_stack::one_run(&joints));
    let mut told = vec![WeldNotice::PathLength {
        // (round a bend, along its arc)
        length: row.as_ref().map_or_else(
            || joints.iter().map(|j| j.arc.map_or_else(|| run_length(j.path), |arc| arc.radius * arc.sweep)).sum(),
            |(run, _)| run_length(run.path),
        ),
    }];
    if left_out > 0 {
        told.push(WeldNotice::PicksSkipped { count: left_out });
    }
    told.extend(edge_stack::past_notch(s, pair, &joints));
    let mut start = None;
    let mut shapes = end_shapes(s);
    // each length's own end shapes where set (6d), by the joints it is cut to
    let mut own: Vec<[Option<End>; 2]> = Vec::new();
    // the other side's lengths and their end shapes where staggered
    let mut second: Option<(Vec<FoundJoint>, Vec<[Option<End>; 2]>)> = None;
    // the other side's lengths along the run, as fractions of it, and how long the arrow side's are together
    let mut far_row: Option<(Vec<[f64; 2]>, Vec<[Option<End>; 2]>)> = None;
    let mut asked = None;
    if row_of(s, 0.0, false).is_some() {
        match &row {
            // (round a bend the joint's two ends say nothing of how long it is)
            Some((joint, pieces)) => {
                if let Some(extent) = extent_on(s, parts, &order, joint.path)? {
                    far_row = Some((extent.spans.clone(), extent.ends.clone()));
                    if s.staggered && s.both_sides && s.spans.is_some() {
                        // from the same end as these, saved or chosen afresh
                        let asked = half_a_pitch_on(&starting_at(s, extent.start.as_ref()), run_length(joint.path));
                        let there = match extent_on(&asked, parts, &order, joint.path) {
                            Ok(Some(far)) => {
                                told.extend(far.notices.into_iter().filter(|n| matches!(n, WeldNotice::Fillet(_))));
                                (far.spans, far.ends)
                            }
                            Ok(None) => Default::default(),
                            Err(why) => {
                                told.push(WeldNotice::OtherSideNotBuilt { why: in_plain_words(&why) });
                                Default::default()
                            }
                        };
                        second = Some(edge_stack::on_pieces(joint, pieces, &there.0, &there.1));
                        far_row = Some(there);
                    }
                    asked = Some(extent.spans.iter().map(|[from, to]| to - from).sum::<f64>() * run_length(joint.path));
                    (joints, own) = edge_stack::on_pieces(joint, pieces, &extent.spans, &extent.ends);
                    told.extend(extent.notices);
                    start = extent.start;
                    // laid from the joint's last end: the start's shape is at each length's end
                    if extent.turned {
                        shapes.reverse();
                    }
                }
            }
            _ => row_not_shown(s, &mut told),
        }
    }
    // (on the other side the same row, over the notches there)
    let there = row.as_ref().zip(far_row).filter(|_| side != EdgeSide::Arrow);
    let there = there.and_then(|((run, pieces), (spans, ends))| {
        let asked = spans.iter().map(|[from, to]| to - from).sum::<f64>() * run_length(run.path);
        edge_stack::behind(pair, run, pieces, &spans, &ends).map(|far| (far, asked))
    });
    // what lies over a notch is left out and told, once for both sides
    if let Some(asked) = asked {
        let laid = there.as_ref().filter(|_| side == EdgeSide::Other).map_or(&joints, |((far, _), _)| far);
        told.extend(openings::told(1, asked, &openings::runs(laid))?.map(WeldNotice::Fillet));
        // (on both sides that is the arrow side's: more taken behind it is said beside it)
        // shortcut: in words only; upgrade when the weld list and the symbol of an edge weld have a length for each side
        if side == EdgeSide::Both
            && let Some(((far, _), asked_there)) = &there
        {
            let long = |on: &[FoundJoint]| openings::runs(on).iter().map(|run| run.length).sum::<f64>();
            let there = long(far);
            if there > TOUCH && asked_there - there > asked - long(&joints) + TOUCH {
                told.push(WeldNotice::Curved(format!(
                    "On the other side a hole or a notch takes more of the lengths: {there:.2} mm of {asked_there:.2} mm is welded there."
                )));
            }
        }
    }
    // each run's ends shaped where it stops, square where it goes on into another run, so the
    // runs join (shortcut: several runs take the shapes by each run's own direction; upgrade when
    // From/To runs over corners)
    let lay = |joints: &[FoundJoint], own: &[[Option<End>; 2]]| -> Result<Vec<crate::weld_edge::EdgeRun>> {
        let free = crate::weld_edge::free_ends(&joints.iter().map(|j| j.path).collect::<Vec<_>>());
        let mut runs = Vec::new();
        for (i, (joint, free)) in joints.iter().zip(free).enumerate() {
            let mine = own.get(i).copied().unwrap_or_default();
            let ends = [0, 1].map(|k| if free[k] { mine[k].unwrap_or(shapes[k]) } else { End::Square });
            // with no width typed, each plate's edge melted (EDGE_MELT), not a lid over the plates
            let asked = EdgeAsked { face, ends: ends.map(edge_end_of), side: EdgeSide::Arrow, width: None, melt: true };
            let edges = edge_weld_found_as(pair, joint, &asked, s, level)?;
            runs.extend(edges.into_iter().map(|edge| crate::weld_edge::EdgeRun { edge, path: joint.path, normal: joint.air, arc: joint.arc }));
        }
        Ok(runs)
    };
    let runs = if side == EdgeSide::Other { Vec::new() } else { lay(&joints, &own)? };
    // the other side: the same joints at the plates' far ends, where other runs than these meet
    let mut behind = Vec::new();
    if side != EdgeSide::Arrow {
        let (from, own) = second.unwrap_or_else(|| (joints.clone(), own.clone()));
        let near = |p: [f64; 3], q: [f64; 3]| run_length([p, q]) <= TOUCH;
        let same = |[a, b]: [[f64; 3]; 2], [c, d]: [[f64; 3]; 2]| (near(a, c) && near(b, d)) || (near(a, d) && near(b, c));
        // (without lengths: up to a notch in the far ends, and on after it)
        let clear = |joint: &FoundJoint| if asked.is_none() { edge_stack::clear_of_notches(pair, joint) } else { vec![joint.clone()] };
        let clear: Vec<Vec<FoundJoint>> = from.iter().map(clear).collect();
        let laid = || -> Result<Vec<crate::weld_edge::EdgeRun>> {
            if let Some(((far, far_own), _)) = &there {
                // (refused where all of them lie over a notch there)
                openings::told(1, 0.0, &openings::runs(far))?;
                return lay(far, far_own);
            }
            let (mut far, mut far_own) = (Vec::new(), Vec::new());
            for (i, joint) in clear.iter().enumerate().flat_map(|(i, on)| on.iter().map(move |joint| (i, joint))) {
                let joint = crate::weld_edge::far_joint(pair, joint)?;
                // (a far end picked itself has its bead already)
                if side == EdgeSide::Other || !joints.iter().any(|j| same(j.path, joint.path)) {
                    far.push(joint);
                    far_own.push(own.get(i).copied().unwrap_or_default());
                }
            }
            lay(&far, &far_own)
        };
        behind = far_or_told(s, laid(), &mut told)?;
        if asked.is_none() && !behind.is_empty() {
            told.extend(edge_stack::behind_told(&from, &clear.concat(), side == EdgeSide::Other));
        }
    }
    let mut built = edge_joined(s, runs, behind, told)?;
    for told in built.notices.iter_mut().filter(|n| round && **n == WeldNotice::AllAround) {
        *told = WeldNotice::Curved(ROUND_THE_PLATES.to_owned());
    }
    Ok((built, start))
}

/// Tells that the weld metal thickness `s` of an edge weld laid `place` is in its symbol alone.
fn depth_not_drawn(s: &WeldSettings, place: &str, told: &mut Vec<WeldNotice>) {
    if let Ok(depth) = size(s, "s") {
        told.push(WeldNotice::Curved(format!("The depth of the weld, {depth:.2} mm, is in its symbol but not drawn {place}.")));
    }
}

/// The settings of `s`, a weld along a straight run `run` long, with its row of lengths half a pitch on:
/// a staggered weld's other side.
fn half_a_pitch_on(s: &WeldSettings, run: f64) -> WeldSettings {
    let by = s.spans.as_ref().map_or(0.0, |r| r.pitch_mm / 2.0);
    let [from, length] = s.extent.unwrap_or([0.0, run]);
    WeldSettings { extent: Some([from + by, length - by]), ..s.clone() }
}

/// The other side `far` of the edge weld `s`; asked for on both sides, a refusal of it is told and the arrow
/// side stays, as a fillet's does ([`other_side_added`]).
fn far_or_told<T: Default>(s: &WeldSettings, far: Result<T>, told: &mut Vec<WeldNotice>) -> Result<T> {
    match far {
        Err(why) if s.both_sides => {
            told.push(WeldNotice::OtherSideNotBuilt { why: in_plain_words(&why) });
            Ok(T::default())
        }
        far => far,
    }
}

/// The edge weld of `runs`, its notices after `told`: picks whose runs meet end to end are one weld
/// that runs round the plates' corner (wrapped or sharp, as asked); runs that close a loop are a weld
/// all around, with no ends. The other side's runs, `behind`, are joined among themselves.
fn edge_joined(
    s: &WeldSettings,
    runs: Vec<crate::weld_edge::EdgeRun>,
    behind: Vec<crate::weld_edge::EdgeRun>,
    told: Vec<WeldNotice>,
) -> Result<BuiltWeld> {
    let mut built = BuiltWeld { bodies: Vec::new(), notices: told };
    let mut welds = crate::weld_edge::edge_welds_joined(runs, corner_of(s))?;
    let far = crate::weld_edge::edge_welds_joined(behind, corner_of(s)).map_err(WeldBuildRefusal::from);
    welds.extend(far_or_told(s, far, &mut built.notices)?);
    for (e, closed) in welds {
        built.bodies.push(e.body);
        built.notices.extend(e.notices.into_iter().map(edge_told));
        if closed {
            built.notices.push(WeldNotice::AllAround);
        }
    }
    Ok(built)
}

/// An end shape as an edge weld takes it.
fn edge_end_of(e: End) -> EdgeEnd {
    match e {
        End::Taper => EdgeEnd::Taper,
        End::Round => EdgeEnd::Round,
        _ => EdgeEnd::Square,
    }
}

/// The touching mitre a pick lies on (F1): (part, face) of the picked cut face and of the face
/// it touches, and the seam picked: `Some(true)` the inside one, `Some(false)` the outside one,
/// `None` the cut face itself picked.
fn mitre_picked(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<([(usize, usize); 2], Option<bool>)> {
    let (line, area) = (picked(s, "line", parts).ok()?, picked(s, "area", parts).ok()?);
    mitre::edge_picked(&[line, area].concat(), parts)
}

/// The seam an edge weld's pick on face `g` of `a`, or on an edge of it (`edge`), means at the mitre
/// cut `f` between one part's halves: a face beside the cut lies on the seam its bend runs into (F5);
/// an edge on the mitre's square edges stays the edge builder's (a return flange's top, SM13), but a
/// ring's top or bottom is on the ring (W118). Between two parts [`mitre::edge_picked`] asks more.
fn edge_seam(a: &Body, f: usize, g: usize, edge: bool) -> Option<bool> {
    crate::weld_mitre::seam_of(a, f, g)
        .or_else(|| if edge { crate::weld_mitre::seam_closes(a, f, g).then_some(false) } else { crate::weld_mitre::seam_round_bend(a, f, g) })
}

/// [`mitre_picked`] for `picks`: the mitre nearest the first that lies on one, its mate among the
/// parts `among` (none: any). `on` tells the seam a face of the part means at one of its cut faces.
fn mitre_of(
    picks: &[Picked],
    parts: &[(&str, &Body)],
    among: &[usize],
    on: &dyn Fn(&Body, usize, usize, bool) -> Option<bool>,
) -> Option<([(usize, usize); 2], Option<bool>)> {
    picks.iter().find_map(|p| {
        let a = parts[p.part].1;
        // the faces the pick names: an edge's two, or the face
        let named: Vec<usize> = if p.edge {
            a.edge_faces_and_points().get(p.index).map_or(Vec::new(), |(fs, _)| fs.iter().map(|&f| f as usize).collect())
        } else {
            vec![p.index]
        };
        let mut faces = named.clone();
        if !p.edge {
            // and the faces it borders: a skin picked beside the cut (F5, SM45: a bottom's flush
            // top, whose stack the edge builder reads round the bend up to the upright's top)
            for (fs, _) in a.edge_faces_and_points() {
                if fs.iter().any(|&f| f as usize == p.index) {
                    faces.extend(fs.iter().map(|&f| f as usize).filter(|&f| f != p.index));
                }
            }
        }
        let read = |f: usize| {
            let seam = if !p.edge && p.index == f { None } else { Some(named.iter().filter(|&&g| g != f).find_map(|&g| on(a, f, g, p.edge))?) };
            parts
                .iter()
                .enumerate()
                .filter(|&(i, _)| i != p.part && (among.is_empty() || among.contains(&i)))
                .flat_map(|(i, (_, b))| (0..b.face_count()).filter(move |&g| touching_mitre(a, f, b, g)).map(move |g| (i, g)))
                // (parts laid on each other are mitred in one plane: the face this cut was cut to meet)
                .min_by(|x, y| {
                    let off = |&(i, g): &(usize, usize)| crate::weld_mitre::corners_off(a, f, parts[i].1, g);
                    off(x).total_cmp(&off(y))
                })
                .map(|(i, g)| ([(p.part, f), (i, g)], seam))
        };
        // (a frame's bar is mitred at both its ends)
        let off = |f: usize| p.at.and_then(|q| a.closest_to_point(&[f], &[], q).ok().flatten()).map_or(0.0, |c| c.distance);
        let found: Vec<([(usize, usize); 2], Option<bool>)> = faces.into_iter().filter_map(read).collect();
        if found.len() < 2 { found.into_iter().next() } else { found.into_iter().min_by(|x, y| off(x.0[0].1).total_cmp(&off(y.0[0].1))) }
    })
}

/// An edge weld on a touching mitre (F1, ruling 19 Dec): the butt's bead there ([`mitre_bead`]),
/// on the arrow side, the seam the click lies nearer (outside or inside: the arrow side is the
/// side of the joint the arrowhead points to, ISO 2553:2019 4.7.2.1; F5, SM45's inside chain),
/// the other seam for the other side, both for both sides; the outside one where nothing picked
/// says where (the cut face itself picked); the gap within the standard's limit as a butt's. Only
/// the beads asked for are built. An edge picked that this seam does not run along is another seam
/// (a sharp-cornered box section's top beside its outside corner, W118): built after it.
fn edge_mitre(s: &WeldSettings, parts: &[(&str, &Body)], ([(a, f), (b, g)], seam): ([(usize, usize); 2], Option<bool>)) -> Result<BuiltWeld> {
    within_gap(s, [parts[a].1, parts[b].1], "an edge weld")?;
    // on a stretch of the seam beside a part standing on it (T241): cut there, as a butt weld is
    if s.stretch.is_some() {
        let square = WeldSettings { ends: "square".to_owned(), last_end: None, ..s.clone() };
        let at: Vec<[f64; 3]> = picked(s, "line", parts)?.iter().filter_map(|p| p.at).collect();
        let whole = mitre::sides(&square, parts, [(a, f), (b, g)], seam.unwrap_or(false), &at)?;
        let mut built = butt_to_stretch(s, parts, whole)?;
        if end_shapes(s) != [End::Square; 2] {
            built.notices.push(WeldNotice::Curved("the ends are square: another part stands on this mitre's seam".to_owned()));
        }
        return Ok(built);
    }
    let picks = [(parts[a].1, f), (parts[b].1, g)];
    let line = picked(s, "line", parts)?;
    let on: Vec<[f64; 3]> = line.iter().filter(|p| p.edge).filter_map(|p| p.at).collect();
    let other = s.side == "other";
    let mut built = mitre::sides(s, parts, [(a, f), (b, g)], seam.unwrap_or(false), &on)?;
    // (the edges picked lie on the arrow side: none is on the other side's bead, but each names its piece of the seam)
    if other {
        return edge_stack::notched::pieces_too(s, parts, built);
    }
    let mut rest = lengths::whole_of(s);
    rest.picks.remove("area");
    let Some(left) = rest.picks.get_mut("line") else { return Ok(built) };
    let had = left.len();
    let mut read = line.iter();
    left.retain(|w| {
        let off = |q: [f64; 3]| lengths::off_bead(&built.bodies, q) > lengths::ALONG;
        w.point.is_none() && read.next().is_some_and(|p| p.edge && p.at.is_some_and(off))
    });
    if left.is_empty() || left.len() == had {
        return Ok(built);
    }
    if end_shapes(s) != [End::Square; 2] && crate::weld_mitre::seam_goes_on(picks, !s.both_sides && seam.unwrap_or(false), &on) {
        (rest.ends, rest.last_end) = ("square".to_owned(), None);
        built.notices.push(WeldNotice::Curved("the ends are square where the weld goes on round the mitre's corners".to_owned()));
    }
    let (more, _) = build_current(&rest, parts)?;
    built.bodies.extend(more.bodies);
    for notice in more.notices {
        // (a path's length told is the whole weld's)
        if !matches!(notice, WeldNotice::PathLength { .. }) && !built.notices.contains(&notice) {
            built.notices.push(notice);
        }
    }
    Ok(built)
}

/// An edge weld laid along the one edge picked, where none of the flush joints found (`flush`)
/// runs along it: two plates whose ends stand apart (one proud, or leaning) make no flush joint
/// there, and the nearest one found lies elsewhere (the plates' flush far ends or bottom:
/// ED25, ED26, ED30). The picked part's end is the face of the edge away from the other part,
/// which stands across the edge's other face within the weld's reach; the other part's end is
/// its face a ray down onto it, just past its face at the joint, meets first. Built as
/// [`edge_weld_on_as`](crate::weld_edge::edge_weld_on_as) lays it: a step under the cap's height
/// filled and told, a higher one refused, a leaning end told; the other side on the plates' far
/// ends behind it, as a found joint's. `None` where the pick is not one straight edge beside
/// another part, or a flush joint found runs along it.
/// shortcut: one edge pick, whole (no From/To or lengths); upgrade when a stepped edge joint is
/// welded in lengths.
fn edge_on_pick(s: &WeldSettings, parts: &[(&str, &Body)], asked: &EdgeAsked, flush: &[FoundJoint], level: Level) -> Option<Result<BuiltWeld>> {
    let (line, area) = (picked(s, "line", parts).ok()?, picked(s, "area", parts).ok()?);
    let ([p], []) = (&line[..], &area[..]) else { return None };
    let q = p.at.filter(|_| p.edge)?;
    let a = parts[p.part].1;
    let edges = a.edge_faces_and_points();
    let (faces, points) = edges.get(p.index)?;
    let start = points.first().map(|v| [v.x, v.y, v.z])?;
    let end = points.last().map(|v| [v.x, v.y, v.z])?;
    let t = vunit(vsub(end, start))?;
    let off_line = |x: [f64; 3]| {
        let w = vsub(x, start);
        let o = vsub(w, vscale(t, dot(w, t)));
        dot(o, o).sqrt()
    };
    // straight, and no flush joint found on its line (one found on part of it builds as ever)
    if points.iter().any(|v| off_line([v.x, v.y, v.z]) > 1e-6) || flush.iter().any(|j| j.path.iter().all(|&x| off_line(x) < OFF_JOINT)) {
        return None;
    }
    let [f, g] = faces[..] else { return None };
    let normal = |f: u32| a.face_plane_normal(f as usize).ok().flatten().map(|n| n.value);
    let reach = crate::weld_joints::max_gap(s, None).map_or(DEFAULT_REACH_MM, |g| g.mm.max(DEFAULT_REACH_MM));
    // the face of the edge the other part stands across: a ray out of it, from just inside the
    // picked part (deeper where the other part's end lies lower), meets the other part
    let mut across = None;
    'look: for (side, own) in [(f, g), (g, f)] {
        let (Some(m), Some(n)) = (normal(side), normal(own)) else { continue };
        for depth in [OFF_JOINT, reach] {
            let from = vsub(vsub(q, vscale(n, depth)), vscale(m, OFF_JOINT / 2.0));
            for (i, (_, other)) in parts.iter().enumerate().filter(|(i, _)| *i != p.part) {
                // a part the kernel casts no ray through (a mesh body) stands across nothing
                let Ok(hits) = other.face_hits_by_ray(from, m) else { continue };
                if let Some(hit) = hits.first().filter(|h| h.distance <= reach + OFF_JOINT / 2.0) {
                    across = Some((i, own as usize, n, m, hit.distance - OFF_JOINT / 2.0));
                    break 'look;
                }
            }
        }
    }
    let (b, own, n, m, gap) = across?;
    let other = parts[b].1;
    let r = other.exact_bounds().ok()?;
    // from beyond the other part: it lies within reach of the pick
    let far = cad_geom::space_points::sides_past(1.0 + reach, r.min, r.max);
    let from = vadd(vadd(q, vscale(m, gap + OFF_JOINT / 5.0)), vscale(n, far));
    let down = other.face_hits_by_ray(from, vscale(n, -1.0)).ok()?;
    let other_end = down.first()?.face;
    let on = |part: usize, face: usize| crate::weld_joints::PartFace { part, face };
    let joint = FoundJoint {
        kind: JointKind::Flush,
        faces: [on(0, own), on(1, other_end)],
        edge: (0, p.index),
        path: [start, end],
        arc: None,
        gap: [gap; 2],
        air: n,
    };
    let lay = |side: EdgeSide| edge_weld_found_as([a, other], &joint, &EdgeAsked { side, ..*asked }, s, level);
    let built = || -> Result<BuiltWeld> {
        let mut built = BuiltWeld { bodies: Vec::new(), notices: vec![WeldNotice::PathLength { length: run_length(joint.path) }] };
        let mut welds = if asked.side == EdgeSide::Other { Vec::new() } else { lay(EdgeSide::Arrow)? };
        if asked.side != EdgeSide::Arrow {
            welds.extend(far_or_told(s, lay(EdgeSide::Other).map_err(WeldBuildRefusal::from), &mut built.notices)?);
        }
        for e in welds {
            built.bodies.push(e.body);
            built.notices.extend(e.notices.into_iter().map(edge_told));
        }
        Ok(built)
    };
    Some(built())
}

fn surfaced(s: &WeldSettings, parts: &[(&str, &Body)], level: Level) -> Result<BuiltWeld> {
    let _span = solidcraft_profile::span("weld", "surfaced");
    // (faces only: an edge's point lies on two faces, and the wrong one could be surfaced)
    let area: Vec<Picked> = picked(s, "area", parts)?.into_iter().filter(|p| !p.edge).collect();
    let [part] = named(&[&area])[..] else {
        return Err(WeldBuildRefusal::Picks("a surfacing weld needs face picks on one part in `area`"));
    };
    let points = area.iter().map(at).collect::<Result<Vec<_>>>()?;
    let rows = s.size.get("w").map(|&width| Rows { width, overlap: s.overlap.map_or(ROW_OVERLAP, |o| o / width), along: None });
    let style = SurfacingStyle { thickness: size(s, "t")?, layers: surfacing_layers(s), edges: LayerEdges::Rounded, rows };
    let f = surfacing(parts[part].1, &points, None, &style, s, level)?;
    Ok(BuiltWeld { bodies: f.layers, notices: f.notices.into_iter().map(WeldNotice::Surfacing).collect() })
}

fn stud(s: &WeldSettings, parts: &[(&str, &Body)], level: Level) -> Result<BuiltWeld> {
    let _span = solidcraft_profile::span("weld", "stud");
    // several studs (pg-guide-s2 ST10: a row, each stud's foot clicked in turn, or a point
    // each): a collar on each, built as that stud picked alone would be
    let rings = s.picks.get("ring").map_or(&[][..], Vec::as_slice);
    let points = s.picks.get("point").map_or(&[][..], Vec::as_slice);
    let studs = rings.iter().enumerate().all(|(i, p)| p.body.is_some() && rings[..i].iter().all(|q| q.body != p.body));
    let (group, each): (&str, Vec<&WeldPick>) = if rings.len() > 1 && studs {
        ("ring", rings.iter().collect())
    } else if rings.is_empty() {
        ("point", points.iter().filter(|p| p.point.is_some()).collect())
    } else {
        ("ring", Vec::new())
    };
    if each.len() > 1 {
        let mut built = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
        for pick in each {
            let mut one = s.clone();
            // (a face picked with the points stays: the face they stand on)
            let kept = if group == "point" { points.iter().filter(|p| p.point.is_none()).cloned().collect() } else { Vec::new() };
            one.picks.insert(group.to_owned(), kept.into_iter().chain([pick.clone()]).collect());
            let stud = stud(&one, parts, level)?;
            built.bodies.extend(stud.bodies);
            built.notices.extend(stud.notices);
        }
        return Ok(built);
    }
    let ring = picked(s, "ring", parts)?;
    let base = picked(s, "point", parts)?.into_iter().chain(picked(s, "area", parts)?).find(|p| !p.edge && ring.iter().all(|r| r.part != p.part));
    // a flat face clicked and nothing else: a stud of size `d` placed at the click; a point
    // picked (a vertex, a sketch point) and nothing else: a stud placed at it, on the face it is on
    let lone_flat = matches!(ring[..], [r] if !r.edge && parts[r.part].1.planar_face(r.index).is_some());
    let (ring, base) = if base.is_none() && lone_flat { (Vec::new(), ring.first().copied()) } else { (ring, base) };
    let base = base.or_else(|| {
        let q = *fixed(s, "point").first().filter(|_| ring.is_empty())?;
        let part = (0..parts.len()).find(|&i| distance_within(parts[i].1, q, TOUCH) <= TOUCH)?;
        let index = parts[part].1.face_within(q.into(), TOUCH).ok().flatten()?;
        Some(Picked { part, index, at: Some(q), edge: false })
    });
    // the stud alone picked: it stands on the part nearest its pick, on that part's nearest face
    let base = base.or_else(|| {
        let r = ring.first()?;
        let q = r.at?;
        (0..parts.len())
            .filter(|&i| i != r.part && !box_beyond(parts[i].1, q, BELOW_REACH))
            .filter_map(|i| parts[i].1.nearest_face(q.into()).map(|(d, f)| (i, d, f)))
            .filter(|&(_, d, _)| d <= BELOW_REACH)
            .min_by(|x, y| x.1.total_cmp(&y.1))
            .map(|(part, _, index)| Picked { part, index, at: Some(q), edge: false })
    });
    // its side clicked far up a tall stud (or its foot sunk into the face, ST14): the part nearest
    // the ends of the side's edges, where its foot is
    let base = base.or_else(|| {
        let r = ring.first().filter(|r| !r.edge)?;
        let feet: Vec<[f64; 3]> = parts[r.part]
            .1
            .edge_faces_and_points()
            .into_iter()
            .filter(|(fs, _)| fs.contains(&(r.index as u32)))
            .flat_map(|(_, pts)| pts.into_iter().map(|v| [v.x, v.y, v.z]))
            .collect();
        feet.iter()
            .flat_map(|&q| {
                (0..parts.len())
                    .filter(move |&i| i != r.part && !box_beyond(parts[i].1, q, BELOW_REACH))
                    .filter_map(move |i| parts[i].1.nearest_face(q.into()).map(|(d, f)| (i, d, f, q)))
            })
            .filter(|&(_, d, _, _)| d <= BELOW_REACH)
            .min_by(|x, y| x.1.total_cmp(&y.1))
            .map(|(part, _, index, q)| Picked { part, index, at: Some(q), edge: false })
    });
    let Some(base) = base else {
        // the stud alone picked, a part under its foot farther than it may stand off: told by
        // its gap (ST13), not as no face
        let gap = ring.first().and_then(|r| {
            let q = r.at?;
            (0..parts.len())
                .filter(|&i| i != r.part && !box_beyond(parts[i].1, q, NEIGHBOUR_REACH))
                .filter_map(|i| parts[i].1.nearest_face(q.into()).map(|(d, _)| d))
                .filter(|&d| d <= NEIGHBOUR_REACH)
                .min_by(f64::total_cmp)
        });
        if let Some(gap) = gap {
            return Err(WeldBuildRefusal::TooFarApart {
                gap,
                max: BELOW_REACH,
                what: "a stud weld",
                standard: "the stud's foot stands on the part's face: no standard bridges a gap under it",
            });
        }
        return Err(WeldBuildRefusal::Picks("a stud weld needs the face it stands on in `point` or `area`"));
    };
    // (785, capacitor discharge drawn arc, is like short-cycle drawn arc for 3 to 10 mm studs:
    // ISO 14555:2017 A.2.1.2 c), ST06)
    let process = match s.process.as_deref() {
        Some(p) if p.starts_with("784") || p.starts_with("785") => StudProcess::ShortCycle,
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

/// The weld type picks on two parts mean, from the joints found between them (the Weld panel
/// picks it as the parts are clicked): the face rising from an inside corner, or its edge, a
/// fillet; a face beside a flush joint, or its edge, a butt weld when the parts lie side by side
/// and an edge weld when they stand face to face; flat faces of both, square to one direction and
/// at no joint picked, a spot weld on lapped sheets. `picked`: (part 0 or 1, record index, edge).
/// None: the picks name none of these.
pub fn joint_weld_type(parts: [&Body; 2], picked: &[(usize, usize, bool)]) -> Option<&'static str> {
    let has = |part: usize, index: usize, edge: bool| picked.contains(&(part, index, edge));
    let joints = find_joints(parts, DEFAULT_REACH_MM).ok()?;
    for j in joints.iter().filter(|j| j.kind == JointKind::InsideCorner) {
        let rising = j.faces[1];
        if has(rising.part, rising.face, false) || has(j.edge.0, j.edge.1, true) {
            return Some("fillet");
        }
    }
    for j in joints.iter().filter(|j| j.kind == JointKind::Flush) {
        if j.faces.iter().any(|f| has(f.part, f.face, false)) || has(j.edge.0, j.edge.1, true) {
            return Some(if standing_face_to_face(parts[j.faces[0].part], j) { "edge" } else { "butt" });
        }
    }
    // the outer edge of a sheet's or a flange's tip, as near the joint as a joint is looked for: the
    // edge weld over both tips
    let on_tip = |j: &FoundJoint| {
        picked.iter().filter(|p| p.2).any(|&(part, index, _)| {
            let of_tip = |f: [u32; 2]| j.faces.iter().any(|t| t.part == part && f.contains(&(t.face as u32)));
            parts.get(part).is_some_and(|b| {
                b.topology().edge_face_pair(index).is_some_and(of_tip)
                    && b.edge_faces_and_points().get(index).is_some_and(|(_, points)| {
                        let (Some(s), Some(e)) = (points.first(), points.last()) else { return false };
                        j.path.iter().all(|&q| to_segment(q, [[s.x, s.y, s.z], [e.x, e.y, e.z]]) <= DEFAULT_REACH_MM)
                    })
            })
        })
    };
    if joints.iter().any(|j| j.kind == JointKind::Flush && on_tip(j) && standing_face_to_face(parts[j.faces[0].part], j)) {
        return Some("edge");
    }
    // flat faces of both parts square to one direction: level with each other, plates side by
    // side (a butt weld across a gap too wide for a joint to be found); at different levels,
    // lapped sheets (a spot weld)
    let plane = |part: usize, index: usize| {
        let p = parts.get(part)?.planar_face(index)?;
        let n = cross([p.x.x, p.x.y, p.x.z], [p.y.x, p.y.y, p.y.z]);
        let len = dot(n, n).sqrt();
        (len > 0.0).then(|| (n.map(|c| c / len), [p.origin.x, p.origin.y, p.origin.z]))
    };
    if picked.iter().any(|p| p.2) {
        return None;
    }
    let faces: Vec<_> = picked.iter().map(|&(part, index, _)| (part, plane(part, index))).collect();
    let both = faces.iter().any(|f| f.0 == 0) && faces.iter().any(|f| f.0 == 1);
    let (n, o) = faces.first().and_then(|f| f.1)?;
    let square = faces.iter().all(|f| f.1.is_some_and(|(m, _)| dot(n, m).abs() > 0.999));
    if !(both && square) {
        return None;
    }
    let level = faces.iter().all(|f| f.1.is_some_and(|(_, q)| dot(n, [q[0] - o[0], q[1] - o[1], q[2] - o[2]]).abs() <= TOUCH));
    Some(if level { "butt" } else { "spot" })
}

/// How far blended toes run out over the plates when the weld gives no overlap (mm).
const BLEND_OVERLAP: f64 = 2.0;

/// How far from a single pick the parts it may be welded to are looked for (mm).
pub(crate) const NEIGHBOUR_REACH: f64 = 25.0;

/// The weld type the picks mean ([`joint_weld_type`]): `picks` are (part name, record index,
/// edge, point picked) among `parts`. Picks on one part only: the joint they name with a part
/// near the first pick, if any, the nearest that makes one ([`type_beside`]).
pub fn weld_type_for(parts: &[(&str, &Body)], picks: &[(&str, usize, bool, [f64; 3])]) -> Option<&'static str> {
    let _span = solidcraft_profile::span("weld", "weld_type_for");
    let part_of = |name: &str| parts.iter().position(|(n, _)| *n == name);
    let mut named: Vec<usize> = Vec::new();
    for p in picks {
        let i = part_of(p.0)?;
        if !named.contains(&i) {
            named.push(i);
        }
    }
    let on = |a: usize, b: usize| -> Vec<(usize, usize, bool)> {
        picks
            .iter()
            .filter_map(|p| match part_of(p.0) {
                Some(i) if i == a => Some((0, p.1, p.2)),
                Some(i) if i == b => Some((1, p.1, p.2)),
                _ => None,
            })
            .collect()
    };
    // one edge of the gap round a flush tab in a slot: the square butt weld that fills the gap
    // (ISO 9692-1:2004 Table 1 ref. 1.2; pg2, 12 Dec), not an edge weld's cap over the plate
    if let [p] = picks
        && p.2
        && let Some(part) = part_of(p.0)
        && slot_at_edge(parts, &Picked { part, index: p.1, at: Some(p.3), edge: true }).is_some()
    {
        return Some("butt");
    }
    // the sides of two round bars that cross: the fillet round the crossing (W142)
    let faces: Vec<Picked> = picks.iter().filter_map(|p| Some(Picked { part: part_of(p.0)?, index: p.1, at: Some(p.3), edge: p.2 })).collect();
    if crossing::crossing(&faces, parts).is_some() {
        return Some("fillet");
    }
    // the side of a ring lying on a plate, or a bar's sawn off against a round one: its fillet (B19-13, B30-3)
    if lying_ring::found(&faces, parts).is_some() || !sawn::found(&faces, parts).0.is_empty() {
        return Some("fillet");
    }
    // a wall of a slot with a tab standing in it: the gap or the slot filled round the tab (W140)
    if let Some(told) = faces.iter().find_map(|p| tabbed_slot_wall(parts, p)) {
        return Some(told);
    }
    // the heel of a bend lying on another part, clicked on the bend or an edge of it: the fillet in
    // its curve (B37-U3)
    if faces.iter().any(|p| bends::names_heel(p, parts)) {
        return Some("fillet");
    }
    // a face looking across a gap at another part (a bevel, a groove's wall, a square end, a
    // tube's bevelled end) and none of its part's two large sides: a butt weld in that groove,
    // whatever else is picked
    let across = |p: &(&str, usize, bool, [f64; 3])| {
        // (a round face of a groove by how high the other part lies over it, wherever it is clicked:
        // a disc's or its hole's bevel in a 90° V was a plug weld, or with both picked a fillet)
        !p.2 && part_of(p.0).is_some_and(|i| {
            !two_largest(parts[i].1).contains(&p.1)
                && ((!matches!(face_surface(parts[i].1, p.1), None | Some(FaceSurface::Plane { .. } | FaceSurface::Cylinder { .. }))
                    && lies_over(parts, i, p.1, p.3, 0.0))
                    || looks_across(parts, i, p.1, p.3))
        })
    };
    // a face or an edge of a groove cut between two plates side by side, touching at its root or a
    // 90° V, which the look across above does not tell (W132): never the fillet of the inside
    // corner two touching bevels make
    let in_cut = |p: &(&str, usize, bool, [f64; 3])| part_of(p.0).is_some_and(|i| in_a_cut_groove(parts, i, p.1, p.2, p.3));
    if picks.iter().any(across) || picks.iter().any(in_cut) {
        return Some("butt");
    }
    // a rounded corner, a disc's rim or a hole's edge, flush with those of a part lying flat on it:
    // an edge weld, not the fillet round a foot (W311)
    if faces.iter().any(|p| edge_round::stacked(parts, p)) {
        return Some("edge");
    }
    // a curved face (a rod's or a tube's side) and another part: a fillet round it, whatever
    // flat joint lies under its foot
    let round = picks.iter().any(|p| !p.2 && part_of(p.0).is_some_and(|i| parts[i].1.planar_face(p.1).is_none()));
    if round && named.len() >= 2 {
        return Some("fillet");
    }
    // a round edge whose flat face lies on another part (a tube's or a rod's foot): the fillet
    // round it, whatever part beside it has an edge flush with the foot (W117: a gusset cut round
    // the tube gave an edge weld)
    // (whether another part lies just past `at` on part `i`, the way `n`)
    let under = |i: usize, at: [f64; 3], n: [f64; 3]| {
        let q = vadd(at, vscale(n, 0.1));
        (0..parts.len())
            .filter(|&o| o != i && !box_beyond(parts[o].1, q, 0.0))
            .any(|o| matches!(parts[o].1.classify_point(q.into()), Ok(solidcraft_kernel::PointClass::Inside)))
    };
    let round_foot = |p: &(&str, usize, bool, [f64; 3])| {
        let Some(i) = part_of(p.0).filter(|_| p.2) else { return false };
        let body = parts[i].1;
        if matches!(body.edge_curve_kind(p.1), EdgeCurveKind::Line | EdgeCurveKind::Polyline) {
            return false;
        }
        let faces = body.topology().edge_face_pair(p.1);
        faces.is_some_and(|faces| faces.iter().any(|&f| body.face_plane_normal(f as usize).ok().flatten().is_some_and(|n| under(i, p.3, n.value))))
    };
    // a round side whose end stands on another part (a tube's, a rod's, a coped branch's)
    let round_side = |p: &(&str, usize, bool, [f64; 3])| {
        let Some(i) = part_of(p.0).filter(|_| !p.2) else { return false };
        let body = parts[i].1;
        matches!(face_surface(body, p.1), Some(FaceSurface::Cylinder { .. }))
            && body.edge_faces_and_points().iter().filter(|(fs, _)| fs.contains(&(p.1 as u32))).any(|(fs, pts)| {
                let Some(&q) = pts.get(pts.len() / 2) else { return false };
                fs.iter().map(|&f| f as usize).filter(|&f| f != p.1).any(|f| {
                    let n = body.face_normal_at(f, q).ok().flatten();
                    n.is_some_and(|n| under(i, [q.x, q.y, q.z], [n.x, n.y, n.z]))
                })
            })
    };
    if named.len() == 1 && picks.iter().any(round_foot) {
        return Some("fillet");
    }
    let stands_in_slot = |plate: usize, tab: usize| {
        let on_plate = |f: &usize| picks.iter().any(|p| !p.2 && p.1 == *f && part_of(p.0) == Some(plate));
        // (faces square to the slot's way up alone: the plate's top and the tab's side are a fillet)
        let level = |up: [f64; 3]| {
            let normal = |p: &(&str, usize, bool, [f64; 3])| parts[part_of(p.0)?].1.face_plane_normal(p.1).ok().flatten().map(|n| n.value);
            picks.iter().all(|p| !p.2 && normal(p).is_some_and(|n| dot(n, up).abs() > 0.999))
        };
        holes_over(parts, plate, tab).is_some_and(|holes| holes.iter().any(|h| h.standing && level(h.up) && h.ends.iter().any(on_plate)))
    };
    let found = match named[..] {
        // the plate and the tabs in its slots, clicked in any order: two tabs clicked first lie side
        // by side, a butt weld (W140)
        [_, _, _, ..] if named.iter().any(|&a| named.iter().any(|&b| a != b && stands_in_slot(a, b))) => Some("plug"),
        [a, b, ..] => match joint_weld_type([parts[a].1, parts[b].1], &on(a, b)) {
            // the plate round a slot and the tab standing in it below its top (TS07): the slot
            // filled, not two lapped sheets, nor a fillet between the tab's top and the slot's wall
            Some("spot" | "fillet") if stands_in_slot(a, b) || stands_in_slot(b, a) => Some("plug"),
            // a tube's foot picked with the edge of a gusset cut round it (W117)
            Some("edge" | "butt") if picks.iter().any(round_foot) => Some("fillet"),
            told => told,
        },
        [a] => {
            let at = picks.first()?.3;
            (0..parts.len())
                .filter(|&o| o != a && distance_within(parts[o].1, at, NEIGHBOUR_REACH) <= NEIGHBOUR_REACH)
                .find_map(|o| joint_weld_type([parts[a].1, parts[o].1], &on(a, o)))
        }
        [] => None,
    };
    // no joint named: a curved face (a rod's side) and a face of another part, a fillet around
    // it; a curved face of one part alone (a hole's wall), a plug weld; edges of one part alone,
    // a fillet in its inside corner. Flat faces of one part alone name no type (spot, seam and
    // surfacing all start so): the type chosen stays.
    found.or_else(|| {
        // the outside corner of two mitred ends (a frame, two mitred angles): no inside corner and no
        // faces level with each other there, but the seam an edge weld runs along (F1, B23-U7)
        if faces.iter().any(|p| on_outside_seam(parts, p)) {
            return Some("edge");
        }
        let curved = picks.iter().any(|p| !p.2 && part_of(p.0).is_some_and(|i| parts[i].1.planar_face(p.1).is_none()));
        // a flat face of one part looking across a gap at a part beside it (a bevel, a groove's
        // wall): a butt weld in the groove between them
        if let [a] = named[..]
            && !curved
            && picks.iter().any(|p| {
                !p.2 && part_of(p.0) == Some(a)
                    && (looks_across(parts, a, p.1, p.3) || (!two_largest(parts[a].1).contains(&p.1) && lies_over(parts, a, p.1, p.3, 0.05)))
            })
        {
            return Some("butt");
        }
        // a flat face of one part across a slit from another of its own facing it (a seam's two
        // ends, a folded box's mitre at its rim: SM13, F15): a butt weld filling the slit
        if let [a] = named[..]
            && !curved
            && picks.iter().any(|p| !p.2 && part_of(p.0) == Some(a) && slit_across(parts, a, p.1, p.3))
        {
            return Some("butt");
        }
        // a flat face of a sheet with another part standing on its edge under the click (a web
        // under a skin): a seam weld through the sheet into it, a stake weld
        if let [a] = named[..]
            && !curved
            && picks.iter().all(|p| !p.2)
            && let Some(first) = picks.first()
            && web_under(parts, a, first.1, first.3).is_some()
        {
            return Some("seam");
        }
        match (named.len(), curved) {
            (0, _) => None,
            // a hole's wall over another part: a plug or slot weld; any other round face of one
            // part (a pipe's bevel at a 90° V, which `looks_across` cannot tell) with a part
            // across a gap from it: a butt weld in that groove
            (1, true) if picks.iter().any(|p| !p.2 && part_of(p.0).is_some_and(|i| hole_wall(parts, i, p.1, p.3))) => Some("plug"),
            // (not a groove with the part it stands on, a little below the click: W117)
            (1, true) if picks.iter().any(round_side) || faces.iter().any(|p| !side_foot::feet(p, parts).is_empty()) => Some("fillet"),
            (1, true) => {
                let (a, at) = (named[0], picks.first()?.3);
                (0..parts.len())
                    .filter(|&o| o != a)
                    .any(|o| {
                        let d = distance_within(parts[o].1, at, NEIGHBOUR_REACH);
                        d > TOUCH && d <= NEIGHBOUR_REACH
                    })
                    .then_some("butt")
            }
            (_, true) => Some("fillet"),
            (1, false) if picks.iter().any(|p| p.2) => Some("fillet"),
            _ => None,
        }
    })
}

/// Whether the edge picked as `p` is the outside seam of a touching mitre with another part: beside
/// the cut face, where its own part comes to a sharp edge ([`crate::weld_mitre::seam_of`]).
fn on_outside_seam(parts: &[(&str, &Body)], p: &Picked) -> bool {
    let body = parts[p.part].1;
    let Some([f, g]) = body.topology().edge_face_pair(p.index).filter(|_| p.edge) else { return false };
    let meets = |cut: usize| {
        let mut others = parts.iter().enumerate().filter(|(i, _)| *i != p.part).map(|(_, (_, other))| *other);
        others.any(|other| (0..other.face_count()).any(|k| touching_mitre(body, cut, other, k)))
    };
    [(f as usize, g as usize), (g as usize, f as usize)]
        .into_iter()
        .any(|(cut, skin)| crate::weld_mitre::seam_of(body, cut, skin) == Some(false) && meets(cut))
}

/// Why a pick of a mixed selection makes no weld ([`welds_for`]).
pub const NAMES_NO_WELD: &str = "no joint with another part is found at this pick.";

/// The welds a view selection of joints of different types makes, all at one OK (#24180 W7, his
/// choice A, 14 Dec): each a type and the indices of the picks it takes, in the order first
/// picked, and the picks left out with why. `picks` as for [`weld_type_for`]; one with no part
/// name ("") is a sketch point, a fixed point, and the points together make one spot weld. A
/// pick that names a type by itself keeps it; one that names none goes with another such pick
/// where the two name one together (the two faces of a corner stay one joint). Picks of one type
/// make one weld, but a fillet's make one weld per connected run (`fillet_runs`).
pub fn welds_for(parts: &[(&str, &Body)], picks: &[(&str, usize, bool, [f64; 3])]) -> (Vec<(&'static str, Vec<usize>)>, Vec<(usize, &'static str)>) {
    fn add(welds: &mut Vec<(&'static str, Vec<usize>)>, kind: &'static str, taken: &[usize]) {
        match welds.iter_mut().find(|w| w.0 == kind) {
            Some(w) => w.1.extend_from_slice(taken),
            None => welds.push((kind, taken.to_vec())),
        }
    }
    let _span = solidcraft_profile::span("weld", "welds_for");
    let mut welds: Vec<(&'static str, Vec<usize>)> = Vec::new();
    let mut lone = Vec::new();
    for (i, p) in picks.iter().enumerate() {
        if p.0.is_empty() {
            add(&mut welds, "spot", &[i]);
        } else if let Some(kind) = weld_type_for(parts, std::slice::from_ref(p)) {
            add(&mut welds, kind, &[i]);
        } else {
            lone.push(i);
        }
    }
    // pick `j`'s part lies within reach of pick `i` (a face far off names no joint with it, even
    // where the two would read as plates side by side)
    let near = |i: usize, j: usize| {
        let part = parts.iter().position(|(n, _)| *n == picks[j].0);
        part.is_some_and(|o| distance_within(parts[o].1, picks[i].3, NEIGHBOUR_REACH) <= NEIGHBOUR_REACH)
    };
    let mut paired = vec![false; lone.len()];
    let mut left = Vec::new();
    for a in 0..lone.len() {
        if paired[a] {
            continue;
        }
        let i = lone[a];
        // the other face of a joint whose first face names it: that weld takes it, if it keeps
        // its type
        let joins = welds.iter().position(|(kind, taken)| {
            taken.iter().any(|&j| near(i, j)) && {
                let with: Vec<_> = taken.iter().chain([&i]).map(|&j| picks[j]).collect();
                weld_type_for(parts, &with) == Some(*kind)
            }
        });
        if let Some(w) = joins {
            welds[w].1.push(i);
            continue;
        }
        let together = |b: usize| Some((b, weld_type_for(parts, &[picks[i], picks[lone[b]]])?));
        let mate = (a + 1..lone.len()).filter(|&b| !paired[b] && near(i, lone[b])).find_map(together);
        match mate {
            Some((b, kind)) => {
                paired[b] = true;
                add(&mut welds, kind, &[i, lone[b]]);
            }
            // (the other face of a joint that a pick beside it names already: nothing is left out)
            None if welds.iter().any(|(kind, taken)| {
                taken.iter().any(|&j| (near(i, j) || near(j, i)) && weld_type_for(parts, &[picks[j], picks[i]]) == Some(*kind))
            }) => {}
            None => left.push((i, NAMES_NO_WELD)),
        }
    }
    // a fillet on joints that do not connect: a weld and a symbol each (F13, his ruling 19 Dec)
    let mut welds: Vec<(&'static str, Vec<usize>)> = welds
        .into_iter()
        .flat_map(|(kind, taken)| {
            let runs = if kind == "fillet" { fillet_runs(parts, picks, &taken) } else { vec![taken] };
            runs.into_iter().map(move |run| (kind, run))
        })
        .collect();
    for w in &mut welds {
        w.1.sort_unstable();
    }
    welds.sort_by_key(|w| w.1.first().copied());
    (welds, left)
}

/// `taken` (one fillet's picks, as [`welds_for`] has them) split into the runs they lie on. Two
/// picks are on one run where they are on one part, name one joint, their edges meet end to end, or their joints
/// share a face and their other faces lie on one part standing on it (its two sides, round its
/// corner; not a part's own inside corners). A pick whose joint is not read joins every other.
/// shortcut: one part standing on another in several places (a comb on a plate) reads as one
/// run; compare the joints' lines if such picks must split.
fn fillet_runs(parts: &[(&str, &Body)], picks: &[(&str, usize, bool, [f64; 3])], taken: &[usize]) -> Vec<Vec<usize>> {
    if taken.len() < 2 {
        return vec![taken.to_vec()];
    }
    let mut read: Vec<Option<([(usize, usize); 2], Option<[[f64; 3]; 2]>)>> = taken
        .iter()
        .map(|&i| {
            let &(name, index, edge, at) = picks.get(i)?;
            let part = parts.iter().position(|(n, _)| *n == name)?;
            let pick = one_face::near_the_joint(side_foot::by_feet(vec![Picked { part, index, at: Some(at), edge }], parts), parts);
            let joint = fillet_joints(&pick, parts).0.into_iter().next()?;
            let on = joint_faces(&joint, parts)?.1;
            let mut key = [(on[0].0, on[0].1), (on[1].0, on[1].1)];
            key.sort_unstable();
            let ends = edge
                .then(|| parts[part].1.edge_faces_and_points().get(index).and_then(|(_, p)| Some([p.first()?, p.last()?].map(|v| [v.x, v.y, v.z]))))
                .flatten();
            Some((key, ends))
        })
        .collect();
    // a face of a picked edge's own joint goes with that edge, wherever it was clicked (W348)
    let by_edges: Vec<[(usize, usize); 2]> = read.iter().flatten().filter(|(_, ends)| ends.is_some()).map(|(key, _)| *key).collect();
    for (own, &i) in read.iter_mut().zip(taken) {
        let Some(&(name, index, false, _)) = picks.get(i) else { continue };
        let Some(part) = parts.iter().position(|(n, _)| *n == name) else { continue };
        if let Some(key) = by_edges.iter().find(|key| key.contains(&(part, index))) {
            *own = Some((*key, None));
        }
    }
    let touch = |p: &[f64; 3], q: &[f64; 3]| {
        let d = vsub(*p, *q);
        dot(d, d).sqrt() <= TOUCH
    };
    // picks on one part are one run: a box's two walls at its inside corner (SM09/SM10 faces 33
    // and 44: each face read alone names another joint, so they split and each was refused as
    // one face, 19 Dec), a rib's sides, a tube's four sides
    let part_of = |k: usize| taken.get(k).and_then(|&i| picks.get(i)).map(|p| p.0);
    let joined = |a: usize, b: usize| {
        part_of(a).is_some_and(|p| Some(p) == part_of(b))
            || match (&read[a], &read[b]) {
                (Some((ka, ea)), Some((kb, eb))) => {
                    ka == kb
                        || matches!((ea, eb), (Some(ea), Some(eb)) if ea.iter().any(|p| eb.iter().any(|q| touch(p, q))))
                        || ka.iter().any(|f| {
                            let other = |k: &[(usize, usize); 2]| k.iter().find(|g| *g != f).copied();
                            kb.contains(f) && matches!((other(ka), other(kb)), (Some(x), Some(y)) if x.0 == y.0 && x.0 != f.0)
                        })
                }
                _ => true,
            }
    };
    let mut run: Vec<usize> = (0..taken.len()).collect();
    for a in 0..taken.len() {
        for b in 0..a {
            if run[a] != run[b] && joined(a, b) {
                let (from, to) = (run[a], run[b]);
                run.iter_mut().filter(|r| **r == from).for_each(|r| *r = to);
            }
        }
    }
    let mut out: Vec<(usize, Vec<usize>)> = Vec::new();
    for (k, &i) in taken.iter().enumerate() {
        match out.iter_mut().find(|(r, _)| *r == run[k]) {
            Some((_, m)) => m.push(i),
            None => out.push((run[k], vec![i])),
        }
    }
    out.into_iter().map(|(_, m)| m).collect()
}

/// Whether face `face` of part `part` (clicked at `at`) is a wall of a hole that opens over a
/// part near it ([`crate::weld_plug::plug_holes`]): where a plug or slot weld goes.
fn hole_wall(parts: &[(&str, &Body)], part: usize, face: usize, at: [f64; 3]) -> bool {
    let near = |&o: &usize| o != part && distance_within(parts[o].1, at, NEIGHBOUR_REACH) <= NEIGHBOUR_REACH;
    let holed = |o: usize| holes_over(parts, part, o).is_some_and(|holes| holes.iter().any(|h| h.faces.contains(&face)));
    (0..parts.len()).filter(near).any(holed)
}

/// Whether the face `index` of part `part` (an edge with `edge`), clicked at `at`, is a wall of a
/// groove cut between that part and one near the click, both of them plates of the groove (not a T
/// joint's stem on its through part) and one of them bevelled, or an edge of such a wall.
fn in_a_cut_groove(parts: &[(&str, &Body)], part: usize, index: usize, edge: bool, at: [f64; 3]) -> bool {
    let body = parts[part].1;
    let faces: Vec<usize> = if edge {
        body.edge_faces_and_points().get(index).map(|(fs, _)| fs.iter().map(|&f| f as usize).collect()).unwrap_or_default()
    } else {
        vec![index]
    };
    let own = !bevels(body).is_empty();
    (0..parts.len()).filter(|&o| o != part && distance_within(parts[o].1, at, NEIGHBOUR_REACH) <= NEIGHBOUR_REACH).any(|o| {
        let other = parts[o].1;
        // (two plates with no bevel are not read: most picks are on such parts)
        if !own && bevels(other).is_empty() {
            return false;
        }
        let (Some(here), Some(there)) = (read_plate(body, other), read_plate(other, body)) else { return false };
        here.gap.iter().any(|(f, _)| faces.contains(f))
            && arrow_up(&here, &there, Some(at)).is_some_and(|up| opens_to_a_side(&here, up) || opens_to_a_side(&there, up))
    })
}

/// Whether flat face `face` of part `part` (clicked at `at`) stands face to face with another flat
/// face of the same part across a slit ([`facing_across`]), neither of them one of the part's two
/// large sides (a hem's leg under its panel), with no other part near the click (a slot over a
/// part takes a weld into that part).
fn slit_across(parts: &[(&str, &Body)], part: usize, face: usize, at: [f64; 3]) -> bool {
    if (0..parts.len()).any(|o| o != part && distance_within(parts[o].1, at, NEIGHBOUR_REACH) <= NEIGHBOUR_REACH) {
        return false;
    }
    let body = parts[part].1;
    let parallel = facing_across(body, &[face], at, DEFAULT_REACH_MM).map(|(.., across)| across);
    let Some(across) = parallel.or_else(|| end_across(body, face, at).map(|(across, _)| across)) else { return false };
    let large = two_largest(body);
    !large.contains(&face) && !large.contains(&across)
}

/// Whether the nearest other part's point nearest `at` (a point on face `face` of part `part`) lies over that
/// face, across a gap: more than [`TOUCH`] out along its normal, and at more than `lean` (a sine)
/// from the face. Across a 90° V that point is the other part's root edge, as high over the bevel
/// wherever it is clicked; a plate under a hole's wall or beside a plate's end lies at 0.
fn lies_over(parts: &[(&str, &Body)], part: usize, face: usize, at: [f64; 3], lean: f64) -> bool {
    let others = || (0..parts.len()).filter(|&o| o != part && !box_beyond(parts[o].1, at, NEIGHBOUR_REACH));
    if others().next().is_none() {
        return false;
    }
    let Some((v, n)) = on_face(parts[part].1, face, at, PICK_SNAP) else { return false };
    // (the nearest part alone: a post beside a tube is no groove with it where the plate the tube
    // stands on is nearer)
    let nearest = others().filter_map(|o| nearest_point(parts[o].1, v).map(|(d, w)| (d, w, o))).min_by(|x, y| x.0.total_cmp(&y.0));
    nearest.is_some_and(|(d, w, o)| {
        let over = dot(n, vsub(w, v));
        // (a round V of 90° or more shut at its root: that point is the root, where both bevels end,
        // level with the face: W139)
        let bevel = |b: &Body, f: usize| {
            matches!(face_surface(b, f), Some(FaceSurface::Cone { .. }))
                && b.closest_to_point(&[f], &[], w).ok().flatten().is_some_and(|c| c.distance <= TOUCH)
        };
        let shut = || over > -TOUCH && bevel(parts[part].1, face) && (0..parts[o].1.face_count()).any(|f| bevel(parts[o].1, f));
        d > TOUCH && d <= NEIGHBOUR_REACH && ((over > TOUCH && over > lean * d) || shut())
    })
}

/// Whether face `face` of part `part` looks at another part near `at` (a point on the face): a
/// millimetre out along its normal is clearly nearer that part than a millimetre in, as on a
/// bevel or a groove's wall, and not on a face that only lies beside the part.
fn looks_across(parts: &[(&str, &Body)], part: usize, face: usize, at: [f64; 3]) -> bool {
    let Some(n) = parts[part].1.face_normal_at(face, at.into()).ok().flatten() else { return false };
    let step = |t: f64| [at[0] + n.x * t, at[1] + n.y * t, at[2] + n.z * t];
    let stepped = (0..parts.len()).filter(|&o| o != part).any(|o| {
        let other = parts[o].1;
        let here = nearest_within(other, at, NEIGHBOUR_REACH);
        let off = |p: [f64; 3]| nearest_face_of(other, p).map_or(f64::INFINITY, |(d, _)| d);
        here > TOUCH && here <= NEIGHBOUR_REACH && off(step(1.0)) - off(step(-1.0)) < -1.2
    });
    if stepped {
        return true;
    }
    // a bevel of a wide V: the step above stays small there, but the face still looks towards
    // the other part from where it was clicked, and it is not one of its part's two large sides
    let body = parts[part].1;
    let n = [n.x, n.y, n.z];
    let looks = (0..parts.len()).filter(|&o| o != part).any(|o| {
        let other = parts[o].1;
        if box_beyond(other, at, NEIGHBOUR_REACH) {
            return false;
        }
        let Some((d, g)) = nearest_face_of(other, at) else { return false };
        if d <= TOUCH || d > NEIGHBOUR_REACH {
            return false;
        }
        let Some((w, _)) = on_face(other, g, at, d + 0.01) else { return false };
        vunit(vsub(w, at)).is_some_and(|dir| dot(n, dir) > 0.05)
    });
    looks && !two_largest(body).contains(&face)
}

/// Whether a seam weld's first pick lies on a skin with a web standing under it ([`web_under`]):
/// a stake weld into the web's edge ([`crate::weld_stake`]), whose Weld panel shows its own size
/// sketch and the depth into the web. False for any other weld.
pub fn seam_is_stake(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    if s.weld_type != "seam" {
        return false;
    }
    let Ok(line) = picked(s, "line", parts) else { return false };
    line.first().is_some_and(|p| !p.edge && p.at.is_some_and(|at| web_under(parts, p.part, p.index, at).is_some()))
}

/// The size a stake weld's symbol carries: its width at the faying surface (ISO 2553:2019 5.13,
/// Table 6 No. 5.3: d), as [`build_weld`] lays its zone: `w` on the skin, `s` into the web (the
/// skin's thickness when not set, Q145), tapered for a beam or resistance process, straight for
/// arc. None for any weld that is not a stake weld ([`seam_is_stake`]), or one with no width or a
/// process the build does not take.
pub fn stake_size(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<f64> {
    if s.weld_type != "seam" {
        return None;
    }
    let line = picked(s, "line", parts).ok()?;
    let p = line.first().filter(|p| !p.edge)?;
    let (_, skin) = web_under(parts, p.part, p.index, p.at?)?;
    let positive = |key: &str| s.size.get(key).copied().filter(|v| v.is_finite() && *v > 0.0);
    let w = positive("w")?;
    let shape = match heat(s).ok()? {
        Heat::Fusion(shape) => shape,
        Heat::Resistance => FusionShape::Tapered,
        Heat::Projection => return None,
    };
    Some(crate::weld_stake::faying_width(w, skin, positive("s").unwrap_or(skin), shape))
}

/// How far beside a part standing under a sheet a click on the sheet may be for a seam to be
/// laid over that part (mm).
const WEB_REACH: f64 = 5.0;

/// The part standing on its edge under face `face` of sheet `part` near `at`, a point on that
/// face (a web under a skin: the joint of a stake weld), and the sheet's thickness there. Straight through the sheet from `at`,
/// or within [`WEB_REACH`] beside it, the part touches the sheet's far side with a flat face
/// that looks back at the sheet and is none of the part's own two large sides (those touching
/// are a lapped sheet's).
fn web_under(parts: &[(&str, &Body)], part: usize, face: usize, at: [f64; 3]) -> Option<(usize, f64)> {
    let sheet = parts.get(part)?.1;
    sheet.planar_face(face)?;
    let (_, out) = on_face(sheet, face, at, 0.1)?;
    let into = vscale(out, -1.0);
    // where the line into the sheet leaves it: its far side straight under the click
    let hits = sheet.face_hits_by_ray(vadd(at, vscale(out, 0.01)), into).ok()?;
    let under = hits.iter().find(|h| h.distance > 0.01 + TOUCH)?.point;
    (0..parts.len())
        .filter(|&o| o != part)
        .find(|&o| {
            let web = parts[o].1;
            if box_beyond(web, under, WEB_REACH) {
                return false;
            }
            let Some((d, near)) = web.nearest_face(under.into()) else { return false };
            if d > WEB_REACH {
                return false;
            }
            // the part's point nearest the click lies against the sheet's far side
            let Some((edge, _)) = on_face(web, near, under, d + 0.01) else { return false };
            if dot(vsub(edge, under), into).abs() > TOUCH {
                return false;
            }
            // a little way onto the part from there, so the face found is the one against the sheet
            // and not a side face that ends at the same edge
            let probe = vunit(vsub(edge, under)).map_or(under, |dir| vadd(edge, vscale(dir, 0.2)));
            let Some((gap, g)) = web.nearest_face(probe.into()) else { return false };
            gap <= TOUCH
                && web.planar_face(g).is_some()
                && on_face(web, g, probe, 0.1).is_some_and(|(_, n)| dot(n, into) < -0.999)
                && !two_largest(web).contains(&g)
        })
        .map(|o| (o, dot(vsub(at, under), out)))
}

/// Whether two flat faces with unit normals `n` and `m` lean to each other: neither square nor
/// parallel.
fn leans(n: [f64; 3], m: [f64; 3]) -> bool {
    (SQUARE_FACE..0.999).contains(&dot(n, m).abs())
}

/// The bevels of plate `body`: its flat faces leaning off its two large sides and sharing an edge
/// with one of them (a chamfer along its edge).
fn bevels(body: &Body) -> Vec<usize> {
    let sides = two_largest(body);
    let normal = |f: usize| body.face_plane_normal(f).ok().flatten().map(|n| n.value);
    let ways: Vec<[f64; 3]> = sides.iter().filter_map(|&f| normal(f)).collect();
    if ways.is_empty() {
        return Vec::new();
    }
    faces_beside(body, &sides).into_iter().filter(|&f| normal(f).is_some_and(|n| ways.iter().any(|&m| leans(n, m)))).collect()
}

/// The middle of the stretch of a straight edge, `points` along it, that lies beside a body whose
/// edges' points are `others`: a plate may end before the other. `None` where they do not run
/// alongside each other.
fn middle_alongside(points: &[Vec3], others: &[Vec3]) -> Option<[f64; 3]> {
    let (a, b) = (points.first()?, points.last()?);
    let (a, b) = ([a.x, a.y, a.z], [b.x, b.y, b.z]);
    let u = vunit(vsub(b, a))?;
    let along = others.iter().map(|q| dot(vsub([q.x, q.y, q.z], a), u));
    let (lo, hi) = along.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), t| (lo.min(t), hi.max(t)));
    let (lo, hi) = (lo.max(0.0), hi.min(dot(vsub(b, a), u)));
    (hi - lo > TOUCH).then(|| vadd(a, vscale(u, (lo + hi) / 2.0)))
}

/// The two largest faces of `body`: a plate's two sides. A bevel as large as a side (a bar 20 wide
/// and 10 thick chamfered right through) is none: the face opposite the largest one is.
fn two_largest(body: &Body) -> Vec<usize> {
    let mut faces: Vec<(f64, usize)> = (0..body.face_count()).map(|f| (body.face_area(f).ok().flatten().unwrap_or(0.0), f)).collect();
    faces.sort_by(|x, y| y.0.total_cmp(&x.0));
    let normal = |f: usize| body.face_plane_normal(f).ok().flatten().map(|n| n.value);
    if let [(_, first), (_, second), ..] = faces[..]
        && let (Some(n), Some(m)) = (normal(first), normal(second))
        && leans(n, m)
        && let Some(back) = faces.iter().map(|&(_, f)| f).find(|&f| normal(f).is_some_and(|k| dot(n, k) < -0.999))
        && faces_beside(body, &[back]).contains(&second)
    {
        return vec![first, back];
    }
    round_groove::sides_past_a_bevel(body, &faces).unwrap_or_else(|| faces.into_iter().take(2).map(|(_, f)| f).collect())
}

/// How near the other plate a groove face must come (mm).
const GROOVE_REACH: f64 = 60.0;

/// One side of a plate's groove: its outer face there, and its groove faces from that face on.
type GrooveSide = (usize, Vec<usize>);

/// What one plate shows of a groove.
#[derive(Clone)]
struct PlateRead {
    /// Each groove face with its edges' points and each point's distance from the other plate.
    gap: Vec<(usize, Vec<([f64; 3], f64)>)>,
    /// The faces beside the groove faces, the plate's ends left out: the face, its normal, how
    /// wide the groove is where they meet, and its middle (round an axis: the point of it the
    /// normal is taken at).
    beside: Vec<(usize, [f64; 3], f64, [f64; 3])>,
    /// Each flat groove face: the face, its normal and a point of it.
    flat: Vec<(usize, [f64; 3], [f64; 3])>,
    /// A joint that runs round an axis (tubes end to end): a point on the axis and its direction.
    round: Option<([f64; 3], [f64; 3])>,
}

/// How far a flat groove face may look to a side and still stand square to its plate: the sine
/// of its lean, about 1°.
const SQUARE_FACE: f64 = 0.02;

/// The arrow side's direction of a groove: one way for flat plates; for tubes end to end, out
/// from their axis (`sign` 1) or in to it (-1), all the way round.
#[derive(Clone, Copy)]
enum Up {
    Along([f64; 3]),
    Round { origin: [f64; 3], axis: [f64; 3], sign: f64 },
}

impl Up {
    /// How high `p` lies towards the arrow side.
    fn level(self, p: [f64; 3]) -> f64 {
        match self {
            Up::Along(up) => dot(p, up),
            Up::Round { origin, axis, sign } => {
                let out = from_axis(origin, axis, p);
                sign * dot(out, out).sqrt()
            }
        }
    }

    /// How far a face with normal `n` at its point `p` looks to the arrow side: 1 straight at
    /// it, -1 straight away from it.
    fn facing(self, n: [f64; 3], p: [f64; 3]) -> f64 {
        match self {
            Up::Along(up) => dot(n, up),
            Up::Round { origin, axis, sign } => vunit(from_axis(origin, axis, p)).map_or(0.0, |out| sign * dot(n, out)),
        }
    }
}

/// The way out to `p` from the axis through `origin` along the unit `axis`.
fn from_axis(origin: [f64; 3], axis: [f64; 3], p: [f64; 3]) -> [f64; 3] {
    let v = vsub(p, origin);
    vsub(v, vscale(axis, dot(v, axis)))
}

/// The step out of a round face [`read_plate`] reads how fast it nears the other plate over (mm).
const HAIR: f64 = 0.01;

/// The points of an edge [`read_plate`] measures at most: a straight edge's two ends, a curved
/// edge's points spread along it.
const EDGE_SAMPLES: usize = 9;

/// The groove faces of plate `body` across from plate `other`, read from the two plates: the
/// faces joined to the one nearest the other plate that look towards it, are none of the plate's
/// two large sides and do not reach the plate's far end. `None` where the plate shows no such
/// face (plates touching, a T joint's through part) or the joint does not run straight.
fn read_plate(body: &Body, other: &Body) -> Option<PlateRead> {
    // a preview reads each plate pair twice (its groove shape, then the build): the last few
    // reads are kept with the bodies they were read from, held so none is dropped and its
    // place taken by another
    thread_local!(static READS: std::cell::RefCell<Vec<(Body, Body, Option<PlateRead>)>> = const { std::cell::RefCell::new(Vec::new()) });
    if let Some(read) = READS.with_borrow(|reads| reads.iter().find(|(b, o, _)| b.same(body) && o.same(other)).map(|r| r.2.clone())) {
        return read;
    }
    let read = read_plate_afresh(body, other);
    READS.with_borrow_mut(|reads| {
        if reads.len() >= READS_KEPT {
            reads.remove(0);
        }
        reads.push((body.clone(), other.clone(), read.clone()));
    });
    read
}

/// Whether the cone `face` of `body` is a bevel of a round groove shut at its root (W139): of its
/// rims' points `rims`, each with its distance from `other`, some touch that part, and from its far
/// rim, the toe, that part lies out along the normal or level with the face (a V of 90° or more),
/// not behind it (a countersink over the plate below).
fn shut_bevel(body: &Body, face: usize, rims: &[([f64; 3], f64)], other: &Body) -> bool {
    if !rims.iter().any(|(_, d)| *d <= TOUCH) || !matches!(face_surface(body, face), Some(FaceSurface::Cone { .. })) {
        return false;
    }
    let toe = rims.iter().filter(|(_, d)| d.is_finite() && *d > TOUCH).max_by(|x, y| x.1.total_cmp(&y.1));
    let Some((v, n)) = toe.and_then(|(p, _)| on_face(body, face, *p, TOUCH)) else { return false };
    nearest_point(other, v).is_some_and(|(_, w)| dot(n, vsub(w, v)) > -TOUCH)
}

/// The plate reads [`read_plate`] keeps: a butt joint's two, and the two of the joint before.
const READS_KEPT: usize = 4;

/// [`read_plate`], read afresh.
fn read_plate_afresh(body: &Body, other: &Body) -> Option<PlateRead> {
    let _span = solidcraft_profile::span("weld", "read_plate");
    let adjacency = body.edge_faces_and_points();
    let count = body.face_count();
    let has = |fs: &[u32], f: usize| fs.iter().any(|&g| g as usize == f);
    // each edge's points and their distances from the other plate, measured once (an edge bounds
    // two faces), at most EDGE_SAMPLES of them along a curved edge: each is an exact distance to
    // the other plate, and round a tube's rims they were seconds of a pipe groove's read; all of
    // them in one kernel pass (a pass a point was most of the read again)
    // shortcut: a curved edge is read at EDGE_SAMPLES points spread along it, so a dip in its
    // distance between two of them is missed; read every point if a groove is misread on a
    // tightly curved edge
    let picked: Vec<Vec<Vec3>> = adjacency.iter().map(|(_, pts)| edge_samples(pts)).collect();
    let places: Vec<Vec<[f64; 3]>> = (0..count)
        .map(|f| adjacency.iter().zip(&picked).filter(|((fs, _), _)| has(fs, f)).flat_map(|(_, m)| m.iter().map(|v| [v.x, v.y, v.z])).collect())
        .collect();
    let middle = |f: usize| -> Option<[f64; 3]> {
        let pts = places.get(f)?;
        if pts.is_empty() {
            return None;
        }
        let k = pts.len() as f64;
        Some(pts.iter().fold([0.0; 3], |s, p| [s[0] + p[0] / k, s[1] + p[1] / k, s[2] + p[2] / k]))
    };
    // a point of a face and its normal there: at the middle of its edges' points, else (a ring
    // wider than the reach round its middle) at the first of them
    let at_face = |f: usize| -> Option<([f64; 3], [f64; 3])> {
        middle(f).and_then(|m| on_face(body, f, m, GROOVE_REACH)).or_else(|| on_face(body, f, *places.get(f)?.first()?, TOUCH))
    };
    let sides = two_largest(body);
    // how far the plate reaches from the other one: its far end, or the middle of a side where
    // it reaches farther (a disc in a ring has no edge at its middle: its bevel's toe would be
    // its far end, BR11)
    let middles: Vec<Vec3> = sides.iter().filter_map(|&f| at_face(f).map(|(v, _)| Vec3::from(v))).collect();
    let (measured, far) = plate_distances(other, &adjacency, &picked, &sides, &middles);
    let points: Vec<Vec<([f64; 3], f64)>> = (0..count)
        .map(|f| adjacency.iter().zip(&measured).filter(|((fs, _), _)| has(fs, f)).flat_map(|(_, m)| m.iter().copied()).collect())
        .collect();
    let margin = far_margin(far);
    // 1: a groove face; 2: a face lying against the other plate (a closed root), no groove face
    // itself but the groove faces above and below it are joined through it; 0: neither
    let candidate = |f: usize| -> Option<([f64; 3], [f64; 3])> {
        if sides.contains(&f) {
            return None;
        }
        let pts = points.get(f)?;
        let reach = pts.iter().map(|(_, d)| *d).fold(f64::NEG_INFINITY, f64::max);
        let nearest = pts.iter().map(|(_, d)| *d).fold(f64::INFINITY, f64::min);
        (reach < far - margin && nearest <= GROOVE_REACH).then_some(())?;
        at_face(f)
    };
    let candidates: Vec<(usize, [f64; 3], [f64; 3])> = (0..count).filter_map(|f| candidate(f).map(|(v, n)| (f, v, n))).collect();
    // each candidate's distance from the other plate, then a short step out of it, each in one
    // kernel pass (a pass a point was most of the read's time)
    let near: Vec<Vec3> = candidates.iter().map(|(_, v, _)| (*v).into()).collect();
    let dists = distances(other, &near);
    let step_of = |d: f64| 0.5 * d.min(1.0);
    let stepped: Vec<Vec3> = candidates.iter().zip(&dists).map(|((_, v, n), d)| vadd(*v, vscale(*n, step_of(*d))).into()).collect();
    let stepped = distances(other, &stepped);
    // a bevel turned round an axis is read at its rim, its point farthest from the other plate,
    // where a 90° V with a small gap hardly nears it: how high over the face the other plate's
    // nearest point lies tells there, not the angle (how fast a hair's step out nears it, times how
    // far it is)
    let turned: Vec<bool> = {
        let walls = round_faces(body);
        let wall = |f: usize| body.planar_face(f).is_none() && walls.as_ref().is_some_and(|r| r.turned.iter().any(|(g, _)| *g == f));
        candidates.iter().map(|(f, ..)| wall(*f)).collect()
    };
    let hairs: Vec<Vec3> = candidates.iter().zip(&turned).filter(|(_, t)| **t).map(|((_, v, n), _)| vadd(*v, vscale(*n, HAIR)).into()).collect();
    let mut hairs = if hairs.is_empty() { Vec::new() } else { distances(other, &hairs) }.into_iter();
    let mut class = vec![0u8; count];
    for ((((f, ..), &d), &s), &turned) in candidates.iter().zip(&dists).zip(&stepped).zip(&turned) {
        let over = if turned { hairs.next().map_or(0.0, |h| (d - h) / HAIR * d) } else { 0.0 };
        let Some(c) = class.get_mut(*f) else { continue };
        // it looks towards the other plate: a short step out of it comes nearer that plate
        // (measured to the plate itself, not to the face of it that is nearest: across a U or
        // a J the two plates' round faces lie on one cylinder, and the point is on that
        // cylinder but on none of the other plate's face)
        *c = if !d.is_finite() {
            0
        } else if d <= TOUCH {
            2
        } else {
            u8::from(s < d - 0.05 * step_of(d) || over > TOUCH)
        };
    }
    // a round bevel running down to where the plates touch (W139) may have been read above at that
    // rim, as lying against the other plate, or in a 90° V as no nearer to it
    for (f, ..) in &candidates {
        if points.get(*f).is_some_and(|rims| shut_bevel(body, *f, rims, other))
            && let Some(c) = class.get_mut(*f)
        {
            *c = 1;
        }
    }
    // the two the short step does not tell (W132). A bevel of a V of 90° or more, or shut at its
    // root: straight out of its middle the other plate comes no nearer, but a millimetre out from
    // its edge at the root it is nearer than that edge and the step alone account for: it stands
    // over the bevel. And a square end lying against the other plate's root face at its middle
    // (a root face past half the thickness), bare beside that plate's bevel: read at its bare edge
    let bevelled = bevels(body);
    let beside_bevel = class.contains(&2) && !bevels(other).is_empty();
    let untold = |f: usize| match class.get(f) {
        Some(0) => bevelled.contains(&f),
        Some(2) => beside_bevel,
        _ => false,
    };
    let doubtful: Vec<(usize, [f64; 3])> = candidates.iter().filter(|(f, ..)| untold(*f)).map(|(f, _, n)| (*f, *n)).collect();
    let corners: Vec<Vec3> =
        if doubtful.is_empty() { Vec::new() } else { other.edge_faces_and_points().into_iter().flat_map(|(_, pts)| pts).collect() };
    for (f, n) in doubtful {
        let at_edges: Vec<[f64; 3]> = adjacency.iter().filter(|(fs, _)| has(fs, f)).filter_map(|(_, pts)| middle_alongside(pts, &corners)).collect();
        let away = distances(other, &at_edges.iter().map(|&p| Vec3::from(p)).collect::<Vec<Vec3>>());
        let out = |p: [f64; 3], by: f64| distances(other, &[Vec3::from(vadd(p, vscale(n, by)))]).first().copied().unwrap_or(f64::INFINITY);
        let mut edges = at_edges.iter().copied().zip(away).filter(|(_, d)| d.is_finite());
        let looks = if class.get(f) == Some(&2) {
            edges.any(|(p, d)| d > TOUCH && out(p, step_of(d)) < d - 0.05 * step_of(d))
        } else {
            edges.min_by(|x, y| x.1.total_cmp(&y.1)).is_some_and(|(p, d)| out(p, 1.0) < (d * d + 1.0).sqrt() - 0.05)
        };
        if looks && let Some(c) = class.get_mut(f) {
            *c = 1;
        }
    }
    // a rounding of the plate's outline beside a wall in the gap (a laser cut sheet's corner, the
    // wall of a hole on the seam) looks at the other plate too, but is no groove face: the walls on
    // each side of it are joined through it (B35-7, B35-2)
    let rounded: Vec<usize> = {
        let in_gap = |f: usize| class.get(f).is_some_and(|&c| c > 0);
        candidates.iter().map(|(f, ..)| *f).filter(|&f| broken_seam::ends_a_wall(body, f, &sides, &in_gap)).collect()
    };
    for f in rounded {
        if let Some(c) = class.get_mut(f) {
            *c = 2;
        }
    }
    let fitting: Vec<usize> = (0..count).filter(|&f| class.get(f) == Some(&1)).collect();
    let closed: Vec<usize> = (0..count).filter(|&f| class.get(f) == Some(&2)).collect();
    // from the one nearest the other plate, through the edges they share
    let nearest_of = |f: usize| points.get(f).map_or(f64::INFINITY, |pts| pts.iter().map(|(_, d)| *d).fold(f64::INFINITY, f64::min));
    // (a plate that touches the other has its groove at that place: a wall standing up at its far side
    // looks at the other plate too, and made a T of two flanged sheets edge to edge, B38-2)
    let at_joint =
        |f: usize| closed.is_empty() || nearest_of(f) <= TOUCH || adjacency.iter().any(|(fs, _)| has(fs, f) && closed.iter().any(|&c| has(fs, c)));
    let start = fitting.iter().copied().filter(|&f| at_joint(f)).min_by(|x, y| nearest_of(*x).total_cmp(&nearest_of(*y)))?;
    let mut faces = vec![start];
    let mut at = 0;
    while let Some(&f) = faces.get(at) {
        at += 1;
        for (fs, _) in adjacency.iter().filter(|(fs, _)| has(fs, f)) {
            for g in fs.iter().map(|&g| g as usize) {
                if (fitting.contains(&g) || closed.contains(&g)) && !faces.contains(&g) {
                    faces.push(g);
                }
            }
        }
    }
    faces.retain(|f| fitting.contains(f));
    // the joint's direction: from end to end of the edge along it. A closed one (a ring) has none:
    // the joint runs round an axis, and the plate has no ends beside it
    let run = run_of_joint(body, other, &adjacency, &measured, &faces)?;
    // (nor has a ring held in pieces, a domed cap's bevel of two cones, each edge an open arc)
    let along = vunit(run).filter(|_| !ring_in_pieces(body, &faces));
    let mut beside = Vec::new();
    // (the wall of a hole inside a groove wall lies beside it too, and is no side of the plate: W882)
    let topology = body.topology();
    let holes: Vec<usize> = match along {
        Some(_) => {
            let loops = faces.iter().filter_map(|&g| topology.face_edge_loops(g));
            loops.flat_map(|loops| loops.into_iter().skip(1).flatten()).map(|(edge, _)| edge as usize).collect()
        }
        None => Vec::new(),
    };
    // (nor is the floor of a notch in a wall's long edge, though it looks the way the side does: W882b)
    let notched = if along.is_some() { broken_seam::notch_faces(body, &adjacency, &faces) } else { Vec::new() };
    for f in (0..count).filter(|f| !faces.contains(f) && !closed.contains(f) && !notched.contains(f)) {
        let shared = |fs: &[u32]| has(fs, f) && faces.iter().any(|&g| has(fs, g));
        if !holes.is_empty() && adjacency.iter().enumerate().all(|(e, (fs, _))| !shared(fs) || holes.contains(&e)) {
            continue;
        }
        // (the edges' points measured above: every point of a tube's rim measured again here was
        // most of a pipe groove's read)
        let shared: Vec<f64> = adjacency
            .iter()
            .zip(&measured)
            .filter(|((fs, _), _)| has(fs, f) && faces.iter().any(|&g| has(fs, g)))
            .flat_map(|(_, m)| m.iter().map(|(_, d)| *d))
            .collect();
        if shared.is_empty() {
            continue;
        }
        let Some(m) = middle(f) else { continue };
        // (a dome or an elbow's skin looks away from the axis at the groove, not at its middle; an elliptical head's, no
        // surface of a kind, likewise)
        let bent = along.is_none() && matches!(face_surface(body, f), None | Some(FaceSurface::Sphere { .. } | FaceSurface::Torus { .. }));
        let toe = || adjacency.iter().find(|(fs, _)| has(fs, f) && faces.iter().any(|&g| has(fs, g))).and_then(|(_, pts)| pts.first().copied());
        let at_toe = if bent { toe().and_then(|p| on_face(body, f, [p.x, p.y, p.z], TOUCH)) } else { None };
        let Some((v, n)) = at_toe.or_else(|| at_face(f)) else { continue };
        // an end of the plate, square to the joint's direction
        if along.is_some_and(|d| dot(n, d).abs() >= 0.5) {
            continue;
        }
        beside.push((f, n, shared.iter().sum::<f64>() / shared.len() as f64, if along.is_some() { m } else { v }));
    }
    // a joint round an axis: the one its groove faces and the faces beside them are turned
    // about, as the weld round it is built
    let round = match along {
        Some(_) => None,
        None => {
            let turned: Vec<(&Body, usize)> = faces.iter().copied().chain(beside.iter().map(|c| c.0)).map(|f| (body, f)).collect();
            match solidcraft_kernel::common_axis(&turned) {
                Ok(solidcraft_kernel::CommonAxis::About { origin, axis, .. }) => Some((origin, axis)),
                // an elbow's skin turns about its bend: the end's own axis
                _ => Some(end_axis(body, &faces)?),
            }
        }
    };
    let flat = faces.iter().filter(|&&f| body.planar_face(f).is_some()).filter_map(|&f| at_face(f).map(|(v, n)| (f, n, v))).collect();
    let gap = faces.into_iter().map(|f| (f, points.get(f).cloned().unwrap_or_default())).collect();
    Some(PlateRead { gap, beside, flat, round })
}

/// Whether the groove faces `faces` of `body` run all the way round one axis though no edge of theirs
/// closes: a ring held in pieces side by side.
fn ring_in_pieces(body: &Body, faces: &[usize]) -> bool {
    if faces.iter().all(|&f| body.planar_face(f).is_some()) {
        return false;
    }
    let turned: Vec<(&Body, usize)> = faces.iter().map(|&f| (body, f)).collect();
    let Ok(solidcraft_kernel::CommonAxis::About { origin, axis, .. }) = solidcraft_kernel::common_axis(&turned) else { return false };
    // (no quarter of the turn empty: a ring's edges are read at points far closer than that)
    solidcraft_kernel::faces_about_axis(body, faces, origin.into(), axis.into()).is_ok_and(|spread| spread.gap < std::f64::consts::FRAC_PI_2)
}

/// The axis the groove faces `faces` of a pipe's or an elbow's end turn about: their own, or for a
/// square end alone its rim's. `None` for an end with no round rim.
fn end_axis(body: &Body, faces: &[usize]) -> Option<([f64; 3], [f64; 3])> {
    let turned: Vec<(&Body, usize)> = faces.iter().map(|&f| (body, f)).collect();
    match solidcraft_kernel::common_axis(&turned) {
        Ok(solidcraft_kernel::CommonAxis::About { origin, axis, .. }) => Some((origin, axis)),
        Ok(solidcraft_kernel::CommonAxis::Undetermined) => {
            let rim = body.rim_edges(faces).ok()?.into_iter().find_map(|e| solidcraft_kernel::edge_circle(body, e))?;
            Some(([rim.center.x, rim.center.y, rim.center.z], [rim.axis.x, rim.axis.y, rim.axis.z]))
        }
        _ => None,
    }
}

/// From end to end of the edge of the groove faces `faces` that runs along the joint: the longest of
/// their edges. But on a bar narrower than its bevel is long that is the bevel's slope, where the
/// bevel meets the bar's side square: one end of it stands farther from the other plate than the
/// other end (`measured`: each edge's points with their distances from that plate). Then the longest
/// edge where a groove face meets a face at a slant, its root or the plate's top; at a square end
/// beside a bevel, the longest one that runs as such an edge of the other plate does (B20-2).
/// shortcut: flat groove faces only; a U or J whose flank is not flat, on a bar narrower than its
/// arc is long, is still read along the arc; tell the arc from the bar's side if one comes up.
fn run_of_joint(
    body: &Body,
    other: &Body,
    adjacency: &[(Vec<u32>, Vec<Vec3>)],
    measured: &[Vec<([f64; 3], f64)>],
    faces: &[usize],
) -> Option<[f64; 3]> {
    // each edge's length, its way from end to end, its two faces, and how much farther one end stands
    let edges: Vec<(f64, [f64; 3], &[u32], f64)> = adjacency
        .iter()
        .zip(measured)
        .filter(|((fs, _), _)| fs.iter().any(|&f| faces.contains(&(f as usize))))
        .filter_map(|((fs, pts), read)| {
            let (a, b) = (pts.first()?, pts.last()?);
            let length: f64 = pts
                .windows(2)
                .map(|w| match w {
                    [p, q] => {
                        let d = arr(*q - *p);
                        dot(d, d).sqrt()
                    }
                    _ => 0.0,
                })
                .sum();
            let farther = read.first().zip(read.last()).map_or(0.0, |(p, q)| (q.1 - p.1).abs());
            Some((length, arr(*b - *a), fs.as_slice(), farther))
        })
        .collect();
    let (length, run, fs, farther) = edges.iter().max_by(|x, y| x.0.total_cmp(&y.0))?;
    if *farther <= SQUARE_FACE * length || at_a_slant(body, fs) {
        return Some(*run);
    }
    let longest = |of: Vec<&(f64, [f64; 3], &[u32], f64)>| of.into_iter().max_by(|x, y| x.0.total_cmp(&y.0)).map(|e| e.1);
    if let Some(joint) = longest(edges.iter().filter(|e| at_a_slant(body, e.2)).collect()) {
        return Some(joint);
    }
    let across = other.edge_faces_and_points();
    let ways = across.iter().filter(|(fs, _)| at_a_slant(other, fs)).filter_map(|(_, pts)| {
        let (a, b) = (pts.first()?, pts.last()?);
        vunit(arr(*b - *a))
    });
    let ways: Vec<[f64; 3]> = ways.collect();
    let runs_so = |run: [f64; 3]| vunit(run).is_some_and(|u| ways.iter().any(|&w| dot(u, w).abs() > SMOOTH_JOIN));
    longest(edges.iter().filter(|e| runs_so(e.1)).collect()).or(Some(*run))
}

/// Whether the two flat faces `fs` of `body` that share an edge lean to each other ([`leans`]): a
/// bevel and its root face or the plate's side, not a face and the end of its plate.
fn at_a_slant(body: &Body, fs: &[u32]) -> bool {
    let normal = |f: u32| body.face_plane_normal(f as usize).ok().flatten().map(|n| n.value);
    match fs {
        [f, g] => normal(*f).zip(normal(*g)).is_some_and(|(n, m)| leans(n, m)),
        _ => false,
    }
}

/// The levels along `up` a plate comes nearest the other one between, the lowest and the highest.
fn waist(read: &PlateRead, up: Up) -> [f64; 2] {
    let nearest = read.gap.iter().flat_map(|(_, pts)| pts.iter().map(|(_, d)| *d)).fold(f64::INFINITY, f64::min);
    let levels = read.gap.iter().flat_map(|(_, pts)| pts.iter().filter(|(_, d)| *d <= nearest + 0.05).map(|(p, _)| up.level(*p)));
    levels.fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], l| [lo.min(l), hi.max(l)])
}

/// Whether the point `q` clicked lies on the far side of a plate's groove cut from both its faces
/// (an X, a K, a double U or J): below its root along `up`, or on a face that opens there.
fn clicked_behind(read: &PlateRead, up: Up, q: [f64; 3]) -> bool {
    let [top, _, bottom] = plate_levels(read, up);
    !top.is_empty() && !bottom.is_empty() && (up.level(q) < waist(read, up)[0] - 0.01 || tilted_edge::lies_on(read, &bottom, up, q))
}

/// One plate's groove faces by level along `up`: the ones opening up, the ones where the plate
/// comes nearest the other one (a root face, a square end), and the ones opening down. A flat
/// face that stands square to the plate and comes nearest the other plate opens to no side,
/// however much of it the other plate's groove leaves bare (the square plate beside a bevel, a
/// J or a K). Where the edge between two sides is out of level: [`tilted_edge`].
fn plate_levels(read: &PlateRead, up: Up) -> [Vec<usize>; 3] {
    let nearest = read.gap.iter().flat_map(|(_, pts)| pts.iter().map(|(_, d)| *d)).fold(f64::INFINITY, f64::min);
    let [lo, hi] = waist(read, up);
    let (mut top, mut root, mut bottom) = (Vec::new(), Vec::new(), Vec::new());
    for (f, pts) in &read.gap {
        let levels = pts.iter().map(|(p, _)| up.level(*p));
        let (min, max) = (levels.clone().fold(f64::INFINITY, f64::min), levels.fold(f64::NEG_INFINITY, f64::max));
        let square =
            pts.iter().any(|(_, d)| *d <= nearest + 0.05) && read.flat.iter().any(|(g, n, p)| g == f && up.facing(*n, *p).abs() < SQUARE_FACE);
        if square {
            root.push(*f);
        } else if min >= hi - 0.01 {
            top.push(*f);
        } else if max <= lo + 0.01 {
            bottom.push(*f);
        } else {
            root.push(*f);
        }
    }
    tilted_edge::sorted(read, up, [top, root, bottom])
}

/// The arrow side's direction of a groove read from its two plates: out of the face beside the
/// groove faces where the groove opens widest; where it opens the same both ways (X, K), the
/// side nearer the pick `near`, else the upper one. A groove cut from both faces of a plate has
/// its arrow side where it is clicked, however shallow it is there (ISO 2553:2019 4.7.2.1; B21-4).
/// Round an axis (tubes end to end) that face is the tubes' outside or their bore, and the
/// direction is out from the axis or in to it.
fn arrow_up(ra: &PlateRead, rb: &PlateRead, near: Option<[f64; 3]>) -> Option<Up> {
    let lead = if rb.gap.len() > ra.gap.len() { rb } else { ra };
    let widest = lead.beside.iter().map(|c| c.2).fold(f64::NEG_INFINITY, f64::max);
    let level: Vec<&(usize, [f64; 3], f64, [f64; 3])> = lead.beside.iter().filter(|c| c.2 >= widest - 0.1).collect();
    let away = |m: [f64; 3], q: [f64; 3]| dot(vsub(m, q), vsub(m, q));
    let arrow = match near {
        Some(q) if level.len() > 1 => level.iter().min_by(|x, y| away(x.3, q).total_cmp(&away(y.3, q)))?,
        _ => level.iter().max_by(|x, y| x.3[2].total_cmp(&y.3[2]))?,
    };
    // (a face square to the axis beside a ring of faces, a disc in a hole, is an arrow side
    // like a flat plate's)
    let up = match lead.round.and_then(|(origin, axis)| Some((origin, axis, vunit(from_axis(origin, axis, arrow.3))?))) {
        Some((origin, axis, out)) if dot(arrow.1, out).abs() > 0.5 => Up::Round { origin, axis, sign: dot(arrow.1, out).signum() },
        _ => Up::Along(arrow.1),
    };
    let behind = near.is_some_and(|q| clicked_behind(ra, up, q) || clicked_behind(rb, up, q));
    Some(match up {
        Up::Along(way) if behind => Up::Along(vscale(way, -1.0)),
        Up::Round { origin, axis, sign } if behind => Up::Round { origin, axis, sign: -sign },
        up => up,
    })
}

/// How far the faces `faces` of a plate's groove reach along `up`, from the lowest of their
/// points to the highest.
fn level_span(read: &PlateRead, faces: &[usize], up: Up) -> f64 {
    let levels = read.gap.iter().filter(|(f, _)| faces.contains(f)).flat_map(|(_, pts)| pts.iter().map(|(p, _)| up.level(*p)));
    let (lo, hi) = levels.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), l| (lo.min(l), hi.max(l)));
    if hi >= lo { hi - lo } else { 0.0 }
}

/// The shape of the groove the picks' joint shows, one of [`crate::weld::GROOVES`], read from the
/// two plates' groove faces ([`read_plate`]): `picks` as for [`weld_type_for`]. A plate is
/// prepared where it has faces opening to a side; curved ones make a U or a J, a root face
/// higher than a third of the groove a Y or an HY, faces opening both ways an X or a K (UU or JJ
/// where curved). `None`
/// where no groove is read.
pub fn groove_shape_for(parts: &[(&str, &Body)], picks: &[(&str, usize, bool, [f64; 3])]) -> Option<&'static str> {
    groove_read(parts, picks).map(|(shape, _)| shape)
}

/// [`groove_shape_for`]'s shape, and the part (its place in `parts`) prepared alone, then the other, where the
/// joint is between two flat plates, not a T joint, and only one of them is cut (a bevel, J, HY,
/// K or JJ): the member a broken arrow line points at (ISO 2553:2019 4.6.3).
fn groove_read(parts: &[(&str, &Body)], picks: &[(&str, usize, bool, [f64; 3])]) -> Option<(&'static str, Option<[usize; 2]>)> {
    // (the wall picked, not the whole end: its far wall would read as the other side's)
    if let Some((pair, [pa, pb])) = hollow::cuts(parts, picks) {
        return Some(shape_of(pa, pb, true, pair));
    }
    let part_of = |name: &str| parts.iter().position(|(n, _)| *n == name);
    let first = picks.first()?;
    let a = part_of(first.0)?;
    let b = picks.iter().filter_map(|p| part_of(p.0)).find(|&i| i != a).or_else(|| {
        (0..parts.len())
            .filter(|&o| o != a)
            .map(|o| (nearest_within(parts[o].1, first.3, NEIGHBOUR_REACH), o))
            .filter(|(d, _)| *d <= NEIGHBOUR_REACH)
            .min_by(|x, y| x.0.total_cmp(&y.0))
            .map(|(_, o)| o)
    })?;
    // a part round at the joint is read as it is built, over its edges
    let clicked = |p: &(&str, usize, bool, [f64; 3])| {
        let part = [a, b].iter().position(|&i| Some(i) == part_of(p.0))?;
        Some(shell::Click { part, index: p.1, edge: p.2, at: p.3 })
    };
    let clicks: Vec<shell::Click> = picks.iter().filter_map(clicked).collect();
    if let Some(read) = shell::read([parts[a].1, parts[b].1], &clicks) {
        let [pa, pb] = read.cuts;
        return Some(shape_of(pa, pb, read.straight, [a, b]));
    }
    // a T joint: the through part shows no groove faces (its face is one of its large sides), so
    // the stem's preparation alone, against a square plate (ISO 9692-1:2003 Table 1 No. 1.9.1,
    // 1.11; Table 2 No. 2.9, 2.10)
    let reads: Vec<(PlateRead, &Body)> =
        [(a, b), (b, a)].into_iter().filter_map(|(p, q)| read_plate(parts[p].1, parts[q].1).map(|r| (r, parts[p].1))).collect();
    let (lead, second) = match &reads[..] {
        [x, y] => (x, y),
        [x] => (x, x),
        _ => return None,
    };
    let up = arrow_up(&lead.0, &second.0, Some(first.3))?;
    // one plate: whether it opens up, down, has a curved groove face, and how high its root is
    // against its whole groove
    let shown = |read: &PlateRead, body: &Body| {
        let [top, root, bottom] = plate_levels(read, up);
        let all: Vec<usize> = read.gap.iter().map(|(f, _)| *f).collect();
        // a face that is not straight across the joint: between flat plates one that is not
        // flat; round an axis one that is no plane, cylinder or cone (a tube's bevel is a cone)
        let bent = |f: usize| match read.round {
            Some(_) => !matches!(face_surface(body, f), Some(FaceSurface::Plane { .. } | FaceSurface::Cylinder { .. } | FaceSurface::Cone { .. })),
            None => body.planar_face(f).is_none(),
        };
        let curved = top.iter().chain(&bottom).any(|&f| bent(f));
        // (a square plate is all root: only a plate that is cut has a root face to measure)
        let cut = !(top.is_empty() && bottom.is_empty());
        let high_root = cut && !root.is_empty() && level_span(read, &root, up) > level_span(read, &all, up) / 3.0;
        (!top.is_empty(), !bottom.is_empty(), curved, high_root)
    };
    let pa = shown(&lead.0, lead.1);
    let pb = if reads.len() > 1 { shown(&second.0, second.1) } else { (false, false, false, false) };
    let flat_pair = reads.len() == 2 && reads.iter().all(|(read, _)| read.round.is_none());
    Some(shape_of(pa, pb, flat_pair, [a, b]))
}

/// The shape of a groove whose plates `a` and `b` are cut as `pa` and `pb` say, and the plate prepared
/// alone, then the other ([`groove_read`]); `flat_pair`: two flat plates, no T joint.
fn shape_of(pa: hollow::Cut, pb: hollow::Cut, flat_pair: bool, [a, b]: [usize; 2]) -> (&'static str, Option<[usize; 2]>) {
    let prepared = |p: hollow::Cut| p.0 || p.1;
    let double = |p: hollow::Cut| p.0 && p.1;
    let both = prepared(pa) && prepared(pb);
    // two plates read (a T joint's through part reads none), flat, one of them cut
    let alone = (flat_pair && prepared(pa) != prepared(pb)).then(|| if prepared(pa) { [a, b] } else { [b, a] });
    let shape = if !prepared(pa) && !prepared(pb) {
        "square"
    } else if double(pa) || double(pb) {
        // a round groove face opening to either side: double-U or double-J (ISO 9692-1 refs.
        // 2.7, 2.11), not the double-V or double-bevel of flat ones
        match (pa.2 || pb.2, both) {
            (true, true) => "uu",
            (true, false) => "jj",
            (false, true) => "x",
            (false, false) => "k",
        }
    } else if pa.2 || pb.2 {
        if both { "u" } else { "j" }
    } else if pa.3 || pb.3 {
        if both { "y" } else { "hy" }
    } else if both {
        "v"
    } else {
        "bevel"
    };
    (shape, alone)
}

/// [`groove_shape_for`] for a butt weld's settings: the shape of the groove its picks name, as
/// the two plates are cut. `None` for another weld type, or picks that name no pair of plates
/// (a floating weld's, which has none).
pub fn groove_shape_of(settings: &WeldSettings, parts: &[(&str, &Body)]) -> Option<&'static str> {
    let _span = solidcraft_profile::span("weld", "groove_shape_of");
    if settings.weld_type != "butt" || settings.path.is_some() {
        return None;
    }
    if let Some(shape) = asked_whole(settings, parts, groove_shape_of) {
        return shape;
    }
    if picked(settings, "groove", parts).is_ok_and(|groove| side_by_side::channel(&groove, parts)) {
        return Some("flare_v");
    }
    let shape = |s: &WeldSettings, parts: &[(&str, &Body)]| {
        let groove = picked(s, "groove", parts).ok()?;
        let picks: Vec<(&str, usize, bool, [f64; 3])> = groove.iter().filter_map(|p| Some((parts.get(p.part)?.0, p.index, p.edge, p.at?))).collect();
        groove_shape_for(parts, &picks)
    };
    // (first: a plate or a bend beside the seam read as its groove, a U or a double J)
    if square_seam::between_picks(settings, parts) {
        return Some("square");
    }
    let read = shape(settings, parts);
    let flare = || side_by_side::flare_shape(read, &picked(settings, "groove", parts).ok()?, parts);
    if read.is_some() {
        return flare().or(read);
    }
    let square = || {
        if square_seam::across_from_pick(settings, parts) {
            return Some("square");
        }
        // plates end to end with no gap: neither shows a groove face
        if touching::square(settings, parts) {
            return Some("square");
        }
        // a seam between two ends of one part (a rolled tube's, SM39): read between its two halves,
        // as it is built; ends the reader does not take (a round tube's, or ends a degree off
        // parallel, as rolled ones are) stand square, face to face
        let halves = one_part_halves(settings, parts).and_then(|(_, halves, split)| {
            let parts: Vec<(&str, &Body)> = halves.iter().map(|(n, b)| (n.as_str(), b)).collect();
            shape(&split, &parts)
        });
        halves.or_else(|| {
            let picks = picked(settings, "groove", parts).ok()?;
            let Some(p) = picks.iter().find(|p| !p.edge) else {
                let [edge] = picks[..] else { return None };
                return seam::end_beside(parts.get(edge.part)?.1, &edge).map(|_| "square");
            };
            end_across(parts.get(p.part)?.1, p.index, p.at?).map(|_| "square")
        })
    };
    square().or_else(flare)
}

/// The flat face of `body` that its flat face `face`, clicked at `at`, looks at across a slit of at
/// most [`DEFAULT_REACH_MM`], and the point straight across: the other end of a rolled tube's seam,
/// whose ends stand a degree or two off parallel (SM40; [`facing_across`] takes parallel ones only).
fn end_across(body: &Body, face: usize, at: [f64; 3]) -> Option<(usize, [f64; 3])> {
    let n = body.face_plane_normal(face).ok().flatten()?.value;
    let hits = body.face_hits_by_ray(vadd(at, vscale(n, TOUCH)), n).ok()?;
    let end = hits.first().filter(|h| h.distance <= DEFAULT_REACH_MM)?;
    let m = body.face_plane_normal(end.face).ok().flatten()?.value;
    // (within 20 degrees, as the fill takes them: `slit_fill`)
    (dot(n, m) < -0.94).then_some((end.face, end.point))
}

/// The part (its place in `parts`) a butt weld's broken arrow line points at, then the other: the
/// plate prepared alone, for a weld whose groove is cut on one member (bevel, J, HY, K, JJ; ISO 2553:2019 4.6.3).
/// `None` for another weld or groove, a T joint, tubes, or plates both or neither cut as placed.
pub fn prepared_part_of(settings: &WeldSettings, parts: &[(&str, &Body)]) -> Option<[usize; 2]> {
    if settings.weld_type != "butt" || !["bevel", "j", "hy", "k", "jj"].contains(&settings.groove.as_str()) {
        return None;
    }
    let groove = picked(settings, "groove", parts).ok()?;
    let picks: Vec<(&str, usize, bool, [f64; 3])> = groove.iter().filter_map(|p| Some((parts.get(p.part)?.0, p.index, p.edge, p.at?))).collect();
    groove_read(parts, &picks)?.1
}

/// Whether a plate's groove faces open to the arrow side `up` or to the other side: a plate that
/// is cut, not a square one ([`plate_levels`]).
fn opens_to_a_side(read: &PlateRead, up: Up) -> bool {
    let [top, _, bottom] = plate_levels(read, up);
    !(top.is_empty() && bottom.is_empty())
}

/// Whether plates `a` and `b`, both of them showing groove faces, touch at the groove's root.
fn root_shut(a: &Body, b: &Body) -> bool {
    let touches = |read: &PlateRead| read.gap.iter().any(|(_, pts)| pts.iter().any(|(_, d)| *d <= TOUCH));
    matches!((read_plate(a, b), read_plate(b, a)), (Some(ra), Some(rb)) if touches(&ra) || touches(&rb))
}

/// The arrow side and the other side of one plate's groove, `up` the arrow side's direction:
/// its outer face on each, and its groove faces from there. The faces above where the plate
/// comes nearest the other one open to the arrow side, the ones below to the other side, and
/// the ones at that level (a root face, a square end) belong to the arrow side; the other side
/// takes them where nothing opens to it (a V welded from its root, a square gap).
fn plate_sides(read: &PlateRead, up: Up) -> [Option<GrooveSide>; 2] {
    let outer = |sign: f64| {
        read.beside
            .iter()
            .filter(|c| sign * up.facing(c.1, c.3) > 0.5)
            .max_by(|x, y| (sign * up.facing(x.1, x.3)).total_cmp(&(sign * up.facing(y.1, y.3))))
            .map(|c| c.0)
    };
    let [top, root, bottom] = plate_levels(read, up);
    let arrow: Vec<usize> = top.iter().chain(&root).copied().collect();
    let other = if bottom.is_empty() { root } else { bottom };
    [outer(1.0).filter(|_| !arrow.is_empty()).map(|o| (o, arrow)), outer(-1.0).filter(|_| !other.is_empty()).map(|o| (o, other))]
}

/// A groove of several faces a plate (a V with a root face, Y, U, J, X, K), read from the two
/// plates whatever was picked: for each plate its arrow side and its other side ([`plate_sides`]).
/// The arrow side is as [`arrow_up`] reads it: the side the pick `near` lies on in a groove cut from
/// both faces, else where the groove opens widest. `None` for a joint with one groove face
/// a plate (a square gap, a plain V), which the picks say on their own; but read between flat plates
/// touching at the root, whose root faces are no groove faces and may be what an edge picked names,
/// and for a groove cut in either plate where the second plate was `found`, not picked (W132).
fn groove_sides(a: &Body, b: &Body, near: Option<[f64; 3]>, found: bool) -> Option<[[Option<GrooveSide>; 2]; 2]> {
    let (ra, rb) = match (read_plate(a, b), read_plate(b, a)) {
        // a pipe over a hole in the plate it stands on: the hole's walls look at it too, and run straight
        // through the plate, no groove round the pipe (B22-4)
        (Some(stem), Some(hole)) if stem.round.is_some() && hole.round.is_none() => return t_sides(&stem, b, near),
        (Some(hole), Some(stem)) if stem.round.is_some() && hole.round.is_none() => {
            return t_sides(&stem, a, near).map(|[on_stem, on_through]| [on_through, on_stem]);
        }
        (Some(ra), Some(rb)) => (ra, rb),
        // a T joint: the through part shows no groove faces
        (Some(stem), None) => return t_sides(&stem, b, near),
        (None, Some(stem)) => return t_sides(&stem, a, near).map(|[on_stem, on_through]| [on_through, on_stem]),
        (None, None) => return None,
    };
    // (one curved face a plate counts between flat plates only: a tube's one bevel is the
    // picks' own, turned about its axis)
    let flat = |body: &Body| two_largest(body).into_iter().all(|f| body.planar_face(f).is_some());
    let curved = |read: &PlateRead, body: &Body| read.gap.iter().any(|(f, _)| body.planar_face(*f).is_none());
    // (but a round V shut at its root is read: the face found nearest a pick on one bevel may be the
    // other tube's root face, W139)
    let shut = |read: &PlateRead| read.round.is_some() && read.gap.iter().any(|(_, pts)| pts.iter().any(|(_, d)| *d <= TOUCH));
    let both_shut = shut(&ra) && shut(&rb);
    let flat = |body: &Body| both_shut || flat(body);
    let one_face = ra.gap.len() < 2 && rb.gap.len() < 2 && !(flat(a) && flat(b) && (curved(&ra, a) || curved(&rb, b)));
    let up = arrow_up(&ra, &rb, near)?;
    let straight = ra.round.is_none() && rb.round.is_none();
    if one_face && !(straight && (root_shut(a, b) || (found && (opens_to_a_side(&ra, up) || opens_to_a_side(&rb, up))))) {
        return None;
    }
    let mut sides = [plate_sides(&ra, up), plate_sides(&rb, up)];
    // a groove open to the arrow side only has the gap at its root on the other side: none
    // where one plate's root stands much higher than the other's (the square plate beside a
    // bevel or a J), which a bead from there would cross at a slant
    let one_way = plate_levels(&ra, up)[2].is_empty() && plate_levels(&rb, up)[2].is_empty();
    let height = |read: &PlateRead, side: &Option<GrooveSide>| side.as_ref().map(|(_, faces)| level_span(read, faces, up));
    if one_way
        && let (Some(ha), Some(hb)) = (height(&ra, &sides[0][1]), height(&rb, &sides[1][1]))
        && ha.max(hb) > 1.5 * ha.min(hb) + 0.1
    {
        sides[0][1] = None;
        sides[1][1] = None;
    }
    Some(sides)
}

/// The sides of the groove between plates `a` and `b`, or round two parts' axis, where it is cut from
/// its arrow side only (a single V, bevel, U or J, with a root face or none); `None` for any other.
fn one_way_sides(a: &Body, b: &Body, near: Option<[f64; 3]>) -> Option<[[Option<GrooveSide>; 2]; 2]> {
    if let Some(read) = shell::read([a, b], &[]) {
        let [p, q] = read.cuts;
        return ((p.0 || q.0) && !(p.1 || q.1)).then_some(read.sides);
    }
    let (ra, rb) = (read_plate(a, b)?, read_plate(b, a)?);
    let up = arrow_up(&ra, &rb, near)?;
    let ([top_a, _, bottom_a], [top_b, _, bottom_b]) = (plate_levels(&ra, up), plate_levels(&rb, up));
    let one_way = !(top_a.is_empty() && top_b.is_empty()) && bottom_a.is_empty() && bottom_b.is_empty();
    one_way.then(|| [plate_sides(&ra, up), plate_sides(&rb, up)])
}

/// The sides of a square gap between plates `a` and `b`, open both ways: the same faces on each.
/// `None` for a groove cut in either plate.
fn square_gap_sides(a: &Body, b: &Body, near: Option<[f64; 3]>) -> Option<[[Option<GrooveSide>; 2]; 2]> {
    let (ra, rb) = (read_plate(a, b)?, read_plate(b, a)?);
    let up = arrow_up(&ra, &rb, near)?;
    (!opens_to_a_side(&ra, up) && !opens_to_a_side(&rb, up)).then(|| [plate_sides(&ra, up), plate_sides(&rb, up)])
}

/// Whether the plates of the butt weld `s` are cut from its arrow side only ([`one_way_sides`]).
fn opens_one_way(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    let Ok(mut groove) = picked(s, "groove", parts) else { return false };
    if let Some((part, index)) = plate_across(&groove, parts) {
        groove.push(Picked { part, index, at: None, edge: false });
    }
    let [a, b] = named(&[&groove])[..] else { return false };
    one_way_sides(parts[a].1, parts[b].1, None).is_some()
}

/// A T joint's back run: where plates `pair` are a stem cut from one face only standing on a
/// through part, a fillet with legs `height` in the corner between the stem's uncut face and the
/// through part, along the stem's root. `None` for any other joint, or where it does not build.
fn t_back_run(parts: &[(&str, &Body)], pair: [usize; 2], near: Option<[f64; 3]>, height: f64) -> Option<Body> {
    let [a, b] = pair;
    let (stem, through, stem_part) = match (read_plate(parts[a].1, parts[b].1), read_plate(parts[b].1, parts[a].1)) {
        (Some(read), None) => (read, b, a),
        (None, Some(read)) => (read, a, b),
        _ => return None,
    };
    let up = arrow_up(&stem, &stem, near)?;
    let [top, _, bottom] = plate_levels(&stem, up);
    if top.is_empty() == bottom.is_empty() {
        return None;
    }
    // the root side: the face the stem is not cut from
    let back = if top.is_empty() { 1.0 } else { -1.0 };
    // (one of the stem's two large sides: the uncut one shares no edge with the bevel, so it is
    // not among the faces read beside the groove)
    let body = parts[stem_part].1;
    let (n, m) = two_largest(body).into_iter().find_map(|f| {
        let n = body.face_plane_normal(f).ok().flatten()?.value;
        let o = body.planar_face(f)?.origin;
        let m = [o.x, o.y, o.z];
        (back * up.facing(n, m) > 0.5).then_some((n, m))
    })?;
    let root = stem_root(&stem)?;
    let (_, g) = parts[through].1.nearest_face(root.into())?;
    let up_base = parts[through].1.face_normal_at(g, root.into()).ok().flatten()?;
    let up_base = [up_base.x, up_base.y, up_base.z];
    // the corner's line on the stem's uncut face, at the through part's face
    let corner = vsub(root, vscale(n, dot(vsub(root, m), n)));
    let pick = FilletPick::Faces([vadd(corner, vscale(up_base, OFF_JOINT)), vadd(corner, vscale(n, OFF_JOINT))]);
    quick_fillet(&pick, parts, FilletSize::Legs([height; 2]), FilletFace::Flat, None)
}

/// The middle of a T joint's stem's root, where its groove faces come nearest the through part:
/// not one of its ends, which lie on the stem's end faces, where a corner's faces are not told
/// apart. `None` where the stem shows no groove face.
fn stem_root(stem: &PlateRead) -> Option<[f64; 3]> {
    let nearest = stem.gap.iter().flat_map(|(_, pts)| pts.iter().map(|(_, d)| *d)).fold(f64::INFINITY, f64::min);
    let at_root: Vec<[f64; 3]> = stem.gap.iter().flat_map(|(_, pts)| pts.iter()).filter(|(_, d)| *d <= nearest + 0.05).map(|(p, _)| *p).collect();
    if at_root.is_empty() {
        return None;
    }
    let k = at_root.len() as f64;
    Some(at_root.iter().fold([0.0; 3], |s, p| [s[0] + p[0] / k, s[1] + p[1] / k, s[2] + p[2] / k]))
}

/// The sides of a T joint's groove ([`groove_sides`]) where the stem `stem` is cut from both of
/// its faces (a K, a double J): the stem's arrow side and other side, and on each the through
/// part's face the stem stands on as both its outer face and its groove face (as [`plate`] reads
/// a T's through part). A stem cut from one face with several faces there (a J: its round and
/// its bevel, BT04) has that side only: one picked face of it would take the other for the
/// stem's outer face. `None` for a stem cut with one face (a bevel), which the picks say on their own.
fn t_sides(stem: &PlateRead, through: &Body, near: Option<[f64; 3]>) -> Option<[[Option<GrooveSide>; 2]; 2]> {
    let up = arrow_up(stem, stem, near)?;
    let [top, root, bottom] = plate_levels(stem, up);
    let [arrow, other] = plate_sides(stem, up);
    // the through part's face under the stem's root
    let under = |stem_root: [f64; 3]| through.nearest_face(stem_root.into()).map(|(_, face)| (face, vec![face]));
    // a pipe bevelled on a root face stands on a flange or a plate (B22-4), or runs on through a
    // plate's bevelled hole: the root face comes with the bevel. The middle of a ring's root lies on
    // its axis, so the face under it is the one nearest the middle of the groove's wall
    if stem.round.is_some() && !top.is_empty() && bottom.is_empty() && top.len() + root.len() > 1 {
        let points = || stem.gap.iter().flat_map(|(_, pts)| pts.iter());
        let toe = points().map(|(p, _)| *p).max_by(|p, q| up.level(*p).total_cmp(&up.level(*q)))?;
        let nearest = points().map(|(_, d)| *d).fold(f64::INFINITY, f64::min);
        let away = |p: [f64; 3]| dot(vsub(p, toe), vsub(p, toe));
        let foot = points().filter(|(_, d)| *d <= nearest + 0.05).map(|(p, _)| *p).min_by(|p, q| away(*p).total_cmp(&away(*q)))?;
        return Some([[arrow, None], [Some(under(vscale(vadd(toe, foot), 0.5))?), None]]);
    }
    if top.is_empty() != bottom.is_empty() {
        // (the root face with the open side's faces, as the arrow side has it)
        let (open, side) =
            if top.is_empty() { (&bottom, other.map(|(o, _)| (o, bottom.iter().chain(&root).copied().collect()))) } else { (&top, arrow) };
        // (a bevel over a gap has its root face beside it, and the gap under that face is filled too, as
        // under a K's; shut, the root face is no groove face)
        if open.len() + root.len() < 2 {
            return None;
        }
        return Some([[side, None], [Some(under(stem_root(stem)?)?), None]]);
    }
    if top.is_empty() || arrow.is_none() || other.is_none() {
        return None;
    }
    let under = Some(under(stem_root(stem)?)?);
    Some([[arrow, other], [under.clone(), under]])
}

/// Whether the part at flush joint `j` stands face to face with the other (edge joint: it is
/// deeper along the joint's open side than it is wide across the joint) rather than side by side
/// (butt joint), from where its flat faces lie along those two directions. A flange counts as it
/// stands at the joint ([`tip_and_wall`]), not as wide as the sheet it is bent from: a flanged butt
/// or corner is an edge weld (B23-U4). Exact, no mesh.
fn standing_face_to_face(part: &Body, j: &FoundJoint) -> bool {
    let along = [j.path[1][0] - j.path[0][0], j.path[1][1] - j.path[0][1], j.path[1][2] - j.path[0][2]];
    let across = cross(along, j.air);
    let len = dot(across, across).sqrt();
    if len <= 0.0 {
        return false;
    }
    let across = across.map(|c| c / len);
    let spread = |dir: [f64; 3]| {
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for f in 0..part.face_count() {
            if let Ok(Some(l)) = part.face_square_level(f, dir.into(), j.path[0].into()) {
                lo = lo.min(l.level);
                hi = hi.max(l.level);
            }
        }
        if hi >= lo { hi - lo } else { 0.0 }
    };
    let (deep, wide) = (spread(j.air), spread(across));
    // (no other face square across the joint: a mitre's seam, told by the whole part)
    let (deep, wide) = if wide > TOUCH { tip_and_wall(part, j, across).unwrap_or((deep, wide)) } else { (deep, wide) };
    deep > wide
}

/// At flush joint `j` of `part`, its part 0: how deep the wall facing the other part goes along the
/// joint's open side, with the bend it runs into, and how wide the flush face is along `across`.
fn tip_and_wall(part: &Body, j: &FoundJoint, across: [f64; 3]) -> Option<(f64, f64)> {
    let topology = part.topology();
    let tip = j.faces[0].face;
    let wall = topology.edge_face_pair(j.edge.1)?.into_iter().map(|f| f as usize).find(|&f| f != tip)?;
    let mut walls = vec![wall];
    for (e, _) in topology.face_edge_loops(wall)?.into_iter().flatten() {
        let beside = topology.edge_face_pair(e as usize).into_iter().flatten().map(|f| f as usize);
        walls.extend(beside.filter(|&f| part.planar_face(f).is_none()));
    }
    let reach = |faces: &[usize], way: [f64; 3]| {
        let [a, b] = part.face_boundary_ends(faces, way.into()).ok()??;
        Some(dot(vsub(b.into(), a.into()), way).abs())
    };
    Some((reach(&walls, j.air)?, reach(&[tip], across)?))
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[cfg(test)]
#[path = "weld_build_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;

pub fn relief_run(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<(Vec<[f64; 3]>, [f64; 3], f64)> {
    // (asked of every weld as its beads are kept: its picks tell most of them before a part is read)
    let mut picks = ["line", "area", "groove"].iter().filter_map(|k| s.picks.get(*k)).flatten();
    let on_one_part = picks.next().is_some_and(|first| first.body.is_some() && picks.all(|p| p.body == first.body));
    if !matches!(s.weld_type.as_str(), "fillet" | "edge" | "butt") || !on_one_part {
        return None;
    }
    corner_fill::run(s, parts)
}
