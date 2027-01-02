//! Why an operation failed, as data. An application words these for its users; the
//! [`std::fmt::Display`] here is a plain statement of the variant for logs and tests.

use solidcore::error::blend::BlendFailure;
pub use solidcore::error::dome::{DomeRefusal, DomeShape};
use solidcore::surface::extend::ExtendRefusal;
use solidcore::SolidError;
use std::borrow::Cow;

pub use solidcore::error::{ErrorClass, FailureCode};
pub use solidcore::topology::brep::SolidTest;
pub use solidcore_failure::{Bound, FitMeasure};

/// What to do about a failure ([`Error::remedy`]), naming an edge by the index the error names
/// it by.
pub type Remedy = solidcore_failure::Remedy<usize>;

/// The size that builds, where a failure names one ([`Remedy::Resize`]), naming an edge by the
/// index the error names it by.
pub type Fit = solidcore_failure::Fit<usize>;

/// The part of the input to change ([`Remedy::ChangeInput`]), naming an edge by the index the
/// error names it by.
pub type InputChange = solidcore_failure::InputChange<usize>;

/// SMLib's `SM_ERR_INVALID_INPUT`, the status of input the kernel refuses.
pub const INVALID_INPUT: i32 = solidcore::error::SM_ERR_INVALID_INPUT;

/// SMLib's `SM_ERR`, the status a kernel failure ops gives no finer type stands for, and the one
/// [`Error::NoSectorForNewEdgeuse`] stands for ([`Error::generic_status`]).
pub const FAILED: i32 = solidcore::error::SM_ERR;

/// Why an operation failed.
#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// The kernel's own status (1001 `SM_ERR`, 1007 `SM_ERR_INVALID_INPUT`, …).
    ///
    /// Read it through [`Error::is_generic_kernel_failure`] or, where a reader needs more, a
    /// typed cause. The variant goes when no reader of the number is left (RFC 0024 §7.4).
    #[deprecated(
        note = "read `is_generic_kernel_failure()` or a typed cause; the status number goes (RFC 0024 §7.4)"
    )]
    Status(i32),
    /// Input the kernel refuses, in its words (`SolidError::InvalidInput` or a typed
    /// refusal retained here): the routine and what was wrong, as the kernel states them. Displays as
    /// `"{operation}: {reason}"`.
    Refused {
        /// The kernel routine that refused the input.
        operation: &'static str,
        /// What was wrong with it.
        reason: &'static str,
    },
    /// Mesh reduction could not classify a source triangle's orientation.
    MeshReductionTriangleUncertain {
        /// Zero-based input triangle index.
        triangle: usize,
        /// The three input vertex indices.
        vertices: [u32; 3],
    },
    /// A zero-area triangle is needed to avoid creating a boundary edge.
    MeshReductionBoundarySeal {
        /// Zero-based input triangle index.
        triangle: usize,
        /// The three input vertex indices.
        vertices: [u32; 3],
    },
    /// An argument refused before the kernel saw it: not finite, out of range, or an index
    /// past its list.
    Argument,
    /// A mesh reconstruction refused this input or could not certify the fitted solid.
    Mesh(Cow<'static, str>),
    /// The kernel reported success but the result has no faces (for a boolean: it is empty).
    Empty,
    /// An empty boolean of solids refuted by the vertex `at` of an operand, which lies where the
    /// result must hold material: an intersection of the operands was missed.
    EmptyRefuted {
        /// The operand's vertex the result must hold.
        at: [f64; 3],
    },
    /// An intersection of solids whose result is a whole operand, though the point `at` of that
    /// operand's boundary lies outside the other: an intersection of the operands was missed
    /// (#37969).
    IntersectionKeptOutside {
        /// The operand's point the result must not hold.
        at: [f64; 3],
    },
    /// A union of solids whose result leaves the point `at` of an operand's boundary outside its
    /// material, though a union holds all of both: the result lost material of that operand,
    /// and an intersection of the operands was missed (#35905).
    UnionLostMaterial {
        /// The operand's vertex, or the middle of its closed edge, the result must hold.
        at: [f64; 3],
    },
    /// A difference or intersection of solids that came back as its first operand whole, though
    /// the vertex `at` of the second lies inside that material, where a boundary of the result
    /// must run: an intersection of the operands was missed (tangency-labs/solidcraft#37976).
    ToolMissed {
        /// The second operand's vertex inside the result.
        at: [f64; 3],
    },
    /// A difference or intersection of solids that kept its first operand where the operation
    /// takes it away: the result's vertex `at` lies there, clear of the second operand, so an
    /// intersection of the operands was missed (tangency-labs/solidcraft#31836).
    FirstBodyKept {
        /// The result's vertex the operation takes away.
        at: [f64; 3],
    },
    /// An intersection of solids that came back as its first operand, though the result's vertex
    /// `at` lies outside the second: an intersection of the operands was missed
    /// (tangency-labs/solidcraft#31834).
    IntersectionLeavesTool {
        /// The result's vertex outside the second operand.
        at: [f64; 3],
    },
    /// A difference or intersection of solids that lost a whole piece: the vertex `at` of an
    /// operand, clear of the other and on the side the operation keeps, lies on a piece that the
    /// result marks as void (tangency-labs/solidcraft#39048).
    PieceLost {
        /// The operand's vertex on the lost piece.
        at: [f64; 3],
    },
    /// The kernel reported success, but a solid input gave a result that is not a closed solid.
    NotSolid,
    /// A body that is not a closed solid facing out, and the test it fails (the kernel's
    /// [`SolidTest`], the first that fails in the order the tests run). [`Error::NotSolid`]
    /// stays for the calls that return it; [`crate::Body::check_solid`], the result check of
    /// an operation under [`crate::Contract::Proved`], and a blend's result that fails the
    /// validity check at level 2 where its solid input passes it return this one. Then, where the
    /// check names an edge, a point of the first it names ([`Error::not_solid_at`]).
    #[non_exhaustive]
    NotSolidBecause(SolidTest, Option<[f64; 3]>),
    /// No room for the operation: faces moved in or a closed sheet thickened inward leave none
    /// inside the body, or a blend is larger than the faces it rolls on allow. A shell's wall
    /// that leaves none is [`Error::WallLeavesNoRoom`], and a blend whose refusal gives its
    /// reason is [`Error::NoRoomBecause`].
    NoRoom,
    /// A blend larger than the faces it rolls on allow, refused with no size that fits but with
    /// the kernel's reason (solidcraft#32866): what the blend's size measures (the reason is
    /// worded for it, [`RoomReason::words_for`]), why there is no room, the kernel's own
    /// statement of the refusal where it makes one, and where it was refused, as far as the
    /// refusal says: the edge the kernel refused it on or the point where it noted the refusal
    /// ([`RefusedAt`]), and a point on the face that limits it. A refusal that gives no reason
    /// stays [`Error::NoRoom`]. Its [`Error::name`] is [`Error::NoRoom`]'s: the same refusal,
    /// with its reason.
    NoRoomBecause {
        /// What the blend's size measures.
        kind: FitKind,
        /// Why there is no room.
        why: RoomReason,
        /// The kernel's statement of the refusal (without the "Fillet Error:" that says only
        /// whose it is), more particular than `why`.
        said: Option<String>,
        /// Where the kernel refused the blend.
        at: Option<RefusedAt>,
        /// An exact point on the face that limits the blend, when the kernel names it.
        face: Option<[f64; 3]>,
    },
    /// A shell's inward wall for which the kernel's room test shows no cavity, with its sizes
    /// (solidcraft#27213): the wall and the required depth from the offset faces. The depth is
    /// the wall plus half the body's zone tolerance for a closed shell, or five times the
    /// tolerance for an open shell. The error also gives the search's deepest point (`None`
    /// if it reached none) and whether a point deep enough was found without a certificate. Its
    /// [`Error::name`] is [`Error::NoRoom`]'s: the same refusal, with sizes.
    WallLeavesNoRoom {
        /// The wall asked for (positive).
        wall: f64,
        /// How far in a point had to be shown to be (more than this).
        needs: f64,
        /// The deepest point the search found.
        deepest: Option<f64>,
        /// A point at least `needs` in was found, but its distance was not proved.
        unproved: bool,
    },
    /// An offset whose walls would meet along a line (a shell's): the offsets of two faces
    /// touch without crossing.
    WallsTouch,
    /// A blend larger than its faces allow, refused with a smaller size: the size, what it
    /// sizes, a point at the middle of the edge it was found for, a point on the limiting face,
    /// and why there is no room, when the refusal names them. `builds` says whether the blend
    /// was built at that size ([`crate::blend`]'s refusals of one size build the kernel's
    /// estimate once, with the blend's own contract, and name it only where it builds; a
    /// round whose refusal has a bound, `below`, is built first at the size next under the
    /// bound that [`crate::largest_that_fits`] takes, which is named where it builds, and before
    /// that at the bound itself, to six decimals, where the rounds take a face whole), or the
    /// size is the kernel's estimate of the largest that fits, not shown to build (building is
    /// not monotone in the size, so the estimate itself can be refused).
    TooLarge {
        /// The size: one the blend built at (`builds`), else the kernel's estimate of the
        /// largest that fits; 0 where a blend of one size was built at that estimate (and,
        /// for a round with a bound, at the size next under it) and refused, so no size is
        /// named.
        size: f64,
        /// What the size sizes.
        kind: FitKind,
        /// A point at the middle of the edge it was found for.
        at: Option<[f64; 3]>,
        /// An exact point on the face that limits the size, when the kernel names it.
        face: Option<[f64; 3]>,
        /// Why there is no room.
        why: Option<RoomReason>,
        /// Whether the blend was built at `size`.
        builds: bool,
        /// The kernel's open bound the size was taken under, where its refusal has one (the
        /// size at which a rail of the blend first reaches a boundary of its face, say): no
        /// size at or past it fits. The kernel's estimate is this less its fit margin.
        below: Option<f64>,
    },
    /// A blend whose surface the kernel could not certify within its tolerance in the work a
    /// certificate is allowed (`BlendFailure::NotCertified`): the round is refused (not built),
    /// no size named. The budget, not the geometry, decides it: the kernel's class is
    /// `NotWithinTolerance`, not one of its refusal classes.
    BlendNotCertified {
        /// The spans its certificate halved.
        halvings: usize,
        /// Its stations.
        stations: usize,
    },
    /// A shell, offset or thicken whose wall is thicker than a face curves (the kernel's
    /// `OffsetFailure::Folds`): the largest wall that works, when the kernel names one.
    WallFolds {
        /// The largest wall that works.
        largest: Option<f64>,
        /// The point of the face where it curves with the radius `largest` (the offset folds
        /// there), when the kernel names one.
        at: Option<[f64; 3]>,
    },
    /// The kernel cannot build this exactly yet (a variable radius that is zero inside its
    /// edge): what it cannot.
    Unsupported(&'static str),
    /// A plate's section by a plane whose curves do not join into closed loops (Tab and Slot's
    /// tab plate read across a slot plate's face, `solidcore::error::OPEN_SECTION`):
    /// the point in model space where the loop stays open, and the joint it was read for, by
    /// index into the joints given, where the call names joints.
    SectionOpen {
        /// Where the section's loop stays open.
        at: [f64; 3],
        /// The joint whose plates were read, when known.
        joint: Option<usize>,
    },
    /// A blend's edges meet at a vertex of a kind no blend corner builds yet: the kernel's
    /// reason and the vertex's point, where its session notes them.
    CornerUnsupported {
        /// The kernel's reason, without the "Fillet Error:" that says only whose it is.
        why: Option<String>,
        /// The vertex's point.
        at: Option<[f64; 3]>,
    },
    /// A face beside a blended edge narrows to a point where the edge touches another
    /// edge of that face tangentially, so no blend of any size fits there.
    FaceClosesToPoint {
        /// The vertex's point, where the kernel's session notes it.
        at: Option<[f64; 3]>,
        /// Where that face lies between two walls that touch along a line through the vertex
        /// (a rib's end face tangent to a boss), the widest the face gets beside the blend: the
        /// walls pinch it to nothing at the line, so no size fits, and the remedy is in the
        /// model (make the walls overlap, or part them).
        walls_gap: Option<f64>,
    },
    /// A dome the kernel refuses, and why (a non-planar face, holes, a non-star outline, a
    /// height not positive and finite, a spherical dome on a face that is not a circle, a
    /// reversed dome not supported yet).
    Dome(DomeRefusal),
    /// A round of the two long edges of a narrow strip that only builds with one of them left out,
    /// though that edge would be left sharp or one ball fits both: that edge.
    StripEdgeLeftSharp {
        /// The middle of the edge that would be left sharp.
        at: Option<[f64; 3]>,
    },
    /// A round of an end edge of a narrow strip whose two long edges are rounded with it, where
    /// their rounds take the strip away and leave some of what the end edge's own round would
    /// take: that end edge.
    StripEndLeftOver {
        /// The middle of the end edge.
        at: Option<[f64; 3]>,
    },
    /// Chamfers of the two long edges of a narrow strip that would take away all the material a
    /// boss stands on.
    ChamferUnderBoss {
        /// A corner of the boss.
        at: Option<[f64; 3]>,
    },
    /// A swept turn ([`crate::Turn::Swept`]) the kernel does not build at the corner `at`:
    /// `room` where no radius of the rounds builds it (a sharp concave side edge between them),
    /// else where the blend corner does not build one yet (unequal or variable rounds, a corner
    /// of four edges, a curved, drafted or tangent side edge); `why` is the kernel's reason.
    /// Where no radius builds it, the kernel names the side edge and the radius it is
    /// rounded at first for the turn to pass (`side_edge`, `least_radius`).
    TurnRefused {
        /// Whether no radius builds it; otherwise the corner is of a kind not built yet.
        room: bool,
        /// The kernel's reason.
        why: String,
        /// The corner's point, where the kernel's session notes it.
        at: Option<[f64; 3]>,
        /// The sharp side edge between the rounds that no radius of theirs passes (its index
        /// in the body's native list), where the kernel names it.
        side_edge: Option<usize>,
        /// The least radius `side_edge` is rounded at first for the turn to pass (the rounds'
        /// one radius), where the kernel names it.
        least_radius: Option<f64>,
    },
    /// The kernel does not set back corner `corner` (an index into the call's corners): it sets
    /// back a corner only where every edge meeting it is blended, all convex or all concave, or
    /// of mixed convexity with curvature-continuous rounds between planes.
    CornerRefused {
        /// The corner's index among the call's corners.
        corner: usize,
    },
    /// The rounds would leave a face whose boundary crosses itself (rounds overlapping where
    /// a wall is thinner than both): the points where it does, and the largest size that
    /// leaves no crossing, when the kernel finds it.
    RoundsCross {
        /// Points where a face's boundary crosses itself.
        at: Vec<[f64; 3]>,
        /// The largest size that leaves no crossing.
        fit: Option<f64>,
    },
    /// A band's room is not known at an end of the edge: a face's side there leans away from
    /// the edge (how far its far end lies past the plane square to the edge), or is not
    /// straight (no lean). The vertex is a record index.
    TaperEndUnsupported {
        /// The edge's vertex at that end.
        vertex: usize,
        /// The side's lean past the square, when the side is straight.
        lean: Option<f64>,
    },
    /// The faces of the edge close to a point at both its ends: no band fits there.
    FacesCloseAtBothEnds,
    /// A variable round's radius is larger than its band's room at a station of the edge:
    /// the station (from the start the call named) and the largest radius proved to fit there.
    /// The kernel's `law_fits_band` refusal; no call of this crate checks a law that way, since
    /// a round wider than its face is built over the face's far edge.
    RoomRunsOut {
        /// The station, a fraction of the way along the edge.
        at: f64,
        /// The largest radius proved to fit there.
        largest: f64,
    },
    /// The kernel reported success but the operation did nothing: a blend that made no face, a
    /// face move or draft that moved no face, an extension shorter than the side can carry.
    NoEffect,
    /// Curves on a face that do not divide it into regions ([`crate::trim`]): an open curve
    /// whose ends reach neither the face's boundary nor another curve leaves a slit, and curves
    /// off the face cut nothing.
    CurveDoesNotCut,
    /// The answer is not exact in the input's geometry.
    NotExact,
    /// A split that cut no face, where a tool ran into a face and ended inside it: its curve on
    /// the face is a crack, which cuts nothing off.
    ToolStopsShort,
    /// Faces moved, but the tangent blends on them cannot follow them (taken off, the faces
    /// moved, put back at their own sizes): `exact` where they would need a continuation that
    /// cannot be made exactly, else where they cannot be put back as they were; `why` in the
    /// kernel's words.
    BlendsNotFollowed {
        /// Whether the blends need a continuation that cannot be made exactly.
        exact: bool,
        /// The kernel's statement of why.
        why: String,
    },
    /// A draft the kernel refused whose drafted face would cut through a face it does not meet
    /// (the kernel's `drafted_through`): a hole's wall within the draft of the side.
    DraftCutsThrough {
        /// A point of the face cut through, between the drafted face's plane and its drafted
        /// plane.
        at: [f64; 3],
        /// How far that point lies past the drafted plane.
        depth: f64,
    },
    /// A planar profile the kernel refuses, and why (`solidcore::prism::profile::check_regions`).
    Profile(solidcore::prism::profile::ProfileRefusal),
    /// Input the caller's own checks declined, inside a guarded call ([`crate::session::run_declining`]):
    /// `kind` names the refusal for failure codes, `words` say why.
    Declined {
        /// What kind of refusal it is, as failure codes name it.
        kind: &'static str,
        /// Why, in the caller's words.
        words: String,
    },
    /// The geometry has no value where one is needed (the kernel's `Degenerate`): a normal
    /// at a pole or an apex, a zero-length vector, a collapsed edge.
    Degenerate,
    /// The kernel is unsure whether a region is material, and the answer depends on it (a
    /// point's class, mass properties): refused, never read as material or void. The
    /// region, by its kernel id's index.
    UnsureRegion {
        /// The kernel region's id index.
        region: u32,
    },
    /// A drafted extrusion's corner its rule cannot close (the kernel's taper refusal): why, and
    /// where when the kernel's point is finite. Not a blend's [`Error::CornerRefused`], which
    /// names a corner of a fillet's call that is not set back.
    DraftCornerRefused {
        /// Why.
        why: crate::sweep::CornerRefusal,
        /// The corner's point.
        at: Option<[f64; 3]>,
    },
    /// A sweep path the kernel leaves undecided for every exact shape it is read as (a
    /// comparison within its rounding bound of the path tolerance): the first such piece of the
    /// path and its comparison.
    PathUndecided {
        /// The piece's index in the path.
        piece: usize,
        /// The comparison.
        check: crate::sweep::PathCheck,
    },
    /// A sweep path whose pieces `join` and `join + 1` are not proved to meet to the path gap; for
    /// the last join (`join + 1` the path's length), its end and its start, neither proved to meet
    /// (closed) nor proved apart (open).
    PathGap {
        /// The join's index: after piece `join`.
        join: usize,
    },
    /// A sweep turning with its path of lines and arcs whose section, square to the path where
    /// it starts, reaches further in than an arc of the path is round: past the arc's centre,
    /// where that part of the section would turn back through the walls either side (no
    /// solid). `piece` is the arc's index in the path, `reach` how
    /// far in from the path the section reaches there, `radius` the arc's radius.
    SectionPastCorner {
        /// The arc's index in the path.
        piece: usize,
        /// How far in from the path the section reaches, toward the arc's centre.
        reach: f64,
        /// The arc's radius.
        radius: f64,
    },
    /// The curves bounding a patch (`crate::surface`) that do not meet end to end: the end of
    /// curve `join` is not proved within the model's zone tolerance of an end of the next one
    /// (for the last join, `join + 1` the number of curves, of the first), `gap` apart (the
    /// kernel's distance between the nearest ends).
    BoundaryGap {
        /// The join's index: after curve `join`.
        join: usize,
        /// How far apart the ends are.
        gap: f64,
    },
    /// A curve network (`crate::network`) whose u-curve `u` and v-curve `v` do not cross
    /// once: the kernel's intersector found `count` crossings.
    NoCrossing {
        /// The u-curve's index.
        u: usize,
        /// The v-curve's index.
        v: usize,
        /// How many crossings were found.
        count: usize,
    },
    /// A curve network whose u-curve `u` and v-curve `v` are not proved within the model's
    /// zone tolerance at the network's common crossing parameters: `gap` bounds how far apart
    /// they are there (the curves do not cross at one parameter of each family).
    NetworkGap {
        /// The u-curve's index.
        u: usize,
        /// The v-curve's index.
        v: usize,
        /// The certified bound of their distance.
        gap: f64,
    },
    /// A boundary surface (`crate::network::boundary_surface`) the kernel refuses, naming its
    /// curves.
    Boundary(solidcore::nurbs::network::NetworkSurfaceRefusal),
    /// A curve of a boundary surface (`crate::network::boundary_surface`) the kernel cannot
    /// make: the curve as the caller gave it, and why.
    BoundarySource {
        /// The curve.
        curve: solidcore::nurbs::network::CurveId,
        /// Why it cannot be made.
        problem: solidcore::nurbs::network::sources::SourceRefusal,
    },
    /// A change to a curve that would move it farther than the tolerance asked (a knot
    /// removed, its degree lowered): the kernel's certified bound of how far it would move.
    PastTolerance {
        /// The certified bound of the move.
        bound: f64,
    },
    /// An extension that cannot run as far as asked (a weight of the extended surface would
    /// vanish, a pole, an apex or a full turn is reached, or its length there cannot be
    /// measured to the kernel's stop; a trimmed face's offset folds or leaves its surface, or
    /// its grown trim runs past the surface's continuation or across its own outline): the
    /// longest distance proved to work, when there is one, and why, as the kernel says it.
    TooFar {
        /// The longest distance that works.
        largest: Option<f64>,
        /// Why the distance is too far.
        why: ExtendRefusal,
    },
    /// An offset whose distance from its curve, measured at stations along it, strays from the
    /// distance asked by more than the tolerance: the tolerance and the worst found.
    OffsetPastTolerance {
        /// The tolerance asked.
        tolerance: f64,
        /// The largest difference found between a station's distance and the distance asked.
        worst: f64,
    },
    /// A loft guided by rails whose guided edges were asked within `asked` of their rails: at
    /// the most wires asked, `wires`, the bound the kernel proved was still `reached`
    /// (`solidcore::sweep::loft_rails`).
    RailPastTolerance {
        /// The tolerance asked.
        asked: f64,
        /// The largest bound proved between a rail and the skin.
        reached: f64,
        /// The wires (sections and stations) at the cap.
        wires: usize,
    },
    /// The kernel found its own state inconsistent part way through a call, or was called
    /// before the preparation it needs.
    Exception,
    /// The kernel found one of its own invariants broken part way through a call (the
    /// kernel's `SolidError::PortInvariant`): its class, that it is a defect, the operation, and
    /// what did not hold. Not [`Error::Exception`], which ops' own consistency checks and a
    /// missing preparation still give.
    #[non_exhaustive]
    Invariant {
        /// The kernel's class of the failure (`SolidError::kind`, today
        /// [`solidcore::error::ErrorKind::PortInvariant`]).
        class: solidcore::error::ErrorKind,
        /// True: the failure is the kernel's fault, not a fact of the input (a consistency check
        /// of its own that did not hold), a bug to report, not a refusal.
        defect: bool,
        /// The kernel operation whose invariant failed.
        operation: &'static str,
        /// What did not hold.
        reason: &'static str,
    },
    /// A contact test the kernel's certified bracket of the boundary distance does not decide
    /// (`solidcore::query::contact`): the tolerance lies inside `[lower, upper]` (or the
    /// boundaries are apart but one body's enclosure of the other is not decided), or a
    /// distance's bracket is still wider than asked. Never read as either answer. `other` is
    /// the index of the body tested among the call's others.
    ContactUndecided {
        /// The other body's index among the call's (0 for one).
        other: usize,
        /// No point of either boundary is nearer the other than this.
        lower: f64,
        /// A pair of points, one on each boundary, is this far apart.
        upper: f64,
    },
    /// A round would lose a hole or a boss standing inside its band (`blend::band_features`):
    /// the kernel does not keep it yet, so the round is refused rather than drop it.
    BandFeatureLost {
        /// A hole or a boss.
        kind: crate::blend::BandFeatureKind,
        /// The middle of its rim on the face the round rolls on.
        at: [f64; 3],
    },
    /// The application cancelled the call.
    Cancelled,
    /// The call spent the fuel it was given ([`crate::fuel`]): a deterministic budget of
    /// work units, never of time. It gave no result; run again with more fuel
    /// ([`crate::fuel::Fuel::Limit`], or [`crate::fuel::Fuel::Unlimited`]) to try harder.
    OutOfFuel {
        /// The ops call that ran out (its session call name).
        op: &'static str,
        /// The work units it spent.
        spent: u64,
        /// The work units it was given.
        limit: u64,
    },
    /// A body built from a record whose blend face's net its definition does not certify (the
    /// kernel's `DefinitionNotCertified`): the face, by its index in the body's face order, and
    /// the bound ε its definition states.
    DefinitionNotCertified {
        /// The face's index in the body's face order.
        face: usize,
        /// The bound the definition states.
        eps: f64,
    },
    /// Ops was called from inside a kernel call or from the failure callback.
    Reentered,
    /// Another call changed the body while this one built its result on a copy of it: the
    /// result is not installed and the body stays as the other call left it. Nothing about the
    /// body is refused; run the operation again on the body as it is now.
    ChangedMeanwhile,
    /// A classification that needs one nearest point on a face's surface found `found` of them,
    /// also within 100 times the zone tolerance (the kernel's `IntersectFailure::NotOneFoot`,
    /// `compute_point_parameters`, `intersect/point_class.rs`): the point's place on the face is
    /// undecided, the operation refuses. Status `SM_ERR`.
    NotOneFoot {
        /// How many nearest points the wider solve found.
        found: usize,
    },
    /// A revolution whose axis is square to the profile's plane (the kernel's
    /// `PrimitiveFailure::AxisNormalToProfile`): the turn keeps the profile in its plane and
    /// encloses no volume, so no solid can be made of it, whatever the angle. Change the axis or
    /// the profile (#31048). Status `SM_ERR`.
    AxisNormalToProfile,
    /// A capped extrusion, straight or drafted, whose sides are no longer than the kernel's
    /// tolerance (the kernel's `PrimitiveFailure::SweepDistanceTooSmall`): its two caps would
    /// be taken as one and its sides dropped (#37262). Status `SM_ERR`.
    SweepDistanceTooSmall {
        /// The distance asked for.
        distance: f64,
        /// The kernel's tolerance: a distance over it builds.
        tolerance: f64,
    },
    /// A partial revolution that brings a straight profile edge back within the intersection
    /// tolerance of where it started, along its whole length (the kernel's
    /// `PrimitiveFailure::TurnClosesInsideTolerance`): that edge's side face would have its start
    /// and end boundaries coincident, which the surface check refuses, so no valid solid of that
    /// angle exists. The turn named by `builds`, or a whole turn, builds (#32255). Status
    /// `SM_ERR`.
    TurnClosesInsideTolerance {
        /// The caller's angle, in degrees.
        angle: f64,
        /// The distance from the axis of the edge's farther end.
        distance: f64,
        /// How far that end comes back from where it started.
        gap: f64,
        /// The tolerance the gap is within: the two boundaries' zone tolerances summed.
        tolerance: f64,
        /// The angle, in degrees and with its sign, from which the edge comes back farther than
        /// the tolerance: at most this near a whole turn, at least this near none, either way
        /// round. 360 (with the caller's sign) when no partial turn does.
        builds: f64,
    },
    /// A loft between sections that have different numbers of loops (the kernel's
    /// `PrimitiveFailure::SectionLayersDiffer`): a section with a hole cannot be skinned to one
    /// without (#31048). Status `SM_ERR`.
    SectionLayersDiffer {
        /// The first section's loops.
        first: usize,
        /// The section whose count differs.
        this: usize,
    },
    /// A Boolean whose intersection loop is left open across the cut: the curves where the
    /// operands' boundaries meet do not close, and the faces flooded across the gap cannot take
    /// one class (`docs/booleans.md` §8). The operation refuses rather than return a body
    /// that keeps or drops a face set wholesale. Status `SM_ERR`.
    LoopLeftOpen(OpenLoop),
    /// A Boolean operand self-intersects: two non-adjacent faces of that operand (`face_a`,
    /// `face_b`) cross transversely in their interiors at `at` (the kernel's
    /// `BooleanFailure::OperandSelfIntersects`). The diagnostic explains a Boolean refusal.
    /// The face indices are the operand's face indices in the kernel's B-rep. `in_other`
    /// distinguishes the second operand from the first.
    OperandSelfIntersects {
        /// The first crossing face (lower index).
        face_a: usize,
        /// The second crossing face (higher index).
        face_b: usize,
        /// Whether the self-intersecting operand is the second (`other`) operand.
        in_other: bool,
        /// A point on the crossing in model space.
        at: [f64; 3],
    },
    /// A Boolean of two manifold solids kept faces that bound no material: every region of
    /// the result is void, so its volume is 0 though faces are left (the kernel's
    /// `BooleanFailure::ResultBoundsNoMaterial`, `solid_result_holds`, solidcraft#31708).
    /// Status `SM_ERR`.
    ResultBoundsNoMaterial,
    /// An operation that builds its result's faces (a Boolean's merge) where no radial sector of
    /// an edge takes a new face's edge use (the kernel's `TopologyFailure::NoSectorForNewEdgeuse`
    /// in `topology::brep::p6`, often caused by `TopologyFailure::NoRadialSectorBetween`): the
    /// faces around the edge could not be ordered to take the new face. Status `SM_ERR`.
    ///
    /// A generic kernel failure ([`Error::is_generic_kernel_failure`]): it names where the
    /// kernel stopped, not a way out, so the callers that try another construction after a
    /// bare status (a blend run on past its ends, a face closing to a point, a draft with its
    /// blends taken off) still do.
    NoSectorForNewEdgeuse,
    /// A union that left one of the solids open to the outside (the kernel's
    /// `BooleanFailure::SolidLeaks`). Status `SM_ERR`.
    ///
    /// A generic kernel failure ([`Error::is_generic_kernel_failure`]), as the bare status it
    /// was before: named so that a caller knows which union can still help
    /// ([`crate::boolean::union_after_leak`], [`crate::boolean::union_copies`]).
    SolidLeaks {
        /// Whether the union placed a face by the rule only [`crate::boolean::boolean`] has,
        /// where [`crate::boolean::union_copies`] places it elsewhere. If not, the first union
        /// of `union_copies` leaks the same way.
        by_rule: bool,
    },
    /// A record the conversion cannot carry to the kernel, and why.
    Record(String),
    /// The kernel panicked; the session caught it: the call, then the panic's message.
    Internal(String),
    /// A step the kernel has not ported yet, refused rather than built another way: what is
    /// missing.
    Unported(&'static str),
    /// An edge that has no blend (the kernel's `BlendRefusal::EdgeNotBlendable`): its index
    /// and why.
    EdgeNotBlendable {
        /// The edge's index.
        edge: usize,
        /// Why it has no blend.
        reason: Unblendable,
    },
    /// A blend that cannot end where its edge runs on tangentially into an edge not blended
    /// with it (the kernel's `BlendRefusal::ContinuesInto`): blending that edge too, its
    /// tangent chain ([`crate::blend::tangent_chain`]), runs the blend on.
    ContinuesInto {
        /// The blended edge's index.
        edge: usize,
        /// The index of the edge it runs on into.
        continues_into: usize,
    },
    /// A variable round of closed edge `edge` (its index) whose radius law has a corner where
    /// the edge closes: its slope along the edge at the start differs from its slope at the end
    /// (the kernel's `BlendRefusal::LawCornerWhereItCloses`, #24765). The round's two ends at
    /// the edge's one vertex are two circles of one ball, which a round closing on itself joins
    /// only where they nearly coincide. A circular rim is then built from another place on it (the
    /// kernel's `closed_rim`, #29647); this is for an edge that does not build so either. Given
    /// in place of the round's own failure to build (a generic kernel failure,
    /// [`Error::BlendFailed`], or a result that is not a solid) because the law has that corner,
    /// not as a proof that the corner caused it: the failure is kept as `cause`, a circular rim's
    /// second one where that is an [`Error::BlendFailed`]. A law with one slope at both ends has
    /// no such corner.
    LawCornerWhereItCloses {
        /// The closed edge's index.
        edge: usize,
        /// The round's own failure, which this is given in place of.
        cause: Box<Error>,
    },
    /// A round too small to change the part or to build (the kernel's
    /// `BlendRefusal::RoundTooSmall`): it lies within the edge's tolerance of the edge, or is
    /// narrower across its faces than eight times the body's tolerance.
    RoundTooSmall {
        /// The edge's index.
        edge: usize,
        /// The least turn of its faces' normals across it, radians.
        turn: f64,
        /// The edge's tolerance.
        tolerance: f64,
        /// The least radius that rounds it.
        smallest: f64,
    },
    /// A control-point edit that moves a point on edge `edge` (its record index), whose two
    /// faces' boundary rows along it are not one curve's control polygon (the kernel's
    /// `seam_twins`): moving the point on one face would open the seam, and the faces are not
    /// rebuilt to make the rows match. Why, as the kernel names it.
    SeamMismatch {
        /// The edge's record index.
        edge: usize,
        /// Why its two rows are not one curve's.
        why: crate::surface_cvs::SeamMismatch,
    },
    /// A control-point edit that moves a vertex ending edge `edge` (its record index), which
    /// cannot follow it: it is not a line between planar faces the edit keeps, so moving its end
    /// would leave a gap at the vertex.
    EdgeLeftBehind {
        /// The edge's record index.
        edge: usize,
    },
    /// A corner's setback too short for the corner: it stops short of where the rails of the
    /// rounds beside an edge cross it, or its fill is not certified at it (the kernel's
    /// `BlendRefusal::SetbackTooShort`, whose `why` says which).
    SetbackTooShort {
        /// The corner's vertex index; `None` where the vertex is no longer the body's.
        vertex: Option<usize>,
        /// The least setback.
        least: f64,
        /// The corner's point, where the kernel's session notes it.
        at: Option<[f64; 3]>,
        /// Whether a setback of `least` builds the corner: its fill's test named it (not the
        /// rails', which `least` passes only), and the kernel's fill is the corner (no other
        /// patch replaces it).
        builds: bool,
        /// Where the rails (contact lines) of the rounds beside the corner's edges cross
        /// them, the farthest from the vertex, when that test refused the setback asked (the
        /// kernel's `SetbackTooShortWhy::RailsCross`); `None` where the fill's test refused
        /// it. A setback must reach past it; `least` is this crossing then.
        rails_cross: Option<f64>,
    },
    /// A corner's setback that does not fit on its edges, or on its rounds where a far
    /// corner cuts one (the kernel's `BlendRefusal::SetbackTooLong`): one below `largest`
    /// fits.
    SetbackTooLong {
        /// The corner's vertex index.
        vertex: usize,
        /// The bound below which a setback fits.
        largest: f64,
    },
    /// A corner where the rounds stop short of the vertex and a patch joins them, and no setback
    /// the kernel tries is certified to build that patch, asked for or not (the kernel's
    /// `BlendRefusal::SetbackUncertified` and `BlendRefusal::SetbackUncertifiedWithinRails`).
    /// No setback is named, as none is known; it does not prove that no other one builds.
    /// Given where the blend is otherwise [`Error::NoRoom`], and one to every caller that goes
    /// on from it ([`Error::is_no_room`]).
    SetbackUncertified {
        /// The corner's vertex index; `None` where the vertex is no longer the body's.
        vertex: Option<usize>,
        /// The corner's point, where the kernel's session notes it.
        at: Option<[f64; 3]>,
        /// Which test ruled the setbacks out.
        why: UncertifiedWhy,
    },
    /// A chamfer's angle that runs out past the other face instead of meeting it (the
    /// kernel's `BlendRefusal::ChamferAngleTooLarge`): no chamfer of the edge between its
    /// faces has it. Radians.
    ChamferAngleTooLarge {
        /// The edge's index.
        edge: usize,
        /// The angle asked.
        angle: f64,
        /// The bound below which an angle meets the other face.
        largest: f64,
    },
    /// An offset, shell, thicken, sheet offset or draft the kernel refuses with a reason of
    /// its own (its `OffsetFailure`, other than those [`Error::WallsTouch`],
    /// [`Error::WallFolds`] and [`Error::Unsupported`] carry, or a surface extension it
    /// refuses, [`OffsetRefusal::NotExtended`]): why, and the face it names, by
    /// its record index where the call takes the body's [`crate::Order`] (else by its index
    /// among the body's faces), when it names one the body holds.
    OffsetRefused {
        /// The face the refusal names.
        face: Option<usize>,
        /// Why.
        why: OffsetRefusal,
    },
    /// A fillet or chamfer the kernel fails with a reason it states in words (its
    /// `BlendFailure`, which replaced a bare status): the kernel's class of the failure, the
    /// status it stands for, and the kernel's statement of it. Transitional, as
    /// [`OffsetRefusal::Phrase`] is: each reason gets a type of its own once the kernel gives
    /// it a cause of its own.
    BlendFailed {
        /// The kernel's class of the failure.
        class: solidcore::error::ErrorKind,
        /// The status the failure stands for (1001 `SM_ERR`, ...).
        status: i32,
        /// The kernel's statement of it.
        phrase: String,
    },
    /// A datum construction refused, and why: its typed refusal ([`crate::datum::DatumRefusal`]).
    Datum(crate::datum::DatumRefusal),
    /// A development refused, and why: the kernel's reason and the record face it reads ([`crate::develop::DevelopRefusal`]).
    Develop(crate::develop::DevelopRefusal),
}

/// Writes [`Error::name`] as it is given, and for the tests a list of the variants its match has
/// arms for. The match has no wildcard, so a new variant does not compile until it has an arm,
/// and the list is always whole. (The arms keep the indentation of a plain function.)
macro_rules! name_of_every_variant {
    (
        $(#[$meta:meta])*
        pub const fn name(&$this:ident) -> &'static str {
            match self {
                $($(Error::$variant:ident $({ $($fields:tt)* })? $(( $($parts:tt)* ))?)|+ => $name:expr,)*
            }
        }
    ) => {
        $(#[$meta])*
        pub const fn name(&$this) -> &'static str {
            match $this {
                $($(Error::$variant $({ $($fields)* })? $(( $($parts)* ))?)|+ => $name,)*
            }
        }

        /// Every variant, by the identifier it has in the enum: unlike [`Error::name`], no two
        /// share one.
        #[cfg(test)]
        const VARIANTS: &'static [&'static str] = &[$($(stringify!($variant),)+)*];

        /// This error's own entry in [`Error::VARIANTS`].
        #[cfg(test)]
        #[allow(deprecated)] // the status variant is listed too
        const fn variant(&$this) -> &'static str {
            match $this {
                $($(Error::$variant { .. } => stringify!($variant),)+)*
            }
        }
    };
}

impl Error {
    /// The test a body failed where this is [`Error::NotSolidBecause`], and `None` for every
    /// other error. A caller can then tell a body that is not a solid from one whose volume's
    /// sign the kernel could not prove ([`SolidTest::VolumeUndecided`]), which is undecided
    /// rather than refused. The variant is `#[non_exhaustive]`, so this is how a caller outside
    /// this crate reads its test without naming its field.
    #[must_use]
    pub const fn not_solid_test(&self) -> Option<SolidTest> {
        match self {
            Error::NotSolidBecause(test, _) => Some(*test),
            _ => None,
        }
    }

    /// Where a blend's result failed the validity check: the middle of the first edge the check
    /// names. `None` for any other error, and where the check names no edge.
    #[must_use]
    pub const fn not_solid_at(&self) -> Option<[f64; 3]> {
        match self {
            Error::NotSolidBecause(_, at) => *at,
            _ => None,
        }
    }

    /// True for [`Error::Status`]: a failure that passes on as a bare status, either a kernel
    /// failure ops has no type for yet or one of ops' own checks that still reports a kernel
    /// status (a measure that is not finite, an unclassified locate). A caller that treats every such failure
    /// alike (for example as one a thinner wall may cure) asks this rather than matching the
    /// variant, so it stays correct when the status leaves the error (RFC 0024 §7.2, §7.4).
    /// Also true for [`Error::NoSectorForNewEdgeuse`] and [`Error::SolidLeaks`], kernel failures
    /// that name where the kernel stopped and were a bare status before they were named: naming
    /// them changes no caller's path.
    #[must_use]
    #[allow(deprecated)] // the status variant this predicate stands in for
    pub const fn is_generic_kernel_failure(&self) -> bool {
        matches!(
            self,
            Error::Status(_) | Error::NoSectorForNewEdgeuse | Error::SolidLeaks { .. }
        )
    }

    /// True for a blend refused for want of room ([`Error::is_no_room`]) whose refusal was given a
    /// size (#10843): a caller with another way to build a blend that has no room takes it for these
    /// too. Pinned by `an_arc_too_tight_for_a_round_alone_is_rounded_with_its_chain`,
    /// `a_round_past_a_low_end_goes_round_the_corner_before_it` and
    /// `a_slanted_end_of_a_rounded_slope_rounds_at_every_size`: without it, those rounds are refused.
    #[must_use]
    pub const fn is_no_room_given_a_size(&self) -> bool {
        matches!(
            self,
            Error::TooLarge {
                why: Some(RoomReason::PastFaces | RoomReason::RailLeavesFaceAtEnd),
                ..
            }
        )
    }

    /// True for a blend refused as too large ([`Error::TooLarge`]) by a failure that was only given
    /// a size: its trim past its faces, or a corner or an end there, could not be built, and the
    /// size is that at which it stays on its faces. The kernel found no want of room, so a caller
    /// with another way to build a blend that failed takes it for these too. The mark is part of
    /// the refusal, so a failure of a try that was given up says nothing of another try's refusal.
    #[must_use]
    pub const fn is_a_failure_given_a_size(&self) -> bool {
        matches!(
            self,
            Error::TooLarge {
                why: Some(
                    RoomReason::PastFacesNotBuilt
                        | RoomReason::PastFacesCornerNotBuilt
                        | RoomReason::PastFacesEndNotBuilt
                ),
                ..
            }
        )
    }

    /// The kernel status a generic kernel failure ([`Error::is_generic_kernel_failure`])
    /// stands for: a bare status's own number, and `SM_ERR` (1001) for
    /// [`Error::NoSectorForNewEdgeuse`] and [`Error::SolidLeaks`]; `None` for every other error. For a caller that still
    /// reads the number; it goes with the status (RFC 0024 §7.4).
    #[must_use]
    #[allow(deprecated)] // the status variant's number
    pub const fn generic_status(&self) -> Option<i32> {
        match self {
            Error::Status(s) => Some(*s),
            Error::NoSectorForNewEdgeuse | Error::SolidLeaks { .. } => Some(FAILED),
            _ => None,
        }
    }

    /// True for a blend larger than its faces allow, refused with no size that fits:
    /// [`Error::NoRoom`], [`Error::NoRoomBecause`], the same refusal with the kernel's reason,
    /// and [`Error::SetbackUncertified`], the same refusal with the corner no setback builds and
    /// the cause. A caller that acts on such a refusal (a retry it starts, or must not start)
    /// asks this rather than matching the one variant, so a refusal that gained its reason takes
    /// the same path (solidcraft#32866). A shell's [`Error::WallLeavesNoRoom`] is not one.
    #[must_use]
    pub const fn is_no_room(&self) -> bool {
        matches!(
            self,
            Error::NoRoom | Error::NoRoomBecause { .. } | Error::SetbackUncertified { .. }
        )
    }

    /// True where the error stands for status 1025 (`SM_ERR_AXIS_INSIDE_FACE`): the kernel's
    /// `PrimitiveFailure::AxisInsideFace` (a revolution's axis runs inside the face it would
    /// turn, or a capped partial revolution's axis crosses the face's plane inside the face), or
    /// an upstream status 1025; [`status`] passes on both as that status. A caller that acts on a
    /// profile across its axis (for example by saying so in its own words) asks this rather than
    /// matching the number, so it stays correct when the status leaves the error (RFC 0024 §7.2,
    /// §7.3 item 2, §7.4). [`is_axis_inside_face`] answers the same with the kernel error in hand.
    #[must_use]
    #[allow(deprecated)] // the status variant this predicate stands in for
    pub const fn is_axis_inside_face(&self) -> bool {
        matches!(
            self,
            Error::Status(solidcore::error::SM_ERR_AXIS_INSIDE_FACE)
        )
    }

    /// True where the error stands for status 1007 (`SM_ERR_INVALID_INPUT`) and says no more: an
    /// input the kernel, or one of ops' own checks (a measure or a box that is not finite),
    /// rejected without a reason. [`Error::Refused`] is the same answer with its reason. A
    /// caller that words this case itself asks this rather than comparing with
    /// [`INVALID_INPUT`], so it stays correct when the status leaves the error (RFC 0024 §7.3,
    /// §7.4).
    #[must_use]
    #[allow(deprecated)] // the status variant this predicate stands in for
    pub const fn is_input_rejected_without_reason(&self) -> bool {
        matches!(self, Error::Status(INVALID_INPUT))
    }

    /// True where the error stands for status 1001 (`SM_ERR`): the operation failed, as a bare
    /// status, as a kernel failure that names where the kernel stopped
    /// ([`Error::NoSectorForNewEdgeuse`]) or as a blend failure that keeps the kernel's statement
    /// ([`Error::BlendFailed`]), and no size or input to change is named. A caller that then
    /// looks for a size that does build (a chamfer too large for the faces beside its edges can
    /// fail this way) asks this rather than matching the number, so it stays correct when the
    /// status leaves the error (RFC 0024 §7.3, §7.4).
    #[must_use]
    #[allow(deprecated)] // the status variant this predicate stands in for
    pub const fn is_failed_operation(&self) -> bool {
        use solidcore::error::SM_ERR;
        matches!(self.generic_status(), Some(SM_ERR))
            || matches!(self, Error::BlendFailed { status: SM_ERR, .. })
    }

    /// The status a caller whose own error still has a status variant passes on for this error,
    /// or `None` where the error has a type of its own: [`passed_status`] with ops' error in
    /// hand instead of the kernel's. It is for carrying the status on, never for deciding by it
    /// (the predicates above do that), and goes when the status variant goes (RFC 0024 §7.4).
    #[must_use]
    #[allow(deprecated)] // the status variant this reads for a caller
    pub const fn passed_status(&self) -> Option<i32> {
        match self {
            Error::Status(status) => Some(*status),
            // passed on as this before it was named, and still
            Error::SolidLeaks { .. } => Some(FAILED),
            _ => None,
        }
    }

    /// The code of the ops call `call` failing with this error, a failure ops decided itself:
    /// kind [`FailureCode::OPS`], the variant's [`Error::name`] as its operation, unclassed.
    #[must_use]
    pub const fn failure_code(&self, call: &'static str) -> FailureCode {
        FailureCode {
            call,
            kind: FailureCode::OPS,
            operation: self.name(),
            class: ErrorClass::Unclassed,
        }
    }

    name_of_every_variant! {
    /// The variant's name (`"TooLarge"`, `"Status"`, ...): a stable static string with nothing
    /// of the failure's values in it. A variant keeps its name once released. Three variants
    /// share one: [`Error::WallLeavesNoRoom`] is named `"NoRoom"`, the name a shell's no-room
    /// refusal had before it carried its sizes, so a reader of a failure code cannot tell a
    /// shell's from a face move's by the name alone (the call in the code does); and
    /// [`Error::NoRoomBecause`] is too, the name a blend's refusal had before it carried its
    /// reason.
    #[must_use]
    #[allow(deprecated)] // every variant has its name, the deprecated one too
    pub const fn name(&self) -> &'static str {
        match self {
            Error::Status(..) => "Status",
            Error::Refused { .. } => "Refused",
            Error::MeshReductionTriangleUncertain { .. } => "MeshReductionTriangleUncertain",
            Error::MeshReductionBoundarySeal { .. } => "MeshReductionBoundarySeal",
            Error::Argument => "Argument",
            Error::Mesh(..) => "Mesh",
            Error::Empty => "Empty",
            Error::EmptyRefuted { .. } => "EmptyRefuted",
            Error::IntersectionKeptOutside { .. } => "IntersectionKeptOutside",
            Error::UnionLostMaterial { .. } => "UnionLostMaterial",
            Error::ToolMissed { .. } => "ToolMissed",
            Error::FirstBodyKept { .. } => "FirstBodyKept",
            Error::IntersectionLeavesTool { .. } => "IntersectionLeavesTool",
            Error::PieceLost { .. } => "PieceLost",
            Error::NotSolid => "NotSolid",
            Error::NotSolidBecause(..) => "NotSolidBecause",
            // the same refusal as `NoRoom`, sized, or with its reason: its code stays the one a
            // shell or a blend gave before
            Error::NoRoom | Error::WallLeavesNoRoom { .. } | Error::NoRoomBecause { .. } => "NoRoom",
            Error::WallsTouch => "WallsTouch",
            Error::TooLarge { .. } => "TooLarge",
            Error::BlendNotCertified { .. } => "BlendNotCertified",
            Error::WallFolds { .. } => "WallFolds",
            Error::Unsupported(..) => "Unsupported",
            Error::SectionOpen { .. } => "SectionOpen",
            Error::CornerUnsupported { .. } => "CornerUnsupported",
            Error::FaceClosesToPoint { .. } => "FaceClosesToPoint",
            Error::StripEdgeLeftSharp { .. } => "StripEdgeLeftSharp",
            Error::StripEndLeftOver { .. } => "StripEndLeftOver",
            Error::ChamferUnderBoss { .. } => "ChamferUnderBoss",
            Error::TurnRefused { .. } => "TurnRefused",
            Error::CornerRefused { .. } => "CornerRefused",
            Error::RoundsCross { .. } => "RoundsCross",
            Error::TaperEndUnsupported { .. } => "TaperEndUnsupported",
            Error::FacesCloseAtBothEnds => "FacesCloseAtBothEnds",
            Error::RoomRunsOut { .. } => "RoomRunsOut",
            Error::NoEffect => "NoEffect",
            Error::CurveDoesNotCut => "CurveDoesNotCut",
            Error::NotExact => "NotExact",
            Error::ToolStopsShort => "ToolStopsShort",
            Error::BlendsNotFollowed { .. } => "BlendsNotFollowed",
            Error::DraftCutsThrough { .. } => "DraftCutsThrough",
            Error::Profile(..) => "Profile",
            Error::Datum(..) => "Datum",
            Error::Declined { kind, .. } => kind,
            Error::Develop(..) => "Develop",
            Error::Degenerate => "Degenerate",
            Error::UnsureRegion { .. } => "UnsureRegion",
            Error::DraftCornerRefused { .. } => "DraftCornerRefused",
            Error::PathUndecided { .. } => "PathUndecided",
            Error::PathGap { .. } => "PathGap",
            Error::SectionPastCorner { .. } => "SectionPastCorner",
            Error::BoundaryGap { .. } => "BoundaryGap",
            Error::NoCrossing { .. } => "NoCrossing",
            Error::NetworkGap { .. } => "NetworkGap",
            Error::Boundary(_) => "Boundary",
            Error::BoundarySource { .. } => "BoundarySource",
            Error::PastTolerance { .. } => "PastTolerance",
            Error::TooFar { .. } => "TooFar",
            Error::OffsetPastTolerance { .. } => "OffsetPastTolerance",
            Error::RailPastTolerance { .. } => "RailPastTolerance",
            Error::Exception => "Exception",
            Error::Invariant { .. } => "Invariant",
            Error::ContactUndecided { .. } => "ContactUndecided",
            Error::BandFeatureLost { .. } => "BandFeatureLost",
            Error::Cancelled => "Cancelled",
            Error::OutOfFuel { .. } => "OutOfFuel",
            Error::DefinitionNotCertified { .. } => "DefinitionNotCertified",
            Error::Reentered => "Reentered",
            Error::ChangedMeanwhile => "ChangedMeanwhile",
            Error::NotOneFoot { .. } => "NotOneFoot",
            Error::AxisNormalToProfile => "AxisNormalToProfile",
            Error::SweepDistanceTooSmall { .. } => "SweepDistanceTooSmall",
            Error::TurnClosesInsideTolerance { .. } => "TurnClosesInsideTolerance",
            Error::SectionLayersDiffer { .. } => "SectionLayersDiffer",
            Error::LoopLeftOpen(..) => "LoopLeftOpen",
            Error::OperandSelfIntersects { .. } => "OperandSelfIntersects",
            Error::ResultBoundsNoMaterial => "ResultBoundsNoMaterial",
            Error::NoSectorForNewEdgeuse => "NoSectorForNewEdgeuse",
            Error::SolidLeaks { .. } => "SolidLeaks",
            Error::Record(..) => "Record",
            Error::Internal(..) => "Internal",
            Error::Unported(..) => "Unported",
            Error::EdgeNotBlendable { .. } => "EdgeNotBlendable",
            Error::ContinuesInto { .. } => "ContinuesInto",
            Error::LawCornerWhereItCloses { .. } => "LawCornerWhereItCloses",
            Error::RoundTooSmall { .. } => "RoundTooSmall",
            Error::SeamMismatch { .. } => "SeamMismatch",
            Error::EdgeLeftBehind { .. } => "EdgeLeftBehind",
            Error::SetbackTooShort { .. } => "SetbackTooShort",
            Error::SetbackTooLong { .. } => "SetbackTooLong",
            Error::SetbackUncertified { .. } => "SetbackUncertified",
            Error::ChamferAngleTooLarge { .. } => "ChamferAngleTooLarge",
            Error::OffsetRefused { .. } => "OffsetRefused",
            Error::BlendFailed { .. } => "BlendFailed",
            Error::Dome(..) => "Dome",
        }
    }
    }

    /// What a caller can do about this error: ask another size ([`Remedy::Resize`], with the
    /// size where the error names one), change a part of the input it names, nothing (this
    /// kernel does not build it, [`Remedy::Unsupported`]), run again with more fuel, or report a
    /// defect. `None` where the error names no way out: the caller shows the message. Derived
    /// from the variant and its fields, never stored (RFC 0024 §5.4, §6.1).
    ///
    /// One arm per variant and no wildcard, so a new variant does not compile until it states
    /// its remedy. Each follows the variant's doc comment:
    /// - a size the variant names, where the refusing check bounds the sizes at it, is the
    ///   remedy's [`Fit`]: what it sizes, which way a size must move, and whether the size itself
    ///   meets the check. A size that is not finite and positive says no size builds: no remedy.
    ///   A refusal a different size is the way out of that names no size it bounds is a resize
    ///   with no size.
    /// - a variant that carries the kernel's kind ([`Error::BlendFailed`], [`Error::Invariant`],
    ///   [`OffsetRefusal::Phrase`]) has that kind's remedy
    ///   ([`solidcore::error::ErrorKind::remedy`]).
    /// - an offset's reason takes the remedy of the kernel's kind for it, except where ops names
    ///   a size the kind does not ([`OffsetRefusal::PastSide`]) or the doc says no size helps
    ///   ([`OffsetRefusal::NotCertified`]).
    /// - a missed intersection, a caught panic and a failure the kernel marks as a defect are
    ///   the kernel's fault: [`Remedy::Report`].
    /// - every other variant has none: no remedy is invented. [`Error::NoRoom`] is one: a blend
    ///   larger than its faces allow gives it, and so does a weld bead where no leg builds.
    #[must_use]
    #[allow(deprecated)] // every variant has its remedy, the deprecated one too: none
    pub fn remedy(&self) -> Option<Remedy> {
        use FitMeasure::{Distance, Radius, Setback, Wall};
        // a different size, with no size named
        const SOME_SIZE: Option<Remedy> = Some(Remedy::Resize { fit: None });
        // `size` as the fit, where it is finite and positive; otherwise no size builds
        let resize = |size: f64, measure, bound, inclusive: bool, edge| {
            if !(size.is_finite() && size > 0.0) {
                return None;
            }
            let fit = if inclusive {
                Fit::closed(size, measure, bound, edge)
            } else {
                Fit::open(size, measure, bound, edge)
            };
            Some(Remedy::Resize { fit: Some(fit) })
        };
        let at_most = |size: Option<f64>, measure| match size {
            Some(size) => resize(size, measure, Bound::AtMost, true, None),
            None => SOME_SIZE,
        };
        match self {
            // a missed intersection, a caught panic, and a failure the kernel marks as its own
            // fault whatever its kind
            Error::EmptyRefuted { .. }
            | Error::IntersectionKeptOutside { .. }
            | Error::UnionLostMaterial { .. }
            | Error::ToolMissed { .. }
            | Error::FirstBodyKept { .. }
            | Error::IntersectionLeavesTool { .. }
            | Error::PieceLost { .. }
            | Error::ResultBoundsNoMaterial
            | Error::Internal(..)
            | Error::Invariant { defect: true, .. } => Some(Remedy::Report),
            Error::OutOfFuel { .. } => Some(Remedy::MoreFuel),
            Error::BlendFailed { class, .. } | Error::Invariant { class, .. } => class.remedy(None),
            // what this kernel does not build: its own words say so
            Error::WallsTouch
            | Error::Unsupported(..)
            | Error::SectionOpen { .. }
            | Error::CornerUnsupported { .. }
            | Error::Dome(DomeRefusal::ReverseNotSupported)
            | Error::TurnRefused { room: false, .. }
            | Error::CornerRefused { .. }
            | Error::TaperEndUnsupported { .. }
            | Error::BlendsNotFollowed { exact: true, .. }
            | Error::DraftCornerRefused {
                why: crate::sweep::CornerRefusal::Apart | crate::sweep::CornerRefusal::NotExact,
                ..
            }
            | Error::Unported(..) => Some(Remedy::Unsupported),
            // the refusing check meets its own size (`builds` says whether the whole blend
            // did, which a weld bead's closed fit leaves false); 0 where a blend of one size was
            // built at the kernel's estimate and refused, so no size is named. Nor is one named at
            // which the blend only stays on its faces: larger ones can build, so it is no bound
            // (SolidCraft #36093 review)
            Error::TooLarge {
                size, kind, why, ..
            } => {
                if *size == 0.0 || why.is_some_and(RoomReason::sized_on_its_faces) {
                    SOME_SIZE
                } else {
                    resize(*size, kind.measure(), Bound::AtMost, true, None)
                }
            }
            Error::RoundsCross { fit, .. } => at_most(*fit, Radius),
            // the check passes over the tolerance, never at it. A distance over it was refused
            // because rounding still joined the two ends: no size is named there
            Error::SweepDistanceTooSmall {
                distance,
                tolerance,
            } => {
                if distance <= tolerance {
                    resize(*tolerance, Distance, Bound::AtLeast, false, None)
                } else {
                    SOME_SIZE
                }
            }
            Error::RoomRunsOut { largest, .. } => at_most(Some(*largest), Radius),
            Error::TooFar { largest, .. } => at_most(*largest, Distance),
            Error::RoundTooSmall { edge, smallest, .. } => {
                resize(*smallest, Radius, Bound::AtLeast, true, Some(*edge))
            }
            // the fill's test is met at `least`; past the rails' crossing, a setback must reach
            // beyond it
            Error::SetbackTooShort {
                least, rails_cross, ..
            } => resize(*least, Setback, Bound::AtLeast, rails_cross.is_none(), None),
            // one below `largest` fits (on the safe side where a check is met at it)
            Error::SetbackTooLong { largest, .. } => {
                resize(*largest, Setback, Bound::AtMost, false, None)
            }
            // a thinner wall (the largest a fold leaves is a radius the kernel found, not one it
            // proved), a shallower draft, a section within its arc's radius; an angle's bound
            // names no measure yet; a revolve's turn: another angle, which the refusal names, or
            // a whole turn
            Error::StripEdgeLeftSharp { .. }
            | Error::StripEndLeftOver { .. }
            | Error::ChamferUnderBoss { .. }
            | Error::WallLeavesNoRoom { .. }
            | Error::WallFolds { .. }
            | Error::DraftCutsThrough { .. }
            | Error::DraftCornerRefused {
                why: crate::sweep::CornerRefusal::WallCloses,
                ..
            }
            | Error::SectionPastCorner { .. }
            | Error::ChamferAngleTooLarge { .. }
            // the kernel's kind for it is `CornersTakeWholeEdge`; `reach` bounds the setbacks
            // tried, and none up to it is certified
            | Error::SetbackUncertified {
                why: UncertifiedWhy::RailsReach { .. },
                ..
            }
            | Error::TurnClosesInsideTolerance { .. } => SOME_SIZE,
            Error::ContinuesInto { continues_into, .. } => Some(Remedy::ChangeInput {
                what: InputChange::AlsoBlend {
                    edge: Some(*continues_into),
                },
            }),
            Error::OffsetRefused { why, .. } => match why {
                OffsetRefusal::Phrase { defect: true, .. } => Some(Remedy::Report),
                OffsetRefusal::Phrase { class, .. } => class.remedy(None),
                // the kernel's kind `Failed`
                OffsetRefusal::HollowNotKept { .. } => {
                    solidcore::error::ErrorKind::Failed.remedy(None)
                }
                // a joined offset stopped on the kernel's own fault (its cause's kind a
                // defect, as the kernel's error is through its cause chain): report it
                OffsetRefusal::SheetNotJoined {
                    cause: Some(kind), ..
                } if kind.is_defect() => Some(Remedy::Report),
                // the kernel's kind `Unsupported` (`OffsetWallsTouch`, `OffsetLoopsCross`,
                // `OffsetEdgeVanishes` for three of them)
                OffsetRefusal::LoopsCross { .. }
                | OffsetRefusal::SeamOpened
                | OffsetRefusal::ExactCurveUncut
                | OffsetRefusal::FacesApart
                | OffsetRefusal::FaceCloses { .. }
                | OffsetRefusal::DraftClosesWall { .. }
                | OffsetRefusal::LoopGapUncertified
                | OffsetRefusal::LoopGapOpen { .. }
                | OffsetRefusal::TangentGapUncertified
                | OffsetRefusal::VoidsTouch { .. }
                | OffsetRefusal::Unsound { .. }
                | OffsetRefusal::ReachUncertified
                | OffsetRefusal::SideMissesFace { .. }
                | OffsetRefusal::FeatureOverhangsOpening { .. }
                | OffsetRefusal::SeamIncidence { .. }
                | OffsetRefusal::SheetNonManifold { .. }
                | OffsetRefusal::SheetClosedBesideOpen
                | OffsetRefusal::SheetNotJoined { .. }
                | OffsetRefusal::EdgeVanishes { .. } => Some(Remedy::Unsupported),
                OffsetRefusal::DistanceUnresolved { resolution, .. } => {
                    resize(*resolution, Wall, Bound::AtLeast, true, None)
                }
                OffsetRefusal::PastSide { largest } => {
                    resize(*largest, Distance, Bound::AtMost, true, None)
                }
                // the crossing bosses' insets meet at every wall under `below`, never at it
                OffsetRefusal::BossInsetsPart { below, .. } => {
                    resize(*below, Wall, Bound::AtMost, false, None)
                }
                // a thread land first closes inside `limit`: a magnitude below its lower end keeps
                // every land open (the refusal's own advice)
                OffsetRefusal::SectionOrderLost { limit: [lo, _], .. } => {
                    resize(*lo, Distance, Bound::AtMost, false, None)
                }
                // the kernel's `OffsetCollapses`, whose wall it bounds only within the
                // resolution (a collapse) or only near one width (walls meeting across, which
                // build again past it); a smaller draft angle
                OffsetRefusal::Collapses { .. }
                | OffsetRefusal::CutsTakeHollow { .. }
                | OffsetRefusal::NarrowerThanWall { .. }
                | OffsetRefusal::WallsMeetAcross { .. }
                | OffsetRefusal::SheetFaceVanishes { .. }
                | OffsetRefusal::SheetOffsetEmpty { .. }
                | OffsetRefusal::DraftConeCloses
                | OffsetRefusal::DraftBeyondHinge { .. }
                | OffsetRefusal::DraftLeansPastSquare { .. } => SOME_SIZE,
                // no wall size helps (the face bends nowhere the kernel's sizing looked); the
                // extension is the kernel's, not a size the caller asks
                OffsetRefusal::NotCertified { .. }
                | OffsetRefusal::ToleranceUnresolved { .. }
                | OffsetRefusal::DraftNeutralPlanePastApex
                | OffsetRefusal::NotExtended { .. } => None,
            },
            // no way out the error names
            Error::Status(..)
            | Error::Refused { .. }
            | Error::Argument
            | Error::Mesh(..)
            | Error::Empty
            | Error::NotSolid
            | Error::NotSolidBecause(..)
            | Error::NoRoom
            | Error::NoRoomBecause { .. }
            | Error::BlendNotCertified { .. }
            | Error::FaceClosesToPoint { .. }
            | Error::Dome(..)
            | Error::TurnRefused { room: true, .. }
            | Error::FacesCloseAtBothEnds
            | Error::NoEffect
            | Error::CurveDoesNotCut
            | Error::NotExact
            | Error::ToolStopsShort
            | Error::BlendsNotFollowed { exact: false, .. }
            | Error::Profile(..)
            | Error::Declined { .. }
            | Error::Degenerate
            | Error::MeshReductionTriangleUncertain { .. }
            | Error::MeshReductionBoundarySeal { .. }
            | Error::UnsureRegion { .. }
            | Error::PathUndecided { .. }
            | Error::PathGap { .. }
            | Error::BoundaryGap { .. }
            | Error::NoCrossing { .. }
            | Error::NetworkGap { .. }
            | Error::Boundary(..)
            | Error::BoundarySource { .. }
            | Error::PastTolerance { .. }
            | Error::OffsetPastTolerance { .. }
            | Error::RailPastTolerance { .. }
            | Error::Exception
            | Error::ContactUndecided { .. }
            | Error::BandFeatureLost { .. }
            | Error::Cancelled
            | Error::DefinitionNotCertified { .. }
            | Error::Reentered
            | Error::ChangedMeanwhile
            | Error::NotOneFoot { .. }
            | Error::AxisNormalToProfile
            | Error::SectionLayersDiffer { .. }
            | Error::LoopLeftOpen(..)
            | Error::OperandSelfIntersects { .. }
            | Error::NoSectorForNewEdgeuse
            | Error::SolidLeaks { .. }
            | Error::LawCornerWhereItCloses { .. }
            | Error::Record(..)
            | Error::EdgeNotBlendable { .. }
            | Error::SeamMismatch { .. }
            | Error::EdgeLeftBehind { .. }
            | Error::SetbackUncertified { .. }
            | Error::Datum(..)
            | Error::Develop(..) => None,
        }
    }
}

/// What shows a Boolean's intersection loop is left open across the cut ([`Error::LoopLeftOpen`]).
/// The first two read the same message; which a cut reaches first can differ by platform.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum OpenLoop {
    /// A face took its class at one common edge, and a point of it stepped off another common
    /// edge lies on the other side of the other operand's boundary (the kernel's
    /// `BooleanFailure::LoopLeftOpenAcrossCut`). The indices are of the operand's own faces
    /// and edges in the kernel's B-rep (not a record's order).
    SectorsDisagree {
        /// The face.
        face: u32,
        /// The common edge whose sector disagrees.
        edge: u32,
        /// Whether they are the second operand's.
        in_other: bool,
        /// Whether the Boolean left out an edge of the intersection it could not place on
        /// its faces before it refused ([`OpenLoop::edge_left_out`]).
        edge_left_out: bool,
    },
    /// The loop closes, but round one piece of the cut only: a separate piece of one operand is
    /// on the wrong side of the other, and the result is wrong at `at`
    /// (tangency-labs/solidcraft#39067). It has its own message.
    PieceMisplaced {
        /// The point, on the piece.
        at: [f64; 3],
    },
    /// Closing the loop along an edge would cover a measured gap past the bound an edge or a
    /// face imprint certifies, or give the edge a tolerance that covers its length (the
    /// kernel's `BooleanFailure::EdgeMergeOverreaches`; validity §8 and invariant 7).
    EdgeOverreaches {
        /// The measured gap, or the tolerance covering it, that is past the bound.
        needed: f64,
        /// The certified bound it is past: the two inputs' tolerances summed, or a
        /// certified upper bound on the edge's covered length (the tolerance that would
        /// cover it, not its measured length).
        limit: f64,
        /// Whether the Boolean left out an edge of the intersection it could not place on
        /// its faces before it refused ([`OpenLoop::edge_left_out`]).
        edge_left_out: bool,
    },
}

impl OpenLoop {
    /// Not upstream (#35699): what [`Error::LoopLeftOpen`] adds to its message when the
    /// Boolean had left out an edge of the intersection it could not place on its faces (the
    /// kernel's `BooleanFailure::IntersectionEdgeLeftOut` in the refusal's causes): where
    /// the loop was left open.
    pub const EDGE_LEFT_OUT: &'static str = "it was left open where an edge of the \
        intersection could not be placed on the faces it lies in, so that edge was left out \
        of the cut";

    /// Whether the Boolean had left out an edge of the intersection it could not place on
    /// its faces when it refused: the gap the loop is left open at is that edge.
    #[must_use]
    pub const fn edge_left_out(&self) -> bool {
        match *self {
            OpenLoop::SectorsDisagree { edge_left_out, .. }
            | OpenLoop::EdgeOverreaches { edge_left_out, .. } => edge_left_out,
            OpenLoop::PieceMisplaced { .. } => false,
        }
    }
}

/// Why the kernel refuses an offset or a draft ([`Error::OffsetRefused`]), as its
/// `OffsetFailure` names it, or its refusal to extend a face's surface
/// ([`OffsetRefusal::NotExtended`]). More reasons get names of their own, so match it with a
/// wildcard.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum OffsetRefusal {
    /// The face's offset by `distance` is not proved regular, and no wall size would help:
    /// the face bends towards that side nowhere the kernel's sizing looked, so no radius of
    /// curvature limits the wall, and the proof ran out (not a wall thicker than the face
    /// curves, [`Error::WallFolds`]).
    NotCertified {
        /// The offset distance asked for (signed).
        distance: f64,
    },
    /// The face's offset by `distance` collapses onto a line or point: the face has a radius
    /// of curvature `radius` on the displaced side that the distance reaches.
    Collapses {
        /// The offset distance asked for (signed).
        distance: f64,
        /// The radius of curvature the face attains on the displaced side.
        radius: f64,
    },
    /// (solidcore#3772) The face is a plane narrower than the wall: its offset by `distance`
    /// closes up before it is built, and the faces beside it could not be mated across it.
    NarrowerThanWall {
        /// The offset distance asked for (signed).
        distance: f64,
    },
    /// The wall reaches half the width between two opposite planar faces (a square boss inset
    /// by half its width): the material between them has no offset left. `largest` is half
    /// the narrowest such width, the largest wall that fits.
    WallsMeetAcross {
        /// The offset distance asked for (signed).
        distance: f64,
        /// The largest wall that fits.
        largest: f64,
    },
    /// An inward shell's wall at which the insets of two bosses whose sides cross miss each
    /// other (solidcraft#18284): where the sides cross there is no edge of the offset left.
    /// Every wall thinner than `below` keeps the insets crossing; `below` itself does not.
    BossInsetsPart {
        /// The wall asked for.
        distance: f64,
        /// The wall must be thinner than this.
        below: f64,
    },
    /// Loops of the face's offset cross in a way the offset does not resolve: how.
    LoopsCross {
        /// How they cross.
        crossing: solidcore::error::offset::LoopCrossing,
    },
    /// The offset distance is not a finite length at least the body's tolerance, the
    /// smallest distance it resolves.
    DistanceUnresolved {
        /// The distance asked for.
        distance: f64,
        /// The smallest distance the body resolves.
        resolution: f64,
    },
    /// The offset body's tolerance would be nonzero but no more than the effective zero: one
    /// no body can hold.
    ToleranceUnresolved {
        /// The tolerance asked for.
        tolerance: f64,
    },
    /// The face meets itself across a seam, and the surface the operation gives it is not
    /// closed there.
    SeamOpened,
    /// The faces beside an edge meet on an exact curve that could not be cut into its pieces.
    ExactCurveUncut,
    /// In a local operation, the new surfaces of the face and of its neighbour across an
    /// edge meet nowhere near the edge, so the edge cannot be found again.
    FacesApart,
    /// In a local operation, the face moves past where the curved face beside it ends (a
    /// sphere's cap moved past the sphere's top): no extension of that face meets it there.
    /// `largest` is how far the face could move and still meet it. Also a flat face moved past
    /// where two curved faces beside it no longer cross in it (a cone's top raised past the end of
    /// a notch in its rim).
    PastSide {
        /// How far the face could move and still meet the face beside it.
        largest: f64,
    },
    /// In a local operation, the face (a band bounded by two faces, such as a narrow ring
    /// between a countersink's cone and the well below it) closes to nothing as the faces
    /// move: its two sides would pass over each other and turn it inside out. `largest` is
    /// how far the faces could move before it closes. Also names a shell opening
    /// whose opposing tube rails meet: the wall must be less than half their separation.
    FaceCloses {
        /// How far the faces could move before the face closes.
        largest: f64,
    },
    /// The offset would close a thread land and change its topology.
    SectionOrderLost {
        /// The requested offset magnitude.
        distance: f64,
        /// The enclosing bounds for the offset magnitude at first land closure.
        limit: [f64; 2],
    },
    /// A draft that would carry the drafted face (a cone or cylinder about the pull) into
    /// another shell of the body, a cavity's wall or another lump, closing the wall between
    /// them. `largest` is the largest draft angle that keeps a wall, radians.
    DraftClosesWall {
        /// The largest draft angle that keeps a wall, radians.
        largest: f64,
    },
    /// A drafted cone or cylinder whose radius would drop to zero or below within the face's
    /// span: the draft angle closes the cone before the end of the face.
    DraftConeCloses,
    /// A drafted cone whose neutral plane is at or past its apex, so its radius on the neutral
    /// plane is not positive and there is no hinge circle.
    DraftNeutralPlanePastApex,
    /// A drafted plane whose line on the neutral plane (its hinge) makes too small an angle
    /// with the pull for the draft: no turn about it gives the face its own lean plus the
    /// draft angle. `largest` is the largest draft angle it can turn by, radians, signed as
    /// asked: an upper limit for the face, not shown to build the body.
    DraftBeyondHinge {
        /// The largest draft angle the face can turn by about its hinge, radians, signed as
        /// asked.
        largest: f64,
    },
    /// A drafted plane whose own lean plus the draft angle reaches a right angle to the pull,
    /// so the face would tip past square to it. `largest` is the largest draft angle that
    /// keeps it below, radians, signed as asked: an upper limit for the face, not shown to
    /// build the body.
    DraftLeansPastSquare {
        /// The largest draft angle that keeps the face below square to the pull, radians,
        /// signed as asked.
        largest: f64,
    },
    /// How far the surfaces beside an edge or at a vertex of the face must be extended to
    /// meet has no certified bound (a pair or corner of kinds it does not bound yet): refused
    /// before anything changed.
    ReachUncertified,
    /// An offset face has a gap in its loops, and the segment that would bridge it is not
    /// established within tolerance.
    LoopGapUncertified,
    /// Two faces that meet at a corner have offsets that do not: the segment across the gap
    /// between them lies `off` from the refused face's offset, more than `tolerance`
    /// (solidcraft#37063).
    LoopGapOpen {
        /// The face across the edge that stops at the gap, by its record index, `None` where
        /// the call's order does not hold it.
        beside: Option<usize>,
        /// How far the segment lies from the refused face's offset.
        off: f64,
        /// How far it may lie.
        tolerance: f64,
    },
    /// The moved face's new surface and a face beside it that stays (`side`) have no common
    /// point within `clear` of `vertex`, where their edge ends: their meeting turns back short
    /// of it (a notch's wall passed by a drafted side), so no extension of that face reaches
    /// the moved one there, and it would have to be cut back, a change of topology the
    /// operation does not make (solidcraft#18252). `side` and `vertex` by their record
    /// indices, `None` where the call's order does not hold them.
    SideMissesFace {
        /// The face beside it.
        side: Option<usize>,
        /// The end of their edge.
        vertex: Option<usize>,
        /// How far from the vertex they are proved to have no common point.
        clear: f64,
    },
    /// Where a face the shell opens is tangent to a closed face (a round's tangent edge on the
    /// open face), the offset edges on the two sides of the step between them do not both end
    /// on their curves within tolerance: a feature that crosses the tangent edge (a hole or a
    /// boss) moves an end there, and that end, found where the open face and the round's offset
    /// meet tangentially, lies off the edge's curve.
    TangentGapUncertified,
    /// A shell opens a face that a feature stands on, and the feature overhangs a face tangent
    /// to the open face (a boss on a top whose edge is rounded, crossing the round's tangent edge
    /// onto the round). The shell takes the cavity up to the open face under the feature, which
    /// would then touch the walls only along the curve where its underside meets the tangent
    /// face: this shell does not build that. `at` is where the underside, the open face and the
    /// tangent face meet.
    FeatureOverhangsOpening {
        /// Where the feature's underside, the open face and the tangent face meet.
        at: [f64; 3],
    },
    /// An inward shell beside a side that closes to nothing and is left out: the hollow is
    /// lost behind an open face, or is not proved to keep the wall asked for everywhere.
    HollowNotKept {
        /// The offset distance asked for (signed, as the shell takes it).
        distance: f64,
    },
    /// An inward shell of a part that has a hollow without its holes and cuts, and none with them:
    /// the walls around them take all of it (tangency-labs/solidcraft#46115). A thinner wall leaves
    /// one.
    CutsTakeHollow {
        /// The offset distance asked for (signed, as the shell takes it).
        distance: f64,
    },
    /// A closed inset shell at a wall of exactly half a dome's radius (a sphere's cap standing
    /// on a plane): the dome's inset ball, kept as a void of its own above that wall
    /// (solidcraft#22788), touches the main cavity at one point, `at`, so the two voids would
    /// meet there and the body would be no manifold solid. `face` is the dome's index in the
    /// body's record, where known.
    VoidsTouch {
        /// The dome's face.
        face: Option<usize>,
        /// Where the two voids would touch.
        at: [f64; 3],
    },
    /// The offset of a face loses its surface's periodic seam, and the seam meets the face's
    /// boundary at `ends` ends on `rims` rims: the boundary is rebuilt only where the seam
    /// meets one closed rim (an edge or a closed chain of edges) at two ends (solidcraft#22792).
    /// `face` is the face's index in the
    /// body's record, where known.
    SeamIncidence {
        /// The face whose offset loses its seam.
        face: Option<usize>,
        /// The boundary ends the seam meets.
        ends: usize,
        /// The rims those ends lie on.
        rims: usize,
    },
    /// The offset moves a vertex onto or past its edge's other end, so the edge closes to
    /// nothing: as where a wall is as thick as the part is there. `closes` says which edge of
    /// the input closes and how much of the move it takes, where the call could find it (a
    /// planar face move, DM-1.1 of tangency-labs/solidcraft#16449); `None` otherwise.
    EdgeVanishes {
        /// The edge that closes first, where known.
        closes: Option<Box<EdgeCloses>>,
    },
    /// A sheet's faces offset as one sheet (tangency-labs/solidcraft#32027): the face's offset
    /// by `distance` is trimmed away by its neighbours' offsets across their sharp edges, or
    /// turned inside out between them, so nothing of it would be left (the face is the error's).
    SheetFaceVanishes {
        /// The offset distance asked for (signed).
        distance: f64,
    },
    /// A sheet's faces offset as one sheet: every face's offset by `distance` is trimmed away by
    /// its neighbours', so nothing is left.
    SheetOffsetEmpty {
        /// The offset distance asked for (signed).
        distance: f64,
    },
    /// A sheet's faces offset as one sheet: three or more faces share an edge, so which offsets
    /// meet across it is not decided. `edge` is its record index, where the call's order holds
    /// it.
    SheetNonManifold {
        /// The edge, by its record index.
        edge: Option<usize>,
    },
    /// A sheet's faces offset as one sheet: the face is in a closed set of the faces while others
    /// form an open sheet apart from it, so they are offset one set at a time (the face is the
    /// error's).
    SheetClosedBesideOpen,
    /// A sheet's faces offset as one sheet: the construction could not close the boundary the
    /// joined offset is cut from, so the faces are not joined (a caller moves them apart
    /// instead, saying so). `defect` is what it found there (a gap's kind, a failed step's
    /// words, or the operation a kernel error came from), `stage` the step, `cause` the kernel
    /// error's kind; `edge` the edge at the gap by its record index, where the call's order
    /// holds it (the face beside it is the error's); `unextended` a failure found beside a gap.
    SheetNotJoined {
        /// What the construction found: a gap's kind (`CurveOffSheet`, `EndpointMismatch`,
        /// ...), a failed step's words, or the operation a kernel error came from.
        defect: &'static str,
        /// The step of the construction ("the arrangement (S3)", ...).
        stage: &'static str,
        /// The kind of the kernel error the step stopped on, where it stopped on one.
        cause: Option<solidcore::error::ErrorKind>,
        /// The edge at the gap, by its record index.
        edge: Option<usize>,
        /// Beside a gap the closedness check found: the kind of the failure that left a
        /// thicken's unmoved copy at the gap unextended. Context, not the gap's proved cause.
        unextended: Option<solidcore::error::ErrorKind>,
        /// The operation that failure came from, beside `unextended` (two failed extensions
        /// of one kind told apart). Context, as `unextended` is.
        unextended_operation: Option<&'static str>,
    },
    /// A face's surface cannot be extended past its edges as far as the faces beside it need
    /// to meet it: the kernel's `SolidError::ExtendRefused`, not an `OffsetFailure` (a
    /// B-spline's weight would not stay positive within the distance, a sphere would run past
    /// its pole, a cone past its apex, a length was not measured). `largest` is an extension
    /// the kernel found to work, where it names one; not proved the largest.
    NotExtended {
        /// Why the kernel refuses the extension.
        refusal: ExtendRefusal,
        /// An extension that works, where the kernel names one.
        largest: Option<f64>,
    },
    /// The body built fails what the input did not: what.
    Unsound {
        /// What the built body fails.
        what: Unsoundness,
    },
    /// A failure the kernel states only in words so far: a routine's own failure (its phrase
    /// causes `Failed`, `Missing`, `InvalidValue` and `Inconsistent`), or a reason this version
    /// of ops does not name yet. Transitional: each gets a variant of its own here once the
    /// kernel gives it a cause of its own.
    Phrase {
        /// The kernel's class of the failure.
        class: solidcore::error::ErrorKind,
        /// True when the failure is the kernel's fault, not a fact of the input (a consistency
        /// check of its own that did not hold): a bug to report, not a refusal.
        defect: bool,
        /// The kernel's statement of it.
        phrase: String,
    },
}

impl OffsetRefusal {
    /// Whether a face moved past one beside it can be refused so: an edge beside it closes to
    /// nothing on the way or crosses another, its new surface and a neighbour's meet nowhere near
    /// their edge, or the faces beside it come to no solid. A caller that can make such a move
    /// without the faces passed tries that after these reasons only.
    ///
    /// Every reason is sorted here by name, so a new one does not compile until it is: one that took
    /// the place of a reason on the first list went unnoticed, and the moves it is given for were
    /// refused (solidcraft#41831).
    #[must_use]
    pub const fn may_pass_a_neighbour(&self) -> bool {
        match self {
            Self::EdgeVanishes { .. }
            | Self::FacesApart
            | Self::LoopsCross { .. }
            | Self::LoopGapUncertified
            | Self::ReachUncertified
            | Self::Unsound { .. } => true,
            Self::NotCertified { .. }
            | Self::Collapses { .. }
            | Self::HollowNotKept { .. }
            | Self::CutsTakeHollow { .. }
            | Self::NarrowerThanWall { .. }
            | Self::WallsMeetAcross { .. }
            | Self::BossInsetsPart { .. }
            | Self::DistanceUnresolved { .. }
            | Self::ToleranceUnresolved { .. }
            | Self::SeamOpened
            | Self::ExactCurveUncut
            | Self::PastSide { .. }
            | Self::FaceCloses { .. }
            | Self::SectionOrderLost { .. }
            | Self::DraftClosesWall { .. }
            | Self::DraftConeCloses
            | Self::DraftNeutralPlanePastApex
            | Self::DraftBeyondHinge { .. }
            | Self::DraftLeansPastSquare { .. }
            | Self::LoopGapOpen { .. }
            | Self::SideMissesFace { .. }
            | Self::TangentGapUncertified
            | Self::FeatureOverhangsOpening { .. }
            | Self::VoidsTouch { .. }
            | Self::SeamIncidence { .. }
            | Self::SheetFaceVanishes { .. }
            | Self::SheetOffsetEmpty { .. }
            | Self::SheetNonManifold { .. }
            | Self::SheetClosedBesideOpen
            | Self::SheetNotJoined { .. }
            | Self::NotExtended { .. }
            | Self::Phrase { .. } => false,
        }
    }
}

/// Which edge of a moved face's body closes to nothing first, and how much of the move it
/// takes ([`OffsetRefusal::EdgeVanishes`]), as `local_events` finds it on the input. The
/// lengths and turns are the kernel's (`FaceMotion::reach`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeCloses {
    /// The edge's index in the input body's record.
    pub edge: usize,
    /// The two faces the edge lies between, record indices.
    pub faces: [usize; 2],
    /// A point on the edge (its middle), mm.
    pub middle: [f64; 3],
    /// The fraction of the move at which it closes, as an enclosure `[lo, hi]` in `(0, 1]`.
    pub at: [f64; 2],
    /// How far the move has gone at `at[0]` and at `at[1]`, mm: a move shorter than the first
    /// keeps the edge.
    pub moved: [f64; 2],
    /// The length of the whole move's translation, mm.
    pub distance: f64,
    /// How far the move has turned at `at[0]` and at `at[1]`, radians (not signed).
    pub turned: [f64; 2],
    /// The whole move's turn, radians (not signed).
    pub angle: f64,
}

impl std::fmt::Display for EdgeCloses {
    /// "the edge through (x, y, z), between faces a and b, closes when the move reaches 15 mm of
    /// its 20 mm (a move below 14.999999 mm keeps it)", with the turn in degrees beside it for a
    /// move that turns: where it closes rounded to nearest, from the enclosure's high end, and
    /// the bound rounded down, from its low end, so the bound never reads past itself.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [x, y, z] = self.middle;
        let [a, b] = self.faces;
        let mut reaches = Vec::new();
        let mut below = Vec::new();
        if self.distance > 0.0 {
            reaches.push(format!(
                "{} mm of its {} mm",
                Length(self.moved[1]),
                Length(self.distance)
            ));
            below.push(format!("{} mm", length_down(self.moved[0])));
        }
        if self.angle > 0.0 {
            reaches.push(format!(
                "{} of its {} turn",
                degrees(self.turned[1]),
                degrees(self.angle)
            ));
            below.push(degrees_down(self.turned[0]));
        }
        write!(
            f,
            "the edge through ({}, {}, {}), between faces {a} and {b}, closes when the move \
             reaches {} (a move below {} keeps it)",
            Length(x),
            Length(y),
            Length(z),
            reaches.join(" and "),
            below.join(" and ")
        )
    }
}

impl std::fmt::Display for OffsetRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OffsetRefusal::NotCertified { distance } => {
                write!(
                    f,
                    "its offset by {distance} is neither proved regular nor proved to fold; no largest wall is certified"
                )
            }
            OffsetRefusal::Collapses { distance, radius } => write!(
                f,
                "its offset by {} collapses (a radius of curvature {})",
                Length(*distance),
                Length(*radius)
            ),
            OffsetRefusal::NarrowerThanWall { distance } => write!(
                f,
                "the face is narrower than the wall: its offset by {} closes up, and the \
                 faces beside it could not be made to meet across it",
                Length(*distance)
            ),
            OffsetRefusal::WallsMeetAcross { largest, .. } => write!(
                f,
                "the wall reaches half the width between two opposite faces of a boss; the \
                 largest wall that fits is {}",
                Length(*largest)
            ),
            OffsetRefusal::BossInsetsPart { below, .. } => write!(
                f,
                "the wall parts the insets of two bosses whose sides cross, so there is no \
                 offset where the sides meet; a wall must be thinner than {}",
                Length(*below)
            ),
            OffsetRefusal::LoopsCross { crossing } => write!(
                f,
                "its offset's loops cross in a way the offset cannot resolve: {crossing}"
            ),
            OffsetRefusal::DistanceUnresolved {
                distance,
                resolution,
            } => write!(
                f,
                "the distance {distance} is below the body's resolution {resolution}"
            ),
            OffsetRefusal::ToleranceUnresolved { tolerance } => {
                write!(f, "the tolerance {tolerance} is one no body can hold")
            }
            OffsetRefusal::SeamOpened => write!(f, "its surface opens across its seam"),
            OffsetRefusal::ExactCurveUncut => {
                write!(f, "an exact curve between extended faces could not be cut")
            }
            OffsetRefusal::FacesApart => {
                write!(
                    f,
                    "its new surface and a neighbour's meet nowhere near their edge"
                )
            }
            OffsetRefusal::PastSide { largest } => write!(
                f,
                "it would move past where the curved face beside it ends; it meets that face \
                 only while it moves less than {largest}"
            ),
            OffsetRefusal::FaceCloses { largest } => write!(
                f,
                "it closes to nothing between the faces beside it as they move; it stays open \
                 only while they move less than {largest}"
            ),
            OffsetRefusal::SectionOrderLost {
                distance,
                limit: [lo, hi],
            } => write!(
                f,
                "the requested offset magnitude of {distance} mm would close a thread land. The land \
                 first closes between {lo} mm and {hi} mm. Use a magnitude below {lo} mm \
                 in the requested direction"
            ),
            OffsetRefusal::DraftClosesWall { largest } => write!(
                f,
                "the drafted face would reach another shell of the body, closing the wall \
                 between them; the largest draft angle that keeps a wall is {largest} rad"
            ),
            OffsetRefusal::DraftConeCloses => {
                write!(f, "a drafted cone would close within the face")
            }
            OffsetRefusal::DraftNeutralPlanePastApex => {
                write!(f, "the neutral plane is at or past a drafted cone's apex")
            }
            OffsetRefusal::DraftBeyondHinge { largest } => write!(
                f,
                "a drafted plane's line on the neutral plane is too near the pull for the draft \
                 angle; the face can turn by at most {largest} rad"
            ),
            OffsetRefusal::DraftLeansPastSquare { largest } => write!(
                f,
                "a drafted plane's own lean plus the draft angle reaches a right angle to the \
                 pull; a draft angle of at most {largest} rad keeps it below"
            ),
            OffsetRefusal::ReachUncertified => {
                write!(
                    f,
                    "how far its neighbours extend to meet it has no certified bound"
                )
            }
            OffsetRefusal::LoopGapOpen {
                beside,
                off,
                tolerance,
            } => {
                write!(f, "its offset no longer meets the offset of ")?;
                match beside {
                    Some(beside) => write!(f, "face {beside}")?,
                    None => write!(f, "the face beside it")?,
                }
                write!(
                    f,
                    " at their corner: a bridge across the gap is {off} off, past the \
                     tolerance {tolerance}"
                )
            }
            OffsetRefusal::LoopGapUncertified => {
                write!(
                    f,
                    "a bridge across a gap in its offset's loops is not certified within tolerance; no largest wall is certified"
                )
            }
            OffsetRefusal::SideMissesFace {
                side,
                vertex,
                clear,
            } => write!(
                f,
                "{} beside it never meets its new surface within {} of {}, where their \
                 edge ends: no extension of that face reaches it there, and the offset does \
                 not cut the face back",
                named("face", *side, "a face"),
                down_to_4_places(*clear),
                named("vertex", *vertex, "a vertex")
            ),
            OffsetRefusal::TangentGapUncertified => write!(
                f,
                "where it is tangent to an open face, an end of its offset edge lies off the edge's \
                 curve by more than tolerance"
            ),
            OffsetRefusal::FeatureOverhangsOpening { at: [x, y, z] } => write!(
                f,
                "a feature standing on the open face overhangs a round tangent to it (at ({}, {}, \
                 {})): this shell takes the hollow up to the open face under the feature, so the \
                 feature would be held only along the curve where its underside meets the round, \
                 and that is not built",
                down_to_4_places(*x),
                down_to_4_places(*y),
                down_to_4_places(*z)
            ),
            OffsetRefusal::CutsTakeHollow { .. } => f.write_str(
                "the walls around the part's holes and cuts leave no room for a hollow",
            ),
            OffsetRefusal::HollowNotKept { .. } => write!(
                f,
                "beside a short side that is left out, the hollow is lost behind an open face, or \
                 is not proved to keep the wall asked for everywhere"
            ),
            OffsetRefusal::VoidsTouch { face, at: [x, y, z] } => {
                match face {
                    Some(i) => write!(f, "the wall is exactly half the radius of the dome of face {i}")?,
                    None => write!(f, "the wall is exactly half the radius of a dome")?,
                }
                write!(
                    f,
                    ": its inset ball, kept as a void of its own above that wall, would touch the \
                     main cavity at one point ({}, {}, {}), where the two voids meet and the body \
                     is no manifold solid, so it is not built",
                    down_to_4_places(*x),
                    down_to_4_places(*y),
                    down_to_4_places(*z)
                )
            }
            OffsetRefusal::SeamIncidence { face, ends, rims } => {
                let plural = |n: usize, one: &'static str, many: &'static str| {
                    if n == 1 {
                        one
                    } else {
                        many
                    }
                };
                match face {
                    Some(i) => write!(f, "the offset of face {i}")?,
                    None => write!(f, "a face's offset")?,
                }
                write!(
                    f,
                    " loses its surface's seam, which meets the face's boundary at {ends} {} on \
                     {rims} {}: the boundary is rebuilt only where the seam meets one closed rim, \
                     an edge or a closed chain of edges, at two ends",
                    plural(*ends, "end", "ends"),
                    plural(*rims, "rim", "rims")
                )
            }
            OffsetRefusal::EdgeVanishes { closes: None } => write!(
                f,
                "an edge of its offset closes to nothing: a vertex moves onto or past the edge's other end"
            ),
            OffsetRefusal::EdgeVanishes { closes: Some(c) } => {
                write!(f, "an edge closes to nothing: {c}")
            }
            OffsetRefusal::SheetFaceVanishes { distance } => write!(
                f,
                "its offset by {} is trimmed away by its neighbours' offsets across their sharp \
                 edges, so nothing of it is left; use a smaller distance, or offset each face on \
                 its own",
                Length(*distance)
            ),
            OffsetRefusal::SheetOffsetEmpty { distance } => write!(
                f,
                "every face's offset by {} is trimmed away by its neighbours', so nothing is \
                 left; use a smaller distance",
                Length(*distance)
            ),
            OffsetRefusal::SheetNonManifold { edge } => write!(
                f,
                "{} bounds three or more of the faces, so the offsets meeting across it are \
                 not decided; pick faces that meet two to an edge, or offset each face on its own",
                named("edge", *edge, "an edge")
            ),
            OffsetRefusal::SheetClosedBesideOpen => write!(
                f,
                "it is in a closed set of the faces, offset with an open sheet apart from it; \
                 offset the closed set and the open sheet one at a time"
            ),
            OffsetRefusal::SheetNotJoined {
                defect,
                stage,
                cause,
                edge,
                unextended,
                unextended_operation,
            } => write!(
                f,
                "the joined offset could not be closed beside it{} in {stage} ({defect}{}{}), so \
                 the faces are not joined; offset each face on its own instead",
                edge.map_or_else(String::new, |e| format!(" at edge {e}")),
                cause.map_or_else(String::new, |k| format!(", {}", k.name())),
                unextended.map_or_else(String::new, |k| format!(
                    "; beside it a face's unmoved copy was not extended: {}{}",
                    k.name(),
                    unextended_operation.map_or_else(String::new, |o| format!(" in {o}"))
                ))
            ),
            OffsetRefusal::NotExtended { refusal, largest } => {
                let why = match refusal {
                    ExtendRefusal::WeightVanishes => "a weight of its B-spline would not stay positive",
                    ExtendRefusal::PastPole => "it would run past a sphere's pole",
                    ExtendRefusal::PastApex => "it would run past a cone's apex",
                    ExtendRefusal::OverATurn => "it would run over a full turn",
                    ExtendRefusal::NotExact => {
                        "its length across the side could not be measured to the kernel's stop"
                    }
                    ExtendRefusal::LengthNotMet => "the extended length is not certified",
                    _ => "the kernel refuses the extension",
                };
                write!(
                    f,
                    "a face's surface cannot be extended past its edges as far as the faces \
                     beside it need to meet it: {why}"
                )?;
                match largest {
                    Some(l) => write!(f, "; an extension of {} works", down_to_4_places(*l)),
                    None => Ok(()),
                }
            }
            OffsetRefusal::Unsound { what } => write!(f, "{what}"),
            OffsetRefusal::Phrase { phrase, .. } => f.write_str(phrase),
        }
    }
}

/// "face 3" for a record index, else `none` ("a face").
fn named(kind: &str, index: Option<usize>, none: &str) -> String {
    index.map_or_else(|| none.to_owned(), |i| format!("{kind} {i}"))
}

/// A proved distance bound for a message, cut to 4 decimal places: written to 12 places, then
/// truncated, which rounds a non-negative bound down, so the shorter claim still holds. The text
/// is the same on every platform, where the full value's last digit is not.
fn down_to_4_places(bound: f64) -> String {
    let full = format!("{bound:.12}");
    match full.find('.') {
        Some(dot) => full.get(..dot + 5).unwrap_or(&full).to_owned(),
        None => full,
    }
}

/// What a body built by an offset, a shell or a local operation fails that its input did not
/// ([`OffsetRefusal::Unsound`]), as the kernel's check names it (`Unsoundness`), an entity by
/// its record index. More reasons get names of their own, so match it with a wildcard.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum Unsoundness {
    /// The check reports `failures` failure lines more than the input's; the first is test
    /// `test_index` of the reporting type `reporting_type` (`None` for a failed status).
    Check {
        /// The number of failure lines beyond the input's.
        failures: usize,
        /// The first failed report's reporting type and test index.
        first: Option<(i64, u64)>,
    },
    /// The body's pointer check failed, so its geometry was not checked.
    GeometryUnchecked,
    /// A boundary loop of a face crosses itself.
    LoopCrossesItself,
    /// A loop's certified area leaves its orientation undecided.
    LoopOrientationUndecided,
    /// A gap in a loop cannot be closed within the tolerances its certificates allow.
    LoopGapNotClosable,
    /// The input was a manifold solid and the body is not.
    NotManifoldSolid,
    /// The body is a manifold solid whose volume is proved below 0.
    VolumeNotPositive,
    /// The body is a manifold solid whose volume's sign is not proved.
    VolumeUndecided,
    /// The tolerance of an edge or vertex grew to `tolerance`, past the `bound` its certificate
    /// allows.
    ToleranceBeyondBound {
        /// The entity of the input it comes from, by its record index: `None` where the kernel
        /// names none, where the call's order does not hold it, or for an edge or vertex of a
        /// call without an order.
        entity: Option<RecordEntity>,
        /// Its tolerance.
        tolerance: f64,
        /// The largest tolerance its certificate allows.
        bound: f64,
    },
    /// A face of the body has a parameter domain of no area (a point, or no width in u or v),
    /// on a surface of the kind `surface` names ("cylinder", "plane", ...): no record of the
    /// body is valid (solidcraft#35746).
    FaceWithoutArea {
        /// The face's surface kind, in words.
        surface: &'static str,
    },
    /// An edge of the body has an empty parameter interval: no record of the body is valid.
    EdgeWithoutInterval,
}

impl std::fmt::Display for Unsoundness {
    /// The kernel's statement of the reason, an entity by its record index.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use solidcore::error::offset::Unsoundness as K;
        let kernel = match *self {
            Unsoundness::Check { failures, first } => K::Check { failures, first },
            Unsoundness::GeometryUnchecked => K::GeometryUnchecked,
            Unsoundness::LoopCrossesItself => K::LoopCrossesItself,
            Unsoundness::LoopOrientationUndecided => K::LoopOrientationUndecided,
            Unsoundness::LoopGapNotClosable => K::LoopGapNotClosable,
            Unsoundness::NotManifoldSolid => K::NotManifoldSolid,
            Unsoundness::VolumeNotPositive => K::VolumeNotPositive,
            Unsoundness::VolumeUndecided => K::VolumeUndecided,
            Unsoundness::FaceWithoutArea { surface } => K::FaceWithoutArea { surface },
            Unsoundness::EdgeWithoutInterval => K::EdgeWithoutInterval,
            Unsoundness::ToleranceBeyondBound {
                entity,
                tolerance,
                bound,
            } => {
                match entity {
                    Some(e) => write!(f, "the tolerance at {e} of the input")?,
                    None => f.write_str("the tolerance of an edge or vertex")?,
                }
                return write!(
                    f,
                    " grew to {tolerance:e}, past the {bound:e} its certificate allows"
                );
            }
        };
        write!(f, "{kernel}")
    }
}

/// A face, edge or vertex by its index in the caller's record [`crate::Order`] (a face of a call
/// without one: by its index among the body's faces).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordEntity {
    /// Record face `i`.
    Face(usize),
    /// Record edge `i`.
    Edge(usize),
    /// Record vertex `i`.
    Vertex(usize),
}

impl std::fmt::Display for RecordEntity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RecordEntity::Face(i) => write!(f, "face {i}"),
            RecordEntity::Edge(i) => write!(f, "edge {i}"),
            RecordEntity::Vertex(i) => write!(f, "vertex {i}"),
        }
    }
}

/// Why an edge has no blend ([`Error::EdgeNotBlendable`]), as the kernel names it
/// (`NotBlendable`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unblendable {
    /// Its faces meet tangentially all along it: nothing to round.
    Smooth,
    /// It is not between two faces.
    NotTwoFaces,
    /// Its faces are tangent, or folded back on each other, where the blend is set up.
    Tangent,
    /// The side to blend cannot be told.
    Ambiguous,
}

/// Which test left a corner without a setback certified to build its patch
/// ([`Error::SetbackUncertified`]): the kernel's `SetbackUncertifiedWhy`, or the reach of the
/// rounds that its `BlendRefusal::SetbackUncertifiedWithinRails` names.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum UncertifiedWhy {
    /// Beside a curved face, no patch tried is certified no more concave than its faces.
    ConcaveFill,
    /// Between planes, no patch tried is certified convex.
    ConvexFill,
    /// The setback whose patch is certified does not fit on the corner's edges.
    PastRoom,
    /// At no setback tried with a certified patch is the piece it takes out of each face shown
    /// to hold no other edge or loop of that face.
    PieceHoldsEdge,
    /// At no setback tried with a certified patch is the patch's border shown to stay on its
    /// faces.
    SpringLeaves,
    /// No patch is certified up to where a corner at the other end of an edge cuts its round.
    RailsReach {
        /// The longest setback that reach leaves: the least of them where it stops more than one
        /// edge.
        reach: f64,
    },
}

impl UncertifiedWhy {
    /// The reason in words, as a fillet's message gives it; [`UncertifiedWhy::RailsReach`]'s
    /// without its length, which the caller says after "to" in its own unit.
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            UncertifiedWhy::ConcaveFill => {
                "no patch tried is certified to be no more concave than the faces beside it"
            }
            UncertifiedWhy::ConvexFill => "no patch tried is certified to be convex",
            UncertifiedWhy::PastRoom => {
                "the setback the patch needs does not fit on the corner's edges"
            }
            UncertifiedWhy::PieceHoldsEdge => {
                "no certified patch tried keeps clear of the other edges of the faces beside it"
            }
            UncertifiedWhy::SpringLeaves => {
                "no certified patch tried keeps its border on the faces beside it"
            }
            UncertifiedWhy::RailsReach { .. } => {
                "no patch tried is certified within the setbacks that the corner at the other end of an edge limits"
            }
        }
    }
}

/// Where the kernel refused a blend that has no room and no size that fits
/// ([`Error::NoRoomBecause`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RefusedAt {
    /// A point at the middle of the edge it refused the blend on.
    Edge([f64; 3]),
    /// The point where it noted the refusal, where it names no edge or face.
    Point([f64; 3]),
}

/// Why a blend has no room, as the kernel names its refusal (`NoRoomReason`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomReason {
    /// The rolling ball does not fit a face it rolls on.
    BallDoesNotFit,
    /// The requested chamfer has both feet but cannot be expressed by the two offsets.
    ChamferOffsetsUnavailable,
    /// No offset from the round face beside its edge holds the chamfer, though each face, carried on,
    /// is far enough across for it: a larger one can have offsets again, past that face.
    TooLargeForRoundFace,
    /// A contact line leaves the face it rolls on.
    RailLeavesFace,
    /// A contact line leaves the face it rolls on where the blend ends: a want of room the kernel
    /// finds there with no size, given the size under which the blend stays on its faces (#10843).
    /// Callers that build a blend with no room another way take it as they take that refusal
    /// ([`Error::is_no_room_given_a_size`]).
    RailLeavesFaceAtEnd,
    /// The blends take the whole of a face they roll on.
    FaceConsumed,
    /// One blend's contact line runs inside the band another takes off a face they share.
    BandsOverlap,
    /// The balls fold over one another along the edge.
    BallsFold,
    /// A face curves tighter than a chamfer's offset along it.
    OffsetFolds,
    /// The blend would take all of the part between its contact lines and cut it in pieces.
    CutsThePart,
    /// The blend's section would break through a wall into the hollow behind it.
    BreaksThrough,
    /// The ball is as wide as a face it rolls on, so its centre stays put.
    OffsetCollapses,
    /// The blend's corners take the whole of its edge.
    CornersTakeWholeEdge,
    /// A blend past its faces runs off a face into the material.
    RunsIntoMaterial,
    /// A blend past its faces keeps none of its edge, no corner taking any of it: a knife
    /// edge's chamfer wider than the part takes all of it.
    OverflowKeepsNothing,
    /// A round passes over the face it ends on: that face falls away under it, so nothing
    /// ends the round there.
    EndPassesOverEndFace,
    /// No geometry was found for a corner where the rounds meet at this size (the fillet
    /// executive's "Unable to Compute Geometry"); a smaller size may build.
    CornerNotBuilt,
    /// The round's end misses the edge it should end on: a contact line runs past where its
    /// face meets the face the round ends on (an opening cut beside the round's end).
    EndOverflowsSideEdge,
    /// The blend runs past the faces beside its edge and has no room there: off a face that ends in
    /// the material where none of its edges limits the blend, or past an end that does not cut it.
    /// The size named is that at which it stays on its faces ([`Self::sized_on_its_faces`]).
    PastFaces,
    /// The blend runs past the faces beside its edge and could not be trimmed there: a failure
    /// given a size ([`Error::is_a_failure_given_a_size`]), at which its contact lines stay on
    /// their faces and it has nothing to trim.
    PastFacesNotBuilt,
    /// The round runs past the faces beside its edge and a corner of it could not be built
    /// there: a failure given a size, as [`Self::PastFacesNotBuilt`].
    PastFacesCornerNotBuilt,
    /// The round runs past the faces beside its edge and could not be met with the face at its
    /// end there: a failure given a size, as [`Self::PastFacesNotBuilt`].
    PastFacesEndNotBuilt,
    /// A chamfer of two sizes ends past the face its first size runs along (solidcraft#41301).
    PastFirstFace,
    /// A chamfer of two sizes ends past the other face, the one its first size does not run along
    /// (solidcraft#41301).
    PastSecondFace,
    /// A round over both floor edges of a groove would fill a hole in the floor, or in a side
    /// below its contact line.
    HoleInBand,
    /// A round over both floor edges of a groove would bury a boss on the floor, or on a side
    /// below its contact line.
    BossInBand,
}

/// What the largest size that builds a refused blend ([`Error::TooLarge`]) sizes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FitKind {
    /// A round's radius.
    Radius,
    /// A chamfer's first distance, for equal distances or a fixed angle.
    Distance,
    /// A factor on a chamfer's two distances.
    Scale,
    /// A chord round's width.
    Chord,
    /// A bead's leg: from its joint to its toe (`solidcore_ops::bead`).
    Leg,
    /// A bead's sagitta: how far the middle of its arc stands off the chord (`solidcore_ops::bead`).
    Sagitta,
    /// The sagitta of the first half of a bead's face of two halves, at the first leg's toe
    /// (`solidcore_ops::bead::BeadFace`).
    SagittaFirstHalf,
    /// The sagitta of the second half of a bead's face of two halves, at the second leg's toe.
    SagittaSecondHalf,
}

impl RoomReason {
    /// The reason in words, as a fillet's message gives it.
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            RoomReason::BallDoesNotFit => "the rolling ball does not fit a face it rolls on",
            RoomReason::ChamferOffsetsUnavailable => "the offsets cannot hold the requested chamfer",
            RoomReason::TooLargeForRoundFace => {
                "it is too large for the round face beside the edge"
            }
            RoomReason::RailLeavesFace | RoomReason::RailLeavesFaceAtEnd => {
                "a contact line leaves the face it rolls on"
            }
            RoomReason::FaceConsumed => "the blends take the whole of a face they roll on",
            RoomReason::BandsOverlap => {
                "one blend runs inside the band another takes off a face they share"
            }
            RoomReason::BallsFold => "the rolling ball folds over itself along the edge",
            RoomReason::OffsetFolds => "a face curves tighter than the offset along it",
            RoomReason::CutsThePart => "the blend would cut the part in pieces",
            RoomReason::BreaksThrough => {
                "the blend would break through a wall into the hollow behind it"
            }
            RoomReason::OffsetCollapses => {
                "the ball is as wide as a face it rolls on, so its centre stays put and the round cannot end at the edge's end"
            }
            RoomReason::CornersTakeWholeEdge => "its corners take the whole of the edge",
            RoomReason::RunsIntoMaterial => "the blend runs off a face into the material",
            RoomReason::OverflowKeepsNothing => {
                "the round or chamfer runs past its faces and keeps none of its edge"
            }
            RoomReason::EndPassesOverEndFace => {
                "the round passes over the face it ends on, which falls away under it, so nothing ends the round there"
            }
            RoomReason::CornerNotBuilt => {
                "no corner where its rounds meet could be built at this size"
            }
            RoomReason::EndOverflowsSideEdge => {
                "the round runs past the edge where it should end, into an opening beside its end"
            }
            RoomReason::PastFaces => {
                "the blend runs past the faces beside its edge and has no room there"
            }
            RoomReason::PastFacesNotBuilt => {
                "the blend runs past the faces beside its edge and could not be built there"
            }
            RoomReason::PastFacesCornerNotBuilt => {
                "the round runs past the faces beside its edge, and its corner could not be built there"
            }
            RoomReason::PastFacesEndNotBuilt => {
                "the round runs past the faces beside its edge, and could not be met with the face at its end"
            }
            RoomReason::PastFirstFace => {
                "it reaches past the end of the face its first distance runs along"
            }
            RoomReason::PastSecondFace => {
                "it reaches past the end of the other face, the one its first distance does not run along"
            }
            RoomReason::HoleInBand => {
                "the round would remove the hole inside its band, which it cannot keep yet: round it smaller, or make the hole after the round"
            }
            RoomReason::BossInBand => {
                "the round would remove the boss inside its band, which it cannot keep yet: round it smaller, or make the boss after the round"
            }
        }
    }

    /// Whether a size named with this reason is only that at which the blend stays on its faces
    /// (#10843). It builds, and it is no estimate of the largest that does: past its faces a blend
    /// can build again at larger sizes, so a search for the largest is not led by it (#36093
    /// review; [`crate::FitRefusal::PastItsFaces`]).
    #[must_use]
    pub const fn sized_on_its_faces(self) -> bool {
        matches!(
            self,
            RoomReason::PastFaces
                | RoomReason::PastFacesNotBuilt
                | RoomReason::PastFacesCornerNotBuilt
                | RoomReason::PastFacesEndNotBuilt
        )
    }

    /// The reason in words for a blend whose size is `kind`: a chamfer (a distance or a scale)
    /// has no rolling ball, so its reasons speak of its offset instead (#12128); a round's are
    /// [`RoomReason::words`].
    #[must_use]
    pub const fn words_for(self, kind: FitKind) -> &'static str {
        if !matches!(kind, FitKind::Distance | FitKind::Scale) {
            return self.words();
        }
        match self {
            RoomReason::BallDoesNotFit => "the chamfer's offset does not fit a face it runs along",
            RoomReason::RailLeavesFace | RoomReason::RailLeavesFaceAtEnd => {
                "the chamfer's contact line leaves the face it runs along"
            }
            RoomReason::FaceConsumed => "the chamfers take the whole of a face they run along",
            RoomReason::BallsFold => "the chamfer's offsets fold over each other along the edge",
            RoomReason::OffsetCollapses => {
                "the offset is as wide as a face it runs along, so the chamfer cannot end at the edge's end"
            }
            other => other.words(),
        }
    }
}

impl FitKind {
    /// The size's name, as a fillet's message names it ("the largest radius that fits").
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            FitKind::Radius => "radius",
            FitKind::Distance => "distance",
            FitKind::Scale => "scale",
            FitKind::Chord => "chord width",
            FitKind::Leg => "leg",
            FitKind::Sagitta => "sagitta",
            FitKind::SagittaFirstHalf => "first half's sagitta",
            FitKind::SagittaSecondHalf => "second half's sagitta",
        }
    }

    /// What the size measures, as a remedy's [`Fit`] names it.
    #[must_use]
    pub const fn measure(self) -> FitMeasure {
        match self {
            FitKind::Radius => FitMeasure::Radius,
            FitKind::Distance => FitMeasure::Distance,
            FitKind::Scale => FitMeasure::Scale,
            FitKind::Chord => FitMeasure::Chord,
            FitKind::Leg => FitMeasure::Leg,
            FitKind::Sagitta => FitMeasure::Sagitta,
            FitKind::SagittaFirstHalf => FitMeasure::SagittaFirstHalf,
            FitKind::SagittaSecondHalf => FitMeasure::SagittaSecondHalf,
        }
    }
}

impl std::fmt::Display for Error {
    #[allow(deprecated)] // the status variant displays as before
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Status(INVALID_INPUT) => {
                write!(f, "solidcore rejected the input (SM_ERR_INVALID_INPUT)")
            }
            Error::Status(s) => write!(f, "solidcore failed (status {s})"),
            Error::Dome(refusal) => write!(f, "{refusal}"),
            Error::Datum(refusal) => write!(f, "{refusal}"),
            Error::Develop(refusal) => write!(f, "{refusal}"),
            Error::Refused { operation, reason } => write!(f, "{operation}: {reason}"),
            Error::MeshReductionTriangleUncertain { triangle, vertices } => write!(
                f,
                "mesh.reduce: numerically uncertain triangle at input index {triangle} (zero-based), vertices {vertices:?}"
            ),
            Error::MeshReductionBoundarySeal { triangle, vertices } => write!(
                f,
                "mesh.reduce: removing zero-area triangles would expose a boundary edge at input index {triangle} (zero-based), vertices {vertices:?}"
            ),
            Error::Argument => write!(f, "invalid argument"),
            Error::Empty => write!(f, "the result is empty"),
            Error::EmptyRefuted { at: [x, y, z] } => write!(
                f,
                "the result is empty, but the operand's point ({x}, {y}, {z}) lies where it must have material: an intersection was missed"
            ),
            Error::IntersectionKeptOutside { at: [x, y, z] } => write!(
                f,
                "the intersection is a whole operand, but the operand's point ({x}, {y}, {z}) lies outside the other: an intersection was missed"
            ),
            Error::UnionLostMaterial { at: [x, y, z] } => write!(
                f,
                "the union lost material: the operand's point ({x}, {y}, {z}) lies outside the result, though a union holds all of both operands: an intersection was missed"
            ),
            Error::ToolMissed { at: [x, y, z] } => write!(
                f,
                "the result is the first body unchanged, but the second body's vertex ({x}, {y}, {z}) lies inside it: an intersection was missed"
            ),
            Error::FirstBodyKept { at: [x, y, z] } => write!(
                f,
                "the result keeps the corner ({x}, {y}, {z}), where the second body leaves nothing of the first: an intersection was missed"
            ),
            Error::IntersectionLeavesTool { at: [x, y, z] } => write!(
                f,
                "the result is the first body, but its vertex ({x}, {y}, {z}) lies outside the second body: an intersection was missed"
            ),
            Error::PieceLost { at: [x, y, z] } => write!(
                f,
                "the result lost a whole piece: the corner ({x}, {y}, {z}) belongs in it. Turn one of the bodies very slightly and try again"
            ),
            Error::NotSolid => write!(f, "the result is not a closed solid"),
            Error::NotSolidBecause(
                test @ (SolidTest::NotManifold | SolidTest::NotClosedSolids),
                _,
            ) => write!(f, "the body is not a closed solid: {test}"),
            // it may well be closed (tangency-labs/solidcraft#40400)
            Error::NotSolidBecause(test, at) => {
                write!(f, "the body did not pass the solid check: {test}")?;
                if let Some([x, y, z]) = at {
                    write!(f, ", on the edge through ({x:.3}, {y:.3}, {z:.3})")?;
                }
                Ok(())
            }
            Error::NoRoom => write!(f, "no room"),
            Error::NoRoomBecause {
                kind, why, said, ..
            } => match said {
                Some(said) => write!(f, "no room: {said}"),
                None => write!(f, "no room: {}", why.words_for(*kind)),
            },
            &Error::WallLeavesNoRoom {
                wall,
                needs,
                deepest,
                unproved,
            } => {
                write!(
                    f,
                    "the room test could not certify a cavity: a wall of {} needs a point more than {} in from the faces it is offset from",
                    Length(wall),
                    Length(needs)
                )?;
                match deepest {
                    Some(d) if unproved => write!(
                        f,
                        "; a point {} in was found, but its distance was not proved",
                        Length(d)
                    ),
                    Some(d) => write!(f, "; the deepest point the search found is {} in", Length(d)),
                    None => write!(f, "; the search reached no point inside"),
                }
            }
            Error::RailPastTolerance {
                asked,
                reached,
                wires,
            } => write!(
                f,
                "the loft's guided edges were asked within {asked} of their rails; at {wires} wires the bound proved is {reached}"
            ),
            Error::OffsetPastTolerance { tolerance, worst } => write!(
                f,
                "the offset strays up to {worst} from the distance asked, past the tolerance {tolerance}"
            ),
            Error::WallsTouch => write!(f, "the offset's walls meet"),
            Error::DefinitionNotCertified { face, eps } => {
                write!(f, "the definition of face {face} does not certify its net within {eps}")
            }
            Error::TooLarge {
                size,
                kind,
                builds: true,
                ..
            } => match kind {
                FitKind::SagittaFirstHalf | FitKind::SagittaSecondHalf => {
                    write!(f, "too large: it builds at a {} of {size}", kind.word())
                }
                _ => write!(f, "too large: it builds at a {kind:?} of {size}"),
            },
            // a half's sagitta in words, naming the half; the other kinds as they always read
            Error::TooLarge { size, kind, .. } if *size > 0.0 => match kind {
                FitKind::SagittaFirstHalf | FitKind::SagittaSecondHalf => {
                    write!(f, "too large: the largest {} that fits is {size}", kind.word())
                }
                _ => write!(f, "too large: the largest {kind:?} that fits is {size}"),
            },
            // a half with no size named still names the half
            Error::TooLarge {
                kind: kind @ (FitKind::SagittaFirstHalf | FitKind::SagittaSecondHalf),
                ..
            } => write!(f, "too large: the {}", kind.word()),
            Error::TooLarge { .. } => write!(f, "too large"),
            Error::BlendNotCertified { halvings, stations } => write!(
                f,
                "the blend could not be certified within its tolerance in the work allowed ({halvings} spans halved, {stations} stations)"
            ),
            Error::WallFolds { largest, .. } => write!(f, "the wall folds (largest {largest:?})"),
            Error::CornerUnsupported { why, at } => {
                write!(f, "a blend corner of this kind is not supported yet")?;
                if let Some([x, y, z]) = at {
                    write!(f, " at ({x:.3}, {y:.3}, {z:.3})")?;
                }
                if let Some(why) = why {
                    write!(f, ": {why}")?;
                }
                Ok(())
            }
            Error::FaceClosesToPoint { at, walls_gap } => {
                if let Some(gap) = walls_gap {
                    write!(f, "the walls on either side of a face beside the blend's edge touch only along a line")?;
                    if let Some([x, y, z]) = at {
                        write!(f, " through ({x:.3}, {y:.3}, {z:.3})")?;
                    }
                    return write!(
                        f,
                        ", so that face narrows to a point there (it is at most {} wide beside the edge) and no blend of any size fits there; \
                         make the walls overlap there, or move them apart by more than twice the blend's size",
                        Length(*gap)
                    );
                }
                write!(f, "a face beside the blend's edge narrows to a point")?;
                if let Some([x, y, z]) = at {
                    write!(f, " at ({x:.3}, {y:.3}, {z:.3})")?;
                }
                write!(f, ", where the edge touches another edge of that face tangentially, so no blend of any size fits there")
            }
            Error::StripEdgeLeftSharp { at } => {
                write!(f, "the edge")?;
                if let Some([x, y, z]) = at {
                    write!(f, " at ({x:.3}, {y:.3}, {z:.3})")?;
                }
                write!(f, " cannot be rounded together with the edge across the narrow face beside it: the other round would leave it sharp; leave this edge out, or use a smaller radius")
            }
            Error::StripEndLeftOver { at } => {
                write!(f, "the edge")?;
                if let Some([x, y, z]) = at {
                    write!(f, " at ({x:.3}, {y:.3}, {z:.3})")?;
                }
                write!(f, " cannot be rounded together with the long edges of the narrow face it ends: their rounds take that face away and leave a piece of this edge sharp; leave this edge out, or use a smaller radius")
            }
            Error::ChamferUnderBoss { at } => {
                write!(f, "the chamfer would take away all the material under the boss")?;
                if let Some([x, y, z]) = at {
                    write!(f, " at ({x:.3}, {y:.3}, {z:.3})")?;
                }
                write!(f, "; use a smaller distance, or add the boss after the chamfer")
            }
            Error::TurnRefused { why, at, .. } => {
                write!(f, "the swept corner is not built")?;
                if let Some([x, y, z]) = at {
                    write!(f, " at ({x:.3}, {y:.3}, {z:.3})")?;
                }
                write!(f, ": {why}")
            }
            Error::CornerRefused { corner } => write!(f, "corner {corner} is not set back"),
            Error::RoundsCross { at, fit } => write!(
                f,
                "the rounds leave a face whose boundary crosses itself at {at:?} (largest {fit:?})"
            ),
            Error::TaperEndUnsupported { vertex, lean } => write!(
                f,
                "the band's room is not known at vertex {vertex} (its side leans {lean:?})"
            ),
            Error::FacesCloseAtBothEnds => {
                write!(f, "the faces close to a point at both ends of the edge")
            }
            Error::RoomRunsOut { at, largest } => write!(
                f,
                "the room runs out at {at} along the edge (largest radius there {largest})"
            ),
            Error::NoEffect => write!(f, "the operation did nothing"),
            Error::CurveDoesNotCut => write!(f, "the curves do not divide the face into regions"),
            Error::NotExact => write!(f, "not exact in the input's geometry"),
            Error::ToolStopsShort => write!(
                f,
                "the tool ends inside the face it runs into, so it cuts nothing off"
            ),
            Error::BlendsNotFollowed { exact: true, why } => write!(
                f,
                "the blends on the moved faces need a continuation that cannot be made exactly: {why}"
            ),
            Error::BlendsNotFollowed { exact: false, why } => write!(
                f,
                "the blends on the moved faces cannot be taken off and put back: {why}"
            ),
            Error::DraftCutsThrough {
                at: [x, y, z],
                depth,
            } => write!(
                f,
                "a drafted face would cut through the face at ({x:.3}, {y:.3}, {z:.3}), which reaches {depth:.3} past it and meets no edge of it"
            ),
            Error::Profile(r) => write!(f, "planar profile refused: {r}"),
            Error::Declined { words, .. } => f.write_str(words),
            Error::Degenerate => write!(f, "degenerate geometry where a value is needed"),
            Error::UnsureRegion { region } => {
                write!(f, "unsure whether region {region} is material")
            }
            Error::DraftCornerRefused { why, at } => {
                write!(f, "the draft corner at {at:?} is refused: {why:?}")
            }
            Error::PathUndecided { piece, check } => write!(
                f,
                "the sweep path is undecided at piece {piece} ({check:?})"
            ),
            Error::PathGap { join } => write!(
                f,
                "the sweep path's pieces {join} and {} do not meet",
                join.saturating_add(1)
            ),
            Error::SectionPastCorner {
                piece,
                reach,
                radius,
            } => write!(
                f,
                "the sweep's section reaches {reach} in from the path, past the centre of its arc {piece} of radius {radius}"
            ),
            Error::BoundaryGap { join, gap } => write!(
                f,
                "the boundary curves {join} and {} do not meet: {gap} apart",
                join.saturating_add(1)
            ),
            Error::NoCrossing { u, v, count } => write!(
                f,
                "the network's u-curve {u} and v-curve {v} cross {count} times, not once"
            ),
            Error::NetworkGap { u, v, gap } => write!(
                f,
                "the network's u-curve {u} and v-curve {v} are up to {gap} apart where they cross"
            ),
            Error::Boundary(r) => write!(f, "the boundary surface is refused: {r:?}"),
            Error::BoundarySource { curve, problem } => write!(
                f,
                "a curve of the boundary surface cannot be made: {curve:?}: {problem:?}"
            ),
            Error::PastTolerance { bound } => {
                write!(f, "the change would move the curve by up to {bound}")
            }
            Error::TooFar { largest, why } => {
                write!(f, "too far to extend ({why:?}, largest {largest:?})")
            }
            Error::Exception => write!(f, "solidcore raised an internal exception"),
            Error::Invariant {
                class,
                defect,
                operation,
                reason,
            } => {
                let defect = if *defect { ", a defect to report" } else { "" };
                write!(
                    f,
                    "solidcore broke its own invariant in {operation} ({class}{defect}): {reason}"
                )
            }
            Error::ContactUndecided {
                other,
                lower,
                upper,
            } => write!(
                f,
                "contact with body {other} is undecided: the boundary distance is in [{lower}, {upper}]"
            ),
            Error::BandFeatureLost { kind, at } => {
                // rounding only (3.7e-16) reads as 0, not as a coordinate or -0.000
                let [x, y, z] = at.map(|c| if c.abs() < 1e-9 { 0.0 } else { c });
                let what = match kind {
                    crate::blend::BandFeatureKind::Hole => "hole",
                    crate::blend::BandFeatureKind::Boss => "boss",
                };
                write!(
                    f,
                    "the round would remove the {what} inside its band at ({x:.3}, {y:.3}, {z:.3}), which it cannot keep yet: round it smaller, or make the {what} after the round"
                )
            }
            Error::Cancelled => write!(f, "cancelled"),
            Error::OutOfFuel { op, spent, limit } => write!(
                f,
                "{op}: gave up: spent {spent} of the {limit} work units it was given"
            ),
            Error::Reentered => write!(
                f,
                "solidcore-ops was called from inside a call or the failure callback"
            ),
            Error::ChangedMeanwhile => write!(
                f,
                "the body was changed by another call while this one was built: nothing was changed"
            ),
            Error::Mesh(why) => write!(f, "mesh conversion: {why}"),
            Error::LoopLeftOpen(OpenLoop::PieceMisplaced { at: [x, y, z] }) => write!(
                f,
                "a separate piece of one body was put on the wrong side of the other, at ({x:.4}, {y:.4}, {z:.4}): the result would keep or lose it whole. Move one of the bodies very slightly and try again"
            ),
            // one message for both others: which a cut reaches first can differ by platform
            Error::LoopLeftOpen(open) => {
                f.write_str(solidcore::error::boolean::BooleanFailure::LOOP_LEFT_OPEN)?;
                if open.edge_left_out() {
                    write!(f, "; {}", OpenLoop::EDGE_LEFT_OUT)?;
                }
                Ok(())
            }
            Error::OperandSelfIntersects {
                face_a,
                face_b,
                in_other,
                at: [x, y, z],
            } => write!(
                f,
                "an operand self-intersects: faces {face_a} and {face_b} of {} cross at ({x:.4}, {y:.4}, {z:.4})",
                if *in_other {
                    "the second operand"
                } else {
                    "the first operand"
                },
            ),
            Error::ResultBoundsNoMaterial => f.write_str(
                solidcore::error::boolean::BooleanFailure::RESULT_BOUNDS_NO_MATERIAL,
            ),
            // the status stays in the words: it is what the bare status said before
            Error::NoSectorForNewEdgeuse => write!(
                f,
                "solidcore failed (status {FAILED}): building the result's faces, no radial \
                 sector of an edge takes a new face's edge use"
            ),
            Error::SolidLeaks { .. } => write!(
                f,
                "solidcore failed (status {FAILED}): the union left one of the solids open to \
                 the outside"
            ),
            Error::NotOneFoot { found } => write!(
                f,
                "a classification found {found} nearest points on the face's surface, where one is needed"
            ),
            Error::AxisNormalToProfile => f.write_str(
                "the revolution axis is square to the profile's plane, so the turn keeps \
                 the profile in that plane and encloses no volume",
            ),
            Error::SweepDistanceTooSmall {
                distance,
                tolerance,
            } => write!(
                f,
                "the distance {distance} mm is too small: it must be more than {tolerance} mm, \
                 the kernel's tolerance, or the solid has no sides"
            ),
            Error::TurnClosesInsideTolerance {
                angle,
                distance,
                gap,
                tolerance,
                builds,
            } => {
                write!(
                    f,
                    "turning {angle} degrees brings a profile edge {distance} from the axis back \
                     {gap:.7} from where it started, within the tolerance {tolerance}: "
                )?;
                // the angle's sign is the caller's: the bound is the same either way round
                let turn = builds.abs();
                if turn >= 360.0 {
                    f.write_str(
                        "no partial turn builds: the edge is too near the axis to come back past \
                         the tolerance",
                    )
                } else if turn < angle.abs() {
                    write!(f, "turn at most {turn} degrees either way, or a whole turn")
                } else {
                    write!(f, "turn at least {turn} degrees either way")
                }
            }
            Error::SectionLayersDiffer { first, this } => write!(
                f,
                "the sections have different numbers of loops: {first} in the first, {this} in this one"
            ),
            Error::Record(w) => write!(f, "record: {w}"),
            Error::Internal(e) => write!(f, "solidcore failed internally in {e}"),
            Error::Unsupported(what) | Error::Unported(what) => {
                write!(f, "not supported yet: {what}")
            }
            Error::SectionOpen { at: [x, y, z], .. } => write!(
                f,
                "not supported yet: {} near ({x:.2}, {y:.2}, {z:.2})",
                solidcore::error::OPEN_SECTION
            ),
            Error::EdgeNotBlendable { edge, reason } => {
                write!(f, "edge {edge} has no blend ({reason:?})")
            }
            Error::ContinuesInto {
                edge,
                continues_into,
            } => write!(
                f,
                "the blend of edge {edge} cannot end where it runs on into edge {continues_into}"
            ),
            Error::LawCornerWhereItCloses { edge, cause } => write!(
                f,
                "the variable round of closed edge {edge} did not build; its radius law changes \
                 slope where the closed edge meets itself, which this blend cannot build except \
                 when the two ends nearly coincide; give the law the same slope at both ends \
                 (the round's failure: {cause})"
            ),
            Error::RoundTooSmall { edge, smallest, .. } => write!(
                f,
                "the round of edge {edge} is too small to change the part: the smallest is {smallest}"
            ),
            Error::SeamMismatch { edge, why } => write!(
                f,
                "edge {edge} is not one curve on its two faces, so its points cannot move together: {why}"
            ),
            Error::EdgeLeftBehind { edge } => write!(
                f,
                "edge {edge} cannot follow its moved end: it is not a line between planar faces"
            ),
            Error::SetbackTooShort {
                vertex: Some(vertex),
                least,
                ..
            } => {
                write!(f, "the setback at vertex {vertex} is shorter than {least}")
            }
            Error::SetbackTooShort {
                vertex: None,
                least,
                ..
            } => write!(f, "the setback at a corner is shorter than {least}"),
            Error::SetbackTooLong { vertex, largest } => {
                write!(f, "the setback at vertex {vertex} does not fit: below {largest} fits")
            }
            Error::SetbackUncertified { vertex, why, .. } => {
                write!(f, "no setback tried builds the corner")?;
                if let Some(vertex) = vertex {
                    write!(f, " at vertex {vertex}")?;
                }
                write!(f, ": {}", why.words())?;
                match why {
                    UncertifiedWhy::RailsReach { reach } => write!(f, " to {reach}"),
                    _ => Ok(()),
                }
            }
            Error::ChamferAngleTooLarge {
                angle, largest, ..
            } => write!(
                f,
                "the chamfer angle {} runs past the other face: below {} fits",
                degrees(*angle),
                degrees_down(*largest)
            ),
            Error::OffsetRefused { face, why } => match face {
                Some(face) => write!(f, "the offset is refused at face {face}: {why}"),
                None => write!(f, "the offset is refused: {why}"),
            },
            Error::BlendFailed { status, phrase, .. } => {
                write!(f, "the blend failed (status {status}): {phrase}")
            }
        }
    }
}

impl std::error::Error for Error {}

/// A length in an error's words: six decimals (a tenth of the kernel's tolerance), trailing
/// zeros dropped, so `12.5 - 4e-5` reads `12.49996`, not `12.499960000000001`.
struct Length(f64);

impl std::fmt::Display for Length {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = format!("{:.6}", self.0);
        let s = if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.')
        } else {
            &s
        };
        f.write_str(s)
    }
}

/// A limit in mm (not negative) as [`Length`] words it, but rounded down to six decimals, so it
/// never reads past the value it stands for. The cut is made on the value's exact decimal
/// expansion (1074 places hold every `f64` exactly), so no rounding can carry into the last
/// place kept, and no arithmetic is done on the value. A negative or non-finite value is worded
/// as [`Length`] words it.
fn length_down(mm: f64) -> String {
    if !(mm.is_finite() && mm >= 0.0) {
        return Length(mm).to_string();
    }
    let exact = format!("{mm:.1074}");
    let (whole, places) = exact.split_once('.').unwrap_or((exact.as_str(), ""));
    let kept: String = places.chars().take(6).collect();
    let kept = kept.trim_end_matches('0');
    if kept.is_empty() {
        whole.to_string()
    } else {
        format!("{whole}.{kept}")
    }
}

/// Whether two lengths read alike to six decimals ([`Length`]): 4.9999999 and 5 do ("5").
pub(crate) fn reads_alike(a: f64, b: f64) -> bool {
    Length(a).to_string() == Length(b).to_string()
}

/// An operation's result.
pub type Result<T> = std::result::Result<T, Error>;

/// A kernel error as the operation's, by its type: input it refuses in its words
/// ([`Error::Refused`]), a kernel status where it stands for one (not converged, the kernel's
/// other failures), a refusal of what the kernel does
/// not support or has not ported, a cancellation, a broken invariant of the kernel's
/// ([`Error::Invariant`]), or a call made before the preparation it needs.
///
/// Noted for the call running on this thread ([`crate::session::noted`]), so a refusal of it
/// keeps the kernel's [`FailureCode`].
#[must_use]
pub fn status(e: SolidError) -> Error {
    let (kind, operation, class) = (e.kind(), e.operation(), e.class());
    crate::session::noted_as(kind.code(), operation, class, typed(e))
}

/// Where the section `e` refuses stays open: `Some` only for
/// the kernel's `IntersectFailure::SectionNotClosed` sited at a point.
fn open_section_at(e: &SolidError) -> Option<[f64; 3]> {
    let f = e.failure()?;
    match f.reason {
        solidcore::error::Reason::Intersect(
            solidcore::error::intersect::IntersectFailure::SectionNotClosed,
        ) => f.site.at.map(|p| [p.x, p.y, p.z]),
        _ => None,
    }
}

/// [`status`]'s typing of the kernel error `e`.
#[allow(deprecated)] // a kernel failure ops has no type for passes on as its status
fn typed(e: SolidError) -> Error {
    use solidcore::error::boolean::BooleanFailure;
    use solidcore::error::intersect::IntersectFailure;
    use solidcore::error::mass::MassFailure;
    use solidcore::error::nurbs::{BSplineFailure, NurbsFailure};
    use solidcore::error::primitive::PrimitiveFailure;
    use solidcore::error::topology::TopologyFailure;
    use solidcore::error::{SM_ERR, SM_ERR_NOT_CONVERGING};
    if let Some(d) = e.datum_failure() {
        use crate::datum::DatumRefusalExt as _;
        return Error::Datum(crate::datum::DatumRefusal::of_kernel(d));
    }
    // a plate section left open, with the point where it stays open (#25109)
    if let Some(at) = open_section_at(&e) {
        return Error::SectionOpen { at, joint: None };
    }
    if let Some(d) = e.develop_failure() {
        return Error::Develop(crate::develop::DevelopRefusal {
            face: None,
            why: *d,
        });
    }
    match e {
        SolidError::InvalidInput { operation, reason } => Error::Refused { operation, reason },
        SolidError::MeshReductionTriangleUncertain { triangle, vertices } => {
            Error::MeshReductionTriangleUncertain { triangle, vertices }
        }
        SolidError::MeshReductionBoundarySeal { triangle, vertices } => {
            Error::MeshReductionBoundarySeal { triangle, vertices }
        }
        e @ SolidError::MeshTopology { .. } => Error::Mesh(e.to_string().into()),
        SolidError::NotConverged { .. } => Error::Status(SM_ERR_NOT_CONVERGING),
        SolidError::NotFound { .. } => Error::Status(SM_ERR),
        SolidError::Degenerate { .. } => Error::Degenerate,
        SolidError::UnsureRegion { region, .. } => Error::UnsureRegion {
            region: region.index(),
        },
        SolidError::Unsupported { reason, .. } => Error::Unsupported(reason),
        SolidError::Unported { upstream, .. } => Error::Unported(upstream),
        SolidError::Cancelled { .. } => Error::Cancelled,
        SolidError::OutOfFuel {
            operation,
            spent,
            limit,
        } => Error::OutOfFuel {
            op: operation,
            spent,
            limit,
        },
        e @ SolidError::PortInvariant { operation, reason } => Error::Invariant {
            class: e.kind(),
            defect: true,
            operation,
            reason,
        },
        SolidError::PreparationRequired { .. } => Error::Exception,
        // Duplicate cleanup's uncertified orientation must retain its actual reason.
        // Other mass-property failures keep their existing mapping below.
        e if matches!(e.mass_failure(), Some(MassFailure::MeshVolumeSignUncertain)) => {
            Error::Refused {
                operation: e.operation(),
                reason: MassFailure::MESH_VOLUME_SIGN_UNCERTAIN_REASON,
            }
        }
        // a Boolean of two solids that kept faces bounding no material (#31708)
        e if matches!(
            e.boolean_failure(),
            Some(BooleanFailure::ResultBoundsNoMaterial)
        ) =>
        {
            Error::ResultBoundsNoMaterial
        }
        // face building that finds no radial sector of an edge for a new face's edge use, by its
        // name: a generic failure still, which the callers that retry a bare status retry
        e if matches!(
            e.topology_failure(),
            Some(TopologyFailure::NoSectorForNewEdgeuse)
        ) =>
        {
            Error::NoSectorForNewEdgeuse
        }
        // a union that left one of the solids open to the outside, by its name: a generic
        // failure still
        e if matches!(e.boolean_failure(), Some(BooleanFailure::SolidLeaks { .. })) => {
            Error::SolidLeaks {
                by_rule: matches!(
                    e.boolean_failure(),
                    Some(BooleanFailure::SolidLeaks { by_rule: true, .. })
                ),
            }
        }
        // a Boolean whose result face's loops touch within the tolerance (#33627)
        e if matches!(e.boolean_failure(), Some(BooleanFailure::FaceLoopsTouch)) => {
            Error::Refused {
                operation: e.operation(),
                reason: BooleanFailure::FACE_LOOPS_TOUCH,
            }
        }
        // a Boolean along an edge of a screw-swept wall longer than half a turn, which the merge
        // was measured to classify wrong (`screw_edge_run`)
        e if matches!(
            e.boolean_failure(),
            Some(BooleanFailure::ScrewWallEdgeRun { .. })
        ) =>
        {
            Error::Refused {
                operation: e.operation(),
                reason: BooleanFailure::SCREW_WALL_EDGE_RUN,
            }
        }
        // an operand self-intersects: two non-adjacent faces cross transversely
        e if matches!(
            e.boolean_failure(),
            Some(BooleanFailure::OperandSelfIntersects { .. })
        ) =>
        {
            match e.boolean_failure() {
                Some(&BooleanFailure::OperandSelfIntersects {
                    face_a,
                    face_b,
                    in_other,
                    at,
                }) => Error::OperandSelfIntersects {
                    face_a: face_a.index() as usize,
                    face_b: face_b.index() as usize,
                    in_other,
                    at: [at.x, at.y, at.z],
                },
                _ => Error::Status(e.sm_status().unwrap_or(SM_ERR)),
            }
        }
        // a Boolean whose intersection loop is left open across the cut, by its type
        e if matches!(
            e.boolean_failure(),
            Some(
                BooleanFailure::EdgeMergeOverreaches { .. }
                    | BooleanFailure::LoopLeftOpenAcrossCut { .. }
            )
        ) =>
        {
            // an edge of the intersection left out before the refusal (#35699)
            let edge_left_out = std::iter::successors(Some(&e), |e| e.cause()).any(|c| {
                matches!(
                    c.boolean_failure(),
                    Some(BooleanFailure::IntersectionEdgeLeftOut)
                )
            });
            match e.boolean_failure() {
                Some(&BooleanFailure::EdgeMergeOverreaches { needed, limit }) => {
                    Error::LoopLeftOpen(OpenLoop::EdgeOverreaches {
                        needed,
                        limit,
                        edge_left_out,
                    })
                }
                Some(&BooleanFailure::LoopLeftOpenAcrossCut {
                    misplaced: Some(at),
                    ..
                }) => Error::LoopLeftOpen(OpenLoop::PieceMisplaced {
                    at: [at.x, at.y, at.z],
                }),
                Some(&BooleanFailure::LoopLeftOpenAcrossCut {
                    face,
                    edge,
                    in_other,
                    ..
                }) => Error::LoopLeftOpen(OpenLoop::SectorsDisagree {
                    face: face.index(),
                    edge: edge.index(),
                    in_other,
                    edge_left_out,
                }),
                _ => Error::Status(e.sm_status().unwrap_or(SM_ERR)),
            }
        }
        // compute_point_parameters' ambiguous point solve, by its type: the status stays `SM_ERR`
        // (the table in `error/intersect.rs`), the count travels with it
        e if matches!(
            e.intersect_failure(),
            Some(IntersectFailure::NotOneFoot { .. })
        ) =>
        {
            let Some(IntersectFailure::NotOneFoot { found }) = e.intersect_failure() else {
                unreachable!("matched above")
            };
            Error::NotOneFoot { found: *found }
        }
        // The surface builder wraps the sweep routine's refusal. Only this cause
        // identifies a degree-one path the routine cannot follow (#31048).
        e if matches!(
            e.nurbs_failure(),
            Some(NurbsFailure::BSpline(BSplineFailure::RoutineFailed))
        ) && matches!(
            e.cause().and_then(SolidError::nurbs_failure),
            Some(NurbsFailure::BentLinearTrajectory)
        ) =>
        {
            Error::Refused {
                operation: e.operation(),
                reason: NurbsFailure::BENT_LINEAR_TRAJECTORY_REASON,
            }
        }
        // a turn about an axis square to the profile, a loft between sections with different
        // numbers of loops (#31048) and an extrusion within the tolerance (#37262): the kernel
        // names them, so they are not a bare status
        e if matches!(
            e.primitive_failure(),
            Some(
                PrimitiveFailure::AxisNormalToProfile
                    | PrimitiveFailure::SectionLayersDiffer { .. }
                    | PrimitiveFailure::SweepDistanceTooSmall { .. }
                    | PrimitiveFailure::TurnClosesInsideTolerance { .. }
            )
        ) =>
        {
            match e.primitive_failure() {
                Some(&PrimitiveFailure::SweepDistanceTooSmall {
                    distance,
                    tolerance,
                }) => Error::SweepDistanceTooSmall {
                    distance,
                    tolerance,
                },
                Some(&PrimitiveFailure::SectionLayersDiffer { first, this }) => {
                    Error::SectionLayersDiffer { first, this }
                }
                Some(&PrimitiveFailure::TurnClosesInsideTolerance {
                    angle,
                    distance,
                    gap,
                    tolerance,
                    builds,
                }) => Error::TurnClosesInsideTolerance {
                    angle,
                    distance,
                    gap,
                    tolerance,
                    builds,
                },
                _ => Error::AxisNormalToProfile,
            }
        }
        e if matches!(
            e.primitive_failure(),
            Some(
                PrimitiveFailure::PointNotFinite
                    | PrimitiveFailure::WireCurveEndpointNotFinite
                    | PrimitiveFailure::WireCurveLengthNotProved
                    | PrimitiveFailure::WireCurveTooShort
                    | PrimitiveFailure::WireHasNoCurves
                    | PrimitiveFailure::WireNotConnected
            )
        ) =>
        {
            let reason = match e.primitive_failure() {
                Some(PrimitiveFailure::PointNotFinite) => "point coordinate is not finite",
                Some(PrimitiveFailure::WireCurveEndpointNotFinite) => {
                    "wire curve endpoint is not finite"
                }
                Some(PrimitiveFailure::WireCurveLengthNotProved) => {
                    "wire curve length could not be proved greater than tolerance"
                }
                Some(PrimitiveFailure::WireCurveTooShort) => "wire curve is shorter than tolerance",
                Some(PrimitiveFailure::WireHasNoCurves) => "a wire requires at least one curve",
                _ => "wire curves do not form a connected chain",
            };
            Error::Refused {
                operation: e.operation(),
                reason,
            }
        }
        // the kernel's statuses (Upstream, Failed, the refusals the families map further), and any
        // kind the kernel adds by the status it stands for
        e => match e.blend_failure() {
            // a blend certificate that ran out of its work budget: a refusal of its own
            Some(&BlendFailure::NotCertified { halvings, stations }) => {
                Error::BlendNotCertified { halvings, stations }
            }
            _ => Error::Status(e.sm_status().unwrap_or(SM_ERR)),
        },
    }
}

/// True when the kernel error `e` means the call gave no answer on its input, so a caller
/// that skips an entity when a call fails may skip it (`session::answer`, and a client's calls
/// that skip an entity when the call fails): `e` is an operation failure
/// ([`SolidError::is_operation_failure`]: a typed failure, a status not typed yet or a
/// refused blend), and nothing in its cause chain ([`SolidError::cause`]) is a solidcore-side
/// failure ([`SolidError::is_port_failure`]), a stop the caller asked for
/// ([`SolidError::is_cancelled`]: cancelled or out of fuel) or a blend certificate that spent
/// its work budget ([`SolidError::is_not_certified`]). Those say a call was unported, the
/// caller stopped it or the work was given up, not what the operation answers on its input, so
/// the caller's call fails with them.
///
/// It decides on the error's variants and kinds, not on its status number (RFC 0024 §7.3,
/// step A; an `Upstream`'s kind comes from its code, but no status maps to a port-failure
/// kind), and answers as `is_status_answer()` with no certificate past its budget in the chain
/// did.
#[must_use]
pub fn is_no_answer(e: &SolidError) -> bool {
    e.is_operation_failure()
        && !e.is_port_failure()
        && !std::iter::successors(Some(e), |e| e.cause())
            .any(|c| c.is_cancelled() || c.is_not_certified())
}

/// The kernel's refusal of an extrusion within its tolerance, as [`Error::SweepDistanceTooSmall`]
/// (#37262), for a caller that runs the kernel's drafted extrusion or sweep itself; `None` for
/// any other error.
#[must_use]
pub fn sweep_too_small(e: &SolidError) -> Option<Error> {
    use solidcore::error::primitive::PrimitiveFailure;
    match e.primitive_failure() {
        Some(&PrimitiveFailure::SweepDistanceTooSmall {
            distance,
            tolerance,
        }) => Some(Error::SweepDistanceTooSmall {
            distance,
            tolerance,
        }),
        _ => None,
    }
}

/// The status a caller whose own error still has a status variant passes on for the kernel
/// error `e`, or `None` when it types `e` itself. This is the mapping SolidCraft's
/// `smlib::core::blend::status` does with the kernel error in hand, so the caller reads it here
/// instead of naming `SolidError::Upstream`, `sm_status` and `is_status_answer` (RFC 0024 §7.2
/// item 3, §7.3 item 4):
///
/// - an [`SolidError::Upstream`]: its code;
/// - a failure of a family that replaced a status its routine returned (a B-spline method's;
///   an intersection, primitive, mass-property, healing, geometry-utility, query, topology or
///   surface routine's; a sweep, curve or offset routine's that replaced one): its status;
/// - a failure of the Boolean engine (a `boolean::` stage) that is a status answer
///   ([`SolidError::is_status_answer`]): its status. A stage that failed because a call is not
///   ported, or because it was cancelled, is not one.
///
/// A blend failure that [`crate::blend::failure`] types gives `None`, because the caller takes
/// that first. This function goes when the status variant goes (RFC 0024 §7.4).
#[must_use]
pub fn passed_status(e: &SolidError) -> Option<i32> {
    use solidcore::error::{
        curve::CurveFailure, nurbs::NurbsFailure, offset::OffsetFailure, sweep::SweepFailure,
        SM_ERR,
    };
    if crate::blend::failure(e).is_some() {
        return None;
    }
    if let SolidError::Upstream { code, .. } = e {
        return Some(*code);
    }
    let stands_for_status = matches!(e.nurbs_failure(), Some(NurbsFailure::BSpline(_)))
        || e.intersect_failure().is_some()
        || e.primitive_failure().is_some()
        || e.mass_failure().is_some()
        || e.heal_failure().is_some()
        || e.geom_failure().is_some()
        || e.sweep_failure()
            .is_some_and(SweepFailure::replaces_upstream_status)
        || e.query_failure().is_some()
        || e.topology_failure().is_some()
        || e.curve_failure()
            .is_some_and(CurveFailure::replaces_upstream_status)
        || e.surface_failure().is_some()
        || e.offset_failure()
            .is_some_and(OffsetFailure::replaces_upstream_status);
    if stands_for_status {
        return Some(e.sm_status().unwrap_or(SM_ERR));
    }
    let boolean = matches!(e, SolidError::Failed(f) if f.operation.starts_with("boolean::"));
    if boolean && e.is_status_answer() {
        return e.sm_status();
    }
    None
}

/// True where the kernel error `e` is a profile across its axis: the kernel's
/// `PrimitiveFailure::AxisInsideFace`, or an upstream status 1025 (`SM_ERR_AXIS_INSIDE_FACE`).
/// It answers as [`Error::is_axis_inside_face`] does on [`status`]`(e)`, for a caller that maps
/// the kernel error itself (SolidCraft's `smlib::core::blend::status`), so it can tell the case
/// without naming `SolidError::Upstream` or the status (RFC 0024 §7.2 item 2, §7.3 items 2
/// and 4).
#[must_use]
pub fn is_axis_inside_face(e: &SolidError) -> bool {
    use solidcore::error::{primitive::PrimitiveFailure, SM_ERR_AXIS_INSIDE_FACE};
    matches!(
        e.primitive_failure(),
        Some(PrimitiveFailure::AxisInsideFace)
    ) || matches!(
        e,
        SolidError::Upstream {
            code: SM_ERR_AXIS_INSIDE_FACE,
            ..
        }
    )
}

/// The kernel-to-ops typing of the two primitive refusals ops names (#31048).
#[cfg(test)]
mod named_primitive_refusal_tests {
    use super::{status, Error};
    use solidcore::error::{primitive::PrimitiveFailure, Failure, Reason};

    fn typed(failure: PrimitiveFailure) -> Error {
        status(
            Failure::new(
                "primitive::primitive_creation::p3",
                Reason::Primitive(failure),
            )
            .into_error(),
        )
    }

    #[test]
    fn a_turn_closing_inside_the_tolerance_at_some_corners_is_refused_by_name() {
        let e = typed(PrimitiveFailure::TurnClosesInsideTolerance {
            angle: 359.9999,
            distance: 10.0,
            gap: 1.75e-5,
            tolerance: 2e-5,
            builds: 359.999885,
        });
        assert_eq!(
            e,
            Error::TurnClosesInsideTolerance {
                angle: 359.9999,
                distance: 10.0,
                gap: 1.75e-5,
                tolerance: 2e-5,
                builds: 359.999885,
            }
        );
        assert!(!e.is_generic_kernel_failure());
        assert_eq!(
            e.to_string(),
            "turning 359.9999 degrees brings a profile edge 10 from the axis back 0.0000175 from \
             where it started, within the tolerance 0.00002: turn at most 359.999885 degrees \
             either way, or a whole turn"
        );
        let turned_back = typed(PrimitiveFailure::TurnClosesInsideTolerance {
            angle: -0.0001,
            distance: 10.0,
            gap: 1.75e-5,
            tolerance: 2e-5,
            builds: -0.000115,
        });
        assert_eq!(
            turned_back.to_string(),
            "turning -0.0001 degrees brings a profile edge 10 from the axis back 0.0000175 from \
             where it started, within the tolerance 0.00002: turn at least 0.000115 degrees either \
             way"
        );
    }

    #[test]
    fn a_turn_square_to_its_profile_is_refused_by_name_not_as_a_bare_status() {
        let e = typed(PrimitiveFailure::AxisNormalToProfile);
        assert_eq!(e, Error::AxisNormalToProfile);
        assert!(!e.is_generic_kernel_failure());
        assert!(
            e.to_string().contains("square to the profile's plane"),
            "{e}"
        );
    }

    #[test]
    fn a_loft_between_sections_with_different_loop_counts_says_how_many() {
        let e = typed(PrimitiveFailure::SectionLayersDiffer { first: 2, this: 1 });
        assert_eq!(e, Error::SectionLayersDiffer { first: 2, this: 1 });
        assert!(!e.is_generic_kernel_failure());
        assert!(
            e.to_string().contains("2 in the first, 1 in this one"),
            "{e}"
        );
    }

    #[test]
    fn an_extrusion_within_the_tolerance_says_both_lengths() {
        let e = typed(PrimitiveFailure::SweepDistanceTooSmall {
            distance: 9e-6,
            tolerance: 1e-5,
        });
        assert_eq!(
            e,
            Error::SweepDistanceTooSmall {
                distance: 9e-6,
                tolerance: 1e-5,
            }
        );
        assert!(!e.is_generic_kernel_failure());
        assert!(
            e.to_string().starts_with(
                "the distance 0.000009 mm is too small: it must be more than 0.00001 mm"
            ),
            "{e}"
        );
    }

    #[test]
    fn the_other_primitive_refusals_keep_their_status() {
        assert!(typed(PrimitiveFailure::AxisInsideFace).is_axis_inside_face());
        assert!(typed(PrimitiveFailure::SectionLoopNoInterval).is_generic_kernel_failure());
    }
}

/// The kernel-to-ops typing of `compute_point_parameters`' ambiguous point solve: the typed
/// refusal carries its count and keeps its status; the `union_all` retry in SolidCraft fires on
/// it and on nothing else.
#[cfg(test)]
mod not_one_foot_tests {
    use super::{status, Error};
    use solidcore::error::{intersect::IntersectFailure, Failure, Reason};

    #[test]
    fn the_kernel_refusal_becomes_the_typed_error() {
        let e = Failure::new(
            "intersect::compute_point_parameters",
            Reason::Intersect(IntersectFailure::NotOneFoot { found: 2 }),
        )
        .into_error();
        let typed = status(e);
        assert_eq!(typed, Error::NotOneFoot { found: 2 });
        assert_eq!(
            typed.to_string(),
            "a classification found 2 nearest points on the face's surface, where one is needed"
        );
    }

    #[test]
    fn result_bounds_no_material_becomes_the_typed_error() {
        let e = Failure::new(
            "boolean::api_brep::boolean",
            Reason::Boolean(solidcore::error::boolean::BooleanFailure::ResultBoundsNoMaterial),
        )
        .into_error();
        let typed = status(e);
        assert_eq!(typed, Error::ResultBoundsNoMaterial);
        assert!(!typed.is_generic_kernel_failure());
        assert_eq!(
            typed.to_string(),
            solidcore::error::boolean::BooleanFailure::RESULT_BOUNDS_NO_MATERIAL
        );
    }
}

/// tangency-labs/solidcraft#31451: which lengths read alike once written to six decimals.
#[cfg(test)]
mod length_tests {
    use super::reads_alike;

    #[test]
    fn lengths_read_alike_to_six_decimals() {
        for alike in [(5.0, 5.0), (4.999_999_9, 5.0), (3_999.999_999_9, 4_000.0)] {
            assert!(reads_alike(alike.0, alike.1), "{alike:?}");
        }
        for apart in [(4.999_999, 5.0), (4.999, 5.0), (3_999.999, 4_000.0)] {
            assert!(!reads_alike(apart.0, apart.1), "{apart:?}");
        }
    }
}

/// solidcraft#27213: a shell's no-room refusal reads its lengths to six decimals, once, and
/// says which of its three answers the search gave; its name stays `NoRoom`.
#[cfg(test)]
mod wall_room_tests {
    use super::Error;

    #[test]
    fn a_wall_with_no_room_reads_its_sizes() {
        let e = |deepest, unproved| Error::WallLeavesNoRoom {
            wall: 12.5 - 4e-5,
            needs: 12.5 + 1e-5,
            deepest,
            unproved,
        };
        let head = "the room test could not certify a cavity: a wall of 12.49996 needs a point more than 12.50001 in from the faces it is offset from";
        assert_eq!(
            e(Some(12.5), false).to_string(),
            format!("{head}; the deepest point the search found is 12.5 in")
        );
        assert_eq!(
            e(Some(12.50002), true).to_string(),
            format!("{head}; a point 12.50002 in was found, but its distance was not proved")
        );
        assert_eq!(
            e(None, false).to_string(),
            format!("{head}; the search reached no point inside")
        );
        assert_eq!(e(None, false).name(), Error::NoRoom.name());
        assert_eq!(
            Error::WallLeavesNoRoom {
                wall: 2500.0,
                needs: 2500.00005,
                deepest: Some(0.0),
                unproved: false
            }
            .to_string(),
            "the room test could not certify a cavity: a wall of 2500 needs a point more than 2500.00005 in from the faces it is offset from; the deepest point the search found is 0 in"
        );
    }
}

#[cfg(test)]
mod datum_tests {
    use super::{status, Error};
    use crate::datum::DatumRefusal;
    use solidcore::error::datum::DatumFailure;
    use solidcore::error::{Failure, Reason};

    #[test]
    fn a_datum_refusal_arrives_typed() {
        let e = Failure::new(
            "geom::datum::test",
            Reason::Datum(DatumFailure::ParallelPlanes),
        )
        .into_error();
        assert_eq!(status(e), Error::Datum(DatumRefusal::ParallelPlanes));
    }

    #[test]
    fn a_development_refusal_arrives_typed() {
        use solidcore::develop::DevelopFailure;
        let e = Failure::new(
            "develop::test",
            Reason::Develop(DevelopFailure::NotExactClass),
        )
        .into_error();
        assert_eq!(
            status(e),
            Error::Develop(crate::develop::DevelopRefusal {
                face: None,
                why: DevelopFailure::NotExactClass,
            })
        );
    }
}

/// [`is_no_answer`] and [`Error::is_generic_kernel_failure`] name variants, never a status
/// number (RFC 0024 §7.2, §7.3 step A). [`Error::is_axis_inside_face`] stands in for one
/// status number, 1025, until the status leaves the error (§7.4).
#[cfg(test)]
mod no_answer_tests {
    use super::{is_no_answer, status, Error, UncertifiedWhy};
    use solidcore::blend::round_room::RoundRefusal;
    use solidcore::error::blend::{BlendFailure, BlendRefusal, FitKind, FitSize, NoRoomReason};
    use solidcore::error::{
        boolean::BooleanFailure, curve::CurveFailure, datum::DatumFailure,
        defeature::DefeatureFailure, fill::FillFailure, geom::GeomFailure, heal::HealFailure,
        intersect::IntersectFailure, mass::MassFailure, nurbs::NurbsFailure, offset::OffsetFailure,
        primitive::PrimitiveFailure, query::QueryFailure, surface::SurfaceFailure,
        sweep::SweepFailure, threads::ThreadFailure, topology::TopologyFailure, Failure, Reason,
        SM_ERR, SM_ERR_INVALID_INPUT,
    };
    use solidcore::surface::extend::ExtendRefusal;
    use solidcore::topology::{EdgeId, FaceId, RegionId};
    use solidcore::{EntityRef, SolidError};

    const OP: &str = "op";

    /// The rule `session::answer` applied before [`is_no_answer`]: an error that stands for a
    /// status ([`SolidError::is_status_answer`]) with no certificate past its budget in its
    /// cause chain.
    fn by_status(e: &SolidError) -> bool {
        e.is_status_answer()
            && !std::iter::successors(Some(e), |e| e.cause()).any(SolidError::is_not_certified)
    }

    /// One error of every [`SolidError`] variant.
    fn one_per_variant() -> Vec<SolidError> {
        let (edge, face) = (EdgeId::from_index(3), FaceId::from_index(4));
        vec![
            SolidError::invalid_input(OP, "x"),
            SolidError::NotFound {
                operation: OP,
                entity: EntityRef::Face(face),
            },
            SolidError::Degenerate {
                operation: OP,
                entity: None,
            },
            SolidError::NotConverged {
                operation: OP,
                iterations: 9,
            },
            SolidError::UnsureRegion {
                operation: OP,
                region: RegionId::from_index(1),
            },
            SolidError::Unsupported {
                operation: OP,
                reason: "x",
            },
            SolidError::FaceTrimsUnavailable {
                operation: OP,
                entity: EntityRef::Face(face),
            },
            SolidError::Upstream {
                operation: OP,
                code: SM_ERR,
                entity: None,
            },
            SolidError::port_invariant(OP, "owner"),
            SolidError::PreparationRequired { operation: OP },
            SolidError::cancelled(OP),
            SolidError::OutOfFuel {
                operation: OP,
                spent: 11,
                limit: 10,
            },
            SolidError::FilletRefused {
                operation: OP,
                code: SM_ERR,
                entity: Some(EntityRef::Edge(edge)),
                reason: Some(NoRoomReason::RailLeavesFace),
                fit: FitSize {
                    size: 3.0,
                    edge: Some(edge),
                    kind: FitKind::Radius,
                },
            },
            Failure::new(OP, Reason::Failed("x")).into_error(),
            BlendRefusal::RoundTooSmall {
                edge,
                turn: 0.1,
                tolerance: 1e-6,
                smallest_radius: 1e-5,
            }
            .error(OP, SM_ERR_INVALID_INPUT),
            SolidError::RoundRefused {
                operation: OP,
                code: SM_ERR,
                refusal: RoundRefusal::LawRadiusUnusable {
                    at: 2.0,
                    radius: f64::INFINITY,
                },
            },
            SolidError::ExtendRefused {
                operation: OP,
                refusal: ExtendRefusal::WeightVanishes,
                distance: Some(1.0),
            },
            SolidError::DefinitionNotCertified {
                operation: OP,
                face: EntityRef::Face(face),
                eps: 1e-9,
            },
            SolidError::unported("X::y", "geom.x"),
            SolidError::MeshTopology {
                open: 1,
                nonmanifold: 0,
                inconsistent: 0,
                start: [0.0; 3],
                end: [1.0, 0.0, 0.0],
            },
        ]
    }

    /// One typed failure of every failure area ([`Reason`]), and the certificate past its
    /// budget.
    fn one_per_area() -> Vec<SolidError> {
        let typed = |reason: Reason| Failure::new(OP, reason).into_error();
        vec![
            typed(Reason::Failed("x")),
            typed(Reason::Offset(OffsetFailure::LaminaEdgeOtherSide)),
            typed(Reason::Nurbs(NurbsFailure::Knots)),
            typed(Reason::Boolean(BooleanFailure::CoincidenceUnresolved)),
            typed(Reason::Defeature(DefeatureFailure::LoopNotPlanar)),
            typed(Reason::Intersect(IntersectFailure::NotOneFoot { found: 2 })),
            typed(Reason::Primitive(PrimitiveFailure::AxisInsideFace)),
            typed(Reason::Sweep(SweepFailure::BaseCurveEndsCoincide)),
            typed(Reason::Mass(MassFailure::MeshVolumeSignUncertain)),
            typed(Reason::Heal(HealFailure::ChangesStillTracked)),
            typed(Reason::Geom(GeomFailure::BoxNotSetUp)),
            typed(Reason::Curve(CurveFailure::AuxiliaryVectorZero)),
            typed(Reason::Datum(DatumFailure::ParallelPlanes)),
            typed(Reason::Develop(
                solidcore::develop::DevelopFailure::NotExactClass,
            )),
            typed(Reason::Query(QueryFailure::BoundOverflows)),
            typed(Reason::Topology(TopologyFailure::AllocationFailed)),
            typed(Reason::Surface(SurfaceFailure::AngleNotMeasured)),
            typed(Reason::Blend(BlendFailure::BevelVertexNotFilleted)),
            typed(Reason::Blend(BlendFailure::NotCertified {
                halvings: 4,
                stations: 64,
            })),
            typed(Reason::Fill(FillFailure::NoTouchingLine)),
            typed(Reason::Threads(ThreadFailure::NotFinite { what: "x" })),
            typed(Reason::FootPastDomainEnd {
                support: 0,
                s: [0.0, 1.0],
                uv: [[0.0, 2.0], [0.0, 1.0]],
                domain: [[0.0, 1.0], [0.0, 1.0]],
            }),
            typed(Reason::EdgeOffItsFaces {
                gap: 1e-3,
                bound: 1e-4,
                tolerance: 1e-5,
            }),
            // an invalid input built as a typed failure carries a status, unlike
            // `SolidError::InvalidInput`
            Failure::new(OP, Reason::Failed("x"))
                .with_status(SM_ERR_INVALID_INPUT)
                .into_error(),
        ]
    }

    /// Each error of [`one_per_variant`] and [`one_per_area`] as the cause of a typed stage
    /// failure, one and two stages down: what the chain holds decides, not the outer error.
    fn chained(errors: &[SolidError]) -> Vec<SolidError> {
        let stage = |cause: SolidError| {
            Failure::new("stage", Reason::Failed("the stage failed"))
                .caused_by(cause)
                .into_error()
        };
        errors
            .iter()
            .flat_map(|e| [stage(e.clone()), stage(stage(e.clone()))])
            .collect()
    }

    #[test]
    fn no_answer_names_the_variants_and_answers_as_the_status_rule() {
        let mut errors = one_per_variant();
        errors.extend(one_per_area());
        errors.extend(chained(&errors.clone()));
        let (mut answers, mut not) = (0, 0);
        for e in &errors {
            assert_eq!(is_no_answer(e), by_status(e), "{e:?}");
            if is_no_answer(e) {
                answers += 1;
            } else {
                not += 1;
            }
        }
        // both sides are reached, so the equality is not a vacuous one
        assert!(answers > 0 && not > 0, "{answers} no-answers, {not} others");
    }

    #[test]
    fn a_stop_an_unported_call_or_a_spent_certificate_is_not_a_missing_answer() {
        let stage = |cause: SolidError| {
            Failure::new("stage", Reason::Failed("the stage failed"))
                .caused_by(cause)
                .into_error()
        };
        assert!(is_no_answer(&stage(SolidError::invalid_input(OP, "x"))));
        for cause in [
            SolidError::cancelled(OP),
            SolidError::OutOfFuel {
                operation: OP,
                spent: 2,
                limit: 1,
            },
            SolidError::unported("X::y", "geom.x"),
            SolidError::port_invariant(OP, "owner"),
            SolidError::blend(
                OP,
                BlendFailure::NotCertified {
                    halvings: 4,
                    stations: 64,
                },
            ),
        ] {
            assert!(!is_no_answer(&stage(cause.clone())), "{cause:?}");
        }
        // a spent certificate in the middle of the chain counts, not only at its root
        let mid = Failure::new(
            OP,
            Reason::Blend(BlendFailure::NotCertified {
                halvings: 4,
                stations: 64,
            }),
        )
        .caused_by(SolidError::invalid_input(OP, "x"))
        .into_error();
        assert!(!is_no_answer(&stage(mid.clone())), "{mid:?}");
        assert_eq!(is_no_answer(&stage(mid.clone())), by_status(&stage(mid)));
    }

    /// #13832: a corner no setback builds is a blend without room to every caller that goes on
    /// from one, and says the corner and the cause.
    #[test]
    fn a_corner_no_setback_builds_is_no_room_and_names_its_cause() {
        let e = |vertex, why| Error::SetbackUncertified {
            vertex,
            at: None,
            why,
        };
        assert!(Error::NoRoom.is_no_room());
        assert!(e(Some(2), UncertifiedWhy::ConvexFill).is_no_room());
        assert!(!Error::Argument.is_no_room());
        assert_eq!(
            e(Some(2), UncertifiedWhy::ConvexFill).to_string(),
            "no setback tried builds the corner at vertex 2: no patch tried is certified to be convex"
        );
        assert_eq!(
            e(None, UncertifiedWhy::RailsReach { reach: 4.5 }).to_string(),
            "no setback tried builds the corner: no patch tried is certified within the setbacks that the corner at the other end of an edge limits to 4.5"
        );
    }

    /// The two causes a caller acts on that are still a status number, and the status a caller
    /// passes on: each true of its own number alone, bare or, for a failed operation, on a blend
    /// failure, and none of a typed refusal.
    #[test]
    #[allow(deprecated)] // the predicates are tested on the variant they stand in for
    fn a_rejected_input_and_a_failed_operation_are_told_by_their_own_status() {
        let blend = |status| Error::BlendFailed {
            class: solidcore::error::ErrorKind::Failed,
            status,
            phrase: "x".into(),
        };
        for code in [SM_ERR, SM_ERR_INVALID_INPUT, 1006, 1025, -1, 0] {
            let bare = Error::Status(code);
            assert_eq!(bare.passed_status(), Some(code));
            assert_eq!(
                bare.is_input_rejected_without_reason(),
                code == SM_ERR_INVALID_INPUT
            );
            assert_eq!(bare.is_failed_operation(), code == SM_ERR);
            assert_eq!(blend(code).passed_status(), None);
            assert!(!blend(code).is_input_rejected_without_reason());
            assert_eq!(blend(code).is_failed_operation(), code == SM_ERR);
        }
        // named by where the kernel stopped, and still a failed operation
        let named = Error::NoSectorForNewEdgeuse;
        assert!(named.is_failed_operation() && !named.is_input_rejected_without_reason());
        assert_eq!(named.passed_status(), None);
        let refused = Error::Refused {
            operation: OP,
            reason: "x",
        };
        for e in [refused, Error::NoRoom, Error::NotSolid, Error::Cancelled] {
            assert_eq!(e.passed_status(), None, "{e:?}");
            assert!(!e.is_input_rejected_without_reason(), "{e:?}");
            assert!(!e.is_failed_operation(), "{e:?}");
        }
    }

    #[test]
    #[allow(deprecated)] // the predicate is tested on the variant it stands in for
    fn a_generic_kernel_failure_is_the_status_variant_and_nothing_else() {
        assert!(Error::Status(SM_ERR).is_generic_kernel_failure());
        assert!(Error::Status(SM_ERR_INVALID_INPUT).is_generic_kernel_failure());
        for e in [
            Error::Argument,
            Error::NoRoom,
            Error::Empty,
            Error::Cancelled,
            Error::Refused {
                operation: OP,
                reason: "x",
            },
        ] {
            assert!(!e.is_generic_kernel_failure(), "{e:?}");
        }
        // a status not typed yet passes through ops as one; input the kernel refuses does not
        let upstream = SolidError::Upstream {
            operation: OP,
            code: SM_ERR,
            entity: None,
        };
        assert!(status(upstream).is_generic_kernel_failure());
        assert!(!status(SolidError::invalid_input(OP, "x")).is_generic_kernel_failure());
    }

    /// The kernel's face building stopped at an edge (`NoSectorForNewEdgeuse`) is named, and is
    /// still a generic kernel failure standing for `SM_ERR`, as the bare status it replaced; a
    /// bare status stands for its own number, and a named refusal for none.
    #[test]
    #[allow(deprecated)] // the status variant's number is read through the new accessor
    fn no_sector_for_a_new_edge_use_is_named_and_stands_for_sm_err() {
        let kernel = Failure::new(
            "topology::brep::p6",
            Reason::Topology(TopologyFailure::NoSectorForNewEdgeuse),
        )
        .into_error();
        let named = status(kernel);
        assert_eq!(named, Error::NoSectorForNewEdgeuse);
        assert!(named.is_generic_kernel_failure());
        assert_eq!(named.generic_status(), Some(SM_ERR));
        assert_eq!(
            Error::Status(SM_ERR_INVALID_INPUT).generic_status(),
            Some(SM_ERR_INVALID_INPUT)
        );
        assert_eq!(Error::NoRoom.generic_status(), None);
    }

    /// The kernel's cause for a profile across its axis, and an upstream status 1025, are the
    /// axis cause, on the ops error and on the kernel error alike; no other status or variant is,
    /// a neighbouring status or a blend failure that carries 1025 included. The error stays what
    /// it was: a generic kernel failure whose message names the status.
    #[test]
    #[allow(deprecated)] // the predicate is tested on the variant it stands in for
    fn a_profile_across_its_axis_is_the_axis_cause_and_nothing_else() {
        use super::is_axis_inside_face;
        use solidcore::error::{
            ErrorKind, SM_ERR_AXIS_INSIDE_FACE, SM_ERR_LICENSE_EXPIRED, SM_ERR_NOT_CONVERGING,
        };
        let primitive = |f| Failure::new(OP, Reason::Primitive(f)).into_error();
        let upstream = |code| SolidError::Upstream {
            operation: OP,
            code,
            entity: None,
        };
        let axis = status(primitive(PrimitiveFailure::AxisInsideFace));
        assert!(axis.is_axis_inside_face(), "{axis:?}");
        assert!(axis.is_generic_kernel_failure(), "{axis:?}");
        assert_eq!(axis, Error::Status(SM_ERR_AXIS_INSIDE_FACE));
        assert_eq!(axis.to_string(), "solidcore failed (status 1025)");
        for e in [
            primitive(PrimitiveFailure::AxisInsideFace),
            upstream(SM_ERR_AXIS_INSIDE_FACE),
        ] {
            assert!(is_axis_inside_face(&e), "{e:?}");
            assert!(status(e).is_axis_inside_face());
        }
        let helix = PrimitiveFailure::HelixDeviates {
            deviation: 0.5,
            tolerance: 0.25,
        };
        for e in [
            primitive(helix),
            primitive(PrimitiveFailure::AxisNormalToProfile),
            SolidError::sm_err(OP),
            upstream(SM_ERR_LICENSE_EXPIRED),
            upstream(-1),
            SolidError::invalid_input(OP, "x"),
        ] {
            assert!(!is_axis_inside_face(&e), "{e:?}");
            assert!(!status(e).is_axis_inside_face());
        }
        let others = [
            Error::Status(SM_ERR_NOT_CONVERGING),
            Error::Status(SM_ERR_INVALID_INPUT),
            Error::Status(SM_ERR_LICENSE_EXPIRED),
            Error::Status(-1),
            Error::BlendFailed {
                class: ErrorKind::Failed,
                status: SM_ERR_AXIS_INSIDE_FACE,
                phrase: "x".into(),
            },
            Error::Argument,
            Error::Refused {
                operation: OP,
                reason: "x",
            },
        ];
        for e in others {
            assert!(!e.is_axis_inside_face(), "{e:?}");
        }
    }

    /// [`passed_status`] gives the statuses SolidCraft's `smlib::core::blend::status` passes on
    /// (its test `a_boolean_failure_from_another_operation_keeps_its_status` pins the same
    /// values, from the kernel's status tables), and nothing for what that mapping types itself.
    #[test]
    fn passed_status_is_the_status_the_consumer_passes_on() {
        use super::passed_status;
        use solidcore::error::nurbs::BSplineFailure;
        use solidcore::error::SM_ERR_AXIS_INSIDE_FACE;
        let upstream = SolidError::Upstream {
            operation: OP,
            code: SM_ERR_AXIS_INSIDE_FACE,
            entity: None,
        };
        assert_eq!(passed_status(&upstream), Some(1025));
        let boolean = |cause: Option<SolidError>| {
            let f = Failure::new(
                "boolean::merge::p3",
                Reason::Failed("a Boolean of the tree failed"),
            );
            match cause {
                Some(c) => f.caused_by(c),
                None => f,
            }
            .into_error()
        };
        assert_eq!(passed_status(&boolean(None)), Some(1001));
        let inner = SolidError::sm_err("test::inner");
        assert_eq!(passed_status(&boolean(Some(inner))), Some(1001));
        let unported = SolidError::unported("test::callee", "test.unit");
        assert_eq!(passed_status(&boolean(Some(unported))), None);
        let cancelled = SolidError::cancelled("test::callee");
        assert_eq!(passed_status(&boolean(Some(cancelled))), None);
        let intersect = |f| Failure::new("intersect::point_class", f).into_error();
        let failed = IntersectFailure::Failed("no point");
        assert_eq!(passed_status(&intersect(failed)), Some(1001));
        let missing = IntersectFailure::Missing("the face's surface");
        assert_eq!(passed_status(&intersect(missing)), Some(1006));
        let primitive = |f| Failure::new("primitive::primitive_creation::p3", f).into_error();
        let axis = PrimitiveFailure::AxisInsideFace;
        assert_eq!(passed_status(&primitive(axis)), Some(1025));
        let helix = PrimitiveFailure::HelixDeviates {
            deviation: 0.5,
            tolerance: 0.25,
        };
        assert_eq!(passed_status(&primitive(helix)), Some(1021));
        let mass = Failure::new("mass::integrator", Reason::Mass(MassFailure::StepControl));
        assert_eq!(passed_status(&mass.into_error()), Some(1001));
        let heal = Failure::new(
            "heal::stitch::p1",
            Reason::Heal(HealFailure::NotYetHealable),
        );
        assert_eq!(passed_status(&heal.into_error()), Some(1040));
        let geom = |f| Failure::new("geom::matrix", Reason::Geom(f)).into_error();
        assert_eq!(passed_status(&geom(GeomFailure::CoincidentPoints)), Some(0));
        let small = GeomFailure::ToleranceTooSmall { tolerance: 0.0 };
        assert_eq!(passed_status(&geom(small)), Some(1007));
        // one failure of each other family the consumer's tests pin (crates/smlib/src/core/blend.rs)
        let op = "nurbs::b_spline_surface::p2::BSplineSurface::split_at";
        let b_spline = Failure::new(op, NurbsFailure::BSpline(BSplineFailure::ZeroAxis));
        assert_eq!(passed_status(&b_spline.into_error()), Some(1007));
        let sweep = |w| Failure::new("sweep::topology_sweep", w).into_error();
        assert_eq!(passed_status(&sweep(SweepFailure::NullTarget)), Some(1006));
        let curve =
            |c| Failure::new("curve::curve::p2::Curve::create_by_split_curve", c).into_error();
        let missing = CurveFailure::Missing("the curve's cache");
        assert_eq!(passed_status(&curve(missing)), Some(1006));
        let query = QueryFailure::InvalidValue("a vector of zero length has no direction");
        let query = Failure::new("query::edge", query).into_error();
        assert_eq!(passed_status(&query), Some(1007));
        let topology = TopologyFailure::Inconsistent("two outer loops");
        let topology = Failure::new("topology::edge", topology).into_error();
        assert_eq!(passed_status(&topology), Some(1005));
        let surface = SurfaceFailure::OutsideDomain("the point is outside the sweep");
        let surface =
            Failure::new("surface::surface::p2::Surface::step_inversion", surface).into_error();
        assert_eq!(passed_status(&surface), Some(1020));
        let offset = |o| Failure::new("offset::offset_executive::crossing_loops", o).into_error();
        assert_eq!(
            passed_status(&offset(OffsetFailure::Inconsistent("x"))),
            Some(1005)
        );
        // the refusals of those families that replaced no status
        let cap = SweepFailure::RailPastStationCap {
            asked: 1e-6,
            reached: 1e-3,
            wires: 64,
        };
        assert_eq!(passed_status(&sweep(cap)), None);
        let floor = CurveFailure::LengthBelowFloor {
            asked: 1e-12,
            floor: 1e-10,
            pieces: 8,
        };
        assert_eq!(passed_status(&curve(floor)), None);
        let folds = OffsetFailure::Folds {
            face: FaceId::from_index(1),
            distance: 2.0,
            largest: 1.0,
            at: None,
        };
        assert_eq!(passed_status(&offset(folds)), None);
        // what the consumer types itself: a stage of another family that only failed, input the
        // kernel refuses, a refusal of what is not supported or ported, a blend failure, a stop
        let offset = Failure::new(
            "offset::offset_executive::p2",
            Reason::Failed("the offset could not be built"),
        );
        for e in [
            offset.into_error(),
            SolidError::invalid_input(OP, "x"),
            SolidError::Unsupported {
                operation: OP,
                reason: "x",
            },
            SolidError::unported("X::y", "geom.x"),
            SolidError::blend(OP, BlendFailure::BevelVertexNotFilleted),
            SolidError::cancelled(OP),
        ] {
            assert_eq!(passed_status(&e), None, "{e:?}");
        }
    }
}

/// [`Error::remedy`]: every variant's remedy, as its doc comment says what a caller can do about
/// it (RFC 0024 §13).
#[cfg(test)]
mod remedy_tests {
    use super::*;
    use solidcore::error::ErrorKind;

    /// #8509: failure to certify is not a proof of a geometric wall limit.
    #[test]
    fn an_uncertified_offset_does_not_claim_a_largest_wall() {
        for (why, cause) in [
            (
                OffsetRefusal::NotCertified { distance: -0.5 },
                "its offset by -0.5 is neither proved regular nor proved to fold",
            ),
            (
                OffsetRefusal::LoopGapUncertified,
                "a bridge across a gap in its offset's loops is not certified within tolerance",
            ),
        ] {
            assert_eq!(
                why.to_string(),
                format!("{cause}; no largest wall is certified")
            );
        }
    }

    /// A resize to `size`, which meets the refusing check itself.
    fn closed(size: f64, measure: FitMeasure, bound: Bound, edge: Option<usize>) -> Remedy {
        Remedy::Resize {
            fit: Some(Fit::closed(size, measure, bound, edge)),
        }
    }

    /// A resize to short of `size`: the refusing check passes only short of it.
    fn open(size: f64, measure: FitMeasure, bound: Bound) -> Remedy {
        Remedy::Resize {
            fit: Some(Fit::open(size, measure, bound, None)),
        }
    }

    const UNSUPPORTED: Option<Remedy> = Some(Remedy::Unsupported);
    const REPORT: Option<Remedy> = Some(Remedy::Report);
    const SOME_SIZE: Option<Remedy> = Some(Remedy::Resize { fit: None });

    fn offset(why: OffsetRefusal) -> Error {
        Error::OffsetRefused { face: Some(4), why }
    }

    /// One row per variant, in the order of the enum, and a row for each part of a payload that
    /// decides the remedy (a size named or not, a dome's, an offset's or a turn's reason).
    #[allow(deprecated)] // the status variant has a remedy too: none
    fn rows() -> Vec<(Error, Option<Remedy>)> {
        use FitMeasure::{Distance, Radius, Setback, Wall};
        let p = [1.0, 2.0, 3.0];
        vec![
            (Error::Status(INVALID_INPUT), None),
            (
                Error::Refused {
                    operation: "op",
                    reason: "why",
                },
                None,
            ),
            (
                Error::MeshReductionTriangleUncertain {
                    triangle: 1,
                    vertices: [0, 1, 2],
                },
                None,
            ),
            (
                Error::MeshReductionBoundarySeal {
                    triangle: 1,
                    vertices: [0, 1, 2],
                },
                None,
            ),
            (Error::Argument, None),
            (Error::Mesh("why".into()), None),
            (Error::Empty, None),
            // an intersection was missed: the kernel's fault
            (Error::EmptyRefuted { at: p }, REPORT),
            // an intersection was missed: the kernel's fault
            (Error::IntersectionKeptOutside { at: p }, REPORT),
            // an intersection was missed: the kernel's fault
            (Error::UnionLostMaterial { at: p }, REPORT),
            // an intersection was missed: the kernel's fault
            (Error::ToolMissed { at: p }, REPORT),
            // an intersection was missed: the kernel's fault
            (Error::FirstBodyKept { at: p }, REPORT),
            (Error::IntersectionLeavesTool { at: p }, REPORT),
            // a piece was marked as void: the kernel's fault
            (Error::PieceLost { at: p }, REPORT),
            (Error::NotSolid, None),
            (Error::NotSolidBecause(SolidTest::NotManifold, None), None),
            // a blend's "larger than its faces allow" and a bead's "no leg builds" alike
            (Error::NoRoom, None),
            // and a blend's with the kernel's reason: it names no size either
            (
                Error::NoRoomBecause {
                    kind: FitKind::Radius,
                    why: RoomReason::RailLeavesFace,
                    said: Some("the rail leaves its face".into()),
                    at: Some(RefusedAt::Edge(p)),
                    face: None,
                },
                None,
            ),
            (
                Error::WallLeavesNoRoom {
                    wall: 2.0,
                    needs: 3.0,
                    deepest: Some(1.0),
                    unproved: false,
                },
                SOME_SIZE,
            ),
            (Error::WallsTouch, UNSUPPORTED),
            (
                Error::TooLarge {
                    size: 1.5,
                    kind: FitKind::Distance,
                    at: Some(p),
                    face: None,
                    why: None,
                    builds: true,
                    below: None,
                },
                Some(closed(1.5, Distance, Bound::AtMost, None)),
            ),
            (
                Error::TooLarge {
                    size: 1.5,
                    kind: FitKind::Chord,
                    at: None,
                    face: None,
                    why: Some(RoomReason::BallDoesNotFit),
                    builds: false,
                    below: None,
                },
                Some(closed(1.5, FitMeasure::Chord, Bound::AtMost, None)),
            ),
            // 0: the estimate was built and refused, so no size is named
            (
                Error::TooLarge {
                    size: 0.0,
                    kind: FitKind::Radius,
                    at: None,
                    face: None,
                    why: None,
                    builds: false,
                    below: None,
                },
                SOME_SIZE,
            ),
            (
                Error::BlendNotCertified {
                    halvings: 3,
                    stations: 40,
                },
                None,
            ),
            (
                Error::WallFolds {
                    largest: Some(0.5),
                    at: Some(p),
                },
                SOME_SIZE,
            ),
            (
                Error::WallFolds {
                    largest: None,
                    at: None,
                },
                SOME_SIZE,
            ),
            (Error::Unsupported("what"), UNSUPPORTED),
            // what this kernel does not build
            (Error::SectionOpen { at: p, joint: None }, UNSUPPORTED),
            (
                Error::CornerUnsupported {
                    why: None,
                    at: None,
                },
                UNSUPPORTED,
            ),
            (
                Error::FaceClosesToPoint {
                    at: Some(p),
                    walls_gap: None,
                },
                None,
            ),
            (
                Error::FaceClosesToPoint {
                    at: Some(p),
                    walls_gap: Some(0.15),
                },
                None,
            ),
            (Error::StripEdgeLeftSharp { at: Some(p) }, SOME_SIZE),
            (Error::StripEndLeftOver { at: Some(p) }, SOME_SIZE),
            (Error::ChamferUnderBoss { at: Some(p) }, SOME_SIZE),
            (Error::Dome(DomeRefusal::ReverseNotSupported), UNSUPPORTED),
            (Error::Dome(DomeRefusal::NotStar), None),
            (
                Error::TurnRefused {
                    room: false,
                    why: "why".into(),
                    at: None,
                    side_edge: None,
                    least_radius: None,
                },
                UNSUPPORTED,
            ),
            (
                Error::TurnRefused {
                    room: true,
                    why: "why".into(),
                    at: None,
                    side_edge: Some(7),
                    least_radius: Some(2.0),
                },
                None,
            ),
            (Error::CornerRefused { corner: 1 }, UNSUPPORTED),
            (
                Error::RoundsCross {
                    at: vec![p],
                    fit: Some(0.75),
                },
                Some(closed(0.75, Radius, Bound::AtMost, None)),
            ),
            (
                Error::RoundsCross {
                    at: vec![p],
                    fit: None,
                },
                SOME_SIZE,
            ),
            (
                Error::TaperEndUnsupported {
                    vertex: 2,
                    lean: Some(0.1),
                },
                UNSUPPORTED,
            ),
            (Error::FacesCloseAtBothEnds, None),
            (
                Error::RoomRunsOut {
                    at: 0.5,
                    largest: 1.25,
                },
                Some(closed(1.25, Radius, Bound::AtMost, None)),
            ),
            // a size that is not finite and positive: no size builds
            (
                Error::RoomRunsOut {
                    at: 0.5,
                    largest: f64::NAN,
                },
                None,
            ),
            (Error::NoEffect, None),
            (Error::CurveDoesNotCut, None),
            (Error::NotExact, None),
            (Error::ToolStopsShort, None),
            (
                Error::BlendsNotFollowed {
                    exact: true,
                    why: "why".into(),
                },
                UNSUPPORTED,
            ),
            (
                Error::BlendsNotFollowed {
                    exact: false,
                    why: "why".into(),
                },
                None,
            ),
            (Error::DraftCutsThrough { at: p, depth: 0.2 }, SOME_SIZE),
            (
                Error::Profile(solidcore::prism::profile::ProfileRefusal::FreeForm),
                None,
            ),
            (
                Error::Declined {
                    kind: "Declined",
                    words: "why".into(),
                },
                None,
            ),
            (Error::Degenerate, None),
            (Error::UnsureRegion { region: 3 }, None),
            (
                Error::DraftCornerRefused {
                    why: crate::sweep::CornerRefusal::WallCloses,
                    at: Some(p),
                },
                SOME_SIZE,
            ),
            (
                Error::DraftCornerRefused {
                    why: crate::sweep::CornerRefusal::Apart,
                    at: None,
                },
                UNSUPPORTED,
            ),
            (
                Error::DraftCornerRefused {
                    why: crate::sweep::CornerRefusal::NotExact,
                    at: None,
                },
                UNSUPPORTED,
            ),
            (
                Error::PathUndecided {
                    piece: 1,
                    check: crate::sweep::PathCheck::Gap,
                },
                None,
            ),
            (Error::PathGap { join: 0 }, None),
            (
                Error::SectionPastCorner {
                    piece: 1,
                    reach: 3.0,
                    radius: 2.0,
                },
                SOME_SIZE,
            ),
            (Error::BoundaryGap { join: 0, gap: 0.1 }, None),
            (
                Error::NoCrossing {
                    u: 0,
                    v: 1,
                    count: 2,
                },
                None,
            ),
            (
                Error::NetworkGap {
                    u: 0,
                    v: 1,
                    gap: 0.1,
                },
                None,
            ),
            (
                Error::Boundary(
                    solidcore::nurbs::network::NetworkSurfaceRefusal::TooManyPieces {
                        curve: curve(),
                    },
                ),
                None,
            ),
            (
                Error::BoundarySource {
                    curve: curve(),
                    problem: solidcore::nurbs::network::sources::SourceRefusal::Apart,
                },
                None,
            ),
            (Error::PastTolerance { bound: 0.1 }, None),
            (
                Error::TooFar {
                    largest: Some(4.0),
                    why: ExtendRefusal::PastPole,
                },
                Some(closed(4.0, Distance, Bound::AtMost, None)),
            ),
            (
                Error::TooFar {
                    largest: None,
                    why: ExtendRefusal::Folds,
                },
                SOME_SIZE,
            ),
            (
                Error::TooFar {
                    largest: Some(0.0),
                    why: ExtendRefusal::OverATurn,
                },
                None,
            ),
            // no way out of its own, whatever its cause has
            (
                Error::LawCornerWhereItCloses {
                    edge: 3,
                    cause: Box::new(Error::EmptyRefuted { at: p }),
                },
                None,
            ),
            (
                Error::RoundTooSmall {
                    edge: 3,
                    turn: 0.01,
                    tolerance: 1e-6,
                    smallest: -1.0,
                },
                None,
            ),
            (
                Error::OffsetPastTolerance {
                    tolerance: 0.01,
                    worst: 0.02,
                },
                None,
            ),
            (
                Error::RailPastTolerance {
                    asked: 0.01,
                    reached: 0.02,
                    wires: 64,
                },
                None,
            ),
            (Error::Exception, None),
            (
                Error::Invariant {
                    class: ErrorKind::PortInvariant,
                    defect: true,
                    operation: "op",
                    reason: "why",
                },
                REPORT,
            ),
            (
                Error::Invariant {
                    class: ErrorKind::Failed,
                    defect: true,
                    operation: "op",
                    reason: "why",
                },
                REPORT,
            ),
            (
                Error::ContactUndecided {
                    other: 0,
                    lower: 0.1,
                    upper: 0.2,
                },
                None,
            ),
            (
                Error::BandFeatureLost {
                    kind: crate::blend::BandFeatureKind::Hole,
                    at: p,
                },
                None,
            ),
            (Error::Cancelled, None),
            (
                Error::OutOfFuel {
                    op: "fillet",
                    spent: 10,
                    limit: 10,
                },
                Some(Remedy::MoreFuel),
            ),
            (Error::DefinitionNotCertified { face: 2, eps: 1e-6 }, None),
            (Error::Reentered, None),
            (Error::ChangedMeanwhile, None),
            (Error::NotOneFoot { found: 2 }, None),
            (Error::AxisNormalToProfile, None),
            (
                Error::SweepDistanceTooSmall {
                    distance: 9e-6,
                    tolerance: 1e-5,
                },
                Some(open(1e-5, Distance, Bound::AtLeast)),
            ),
            (
                Error::SweepDistanceTooSmall {
                    distance: 1.000_000_01e-5,
                    tolerance: 1e-5,
                },
                SOME_SIZE,
            ),
            (
                Error::TurnClosesInsideTolerance {
                    angle: 359.9999,
                    distance: 10.0,
                    gap: 1.75e-5,
                    tolerance: 2e-5,
                    builds: 359.999885,
                },
                SOME_SIZE,
            ),
            (Error::SectionLayersDiffer { first: 2, this: 1 }, None),
            (
                Error::LoopLeftOpen(OpenLoop::PieceMisplaced {
                    at: [1.0, 2.0, 3.0],
                }),
                None,
            ),
            (
                Error::LoopLeftOpen(OpenLoop::EdgeOverreaches {
                    needed: 0.1,
                    limit: 0.01,
                    edge_left_out: false,
                }),
                None,
            ),
            (
                Error::OperandSelfIntersects {
                    face_a: 24,
                    face_b: 35,
                    in_other: false,
                    at: [15.1415, -2.5903, 2.0],
                },
                None,
            ),
            // a Boolean of solids keeping faces with every region void: the kernel's fault
            (Error::ResultBoundsNoMaterial, REPORT),
            // face building stopped at an edge: a generic failure, no way out named
            (Error::NoSectorForNewEdgeuse, None),
            (Error::SolidLeaks { by_rule: true }, None),
            (Error::Record("why".into()), None),
            // a panic: the kernel's fault
            (Error::Internal("fillet: panicked".into()), REPORT),
            (Error::Unported("what"), UNSUPPORTED),
            (
                Error::EdgeNotBlendable {
                    edge: 3,
                    reason: Unblendable::Smooth,
                },
                None,
            ),
            (
                Error::ContinuesInto {
                    edge: 3,
                    continues_into: 8,
                },
                Some(Remedy::ChangeInput {
                    what: InputChange::AlsoBlend { edge: Some(8) },
                }),
            ),
            (
                Error::RoundTooSmall {
                    edge: 3,
                    turn: 0.01,
                    tolerance: 1e-6,
                    smallest: 0.2,
                },
                Some(closed(0.2, Radius, Bound::AtLeast, Some(3))),
            ),
            (
                Error::SeamMismatch {
                    edge: 3,
                    why: crate::surface_cvs::SeamMismatch::Unclamped { a: true },
                },
                None,
            ),
            (Error::EdgeLeftBehind { edge: 3 }, None),
            (
                Error::SetbackTooShort {
                    vertex: Some(1),
                    least: 2.5,
                    at: None,
                    builds: true,
                    rails_cross: None,
                },
                Some(closed(2.5, Setback, Bound::AtLeast, None)),
            ),
            // the fill's test refused it, under open corners where no patch is the corner
            (
                Error::SetbackTooShort {
                    vertex: Some(1),
                    least: 2.5,
                    at: None,
                    builds: false,
                    rails_cross: None,
                },
                Some(closed(2.5, Setback, Bound::AtLeast, None)),
            ),
            // past the rails' crossing: a setback must reach past `least`
            (
                Error::SetbackTooShort {
                    vertex: None,
                    least: 2.5,
                    at: None,
                    builds: false,
                    rails_cross: Some(2.5),
                },
                Some(open(2.5, Setback, Bound::AtLeast)),
            ),
            (
                Error::SetbackTooLong {
                    vertex: 1,
                    largest: 3.0,
                },
                Some(open(3.0, Setback, Bound::AtMost)),
            ),
            (
                Error::SetbackUncertified {
                    vertex: Some(1),
                    at: Some(p),
                    why: UncertifiedWhy::ConvexFill,
                },
                None,
            ),
            // the rounds' reach held the setbacks: another size may leave more
            (
                Error::SetbackUncertified {
                    vertex: Some(1),
                    at: Some(p),
                    why: UncertifiedWhy::RailsReach { reach: 3.0 },
                },
                SOME_SIZE,
            ),
            // an angle: no measure names it yet
            (
                Error::ChamferAngleTooLarge {
                    edge: 3,
                    angle: 1.2,
                    largest: 1.0,
                },
                SOME_SIZE,
            ),
            (offset(OffsetRefusal::NotCertified { distance: 1.0 }), None),
            (
                offset(OffsetRefusal::Collapses {
                    distance: -2.0,
                    radius: 1.5,
                }),
                SOME_SIZE,
            ),
            (
                offset(OffsetRefusal::WallsMeetAcross {
                    distance: 3.0,
                    largest: 2.0,
                }),
                SOME_SIZE,
            ),
            (
                offset(OffsetRefusal::LoopsCross {
                    crossing: solidcore::error::offset::LoopCrossing::LeaveNoWay,
                }),
                UNSUPPORTED,
            ),
            (
                offset(OffsetRefusal::DistanceUnresolved {
                    distance: 1e-9,
                    resolution: 1e-6,
                }),
                Some(closed(1e-6, Wall, Bound::AtLeast, None)),
            ),
            (
                offset(OffsetRefusal::ToleranceUnresolved { tolerance: 1e-14 }),
                None,
            ),
            (offset(OffsetRefusal::SeamOpened), UNSUPPORTED),
            (offset(OffsetRefusal::ExactCurveUncut), UNSUPPORTED),
            (offset(OffsetRefusal::FacesApart), UNSUPPORTED),
            (
                offset(OffsetRefusal::PastSide { largest: 0.8 }),
                Some(closed(0.8, Distance, Bound::AtMost, None)),
            ),
            (
                offset(OffsetRefusal::FaceCloses { largest: 0.4 }),
                UNSUPPORTED,
            ),
            (
                offset(OffsetRefusal::SectionOrderLost {
                    distance: 0.5,
                    limit: [0.3, 0.31],
                }),
                Some(open(0.3, Distance, Bound::AtMost)),
            ),
            // the kernel's kind `Unsupported`
            (
                offset(OffsetRefusal::DraftClosesWall { largest: 0.1 }),
                UNSUPPORTED,
            ),
            (offset(OffsetRefusal::DraftConeCloses), SOME_SIZE),
            (
                offset(OffsetRefusal::DraftBeyondHinge { largest: 0.1 }),
                SOME_SIZE,
            ),
            (
                offset(OffsetRefusal::DraftLeansPastSquare { largest: 0.2 }),
                SOME_SIZE,
            ),
            (offset(OffsetRefusal::DraftNeutralPlanePastApex), None),
            (offset(OffsetRefusal::ReachUncertified), UNSUPPORTED),
            (offset(OffsetRefusal::LoopGapUncertified), UNSUPPORTED),
            (
                offset(OffsetRefusal::LoopGapOpen {
                    beside: Some(1),
                    off: 2e-3,
                    tolerance: 1e-3,
                }),
                UNSUPPORTED,
            ),
            (
                offset(OffsetRefusal::SideMissesFace {
                    side: Some(2),
                    vertex: Some(5),
                    clear: 0.1,
                }),
                UNSUPPORTED,
            ),
            (offset(OffsetRefusal::TangentGapUncertified), UNSUPPORTED),
            (
                offset(OffsetRefusal::FeatureOverhangsOpening { at: p }),
                UNSUPPORTED,
            ),
            (
                offset(OffsetRefusal::VoidsTouch {
                    face: Some(1),
                    at: p,
                }),
                UNSUPPORTED,
            ),
            (
                offset(OffsetRefusal::SeamIncidence {
                    face: Some(1),
                    ends: 3,
                    rims: 2,
                }),
                UNSUPPORTED,
            ),
            (
                offset(OffsetRefusal::EdgeVanishes { closes: None }),
                UNSUPPORTED,
            ),
            // a joined sheet offset's own (#32027): a smaller distance keeps the face, an edge
            // three faces share no size helps
            (
                offset(OffsetRefusal::SheetFaceVanishes { distance: -21.0 }),
                SOME_SIZE,
            ),
            (
                offset(OffsetRefusal::SheetOffsetEmpty { distance: -10.0 }),
                SOME_SIZE,
            ),
            (
                offset(OffsetRefusal::SheetNonManifold { edge: Some(2) }),
                UNSUPPORTED,
            ),
            (offset(OffsetRefusal::SheetClosedBesideOpen), UNSUPPORTED),
            (
                offset(OffsetRefusal::SheetNotJoined {
                    defect: "CurveOffSheet",
                    stage: "the closedness check (S2)",
                    cause: None,
                    edge: Some(2),
                    unextended: None,
                    unextended_operation: None,
                }),
                UNSUPPORTED,
            ),
            // stopped on the kernel's own fault (a step that failed as a defect: the block
            // 100 × 60 × 20 moved in by 10, a mitre line collapsing in S2): report it
            (
                offset(OffsetRefusal::SheetNotJoined {
                    defect: "a mitre line collapsed",
                    stage: "the raw offset surface (S2)",
                    cause: Some(ErrorKind::StageFailed),
                    edge: None,
                    unextended: None,
                    unextended_operation: None,
                }),
                REPORT,
            ),
            // stopped on a kind that is no defect (a rail missing the other face's offset)
            (
                offset(OffsetRefusal::SheetNotJoined {
                    defect: "a free corner the lamina convention could not solve",
                    stage: "the raw offset surface (S2)",
                    cause: Some(ErrorKind::Unsupported),
                    edge: None,
                    unextended: None,
                    unextended_operation: None,
                }),
                UNSUPPORTED,
            ),
            // the extension is the kernel's, not a size the caller asks
            (
                offset(OffsetRefusal::NotExtended {
                    refusal: ExtendRefusal::PastPole,
                    largest: Some(0.3),
                }),
                None,
            ),
            // the kernel's kind `Unsupported`, not a defect
            (
                offset(OffsetRefusal::Unsound {
                    what: Unsoundness::GeometryUnchecked,
                }),
                UNSUPPORTED,
            ),
            (
                offset(OffsetRefusal::Phrase {
                    class: ErrorKind::Failed,
                    defect: false,
                    phrase: "why".into(),
                }),
                None,
            ),
            // a consistency check of the kernel's own that did not hold, of kind `Failed`
            (
                offset(OffsetRefusal::Phrase {
                    class: ErrorKind::Failed,
                    defect: true,
                    phrase: "why".into(),
                }),
                REPORT,
            ),
            (
                Error::BlendFailed {
                    class: ErrorKind::FilletTooLarge,
                    status: solidcore::error::SM_ERR,
                    phrase: "why".into(),
                },
                SOME_SIZE,
            ),
            (
                Error::Datum(crate::datum::DatumRefusal::ParallelPlanes),
                None,
            ),
            (
                Error::Develop(crate::develop::DevelopRefusal {
                    face: None,
                    why: solidcore::develop::DevelopFailure::NotExactClass,
                }),
                None,
            ),
        ]
    }

    fn curve() -> solidcore::nurbs::network::CurveId {
        solidcore::nurbs::network::CurveId {
            family: solidcore::nurbs::network::Family::U,
            index: 0,
        }
    }

    /// Each variant's remedy, as its doc comment says, and no variant without a row.
    #[test]
    fn every_variant_says_what_to_do_about_it() {
        let rows = rows();
        for (e, remedy) in &rows {
            assert_eq!(e.remedy(), *remedy, "{e:?}");
        }
        let said: std::collections::HashSet<_> = rows.iter().map(|(e, _)| e.variant()).collect();
        let unsaid: Vec<_> = Error::VARIANTS
            .iter()
            .filter(|v| !said.contains(*v))
            .collect();
        assert!(unsaid.is_empty(), "add a row to `rows` for {unsaid:?}");
    }

    /// A blend with no room is one with or without the kernel's reason; a refusal that names a
    /// size, and a shell's wall that leaves no room, are not.
    #[test]
    fn a_blend_with_no_room_is_one_with_its_reason_too() {
        assert!(Error::NoRoom.is_no_room());
        assert!(Error::NoRoomBecause {
            kind: FitKind::Radius,
            why: RoomReason::RunsIntoMaterial,
            said: None,
            at: None,
            face: None,
        }
        .is_no_room());
        assert!(!Error::TooLarge {
            size: 1.0,
            kind: FitKind::Radius,
            at: None,
            face: None,
            why: Some(RoomReason::RunsIntoMaterial),
            builds: false,
            below: None,
        }
        .is_no_room());
        assert!(!Error::WallLeavesNoRoom {
            wall: 2.0,
            needs: 3.0,
            deepest: None,
            unproved: false,
        }
        .is_no_room());
    }

    /// A variant that carries the kernel's kind has that kind's remedy, whatever the kind.
    #[test]
    fn a_carried_kernel_kind_gives_the_kinds_remedy() {
        for class in [
            ErrorKind::PortInvariant,
            ErrorKind::OutOfFuel,
            ErrorKind::FilletTooLarge,
            ErrorKind::TangentContinuationEnd,
            ErrorKind::RailLeavesFace,
            ErrorKind::Failed,
        ] {
            let kind = class.remedy::<usize>(None);
            let blend = Error::BlendFailed {
                class,
                status: solidcore::error::SM_ERR,
                phrase: "why".into(),
            };
            let invariant = Error::Invariant {
                class,
                defect: class.is_defect(),
                operation: "op",
                reason: "why",
            };
            let phrase = offset(OffsetRefusal::Phrase {
                class,
                defect: class.is_defect(),
                phrase: "why".into(),
            });
            for e in [blend, invariant, phrase] {
                assert_eq!(e.remedy(), kind, "{e:?}");
            }
        }
    }
}

/// An angle given in radians, as degrees to two decimals: `90°`, not `1.5707963267948966 rad`.
#[allow(
    clippy::float_arithmetic,
    reason = "message text: a unit conversion, not geometry (as `sweep::degrees`, ruled in #3145)"
)]
fn degrees(radians: f64) -> String {
    format!(
        "{}°",
        (radians * 180.0 / std::f64::consts::PI * 100.0).round() / 100.0
    )
}

/// A limit in radians, as degrees rounded down to two decimals: the limit says what fits, so a
/// value just under it (89.996°) must not read as one that does not (90°). A sliver of float
/// noise is allowed, so an exact 90° still reads `90°`.
#[allow(
    clippy::float_arithmetic,
    reason = "message text: a unit conversion, not geometry (as `sweep::degrees`, ruled in #3145)"
)]
fn degrees_down(radians: f64) -> String {
    format!(
        "{}°",
        ((radians * 180.0 / std::f64::consts::PI + 1e-9) * 100.0).floor() / 100.0
    )
}

#[cfg(test)]
mod chamfer_angle_message_tests {
    use super::{EdgeCloses, Error, OffsetRefusal};

    #[test]
    fn a_too_large_chamfer_angle_is_worded_in_degrees() {
        let e = Error::ChamferAngleTooLarge {
            edge: 1,
            angle: 100.0 * std::f64::consts::PI / 180.0,
            largest: std::f64::consts::FRAC_PI_2,
        };
        assert_eq!(
            e.to_string(),
            "the chamfer angle 100° runs past the other face: below 90° fits"
        );
    }

    /// The limit is rounded down: 89.996° fits, and must not be shown as "below 90°".
    #[test]
    fn the_limit_is_rounded_down_not_to_the_nearest() {
        let e = Error::ChamferAngleTooLarge {
            edge: 1,
            angle: 100.0 * std::f64::consts::PI / 180.0,
            largest: 89.996 * std::f64::consts::PI / 180.0,
        };
        assert!(e.to_string().ends_with("below 89.99° fits"), "{e}");
    }

    /// DM-1.1: a refused move says where the edge closes, rounded to nearest, and the bound a
    /// move below keeps it, rounded down so it never reads past the bound: of the slide in mm and
    /// of the turn in degrees. 0.4 rad is 22.918311...°, 0.3 rad 17.188733...°.
    #[test]
    fn an_edge_that_closes_names_the_slide_and_the_turn_the_move_gets_to() {
        let closes = |distance: f64, moved: [f64; 2]| EdgeCloses {
            edge: 7,
            faces: [2, 5],
            middle: [10.0, 0.0, 7.5],
            at: [0.75, 0.75],
            moved,
            distance,
            turned: [0.3, 0.3],
            angle: 0.4,
        };
        let words = |distance, moved| {
            OffsetRefusal::EdgeVanishes {
                closes: Some(Box::new(closes(distance, moved))),
            }
            .to_string()
        };
        assert_eq!(
            words(20.0, [15.0, 15.0]),
            "an edge closes to nothing: the edge through (10, 0, 7.5), between faces 2 and 5, \
             closes when the move reaches 15 mm of its 20 mm and 17.19° of its 22.92° turn (a \
             move below 15 mm and 17.18° keeps it)"
        );
        // a move that only turns says only the turn
        let turn = words(0.0, [0.0, 0.0]);
        assert!(
            turn.contains("reaches 17.19° of its 22.92° turn (a move below 17.18° keeps it)"),
            "{turn}"
        );
        // the bound is cut on the exact value: just below a six-decimal boundary it stays below
        for (moved, at, below) in [
            ([15.123_456_7, 15.123_456_8], "15.123457", "15.123456"),
            (
                [15.123_455_999_5, 15.123_455_999_6],
                "15.123456",
                "15.123455",
            ),
        ] {
            let w = words(20.5, moved);
            assert!(
                w.contains(&format!("reaches {at} mm of its 20.5 mm and"))
                    && w.contains(&format!("(a move below {below} mm and")),
                "{w}"
            );
        }
    }
}

/// #35699: a Boolean refusal whose chain ends in an edge of the intersection the Boolean left
/// out keeps ops' type and status (so the retries that read them run as before), and an open
/// loop says where it was left open.
#[cfg(test)]
mod left_out_edge_tests {
    use super::{status, Error, OpenLoop};
    use solidcore::error::boolean::BooleanFailure;
    use solidcore::error::topology::TopologyFailure;
    use solidcore::error::Failure;
    use solidcore::SolidError;

    const OP: &str = "boolean::merge::p4::manifold_boolean";

    /// `later` with the left-out edge at the root of its chain, as the merge keeps it.
    fn rooted(later: Failure) -> SolidError {
        let dropped = SolidError::topology(
            "topology::proto_topology::p2::imprint_edge_definition",
            TopologyFailure::NoFinalVertexAtEnd,
        );
        later
            .caused_by(
                Failure::new(OP, BooleanFailure::IntersectionEdgeLeftOut)
                    .caused_by(dropped)
                    .into_error(),
            )
            .into_error()
    }

    #[test]
    fn an_open_loop_after_a_left_out_edge_says_where_it_was_left_open() {
        let overreach = BooleanFailure::EdgeMergeOverreaches {
            needed: 0.1,
            limit: 0.01,
        };
        let plain = status(Failure::new(OP, overreach).into_error());
        let named = status(rooted(Failure::new(OP, overreach)));
        assert!(matches!(
            plain,
            Error::LoopLeftOpen(OpenLoop::EdgeOverreaches {
                edge_left_out: false,
                ..
            })
        ));
        assert!(matches!(
            named,
            Error::LoopLeftOpen(OpenLoop::EdgeOverreaches {
                edge_left_out: true,
                ..
            })
        ));
        assert_eq!(plain.to_string(), BooleanFailure::LOOP_LEFT_OPEN);
        assert_eq!(
            named.to_string(),
            format!(
                "{}; {}",
                BooleanFailure::LOOP_LEFT_OPEN,
                OpenLoop::EDGE_LEFT_OUT
            )
        );
        assert_eq!(
            named.is_generic_kernel_failure(),
            plain.is_generic_kernel_failure()
        );
    }

    #[test]
    fn a_bare_status_after_a_left_out_edge_stays_that_status() {
        let later = || {
            Failure::new(
                "boolean::merge::p2::make_faceuse",
                BooleanFailure::NoRadialEdgeUse,
            )
        };
        let plain = status(later().into_error());
        let named = status(rooted(later()));
        assert_eq!(named, plain);
        assert!(named.is_generic_kernel_failure());
    }
}
