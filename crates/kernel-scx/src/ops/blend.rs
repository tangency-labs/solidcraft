//! Fillets and chamfers through scx's blend (`scx_blend::blend_with`).
//!
//! Each kernel entry point ([`crate::fillet`], [`crate::chamfer`], …) hands its arguments here
//! unchanged: each point picks the body's nearest edge (`scx_bodyq::pick_by_points`: the nearest,
//! the first of two as near, and a smooth edge passed over for a sharp one as near), scx blends
//! exactly those edges and the corners where they meet (a pick's tangent chain is the caller's to
//! ask for, [`crate::tangent_chain`]), and the result is held as scx made it, with its history
//! from scx's changes (`crate::scx::history`). What scx does not build is its typed refusal,
//! worded here.
//!
//! [`held`] answers the same blends as `HeldKernel` methods, on held bodies.

pub(crate) mod ends;
pub(crate) mod held;
mod imp;
mod kept_alone;
mod refusal;
mod site;
#[cfg(test)]
mod tests;

use scx_blend::{BlendAsk, BlendOptions, Chamfer, EdgeLaw, InsertError, SetBack, Size, TurnChoice};
use scx_brep::{EdgeId, FaceId, VertexId};
use scx_num::units::Length;
use scx_surface::blend::{Fullness, LawRound, Measure, Section, SmoothOrder};
use solidcraft_values::Vec3;

use crate::blend_variable::RadiusSpline;
use crate::body::Body;
use crate::scx::ScxBody;
use crate::scx::gaps::{Gap, unported};
use crate::{FilletTurn, KernelError, Result};
use kept_alone::blend_by_rule;
use solidcraft_kernel_api::modelling::{ChamferCorner, ChamfersMeet, FilletOverflow, RoundEnd};

/// The feature notice of a lone round that could not keep the far edge of a face beside its
/// edge and rolls past it instead (main's wording, #30466; behaviour decision 51).
pub const KEEP_EDGES_ROLLED_PAST: &str = "Couldn't keep the edge here, so the round rolls past it.";

/// [`KEEP_EDGES_ROLLED_PAST`], for a chamfer (main's wording, #36390).
pub const KEEP_EDGES_CHAMFER_CUT_PAST: &str = "Couldn't keep the edge here, so the chamfer cuts past it.";

/// The words for a blend that could not keep the edge: a chamfer's or a round's.
fn went_past(chamfer: bool) -> String {
    if chamfer { KEEP_EDGES_CHAMFER_CUT_PAST } else { KEEP_EDGES_ROLLED_PAST }.to_string()
}

/// scx's blend of `asks` on `brep` under `opts`. Where scx refuses a lone round keeping the far
/// edge of a face beside its edge (`InsertError::KeptEdge`, scx PF3892's default) for anything
/// but a stop or a spent budget, the blend is asked again rolling past that edge
/// (`EdgeOverflow::RollPast`), as main's Fillet does (#30466, behaviour decision 51): where that
/// builds it is the result, with the feature notice [`KEEP_EDGES_ROLLED_PAST`]; where it fails
/// too, the refusal is the first one's. Keeping the edge never refuses a round rolling past
/// builds.
///
/// Under a [`FilletOverflowScope`] the blend first takes the scope's overflow
/// ([`scoped_options`]); a blend asked keeping edges that keeps one is counted for
/// [`FilletOverflowScope::kept_edges`].
///
/// Its ends are built by the rules of this thread's [`ends::EndRulesScope`] ([`ends::asked`]).
pub(crate) fn blend_keeping_or_rolling_past(
    brep: &scx_brep::Brep,
    asks: &[BlendAsk],
    opts: &BlendOptions,
) -> std::result::Result<scx_blend::Blended, InsertError> {
    let asked = ends::asked(brep, asks, opts)?;
    let what = if asks.iter().all(|a| matches!(a.size, scx_blend::Size::Chamfer(_))) { "chamfer" } else { "fillet" };
    let done = keeping_or_rolling_past(brep, asks, &asked.opts)?;
    asked.built(what, Some(&done));
    Ok(done)
}

/// [`blend_keeping_or_rolling_past`] under the options as they are.
fn keeping_or_rolling_past(brep: &scx_brep::Brep, asks: &[BlendAsk], opts: &BlendOptions) -> std::result::Result<scx_blend::Blended, InsertError> {
    let first = match kept_edge_fails_for_test(opts) {
        Some(forced) => Err(forced),
        None => blend_by_rule(brep, asks, opts),
    };
    if let Ok(done) = &first
        && opts.edge_overflow == scx_blend::EdgeOverflow::KeepEdges
        && done.made.iter().any(|m| matches!(m.blend(), scx_blend::MadeBlend::OnEdge(_)))
    {
        EDGES_KEPT.with(|n| n.set(n.get().wrapping_add(1)));
    }
    let Err(e @ InsertError::KeptEdge { .. }) = &first else { return first };
    if matches!(e.kind(), scx_num::error::ErrorKind::Cancelled | scx_num::error::ErrorKind::Exhausted)
        || opts.edge_overflow == scx_blend::EdgeOverflow::RollPast
    {
        return first;
    }
    let rolling = BlendOptions { edge_overflow: scx_blend::EdgeOverflow::RollPast, ..opts.clone() };
    match crate::scx::with_cx(|cx| scx_blend::blend_with(brep, asks, &rolling, cx)) {
        Ok(rolled) => {
            log::info!("a lone round could not keep the edge past its face ({e}); it rolls past it");
            crate::validation::notice_once(went_past(asks.iter().all(|a| matches!(a.size, scx_blend::Size::Chamfer(_)))), Vec::new());
            Ok(rolled)
        }
        Err(_) => first,
    }
}

thread_local! {
    /// The overflow this thread's blends take while a [`FilletOverflowScope`] is held; `None`
    /// (no scope): they roll past, as the pin's kernel does with none held (#30466: fillets
    /// were built so before the choice). A Fillet feature holds one with its own overflow
    /// (keeping the edge by default, decision 48); every other caller's blends roll past.
    static OVERFLOW: std::cell::Cell<Option<FilletOverflow>> = const { std::cell::Cell::new(None) };
    /// The blends made on this thread that kept a face's far edge (a made face rolling on that
    /// edge, `MadeBlend::OnEdge`, of a blend asked keeping edges).
    static EDGES_KEPT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Whether this thread's blends are refused where they reach a closed cavity
    /// ([`crate::with_voids_kept`]) rather than open it.
    static VOIDS_KEPT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether this thread's blends keep closed cavities closed ([`crate::with_voids_kept`]), for the
/// worker threads of [`crate::par::map_on_threads`] to take.
pub(crate) fn voids_kept() -> bool {
    VOIDS_KEPT.with(std::cell::Cell::get)
}

/// `f` with this thread's blends refused where they reach a closed cavity (`kept`) or opening it;
/// what held before is back when it returns or unwinds.
pub(crate) fn within_voids<T>(kept: bool, f: impl FnOnce() -> T) -> T {
    struct Back(bool);
    impl Drop for Back {
        fn drop(&mut self) {
            VOIDS_KEPT.with(|k| k.set(self.0));
        }
    }
    let _back = Back(VOIDS_KEPT.with(|k| k.replace(kept)));
    f()
}

/// `opts` with the edge overflow of the [`FilletOverflowScope`] this thread holds, or rolling
/// past where none is held (the pin's kernel default, #30466; g1056
/// `round_past_a_thin_tilted_disc_side_builds`), and closed cavities kept closed inside
/// [`crate::with_voids_kept`]. Its rounds end on a curved face that stops at the wall as the
/// [`RoundEndScope`] says, or on the face carried on where none is held: scx's own default would
/// change the rounds of a weld, a thread or a saved Fillet without a word (decision 182).
pub(crate) fn scoped_options(opts: &BlendOptions) -> std::borrow::Cow<'_, BlendOptions> {
    let overflow = match OVERFLOW.with(std::cell::Cell::get) {
        // Riding a sharp edge part way (main's #35264) is not in scx yet (PF8066): it keeps edges.
        // What an older fillet of several edges does is decided at its blend ([`blend_by_rule`]).
        Some(FilletOverflow::KeepEdges | FilletOverflow::KeepAlone | FilletOverflow::RideEdges) => scx_blend::EdgeOverflow::KeepEdges,
        Some(FilletOverflow::RollPast | FilletOverflow::CopyRollsPast) | None => scx_blend::EdgeOverflow::RollPast,
    };
    let voids = if voids_kept() { scx_blend::Voids::Keep } else { opts.voids };
    let surface_extension = round_end();
    if opts.edge_overflow == overflow && opts.voids == voids && opts.surface_extension == surface_extension {
        std::borrow::Cow::Borrowed(opts)
    } else {
        std::borrow::Cow::Owned(BlendOptions { edge_overflow: overflow, voids, surface_extension, ..opts.clone() })
    }
}

/// What [`fillet_overflow_scope`] holds: this thread's fillets take its overflow until it is
/// dropped, when the one held before it is back.
#[must_use = "the overflow holds only while the scope is kept"]
#[derive(Debug)]
pub struct FilletOverflowScope {
    before: Option<FilletOverflow>,
    /// [`EDGES_KEPT`] when the scope was made.
    kept_at: u64,
}

impl FilletOverflowScope {
    /// Whether a blend made on this thread since the scope was made kept a face's far edge.
    /// Where none did, every blend made meanwhile ran as it runs rolling past
    /// ([`FilletOverflow::RollPast`]): keeping edges changed nothing, so asking again rolling past
    /// would fail the same way. A lone round scx refused keeping the edge and that rolled past
    /// instead ([`blend_keeping_or_rolling_past`], decision 51) kept none.
    #[must_use]
    pub fn kept_edges(&self) -> bool {
        EDGES_KEPT.with(std::cell::Cell::get) != self.kept_at
    }

    /// Whether a round refused on this thread since the scope was made would build rolling on a
    /// sharp edge where its contact line leaves its face partway
    /// ([`FilletOverflow::RideEdges`]). Never on scx, which has no such round yet (PF8066): the
    /// refusal stands and nothing is built a second time.
    #[must_use]
    pub fn left_a_ride(&self) -> bool {
        false
    }

    /// Whether a round made since the scope was made, asked to keep the edges, rolled past one
    /// without a word (main's #41793). Never here: a round that rolls past instead says so itself
    /// ([`keeping_or_rolling_past`]), on whichever body and thread it was made.
    #[must_use]
    pub fn rolled_past(&self) -> bool {
        false
    }
}

impl Drop for FilletOverflowScope {
    fn drop(&mut self) {
        OVERFLOW.with(|o| o.set(self.before));
    }
}

/// Every fillet this thread makes takes `overflow` until the returned scope is dropped: what a
/// constant round bigger than a face beside its edge does at that face's far edge (#30466),
/// as scx's `BlendOptions::edge_overflow`. With no scope held a round rolls past, as the pin's
/// kernel does; a Fillet feature holds one keeping the edge by default (decision 48), and a
/// round keeping it rolls past where scx refuses keeping it (decision 51).
pub fn fillet_overflow_scope(overflow: FilletOverflow) -> FilletOverflowScope {
    FilletOverflowScope { before: OVERFLOW.with(|o| o.replace(Some(overflow))), kept_at: EDGES_KEPT.with(std::cell::Cell::get) }
}

/// The overflow this thread's [`FilletOverflowScope`] holds (`None` without one), for the worker
/// threads of [`crate::par::map_on_threads`] to take (decision 87: a Fillet over several bodies
/// blends each on its own thread, and every one rolls past as the feature says).
pub(crate) fn overflow_held() -> Option<FilletOverflow> {
    OVERFLOW.with(std::cell::Cell::get)
}

/// `f` with this thread's blends taking `overflow` (`None`: each blend's own options), and the
/// number of blends made meanwhile on this thread that kept a face's far edge.
pub(crate) fn within_overflow<R>(overflow: Option<FilletOverflow>, f: impl FnOnce() -> R) -> (R, u64) {
    let held = FilletOverflowScope { before: OVERFLOW.with(|o| o.replace(overflow)), kept_at: EDGES_KEPT.with(std::cell::Cell::get) };
    let r = f();
    let kept = EDGES_KEPT.with(std::cell::Cell::get).wrapping_sub(held.kept_at);
    (r, kept)
}

/// Counts `n` blends that kept an edge on worker threads as made on this one, for its
/// [`FilletOverflowScope::kept_edges`].
pub(crate) fn count_kept_elsewhere(n: u64) {
    EDGES_KEPT.with(|k| k.set(k.get().wrapping_add(n)));
}

thread_local! {
    /// How this thread's equal chamfers close a corner where every edge is chamfered
    /// ([`chamfer_corner_scope`]).
    static CHAMFER_CORNER: std::cell::Cell<ChamferCorner> = const { std::cell::Cell::new(ChamferCorner::Mitre) };
}

/// What [`chamfer_corner_scope`] holds: this thread's equal chamfers close their corners its way
/// until it is dropped, when the way held before it is back. It belongs to its thread.
#[must_use = "the corner holds only while the scope is kept"]
#[derive(Debug)]
pub struct ChamferCornerScope {
    before: ChamferCorner,
    own_thread: std::marker::PhantomData<*const ()>,
}

impl Drop for ChamferCornerScope {
    fn drop(&mut self) {
        CHAMFER_CORNER.with(|c| c.set(self.before));
    }
}

/// Every equal chamfer this thread makes closes a corner where every edge meeting it is
/// chamfered as `corner` says until the returned scope is dropped (scx's
/// `BlendOptions::chamfer_corner`). With none held, [`ChamferCorner::Mitre`], as chamfers were
/// built before the choice (#14244).
pub fn chamfer_corner_scope(corner: ChamferCorner) -> ChamferCornerScope {
    ChamferCornerScope { before: CHAMFER_CORNER.with(|c| c.replace(corner)), own_thread: std::marker::PhantomData }
}

/// The corner this thread's [`ChamferCornerScope`] holds, for the worker threads of
/// [`crate::par::map_on_threads`] to take.
pub(crate) fn chamfer_corner_held() -> ChamferCorner {
    CHAMFER_CORNER.with(std::cell::Cell::get)
}

thread_local! {
    /// What this thread's chamfers leave of a flat they are together wider than
    /// ([`chamfers_meet_scope`]).
    static CHAMFERS_MEET: std::cell::Cell<ChamfersMeet> = const { std::cell::Cell::new(ChamfersMeet::Ridge) };
}

/// What [`chamfers_meet_scope`] holds: this thread's chamfers meet its way until it is dropped,
/// when the way held before it is back. It belongs to its thread.
#[must_use = "the choice holds only while the scope is kept"]
#[derive(Debug)]
pub struct ChamfersMeetScope {
    before: ChamfersMeet,
    own_thread: std::marker::PhantomData<*const ()>,
}

impl Drop for ChamfersMeetScope {
    fn drop(&mut self) {
        CHAMFERS_MEET.with(|c| c.set(self.before));
    }
}

/// Every chamfer this thread makes on both edges of a flat narrower than the two leaves of it what
/// `meet` says until the returned scope is dropped (scx's `BlendOptions::chamfers_meet`). With
/// none held, [`ChamfersMeet::Ridge`], as solidcore builds them.
pub fn chamfers_meet_scope(meet: ChamfersMeet) -> ChamfersMeetScope {
    ChamfersMeetScope { before: CHAMFERS_MEET.with(|c| c.replace(meet)), own_thread: std::marker::PhantomData }
}

/// The choice this thread's [`ChamfersMeetScope`] holds, for the worker threads of
/// [`crate::par::map_on_threads`] to take.
pub(crate) fn chamfers_meet_held() -> ChamfersMeet {
    CHAMFERS_MEET.with(std::cell::Cell::get)
}

thread_local! {
    /// How this thread's rounds end on a curved face that stops at the wall under them
    /// ([`round_end_scope`]).
    static ROUND_END: std::cell::Cell<RoundEnd> = const { std::cell::Cell::new(RoundEnd::UNSAID) };
}

/// What [`round_end_scope`] holds: this thread's rounds end its way until it is dropped, when the
/// way held before it is back. It belongs to its thread.
#[must_use = "the choice holds only while the scope is kept"]
#[derive(Debug)]
pub struct RoundEndScope {
    before: RoundEnd,
    own_thread: std::marker::PhantomData<*const ()>,
}

impl Drop for RoundEndScope {
    fn drop(&mut self) {
        ROUND_END.with(|c| c.set(self.before));
    }
}

/// Every round this thread makes whose end stands on a curved face that stops at the wall ends there
/// as `end` says until the returned scope is dropped (scx's `BlendOptions::surface_extension`,
/// PF6136). With none held, [`RoundEnd::UNSAID`], as every round was built before the choice.
pub fn round_end_scope(end: RoundEnd) -> RoundEndScope {
    RoundEndScope { before: ROUND_END.with(|c| c.replace(end)), own_thread: std::marker::PhantomData }
}

/// The choice this thread's [`RoundEndScope`] holds, for the worker threads of
/// [`crate::par::map_on_threads`] to take.
pub(crate) fn round_end_held() -> RoundEnd {
    ROUND_END.with(std::cell::Cell::get)
}

/// [`round_end_held`] as scx takes it.
pub(crate) fn round_end() -> scx_blend::SurfaceExtension {
    match round_end_held() {
        RoundEnd::Tangent => scx_blend::SurfaceExtension::Tangent,
        RoundEnd::Follow => scx_blend::SurfaceExtension::Follow,
        RoundEnd::FollowUnlessLevel => scx_blend::SurfaceExtension::FollowUnlessLevel,
    }
}

/// What every chamfer takes besides its sizes: where an edge it fills and one it cuts meet beside
/// a sharp edge, the corner is one flat face, as solidcore closed it (scx PF7424, D127), so that a
/// saved chamfer keeps its shape. scx's own default fills first and cuts through the fill. And two
/// chamfers wider than the flat between them meet as this thread's scope says
/// ([`chamfers_meet_scope`]). Every chamfer asked of scx takes its options from here: scx's own
/// default for the second would change a saved chamfer without a word.
fn chamfer_options() -> BlendOptions {
    let chamfers_meet = match chamfers_meet_held() {
        ChamfersMeet::Ridge => scx_blend::ChamfersMeet::Ridge,
        ChamfersMeet::OnePlane => scx_blend::ChamfersMeet::OnePlane,
    };
    BlendOptions { mixed_chamfers: scx_blend::MixedChamfers::Flat, chamfers_meet, ..BlendOptions::default() }
}

/// [`chamfer_corner_held`] as scx takes it.
fn chamfer_corner() -> scx_blend::ChamferCorner {
    match chamfer_corner_held() {
        ChamferCorner::Mitre => scx_blend::ChamferCorner::Mitre,
        ChamferCorner::Facet => scx_blend::ChamferCorner::Facet,
    }
}

#[cfg(test)]
thread_local! {
    /// Tests: a blend keeping the far edge is refused as scx refuses one whose region does not
    /// finish (`InsertError::KeptEdge`), before scx is asked ([`blend_keeping_or_rolling_past`]).
    pub(crate) static KEPT_EDGE_FAILS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The refusal a test forces on a blend keeping the far edge ([`KEPT_EDGE_FAILS`]).
fn kept_edge_fails_for_test(opts: &BlendOptions) -> Option<InsertError> {
    #[cfg(test)]
    {
        (KEPT_EDGE_FAILS.with(std::cell::Cell::get) && opts.edge_overflow == scx_blend::EdgeOverflow::KeepEdges)
            .then_some(InsertError::KeptEdge { chain: 0, cause: scx_blend::CreaseError::NoRound })
    }
    #[cfg(not(test))]
    {
        let _ = opts;
        None
    }
}

/// A chamfer's sizes in its refusal ([`at_another_size`]): two distances `a mm × b mm`, the first along the warning's
/// face, or a distance and an angle `d mm, a°`; millimetres and degrees to 6 decimals, trimmed.
fn chamfer_size(size: scx_brep::op::ChamferSize) -> String {
    use crate::blend::trimmed_mm;
    use scx_brep::op::ChamferSize;
    match size {
        ChamferSize::Distances { first, second } => format!("{} mm × {} mm", trimmed_mm(first.mm()), trimmed_mm(second.mm())),
        ChamferSize::DistanceAngle { distance, angle } => format!("{} mm, {}°", trimmed_mm(distance.mm()), trimmed_mm(angle.rad().to_degrees())),
        other => format!("{other:?}"),
    }
}

/// What a blend (`what`) that cut through an edge nobody picked says (scx's `BlendCutEdge`,
/// PF6853): the two places the edge stops at, each with its place as data; or, for
/// `BlendCutsUnread`, that whether it cut one is not known.
pub(crate) fn cut_edge(what: &str, kind: scx_brep::op::WarningKind) -> String {
    let scx_brep::op::WarningKind::BlendCutEdge { at, .. } = kind else {
        return format!(
            "the {what} is complete, but there was no room left to look whether it cuts through an edge that was not picked: look over the edges beside it"
        );
    };
    let [stops, starts] = at.map(|p| {
        // A coordinate that shows as zero is shown without a sign.
        let [x, y, z] = p.map(|v| if v.mm().abs() < 5e-4 { 0.0 } else { v.mm() });
        crate::validation::warned_at(format!("({x:.3}, {y:.3}, {z:.3})"), crate::failure::location::Site::at([x, y, z]))
    });
    format!("the {what} cut through an edge that was not picked: the edge now stops at {stops} and starts again at {starts}")
}

/// The refusal of a chamfer that scx built at another size than asked on an edge (`before` is the
/// body blended, `on` the same body as SolidCraft holds it), and where: the words, for
/// [`crate::KernelError::TooLarge`], and the first such edge. scx names it `ChamferOnStraightSection`
/// (PF11621, PF4823): no chamfer of the asked sizes fits the curved faces there, and the one it makes
/// can be far too large. Its other notes, of a chamfer that runs on past an edge, are of right bodies
/// (decision 225).
fn at_another_size(before: &scx_brep::Brep, on: &Body, warnings: &[scx_brep::op::Warning]) -> Option<(String, crate::failure::location::Placed)> {
    use crate::failure::location::Placed;
    use scx_brep::op::{NotHonoured, WarningKind};
    let (entity, asked, built) = warnings.iter().find_map(|w| match w.kind {
        WarningKind::PickNotHonoured { why: NotHonoured::ChamferOnStraightSection { asked, built, .. } } => Some((w.entity, asked, built)),
        _ => None,
    })?;
    let middle = match entity {
        scx_brep::Entity::Edge(e) => scx_bodyq::edge_middle(before, e).map(|p| (e, p)),
        _ => None,
    };
    let (asked, built) = (chamfer_size(asked), chamfer_size(built));
    let refused =
        |at: String| format!("the chamfer is larger than the faces beside its edges allow{at}: it would come out at {built} instead of {asked}");
    Some(middle.map_or_else(
        || (refused(String::new()), Placed::default()),
        |(e, p)| crate::failure::location::place(refused(format!(", at the edge at ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z)), edge_site(on, e, p)),
    ))
}

/// The place of edge `e`, whose middle is `p`: the point, and the edge itself on `on`.
fn edge_site(on: &Body, e: EdgeId, p: scx_num::vector3d::Point3) -> crate::failure::location::Site {
    let edge = on.edge_index(e);
    crate::failure::location::Site {
        point: Some(Vec3::new(p.x, p.y, p.z)).filter(|p| p.is_finite()),
        edge,
        body: edge.map(|_| on.clone()),
        ..Default::default()
    }
}

/// The picks a blend built without honouring (scx's `PickNotHonoured` warnings, decision 29,
/// PF3114): the asked edges a larger round of the same request took away whole (PF3045), for
/// the caller to name as removed, and a feature notice for each other pick, naming where it is
/// in `before` (the body blended, `on` the same body as SolidCraft holds it), with the place of
/// the edge it names as data (APP-7: the view draws it). The body is valid all the same. An edge
/// nobody picked that the blend cut through is said too ([`cut_edge`]).
pub(crate) fn unhonoured(before: &scx_brep::Brep, on: &Body, what: &str, warnings: &[scx_brep::op::Warning]) -> Vec<EdgeId> {
    use scx_brep::op::{NotHonoured, WarningKind};
    let at = |v: VertexId| {
        before.vertex(v).map(|v| v.point()).map_or_else(
            || "a corner".to_string(),
            |p| crate::validation::warned_at(format!("({:.3}, {:.3}, {:.3})", p.x, p.y, p.z), crate::failure::location::Site::at([p.x, p.y, p.z])),
        )
    };
    let (mut taken, mut rolled_past) = (Vec::new(), Vec::new());
    for w in warnings {
        let why = match w.kind {
            WarningKind::PickNotHonoured { why } => why,
            WarningKind::BlendCutEdge { .. } | WarningKind::BlendCutsUnread => {
                crate::validation::notice(cut_edge(what, w.kind));
                continue;
            }
            // Said below, in the words every operation shares.
            _ => continue,
        };
        let said = match why {
            NotHonoured::TakenByRound { .. } => {
                if let scx_brep::Entity::Edge(e) = w.entity {
                    taken.push(e);
                    continue;
                }
                format!("the {what}: a picked edge was removed by a larger round, so it is not rounded")
            }
            NotHonoured::SetbackOffItsEdge { vertex } => {
                format!("the {what}: the setback at {} is at no end of a rounded edge, so it was not used", at(vertex))
            }
            NotHonoured::SetbackAtRoundEnd { vertex } => {
                format!("the {what}: the setback at {} is where a round only ends, with no corner to set back, so it was not used", at(vertex))
            }
            NotHonoured::SetbackOnEdgeNotBlended { vertex } => match vertex {
                Some(v) => format!("the {what}: the setback at {} is along an edge that is not rounded, so it was not used", at(v)),
                None => format!("the {what}: a setback along an edge that is not rounded was not used"),
            },
            NotHonoured::CornerAtLarger { by, asked, built } => {
                let edge = |e: EdgeId| {
                    scx_bodyq::edge_middle(before, e).map_or_else(
                        || "an edge".to_string(),
                        |p| crate::validation::warned_at(format!("the edge at ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z), edge_site(on, e, p)),
                    )
                };
                let picked = match w.entity {
                    scx_brep::Entity::Edge(e) => edge(e),
                    _ => "an edge".to_string(),
                };
                let (asked, built) = (crate::blend::trimmed_mm(asked.mm()), crate::blend::trimmed_mm(built.mm()));
                format!(
                    "the {what}: the {asked} mm round on {picked} meets the {built} mm round on {} across a face too narrow for both, so the corner has one {built} mm round; the {asked} mm round was not made",
                    edge(by)
                )
            }
            // Asked to keep the far edge, scx rolled past it itself: said as where we ask again
            // ([`blend_keeping_or_rolling_past`]), a round with its edges, all at once.
            NotHonoured::EdgeRolledPast => {
                if let (false, scx_brep::Entity::Edge(e)) = (what == "chamfer", w.entity) {
                    rolled_past.push(e);
                    continue;
                }
                crate::validation::notice_once(went_past(what == "chamfer"), Vec::new());
                continue;
            }
            // The body is right, with the corner scx makes by default ([`chamfer_options`]).
            NotHonoured::FlatChamferCorner { .. } => {
                let corner = match w.entity {
                    scx_brep::Entity::Vertex(v) => at(v),
                    _ => "a corner".to_string(),
                };
                format!(
                    "the {what}: at {corner}, where it fills one edge and cuts another, no single flat face fits, so the cut runs through the fill there"
                )
            }
            // Said below too.
            _ => continue,
        };
        crate::validation::notice(said);
    }
    if !rolled_past.is_empty() {
        let places = kept_alone::places(before, Some(on), &rolled_past);
        let which = if rolled_past.len() == 1 { "It is beside the edge" } else { "They are beside the edges" };
        crate::validation::notice_once(format!("{KEEP_EDGES_ROLLED_PAST} {which} at {places}."), Vec::new());
    }
    crate::scx::warned::say(what, Some(on), warnings, |k| match k {
        WarningKind::BlendCutEdge { .. } | WarningKind::BlendCutsUnread => true,
        WarningKind::PickNotHonoured { why } => matches!(
            why,
            NotHonoured::TakenByRound { .. }
                | NotHonoured::SetbackOffItsEdge { .. }
                | NotHonoured::SetbackAtRoundEnd { .. }
                | NotHonoured::SetbackOnEdgeNotBlended { .. }
                | NotHonoured::CornerAtLarger { .. }
                | NotHonoured::EdgeRolledPast
                | NotHonoured::FlatChamferCorner { .. }
        ),
        _ => false,
    });
    taken
}

/// A constant-radius round of the edges nearest `edges` ([`crate::fillet`]).
/// The rounds turn at side edges as `turn` says.
pub(crate) fn fillet(body: &Body, edges: &[Vec3], radius: f64, turn: FilletTurn) -> Result<Body> {
    imp::blend(body, "fillet", Kind::Round(turn), edges, &vec![radius; edges.len()])
}

/// [`fillet`], with the picks whose edges a larger, overflowing round removed whole.
pub(crate) fn fillet_removing(body: &Body, edges: &[Vec3], radius: f64, turn: FilletTurn) -> Result<(Body, Vec<Vec3>)> {
    removing(body, "fillet", Kind::Round(turn), edges, radius)
}

/// The blend of `edges`, all of one size, and the picks whose edges a larger, overflowing one
/// removed whole.
fn removing(body: &Body, what: &str, kind: Kind, edges: &[Vec3], size: f64) -> Result<(Body, Vec<Vec3>)> {
    let (b, dropped) = imp::blend_dropping(body, what, kind, edges, &vec![size; edges.len()])?;
    Ok((b, gone(edges, &dropped)))
}

/// The picks marked in `dropped`, in the order picked.
fn gone(edges: &[Vec3], dropped: &[bool]) -> Vec<Vec3> {
    edges.iter().zip(dropped).filter(|(_, d)| **d).map(|(p, _)| *p).collect()
}

/// How far a pick may lie from the edge a blend takes for it.
pub(crate) fn pick_reach(body: &Body) -> f64 {
    imp::pick_tolerance(body)
}

/// [`fillet_each_removing`], the body alone.
pub(crate) fn fillet_each(body: &Body, edges: &[Vec3], radii: &[f64], turn: FilletTurn) -> Result<Body> {
    fillet_each_removing(body, edges, radii, turn).map(|(b, _)| b)
}

/// Each edge rounded at its own radius ([`crate::fillet_each`]), turning at side edges as `turn`
/// says, with the picks whose edges a larger, overflowing round removed whole.
pub(crate) fn fillet_each_removing(body: &Body, edges: &[Vec3], radii: &[f64], turn: FilletTurn) -> Result<(Body, Vec<Vec3>)> {
    if radii.len() != edges.len() {
        return Err(KernelError::Invalid("one radius per edge".into()));
    }
    let (b, dropped) = imp::blend_dropping(body, "fillet", Kind::Round(turn), edges, radii)?;
    Ok((b, gone(edges, &dropped)))
}

/// A constant-radius round whose corners at `setbacks` (a point at each corner's vertex, and the
/// distance its patch starts along each edge there) are set back ([`crate::fillet_setback`]).
pub(crate) fn fillet_setback(body: &Body, edges: &[Vec3], radius: f64, setbacks: &[(Vec3, f64)]) -> Result<Body> {
    imp::blend_setback(body, Kind::Round(FilletTurn::Mitre), edges, &vec![radius; edges.len()], setbacks)
}

/// Curvature-continuous rounds ([`fillet_g2`]) whose corners at `setbacks` are set back and
/// filled by scx's setback corner: for these sections, on straight edges between planes, its fill
/// meets the rounds, the faces and its own parts to the second order
/// ([`crate::fillet_g2_with_g2_corners`]).
pub(crate) fn fillet_g2_setback(body: &Body, edges: &[Vec3], radius: f64, setbacks: &[(Vec3, f64)]) -> Result<Body> {
    imp::blend_setback(body, Kind::Curvature, edges, &vec![radius; edges.len()], setbacks)
}

/// A constant-radius round whose corners take `corners`' styles, those at `setbacks` set back
/// ([`crate::fillet_cornered`]).
pub(crate) fn fillet_cornered(
    body: &Body,
    edges: &[Vec3],
    radius: f64,
    setbacks: &[(Vec3, f64)],
    corners: &crate::CornerStyles,
    turn: FilletTurn,
) -> Result<Body> {
    imp::blend_cornered(body, edges, &vec![radius; edges.len()], setbacks, corners, turn)
}

/// A set-back blend whose corners are left open ([`fillet_setback_open`]): the sheet, its
/// history over the body it was made from, and per corner the edges round its hole in order,
/// each its index in the sheet's edge order with whether the face beside it runs it forwards.
pub(crate) struct OpenCorners {
    pub(crate) sheet: Body,
    pub(crate) holes: Vec<Vec<(usize, bool)>>,
}

/// [`fillet_setback`] with each set-back corner left open (`scx_blend::blend_open`): the rounds
/// up to the corners' setback sections, without the patch that would fill each corner, for the
/// caller to fill. `curvature`: the rounds' sections are curvature-continuous ([`fillet_g2`]),
/// else circular.
pub(crate) fn fillet_setback_open(body: &Body, edges: &[Vec3], radius: f64, setbacks: &[(Vec3, f64)], curvature: bool) -> Result<OpenCorners> {
    let kind = if curvature { Kind::Curvature } else { Kind::Round(FilletTurn::Mitre) };
    imp::blend_setback_open(body, kind, edges, &vec![radius; edges.len()], setbacks)
}

/// Curvature-continuous rounds with the setback of a round of `radius` ([`crate::fillet_g2`]).
pub(crate) fn fillet_g2(body: &Body, edges: &[Vec3], radius: f64) -> Result<Body> {
    fillet_g2_removing(body, edges, radius).map(|(b, _)| b)
}

/// [`fillet_g2`], with the picks whose edges a larger, overflowing round removed whole.
pub(crate) fn fillet_g2_removing(body: &Body, edges: &[Vec3], radius: f64) -> Result<(Body, Vec<Vec3>)> {
    removing(body, "G2 fillet", Kind::Curvature, edges, radius)
}

/// Rounds `chord` wide from contact to contact ([`crate::fillet_chord`]).
pub(crate) fn fillet_chord(body: &Body, edges: &[Vec3], chord: f64) -> Result<Body> {
    fillet_chord_removing(body, edges, chord).map(|(b, _)| b)
}

/// [`fillet_chord`], with the picks whose edges a larger, overflowing round removed whole.
pub(crate) fn fillet_chord_removing(body: &Body, edges: &[Vec3], chord: f64) -> Result<(Body, Vec<Vec3>)> {
    removing(body, "chord fillet", Kind::Chord, edges, chord)
}

/// An equal-distance chamfer ([`crate::chamfer`]).
pub(crate) fn chamfer(body: &Body, edges: &[Vec3], distance: f64) -> Result<Body> {
    imp::blend(body, "chamfer", Kind::Chamfer, edges, &vec![distance; edges.len()])
}

/// A chamfer `d1` back along the face facing up most (down most with `flip`), the other side by
/// `side` ([`crate::chamfer_sides`]).
pub(crate) fn chamfer_sides(body: &Body, edges: &[Vec3], d1: f64, side: crate::ChamferSide, flip: bool) -> Result<Body> {
    imp::sides(body, edges, d1, side, flip)
}

/// [`chamfer_sides`] with `d1` back along the face whose outward normal at the middle of its edge
/// leans most along `first` (the first of the edge's two faces where they lean alike).
pub(crate) fn chamfer_sides_along(body: &Body, edges: &[Vec3], d1: f64, side: crate::ChamferSide, first: Vec3) -> Result<Body> {
    imp::sides_along(body, edges, d1, side, first)
}

/// [`chamfer_sides_along`] with a direction of its own for each edge, in `edges`' order.
pub(crate) fn chamfer_sides_each_along(body: &Body, edges: &[Vec3], d1: f64, side: crate::ChamferSide, firsts: &[Vec3]) -> Result<Body> {
    imp::sides_each_along(body, edges, d1, side, firsts)
}

pub(crate) fn fillet_two_distances(body: &Body, edges: &[Vec3], distances: [f64; 2], flip: bool) -> Result<Body> {
    imp::two_distances(body, edges, distances, flip)
}

/// One edge rounded with the radius `spline` (checked by the caller) along it from the end
/// nearest `start` ([`crate::fillet_variable_spline`]).
pub(crate) fn fillet_variable(body: &Body, edge_at: Vec3, start: Vec3, spline: &RadiusSpline) -> Result<Body> {
    imp::variable(body, edge_at, start, spline)
}

/// The edges at `edges`, one tangent chain, rounded with the radius `spline` along the whole
/// chain from its end nearest `start` ([`crate::fillet_variable_spline_chain`]).
pub(crate) fn fillet_variable_chain(body: &Body, edges: &[Vec3], start: Vec3, spline: &RadiusSpline) -> Result<Body> {
    imp::variable_chain(body, edges, start, spline)
}

/// The edges at `edges` rounded with one radius `spline` along each run of them joined end to
/// end, in one blend ([`crate::fillet_variable_spline_along`]), and whether an ask held more
/// than one edge.
pub(crate) fn fillet_variable_along(body: &Body, edges: &[Vec3], start: Vec3, spline: &RadiusSpline) -> Result<(Body, bool)> {
    imp::variable_along(body, edges, start, spline)
}

/// The edges `picks` select, in the body's edge order, as a blend resolves them, and per edge
/// whether a pick passes it over (none: scx's pick passes over smooth edges itself).
pub(crate) fn picked_edges(body: &Body, picks: &[Vec3]) -> Result<(Vec<usize>, Vec<bool>)> {
    let picked = imp::resolve(body, picks)?;
    Ok((picked.edges, Vec::new()))
}

/// `brep` (made from `body` with `changes`) held, with its history over `body` from scx's
/// changes.
pub(crate) fn held_result(body: &Body, brep: scx_brep::Brep, changes: &scx_brep::Changes) -> Result<Body> {
    imp::held_result(body, brep, changes)
}

/// How a pick near no edge is refused: the start of its message.
pub(crate) const NO_EDGE_NEAR: &str = "no edge near";

#[derive(Clone, Copy)]
enum Kind {
    /// Constant-radius rounds, turning at side edges as the [`FilletTurn`] says.
    Round(FilletTurn),
    Curvature,
    Chord,
    Chamfer,
}

fn turn_choice(turn: FilletTurn) -> TurnChoice {
    match turn {
        FilletTurn::Mitre => TurnChoice::Mitre,
        FilletTurn::Swept => TurnChoice::Swept,
        FilletTurn::Auto => TurnChoice::Auto,
        FilletTurn::MitreFirst => TurnChoice::MitreFirst,
    }
}

/// A blend size or setback distance the kernel takes: positive and finite, within 1e-6…1e6 mm.
fn size_ok(s: f64) -> bool {
    s.is_finite() && s > 1e-6 && s < 1e6
}
