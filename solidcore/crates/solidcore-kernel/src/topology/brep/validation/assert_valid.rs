//! `SmBrep::AssertValid`: the whole-body topology check, its walk over every region,
//! shell, face, loop, edge and vertex, and the `check_brep` report SolidCraft reads.
//!
//! Upstream: `source/SMLib/src/SmBrep.cpp`, `SmSAGObject.cpp`, `SmOwningTopology.cpp`,
//! `SmTopology.cpp`, `SmRegion.cpp`, `SmShell.cpp`, `SmFace.cpp`, `SmFaceuse.cpp`,
//! `SmLoop.cpp`, `SmLoopuse.cpp`, `SmEdge.cpp`, `SmEdgeuse.cpp`, `SmVertex.cpp`,
//! `SmVertexuse.cpp`, `SmTopologyTraverser.cpp`, `SmCurve.cpp` (the virtual
//! `AssertValid`), `source/SMLib/inc/SmAssertArray.h` (the report macros).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`assert_valid`] | `SmBrep::AssertValid` |
//! | [`check_brep`], [`check_brep_with_keys`], [`BrepCheck`] | the capi `smlib_brep_check` sequence (`ValidatePointers`, then `AssertValid`) |
//! | [`CheckLevel`] | `SmAssertTestLevel` (`SM_LEVEL_0`..`SM_LEVEL_2`) |
//! | `brep::sub_topology` (private) | `SmBrep::AssertSubTopology`, the `SmBrep` branch of `SmTopologyTraverser::GetSubTopology` |
//! | `brep::tolerances` (private) | `SmBrep::ValidateAndUpdateTolerances(TRUE, ...)` |
//! | [`validate_and_update_tolerances`], [`ToleranceGaps`] | `SmBrep::ValidateAndUpdateTolerances` |
//! | `brep::collect_regions`, `brep::adjacent_regions` (private) | `SmTopologyTraverser::CollectRegions`, `SmRegion::GetAdjacentRegions` |
//! | `base::topology`, `base::owning` (private) | `SmTopology::AssertValid`, `SmOwningTopology::AssertValid`, `SmSAGObject::AssertValid` |
//! | `shell::region`, `shell::shell` (private) | `SmRegion::AssertValid`, `SmShell::AssertValid`, `sm_GetShellVertices`, `sm_GetShellFaceuses`, `SmEdgeuse::GetConnectedEdgeuses` |
//! | `face::face`, `face::faceuse` (private) | `SmFace::AssertValid` (level 0 and the level-2 tests whose callees exist), `SmFaceuse::AssertValid`, `sm_AssertTestFace39` |
//! | `loops::loop_`, `loops::loopuse` (private) | `SmLoop::AssertValid`, `SmLoopuse::AssertValid` |
//! | `edge::edge`, `edge::edgeuse`, `edge::curve` (private) | `SmEdge::AssertValid`, `sm_AssertTestEdge14`, `SmEdgeuse::AssertValid`, the virtual `SmCurve::AssertValid` |
//! | `vertex::vertex`, `vertex::vertexuse` (private) | `SmVertex::AssertValid`, `SmVertexuse::AssertValid` |
//! | [`curve_assert_valid`] | the virtual `SmCurve::AssertValid` of a free-standing curve |
//! | `curves` (private) | `SmOffsetCurve`, `SmProjectedCurve`, `SmHermiteCurve`, `SmCrvOnSurf`, `SmCrvInVolume::AssertValid` |
//! | `seams` (private) | the callees other packages port (see that module) |
//! | `parts` (private) | not upstream: the geometric tests worked out ahead, beside each other |
//!
//! Deviations: object pointers are arena identities; the report helpers implement the
//! release `SM_ASSERT_*_REPORT` macros (a test runs when the level is at least its
//! own, its predicate and value are evaluated lazily, and a passed test clears
//! `GetLastAdd`). `SM_LEVEL_GIVEN` (4) runs every test and skips the base classes, as
//! upstream; release builds ignore `pTestRequests`. Context identity, mark bounds and
//! the doubly linked list rings are intrinsic to the arenas, so those tests always pass
//! (they still run, in native order); list membership and owner back links are checked
//! against indices built once per call. The walks are bounded loops (no recursion);
//! the radial edge-use walks stop with [`SolidError::InvalidInput`] after visiting more
//! uses than the edge has (upstream loops forever). Calls into checks not yet ported go
//! through `seams` and return [`SolidError::Unported`]. Warning text (`WARN`,
//! `SE_MSG`, `smos_WriteBuffer`) and debug drawing are omitted. `CalculateBoundingBox`
//! in the validate-only tolerance pass is not called (its size is used only when
//! fixing). Statuses upstream ignores are ignored here too. [`BrepCheck`]'s summary
//! (failures, lines, count, validity) leaves out the warnings `AssertValid` reports
//! without failing ([`AssertReport::is_warning`], `SmBrep` test 21), as the capi does,
//! and omits the owner tag of a report without owner type; the report lists keep
//! them. [`check_brep`] refuses a B-rep of [`NamingScheme::Unknown`] (#2013).

mod base;
mod brep;
mod curves;
mod edge;
mod face;
mod loops;
mod parts;
mod seams;
pub(crate) use face::assert_test_face34;
mod shell;
mod tangent_sections;
mod vertex;

pub(crate) use edge::edge_ends;
pub(crate) use parts::Settled;

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use super::{
    object_info, validate_pointers_excluding, validate_pointers_traced, Object, PointerCheck,
    UV_TRIM_SPACE,
};
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::assert_array::{
    obj_type_string, AssertArray, AssertReport, ObjectKey, ReportSpec,
};
use crate::geom::object::ObjectRef;
use crate::kernel::Kernel;
use crate::math::UNDEF_DOUBLE;
use crate::topology::{Brep, BrepId, EdgeuseId, FaceId, NamingScheme};

/// The existing virtual curve check for owned geometry outside an edge or UV trim.
/// A curve-bounded surface uses it for its contained 3D and UV boundary curves.
pub(crate) fn standalone_curve_assert_valid(
    k: &Kernel,
    curve: &mut crate::curve::curve::Curve,
    list: Option<&mut AssertArray>,
    level: u8,
    key: ObjectKey,
    polar_key: ObjectKey,
) -> Result<bool> {
    edge::curve(k, curve, list, level, key, polar_key, None, None)
}

/// `SM_LEVEL_GIVEN`: every test, no base classes.
const LEVEL_GIVEN: u8 = 4;

/// The test level of a check (`SmAssertTestLevel`): `Level0` runs the fewest tests,
/// `Level2` all of them. SolidCraft's "Basic" check is `Level0`, "Full" is `Level2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CheckLevel {
    /// `SM_LEVEL_0`.
    Level0 = 0,
    /// `SM_LEVEL_1`: adds the geometry checks.
    Level1 = 1,
    /// `SM_LEVEL_2`: every test.
    Level2 = 2,
}

impl CheckLevel {
    /// The upstream enumerator value (0, 1 or 2).
    #[must_use]
    pub const fn code(self) -> u8 {
        self as u8
    }
}

/// What a check holds the tolerance pass to ([`check_brep_scoped`], [`assert_valid_scoped`]).
///
/// [`ValidityScope::Body`] is the rule for every body: a vertex's gaps to its edges and faces
/// within half its tolerance, an edge's gap to its faces within its tolerance. A body a stitch
/// produced ([`ValidityScope::Stitched`]) may also carry a gap past those, up to the sum of the
/// two zones it spans (vertex and edge, vertex and face, edge and face), where the tolerance ball
/// that covers it is proven to reach no topology it does not bound
/// ([`pointers::vertex_ball_reaches`], [`pointers::edge_tube_reaches`]: boxes, never samples; a
/// proof that cannot be made leaves the gap reported).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ValidityScope {
    /// The rule for every body.
    #[default]
    Body,
    /// A body a stitch produced.
    Stitched,
}

/// The result of [`check_brep`]: the pointer check, then (when it found nothing) the
/// whole-body `AssertValid`, as the capi `smlib_brep_check` runs them.
///
/// The report lists are upstream's, warnings included; the summary
/// ([`BrepCheck::failures`], [`BrepCheck::lines`], [`BrepCheck::failure_count`],
/// [`BrepCheck::is_valid`]) leaves the warnings out ([`AssertReport::is_warning`]:
/// `SmBrep` test 21, which `AssertValid` reports without failing), as the capi does;
/// [`BrepCheck::warnings`] lists them.
#[derive(Debug, Clone)]
pub struct BrepCheck {
    /// What `ValidatePointers` concluded.
    pub pointers: PointerCheck,
    /// The pointer check's reports, in native order.
    pub pointer_reports: AssertArray,
    /// `AssertValid`'s return; `None` when it was skipped because the pointer check
    /// reported failures.
    pub assert_valid: Option<bool>,
    /// `AssertValid`'s reports, in native order.
    pub reports: AssertArray,
}

impl BrepCheck {
    /// The failed reports (`!m_bOK`) that are not warnings
    /// ([`AssertReport::is_warning`]): pointer reports first, then `AssertValid`'s.
    pub fn failures(&self) -> impl Iterator<Item = &AssertReport> {
        self.pointer_reports
            .reports()
            .iter()
            .chain(self.reports.reports())
            .filter(|r| is_failure(r))
    }

    /// The warnings ([`AssertReport::is_warning`]: reported, `!m_bOK`, without failing
    /// the check), in the order of [`BrepCheck::failures`].
    pub fn warnings(&self) -> impl Iterator<Item = &AssertReport> {
        self.pointer_reports
            .reports()
            .iter()
            .chain(self.reports.reports())
            .filter(|r| !r.ok && r.is_warning())
    }

    /// The number of report lines ([`BrepCheck::lines`]), including the synthetic
    /// lines for a failed status without a report; warnings do not count.
    #[must_use]
    pub fn failure_count(&self) -> usize {
        self.lines().len()
    }

    /// `true` when the check produced no failure line: a body whose only reports are
    /// warnings ([`BrepCheck::warnings`]) is valid.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.failure_count() == 0
    }

    /// One line per failure (warnings left out), as the capi formats them:
    /// `<reporting type>::Test #<n> <name>: <message> [owner <owner type>]` (without the
    /// owner tag when the report names no owner type), plus
    /// `SmBrep::ValidatePointers failed without a report` when the pointer check did not
    /// pass and reported no failure, `AssertValid skipped: ValidatePointers failed` when it was
    /// skipped, and `SmBrep::AssertValid failed without a report` when `AssertValid`
    /// returned `false` without reporting a failure.
    #[must_use]
    pub fn lines(&self) -> Vec<String> {
        self.classified()
            .into_iter()
            .map(|(class, report)| match (class, report) {
                (_, Some(r)) => report_line(r),
                (FailureClass::Pointers(_), None) => {
                    "SmBrep::ValidatePointers failed without a report".to_string()
                }
                (FailureClass::AssertValidSkipped, None) => {
                    "AssertValid skipped: ValidatePointers failed".to_string()
                }
                (FailureClass::AssertValidWithoutReport | FailureClass::Report { .. }, None) => {
                    "SmBrep::AssertValid failed without a report".to_string()
                }
            })
            .collect()
    }

    /// How many failure lines ([`BrepCheck::lines`]) of each [`FailureClass`] the check
    /// has.
    #[must_use]
    pub fn failure_classes(&self) -> BTreeMap<FailureClass, usize> {
        let mut out = BTreeMap::new();
        for (class, _) in self.classified() {
            let n: &mut usize = out.entry(class).or_default();
            *n = n.saturating_add(1);
        }
        out
    }

    /// The failure classes `self` has more lines of than `before` has, each with how many
    /// more, in [`FailureClass`] order: what a body has failing that `before` (the body it
    /// was made from) did not. A class `before` has as many lines of, or more, is not
    /// listed.
    #[must_use]
    pub fn failures_beyond(&self, before: &BrepCheck) -> Vec<(FailureClass, usize)> {
        let had = before.failure_classes();
        self.failure_classes()
            .into_iter()
            .filter_map(|(class, n)| {
                let more = n.saturating_sub(had.get(&class).copied().unwrap_or(0));
                (more > 0).then_some((class, more))
            })
            .collect()
    }

    /// Name the first check that gained a failure, including a failed check without a report.
    pub fn first_new_failure_name(&self, before: &Self) -> Option<&'static str> {
        let (class, _) = self.failures_beyond(before).into_iter().next()?;
        Some(match class {
            FailureClass::Report { .. } => self
                .failures()
                .find(|r| FailureClass::of(r) == class)
                .map_or("the edited B-rep failed validation", |r| r.name),
            FailureClass::Pointers(_) => "ValidatePointers failed",
            FailureClass::AssertValidSkipped => {
                "AssertValid was skipped after ValidatePointers failed"
            }
            FailureClass::AssertValidWithoutReport => "AssertValid failed without a report",
        })
    }

    /// The failure lines in [`BrepCheck::lines`] order, each with its class and its report
    /// (`None` for a synthetic line).
    fn classified(&self) -> Vec<(FailureClass, Option<&AssertReport>)> {
        let mut out = Vec::new();
        let pointer_failures = self.pointer_reports.reports().iter().any(is_failure);
        if !self.pointers.is_passed() && !pointer_failures {
            out.push((FailureClass::Pointers(self.pointers), None));
        }
        out.extend(
            self.pointer_reports
                .reports()
                .iter()
                .filter(|r| is_failure(r))
                .map(|r| (FailureClass::of(r), Some(r))),
        );
        if pointer_failures {
            out.push((FailureClass::AssertValidSkipped, None));
            return out;
        }
        if self.assert_valid == Some(false) && !self.reports.reports().iter().any(is_failure) {
            out.push((FailureClass::AssertValidWithoutReport, None));
        }
        out.extend(
            self.reports
                .reports()
                .iter()
                .filter(|r| is_failure(r))
                .map(|r| (FailureClass::of(r), Some(r))),
        );
        out
    }
}

/// What one failure line of a [`BrepCheck`] is, leaving out where: the test that failed
/// and the type of the object it is about, not which object (an operation that rebuilds a
/// body's entities gives them new identities, so a failure is compared with its input's
/// by class: [`BrepCheck::failures_beyond`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FailureClass {
    /// A failed report: its reporting type, label table, test and owner type.
    Report {
        /// [`AssertReport::reporting_type`].
        reporting_type: i64,
        /// [`AssertReport::list_index`].
        list_index: u64,
        /// [`AssertReport::test_index`].
        test_index: u64,
        /// [`AssertReport::owner_type`].
        owner_type: i64,
    },
    /// `ValidatePointers` did not pass ([`PointerCheck`]) and reported no failure.
    Pointers(PointerCheck),
    /// `AssertValid` was skipped: `ValidatePointers` reported a failure.
    AssertValidSkipped,
    /// `AssertValid` failed without a report.
    AssertValidWithoutReport,
}

impl FailureClass {
    fn of(r: &AssertReport) -> Self {
        Self::Report {
            reporting_type: r.reporting_type,
            list_index: r.list_index,
            test_index: r.test_index,
            owner_type: r.owner_type,
        }
    }
}

/// A report the summary counts: failed (`!m_bOK`) and not a warning.
fn is_failure(r: &AssertReport) -> bool {
    !r.ok && !r.is_warning()
}

/// The capi line of one report; the owner tag only when the report names an owner type.
fn report_line(r: &AssertReport) -> String {
    let head = format!(
        "{}::Test #{} {}: {}",
        obj_type_string(r.reporting_type),
        r.test_index,
        r.name,
        r.format_log_message(),
    );
    match r.owner_type_string {
        Some(owner) => format!("{head} [owner {owner}]"),
        None => head,
    }
}

/// [`check_brep_with_keys`] with the geometry-owner identities of `b`'s naming scheme
/// ([`Brep::owner_identity`]): the Euler operators' notification identities for a
/// [`NamingScheme::Notify`](crate::topology::NamingScheme::Notify) B-rep; for a
/// [`NamingScheme::Caller`](crate::topology::NamingScheme::Caller) B-rep the caller
/// key recorded where the entity was built or its geometry bound (an imported body,
/// [`crate::topology::brep::p3::api_brep_copy`], an operation on either), else the
/// arena identities ([`crate::topology::brep_cache::arena_identity`]), which the
/// binders name an entity with no recorded key by too.
///
/// A B-rep of [`NamingScheme::Unknown`] (a bare [`Brep::new`] or
/// [`Brep::new_with_infinite_region`] built on without recording a scheme) is refused:
/// its builders left geometry unowned or named it by the caller's own identities, not
/// by the arena identities a check would fall back to, so the check reported false
/// failures with no sign of the cause (every edge's curve owner,
/// `SmBrep::ValidatePointers` test 61).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a [`NamingScheme::Unknown`] B-rep (record its
/// scheme with [`Brep::set_naming`] or [`Brep::use_arena_naming`], or pass the
/// builder's identities to [`check_brep_with_keys`]); those of
/// [`check_brep_with_keys`].
pub fn check_brep(k: &mut Kernel, b: &mut Brep, level: CheckLevel) -> Result<BrepCheck> {
    check_brep_scoped(k, b, level, ValidityScope::Body)
}

/// [`check_brep`] holding the tolerance pass to `scope`.
///
/// # Errors
///
/// As [`check_brep`].
pub fn check_brep_scoped(
    k: &mut Kernel,
    b: &mut Brep,
    level: CheckLevel,
    scope: ValidityScope,
) -> Result<BrepCheck> {
    Ok(check_brep_counted(k, b, level, scope)?.0)
}

/// (not upstream) Keeps `b`'s neighbourhoods as clean ([`crate::geom::check_memo`]) for a body whose
/// whole check at `level` is known to have failed nothing (a result kept between runs), without
/// running it: a check of `b`, or of a body that keeps some of its faces, then skips the tests
/// that would pass again, as after a check made here. Not for a body checked at a stitch's scope.
/// Nothing with [`Kernel::memoize_curve_caches`] off.
pub fn note_checked(k: &Kernel, b: &Brep, level: CheckLevel) {
    use crate::geom::check_memo;
    let Some(salt) = check_memo::salt(k, false) else {
        return;
    };
    let stars = check_memo::Stars::of(b, salt, level.code(), |f| trims_present(b, f));
    check_memo::begin(k, stars);
    check_memo::end(k, true, None);
}

/// (not upstream) [`check_brep_scoped`] in full, the verify mode: with every memo and
/// result-invariant shortcut off ([`Kernel::memoize_curve_caches`] off for the call), so
/// nothing an earlier check or operation worked out about `b`'s geometry
/// ([`crate::geom::check_memo`]) is read back. The memos never change a result, so this
/// reports what [`check_brep_scoped`] does, only slower; it is there to show that.
///
/// # Errors
///
/// As [`check_brep`].
pub fn check_brep_full(
    k: &mut Kernel,
    b: &mut Brep,
    level: CheckLevel,
    scope: ValidityScope,
) -> Result<BrepCheck> {
    let memoize = std::mem::replace(&mut k.memoize_curve_caches, false);
    let out = check_brep_scoped(k, b, level, scope);
    k.memoize_curve_caches = memoize;
    out
}

/// (not upstream) The tests [`check_brep`] runs of some of a B-rep's entities, and of no other:
/// the tolerance pass on each of `edges`' uses (its vertex/edge and vertex/face gaps at both ends
/// and its edge/face gap, list 2 tests 0-4, validating only), then each of `faces`' own tests
/// (`SmFace`, its loops' disjointness in UV space among them, test 38) and its loops' (`SmLoop`);
/// each of `edges`' (`SmEdge`) and those of the vertices at their ends (`SmVertex`). Each entity
/// is tested once, at `level` with the walk, and reported as [`check_brep`] reports it. None of
/// the other body-wide passes runs (the pointer check, the tolerance pass on the other edges, the
/// B-rep, region and shell tests), so its time is that of the entities named and not of the body.
///
/// For an edit of a body that passed [`check_brep`], with `faces` the faces it changed (and those
/// beside an edge it changed) and `edges` the edges it changed, it runs every test of the whole
/// check that reads what the edit made, apart from the body-wide ones above: the pointer check
/// (whether a vertex's or an edge's tolerance zone reaches topology it does not bound) and the
/// region and shell tests. It proves nothing of the rest, and a caller that needs the body's
/// verdict runs [`check_brep`]. [`BrepCheck::pointers`] reads passed and
/// [`BrepCheck::pointer_reports`] is empty: the pointer check is not run. As [`check_brep`], where one of `faces` lacks its UV trim
/// curves the tests run on a copy standing for `b`, so the trims they build stay off it.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a face or edge `b` does not have, or a B-rep naming no scheme
/// (as [`check_brep`]); those of the tests.
pub fn check_brep_local(
    k: &mut Kernel,
    b: &mut Brep,
    level: CheckLevel,
    faces: &[FaceId],
    edges: &[crate::topology::EdgeId],
) -> Result<BrepCheck> {
    const OP: &str = "topology::brep::validation::check_brep_local";
    let naming = b.naming();
    if naming == NamingScheme::Unknown {
        return Err(SolidError::invalid_input(
            OP,
            "the B-rep records no naming scheme, so its geometry owners cannot be checked; \
             set one (Brep::set_naming, Brep::use_arena_naming)",
        ));
    }
    if faces.iter().any(|f| !b.face_list().contains(f)) {
        return Err(SolidError::invalid_input(
            OP,
            "a face to check is not a face of the B-rep",
        ));
    }
    if edges.iter().any(|e| !b.edge_list().contains(e)) {
        return Err(SolidError::invalid_input(
            OP,
            "an edge to check is not an edge of the B-rep",
        ));
    }
    let recorded = b.shared_geometry_owner_keys();
    let keys =
        |e: EntityRef| crate::topology::owner_identity_of(naming, recorded.get(&e).copied(), e);
    let lacking = faces.iter().any(|&f| {
        !matches!(
            crate::topology::trimming_tools::face_uv_curves_present(b, f),
            Ok(true)
        )
    });
    let mut standing = if lacking {
        Some(b.clone_standing_for_self_keeping_definitions()?)
    } else {
        None
    };
    let b = standing.as_mut().unwrap_or(b);
    // each entity once, in the order given
    let mut face_list = Vec::new();
    let mut loop_list = Vec::new();
    for &f in faces {
        if face_list.contains(&f) {
            continue;
        }
        face_list.push(f);
        for l in crate::topology::face::p2::loops(b, f, false, None)? {
            if !loop_list.contains(&l) {
                loop_list.push(l);
            }
        }
    }
    let mut edge_list = Vec::new();
    let mut vertex_list = Vec::new();
    for &e in edges {
        if edge_list.contains(&e) {
            continue;
        }
        edge_list.push(e);
        for v in crate::topology::edge::vertices(b, e, None)?
            .into_iter()
            .flatten()
        {
            if !vertex_list.contains(&v) {
                vertex_list.push(v);
            }
        }
    }
    let mut reports = AssertArray::new();
    let index = base::Index::for_local(b, &face_list, &edge_list, &vertex_list);
    let mut cx = Cx {
        rep: Rep {
            array: Some(&mut reports),
            level: level.code(),
            stitched: false,
            near: None,
        },
        keys: &keys,
        given: &Settled::default(),
        index,
        edge_sets: edge::EdgeSets::default(),
        net_gaps: NetGapCache::default(),
        face_surfaces: FaceSurfaceCache::default(),
    };
    // the tolerance pass on the edges' uses, where the whole check runs it: before the walk
    let mut ok = brep::edge_tolerances(k, b, &mut cx, &edge_list)?;
    for f in face_list {
        k.check_cancelled(OP)?;
        ok &= face::face(k, b, &mut cx, f)?;
    }
    for l in loop_list {
        k.check_cancelled(OP)?;
        ok &= loops::loop_(k, b, &mut cx, l)?;
    }
    for e in edge_list {
        k.check_cancelled(OP)?;
        ok &= edge::edge(k, b, &mut cx, e)?;
    }
    for v in vertex_list {
        k.check_cancelled(OP)?;
        ok &= vertex::vertex(k, b, &mut cx, v)?;
    }
    Ok(BrepCheck {
        pointers: PointerCheck::Passed,
        pointer_reports: AssertArray::new(),
        assert_valid: Some(ok),
        reports,
    })
}

/// (not upstream) Whether the faces round each of `edges` read in order round it: the radial
/// edge-use walk of [`check_brep`]'s edge test (tests 8-11, at level 0), of a manifold or
/// spine edge, and no other test. It reads only the edges' curves, their faces' surfaces and
/// the edge uses round them, so unlike [`check_brep_local`] it needs no naming scheme (the
/// owners of the geometry, which it does not test) and runs neither the tolerance pass nor the
/// tests of the edges' vertices: `false` says only that some edge's faces are out of order.
/// Nothing is reported or written to `b`'s topology.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an edge `b` does not have; those of the walk (an edge
/// use round a manifold edge that is not in a loop, a radial walk that does not close).
pub(crate) fn edges_read_in_radial_order(
    k: &mut Kernel,
    b: &mut Brep,
    edges: &[crate::topology::EdgeId],
) -> Result<bool> {
    const OP: &str = "topology::brep::validation::edges_read_in_radial_order";
    if edges.iter().any(|e| !b.edge_list().contains(e)) {
        return Err(SolidError::invalid_input(
            OP,
            "an edge to check is not an edge of the B-rep",
        ));
    }
    // the walk reads no geometry owner: any identity serves
    let keys = |e: EntityRef| crate::topology::owner_identity_of(NamingScheme::Notify, None, e);
    let index = base::Index::new(b);
    let mut cx = Cx {
        rep: Rep {
            array: None,
            level: CheckLevel::Level0.code(),
            stitched: false,
            near: None,
        },
        keys: &keys,
        given: &Settled::default(),
        index,
        edge_sets: edge::EdgeSets::default(),
        net_gaps: NetGapCache::default(),
        face_surfaces: FaceSurfaceCache::default(),
    };
    let mut ok = true;
    for &e in edges {
        k.check_cancelled(OP)?;
        ok &= edge::radial_order_alone(k, b, &mut cx, e)?;
    }
    Ok(ok)
}

/// [`check_brep_scoped`], also saying how many `ValidatePointers` passes its `AssertValid` ran
/// (0 when [`check_brep_with_keys`] skipped it, or when `AssertValid` did not run).
fn check_brep_counted(
    k: &mut Kernel,
    b: &mut Brep,
    level: CheckLevel,
    scope: ValidityScope,
) -> Result<(BrepCheck, usize)> {
    let naming = b.naming();
    if naming == NamingScheme::Unknown {
        return Err(SolidError::invalid_input(
            "topology::brep::validation::check_brep",
            "the B-rep records no naming scheme, so its geometry owners cannot be checked; \
             set one (Brep::set_naming, Brep::use_arena_naming) or use check_brep_with_keys",
        ));
    }
    let recorded = b.geometry_owner_keys().clone();
    let keys =
        |e: EntityRef| crate::topology::owner_identity_of(naming, recorded.get(&e).copied(), e);
    check_with_keys_counted(k, b, level, &keys, Some(&keys), scope)
}

/// The capi `smlib_brep_check(brep, level)`: [`validate_pointers`](super::validate_pointers) at `level` (its
/// default `SM_NO_WALK`) into its own report list; when it reports no failure, [`assert_valid`] at `level` with the
/// walk. `keys` gives the identities the geometry owners use (as for
/// [`validate_pointers`](super::validate_pointers)).
///
/// (not upstream) `AssertValid` starts with `ValidatePointers` again, at level 0 with the
/// walk. With [`Kernel::memoize_curve_caches`] that second pass is skipped when the first
/// reported nothing, checked every face whole and left the body unwritten
/// ([`Brep::write_stamps`]): the level changes no pointer test, and the walk only drops
/// `CheckFace`'s loop checks, so on the same body the second pass would report nothing,
/// succeed and write nothing.
///
/// (not upstream, #21105) Where a face of `b` lacks its UV trim curves, the whole check runs
/// on a copy standing for `b` (`standing_where_trims_lack`), so the trims it builds and the
/// tolerances their attaching raises stay off `b`. (not upstream, #21131) The copy gets those
/// trims once, before the passes (`give_face_trims`).
///
/// # Errors
///
/// Those of [`validate_pointers`](super::validate_pointers) and [`assert_valid`], including
/// [`crate::SolidError::Unported`] from a check not yet ported.
pub fn check_brep_with_keys(
    k: &mut Kernel,
    b: &mut Brep,
    level: CheckLevel,
    keys: &dyn Fn(EntityRef) -> ObjectRef,
) -> Result<BrepCheck> {
    check_brep_with_keys_scoped(k, b, level, keys, ValidityScope::Body)
}

/// [`check_brep_with_keys`] holding the tolerance pass to `scope`.
///
/// # Errors
///
/// As [`check_brep_with_keys`].
pub fn check_brep_with_keys_scoped(
    k: &mut Kernel,
    b: &mut Brep,
    level: CheckLevel,
    keys: &dyn Fn(EntityRef) -> ObjectRef,
    scope: ValidityScope,
) -> Result<BrepCheck> {
    Ok(check_with_keys_counted(k, b, level, keys, None, scope)?.0)
}

/// [`check_brep_with_keys_scoped`], also saying how many `ValidatePointers` passes its
/// `AssertValid` ran (0 or 1). With `apart`, the same identities as `keys` in a form other
/// threads may ask, the geometric tests of what no earlier check found clean are worked out
/// ahead, beside each other ([`parts::settle`]); the passes below then run without those that
/// passed.
fn check_with_keys_counted(
    k: &mut Kernel,
    b: &mut Brep,
    level: CheckLevel,
    keys: &dyn Fn(EntityRef) -> ObjectRef,
    apart: Option<&(dyn Fn(EntityRef) -> ObjectRef + Sync)>,
    scope: ValidityScope,
) -> Result<(BrepCheck, usize)> {
    use crate::geom::check_memo;
    crate::profile::profile_scope!(k, "check::whole");
    let mut standing = standing_where_trims_lack(b)?;
    // not upstream: the incremental check ([`crate::geom::check_memo`]): the geometric
    // tests of entities whose neighbourhoods passed them before are skipped, and a body
    // found valid with no report at all leaves its neighbourhoods clean
    let salt = check_memo::salt(k, scope == ValidityScope::Stitched);
    let may_lack_trims = standing.is_some();
    // not upstream: with the memo on, a body that has its trims is checked on a copy too. A
    // check run on the body itself leaves there what it measured and linked (the gaps it caches
    // on the uses, its surfaces' owners), and one that skips the neighbourhoods an earlier check
    // found clean leaves none of it, so the body, and every operation after it, would depend on
    // whether, and when, another check had met them: a design's checks run beside its
    // evaluation and share one memo, and the same design gave other last bits from one run to
    // the next. On the copy, `b` keeps nothing of any check, as it keeps nothing of one that
    // builds missing trims (above).
    if standing.is_none() && salt.is_some() {
        standing = Some(b.clone_standing_for_self_keeping_definitions()?);
    }
    let stars = |b: &Brep, salt| {
        check_memo::Stars::of(b, salt, level.code(), |f| {
            !may_lack_trims || trims_present(b, f)
        })
    };
    if let Some(salt) = salt {
        check_memo::begin(k, stars(standing.as_ref().unwrap_or(b), salt));
    }
    let stamps = salt.map(|_| standing.as_ref().unwrap_or(b).write_stamps());
    let ran = match give_face_trims(k, standing.as_mut()) {
        Ok(given) => {
            let b = standing.as_mut().unwrap_or(b);
            // (without the memo every test runs here: the check's full, uncached mode)
            let ahead = match apart {
                Some(keys) if salt.is_some() => {
                    let stitched = scope == ValidityScope::Stitched;
                    crate::profile::profile_scope!(k, "check::parts_beside");
                    parts::settle(k, b, level.code(), stitched, keys, &given)
                }
                _ => parts::Ahead::default(),
            };
            let settled = Settled {
                given,
                ahead,
                ..Settled::default()
            };
            check_once(k, b, level, keys, scope, &settled)
        }
        Err(e) => Err(e),
    };
    let b = standing.as_mut().unwrap_or(b);
    let (clean, after) = match (&ran, salt) {
        (Ok((c, _, true)), Some(salt))
            if c.pointers.is_passed()
                && c.assert_valid == Some(true)
                && c.pointer_reports.is_empty()
                && c.reports.is_empty() =>
        {
            // a check that wrote nothing left the digests it began with
            let written = stamps.as_ref() != Some(&b.write_stamps());
            (true, written.then(|| stars(b, salt)))
        }
        _ => (false, None),
    };
    check_memo::end(k, clean, after.as_ref());
    ran.map(|(c, passes, _)| (c, passes))
}

/// One run of [`check_with_keys_counted`] on the body it checks, also saying whether the
/// pointer check found every face whole. `given` names the faces [`give_face_trims`] built
/// trims for, and says which geometric tests passed ahead.
fn check_once(
    k: &mut Kernel,
    b: &mut Brep,
    level: CheckLevel,
    keys: &dyn Fn(EntityRef) -> ObjectRef,
    scope: ValidityScope,
    given: &Settled,
) -> Result<(BrepCheck, usize, bool)> {
    let mut pointer_reports = AssertArray::new();
    let before = b.write_stamps();
    let mut faces_whole = true;
    let (pointers, exclusion_failed) = {
        crate::profile::profile_scope!(k, "check::pointers");
        validate_pointers_traced(
            k,
            b,
            Some(&mut pointer_reports),
            level.code(),
            false,
            keys,
            &mut faces_whole,
            false,
            given,
        )?
    };
    let pointers_repeat = !(k.memoize_curve_caches
        && pointers.is_passed()
        && !exclusion_failed
        && faces_whole
        && !pointer_reports.reports().iter().any(is_failure)
        && b.write_stamps() == before);
    let mut reports = AssertArray::new();
    let assert_valid = if pointer_reports.reports().iter().any(is_failure) {
        None
    } else {
        Some(assert_valid_with(
            k,
            b,
            Some(&mut reports),
            level.code(),
            true,
            keys,
            scope,
            pointers_repeat,
            given,
        )?)
    };
    // Not upstream (#21105): a warning the first pointer pass reported (a turned-back
    // curve end, test 147) is said once. The second pass (`AssertValid`'s level-0
    // `ValidatePointers`, run when the first could not be skipped) reports it again; it is
    // dropped there, so the check says the same whether that pass ran or was skipped.
    let repeated: Vec<usize> = (0..reports.len())
        .rev()
        .filter(|&i| {
            reports
                .get(i)
                .is_some_and(|r| r.is_warning() && pointer_reports.contains(r))
        })
        .collect();
    for i in repeated {
        reports.remove_at(i);
    }
    let passes = usize::from(assert_valid.is_some() && pointers_repeat);
    Ok((
        BrepCheck {
            pointers,
            pointer_reports,
            assert_valid,
            reports,
        },
        passes,
        faces_whole,
    ))
}

/// `SmBrep::AssertValid(pAList, eTestLevel, eWalkTree)`: the B-rep checks (base
/// classes, `ValidatePointers` at level 0, the validate-only tolerance pass, Brep
/// tests 0-21; not upstream's `ContainsCoincidentTopology`, see `brep`) and, with `walk`,
/// `AssertValid` of every region, shell, face, loop, edge and vertex. Failed checks are appended to `reports`
/// in native order. (not upstream, #21105) Where a face of `b` lacks its UV trim curves, it
/// runs on a copy standing for `b`, as [`check_brep_with_keys`] does. `level` is `SM_LEVEL_0`..`SM_LEVEL_GIVEN` (0..4). `keys` gives the
/// geometry owners' identities (as for [`validate_pointers`](super::validate_pointers)). Returns `false` when a
/// check failed (at once when `ValidatePointers` does not succeed).
///
/// # Errors
///
/// [`crate::SolidError::InvalidInput`] for a level above 4 or broken topology links
/// upstream would dereference; [`crate::SolidError::Unported`] from a check not yet
/// ported; those of the geometric callees.
pub fn assert_valid(
    k: &mut Kernel,
    b: &mut Brep,
    reports: Option<&mut AssertArray>,
    level: u8,
    walk: bool,
    keys: &dyn Fn(EntityRef) -> ObjectRef,
) -> Result<bool> {
    assert_valid_scoped(k, b, reports, level, walk, keys, ValidityScope::Body)
}

/// [`assert_valid`] holding the tolerance pass to `scope`.
///
/// # Errors
///
/// As [`assert_valid`].
pub fn assert_valid_scoped(
    k: &mut Kernel,
    b: &mut Brep,
    reports: Option<&mut AssertArray>,
    level: u8,
    walk: bool,
    keys: &dyn Fn(EntityRef) -> ObjectRef,
    scope: ValidityScope,
) -> Result<bool> {
    if level > LEVEL_GIVEN {
        return Err(super::invalid("invalid assert test level"));
    }
    let mut standing = standing_where_trims_lack(b)?;
    let given = Settled {
        given: give_face_trims(k, standing.as_mut())?,
        ..Settled::default()
    };
    let b = standing.as_mut().unwrap_or(b);
    assert_valid_with(k, b, reports, level, walk, keys, scope, true, &given)
}

/// (not upstream, #21105) The B-rep a check runs on in place of `b`: a copy standing for it,
/// its faces' definitions kept ([`Brep::clone_standing_for_self_keeping_definitions`]), where
/// one of its faces lacks UV trim curves
/// ([`face_uv_curves_present`](crate::topology::trimming_tools::face_uv_curves_present)),
/// else `None`, and the check runs on `b`. The walk builds a face's missing trims (`CheckFace`,
/// a vertex use's UV point), and attaching a trim raises the tolerances of its edge and
/// vertices by an amount that depends on the trims the edge already has, so a check run on
/// `b` would leave those trims and raises, in the walk's order, on the body it was asked
/// about. On the copy the check builds and reads the same trims and reports the same, and `b`
/// keeps none of it: no trims, no raised tolerances, and none of the gaps or repairs the check
/// stores. A body that has its trims, the one a caller makes once
/// ([`create_missing_uv_trim_curves`](crate::topology::brep::p2::create_missing_uv_trim_curves)),
/// is checked on itself and builds none. A face whose trims cannot be looked up (a broken
/// loop link) counts as lacking them: the check, on the copy, is what reports the link.
///
/// # Errors
///
/// Those of the copy's geometry copies.
fn standing_where_trims_lack(b: &Brep) -> Result<Option<Brep>> {
    for &f in b.face_list() {
        if !trims_present(b, f) {
            return Ok(Some(b.clone_standing_for_self_keeping_definitions()?));
        }
    }
    Ok(None)
}

/// Whether face `f` of `b` has its UV trim curves; `false` where they cannot be looked up.
fn trims_present(b: &Brep, f: FaceId) -> bool {
    matches!(
        crate::topology::trimming_tools::face_uv_curves_present(b, f),
        Ok(true)
    )
}

/// (not upstream, #21131) Gives `standing`, the copy [`standing_where_trims_lack`] made for
/// `b`, its faces' missing UV trims before the check runs on it, so a check builds each of
/// them once. Each face's are built as `CheckFace` builds them
/// ([`create_uv_trim_curves`](crate::topology::trimming_tools::create_uv_trim_curves)), in
/// the pointer pass's face order, with the raise of their edges' and vertices' tolerances held
/// ([`Kernel::with_held_trim_raise_ref`]), so every test of the check still judges the body's
/// own tolerances. Returns the faces it built trims for or tried to: the pointer pass checks
/// them on a copy of its own made from this one, as it checks a face without trims, so it
/// builds none of the trims built here again and writes nothing for those faces on this copy
/// (so the second pass may still be skipped), and the walk builds none. Without this the
/// pointer pass builds them on a copy of its own, which it drops, and the walk builds them
/// again on this one. A face whose neighbourhood passed the check before
/// ([`face_clean`](crate::geom::check_memo::face_clean)) is left to the check, which skips its
/// tests. A face whose trims cannot all be built (a failed build, a broken link) keeps on the
/// copy those that were, like every other face, and is left to the check: `CheckFace` finds
/// its trims missing and reports its `UVTrimCurve` test
/// ([`check_face`](crate::topology::trimming_tools::check_face)), as on a copy nothing was
/// built for.
///
/// # Errors
///
/// Those of the face lookups; a cancellation.
fn give_face_trims(k: &Kernel, standing: Option<&mut Brep>) -> Result<BTreeSet<FaceId>> {
    let mut given = BTreeSet::new();
    let Some(copy) = standing else {
        return Ok(given);
    };
    // (a link it cannot follow is the check's to report)
    let _ = drop_wide_edges_ahead(k, copy);
    for f in crate::topology::brep::faces(copy, None)? {
        if trims_present(copy, f) || crate::geom::check_memo::face_clean(k, f) {
            continue;
        }
        k.check_cancelled("topology::brep::validation::check_brep")?;
        given.insert(f);
        let built = k.with_held_trim_raise_ref(|k| {
            crate::topology::trimming_tools::create_uv_trim_curves(k, copy, f)
        });
        if let Err(e) = built {
            if e.is_cancelled() {
                return Err(e);
            }
        }
    }
    Ok(given)
}

/// Most parts [`drop_wide_edges_ahead`] shares its edge uses out over, each on its own copy.
const MOST_WIDE_PARTS: usize = 32;

/// (not upstream) On a body with an edge whose tolerance alone fails the check
/// ([`edges_too_wide`](super::edges_too_wide)), its dear missing trims made beside each other on
/// copies and thrown away: those of such edges, and those on a face evaluated from its definition
/// (a station solve a sample). One edge use at a time, as one face can hold most of them. The
/// kernel keeps each drop by its content (`topology::edgeuse::p3::UvDropMemo`), so
/// [`give_face_trims`] then finds the same drops made. Nothing is written to `b`.
///
/// # Errors
///
/// Those of the links.
fn drop_wide_edges_ahead(k: &Kernel, b: &Brep) -> Result<()> {
    if !k.memoize_curve_caches || crate::beside::declines(k) {
        return Ok(());
    }
    let wide: BTreeSet<_> = super::edges_too_wide(b)?.into_iter().collect();
    if wide.is_empty() {
        return Ok(());
    }
    let mut uses = Vec::new();
    for &f in b.face_list() {
        if trims_present(b, f) || crate::geom::check_memo::face_clean(k, f) {
            continue;
        }
        let Some(fu) = crate::topology::face::p2::upward_faceuse(b, f)? else {
            continue;
        };
        let surface = b.face(f)?.surface.as_ref();
        let defined = surface.is_some_and(|s| s.procedural_definition().is_some());
        for eu in crate::topology::edgeuse::p1::faceuse_edgeuses(b, fu, false, None)? {
            if defined || b.edgeuse(eu)?.edge.is_some_and(|e| wide.contains(&e)) {
                uses.push((f, eu));
            }
        }
    }
    if uses.len() < 2 {
        return Ok(());
    }
    let parts = uses.len().min(MOST_WIDE_PARTS);
    let _ = crate::beside::work_beside(k, parts, |wk, i| {
        // (what a part cannot make, [`give_face_trims`] meets itself)
        let _ = drop_uses(wk, b, uses.iter().skip(i).step_by(parts).copied());
    });
    Ok(())
}

/// One part of [`drop_wide_edges_ahead`]: the trims of `uses`, each with its face, on a copy of
/// `b`, for the kernel's memo.
///
/// # Errors
///
/// Those of the copy; a cancellation.
fn drop_uses(wk: &Kernel, b: &Brep, uses: impl Iterator<Item = (FaceId, EdgeuseId)>) -> Result<()> {
    let k = wk.metadata_view(&wk.context);
    let mut copy = b.clone_standing_for_self_keeping_definitions()?;
    // a trimmed surface cache is one caller's at a time: each part keeps its own
    for f in copy.face_list().to_vec() {
        if let Some(surface) = copy.face_mut(f)?.surface.as_mut() {
            surface.detach_for_edit();
        }
    }
    for (f, eu) in uses {
        k.check_cancelled("topology::brep::validation::check_brep")?;
        let _ = k.with_held_trim_raise_ref(|k| {
            crate::topology::face::p3::create_uv_trim_curve_of_use(k, &mut copy, f, eu)
        });
    }
    Ok(())
}

/// [`assert_valid_scoped`]; without `pointers`, its `ValidatePointers` pass is taken as
/// succeeding with no report (for [`check_brep_with_keys`], which has just run one that proves
/// it). `given` names the faces [`give_face_trims`] built trims for.
#[allow(clippy::too_many_arguments)]
fn assert_valid_with(
    k: &mut Kernel,
    b: &mut Brep,
    reports: Option<&mut AssertArray>,
    level: u8,
    walk: bool,
    keys: &dyn Fn(EntityRef) -> ObjectRef,
    scope: ValidityScope,
    pointers: bool,
    given: &Settled,
) -> Result<bool> {
    if level > LEVEL_GIVEN {
        return Err(super::invalid("invalid assert test level"));
    }
    let index = base::Index::new(b);
    let mut cx = Cx {
        rep: Rep {
            array: reports,
            level,
            stitched: scope == ValidityScope::Stitched,
            near: None,
        },
        keys,
        given,
        index,
        edge_sets: edge::EdgeSets::default(),
        net_gaps: NetGapCache::default(),
        face_surfaces: FaceSurfaceCache::default(),
    };
    brep::brep(k, b, &mut cx, walk, pointers)
}

pub use brep::ToleranceGaps;

/// `SmBrep::ValidateAndUpdateTolerances(bValidateOnly, rbTolerancesViolatedOrUpdated,
/// .., pAList, eTestLevel)`: for every face's upward-faceuse edge use (an edge use and
/// its mate once) the vertex/edge and vertex/face gaps at both ends and the edge/face
/// gap. Unless `validate_only`, a vertex with a gap over half its tolerance (not upstream,
/// WR-679: upstream takes the whole tolerance) is grown to twice its larger gap, and an
/// edge with an edge/face gap over its tolerance is grown (with its vertices) to twice the
/// gap when the gap is under the B-rep's box diagonal / 800; tolerances only grow. The
/// gaps still over half the vertex tolerance (tests 0-3) or over the edge tolerance (test
/// 4) are then reported into `reports` (list 2 of `SmBrep`, about the edge use) at
/// `level` (0..4), in native order. Returns whether a gap was over its tolerance and the largest vertex gaps.
///
/// # Errors
///
/// [`crate::error::topology::TopologyFailure::Failed`] (`SM_ERR`) for an edge use end
/// without vertex (upstream's `NER`, after the reports and updates of the earlier edge
/// uses);
/// [`SolidError::InvalidInput`] for a level above 4 or broken topology links upstream
/// would dereference; those of the gap and bounding box computations.
pub fn validate_and_update_tolerances(
    k: &mut Kernel,
    b: &mut Brep,
    validate_only: bool,
    reports: Option<&mut AssertArray>,
    level: u8,
) -> Result<ToleranceGaps> {
    if level > LEVEL_GIVEN {
        return Err(super::invalid("invalid assert test level"));
    }
    let mut rep = Rep {
        array: reports,
        level,
        stitched: false,
        near: None,
    };
    let (ok, gaps) = brep::validate_and_update(k, b, &mut rep, validate_only)?;
    if !ok {
        return Err(SolidError::topology(
            "topology::brep::validation::validate_and_update_tolerances",
            crate::error::topology::TopologyFailure::VertexuseWithoutVertex,
        ));
    }
    Ok(gaps)
}

/// [`validate_and_update_tolerances`] growing tolerances, with no report list, skipping the
/// faces it found clean on a body before where the kernel's memo is on (not upstream;
/// `brep::validate_and_update_remembering`): the same tolerances and the same outputs where it
/// skips, since a skipped face is one whose tests would grow and report nothing.
///
/// # Errors
/// As [`validate_and_update_tolerances`].
pub(crate) fn update_tolerances_remembering(
    k: &mut Kernel,
    b: &mut Brep,
    level: u8,
) -> Result<ToleranceGaps> {
    let Some(salt) = crate::geom::check_memo::update_salt(k, b, level) else {
        return validate_and_update_tolerances(k, b, false, None, level);
    };
    if level > LEVEL_GIVEN {
        return Err(super::invalid("invalid assert test level"));
    }
    let mut rep = Rep {
        array: None,
        level,
        stitched: false,
        near: None,
    };
    let (ok, gaps) = brep::validate_and_update_remembering(k, b, &mut rep, salt)?;
    if !ok {
        return Err(SolidError::topology(
            "topology::brep::validation::validate_and_update_tolerances",
            crate::error::topology::TopologyFailure::VertexuseWithoutVertex,
        ));
    }
    Ok(gaps)
}

/// The virtual `AssertValid(pAList, eTestLevel, SM_NO_WALK)` of a curve outside any
/// B-rep (as the edge and edge-use checks run it on their curves): the checks of
/// `curve`'s class and, unless `level` is `SM_LEVEL_GIVEN` (4), of its base classes,
/// with the contained objects of a compound curve checked as upstream. The curve
/// reports as `key`; an ellipse's polar converter and contained objects report under
/// `key ^ (n << 48)` (`n = 1, 2, ..` in walk order), so keep bits 48.. of `key`
/// clear. Failed checks are appended to `reports` in native order. Returns `true`
/// when every check passed.
///
/// # Errors
///
/// [`crate::SolidError::InvalidInput`] for a level above 4 or where upstream's
/// behaviour is undefined (an offset curve without a base curve; a report past the
/// end of its label table); [`crate::SolidError::Unported`] from a check not yet
/// ported; those of the geometric callees.
pub fn curve_assert_valid(
    k: &Kernel,
    curve: &mut crate::curve::curve::Curve,
    reports: Option<&mut AssertArray>,
    level: u8,
    key: ObjectKey,
) -> Result<bool> {
    if level > LEVEL_GIVEN {
        return Err(super::invalid("invalid assert test level"));
    }
    let mut walk = curves::Walk::new(key);
    let polar_key = walk.next_key()?;
    edge::curve_in_walk(
        k, curve, reports, level, key, polar_key, None, None, &mut walk,
    )
}

/// Per-run upper bounds computed via certified B-spline nets during a validate-only
/// `AssertValid` run, reused across `brep::tolerances`, Edge test 13, and Vertex test 1 so
/// exact procedural definitions `S` need not be solved when the net triangle inequality
/// already bounds the check.
///
/// `certified_vertex_face` holds exact single-point proofs (`|V - N(uv)| + bound`) keyed per
/// vertex use so one use's certificate never masks another use's cached or uncached gap on
/// the same `(vertex, face)`.
/// `sampled_edge_face` holds sampled measurements over the same 20 sample parameters as
/// `GapFunction::crv_srf_gap`, bounded per sample via `N` + `bound` — it is NOT a full-span
/// curve-to-surface certificate (`docs/validity-and-tolerances.md` §10).
#[derive(Default)]
pub(super) struct NetGapCache {
    pub(super) sampled_edge_face: BTreeMap<EdgeuseId, f64>,
    pub(super) certified_vertex_face: BTreeMap<crate::topology::VertexuseId, f64>,
    pub(super) certified_vertex_edge:
        BTreeMap<(crate::topology::VertexId, crate::topology::EdgeId), f64>,
}

/// Per-face `(natural_uv_domain, closed_u, closed_v)` cached for one `AssertValid` run
/// while the B-rep's face arena is untouched (`Brep::faces_write_stamp`).
#[derive(Default)]
pub(super) struct FaceSurfaceCache {
    origin: Option<crate::topology::stamped::Origin>,
    faces_writes: u64,
    entries: BTreeMap<FaceId, (crate::geom::extent2d::Extent2d, bool, bool)>,
}

impl FaceSurfaceCache {
    pub(super) fn get_or_compute(
        &mut self,
        k: &Kernel,
        b: &Brep,
        f: FaceId,
    ) -> Result<Option<(crate::geom::extent2d::Extent2d, bool, bool)>> {
        let (cur_origin, cur_writes) = b.faces_write_stamp();
        if self.origin.as_ref() != Some(cur_origin) || self.faces_writes != cur_writes {
            self.entries.clear();
            self.origin = Some(cur_origin.clone());
            self.faces_writes = cur_writes;
        }
        if let Some(&cached) = self.entries.get(&f) {
            return Ok(Some(cached));
        }
        let Some(s) = b.face(f)?.surface.as_ref() else {
            return Ok(None);
        };
        let domain = s.natural_uv_domain_with_nurb(k)?;
        let closed_u = s
            .is_closed(
                k,
                &domain,
                crate::nurbs::b_spline_surface::SurfParamType::U,
                None,
                false,
            )?
            .0;
        let closed_v = s
            .is_closed(
                k,
                &domain,
                crate::nurbs::b_spline_surface::SurfParamType::V,
                None,
                false,
            )?
            .0;
        let val = (domain, closed_u, closed_v);
        self.entries.insert(f, val);
        Ok(Some(val))
    }
}

/// The state of one `AssertValid` run: the reports, the requested level, the geometry
/// owner identities and the list membership index.
struct Cx<'a> {
    rep: Rep<'a>,
    keys: &'a dyn Fn(EntityRef) -> ObjectRef,
    /// The faces whose trims the check built, or tried to, before its passes
    /// ([`give_face_trims`]), which its `ValidatePointers` checks on a copy.
    /// Also the geometric tests that passed ahead of the passes ([`parts::settle`]).
    given: &'a Settled,
    index: base::Index,
    edge_sets: edge::EdgeSets,
    net_gaps: NetGapCache,
    face_surfaces: FaceSurfaceCache,
}

impl Cx<'_> {
    /// Whether the base-class checks run (`eTestLevel != SM_LEVEL_GIVEN`).
    const fn bases(&self) -> bool {
        self.rep.level != LEVEL_GIVEN
    }
}

/// The reports of a run and its level (`pAList`, `eTestLevel`).
struct Rep<'a> {
    array: Option<&'a mut AssertArray>,
    level: u8,
    /// The tolerance pass runs under [`ValidityScope::Stitched`].
    stitched: bool,
    /// Not upstream: `Some` in the tests worked out ahead ([`parts`]), and then whether the
    /// tolerance pass met a gap within its limit but nearer it than [`near_limit`] allows.
    near: Option<bool>,
}

/// Not upstream: whether gap `gap`, within `limit`, is so near it that measuring it again could
/// put it past. A gap is measured once in a check and read from there by the tests after it; the
/// same gap measured in another order starts its solve from another guess or another use of the
/// vertex, and ends a few roundings away: the solves stop at [`crate::math::EFF_ZERO`] times the
/// size (1e-12), far below the 1e-9 left here, itself 1e-4 of the finest tolerance a body has.
fn near_limit(gap: f64, limit: f64) -> bool {
    gap <= limit && gap >= limit - (1e-4 * limit).max(1e-9)
}

/// The key of a curve or surface object (see the `seams` key note): the shim's
/// identity space and index.
fn geometry_key(space: u64, index: u32) -> ObjectKey {
    ObjectKey((space << 32) | u64::from(index))
}

/// Identity given to the UV spline while the validator checks an edge use.
fn uv_trim_reporter(edge_use: EdgeuseId) -> ObjectKey {
    geometry_key(UV_TRIM_SPACE, edge_use.index())
}

impl BrepCheck {
    /// Locate a tight-but-nonzero UV spline radius refusal in the same B-rep this
    /// check inspected. Return the edge of that trim, not an arena index from the
    /// diagnostic text. An edge's trims on its two faces draw one curve, so both may
    /// be refused: they name their one edge. Other findings are left unnamed.
    #[must_use]
    pub fn tight_uv_trim_edge(&self, brep: &Brep) -> Option<crate::topology::EdgeId> {
        // (a count past the reports: a check that failed without one)
        if !self.pointers.is_passed()
            || self.assert_valid.is_none()
            || self.failure_count() != self.failures().count()
        {
            return None;
        }
        let mut edges = self
            .failures()
            .map(|failure| Self::tight_uv_trim_edge_of(failure, brep));
        let edge = edges.next()??;
        edges.all(|other| other == Some(edge)).then_some(edge)
    }

    /// The edge of the UV trim whose tight radius `failure` reports.
    fn tight_uv_trim_edge_of(
        failure: &AssertReport,
        brep: &Brep,
    ) -> Option<crate::topology::EdgeId> {
        if failure.test_index != 13
            || obj_type_string(failure.reporting_type) != "SmBSplineCurve"
            || failure.name != "Bad CurveCusp"
            || !failure.value.is_finite()
            || !failure.tol3d.is_finite()
            || failure.value <= 0.0
            || failure.value >= failure.tol3d
        {
            return None;
        }
        let key = failure.owner?;
        let mut edges = crate::topology::brep::p2::edgeuses(brep, None)
            .ok()?
            .into_iter()
            .filter(|id| uv_trim_reporter(*id) == key)
            .filter_map(|id| {
                let use_ = brep.edgeuse(id).ok()?;
                use_.uv_trim_curve.as_ref()?;
                use_.edge
            });
        let edge = edges.next()?;
        edges.next().is_none().then_some(edge)
    }
}

/// One report of the release macros: who runs it, about which object, and its
/// tolerance, value and optional message.
struct Test<'m> {
    class: i64,
    list: u64,
    index: u64,
    reporter: Object,
    owner: Object,
    owner_type: i64,
    tol: f64,
    message: Option<Cow<'m, str>>,
}

impl Rep<'_> {
    /// `SM_ASSERT_TEST_NEED`: the test of level `test_level` runs
    /// (`!(eTestLevel < TestLevel)`).
    const fn need(&self, test_level: u8) -> bool {
        self.level >= test_level
    }

    /// `SM_ASSERT_TEST_NEED(.., test_level)` (no test requests): the level is
    /// `SM_LEVEL_0`..`SM_LEVEL_2` and at least `test_level`.
    const fn test_need(&self, test_level: u8) -> bool {
        self.level <= 2 && self.level >= test_level
    }

    /// `SM_ASSERT_BOOLEAN_REPORT(index, ..)` in a method of class `class` run by
    /// `this`: `ok` is the already level-gated predicate.
    fn this_bool(
        &mut self,
        b: &Brep,
        class: i64,
        this: impl Into<Object>,
        index: u64,
        ok: bool,
    ) -> Result<bool> {
        let this = this.into();
        self.add(
            b,
            ok,
            Test {
                class,
                list: 0,
                index,
                reporter: this,
                owner: this,
                owner_type: class,
                tol: UNDEF_DOUBLE,
                message: None,
            },
            || UNDEF_DOUBLE,
        )
    }

    /// `SM_ASSERT_VALUE_REPORT(index, .., tol, value, ..)` in a method of class
    /// `class` run by `this`; `value` is evaluated only when the test fails.
    fn this_value(
        &mut self,
        b: &Brep,
        class: i64,
        this: impl Into<Object>,
        index: u64,
        ok: bool,
        tol: f64,
        value: impl FnOnce() -> f64,
    ) -> Result<bool> {
        let this = this.into();
        self.add(
            b,
            ok,
            Test {
                class,
                list: 0,
                index,
                reporter: this,
                owner: this,
                owner_type: class,
                tol,
                message: None,
            },
            value,
        )
    }

    /// The release `SM_ASSERT_OBJ_*_REPORT` body: on a pass clears `GetLastAdd`, on a
    /// failure adds the report (when there is a list) and returns `false`.
    fn add(
        &mut self,
        b: &Brep,
        ok: bool,
        test: Test<'_>,
        value: impl FnOnce() -> f64,
    ) -> Result<bool> {
        if ok && self.near == Some(false) && test.class == class::BREP && test.list == 2 {
            self.near = Some(near_limit(value(), test.tol));
            return Ok(true);
        }
        let Some(array) = self.array.as_deref_mut() else {
            return Ok(ok);
        };
        if ok {
            array.set_last_add(false);
            return Ok(true);
        }
        let (reporter, _, _) = object_info(b, test.reporter)?;
        let (owner, _, owner_name) = object_info(b, test.owner)?;
        array.add_unique_delete_duplicate(AssertReport::new(ReportSpec {
            reporter: Some(reporter),
            test_index: test.index,
            test_class: test.class,
            owner: Some(owner),
            owner_type: test.owner_type,
            owner_type_string: Some(owner_name),
            other: None,
            other_type: 0,
            other_type_string: Some("NULL"),
            tol3d: crate::geom::tol::tol3d(test.tol),
            value: value(),
            list_index: test.list,
            message: test.message.map(|m| Cow::Owned(m.into_owned())),
        })?);
        Ok(false)
    }
}

/// The B-rep object (`this` of `SmBrep::AssertValid`).
const fn brep_object() -> Object {
    Object::Topology(EntityRef::Brep(BrepId::from_index(0)))
}

/// The class codes of the methods running the tests (`GetClassType()`).
mod class {
    pub(super) use crate::geom::assert_array::labels::{
        BREP_TYPE as BREP, EDGEUSE_TYPE as EDGEUSE, EDGE_TYPE as EDGE, FACEUSE_TYPE as FACEUSE,
        FACE_TYPE as FACE, LOOPUSE_TYPE as LOOPUSE, LOOP_TYPE as LOOP,
        OWNING_TOPOLOGY_TYPE as OWNING_TOPOLOGY, SHELL_TYPE as SHELL, TOPOLOGY_TYPE as TOPOLOGY,
        VERTEXUSE_TYPE as VERTEXUSE, VERTEX_TYPE as VERTEX,
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::curve::Curve;
    use crate::geom::assert_array::labels::BREP_TYPE;
    use crate::geom::extent1d::Extent1d;
    use crate::geom::vector3d::Vec3;
    use crate::math::det;
    use crate::nurbs::b_spline_curve::BSplineCurve;

    /// An edge use end without vertex makes the tolerance update an `SM_ERR` that says
    /// so.
    #[test]
    fn an_edge_use_end_without_vertex_is_a_typed_failure() {
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_box(
            &mut k,
            crate::math::Point3::ZERO,
            1.0,
            1.0,
            1.0,
        )
        .unwrap();
        let e = b.edge_list()[0];
        let eu = b.edge(e).unwrap().edgeuses[0];
        let vu = crate::topology::edgeuse::p1::vertexuse(&b, eu)
            .unwrap()
            .unwrap();
        b.vertexuse_mut(vu).unwrap().vertex = None;
        let err = validate_and_update_tolerances(&mut k, &mut b, true, None, 0).unwrap_err();
        assert_eq!(err.upstream_status(), Some(crate::error::SM_ERR), "{err:?}");
        assert_eq!(
            err.operation(),
            "topology::brep::validation::validate_and_update_tolerances"
        );
        assert_eq!(
            err.topology_failure(),
            Some(&crate::error::topology::TopologyFailure::VertexuseWithoutVertex)
        );
    }

    /// A `SmBrep::AssertValid` check (`assert_valid`) whose list holds the failed report
    /// of `SmBrep` test `index` (list 0) with owner type `owner`.
    fn check(assert_valid: bool, index: u64, owner: Option<&'static str>) -> BrepCheck {
        let mut reports = AssertArray::new();
        reports.add_unique_delete_duplicate(
            AssertReport::new(ReportSpec {
                test_index: index,
                test_class: BREP_TYPE,
                owner_type_string: owner,
                ..ReportSpec::default()
            })
            .unwrap(),
        );
        BrepCheck {
            pointers: PointerCheck::Passed,
            pointer_reports: AssertArray::new(),
            assert_valid: Some(assert_valid),
            reports,
        }
    }

    /// A report naming no owner type has no owner tag (#2013).
    #[test]
    fn line_omits_an_absent_owner_type() {
        let line = "SmBrep::Test #19 Region Connectivity: Regions found by topology \
                    traversal should be the same as the Brep's region list";
        assert_eq!(check(false, 19, None).lines(), [line]);
        let tagged = format!("{line} [owner SmBrep]");
        assert_eq!(check(false, 19, Some("SmBrep")).lines(), [tagged]);
    }

    /// The warning (test 21) stays listed and reachable but is not a failure line.
    #[test]
    fn warning_is_not_a_failure() {
        let c = check(true, 21, Some("SmBrep"));
        assert!(c.is_valid());
        assert_eq!(c.failure_count(), 0);
        assert_eq!(c.failures().count(), 0);
        let warnings: Vec<u64> = c.warnings().map(|r| r.test_index).collect();
        assert_eq!(warnings, [21]);
        assert_eq!(c.reports.len(), 1);
    }

    /// `AssertValid` returning `false` with only a warning listed still gives a line, so
    /// `is_valid` never contradicts it; a failure gives its own line instead.
    #[test]
    fn failed_assert_valid_with_only_a_warning_is_invalid() {
        let c = check(false, 21, Some("SmBrep"));
        assert_eq!(c.lines(), ["SmBrep::AssertValid failed without a report"]);
        assert!(!c.is_valid());
        let lines = check(false, 22, Some("SmBrep")).lines();
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with("SmBrep::Test #22 "), "{lines:?}");
    }

    /// A 10 mm box in a kernel of its own, with the check's memos and shortcuts on or off.
    fn checked_box(memoize: bool) -> (Kernel, Brep) {
        let mut k = Kernel {
            memoize_curve_caches: memoize,
            ..Kernel::default()
        };
        let b = crate::primitive::api_primitives::create_box(
            &mut k,
            crate::math::Point3::ZERO,
            10.0,
            10.0,
            10.0,
        )
        .unwrap();
        (k, b)
    }

    /// `check_brep` of `b`, with how many `ValidatePointers` passes `AssertValid` ran.
    fn check_counting(k: &mut Kernel, b: &mut Brep) -> (BrepCheck, usize) {
        check_brep_counted(k, b, CheckLevel::Level2, ValidityScope::Body).unwrap()
    }

    /// The whole check, as the reports and statuses print.
    fn printed(check: &BrepCheck) -> String {
        format!("{check:?}")
    }

    /// The second `ValidatePointers` (in `AssertValid`) is skipped after a first pass that
    /// reported nothing and wrote nothing, and the check says what it said with it.
    #[test]
    fn a_pointer_pass_that_writes_nothing_is_not_run_again() {
        let (mut k, mut b) = checked_box(true);
        // (a first check may store what the body lacks, such as its gaps)
        check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        let (skipped, passes) = check_counting(&mut k, &mut b);
        assert_eq!(passes, 0, "the second pointer pass ran");
        assert!(skipped.is_valid(), "{:?}", skipped.lines());

        let (mut k, mut b) = checked_box(false);
        check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        let (full, passes) = check_counting(&mut k, &mut b);
        assert_eq!(passes, 1, "without the shortcut the second pass runs");
        assert_eq!(printed(&skipped), printed(&full));
    }

    /// A check leaves a body it has checked before as it was (#21105): the gaps it stores
    /// are stored already, the tolerance pass takes `bValidateOnly` as its argument instead
    /// of setting and restoring it on the body, and no curve is repaired. Compared by
    /// value, not by write stamps: the vertex/face gap refresh clears the caches of the
    /// vertex's other uses on the face and stores only its own (`CalcVertexFaceGap`), so a
    /// later read of a sibling computes its gap again and stores the same value.
    #[test]
    fn a_repeated_check_leaves_the_body_as_it_was() {
        for memoize in [true, false] {
            let (mut k, mut b) = checked_box(memoize);
            check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
            let before = format!("{b:?}");
            let check = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
            assert!(check.is_valid(), "{:?}", check.lines());
            assert!(
                format!("{b:?}") == before,
                "a repeated check changed the body (memoize {memoize})"
            );
        }
    }

    /// What attaching a UV trim writes, entity by entity: each edge use's own trim slot and
    /// drop record, and the edge and vertex tolerances an attached trim raises. Not the gaps
    /// ([`written_fields`]): #21105 keeps a check's stored gaps as derived values.
    fn trims_and_tolerances(b: &Brep) -> Vec<String> {
        let mut out = Vec::new();
        for &e in b.edge_list() {
            let edge = b.edge(e).unwrap();
            out.push(format!("{e:?} {:x}", edge.tolerance.to_bits()));
            for &eu in &edge.edgeuses {
                let u = b.edgeuse(eu).unwrap();
                out.push(format!(
                    "{eu:?} {:?} {:?}",
                    u.uv_trim_curve, u.drop_curve_fail
                ));
            }
        }
        for &v in b.vertex_list() {
            let tolerance = b.vertex(v).unwrap().tolerance;
            out.push(format!("{v:?} {:x}", tolerance.to_bits()));
        }
        out
    }

    /// #21105 step 1: a check never creates a UV trim on the body it was given. A body whose
    /// faces lack trims keeps its trims and tolerances through `check_brep` at levels 2 and 0
    /// and through `assert_valid` with the walk, and a second check reports what the first
    /// did (invariant 11 of `docs/validity-and-tolerances.md`).
    #[test]
    fn a_check_of_faces_without_trims_leaves_their_trims_and_tolerances() {
        for level in [CheckLevel::Level2, CheckLevel::Level0] {
            let (mut k, mut b) = box_and_cylinder(true);
            let lacking = b
                .face_list()
                .iter()
                .filter(|&&f| {
                    !crate::topology::trimming_tools::face_uv_curves_present(&b, f).unwrap()
                })
                .count();
            assert!(lacking > 0, "the united body already has every trim");
            let before = trims_and_tolerances(&b);
            let first = check_brep(&mut k, &mut b, level).unwrap();
            assert!(first.is_valid(), "{level:?}: {:?}", first.lines());
            assert_eq!(
                trims_and_tolerances(&b),
                before,
                "{level:?}: the check wrote trims or tolerances on the body"
            );
            let second = check_brep(&mut k, &mut b, level).unwrap();
            assert_eq!(printed(&second), printed(&first), "{level:?}");
            assert_eq!(trims_and_tolerances(&b), before, "{level:?}: second check");
        }
        let (mut k, mut b) = box_and_cylinder(true);
        let before = trims_and_tolerances(&b);
        let naming = b.naming();
        let recorded = b.geometry_owner_keys().clone();
        let keys =
            |e: EntityRef| crate::topology::owner_identity_of(naming, recorded.get(&e).copied(), e);
        assert!(assert_valid(&mut k, &mut b, None, 2, true, &keys).unwrap());
        assert_eq!(
            trims_and_tolerances(&b),
            before,
            "AssertValid with the walk wrote trims or tolerances on the body"
        );
        // a level past 4 is refused before any copy is made
        let err = assert_valid(&mut k, &mut b, None, 5, true, &keys).unwrap_err();
        assert!(matches!(err, SolidError::InvalidInput { .. }), "{err:?}");
    }

    /// Replaces the curve of the box's first edge by a cubic B-spline along the same line
    /// whose second control point lies 0.001 of the edge behind its start: `ValidatePointers` takes the
    /// polygon for a reversal and straightens it, a write to the body.
    fn bend_first_edge(k: &Kernel, b: &mut Brep) -> crate::topology::EdgeId {
        use crate::nurbs::b_spline_curve::p1::{
            BSplineCurve, BSplineCurveForm, CanonicalData, KnotType,
        };
        let e = b.edge_list()[0];
        let ivl = b.edge(e).unwrap().interval;
        // (a copy of a curve has no owner: read it from the edge's own curve)
        let owner = b.edge(e).unwrap().curve.as_ref().unwrap().owner();
        let old = b.edge(e).unwrap().curve.clone().unwrap();
        let start = old.evaluate_point(k, ivl.min()).unwrap();
        let end = old.evaluate_point(k, ivl.max()).unwrap();
        let along = end - start;
        let control = [
            start,
            start - along * 0.001,
            start + along * 0.3,
            start + along * 0.7,
            end,
        ];
        let curve = BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 3,
            control_points: &control,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[4, 1, 4],
            knots: &[ivl.min(), 0.5 * (ivl.min() + ivl.max()), ivl.max()],
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })
        .unwrap();
        let mut bent = Curve::from(curve);
        bent.set_owner(owner, None);
        b.edge_mut(e).unwrap().curve = Some(bent);
        e
    }

    /// The second polygon point of edge `e`'s B-spline curve.
    fn second_control_point(b: &Brep, e: crate::topology::EdgeId) -> crate::math::Point3 {
        let crate::curve::curve::CurveKind::BSpline(base) =
            b.edge(e).unwrap().curve.as_ref().unwrap().kind()
        else {
            panic!("the bent edge is a B-spline");
        };
        base.gw_nurb().unwrap().cpts()[1].to_euclid()
    }

    /// A reversed curve end is reported, not repaired (#21105 step 2): the check leaves the
    /// edge curve as it is and says so in one warning (test 147, which does not fail the
    /// check), the same with and without the memoized pass. The bent curve doubles back
    /// along its line, so its speed vanishes inside it: the check now sees that too
    /// (`SmBSplineCurve` test 12), where upstream straightened the end first and then
    /// checked the straightened curve. The explicit fix path
    /// (`ValidateGeometry(bFixTolerances = TRUE)`) still straightens the end, and the
    /// body it leaves checks valid with no warning.
    #[test]
    fn a_reversed_end_is_reported_not_repaired() {
        let (mut k, mut b) = checked_box(true);
        let e = bend_first_edge(&k, &mut b);
        let bent = second_control_point(&b, e);
        let (reported, _) = check_counting(&mut k, &mut b);
        assert_eq!(
            second_control_point(&b, e),
            bent,
            "the check repaired the reversed end"
        );
        let warnings: Vec<_> = reported.warnings().map(|r| r.test_index).collect();
        assert_eq!(warnings, [147], "{reported:?}");
        let failures: Vec<_> = reported
            .failures()
            .map(|r| (r.reporting_type, r.test_index))
            .collect();
        assert_eq!(
            failures,
            [(crate::geom::assert_array::labels::B_SPLINE_CURVE_TYPE, 12)],
            "{:?}",
            reported.lines()
        );

        let (mut k, mut full_b) = checked_box(false);
        let e = bend_first_edge(&k, &mut full_b);
        let (full, _) = check_counting(&mut k, &mut full_b);
        assert_eq!(printed(&reported), printed(&full));
        assert_eq!(second_control_point(&full_b, e), bent);

        let naming = b.naming();
        let recorded = b.geometry_owner_keys().clone();
        let keys =
            |e: EntityRef| crate::topology::owner_identity_of(naming, recorded.get(&e).copied(), e);
        super::super::validate_geometry(&k, &mut b, e, true, &keys).unwrap();
        assert_ne!(
            second_control_point(&b, e),
            bent,
            "the fix path left the end reversed"
        );
        let (fixed, _) = check_counting(&mut k, &mut b);
        assert!(fixed.is_valid(), "{:?}", fixed.lines());
        assert_eq!(fixed.warnings().count(), 0, "{:?}", fixed.lines());
    }

    /// A face without UV trims is checked on a copy standing for the body, which the first
    /// pass shares between faces. A second pass would make its own copy from the same body
    /// and check the same faces the same way, so the copy leaves the pass whole (#21131);
    /// the check says what the full check says.
    #[test]
    fn a_face_checked_on_a_standing_copy_leaves_the_pass_whole() {
        let strip = |b: &mut Brep| {
            let f = b.face_list()[0];
            for l in crate::topology::face::p2::loops(b, f, false, None).unwrap() {
                let lu = b.loop_(l).unwrap().loopuse.unwrap();
                for eu in crate::topology::loopuse::edgeuses(b, lu, None, None).unwrap() {
                    b.edgeuse_mut(eu).unwrap().uv_trim_curve = None;
                }
            }
        };
        let (mut k, mut b) = checked_box(true);
        check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        strip(&mut b);
        assert!(
            !crate::topology::trimming_tools::face_uv_curves_present(&b, b.face_list()[0]).unwrap()
        );
        assert!(
            pass_whole(&k, &b),
            "a face checked on the standing copy left the pass not whole"
        );
        let (standing, _) = check_counting(&mut k, &mut b);
        assert!(standing.assert_valid.is_some(), "{:?}", standing.lines());

        let (mut k, mut b) = checked_box(false);
        check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        strip(&mut b);
        let (full, _) = check_counting(&mut k, &mut b);
        assert_eq!(printed(&standing), printed(&full));
    }

    /// Whether the first pointer pass of `b`'s check (on a copy, so `b` is left as it is)
    /// checks every face to the end (`faces_whole`).
    fn pass_whole(k: &Kernel, b: &Brep) -> bool {
        let naming = b.naming();
        let recorded = b.geometry_owner_keys().clone();
        let keys =
            |e: EntityRef| crate::topology::owner_identity_of(naming, recorded.get(&e).copied(), e);
        let mut copy = b.clone_standing_for_self().unwrap();
        let mut whole = true;
        let mut reports = AssertArray::new();
        let _ = validate_pointers_traced(
            k,
            &mut copy,
            Some(&mut reports),
            2,
            false,
            &keys,
            &mut whole,
            false,
            &Settled::default(),
        );
        whole
    }

    /// A 10 mm cube united with a cylinder of radius 4 standing on its x = 10 face: a
    /// boolean result whose new faces have no UV trim curves yet.
    fn box_and_cylinder(memoize: bool) -> (Kernel, Brep) {
        let mut k = Kernel {
            memoize_curve_caches: memoize,
            ..Kernel::default()
        };
        let bx = crate::primitive::api_primitives::create_box(
            &mut k,
            crate::math::Point3::ZERO,
            10.0,
            10.0,
            10.0,
        )
        .unwrap();
        let cyl = crate::primitive::api_primitives::create_cylinder(
            &mut k,
            crate::math::Point3::new(10.0, 5.0, 0.0),
            4.0,
            10.0,
        )
        .unwrap();
        let b = crate::boolean::api_brep::boolean_union(&mut k, bx, cyl).unwrap();
        (k, b)
    }

    /// A body changed at one face since a check that passed: the check that reads what the first
    /// found clean and works the rest out beside each other says what the full one does, on the
    /// sound body and on bodies broken in a face that did not change, in the one that did, and
    /// between the two.
    #[test]
    fn a_check_after_a_change_says_what_a_full_one_does() {
        use crate::math::Point3;
        use crate::primitive::api_curves::create_line_segment;
        use crate::primitive::api_primitives::create_cylinder_surface;
        use crate::surface::surface::{Surface, SurfaceKind};

        let (mut k, mut b) = box_and_cylinder(true);
        crate::topology::brep::p2::create_missing_uv_trim_curves(&k, &mut b).unwrap();
        let first = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        assert!(first.is_valid(), "{:?}", first.lines());
        let is_wall = |b: &Brep, f: FaceId| {
            let surface = b.face(f).unwrap().surface.as_ref().unwrap();
            matches!(surface.kind(), SurfaceKind::Cone(_))
        };
        let walls: Vec<FaceId> = b.face_list().to_vec();
        let wall = walls.into_iter().find(|&f| is_wall(&b, f)).unwrap();
        b.face_mut(wall).unwrap().tolerance *= 1.5;

        // the first line edge with the wall beside it (`on`), or with only faces beside it that
        // share no vertex with the wall, moved off its faces: what is at a vertex of a face that
        // fails is left to the check, so elsewhere nothing may be found clean ahead of it
        let displaced = |on: bool| {
            let mut b = b.clone_standing_for_self().unwrap();
            let corners =
                |f: FaceId| crate::topology::face::p4::vertices(&b, f, None, false, None).unwrap();
            let of_wall = corners(wall);
            let e = b
                .edge_list()
                .iter()
                .copied()
                .find(|&e| {
                    let curve = b.edge(e).unwrap().curve.as_ref().unwrap();
                    let faces = crate::topology::edge::faces(&b, e, None).unwrap();
                    let wanted = if on {
                        faces.contains(&wall)
                    } else {
                        let shares = |&f: &FaceId| corners(f).iter().any(|v| of_wall.contains(v));
                        !faces.iter().any(shares)
                    };
                    matches!(curve.kind(), crate::curve::curve::CurveKind::Line(_)) && wanted
                })
                .unwrap();
            let interval = b.edge(e).unwrap().interval;
            let old = b.edge(e).unwrap().curve.clone().unwrap();
            let shift = Vec3::new(0.25, 0.25, 0.25);
            let mut line = Curve::from(
                create_line_segment(
                    old.evaluate_point(&k, interval.min()).unwrap() + shift,
                    old.evaluate_point(&k, interval.max()).unwrap() + shift,
                )
                .unwrap(),
            );
            line.set_owner(old.owner(), None);
            b.edge_mut(e).unwrap().interval = line.natural_interval();
            b.edge_mut(e).unwrap().curve = Some(line);
            b
        };
        let wider = {
            let mut b = b.clone_standing_for_self().unwrap();
            let old = b.face(wall).unwrap().surface.clone().unwrap();
            let cone = create_cylinder_surface(&k, Point3::new(10.0, 5.0, 0.0), 4.2, 10.0).unwrap();
            let mut surface = Surface::from(cone);
            surface.set_owner(old.owner());
            surface.set_owner_zone_tol_3d(old.owner_zone_tol_3d());
            b.face_mut(wall).unwrap().surface = Some(surface);
            b
        };
        let bodies = [
            ("sound", b.clone_standing_for_self().unwrap()),
            ("an unchanged face", displaced(false)),
            ("the changed face", wider),
            ("between them", displaced(true)),
        ];
        let said = |c: Result<BrepCheck>| {
            c.map(|c| (c.is_valid(), c.lines()))
                .map_err(|e| e.to_string())
        };
        for (label, body) in bodies {
            // what the parts say, whenever no other test's call holds the workers
            if solidcore_par::threads() >= 2 {
                let naming = body.naming();
                let recorded = body.geometry_owner_keys().clone();
                let keys = |e: EntityRef| {
                    crate::topology::owner_identity_of(naming, recorded.get(&e).copied(), e)
                };
                let none = BTreeSet::new();
                // (asked again while another test's call holds the workers: nothing passes then)
                let ahead = (0..2000)
                    .map(|_| Settled {
                        ahead: parts::settle(&k, &body, 2, false, &keys, &none),
                        ..Settled::default()
                    })
                    .find(|settled| {
                        let any = body.face_list().iter().any(|&f| settled.face(&k, f));
                        if !any {
                            std::thread::sleep(std::time::Duration::from_millis(5));
                        }
                        any
                    })
                    .unwrap_or_default();
                let (faces, edges) = (body.face_list(), body.edge_list());
                let whole = ahead.region()
                    && faces.iter().all(|&f| ahead.face(&k, f) && ahead.seams(f))
                    && faces.iter().all(|&f| ahead.face_pointers(&k, f))
                    && edges.iter().all(|&e| ahead.edge(&k, e))
                    && body.vertex_list().iter().all(|&v| ahead.vertex(&k, v));
                let any = faces.iter().any(|&f| ahead.face(&k, f));
                assert!(any, "{label}: nothing passed ahead");
                assert_eq!(whole, label == "sound", "{label}: the parts");
            }
            let mut fast = body.clone_standing_for_self().unwrap();
            let mut full = body.clone_standing_for_self().unwrap();
            let fast = said(check_brep(&mut k, &mut fast, CheckLevel::Level2));
            let clean = k.check_memo.borrow().last_clean();
            assert!(clean[0] > 0, "{label}: no face was known clean");
            let mut fresh = Kernel::default();
            let full = said(check_brep_full(
                &mut fresh,
                &mut full,
                CheckLevel::Level2,
                ValidityScope::Body,
            ));
            assert_eq!(fast, full, "{label}");
            let valid = matches!(full, Ok((true, _)));
            assert_eq!(valid, label == "sound", "{label}: {full:?}");
        }
    }

    /// A body with an edge whose tolerance alone fails the check, its trims missing, is told the
    /// same whether the dear trims are made ahead, one edge use beside the other, or not; and an
    /// edge use's trim made alone is the one its face's trims hold.
    #[test]
    fn a_loose_edge_s_trims_made_ahead_change_no_finding() {
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_cylinder(
            &mut k,
            crate::math::Point3::ZERO,
            10.0,
            20.0,
        )
        .unwrap();
        let faces = b.face_list().to_vec();
        for &f in &faces {
            crate::topology::trimming_tools::clear_uv_trim_curves(&mut b, f).unwrap();
        }
        let whole = |k: &Kernel| {
            let mut whole = b.clone_standing_for_self().unwrap();
            for &f in &faces {
                crate::topology::trimming_tools::create_uv_trim_curves(k, &mut whole, f).unwrap();
            }
            whole
        };
        let whole = whole(&Kernel::default());
        for &f in &faces {
            let fu = crate::topology::face::p2::upward_faceuse(&b, f)
                .unwrap()
                .unwrap();
            let uses = crate::topology::edgeuse::p1::faceuse_edgeuses(&b, fu, false, None).unwrap();
            for eu in uses {
                let mut one = b.clone_standing_for_self().unwrap();
                crate::topology::face::p3::create_uv_trim_curve_of_use(
                    &Kernel::default(),
                    &mut one,
                    f,
                    eu,
                )
                .unwrap();
                let trim = |b: &Brep| {
                    let (c, _) = crate::topology::edgeuse::p1::uv_trim_curve(b, eu).unwrap();
                    let c = c.unwrap();
                    let ends = c.natural_interval();
                    [0.0, 0.3, 1.0].map(|s| c.evaluate_point(&k, ends.evaluate(s)).unwrap())
                };
                let far = |(p, q): (Vec3, Vec3)| p.distance(q);
                // (the face's own pass may move a trim's ends onto its neighbours', by rounding)
                let apart = trim(&one).into_iter().zip(trim(&whole)).map(far);
                assert!(apart.fold(0.0, f64::max) < 1e-9);
            }
        }
        let loose = 1000.5 * b.tolerance();
        for e in b.edge_list().to_vec() {
            b.edge_mut(e).unwrap().tolerance = loose;
        }
        assert!(!super::super::edges_too_wide(&b).unwrap().is_empty());
        let mut full = b.clone_standing_for_self().unwrap();
        let fast = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        let full = check_brep_full(
            &mut Kernel::default(),
            &mut full,
            CheckLevel::Level2,
            ValidityScope::Body,
        )
        .unwrap();
        assert!(!fast.is_valid());
        assert_eq!(fast.lines(), full.lines());
    }

    /// A gap within rounding of its limit does not pass ahead of a check; one clear of it, and one
    /// past it, are as they were.
    #[test]
    fn a_gap_at_its_limit_is_left_to_the_check() {
        let limit = 5.0e-6;
        assert!(near_limit(limit, limit));
        assert!(near_limit(limit - 5.0e-10, limit));
        assert!(!near_limit(limit - 2.0e-9, limit));
        assert!(!near_limit(0.0, limit));
        assert!(!near_limit(limit * 1.01, limit));
    }

    /// The fields a check may write, entity by entity: edge use trims and gaps, edge and
    /// vertex tolerances, vertex use gaps and UV points.
    fn written_fields(b: &Brep) -> Vec<String> {
        let mut out = Vec::new();
        for &e in b.edge_list() {
            let edge = b.edge(e).unwrap();
            out.push(format!(
                "{e:?} {:x} {:?}",
                edge.tolerance.to_bits(),
                edge.interval
            ));
            for &eu in &edge.edgeuses {
                let u = b.edgeuse(eu).unwrap();
                out.push(format!(
                    "{eu:?} {:?} {:?} {:?} {:?}",
                    u.uv_trim_curve, u.max_edge_face_gap, u.edge_ccw_edge_gap, u.drop_curve_fail
                ));
                if let Some(vu) = u.vertexuse {
                    let v = b.vertexuse(vu).unwrap();
                    out.push(format!(
                        "{vu:?} {:?} {:?} {:?}",
                        v.vertex_edge_gap, v.vertex_face_gap, v.uv_point
                    ));
                }
            }
        }
        for &v in b.vertex_list() {
            out.push(format!(
                "{v:?} {:x}",
                b.vertex(v).unwrap().tolerance.to_bits()
            ));
        }
        out
    }

    /// #21131: the first check of a body whose faces have no UV trims yet checks those faces
    /// on a copy standing for the body and writes nothing to the body in its first pointer
    /// pass, so the second pass is skipped. The check, and the body after it, are those of the
    /// full check.
    #[test]
    fn a_first_check_on_faces_without_trims_runs_one_pointer_pass() {
        let (mut k, mut b) = box_and_cylinder(true);
        assert!(
            b.face_list()
                .iter()
                .any(|&f| !crate::topology::trimming_tools::face_uv_curves_present(&b, f).unwrap()),
            "the united body already has every trim"
        );
        let (once, passes) = check_counting(&mut k, &mut b);
        assert!(once.is_valid(), "{:?}", once.lines());
        assert_eq!(
            passes, 0,
            "the second pointer pass ran after a first pass that wrote nothing"
        );

        let (mut k, mut full_b) = box_and_cylinder(false);
        let (full, passes) = check_counting(&mut k, &mut full_b);
        assert_eq!(passes, 1, "without the shortcut the second pass runs");
        assert_eq!(printed(&once), printed(&full));
        assert_eq!(written_fields(&b), written_fields(&full_b));
    }

    /// The UV trims `b` lacks, counted as the builds that give a copy of it its missing
    /// trims ([`create_missing_uv_trim_curves`](crate::topology::brep::p2::create_missing_uv_trim_curves)).
    fn missing_builds(k: &Kernel, b: &Brep) -> u64 {
        let mut copy = b.clone_standing_for_self().unwrap();
        let before = k.work_counters.uv_trim_builds();
        crate::topology::brep::p2::create_missing_uv_trim_curves(k, &mut copy).unwrap();
        k.work_counters.uv_trim_builds() - before
    }

    /// #21131: a check of a body whose faces lack UV trims builds each missing trim once,
    /// on its copy: `check_brep` at levels 2 and 0, with the memoized pointer pass and
    /// without it (where the second pointer pass runs), and `assert_valid` with the walk.
    #[test]
    fn a_check_builds_each_missing_trim_once() {
        for memoize in [true, false] {
            for level in [CheckLevel::Level2, CheckLevel::Level0] {
                let (mut k, mut b) = box_and_cylinder(memoize);
                let missing = missing_builds(&k, &b);
                assert!(missing > 0, "the united body already has every trim");
                let before = k.work_counters.uv_trim_builds();
                let check = check_brep(&mut k, &mut b, level).unwrap();
                assert!(check.is_valid(), "{level:?}: {:?}", check.lines());
                assert_eq!(
                    k.work_counters.uv_trim_builds() - before,
                    missing,
                    "{level:?}, memoize {memoize}: trims built by one check"
                );
            }
            let (mut k, mut b) = box_and_cylinder(memoize);
            let missing = missing_builds(&k, &b);
            let naming = b.naming();
            let recorded = b.geometry_owner_keys().clone();
            let keys = |e: EntityRef| {
                crate::topology::owner_identity_of(naming, recorded.get(&e).copied(), e)
            };
            let before = k.work_counters.uv_trim_builds();
            assert!(assert_valid(&mut k, &mut b, None, 2, true, &keys).unwrap());
            assert_eq!(
                k.work_counters.uv_trim_builds() - before,
                missing,
                "memoize {memoize}: trims built by AssertValid with the walk"
            );
        }
    }

    /// #21131: a repeated check of a body the memo found clean builds fewer trims than the
    /// first: the faces it skips are not given trims before it runs.
    #[test]
    fn a_repeated_check_builds_fewer_trims_than_the_first() {
        let (mut k, mut b) = box_and_cylinder(true);
        let mut builds = Vec::new();
        for _ in 0..2 {
            let before = k.work_counters.uv_trim_builds();
            assert!(check_brep(&mut k, &mut b, CheckLevel::Level2)
                .unwrap()
                .is_valid());
            builds.push(k.work_counters.uv_trim_builds() - before);
        }
        assert!(builds[1] < builds[0], "builds per check: {builds:?}");
    }

    /// #21131: the trims a check builds before its passes leave the tolerances its tests
    /// judge as they are. A box's edge moved 1e-3 off its face, whose trims are dropped, is
    /// still reported (`ValidateGeometry`, Brep test 61): attaching the face's trims would
    /// otherwise raise that edge's tolerance past the gap before the pointer pass reads it.
    #[test]
    fn a_check_of_a_face_without_trims_reports_an_edge_off_it() {
        use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData, KnotType};
        let (mut k, mut b) = checked_box(true);
        assert!(check_brep(&mut k, &mut b, CheckLevel::Level2)
            .unwrap()
            .is_valid());
        let f = b.face_list()[0];
        let mut first = None;
        for l in crate::topology::face::p2::loops(&b, f, false, None).unwrap() {
            let lu = b.loop_(l).unwrap().loopuse.unwrap();
            for eu in crate::topology::loopuse::edgeuses(&b, lu, None, None).unwrap() {
                b.edgeuse_mut(eu).unwrap().uv_trim_curve = None;
                if first.is_none() {
                    first = crate::topology::edgeuse::p1::edge(&b, eu).unwrap();
                }
            }
        }
        let e = first.unwrap();
        let interval = b.edge(e).unwrap().interval;
        let old = b.edge(e).unwrap().curve.clone().unwrap();
        let start = old.evaluate_point(&k, interval.min()).unwrap();
        let end = old.evaluate_point(&k, interval.max()).unwrap();
        let along = end - start;
        let axis = if along.x.abs() < 0.5 * along.length() {
            Vec3::new(1.0, 0.0, 0.0)
        } else {
            Vec3::new(0.0, 1.0, 0.0)
        };
        let across = along.cross(axis);
        let off = across * (1e-3 / across.length());
        let control = [start + off, end + off];
        let line = BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 1,
            control_points: &control,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[2, 2],
            knots: &[interval.min(), interval.max()],
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })
        .unwrap();
        let mut moved = Curve::from(line);
        moved.set_owner(old.owner(), None);
        b.edge_mut(e).unwrap().curve = Some(moved);
        for level in [CheckLevel::Level2, CheckLevel::Level0] {
            let c = check_brep(&mut k, &mut b, level).unwrap();
            assert!(
                c.lines().iter().any(|l| l.contains("Test #61")),
                "{level:?}: {:?}",
                c.lines()
            );
        }
    }

    /// The seam tests of a closed face (29, 31, 36) build the seam curve's cache at most once,
    /// and say what they and the whole check say without the memo, on a sound body and on one
    /// whose seam edge lies 0.5 mm off its face, which is refused.
    #[test]
    fn the_seam_tests_build_one_cache_and_still_refuse_a_moved_seam_edge() {
        use crate::curve::curve::p5::ON_SURFACE_BUILDS;
        use crate::surface::surface::{exact_pieces::exact_nurbs_surface, Surface, SurfaceKind};
        let run = |memoize: bool, moved: bool| {
            let mut k = Kernel {
                memoize_curve_caches: memoize,
                ..Kernel::default()
            };
            let mut b = crate::primitive::api_primitives::create_cylinder(
                &mut k,
                crate::math::Point3::ZERO,
                4.0,
                10.0,
            )
            .unwrap();
            let wall = b
                .face_list()
                .iter()
                .copied()
                .find(|&f| {
                    let surface = b.face(f).unwrap().surface.as_ref().unwrap();
                    matches!(surface.kind(), SurfaceKind::Cone(_))
                })
                .unwrap();
            // the wall as the B-spline it is: its seam has no ruling to stand for it
            let old = b.face(wall).unwrap().surface.as_ref().unwrap();
            let net = exact_nurbs_surface(&k, old).unwrap().unwrap().into_owned();
            let mut spline = Surface::from(net);
            spline.set_owner(old.owner());
            spline.set_owner_zone_tol_3d(old.owner_zone_tol_3d());
            b.face_mut(wall).unwrap().surface = Some(spline);
            if moved {
                let seam = b
                    .edge_list()
                    .iter()
                    .copied()
                    .find(|&e| crate::topology::edge::face_on_both_sides(&b, e, wall).unwrap())
                    .unwrap();
                let interval = b.edge(seam).unwrap().interval;
                let old = b.edge(seam).unwrap().curve.clone().unwrap();
                let off = Vec3::new(0.5, 0.5, 0.0);
                let line = BSplineCurve::create_line_segment(
                    3,
                    old.evaluate_point(&k, interval.min()).unwrap() + off,
                    old.evaluate_point(&k, interval.max()).unwrap() + off,
                )
                .unwrap();
                let mut line = Curve::from(line);
                line.set_owner(old.owner(), None);
                b.edge_mut(seam).unwrap().interval = line.natural_interval();
                b.edge_mut(seam).unwrap().curve = Some(line);
            }
            let mut ask =
                || crate::topology::face::p4::face_seam_problem(&k, &mut b, wall).unwrap();
            // (the first may make trims and measure gaps, which build caches of their own)
            ask();
            ON_SURFACE_BUILDS.with(|n| n.set(0));
            let problem = ask();
            let builds = ON_SURFACE_BUILDS.with(std::cell::Cell::get);
            let check = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
            (problem, builds, check)
        };
        for moved in [false, true] {
            let (with, builds, check) = run(true, moved);
            let (without, fresh_builds, full) = run(false, moved);
            assert!(moved || builds <= 1, "{builds} builds");
            assert!(builds <= fresh_builds, "{builds} > {fresh_builds}");
            assert_eq!(with, without, "moved {moved}");
            assert_eq!(check.is_valid(), full.is_valid(), "moved {moved}");
            assert_eq!(check.lines(), full.lines(), "moved {moved}");
            assert!(!moved || !check.is_valid(), "a moved seam edge passed");
        }
    }

    /// #21131: a check of a body whose faces lack their trims reports a corner moved 1e-3
    /// off its edges (`ValidateGeometry`, Brep test 61), as main does. Checking a face reads
    /// its surface cache, whose trims grow the corner's tolerance over the gap they find; the
    /// check builds those trims before its passes, so its pointer pass checks those faces on a
    /// copy of its own, as it checks a face without trims, and the corner keeps its tolerance.
    /// `assert_valid`, whose only pointer pass is `AssertValid`'s own, reports it too.
    #[test]
    fn a_check_of_faces_without_trims_reports_a_corner_off_its_edges() {
        let (mut k, mut b) = checked_box(true);
        assert!(check_brep(&mut k, &mut b, CheckLevel::Level2)
            .unwrap()
            .is_valid());
        for f in b.face_list().to_vec() {
            for l in crate::topology::face::p2::loops(&b, f, false, None).unwrap() {
                let lu = b.loop_(l).unwrap().loopuse.unwrap();
                for eu in crate::topology::loopuse::edgeuses(&b, lu, None, None).unwrap() {
                    b.edgeuse_mut(eu).unwrap().uv_trim_curve = None;
                }
            }
        }
        let v = b.vertex_list()[0];
        let point = b.vertex(v).unwrap().point;
        b.vertex_mut(v).unwrap().point = point + Vec3::new(1.0, 1.0, 1.0) * (1e-3 / 3f64.sqrt());
        for level in [CheckLevel::Level2, CheckLevel::Level0] {
            let c = check_brep(&mut k, &mut b, level).unwrap();
            assert!(
                c.lines().iter().any(|l| l.contains("Test #61")),
                "{level:?}: {:?}",
                c.lines()
            );
        }
        let naming = b.naming();
        let recorded = b.geometry_owner_keys().clone();
        let keys =
            |e: EntityRef| crate::topology::owner_identity_of(naming, recorded.get(&e).copied(), e);
        let mut reports = AssertArray::new();
        assert!(!assert_valid(&mut k, &mut b, Some(&mut reports), 2, true, &keys).unwrap());
        let lines: Vec<String> = reports.reports().iter().map(report_line).collect();
        assert!(
            lines.iter().any(|l| l.contains("Test #61")),
            "assert_valid: {lines:?}"
        );
    }

    /// #18212: the two edges of face 9 of the `blend.feature_executive` case
    /// `single_face_fillet1019_6` (its base body) that start at the same vertex: e21, a
    /// line along -y, and e24, a cubic B-spline. e24 leaves the vertex with a hook (its
    /// tangent turns back within its first two spans, 1e-5 long), then runs off at about
    /// 38 degrees to the line. The hook makes every piece of e24 that holds its start
    /// half closed, so the coincidence check splits e24 toward the vertex again and
    /// again (`split_in_three`).
    const E24_POINTS: [[f64; 3]; 49] = [
        [-23.583494549520516, -18.522825108202344, 20.76275230723294],
        [-23.58349459143391, -18.52282395378618, 20.762751828162166],
        [-23.583494595634157, -18.5228233855534, 20.762751780152975],
        [-23.583494490683165, -18.52282618259411, 20.762752979743382],
        [-23.583494480323253, -18.522826458695306, 20.76275309815723],
        [-23.583494475854078, -18.522826775110488, 20.76275314923958],
        [-23.583494459603386, -18.52282701089772, 20.762753334984925],
        [-23.57975849664189, -18.577033463388723, 20.80545537693825],
        [-23.576299150809056, -18.59481795336009, 20.840961491732475],
        [-23.570566298018644, -18.641506058425936, 20.891588722963668],
        [-23.54654350148155, -18.837146673962945, 21.103735749857037],
        [-23.50653855063268, -19.044679767419034, 21.327508136798212],
        [-23.455165778582174, -19.239079127244253, 21.53590303455785],
        [-23.40349431437229, -19.434608766052875, 21.745509584317777],
        [-23.335658662649085, -19.63623910179359, 21.96038290867134],
        [-23.256275701436827, -19.828640610325692, 22.164139357777195],
        [-23.074565734169486, -20.269053405258784, 22.630543950552934],
        [-22.819172928322157, -20.701735998971227, 23.082036679774845],
        [-22.487751803872957, -21.10604782090713, 23.495808567678164],
        [-22.340142761229725, -21.286121076842413, 23.6800951678386],
        [-22.184240193141484, -21.453672645044414, 23.849943504779972],
        [-22.005844048743693, -21.621357645936385, 24.017970032779992],
        [-21.887249900768204, -21.7328312423876, 24.1296706695438],
        [-21.767080516242284, -21.836521080702738, 24.232709389564906],
        [-21.63461668383053, -21.940843293861924, 24.335365007227068],
        [-21.50189328039518, -22.04536993281161, 24.438221784883392],
        [-21.3695751656428, -22.14064516919224, 24.53098268154603],
        [-21.22296483491195, -22.236366133425825, 24.62298129408234],
        [-21.07615235958569, -22.3322190765963, 24.715106753220912],
        [-20.932020914683036, -22.41755908610193, 24.795953912783766],
        [-20.771654379641078, -22.502666145431935, 24.875125579042553],
        [-20.61121003287725, -22.58781449970435, 24.95433566032149],
        [-20.455930010450004, -22.661498076158615, 25.021442324367364],
        [-20.282825292484432, -22.733707553710197, 25.085375223486487],
        [-20.168212803509658, -22.78151738839882, 25.127705142517772],
        [-20.056935280731047, -22.823934953036566, 25.164421683625797],
        [-19.937305755801546, -22.86516127680678, 25.19910297484565],
        [-19.81778136440151, -22.906351369814335, 25.233753787247217],
        [-19.702341267930038, -22.942088438398383, 25.262790246539474],
        [-19.57848521208208, -22.976010541556747, 25.28910281100417],
        [-19.454798265032633, -23.009886328642242, 25.315379449198392],
        [-19.33589327912489, -23.038354204575455, 25.336152176336377],
        [-19.208765003590884, -23.06433026986784, 25.353476642490936],
        [-19.081869599573096, -23.090258752624514, 25.37076937396897],
        [-18.960376411451612, -23.11093009443519, 25.382777570192548],
        [-18.83112589494237, -23.128431954946468, 25.390636145229386],
        [-18.72734100533557, -23.142485505447727, 25.3969463818512],
        [-18.627420157321055, -23.1532564794986, 25.399999883347043],
        [-18.522831575897523, -23.161612169449725, 25.399999999996652],
    ];
    /// e24's knots: its breakpoints, the ends four times and the others three times
    /// (a C0 piecewise cubic).
    const E24_BREAKS: [f64; 17] = [
        1.3321546162e-5,
        2.2457257262e-5,
        2.335906065e-5,
        0.207344008492958,
        1.076095040715497,
        1.949897175135157,
        3.950056337993551,
        4.840891464011217,
        5.433100634861487,
        6.026470275991541,
        6.620658048186671,
        7.215134127251169,
        7.608736241961278,
        8.001992448923703,
        8.394711717387553,
        8.78671160905571,
        9.101477588963798,
    ];
    const E21_POINTS: [[f64; 3]; 2] = [
        [-23.583494648739176, -18.522825582433015, 20.762751173157692],
        [-23.58349464873918, -23.58349464873912, 20.76275117315766],
    ];
    const E21_KNOTS: [f64; 4] = [
        0.6216137551118551,
        0.6216137551118551,
        0.6548401635662747,
        0.6548401635662747,
    ];
    const E21_POINT: [f64; 3] = [-23.583494648739105, 76.15431973709104, 20.762751173158243];
    const E21_VECTOR: [f64; 3] = [-7.464240906760062e-16, -1.0, -5.8314382084062985e-15];
    const E21_DOMAIN: [f64; 2] = [0.6216137551118551, 0.6548401635662747];
    const E21_SCALE: f64 = 152.3086394741821;

    /// e21 (the line) and e24 (the B-spline) with their edge intervals.
    fn issue_18212_edges() -> ((Curve, Extent1d), (Curve, Extent1d)) {
        use crate::curve::line::Line;
        use crate::nurbs::math::{CPoint, NOW};
        let cpoint = |p: &[f64; 3]| CPoint {
            x: p[0],
            y: p[1],
            z: p[2],
            w: NOW,
        };
        let e24_points: Vec<CPoint> = E24_POINTS.iter().map(cpoint).collect();
        let last = E24_BREAKS.len() - 1;
        let e24_knots: Vec<f64> = E24_BREAKS
            .iter()
            .enumerate()
            .flat_map(|(i, &u)| std::iter::repeat_n(u, if i == 0 || i == last { 4 } else { 3 }))
            .collect();
        assert_eq!(e24_knots.len(), 53);
        let e24 = BSplineCurve::from_data(3, 48, 52, 3, &e24_points, &e24_knots).unwrap();
        let e24_interval = Extent1d::from_min_max(E24_BREAKS[0], E24_BREAKS[last]);
        let e21_points: Vec<CPoint> = E21_POINTS.iter().map(cpoint).collect();
        let e21_base = BSplineCurve::from_data(3, 1, 3, 1, &e21_points, &E21_KNOTS).unwrap();
        let [x, y, z] = E21_POINT;
        let [vx, vy, vz] = E21_VECTOR;
        let e21 = Line::from_parts(
            e21_base,
            Vec3::new(x, y, z),
            Vec3::new(vx, vy, vz),
            Extent1d::from_min_max(E21_DOMAIN[0], E21_DOMAIN[1]),
            E21_SCALE,
            false,
        );
        let e21_interval = Extent1d::from_min_max(E21_DOMAIN[0], E21_DOMAIN[1]);
        (
            (Curve::from(e21), e21_interval),
            (Curve::from(e24), e24_interval),
        )
    }

    /// #18212: test 34 does not report e21 and e24, which only share a vertex, as
    /// partially coincident at any tolerance. Before, it did at every tolerance whose
    /// split put a piece of e24 inside the stretch next to the vertex where the two
    /// run within the tolerance of each other (1.4e-3, 1.4897e-3, 2.5e-3, 4e-3 and
    /// 1e-2 among the issue's), and not at the tolerances between.
    #[test]
    fn face34_edges_that_only_share_a_vertex_are_not_partially_coincident() {
        let k = Kernel::default();
        let ((c21, i21), (c24, i24)) = issue_18212_edges();
        let issue = [
            1e-4, 5e-4, 1e-3, 1.3e-3, 1.4e-3, 1.4897e-3, 2e-3, 2.5e-3, 2.889e-3, 4e-3, 1e-2,
        ];
        // and 200 tolerances spaced evenly in log from 1e-5 to 2e-2
        let sweep = (0..200).map(|i| 1e-5 * det::powf(2000.0_f64, f64::from(i) / 199.0));
        for t in issue.into_iter().chain(sweep) {
            let found = face::partially_coincident(&k, &c21, &i21, &c24, &i24, t).unwrap();
            assert!(!found, "tol {t:e}");
            let found = face::partially_coincident(&k, &c24, &i24, &c21, &i21, t).unwrap();
            assert!(!found, "tol {t:e}, e24 first");
        }
    }

    /// #18212, the counter-cases: edges that really share a stretch stay partially
    /// coincident, from the shared vertex on (the first half of e21 against e21) and
    /// through the hook's splits (e24 over [1, 3] against e24, all of e24 against
    /// itself).
    #[test]
    fn face34_edges_that_share_a_stretch_stay_partially_coincident() {
        let k = Kernel::default();
        let ((c21, i21), (c24, i24)) = issue_18212_edges();
        let half = Extent1d::from_min_max(i21.min(), 0.5 * (i21.min() + i21.max()));
        let middle = Extent1d::from_min_max(1.0, 3.0);
        for t in [1e-5, 1.4e-3, 2.889e-3, 4e-3, 1e-2] {
            let found = face::partially_coincident(&k, &c21, &half, &c21, &i21, t).unwrap();
            assert!(found, "tol {t:e}, half of e21");
            let found = face::partially_coincident(&k, &c24, &middle, &c24, &i24, t).unwrap();
            assert!(found, "tol {t:e}, e24 over [1, 3]");
            let found = face::partially_coincident(&k, &c24, &i24, &c24, &i24, t).unwrap();
            assert!(found, "tol {t:e}, all of e24");
        }
    }

    /// The edge of a key the check gives an edge, an edge use, a trim or an edge's curve is read
    /// back through the encoders' own keys, so a change to the keying fails here.
    #[test]
    fn edge_of_report_key_reads_back_every_key_the_check_gives_an_edge() {
        use crate::topology::brep::validation::{
            edge_of_report_key, EDGE_CURVE_SPACE, UV_TRIM_SPACE,
        };
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_box(
            &mut k,
            crate::math::Point3::ZERO,
            1.0,
            1.0,
            1.0,
        )
        .unwrap();
        crate::topology::brep::p2::create_missing_uv_trim_curves(&k, &mut b).unwrap();
        let key_of = |object| object_info(&b, object).unwrap().0;
        let mut trims = 0;
        for &e in b.edge_list() {
            assert_eq!(
                edge_of_report_key(&b, key_of(Object::Topology(EntityRef::Edge(e)))),
                Some(e)
            );
            assert_eq!(
                edge_of_report_key(&b, geometry_key(EDGE_CURVE_SPACE, e.index())),
                Some(e)
            );
            for &eu in &b.edge(e).unwrap().edgeuses {
                let of_use = key_of(Object::Topology(EntityRef::Edgeuse(eu)));
                assert_eq!(edge_of_report_key(&b, of_use), Some(e));
                assert_eq!(edge_of_report_key(&b, uv_trim_reporter(eu)), Some(e));
                if let Ok((trim, ..)) = object_info(&b, Object::Trim(eu)) {
                    trims += 1;
                    assert_eq!(edge_of_report_key(&b, trim), Some(e));
                    assert_eq!(trim.0 >> 32, UV_TRIM_SPACE);
                }
            }
        }
        assert!(trims > 0);

        let e = b.edge_list()[0];
        let edge_key = key_of(Object::Topology(EntityRef::Edge(e)));
        let face = b.face_list()[0];
        let vertex = b.vertex_list()[0];
        let other_keys = [
            key_of(Object::Topology(EntityRef::Face(face))),
            key_of(Object::Topology(EntityRef::Vertex(vertex))),
            key_of(Object::Topology(EntityRef::Brep(BrepId::from_index(0)))),
            key_of(Object::Surface(face)),
            ObjectKey(edge_key.0 | (1 << 48)),
            geometry_key(EDGE_CURVE_SPACE, u32::MAX),
            ObjectKey(edge_key.0 | u64::from(u32::MAX)),
        ];
        for key in other_keys {
            assert_eq!(edge_of_report_key(&b, key), None, "{key:?}");
        }
    }

    /// Step 6 validation fast paths (planar Test 12, planar vertexuse Test 5, lazy `edge_ends`,
    /// borrowed UV-trim length, `FaceSurfaceCache`, skip `is_tangent_sector`, certified polyline
    /// loop orientation, indexed face37/face38) must match `check_brep_full` (`memoize_curve_caches = false`)
    /// bit-for-bit on valid bodies, tangent edges, multi-hole faces, and invalid bodies alike.
    #[test]
    fn check_brep_fast_paths_match_check_brep_full_parity() {
        use crate::boolean::api_brep::boolean_difference;
        use crate::math::Point3;
        use crate::primitive::api_primitives::{create_box, create_cylinder};

        let mut bodies: Vec<(&str, Brep)> = Vec::new();

        // 1. Valid box with a through-cylinder hole (planar + cylindrical faces, circles + lines).
        {
            let mut k = Kernel::default();
            let a = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
            let c = create_cylinder(&mut k, Point3::new(5.0, 5.0, -1.0), 2.0, 12.0).unwrap();
            bodies.push(("box_minus_cyl", boolean_difference(&mut k, a, c).unwrap()));
        }

        // 2. WR-540 tangent cylinder resting on box face (exercises tangent sectors + WR-668).
        {
            let mut k = Kernel::default();
            let block = create_box(&mut k, Point3::new(20.0, 5.0, 5.0), 15.0, 15.0, 27.5).unwrap();
            let pin = create_cylinder(&mut k, Point3::new(25.0, 12.5, 22.5), 5.0, 25.0).unwrap();
            bodies.push((
                "wr_540_tangent",
                boolean_difference(&mut k, block, pin).unwrap(),
            ));
        }

        // 3. Invalid box: vertex displaced well off its faces (exercises failing Test 12 & tolerances).
        {
            let mut k = Kernel::default();
            let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
            let v = b.vertex_list()[0];
            let p = b.vertex(v).unwrap().point;
            b.vertex_mut(v).unwrap().point = Point3::new(p.x + 0.5, p.y + 0.5, p.z + 0.5);
            bodies.push(("displaced_vertex_box", b));
        }

        // 4. Small-scale tolerances (< VERTEXUSE_ZONE_TOL_3D = 1e-5) with vertex displaced
        //    between `face_tol` and `0.5 * VERTEXUSE_ZONE_TOL_3D` -> Test 12 must NOT falsely pass.
        {
            let mut k = Kernel::default();
            let mut b = create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0).unwrap();
            crate::topology::brep::p2::create_missing_uv_trim_curves(&k, &mut b).unwrap();
            b.set_tolerance(1e-7);
            for f in b.face_list().to_vec() {
                b.face_mut(f).unwrap().tolerance = 1e-7;
            }
            for e in b.edge_list().to_vec() {
                b.edge_mut(e).unwrap().tolerance = 1e-7;
            }
            for v in b.vertex_list().to_vec() {
                b.vertex_mut(v).unwrap().tolerance = 1e-7;
            }
            let v = b.vertex_list()[0];
            let p = b.vertex(v).unwrap().point;
            b.vertex_mut(v).unwrap().point = Point3::new(p.x + 3e-6, p.y + 3e-6, p.z + 3e-6);
            bodies.push(("small_tol_displaced_vertex", b));
        }

        // 5. Planar face with shrunk UV domain excluding a corner vertex -> Test 12 parity.
        {
            let mut k = Kernel::default();
            let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
            crate::topology::brep::p2::create_missing_uv_trim_curves(&k, &mut b).unwrap();
            let f = b.face_list()[0];
            let d = b.face(f).unwrap().uv_domain;
            let shrunk = crate::geom::extent2d::Extent2d::from_bounds(
                d.min().x + 2.0,
                d.min().y + 2.0,
                d.max().x - 2.0,
                d.max().y - 2.0,
            );
            b.face_mut(f).unwrap().uv_domain = shrunk;
            bodies.push(("shrunk_uv_domain_box", b));
        }

        // 6. Box with circular through-hole (exercises Plane + Ellipse gap certification
        //    and degree-2 rational Bezier loop orientation parity).
        {
            let mut k = Kernel::default();
            let block = create_box(&mut k, Point3::ZERO, 20.0, 20.0, 10.0).unwrap();
            let hole = create_cylinder(&mut k, Point3::new(10.0, 10.0, -2.0), 3.0, 14.0).unwrap();
            bodies.push((
                "box_with_cyl_hole",
                boolean_difference(&mut k, block, hole).unwrap(),
            ));
        }

        // 7. Invalid box: edge curve displaced off its planar faces -> must NOT falsely pass
        //    Plane + Line edge-face gap certification.
        {
            let mut k = Kernel::default();
            let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
            crate::topology::brep::p2::create_missing_uv_trim_curves(&k, &mut b).unwrap();
            let e = b.edge_list()[0];
            let ivl = b.edge(e).unwrap().interval;
            let p0 = b
                .edge(e)
                .unwrap()
                .curve
                .as_ref()
                .unwrap()
                .evaluate_point(&k, ivl.min())
                .unwrap();
            let p1 = b
                .edge(e)
                .unwrap()
                .curve
                .as_ref()
                .unwrap()
                .evaluate_point(&k, ivl.max())
                .unwrap();
            let shift = Vec3::new(0.25, 0.25, 0.25);
            let shifted =
                crate::primitive::api_curves::create_line_segment(p0 + shift, p1 + shift).unwrap();
            b.edge_mut(e).unwrap().interval = shifted.natural_interval();
            b.edge_mut(e).unwrap().curve = Some(Curve::from(shifted));
            bodies.push(("displaced_edge_curve_box", b));
        }

        // 8. Box with a stale bad cached vertex_face_gap on one sibling vertexuse (must
        //    match check_brep_full whether visited before or after its uncached sibling).
        {
            let mut k = Kernel::default();
            let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
            crate::topology::brep::p2::create_missing_uv_trim_curves(&k, &mut b).unwrap();
            let vu = b.vertexuses().ids().next().unwrap();
            b.vertexuse_mut(vu).unwrap().vertex_face_gap.vertexuse = Some(vu);
            b.vertexuse_mut(vu).unwrap().vertex_face_gap.gap_3d = 1.0;
            bodies.push(("stale_cached_vfg_box", b));
        }

        // 9. Out-of-bounds plane whose `face.uv_domain` is wider than its surface's
        //    `natural_uv_domain`: edge outside the surface's natural domain must NOT be
        //    falsely certified against `face.uv_domain`.
        {
            let mut k = Kernel::default();
            let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
            crate::topology::brep::p2::create_missing_uv_trim_curves(&k, &mut b).unwrap();
            let f = b.face_list()[0];
            if let Some(surf) = b.face_mut(f).unwrap().surface.as_mut() {
                if let crate::surface::surface::SurfaceKind::Plane(plane) = surf.kind_mut() {
                    let nat = plane.step_uv_domain();
                    let shrunk = crate::geom::extent2d::Extent2d::from_bounds(
                        nat.min().x + 2.0,
                        nat.min().y + 2.0,
                        nat.max().x - 2.0,
                        nat.max().y - 2.0,
                    );
                    *plane.out_of_bounds_enabled_mut() = true;
                    plane.adjust_step_uv_domain(&shrunk).unwrap();
                }
            }
            bodies.push(("oob_plane_shrunk_natural_domain", b));
        }

        // 10. Cylinder closed edge (`start_v == end_v && start_vu != end_vu`) with stale
        //     cached gaps on `start_vu` while `end_vu` is uncached -> `end_vu` must fall
        //     back so sibling overwrite/reset on `start_vu` matches `check_brep_full`.
        {
            let mut k = Kernel::default();
            let mut b = create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0).unwrap();
            crate::topology::brep::p2::create_missing_uv_trim_curves(&k, &mut b).unwrap();
            let mut seeded = false;
            for &f in &b.face_list().to_vec() {
                let fu = crate::topology::face::p2::upward_faceuse(&b, f)
                    .unwrap()
                    .unwrap();
                for eu in
                    crate::topology::edgeuse::p1::faceuse_edgeuses(&b, fu, false, None).unwrap()
                {
                    let Some(mate) = crate::topology::edgeuse::p1::mate(&b, eu).unwrap() else {
                        continue;
                    };
                    let start_vu = crate::topology::edgeuse::p1::vertexuse(&b, eu)
                        .unwrap()
                        .unwrap();
                    let end_vu = crate::topology::edgeuse::p1::vertexuse(&b, mate)
                        .unwrap()
                        .unwrap();
                    let start_v = crate::topology::vertexuse::vertex(&b, start_vu).unwrap();
                    let end_v = crate::topology::vertexuse::vertex(&b, end_vu).unwrap();
                    if start_v == end_v && start_vu != end_vu {
                        b.vertexuse_mut(start_vu).unwrap().vertex_edge_gap.vertexuse =
                            Some(start_vu);
                        b.vertexuse_mut(start_vu).unwrap().vertex_edge_gap.gap_3d = 1.0;
                        b.vertexuse_mut(start_vu).unwrap().vertex_face_gap.vertexuse =
                            Some(start_vu);
                        b.vertexuse_mut(start_vu).unwrap().vertex_face_gap.gap_3d = 1.0;
                        seeded = true;
                        break;
                    }
                }
                if seeded {
                    break;
                }
            }
            assert!(seeded, "cylinder should have a closed circular edge");
            bodies.push(("closed_edge_stale_start_vu_cyl", b));
        }

        for (label, b) in bodies {
            let mut k_fast = Kernel::default();
            let mut b_fast = b.clone_standing_for_self().unwrap();
            let fast = check_brep_scoped(
                &mut k_fast,
                &mut b_fast,
                CheckLevel::Level2,
                ValidityScope::Body,
            )
            .unwrap();

            let mut k_full = Kernel::default();
            let mut b_full = b.clone_standing_for_self().unwrap();
            let full = check_brep_full(
                &mut k_full,
                &mut b_full,
                CheckLevel::Level2,
                ValidityScope::Body,
            )
            .unwrap();

            assert_eq!(fast.is_valid(), full.is_valid(), "{label} is_valid");
            assert_eq!(fast.lines(), full.lines(), "{label} lines");
            assert_eq!(
                fast.pointer_reports.len(),
                full.pointer_reports.len(),
                "{label} pointer_reports"
            );
            assert_eq!(fast.reports.len(), full.reports.len(), "{label} reports");
        }
    }

    #[test]
    fn valid_planar_box_check_once_leaves_write_stamps_unchanged() {
        use crate::math::Point3;
        use crate::primitive::api_primitives::create_box;
        use crate::topology::brep::p2::create_missing_uv_trim_curves;

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        create_missing_uv_trim_curves(&k, &mut b).unwrap();
        // Ensure edge/trim NURBs are materialized (as on freshly built boolean bodies).
        for e in b.edge_list().to_vec() {
            if let Some(c) = b.edge_mut(e).unwrap().curve.as_mut() {
                if let crate::curve::curve::CurveKind::Line(l) = c.kind_mut() {
                    l.ensure_nurb_for_assert().unwrap();
                }
            }
        }
        let before = b.write_stamps();
        let naming = b.naming();
        let keys = |e: EntityRef| crate::topology::scheme_owner_identity(naming, e);
        let (check, _, _) = check_once(
            &mut k,
            &mut b,
            CheckLevel::Level2,
            &keys,
            ValidityScope::Body,
            &Settled::default(),
        )
        .unwrap();
        assert!(check.is_valid(), "lines: {:?}", check.lines());
        assert_eq!(
            b.write_stamps(),
            before,
            "Plane gap certification + read-only curve check must keep write_stamps unchanged so check_with_keys_counted skips the second Stars::of"
        );
    }

    #[test]
    fn closed_edge_bad_start_preserves_end_report_parity_with_full_check() {
        use crate::math::Point3;
        use crate::primitive::api_primitives::create_cylinder;
        use crate::topology::edge;

        let mut k = Kernel::default();
        let mut b = create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0).unwrap();
        // Find a closed circular edge (same start and end vertex) and shorten its interval
        // min so the start endpoint moves past `vertex.tolerance / 2` while the end stays at
        // the vertex. Neither vertexuse carries a cached vertex_edge_gap.
        let closed_e = b
            .edge_list()
            .iter()
            .copied()
            .find(|&e| {
                let (v0, v1) = edge::start_end_vertices(&b, e).unwrap();
                v0.is_some() && v0 == v1
            })
            .expect("cylinder should have a closed circular edge");
        let ivl = b.edge(closed_e).unwrap().interval;
        b.edge_mut(closed_e).unwrap().interval =
            Extent1d::from_min_max(ivl.min() + 0.05, ivl.max());
        for eu in b.edge(closed_e).unwrap().edgeuses.clone() {
            if let Some(vu) = b.edgeuse(eu).unwrap().vertexuse {
                b.vertexuse_mut(vu).unwrap().vertex_edge_gap.reset();
                b.vertexuse_mut(vu).unwrap().vertex_face_gap.reset();
            }
        }
        let mut b_fast = b.clone_standing_for_self().unwrap();
        let mut b_full = b;
        let fast = check_brep_scoped(&mut k, &mut b_fast, CheckLevel::Level2, ValidityScope::Body)
            .unwrap();
        let full =
            check_brep_full(&mut k, &mut b_full, CheckLevel::Level2, ValidityScope::Body).unwrap();
        assert!(!fast.is_valid());
        assert_eq!(fast.is_valid(), full.is_valid());
        assert_eq!(fast.lines(), full.lines());
        assert_eq!(fast.reports.len(), full.reports.len());
    }
}
