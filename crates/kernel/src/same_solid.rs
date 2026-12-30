//! Whether two solids are the same region of space (decision 97, PF6091): what an open asks of a
//! body another build saved and this build rebuilt. One geometric criterion, on scx's queries:
//!
//! - **Mutual coverage of the trimmed boundaries.** Every face of each body is probed along scx's
//!   iso lines cut to its trims (`TrimmedFace::v_spans`, `iso_pieces`), the lines' ends on its
//!   boundary included, and each probe must lie on the other body's faces as trimmed, found
//!   through its box tree (`pick_at`), within the probe's local tolerance. Each body traverses
//!   its own faces, so a face only one of them has is probed.
//! - **Modulo artificial partitions.** Which face of the other body holds a probe may change
//!   along a line (a smooth wall cut elsewhere, an extra seam): between two probes held by faces
//!   that share none, the line is halved until a probe is held by faces of both sides, so the
//!   change of face is followed down to where the two faces meet (bounded subdivision on the
//!   differences); a probe there that no face holds is a difference.
//! - **Physical boundaries.** An edge across which scx proves the faces turn (past
//!   `scx_surface::CREASE`), or with other than two faces, is a physical edge:
//!   its points (`edge_samples`) must lie on the other body's physical edges, the change from one
//!   edge to the next followed as on faces, or lie within its own recorded tolerance of an end of
//!   one of this edge's counterparts (the other body's edges holding its other probes; 0.60.2
//!   records 1.2e-4 mm at the corner it cut 0.06 µm short of the slot's side), or else the other body's faces within reach must turn
//!   there as the edge's faces do (each of them continued by one of the other's, their normals
//!   proved within `scx_surface::CREASE` along the edge about the point, `tangent_between`): where
//!   a slot's side meets a bore at its tangent point, one kernel's corner may sit a little way
//!   along a sliver thinner than the tolerance from the other's, or the crease fade into the
//!   tangent join. A smooth
//!   edge (tangent faces, a seam, a split of one surface) is a partition and may lie anywhere on
//!   the other body's faces.
//! - **Components and cavities.** The shells whose faces hold each body's probes must pair off
//!   one to one, and their regions with them: a cavity filled, two pieces fused or split differ.
//! - **Local tolerances.** A probe is within reach of the other body's face at
//!   `scx_num::units::coincident` of the body's resolution and the probe's own face's (or rim's,
//!   at its boundary) accuracy, never under the caller's floor; `pick_at` adds the other face's
//!   own coincidence. One loose vertex widens only the probes about it.
//!
//! - **Volumes and areas.** Two bodies whose measured volumes or areas are further apart than faces
//!   and rims within the widest reach of each other allow differ ([`sizes_apart`]), asked after the
//!   probes, which say where, and before the proof, which costs the most. So bodies proved the same
//!   never differ in size by this rule, and an undecided comparison was asked it too.
//!
//! - **Proof of the same.** The probes find differences; they prove nothing between them. The
//!   answer is [`SolidMatch::Same`] only when every face of each body is proved covered, whole, by
//!   the other's faces ([`certify`]): those proved within reach of all of it (the same surface, or
//!   scx's certified gap of the face, as trimmed, from another surface), its whole rim on them and
//!   the whole rim of their union not through its inside, every edge of every loop proved over
//!   its whole length by enclosures and none by samples.
//!
//! **What each step to the same rests on.** The answer is the same only at the end of
//! [`same_solid_measured`], after every one of these; each is a certified bound or a count. A
//! recorded accuracy is what a distance is allowed, never the evidence of it. *Reach* is the
//! coincidence of the resolution and the records of the entities asked, never under the floor.
//!
//! | step | what is shown | by |
//! |---|---|---|
//! | the probes ([`cover_faces`], [`cover_edges`]) | nothing of the same: they find differences, and only witness which face, edge and shell of the other body holds a point (membership) and so which shells answer to which (pairing) | `pick_at` at points |
//! | shells and regions ([`pieces`]) | the pairing so witnessed is one to one, and the regions' with it; that paired shells are the same is the faces' steps' to show | the holders of every probe |
//! | no loose edge or point ([`certify`]) | a body that has one is not compared | the shells' own lists |
//! | the two are one record ([`one_record`]) | every surface, curve, point, trim, use and record of the one is the other's, in the same places | equality, no distance |
//! | a face counts as covering ([`cover_of`]) | its surface within reach of every point of the part, the material on the same side | `same_surface`, two proved forms ([`Run::form`]), one net written another way ([`twin_nets`]: `NurbsSurface::distance_within`) or the certified gap ([`within_reach`]); the regions on both sides |
//! | fewer covering faces are asked first ([`holding`]) | the same of them alone, all the steps below | the steps below |
//! | a part of a cut face is skipped | none of the face is in it | `Face::side_of_cell`: outside its trims in uv, by [`PlaneMap`] from a turned plane's |
//! | a planar part is turned ([`turned_plane`]) | the turned box holds all of the part, each point within its lift, which the reach asked there gives up | [`PlaneMap`]: enclosures with the common origin cancelled first; else it is not turned |
//! | the part's inside ([`covered`], 3) | a witness: one point of it is on a covering face. A part with no such point is passed only where the face's rim runs through it | `pick_at`; `side_of_cell` not inside |
//! | the face's rim ([`rim_on`], 1), a stretch at a time | off the part: its box farther from the part's than its trim may be from it, or its trim off the part in uv | [`curve_box`], [`clear_of_part`], [`trim_off_part`] |
//! | | at a corner of theirs: all of it within that vertex's record | the stretch's box |
//! | | along an edge of theirs: within reach of it all along, the reach that of either edge's record | `curve_curve_gap`, once for each two whole edges ([`Run::near_whole`]) |
//! | | inside a face of theirs | its image within reach all along, on one side of trims as measured ([`side_all_along`]) |
//! | | past an end or a cut of theirs (decision 234): every point of it within twice the reach, and all such stretches that lie together, over the whole comparison, no longer than the least of their reaches | the distance at its middle and its length, summed outward; [`Run::passed_past_an_end`] |
//! | their union's rim ([`rim_not_through`], 2), a stretch at a time | off the part, its box or its image in uv | [`curve_box`], [`clear_of_part`]; its image within reach all along and off the part in uv ([`off_part`]) |
//! | | along the face's rim: within reach of it all along, the insides on one side all along; no side is asked where the stretches left without one are no longer than the least of their reaches, all that lie together ([`Run::left_unsided`]) | `curve_curve_gap`, `Curve::tangent_cone` of both and the uses' senses ([`runs_one_way`]) |
//! | | outside the face, or inside another covering face | [`side_all_along`], [`lapped`] |
//! | | along another edge of that rim: within reach of a stretch of it all along, the insides on opposite sides all along, so the union goes on across the two; a stretch without a side as above, and one past an end or a cut as above | `curve_curve_gap`, `Curve::tangent_cone` of both and the uses' senses ([`carried_on`], [`run_beside`]) |
//! | **the trims of every face of both bodies** ([`trims_held`]) | each use's image within its record of its edge at the same parameter, over all of it; a collapsed edge's image within the records of use, edge and vertex of its point; the straight piece of uv from each use to the next within the records of the two ends it joins | `pcurve_edge_gap`, `Surface::box_over` |
//! | the work ([`Run::goes_on`]) | the last query too ended within it | the charges |
//!
//! The steps on rims speak of edges' curves, while a face ends at its trims, so none of them is
//! enough without the trims' own step: it covers the edges the rims leave out too (the collapsed
//! ones, the seams and splits two uses cancel on, and the edges two covering faces share).
//!
//! **From uv to the model and back.** What decides a step to the same never passes through a rounded
//! point of the model: a turned plane's uv and the face's own go to each other by [`PlaneMap`] alone.
//! Points do pass through it where a rounding cannot make a proof: the probes and the inside point
//! (witnesses, held within reach by `pick_at`, their faces proved within reach of the whole part by
//! enclosures; the inside point is refused where its rounding is past the reach); the direction a
//! plane is turned to and the way a part is cut ([`turned_plane`], [`halves`]: any choice is sound);
//! the side of a surface's normal at a point ([`cover_of`]: read to
//! within [`SAME_WAY`]); a point past reach of a surface ([`cover_of`]: it only refuses a face); and an
//! edge's image on a surface ([`image_on`], or for a stretch of it [`stretch_image`]), of which nothing
//! is said before `pcurve_edge_gap` has bounded it from the edge.
//!
//! **The sliver convention.** Two faces' boundaries are one physical rim where, along the whole of
//! it, the distances *add* to no more than the stated ones do (scx's rule for a vertex's ball and an
//! edge's tube): the one trim from its edge (measured, within the use's record), that edge from the
//! other body's (measured, within reach), and the other trim from its own edge (measured, within
//! its use's record), whichever way each of the trims moved; at a corner the vertex's record, and
//! between two uses the records of the ends, take the middle one's place. A sliver so narrow between
//! the two trims, with the faces on the same side of the rim, the material on the same side and
//! each body's faces covering the other's, is no difference. One that a trim leaves wider than its
//! own record is not passed, however near the edges are.
//!
//! A query scx cannot answer, a change of face not followed within [`HALVINGS`], a tangency scx
//! cannot decide where it matters, or a face not proved covered makes the answer
//! [`SolidMatch::Unverified`]: nothing is taken as a match without a proof, and no query that
//! failed as a difference. The whole comparison has one budget of work ([`work_for`]); out of it,
//! the answer is that too, unless a difference was measured before. So it is, sooner, once the certified
//! gap of one face from one of the other body's has run out of a full try's work three times, or once
//! [`STUCK`] cuts of a face in a row have failed at one place.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::{Deref, DerefMut};
use std::rc::Rc;

use scx_bodyq::{BodyqError, BodyqRefusal, FaceGap, Running, Tangency, TrimmedFace};
use scx_brep::{Brep, Edge, EdgeId, EdgeShape, Entity, EntityKind, Face, FaceId, FaceSide, RegionId, ShellId, Use, UseGeom, UvSide};
use scx_curve::proximity::TangentCone;
use scx_curve::{Curve, Curve2, Line2};
use scx_num::budget::{Budget, Stop};
use scx_num::extent1d::Extent1d;
use scx_num::extent2d::Extent2d;
use scx_num::extent3d::Extent3d;
use scx_num::frame::{Frame, Sense};
use scx_num::interval::Ivl;
use scx_num::units::{Accuracy, Length, Resolution, coincident};
use scx_num::vector2d::Point2;
use scx_num::vector3d::{Alignment, Axis, Point3};
use scx_nurbs::{Approach, KnotVector};
use scx_nurbs_surface::ParamAxis::{U, V};
use scx_nurbs_surface::{Net, NurbsSurface};
use scx_surface::{
    Aim, Bracket, GapError, SheetGap, Short, Surface, WholeCell, curve_curve_gap, pcurve_edge_gap, pcurve_of, pcurve_of_projection, sheet_surface_gap,
};

/// The most pieces a part is boxed in to show something clear of it ([`clear_of_part`]).
const PIECES: usize = 64;
/// Where along a face's parameter box its iso lines are drawn, each way.
const LINES: [f64; 4] = [0.125, 0.375, 0.625, 0.875];
/// How near a trim a point beside it is tried ([`beside_a_trim`]): the part's width in uv over each of these.
const NEARER: [f64; 6] = [8.0, 32.0, 128.0, 512.0, 4096.0, 32768.0];
/// Where between its ends a line or an edge is probed, besides the ends.
const ALONG: [f64; 3] = [0.25, 0.5, 0.75];
/// How many times a stretch between two probes held by different faces is halved at most before
/// the change of face is taken as not followed.
pub const HALVINGS: u32 = 60;
/// The most knot spans of a NURBS face probed each way (spread evenly past it).
const MAX_SPANS: usize = 64;
/// The chordal sag (mm) of the points along an edge scx's edge sampler gives.
const EDGE_SAG: f64 = 0.05;
/// The work (scx budget units) a whole comparison may do, whatever the bodies: past it the
/// comparison is undecided. It runs while a design opens, so it is bounded as a whole and not
/// only query by query.
const WORK: u64 = 1 << 22;
/// The work more for each face of the two.
const WORK_PER_FACE: u64 = 1 << 14;
/// The work one enclosure of a stretch of an edge, or one point's place on a surface, may do.
const PIECE_WORK: u64 = 1 << 14;
/// The work one certified gap between two stretches of edges may do. Two kernels' fits of one curve keep little of
/// the reach apart, and take more than [`PIECE_WORK`]: out of it the stretch is halved, and all it did is lost.
const EDGE_WORK: u64 = 1 << 17;
/// The work more than that, for each use of an edge its loops make, one line across a face may do: a
/// line meeting a trim is halved to adjacent floats, some sixty pieces.
const LINE_WORK: u64 = 1 << 7;
/// The work one part of a face's certified gap from a surface may do before the part is cut, or
/// not proved; also one face's reading as the analytic surface its NURBS record stands for.
const FACE_WORK: u64 = 1 << 17;
/// The work it may do instead on the parts cut from one it ran out on, for [`BRIEF`] cuts: what a
/// whole part's needs is little changed by one halving, and each full try that ends undecided is lost.
const BRIEF_WORK: u64 = 1 << 14;
/// For how many cuts after a gap ran out its next tries are brief: the third halves each way once and
/// one of them again.
const BRIEF: u32 = 2;
/// How many tries of the full [`FACE_WORK`] at one face and one of the other body's may run out before the
/// comparison ends undecided: a face is cut towards what is not proved, and where the gap from that face is too
/// dear on the whole it is on the parts, so each cut only loses another try.
const RAN_OUT: u32 = 3;
/// What one proof that two curves keep apart counts as: scx's takes no budget and does not say what
/// it did. Some five times what one takes on the slot block of decision 97, about as many proved as
/// not (one ends unproved at its depth, after a piece or two a level).
const APART_WORK: u64 = 1 << 6;
/// The most stretches one edge is cut into before it is not proved.
const STRETCHES: usize = 1 << 12;
/// The most times the parts of one face are cut before it is not proved.
const CELLS: usize = 1 << 10;
/// The most parts in a row a face is cut into with the proof failing at one place each time. A plate's top beside a
/// bore it touches takes eleven.
const STUCK: u32 = 24;
/// The share of the whole work one face may take once it had to be cut, before it is not proved: a face that no cut
/// lines up with (the other body's faces meet along a line across it that no halving reaches) would take all the rest and
/// still end undecided. Of 97 saved bodies proved the same, the one that took most on such a face took an eighth
/// (`slot-tangent-to-bore-0.60.2.sc`, 488 parts); a face proved in one piece is not held to it.
const CUT_SHARE: u64 = 4;
/// The most times a part of a planar face is turned ([`turned_plane`]).
const TURNS: u32 = 8;
/// How many times its area a part's box may grow to when turned: twice for a square's.
const TURNED_AREA: f64 = 2.5;
/// The share of a part's reach its [`Part::lift`] may take: a plane whose axes' rounding takes more
/// (its uv are too large for its tolerance) is not turned.
const LIFTED: f64 = 1.0 / 1024.0;
/// The angle (radians) under which a direction is a plane's own axis.
const ON_AXIS: f64 = 4e-5;
/// The most pairs of stretches of two edges looked at before no more are halved, to show that they run one way
/// beside each other ([`runs_one_way`]). The pairs still waiting then are looked at too, each charged.
const WAYS: usize = 1 << 10;
/// The share of the reach a stretch of rim may be long to be left without a proven side ([`Run::left_unsided`]): so
/// the one or two of them over a corner stay under the reach together.
const SHORT: f64 = 0.25;
/// The angle (radians) under which two surfaces' normals run the same way, or against.
const SAME_WAY: f64 = std::f64::consts::FRAC_PI_3;

/// The work [`same_solid`] is given for two bodies: some for any two, more by their faces.
#[must_use]
pub fn work_for(first: &crate::Body, second: &crate::Body) -> u64 {
    let faces = first.face_count().saturating_add(second.face_count());
    WORK.saturating_add(WORK_PER_FACE.saturating_mul(u64::try_from(faces).unwrap_or(u64::MAX)))
}

/// How two solids compare ([`same_solid`]).
#[derive(Debug, Clone, PartialEq)]
pub enum SolidMatch {
    /// The same region: each boundary covers the other.
    Same(Coverage),
    /// Measured to differ.
    Differs(Finding),
    /// Neither shown the same nor shown to differ.
    Unverified(Finding),
}

/// What the comparison measured on two solids it found the same.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Coverage {
    /// How many points were probed, both ways.
    pub probes: usize,
    /// How many changes of face (or edge) along a line were followed down to where they meet.
    pub changes: usize,
    /// The widest gap measured from a face's probe to the other body's faces (mm).
    pub widest: f64,
    /// That probe.
    pub widest_at: [f64; 3],
    /// The widest gap measured from a physical edge's probe to the other body's physical edges
    /// that hold it (mm), within their recorded tolerances.
    pub widest_edge: f64,
    /// The work done (scx budget units), never past what the comparison was given but for the
    /// last charge of the query that ran out.
    pub work: u64,
    /// The most tries at the certified gap of one face from one of the other body's that ran out of the
    /// work a try may do; the comparison ends undecided at three.
    pub ran_out: u32,
}

/// What was found: on which body, where.
#[derive(Debug, Clone, PartialEq)]
pub enum Finding {
    /// A point of a face of one body (`of_first`) lies on no face of the other.
    FaceOff { of_first: bool, at: [f64; 3] },
    /// A point of a physical edge of one body lies on no physical edge of the other.
    EdgeOff { of_first: bool, at: [f64; 3] },
    /// A face of one body (`of_first`) lies on a face of the other with its material on the
    /// other side.
    Sides { of_first: bool, at: [f64; 3] },
    /// The bodies' shells (solid pieces and cavities) do not pair off one to one.
    Pieces { first: usize, second: usize },
    /// The bodies enclose different volumes (mm³), past what faces within reach of each other can.
    Volume { first: f64, second: f64 },
    /// The bodies' faces have different areas (mm²), past what faces and rims within reach of each other can.
    Area { first: f64, second: f64 },
    /// A body has no exact form to compare.
    NoForm,
    /// A question that could not be answered: what it was, and where when it was at a point.
    Undecided { what: String, at: Option<[f64; 3]> },
}

/// An edge as the comparison reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// The faces across it are proved tangent (a seam, a split of one surface, a tangent join):
    /// a partition of a smooth wall.
    Smooth,
    /// The faces turn across it, or it has other than two faces: a physical edge.
    Crease,
    /// scx could not tell.
    Unknown,
}

/// What stops the comparison: a difference measured, or a question not answered.
enum Stopped {
    Differs(Finding),
    Unverified(Finding),
}

fn undecided(what: &str, e: &BodyqError) -> Stopped {
    Stopped::Unverified(Finding::Undecided { what: format!("{what} could not be decided ({e:?})"), at: None })
}

fn arr(p: Point3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

/// One body of the two and what is read of it once.
struct Side<'a> {
    brep: &'a Brep,
    first: bool,
    /// The kinds of its edges asked so far ([`kind`]).
    kinds: RefCell<BTreeMap<EdgeId, Kind>>,
}

/// One query's budget, its work taken off what the comparison has left when it is dropped.
struct Meter<'s> {
    budget: Budget,
    spent: &'s Cell<u64>,
}

impl Deref for Meter<'_> {
    type Target = Budget;
    fn deref(&self) -> &Budget {
        &self.budget
    }
}

impl DerefMut for Meter<'_> {
    fn deref_mut(&mut self) -> &mut Budget {
        &mut self.budget
    }
}

impl Drop for Meter<'_> {
    fn drop(&mut self) {
        // One more for the query itself, so none is free.
        self.spent.set(self.spent.get().saturating_add(self.budget.used()).saturating_add(1));
    }
}

/// The comparison's state: the work it may do and has done, the stop, what was measured, and which
/// of the other body's shells hold each shell's probes, each way.
struct Run<'s> {
    work: u64,
    spent: &'s Cell<u64>,
    stop: &'s Stop,
    floor: f64,
    /// What a full try at a certified gap of two faces may take: [`FACE_WORK`].
    face_work: u64,
    coverage: Coverage,
    /// For each shell of the probing body, the shells of the other body every one of its probes
    /// was held by (the meet of their sets); per direction.
    shells: [BTreeMap<ShellId, BTreeSet<ShellId>>; 2],
    /// The analytic surface each NURBS face asked so far was proved to stand for ([`Run::form`]),
    /// by whether it is of the first body.
    forms: RefCell<BTreeMap<(bool, FaceId), Option<Surface>>>,
    /// How far the trims of each face asked so far lie from its edges ([`trims_of`]), keyed as
    /// [`Self::forms`].
    trims: RefCell<BTreeMap<(bool, FaceId), Option<Rc<Vec<Trim>>>>>,
    /// For each edge (keyed as [`Self::forms`]), the other body's edges it was asked near all along its
    /// whole length ([`Run::near_whole`]).
    along: RefCell<BTreeMap<(bool, EdgeId), BTreeMap<EdgeId, Along>>>,
    /// What was found of each stretch of an edge asked near a stretch of another ([`Run::stretch_near`]).
    stretches: RefCell<BTreeMap<Stretches, bool>>,
    /// The stretches of each edge proved near a stretch of another ([`Run::shown_near`]).
    shown: RefCell<BTreeMap<[Whose; 2], Vec<Shown>>>,
    /// The bounds of each stretch of an edge asked so far ([`Run::bounds`]), by its ends' bits.
    bounds: RefCell<HashMap<(Whose, [u64; 2]), Bounds>>,
    /// How many full tries at the certified gap of each face from each of the other body's ran out, keyed as
    /// [`Self::forms`] ([`Run::again`]).
    ran_out: RefCell<BTreeMap<(bool, FaceId, FaceId), u32>>,
    /// Where stretches of the covering faces' rims were left without a proven side, on the face being proved
    /// ([`Run::left_unsided`]): by connected lots.
    unsided: Vec<Lot>,
    /// The stretches left so past an end of a face's rim, of the whole comparison ([`Run::left_past_an_end`]).
    past_ends: Vec<Lot>,
}

/// A stretch of an edge proved within `within` mm of a stretch of another all along.
#[derive(Clone, Copy)]
struct Shown {
    over: Extent1d,
    beside: Extent1d,
    within: f64,
}

/// An edge, with whether it is of the first body.
type Whose = (bool, EdgeId);

/// The box of a stretch of an edge and the cone of its directions, each `None` where scx gives none.
type Bounds = (Option<Extent3d>, Option<TangentCone>);

/// One question of [`Run::stretch_near`]: each edge with whether it is of the first body, and the ends of its
/// stretch; and the reach asked. The numbers by their bits: only the very same question is known.
type Stretches = ([(bool, EdgeId, [u64; 2]); 2], u64);

/// Stretches left without a proven side that lie together ([`Run::left_unsided`]).
#[derive(Clone, Copy)]
struct Lot {
    /// The box that holds them.
    space: Extent3d,
    /// The widest of their reaches: what lies within it of the box is of the lot too.
    widest: Length,
    /// The least of their reaches: how long the lot may be.
    least: Length,
}

/// What is known of one whole edge's distance from another: within `within` mm of it all along, proved, if
/// it is; and the widest reach (mm) that was not shown.
#[derive(Clone, Copy, Default)]
struct Along {
    within: Option<f64>,
    not: Option<f64>,
}

impl<'s> Run<'s> {
    fn new(work: u64, spent: &'s Cell<u64>, stop: &'s Stop, floor: f64) -> Self {
        Run {
            work,
            spent,
            stop,
            floor,
            face_work: FACE_WORK,
            coverage: Coverage::default(),
            shells: [BTreeMap::new(), BTreeMap::new()],
            forms: RefCell::default(),
            trims: RefCell::default(),
            along: RefCell::default(),
            stretches: RefCell::default(),
            shown: RefCell::default(),
            bounds: RefCell::default(),
            ran_out: RefCell::default(),
            unsided: Vec::new(),
            past_ends: Vec::new(),
        }
    }

    /// A query's budget: all the comparison has left.
    fn budget(&self) -> Meter<'s> {
        self.budget_within(u64::MAX)
    }

    fn budget_within(&self, most: u64) -> Meter<'s> {
        Meter { budget: Budget::new(self.work.saturating_sub(self.spent.get()).min(most)), spent: self.spent }
    }

    /// Whether the comparison goes on: `Err` once its work is done or it was stopped.
    fn goes_on(&self) -> Result<(), Stopped> {
        if self.stop.check().is_err() {
            return Err(not_proved("the comparison was stopped", None));
        }
        if self.spent.get() >= self.work {
            return Err(not_proved("the comparison ran out of the work it is given", None));
        }
        Ok(())
    }

    /// Count a full try at the certified gap of the part's face from face `g` that ran out. `Err`, the comparison
    /// undecided, at [`RAN_OUT`] for the two: it only ever ends a proof sooner, so nothing is the same by it.
    fn again(&self, part: &Part<'_>, g: FaceId, at: Option<Point3>) -> Result<(), Stopped> {
        let mut ran_out = self.ran_out.borrow_mut();
        let tries = ran_out.entry((part.from.first, part.face.id(), g)).or_default();
        *tries += 1;
        if *tries >= RAN_OUT {
            return Err(not_proved("whether two faces lie together could not be decided in the work it is given", at.map(arr)));
        }
        Ok(())
    }

    /// Count work done outside any query's budget (scx's trim queries take none).
    fn charge(&self, work: u64) {
        self.spent.set(self.spent.get().saturating_add(work));
    }

    /// The work of one enclosure ([`PIECE_WORK`]).
    fn piece_budget(&self) -> Meter<'s> {
        self.budget_within(PIECE_WORK)
    }

    /// The analytic surface face `f` of `b` stands for: its own, or for a NURBS record the one scx
    /// proves it to be over the box that encloses the face ([`certify`] speaks of all of `uv_enclosure`, which
    /// `uv_extent` may fall short of), within an eighth of the body's resolution
    /// (`scx_surface::recognize`). `None` for any other record and where none is proved.
    fn form(&self, b: &Side<'_>, f: Face<'_>) -> Option<Surface> {
        match f.surface() {
            Surface::Nurbs(_) => {}
            Surface::Procedural(_) => return None,
            own => return Some(own.clone()),
        }
        let known = self.forms.borrow().get(&(b.first, f.id())).cloned();
        known.unwrap_or_else(|| {
            let within = Accuracy::new(Length::from_mm(b.brep.resolution().zone().mm() / 8.0));
            let found = f.uv_enclosure().zip(within).and_then(|(over, within)| {
                scx_surface::recognize(f.surface(), &over, within, &mut self.budget_within(FACE_WORK), self.stop).ok().flatten()
            });
            let form = found.map(|r| r.surface);
            self.forms.borrow_mut().insert((b.first, f.id()), form.clone());
            form
        })
    }

    /// The entities of `want` of `b` within `reach` of `p`, each with its distance.
    fn near(&self, b: &Side<'_>, p: Point3, reach: Length, want: EntityKind) -> Result<Vec<Hit>, Stopped> {
        self.goes_on()?;
        if want == EntityKind::Face {
            return self.faces_at(b, p, reach);
        }
        let picked =
            scx_bodyq::pick_at(b.brep, &[p], want, reach, &mut self.budget(), self.stop).map_err(|e| undecided("a point's place on a body", &e))?;
        Ok(picked.into_iter().flatten().map(|h| Hit { entity: h.entity, distance: h.distance }).collect())
    }

    /// The faces of `b` within `reach` of `p` (plus each entity's own coincidence), nearest first: those
    /// `pick_at` gives, asked the other way round. `pick_at` places the surface's foot in the face's trims
    /// first and, unless it is well inside, measures every edge of the face: at a point of a rim, of all the
    /// edges of a plate's top. Here the edges whose boxes come near enough are measured first; one within
    /// reach holds the point, and only without one is the foot placed. `distance` is that of what holds the
    /// point: no less than the face's ([`Run::foot_in`]).
    fn faces_at(&self, b: &Side<'_>, p: Point3, reach: Length) -> Result<Vec<Hit>, Stopped> {
        let what = "a point's place on a body";
        let own = |acc: Option<Accuracy>| reach.mm() + coincident(b.brep.resolution(), acc.unwrap_or(Accuracy::ZERO), Accuracy::ZERO).mm();
        let Some(window) = Extent3d::from_point(p).and_then(|w| w.expanded(own(None))) else { return Ok(Vec::new()) };
        let mut budget = self.budget();
        let mut edges: BTreeMap<EdgeId, Option<f64>> = BTreeMap::new();
        let mut hits = Vec::new();
        for face in b.brep.faces_meeting(window) {
            if self.stop.check().is_err() {
                return Err(not_proved("the comparison was stopped", None));
            }
            let within = own(face.accuracy());
            let mut best: Option<f64> = None;
            for u in face.uses() {
                let edge = u.edge();
                if edge.bounding_box().is_some_and(|b| !b.contains_point(p, within)) {
                    continue;
                }
                let d = match edges.get(&edge.id()) {
                    Some(d) => *d,
                    None => {
                        let d = if matches!(edge.shape(), EdgeShape::Collapsed) {
                            let at = Entity::Vertex(edge.start().id());
                            let hits = self.near(b, p, Length::from_mm(within), EntityKind::Vertex)?;
                            hits.iter().find(|h| h.entity == at).map(|h| h.distance)
                        } else {
                            let foot = scx_bodyq::edge_closest_point(b.brep, edge.id(), p, &mut budget, self.stop);
                            Some(foot.map_err(|e| undecided(what, &e))?.distance.mm())
                        };
                        edges.insert(edge.id(), d);
                        d
                    }
                };
                best = [best, d.filter(|d| *d <= within)].into_iter().flatten().reduce(f64::min);
            }
            // A rim past the reach asked, if within the coincidence: the face itself may be nearer.
            if best.is_none_or(|d| d > reach.mm()) {
                best = [best, self.foot_in(face, p, within, &mut budget)?].into_iter().flatten().reduce(f64::min);
            }
            hits.extend(best.map(|distance| Hit { entity: Entity::Face(face.id()), distance }));
        }
        hits.sort_by(|a, b| a.distance.total_cmp(&b.distance).then(a.entity.cmp(&b.entity)));
        Ok(hits)
    }

    /// The distance of `p` from the surface of `face`, where that is within `within` and its foot there is
    /// in the face's trims.
    fn foot_in(&self, face: Face<'_>, p: Point3, within: f64, budget: &mut Budget) -> Result<Option<f64>, Stopped> {
        budget.charge(1).map_err(|_| not_proved("the comparison ran out of the work it is given", None))?;
        let Some(uv) = face.uv_box() else { return Err(not_proved("a face has no box of its parameters", None)) };
        let Ok(i) = face.surface().invert(p, None, Some(&uv), budget, self.stop) else {
            return Err(not_proved("a point's place on a surface could not be answered", Some(arr(p))));
        };
        let foot = i.into_foot();
        if foot.distance > within {
            return Ok(None);
        }
        match face.contains_uv(foot.at) {
            Some(UvSide::Inside | UvSide::Near) => Ok(Some(foot.distance)),
            Some(UvSide::Outside) => Ok(None),
            None => Err(not_proved("a point could not be placed in a face's trims", Some(arr(p)))),
        }
    }

    /// Whether the whole of edge `e` of `from` is proved within `reach` of edge `g` of `to`
    /// (`curve_curve_gap`), asked once for each reach that tells something new: both faces at an edge ask
    /// it, of their rims and of the rims that cover them.
    fn near_whole(&self, from: &Side<'_>, e: EdgeId, to: &Side<'_>, g: EdgeId, reach: Length) -> Result<bool, Stopped> {
        let key = (from.first, e);
        let known = self.along.borrow().get(&key).and_then(|m| m.get(&g)).copied().unwrap_or_default();
        if known.within.is_some_and(|w| w <= reach.mm()) {
            return Ok(true);
        }
        if known.not.is_some_and(|n| reach.mm() <= n) {
            return Ok(false);
        }
        let shape = |b: &Side<'_>, e: EdgeId| match b.brep.edge(e).map(Edge::shape) {
            Some(EdgeShape::Curve { curve, interval }) => Some((curve.clone(), *interval)),
            _ => None,
        };
        let Some(((curve, over), (gc, gi))) = shape(from, e).zip(shape(to, g)) else { return Ok(false) };
        // The one curve, over no more of it than theirs, is on it.
        let one = curve == gc && gi.min() <= over.min() && over.max() <= gi.max();
        let near = one || {
            let mut budget = self.gap_budget();
            near_all_along(curve_curve_gap(&curve, &over, &gc, &gi, Aim::Against(reach.mm()), &mut budget, self.stop), reach)?
        };
        let mut along = self.along.borrow_mut();
        let known = along.entry(key).or_default().entry(g).or_default();
        if near {
            known.within = Some(reach.mm());
            self.show_near([key, (to.first, g)], Shown { over, beside: gi, within: reach.mm() });
        } else {
            known.not = Some(reach.mm());
        }
        Ok(near)
    }

    /// Whether the stretch `over` of `curve`, edge `e` of `from`, is proved within `reach` of the stretch
    /// `beside` of `theirs`, edge `g` of `to` (`curve_curve_gap`; the same body, for two edges of one rim). Each
    /// is asked once in a comparison: every part a face is cut into asks it again of the same rims. An
    /// answer scx did not reach is kept only where it had all of [`PIECE_WORK`], the most any gets.
    fn stretch_near(
        &self,
        (from, e, curve, over): (&Side<'_>, EdgeId, &Curve, &Extent1d),
        (to, g, theirs, beside): (&Side<'_>, EdgeId, &Curve, &Extent1d),
        reach: Length,
    ) -> Result<bool, Stopped> {
        let ends = |x: &Extent1d| [x.min().to_bits(), x.max().to_bits()];
        let key = ([(from.first, e, ends(over)), (to.first, g, ends(beside))], reach.mm().to_bits());
        let pair = [(from.first, e), (to.first, g)];
        if self.shown_near(pair, over, beside, reach) {
            return Ok(true);
        }
        let whole = self.work.saturating_sub(self.spent.get()) >= EDGE_WORK;
        if let Some(&known) = self.stretches.borrow().get(&key) {
            return Ok(known);
        }
        let mut budget = self.gap_budget();
        let gap = curve_curve_gap(curve, over, theirs, beside, Aim::Against(reach.mm()), &mut budget, self.stop);
        let answered = gap.is_ok();
        let near = near_all_along(gap, reach)?;
        if near {
            self.show_near(pair, Shown { over: *over, beside: *beside, within: reach.mm() });
        }
        if answered || whole {
            self.stretches.borrow_mut().insert(key, near);
        }
        Ok(near)
    }

    /// The box and the directions of the stretch `over` of `curve`, the edge `of`. Asked once in a comparison: the
    /// stretches of two edges are halved the same way each time they are asked beside each other.
    fn bounds(&self, of: Whose, curve: &Curve, over: Extent1d) -> Bounds {
        let key = (of, [over.min().to_bits(), over.max().to_bits()]);
        if let Some(known) = self.bounds.borrow().get(&key) {
            return *known;
        }
        self.charge(1);
        let found = (curve_box(curve, over), curve.tangent_cone(over.min(), over.max()));
        self.bounds.borrow_mut().insert(key, found);
        found
    }

    /// The budget of one gap between two stretches of edges ([`EDGE_WORK`]).
    fn gap_budget(&self) -> Meter<'s> {
        self.budget_within(EDGE_WORK)
    }

    /// Whether the stretch `over` of the first edge is part of one already proved within `reach` of a part of the
    /// stretch `beside` of the second.
    fn shown_near(&self, pair: [Whose; 2], over: &Extent1d, beside: &Extent1d, reach: Length) -> bool {
        let holds = |a: &Extent1d, b: &Extent1d| a.min() <= b.min() && b.max() <= a.max();
        let shown = self.shown.borrow();
        shown.get(&pair).into_iter().flatten().any(|s| s.within <= reach.mm() && holds(&s.over, over) && holds(beside, &s.beside))
    }

    fn show_near(&self, pair: [Whose; 2], found: Shown) {
        self.shown.borrow_mut().entry(pair).or_default().push(found);
    }

    /// The other body's edges the whole of edge `e` of `b` is already proved within `reach` of.
    fn runs_along(&self, b: &Side<'_>, e: EdgeId, reach: Length) -> Vec<EdgeId> {
        let along = self.along.borrow();
        let known = along.get(&(b.first, e)).into_iter().flatten();
        known.filter(|(_, a)| a.within.is_some_and(|w| w <= reach.mm())).map(|(g, _)| *g).collect()
    }

    /// Leave a stretch of a covering face's rim without a proven side (`left`: its box, and the widest and the least reach
    /// of the rims it is along): at a corner some stretch always is, however short. Only where it and all others
    /// left so that it lies together with are no longer than the least reach of them all, by the box that holds
    /// them: of one edge, of edges that follow each other, over a closed edge's start or in the next part of a
    /// cut face. Else `false`: a long run whose side is not known never passes as many short ones.
    ///
    /// In whatever order they come the answer is one. Two lots are one where their boxes are within the wider of their
    /// widest reaches. A stretch more only grows a lot's box and widest reach, so what was one lot stays one, and the
    /// lots at the end are the same however they were joined; and it only lessens the least reach, so a lot
    /// refused before the last stretch came is part of one refused after it.
    fn left_unsided(&mut self, left: Lot) -> bool {
        let mut lots = std::mem::take(&mut self.unsided);
        let short = self.lay(left, &mut lots);
        self.unsided = lots;
        short
    }

    /// [`Self::left_unsided`] for a stretch past an end of the face's rim, off that rim by more than the reach but no
    /// more than twice. It is short enough among the others of the face, and among all of its kind so far in the
    /// comparison, whichever face they were left on: at one corner no more passes for being asked by several faces.
    fn left_past_an_end(&mut self, left: Lot) -> bool {
        let mut lots = std::mem::take(&mut self.past_ends);
        let short = self.lay(left, &mut lots);
        self.past_ends = lots;
        self.left_unsided(left) && short
    }

    /// Whether a stretch `long` in all, in the box `space`, whose middle is `off` what should hold it, passes past an end:
    /// where every point of it is within twice the `reach`, and it is short with the others there
    /// ([`Self::left_past_an_end`]).
    fn passed_past_an_end(&mut self, off: f64, long: f64, space: Extent3d, reach: Length) -> bool {
        outward(off + long) <= 2.0 * reach.mm() && self.left_past_an_end(Lot { space, widest: reach, least: reach })
    }

    /// Lay `left` to those of `lots` it lies together with: whether the lot they make is short.
    fn lay(&self, left: Lot, lots: &mut Vec<Lot>) -> bool {
        let mut lot = left;
        // The box grows with each lot it takes, and may then touch one passed before.
        loop {
            self.charge(u64::try_from(lots.len()).unwrap_or(u64::MAX));
            let before = lots.len();
            lots.retain(|other| {
                let apart = boxes_apart(&lot.space, &other.space, wider(lot.widest, other.widest).mm());
                if !apart {
                    lot = Lot {
                        space: lot.space.union(other.space),
                        widest: wider(lot.widest, other.widest),
                        least: Length::from_mm(lot.least.mm().min(other.least.mm())),
                    };
                }
                apart
            });
            if lots.len() == before {
                break;
            }
        }
        lots.push(lot);
        lot.space.size().length() <= lot.least.mm()
    }

    /// The reach of a probe on an entity of `from` of accuracy `acc`: their coincidence, never
    /// under the floor.
    fn reach(&self, from: &Brep, acc: Option<Accuracy>) -> Length {
        let c = coincident(from.resolution(), acc.unwrap_or(Accuracy::ZERO), Accuracy::ZERO).mm();
        Length::from_mm(c.max(self.floor))
    }

    /// The faces of `to` (or its proved physical edges, `edges`) within `reach` of `p`, nearest
    /// first; the gap to the nearest is kept as measured. An edge probe near none of `to`'s
    /// proved creases but near an edge whose kind scx left undecided stops the comparison
    /// undecided: where the kind matters it needs a proof.
    fn held(&mut self, to: &Side<'_>, p: Point3, reach: Length, edges: bool) -> Result<Vec<Entity>, Stopped> {
        self.goes_on()?;
        let want = if edges { EntityKind::Edge } else { EntityKind::Face };
        let picked = self.near(to, p, reach, want)?;
        self.coverage.probes += 1;
        let mut hits = Vec::new();
        let mut unknown = false;
        for h in picked {
            match h.entity {
                Entity::Edge(e) => match to.brep.edge(e).map(|e| kind(self, to, e)).transpose()?.flatten() {
                    Some(Kind::Crease) => hits.push(h),
                    Some(Kind::Unknown) => unknown = true,
                    _ => {}
                },
                Entity::Face(_) => hits.push(h),
                _ => {}
            }
        }
        if edges && hits.is_empty() && unknown {
            return Err(Stopped::Unverified(Finding::Undecided {
                what: "whether the other body's edge here is physical could not be decided".into(),
                at: Some(arr(p)),
            }));
        }
        if let Some(near) = hits.first() {
            if edges {
                self.coverage.widest_edge = self.coverage.widest_edge.max(near.distance);
            } else {
                // A rim within reach holds a point as well as the face does, but the face may be nearer:
                // what is told is the distance from the faces.
                let mut nearest = near.distance;
                let mut budget = self.budget();
                for h in &hits {
                    if nearest <= self.coverage.widest {
                        break;
                    }
                    if let Entity::Face(f) = h.entity
                        && let Some(face) = to.brep.face(f)
                        && let Some(d) = self.foot_in(face, p, reach.mm(), &mut budget)?
                    {
                        nearest = nearest.min(d);
                    }
                }
                if nearest > self.coverage.widest {
                    self.coverage.widest = nearest;
                    self.coverage.widest_at = arr(p);
                }
            }
        }
        Ok(hits.into_iter().map(|h| h.entity).collect())
    }
}

/// The shell on the material side of face `f` of `b`: the side whose region is solid, else the
/// front.
fn material_shell(b: &Brep, f: FaceId) -> Option<ShellId> {
    let face = b.face(f)?;
    let solid = |side| face.shell(side).region().is_solid();
    let side = if solid(FaceSide::Back) && !solid(FaceSide::Front) { FaceSide::Back } else { FaceSide::Front };
    Some(face.shell(side).id())
}

fn region_of(b: &Brep, s: ShellId) -> Option<RegionId> {
    b.shell(s).map(|s| s.region().id())
}

/// What kind of edge `e` of `b` is, `None` for one with no curve: smooth and crease only on scx's proof (or
/// other than two faces, an opening); one scx leaves undecided or cannot read is unknown, and a query that
/// ran out of work, was cancelled or failed stops the comparison. Asked of scx once and only when
/// something turns on it: on a body with spline rounds it is the dearest question of all, and a face off
/// the other body answers without it.
fn kind(run: &Run<'_>, b: &Side<'_>, e: Edge<'_>) -> Result<Option<Kind>, Stopped> {
    if !matches!(e.shape(), EdgeShape::Curve { .. }) {
        return Ok(None);
    }
    if let Some(k) = b.kinds.borrow().get(&e.id()) {
        return Ok(Some(*k));
    }
    run.goes_on()?;
    let kind = if e.fins().len() != 2 {
        Kind::Crease
    } else {
        match scx_bodyq::tangent_all_along(b.brep, e.id(), scx_surface::CREASE, &mut run.budget(), run.stop) {
            Ok(Tangency::Tangent { .. }) => Kind::Smooth,
            Ok(Tangency::NotTangent { .. }) => Kind::Crease,
            Ok(_) | Err(BodyqError::Unsupported(_) | BodyqError::Refused(_)) => Kind::Unknown,
            Err(e) => return Err(undecided("whether the faces turn across an edge", &e)),
        }
    };
    b.kinds.borrow_mut().insert(e.id(), kind);
    Ok(Some(kind))
}

/// What holds a probe: the other body's entities within its reach, or `None` for a point of a
/// physical edge where its faces are proved tangent (no physical edge there to hold it), which
/// any holder may meet.
type Holders = Option<Vec<Entity>>;

/// A probe along a line on a member: its parameter and what holds it.
type Probe<P> = (P, Holders);

/// Whether two probes share a holder: no change of holder between them to follow.
fn share(a: &Holders, b: &Holders) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.iter().any(|x| b.contains(x)),
        _ => true,
    }
}

/// How a probe is held: its parameter, point and reach in, its holders out, or what stops.
type Hold<'h, P> = dyn FnMut(&mut Run<'_>, P, Point3, Length) -> Result<Holders, Stopped> + 'h;

/// Follow every change of holder along `chain` (probes in order along a line), halving each
/// stretch whose ends share no holder until a probe between is held by both sides. `at` gives a
/// parameter's point and reach (`None` for one off the line's member), `mid` a stretch's middle,
/// `hold` what holds a probe.
fn follow<P: Copy>(
    run: &mut Run<'_>,
    chain: &[Probe<P>],
    at: &dyn Fn(P) -> Result<Option<(Point3, Length)>, Stopped>,
    mid: &dyn Fn(P, P) -> P,
    hold: &mut Hold<'_, P>,
) -> Result<(), Stopped> {
    let mut todo: Vec<(Probe<P>, Probe<P>, u32)> = chain
        .windows(2)
        .filter_map(|w| match w {
            [a, b] => Some((a.clone(), b.clone(), 0)),
            _ => None,
        })
        .collect();
    while let Some(((pa, ha), (pb, hb), depth)) = todo.pop() {
        if share(&ha, &hb) {
            continue;
        }
        run.goes_on()?;
        if depth >= HALVINGS {
            let at = at(pa)?.map(|(p, _)| arr(p));
            return Err(Stopped::Unverified(Finding::Undecided { what: "where the faces change could not be followed".into(), at }));
        }
        let m = mid(pa, pb);
        let Some((p, reach)) = at(m)? else { continue };
        let hm = hold(run, m, p, reach)?;
        run.coverage.changes += usize::from(share(&hm, &ha) && share(&hm, &hb));
        todo.push(((m, hm.clone()), (pb, hb), depth + 1));
        todo.push(((pa, ha), (m, hm), depth + 1));
    }
    Ok(())
}

/// The parameters along `span`: its ends, [`ALONG`] between, and those of `extra` inside it (the
/// middles of a NURBS face's knot spans), in order.
fn along(span: Extent1d, extra: &[f64]) -> Vec<f64> {
    let mut out = vec![span.min()];
    out.extend(ALONG.iter().map(|f| span.evaluate(*f)));
    out.extend(extra.iter().copied().filter(|k| span.contains_value(*k, 0.0)));
    out.push(span.max());
    out.sort_by(f64::total_cmp);
    out.dedup();
    out
}

/// The middles of the knot spans of a NURBS face's surface along `axis` inside `over`, at most
/// [`MAX_SPANS`] spread evenly; none for any other kind. Every span of a net then has probes: a
/// control point moves the surface over the four spans about it only.
fn span_middles(surface: &Surface, axis: scx_nurbs_surface::ParamAxis, over: Extent1d) -> Vec<f64> {
    let Surface::Nurbs(n) = surface else { return Vec::new() };
    let mids: Vec<f64> = n
        .knots(axis)
        .windows(2)
        .filter_map(|w| match w {
            [a, b] if a < b => Extent1d::spanning(*a, *b).map(|s| s.mid()),
            _ => None,
        })
        .filter(|m| over.contains_value(*m, 0.0))
        .collect();
    let step = mids.len().div_ceil(MAX_SPANS).max(1);
    mids.into_iter().step_by(step).collect()
}

/// Probe every face of `from` against `to`'s faces.
fn cover_faces(run: &mut Run<'_>, from: &Side<'_>, to: &Side<'_>) -> Result<(), Stopped> {
    let dir = usize::from(!from.first);
    for face in from.brep.faces() {
        let id = face.id();
        let tf = scx_bodyq::trimmed_face(from.brep, id).map_err(|e| undecided("a face's trims", &e))?;
        let bounds = tf.uv_bounds();
        let inner = run.reach(from.brep, face.accuracy());
        let rim = run.reach(from.brep, face.rim_accuracy());
        let at = |uv: Point2| -> Result<Option<(Point3, Length)>, Stopped> {
            match face.contains_uv(uv) {
                Some(UvSide::Outside) => Ok(None),
                side => {
                    let s = tf.sample(uv).map_err(|e| undecided("a point of a face", &e))?;
                    Ok(Some((s.point, if side == Some(UvSide::Inside) { inner } else { rim })))
                }
            }
        };
        let mid = |a: Point2, b: Point2| a.midpoint(b);
        // The lines: v running at fixed u, then u running at fixed v; on a NURBS face also one
        // through the middle of each knot span, each probed at every span's middle too.
        let (us, vs) = (span_middles(face.surface(), U, bounds.x_interval()), span_middles(face.surface(), V, bounds.y_interval()));
        let fixed = |f: f64| bounds.min().lerp(bounds.max(), f);
        let at_u = LINES.iter().map(|f| fixed(*f).x).chain(us.iter().copied());
        let at_v = LINES.iter().map(|f| fixed(*f).y).chain(vs.iter().copied());
        let mut lines: Vec<Vec<Point2>> = Vec::new();
        for u in at_u {
            let spans = tf.v_spans(u, &mut run.budget(), run.stop).map_err(|e| undecided("a face's lines", &e))?;
            lines.extend(spans.into_iter().map(|s| along(s, &vs).into_iter().map(|v| Point2::new(u, v)).collect()));
        }
        for v in at_v {
            match scx_bodyq::iso_pieces(from.brep, id, Running::U, v, &mut run.budget(), run.stop) {
                Ok(pieces) => lines.extend(pieces.into_iter().map(|piece| along(piece.span, &us).into_iter().map(|u| Point2::new(u, v)).collect())),
                // A line through a pole has no curve; the lines the other way cross it.
                Err(BodyqError::Refused(BodyqRefusal::Singular { .. })) => {}
                Err(e) => return Err(undecided("a face's lines", &e)),
            }
        }
        if lines.is_empty() {
            return Err(Stopped::Unverified(Finding::Undecided { what: "a face could not be probed: no line crosses it".into(), at: None }));
        }
        let shell = material_shell(from.brep, id);
        // Every probe, those of the halvings too, narrows which of the other body's shells this
        // face's shell can be.
        let mut hold = |run: &mut Run<'_>, _: Point2, p: Point3, reach: Length| -> Result<Holders, Stopped> {
            let held = run.held(to, p, reach, false)?;
            if held.is_empty() {
                return Err(Stopped::Differs(Finding::FaceOff { of_first: from.first, at: arr(p) }));
            }
            if let Some(s) = shell {
                let theirs: BTreeSet<ShellId> =
                    held.iter().filter_map(|h| if let Entity::Face(f) = h { material_shell(to.brep, *f) } else { None }).collect();
                run.shells[dir].entry(s).and_modify(|set| set.retain(|x| theirs.contains(x))).or_insert(theirs);
            }
            Ok(Some(held))
        };
        for line in lines {
            let mut chain: Vec<Probe<Point2>> = Vec::new();
            for uv in line {
                let Some((p, reach)) = at(uv)? else { continue };
                chain.push((uv, hold(run, uv, p, reach)?));
            }
            follow(run, &chain, &at, &mid, &mut hold)?;
        }
    }
    Ok(())
}

/// Whether face `f` of `b` faces against its surface's normal: its material is on the surface's
/// front (as `scx_bodyq::trimmed_face` turns its normal out of the material).
fn turned(b: &Brep, f: FaceId) -> bool {
    b.face(f).is_some_and(|face| face.shell(FaceSide::Front).region().is_solid())
}

/// `curve`'s image over `over` on a spline surface, whose normal scx reads only through one
/// (`tangent_between`), where it is proved within `reach` of the curve all along: the one `stored`, where
/// the face has the edge, else its projection. `None` on a surface with a normal of its own, and where it is
/// not proved. A straight line for an image ([`stretch_image`]) is not enough here: with one a saved round was
/// said to run on smoothly where the rebuilt one has an edge, though it has a crease of its own a hair beside it.
fn seen_on(run: &Run<'_>, curve: &Curve, surface: &Surface, stored: Option<Curve2>, over: Extent1d, reach: Length) -> Option<Curve2> {
    if !matches!(surface, Surface::Nurbs(_)) {
        return None;
    }
    let image = stored.or_else(|| image_on(curve, surface, over, Resolution::default(), reach))?;
    let gap = pcurve_edge_gap(surface, &image, curve, &over, Aim::Against(reach.mm()), &mut run.piece_budget(), run.stop).ok()?;
    (gap.exceeds(reach.mm()) == Some(false)).then_some(image)
}

/// The stretches of `curve` beside `t` that leave it out, each way along `over`: from `w` to twice that
/// away, or as much of it as lies within `reach` of `p`, the curve's point at `t`. None where the edge ends.
fn beside(curve: &Curve, over: Extent1d, t: f64, w: f64, p: Point3, reach: Length) -> Vec<Extent1d> {
    let away = |t: f64| (curve.point(t) - p).length();
    [-1.0, 1.0]
        .into_iter()
        .filter_map(|way| {
            let far = away(over.clamp_value(t + 2.0 * way * w));
            let w = if far > 0.5 * reach.mm() { w * 0.5 * reach.mm() / far } else { w };
            let ends = [t + way * w, t + 2.0 * way * w];
            let held = ends.iter().all(|&t| over.clamp_value(t).to_bits() == t.to_bits() && away(t) <= reach.mm());
            Extent1d::spanning(ends[0].min(ends[1]), ends[0].max(ends[1])).filter(|_| held && ends[0] != ends[1])
        })
        .collect()
}

/// Whether the other body `to` turns across point `p` (parameter `t` of edge `id` of `from`) as
/// `from` does there: each face of the edge is continued about `p` by a face of `to` holding it,
/// their outward normals proved within `scx_surface::CREASE` along the edge over a millionth of
/// its interval each side of `t` (`tangent_between`). `Some(true)` when both are, `Some(false)`
/// when one is refuted by every candidate, `None` when it cannot be decided. An edge with other
/// than two faces (an opening) is never continued so: it needs a physical edge.
///
/// A net drawn together to a point (the pole of a ball) has no normal there, so at an edge's end on it nothing
/// is decided. The edge's points within `reach` of `p` stand for it, as they do for a holder: a face that
/// continues the edge's face all along a stretch of them beside `p` ([`beside`]) continues it at `p`. One
/// that is refuted there says nothing of `p`.
fn turns_alike(run: &mut Run<'_>, from: &Side<'_>, id: EdgeId, t: f64, p: Point3, reach: Length, to: &Side<'_>) -> Result<Option<bool>, Stopped> {
    let b = from.brep;
    let Some(edge) = b.edge(id) else { return Ok(None) };
    let EdgeShape::Curve { curve, interval } = edge.shape() else { return Ok(None) };
    let uses: Vec<_> = edge.uses().collect();
    let [ua, ub] = uses.as_slice() else { return Ok(Some(false)) };
    let w = 1e-6 * interval.length();
    let Some(about) = Extent1d::spanning(interval.clamp_value(t - w), interval.clamp_value(t + w)) else { return Ok(None) };
    let beside = beside(curve, *interval, t, w, p, reach);
    let theirs: Vec<FaceId> =
        run.held(to, p, reach, false)?.into_iter().filter_map(|h| if let Entity::Face(f) = h { Some(f) } else { None }).collect();
    let mut answer = Some(true);
    for u in [ua, ub] {
        let mine = u.face();
        let f = mine.id();
        let stored = match u.geom() {
            UseGeom::Pcurve { curve, .. } => Some(curve.clone()),
            UseGeom::Point(_) => None,
        };
        let mut found = Some(false);
        for &g in &theirs {
            let Some(other) = to.brep.face(g) else { continue };
            let faces = [(mine.surface(), f, turned(b, f)), (other.surface(), g, turned(to.brep, g))];
            // A net's normal on a knot line is read on the side its face lies: left of the edge's use on the
            // face's own surface. The face that continues it is asked on that same side, which is the use's
            // left on its surface where the two normals agree, and its right where they are opposite.
            let there = if faces[0].2 == faces[1].2 { u.sense() } else { u.sense().reversed() };
            let along = |over: Extent1d| {
                let (a, b) =
                    (seen_on(run, curve, mine.surface(), stored.clone(), over, reach), seen_on(run, curve, other.surface(), None, over, reach));
                let images = [a.as_ref().map(|c| (c, u.sense())), b.as_ref().map(|c| (c, there))];
                scx_bodyq::tangent_between(curve, over, faces, images, scx_surface::CREASE, &mut run.budget(), run.stop)
            };
            let continued = match along(about) {
                Ok(Tangency::Tangent { .. }) => Some(true),
                Ok(Tangency::NotTangent { .. }) => Some(false),
                Ok(_) | Err(_) => beside.iter().any(|&over| matches!(along(over), Ok(Tangency::Tangent { .. }))).then_some(true),
            };
            match continued {
                Some(true) => {
                    found = Some(true);
                    break;
                }
                Some(false) => {}
                None => found = None,
            }
        }
        answer = match (answer, found) {
            (Some(false), _) | (_, Some(false)) => Some(false),
            (Some(true), Some(true)) => Some(true),
            _ => None,
        };
    }
    Ok(answer)
}

/// Probe every physical edge of `from` against `to`'s physical edges. Where the other body has
/// no physical edge within a probe's reach, its faces there must turn as the edge's faces do
/// ([`turns_alike`]): where its edge lies a little way off along a sliver thinner than the reach
/// (a triple point moved along a tangent join), or where the edge fades into a tangent join.
fn cover_edges(run: &mut Run<'_>, from: &Side<'_>, to: &Side<'_>) -> Result<(), Stopped> {
    for edge in from.brep.edges() {
        let id = edge.id();
        if matches!(kind(run, from, edge)?, None | Some(Kind::Smooth)) {
            continue;
        }
        let reach = run.reach(from.brep, edge.accuracy().map(|r| r.acc));
        let samples = scx_bodyq::edge_samples(from.brep, id, Length::from_mm(EDGE_SAG), &mut run.budget(), run.stop)
            .map_err(|e| undecided("an edge's points", &e))?;
        let brep = from.brep;
        let at = |t: f64| -> Result<Option<(Point3, Length)>, Stopped> {
            scx_bodyq::edge_at(brep, id, t).map(|e| Some((e.point, reach))).map_err(|e| undecided("a point of an edge", &e))
        };
        let mid = |a: f64, b: f64| Extent1d::spanning(a, b).map_or(a, |s| s.mid());
        let first = from.first;
        let mut params: Vec<f64> = Vec::new();
        for pair in samples.windows(2) {
            if let [(a, _), (b, _)] = pair {
                params.push(*a);
                params.push(mid(*a, *b));
            }
        }
        if let Some((t, _)) = samples.last() {
            params.push(*t);
        }
        // The other body's edges that hold this edge's probes: its counterparts. Read first, so a
        // corner is taken only as an end of one of them.
        let mut held_at: Vec<(f64, Point3, Length, Vec<Entity>)> = Vec::new();
        for t in params {
            let Some((p, reach)) = at(t)? else { continue };
            held_at.push((t, p, reach, run.held(to, p, reach, true)?));
        }
        let paired: BTreeSet<EdgeId> =
            held_at.iter().flat_map(|(.., h)| h.iter().filter_map(|e| if let Entity::Edge(e) = e { Some(*e) } else { None })).collect();
        let corners: BTreeSet<scx_brep::VertexId> = paired.iter().filter_map(|e| to.brep.edge(*e)).flat_map(|e| e.ends()).collect();
        let mut hold = |run: &mut Run<'_>, t: f64, p: Point3, reach: Length| -> Result<Holders, Stopped> {
            let held = run.held(to, p, reach, true)?;
            if !held.is_empty() {
                return Ok(Some(held));
            }
            // An end of one of this edge's counterparts within that corner's own recorded
            // tolerance of the probe (`pick_at` reaches a vertex by its record): the stretch left
            // between the probe and the corner is within that record (0.60.2 records 1.2e-4 mm at
            // the corner it cut 0.06 µm short). A corner of any other edge is no evidence.
            let near = run.near(to, p, reach, EntityKind::Vertex)?;
            if near.iter().any(|c| matches!(c.entity, Entity::Vertex(v) if corners.contains(&v))) {
                return Ok(None);
            }
            match turns_alike(run, from, id, t, p, reach, to)? {
                Some(true) => Ok(None),
                Some(false) => Err(Stopped::Differs(Finding::EdgeOff { of_first: first, at: arr(p) })),
                None => Err(Stopped::Unverified(Finding::Undecided {
                    what: "whether the faces turn across an edge could not be decided".into(),
                    at: Some(arr(p)),
                })),
            }
        };
        let mut chain: Vec<Probe<f64>> = Vec::new();
        for (t, p, reach, held) in held_at {
            chain.push((t, if held.is_empty() { hold(run, t, p, reach)? } else { Some(held) }));
        }
        follow(run, &chain, &at, &mid, &mut hold)?;
    }
    Ok(())
}

/// Not proved covered: the comparison is undecided.
fn not_proved(what: &str, at: Option<[f64; 3]>) -> Stopped {
    Stopped::Unverified(Finding::Undecided { what: what.into(), at })
}

/// The wider of two reaches.
fn wider(a: Length, b: Length) -> Length {
    if b.mm() > a.mm() { b } else { a }
}

/// Whether a gap search proved the whole of a curve within `tol` of another. A search that did
/// not decide it proves nothing: neither near nor, anywhere here, a difference. A stop ends the
/// comparison.
fn near_all_along(gap: Result<Bracket, GapError>, tol: Length) -> Result<bool, Stopped> {
    match gap {
        Ok(b) => Ok(b.exceeds(tol.mm()) == Some(false)),
        Err(GapError::Undecided { why: Short::Stopped, .. }) => Err(not_proved("the comparison was stopped", None)),
        // Not shown near: the stretch is halved, and the face not proved where halving never shows it.
        Err(_) => Ok(false),
    }
}

/// A box holding `curve` over `over` (its interval enclosure); `None` where it cannot be enclosed.
fn curve_box(curve: &Curve, over: Extent1d) -> Option<Extent3d> {
    curve_box_over(curve, Ivl::new(over.min(), over.max())).or_else(|| hull_box(curve, over))
}

/// A box holding the points whose hull holds `curve` over `over`: where its interval enclosure has no bound.
fn hull_box(curve: &Curve, over: Extent1d) -> Option<Extent3d> {
    let (points, off) = curve.hull_points(over.min(), over.max())?;
    Extent3d::hull(points).and_then(|b| b.expanded(off))
}

/// [`curve_box`] over an interval that may be one parameter.
fn curve_box_over(curve: &Curve, over: Ivl) -> Option<Extent3d> {
    let p = curve.point_over(over);
    Extent3d::from_bounds(p.x.lo, p.y.lo, p.z.lo, p.x.hi, p.y.hi, p.z.hi)
}

/// Where on edge `e` of `b` (its curve, over `all`) the corners `points` stand that lie within `reach` of it: the
/// parameters of their feet. A corner whose foot is not found is left out: the halving finds its place.
fn corners_on(run: &Run<'_>, b: &Side<'_>, e: EdgeId, (curve, all): (&Curve, Extent1d), points: &[Point3], reach: Length) -> Vec<f64> {
    let Some(space) = curve_box(curve, all) else { return Vec::new() };
    run.charge(u64::try_from(points.len() / 16).unwrap_or(u64::MAX));
    let near = points.iter().filter(|p| space.contains_point(**p, reach.mm()));
    near.filter_map(|p| scx_bodyq::edge_closest_point(b.brep, e, *p, &mut run.piece_budget(), run.stop).ok())
        .filter(|foot| foot.distance.mm() <= reach.mm())
        .map(|foot| foot.parameter)
        .collect()
}

/// The points where the edges of `rim` end, each once.
fn corners_of(b: &Side<'_>, rim: &BTreeMap<EdgeId, i32>) -> Vec<Point3> {
    let ends = rim.keys().filter_map(|e| b.brep.edge(*e)).flat_map(|e| [e.start(), e.end()]);
    ends.map(|v| (v.id(), v.point())).collect::<BTreeMap<_, _>>().into_values().collect()
}

/// Prove something of the whole of an edge: `holds` of a stretch of it, or of both its halves.
/// Not shown of the whole, it is asked between the `events` first, where there are any.
/// Every stretch between two events (a corner of the other body's rim, a face's end, a touch)
/// is proved whole by an enclosure, and the stretch over an event is halved until it is within
/// the tolerance of it. `holds` ends the search itself (an error) where the middle of the stretch
/// is shown not to have the property: no stretch about that point can then be proved, and halving
/// towards it would never end. A stretch not shown within [`HALVINGS`], more than
/// [`STRETCHES`] of them, or the comparison's work done, is not proved.
fn whole_length(
    run: &mut Run<'_>,
    interval: Extent1d,
    what: &str,
    at: &dyn Fn(f64) -> Point3,
    events: &dyn Fn(&Run<'_>) -> Vec<f64>,
    holds: &mut dyn FnMut(&mut Run<'_>, Extent1d) -> Result<bool, Stopped>,
) -> Result<(), Stopped> {
    let mut todo = vec![(interval, 0)];
    let mut looked = 0_usize;
    while let Some((over, depth)) = todo.pop() {
        run.goes_on()?;
        // An enclosure outside a query costs too.
        run.charge(1);
        if holds(run, over)? {
            continue;
        }
        looked += 1;
        if depth == 0 {
            // Cut where the other rim has its corners, each stretch between two of them is proved whole.
            let mut ends = events(run);
            ends.retain(|t| over.min() < *t && *t < over.max());
            if !ends.is_empty() && ends.len() < STRETCHES {
                ends.extend([over.min(), over.max()]);
                ends.sort_by(f64::total_cmp);
                ends.dedup();
                let between = ends.iter().zip(ends.iter().skip(1)).filter_map(|(a, b)| Extent1d::new(*a, *b));
                todo.extend(between.map(|x| (x, 1)));
                continue;
            }
        }
        let m = over.mid();
        let halves = Extent1d::new(over.min(), m).zip(Extent1d::new(m, over.max())).filter(|_| over.min() < m && m < over.max());
        match halves {
            Some((a, b)) if depth < HALVINGS && looked < STRETCHES => {
                todo.push((b, depth + 1));
                todo.push((a, depth + 1));
            }
            _ => {
                return Err(not_proved(what, Some(arr(at(m)))));
            }
        }
    }
    Ok(())
}

/// Add the uses `face` makes of its edges to `rim`: each edge's senses summed, turned by `sign`.
/// The sum's sign says on which side of the edge the faces lie; it is zero where uses cancel (a
/// seam, a split of one surface), where the faces go on past the edge.
fn add_uses(rim: &mut BTreeMap<EdgeId, i32>, face: Face<'_>, sign: i32) {
    for u in face.uses() {
        if matches!(u.edge().shape(), EdgeShape::Curve { .. }) {
            *rim.entry(u.edge().id()).or_default() += if u.sense() == Sense::Forward { sign } else { -sign };
        }
    }
}

/// The part of one face to prove covered: the face, or the part of it in a box of its uv.
struct Part<'a> {
    from: &'a Side<'a>,
    face: Face<'a>,
    /// The surface `cell` is a box of the uv of: the face's own, or its plane with its axes turned
    /// ([`turned_plane`]).
    surface: Surface,
    turned: bool,
    /// How far (mm) a point of the face in the part may be from `surface` at some uv of `cell`: 0 on
    /// the face's own surface, the rounding of the turned axes on a turned plane ([`PlaneMap`]).
    lift: f64,
    cell: Extent2d,
    /// The whole face's box of uv, uncut.
    whole: bool,
    /// A box in space holding the part.
    space: Extent3d,
    /// The face's rim: each edge its uses do not cancel on, with their sum.
    rim: &'a BTreeMap<EdgeId, i32>,
    /// How near the other body's faces must be.
    reach: Length,
    /// What one question of the face's trims counts as: the uses its loops make of edges.
    trims: u64,
    /// Whether the certified gap has little work here ([`BRIEF_WORK`]): it ran out of all it may do on a
    /// part this one is cut from.
    brief: bool,
}

impl Part<'_> {
    /// The face's own uv at the part's `uv` (on a turned plane, within its enclosure there).
    fn own_uv(&self, uv: Point2) -> Option<Point2> {
        if !self.turned {
            return Some(uv);
        }
        PlaneMap::between(&self.surface, self.face.surface())?.enclose(&[uv]).map(|(uv, _)| uv.mid())
    }

    /// A box of `cell`'s uv holding every point of the hull of `points`, given in the face's own uv:
    /// a point of the face there is in the part only if it is in the cell there. `None` where that
    /// is not proved.
    fn placed(&self, points: &[Point2]) -> Option<Extent2d> {
        if !self.turned {
            return Extent2d::hull(points.iter().copied());
        }
        let (uv, off) = PlaneMap::between(self.face.surface(), &self.surface)?.enclose(points)?;
        grown(uv, across(off, self.lift))
    }

    /// On which side of the face's trims all of the part's box lies.
    fn side(&self) -> Option<UvSide> {
        if !self.turned {
            return self.face.side_of_cell(self.cell);
        }
        let (uv, off) = PlaneMap::between(&self.surface, self.face.surface())?.enclose(&corners(self.cell))?;
        self.face.side_of_cell(grown(uv, across(off, self.lift))?)
    }
}

/// The corners of a box of uv.
fn corners(uv: Extent2d) -> [Point2; 4] {
    let (lo, hi) = (uv.min(), uv.max());
    [lo, Point2::new(hi.x, lo.y), hi, Point2::new(lo.x, hi.y)]
}

/// `uv` grown by `d` each way, rounded outward.
fn grown(uv: Extent2d, d: f64) -> Option<Extent2d> {
    let (lo, hi) = (uv.min(), uv.max());
    let (down, up) = (|x: f64| (x - d).next_down(), |x: f64| (x + d).next_up());
    Extent2d::from_bounds(down(lo.x), down(lo.y), up(hi.x), up(hi.y))
}

/// How far apart in uv two points of a plane may be that lie within `a` and `b` mm of one point: the
/// distance between them, twice over for axes unit and square but for their rounding.
fn across(a: f64, b: f64) -> f64 {
    outward(2.0 * outward(a + b))
}

/// The map from the uv of one plane to the uv of another through the same origin, in the same plane
/// but for the rounding of their axes. Both are placed at the world's origin first: the origin they
/// share is cancelled before anything is evaluated, so none of its size is in the rounding, however
/// far off the planes lie.
struct PlaneMap {
    from: Surface,
    to: Surface,
}

impl PlaneMap {
    /// `None` for two planes that do not share their origin to the bit (a turned plane keeps the
    /// face's: [`turned_plane`]), or are not planes.
    fn between(from: &Surface, to: &Surface) -> Option<Self> {
        let (Surface::Plane(a), Surface::Plane(b)) = (from, to) else { return None };
        if a.frame().origin() != b.frame().origin() {
            return None;
        }
        // The axes to the bit.
        let here =
            |f: &Frame| Frame::from_axes(Point3::ORIGIN, f.x().as_vec(), f.z().as_vec()).ok().map(|f| Surface::Plane(scx_surface::Plane::new(f)));
        Some(Self { from: here(a.frame())?, to: here(b.frame())? })
    }

    /// A box of the second plane's uv holding the image of the hull of `points`, uv of the first, and
    /// how far (mm) a point there may lie from its image. All by scx's enclosures: a point's box
    /// (`Surface::box_over`), the box of its foot (`Surface::foot_over`), and the distance from that
    /// foot's box back to it. The foot is affine in the point, so what holds the corners' holds the
    /// hull's, and the distance is greatest at a corner. Nothing is assumed of the axes: what they
    /// lack of unit, square or coplanar is in the distance.
    fn enclose(&self, points: &[Point2]) -> Option<(Extent2d, f64)> {
        let mut all: Option<(Extent2d, f64)> = None;
        for p in points {
            let at = self.from.box_over(Extent2d::from_point(*p)?)?;
            let [Some(u), Some(v)] = self.to.foot_over(&at, 0.0) else { return None };
            let foot = Extent2d::from_bounds(u.lo, v.lo, u.hi, v.hi)?;
            let off = outward(self.to.box_over(foot)?.max_distance(&at));
            all = Some(all.map_or((foot, off), |(uv, most)| (uv.union(foot), most.max(off))));
        }
        all.filter(|(_, off)| off.is_finite())
    }
}

/// A part of a planar face in the plane turned so that its u runs along the line at which one of
/// the surfaces `toward` touches it at `q` (a cylinder's or a cone's ruling), the box of that uv
/// holding the part ([`PlaneMap`]) and the part's [`Part::lift`] there. The strip near the touch is
/// then long boxes; slanted across the face's own axes, it is thousands of small ones.
fn turned_plane(part: &Part<'_>, toward: &[FaceId], to: &Side<'_>, q: Point3) -> Option<(Surface, Extent2d, f64)> {
    let Surface::Plane(plane) = &part.surface else { return None };
    let frame = plane.frame();
    let along = toward.iter().filter_map(|g| to.brep.face(*g)).find_map(|g| match g.surface() {
        Surface::Cylinder(c) => Some(c.frame().z().as_vec()),
        Surface::Cone(c) => Some(q - c.pole().point),
        _ => None,
    })?;
    let turned = Frame::new(frame.origin(), frame.z().as_vec(), along)?;
    let line = turned.x().as_vec();
    if [frame.x(), frame.y()].iter().any(|axis| line.is_parallel_to(axis.as_vec(), ON_AXIS)) {
        return None;
    }
    let turned = Surface::Plane(scx_surface::Plane::new(turned));
    let (cell, off) = PlaneMap::between(&part.surface, &turned)?.enclose(&corners(part.cell))?;
    let lift = outward(part.lift + off);
    // A long thin box turned is mostly beside the part: it is cut instead.
    let area = |c: Extent2d| c.x_interval().length() * c.y_interval().length();
    (lift <= LIFTED * part.reach.mm() && area(cell) <= TURNED_AREA * area(part.cell)).then_some((turned, cell, lift))
}

/// An entity near a point, and how far off it lies (mm).
#[derive(Clone, Copy)]
struct Hit {
    entity: Entity,
    distance: f64,
}

/// The other body's faces a part is asked covered by.
struct Cover {
    /// Each with +1 where its surface's normal runs with the part's, -1 where against.
    faces: BTreeMap<FaceId, i32>,
    /// The rim of their union: the edges their uses do not cancel on, turned to the part's normal.
    rim: BTreeMap<EdgeId, i32>,
    /// Faces as near whose material lies on the other side.
    against: BTreeSet<FaceId>,
    /// Faces in the part's box not shown within reach of the whole part: cutting it may.
    off: Vec<FaceId>,
    /// Whether a certified gap ran out of [`FACE_WORK`].
    ran_out: bool,
}

/// Prove every face of `from` covered by the faces of `to`, whole: no point of it is left to
/// samples. For a part of a face (first the whole of it), the faces of `to` that count are those
/// whose surface is proved within reach of every point of the part (the same surface, or scx's
/// certified gap of the part, as trimmed, from it: `face_surface_gap`), their material on the
/// same side. A NURBS record of an analytic surface counts as that surface where scx proves it is
/// ([`Run::form`]). The part lies on their union when
///
/// 1. the face's whole rim in the part lies on them, every loop of it, and
/// 2. the whole rim of their union, every component of it (the edges on which their uses do not
///    cancel), runs along the face's rim with its inside on the same side as the face's, or off
///    the part, or inside another of them (two sheets of one body may lie over each other: the
///    union goes on there), or along another edge of that rim with the insides on opposite sides
///    (two edges kept on one line where three faces meet: [`carried_on`]), and
/// 3. where the part has a point inside the face, that point lies on them.
///
/// For a piece of the part off the union would be bounded by the union's rim: a rim through the
/// face's inside is excluded by 2; and one along the face's rim, which by 1 is on the union, has
/// the union outside it there, excluded by the side in 2; with neither the piece is the whole
/// part, excluded by 3. The rims are read by their edges' curves; that the faces end there is
/// [`trims_held`]'s to show, of both bodies. 1 and 2 are proved over the whole length of each edge
/// ([`whole_length`]), by scx's enclosures. A part they do not prove is cut in two while a face
/// of `to` near it is not within reach of all of it (a strip one body gives a plane and the other
/// a cylinder: the plane is near the wall only along the strip) and that face holds the point the
/// proof failed at; any other is not proved, and the comparison undecided. A part of a plane is
/// first turned along the ruling it touches such a face at ([`turned_plane`]).
fn certify(run: &mut Run<'_>, from: &Side<'_>, to: &Side<'_>) -> Result<(), Stopped> {
    for shell in from.brep.shells() {
        if shell.lone_vertices().len() > 0 || shell.wires().len() > 0 {
            return Err(not_proved("a body has an edge or a point on no face, which is not compared", None));
        }
    }
    for face in from.brep.faces() {
        let whole = face.uv_enclosure().ok_or_else(|| not_proved("a face has no box of its parameters", None))?;
        let mut rim = BTreeMap::new();
        add_uses(&mut rim, face, 1);
        rim.retain(|_, n| *n != 0);
        let reach = run.reach(from.brep, face.accuracy());
        let trims = u64::try_from(face.uses().count()).unwrap_or(u64::MAX);
        let mut todo = vec![(None::<(Surface, f64)>, whole, 0_u32, 0_u32, 0_u32)];
        let mut cut = 0_usize;
        let mut stuck: Option<(Point3, u32)> = None;
        let before = run.spent.get();
        run.unsided.clear();
        while let Some((turned, cell, depth, turns, brief)) = todo.pop() {
            run.goes_on()?;
            run.charge(trims);
            let (surface, lift) = turned.clone().unwrap_or_else(|| (face.surface().clone(), 0.0));
            let space = if depth == 0 { face.surface_box() } else { surface.box_over(cell) };
            let space = space.ok_or_else(|| not_proved("a face could not be boxed", None))?;
            let part = Part {
                from,
                face,
                surface,
                turned: turned.is_some(),
                lift,
                cell,
                whole: depth == 0,
                space,
                rim: &rim,
                reach,
                trims,
                brief: brief > 0,
            };
            if depth > 0 && part.side() == Some(UvSide::Outside) {
                continue;
            }
            let seen = inside(run, &part)?;
            let p = seen.map(|(_, p)| p);
            let cover = cover_of(run, &part, seen, to)?;
            // Any of the covering faces that cover the part prove it: those that hold its inside first,
            // often the one face, without the others on its surface beside it.
            let unsided = run.unsided.clone();
            if let Some(few) = p.map(|p| holding(run, &cover, p, part.reach, to)).transpose()?.flatten() {
                match covered(run, &part, p, &few, to) {
                    Ok(()) => continue,
                    Err(Stopped::Differs(f)) => return Err(Stopped::Differs(f)),
                    Err(_) => run.goes_on()?,
                }
                run.unsided.clone_from(&unsided);
            }
            let why = match covered(run, &part, p, &cover, to) {
                Ok(()) => continue,
                Err(Stopped::Differs(f)) => return Err(Stopped::Differs(f)),
                Err(e) => e,
            };
            // Nothing was passed by a proof that failed.
            run.unsided = unsided;
            run.goes_on()?;
            cut += 1;
            // Cutting helps only where a face not within reach of the whole part holds the point
            // the proof failed at.
            let Stopped::Unverified(Finding::Undecided { at: Some([x, y, z]), .. }) = &why else { return Err(why) };
            let q = Point3::new(*x, *y, *z);
            let there = run.near(to, q, reach, EntityKind::Face)?;
            let toward: Vec<FaceId> = cover.off.iter().copied().filter(|g| there.iter().any(|h| h.entity == Entity::Face(*g))).collect();
            // Cut and cut again and still not shown at the one place, less of the face about it is no help.
            let times = stuck.filter(|(at, _)| (*at - q).length() <= reach.mm()).map_or(1, |(_, n)| n + 1);
            stuck = Some((q, times));
            let too_much = run.spent.get().saturating_sub(before) > run.work / CUT_SHARE;
            if toward.is_empty() || depth >= HALVINGS || cut >= CELLS || times >= STUCK || too_much {
                return Err(why);
            }
            // The full work ran out on this part: it will on its halves too, so they and theirs try a little.
            let brief = if cover.ran_out { BRIEF } else { brief.saturating_sub(1) };
            if turns < TURNS
                && let Some((plane, cell, lift)) = turned_plane(&part, &toward, to, q)
            {
                todo.push((Some((plane, lift)), cell, depth + 1, turns + 1, brief));
                continue;
            }
            let Some([a, b]) = halves(&part, &toward, to, run) else { return Err(why) };
            todo.push((turned.clone(), b, depth + 1, turns, brief));
            todo.push((turned, a, depth + 1, turns, brief));
        }
    }
    Ok(())
}

/// The part cut in two across the way it leaves the faces `toward` fastest: of its middle's two iso
/// lines, the one that runs farthest off even the best of their surfaces.
fn halves(part: &Part<'_>, toward: &[FaceId], to: &Side<'_>, run: &Run<'_>) -> Option<[Extent2d; 2]> {
    let (c, surface) = (part.cell, &part.surface);
    let m = c.mid();
    // How far the best of the faces is from the part's middle line along one direction: asked at its quarters as
    // well as its ends, which on a wall that closes on itself are one point, on both of two halves of it.
    let off = |line: [Point2; 4]| {
        let line = line.map(|uv| surface.point(uv));
        let to_face = |g: Face<'_>| {
            line.iter()
                .filter_map(|p| g.surface().invert(*p, None, None, &mut run.piece_budget(), run.stop).ok())
                .map(|i| i.into_foot().distance)
                .fold(0.0, f64::max)
        };
        toward.iter().filter_map(|g| to.brep.face(*g)).map(to_face).fold(f64::INFINITY, f64::min)
    };
    let places = |a: f64, b: f64| [0.0, 0.25, 0.75, 1.0].map(|t| a + (b - a) * t);
    let across_u = off(places(c.min().x, c.max().x).map(|x| Point2::new(x, m.y)));
    let across_v = off(places(c.min().y, c.max().y).map(|y| Point2::new(m.x, y)));
    let cut_u = (c.min().x < m.x && m.x < c.max().x, across_u);
    let cut_v = (c.min().y < m.y && m.y < c.max().y, across_v);
    let u = cut_u.0 && (!cut_v.0 || cut_u.1 >= cut_v.1);
    let (a, b) = if u {
        (Extent2d::from_bounds(c.min().x, c.min().y, m.x, c.max().y), Extent2d::from_bounds(m.x, c.min().y, c.max().x, c.max().y))
    } else if cut_v.0 {
        (Extent2d::from_bounds(c.min().x, c.min().y, c.max().x, m.y), Extent2d::from_bounds(c.min().x, m.y, c.max().x, c.max().y))
    } else {
        return None;
    };
    Some([a?, b?])
}

/// What a certified gap showed of a part ([`within_reach`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Within {
    Proved,
    No,
    /// Not proved: the full work ran out.
    RanOut,
}

/// Whether scx's certified gap proves every point of the part within reach of `theirs`: of the face as
/// trimmed there, or on a turned plane of all of its box.
fn within_reach(run: &Run<'_>, part: &Part<'_>, theirs: &Surface) -> Result<Within, Stopped> {
    let mut budget = run.budget_within(if part.brief { BRIEF_WORK.min(run.face_work) } else { run.face_work });
    let short = if part.turned {
        // The face's own points lie within the lift of the turned plane's.
        let reach = (part.reach.mm() - part.lift).next_down();
        match sheet_surface_gap(&part.surface, part.cell, &mut WholeCell, theirs, reach, &mut budget, run.stop) {
            Ok(SheetGap::Within { .. }) => return Ok(Within::Proved),
            Err(GapError::Undecided { why, .. }) => Some(why),
            Ok(_) | Err(_) => None,
        }
    } else {
        match scx_bodyq::face_surface_gap(part.from.brep, part.face.id(), Some(part.cell), theirs, part.reach, &mut budget, run.stop) {
            Ok(FaceGap::Bounded { .. }) => return Ok(Within::Proved),
            Ok(FaceGap::Undecided { why, .. }) => Some(why),
            Err(BodyqError::Cancelled) => Some(Short::Stopped),
            Ok(_) | Err(_) => None,
        }
    };
    // Past reach, or not decided: it proves nothing of this part.
    match short {
        Some(Short::Stopped) => Err(not_proved("the comparison was stopped", None)),
        Some(Short::Exhausted(_)) if !part.brief => Ok(Within::RanOut),
        _ => Ok(Within::No),
    }
}

/// A bound of how far apart two NURBS surfaces are anywhere, where their nets are one net written another
/// way: the parameters swapped, one of them run backwards or from another start, knots apart in their last
/// digits. `None` for any other two, and where the bound is past `want`. The bound is scx's, of the two at the same
/// parameters, no looser than it need be to show them within `want`; it is asked only of a way that has the ends
/// and the middles of the two together, since each costs as much as the whole net.
fn twin_nets(run: &Run<'_>, a: &Surface, b: &Surface, want: Length) -> Option<f64> {
    let (on, Surface::Nurbs(a), Surface::Nurbs(b)) = (a, a, b) else { return None };
    let backs = [[false, false], [true, false], [false, true], [true, true]];
    // The ends and the middle of both parameters: of the eight ways one net lies over another at most a few hold there.
    let at = |i: Extent1d| [i.min(), i.mid(), i.max()];
    let places = at(a.domain().x_interval()).map(|u| at(a.domain().y_interval()).map(|v| Point2::new(u, v)));
    let mut gaps = [false, true].into_iter().flat_map(|swap| backs.map(|back| (swap, back))).filter_map(|(swap, back)| {
        let b = laid_over(a, b, swap, back)?;
        if ![U, V].into_iter().all(|axis| one_basis(a.knots(axis), b.knots(axis))) {
            return None;
        }
        run.charge(u64::try_from(b.points().points().len()).unwrap_or(u64::MAX));
        // Two points apart at one place are a gap already: only a way that may be near is measured everywhere.
        let laid = Surface::Nurbs(std::sync::Arc::new(b.clone()));
        if places.iter().flatten().any(|uv| (on.point(*uv) - laid.point(*uv)).length() > 2.0 * want.mm()) {
            return None;
        }
        a.distance_within(&b, want.mm()).ok()
    });
    // The first way shown within reach is enough.
    gaps.find(|gap| *gap <= want.mm())
}

/// Whether two knot vectors are the same but for their last digits.
fn one_basis(a: &[f64], b: &[f64]) -> bool {
    let size = a.iter().chain(b).fold(0.0_f64, |m, k| m.max(k.abs()));
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 16.0 * f64::EPSILON * size)
}

/// `b` with its parameters swapped (`swap`), then each run backwards (`back`) and moved to start where `a`'s
/// does: the same surface, with nothing rounded. `None` where that leaves the degrees or the number of
/// knots other than `a`'s, or a knot could not be moved exactly.
fn laid_over(a: &NurbsSurface<3>, b: &NurbsSurface<3>, swap: bool, back: [bool; 2]) -> Option<NurbsSurface<3>> {
    let [bu, bv] = if swap { [V, U] } else { [U, V] };
    let knots = |axis, of, back: bool| -> Option<KnotVector> {
        let (onto, from) = (a.knots(axis), b.knots(of));
        if a.degree(axis) != b.degree(of) || onto.len() != from.len() {
            return None;
        }
        let turned: Vec<f64> = if back { from.iter().rev().map(|k| -k).collect() } else { from.to_vec() };
        let by = onto.first()? - turned.first()?;
        let moved = turned.iter().map(|&k| {
            // The sum's rounding, exactly: only a knot that lands on a number is moved.
            let sum = k + by;
            let part = sum - k;
            ((k - (sum - part)) + (by - part) == 0.0).then_some(sum)
        });
        KnotVector::new(a.degree(axis), moved.collect::<Option<Vec<_>>>()?).ok()
    };
    let (ku, kv) = (knots(U, bu, back[0])?, knots(V, bv, back[1])?);
    let q = b.points();
    let (rows, cols) = if swap { (q.ncols(), q.nrows()) } else { (q.nrows(), q.ncols()) };
    let places: Vec<(usize, usize)> = (0..rows)
        .flat_map(|i| (0..cols).map(move |j| (if back[0] { rows - 1 - i } else { i }, if back[1] { cols - 1 - j } else { j })))
        .map(|(i, j)| if swap { (j, i) } else { (i, j) })
        .collect();
    let points = places.iter().map(|&(i, j)| q.get(i, j).copied()).collect::<Option<Vec<_>>>()?;
    let weights = match b.weights() {
        Some(w) => Some(Net::new(rows, cols, places.iter().map(|&(i, j)| w.get(i, j).copied()).collect::<Option<Vec<_>>>()?).ok()?),
        None => None,
    };
    NurbsSurface::new(ku, kv, Net::new(rows, cols, points).ok()?, weights).ok()
}

/// The faces of `to` proved within reach of the whole of `part` (see [`certify`]).
fn cover_of(run: &Run<'_>, part: &Part<'_>, inside: Option<(Point2, Point3)>, to: &Side<'_>) -> Result<Cover, Stopped> {
    let window = part.space.expanded(part.reach.mm()).ok_or_else(|| not_proved("a face's box could not be grown", None))?;
    let mut cover = Cover { faces: BTreeMap::new(), rim: BTreeMap::new(), against: BTreeSet::new(), off: Vec::new(), ran_out: false };
    let surface = part.face.surface();
    // A point of the part where it has one, else of its surface, to compare the normals at.
    let uv = inside.map(|(uv, _)| uv).or_else(|| part.own_uv(part.cell.mid()));
    let uv = uv.ok_or_else(|| not_proved("a point of a face could not be placed on it", None))?;
    let (p, n) = (surface.point(uv), surface.normal(uv, [Approach::Above; 2]));
    let solid = |f: Face<'_>| [FaceSide::Front, FaceSide::Back].map(|s| f.shell(s).region().is_solid());
    let mine = solid(part.face);
    for g in to.brep.faces_meeting(window) {
        run.goes_on()?;
        let theirs = g.surface();
        let same = surface == theirs
            || g.bounding_box().is_some_and(|gb| scx_surface::same_surface(surface, theirs, &window.union(gb), to.brep.resolution()));
        // A NURBS record of an analytic surface against that surface, or another record of it: each is
        // proved within an eighth of the resolution of its form, and the forms the same within half.
        let same = same
            || [surface, theirs].iter().any(|s| matches!(s, Surface::Nurbs(_)))
                && g.bounding_box().zip(Resolution::new(Length::from_mm(to.brep.resolution().zone().mm() / 2.0))).is_some_and(|(gb, half)| {
                    run.form(part.from, part.face)
                        .zip(run.form(to, g))
                        .is_some_and(|(a, b)| scx_surface::same_surface(&a, &b, &window.union(gb), half))
                });
        // A point of the part past reach of the surface already answers no, for one search.
        let past = |q| theirs.invert(q, None, None, &mut run.piece_budget(), run.stop).is_ok_and(|i| i.into_foot().distance > part.reach.mm());
        run.charge(1);
        let within = if same || twin_nets(run, surface, theirs, part.reach).is_some() {
            Within::Proved
        } else if inside.is_some_and(|(_, q)| past(q)) {
            Within::No
        } else {
            within_reach(run, part, theirs)?
        };
        if within == Within::RanOut {
            cover.ran_out = true;
            run.again(part, g.id(), inside.map(|(_, p)| p))?;
        }
        if within != Within::Proved {
            cover.off.push(g.id());
            continue;
        }
        // Its normal at its point nearest, with the part's or against it. A NURBS record of one stretch of
        // the surface may end short of that point: then at a point of its own inside its trims, on the part's
        // surface. Without one the side it faces is not known, and it is not counted.
        let foot_on = |on: &Surface, q: Point3| on.invert(q, None, None, &mut run.piece_budget(), run.stop).ok().map(|i| i.into_foot());
        let along = foot_on(theirs, p).and_then(|foot| {
            let (a, b) = if foot.distance <= part.reach.mm() {
                (n, theirs.normal(foot.at, [Approach::Above; 2]))
            } else {
                let at = witness(run, to, g)?;
                let own = foot_on(surface, theirs.point(at)).filter(|f| f.distance <= part.reach.mm())?;
                (surface.normal(own.at, [Approach::Above; 2]), theirs.normal(at, [Approach::Above; 2]))
            };
            Some(a?.as_vec().alignment(b?.as_vec(), SAME_WAY))
        });
        let sign = match along {
            Some(Alignment::Same) => 1,
            Some(Alignment::Opposite) => -1,
            _ => {
                cover.off.push(g.id());
                continue;
            }
        };
        let mut across = solid(g);
        if sign < 0 {
            across.reverse();
        }
        if mine == across {
            cover.faces.insert(g.id(), sign);
            add_uses(&mut cover.rim, g, sign);
        } else {
            cover.against.insert(g.id());
        }
    }
    cover.rim.retain(|_, n| *n != 0);
    Ok(cover)
}

/// Of the faces of `cover`, those that hold `p`, with the rim of their own union; `None` where that is all
/// of them or none.
fn holding(run: &Run<'_>, cover: &Cover, p: Point3, reach: Length, to: &Side<'_>) -> Result<Option<Cover>, Stopped> {
    if cover.faces.len() < 2 {
        return Ok(None);
    }
    let mut few = Cover { faces: BTreeMap::new(), rim: BTreeMap::new(), against: cover.against.clone(), off: Vec::new(), ran_out: false };
    for h in run.near(to, p, reach, EntityKind::Face)? {
        let Entity::Face(g) = h.entity else { continue };
        if let Some((&sign, face)) = cover.faces.get(&g).zip(to.brep.face(g)) {
            few.faces.insert(g, sign);
            add_uses(&mut few.rim, face, sign);
        }
    }
    few.rim.retain(|_, n| *n != 0);
    Ok((!few.faces.is_empty() && few.faces.len() < cover.faces.len()).then_some(few))
}

/// Whether `part` is proved covered by `cover` (the three points of [`certify`]).
fn covered(run: &mut Run<'_>, part: &Part<'_>, inside: Option<Point3>, cover: &Cover, to: &Side<'_>) -> Result<(), Stopped> {
    // 3. A point inside the face, in the part.
    if let Some(p) = inside {
        let held = run.held(to, p, part.reach, false)?;
        let on = |set: &dyn Fn(&FaceId) -> bool| held.iter().any(|h| matches!(h, Entity::Face(g) if set(g)));
        if held.is_empty() {
            return Err(Stopped::Differs(Finding::FaceOff { of_first: part.from.first, at: arr(p) }));
        }
        if !on(&|g| cover.faces.contains_key(g)) {
            if held.iter().all(|h| matches!(h, Entity::Face(g) if cover.against.contains(g))) {
                return Err(Stopped::Differs(Finding::Sides { of_first: part.from.first, at: arr(p) }));
            }
            return Err(not_proved(
                "a face is not proved covered: no face of the other body within reach of all of it holds its inside",
                Some(arr(p)),
            ));
        }
    } else if part.whole || part.side() == Some(UvSide::Inside) {
        return Err(not_proved("a face has no line through its middle to prove it covered by", None));
    }
    // 1. Its rim, whole, on them.
    for &e in part.rim.keys() {
        let r = rim_on(run, part, cover, to, e);
        r?;
    }
    // 2. Their union's rim, whole, along the face's or off the part.
    for (&e, &uses) in &cover.rim {
        let r = rim_not_through(run, part, cover, to, e, uses);
        r?;
    }
    Ok(())
}

/// A point of the part inside the face: at the middle of the longest stretch of one of its iso
/// lines there. Not one the model's numbers cannot hold within the part's reach (far off the origin):
/// what is asked at it would be asked elsewhere.
fn inside(run: &Run<'_>, part: &Part<'_>) -> Result<Option<(Point2, Point3)>, Stopped> {
    let tf = scx_bodyq::trimmed_face(part.from.brep, part.face.id()).map_err(|e| undecided("a face's trims", &e))?;
    let written = |uv: Point2| {
        let p = tf.sample(uv).map_err(|e| undecided("a point of a face", &e))?.point;
        let at = Extent2d::from_point(uv).and_then(|at| part.face.surface().box_over(at));
        if at.is_some_and(|at| outward(at.max_distance_to_point(p)) <= part.reach.mm()) {
            Ok(Some((uv, p)))
        } else {
            Err(not_proved("a point of a face could not be placed within its tolerance", None))
        }
    };
    let c = part.cell;
    if part.turned {
        // No iso line of the face runs along the turned box: a point of a grid over it.
        let at = [0.5, 0.25, 0.75];
        for (u, v) in at.iter().flat_map(|u| at.iter().map(move |v| (*u, *v))) {
            let Some(uv) = part.own_uv(c.evaluate(u, v)) else { continue };
            run.charge(part.trims);
            // In the part, not only near it.
            let within = part.placed(&[uv]).is_some_and(|at| at.is_contained_by(&c, 0.0));
            if within && part.face.contains_uv(uv) == Some(UvSide::Inside) {
                return written(uv);
            }
        }
        return Ok(None);
    }
    on_a_line(run, &tf, c, part.trims)?.or_else(|| beside_a_trim(run, part.face, c, part.trims)).map_or(Ok(None), written)
}

/// A point of uv proved inside the trims of `face`, in `cell`, close beside one of them: where no iso line shows one (a
/// face too narrow for the few asked, a trim that runs along each). From the middle of each trim to both sides of it, ever
/// nearer. `trims` as [`Part::trims`].
fn beside_a_trim(run: &Run<'_>, face: Face<'_>, cell: Extent2d, trims: u64) -> Option<Point2> {
    let wide = cell.size().length();
    for u in face.uses() {
        let UseGeom::Pcurve { curve, interval } = u.geom() else { continue };
        for f in [0.5, 0.25, 0.75] {
            let (at, by) = (interval.min() + f * interval.length(), interval.length() / 1024.0);
            let (q, a, b) = (curve.point(at), curve.point(at - by), curve.point(at + by));
            let Some((_, along)) = (b - a).length_and_unit() else { continue };
            let across = along.perp().as_vec();
            for share in NEARER {
                let d = wide / share;
                run.charge(trims.saturating_mul(2));
                run.goes_on().ok()?;
                let sides = [q + across * d, q - across * d];
                let inside = |uv: &Point2| {
                    Extent2d::from_point(*uv).is_some_and(|at| at.is_contained_by(&cell, 0.0)) && face.contains_uv(*uv) == Some(UvSide::Inside)
                };
                if let Some(uv) = sides.into_iter().find(inside) {
                    return Some(uv);
                }
            }
        }
    }
    None
}

/// A point of uv inside the face of `tf`, in `cell`: the middle of the longest stretch there of the first of
/// three of the face's iso lines that has one. `trims` as [`Part::trims`].
fn on_a_line(run: &Run<'_>, tf: &TrimmedFace<'_>, cell: Extent2d, trims: u64) -> Result<Option<Point2>, Stopped> {
    let vs = cell.y_interval();
    for f in [0.5, 0.25, 0.75] {
        let u = cell.min().lerp(cell.max(), f).x;
        // Where a trim runs along the line within the last digits, scx halves the trim down to them all
        // along: such a line is left for the next one. (It only gives a witness.)
        let spans = match tf.v_spans(u, &mut run.budget_within(PIECE_WORK.saturating_add(trims.saturating_mul(LINE_WORK))), run.stop) {
            Ok(spans) => spans,
            Err(BodyqError::Exhausted { .. }) => {
                run.goes_on()?;
                continue;
            }
            Err(e) => return Err(undecided("a face's lines", &e)),
        };
        let best = spans.iter().filter_map(|s| s.intersect(vs)).filter(|s| s.length() > 0.0).max_by(|a, b| a.length().total_cmp(&b.length()));
        if let Some(s) = best {
            return Ok(Some(Point2::new(u, s.mid())));
        }
    }
    Ok(None)
}

/// A point of uv inside the trims of `face` of `b`, asked of the trims themselves: the middle of the face's box
/// may lie in a hole, or beyond a trim that turns inward. `None` where no such point is found.
fn witness(run: &Run<'_>, b: &Side<'_>, face: Face<'_>) -> Option<Point2> {
    let tf = scx_bodyq::trimmed_face(b.brep, face.id()).ok()?;
    let trims = u64::try_from(face.uses().count()).unwrap_or(u64::MAX);
    let cell = face.uv_enclosure()?;
    let uv = on_a_line(run, &tf, cell, trims).ok().flatten().or_else(|| beside_a_trim(run, face, cell, trims))?;
    run.charge(trims);
    (face.contains_uv(uv) == Some(UvSide::Inside)).then_some(uv)
}

/// How far a stretch of edge `e` of `b` may lie from what it is asked near: its own coincidence,
/// or, all of it within an end's own record of that end, that record.
fn stretch_reach(run: &Run<'_>, b: &Brep, e: Edge<'_>, space: &Extent3d) -> Length {
    let own = run.reach(b, e.accuracy().map(|r| r.acc));
    [e.start(), e.end()]
        .into_iter()
        .map(|v| (v.point(), run.reach(b, v.accuracy().map(|r| r.acc))))
        .filter(|(p, r)| space.max_distance_to_point(*p) <= r.mm())
        .fold(own, |a, (_, r)| wider(a, r))
}

/// The image of `curve` over `over` on `surface`, `within` of it: exact where scx has it so, else its
/// projection. scx checks a projection at samples: what is said of the curve by it needs
/// `pcurve_edge_gap` too.
fn image_on(curve: &Curve, surface: &Surface, over: Extent1d, res: Resolution, within: Length) -> Option<Curve2> {
    pcurve_of(curve, surface, over, res).or_else(|_| pcurve_of_projection(curve, surface, over, res, within)).ok()
}

/// [`image_on`] for a stretch, or where scx has no form (an arc along a cone's NURBS form, one across a rolling ball's
/// round) the straight line in
/// uv between the points of the surface nearest its two ends, when its middle is `within` of the curve's: only
/// a line to measure, closer to the curve the shorter the stretch.
fn stretch_image(run: &Run<'_>, curve: &Curve, surface: &Surface, over: Extent1d, res: Resolution, within: Length) -> Option<Curve2> {
    if let Some(image) = image_on(curve, surface, over, res, within) {
        return Some(image);
    }
    if !matches!(surface, Surface::Nurbs(_) | Surface::Procedural(_)) {
        return None;
    }
    let at = |t: f64| surface.invert(curve.point(t), None, None, &mut run.piece_budget(), run.stop).ok().map(|i| i.into_foot().at);
    let (from, to) = (at(over.min())?, at(over.max())?);
    let direction = (to - from) / over.length();
    let image = Curve2::Line(Line2::new(from - direction * over.min(), direction).ok()?);
    // Only a filter: whoever uses the image proves it by `pcurve_edge_gap`.
    let t = over.mid();
    let [on, off] = [surface.point(image.point(t)), curve.point(t)].map(Extent3d::from_point);
    (!boxes_apart(&on?, &off?, within.mm())).then_some(image)
}

/// The box in uv holding `image` over `over`.
fn uv_box(image: &Curve2, over: Extent1d) -> Option<Extent2d> {
    uv_box_over(image, Ivl::new(over.min(), over.max()))
}

/// [`uv_box`] over an interval that may be one parameter.
fn uv_box_over(image: &Curve2, over: Ivl) -> Option<Extent2d> {
    let uv = image.point_over(over);
    Extent2d::from_bounds(uv.x.lo, uv.y.lo, uv.x.hi, uv.y.hi)
}

/// Whether the box `uv` lies off the part's own box of uv, whichever turn of a periodic direction it
/// is written on. Never said of a NURBS surface: one that closes on itself has two images of its
/// seam and says so by no period.
fn off_cell(part: &Part<'_>, uv: Extent2d) -> bool {
    if matches!(part.surface, Surface::Nurbs(_) | Surface::Procedural(_)) {
        return false;
    }
    let domain = part.surface.domain();
    let off = |a: Extent1d, cell: Extent1d, period: Option<f64>| match period {
        None => a.max() < cell.min() || a.min() > cell.max(),
        Some(p) => {
            // The turn that brings the box nearest, and one each side of it.
            let k = ((cell.mid() - a.mid()) / p).round();
            a.length() < p
                && [-1.0, 0.0, 1.0].iter().all(|d| {
                    let shift = (k + d) * p;
                    a.max() + shift < cell.min() || a.min() + shift > cell.max()
                })
        }
    };
    off(uv.x_interval(), part.cell.x_interval(), domain.u.period()) || off(uv.y_interval(), part.cell.y_interval(), domain.v.period())
}

/// Points of uv whose hull holds `image` over `over`: about a line's two ends, else the corners of its
/// box. (A slanted stretch of a line is then as thin on a turned plane as it is.)
fn image_hull(image: &Curve2, over: Extent1d) -> Option<Vec<Point2>> {
    if !matches!(image, Curve2::Line(_)) {
        return uv_box(image, over).map(|uv| corners(uv).to_vec());
    }
    let ends = [over.min(), over.max()].map(|t| uv_box_over(image, Ivl::from(t)));
    ends.into_iter().map(|e| e.map(corners)).collect::<Option<Vec<_>>>().map(|e| e.concat())
}

/// Whether a stretch of an edge is proved off the part of a cut face: `image`, on the face's own
/// surface, off the part's box of uv ([`Part::placed`]), and within `within` of the stretch all along.
/// (The part's box in space holds much that is not in the part.) Every part of the face is asked of
/// the same image where it is the edge's one (`whole`), so what one part passes over another holds.
/// An image made for the stretch alone may differ from one part's stretch to the next's by as far as
/// each is off the edge: it must be off the box by more than that, which is known only of a plane's uv.
fn off_part(run: &Run<'_>, part: &Part<'_>, image: &Curve2, whole: bool, curve: &Curve, over: Extent1d, within: Length) -> Result<bool, Stopped> {
    if part.whole || !(whole || matches!(part.face.surface(), Surface::Plane(_))) {
        return Ok(false);
    }
    let Some(uv) = image_hull(image, over).and_then(|at| part.placed(&at)).filter(|uv| off_cell(part, *uv)) else { return Ok(false) };
    match pcurve_edge_gap(part.face.surface(), image, curve, &over, Aim::Against(within.mm()), &mut run.piece_budget(), run.stop) {
        Ok(gap) if gap.exceeds(within.mm()) == Some(false) => {
            Ok(whole || grown(uv, across(gap.upper(), within.mm())).is_some_and(|uv| off_cell(part, uv)))
        }
        Err(GapError::Undecided { why: Short::Stopped, .. }) => Err(not_proved("the comparison was stopped", None)),
        _ => Ok(false),
    }
}

/// Whether a stretch of the face's own rim is off the part of a cut face: every use the face makes of
/// the edge has its trim there, which is what bounds the face, off the part's box of uv
/// ([`Part::placed`]).
fn trim_off_part(part: &Part<'_>, e: EdgeId, over: Extent1d) -> bool {
    let off = |u: Use<'_>| {
        let UseGeom::Pcurve { curve, .. } = u.geom() else { return false };
        image_hull(curve, over).and_then(|at| part.placed(&at)).is_some_and(|uv| off_cell(part, uv))
    };
    !part.whole && part.face.uses().filter(|u| u.edge().id() == e).all(off)
}

/// Whether all of `space` is proved farther than `by` from the part: apart from its box, or from the boxes of
/// pieces that make up its cell. A cell thin one way and long the other (a strip round a boss) has a box that
/// holds all it goes round.
fn clear_of_part(run: &Run<'_>, part: &Part<'_>, space: &Extent3d, by: f64, fine: bool) -> bool {
    if boxes_apart(space, &part.space, by) {
        return true;
    }
    if matches!(part.surface, Surface::Plane(_)) {
        return false;
    }
    // A piece no larger than this that is not apart will hardly be shown so by cutting it: what is on the part
    // or beside it is not followed down.
    let own = space.size().length() + by;
    let (small, most) = if fine { (0.25 * own, 4 * PIECES) } else { ((0.5 * own).max(part.space.size().length() / 64.0), PIECES) };
    let corners = |a: Extent1d, b: Extent1d| Extent2d::from_corners(Point2::new(a.min(), b.min()), Point2::new(a.max(), b.max()));
    let halves = |i: Extent1d| Some([Extent1d::new(i.min(), i.mid())?, Extent1d::new(i.mid(), i.max())?]);
    let boxed = |cell: Extent2d| {
        run.charge(1);
        Some((cell, part.surface.box_over(cell)?))
    };
    let mut pieces = vec![(part.cell, part.space)];
    for _ in 0..most {
        let Some((cell, piece)) = pieces.pop() else { return true };
        if boxes_apart(space, &piece, by) {
            continue;
        }
        if piece.size().length() <= small {
            return false;
        }
        // Cut the way that leaves the smaller boxes; along u where that will do.
        let (u, v) = (cell.x_interval(), cell.y_interval());
        let cut = |along_u: bool| {
            let [a, b] = halves(if along_u { u } else { v })?.map(|i| if along_u { corners(i, v) } else { corners(u, i) });
            Some([boxed(a?)?, boxed(b?)?])
        };
        let size = |two: &[(Extent2d, Extent3d); 2]| two[0].1.size().length().max(two[1].1.size().length());
        let first = cut(true).filter(|two| size(two) <= 0.8 * piece.size().length());
        let Some(two) = first.or_else(|| [cut(false), cut(true)].into_iter().flatten().min_by(|a, b| size(a).total_cmp(&size(b)))) else {
            return false;
        };
        pieces.extend(two);
    }
    pieces.is_empty()
}

/// Whether the point `q` at `t` of an edge is in the part: in its box in space, and in its box of uv
/// where the edge has an image on the face's surface there. It only ends a search early, unproved.
fn in_part(run: &Run<'_>, part: &Part<'_>, image: Option<&Curve2>, t: f64, q: Point3, reach: Length) -> bool {
    part.space.contains_point(q, 2.0 * reach.mm())
        && !Extent3d::from_point(q).is_some_and(|at| clear_of_part(run, part, &at, 2.0 * reach.mm(), false))
        && (part.whole || !image.and_then(|i| part.placed(&[i.point(t)])).is_some_and(|uv| off_cell(part, uv)))
}

/// On which side of `face`'s trims the whole of `image` over `over` lies, by one box holding it. Clear of the
/// box that holds all the trims, on a surface that does not repeat, it is outside them: `side_of_cell` cannot
/// tell so on a line that runs on from a trim (a round's foot past the end of one of its faces).
fn cell_side(face: Face<'_>, image: &Curve2, over: Extent1d) -> Option<UvSide> {
    face.side_of_cell(uv_box(image, over)?)
}

/// What a piece of a face's boundary in uv stands for.
enum Stands {
    /// An edge's curve.
    Edge(EdgeId),
    /// A box about a point: a collapsed edge's, or an edge's end where the uv goes on to the next use.
    Point(Extent3d),
}

/// A piece of a face's boundary as it is drawn in uv, on the surface: every point of it is within
/// `off` mm of what it stands for.
struct Trim {
    of: Stands,
    off: f64,
    /// Whether all it was measured by is within what the body allows it ([`use_reach`],
    /// [`end_reach`]).
    held: bool,
    /// Where its edge starts, to say where one that is not held is.
    at: Point3,
}

/// How far the image of `u` may lie from its edge: its own record, at least the zone (scx's rule).
fn use_reach(run: &Run<'_>, b: &Brep, u: Use<'_>) -> Length {
    run.reach(b, u.bound().map(|r| r.acc))
}

/// How far (mm) an end of the image of `u` may lie from the edge's vertex there, and a collapsed
/// edge's whole image from its point: the records of the use, of the edge and of the vertex, one on
/// the other (scx's rule for both).
fn end_reach(run: &Run<'_>, b: &Brep, u: Use<'_>, last: bool) -> f64 {
    let e = u.edge();
    let v = if (u.sense() == Sense::Forward) == last { e.end() } else { e.start() };
    use_reach(run, b, u).mm() + run.reach(b, e.accuracy().map(|r| r.acc)).mm() + run.reach(b, v.accuracy().map(|r| r.acc)).mm()
}

/// The widest [`use_reach`] of edge `e` of `b` in the faces `of` holds.
fn trim_reach(run: &Run<'_>, b: &Brep, e: Edge<'_>, of: &dyn Fn(FaceId) -> bool) -> Length {
    let faces: BTreeSet<FaceId> = e.fins().map(|f| f.face).filter(|f| of(*f)).collect();
    let uses = faces.iter().filter_map(|f| b.face(*f)).flat_map(|f| f.uses().filter(|u| u.edge().id() == e.id()));
    uses.map(|u| use_reach(run, b, u)).fold(Length::from_mm(0.0), wider)
}

/// `x` mm rounded up past the few roundings of a distance between two boxes.
fn outward(x: f64) -> f64 {
    x * (1.0 + 16.0 * f64::EPSILON)
}

/// Whether two boxes are proved more than `clear` mm apart along an axis.
fn boxes_apart(a: &Extent3d, b: &Extent3d, clear: f64) -> bool {
    let past = |p: &Extent3d, q: &Extent3d, x: Axis| (Ivl::from(p.min_at(x)) - Ivl::from(q.max_at(x))).lo > clear;
    [Axis::X, Axis::Y, Axis::Z].into_iter().any(|x| past(a, b, x) || past(b, a, x))
}

/// How far the image of use `u` lies from its edge's `curve` at most, measured: a certified upper
/// bound (`pcurve_edge_gap`), whatever the edge or the use records. Asked against the smaller of the
/// edge's reach and the use's own, and where the image leaves that, against the use's own, which it
/// may leave too: the bound is what was measured, not what was allowed. `None` where nothing bounds it.
fn lift(run: &Run<'_>, b: &Brep, u: Use<'_>, image: &Curve2, curve: &Curve, over: Extent1d) -> Result<Option<f64>, Stopped> {
    let edge = run.reach(b, u.edge().accuracy().map(|r| r.acc)).mm();
    let own = use_reach(run, b, u).mm();
    let mut least = f64::INFINITY;
    for reach in [edge.min(own), own] {
        match pcurve_edge_gap(u.face().surface(), image, curve, &over, Aim::Against(reach), &mut run.piece_budget(), run.stop) {
            Ok(gap) => least = least.min(gap.upper()),
            Err(GapError::Undecided { why: Short::Stopped, .. }) => return Err(not_proved("the comparison was stopped", None)),
            Err(GapError::Undecided { reached, .. }) => least = least.min(reached.upper()),
            Err(_) => {}
        }
        if least <= reach || own <= edge {
            break;
        }
    }
    Ok(Some(least).filter(|g| g.is_finite()))
}

/// The pieces of `face`'s whole boundary in uv, each with how far it lies from what it stands for:
/// every use's image from its edge's curve, or for a collapsed edge's use from its point, and the
/// straight piece of uv from a use's end to the next one's start (scx's boundary has it) from the
/// edge's end. All measured on the surface, never read from the records. `None` where one of them
/// cannot be bounded: nothing is then said by distance from the edges.
fn trims_of(run: &Run<'_>, b: &Side<'_>, face: Face<'_>) -> Result<Option<Rc<Vec<Trim>>>, Stopped> {
    if let Some(known) = run.trims.borrow().get(&(b.first, face.id())) {
        return Ok(known.clone());
    }
    let surface = face.surface();
    // The farthest a box of uv lies, on the surface, from a box in space.
    let from = |uv: Extent2d, at: &Extent3d| surface.box_over(uv).map(|s| outward(s.max_distance(at))).filter(|d| d.is_finite());
    let end_of = |u: Use<'_>, last: bool| match u.geom() {
        UseGeom::Pcurve { curve, interval } => {
            let t = if (u.sense() == Sense::Forward) == last { interval.max() } else { interval.min() };
            uv_box_over(curve, Ivl::from(t))
        }
        UseGeom::Point(p) => Extent2d::from_point(*p),
    };
    let mut trims = Some(Vec::new());
    for u in face.uses() {
        run.goes_on()?;
        run.charge(1);
        let edge = u.edge();
        let next = end_of(u.next(), false);
        // What the straight piece on to the next use may be off: what the two ends it joins may.
        let joined = end_reach(run, b.brep, u, true) + end_reach(run, b.brep, u.next(), false);
        let at_edge = edge.start().point();
        let found = match (edge.shape(), u.geom()) {
            (EdgeShape::Curve { curve, interval }, UseGeom::Pcurve { curve: image, interval: over }) if over == interval => {
                let t = if u.sense() == Sense::Forward { interval.max() } else { interval.min() };
                let off = lift(run, b.brep, u, image, curve, *interval)?;
                let joint = end_of(u, true).zip(next).zip(curve_box_over(curve, Ivl::from(t))).and_then(|((end, next), at)| {
                    let off = from(end.union(next), &at)?;
                    Some(Trim { of: Stands::Point(at), off, held: off <= joined, at: at_edge })
                });
                off.zip(joint).map(|(off, joint)| {
                    // Within the image's own bound, the edge's piece holds the joint's too.
                    let joint = Some(joint).filter(|j| j.off > off);
                    (Trim { of: Stands::Edge(edge.id()), off, held: off <= use_reach(run, b.brep, u).mm(), at: at_edge }, joint)
                })
            }
            (EdgeShape::Collapsed, geom) => {
                let image = match geom {
                    UseGeom::Pcurve { curve, interval } => uv_box(curve, *interval),
                    UseGeom::Point(p) => Extent2d::from_point(*p),
                };
                image.zip(next).zip(Extent3d::from_point(edge.start().point())).and_then(|((image, next), at)| {
                    let own = from(image, &at)?;
                    let off = from(image.union(next), &at)?;
                    let held = own <= end_reach(run, b.brep, u, true) && off <= joined;
                    Some((Trim { of: Stands::Point(at), off, held, at: at_edge }, None))
                })
            }
            _ => None,
        };
        let Some((trim, joint)) = found else {
            trims = None;
            break;
        };
        if let Some(trims) = &mut trims {
            trims.push(trim);
            trims.extend(joint);
        }
    }
    let trims = trims.map(Rc::new);
    run.trims.borrow_mut().insert((b.first, face.id()), trims.clone());
    Ok(trims)
}

/// Prove every trim of every face of `b` where the body says it is: each use's image within the use's
/// record of its edge, over its whole length, a collapsed edge's within its records of its point,
/// and the straight piece of uv from each use to the next within the records of the ends it joins.
/// All by [`trims_of`]'s measured bounds; a record measured by samples is not taken for one. What
/// [`certify`] shows of the edges is then so of the trims (the module's notes say within what);
/// without it, two faces with the same edges may have other trims, and the answer is not the same.
fn trims_held(run: &Run<'_>, b: &Side<'_>) -> Result<(), Stopped> {
    for face in b.brep.faces() {
        let Some(trims) = trims_of(run, b, face)? else {
            return Err(not_proved("how far a face's trims lie from its edges could not be measured", None));
        };
        if let Some(astray) = trims.iter().find(|t| !t.held) {
            return Err(not_proved("a face's trim is not shown within its recorded tolerance of its edge", Some(arr(astray.at))));
        }
    }
    Ok(())
}

/// On which side of the trims of `face` of `b` the whole of `image` over `over` is proved to lie,
/// the image itself proved (`pcurve_edge_gap`) within `within` of the stretch of `curve` it stands
/// for; `None` where neither is. One box holding the image may show it. Where it does not (a
/// slanted stretch beside an edge a hair off it, whose boxes meet however short), the image is on
/// the side its middle is on when it never meets the trims: the stretch is proved farther from
/// what each piece of the face's boundary stands for (`Curve::proved_apart` from an edge, boxes
/// from a point) than the image is from the stretch and that piece from what it stands for
/// ([`trims_of`]: a use's image may lie farther off its edge than the edge records).
fn side_all_along(
    run: &Run<'_>,
    b: &Side<'_>,
    face: Face<'_>,
    image: &Curve2,
    curve: &Curve,
    over: Extent1d,
    within: Length,
) -> Result<Option<UvSide>, Stopped> {
    run.charge(u64::try_from(face.uses().count()).unwrap_or(u64::MAX));
    let by_box = cell_side(face, image, over).filter(|s| *s != UvSide::Near);
    let Some(side) = by_box.or_else(|| face.side_of_cell(uv_box_over(image, Ivl::from(over.mid()))?)).filter(|s| *s != UvSide::Near) else {
        return Ok(None);
    };
    let gap = match pcurve_edge_gap(face.surface(), image, curve, &over, Aim::Against(within.mm()), &mut run.piece_budget(), run.stop) {
        Ok(gap) if gap.exceeds(within.mm()) == Some(false) => gap.upper(),
        Err(GapError::Undecided { why: Short::Stopped, .. }) => return Err(not_proved("the comparison was stopped", None)),
        _ => return Ok(None),
    };
    if by_box.is_some() {
        return Ok(Some(side));
    }
    let Some(space) = curve_box(curve, over) else { return Ok(None) };
    let Some(trims) = trims_of(run, b, face)? else { return Ok(None) };
    for trim in trims.iter() {
        run.goes_on()?;
        // Past the sum of the two, rounded up: at just that far the two may still touch.
        let clear = (Ivl::from(gap) + Ivl::from(trim.off)).hi.next_up();
        let e = match &trim.of {
            Stands::Point(at) if boxes_apart(&space, at, clear) => continue,
            Stands::Point(_) => return Ok(None),
            Stands::Edge(e) => *e,
        };
        let Some(EdgeShape::Curve { curve: ec, interval }) = b.brep.edge(e).map(Edge::shape) else { return Ok(None) };
        if curve_box(ec, *interval).is_some_and(|ec| boxes_apart(&space, &ec, clear)) {
            continue;
        }
        run.charge(APART_WORK);
        match curve.proved_apart(over, ec, *interval, Length::from_mm(clear), run.stop) {
            Ok(true) => {}
            Ok(false) => return Ok(None),
            Err(_) => return Err(not_proved("the comparison was stopped", None)),
        }
    }
    Ok(Some(side))
}

/// Prove edge `e` of the part's rim, as far as it is in the part, to lie on the faces of `cover`:
/// each stretch of it within reach of one of their edges all along, or on one of them: its image
/// there within reach of it all along (`pcurve_edge_gap`) and that image's enclosure inside the
/// trims (`Face::side_of_cell`). One box a stretch: `curve_lies_on_face` halves within itself, and
/// where the rims touch would spend its whole budget again at each halving here.
fn rim_on(run: &mut Run<'_>, part: &Part<'_>, cover: &Cover, to: &Side<'_>, e: EdgeId) -> Result<(), Stopped> {
    let Some(edge) = part.from.brep.edge(e) else { return Err(not_proved("an edge of a face could not be read", None)) };
    let EdgeShape::Curve { curve, interval } = edge.shape() else { return Ok(()) };
    let of_first = part.from.first;
    let what = "a face is not proved covered: its rim is not shown on the other body's faces all along";
    let own = run.reach(part.from.brep, edge.accuracy().map(|r| r.acc));
    // Only a part of a cut face is asked where the edge lies in its uv.
    let mine = if part.whole { None } else { image_on(curve, part.face.surface(), *interval, part.from.brep.resolution(), own) };
    let mut images: BTreeMap<FaceId, Option<Curve2>> = BTreeMap::new();
    // The face ends at the edge's trim, which may be this far from it.
    let trim = trim_reach(run, part.from.brep, edge, &|f| f == part.face.id());
    let events = |run: &Run<'_>| corners_on(run, part.from, e, (curve, *interval), &corners_of(to, &cover.rim), own);
    whole_length(run, *interval, what, &|t| curve.point(t), &events, &mut |run, over| {
        let Some(space) = curve_box(curve, over) else { return Ok(false) };
        let reach = stretch_reach(run, part.from.brep, edge, &space);
        let clear = outward(wider(reach, trim).mm() + part.lift);
        if boxes_apart(&space, &part.space, clear) || !part.whole && clear_of_part(run, part, &space, clear, false) || trim_off_part(part, e, over) {
            return Ok(true);
        }
        let of_cover = |e: Edge<'_>| e.fins().any(|f| cover.faces.contains_key(&f.face));
        let entire = over == *interval;
        if entire && run.runs_along(part.from, e, reach).into_iter().filter_map(|g| to.brep.edge(g)).any(of_cover) {
            return Ok(true);
        }
        let q = curve.point(over.mid());
        // The reach at the middle itself, an end's record included: no stretch about it has more.
        let there = Extent3d::from_point(q).map_or(reach, |b| stretch_reach(run, part.from.brep, edge, &b));
        // Past the part, other faces may well hold it: only a point in the part ends the search.
        let here = in_part(run, part, mine.as_ref(), over.mid(), q, reach);
        let mut by_corner = false;
        for h in run.near(to, q, reach, EntityKind::Vertex)? {
            let Entity::Vertex(v) = h.entity else { continue };
            let Some(v) = to.brep.vertex(v) else { continue };
            // All of it within a corner's own record of that corner of theirs.
            let record = run.reach(to.brep, v.accuracy().map(|r| r.acc));
            if !v.edges().any(of_cover) {
                continue;
            }
            if outward(space.max_distance_to_point(v.point())) <= record.mm() {
                return Ok(true);
            }
            by_corner |= h.distance <= record.mm();
        }
        for g in run.near(to, q, reach, EntityKind::Edge)? {
            let Entity::Edge(g) = g.entity else { continue };
            let Some(theirs) = to.brep.edge(g) else { continue };
            let EdgeShape::Curve { curve: gc, interval: gi } = theirs.shape() else { continue };
            if !of_cover(theirs) {
                continue;
            }
            // Within either edge's own record, as the other way round and as the union's rim is asked.
            let within = wider(reach, stretch_reach(run, to.brep, theirs, &space));
            let near = if entire {
                run.near_whole(part.from, e, to, g, within)?
            } else {
                run.stretch_near((part.from, e, curve, &over), (to, g, gc, gi), within)?
            };
            if near {
                return Ok(true);
            }
        }
        let held = run.near(to, q, there, EntityKind::Face)?;
        if held.is_empty() && !by_corner {
            return Err(Stopped::Differs(Finding::FaceOff { of_first, at: arr(q) }));
        }
        let on = |h: &Hit| matches!(h.entity, Entity::Face(g) if cover.faces.contains_key(&g));
        let long = space.size().length();
        if here && !by_corner && !held.iter().any(|h| on(h) && h.distance <= there.mm()) {
            // Past a corner of the part by a little more than the reach it need not be on the cover: halved on, and
            // the little that stays between is passed as at a rim's end ([`rim_not_through`]), within twice the
            // reach of the cover at every point of it.
            let twice = Length::from_mm(2.0 * reach.mm());
            let mut off: Option<f64> = None;
            for g in cover.faces.keys().filter_map(|g| to.brep.face(*g)) {
                if let Some(d) = run.foot_in(g, q, twice.mm(), &mut run.piece_budget())? {
                    off = Some(off.map_or(d, |o| o.min(d)));
                }
            }
            let Some(off) = off else { return Err(not_proved(what, Some(arr(q)))) };
            if long > SHORT * reach.mm() {
                return Ok(false);
            }
            return if run.passed_past_an_end(off, long, space, reach) { Ok(true) } else { Err(not_proved(what, Some(arr(q)))) };
        }
        for g in held {
            let Entity::Face(g) = g.entity else { continue };
            if !cover.faces.contains_key(&g) {
                continue;
            }
            let Some(theirs) = to.brep.face(g) else { continue };
            // Its middle no farther from the face than leaves room for all of so short a stretch: between within
            // reach of their rim and shown inside it no halving ends.
            if long <= SHORT * reach.mm()
                && let Some(d) = run.foot_in(theirs, q, reach.mm(), &mut run.piece_budget())?
                && outward(d + long) <= reach.mm()
            {
                return Ok(true);
            }
            let res = to.brep.resolution();
            let whole = images.entry(g).or_insert_with(|| image_on(curve, theirs.surface(), *interval, res, reach));
            // An edge only a stretch of which is on this face has no image of it all.
            let Some(image) = whole.clone().or_else(|| stretch_image(run, curve, theirs.surface(), over, res, reach)) else { continue };
            if side_all_along(run, to, theirs, &image, curve, over, reach)? == Some(UvSide::Inside) {
                return Ok(true);
            }
        }
        Ok(false)
    })
}

/// How far a stretch of a covering face's edge is shown inside another covering face.
enum Lap {
    /// All of it, proved.
    Whole,
    /// All of it, but too short to have a side of its own: only where [`Run::left_unsided`] allows it.
    Short,
    /// Its middle: halving may prove the rest.
    Middle,
    No,
}

/// Whether the stretch `over` of edge `e` lies inside another of the covering faces: the union of
/// them goes on past it there, so it is no part of the union's rim.
fn lapped(run: &Run<'_>, cover: &Cover, to: &Side<'_>, e: EdgeId, curve: &Curve, over: Extent1d, reach: Length) -> Result<Lap, Stopped> {
    if cover.faces.len() < 2 {
        return Ok(Lap::No);
    }
    let mut lap = Lap::No;
    for h in run.near(to, curve.point(over.mid()), reach, EntityKind::Face)? {
        let Entity::Face(g) = h.entity else { continue };
        let Some(other) = to.brep.face(g).filter(|f| cover.faces.contains_key(&g) && !f.uses().any(|u| u.edge().id() == e)) else { continue };
        let Some(image) = stretch_image(run, curve, other.surface(), over, to.brep.resolution(), reach) else { continue };
        if side_all_along(run, to, other, &image, curve, over, reach)? == Some(UvSide::Inside) {
            return Ok(Lap::Whole);
        }
        if other.contains_uv(image.point(over.mid())) == Some(UvSide::Inside) {
            lap = Lap::Middle;
        }
    }
    Ok(lap)
}

/// Whether along the stretch `over` of edge `e` of the covering faces' rim (`uses`: which way its inside
/// lies) another edge of that rim runs within `reach` with its inside on the other side: the union goes
/// on across the two, as across one edge the uses cancel on. The two are to run so all along the stretch, not at
/// its middle alone: an edge may turn and come back beside itself, its inside then on the other side
/// ([`run_beside`]). A kernel may keep two edges on one line where three or more faces meet (0.67.0's T: two of
/// its sheets on one, the third on the other).
/// What lies between the two is a sliver no wider than the reach (the module's sliver convention).
#[allow(clippy::too_many_arguments)]
fn carried_on(
    run: &Run<'_>,
    cover: &Cover,
    to: &Side<'_>,
    e: EdgeId,
    uses: i32,
    curve: &Curve,
    over: Extent1d,
    reach: Length,
) -> Result<Lap, Stopped> {
    let (mut lap, mut short) = (Lap::No, false);
    let q = curve.point(over.mid());
    for h in run.near(to, q, reach, EntityKind::Edge)? {
        let Entity::Edge(g) = h.entity else { continue };
        let Some(&theirs) = cover.rim.get(&g).filter(|_| g != e) else { continue };
        let Some(EdgeShape::Curve { curve: gc, interval: gi }) = to.brep.edge(g).map(Edge::shape) else { continue };
        let foot =
            scx_bodyq::edge_closest_point(to.brep, g, q, &mut run.piece_budget(), run.stop).map_err(|e| undecided("an edge's nearest point", &e))?;
        let there = scx_bodyq::edge_at(to.brep, g, foot.parameter).map_err(|e| undecided("a point of an edge", &e))?.tangent;
        let here = scx_bodyq::edge_at(to.brep, e, over.mid()).map_err(|e| undecided("a point of an edge", &e))?.tangent;
        let across = if theirs.signum() == uses.signum() { Alignment::Opposite } else { Alignment::Same };
        if here.alignment(there, SAME_WAY) != across {
            continue;
        }
        // Halving may prove the rest.
        lap = Lap::Middle;
        let near = |beside: &Extent1d| run.stretch_near((to, e, curve, &over), (to, g, gc, beside), reach);
        if let Some(beside) = run_beside(run, to, g, gc, curve, over, across)?
            && near(&beside)?
        {
            return Ok(Lap::Whole);
        }
        // So short a stretch may have no side of its own.
        short = short || curve_box(curve, over).is_some_and(|b| b.size().length() <= SHORT * reach.mm()) && near(gi)?;
    }
    Ok(if short { Lap::Short } else { lap })
}

/// The stretch of edge `g` of `to` (its curve `gc`) between the points nearest the two ends of the stretch
/// `over` of `curve`, where the two are proved to run `across` each other all the way: every direction of
/// the one within [`SAME_WAY`] of every one of the other's (`Curve::tangent_cone` holds them all). Neither then
/// comes back beside itself there, and the sides of the two are everywhere what they are at one point.
fn run_beside(
    run: &Run<'_>,
    to: &Side<'_>,
    g: EdgeId,
    gc: &Curve,
    curve: &Curve,
    over: Extent1d,
    across: Alignment,
) -> Result<Option<Extent1d>, Stopped> {
    let foot = |t: f64| {
        let foot = scx_bodyq::edge_closest_point(to.brep, g, curve.point(t), &mut run.piece_budget(), run.stop);
        foot.map(|f| f.parameter).map_err(|e| undecided("an edge's nearest point", &e))
    };
    let (a, b) = (foot(over.min())?, foot(over.max())?);
    let Some(beside) = Extent1d::new(a.min(b), a.max(b)) else { return Ok(None) };
    run.charge(2);
    let cones = curve.tangent_cone(over.min(), over.max()).zip(gc.tangent_cone(beside.min(), beside.max()));
    Ok(cones.filter(|(e, g)| e.axis.alignment(g.axis, SAME_WAY - e.half_angle - g.half_angle) == across).map(|_| beside))
}

/// Whether `curve` over `over` and `other` over `all` run `way` ([`Alignment::Same`] or
/// [`Alignment::Opposite`]) wherever the two come within `reach` of each other: every stretch of the one is
/// either farther than that from a stretch of the other, by their boxes, or every direction of the two is within
/// [`SAME_WAY`] (`Curve::tangent_cone`). So the side one lies on of the other at one point is its side all
/// along, also where one of them turns and comes back beside itself: `Some(false)` where a stretch runs the other
/// way there, `None` where neither is shown. One curve at the same parameters runs its own way everywhere.
fn runs_one_way(
    run: &Run<'_>,
    (of, curve, over): (Whose, &Curve, Extent1d),
    (whose, other, all): (Whose, &Curve, Extent1d),
    way: Alignment,
    reach: Length,
) -> Result<Option<bool>, Stopped> {
    if way == Alignment::Same && all.min() <= over.min() && over.max() <= all.max() && curve == other {
        return Ok(Some(true));
    }
    let size = |b: &Option<Extent3d>| b.as_ref().map_or(f64::INFINITY, |b| b.size().length());
    let mut todo = vec![(over, all)];
    let mut looked = 0_usize;
    while let Some((a, b)) = todo.pop() {
        run.goes_on()?;
        looked += 1;
        let ((box_a, cone_a), (box_b, cone_b)) = (run.bounds(of, curve, a), run.bounds(whose, other, b));
        let boxes = [box_a, box_b];
        if let [Some(p), Some(q)] = &boxes
            && boxes_apart(p, q, reach.mm())
        {
            continue;
        }
        let cones = [cone_a, cone_b];
        let runs = match &cones {
            [Some(p), Some(q)] => p.axis.alignment(q.axis, SAME_WAY - p.half_angle - q.half_angle),
            _ => Alignment::Neither,
        };
        if runs == way {
            continue;
        }
        let sizes = [size(&boxes[0]), size(&boxes[1])];
        if sizes.iter().all(|s| *s <= reach.mm()) {
            // Both as short as the reach and within it of each other.
            return Ok((runs != Alignment::Neither).then_some(false));
        }
        // The longer of the two is halved.
        let first = sizes[0] >= sizes[1];
        let cut = if first { a } else { b };
        let m = cut.mid();
        let halves = Extent1d::new(cut.min(), m).zip(Extent1d::new(m, cut.max())).filter(|_| cut.min() < m && m < cut.max());
        let Some((low, high)) = halves.filter(|_| looked < WAYS) else { return Ok(None) };
        todo.extend(if first { [(high, b), (low, b)] } else { [(a, high), (a, low)] });
    }
    Ok(Some(true))
}

/// Prove edge `e` of the rim of the covering faces' union (`uses`: which way its inside lies) not
/// to pass through the part: each stretch of it off the part's box, or within reach of an edge
/// of the face's rim all along with the insides on one side all along ([`runs_one_way`]), or its image proved outside the
/// face's trims (`Face::side_of_cell` of its enclosure) and to stand for it all along
/// (`pcurve_edge_gap`), or proved so inside another covering face's ([`lapped`]), or carried on
/// across another edge of that rim ([`carried_on`]). What none of these proves is halved until it is a
/// small share of the reach, and such pieces pass only while all that lie together are no longer than the
/// least of their reaches ([`Run::left_unsided`]).
fn rim_not_through(run: &mut Run<'_>, part: &Part<'_>, cover: &Cover, to: &Side<'_>, e: EdgeId, uses: i32) -> Result<(), Stopped> {
    let Some(edge) = to.brep.edge(e) else { return Err(not_proved("an edge of a face could not be read", None)) };
    let EdgeShape::Curve { curve, interval } = edge.shape() else { return Ok(()) };
    let (brep, surface) = (part.from.brep, part.face.surface());
    let own = run.reach(to.brep, edge.accuracy().map(|r| r.acc));
    let mut whole: Option<Option<Curve2>> = None;
    let what = "a face is not proved covered: the other body's faces on it are not shown to reach its rim all along";
    let trim = trim_reach(run, to.brep, edge, &|f| cover.faces.contains_key(&f));
    let events = |run: &Run<'_>| corners_on(run, to, e, (curve, *interval), &corners_of(part.from, part.rim), own);
    whole_length(run, *interval, what, &|t| curve.point(t), &events, &mut |run, over| {
        let Some(space) = curve_box(curve, over) else { return Ok(false) };
        let reach = stretch_reach(run, to.brep, edge, &space);
        let clear = outward(wider(reach, trim).mm() + part.lift);
        if boxes_apart(&space, &part.space, clear) || !part.whole && clear_of_part(run, part, &space, clear, false) {
            return Ok(true);
        }
        let t = over.mid();
        let q = curve.point(t);
        let entire = over == *interval;
        // How a rim of the face this stretch is proved along, within `near` of it, runs by it: its inside on this
        // one's side, or on the other. On the same side only where it is so all along, not at the middle alone: either
        // edge may turn and come back beside itself. With it, whether a run the other way there is why not.
        let beside = |run: &Run<'_>, f: EdgeId, mine: i32, near: Length| -> Result<(Alignment, bool), Stopped> {
            let foot =
                scx_bodyq::edge_closest_point(brep, f, q, &mut run.piece_budget(), run.stop).map_err(|e| undecided("an edge's nearest point", &e))?;
            let along = scx_bodyq::edge_at(brep, f, foot.parameter).map_err(|e| undecided("a point of an edge", &e))?.tangent;
            let theirs = scx_bodyq::edge_at(to.brep, e, t).map_err(|e| undecided("a point of an edge", &e))?.tangent;
            let runs = along.alignment(theirs, SAME_WAY);
            let one_side = if mine.signum() == uses.signum() { Alignment::Same } else { Alignment::Opposite };
            if runs != one_side {
                return Ok((if runs == Alignment::Neither { runs } else { Alignment::Opposite }, false));
            }
            let Some(EdgeShape::Curve { curve: fc, interval: fi }) = brep.edge(f).map(Edge::shape) else { return Ok((Alignment::Neither, false)) };
            let all_along = runs_one_way(run, ((to.first, e), curve, over), ((part.from.first, f), fc, *fi), one_side, near)?;
            Ok((if all_along == Some(true) { Alignment::Same } else { Alignment::Neither }, all_along == Some(false)))
        };
        // What is known of the whole edge answers first.
        if entire {
            for f in run.runs_along(to, e, reach) {
                if let Some(&mine) = part.rim.get(&f)
                    && beside(run, f, mine, reach)?.0 == Alignment::Same
                {
                    return Ok(true);
                }
            }
        }
        // Past the part the union may end anywhere: only a point in the part ends the search.
        let q_box = Extent3d::from_point(q).unwrap_or(space);
        let aperture = wider(run.reach(brep, part.face.rim_accuracy()), wider(part.reach, stretch_reach(run, to.brep, edge, &q_box)));
        let mut image: Option<Option<Curve2>> = None;
        let mut placed = |run: &mut Run<'_>| -> Result<(Option<Curve2>, bool), Stopped> {
            let whole = whole.get_or_insert_with(|| image_on(curve, surface, *interval, brep.resolution(), own));
            let image = image.get_or_insert_with(|| whole.clone().or_else(|| stretch_image(run, curve, surface, over, brep.resolution(), aperture)));
            let off = match image.as_ref() {
                Some(i) => off_part(run, part, i, whole.is_some(), curve, over, aperture)?,
                None => false,
            };
            Ok((image.clone(), off))
        };
        // Of a part of a cut face most of the union's rim is elsewhere; of a whole face, along its rim.
        if !part.whole && placed(run)?.1 {
            return Ok(true);
        }
        let (mut rim_there, mut other_side) = (false, false);
        // The widest and the least reach of the rims this stretch is all along, its side of none of them proved. How
        // short it must be to be left so, the least says: one rim's loose record is no leave for another's.
        let mut beside_rims: Option<(Length, Length)> = None;
        let with = |rims: Option<(Length, Length)>, near: Length| {
            Some(rims.map_or((near, near), |(widest, least)| (wider(widest, near), Length::from_mm(least.mm().min(near.mm())))))
        };
        for h in run.near(part.from, q, aperture, EntityKind::Edge)? {
            let Entity::Edge(f) = h.entity else { continue };
            let Some(&mine) = part.rim.get(&f) else { continue };
            let Some(rim) = brep.edge(f) else { continue };
            let EdgeShape::Curve { curve: fc, interval: fi } = rim.shape() else { continue };
            rim_there |= h.distance <= wider(stretch_reach(run, brep, rim, &q_box), stretch_reach(run, to.brep, edge, &q_box)).mm();
            let near = wider(stretch_reach(run, brep, rim, &space), reach);
            let along = if entire {
                run.near_whole(to, e, part.from, f, near)?
            } else {
                run.stretch_near((to, e, curve, &over), (part.from, f, fc, fi), near)?
            };
            if !along {
                continue;
            }
            let (side, back) = beside(run, f, mine, near)?;
            // A run the other way beside so short a stretch is beside most of it: halving on would not help.
            let long = space.size().length() / near.mm();
            other_side |= back && long > 4.0 && long <= 16.0;
            match side {
                Alignment::Same => return Ok(true),
                // Along the face's rim with its inside on the other side: a real side where the
                // stretch is longer than a corner's crossing of the reach.
                Alignment::Opposite => other_side |= long > 4.0,
                Alignment::Neither => {}
            }
            beside_rims = with(beside_rims, near);
        }
        let (image, off) = placed(run)?;
        if off || part.whole && !rim_there && clear_of_part(run, part, &space, clear, false) {
            return Ok(true);
        }
        let here = in_part(run, part, image.as_ref(), t, q, reach);
        if let Some(image) = &image
            && side_all_along(run, part.from, part.face, image, curve, over, aperture)? == Some(UvSide::Outside)
        {
            return Ok(true);
        }
        let mut there = false;
        for lap in [lapped(run, cover, to, e, curve, over, reach)?, carried_on(run, cover, to, e, uses, curve, over, reach)?] {
            match lap {
                Lap::Whole => return Ok(true),
                Lap::Short => beside_rims = with(beside_rims, reach),
                Lap::Middle => there = true,
                Lap::No => {}
            }
        }
        // Past an end of the face's rim, where the face's surface ends too: no image tells the side. Off it by as
        // little as it is long.
        if image.is_none() && !rim_there && clear_of_part(run, part, &space, clear, true) {
            return Ok(true);
        }
        // Between within reach of the rim and shown off the face lies a little more of it, however far it is halved:
        // passed where every point of it is within twice the reach of the rim.
        let long = space.size().length();
        if beside_rims.is_none() && long <= SHORT * reach.mm() {
            let twice = Length::from_mm(2.0 * reach.mm());
            let by_rim = run.near(part.from, q, twice, EntityKind::Edge)?;
            let off =
                by_rim.iter().find(|h| matches!(h.entity, Entity::Edge(f) if outward(h.distance + long) <= twice.mm() && part.rim.contains_key(&f)));
            if let Some(off) = off.map(|h| h.distance) {
                return if run.passed_past_an_end(off, long, space, reach) { Ok(true) } else { Err(not_proved(what, Some(arr(q)))) };
            }
        }
        // Nothing proves on which side so short a stretch lies.
        if let Some((widest, least)) = beside_rims.filter(|(_, least)| space.size().length() <= SHORT * least.mm()) {
            return if run.left_unsided(Lot { space, widest, least }) { Ok(true) } else { Err(not_proved(what, Some(arr(q)))) };
        }
        run.charge(part.trims.saturating_mul(2));
        let through = !rim_there && image.as_ref().is_some_and(|i| part.face.contains_uv(i.point(t)) == Some(UvSide::Inside));
        if here && !there && (other_side || through) {
            return Err(not_proved(what, Some(arr(q))));
        }
        Ok(false)
    })
}

/// Whether the shells holding each body's probes pair off one to one, both ways, and their
/// regions with them.
fn pieces(run: &Run<'_>, a: &Brep, b: &Brep) -> Result<(), Stopped> {
    let pieces = || Finding::Pieces { first: a.shells().len(), second: b.shells().len() };
    let image = |map: &BTreeMap<ShellId, BTreeSet<ShellId>>| -> Result<BTreeMap<ShellId, ShellId>, Stopped> {
        map.iter()
            .map(|(s, set)| match set.iter().collect::<Vec<_>>().as_slice() {
                [one] => Ok((*s, **one)),
                [] => Err(Stopped::Differs(pieces())),
                _ => Err(Stopped::Unverified(Finding::Undecided { what: "which shells correspond could not be told apart".into(), at: None })),
            })
            .collect()
    };
    let (ab, ba) = (image(&run.shells[0])?, image(&run.shells[1])?);
    let paired = ab.iter().all(|(s, t)| ba.get(t) == Some(s)) && ba.iter().all(|(t, s)| ab.get(s) == Some(t));
    if !paired {
        return Err(Stopped::Differs(pieces()));
    }
    // Regions: shells of one region go to shells of one region, and no other's.
    let mut regions: BTreeMap<RegionId, BTreeSet<RegionId>> = BTreeMap::new();
    let mut back: BTreeMap<RegionId, BTreeSet<RegionId>> = BTreeMap::new();
    for (s, t) in &ab {
        let (Some(r), Some(q)) = (region_of(a, *s), region_of(b, *t)) else {
            return Err(not_proved("the region of a shell could not be read", None));
        };
        regions.entry(r).or_default().insert(q);
        back.entry(q).or_default().insert(r);
    }
    if regions.values().chain(back.values()).any(|set| set.len() != 1) {
        return Err(Stopped::Differs(pieces()));
    }
    Ok(())
}

/// The two volumes or areas where they are measured apart by more than two bodies the same could be: the one
/// rule by which a size is a difference. `None` proves nothing.
///
/// *Volumes.* The boundaries of two bodies the same lie within reach of each other, so what is in one and not
/// in the other is within the widest reach of either boundary, on its two sides: twice that reach times its
/// area, but for what the boundary's curvature adds, a share of the order of the reach over its radius. Both
/// areas are taken where one would do, twice what is needed, and the integrals' stated accuracy is added.
///
/// *Areas* (main #36970): a face folded over itself inside its own outline covers the same points, and only its
/// area tells. Moving a face's rim by the reach changes its area by up to that times the rim's length, each
/// edge being on two rims. Moving the face itself changes it by that times the turn of its surface: for a round
/// along an edge at most a half turn, π times its length, less than π times its rim. A hundred-thousandth is
/// for a face that turns more and for the rounding of the integral.
fn sizes_apart(run: &Run<'_>, first: &crate::Body, second: &crate::Body, a: &Brep, b: &Brep) -> Option<Finding> {
    let (ma, mb) = (crate::measure(first).ok()?, crate::measure(second).ok()?);
    // The records of every face, edge, use and vertex.
    let widest = |b: &Brep| {
        let of_use = |u: Use<'_>| {
            let edge = u.edge();
            let ends = [edge.start(), edge.end()].map(|v| run.reach(b, v.accuracy().map(|r| r.acc)));
            ends.into_iter().fold(wider(use_reach(run, b, u), run.reach(b, edge.accuracy().map(|r| r.acc))), wider)
        };
        let faces = b.faces().map(|f| f.uses().map(of_use).fold(run.reach(b, f.accuracy()), wider));
        faces.fold(Length::from_mm(run.floor), wider).mm()
    };
    let reach = widest(a).max(widest(b));
    let area = ma.area.abs() + mb.area.abs();
    let slack = 2.0 * reach * area + 2.0 * crate::measure::MASS_ACCURACY * (ma.volume.abs() + mb.volume.abs());
    let apart = (ma.volume - mb.volume).abs();
    if apart.is_finite() && slack.is_finite() && apart > slack {
        return Some(Finding::Volume { first: ma.volume, second: mb.volume });
    }
    // Each length at most a hundredth of a millimetre past the edge's own where scx gets there, never under
    // it; `None` where scx has none.
    let edges = |b: &Brep| -> Option<f64> {
        b.edges().try_fold(0.0, |sum, e| {
            let EdgeShape::Curve { curve, interval } = e.shape() else { return Some(sum) };
            Some(sum + curve.length_bracket(*interval, 0.01).ok()?.upper)
        })
    };
    let rims = 2.0 * edges(a)?.max(edges(b)?);
    let slack = reach * (1.0 + std::f64::consts::PI) * rims + 1e-5 * ma.area.max(mb.area);
    let apart = (ma.area - mb.area).abs();
    (apart.is_finite() && slack.is_finite() && apart > slack).then_some(Finding::Area { first: ma.area, second: mb.area })
}

/// Whether `second` is the same solid as `first` (see the module notes), each probe's reach at
/// least `floor` mm, doing at most `work` units ([`work_for`]) in all: past it the answer is
/// [`SolidMatch::Unverified`].
#[must_use]
pub fn same_solid(first: &crate::Body, second: &crate::Body, floor: f64, work: u64) -> SolidMatch {
    same_solid_measured(first, second, floor, work).0
}

/// Whether the two bodies are one record: the same entities in the same order, joined the same way, with
/// equal surfaces, curves, points, images and accuracies. Such bodies are the same whatever else holds of
/// the record, as a body is itself; two records that differ say nothing.
fn one_record(a: &Brep, b: &Brep) -> bool {
    /// Each entity by its place in the body's order: the ids of two bodies need not agree.
    struct Order {
        regions: BTreeMap<RegionId, usize>,
        shells: BTreeMap<ShellId, usize>,
        edges: BTreeMap<EdgeId, usize>,
        vertices: BTreeMap<scx_brep::VertexId, usize>,
    }
    fn places<I: Ord>(ids: impl Iterator<Item = I>) -> BTreeMap<I, usize> {
        ids.enumerate().map(|(i, id)| (id, i)).collect()
    }
    let order = |b: &Brep| Order {
        regions: places(b.regions().map(|r| r.id())),
        shells: places(b.shells().map(|s| s.id())),
        edges: places(b.edges().map(|e| e.id())),
        vertices: places(b.vertices().map(|v| v.id())),
    };
    let (oa, ob) = (order(a), order(b));
    let vertex = |v: scx_brep::VertexId, w: scx_brep::VertexId| oa.vertices.get(&v) == ob.vertices.get(&w);
    let edge = |e: EdgeId, f: EdgeId| oa.edges.get(&e) == ob.edges.get(&f);
    a.resolution() == b.resolution()
        && a.regions().len() == b.regions().len()
        && a.regions().zip(b.regions()).all(|(r, q)| r.is_solid() == q.is_solid() && r.is_outside() == q.is_outside())
        && a.shells().len() == b.shells().len()
        && a.shells().zip(b.shells()).all(|(s, t)| {
            oa.regions.get(&s.region().id()) == ob.regions.get(&t.region().id())
                && s.wires().len() == t.wires().len()
                && s.wires().zip(t.wires()).all(|(e, f)| edge(e.id(), f.id()))
                && s.lone_vertices().len() == t.lone_vertices().len()
                && s.lone_vertices().zip(t.lone_vertices()).all(|(v, w)| vertex(v.id(), w.id()))
        })
        && a.vertices().len() == b.vertices().len()
        && a.vertices().zip(b.vertices()).all(|(v, w)| v.point() == w.point() && v.accuracy() == w.accuracy())
        && a.edges().len() == b.edges().len()
        && a.edges().zip(b.edges()).all(|(e, f)| {
            e.shape() == f.shape() && e.accuracy() == f.accuracy() && vertex(e.start().id(), f.start().id()) && vertex(e.end().id(), f.end().id())
        })
        && a.faces().len() == b.faces().len()
        && a.faces().zip(b.faces()).all(|(f, g)| {
            f.surface() == g.surface()
                && f.accuracy() == g.accuracy()
                && [FaceSide::Front, FaceSide::Back].into_iter().all(|s| oa.shells.get(&f.shell(s).id()) == ob.shells.get(&g.shell(s).id()))
                && f.loops().len() == g.loops().len()
                && f.loops().zip(g.loops()).all(|(l, m)| {
                    l.uses().len() == m.uses().len()
                        && l.uses().zip(m.uses()).all(|(u, w)| {
                            edge(u.edge().id(), w.edge().id()) && u.sense() == w.sense() && u.geom() == w.geom() && u.bound() == w.bound()
                        })
                })
        })
}

/// [`same_solid`], with what its probes measured however it ended. Two bodies of one record
/// ([`one_record`]) need no probe; any others are compared.
#[must_use]
pub fn same_solid_measured(first: &crate::Body, second: &crate::Body, floor: f64, work: u64) -> (SolidMatch, Coverage) {
    if let (Ok(a), Ok(b)) = (first.scx(), second.scx()) {
        let entities = [a, b].iter().map(|b| b.faces().len() + b.edges().len() + b.vertices().len()).sum::<usize>();
        let read = u64::try_from(entities).unwrap_or(u64::MAX);
        if read < work && one_record(a, b) {
            let coverage = Coverage { work: read, ..Coverage::default() };
            return (SolidMatch::Same(coverage), coverage);
        }
    }
    compared(first, second, floor, work, FACE_WORK)
}

/// The comparison itself, whatever the records, with `face_work` for a full try at two faces' gap.
fn compared(first: &crate::Body, second: &crate::Body, floor: f64, work: u64, face_work: u64) -> (SolidMatch, Coverage) {
    let (Ok(a), Ok(b)) = (first.scx(), second.scx()) else { return (SolidMatch::Unverified(Finding::NoForm), Coverage::default()) };
    let stop = crate::scx::call_stop();
    let floor = if floor.is_finite() { floor.max(0.0) } else { 0.0 };
    let spent = Cell::new(0);
    let mut run = Run { face_work, ..Run::new(work, &spent, &stop, floor) };
    let sa = Side { brep: a, first: true, kinds: RefCell::default() };
    let sb = Side { brep: b, first: false, kinds: RefCell::default() };
    let probed = cover_faces(&mut run, &sa, &sb)
        .and_then(|()| cover_faces(&mut run, &sb, &sa))
        .and_then(|()| cover_edges(&mut run, &sa, &sb))
        .and_then(|()| cover_edges(&mut run, &sb, &sa))
        .and_then(|()| pieces(&run, a, b));
    // A volume or an area measured apart is a difference, whatever the probes could not tell, and answers before
    // the proof of the same is begun.
    let probed = match probed {
        Err(Stopped::Differs(f)) => Err(Stopped::Differs(f)),
        told => sizes_apart(&run, first, second, a, b).map_or(told, |f| Err(Stopped::Differs(f))),
    };
    let done = probed
        .and_then(|()| certify(&mut run, &sa, &sb))
        .and_then(|()| certify(&mut run, &sb, &sa))
        // What was shown of the edges is so of the trims.
        .and_then(|()| trims_held(&run, &sa))
        .and_then(|()| trims_held(&run, &sb))
        // The last query's work counts too, and nothing after it asked.
        .and_then(|()| run.goes_on());
    run.coverage.work = spent.get();
    run.coverage.ran_out = run.ran_out.borrow().values().copied().max().unwrap_or(0);
    let found = match done {
        Ok(()) => SolidMatch::Same(run.coverage),
        Err(Stopped::Differs(f)) => SolidMatch::Differs(f),
        Err(Stopped::Unverified(f)) => SolidMatch::Unverified(f),
    };
    (found, run.coverage)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::collections::{BTreeMap, BTreeSet};
    use std::f64::consts::FRAC_1_SQRT_2;
    use std::sync::Arc;

    use scx_brep::{Brep, EdgeId, EdgeShape, FaceId, UseGeom, UvSide};
    use scx_curve::{Curve, Curve2, Line, Line2};
    use scx_num::cert::{Basis, Recorded};
    use scx_num::extent1d::Extent1d;
    use scx_num::extent2d::Extent2d;
    use scx_num::frame::{Frame, Sense};
    use scx_num::units::{Accuracy, Length};
    use scx_num::vector2d::{Point2, Vec2 as Uv};
    use scx_num::vector3d::{Alignment, Point3, Vec3 as V3};
    use scx_nurbs::{KnotVector, NurbsCurve};
    use scx_surface::{Aim, Surface, curve_curve_gap, pcurve_edge_gap};

    use super::{
        Cover, FACE_WORK, Finding, Lap, Lot, Part, PlaneMap, RAN_OUT, Run, Side, SolidMatch, Stopped, add_uses, carried_on, certify, clear_of_part,
        compared, cover_of, covered, holding, image_on, inside, near_all_along, one_record, rim_not_through, runs_one_way, side_all_along,
        sizes_apart, stretch_image, trim_off_part, turned_plane, twin_nets, witness, work_for,
    };
    use solidcraft_geom::bspline::NurbsSurface;
    use solidcraft_math::det::DetMath as _;
    use solidcraft_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

    /// A clamped tensor sheet of `degree` both ways on `knots` both ways, its `net` u fastest.
    fn sheet(degree: usize, knots: &[f64], net: &[Vec3]) -> crate::Body {
        let surface = NurbsSurface::new([degree, degree], [knots.to_vec(), knots.to_vec()], net, &vec![1.0; net.len()]).unwrap();
        crate::tspline::nurbs_sheet(&surface).unwrap()
    }

    /// The plane through corners `a`, `b`, `c`, `d` (in turn round it) as a bilinear sheet.
    fn flat(a: [f64; 3], b: [f64; 3], c: [f64; 3], d: [f64; 3]) -> crate::Body {
        let v = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
        sheet(1, &[0.0, 0.0, 1.0, 1.0], &[v(a), v(b), v(d), v(c)])
    }

    /// A 32 x 32 x 10 block whose top is one nonrational bicubic net (t2's review batch zzOL): knots 4
    /// zeros, 1/32 .. 31/32, 4 ones; a 35 x 35 grid at the Greville abscissae
    /// `32 (k[i+1] + k[i+2] + k[i+3]) / 3`, at z = 10 but for control (`bump`, 9) raised to 10.225.
    /// The abscissae reproduce x = 32 u, so the net's rim is the square's edges at z = 10, and the
    /// raised control adds 0.225 times its two basis functions' integrals (each 1/32 of the
    /// side, 32 mm x 1/32 = 1 mm): 0.225 mm³ whichever control is raised.
    fn bumped(bump: usize) -> crate::Body {
        let mut knots = vec![0.0; 4];
        knots.extend((1..32).map(|k| f64::from(k) / 32.0));
        knots.extend([1.0; 4]);
        let at = |i: usize| 32.0 * (knots[i + 1] + knots[i + 2] + knots[i + 3]) / 3.0;
        let mut net = Vec::new();
        for j in 0..35 {
            for i in 0..35 {
                net.push(Vec3::new(at(i), at(j), if (i, j) == (bump, 9) { 10.225 } else { 10.0 }));
            }
        }
        let top = sheet(3, &knots, &net);
        let (l, h) = (32.0, 10.0);
        let sides = [
            flat([0.0, 0.0, 0.0], [l, 0.0, 0.0], [l, l, 0.0], [0.0, l, 0.0]),
            flat([0.0, 0.0, 0.0], [l, 0.0, 0.0], [l, 0.0, h], [0.0, 0.0, h]),
            flat([l, 0.0, 0.0], [l, l, 0.0], [l, l, h], [l, 0.0, h]),
            flat([l, l, 0.0], [0.0, l, 0.0], [0.0, l, h], [l, l, h]),
            flat([0.0, l, 0.0], [0.0, 0.0, 0.0], [0.0, 0.0, h], [0.0, l, h]),
        ];
        let parts: Vec<&crate::Body> = std::iter::once(&top).chain(sides.iter()).collect();
        crate::surfaces::stitch(&parts, 1e-6).unwrap()
    }

    /// Decision 97, t2's review batch zzOL (a): two clean blocks whose bicubic tops carry the same bump
    /// at controls (9, 9) and (25, 9) have the same faces, edges and vertices, volume (10240.225)
    /// and area, yet at (8, 8) one top stands 0.1 above the other. The bump's four knot spans are
    /// probed, so the comparison finds a point of one top off the other: never the same solid.
    /// Each block is the same solid as itself.
    #[test]
    fn a_bump_moved_on_a_bicubic_top_is_not_the_same_solid() {
        let (a, b) = (bumped(9), bumped(25));
        let (ma, mb) = (crate::measure(&a).unwrap(), crate::measure(&b).unwrap());
        assert_eq!((ma.faces, ma.edges, ma.vertices), (mb.faces, mb.edges, mb.vertices));
        assert!((ma.volume - 10240.225).abs() < 1e-6 && (mb.volume - 10240.225).abs() < 1e-6, "{} {}", ma.volume, mb.volume);
        assert!((ma.area - mb.area).abs() < 1e-9 * ma.area, "{} {}", ma.area, mb.area);
        let found = same_solid(&a, &b, 1e-6, work_for(&a, &b));
        assert!(matches!(found, SolidMatch::Differs(_)), "{found:?}");
        assert!(matches!(same_solid(&a, &a.clone(), 1e-6, work_for(&a, &a)), SolidMatch::Same(_)));
    }

    /// The height of [`run_of`]'s humps.
    const HUMP: f64 = 0.02;

    /// One edge from `a` to `b` (along x), a Bezier of degree 6 whose height off the straight line is
    /// `h (t (1 - t) (t - 1/2))^2 / m`, `m = 1/432` the greatest of that square (at
    /// `t = 1/2 ± 1/√12`): level with the line, and touching it, at its ends and its middle, and a hump
    /// `h` high between each two. An edge sampler that halves until a piece's middle is on its chord
    /// sees those three points alone. The square is `t²/4 - 3t³/2 + 13t⁴/4 - 3t⁵ + t⁶`, so the
    /// Bernstein heights are `Σ_k c_k C(i, k) / C(6, k)`: 0, 0, 1/60, -1/40, 1/60, 0, 0.
    fn run_of(a: Vec2, b: Vec2, h: f64) -> Seg2 {
        let y = [0.0, 0.0, 1.0 / 60.0, -1.0 / 40.0, 1.0 / 60.0, 0.0, 0.0].map(|c| 432.0 * h * c);
        let mut p = [b; 10];
        for (i, (q, y)) in p.iter_mut().zip(y).enumerate() {
            *q = Vec2::new(a.x + (b.x - a.x) * i as f64 / 6.0, a.y + y);
        }
        Seg2::Bezier { n: 6, p }
    }

    /// The loop of a 160 x 80 plate with a tab 0.3 wide and 1 long below its lower side at x = 25, the tab's
    /// end one edge with humps `h` high ([`run_of`]). No iso line at an eighth, three, five or seven eighths
    /// of the plate crosses the tab.
    fn tabbed(h: f64) -> Loop2 {
        let v = Vec2::new;
        let line = |a, b| Seg2::Line { a, b };
        Loop2 {
            segs: vec![
                line(v(0.0, 0.0), v(25.0, 0.0)),
                line(v(25.0, 0.0), v(25.0, -1.0)),
                run_of(v(25.0, -1.0), v(25.3, -1.0), h),
                line(v(25.3, -1.0), v(25.3, 0.0)),
                line(v(25.3, 0.0), v(160.0, 0.0)),
                line(v(160.0, 0.0), v(160.0, 80.0)),
                line(v(160.0, 80.0), v(0.0, 80.0)),
                line(v(0.0, 80.0), v(0.0, 0.0)),
            ],
        }
    }

    /// The plate as a sheet, with two holes: a round one and one 0.3 wide and 1 high whose upper side is
    /// one edge with humps `h` high.
    fn holed(h: f64) -> crate::Body {
        let v = Vec2::new;
        let line = |a, b| Seg2::Line { a, b };
        let slit = Loop2 {
            segs: vec![
                line(v(80.3, 41.0), v(80.3, 40.0)),
                line(v(80.3, 40.0), v(80.0, 40.0)),
                line(v(80.0, 40.0), v(80.0, 41.0)),
                run_of(v(80.0, 41.0), v(80.3, 41.0), h),
            ],
        };
        crate::patch_region(&Plane::XY, &Region2 { outer: tabbed(0.0), holes: vec![Loop2::circle(v(120.0, 40.0), 3.0), slit] }).unwrap()
    }

    fn plate(h: f64) -> crate::Body {
        crate::patch_region(&Plane::XY, &Region2 { outer: tabbed(h), holes: vec![] }).unwrap()
    }

    /// Neither way round is `a` the same as `b`, though each is the same as itself.
    fn told_apart(a: &crate::Body, b: &crate::Body) {
        for (x, y) in [(a, b), (b, a)] {
            let found = same_solid(x, y, 1e-6, work_for(x, y));
            assert!(!matches!(found, SolidMatch::Same(_)), "{found:?}");
            let itself = same_solid(x, &x.clone(), 1e-6, work_for(x, x));
            assert!(matches!(itself, SolidMatch::Same(_)), "{itself:?}");
        }
    }

    /// Decision 97, t2's second review of PF6091: an edge that leaves the other body's edge between two
    /// samples, the same edge holding it on both sides, is not the same edge. The humps (0.02 mm high,
    /// each 0.15 mm wide) are out of the plate or into it; 962e74a842 called both the same.
    #[test]
    fn an_excursion_of_a_rim_between_two_samples_is_not_the_same() {
        told_apart(&plate(0.0), &plate(-HUMP));
        told_apart(&plate(0.0), &plate(HUMP));
    }

    /// The same on a loop that is not the face's first: the third of three.
    #[test]
    fn an_excursion_of_a_holes_rim_is_not_the_same() {
        told_apart(&holed(0.0), &holed(HUMP));
        told_apart(&holed(0.0), &holed(-HUMP));
    }

    /// The same on a solid, where the tab's end is a wall.
    #[test]
    fn an_excursion_of_a_wall_is_not_the_same() {
        let solid = |h| crate::prism::extrude_planar_regions(&Plane::XY, &[Region2 { outer: tabbed(h), holes: vec![] }], 0.0, 5.0).unwrap();
        told_apart(&solid(0.0), &solid(HUMP));
        told_apart(&solid(0.0), &solid(-HUMP));
    }

    /// A body whose every face is written on another surface record, its exact NURBS image
    /// (`scx_bodyq::nurbs_twin`), is the same solid, proved by scx's certified gap of each face as
    /// trimmed from the other's surface (PF6250).
    #[test]
    fn a_body_on_other_surface_records_is_proved_the_same() {
        let region = Region2 { outer: Loop2::circle(Vec2::ZERO, 10.0), holes: vec![Loop2::circle(Vec2::new(3.0, 0.0), 2.0)] };
        let body = crate::prism::extrude_planar_regions(&Plane::XY, &[region], 0.0, 5.0).unwrap();
        let twin = crate::Body::of_brep(scx_bodyq::nurbs_twin(body.scx().unwrap(), &[]).unwrap().body);
        for (x, y) in [(&body, &twin), (&twin, &body)] {
            let found = same_solid(x, y, 1e-6, work_for(x, y));
            assert!(matches!(found, SolidMatch::Same(_)), "{found:?}");
        }
    }

    /// A piece of a ball whose face is a net drawn together to a point, as solidcore writes the ball of a
    /// rounded corner. Two of its arcs end at that point, where the net has no normal, and whether the faces
    /// turn there was left undecided, so the rebuild of a saved corner round was never taken as it was saved.
    /// The faces of either body continue the other's there. Its sides stand at 30 and 80 degrees, its
    /// floor at a fifth of the radius: off the net's knot lines.
    #[test]
    fn a_ball_s_net_continues_the_ball_at_the_point_it_is_drawn_together_to() {
        for r in [0.341, 5.0] {
            let piece = |r: f64| {
                let at = |deg: f64| Vec2::new(3.0 * r * deg.to_radians().det_cos(), 3.0 * r * deg.to_radians().det_sin());
                let sides = [(Vec2::ZERO, at(30.0)), (at(30.0), at(80.0)), (at(80.0), Vec2::ZERO)];
                let outer = Loop2 { segs: sides.map(|(a, b)| Seg2::Line { a, b }).to_vec() };
                let wedge = crate::extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], 0.2 * r, 2.0 * r).unwrap();
                crate::boolean(&crate::sphere(Vec3::ZERO, r).unwrap(), &wedge[0], crate::BoolOp::Intersect).unwrap().unwrap()
            };
            let twin = |b: &crate::Body| {
                let brep = b.scx().unwrap();
                let flat: Vec<FaceId> = brep.faces().filter(|f| matches!(f.surface(), Surface::Plane(_))).map(|f| f.id()).collect();
                assert_eq!((brep.faces().len(), flat.len()), (4, 3), "the ball and the wedge's three");
                crate::Body::of_brep(scx_bodyq::nurbs_twin(brep, &flat).unwrap().body)
            };
            let (body, net) = (piece(r), twin(&piece(r)));
            for (x, y) in [(&body, &net), (&net, &body)] {
                let (from, to) = (x.scx().unwrap(), y.scx().unwrap());
                let (spent, stop) = (Cell::new(0), scx_num::budget::Stop::new());
                let mut run = Run::new(work_for(x, y), &spent, &stop, 1e-6);
                let (from, to) =
                    (Side { brep: from, first: true, kinds: Default::default() }, Side { brep: to, first: false, kinds: Default::default() });
                let mut ends = 0;
                for edge in from.brep.edges() {
                    let EdgeShape::Curve { curve, interval } = edge.shape() else { continue };
                    for t in [interval.min(), interval.max()] {
                        let p = curve.point(t);
                        if p.distance(Point3::new(0.0, 0.0, r)) > 1e-9 {
                            continue;
                        }
                        let turn = super::turns_alike(&mut run, &from, edge.id(), t, p, Length::from_mm(1e-6), &to).map_err(|_| "stopped");
                        assert_eq!(turn, Ok(Some(true)), "r {r}, at {p:?}");
                        ends += 1;
                    }
                }
                assert_eq!(ends, 3, "the two arcs and the sides' own edge end at the point");
                let found = same_solid(x, y, 1e-6, work_for(x, y));
                assert!(matches!(found, SolidMatch::Same(_)), "{r}: {found:?}");
            }
            // A ball a little larger or smaller is another solid.
            told_apart(&body, &twin(&piece(r + 0.001)));
            told_apart(&twin(&piece(r - 0.001)), &body);
        }
    }

    /// The comparison's work is bounded as a whole: whatever it is given, it does no more (but for
    /// the charges of the query that ran out), and out of work it is undecided, never the same nor
    /// a difference it did not measure. The plates of the excursion tests, whose rims leave each
    /// other by degrees, end within a fraction of what they are given.
    #[test]
    fn the_whole_comparison_keeps_to_its_work() {
        let (a, b) = (holed(0.0), holed(HUMP));
        for (x, y) in [(&a, &b), (&b, &a), (&a, &a)] {
            let given = work_for(x, y);
            let (found, did) = same_solid_measured(x, y, 1e-6, given);
            assert!(did.work < given / 4, "{} of {given}: {found:?}", did.work);
            for part in [0, 1, did.work / 4, did.work / 2] {
                let (short, spent) = same_solid_measured(x, y, 1e-6, part);
                assert!(!matches!(short, SolidMatch::Same(_)), "{part} of {}: {short:?}", did.work);
                assert!(spent.work <= part + 4096, "given {part}, did {}", spent.work);
            }
        }
        let (short, _) = same_solid_measured(&a, &a, 1e-6, 1);
        assert!(matches!(short, SolidMatch::Unverified(_)), "{short:?}");
    }

    /// A 400 x 400 mm bicubic sheet 60 mm high in its middle. With `pace` other than 1 the control (i, j) weighs
    /// `pace^i`: the same surface at every point, run along u at another pace (`u -> pace u / (1 - u + pace u)`).
    fn paced(pace: f64) -> crate::Body {
        let mut net = Vec::new();
        let mut weights = Vec::new();
        let weigh = [1.0, pace, pace * pace, pace * pace * pace];
        for j in 0..4_i32 {
            for (i, w) in (0..4_i32).zip(weigh) {
                let high = if (1..3).contains(&i) && (1..3).contains(&j) { 320.0 / 3.0 } else { 0.0 };
                net.push(Vec3::new(400.0 * f64::from(i) / 3.0, 400.0 * f64::from(j) / 3.0, high));
                weights.push(w);
            }
        }
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        crate::tspline::nurbs_sheet(&NurbsSurface::new([3, 3], [knots.clone(), knots], &net, &weights).unwrap()).unwrap()
    }

    /// Two faces scx's certified gap cannot tell to lie together in a full try's work end the comparison at
    /// the third try, undecided: cut towards their rim they took all the work there is (0.67.0's chamfered
    /// plate, 12 s). One sheet run at two paces is such a pair: the points where the two have the same
    /// parameters are millimetres apart, so no net is the other's.
    ///
    /// Test change (D234): the pair was asked with a face's own work, which scx's certified gap ran out of. It now
    /// proves them the same, and they are: the weights 1, 2, 4, 8 along u only move the points along the surface
    /// (`s = u / (2 - u)`; worked out at 201 by 21 places they agree to 4e-13 mm).
    /// scx proves every such pair now (paces 1.5 to 12 tried), so no new one is left to take: this one is asked
    /// with less work a face, and with the usual work it is the same.
    #[test]
    fn two_faces_whose_gap_runs_out_three_times_end_undecided() {
        let (a, b) = (paced(1.0), paced(2.0));
        let little = 1 << 12;
        for (x, y) in [(&a, &b), (&b, &a)] {
            let given = work_for(x, y);
            let (found, did) = compared(x, y, 1e-6, given, little);
            let SolidMatch::Unverified(Finding::Undecided { what, at }) = &found else { panic!("{found:?}") };
            assert!(what.contains("whether two faces lie together"), "{found:?}");
            assert!(at.is_some(), "{found:?}");
            assert_eq!(did.ran_out, RAN_OUT);
            // Three full tries, and what the probes and the parts' other questions took.
            assert!(did.work > 3 * little && did.work < given / 4, "{} of {given}", did.work);
            // With the work a face has they are proved the same, as they are.
            let (found, did) = same_solid_measured(x, y, 1e-6, given);
            assert!(matches!(found, SolidMatch::Same(_)) && did.ran_out == 0, "{found:?} {did:?}");
        }
        // The same pace: one net, and nothing runs out.
        let (found, did) = same_solid_measured(&b, &paced(2.0), 1e-6, work_for(&b, &b));
        assert!(matches!(found, SolidMatch::Same(_)) && did.ran_out == 0, "{found:?} {did:?}");
    }

    /// The tries that ran out are counted for each two faces by themselves, each way: the third ends the
    /// comparison, and tries at other faces count for nothing.
    #[test]
    fn tries_that_run_out_are_counted_for_two_faces_alone() {
        let body = holed(0.0);
        let brep = body.scx().unwrap();
        let (spent, stop) = (Cell::new(0), scx_num::budget::Stop::new());
        let run = Run::new(1 << 22, &spent, &stop, 1e-6);
        let rim = BTreeMap::new();
        let sides = [true, false].map(|first| Side { brep, first, kinds: Default::default() });
        let face = brep.faces().next().unwrap();
        let [one, other] = sides.each_ref().map(|side| whole_part(side, face, &rim));
        let tee = tee(true);
        let mut to = tee.scx().unwrap().faces().map(|f| f.id());
        let (g, h) = (to.next().unwrap(), to.next().unwrap());
        for (part, face) in [(&one, g), (&one, g), (&one, h), (&one, h), (&other, g), (&other, g)] {
            assert!(run.again(part, face, None).is_ok());
        }
        assert!(matches!(run.again(&one, g, None), Err(Stopped::Unverified(_))));
        assert!(matches!(run.again(&other, g, None), Err(Stopped::Unverified(_))));
    }

    /// `body` with the image of face `f`'s use of edge `e` made by `to` from its line and interval, and
    /// `bound` mm recorded for it.
    fn with_trim(body: &Brep, f: FaceId, e: EdgeId, bound: f64, to: impl Fn(Line2, Extent1d) -> Curve2) -> Brep {
        let mut d = body.edit();
        let face = d.face_mut(f).unwrap();
        let u = face.loops.iter_mut().flat_map(|l| l.uses.iter_mut()).find(|u| u.edge == e).unwrap();
        let UseGeom::Pcurve { curve: Curve2::Line(l), interval } = &u.geom else { panic!("a line's image: {:?}", u.geom) };
        u.geom = UseGeom::Pcurve { curve: to(*l, *interval), interval: *interval };
        u.bound = Some(Arc::new(Recorded { acc: Accuracy::new(Length::from_mm(bound)).unwrap(), basis: Basis::Measured }));
        d.finish(&scx_brep::Document::with_resolution(body.resolution())).map_err(|e| format!("{e:?}")).unwrap().0
    }

    /// On which side of face `f`'s trims the segment from `a` to `b` (on the face's surface) is proved
    /// to lie, all of it, and where its points at these fractions of it do lie.
    fn segment_side(body: &Brep, f: FaceId, [a, b]: [Point3; 2], at: &[f64]) -> (Option<UvSide>, Vec<Option<UvSide>>) {
        let (spent, stop) = (Cell::new(0), scx_num::budget::Stop::new());
        let run = Run::new(1 << 22, &spent, &stop, 1e-6);
        let side = Side { brep: body, first: true, kinds: Default::default() };
        let face = body.face(f).unwrap();
        let length = a.distance(b);
        let curve = Curve::Line(Line::new(a, (b - a) * (1.0 / length)).unwrap());
        let over = Extent1d::new(0.0, length).unwrap();
        let within = run.reach(body, None);
        let image = image_on(&curve, face.surface(), over, body.resolution(), within).unwrap();
        let found = side_all_along(&run, &side, face, &image, &curve, over, within).map_err(|_| "stopped").unwrap();
        (found, at.iter().map(|t| face.contains_uv(image.point(over.evaluate(*t)))).collect())
    }

    /// An 8 x 4 plate slanted by the angle of a 3-4-5 triangle, so no box of a stretch along its edges
    /// lies clear of them; its face, the edge along its length from the origin, and the point `x` along
    /// that edge and `y` into the plate.
    fn slanted_plate() -> (Brep, FaceId, EdgeId, impl Fn(f64, f64) -> Point3) {
        let at = |x: f64, y: f64| Vec2::new(0.8 * x - 0.6 * y, 0.6 * x + 0.8 * y);
        let p = [at(0.0, 0.0), at(8.0, 0.0), at(8.0, 4.0), at(0.0, 4.0)];
        let segs = (0..4).map(|i| Seg2::Line { a: p[i], b: p[(i + 1) % 4] }).collect();
        let sheet = crate::patch_region(&Plane::XY, &Region2 { outer: Loop2 { segs }, holes: vec![] }).unwrap();
        let body = sheet.scx().unwrap().clone();
        let point = move |x: f64, y: f64| {
            let q = at(x, y);
            Point3::new(q.x, q.y, 0.0)
        };
        let f = body.faces().next().unwrap().id();
        let on = |p: Point3| p.distance(point(0.0, 0.0)) < 1e-9 || p.distance(point(8.0, 0.0)) < 1e-9;
        let e = body.edges().find(|e| on(e.start().point()) && on(e.end().point())).unwrap().id();
        (body, f, e, point)
    }

    /// Decision 97, t2's third review of PF6091: a use's trim may lie farther off its edge than the edge's
    /// own record. The edge records nothing (its reach is `z`); the trim bows `3 z` into the plate a
    /// quarter along it and is back before the middle, inside the `4 z` its use records. A segment
    /// `2 z` inside the edge is clear of the edge by more than its reach, and its middle is in the face,
    /// yet it crosses the trim twice: it is not proved on one side. e525b1a8ff proved it inside.
    #[test]
    fn a_trim_bowed_off_its_edge_is_not_passed_over() {
        let (body, f, e, point) = slanted_plate();
        let (spent, stop) = (Cell::new(0), scx_num::budget::Stop::new());
        let z = Run::new(0, &spent, &stop, 1e-6).reach(&body, None).mm();
        let bowed = with_trim(&body, f, e, 4.0 * z, |l, i| {
            let (a, h) = (i.min(), i.length() / 8.0);
            let quarter = if point(0.0, 0.0).distance(body.edge(e).unwrap().start().point()) < 1.0 { 2.0 } else { 6.0 };
            // Square to the edge, into the plate, by its 3-4-5 slant: the uv is the model's plane.
            let inward = Uv::new(-0.6, 0.8);
            assert_eq!(body.face(f).unwrap().contains_uv(l.point(i.mid()) + inward * 0.1), Some(UvSide::Inside));
            let at = [a, a + (quarter - 1.0) * h, a + quarter * h, a + (quarter + 1.0) * h, i.max()];
            let points = (0..5).map(|k| l.point(at[k]) + inward * if k == 2 { 3.0 * z } else { 0.0 }).map(|p| [p.x, p.y]).collect();
            let knots = [a].into_iter().chain(at).chain([i.max()]).collect();
            Curve2::Nurbs(Arc::new(NurbsCurve::<2>::new(KnotVector::new(1, knots).unwrap(), points, None).unwrap()))
        });
        let along = |y: f64| [point(0.5, y), point(7.5, y)];
        let quarter = (2.0 - 0.5) / 7.0;
        let (proved, points) = segment_side(&bowed, f, along(2.0 * z), &[0.0, quarter, 0.5, 1.0]);
        assert_eq!(points, [UvSide::Inside, UvSide::Outside, UvSide::Inside, UvSide::Inside].map(Some), "the segment crosses the trim twice");
        assert_eq!(proved, None, "not on one side");
        // Clear of the trim as well as of the edge, it is proved; so is the first segment beside the straight trim.
        assert_eq!(segment_side(&bowed, f, along(10.0 * z), &[]).0, Some(UvSide::Inside));
        assert_eq!(segment_side(&body, f, along(2.0 * z), &[]).0, Some(UvSide::Inside));
    }

    /// The same of a use with no curve edge: a cone's apex, its image drawn `30 z` short of the point.
    /// A ruling that stops `10 z` short of the apex passes that image, though no edge with a curve is
    /// within its reach: not proved on one side. One that stops `100 z` short of the apex is.
    #[test]
    fn a_collapsed_use_off_its_point_is_not_passed_over() {
        let profile = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(4.0, 0.0), Vec2::new(0.0, 3.0)]);
        let cone = crate::revolve(&Plane::XZ, &[Region2 { outer: profile, holes: vec![] }], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU).unwrap();
        let cone = cone.first().unwrap();
        let body = cone.scx().unwrap().clone();
        let (f, e) = body
            .faces()
            .filter(|f| matches!(f.surface(), scx_surface::Surface::Cone(_)))
            .flat_map(|f| f.uses().map(move |u| (f.id(), u.edge())))
            .find_map(|(f, e)| matches!(e.shape(), EdgeShape::Collapsed).then(|| (f, e.id())))
            .unwrap();
        let (spent, stop) = (Cell::new(0), scx_num::budget::Stop::new());
        let z = Run::new(0, &spent, &stop, 1e-6).reach(&body, None).mm();
        let apex = body.edge(e).unwrap().start().point();
        let surface = body.face(f).unwrap().surface().clone();
        let middle = body.face(f).unwrap().uv_extent().unwrap().mid();
        let short = with_trim(&body, f, e, 40.0 * z, |l, i| {
            // Toward the face's middle until the image is 30 z from the apex.
            let from = l.point(i.mid());
            let lift = |s: f64| surface.point(from + Uv::new(0.0, (middle.y - from.y) * s)).distance(apex);
            let (mut lo, mut hi) = (0.0, 1.0);
            for _ in 0..80 {
                let m = 0.5 * (lo + hi);
                if lift(m) > 30.0 * z { hi = m } else { lo = m }
            }
            Curve2::Line(Line2::new(l.origin() + Uv::new(0.0, (middle.y - from.y) * lo), l.direction()).unwrap())
        });
        // The ruling through the face's middle, opposite the seam.
        let foot = surface.point(middle);
        let down = (foot - apex) * (1.0 / foot.distance(apex));
        let ruling = |stop: f64| [foot, apex + down * (stop * z)];
        let (proved, points) = segment_side(&short, f, ruling(10.0), &[0.0, 0.5, 1.0]);
        assert_eq!(points, [UvSide::Inside, UvSide::Inside, UvSide::Outside].map(Some), "the ruling passes the apex's image");
        assert_eq!(proved, None, "not on one side");
        assert_eq!(segment_side(&short, f, ruling(100.0), &[]).0, Some(UvSide::Inside));
        assert_eq!(segment_side(&body, f, ruling(10.0), &[]).0, Some(UvSide::Inside));
    }

    /// The last query's charge counts too: a comparison that ends past the work it was given is
    /// undecided, though every query of it was answered. e525b1a8ff called it the same.
    #[test]
    fn a_comparison_that_ends_past_its_work_is_not_the_same() {
        let a = plate(0.0);
        let (found, did) = same_solid_measured(&a, &a.clone(), 1e-6, work_for(&a, &a));
        assert!(matches!(found, SolidMatch::Same(_)), "{found:?}");
        for short in [1, 2] {
            let (found, spent) = same_solid_measured(&a, &a.clone(), 1e-6, did.work - short);
            assert!(matches!(found, SolidMatch::Unverified(_)), "given {}, did {}: {found:?}", did.work - short, spent.work);
        }
        let (found, _) = same_solid_measured(&a, &a.clone(), 1e-6, did.work + 1);
        assert!(matches!(found, SolidMatch::Same(_)), "{found:?}");
    }

    /// The 8 x 4 plate from the origin, its lower side's image bowed into it by `h` over x = 0.49 .. 0.51
    /// (peak at 0.5), `bound` recorded for the use. The edge itself stays straight.
    fn bowed_plate(h: f64, bound: f64) -> (crate::Body, crate::Body) {
        let v = Vec2::new;
        let segs = vec![(v(0.0, 0.0), v(8.0, 0.0)), (v(8.0, 0.0), v(8.0, 4.0)), (v(8.0, 4.0), v(0.0, 4.0)), (v(0.0, 4.0), v(0.0, 0.0))];
        let outer = Loop2 { segs: segs.into_iter().map(|(a, b)| Seg2::Line { a, b }).collect() };
        let plain = crate::patch_region(&Plane::XY, &Region2 { outer, holes: vec![] }).unwrap();
        let body = plain.scx().unwrap().clone();
        let f = body.faces().next().unwrap().id();
        let e = body.edges().find(|e| e.start().point().y.abs() + e.end().point().y.abs() < 1e-9).unwrap().id();
        let surface = body.face(f).unwrap().surface().clone();
        let bowed = with_trim(&body, f, e, bound, |l, i| {
            // The image's parameter where the model's x is `x`: the edge is 8 long, whichever way it runs.
            let from = surface.point(l.point(i.min())).x;
            let to = surface.point(l.point(i.max())).x;
            let at = |x: f64| i.evaluate((x - from) / (to - from));
            let up = Uv::new(0.0, h);
            assert!((surface.point(l.point(at(0.5)) + up).y - h).abs() < 1e-12, "the plane's v is the model's y");
            let mut bow = [(at(0.49), 0.0), (at(0.5), 1.0), (at(0.51), 0.0)];
            bow.sort_by(|a, b| a.0.total_cmp(&b.0));
            let at: Vec<(f64, f64)> = [(i.min(), 0.0)].into_iter().chain(bow).chain([(i.max(), 0.0)]).collect();
            let points = at.iter().map(|(t, s)| l.point(*t) + up * *s).map(|p| [p.x, p.y]).collect();
            let knots = [i.min()].into_iter().chain(at.iter().map(|(t, _)| *t)).chain([i.max()]).collect();
            Curve2::Nurbs(Arc::new(NurbsCurve::<2>::new(KnotVector::new(1, knots).unwrap(), points, None).unwrap()))
        });
        (plain, crate::Body::of_brep(bowed))
    }

    /// Decision 97, t2's fourth review of PF6091 (1222sQ): the edges of two faces may be one while a trim
    /// leaves its own by more than it records. The bow, `20 z` high under a record of `z`, lies between
    /// the lines probed and moves the area by 2e-6 mm² alone: not the same, either way round, nor is the
    /// bowed plate proved the same as itself. fe51cb58b6 called them the same by their edges. A bow of
    /// `3 z` under a record of `4 z` is within what the plate says of itself: the same solid.
    #[test]
    fn a_trim_farther_off_its_edge_than_it_records_is_not_the_same() {
        let z = scx_num::units::Resolution::DEFAULT.zone().mm();
        let same = |x: &crate::Body, y: &crate::Body| same_solid(x, y, 1e-6, work_for(x, y));
        let (plain, bowed) = bowed_plate(20.0 * z, z);
        for (x, y) in [(&plain, &bowed), (&bowed, &plain), (&bowed, &bowed)] {
            let found = same(x, y);
            assert!(!matches!(found, SolidMatch::Same(_)), "{found:?}");
        }
        let (plain, sliver) = bowed_plate(3.0 * z, 4.0 * z);
        // Both trims moved, and apart: one into the plate and one out of it.
        let (_, other) = bowed_plate(-3.0 * z, 4.0 * z);
        for (x, y) in [(&plain, &sliver), (&sliver, &plain), (&sliver, &sliver), (&other, &sliver), (&sliver, &other)] {
            let found = same(x, y);
            assert!(matches!(found, SolidMatch::Same(_)), "{found:?}");
        }
    }

    /// Two edges are one within either's own record, whichever of the two bodies is asked first: the 8 x 4
    /// plate, whose edges record nothing (a reach of `z`), and one `3 z` longer whose edges and corners record
    /// `4 z`. Without that record they are not the same either way.
    #[test]
    fn an_edge_within_the_others_record_is_the_same_both_ways() {
        let z = scx_num::units::Resolution::DEFAULT.zone().mm();
        let v = Vec2::new;
        let plate = |long: f64| {
            let outer = Loop2::polygon(&[v(0.0, 0.0), v(long, 0.0), v(long, 4.0), v(0.0, 4.0)]);
            crate::patch_region(&Plane::XY, &Region2 { outer, holes: vec![] }).unwrap()
        };
        let (plain, longer) = (plate(8.0), plate(8.0 + 3.0 * z));
        let recorded = {
            let body = longer.scx().unwrap();
            let record = Some(Arc::new(Recorded { acc: Accuracy::new(Length::from_mm(4.0 * z)).unwrap(), basis: Basis::Measured }));
            let mut d = body.edit();
            for e in body.edges() {
                d.edge_mut(e.id()).unwrap().accuracy = record.clone();
                d.vertex_mut(e.start().id()).unwrap().accuracy = record.clone();
            }
            crate::Body::of_brep(d.finish(&scx_brep::Document::with_resolution(body.resolution())).map_err(|e| format!("{e:?}")).unwrap().0)
        };
        let same = |x: &crate::Body, y: &crate::Body| same_solid(x, y, 1e-6, work_for(x, y));
        for (x, y) in [(&plain, &recorded), (&recorded, &plain)] {
            let found = same(x, y);
            assert!(matches!(found, SolidMatch::Same(_)), "{found:?}");
        }
        for (x, y) in [(&plain, &longer), (&longer, &plain)] {
            let found = same(x, y);
            assert!(!matches!(found, SolidMatch::Same(_)), "{found:?}");
        }
    }

    /// A stretch of a circle round a cone's NURBS form is placed on the form by a straight line in its uv
    /// where scx has no closed form for it (one that ends between the form's knots): the line runs along
    /// the circle, and leaves its points by their pace alone, the square of the stretch, so a stretch 0.008
    /// long of a radius of 7 is within 1e-5 of it, proved. A line that is not so near says so when measured.
    #[test]
    fn a_short_stretch_round_a_nurbs_cone_has_an_image_proved_near_it() {
        let profile = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(9.0, 0.0), Vec2::new(5.0, 10.0), Vec2::new(0.0, 10.0)]);
        let cone = crate::revolve(&Plane::XZ, &[Region2 { outer: profile, holes: vec![] }], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU).unwrap();
        let body = scx_bodyq::nurbs_twin(cone.first().unwrap().scx().unwrap(), &[]).unwrap().body;
        let (spent, stop) = (Cell::new(0), scx_num::budget::Stop::new());
        let run = Run::new(1 << 22, &spent, &stop, 1e-6);
        // The wall is the one face not flat along the axis; half way up it the radius is 7.
        let wall = body.faces().find(|f| f.surface_box().is_some_and(|b| b.size().z > 5.0)).unwrap();
        assert!(matches!(wall.surface(), Surface::Nurbs(_)));
        let height = wall.surface_box().unwrap().mid().z;
        let axis = Frame::new(Point3::new(0.0, 0.0, height), V3::new(0.0, 0.0, 1.0), V3::new(1.0, 0.0, 0.0)).unwrap();
        let circle = Curve::Circle(scx_curve::Circle::new(axis, Length::from_mm(7.0), scx_num::frame::Sense::Forward).unwrap());
        let within = Length::from_mm(1e-5);
        let line = |from: f64, to: f64, within: Length| {
            let over = Extent1d::new(from, to).unwrap();
            let image = stretch_image(&run, &circle, wall.surface(), over, body.resolution(), within)?;
            let gap = pcurve_edge_gap(wall.surface(), &image, &circle, &over, Aim::Against(within.mm()), &mut run.piece_budget(), run.stop).unwrap();
            Some(gap.exceeds(within.mm()) == Some(false))
        };
        assert_eq!(line(0.7, 0.7 + 0.008 / 7.0, within), Some(true));
        assert_ne!(line(0.3, 1.0, within), Some(true), "a line far off the circle is no image of it");
    }

    /// One net written another way is within its control points of itself, wherever the two are compared, and
    /// one that is not is measured: a rational biquadratic sheet (weights 1 to 2), its parameters swapped
    /// and one of them run backwards from another start, one control lifted by `lift` and all the weights
    /// doubled. The bound is `lift` to rounding, and no less than the surfaces' distance at any parameter;
    /// on other knots, or with one weight off by a tenth, it is none or covers what that moves.
    #[test]
    fn a_net_written_another_way_is_within_its_control_points_of_itself() {
        let (ku, kv) = ([0.0, 0.0, 0.0, 0.25, 1.0, 1.0, 1.0], [2.0, 2.0, 2.0, 3.0, 3.0, 3.0]);
        let net = |i: usize, j: usize| [i as f64 * 3.0, j as f64 * 2.0, (i * j) as f64];
        let weight = |i: usize, j: usize| 1.0 + (i + 2 * j) as f64 / 8.0;
        let nurbs = |ku: &[f64], kv: &[f64], n: [usize; 2], at: &dyn Fn(usize, usize) -> ([f64; 3], f64)| {
            let all: Vec<_> = (0..n[0]).flat_map(|i| (0..n[1]).map(move |j| (i, j))).map(|(i, j)| at(i, j)).collect();
            let grid = |v: Vec<[f64; 3]>| scx_nurbs_surface::Net::new(n[0], n[1], v).unwrap();
            let weights = scx_nurbs_surface::Net::new(n[0], n[1], all.iter().map(|a| a.1).collect()).unwrap();
            let k = |k: &[f64]| KnotVector::new(2, k.to_vec()).unwrap();
            Surface::Nurbs(Arc::new(
                scx_nurbs_surface::NurbsSurface::new(k(ku), k(kv), grid(all.iter().map(|a| a.0).collect()), Some(weights)).unwrap(),
            ))
        };
        let first = nurbs(&ku, &kv, [4, 3], &|i, j| (net(i, j), weight(i, j)));
        // Its u is the first's v, its v the first's u backwards: `-u`.
        let back = [-1.0, -1.0, -1.0, -0.25, 0.0, 0.0, 0.0];
        let second = |lift: f64, uneven: f64| {
            nurbs(&kv, &back, [3, 4], &|i, j| {
                let (p, w) = (net(3 - j, i), weight(3 - j, i));
                let one = (i, j) == (1, 2);
                ([p[0], p[1], p[2] + if one { lift } else { 0.0 }], 2.0 * w * if one { 1.0 + uneven } else { 1.0 })
            })
        };
        let (spent, stop) = (Cell::new(0), scx_num::budget::Stop::new());
        let run = Run::new(1 << 22, &spent, &stop, 1e-6);
        // scx's bound counts every rounding of the weighted nets, a few 1e-12 here.
        let want = Length::from_mm(1e-10);
        for (lift, uneven, asked) in [(0.0, 0.0, 1e-10), (0.001, 0.0, 0.001), (0.0, 0.1, 1.0), (0.002, 0.01, 1.0)] {
            let other = second(lift, uneven);
            let bound = twin_nets(&run, &first, &other, Length::from_mm(asked)).unwrap();
            assert_eq!(twin_nets(&run, &first, &other, want).is_some(), lift + uneven == 0.0);
            let mut most = 0.0_f64;
            for (i, j) in (0..=16).flat_map(|i| (0..=16).map(move |j| (f64::from(i) / 16.0, f64::from(j) / 16.0))) {
                most = most.max(first.point(Point2::new(i, 2.0 + j)).distance(other.point(Point2::new(2.0 + j, -i))));
            }
            assert!(most <= bound + 1e-14, "{lift} {uneven}: {most} past {bound}");
            assert!(if uneven == 0.0 { bound <= asked } else { most > 1e-4 }, "{lift} {uneven}: {bound}");
        }
        // A knot apart in its last digit is the same net but for what that digit moves.
        let digit = nurbs(&kv, &[-1.0, -1.0, -1.0, -0.25_f64.next_up(), 0.0, 0.0, 0.0], [3, 4], &|i, j| (net(3 - j, i), weight(3 - j, i)));
        assert!(twin_nets(&run, &first, &digit, want).unwrap() < want.mm());
        let elsewhere = nurbs(&kv, &[-1.0, -1.0, -1.0, -0.26, 0.0, 0.0, 0.0], [3, 4], &|i, j| (net(3 - j, i), weight(3 - j, i)));
        assert_eq!(twin_nets(&run, &first, &elsewhere, want), None);
    }

    /// A ring: a circle of radius 2, 5 from the axis, turned about it by `turn` from the
    /// direction `from`.
    fn ring(from: [f64; 2], turn: f64) -> crate::Body {
        let plane = Plane { origin: Vec3::ZERO, x: Vec3::new(from[0], from[1], 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
        let circle = Region2 { outer: Loop2::circle(Vec2::new(5.0, 0.0), 2.0), holes: vec![] };
        crate::revolve(&plane, &[circle], Vec2::ZERO, Vec2::Y, turn).unwrap().remove(0)
    }

    /// All of `face` as one part, as [`certify`](super::certify) asks it first.
    fn whole_part<'a>(side: &'a Side<'a>, face: scx_brep::Face<'a>, rim: &'a BTreeMap<EdgeId, i32>) -> Part<'a> {
        let (cell, space) = (face.uv_enclosure().unwrap(), face.surface_box().unwrap());
        let (surface, reach) = (face.surface().clone(), Length::from_mm(1e-5));
        Part { from: side, face, surface, turned: false, lift: 0.0, cell, whole: true, space, rim, reach, trims: 4, brief: false }
    }

    /// A surface of one body on two NURBS records of the other, each of one half of it: a point of
    /// the whole its normals are compared at is off one of the two, whose nearest point there is its end.
    /// Compared there, the half was left out and the face never proved covered (the round about a boss of a
    /// saved offset plate).
    #[test]
    fn a_ring_is_the_ring_of_two_halves_on_nurbs_records() {
        let whole = ring([1.0, 0.0], std::f64::consts::TAU);
        let halves = [[0.0, 1.0], [0.0, -1.0]]
            .map(|h| crate::Body::of_brep(scx_bodyq::nurbs_twin(ring(h, std::f64::consts::PI).scx().unwrap(), &[]).unwrap().body));
        let two = crate::boolean(&halves[0], &halves[1], crate::BoolOp::Union).unwrap().unwrap();
        let nets = two.scx().unwrap().faces().filter(|f| matches!(f.surface(), Surface::Nurbs(_))).count();
        assert!(nets >= 2, "{nets}");
        for (x, y) in [(&whole, &two), (&two, &whole)] {
            let found = same_solid(x, y, 1e-6, work_for(x, y));
            assert!(matches!(found, SolidMatch::Same(_)), "{found:?}");
        }
        // Both halves count for the whole face at once, without cutting it down to each.
        let (whole_brep, two_brep) = (whole.scx().unwrap(), two.scx().unwrap());
        let (spent, stop) = (Cell::new(0), scx_num::budget::Stop::new());
        let run = Run::new(1 << 22, &spent, &stop, 1e-6);
        let (side, rim) = (Side { brep: whole_brep, first: true, kinds: Default::default() }, BTreeMap::new());
        let to = Side { brep: two_brep, first: false, kinds: Default::default() };
        for face in whole_brep.faces() {
            let part = whole_part(&side, face, &rim);
            let at = inside(&run, &part).map_err(|_| "stopped").unwrap();
            assert!(at.is_some());
            let cover = cover_of(&run, &part, at, &to).map_err(|_| "stopped").unwrap();
            assert_eq!((cover.faces.len(), cover.off.len()), (nets, 0));
        }
        // One half alone, or the ring of a thicker circle, is not.
        let thick = {
            let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::new(0.0, 0.0, 1.0) };
            let circle = Region2 { outer: Loop2::circle(Vec2::new(5.0, 0.0), 2.001), holes: vec![] };
            crate::revolve(&plane, &[circle], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU).unwrap().remove(0)
        };
        for other in [&halves[0], &thick] {
            let found = same_solid(other, &two, 1e-6, work_for(other, &two));
            assert!(matches!(found, SolidMatch::Differs(_)), "{found:?}");
        }
    }

    /// A flat sheet at z = 0.
    fn flat_sheet(outer: Loop2, holes: Vec<Loop2>) -> crate::Body {
        crate::patch_region(&Plane::XY, &Region2 { outer, holes }).unwrap()
    }

    /// A sheet on two NURBS records, the smaller with a round hole about the middle of its box, or a notch cut in
    /// past it: the whole's inside point is off that record, so the two are compared at a point of the
    /// smaller, and that is one inside its trims, where the middle of its box is not. The two cover the whole.
    #[test]
    fn a_half_is_compared_at_a_point_inside_its_trims() {
        let outline = |p: &[(f64, f64)]| Loop2::polygon(&p.iter().map(|(x, y)| Vec2::new(*x, *y)).collect::<Vec<_>>());
        let notch = [(20.0, 0.0), (20.0, 4.0), (13.0, 4.0), (13.0, 6.0), (20.0, 6.0), (20.0, 10.0)];
        let plain = [(20.0, 0.0), (20.0, 10.0)];
        let round = || vec![Loop2::circle(Vec2::new(15.0, 5.0), 1.0)];
        for (right_side, holes) in [(&plain[..], round()), (&notch[..], vec![])] {
            let from = |x: f64| outline(&[&[(x, 0.0)][..], right_side, &[(x, 10.0)][..]].concat());
            let whole = flat_sheet(from(-4.0), holes.clone());
            let (left, right) = (flat_sheet(outline(&[(-4.0, 0.0), (10.0, 0.0), (10.0, 10.0), (-4.0, 10.0)]), vec![]), flat_sheet(from(10.0), holes));
            let sewn = crate::stitch(&[&left, &right], 0.0).unwrap();
            let two = crate::Body::of_brep(scx_bodyq::nurbs_twin(sewn.scx().unwrap(), &[]).unwrap().body);
            assert_eq!(two.face_count(), 2);
            let (whole_brep, two_brep) = (whole.scx().unwrap(), two.scx().unwrap());
            let (spent, stop) = (Cell::new(0), scx_num::budget::Stop::new());
            let mut run = Run::new(1 << 22, &spent, &stop, 1e-6);
            let (side, rim) = (Side { brep: whole_brep, first: true, kinds: Default::default() }, BTreeMap::new());
            let to = Side { brep: two_brep, first: false, kinds: Default::default() };
            let half = two_brep.faces().find(|f| f.bounding_box().unwrap().min().x > 5.0).unwrap();
            assert_eq!(half.contains_uv(half.uv_extent().unwrap().mid()), Some(UvSide::Outside), "the middle of its box");
            assert_eq!(half.contains_uv(witness(&run, &to, half).unwrap()), Some(UvSide::Inside));
            let part = whole_part(&side, whole_brep.faces().next().unwrap(), &rim);
            let at = inside(&run, &part).map_err(|_| "stopped").unwrap();
            assert!(at.unwrap().1.x < 8.0 + 1e-9, "the inside point is off the half: {at:?}");
            let cover = cover_of(&run, &part, at, &to).map_err(|_| "stopped").unwrap();
            assert_eq!((cover.faces.len(), cover.off.len()), (2, 0));
            // The other way round is not decided: the whole's lower edge runs on past the end of a half's record.
            assert!(certify(&mut run, &side, &to).is_ok(), "the whole is covered by the two");
        }
    }

    /// The faces that hold a face's middle are asked alone first, and are enough only where they cover it all: a
    /// square's middle is on a disc of radius 3, with the rest of the square round it. The disc alone never covers
    /// the square; the disc and the rest do where they share the circle, and do not where the rest begins at 3.5.
    #[test]
    fn the_faces_that_hold_a_middle_are_enough_only_where_they_cover_it_all() {
        let square = || Loop2::polygon(&[(-10.0, -10.0), (10.0, -10.0), (10.0, 10.0), (-10.0, 10.0)].map(|(x, y)| Vec2::new(x, y)));
        let circle = |r: f64| Loop2::circle(Vec2::ZERO, r);
        let (whole, disc) = (flat_sheet(square(), vec![]), flat_sheet(circle(3.0), vec![]));
        let split = crate::stitch(&[&disc, &flat_sheet(square(), vec![circle(3.0)])], 0.0).unwrap();
        let (between, rest) = (flat_sheet(circle(3.5), vec![circle(3.0)]), flat_sheet(square(), vec![circle(3.5)]));
        let ringed = crate::stitch(&[&disc, &between, &rest], 0.0).unwrap();
        assert_eq!([split.face_count(), ringed.face_count()], [2, 3]);
        for (other, gap) in [(&split, false), (&ringed, true)] {
            let (from, to) = (whole.scx().unwrap(), other.scx().unwrap());
            let (spent, stop) = (Cell::new(0), scx_num::budget::Stop::new());
            let mut run = Run::new(1 << 22, &spent, &stop, 1e-6);
            let (side, to) =
                (Side { brep: from, first: true, kinds: Default::default() }, Side { brep: to, first: false, kinds: Default::default() });
            let face = from.faces().next().unwrap();
            let mut rim = BTreeMap::new();
            add_uses(&mut rim, face, 1);
            let part = whole_part(&side, face, &rim);
            let at = inside(&run, &part).map_err(|_| "stopped").unwrap();
            let p = at.unwrap().1;
            assert!(p.distance(Point3::ORIGIN) < 3.0, "{p:?} is on the disc");
            let mut cover = cover_of(&run, &part, at, &to).map_err(|_| "stopped").unwrap();
            assert_eq!(cover.faces.len(), other.face_count());
            if gap {
                // The ring between the two is not there to cover anything.
                let ring = to.brep.faces().find(|f| (3.2..5.0).contains(&f.bounding_box().unwrap().max().x)).unwrap().id();
                cover.faces.remove(&ring).unwrap();
                cover.rim = BTreeMap::new();
                for (&f, &sign) in &cover.faces {
                    add_uses(&mut cover.rim, to.brep.face(f).unwrap(), sign);
                }
                cover.rim.retain(|_, n| *n != 0);
            }
            let few = holding(&run, &cover, p, part.reach, &to).map_err(|_| "stopped").unwrap().unwrap();
            assert_eq!(few.faces.len(), 1, "the disc");
            assert!(covered(&mut run, &part, Some(p), &few, &to).is_err(), "the disc alone");
            assert_eq!(covered(&mut run, &part, Some(p), &cover, &to).is_ok(), !gap);
        }
        for (x, y) in [(&whole, &split), (&split, &whole)] {
            let found = same_solid(x, y, 1e-6, work_for(x, y));
            assert!(matches!(found, SolidMatch::Same(_)), "{found:?}");
        }
        // The whole comparison, of a disc 5 high and the same with the ring from 3 to 3.5 taken out of it.
        let solid = |regions: &[Region2]| crate::prism::extrude_planar_regions(&Plane::XY, regions, 0.0, 5.0).unwrap();
        let full = solid(&[Region2 { outer: circle(10.0), holes: vec![] }]);
        let apart = solid(&[Region2 { outer: circle(3.0), holes: vec![] }, Region2 { outer: circle(10.0), holes: vec![circle(3.5)] }]);
        for (x, y) in [(&full, &apart), (&apart, &full)] {
            let found = same_solid(x, y, 1e-6, work_for(x, y));
            assert!(matches!(found, SolidMatch::Differs(_)), "{found:?}");
        }
    }

    /// A part is clear of a box within its own box where pieces of it are: a ring of the hole through it,
    /// whose centre is 3 from the ring. It is never clear of its own points, nor of a point 0.5 off it by more
    /// than that, wherever on it.
    #[test]
    fn a_ring_is_clear_of_its_hole_and_never_of_itself() {
        let body = ring([1.0, 0.0], std::f64::consts::TAU);
        let body = body.scx().unwrap();
        let (spent, stop) = (Cell::new(0), scx_num::budget::Stop::new());
        let run = Run::new(1 << 22, &spent, &stop, 1e-6);
        let (side, rim) = (Side { brep: body, first: true, kinds: Default::default() }, BTreeMap::new());
        for face in body.faces() {
            let part = whole_part(&side, face, &rim);
            let cell = part.cell;
            let at = |p: Point3| scx_num::extent3d::Extent3d::from_point(p).unwrap();
            assert!(clear_of_part(&run, &part, &at(Point3::ORIGIN), 1.0, false));
            for (i, j) in (0..=20).flat_map(|i| (0..=20).map(move |j| (f64::from(i) / 20.0, f64::from(j) / 20.0))) {
                let uv = Point2::new(cell.x_interval().evaluate(i), cell.y_interval().evaluate(j));
                let p = part.surface.point(uv);
                assert!(!clear_of_part(&run, &part, &at(p), 0.0, false), "{uv:?}");
                let n = part.surface.normal(uv, [super::Approach::Above; 2]).unwrap().as_vec();
                assert!(!clear_of_part(&run, &part, &at(p + n * 0.5), 0.5 + 1e-9, false), "{uv:?}");
            }
        }
    }

    /// The same 8 x 4 plate as one bilinear net whose corner at (8, 0) is a square of its uv, u 0.6 .. 1 and
    /// v 0 .. 0.4, all at that corner but for its middle, which stands `h` into the plate. The images of the
    /// lower and the right side end at the square's two far corners, both exactly on the vertex; the
    /// straight joint between them (from (0.6, 0) to (1, 0.4)) passes the middle, `h` from it.
    fn jointed_plate(h: f64) -> crate::Body {
        let (us, vs) = ([0.0, 0.6, 0.8, 1.0], [0.0, 0.2, 0.4, 1.0]);
        let corner = Vec3::new(8.0, 0.0, 0.0);
        let mut net = Vec::new();
        for (j, v) in vs.iter().enumerate() {
            for (i, u) in us.iter().enumerate() {
                net.push(match (i, j) {
                    (0, _) => Vec3::new(0.0, 4.0 * v, 0.0),
                    (_, 3) => Vec3::new(8.0 * u, 4.0, 0.0),
                    (2, 1) => corner + Vec3::new(-h, h, 0.0) * std::f64::consts::FRAC_1_SQRT_2,
                    _ => corner,
                });
            }
        }
        let knots = |k: [f64; 4]| [k[0]].into_iter().chain(k).chain([k[3]]).collect::<Vec<_>>();
        let surface = NurbsSurface::new([1, 1], [knots(us), knots(vs)], &net, &[1.0; 16]).unwrap();
        let net = crate::tspline::nurbs_sheet(&surface).unwrap();
        let net = net.scx().unwrap().faces().next().unwrap().surface().clone();
        let (plain, _) = bowed_plate(0.0, 1e-5);
        let body = plain.scx().unwrap();
        let mut d = body.edit();
        let f = body.faces().next().unwrap().id();
        let ends: BTreeMap<EdgeId, (Extent1d, [Point3; 2])> = body
            .edges()
            .filter_map(|e| match e.shape() {
                EdgeShape::Curve { interval, .. } => Some((e.id(), (*interval, [e.start().point(), e.end().point()]))),
                EdgeShape::Collapsed => None,
            })
            .collect();
        let face = d.face_mut(f).unwrap();
        face.surface = net;
        for u in face.loops.iter_mut().flat_map(|l| l.uses.iter_mut()) {
            let (over, at) = ends[&u.edge];
            let right = at.iter().all(|p| p.x > 7.0);
            let uv = at.map(|p| {
                let u = if p.x < 1.0 {
                    0.0
                } else if right || p.y > 1.0 {
                    1.0
                } else {
                    0.6
                };
                let v = if p.y > 1.0 {
                    1.0
                } else if right {
                    0.4
                } else {
                    0.0
                };
                [u, v]
            });
            let knots = KnotVector::new(1, vec![over.min(), over.min(), over.max(), over.max()]).unwrap();
            u.geom = UseGeom::Pcurve { curve: Curve2::Nurbs(Arc::new(NurbsCurve::<2>::new(knots, uv.to_vec(), None).unwrap())), interval: over };
            u.bound = None;
        }
        let made = d.finish(&scx_brep::Document::with_resolution(body.resolution())).map_err(|e| format!("{e:?}")).unwrap();
        crate::Body::of_brep(made.0)
    }

    /// The same of the piece of the boundary between two uses: every use lies on its edge and both ends of
    /// the joint on the vertex, yet it strays `20 z` between them. No record allows that, so what the face
    /// covers there is not known: not proved the same even as itself (its surface being the same record,
    /// nothing else is in the way; fe51cb58b6 called it the same), nor as the plain plate. Straying `2 z`,
    /// within what the two ends may be off the vertex, it is the same as itself.
    #[test]
    fn a_joint_farther_off_than_its_ends_is_not_the_same() {
        let z = scx_num::units::Resolution::DEFAULT.zone().mm();
        let same = |x: &crate::Body, y: &crate::Body| same_solid(x, y, 1e-6, work_for(x, y));
        let near = jointed_plate(2.0 * z);
        let found = same(&near, &near.clone());
        assert!(matches!(found, SolidMatch::Same(_)), "{found:?}");
        let (plain, _) = bowed_plate(0.0, z);
        let far = jointed_plate(20.0 * z);
        for (x, y) in [(&far, &far.clone()), (&plain, &far), (&far, &plain)] {
            let found = same(x, y);
            assert!(!matches!(found, SolidMatch::Same(_)), "{found:?}");
        }
    }

    /// A T of 10 x 10 sheets sewn along the x axis, the floor's halves at z = 0 and the rib up from them; `two`,
    /// as 0.67.0 kept it: the half at +y on an edge of its own, lying on the other two's between the same
    /// two vertices.
    fn tee(two: bool) -> crate::Body {
        let square = |plane: &Plane, y0: f64, y1: f64| {
            let p = [(0.0, y0), (10.0, y0), (10.0, y1), (0.0, y1)].map(|(x, y)| Vec2::new(x, y));
            let segs = (0..4).map(|i| Seg2::Line { a: p[i], b: p[(i + 1) % 4] }).collect();
            crate::patch_region(plane, &Region2 { outer: Loop2 { segs }, holes: vec![] }).unwrap()
        };
        let upright = Plane { origin: Vec3::ZERO, x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
        let (left, right, rib) = (square(&Plane::XY, -10.0, 0.0), square(&Plane::XY, 0.0, 10.0), square(&upright, 0.0, 10.0));
        let sewn = crate::stitch(&[&left, &right, &rib], 0.0).unwrap();
        if !two {
            return sewn;
        }
        let body = sewn.scx().unwrap();
        let line = body.edges().find(|e| e.fins().count() == 3).unwrap();
        let right = body.faces().find(|f| f.bounding_box().unwrap().max().y > 5.0).unwrap().id();
        let mut d = body.edit();
        let own = d.add_edge(scx_brep::EdgeGeom::new(line.shape().clone(), [line.start().id(), line.end().id()])).unwrap();
        let mut face = d.remove_face(right).unwrap();
        for u in face.loops.iter_mut().flat_map(|l| l.uses.iter_mut()).filter(|u| u.edge == line.id()) {
            u.edge = own;
        }
        d.add_face(face).unwrap();
        let made = d.finish(&scx_brep::Document::with_resolution(body.resolution())).map_err(|e| format!("{e:?}")).unwrap().0;
        crate::Body::of_brep(made)
    }

    // The tests that hold a body against itself are of the proof, not of its record.
    fn same_solid(a: &crate::Body, b: &crate::Body, floor: f64, work: u64) -> SolidMatch {
        compared(a, b, floor, work, FACE_WORK).0
    }

    /// [`super::same_solid_measured`] without its look at the two records first.
    fn same_solid_measured(a: &crate::Body, b: &crate::Body, floor: f64, work: u64) -> (SolidMatch, super::Coverage) {
        compared(a, b, floor, work, FACE_WORK)
    }

    /// A round wall, `outer` turned about z, in one face, and in `pieces` faces side by side: the same solid.
    fn walls(outer: Seg2, pieces: u32) -> [crate::Body; 2] {
        let v = Vec2::new;
        let line = |a, b| Seg2::Line { a, b };
        let around = vec![line(v(3.0, 0.0), v(8.0, 0.0)), outer, line(v(8.0, 2.0), v(4.0, 2.0)), line(v(4.0, 2.0), v(3.0, 0.0))];
        let section = Region2 { outer: Loop2 { segs: around }, holes: vec![] };
        let share = std::f64::consts::TAU / f64::from(pieces);
        let turned = |from: f64, turn: f64| {
            let x = Vec3::new(from.det_cos(), from.det_sin(), 0.0);
            let plane = Plane { origin: Vec3::ZERO, x, y: Vec3::new(0.0, 0.0, 1.0) };
            nets(&crate::revolve(&plane, std::slice::from_ref(&section), Vec2::ZERO, Vec2::Y, turn).unwrap().remove(0))
        };
        let whole = turned(0.0, std::f64::consts::TAU);
        let cut = (1..pieces)
            .fold(turned(0.0, share), |made, i| crate::boolean(&made, &turned(share * f64::from(i), share), crate::BoolOp::Union).unwrap().unwrap());
        assert!(cut.face_count() > whole.face_count());
        [whole, cut]
    }

    /// A cone's wall in one face, its circles running on over the seam, and in two halves whose circles end there. Past
    /// the end of a half the surface of its record ends too.
    #[test]
    fn a_wall_in_one_face_is_the_wall_in_two_halves() {
        let [whole, two] = walls(Seg2::Line { a: Vec2::new(8.0, 0.0), b: Vec2::new(8.0, 2.0) }, 2);
        for (x, y) in [(&whole, &two), (&two, &whole)] {
            let given = work_for(x, y);
            let (found, did) = super::same_solid_measured(x, y, 1e-6, given);
            assert!(matches!(found, SolidMatch::Same(_)), "{found:?}");
            assert!(did.work < given / 8, "{} of {given}", did.work);
        }
    }

    /// A LIMIT, not the right answer: a bulged wall (no plane, cylinder, cone, sphere or torus) in one face and in two or
    /// three side by side is the same solid, and the right answer is `Same`. The comparison cannot prove it yet, as it
    /// cuts a face at its middle and not where the other body's faces meet. A change that proves it moves the case to the
    /// test above. What has to hold until then: it is never told apart, and it gives up with work left.
    #[test]
    fn a_bulged_wall_in_pieces_cannot_be_proved_the_same_yet() {
        let bulged = Seg2::Conic { a: Vec2::new(8.0, 0.0), apex: Vec2::new(9.0, 0.7), b: Vec2::new(8.0, 2.0), w: 0.6 };
        for pieces in [2, 3] {
            let [whole, cut] = walls(bulged, pieces);
            for (x, y) in [(&whole, &cut), (&cut, &whole)] {
                let given = work_for(x, y);
                let (found, did) = super::same_solid_measured(x, y, 1e-6, given);
                assert!(!matches!(found, SolidMatch::Differs(_)), "{pieces}: {found:?}");
                assert!(!matches!(found, SolidMatch::Same(_)), "{pieces}: proved now, which is right: move it to the test above");
                assert!(did.work < given / 2, "{pieces}: {} of {given}", did.work);
            }
        }
    }

    /// The same body with every surface and curve a net.
    fn nets(b: &crate::Body) -> crate::Body {
        crate::Body::of_brep(scx_bodyq::nurbs_twin(b.scx().unwrap(), &[]).unwrap().body)
    }

    /// A square of 10 in two faces side by side and in one, its lower side running on past the corner between the two.
    /// There that side leaves the line by `deep` mm over `wide` mm, into the square or out of it, from the corner on or
    /// about it: so far off the other body is its deepest point, `wide` being over twice `deep`. No rule about corners
    /// passes over more than twice the reach.
    #[test]
    fn a_notch_at_a_corner_of_the_other_body_is_never_passed_over() {
        let v = Vec2::new;
        let sheet = |pts: &[Vec2]| flat_sheet(Loop2::polygon(pts), vec![]);
        let half = |x: f64| sheet(&[v(x, 0.0), v(x + 5.0, 0.0), v(x + 5.0, 10.0), v(x, 10.0)]);
        let two = crate::stitch(&[&half(0.0), &half(5.0)], 0.0).unwrap();
        assert_eq!(two.face_count(), 2);
        let one = |notch: &[Vec2]| {
            let mut pts = vec![v(0.0, 0.0)];
            pts.extend(notch);
            pts.extend([v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0)]);
            sheet(&pts)
        };
        let plain = one(&[]);
        let reach = scx_num::units::coincident(plain.scx().unwrap().resolution(), Accuracy::ZERO, Accuracy::ZERO).mm();
        let compare = |x: &crate::Body, y: &crate::Body| [(x, y), (y, x)].map(|(x, y)| same_solid(x, y, 1e-6, work_for(x, y)));
        for (x, y) in [(plain.clone(), two.clone()), (nets(&plain), nets(&two)), (nets(&plain), two.clone()), (plain.clone(), nets(&two))] {
            for found in compare(&x, &y) {
                assert!(matches!(found, SolidMatch::Same(_)), "{found:?}");
            }
        }
        for deep in [2.05 * reach, 3.0 * reach, 1e-4] {
            for wide in [2.5 * deep, 1e-3] {
                for from in [5.0, 5.0 - 0.5 * wide, 5.0 + 0.5 * reach] {
                    for deep in [deep, -deep] {
                        let other = one(&[v(from, 0.0), v(from, deep), v(from + wide, deep), v(from + wide, 0.0)]);
                        for (x, y) in [(other.clone(), two.clone()), (nets(&other), nets(&two))] {
                            for found in compare(&x, &y) {
                                assert!(!matches!(found, SolidMatch::Same(_)), "{deep} by {wide} from {from}: {found:?}");
                            }
                        }
                    }
                }
            }
        }
    }

    /// Stretches left past an end of a rim are measured together over the whole comparison: what one face passed counts
    /// for the next, and the same stretch asked twice counts once.
    #[test]
    fn stretches_past_an_end_are_measured_together_over_all_faces() {
        let (spent, stop) = (Cell::new(0), scx_num::budget::Stop::new());
        let mut run = Run::new(1 << 22, &spent, &stop, 1e-6);
        let reach = Length::from_mm(1e-5);
        let lot = |from: f64, to: f64| {
            let space = scx_num::extent3d::Extent3d::spanning(Point3::new(from, 0.0, 0.0), Point3::new(to, 0.0, 0.0)).unwrap();
            Lot { space, widest: reach, least: reach }
        };
        assert!(run.left_past_an_end(lot(1.0e-5, 1.6e-5)));
        run.unsided.clear();
        assert!(run.left_past_an_end(lot(1.0e-5, 1.6e-5)));
        run.unsided.clear();
        assert!(!run.left_past_an_end(lot(1.6e-5, 2.1e-5)));
        assert!(run.left_past_an_end(lot(1.0, 1.0 + 0.9e-5)));
    }

    /// Past a corner, or past the cut of a face looked at in parts, a stretch passes just inside twice the reach and not
    /// just outside it, however short; and at one place no more of them than the reach is long.
    #[test]
    fn a_stretch_past_a_cut_passes_just_inside_twice_the_reach_and_not_outside() {
        let (spent, stop) = (Cell::new(0), scx_num::budget::Stop::new());
        let mut run = Run::new(1 << 22, &spent, &stop, 1e-6);
        let (reach, long) = (Length::from_mm(1e-5), 1e-6);
        let mut passes = |x: f64, off: f64| {
            let space = scx_num::extent3d::Extent3d::spanning(Point3::new(x, off, 0.0), Point3::new(x + long, off, 0.0)).unwrap();
            run.passed_past_an_end(off, long, space, reach)
        };
        assert!(passes(0.0, 1.89e-5));
        assert!(!passes(1.0, 1.91e-5));
        assert!(!passes(2.0, 2.01e-5));
        let at_one_place = (0..20_i32).filter(|i| passes(3.0 + long * f64::from(*i), 1.5e-5)).count();
        assert!((9..=10).contains(&at_one_place), "{at_one_place}");
    }

    /// A plate with one small face of each kind, one of them moved by `off` mm: a pocket's floor, a hole's wall, a
    /// chamfer round a hole, a round of a straight edge, a round about a hole, and the spline side of a small boss.
    fn small_faces(moved: &str, off: f64) -> crate::Body {
        let by = |name: &str| if name == moved { off } else { 0.0 };
        let v = Vec2::new;
        let solid = |outer: Loop2, from: f64, to: f64| crate::extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], from, to).unwrap().remove(0);
        let join = |a: &crate::Body, b: &crate::Body, op: crate::BoolOp| crate::boolean(a, b, op).unwrap().unwrap();
        let mut plate = solid(Loop2::polygon(&[v(0.0, 0.0), v(40.0, 0.0), v(40.0, 30.0), v(0.0, 30.0)]), 0.0, 8.0);
        let pocket = solid(Loop2::polygon(&[v(5.0, 5.0), v(6.0, 5.0), v(6.0, 6.0), v(5.0, 6.0)]), 7.0 - by("plane"), 9.0);
        let bores = [(15.0, 0.75 + by("cylinder")), (22.0, 1.0), (29.0, 1.0)].map(|(x, r)| solid(Loop2::circle(v(x, 8.0), r), -1.0, 9.0));
        for tool in std::iter::once(&pocket).chain(&bores) {
            plate = join(&plate, tool, crate::BoolOp::Cut);
        }
        // The middle of its spline side stands 0.75 out, half of what its control points do and a quarter more.
        let up = 1.0 + by("spline") * 4.0 / 3.0;
        let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
        let side = Seg2::Cubic { p0: v(12.0, 20.0), p1: v(11.5, 20.0 + up), p2: v(10.5, 20.0 + up), p3: v(10.0, 20.0) };
        let segs = vec![line(v(10.0, 18.0), v(12.0, 18.0)), line(v(12.0, 18.0), v(12.0, 20.0)), side, line(v(10.0, 20.0), v(10.0, 18.0))];
        plate = join(&plate, &solid(Loop2 { segs }, 7.0, 9.5), crate::BoolOp::Union);
        plate = crate::chamfer(&plate, &[Vec3::new(23.0, 8.0, 8.0)], 0.5 + by("cone")).unwrap();
        // The middle of a round of a right angle moves by its radius's change times the root of two, less one.
        let round = |of: &str| 0.5 + by(of) / (std::f64::consts::SQRT_2 - 1.0);
        plate = crate::fillet(&plate, &[Vec3::new(0.0, 0.0, 4.0)], round("round")).unwrap();
        crate::fillet(&plate, &[Vec3::new(30.0, 8.0, 8.0)], round("ring round")).unwrap()
    }

    const SMALL: [&str; 6] = ["plane", "cylinder", "cone", "spline", "round", "ring round"];

    /// What an open asks of a design the same build saved: one look at each record, no geometry.
    #[test]
    fn a_body_read_back_is_the_same_for_a_look_at_its_records() {
        let body = small_faces("", 0.0);
        let read_back = crate::native::decode_native_body(&crate::native::encode_native_body(&body).unwrap()).unwrap();
        let (found, did) = super::same_solid_measured(&body, &read_back, 1e-6, work_for(&body, &read_back));
        assert!(matches!(found, SolidMatch::Same(_)), "{found:?}");
        assert!(did.probes == 0 && did.work < 4096, "{} units", did.work);
    }

    /// The same faces on another kernel's records are proved the same well within the work there is, and one of them,
    /// however small and whatever its kind, that is a tenth of a micron elsewhere is found, on either kind of record.
    #[test]
    fn a_small_face_a_tenth_of_a_micron_away_is_found_on_any_record() {
        let body = small_faces("", 0.0);
        let other = nets(&body);
        for (x, y) in [(&body, &other), (&other, &body)] {
            let given = work_for(x, y);
            let (found, did) = super::same_solid_measured(x, y, 1e-6, given);
            assert!(matches!(found, SolidMatch::Same(_)), "{found:?}");
            assert!(did.work < given / 4, "{} of {given}", did.work);
        }
        for kind in SMALL {
            for off in [1e-4, -1e-4] {
                let moved = small_faces(kind, off);
                for (x, y) in [(&body, &moved), (&moved, &body), (&other, &moved), (&moved, &other), (&body, &nets(&moved))] {
                    let found = super::same_solid(x, y, 1e-6, work_for(x, y));
                    assert!(matches!(found, SolidMatch::Differs(_)), "{kind} {off}: {found:?}");
                }
            }
        }
    }

    /// A body and its copy are one record; a body with one thing moved in the record is not, however little:
    /// a vertex's place, an edge's use, a hole.
    #[test]
    fn a_body_is_one_record_with_its_copy_alone() {
        let body = plate(0.0);
        let one = |a: &crate::Body, b: &crate::Body| one_record(a.scx().unwrap(), b.scx().unwrap());
        let read_back = crate::native::decode_native_body(&crate::native::encode_native_body(&body).unwrap()).unwrap();
        assert!(one(&body, &body.clone()) && one(&body, &read_back));
        assert!(matches!(super::same_solid(&body, &read_back, 1e-6, work_for(&body, &read_back)), SolidMatch::Same(c) if c.probes == 0));
        let twin = crate::Body::of_brep(scx_bodyq::nurbs_twin(body.scx().unwrap(), &[]).unwrap().body);
        for other in [plate(1e-9), holed(0.0), twin] {
            assert!(!one(&body, &other) && !one(&other, &body));
        }
    }

    /// A volume is a difference only past what the records allow: a disc 5 mm high against one higher by
    /// `up` encloses π 10² `up` more. Each area is 2π 10² + 2π 10 5 = 942.48 mm², so the slack is
    /// 2 (942.48 + 942.48) = 3769.9 times the reach: at the coincidence of 1e-5 mm the bodies are made at,
    /// 0.0377 mm³, which 1.2e-4 mm of height holds.
    #[test]
    fn volumes_are_apart_only_past_what_the_records_allow() {
        let disc = |high: f64| {
            let region = Region2 { outer: Loop2::circle(Vec2::ZERO, 10.0), holes: vec![] };
            crate::prism::extrude_planar_regions(&Plane::XY, &[region], 0.0, high).unwrap()
        };
        let (spent, stop) = (Cell::new(0), scx_num::budget::Stop::new());
        let run = Run::new(1 << 20, &spent, &stop, 1e-6);
        let base = disc(5.0);
        for (up, apart) in [(0.0, false), (1e-5, false), (1e-4, false), (1.5e-4, true), (1.0, true)] {
            let other = disc(5.0 + up);
            for (x, y) in [(&base, &other), (&other, &base)] {
                let found = sizes_apart(&run, x, y, x.scx().unwrap(), y.scx().unwrap());
                assert_eq!(found.is_some(), apart, "{up}: {found:?}");
            }
        }
    }

    /// Flat sheets 10 wide and 10, or a little more, long at z = 0. Of 100 mm² a hundred-thousandth, 1e-3, and
    /// the rims' share, under 4e-4, may differ: 1e-4 does not tell them apart, 0.01 and 1 do, whichever is asked first.
    #[test]
    fn areas_are_apart_only_past_what_the_records_allow() {
        let sheet = |long: f64| {
            let corners = [Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(10.0, long), Vec2::new(0.0, long)];
            crate::patch_region(&Plane::XY, &Region2 { outer: Loop2::polygon(&corners), holes: vec![] }).unwrap()
        };
        let (spent, stop) = (Cell::new(0), scx_num::budget::Stop::new());
        let run = Run::new(1 << 20, &spent, &stop, 1e-6);
        let base = sheet(10.0);
        for (up, apart) in [(0.0, false), (1e-5, false), (1e-3, true), (0.1, true)] {
            let other = sheet(10.0 + up);
            for (x, y) in [(&base, &other), (&other, &base)] {
                let found = sizes_apart(&run, x, y, x.scx().unwrap(), y.scx().unwrap());
                assert_eq!(matches!(found, Some(Finding::Area { .. })), apart, "{up}: {found:?}");
                assert_eq!(found.is_some(), apart, "{up}: {found:?}");
            }
        }
    }

    /// Decision 97 (APP-22, scx PF6623): 0.67.0 kept two edges on the line where a T's three sheets meet, one
    /// with two of them and one with the third, 11 in all; scx keeps one, 10 in all. They are the same
    /// sheets, both ways round.
    #[test]
    fn a_tee_with_two_edges_on_its_line_is_the_tee_with_one() {
        let (one, two) = (tee(false), tee(true));
        assert_eq!([one.edge_count(), two.edge_count()], [10, 11]);
        for (x, y) in [(&one, &two), (&two, &one), (&two, &two)] {
            let found = same_solid(x, y, 1e-6, work_for(x, y));
            assert!(matches!(found, SolidMatch::Same(_)), "{found:?}");
        }
    }

    /// Two edges of the covering faces' rim are one the union goes on across only when they run within the
    /// reach of each other with their insides on opposite sides: the long sides, at y = 2 and 2.001, of a
    /// slot through a 10 x 4 plate, asked within 0.002 and within 0.0005; and with one's inside turned.
    #[test]
    fn a_rim_is_carried_on_only_by_one_as_near_facing_it() {
        let round = |p: [(f64, f64); 4]| Loop2 {
            segs: (0..4).map(|i| Seg2::Line { a: Vec2::new(p[i].0, p[i].1), b: Vec2::new(p[(i + 1) % 4].0, p[(i + 1) % 4].1) }).collect(),
        };
        let region = Region2 {
            outer: round([(0.0, 0.0), (10.0, 0.0), (10.0, 4.0), (0.0, 4.0)]),
            holes: vec![round([(3.0, 2.0), (3.0, 2.001), (7.0, 2.001), (7.0, 2.0)])],
        };
        let plate = crate::patch_region(&Plane::XY, &region).unwrap();
        let body = plate.scx().unwrap();
        let (spent, stop) = (Cell::new(0), scx_num::budget::Stop::new());
        let run = Run::new(1 << 22, &spent, &stop, 1e-6);
        let side = Side { brep: body, first: false, kinds: Default::default() };
        let face = body.faces().next().unwrap();
        let mut cover =
            Cover { faces: BTreeMap::from([(face.id(), 1)]), rim: BTreeMap::new(), against: BTreeSet::new(), off: Vec::new(), ran_out: false };
        add_uses(&mut cover.rim, face, 1);
        let at = |y: f64| body.edges().find(|e| [e.start(), e.end()].iter().all(|v| (v.point().y - y).abs() < 1e-9)).unwrap();
        let (low, high) = (at(2.0), at(2.001));
        let EdgeShape::Curve { curve, interval } = low.shape() else { panic!("a line") };
        let uses = cover.rim[&low.id()];
        let asked = |cover: &Cover, reach: f64| {
            carried_on(&run, cover, &side, low.id(), uses, curve, *interval, Length::from_mm(reach)).map_err(|_| "stopped").unwrap()
        };
        assert!(matches!(asked(&cover, 0.002), Lap::Whole));
        assert!(matches!(asked(&cover, 0.0005), Lap::No));
        let turned = -cover.rim[&high.id()];
        cover.rim.insert(high.id(), turned);
        assert!(matches!(asked(&cover, 0.002), Lap::No));
    }

    /// The plate of [`a_rim_that_comes_back_is_not_carried_on_by_its_middle`].
    fn slit_plate() -> crate::Body {
        let v = Vec2::new;
        let line = |a, b| Seg2::Line { a, b };
        let (start, end) = (v(3.0, 2.001), v(6.2, 2.0015));
        let mut p = [end; 10];
        p[0] = start;
        p[1] = v(8.6, 2.00125);
        let hole = Loop2 {
            segs: vec![
                line(v(3.0, 2.0), start),
                Seg2::Bezier { n: 2, p },
                line(end, v(6.2, 3.0)),
                line(v(6.2, 3.0), v(7.5, 3.0)),
                line(v(7.5, 3.0), v(7.5, 2.0)),
                line(v(7.5, 2.0), v(3.0, 2.0)),
            ],
        };
        flat_sheet(Loop2::polygon(&[v(0.0, 0.0), v(10.0, 0.0), v(10.0, 4.0), v(0.0, 4.0)]), vec![hole])
    }

    /// An edge that turns and comes back beside itself is carried on across another only where their insides
    /// are on opposite sides. In a 10 x 4 plate a slit runs from x = 3 between the straight edge at y = 2 and one
    /// Bezier edge, x = 3 + 8 (1.4 t - t²), y = 2.001 + 0.0005 t: out to x = 6.92 at t = 0.7, facing the straight
    /// one, and back to x = 6.2, where the plate between its two runs is a tongue and the hole is on its other
    /// side. All of it is within 0.0015 of the straight edge and its middle, at t = 0.5, faces that: so asked
    /// at the middle alone, the run back passed too.
    #[test]
    fn a_rim_that_comes_back_is_not_carried_on_by_its_middle() {
        let plate = slit_plate();
        let body = plate.scx().unwrap();
        let (spent, stop) = (Cell::new(0), scx_num::budget::Stop::new());
        let run = Run::new(1 << 22, &spent, &stop, 1e-6);
        let side = Side { brep: body, first: false, kinds: Default::default() };
        let face = body.faces().next().unwrap();
        let mut cover =
            Cover { faces: BTreeMap::from([(face.id(), 1)]), rim: BTreeMap::new(), against: BTreeSet::new(), off: Vec::new(), ran_out: false };
        add_uses(&mut cover.rim, face, 1);
        let between = |a: Vec2, b: Vec2| {
            let at = |q: Point3, p: Vec2| q.distance(Point3::new(p.x, p.y, 0.0)) < 1e-9;
            let ends = |e: &scx_brep::Edge<'_>| (e.start().point(), e.end().point());
            body.edges().find(|e| matches!(ends(e), (s, t) if at(s, a) && at(t, b) || at(s, b) && at(t, a))).unwrap()
        };
        let v = Vec2::new;
        let (back, straight) = (between(v(3.0, 2.001), v(6.2, 2.0015)), between(v(7.5, 2.0), v(3.0, 2.0)));
        let (EdgeShape::Curve { curve, interval }, EdgeShape::Curve { curve: along, interval: whole }) = (back.shape(), straight.shape()) else {
            panic!("two curves")
        };
        let reach = Length::from_mm(0.002);
        let gap = curve_curve_gap(curve, interval, along, whole, Aim::Against(reach.mm()), &mut run.piece_budget(), run.stop);
        assert!(near_all_along(gap, reach).is_ok_and(|near| near), "all of it is near the straight edge");
        // Of the edge as it runs from x = 3, whichever way its parameter goes.
        let backwards = curve.point(interval.min()).x > 5.0;
        let asked = |from: f64, to: f64| {
            let [a, b] = [from, to].map(|t| interval.evaluate(if backwards { 1.0 - t } else { t }));
            let over = Extent1d::new(a.min(b), a.max(b)).unwrap();
            carried_on(&run, &cover, &side, back.id(), cover.rim[&back.id()], curve, over, reach).map_err(|_| "stopped").unwrap()
        };
        assert!(matches!(asked(0.0, 1.0), Lap::Middle), "not all of it, though its middle is");
        assert!(matches!(asked(0.0, 0.5), Lap::Whole), "the run out");
        assert!(matches!(asked(0.75, 1.0), Lap::No), "the run back");
    }

    /// The slit's edge that turns and comes back ([`slit_plate`]) against the straight side of another plate, y = 2 to 4,
    /// whichever of the two is the face to cover: all of the one is within 0.002 of the other and at the middle
    /// their insides are on one side, but not where the edge comes back, from x = 6.92 to 6.2, away from the
    /// middle. So the whole is not passed by its middle, asked for the first time or with what is known of the whole edges,
    /// and the run back leaves the face not proved covered. A straight edge along that side passes both ways.
    #[test]
    fn a_rim_that_comes_back_is_not_along_the_faces_rim_by_its_middle() {
        let v = Vec2::new;
        let rect = |a: f64, b: f64, y: f64| flat_sheet(Loop2::polygon(&[v(a, y), v(b, y), v(b, 4.0), v(a, 4.0)]), vec![]);
        let reach = Length::from_mm(0.002);
        // The edge of the sheet from `a` to `b`.
        let edge = |b: &Brep, ends: [Vec2; 2]| {
            let at = |q: Point3, p: Vec2| q.distance(Point3::new(p.x, p.y, 0.0)) < 1e-9;
            let [p, q] = ends;
            b.edges()
                .find(|e| {
                    let (s, t) = (e.start().point(), e.end().point());
                    at(s, p) && at(t, q) || at(s, q) && at(t, p)
                })
                .unwrap()
                .id()
        };
        let (slit, back) = (slit_plate(), [v(3.0, 2.001), v(6.2, 2.0015)]);
        let (long, long_side) = (rect(0.0, 10.0, 2.0), [v(0.0, 2.0), v(10.0, 2.0)]);
        let (short, short_side) = (rect(3.0, 6.9, 2.0), [v(3.0, 2.0), v(6.9, 2.0)]);
        let (close, close_side) = (rect(3.0, 6.9, 2.001), [v(3.0, 2.001), v(6.9, 2.001)]);
        // The face to cover and its edge, the sheet over it and its edge, and whether that edge runs one way.
        let cases = [
            ((&long, long_side), (&slit, back), false),
            ((&slit, back), (&short, short_side), false),
            ((&long, long_side), (&close, close_side), true),
            ((&close, close_side), (&short, short_side), true),
        ];
        for (case, ((of, f), (over, e), one_way)) in cases.into_iter().enumerate() {
            let (a, b) = (of.scx().unwrap(), over.scx().unwrap());
            let (f, e) = (edge(a, f), edge(b, e));
            for primed in [false, true] {
                let (spent, stop) = (Cell::new(0), scx_num::budget::Stop::new());
                let mut run = Run::new(1 << 22, &spent, &stop, reach.mm());
                let from = Side { brep: a, first: true, kinds: Default::default() };
                let to = Side { brep: b, first: false, kinds: Default::default() };
                let (face, theirs) = (a.faces().next().unwrap(), b.faces().next().unwrap());
                let mut all = BTreeMap::new();
                add_uses(&mut all, face, 1);
                // The one edge alone: the slit's straight side is beside it too.
                let rim = BTreeMap::from([(f, all[&f])]);
                let part = Part { reach, ..whole_part(&from, face, &rim) };
                let mut cover = Cover {
                    faces: BTreeMap::from([(theirs.id(), 1)]),
                    rim: BTreeMap::new(),
                    against: BTreeSet::new(),
                    off: Vec::new(),
                    ran_out: false,
                };
                add_uses(&mut cover.rim, theirs, 1);
                if primed {
                    assert!(run.near_whole(&to, e, &from, f, reach).is_ok_and(|near| near), "{case}: all of it is near");
                    assert_eq!(run.runs_along(&to, e, reach), [f], "{case}: and known to be");
                }
                let asked = rim_not_through(&mut run, &part, &cover, &to, e, cover.rim[&e]);
                assert_eq!(asked.is_ok(), one_way, "{case}, primed {primed}");
                assert!(!matches!(asked, Err(super::Stopped::Differs(_))), "{case}: undecided, no difference");
                // The two whole edges themselves: at the middle they run as their uses say, and not all along.
                let (EdgeShape::Curve { curve, interval }, EdgeShape::Curve { curve: fc, interval: fi }) =
                    (b.edge(e).unwrap().shape(), a.edge(f).unwrap().shape())
                else {
                    panic!("two curves")
                };
                let way = if rim[&f].signum() == cover.rim[&e].signum() { Alignment::Same } else { Alignment::Opposite };
                let told = runs_one_way(&run, ((false, e), curve, *interval), ((true, f), fc, *fi), way, reach);
                assert_eq!(matches!(told, Ok(Some(true))), one_way, "{case}: the whole of the two");
            }
        }
    }

    /// A sheet below y = 2 + r/2 whose top runs in a wave of 32 spans, 16 r long, against the straight bottom of one above y = 2:
    /// x = 3 + (j + t) r/2, y = 2 + r (1/2 + t (1 - t) (1 - 2 t)), r the reach. All of the wave is within r of the straight
    /// rim, inside the face above, and the two insides are on opposite sides. Where two spans join the wave
    /// runs at 63.4 degrees to the rim, neither along it nor against, and each such join is the middle of a
    /// stretch halved, down to one span, which is 5/6 r long: by the length of each piece alone all passed without a
    /// side (review 1234U). The wave as one spline edge, and as 32 edges, each short from the start.
    #[test]
    fn a_long_run_without_a_side_never_passes_in_short_pieces() {
        let v = Vec2::new;
        let r = 0.002;
        let reach = Length::from_mm(r);
        let line = |a, b| Seg2::Line { a, b };
        let above = flat_sheet(Loop2::polygon(&[v(0.0, 2.0), v(10.0, 2.0), v(10.0, 4.0), v(0.0, 4.0)]), vec![]);
        // The wave's control points, by thirds of a span: at a join y is 1/2, then 5/6 and 1/6.
        let wave: Vec<Vec2> = (0..=96_u32)
            .map(|i| {
                let y = [0.5, 5.0 / 6.0, 1.0 / 6.0][i as usize % 3];
                v(3.0 + f64::from(i) * r / 6.0, 2.0 + r * y)
            })
            .collect();
        let (first, last) = (wave[0], wave[96]);
        let sides = [line(v(3.0, 0.0), v(last.x, 0.0)), line(v(last.x, 0.0), last)];
        let back = |top: Vec<Seg2>| {
            let segs = sides.iter().cloned().chain(top).chain([line(first, v(3.0, 0.0))]).collect();
            flat_sheet(Loop2 { segs }, vec![])
        };
        let many =
            back((0..32).rev().map(|j| Seg2::Cubic { p0: wave[3 * j + 3], p1: wave[3 * j + 2], p2: wave[3 * j + 1], p3: wave[3 * j] }).collect());
        // The one straight top edge with the wave for its curve and its image: the joins' own points left out, twice in the knots.
        let straight = back(vec![line(last, first)]);
        let body = straight.scx().unwrap();
        let top = |e: &scx_brep::Edge<'_>| [e.start(), e.end()].iter().all(|v| v.point().y > 1.9);
        let (e, over, backwards) = {
            let e = body.edges().find(top).unwrap();
            let EdgeShape::Curve { interval, .. } = e.shape() else { panic!("a curve") };
            (e.id(), *interval, e.start().point().x > e.end().point().x)
        };
        let mut poles: Vec<Vec2> = wave.iter().enumerate().filter(|(i, _)| i % 3 != 0 || *i == 0 || *i == 96).map(|(_, p)| *p).collect();
        if backwards {
            poles.reverse();
        }
        let mut knots = vec![over.min(); 4];
        knots.extend((1..32).flat_map(|j| [over.evaluate(f64::from(j) / 32.0); 2]));
        knots.extend([over.max(); 4]);
        let knots = KnotVector::new(3, knots).unwrap();
        let face = body.faces().next().unwrap();
        let on_plane = |p: &Vec2| {
            let foot = face.surface().invert(
                Point3::new(p.x, p.y, 0.0),
                None,
                None,
                &mut scx_num::budget::Budget::new(1 << 20),
                &scx_num::budget::Stop::new(),
            );
            let at = foot.unwrap().into_foot().at;
            [at.x, at.y]
        };
        let image = NurbsCurve::<2>::new(knots.clone(), poles.iter().map(on_plane).collect(), None).unwrap();
        let mut d = body.edit();
        d.edge_mut(e).unwrap().shape = EdgeShape::Curve {
            curve: Curve::Nurbs(Arc::new(NurbsCurve::<3>::new(knots, poles.iter().map(|p| [p.x, p.y, 0.0]).collect(), None).unwrap())),
            interval: over,
        };
        let u = d.face_mut(face.id()).unwrap().loops.iter_mut().flat_map(|l| l.uses.iter_mut()).find(|u| u.edge == e).unwrap();
        u.geom = UseGeom::Pcurve { curve: Curve2::Nurbs(Arc::new(image)), interval: over };
        let one = d.finish(&scx_brep::Document::with_resolution(body.resolution())).map_err(|e| format!("{e:?}")).unwrap().0;
        let (a, many) = (above.scx().unwrap(), many.scx().unwrap());
        assert_eq!([one.edges().filter(top).count(), many.edges().filter(top).count()], [1, 32]);
        let f = a.edges().find(|e| [e.start(), e.end()].iter().all(|v| v.point().y < 2.5)).unwrap().id();
        for (b, what) in [(&one, "one edge"), (many, "32 edges")] {
            for primed in [false, true] {
                let (spent, stop) = (Cell::new(0), scx_num::budget::Stop::new());
                let mut run = Run::new(1 << 22, &spent, &stop, r);
                let from = Side { brep: a, first: true, kinds: Default::default() };
                let to = Side { brep: b, first: false, kinds: Default::default() };
                let (face, theirs) = (a.faces().next().unwrap(), b.faces().next().unwrap());
                let mut all = BTreeMap::new();
                add_uses(&mut all, face, 1);
                let rim = BTreeMap::from([(f, all[&f])]);
                let part = Part { reach, ..whole_part(&from, face, &rim) };
                let mut cover = Cover {
                    faces: BTreeMap::from([(theirs.id(), 1)]),
                    rim: BTreeMap::new(),
                    against: BTreeSet::new(),
                    off: Vec::new(),
                    ran_out: false,
                };
                add_uses(&mut cover.rim, theirs, 1);
                let mut held = true;
                for e in b.edges().filter(top) {
                    let EdgeShape::Curve { curve, interval } = e.shape() else { panic!("a curve") };
                    let t = interval.evaluate(if curve.point(interval.min()).x < curve.point(interval.max()).x { 0.25 } else { 0.75 });
                    let y = curve.point(t).y;
                    assert!((2.0..2.0 + r).contains(&y), "{what}: on the wave");
                    if primed {
                        assert!(run.near_whole(&to, e.id(), &from, f, reach).is_ok_and(|near| near), "{what}: all of it is near");
                    }
                    let asked = rim_not_through(&mut run, &part, &cover, &to, e.id(), cover.rim[&e.id()]);
                    assert!(!matches!(asked, Err(super::Stopped::Differs(_))), "{what}: undecided, no difference");
                    held &= asked.is_ok();
                }
                assert!(!held, "{what}, primed {primed}");
            }
        }
    }

    /// Stretches left without a side pass while all that lie together are no longer than the least of their reaches, and
    /// the answer is the same in whatever order they come. A loose one lends its reach to no chain of finer ones
    /// (review 1235U: eight of 0.2 in a row, the first of reach 2, the others of 1: 1.6 in all); it does join
    /// lots that lie within its own reach. Those of two corners apart from each other are counted apart.
    #[test]
    fn stretches_without_a_side_are_measured_together_in_any_order() {
        // Whether all pass, each from `x` to `x + 0.2` with its reach, in this order.
        let pass = |left: &[(f64, f64)]| {
            let (spent, stop) = (Cell::new(0), scx_num::budget::Stop::new());
            let mut run = Run::new(1 << 22, &spent, &stop, 1e-6);
            left.iter().fold(true, |all, &(x, reach)| {
                let space = scx_num::extent3d::Extent3d::from_bounds(x, 0.0, 0.0, x + 0.2, 0.0, 0.0).unwrap();
                let reach = Length::from_mm(reach);
                run.left_unsided(Lot { space, widest: reach, least: reach }) && all
            })
        };
        let row = |n: u32, first: f64| (0..n).map(|i| (f64::from(i) * 0.2, if i == 0 { first } else { 1.0 })).collect::<Vec<_>>();
        let turned = |mut left: Vec<(f64, f64)>| {
            left.reverse();
            left
        };
        assert!(!pass(&row(8, 2.0)) && !pass(&turned(row(8, 2.0))), "a loose one and seven finer, 1.6 in all");
        assert!(!pass(&row(8, 1.0)) && !pass(&turned(row(8, 1.0))), "eight of one reach");
        assert!(pass(&row(4, 2.0)) && pass(&turned(row(4, 2.0))), "0.8 in all");
        // Three in every order: the middle one joins the other two, or does not.
        let every = |[a, b, c]: [(f64, f64); 3]| [[a, b, c], [a, c, b], [b, a, c], [b, c, a], [c, a, b], [c, b, a]].map(|left| pass(&left));
        assert_eq!(every([(0.0, 2.0), (1.1, 1.0), (2.6, 1.0)]), [false; 6], "joined by the loose one's reach, 2.8 in all");
        assert_eq!(every([(0.0, 1.0), (0.4, 2.0), (0.7, 1.0)]), [true; 6], "joined, 0.9 in all");
        assert_eq!(every([(0.0, 1.0), (0.4, 1.0), (0.9, 1.0)]), [false; 6], "joined, 1.1 in all");
        assert_eq!(every([(0.0, 1.0), (1.3, 1.0), (2.6, 1.0)]), [true; 6], "three corners, each apart from the next");
    }

    /// The corner of a plate, above y = 2 and right of x = 3, whose two sides have the records `r` and 2 `r` (the bottom the
    /// finer, or else the side), under a sheet whose rim cuts across the corner at 45 degrees in four edges 0.3 `r` long
    /// one after the other, all within `r` of both sides and with its inside against both of theirs. Asks these of
    /// the four, one after the other, along both sides or the looser alone, for the first time or with the whole edges
    /// known: whether all pass, and the least reach the stretches left without a side are held to.
    fn across_a_corner(r: f64, asked: std::ops::Range<usize>, bottom_finer: bool, both: bool, primed: bool) -> (bool, f64) {
        let v = Vec2::new;
        let plate = flat_sheet(Loop2::polygon(&[v(3.0, 2.0), v(10.0, 2.0), v(10.0, 4.0), v(3.0, 4.0)]), vec![]);
        let step = 0.3 * r * FRAC_1_SQRT_2;
        let across = |i: u32| v(3.0 + 0.05 * r + f64::from(i) * step, 2.0 + 0.05 * r + f64::from(4 - i) * step);
        let mut around = vec![v(1.0, across(0).y), v(1.0, 1.0), v(across(4).x, 1.0)];
        around.extend((0..=4).rev().map(across));
        let sheet = flat_sheet(Loop2::polygon(&around), vec![]);
        let (plain, b) = (plate.scx().unwrap(), sheet.scx().unwrap());
        let ends = |e: &scx_brep::Edge<'_>| [e.start().point(), e.end().point()];
        let bottom = plain.edges().find(|e| ends(e).iter().all(|p| p.y < 2.5)).unwrap().id();
        let side = plain.edges().find(|e| ends(e).iter().all(|p| p.x < 5.0)).unwrap().id();
        let mut cuts: Vec<_> = b.edges().filter(|e| ends(e).iter().all(|p| p.x > 2.9 && p.y > 1.9)).collect();
        cuts.sort_by(|e, f| ends(e)[0].x.total_cmp(&ends(f)[0].x));
        assert_eq!(cuts.len(), 4);
        let (fine, loose) = if bottom_finer { (bottom, side) } else { (side, bottom) };
        let mut d = plain.edit();
        for (e, record) in [(fine, r), (loose, 2.0 * r)] {
            let acc = Accuracy::new(Length::from_mm(record)).unwrap();
            d.edge_mut(e).unwrap().accuracy = Some(Arc::new(Recorded { acc, basis: Basis::Measured }));
        }
        let a = d.finish(&scx_brep::Document::with_resolution(plain.resolution())).map_err(|e| format!("{e:?}")).unwrap().0;
        let sides = if both { vec![(loose, 2.0 * r), (fine, r)] } else { vec![(loose, 2.0 * r)] };
        let (spent, stop) = (Cell::new(0), scx_num::budget::Stop::new());
        let mut run = Run::new(1 << 22, &spent, &stop, 1e-6);
        let from = Side { brep: &a, first: true, kinds: Default::default() };
        let to = Side { brep: b, first: false, kinds: Default::default() };
        let (face, theirs) = (a.faces().next().unwrap(), b.faces().next().unwrap());
        let mut rim = BTreeMap::new();
        add_uses(&mut rim, face, 1);
        rim.retain(|f, _| sides.iter().any(|(g, _)| f == g));
        let part = whole_part(&from, face, &rim);
        let mut cover =
            Cover { faces: BTreeMap::from([(theirs.id(), 1)]), rim: BTreeMap::new(), against: BTreeSet::new(), off: Vec::new(), ran_out: false };
        add_uses(&mut cover.rim, theirs, 1);
        let mut held = true;
        for e in &cuts[asked] {
            if primed {
                for (f, record) in &sides {
                    assert!(run.near_whole(&to, e.id(), &from, *f, Length::from_mm(*record)).is_ok_and(|near| near), "along it");
                }
            }
            let told = rim_not_through(&mut run, &part, &cover, &to, e.id(), cover.rim[&e.id()]);
            assert!(!matches!(told, Err(super::Stopped::Differs(_))), "undecided, no difference");
            held &= told.is_ok();
        }
        (held, run.unsided.iter().map(|lot| lot.least.mm()).fold(f64::INFINITY, f64::min))
    }

    /// Which side is the finer, and whether the whole edges are known: the four ways [`across_a_corner`] is asked.
    const CORNERS: [(bool, bool); 4] = [(true, false), (true, true), (false, false), (false, true)];

    /// A stretch along two rims without a proven side of either is held to the finer of their records (review 1236M): 0.3 r is
    /// short enough for the record 2 r alone, and with r there too it passes only in halves, held to r.
    #[test]
    fn a_stretch_along_two_rims_is_held_to_the_finer_record() {
        let r = 0.002;
        for (bottom_finer, primed) in CORNERS {
            for i in 0..4 {
                let (held, least) = across_a_corner(r, i..i + 1, bottom_finer, false, primed);
                assert!(held && least > 1.9 * r, "the loose side alone: {least}");
                let (held, least) = across_a_corner(r, i..i + 1, bottom_finer, true, primed);
                assert!(held && least < 1.1 * r, "both: in halves, held to the finer: {least}");
            }
        }
    }

    /// Four such stretches one after the other, 1.2 r in all, are no longer than the record 2 r of the one side alone, and
    /// too long together with r there too (review 1236M).
    #[test]
    fn stretches_along_two_rims_are_too_long_together_for_the_finer_record() {
        for (bottom_finer, primed) in CORNERS {
            assert!(across_a_corner(0.002, 0..4, bottom_finer, false, primed).0, "by the loose side alone");
            assert!(!across_a_corner(0.002, 0..4, bottom_finer, true, primed).0, "by both");
        }
    }

    /// Two edges on one circle run one way beside each other all round, wherever each begins and however its parameter
    /// goes, and never the other way; the one circle at the same parameters needs no cone.
    #[test]
    fn edges_on_one_line_run_one_way_all_along() {
        let circle = |x: V3, z: V3| {
            Curve::Circle(scx_curve::Circle::new(Frame::from_axes(Point3::ORIGIN, x, z).unwrap(), Length::from_mm(5.0), Sense::Forward).unwrap())
        };
        let [x, y, z] = [V3::new(1.0, 0.0, 0.0), V3::new(0.0, 1.0, 0.0), V3::new(0.0, 0.0, 1.0)];
        let all = Extent1d::new(0.0, std::f64::consts::TAU).unwrap();
        let (spent, stop) = (Cell::new(0), scx_num::budget::Stop::new());
        let [e, f] = [0, 1].map(EdgeId::from_raw);
        let asked = |a: &Curve, b: &Curve, way| {
            let run = Run::new(1 << 22, &spent, &stop, 1e-6);
            runs_one_way(&run, ((true, e), a, all), ((false, f), b, all), way, Length::from_mm(1e-5)).map_err(|_| "stopped").unwrap()
        };
        let first = circle(x, z);
        for (other, way) in [(circle(x, z), Alignment::Same), (circle(y, z), Alignment::Same), (circle(y, -z), Alignment::Opposite)] {
            let against = if way == Alignment::Same { Alignment::Opposite } else { Alignment::Same };
            assert_eq!(asked(&first, &other, way), Some(true));
            assert_eq!(asked(&first, &other, against), Some(false));
        }
    }

    /// 2^40 mm, where neighbouring coordinates are 2^-12 apart.
    const FAR: f64 = 1_099_511_627_776.0;
    /// The side of [`far_plates`]'s face the trims are drawn off to, and how far past it (t2's numbers).
    const OFF: f64 = 1.0 / 16384.0;
    const LITTLE: f64 = 1.0 / 65536.0;

    /// The 4 x 4 plate from (1, 0) to (5, 4) of a plane's uv, the image of its side at u = 1 drawn at
    /// `1 + OFF` (recorded), on the plane of t2's fifth review, whose origin is 2^40 off, and as controls
    /// on the same plane at the origin and on one moved and slanted: the body, its face and that side.
    fn far_plates() -> Vec<(Brep, FaceId, EdgeId)> {
        let slanted = |k: f64| Plane { origin: Vec3::new(k, -k, k), x: Vec3::new(0.8, 0.0, -0.6), y: Vec3::new(0.36, 0.8, 0.48) };
        [Plane { origin: Vec3::new(FAR, 0.0, 0.0), ..Plane::XY }, Plane::XY, slanted(1048576.0)]
            .map(|plane| {
                let p = [(1.0, 0.0), (5.0, 0.0), (5.0, 4.0), (1.0, 4.0)].map(|(x, y)| Vec2::new(x, y));
                let segs = (0..4).map(|i| Seg2::Line { a: p[i], b: p[(i + 1) % 4] }).collect();
                let sheet = crate::patch_region(&plane, &Region2 { outer: Loop2 { segs }, holes: vec![] }).unwrap();
                let body = sheet.scx().unwrap().clone();
                let face = body.faces().next().unwrap();
                let at_one = |c: &Curve2, t: f64| (c.point(t).x - 1.0).abs() < 1e-3;
                let on_side = |g: &UseGeom| match g {
                    UseGeom::Pcurve { curve, interval } => at_one(curve, interval.min()) && at_one(curve, interval.max()),
                    UseGeom::Point(_) => false,
                };
                let (f, e) = (face.id(), face.uses().find(|u| on_side(u.geom())).unwrap().edge().id());
                let moved = with_trim(&body, f, e, 1e-3, |l, _| Curve2::Line(Line2::new(l.origin() + Uv::new(OFF, 0.0), l.direction()).unwrap()));
                (moved, f, e)
            })
            .into()
    }

    /// The part of face `f` in `cell` of its plane turned so that u runs along its (1, 1), or of its own uv.
    fn part_in<'a>(side: &'a Side<'a>, f: FaceId, rim: &'a BTreeMap<EdgeId, i32>, turned: bool, cell: Extent2d) -> Part<'a> {
        let face = side.brep.face(f).unwrap();
        let Surface::Plane(own) = face.surface() else { panic!("a plane") };
        let frame = own.frame();
        let along = frame.x().as_vec() + frame.y().as_vec();
        let surface = if turned {
            Surface::Plane(scx_surface::Plane::new(Frame::new(frame.origin(), frame.z().as_vec(), along).unwrap()))
        } else {
            face.surface().clone()
        };
        let space = surface.box_over(cell).unwrap();
        Part { from: side, face, surface, turned, lift: 0.0, cell, whole: false, space, rim, reach: Length::from_mm(1e-5), trims: 4, brief: false }
    }

    /// Decision 97, t2's fifth review of PF6091 (1222vY): a plane's uv and its turned plane's go to each
    /// other without the size of their common origin. The trim stands at x = 1 + 2^-14; the piece of it at
    /// y in [1, 1 + 2^-16] has turned v = (y - x) / √2 in [-4.31584e-5, -3.23688e-5], so it is in the cell
    /// of v in [-5e-5, -3e-5] and off that of [1e-5, 3e-5]. Through the points of a plane 2^40 off it was
    /// put at v from 0, off the first cell: a trim passed over (d7c1d0b7af).
    #[test]
    fn a_trim_is_placed_on_a_turned_plane_however_far_off_its_origin_is() {
        for (body, f, e) in far_plates() {
            let (side, rim) = (Side { brep: &body, first: true, kinds: Default::default() }, BTreeMap::new());
            let u = body.face(f).unwrap().uses().find(|u| u.edge().id() == e).unwrap();
            let UseGeom::Pcurve { curve, interval } = u.geom() else { panic!("an image") };
            let (from, to) = (curve.point(interval.min()).y, curve.point(interval.max()).y);
            let mut ends = [1.0, 1.0 + LITTLE].map(|y| interval.evaluate((y - from) / (to - from)));
            ends.sort_by(f64::total_cmp);
            let over = Extent1d::new(ends[0], ends[1]).unwrap();
            let passed =
                |lo: f64, hi: f64| trim_off_part(&part_in(&side, f, &rim, true, Extent2d::from_bounds(1.414, lo, 1.415, hi).unwrap()), e, over);
            assert!(!passed(-5e-5, -3e-5), "the trim is in the cell");
            assert!(passed(1e-5, 3e-5), "the trim is off the cell");
        }
    }

    /// The other way, from a turned cell to the face's own uv: one of 2^-19 about the point 2^-16 inside the
    /// trim is inside the face, and one as far outside it outside. Through points 2^40 off (whose
    /// coordinates are 2^-12 apart) both were outside, and a part of the face was skipped.
    #[test]
    fn a_turned_cell_is_on_its_side_of_the_trims_however_far_off_its_origin_is() {
        for (body, f, _) in far_plates() {
            let (side, rim) = (Side { brep: &body, first: true, kinds: Default::default() }, BTreeMap::new());
            for (past, want) in [(LITTLE, UvSide::Inside), (-LITTLE, UvSide::Outside)] {
                let (x, y) = (1.0 + OFF + past, 2.0);
                let (u, v, h) = ((x + y) * FRAC_1_SQRT_2, (y - x) * FRAC_1_SQRT_2, LITTLE / 16.0);
                let cell = Extent2d::from_bounds(u - h, v - h, u + h, v + h).unwrap();
                assert_eq!(part_in(&side, f, &rim, true, cell).side(), Some(want));
            }
        }
    }

    /// The part of a face in a cell of its own uv, turned along a cylinder's ruling, is in the turned
    /// cell, and that is no wider than the cell's corners make it: x in 1 + 2^-14 + [0, 2^-16] and y in
    /// 1 + [0, 2^-16] have (x + y, y - x) / √2 for the plates whose ruling (1, 1, 0) is in their plane.
    #[test]
    fn a_part_turned_is_in_its_cell_however_far_off_its_origin_is() {
        let c = FRAC_1_SQRT_2;
        let across = Plane { origin: Vec3::ZERO, x: Vec3::new(0.0, 0.0, 1.0), y: Vec3::new(c, -c, 0.0) };
        let rod =
            crate::prism::extrude_planar_regions(&across, &[Region2 { outer: Loop2::circle(Vec2::ZERO, 1.0), holes: vec![] }], 0.0, 5.0).unwrap();
        let rod = rod.scx().unwrap();
        let wall = rod.faces().find(|f| matches!(f.surface(), Surface::Cylinder(_))).unwrap().id();
        let to = Side { brep: rod, first: false, kinds: Default::default() };
        for (body, f, _) in far_plates().into_iter().take(2) {
            let (side, rim) = (Side { brep: &body, first: true, kinds: Default::default() }, BTreeMap::new());
            let (x, y) = (1.0 + OFF, 1.0);
            let part = part_in(&side, f, &rim, false, Extent2d::from_bounds(x, y, x + LITTLE, y + LITTLE).unwrap());
            let cell = turned_plane(&part, &[wall], &to, Point3::ORIGIN).unwrap().1;
            // The ruling may be read either way along: u and v then both change sign.
            let same_way = if cell.mid().x > 0.0 { 1.0 } else { -1.0 };
            let true_u = [(x + y) * c, (x + y + 2.0 * LITTLE) * c].map(|u| u * same_way);
            let true_v = [(y - x - LITTLE) * c, (y - x + LITTLE) * c].map(|v| v * same_way);
            for (at, [a, b]) in [(cell.x_interval(), true_u), (cell.y_interval(), true_v)] {
                let (lo, hi) = (a.min(b), a.max(b));
                assert!(at.min() <= lo + 1e-15 && hi - 1e-15 <= at.max(), "{at:?} holds {lo} .. {hi}");
                assert!(at.min() >= lo - 1e-13 && at.max() <= hi + 1e-13, "{at:?} is no wider than {lo} .. {hi}");
            }
        }
    }

    /// The map itself, there and back, on planes at the origin, far off, and far off and slanted: each box
    /// holds the point's place on the other plane ((x + y, y - x) / √2 there) and is no wider than
    /// rounding, whatever the origin. Two planes that do not share it have no map.
    #[test]
    fn two_planes_uv_are_mapped_without_their_origin() {
        let slant = (V3::new(0.48, -0.6, 0.64), V3::new(0.8, 0.0, -0.6));
        let flat = (V3::new(0.0, 0.0, 1.0), V3::new(1.0, 0.0, 0.0));
        for (origin, (z, x)) in
            [(Point3::ORIGIN, flat), (Point3::new(FAR, 0.0, 0.0), flat), (Point3::ORIGIN, slant), (Point3::new(FAR, -FAR, 0.5 * FAR), slant)]
        {
            let own = Frame::new(origin, z, x).unwrap();
            let turned = Frame::new(origin, z, own.x().as_vec() + own.y().as_vec()).unwrap();
            let [own, turned] = [own, turned].map(|f| Surface::Plane(scx_surface::Plane::new(f)));
            for (x, y) in [(1.0 + OFF, 1.0), (3.0, -2.0)] {
                let (p, q) = (Point2::new(x, y), Point2::new((x + y) * FRAC_1_SQRT_2, (y - x) * FRAC_1_SQRT_2));
                for (from, to, at, want) in [(&own, &turned, p, q), (&turned, &own, q, p)] {
                    let (uv, off) = PlaneMap::between(from, to).unwrap().enclose(&[at]).unwrap();
                    assert!(uv.contains_point(want, 2e-15), "{uv:?} holds {want:?}");
                    assert!(uv.size().length() < 1e-13 && off < 1e-13, "{uv:?} {off}");
                }
            }
            let elsewhere = Surface::Plane(scx_surface::Plane::new(Frame::new(origin + V3::new(0.0, 1.0, 0.0), z, x).unwrap()));
            assert!(PlaneMap::between(&own, &elsewhere).is_none());
        }
    }
}
