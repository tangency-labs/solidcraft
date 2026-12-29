//! Pointer checks in native report order.
//!
//! Upstream: `source/SMLib/src/SmBrep.cpp` (`ValidatePointers`,
//! `sm_CheckEdgeuseGeometry`), `source/SMLib/src/SmEdge.cpp` (`ValidateGeometry`),
//! `source/SMLib/src/NL_CrvBasic.cpp` (`N_CrvIsNotReversed`).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`validate_pointers`] | `SmBrep::ValidatePointers` |
//! | `fix_reversed` | `N_CrvIsNotReversed(Fixit=TRUE)` |
//! | `fix_reversed_on`, `end_turns_back`, `first_fundamental_form` | the SolidCraft fork's `PassesReverseDirectionCheckOn`, `nl_EndTurnsBack`, `sm_FirstFundamentalForm` (WR-406) |
//!
//! Deviations: no recursion; CCW walks are bounded at the native 100000 steps.
//! Vertex tolerances must be finite. Test #82 (under `LARGE_SMALL_SIZE_RATIO` times the body's
//! tolerance) holds as before; a vertex at or past that limit, such as an imported corner with a
//! local gap, is decided by geometry instead: its ball must not reach a face or edge it does not
//! bound or sit next to (an inconclusive query counts as reaching), and past `GROWTH_PAST_RATIO`
//! times that limit Test #82 refuses it outright.
//! Native const geometry repairs use mutable curve access. Warning-only checks
//! retain their evaluations and repairs; diagnostic log strings are omitted.
//! Not upstream (WR-406, tangency-labs/solidcore#891): a UV trim's turn at its
//! ends is judged on its face's surface, so the check no longer straightens a
//! circle's exact trim on a face whose parameters run at different speeds.
//! Not upstream (WR-446): `sm_CheckEdgeuseGeometry` evaluates the clockwise neighbour with
//! `ok_to_make_uv_trim_curve = FALSE`, so the `const` validation no longer stores a
//! new UV trim curve on a neighbour that had none. The 3D evaluation, its drop onto
//! the existing face and every status are kept.
use super::spatial::SpatialIndex;
use super::{invalid, required, Object, Reports};
use crate::curve::curve::{Curve, CurveKind};
use crate::error::{EntityRef, Result};
use crate::geom::assert_array::{AssertArray, AssertReport, ReportSpec};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::tol;
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::kernel::Kernel;
use crate::math::{Point2, Vec3, EFF_ZERO, UNDEF_DOUBLE};
use crate::nurbs::b_spline_curve::BoundingBoxRequest;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::nurbs_crv::points_box;
use crate::query::brep::{BrepFaceServices, FaceCaches};
use crate::surface::surface::{p5::DropPointOptions, Surface, SurfaceKind};
use crate::topology::brep::p1;
use crate::topology::brep_cache::CacheObject;
use crate::topology::edge;
use crate::topology::edgeuse::{p1 as eu1, p3 as eu3};
use crate::topology::face::p2 as face2;
use crate::topology::shell::{ShellMembers, ShellType};
use crate::topology::{
    Brep, BrepId, EdgeId, EdgeuseId, EdgeuseOwner, FaceId, FaceuseId, LoopuseId, LoopuseStart,
    VertexId, VertexuseId, VertexuseOwner,
};
use std::collections::{BTreeMap, BTreeSet};

const MAX_WALK: usize = 100_000;

#[derive(Clone, Copy)]
struct Links {
    next: EdgeuseId,
    last: EdgeuseId,
}
#[derive(Clone, Copy, Default)]
enum ShellOwner {
    #[default]
    Empty,
    One(crate::topology::ShellId),
    Overflow,
}
struct Lists {
    links: Vec<Option<Links>>,
    links_overflow: BTreeMap<EdgeuseId, Links>,
    shell_members: Vec<ShellOwner>,
    shell_members_overflow: BTreeSet<(crate::topology::ShellId, FaceuseId)>,
    walks: Vec<Option<Vec<EdgeuseId>>>,
    walks_overflow: BTreeMap<LoopuseId, Vec<EdgeuseId>>,
}
impl Lists {
    fn new(b: &Brep) -> Self {
        let eu_slots = b
            .edgeuses()
            .ids()
            .next_back()
            .map_or(0, |id| id.index() as usize + 1);
        let fu_slots = b
            .faceuses()
            .ids()
            .next_back()
            .map_or(0, |id| id.index() as usize + 1);
        let lu_slots = b
            .loopuses()
            .ids()
            .next_back()
            .map_or(0, |id| id.index() as usize + 1);
        let mut links = vec![None; eu_slots];
        let mut links_overflow = BTreeMap::new();
        for (_, e) in b.edges().iter() {
            let len = e.edgeuses.len();
            for (i, &eu) in e.edgeuses.iter().enumerate() {
                let next_i = if i + 1 == len { 0 } else { i + 1 };
                let last_i = if i == 0 { len - 1 } else { i - 1 };
                if let (Some(&next), Some(&last)) = (e.edgeuses.get(next_i), e.edgeuses.get(last_i))
                {
                    // Membership is only valid when GetEdge points back to this list.
                    if let Some(slot) = links.get_mut(eu.index() as usize) {
                        if slot.is_none() {
                            *slot = Some(Links { next, last });
                        }
                    } else {
                        links_overflow.entry(eu).or_insert(Links { next, last });
                    }
                }
            }
        }
        let mut shell_members = vec![ShellOwner::Empty; fu_slots];
        let mut shell_members_overflow = BTreeSet::new();
        for (s, sh) in b.shells().iter() {
            if let ShellMembers::Faceuses(fus) = &sh.members {
                for &fu in fus {
                    match shell_members.get_mut(fu.index() as usize) {
                        Some(slot) => match *slot {
                            ShellOwner::Empty => *slot = ShellOwner::One(s),
                            ShellOwner::One(prev) if prev == s => {}
                            ShellOwner::One(prev) => {
                                shell_members_overflow.insert((prev, fu));
                                shell_members_overflow.insert((s, fu));
                                *slot = ShellOwner::Overflow;
                            }
                            ShellOwner::Overflow => {
                                shell_members_overflow.insert((s, fu));
                            }
                        },
                        None => {
                            shell_members_overflow.insert((s, fu));
                        }
                    }
                }
            }
        }
        Self {
            links,
            links_overflow,
            shell_members,
            shell_members_overflow,
            walks: vec![None; lu_slots],
            walks_overflow: BTreeMap::new(),
        }
    }
    fn get_links(&self, eu: EdgeuseId) -> Option<Links> {
        match self.links.get(eu.index() as usize) {
            Some(&entry) => entry,
            None => self.links_overflow.get(&eu).copied(),
        }
    }
    fn has_links(&self, eu: EdgeuseId) -> bool {
        self.get_links(eu).is_some()
    }
    fn has_shell_member(&self, s: crate::topology::ShellId, fu: FaceuseId) -> bool {
        match self.shell_members.get(fu.index() as usize).copied() {
            Some(ShellOwner::Empty) => false,
            Some(ShellOwner::One(actual)) => actual == s,
            Some(ShellOwner::Overflow) | None => self.shell_members_overflow.contains(&(s, fu)),
        }
    }
    fn insert_walk(&mut self, lu: LoopuseId, walk: Vec<EdgeuseId>) {
        if let Some(slot) = self.walks.get_mut(lu.index() as usize) {
            *slot = Some(walk);
        } else {
            self.walks_overflow.insert(lu, walk);
        }
    }
    fn has_walk(&self, lu: LoopuseId) -> bool {
        match self.walks.get(lu.index() as usize) {
            Some(slot) => slot.is_some(),
            None => self.walks_overflow.contains_key(&lu),
        }
    }
    fn walk_slice(&self, lu: LoopuseId) -> &[EdgeuseId] {
        match self.walks.get(lu.index() as usize) {
            Some(Some(cached)) => cached.as_slice(),
            Some(None) => &[],
            None => self.walks_overflow.get(&lu).map_or(&[], Vec::as_slice),
        }
    }
    fn mate(&self, b: &Brep, eu: EdgeuseId, radial: bool) -> Result<Option<EdgeuseId>> {
        let Some(links) = self.get_links(eu) else {
            return Ok(None);
        };
        let data = b.edgeuse(eu)?;
        if matches!(data.owner, EdgeuseOwner::Shell(_)) {
            return Ok(Some(links.next));
        }
        let e = b.edge(required(data.edge)?)?;
        let primary = b
            .edgeuse(required(e.edgeuses.first().copied())?)?
            .orientation;
        let next = (primary == data.orientation) != radial;
        Ok(Some(if next { links.next } else { links.last }))
    }
    fn ensure_walk(&mut self, b: &Brep, lu: LoopuseId) -> Result<()> {
        if self.has_walk(lu) {
            return Ok(());
        }
        let mut out = Vec::new();
        if let LoopuseStart::Edgeuse(Some(start)) = b.loopuse(lu)?.start {
            let mut current = start;
            loop {
                if out.len() >= MAX_WALK {
                    return Err(invalid("loop walk exceeds 100000 edge uses"));
                }
                out.push(current);
                current = required(b.edgeuse(current)?.ccw)?;
                if current == start {
                    break;
                }
            }
        }
        self.insert_walk(lu, out);
        Ok(())
    }
}

fn req_fu(b: &Brep, r: &mut Reports<'_>, fu: FaceuseId) -> Result<bool> {
    let f = b.faceuse(fu)?;
    let owner = EntityRef::Faceuse(fu);
    for (i, ok) in [
        (123, f.face.is_some()),
        (124, f.mate.is_some()),
        (125, f.shell.is_some()),
        (126, !f.loopuses.is_empty()),
    ] {
        if !r.check(b, i, ok, owner)? {
            return Ok(false);
        }
    }
    Ok(true)
}
fn req_vu(b: &Brep, r: &mut Reports<'_>, vu: VertexuseId) -> Result<bool> {
    let v = b.vertexuse(vu)?;
    if !r.check(b, 144, v.vertex.is_some(), EntityRef::Vertexuse(vu))? {
        return Ok(false);
    }
    let linked = matches!(
        v.owner,
        VertexuseOwner::Edgeuse(Some(_))
            | VertexuseOwner::Loopuse(Some(_))
            | VertexuseOwner::Shell(Some(_))
    );
    r.check(b, 145, linked, EntityRef::Vertexuse(vu))
}
fn req_eu(b: &Brep, r: &mut Reports<'_>, cache: &Lists, eu: EdgeuseId) -> Result<bool> {
    let e = b.edgeuse(eu)?;
    let linked = matches!(
        e.owner,
        EdgeuseOwner::Loopuse(Some(_)) | EdgeuseOwner::Shell(Some(_))
    );
    for (i, ok) in [
        (135, e.edge.is_some()),
        (136, e.vertexuse.is_some()),
        (137, linked),
    ] {
        if !r.check(b, i, ok, EntityRef::Edgeuse(eu))? {
            return Ok(false);
        }
    }
    if matches!(e.owner, EdgeuseOwner::Loopuse(_)) {
        for (i, ok) in [(138, e.ccw.is_some()), (139, e.cw.is_some())] {
            if !r.check(b, i, ok, EntityRef::Edgeuse(eu))? {
                return Ok(false);
            }
        }
    }
    for i in [140, 141] {
        if !r.check(b, i, cache.has_links(eu), EntityRef::Edgeuse(eu))? {
            return Ok(false);
        }
    }
    Ok(true)
}
fn req_lu(b: &Brep, r: &mut Reports<'_>, cache: &mut Lists, lu: LoopuseId) -> Result<bool> {
    let l = b.loopuse(lu)?;
    let start = matches!(
        l.start,
        LoopuseStart::Edgeuse(Some(_)) | LoopuseStart::Vertexuse(Some(_))
    );
    for (i, ok) in [
        (128, l.loop_.is_some()),
        (129, l.mate.is_some()),
        (130, l.faceuse.is_some()),
        (131, start),
    ] {
        if !r.check(b, i, ok, EntityRef::Loopuse(lu))? {
            return Ok(false);
        }
    }
    match l.start {
        LoopuseStart::Edgeuse(Some(first)) => {
            let mut current = first;
            let mut visited = Vec::new();
            loop {
                if !req_eu(b, r, cache, current)? {
                    return Ok(false);
                }
                visited.push(current);
                current = required(b.edgeuse(current)?.ccw)?;
                if current == first || visited.len() >= MAX_WALK {
                    break;
                }
            }
            if !r.check(b, 146, current == first, EntityRef::Loopuse(lu))? {
                return Ok(false);
            }
            cache.insert_walk(lu, visited);
        }
        LoopuseStart::Vertexuse(Some(vu)) if !req_vu(b, r, vu)? => {
            return Ok(false);
        }
        _ => {}
    }
    Ok(true)
}

fn preflight(b: &Brep, r: &mut Reports<'_>, cache: &mut Lists) -> Result<bool> {
    let Some(infinite) = b.infinite_region() else {
        return r.check(b, 113, false, EntityRef::Brep(BrepId::from_index(0)));
    };
    if !r.check(
        b,
        117,
        b.region(infinite)?.in_brep,
        EntityRef::Region(infinite),
    )? {
        return Ok(false);
    }
    for region in p1::regions(b, None)? {
        let data = b.region(region)?;
        if region != infinite && !r.check(b, 117, data.in_brep, EntityRef::Region(region))? {
            return Ok(false);
        }
        for &s in &data.shells {
            let sh = b.shell(s)?;
            if !r.check(b, 118, sh.region.is_some(), EntityRef::Shell(s))? {
                return Ok(false);
            }
            if sh.shell_type != ShellType::Unknown
                && !r.check(
                    b,
                    119,
                    match &sh.members {
                        ShellMembers::Empty => false,
                        ShellMembers::Faceuses(fus) => !fus.is_empty(),
                        _ => true,
                    },
                    EntityRef::Shell(s),
                )?
            {
                return Ok(false);
            }
            match &sh.members {
                ShellMembers::Faceuses(fus) if sh.shell_type == ShellType::Faceuse => {
                    for &fu in fus {
                        if !req_fu(b, r, fu)? {
                            return Ok(false);
                        }
                    }
                }
                ShellMembers::Edgeuse(eu) if sh.shell_type == ShellType::Wire => {
                    let e = b.edge(required(b.edgeuse(*eu)?.edge)?)?;
                    for &eu in &e.edgeuses {
                        if !req_eu(b, r, cache, eu)? {
                            return Ok(false);
                        }
                    }
                }
                ShellMembers::Vertexuse(vu)
                    if sh.shell_type == ShellType::Vertex && !req_vu(b, r, *vu)? =>
                {
                    return Ok(false);
                }
                _ => {}
            }
        }
    }
    for &f in b.face_list() {
        let face = b.face(f)?;
        // Arena list ownership is the native owner pointer.
        for (i, ok) in [
            (120, true),
            (121, face.surface.is_some()),
            (122, face.faceuse.is_some()),
        ] {
            if !r.check(b, i, ok, EntityRef::Face(f))? {
                return Ok(false);
            }
        }
        let fu = required(face.faceuse)?;
        if !req_fu(b, r, fu)? {
            return Ok(false);
        }
        let mate = required(b.faceuse(fu)?.mate)?;
        if !req_fu(b, r, mate)? {
            return Ok(false);
        }
        for fu in [fu, mate] {
            for &lu in &b.faceuse(fu)?.loopuses {
                if !req_lu(b, r, cache, lu)? {
                    return Ok(false);
                }
                if let Some(l) = b.loopuse(lu)?.loop_ {
                    if !r.check(b, 127, b.loop_(l)?.loopuse.is_some(), EntityRef::Loop(l))? {
                        return Ok(false);
                    }
                }
            }
        }
    }
    for &e in b.edge_list() {
        let edge = b.edge(e)?;
        for (i, ok) in [
            (132, true),
            (133, edge.curve.is_some()),
            (134, !edge.edgeuses.is_empty()),
        ] {
            if !r.check(b, i, ok, EntityRef::Edge(e))? {
                return Ok(false);
            }
        }
        for &eu in &edge.edgeuses {
            if !req_eu(b, r, cache, eu)? {
                return Ok(false);
            }
        }
    }
    for &v in b.vertex_list() {
        let vertex = b.vertex(v)?;
        for (i, ok) in [(142, true), (143, !vertex.vertexuses.is_empty())] {
            if !r.check(b, i, ok, EntityRef::Vertex(v))? {
                return Ok(false);
            }
        }
        for &vu in &vertex.vertexuses {
            if !req_vu(b, r, vu)? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// What [`validate_pointers`] concluded about a body's topology links.
///
/// Ordinary failed checks are reports in the report array, not a different result: a pass
/// that only added reports is still [`PointerCheck::Passed`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PointerCheck {
    /// Every required link was walked; failed checks, if any, are in the reports.
    Passed,
    /// A required link was missing before the walk (the preflight, or an edgeuse owned by
    /// nothing live), or the geometric vertex exclusion failed with no report array to hold it.
    Failed,
    /// The walk stopped at a missing link it had just reported, before checking the rest.
    StoppedEarly,
}

impl PointerCheck {
    /// Whether the check passed.
    pub fn is_passed(self) -> bool {
        self == PointerCheck::Passed
    }
}

/// Runs `SmBrep::ValidatePointers`, appending its failed reports in native order.
/// `walk` skips `CheckFace`'s loop checks, as `SM_WALK` does. Ordinary failed checks
/// are reports, not a failed result; see [`PointerCheck`] for what each result means.
/// Geometric exclusion also returns failure when the caller omits the report array.
/// `keys` supplies the caller's topology identities used by curve-owner checks.
/// `level` is the native `SM_LEVEL_0` through `SM_LEVEL_GIVEN` (0 through 4).
pub fn validate_pointers(
    k: &Kernel,
    b: &mut Brep,
    reports: Option<&mut AssertArray>,
    level: u8,
    walk: bool,
    keys: &dyn Fn(EntityRef) -> crate::geom::object::ObjectRef,
) -> Result<PointerCheck> {
    Ok(validate_pointers_excluding(k, b, reports, level, walk, keys, true, &BTreeSet::new())?.0)
}

/// [`validate_pointers`], also saying whether the geometric vertex exclusion (Test #82 for a
/// vertex at or past the ratio) failed. With a report array that failure is only a report and
/// the status stays success; `AssertValid` needs it to agree with the reports it carries.
///
/// Not upstream (#21105): `repair_ends` straightens an edge curve or UV trim end that turns
/// back on itself, as upstream's `ValidatePointers` does (`N_CrvIsNotReversed` with
/// `Fixit = TRUE`); without it the pass leaves the curve as it is and reports the end as
/// warning 147. [`validate_pointers`], the operation, repairs; a validity check does not.
/// `given` names the faces whose trims a check built before its passes (see the face loop
/// of [`validate_pointers_traced`]).
#[allow(clippy::too_many_arguments)]
pub(crate) fn validate_pointers_excluding(
    k: &Kernel,
    b: &mut Brep,
    reports: Option<&mut AssertArray>,
    level: u8,
    walk: bool,
    keys: &dyn Fn(EntityRef) -> crate::geom::object::ObjectRef,
    repair_ends: bool,
    given: &BTreeSet<FaceId>,
) -> Result<(PointerCheck, bool)> {
    validate_pointers_traced(
        k,
        b,
        reports,
        level,
        walk,
        keys,
        &mut true,
        repair_ends,
        given,
    )
}

/// [`validate_pointers_excluding`], also clearing `faces_whole` (not upstream) when a face's
/// `CheckFace` stopped early: then a second pass with `walk` may check a face where this one
/// did not. Otherwise `walk` only drops tests, also for a face checked on the copy standing
/// for the body (see the face loop below).
#[allow(clippy::too_many_arguments)]
pub(crate) fn validate_pointers_traced(
    k: &Kernel,
    b: &mut Brep,
    reports: Option<&mut AssertArray>,
    level: u8,
    walk: bool,
    keys: &dyn Fn(EntityRef) -> crate::geom::object::ObjectRef,
    faces_whole: &mut bool,
    repair_ends: bool,
    given: &BTreeSet<FaceId>,
) -> Result<(PointerCheck, bool)> {
    if level > 4 {
        return Err(invalid("invalid assert test level"));
    }
    let mut r = Reports {
        array: reports,
        failed: false,
    };
    let mut cache = Lists::new(b);
    if !preflight(b, &mut r, &mut cache)? {
        return Ok((PointerCheck::Failed, false));
    }
    r.check(
        b,
        0,
        b.tolerance() > EFF_ZERO,
        EntityRef::Brep(BrepId::from_index(0)),
    )?;
    let shell_slots = b
        .shells()
        .ids()
        .next_back()
        .map_or(0, |id| id.index() as usize + 1);
    let lu_slots = b
        .loopuses()
        .ids()
        .next_back()
        .map_or(0, |id| id.index() as usize + 1);
    let mut live_shells = vec![false; shell_slots];
    let mut live_shells_overflow = BTreeSet::new();
    let mut live_loopuses = vec![false; lu_slots];
    let mut live_loopuses_overflow = BTreeSet::new();
    for region in p1::regions(b, None)? {
        for &s in &b.region(region)?.shells {
            if let Some(slot) = live_shells.get_mut(s.index() as usize) {
                *slot = true;
            } else {
                live_shells_overflow.insert(s);
            }
            if let ShellMembers::Faceuses(fus) = &b.shell(s)?.members {
                for &fu in fus {
                    for &lu in &b.faceuse(fu)?.loopuses {
                        if let Some(slot) = live_loopuses.get_mut(lu.index() as usize) {
                            *slot = true;
                        } else {
                            live_loopuses_overflow.insert(lu);
                        }
                    }
                }
            }
        }
    }
    for &e in b.edge_list() {
        for &eu in &b.edge(e)?.edgeuses {
            let ok = match b.edgeuse(eu)?.owner {
                EdgeuseOwner::Shell(Some(s)) => live_shells
                    .get(s.index() as usize)
                    .copied()
                    .unwrap_or_else(|| live_shells_overflow.contains(&s)),
                EdgeuseOwner::Loopuse(Some(lu)) => {
                    live_loopuses
                        .get(lu.index() as usize)
                        .copied()
                        .unwrap_or_else(|| live_loopuses_overflow.contains(&lu))
                        && eu1::shell(b, eu)?.is_some()
                }
                _ => false,
            };
            if !ok {
                r.check(b, 98, false, EntityRef::Edgeuse(eu))?;
                return Ok((PointerCheck::Failed, false));
            }
        }
    }
    for region in p1::regions(b, None)? {
        for &s in &b.region(region)?.shells {
            let sh = b.shell(s)?;
            if sh.shell_type == ShellType::Wire {
                if let Some(e) = sh.wire_edge(b)? {
                    r.check(b, 2, !b.edge(e)?.edgeuses.is_empty(), EntityRef::Shell(s))?;
                } else {
                    r.check(b, 1, true, EntityRef::Shell(s))?;
                }
            }
        }
    }
    let faces = p1::faces(b, None)?;
    // (not upstream) A face without UV trim curves is checked like any other (#15040):
    // `check_face` makes its trims, here on a copy standing for this B-rep (made once, for
    // the first such face), so the check's answer does not depend on whether an earlier
    // operation made them, and checking does not change the body it checks.
    //
    // A face in `given` (#21131) is one whose trims the check built on this B-rep before its
    // passes (`give_face_trims`, the copy standing for the body it was asked about), with the
    // tolerance raise held. It is checked on that copy too, as it would be without its trims:
    // checking a face reads it through its surface cache, whose trims raise the tolerances of
    // their vertices to cover the gaps they find (`BrepCacheFace::create_uv_trim_curves`), and
    // on this B-rep that raise would hide from the edge tests below a vertex off its edge that
    // the check, without the trims built first, reports (Brep test 61). The copy starts with
    // the trims, so none is built twice.
    //
    // A face checked on that copy leaves `faces_whole` set (#21131). A second pass makes its
    // own copy from this B-rep, and its caller runs it only when this pass wrote nothing
    // to the B-rep (its write stamps, `check_with_keys_counted`). So that copy starts as this
    // one did, and the same deterministic `CheckFace` makes the same trims on it, face after
    // face in the same order. With `walk` it then only skips `check_loop`, whose reads
    // (`edge_uv_extremes`, the junction and gap tests) write nothing that a later loop or face
    // reads. So the second pass would find nothing this one missed, as on a face checked on
    // the body itself.
    let mut standing: Option<Brep> = None;
    for &f in &faces {
        // (not upstream) cooperative cancellation once per face: checking a face's trim
        // evaluates its curves and surface (solidcore#3247)
        k.check_cancelled("topology::brep::validation::pointers::validate_pointers")?;
        let tol = b.face(f)?.tolerance;
        // not upstream: a face whose neighbourhood passed this check on a body before
        // passes it again ([`crate::geom::check_memo`])
        let clean = crate::geom::check_memo::face_clean(k, f);
        let on = if clean {
            None
        } else if crate::topology::trimming_tools::face_uv_curves_present(b, f)?
            && !given.contains(&f)
        {
            Some(&mut *b)
        } else {
            Some(match &mut standing {
                Some(copy) => copy,
                none => none.insert(b.clone_standing_for_self()?),
            })
        };
        let checked = match on {
            Some(on) => crate::topology::trimming_tools::check_face(
                k,
                on,
                f,
                tol,
                r.array.as_deref_mut(),
                walk,
            ),
            None => Ok(()),
        };
        if let Err(e) = checked {
            if e.is_unported_or_cancelled() {
                return Err(e);
            }
            *faces_whole = false;
        }
        let face = b.face(f)?;
        for (i, ok) in [
            (4, true),
            (5, face.tolerance < b.tolerance() * 1000.0),
            (6, face.tolerance > b.tolerance() * 0.99),
            (7, face.surface.is_some()),
        ] {
            r.check(b, i, ok, EntityRef::Face(f))?;
        }
        let surface = required(face.surface.as_ref())?;
        r.check(b, 8, true, Object::Surface(f))?;
        r.check(b, 9, surface.owner().is_some(), Object::Surface(f))?;
        if !face
            .uv_domain
            .is_contained_by(&surface.natural_uv_domain_with_nurb(k)?, EFF_ZERO)
        {
            r.check(b, 11, false, Object::Surface(f))?;
        }
        let Some(fu) = face.faceuse else {
            r.check(b, 12, false, EntityRef::Face(f))?;
            return Ok((PointerCheck::StoppedEarly, false));
        };
        r.check(b, 13, true, EntityRef::Faceuse(fu))?;
        r.check(
            b,
            14,
            b.faceuse(fu)?.orientation == OrientType::Same,
            EntityRef::Faceuse(fu),
        )?;
        let Some(fum) = b.faceuse(fu)?.mate else {
            r.check(b, 15, false, EntityRef::Faceuse(fu))?;
            return Ok((PointerCheck::StoppedEarly, false));
        };
        for (i, ok, owner) in [
            (16, true, EntityRef::Faceuse(fum)),
            (
                17,
                b.faceuse(fu)?.orientation != b.faceuse(fum)?.orientation,
                EntityRef::Faceuse(fu),
            ),
            (18, true, EntityRef::Face(f)),
            (19, b.faceuse(fu)?.face == Some(f), EntityRef::Faceuse(fu)),
            (20, b.faceuse(fum)?.face == Some(f), EntityRef::Faceuse(fum)),
            (21, b.faceuse(fu)?.mate == Some(fum), EntityRef::Faceuse(fu)),
            (
                22,
                b.faceuse(fum)?.mate == Some(fu),
                EntityRef::Faceuse(fum),
            ),
        ] {
            r.check(b, i, ok, owner)?;
        }
        let Some(s1) = b.faceuse(fu)?.shell else {
            r.check(b, 23, false, EntityRef::Faceuse(fu))?;
            return Ok((PointerCheck::StoppedEarly, false));
        };
        let Some(s2) = b.faceuse(fum)?.shell else {
            r.check(b, 24, false, EntityRef::Faceuse(fum))?;
            return Ok((PointerCheck::StoppedEarly, false));
        };
        for (i, ok, s) in [
            (25, true, s1),
            (26, true, s2),
            (27, b.shell(s1)?.shell_type == ShellType::Faceuse, s1),
            (28, b.shell(s2)?.shell_type == ShellType::Faceuse, s2),
        ] {
            r.check(b, i, ok, EntityRef::Shell(s))?;
        }
        let loops = face2::loops(b, f, false, None)?;
        for (j, &l) in loops.iter().enumerate() {
            // SmBrep.cpp:31357 `pL->GetFace() == pF`; SmLoop::GetFace is
            // m_pLU->GetFaceuse()->GetFace() (SmLoop.h:61), not the port's Loop::face cache
            let loop_face =
                crate::topology::integrity::derived_loop_face(b, l).unwrap_or(b.loop_(l)?.face);
            r.check(b, 29, loop_face == f, EntityRef::Loop(l))?;
            let Some(lu) = b.loop_(l)?.loopuse else {
                r.check(b, 30, false, EntityRef::Loop(l))?;
                return Ok((PointerCheck::StoppedEarly, false));
            };
            let Some(lum) = b.loopuse(lu)?.mate else {
                r.check(b, 31, false, EntityRef::Loop(l))?;
                return Ok((PointerCheck::StoppedEarly, false));
            };
            for (i, owner) in [
                (32, EntityRef::Loop(l)),
                (33, EntityRef::Loopuse(lu)),
                (34, EntityRef::Loopuse(lum)),
            ] {
                r.check(b, i, true, owner)?;
            }
            if j == 0 {
                r.check(
                    b,
                    35,
                    b.loopuse(lu)?.orientation == OrientType::Same,
                    EntityRef::Loopuse(lu),
                )?;
                r.check(
                    b,
                    36,
                    b.loopuse(lum)?.orientation == OrientType::Same,
                    EntityRef::Loopuse(lum),
                )?;
                r.check(
                    b,
                    37,
                    !matches!(b.loopuse(lu)?.start, LoopuseStart::Vertexuse(_)),
                    EntityRef::Loopuse(lu),
                )?;
                r.check(
                    b,
                    38,
                    !matches!(b.loopuse(lum)?.start, LoopuseStart::Vertexuse(_)),
                    EntityRef::Loopuse(lum),
                )?;
            } else {
                r.check(
                    b,
                    39,
                    b.loopuse(lu)?.orientation == OrientType::Opposite,
                    EntityRef::Loopuse(lu),
                )?;
                r.check(
                    b,
                    40,
                    b.loopuse(lum)?.orientation == OrientType::Opposite,
                    EntityRef::Loopuse(lum),
                )?;
            }
            for (i, ok, owner) in [
                (41, b.loopuse(lu)?.loop_ == Some(l), lu),
                (42, b.loopuse(lum)?.loop_ == Some(l), lum),
                (43, b.loopuse(lu)?.mate == Some(lum), lu),
                (44, b.loopuse(lum)?.mate == Some(lu), lum),
            ] {
                r.check(b, i, ok, EntityRef::Loopuse(owner))?;
            }
            if matches!(b.loopuse(lu)?.start, LoopuseStart::Vertexuse(_)) {
                continue;
            }
            for (this, offset, missing) in [(lu, 46, 45), (lum, 52, 51)] {
                if matches!(b.loopuse(this)?.start, LoopuseStart::Vertexuse(_)) {
                    break;
                }
                if !matches!(b.loopuse(this)?.start, LoopuseStart::Edgeuse(Some(_))) {
                    r.check(b, missing, false, EntityRef::Loopuse(this))?;
                    return Ok((PointerCheck::StoppedEarly, false));
                }
                cache.ensure_walk(b, this)?;
                for &eu in cache.walk_slice(this) {
                    r.check(b, offset, true, EntityRef::Edgeuse(eu))?;
                    let result = check_edgeuse_geometry(k, b, eu);
                    let good = match result {
                        Ok(()) => true,
                        Err(e) if e.is_unported_or_cancelled() => return Err(e),
                        Err(_) => false,
                    };
                    r.check(b, offset + 1, good, EntityRef::Edgeuse(eu))?;
                    r.check(
                        b,
                        offset + 2,
                        matches!(b.edgeuse(eu)?.owner, EdgeuseOwner::Loopuse(_)),
                        EntityRef::Edgeuse(eu),
                    )?;
                    r.check(
                        b,
                        offset + 3,
                        b.edgeuse(eu)?.owner == EdgeuseOwner::Loopuse(Some(this)),
                        EntityRef::Edgeuse(eu),
                    )?;
                    let next = required(b.edgeuse(eu)?.ccw)?;
                    r.check(
                        b,
                        offset + 4,
                        b.edgeuse(next)?.cw == Some(eu),
                        EntityRef::Edgeuse(next),
                    )?;
                }
            }
            cache.ensure_walk(b, lu)?;
            cache.ensure_walk(b, lum)?;
            let uses = cache.walk_slice(lu);
            let mates = cache.walk_slice(lum);
            let mut mated = uses.len() == mates.len();
            if mated {
                for &eu in uses {
                    match cache.mate(b, eu, false)? {
                        Some(m) if b.edgeuse(m)?.owner == EdgeuseOwner::Loopuse(Some(lum)) => {}
                        _ => {
                            mated = false;
                            break;
                        }
                    }
                }
            }
            r.check(b, 111, mated, EntityRef::Loopuse(lu))?;
        }
    }
    check_edges(k, b, &mut r, &cache, keys, repair_ends)?;
    check_vertices(b, &mut r)?;
    for region in p1::regions(b, None)? {
        for &s in &b.region(region)?.shells {
            r.check(
                b,
                94,
                b.shell(s)?.region == Some(region),
                EntityRef::Shell(s),
            )?;
            if b.shell(s)?.shell_type == ShellType::Faceuse {
                for fu in b.shell(s)?.get_faceuses()? {
                    r.check(
                        b,
                        95,
                        b.faceuse(fu)?.shell == Some(s),
                        EntityRef::Faceuse(fu),
                    )?;
                }
            }
        }
    }
    for &e in b.edge_list() {
        let uses = &b.edge(e)?.edgeuses;
        for j in (1..uses.len()).step_by(2) {
            let eu0 = *uses.get(j - 1).ok_or_else(|| invalid("edge list"))?;
            let eu1 = *uses.get(j).ok_or_else(|| invalid("edge list"))?;
            let next = *(j + 1)
                .checked_rem(uses.len())
                .and_then(|k| uses.get(k))
                .ok_or_else(|| invalid("edge list"))?;
            r.check(
                b,
                97,
                cache.mate(b, eu1, true)? == Some(next),
                EntityRef::Edgeuse(eu1),
            )?;
            let s1 = required(eu1::shell(b, eu1)?)?;
            let sn = required(eu1::shell(b, next)?)?;
            if b.shell(s1)?.region != b.shell(sn)?.region {
                r.check(b, 98, false, EntityRef::Edgeuse(eu1))?;
            }
            r.check(
                b,
                99,
                b.edgeuse(eu0)?.orientation != b.edgeuse(eu1)?.orientation,
                EntityRef::Edgeuse(eu0),
            )?;
            r.check(
                b,
                100,
                b.edgeuse(eu0)?.orientation
                    == b.edgeuse(required(uses.first().copied())?)?.orientation,
                EntityRef::Edgeuse(eu0),
            )?;
            r.check(
                b,
                101,
                b.edgeuse(eu1)?.orientation
                    == b.edgeuse(required(uses.get(1).copied())?)?.orientation,
                EntityRef::Edgeuse(eu1),
            )?;
        }
    }
    for f in faces {
        let fu = required(b.face(f)?.faceuse)?;
        let fm = required(b.faceuse(fu)?.mate)?;
        for (this, outer, inner, missing) in [(fu, 102, 103, 109), (fm, 104, 105, 110)] {
            let list = &b.faceuse(this)?.loopuses;
            let Some(&first) = list.first() else {
                r.check(b, missing, false, EntityRef::Faceuse(this))?;
                return Ok((PointerCheck::StoppedEarly, false));
            };
            r.check(
                b,
                outer,
                b.loopuse(first)?.orientation == OrientType::Same,
                EntityRef::Loopuse(first),
            )?;
            for &lu in list.iter().skip(1) {
                r.check(
                    b,
                    inner,
                    b.loopuse(lu)?.orientation == OrientType::Opposite,
                    EntityRef::Loopuse(lu),
                )?;
            }
        }
        for l in face2::loops(b, f, false, None)? {
            let lu = required(b.loop_(l)?.loopuse)?;
            let lm = required(b.loopuse(lu)?.mate)?;
            r.check(
                b,
                106,
                b.loopuse(lu)?.faceuse == Some(fu),
                EntityRef::Loopuse(lu),
            )?;
            r.check(
                b,
                106,
                b.loopuse(lm)?.faceuse == Some(fm),
                EntityRef::Loopuse(lm),
            )?;
        }
        for (this, index) in [(fu, 107), (fm, 108)] {
            let ok = b
                .faceuse(this)?
                .shell
                .is_some_and(|s| cache.has_shell_member(s, this));
            r.check(b, index, ok, EntityRef::Faceuse(this))?;
        }
    }
    // A tolerance past twice the limit is refused from the numbers alone, so on any body,
    // faceless or already failing. The geometric clearance queries need intact topology:
    // without it a vertex from the limit up to twice it cannot prove its clearance, and Test
    // #82 refuses it as on main.
    let topology_intact = !r.failed;
    r.failed = false;
    if topology_intact {
        check_vertex_exclusion(k, b, &mut r)?;
    } else {
        for v in vertices_to_clear(b, &mut r)? {
            let tolerance = b.vertex(v)?.tolerance;
            r.value(
                b,
                82,
                false,
                EntityRef::Vertex(v),
                wide_vertex_limit(b),
                tolerance,
            )?;
        }
    }
    let exclusion_failed = r.failed;
    r.failed |= !topology_intact;
    // Without a report array the status is the caller's only refusal signal.
    if exclusion_failed && r.array.is_none() {
        return Ok((PointerCheck::Failed, true));
    }
    Ok((PointerCheck::Passed, exclusion_failed))
}

fn check_edges(
    k: &Kernel,
    b: &mut Brep,
    r: &mut Reports<'_>,
    cache: &Lists,
    keys: &dyn Fn(EntityRef) -> crate::geom::object::ObjectRef,
    repair_ends: bool,
) -> Result<()> {
    let edges = p1::edges(b, None)?;
    let mut prechecked: BTreeMap<EdgeId, (bool, bool)> = BTreeMap::new();
    if !repair_ends && edges.len() >= 8 && !crate::beside::declines(k) {
        let mut work: Vec<(EdgeId, EdgeuseId, crate::geom::object::ObjectRef)> = Vec::new();
        for &e in &edges {
            if crate::geom::check_memo::edge_clean(k, e) {
                continue;
            }
            let Ok(Some(primary)) = b.edge(e).map(|rec| rec.edgeuses.first().copied()) else {
                continue;
            };
            let Ok(orient) = b.edgeuse(primary).map(|rec| rec.orientation) else {
                continue;
            };
            let eu = if orient == OrientType::Same {
                primary
            } else {
                let Ok(Some(m)) = cache.mate(b, primary, false) else {
                    continue;
                };
                m
            };
            work.push((e, eu, keys(EntityRef::Edge(e))));
        }
        if work.len() >= 4 {
            let b_ref: &Brep = b;
            if let Some(made) = crate::beside::work_beside(
                k,
                work.len(),
                |wk, idx| -> Result<(EdgeId, bool, bool)> {
                    let Some(&(e, eu, owner)) = work.get(idx) else {
                        return Err(invalid("precheck edge index out of bounds"));
                    };
                    let (good, turned_back) = match edge_geometry(
                        wk,
                        EdgePass::Check {
                            body: b_ref,
                            clean: false,
                        },
                        e,
                        eu,
                        owner,
                    ) {
                        Ok(turned_back) => (true, turned_back),
                        Err(err) if err.is_unported_or_cancelled() => return Err(err),
                        Err(_) => (false, false),
                    };
                    Ok((e, good, turned_back))
                },
            ) {
                for (res, counted) in made {
                    k.work_counters.add_counted(&counted);
                    match res {
                        Ok((e, good, turned_back)) => {
                            prechecked.insert(e, (good, turned_back));
                        }
                        Err(err) if err.is_cancelled() => return Err(err),
                        // (an unported step: the walk meets it at its edge, after what it
                        // reports or stops on before)
                        Err(_) => {}
                    }
                }
            }
        }
    }
    for e in edges {
        r.check(b, 57, true, EntityRef::Edge(e))?;
        let primary = required(b.edge(e)?.edgeuses.first().copied())?;
        let orientation = b.edgeuse(primary)?.orientation;
        let v1 = required(edge::vertex(b, e)?)?;
        let v2 = required(edge::other_vertex(b, e, Some(v1))?)?;
        let start = edge::start_vertex(b, e)?;
        let ok = (orientation == OrientType::Same && start == Some(v1))
            || (orientation == OrientType::Opposite && start == Some(v2));
        if !ok {
            r.check(b, 58, false, EntityRef::Edge(e))?;
        }
        let tol = b.edge(e)?.tolerance;
        r.value(
            b,
            59,
            tol < b.tolerance() * tol::LARGE_SMALL_SIZE_RATIO,
            EntityRef::Edge(e),
            b.tolerance() * tol::LARGE_SMALL_SIZE_RATIO,
            tol,
        )?;
        r.value(
            b,
            60,
            tol > b.tolerance() * 0.99,
            EntityRef::Edge(e),
            b.tolerance() * 0.99,
            tol,
        )?;
        let (good, turned_back) = match prechecked.get(&e).copied() {
            Some(pair) => pair,
            None => match check_edge_geometry(k, b, e, cache, keys, repair_ends) {
                Ok(turned_back) => (true, turned_back),
                Err(err) if err.is_unported_or_cancelled() => return Err(err),
                Err(_) => (false, false),
            },
        };
        r.check(b, 61, good, EntityRef::Edge(e))?;
        // Not upstream (#21105): an end that turns back is reported, not repaired
        if turned_back {
            r.warning(b, 147, EntityRef::Edge(e))?;
        }
        let uses = &b.edge(e)?.edgeuses;
        r.check(b, 62, uses.len() & 1 == 0, EntityRef::Edge(e))?;
        let mut last = b.edgeuse(required(uses.last().copied())?)?.orientation;
        for &eu in uses {
            let data = b.edgeuse(eu)?;
            r.check(b, 63, data.orientation != last, EntityRef::Edgeuse(eu))?;
            last = data.orientation;
            r.check(b, 64, data.edge == Some(e), EntityRef::Edgeuse(eu))?;
            if let EdgeuseOwner::Shell(s) = data.owner {
                let s = required(s)?;
                r.check(
                    b,
                    65,
                    b.shell(s)?.shell_type != ShellType::Vertex,
                    EntityRef::Shell(s),
                )?;
            } else {
                let ccw = required(data.ccw)?;
                r.check(
                    b,
                    67,
                    b.edgeuse(ccw)?.cw == Some(eu),
                    EntityRef::Edgeuse(eu),
                )?;
                let cw = required(data.cw)?;
                r.check(
                    b,
                    69,
                    b.edgeuse(cw)?.ccw == Some(eu),
                    EntityRef::Edgeuse(eu),
                )?;
                if let Some(trim) = eu1::uv_trim_curve(b, eu)?.0 {
                    let f = required(eu1::face(b, eu)?)?;
                    let domain = b.face(f)?.uv_domain;
                    let ivl = b.edge(e)?.interval;
                    let mut point = Vec3::UNDEF;
                    for (index, t) in [
                        (70, ivl.min()),
                        (71, ivl.max()),
                        (72, (ivl.min() + ivl.max()) / 2.0),
                    ] {
                        match trim.evaluate_point(k, t) {
                            Ok(p) => point = p,
                            Err(err) if err.is_unported_or_cancelled() => return Err(err),
                            Err(_) => {}
                        }
                        r.value(
                            b,
                            index,
                            domain.contains_point(Point2::new(point.x, point.y), 0.0001),
                            Object::Trim(eu),
                            0.0001,
                            UNDEF_DOUBLE,
                        )?;
                    }
                }
            }
            let vu = required(b.edgeuse(eu)?.vertexuse)?;
            r.check(
                b,
                74,
                matches!(b.vertexuse(vu)?.owner, VertexuseOwner::Edgeuse(_)),
                EntityRef::Vertexuse(vu),
            )?;
            r.check(
                b,
                75,
                b.vertexuse(vu)?.owner == VertexuseOwner::Edgeuse(Some(eu)),
                EntityRef::Edgeuse(eu),
            )?;
            let radial = cache.mate(b, eu, true)?;
            let radial_back = match radial {
                Some(x) => cache.mate(b, x, true)?,
                None => None,
            };
            r.check(b, 76, radial_back == Some(eu), EntityRef::Edgeuse(eu))?;
            let mate = cache.mate(b, eu, false)?;
            let mate_back = match mate {
                Some(x) => cache.mate(b, x, false)?,
                None => None,
            };
            r.check(b, 77, mate_back == Some(eu), EntityRef::Edgeuse(eu))?;
            if !edge::is_wire(b, e)? {
                let m = required(mate)?;
                let lu = required(eu1::loopuse(b, eu)?)?;
                let lm = required(eu1::loopuse(b, m)?)?;
                r.check(
                    b,
                    78,
                    b.loopuse(lu)?.loop_ == b.loopuse(lm)?.loop_,
                    EntityRef::Loopuse(lu),
                )?;
                let fu = required(b.loopuse(lu)?.faceuse)?;
                let fm = required(b.loopuse(lm)?.faceuse)?;
                r.check(
                    b,
                    81,
                    b.faceuse(fu)?.face == b.faceuse(fm)?.face,
                    EntityRef::Faceuse(fu),
                )?;
            }
        }
    }
    Ok(())
}

/// The vertex tolerance from which the ratio test is replaced by the geometric exclusion check
/// (`Test #82`'s limit, [`tol::LARGE_SMALL_SIZE_RATIO`] times the body's tolerance).
fn wide_vertex_limit(b: &Brep) -> f64 {
    tol::LARGE_SMALL_SIZE_RATIO * b.tolerance()
}

/// How far past `LARGE_SMALL_SIZE_RATIO` times the body's tolerance a vertex tolerance may go and
/// still be decided by clearance: an imported corner needs 1.14 times the limit, a corner half a
/// millimetre off its edges in a 10 mm box 50 times. A tolerance covers a rounding or intersection
/// gap, never a misplaced vertex, so past this many times the limit Test #82 refuses it whatever
/// its ball clears. The boolean's tolerance update grows a vertex no further than this either
/// (`validate_and_update`), nor does the healer's `Fix_TolSizes` (`heal::heal_data`).
pub(crate) const GROWTH_PAST_RATIO: f64 = 2.0;

fn check_vertices(b: &Brep, r: &mut Reports<'_>) -> Result<()> {
    for &v in b.vertex_list() {
        let data = b.vertex(v)?;
        if !data.tolerance.is_finite() {
            return Err(invalid("vertex tolerance is not finite"));
        }
        // Test #82 (a vertex tolerance under `LARGE_SMALL_SIZE_RATIO` times the body's) holds
        // here as on main for every vertex under the limit. A vertex at or past it is decided by
        // `check_vertex_exclusion`, which reports Test #82 for it unless its ball clears all
        // topology it does not bound. The passing record keeps main's report sequence.
        r.value(
            b,
            82,
            true,
            EntityRef::Vertex(v),
            wide_vertex_limit(b),
            data.tolerance,
        )?;
        r.value(
            b,
            83,
            data.tolerance > b.tolerance() * 0.99,
            EntityRef::Vertex(v),
            b.tolerance() * 0.99,
            data.tolerance,
        )?;
        for &vu in &data.vertexuses {
            let data = b.vertexuse(vu)?;
            r.check(b, 84, data.vertex == Some(v), EntityRef::Vertexuse(vu))?;
            match data.owner {
                VertexuseOwner::Shell(s) => {
                    let s = required(s)?;
                    r.check(
                        b,
                        86,
                        b.shell(s)?.shell_type == ShellType::Vertex,
                        EntityRef::Shell(s),
                    )?;
                    r.check(
                        b,
                        87,
                        b.shell(s)?.members == ShellMembers::Vertexuse(vu),
                        EntityRef::Shell(s),
                    )?;
                }
                VertexuseOwner::Loopuse(lu) => {
                    let lu = required(lu)?;
                    r.check(
                        b,
                        89,
                        matches!(b.loopuse(lu)?.start, LoopuseStart::Vertexuse(_)),
                        EntityRef::Loopuse(lu),
                    )?;
                    r.check(
                        b,
                        90,
                        b.loopuse(lu)?.start == LoopuseStart::Vertexuse(Some(vu)),
                        EntityRef::Loopuse(lu),
                    )?;
                }
                VertexuseOwner::Edgeuse(eu) => {
                    let eu = required(eu)?;
                    r.check(
                        b,
                        92,
                        b.edgeuse(eu)?.vertexuse == Some(vu),
                        EntityRef::Edgeuse(eu),
                    )?;
                    r.check(b, 93, b.edgeuse(eu)?.edge.is_some(), EntityRef::Edgeuse(eu))?;
                }
                VertexuseOwner::Unknown => {}
            }
        }
    }
    Ok(())
}

/// The geometric star of a vertex's incident curve ends. Split boundaries and
/// touching lumps can use different IDs at the same corner. An edge belongs to
/// this star when its bounded curve meets an incident endpoint within the sum of
/// their edge zones. The vertex radius is deliberately not an adjacency radius:
/// increasing it must not make an opposite face into a neighbour.
struct VertexNeighbourhood {
    edges: BTreeSet<EdgeId>,
    anchors: Vec<(Vec3, f64)>,
}

fn vertex_neighbourhood_edges(k: &Kernel, b: &Brep, v: VertexId) -> Result<VertexNeighbourhood> {
    let mut local: BTreeSet<_> = crate::topology::vertex::edges(b, v, None)?
        .into_iter()
        .collect();
    let mut anchors = Vec::new();
    for &e in &local {
        let data = b.edge(e)?;
        let Some(curve) = data.curve.as_ref() else {
            continue;
        };
        let (start, end) = edge::start_end_vertices(b, e)?;
        for (vertex, parameter) in [(start, data.interval.min()), (end, data.interval.max())] {
            if vertex == Some(v) {
                anchors.push((
                    curve.evaluate_point(k, parameter)?,
                    tol::zone_tol3d(k, data.tolerance),
                ));
            }
        }
    }
    if anchors.is_empty() {
        anchors.push((b.vertex(v)?.point, tol::zone_tol3d(k, b.tolerance())));
    }
    for &e in b.edge_list() {
        k.check_cancelled("topology::brep::validation::vertex_neighbourhood")?;
        if local.contains(&e) {
            continue;
        }
        let data = b.edge(e)?;
        let Some(curve) = data.curve.as_ref() else {
            continue;
        };
        let bbox = exclusion_probe(crate::query::edge::calculate_bounding_box(
            k,
            b,
            e,
            BoundingBoxRequest {
                normal: true,
                pseudo: false,
                polar: false,
            },
            false,
        ))?
        .and_then(|bounds| bounds.normal)
        .filter(Extent3d::is_defined);
        for &(point, zone) in &anchors {
            let limit = tol::xsect_tol_3d_from_zones(k, zone, tol::zone_tol3d(k, data.tolerance));
            if bbox.is_some_and(|bbox| !bbox.contains_point(point, limit)) {
                continue;
            }
            let drop = curve.drop_point(
                k,
                &data.interval,
                point,
                None,
                b.tolerance(),
                None,
                SolverOperation::Minimize,
            )?;
            if drop.success && drop.distance <= limit {
                local.insert(e);
                break;
            }
        }
    }
    Ok(VertexNeighbourhood {
        edges: local,
        anchors,
    })
}

/// An unsuccessful geometric query cannot prove clearance. Keep operational
/// cancellation and unavailable implementation errors distinct from a finding.
fn exclusion_probe<T>(result: Result<T>) -> Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.is_unported_or_cancelled() => Err(error),
        Err(_) => Ok(None),
    }
}

/// [`exclusion_probe`] for a clearance asked for by an operation, not by the check: a defect of the
/// kernel goes out as one, where the check reports the clearance as not established (#35649 review).
fn clearance_probe<T>(result: Result<T>) -> Result<Option<T>> {
    match result {
        Err(error) if error.is_defect() => Err(error),
        result => exclusion_probe(result),
    }
}

/// A geometric refusal remains a normal numbered pointer report. In particular,
/// callers doing local operations must retain their Unsound refusal and rollback,
/// rather than receiving an unrelated `InvalidInput` error that loses the reports.
fn report_vertex_exclusion(
    b: &Brep,
    r: &mut Reports<'_>,
    v: VertexId,
    other: EntityRef,
    gap: Option<f64>,
) -> Result<()> {
    r.failed = true;
    let Some(array) = r.array.as_deref_mut() else {
        return Ok(());
    };
    let (owner, owner_type, owner_name) = super::object_info(b, EntityRef::Vertex(v).into())?;
    let (other_key, other_type, other_name) = super::object_info(b, other.into())?;
    let message = match (gap, other) {
        (None, EntityRef::Face(_)) => "Cannot establish vertex clearance from a non-adjacent face",
        (None, _) => "Cannot establish vertex clearance from a non-adjacent edge",
        (Some(_), EntityRef::Face(_)) => "Vertex tolerance reaches a non-adjacent face",
        _ => "Vertex tolerance reaches a non-adjacent edge",
    };
    array.add_unique_delete_duplicate(AssertReport::new(ReportSpec {
        reporter: Some(super::object_info(b, EntityRef::Brep(BrepId::from_index(0)).into())?.0),
        test_index: 82,
        test_class: super::BREP_TYPE,
        owner: Some(owner),
        owner_type,
        owner_type_string: Some(owner_name),
        other: Some(other_key),
        other_type,
        other_type_string: Some(other_name),
        tol3d: gap.unwrap_or(UNDEF_DOUBLE),
        value: b.vertex(v)?.tolerance,
        list_index: 1,
        message: Some(message.into()),
    })?);
    Ok(())
}

/// Test #82 for a vertex whose tolerance is past `GROWTH_PAST_RATIO` times the limit.
fn report_vertex_too_wide(b: &Brep, r: &mut Reports<'_>, v: VertexId) -> Result<()> {
    r.failed = true;
    let Some(array) = r.array.as_deref_mut() else {
        return Ok(());
    };
    let (owner, owner_type, owner_name) = super::object_info(b, EntityRef::Vertex(v).into())?;
    array.add_unique_delete_duplicate(AssertReport::new(ReportSpec {
        reporter: Some(super::object_info(b, EntityRef::Brep(BrepId::from_index(0)).into())?.0),
        test_index: 82,
        test_class: super::BREP_TYPE,
        owner: Some(owner),
        owner_type,
        owner_type_string: Some(owner_name),
        other: None,
        other_type: 0,
        other_type_string: None,
        tol3d: GROWTH_PAST_RATIO * wide_vertex_limit(b),
        value: b.vertex(v)?.tolerance,
        list_index: 1,
        message: Some("Vertex tolerance is too wide to excuse by clearance".into()),
    })?);
    Ok(())
}

/// Distance from `p` to the box (0 inside): a lower bound on the distance to anything in it.
fn box_distance(bbox: &Extent3d, p: Vec3) -> f64 {
    Extent3d::from_point(p).min_distance(bbox)
}

/// How many cell boxes a clearance proof may ask for before it gives up (and the ball counts
/// as reaching).
const CLEARANCE_BOXES: usize = 512;

/// A surface cell's side lengths in space, across u and along v ([`polygon_lengths`]).
type SideLengths = (f64, f64);

/// A box that provably holds a surface over a cell, from the cell's points
/// ([`surface_cell_hull`]): their box grown by their error bound. `None` when it is not defined.
fn hull_box(rows: &[Vec<Vec3>], slack: f64) -> Option<Extent3d> {
    let mut found = points_box(rows.iter().flatten().copied())?;
    found.expand_absolute(slack);
    Some(found).filter(Extent3d::is_defined)
}

/// The cells a surface cell is split into when its box is not clear: halved across its longer
/// side, `lengths` being its sides' lengths in space ([`polygon_lengths`]), or in four where
/// they are equal or not known. Empty when a side to halve cannot be (not finite, or too
/// narrow to have a middle).
///
/// The sides are measured in space, not in parameters, and not along the axes, so a cell is
/// split the same way wherever the body sits and however it is turned. A cell long in one
/// direction and narrow in the other (a strip along a helix, a long tube) is cut along its
/// length only: halving its narrow side as well would double the cells near the point at each
/// level for nothing, and turned off the axes such a cell's box stays wide until its length is
/// cut, so a proof that was within its budget in place would run out of boxes after a rigid
/// motion.
fn surface_cell_halves(cell: &Extent2d, lengths: Option<SideLengths>) -> Vec<Extent2d> {
    let (lo, hi) = (cell.min(), cell.max());
    let mid = Point2::new(0.5 * (lo.x + hi.x), 0.5 * (lo.y + hi.y));
    let (split_u, split_v) = match lengths {
        Some((across_u, along_v)) if across_u.is_finite() && along_v.is_finite() => {
            (across_u >= along_v, along_v >= across_u)
        }
        _ => (true, true),
    };
    let finite = [lo.x, lo.y, hi.x, hi.y, mid.x, mid.y]
        .iter()
        .all(|c| c.is_finite());
    let splits = (!split_u || (lo.x < mid.x && mid.x < hi.x))
        && (!split_v || (lo.y < mid.y && mid.y < hi.y));
    if !(finite && splits) {
        return Vec::new();
    }
    let halves = |split: bool, lo: f64, mid: f64, hi: f64| {
        if split {
            vec![(lo, mid), (mid, hi)]
        } else {
            vec![(lo, hi)]
        }
    };
    let mut out = Vec::new();
    for (u0, u1) in halves(split_u, lo.x, mid.x, hi.x) {
        for &(v0, v1) in &halves(split_v, lo.y, mid.y, hi.y) {
            out.push(Extent2d::from_bounds(u0, v0, u1, v1));
        }
    }
    out
}

/// The points that bound `surface` over `cell`, row by row (one row per u index, along v),
/// and the error bound of their coordinates: a plane's cell corners ([`plane_cell_corners`]),
/// any other surface's piece's control points ([`Surface::certified_hull`]). `None` when none
/// are known or the rows are not a grid.
fn surface_cell_hull(
    k: &Kernel,
    surface: &Surface,
    cell: &Extent2d,
) -> Result<Option<(Vec<Vec<Vec3>>, f64)>> {
    Ok(match surface.kind() {
        SurfaceKind::Plane(_) => {
            plane_cell_corners(k, surface, cell)?.and_then(|(corners, slack)| {
                match corners.as_slice() {
                    [c00, c10, c01, c11] => Some((vec![vec![*c00, *c01], vec![*c10, *c11]], slack)),
                    _ => None,
                }
            })
        }
        _ => exclusion_probe(surface.certified_hull(k, cell))?.flatten(),
    }
    .filter(|(rows, slack)| {
        let columns = rows.first().map_or(0, Vec::len);
        columns > 0 && rows.iter().all(|row| row.len() == columns) && slack.is_finite()
    }))
}

/// The lengths of a cell's control polygon ([`surface_cell_hull`]) across u and along v: the
/// longest polyline through one column of the rows and through one row: how far the piece
/// reaches in space in each parameter direction. Only the choice of which side to halve reads
/// them, and they depend only on the points' distances from one another, not on the axes.
fn polygon_lengths(rows: &[Vec<Vec3>]) -> SideLengths {
    let polyline = |points: &mut dyn Iterator<Item = Vec3>| {
        let mut length = 0.0_f64;
        let mut previous: Option<Vec3> = None;
        for p in points {
            if let Some(q) = previous {
                length += q.distance(p);
            }
            previous = Some(p);
        }
        length
    };
    let along_v = rows
        .iter()
        .map(|row| polyline(&mut row.iter().copied()))
        .fold(0.0_f64, f64::max);
    let columns = rows.first().map_or(0, Vec::len);
    let across_u = (0..columns)
        .map(|j| polyline(&mut rows.iter().filter_map(|row| row.get(j).copied())))
        .fold(0.0_f64, f64::max);
    (across_u, along_v)
}

/// Whether every point of `surface` over `domain` is at least `radius` from `point`, proven by
/// bounding boxes. The surface's own box comes first; it is the whole control net's, whatever
/// the domain ([`Surface::calculate_bounding_box`]), so where it is not clear the proof goes on
/// cell by cell from `domain`: a cell whose box ([`hull_box`] of its points, grown by the zone)
/// is `radius` away is clear, any other is halved across its longer side
/// ([`surface_cell_halves`]). Running out of boxes, a cell with no box or a domain that cannot
/// be split proves nothing, so the answer is false.
fn surface_clears(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    face_tolerance: f64,
    point: Vec3,
    radius: f64,
) -> Result<bool> {
    let zone = tol::zone_tol3d(k, face_tolerance);
    let clear = |mut bounds: Extent3d| {
        bounds.expand_absolute(zone);
        box_distance(&bounds, point) >= radius
    };
    let Some(whole) =
        exclusion_probe(surface.calculate_bounding_box(k, domain, [true, false, false], true))?
            .and_then(|boxes| boxes.normal_box)
            .filter(Extent3d::is_defined)
    else {
        return Ok(false);
    };
    if clear(whole) {
        return Ok(true);
    }
    let mut cells = vec![*domain];
    let mut asked = 1_usize;
    while let Some(cell) = cells.pop() {
        k.check_cancelled("topology::brep::validation::vertex_exclusion")?;
        if asked >= CLEARANCE_BOXES {
            return Ok(false);
        }
        asked += 1;
        let Some((rows, slack)) = surface_cell_hull(k, surface, &cell)? else {
            return Ok(false);
        };
        let Some(cell_box) = hull_box(&rows, slack) else {
            return Ok(false);
        };
        if clear(cell_box) {
            continue;
        }
        let halves = surface_cell_halves(&cell, Some(polygon_lengths(&rows)));
        if halves.is_empty() {
            return Ok(false);
        }
        cells.extend(halves);
    }
    Ok(true)
}

/// [`surface_clears`] for a curve over `interval`, split in two. Each cell's box is the curve's
/// [`Curve::certified_bounding_box`]; a curve with no such box (a curve on a surface, whose
/// approximation's gap is sampled, or a curve whose only box would be the base class's sampled
/// one) proves nothing, so it counts as reaching.
pub(crate) fn curve_clears(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    edge_tolerance: f64,
    point: Vec3,
    radius: f64,
) -> Result<bool> {
    let zone = tol::zone_tol3d(k, edge_tolerance);
    let mut cells = vec![*interval];
    let mut asked = 0_usize;
    while let Some(cell) = cells.pop() {
        k.check_cancelled("topology::brep::validation::vertex_exclusion")?;
        if asked >= CLEARANCE_BOXES {
            return Ok(false);
        }
        asked += 1;
        // only a box that bounds the curve proves anything: a sampled one counts as reaching
        let Some(mut cell_box) = exclusion_probe(curve.certified_bounding_box(k, &cell))?.flatten()
        else {
            return Ok(false);
        };
        cell_box.expand_absolute(zone);
        if box_distance(&cell_box, point) >= radius {
            continue;
        }
        let (lo, hi) = (cell.min(), cell.max());
        let mid = 0.5 * (lo + hi);
        if !(lo.is_finite() && hi.is_finite() && lo < mid && mid < hi) {
            return Ok(false);
        }
        cells.push(Extent1d::from_min_max(lo, mid));
        cells.push(Extent1d::from_min_max(mid, hi));
    }
    Ok(true)
}

/// Whether the ball of vertex `v` (its stored tolerance) may reach topology the vertex does not
/// bound: the clearance half of Test #82 ([`check_vertex_clearance`]) run for this one vertex,
/// whatever its tolerance. A proof by boxes decides it; a query that cannot be proven counts as
/// reaching. Used by the stitch scope of the tolerance pass (`assert_valid::brep`).
///
/// # Errors
///
/// Those of the geometric queries that are not findings (cancelled, unported) and a missing entity.
pub fn vertex_ball_reaches(k: &Kernel, b: &mut Brep, v: VertexId) -> Result<bool> {
    let mut r = Reports {
        array: None,
        failed: false,
    };
    check_vertex_clearance(k, b, &mut r, &[v])?;
    Ok(r.failed)
}

/// Whether the check refuses a face, edge or vertex of `b` for a tolerance too wide for the
/// body's: Test #5, #59 or #82, the last with its excuse for a vertex whose ball reaches no
/// topology it does not bound ([`check_vertex_exclusion`]).
///
/// # Errors
///
/// Those of [`vertex_ball_reaches`].
pub fn tolerance_too_wide(k: &Kernel, b: &mut Brep) -> Result<bool> {
    let limit = wide_vertex_limit(b);
    for &f in b.face_list() {
        if b.face(f)?.tolerance >= limit {
            return Ok(true);
        }
    }
    for e in p1::edges(b, None)? {
        if b.edge(e)?.tolerance >= limit {
            return Ok(true);
        }
    }
    let mut r = Reports {
        array: None,
        failed: false,
    };
    check_vertex_exclusion(k, b, &mut r)?;
    Ok(r.failed)
}

/// How many pairs of boxes a tube clearance proof may ask for, per entity, before it gives up
/// (and the tube counts as reaching).
const TUBE_PAIRS: usize = 2048;

/// A piece of an entity that a box can bound: a surface cell or a curve interval.
#[derive(Clone, Copy)]
enum Cell {
    Surface(Extent2d),
    Curve(Extent1d),
}

/// One entity a tube must clear: its geometry, the zone its box is grown by.
enum Obstacle<'a> {
    Face {
        surface: &'a Surface,
        domain: Extent2d,
        zone: f64,
    },
    Edge {
        curve: &'a Curve,
        interval: Extent1d,
        zone: f64,
    },
}

impl Obstacle<'_> {
    fn root(&self) -> Cell {
        match self {
            Self::Face { domain, .. } => Cell::Surface(*domain),
            Self::Edge { interval, .. } => Cell::Curve(*interval),
        }
    }

    /// A box bounding the entity over `cell`, grown by its zone, and for a surface cell bounded
    /// by its points ([`surface_cell_hull`]) the lengths of its sides ([`polygon_lengths`]),
    /// which choose how it is split ([`split_cell`]); `None` proves nothing.
    fn cell_box(
        &self,
        k: &Kernel,
        cell: &Cell,
        use_surface_cell_box: bool,
    ) -> Result<Option<(Extent3d, Option<SideLengths>)>> {
        let (found, lengths, zone) = match (self, cell) {
            (Self::Face { surface, zone, .. }, Cell::Surface(c)) => {
                // A plane's box over a cell is the hull of the cell's corners (the plane is
                // affine); its own bounding box is the whole plane.
                if use_surface_cell_box || matches!(surface.kind(), SurfaceKind::Plane(_)) {
                    match surface_cell_hull(k, surface, c)? {
                        Some((rows, slack)) => {
                            (hull_box(&rows, slack), Some(polygon_lengths(&rows)), *zone)
                        }
                        None => (None, None, *zone),
                    }
                } else {
                    (
                        exclusion_probe(surface.calculate_bounding_box(
                            k,
                            c,
                            [true, false, false],
                            true,
                        ))?
                        .and_then(|boxes| boxes.normal_box),
                        None,
                        *zone,
                    )
                }
            }
            (Self::Edge { curve, zone, .. }, Cell::Curve(c)) => (
                exclusion_probe(curve.certified_bounding_box(k, c))?.flatten(),
                None,
                *zone,
            ),
            _ => (None, None, 0.0),
        };
        Ok(found.filter(Extent3d::is_defined).map(|mut found| {
            found.expand_absolute(zone);
            (found, lengths)
        }))
    }
}

/// The corners of `cell` on a plane, in the order (lo, lo), (hi, lo), (lo, hi), (hi, hi), and
/// the few ulps each coordinate may be off by for the rounding of the evaluations: the cell is
/// the quadrilateral they span. `None` when a corner cannot be had.
fn plane_cell_corners(
    k: &Kernel,
    surface: &Surface,
    cell: &Extent2d,
) -> Result<Option<(Vec<Vec3>, f64)>> {
    let (lo, hi) = (cell.min(), cell.max());
    let mut corners = Vec::with_capacity(4);
    for uv in [
        Point2::new(lo.x, lo.y),
        Point2::new(hi.x, lo.y),
        Point2::new(lo.x, hi.y),
        Point2::new(hi.x, hi.y),
    ] {
        match exclusion_probe(surface.evaluate_point(k, uv))? {
            Some(p) if p.x.is_finite() && p.y.is_finite() && p.z.is_finite() => corners.push(p),
            _ => return Ok(None),
        }
    }
    let scale = corners.iter().fold(1.0_f64, |m, p| {
        m.max(p.x.abs()).max(p.y.abs()).max(p.z.abs())
    });
    Ok(Some((corners, scale * 1e-12)))
}

/// The two halves of a curve cell, or a surface cell's halves ([`surface_cell_halves`], with
/// its sides' `lengths` where they are known), or none when it cannot be split.
fn split_cell(cell: &Cell, lengths: Option<SideLengths>) -> Vec<Cell> {
    match cell {
        Cell::Curve(c) => {
            let (lo, hi) = (c.min(), c.max());
            let mid = 0.5 * (lo + hi);
            if lo.is_finite() && hi.is_finite() && lo < mid && mid < hi {
                vec![
                    Cell::Curve(Extent1d::from_min_max(lo, mid)),
                    Cell::Curve(Extent1d::from_min_max(mid, hi)),
                ]
            } else {
                Vec::new()
            }
        }
        Cell::Surface(c) => surface_cell_halves(c, lengths)
            .into_iter()
            .map(Cell::Surface)
            .collect(),
    }
}

/// Whether the tube of radius `radius` round the edge's curve stays clear of `obstacle`, proven
/// by boxes over pairs of pieces (the curve's, the entity's, each split in turn where its box is
/// the larger): a pair whose boxes, the entity's grown by its zone, are `radius` apart is clear.
/// A box that cannot be had, a piece that cannot be split or too many pairs prove nothing: false.
fn tube_clears_with(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    obstacle: &Obstacle<'_>,
    radius: f64,
    trimmed: bool,
) -> Result<bool> {
    let tube = Obstacle::Edge {
        curve,
        interval: *interval,
        zone: 0.0,
    };
    if trimmed {
        let Some((tube_whole, _)) = tube.cell_box(k, &tube.root(), true)? else {
            return Ok(false);
        };
        if let Obstacle::Face {
            surface,
            domain,
            zone,
        } = obstacle
        {
            if let Some(mut whole) = exclusion_probe(surface.calculate_bounding_box(
                k,
                domain,
                [true, false, false],
                true,
            ))?
            .and_then(|boxes| boxes.normal_box)
            .filter(Extent3d::is_defined)
            {
                whole.expand_absolute(*zone);
                if tube_whole.min_distance(&whole) >= radius {
                    return Ok(true);
                }
            }
        }
    }
    let mut pairs = vec![(tube.root(), obstacle.root())];
    let mut asked = 0_usize;
    while let Some((a, o)) = pairs.pop() {
        k.check_cancelled("topology::brep::validation::tube_clearance")?;
        if asked >= TUBE_PAIRS {
            return Ok(false);
        }
        asked += 1;
        let (Some((box_a, lengths_a)), Some((box_o, lengths_o))) = (
            tube.cell_box(k, &a, trimmed)?,
            obstacle.cell_box(k, &o, trimmed)?,
        ) else {
            return Ok(false);
        };
        if box_a.min_distance(&box_o) >= radius {
            continue;
        }
        // split the piece with the larger box; when it cannot be split, the other one
        let prefer_a = box_a.size().length() >= box_o.size().length();
        let (halves_a, halves_o) = (split_cell(&a, lengths_a), split_cell(&o, lengths_o));
        if prefer_a && !halves_a.is_empty() || halves_o.is_empty() && !halves_a.is_empty() {
            pairs.extend(halves_a.into_iter().map(|h| (h, o)));
        } else if !halves_o.is_empty() {
            pairs.extend(halves_o.into_iter().map(|h| (a, h)));
        } else {
            return Ok(false);
        }
    }
    Ok(true)
}

fn extents2d_disjoint(a: &Extent2d, b: &Extent2d) -> bool {
    let ok = |e: &Extent2d| {
        let (lo, hi) = (e.min(), e.max());
        lo.x.is_finite()
            && lo.y.is_finite()
            && hi.x.is_finite()
            && hi.y.is_finite()
            && lo.x <= hi.x
            && lo.y <= hi.y
    };
    ok(a)
        && ok(b)
        && (a.max().x < b.min().x
            || b.max().x < a.min().x
            || a.max().y < b.min().y
            || b.max().y < a.min().y)
}

fn uv_box_clears_trims(
    k: &Kernel,
    uv_box: &Extent2d,
    trims: &[(Curve, Extent1d)],
    gap_boxes: &[Extent2d],
    uv_trim_pad: f64,
) -> Result<bool> {
    for gb in gap_boxes {
        let expanded = Extent2d::from_bounds(
            gb.min().x - uv_trim_pad,
            gb.min().y - uv_trim_pad,
            gb.max().x + uv_trim_pad,
            gb.max().y + uv_trim_pad,
        );
        if !extents2d_disjoint(uv_box, &expanded) {
            return Ok(false);
        }
    }
    for (trim_curve, trim_ivl) in trims {
        let mut tcells = vec![*trim_ivl];
        let mut asked = 0_usize;
        while let Some(cell) = tcells.pop() {
            k.check_cancelled("topology::brep::validation::tube_clearance")?;
            if asked >= 256 {
                return Ok(false);
            }
            asked += 1;
            let Some(b3) = exclusion_probe(trim_curve.certified_bounding_box(k, &cell))?
                .flatten()
                .filter(Extent3d::is_defined)
            else {
                return Ok(false);
            };
            let eb = Extent2d::from_bounds(
                b3.min().x - uv_trim_pad,
                b3.min().y - uv_trim_pad,
                b3.max().x + uv_trim_pad,
                b3.max().y + uv_trim_pad,
            );
            if extents2d_disjoint(uv_box, &eb) {
                continue;
            }
            let halves = split_cell(&Cell::Curve(cell), None);
            if halves.is_empty() {
                return Ok(false);
            }
            for h in halves {
                if let Cell::Curve(hc) = h {
                    tcells.push(hc);
                }
            }
        }
    }
    Ok(true)
}

/// Certified check that `curve` (tube radius `radius`) clears trimmed planar face `f` when the
/// untrimmed `uv_domain` check in `tube_clears` was inconclusive (e.g., an edge inside a cutout).
fn planar_trimmed_face_clears(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    surface: &Surface,
    curve: &Curve,
    interval: &Extent1d,
    radius: f64,
) -> Result<bool> {
    let SurfaceKind::Plane(plane) = surface.kind() else {
        return Ok(false);
    };
    let (domain, face_tol) = {
        let face = b.face(f)?;
        (face.uv_domain, face.tolerance)
    };
    let face_zone = tol::zone_tol3d(k, face_tol);

    let pos = plane.position();
    let uv_scale = plane.uv_scale();
    let o = pos.origin();
    let px = pos.x_axis();
    let py = pos.y_axis();
    if ![o, px, py]
        .iter()
        .all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite())
        || !uv_scale.x.is_finite()
        || !uv_scale.y.is_finite()
    {
        return Ok(false);
    }
    let ivl = crate::blend::fillet_section::interval::Ivl::from;
    let eu = (
        ivl(px.x) * ivl(uv_scale.x),
        ivl(px.y) * ivl(uv_scale.x),
        ivl(px.z) * ivl(uv_scale.x),
    );
    let ev = (
        ivl(py.x) * ivl(uv_scale.y),
        ivl(py.y) * ivl(uv_scale.y),
        ivl(py.z) * ivl(uv_scale.y),
    );
    let cross = (
        eu.1 * ev.2 - eu.2 * ev.1,
        eu.2 * ev.0 - eu.0 * ev.2,
        eu.0 * ev.1 - eu.1 * ev.0,
    );
    let cross_len = (cross.0 * cross.0 + cross.1 * cross.1 + cross.2 * cross.2).sqrt();
    let a = eu.0 * eu.0 + eu.1 * eu.1 + eu.2 * eu.2;
    let b_dot = eu.0 * ev.0 + eu.1 * ev.1 + eu.2 * ev.2;
    let c = ev.0 * ev.0 + ev.1 * ev.1 + ev.2 * ev.2;
    let det = a * c - b_dot * b_dot;
    if !(cross_len.lo > 0.0 && cross_len.hi.is_finite() && det.lo > 0.0 && det.hi.is_finite()) {
        return Ok(false);
    }
    let n = (
        cross.0 / cross_len,
        cross.1 / cross_len,
        cross.2 / cross_len,
    );
    let u_scale = (c / det).sqrt();
    let v_scale = (a / det).sqrt();
    if !(u_scale.hi.is_finite() && v_scale.hi.is_finite()) {
        return Ok(false);
    }

    let loopuses = crate::topology::face::p4::upward_loopuses(b, f, false, None)?;
    if loopuses.is_empty() {
        return Ok(false);
    }
    let mut trims = Vec::new();
    let mut gap_boxes = Vec::new();
    for lu in loopuses {
        let LoopuseStart::Edgeuse(Some(start)) = b.loopuse(lu)?.start else {
            return Ok(false);
        };
        let mut eus = Vec::new();
        let mut cur = start;
        let mut steps = 0_usize;
        loop {
            if steps >= MAX_WALK {
                return Ok(false);
            }
            steps += 1;
            eus.push(cur);
            let Some(next) = eu1::ccw_edgeuse(b, cur)? else {
                return Ok(false);
            };
            cur = next;
            if cur == start {
                break;
            }
        }
        for &loop_eu in &eus {
            let (Some(trim), _) = eu1::uv_trim_curve(b, loop_eu)? else {
                return Ok(false);
            };
            let ivl = trim.natural_interval();
            trims.push((trim.clone(), ivl));
        }
        let Some(&last_eu) = eus.last() else {
            return Ok(false);
        };
        let mut prev_eu = last_eu;
        for &curr_eu in &eus {
            let Some(prev_eval) = exclusion_probe(eu3::normalized_evaluate(
                k, b, prev_eu, 1.0, true, false, false,
            ))?
            else {
                return Ok(false);
            };
            let Some(curr_eval) = exclusion_probe(eu3::normalized_evaluate(
                k, b, curr_eu, 0.0, true, false, false,
            ))?
            else {
                return Ok(false);
            };
            let (pp, cp) = (prev_eval.point, curr_eval.point);
            if !(pp.x.is_finite() && pp.y.is_finite() && cp.x.is_finite() && cp.y.is_finite()) {
                return Ok(false);
            }
            let p0 = Point2::new(pp.x, pp.y);
            let p1 = Point2::new(cp.x, cp.y);
            if p0 != p1 {
                gap_boxes.push(Extent2d::from_points(p0, p1));
            }
            prev_eu = curr_eu;
        }
    }

    let pad_3d_ivl = ivl(radius) + ivl(face_zone);
    let pad_3d = pad_3d_ivl.hi;
    let pad_u = (pad_3d_ivl * u_scale).hi;
    let pad_v = (pad_3d_ivl * v_scale).hi;
    let max_uv_scale = if u_scale.hi >= v_scale.hi {
        u_scale
    } else {
        v_scale
    };
    let uv_trim_pad = (ivl(face_zone) * max_uv_scale).hi;
    if !(pad_3d.is_finite() && pad_u.is_finite() && pad_v.is_finite() && uv_trim_pad.is_finite()) {
        return Ok(false);
    }

    let project_box_to_plane = |bbox: &Extent3d| -> Option<(Extent2d, f64, f64)> {
        let (lo, hi) = (bbox.min(), bbox.max());
        let mut u_min = f64::INFINITY;
        let mut u_max = f64::NEG_INFINITY;
        let mut v_min = f64::INFINITY;
        let mut v_max = f64::NEG_INFINITY;
        let mut z_min = f64::INFINITY;
        let mut z_max = f64::NEG_INFINITY;
        for x in [lo.x, hi.x] {
            for y in [lo.y, hi.y] {
                for z in [lo.z, hi.z] {
                    let dx = ivl(x) - ivl(o.x);
                    let dy = ivl(y) - ivl(o.y);
                    let dz = ivl(z) - ivl(o.z);
                    let z_c = dx * n.0 + dy * n.1 + dz * n.2;
                    let du = dx * eu.0 + dy * eu.1 + dz * eu.2;
                    let dv = dx * ev.0 + dy * ev.1 + dz * ev.2;
                    let u_c = (du * c - dv * b_dot) / det;
                    let v_c = (a * dv - b_dot * du) / det;
                    if !(z_c.lo.is_finite()
                        && z_c.hi.is_finite()
                        && u_c.lo.is_finite()
                        && u_c.hi.is_finite()
                        && v_c.lo.is_finite()
                        && v_c.hi.is_finite())
                    {
                        return None;
                    }
                    u_min = u_min.min(u_c.lo);
                    u_max = u_max.max(u_c.hi);
                    v_min = v_min.min(v_c.lo);
                    v_max = v_max.max(v_c.hi);
                    z_min = z_min.min(z_c.lo);
                    z_max = z_max.max(z_c.hi);
                }
            }
        }
        Some((
            Extent2d::from_bounds(u_min, v_min, u_max, v_max),
            z_min,
            z_max,
        ))
    };

    let mut cells = vec![*interval];
    let mut asked = 0_usize;
    while let Some(cell) = cells.pop() {
        k.check_cancelled("topology::brep::validation::tube_clearance")?;
        if asked >= 256 {
            return Ok(false);
        }
        asked += 1;
        let Some(box_c) = exclusion_probe(curve.certified_bounding_box(k, &cell))?
            .flatten()
            .filter(Extent3d::is_defined)
        else {
            return Ok(false);
        };
        let Some((uv_c, z_min, z_max)) = project_box_to_plane(&box_c) else {
            return Ok(false);
        };
        if z_min >= pad_3d || z_max <= -pad_3d {
            continue;
        }
        let u0 = (ivl(uv_c.min().x) - ivl(pad_u)).lo;
        let v0 = (ivl(uv_c.min().y) - ivl(pad_v)).lo;
        let u1 = (ivl(uv_c.max().x) + ivl(pad_u)).hi;
        let v1 = (ivl(uv_c.max().y) + ivl(pad_v)).hi;
        if !(u0.is_finite() && v0.is_finite() && u1.is_finite() && v1.is_finite()) {
            return Ok(false);
        }
        let uv_expanded = Extent2d::from_bounds(u0, v0, u1, v1);
        if extents2d_disjoint(&uv_expanded, &domain) {
            continue;
        }
        if uv_box_clears_trims(k, &uv_expanded, &trims, &gap_boxes, uv_trim_pad)? {
            let mid = Point2::new(
                0.5 * (uv_expanded.min().x + uv_expanded.max().x),
                0.5 * (uv_expanded.min().y + uv_expanded.max().y),
            );
            let mut pc = PointClassification::<EntityRef>::new(face_tol);
            let classified = k.with_held_trim_raise_ref(|k| {
                exclusion_probe(crate::query::face::p2::point_classify(
                    k,
                    b,
                    f,
                    mid,
                    &mut pc,
                    crate::query::face::p2::PointClassifyOptions {
                        use_uv_classification: true,
                        ..Default::default()
                    },
                ))
            })?;
            if classified.is_some()
                && matches!(
                    pc.point_class(),
                    PointClassType::Unknown | PointClassType::Nothing
                )
            {
                continue;
            }
        }
        let (lo, hi) = (cell.min(), cell.max());
        let mid_t = 0.5 * (lo + hi);
        if !(lo.is_finite() && hi.is_finite() && lo < mid_t && mid_t < hi) {
            return Ok(false);
        }
        cells.push(Extent1d::from_min_max(lo, mid_t));
        cells.push(Extent1d::from_min_max(mid_t, hi));
    }
    Ok(true)
}

/// Whether the tolerance tube of edge `e` (radius its stored tolerance) may reach an entity it
/// does not bound, as the vertex ball is held to the same ([`vertex_ball_reaches`]): every face
/// and edge that is not `e`, a face of `e`, or incident to an end vertex of `e` (which meet its
/// ends legitimately) must be proven at least the tube's radius away, by boxes. A curve with no
/// certified box, a missing surface or a proof that runs out of boxes counts as reaching.
///
/// # Errors
///
/// As [`vertex_ball_reaches`].
pub fn edge_tube_reaches(k: &Kernel, b: &mut Brep, e: EdgeId) -> Result<bool> {
    edge_tube_reaches_with(k, b, e, false)
}

/// Variant of [`edge_tube_reaches`] for tolerance healing that also proves clearance on curved
/// faces with tight whole-face boxes and on planar faces outside trimmed loops.
///
/// # Errors
///
/// As [`edge_tube_reaches`].
pub fn edge_tube_reaches_trimmed(k: &Kernel, b: &mut Brep, e: EdgeId) -> Result<bool> {
    edge_tube_reaches_with(k, b, e, true)
}

fn edge_tube_reaches_with(k: &Kernel, b: &mut Brep, e: EdgeId, trimmed: bool) -> Result<bool> {
    let data = b.edge(e)?;
    let (radius, interval) = (data.tolerance, data.interval);
    let Some(curve) = data.curve.clone() else {
        return Ok(true);
    };
    let first = edge::vertex(b, e)?;
    let last = edge::other_vertex(b, e, first)?;
    let ends: Vec<VertexId> = [first, last].into_iter().flatten().collect();
    let faces_of_e: BTreeSet<FaceId> = {
        let mut faces = BTreeSet::new();
        for eu in b.edge(e)?.edgeuses.clone() {
            if let Some(f) = eu1::face(b, eu)? {
                faces.insert(f);
            }
        }
        faces
    };
    for f in b.face_list().to_vec() {
        k.check_cancelled("topology::brep::validation::tube_clearance")?;
        if faces_of_e.contains(&f) {
            continue;
        }
        let incident = crate::topology::face::p4::vertices(b, f, None, false, None)?;
        if ends.iter().any(|v| incident.contains(v)) {
            continue;
        }
        let face = b.face(f)?;
        let (domain, zone) = (face.uv_domain, tol::zone_tol3d(k, face.tolerance));
        let Some(surface) = face.surface.as_ref() else {
            return Ok(true);
        };
        let Some(surface) = exclusion_probe(surface.clone_for_evaluation())? else {
            return Ok(true);
        };
        let obstacle = Obstacle::Face {
            surface: &surface,
            domain,
            zone,
        };
        if !tube_clears_with(k, &curve, &interval, &obstacle, radius, trimmed)? {
            if trimmed
                && matches!(surface.kind(), SurfaceKind::Plane(_))
                && planar_trimmed_face_clears(k, b, f, &surface, &curve, &interval, radius)?
            {
                continue;
            }
            return Ok(true);
        }
    }
    for other in b.edge_list().to_vec() {
        k.check_cancelled("topology::brep::validation::tube_clearance")?;
        if other == e {
            continue;
        }
        let first = edge::vertex(b, other)?;
        let last = edge::other_vertex(b, other, first)?;
        if [first, last]
            .into_iter()
            .flatten()
            .any(|v| ends.contains(&v))
        {
            continue;
        }
        let data = b.edge(other)?;
        let Some(c) = data.curve.as_ref() else {
            return Ok(true);
        };
        let obstacle = Obstacle::Edge {
            curve: c,
            interval: data.interval,
            zone: tol::zone_tol3d(k, data.tolerance),
        };
        if !tube_clears_with(k, &curve, &interval, &obstacle, radius, trimmed)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the ball of `radius` about `point` is proved to stay clear of face `f`: by boxes over the
/// whole of its surface's domain, and where those do not clear it by the trimmed face
/// ([`face_contact`]), which needs a B-rep of its own to query: `scratch`, made when first asked for.
/// A face without a surface has nothing to meet.
///
/// # Errors
///
/// As [`vertex_ball_reaches`].
pub fn ball_clears_face(
    k: &Kernel,
    b: &Brep,
    scratch: &mut Option<Brep>,
    f: FaceId,
    point: Vec3,
    radius: f64,
) -> Result<bool> {
    let face = b.face(f)?;
    let Some(surface) = face.surface.as_ref() else {
        return Ok(true);
    };
    let Some(surface) = clearance_probe(surface.clone_for_evaluation())? else {
        return Ok(false);
    };
    if surface_clears(k, &surface, &face.uv_domain, face.tolerance, point, radius)? {
        return Ok(true);
    }
    let own = own_copy(b, scratch)?;
    let limit = radius + tol::zone_tol3d(k, face.tolerance);
    let mut caches = FaceCaches::new();
    let contact =
        face_contact(k, own, f, &surface, point, limit, true, &mut caches)?.or_defect()?;
    Ok(matches!(contact, FaceContact::Clear))
}

/// Whether the ball of `radius` about `point` is found to reach face `f`: its closest point, on the
/// trimmed face, lies within `radius` of `point`. `false` says nothing: the face may be clear of the
/// ball, or the query failed ([`ball_clears_face`] is `false` for that too).
///
/// # Errors
///
/// As [`vertex_ball_reaches`].
pub fn ball_meets_face(
    k: &Kernel,
    b: &Brep,
    scratch: &mut Option<Brep>,
    f: FaceId,
    point: Vec3,
    radius: f64,
) -> Result<bool> {
    let face = b.face(f)?;
    let Some(surface) = face.surface.as_ref() else {
        return Ok(false);
    };
    let Some(surface) = clearance_probe(surface.clone_for_evaluation())? else {
        return Ok(false);
    };
    let own = own_copy(b, scratch)?;
    let limit = radius + tol::zone_tol3d(k, face.tolerance);
    let mut caches = FaceCaches::new();
    let contact =
        face_contact(k, own, f, &surface, point, limit, true, &mut caches)?.or_defect()?;
    Ok(matches!(contact, FaceContact::Contact(_)))
}

/// [`ball_clears_face`] for the tube of `radius` about `curve` over `interval`, as
/// [`edge_tube_reaches_trimmed`] holds an edge to a face.
///
/// # Errors
///
/// As [`vertex_ball_reaches`].
pub fn tube_clears_face(
    k: &Kernel,
    b: &Brep,
    scratch: &mut Option<Brep>,
    f: FaceId,
    (curve, interval): (&Curve, &Extent1d),
    radius: f64,
) -> Result<bool> {
    let face = b.face(f)?;
    let Some(surface) = face.surface.as_ref() else {
        return Ok(true);
    };
    let Some(surface) = clearance_probe(surface.clone_for_evaluation())? else {
        return Ok(false);
    };
    let obstacle = Obstacle::Face {
        surface: &surface,
        domain: face.uv_domain,
        zone: tol::zone_tol3d(k, face.tolerance),
    };
    if tube_clears_with(k, curve, interval, &obstacle, radius, true)? {
        return Ok(true);
    }
    if !matches!(surface.kind(), SurfaceKind::Plane(_)) {
        return Ok(false);
    }
    let own = own_copy(b, scratch)?;
    planar_trimmed_face_clears(k, own, f, &surface, curve, interval, radius)
}

/// The copy of `b` in `scratch`, made if there is none yet.
fn own_copy<'s>(b: &Brep, scratch: &'s mut Option<Brep>) -> Result<&'s mut Brep> {
    if scratch.is_none() {
        *scratch = Some(b.clone_standing_for_self()?);
    }
    required(scratch.as_mut())
}

enum FaceContact {
    Clear,
    Contact(f64),
    /// Not established, with the kernel's defect where that is why.
    Inconclusive(Option<Box<crate::SolidError>>),
}

impl FaceContact {
    /// The answer an operation takes, as [`clearance_probe`]: a defect is no answer.
    fn or_defect(self) -> Result<Self> {
        match self {
            Self::Inconclusive(Some(defect)) => Err(*defect),
            contact => Ok(contact),
        }
    }

    /// The one of a query that gave `result` and no contact.
    fn inconclusive<T>(result: &Result<T>) -> Self {
        let defect = result.as_ref().err().filter(|error| error.is_defect());
        Self::Inconclusive(defect.map(|error| Box::new(error.clone())))
    }
}

/// Probe the trimmed face, retaining failed solves as uncertainty. The same query
/// decides fixed-endpoint adjacency and contact with a vertex's wider ball.
fn face_contact(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    surface: &Surface,
    point: Vec3,
    limit: f64,
    certify: bool,
    caches: &mut FaceCaches,
) -> Result<FaceContact> {
    let domain = b.face(f)?.uv_domain;
    let mut services = BrepFaceServices::with_caches(b, std::mem::take(caches));
    let drop = surface.drop_point_with_context(
        k,
        point,
        &domain,
        &DropPointOptions::default(),
        Some(CacheObject::Surface(f)),
        &mut services,
    );
    *caches = services.into_caches();
    let unanswered = FaceContact::inconclusive(&drop);
    let Some(drop) = exclusion_probe(drop)?.filter(|drop| {
        drop.success
            && drop.gap.is_finite()
            && drop.result_uv.x.is_finite()
            && drop.result_uv.y.is_finite()
    }) else {
        return Ok(unanswered);
    };
    // A drop found no contact only where it is also proven: a closest-point solve reports one
    // minimum, so with `certify` a miss must be backed by box bounds over the whole face.
    let proven = |k: &Kernel, b: &Brep| -> Result<FaceContact> {
        let face = b.face(f)?;
        if !certify || surface_clears(k, surface, &face.uv_domain, face.tolerance, point, limit)? {
            Ok(FaceContact::Clear)
        } else {
            Ok(FaceContact::Inconclusive(None))
        }
    };
    if drop.gap > limit {
        return proven(k, b);
    }
    let mut classification = PointClassification::<EntityRef>::new(b.face(f)?.tolerance);
    let classified = crate::query::face::p2::point_classify(
        k,
        b,
        f,
        drop.result_uv,
        &mut classification,
        crate::query::face::p2::PointClassifyOptions {
            use_uv_classification: true,
            ..Default::default()
        },
    );
    let unanswered = FaceContact::inconclusive(&classified);
    if exclusion_probe(classified)?.is_none() {
        return Ok(unanswered);
    }
    Ok(match classification.point_class() {
        PointClassType::Face | PointClassType::Edge | PointClassType::Vertex => {
            FaceContact::Contact(drop.gap)
        }
        PointClassType::Nothing => return proven(k, b),
        _ => FaceContact::Inconclusive(None),
    })
}

/// Test #82 past `GROWTH_PAST_RATIO` times the limit (reported here), and the vertices from the
/// limit up to that, which [`check_vertex_clearance`] decides by clearance. Vertices under the
/// limit pass Test #82 as before.
fn vertices_to_clear(b: &Brep, r: &mut Reports<'_>) -> Result<Vec<VertexId>> {
    let limit = wide_vertex_limit(b);
    let mut vertices = Vec::new();
    for &v in b.vertex_list() {
        let tolerance = b.vertex(v)?.tolerance;
        if tolerance > GROWTH_PAST_RATIO * limit {
            // too wide for clearance to excuse: a misplaced vertex, not a gap
            report_vertex_too_wide(b, r, v)?;
        } else if tolerance >= limit {
            vertices.push(v);
        }
    }
    Ok(vertices)
}

/// A local ball may cover incident and adjacent gaps, but not separate topology (rule 7 of
/// `docs/validity-and-tolerances.md`). Applied only to vertices at or past the ratio limit of
/// Test #82; an inconclusive query counts as reaching. Clearance is proven, not sampled: for each
/// non-incident face and edge the distance from the vertex to the entity's bounding box is a lower
/// bound, and the ball is clear when that is at least its radius. Otherwise the global closest-point
/// solve looks for contact, and a miss counts only once cell-by-cell boxes over the whole face or
/// edge ([`surface_clears`], [`curve_clears`]) put every part of it at least that far away. Use the same bounded-curve drop and trimmed-surface drop/classification as the
/// coincidence validator, with each vertex's radius rather than a body-wide ratio.
fn check_vertex_exclusion(k: &Kernel, b: &mut Brep, r: &mut Reports<'_>) -> Result<()> {
    let vertices = vertices_to_clear(b, r)?;
    check_vertex_clearance(k, b, r, &vertices)
}

/// The clearance half of [`check_vertex_exclusion`], for `vertices` from the limit up to
/// twice it.
fn check_vertex_clearance(
    k: &Kernel,
    b: &mut Brep,
    r: &mut Reports<'_>,
    vertices: &[VertexId],
) -> Result<()> {
    if vertices.is_empty() {
        return Ok(());
    }
    let mut vertex_balls = Vec::new();
    let mut vertex_boxes = Vec::new();
    for &v in vertices {
        let vertex = b.vertex(v)?;
        let point = vertex.point;
        let radius = vertex.tolerance;
        let bbox = (point.x.is_finite()
            && point.y.is_finite()
            && point.z.is_finite()
            && radius.is_finite()
            && radius >= 0.0)
            .then(|| {
                let bounds = |c: f64| {
                    let margin = radius + 4.0 * f64::EPSILON * (c.abs() + radius);
                    (c - margin, c + margin)
                };
                let (x0, x1) = bounds(point.x);
                let (y0, y1) = bounds(point.y);
                let (z0, z1) = bounds(point.z);
                Extent3d::from_bounds(x0, y0, z0, x1, y1, z1)
            });
        vertex_balls.push((point, radius));
        vertex_boxes.push(bbox);
    }
    let vertex_index = SpatialIndex::new(vertex_boxes);
    let mut caches = FaceCaches::new();
    let mut neighbourhoods = BTreeMap::new();
    let mut excluded = BTreeSet::new();
    for f in b.face_list().to_vec() {
        k.check_cancelled("topology::brep::validation::vertex_exclusion")?;
        if b.face(f)?.surface.is_none() {
            // The missing surface has already been reported by the pointer check.
            continue;
        }
        let bbox = exclusion_probe(crate::query::face::p1::calculate_bounding_box(
            k, &mut *b, f, false,
        ))?
        .filter(Extent3d::is_defined);
        let candidates = match bbox {
            Some(bounds) => vertex_index.boxes_in_box(&bounds, 0.0),
            None => (0..vertices.len()).collect(),
        };
        let active: Vec<usize> = candidates
            .into_iter()
            .filter(|&idx| {
                let (Some(&v), Some(&(point, radius))) = (vertices.get(idx), vertex_balls.get(idx))
                else {
                    return false;
                };
                if excluded.contains(&v) {
                    return false;
                }
                // Proven clear: the face's box is at least the ball's radius away.
                !bbox.is_some_and(|bounds| box_distance(&bounds, point) >= radius)
            })
            .collect();
        if active.is_empty() {
            continue;
        }
        let incident: BTreeSet<_> = crate::topology::face::p4::vertices(b, f, None, false, None)?
            .into_iter()
            .collect();
        if active
            .iter()
            .all(|&idx| vertices.get(idx).is_none_or(|v| incident.contains(v)))
        {
            continue;
        }
        let face_edges = crate::topology::face::p4::edges(b, f, None, false, None)?;
        let mut vertex_loops = Vec::new();
        for lu in crate::topology::face::p4::upward_loopuses(b, f, false, None)? {
            if let LoopuseStart::Vertexuse(Some(vu)) = b.loopuse(lu)?.start {
                if let Some(w) = b.vertexuse(vu)?.vertex {
                    vertex_loops.push(w);
                }
            }
        }
        let Some(surface) = b.face(f)?.surface.as_ref() else {
            continue;
        };
        let surface = exclusion_probe(surface.clone_for_evaluation())?;
        for idx in active {
            k.check_cancelled("topology::brep::validation::vertex_exclusion")?;
            let (Some(&v), Some(&(point, radius))) = (vertices.get(idx), vertex_balls.get(idx))
            else {
                continue;
            };
            if incident.contains(&v) || excluded.contains(&v) {
                continue;
            }
            if let std::collections::btree_map::Entry::Vacant(entry) = neighbourhoods.entry(v) {
                let Some(local) = exclusion_probe(vertex_neighbourhood_edges(k, b, v))? else {
                    report_vertex_exclusion(b, r, v, EntityRef::Face(f), None)?;
                    excluded.insert(v);
                    continue;
                };
                entry.insert(local);
            }
            if let Some(local) = neighbourhoods.get(&v) {
                if face_edges.iter().any(|e| local.edges.contains(e)) {
                    continue;
                }
                // A vertex loop has no boundary edge. Its point uses the
                // face zone, not that other vertex's possibly wide radius.
                let face_zone = tol::zone_tol3d(k, b.face(f)?.tolerance);
                let mut adjacent_vertex = false;
                for &w in &vertex_loops {
                    let point = b.vertex(w)?.point;
                    if local.anchors.iter().any(|&(anchor, zone)| {
                        anchor.distance(point) <= tol::xsect_tol_3d_from_zones(k, zone, face_zone)
                    }) {
                        adjacent_vertex = true;
                        break;
                    }
                }
                if adjacent_vertex {
                    continue;
                }
            }
            let Some(surface) = surface.as_ref() else {
                report_vertex_exclusion(b, r, v, EntityRef::Face(f), None)?;
                excluded.insert(v);
                continue;
            };
            // A singular pole can touch the interior of another face without a
            // shared edge ID. Test only fixed curve ends at edge/face accuracy;
            // the widened vertex radius must never define this adjacency.
            let mut adjacent = false;
            let mut uncertain = false;
            if let Some(local) = neighbourhoods.get(&v) {
                let face_zone = tol::zone_tol3d(k, b.face(f)?.tolerance);
                for &(anchor, zone) in &local.anchors {
                    let limit = tol::xsect_tol_3d_from_zones(k, zone, face_zone);
                    if bbox.is_some_and(|bounds| !bounds.contains_point(anchor, limit)) {
                        continue;
                    }
                    match face_contact(k, b, f, surface, anchor, limit, false, &mut caches)? {
                        FaceContact::Contact(_) => {
                            adjacent = true;
                            break;
                        }
                        FaceContact::Inconclusive(_) => uncertain = true,
                        FaceContact::Clear => {}
                    }
                }
            }
            if adjacent {
                continue;
            }
            let contact = if uncertain {
                FaceContact::Inconclusive(None)
            } else {
                face_contact(k, b, f, surface, point, radius, true, &mut caches)?
            };
            let gap = match contact {
                FaceContact::Clear => continue,
                FaceContact::Contact(gap) => Some(gap),
                FaceContact::Inconclusive(_) => None,
            };
            report_vertex_exclusion(b, r, v, EntityRef::Face(f), gap)?;
            excluded.insert(v);
        }
    }
    for e in b.edge_list().to_vec() {
        k.check_cancelled("topology::brep::validation::vertex_exclusion")?;
        let data = b.edge(e)?;
        let Some(curve) = data.curve.as_ref() else {
            continue;
        };
        // a box that bounds the edge's curve and its zone; none proves nothing here
        let bbox = exclusion_probe(curve.certified_bounding_box(k, &data.interval))?
            .flatten()
            .map(|mut bbox| {
                bbox.expand_absolute(tol::zone_tol3d(k, data.tolerance));
                bbox
            });
        let candidates = match bbox {
            Some(bounds) => vertex_index.boxes_in_box(&bounds, 0.0),
            None => (0..vertices.len()).collect(),
        };
        let active: Vec<usize> = candidates
            .into_iter()
            .filter(|&idx| {
                let (Some(&v), Some(&(point, radius))) = (vertices.get(idx), vertex_balls.get(idx))
                else {
                    return false;
                };
                if excluded.contains(&v) {
                    return false;
                }
                !bbox.is_some_and(|bounds| box_distance(&bounds, point) >= radius)
            })
            .collect();
        if active.is_empty() {
            continue;
        }
        let first = edge::vertex(b, e)?;
        let last = edge::other_vertex(b, e, first)?;
        for idx in active {
            k.check_cancelled("topology::brep::validation::vertex_exclusion")?;
            let (Some(&v), Some(&(point, radius))) = (vertices.get(idx), vertex_balls.get(idx))
            else {
                continue;
            };
            if Some(v) == first || Some(v) == last || excluded.contains(&v) {
                continue;
            }
            let drop = exclusion_probe(curve.drop_point(
                k,
                &data.interval,
                point,
                None,
                b.tolerance(),
                None,
                SolverOperation::Minimize,
            ))?;
            let Some(drop) = drop.filter(|drop| drop.success && drop.distance.is_finite()) else {
                report_vertex_exclusion(b, r, v, EntityRef::Edge(e), None)?;
                excluded.insert(v);
                continue;
            };
            if drop.distance <= radius {
                if let std::collections::btree_map::Entry::Vacant(entry) = neighbourhoods.entry(v) {
                    let Some(local) = exclusion_probe(vertex_neighbourhood_edges(k, b, v))? else {
                        report_vertex_exclusion(b, r, v, EntityRef::Edge(e), None)?;
                        excluded.insert(v);
                        continue;
                    };
                    entry.insert(local);
                }
                if neighbourhoods
                    .get(&v)
                    .is_some_and(|local| local.edges.contains(&e))
                {
                    continue;
                }
                report_vertex_exclusion(b, r, v, EntityRef::Edge(e), Some(drop.distance))?;
                excluded.insert(v);
            } else if !curve_clears(k, curve, &data.interval, data.tolerance, point, radius)? {
                // the solve found no contact but boxes cannot prove there is none
                report_vertex_exclusion(b, r, v, EntityRef::Edge(e), None)?;
                excluded.insert(v);
            }
        }
    }
    Ok(())
}

fn check_edgeuse_geometry(k: &Kernel, b: &mut Brep, eu: EdgeuseId) -> Result<()> {
    if eu1::uv_trim_curve(b, eu)?.0.is_none() {
        return Ok(());
    }
    let lu = required(eu1::loopuse(b, eu)?)?;
    let fu = required(b.loopuse(lu)?.faceuse)?;
    let f = required(b.faceuse(fu)?.face)?;
    let vu = required(b.edgeuse(eu)?.vertexuse)?;
    let v = required(b.vertexuse(vu)?.vertex)?;
    let cw = required(b.edgeuse(eu)?.cw)?;
    let uv = eu3::normalized_evaluate(k, b, eu, 0.0, true, false, true)?.point;
    // The self UV evaluation above already had a trim. The neighbour evaluation below
    // makes none (`ok_to_make_uv_trim_curve = FALSE`, WR-446; upstream's makes one).
    // These evaluations can also fail even though the following distance tests only
    // issue warnings in the release reference.
    eu3::normalized_evaluate(k, b, eu, 0.0, false, false, true)?;
    eu3::normalized_evaluate(k, b, cw, 1.0, true, false, false)?;
    eu3::normalized_evaluate(k, b, cw, 1.0, false, false, true)?;
    let point =
        required(b.face(f)?.surface.as_ref())?.evaluate_point(k, Point2::new(uv.x, uv.y))?;
    let _distance = point.distance(b.vertex(v)?.point);
    Ok(())
}

fn fix_reversed(k: &Kernel, c: &mut Curve) -> Result<()> {
    fix_reversed_on(k, c, None)
}

/// Not upstream (WR-406, tangency-labs/solidcore#891; the SolidCraft fork's
/// `nl_EndTurnsBack`): whether the control polygon `p0, p1, p2` at one end of a
/// curve turns back on itself. Without `metric` this is `N_CrvIsNotReversed`'s test;
/// with the first fundamental form `[E, F, G]` of a surface at that end the legs are
/// a UV curve's `(x, y)` steps and their lengths and angle are the surface's. A leg of
/// length 0 there turns back from nothing.
fn end_turns_back(p0: Vec3, p1: Vec3, p2: Vec3, metric: Option<[f64; 3]>) -> bool {
    let d1 = p1 - p0;
    let d2 = p2 - p1;
    let Some([e, f, g]) = metric else {
        let (d1, _) = crate::nurbs::geom::normalize(d1).unwrap_or((Vec3::new(0.0, 0.0, 0.0), 0.0));
        let (d2, mag) =
            crate::nurbs::geom::normalize(d2).unwrap_or((Vec3::new(0.0, 0.0, 0.0), 0.0));
        return d1.dot(d2) < -0.95 && mag > crate::nurbs::math::MODEL_TOL;
    };
    let aa = e * d1.x * d1.x + 2.0 * f * d1.x * d1.y + g * d1.y * d1.y;
    let bb = e * d2.x * d2.x + 2.0 * f * d2.x * d2.y + g * d2.y * d2.y;
    let ab = e * d1.x * d2.x + f * (d1.x * d2.y + d1.y * d2.x) + g * d1.y * d2.y;
    if aa.is_nan() || aa <= 0.0 || bb.is_nan() || bb <= 0.0 {
        return false;
    }
    let mag = bb.sqrt();
    let dot = ab / (aa.sqrt() * mag);
    dot < -0.95 && mag > crate::nurbs::math::MODEL_TOL
}

/// The first fundamental form `[E, F, G]` of `surface` at `uv`, its derivatives taken
/// on the given sides (the fork's `sm_FirstFundamentalForm`); `None` where the
/// surface cannot be evaluated.
fn first_fundamental_form(
    k: &Kernel,
    surface: &Surface,
    uv: Point2,
    u_from_left: bool,
    v_from_left: bool,
) -> Result<Option<[f64; 3]>> {
    match surface.evaluate_1st_derivatives(k, uv, u_from_left, v_from_left) {
        Ok((_, du, dv)) => Ok(Some([du.dot(du), du.dot(dv), dv.dot(dv)])),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// `N_CrvIsNotReversed(Fixit=TRUE)`; with `surface` (WR-406, opt-in) a UV curve's turn
/// at each end is judged on the surface, from its first fundamental form there (the
/// fork's `PassesReverseDirectionCheckOn`): a trim whose end the surface cannot
/// evaluate is left unfixed, and a 3D curve takes the plain test.
fn fix_reversed_on(k: &Kernel, c: &mut Curve, surface: Option<&Surface>) -> Result<()> {
    let owner = c.owner();
    let edge_zone_tol_3d = c.owner_zone_tol_3d();
    let Some(base) = nurb_base(k, c, owner, edge_zone_tol_3d)? else {
        return Ok(());
    };
    let surface = surface.filter(|_| base.dim == 2);
    let points = base.get_or_create_gw_nurb()?.cpts_mut();
    let Some(turned) = turned_ends(k, points, surface)? else {
        return Ok(());
    };
    let n = points.len();
    // (the ends' points are disjoint: `turned_ends` needs at least 5)
    for ((a, m, z), turned) in [(0, 1, 2), (n - 1, n - 2, n - 3)].into_iter().zip(turned) {
        if !turned {
            continue;
        }
        let p0 = points
            .get(a)
            .copied()
            .ok_or_else(|| invalid("control point"))?
            .to_euclid();
        let p2 = points
            .get(z)
            .copied()
            .ok_or_else(|| invalid("control point"))?
            .to_euclid();
        let p = points.get_mut(m).ok_or_else(|| invalid("control point"))?;
        p.x = (p0.x + p2.x) / 2.0;
        p.y = (p0.y + p2.y) / 2.0;
        if p.z != crate::nurbs::math::NOZ {
            p.z = (p0.z + p2.z) / 2.0;
        }
        if p.w != crate::nurbs::math::NOW {
            p.w = 1.0;
        }
    }
    Ok(())
}

/// The curve base [`fix_reversed_on`] straightens, with its NURB made first where it has
/// none (a line's, or a conic's for its owner `owner` and the owner's zone tolerance
/// `edge_zone_tol_3d`); `None` for a curve kind it leaves as it is.
fn nurb_base<'c>(
    k: &Kernel,
    c: &'c mut Curve,
    owner: Option<crate::geom::object::ObjectRef>,
    edge_zone_tol_3d: Option<f64>,
) -> Result<Option<&'c mut crate::nurbs::b_spline_curve::p1::BSplineCurve>> {
    use crate::curve::curve::CurveKind;
    Ok(Some(match c.kind_mut() {
        CurveKind::BSpline(base) => base,
        CurveKind::Line(line) => {
            if line.base().gw_nurb().is_none() {
                line.make_nurb()?;
            }
            line.base_mut()
        }
        CurveKind::Ellipse(ellipse) => {
            if ellipse.base().gw_nurb().is_none() {
                ellipse.make_nurb_owned_with_edge_tol(k, owner, edge_zone_tol_3d)?;
            }
            ellipse.base_mut()
        }
        CurveKind::Hyperbola(h) => {
            if h.base().gw_nurb().is_none() {
                h.make_nurb(owner)?;
            }
            h.base_mut()
        }
        CurveKind::Parabola(p) => {
            if p.base().gw_nurb().is_none() {
                p.make_nurb(owner)?;
            }
            p.base_mut()
        }
        _ => return Ok(None),
    }))
}

/// Not upstream (#21105): whether [`fix_reversed_on`] would straighten an end of `c`,
/// judged without writing to it. A check reports a turned-back end instead of repairing
/// it: the curve's own NURB is read, and a curve without one is judged on a copy given
/// the NURB the repair would make (from `c`'s owner, which the copy does not keep).
fn ends_turned_back(k: &Kernel, c: &Curve, surface: Option<&Surface>) -> Result<bool> {
    use crate::curve::curve::CurveKind;
    let base = match c.kind() {
        CurveKind::BSpline(base) => base,
        CurveKind::Line(line) => line.base(),
        CurveKind::Ellipse(ellipse) => ellipse.base(),
        CurveKind::Hyperbola(h) => h.base(),
        CurveKind::Parabola(p) => p.base(),
        _ => return Ok(false),
    };
    if let Some(nurb) = base.gw_nurb() {
        let surface = surface.filter(|_| base.dim == 2);
        return Ok(turned_ends(k, nurb.cpts(), surface)?.is_some_and(|t| t.contains(&true)));
    }
    // `Line::make_nurb_owned` always builds a 2-control-point degree-1 NURB (2 < 5, so
    // `turned_ends` is always `None`), and only fails for extrusion/revolution owners.
    if matches!(c.kind(), CurveKind::Line(_))
        && !c.owner().is_some_and(|o| {
            o.type_code == crate::geom::assert_array::labels::SURF_OF_EXTRUSION_TYPE
                || o.type_code == crate::geom::assert_array::labels::SURF_OF_REVOLUTION_TYPE
        })
    {
        return Ok(false);
    }
    let mut copy = c.clone();
    let Some(base) = nurb_base(k, &mut copy, c.owner(), c.owner_zone_tol_3d())? else {
        return Ok(false);
    };
    // (the dimension as `fix_reversed_on` reads it: after the NURB is made)
    let surface = surface.filter(|_| base.dim == 2);
    let points = base.get_or_create_gw_nurb()?.cpts();
    Ok(turned_ends(k, points, surface)?.is_some_and(|t| t.contains(&true)))
}

/// Which ends (`[start, end]`) of the control polygon `points` turn back, as
/// [`fix_reversed_on`] judges them (on `surface` when given); `None` when it leaves the
/// curve as it is: fewer than 5 points, or a surface it cannot evaluate at an end.
fn turned_ends(
    k: &Kernel,
    points: &[crate::nurbs::math::CPoint],
    surface: Option<&Surface>,
) -> Result<Option<[bool; 2]>> {
    let n = points.len();
    if n < 5 {
        return Ok(None);
    }
    // each end's form, on the side its first leg runs into
    let mut metrics = [None, None];
    if let Some(surface) = surface {
        for (slot, (a, m)) in metrics.iter_mut().zip([(0, 1), (n - 1, n - 2)]) {
            let end = points
                .get(a)
                .copied()
                .ok_or_else(|| invalid("control point"))?;
            let next = points
                .get(m)
                .copied()
                .ok_or_else(|| invalid("control point"))?;
            let (end, next) = (end.to_euclid(), next.to_euclid());
            let uv = Point2::new(end.x, end.y);
            let Some(form) =
                first_fundamental_form(k, surface, uv, next.x >= end.x, next.y >= end.y)?
            else {
                return Ok(None);
            };
            *slot = Some(form);
        }
    }
    let mut turned = [false, false];
    for (((a, m, z), metric), slot) in [(0, 1, 2), (n - 1, n - 2, n - 3)]
        .into_iter()
        .zip(metrics)
        .zip(turned.iter_mut())
    {
        let p0 = points
            .get(a)
            .copied()
            .ok_or_else(|| invalid("control point"))?
            .to_euclid();
        let p1 = points
            .get(m)
            .copied()
            .ok_or_else(|| invalid("control point"))?
            .to_euclid();
        let p2 = points
            .get(z)
            .copied()
            .ok_or_else(|| invalid("control point"))?
            .to_euclid();
        *slot = end_turns_back(p0, p1, p2, metric);
    }
    Ok(Some(turned))
}

/// (not upstream) Whether [`fix_reversed_on`] would write to `c`: a curve with an end
/// to straighten, or one whose NURB it would make first. With
/// [`Kernel::memoize_curve_caches`] the check reads first and takes the curve mutably
/// only then, so a check that changes nothing leaves the body unwritten (and keeps the
/// curve's memo, which a mutable access starts afresh). Without it, always `true`: every
/// curve is taken mutably, as upstream does.
fn reversed_needs_fix(k: &Kernel, c: &Curve, surface: Option<&Surface>) -> Result<bool> {
    use crate::curve::curve::CurveKind;
    if !k.memoize_curve_caches {
        return Ok(true);
    }
    let base = match c.kind() {
        CurveKind::BSpline(base) => base,
        CurveKind::Line(line) => line.base(),
        CurveKind::Ellipse(ellipse) => ellipse.base(),
        CurveKind::Hyperbola(h) => h.base(),
        CurveKind::Parabola(p) => p.base(),
        _ => return Ok(false),
    };
    // without its NURB the fix makes it (or fails trying)
    let Some(nurb) = base.gw_nurb() else {
        return Ok(true);
    };
    let surface = surface.filter(|_| base.dim == 2);
    Ok(turned_ends(k, nurb.cpts(), surface)?.is_some_and(|t| t.contains(&true)))
}

fn check_edge_geometry(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    cache: &Lists,
    keys: &dyn Fn(EntityRef) -> crate::geom::object::ObjectRef,
    repair_ends: bool,
) -> Result<bool> {
    let primary = required(b.edge(e)?.edgeuses.first().copied())?;
    let eu = if b.edgeuse(primary)?.orientation == OrientType::Same {
        primary
    } else {
        required(cache.mate(b, primary, false)?)?
    };
    let pass = if repair_ends {
        EdgePass::Repair {
            body: b,
            fix_tolerances: false,
        }
    } else {
        EdgePass::Check {
            body: b,
            clean: crate::geom::check_memo::edge_clean(k, e),
        }
    };
    edge_geometry(k, pass, e, eu, keys(EntityRef::Edge(e)))
}

/// `SmEdge::ValidateGeometry(bFixTolerances)` (CO-PORTED by unit
/// `blend.fillet_removal`, which validates with `bFixTolerances = TRUE` through
/// `SmEdge::SetTrimCurve`): [`check_edge_geometry`] with the primary edge use's mate
/// found by `GetMate`.
///
/// # Errors
///
/// As [`check_edge_geometry`].
pub fn validate_geometry(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    fix_tolerances: bool,
    keys: &dyn Fn(EntityRef) -> crate::geom::object::ObjectRef,
) -> Result<()> {
    let primary = required(b.edge(e)?.edgeuses.first().copied())?;
    let eu = if b.edgeuse(primary)?.orientation == OrientType::Same {
        primary
    } else {
        required(eu1::mate(b, primary)?)?
    };
    edge_geometry(
        k,
        EdgePass::Repair {
            body: b,
            fix_tolerances,
        },
        e,
        eu,
        keys(EntityRef::Edge(e)),
    )
    .map(|_| ())
}

/// Only repair passes have mutable access. Parallel checks borrow the original body.
enum EdgePass<'a> {
    Check {
        body: &'a Brep,
        clean: bool,
    },
    Repair {
        body: &'a mut Brep,
        fix_tolerances: bool,
    },
}

impl EdgePass<'_> {
    fn body(&self) -> &Brep {
        match self {
            Self::Check { body, .. } => body,
            Self::Repair { body, .. } => body,
        }
    }
}

/// The body of `SmEdge::ValidateGeometry(bFixTolerances)` from the edge use `eu` the
/// curve runs with. With `fix_tolerances` a curve end farther from its vertex than the
/// tolerances allow, but closer than 100 vertex tolerances, grows the vertex tolerance
/// to twice the gap instead of failing, and a UV trim curve whose interval differs from
/// the edge's is reparameterized to it.
///
/// Not upstream (#21105): a curve end that turns back on itself (`N_CrvIsNotReversed`,
/// which upstream calls with `Fixit = TRUE`) is straightened only with `repair_ends`, as
/// upstream's `ValidateGeometry` and `ValidatePointers` do; a validity check (`repair_ends`
/// false) leaves the curve as it is and returns whether the edge curve or a UV trim has
/// such an end, for the check to report as a warning (upstream logs `SM_ERR_WARNING` and
/// returns success either way).
fn edge_geometry(
    k: &Kernel,
    mut pass: EdgePass<'_>,
    e: EdgeId,
    eu: EdgeuseId,
    expected_owner: crate::geom::object::ObjectRef,
) -> Result<bool> {
    let b = pass.body();
    let vu = required(b.edgeuse(eu)?.vertexuse)?;
    let start = required(b.vertexuse(vu)?.vertex)?;
    let end = required(edge::other_vertex(b, e, Some(start))?)?;
    let mut turned_back = false;
    match &mut pass {
        EdgePass::Check { body, clean: false } => {
            turned_back = ends_turned_back(k, required(body.edge(e)?.curve.as_ref())?, None)?;
        }
        EdgePass::Repair { body, .. } => {
            if reversed_needs_fix(k, required(body.edge(e)?.curve.as_ref())?, None)? {
                fix_reversed(k, required(body.edge_mut(e)?.curve.as_mut())?)?;
            }
        }
        EdgePass::Check { clean: true, .. } => {}
    }
    let b = pass.body();
    let curve = required(b.edge(e)?.curve.as_ref())?;
    // The owner naming scheme belongs to the caller; the type and edge-owner
    // identity resolved by that caller are kept by the curve itself.
    if curve.owner() != Some(expected_owner) {
        return Err(crate::SolidError::topology(
            super::OP,
            crate::error::topology::TopologyFailure::CurveNotOwnedByEdge,
        ));
    }
    // A clean neighbourhood still needs the caller's ownership check above.
    if matches!(pass, EdgePass::Check { clean: true, .. }) {
        return Ok(false);
    }
    let ivl = b.edge(e)?.interval;
    let p0 = curve.evaluate_point(k, ivl.min())?;
    let p1 = curve.evaluate_point(k, ivl.max())?;
    for (point, v) in [(p0, start), (p1, end)] {
        let b = pass.body();
        let dist = point.distance(b.vertex(v)?.point);
        let v_tol = b.vertex(v)?.tolerance;
        let tolerance = v_tol + b.edge(e)?.tolerance;
        if dist > tolerance {
            if let EdgePass::Repair {
                body,
                fix_tolerances: true,
            } = &mut pass
            {
                if dist < v_tol * 100.0 {
                    crate::topology::vertex::set_tolerance(
                        body,
                        v,
                        tol::zone_tol3d(k, dist * 2.0),
                        true,
                        true,
                    )?;
                    continue;
                }
            }
            return Err(crate::SolidError::topology(
                super::OP,
                crate::error::topology::TopologyFailure::EdgeEndOffVertex {
                    distance: dist,
                    tolerance,
                },
            ));
        }
    }
    // Interval and UV-distance mismatches only log warnings; they do not change
    // this function's status. Retain their actual evaluations and reversal edits.
    // Curve repairs never change the list of uses. Read one id at a time to
    // avoid copying the list or holding it borrowed during a repair.
    for i in 0..pass.body().edge(e)?.edgeuses.len() {
        let eu = required(pass.body().edge(e)?.edgeuses.get(i).copied())?;
        if let EdgePass::Repair {
            body: b,
            fix_tolerances: true,
        } = &mut pass
        {
            if let Some(trim) = b.edgeuse_mut(eu)?.uv_trim_curve.as_mut() {
                let uv_ivl = trim.natural_interval();
                // (statuses ignored upstream)
                if !tol::are_same(uv_ivl.min(), ivl.min()) {
                    crate::error::ignore_status(trim.edit_parameterization(k, &ivl))?;
                }
                if !tol::are_same(uv_ivl.max(), ivl.max()) {
                    crate::error::ignore_status(trim.edit_parameterization(k, &ivl))?;
                }
            }
        }
        let b = pass.body();
        if let Some(trim) = b.edgeuse(eu)?.uv_trim_curve.as_ref() {
            let f = required(eu1::face(b, eu)?)?;
            let s = required(b.face(f)?.surface.as_ref())?;
            let domain = trim.natural_interval();
            // not upstream: the gap below is only measured for the errors it can stop on;
            // a straight trim on a plane against a line edge is two lines, which raise none
            let straight = matches!(
                required(b.edge(e)?.curve.as_ref())?.kind(),
                CurveKind::Line(_)
            ) && matches!(s.kind(), SurfaceKind::Plane(_))
                && trim.degree()? == 1
                && trim.number_natural_knots(k)? == 4;
            if !straight {
                let on_surface = crate::curve::crv_on_surf::CrvOnSurf::new(
                    k,
                    trim.clone_for_evaluation()?,
                    s.clone_for_evaluation()?,
                    None,
                    0,
                )?;
                let on_surface = Curve::from(on_surface);
                if let Err(err) = required(b.edge(e)?.curve.as_ref())?.curve_max_distance_between(
                    k,
                    &ivl,
                    &on_surface,
                    domain.min(),
                    domain.max(),
                    51,
                    None,
                ) {
                    if err.is_unported_or_cancelled() {
                        return Err(err);
                    }
                }
            }
            // not upstream (WR-406, #891): the turn judged on the face's surface
            if matches!(pass, EdgePass::Check { .. }) {
                turned_back |= ends_turned_back(k, trim, Some(s))?;
            } else if reversed_needs_fix(k, trim, Some(s))? {
                let surface = s.clone_for_evaluation()?;
                if let EdgePass::Repair { body, .. } = &mut pass {
                    fix_reversed_on(
                        k,
                        required(body.edgeuse_mut(eu)?.uv_trim_curve.as_mut())?,
                        Some(&surface),
                    )?;
                }
            }
        }
    }
    Ok(turned_back)
}

#[cfg(test)]
mod issue_891_tests {
    use super::*;
    use crate::curve::curve::{Curve, CurveKind};
    use crate::math::det;
    use crate::nurbs::b_spline_curve::p1::{
        BSplineCurve, BSplineCurveForm, CanonicalData, KnotType,
    };
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::surface::surface::Surface;

    /// A half circle of radius 1 about (30, 2) on a plane spanning 60 x 4 over
    /// [0,1]^2, starting at 35 degrees, as the exact rational trim: its polygon is
    /// square on the plane but folds back by about 170 degrees in (u, v).
    fn trim() -> Curve {
        let (cx, cy, r) = (30.0_f64, 2.0_f64, 1.0_f64);
        let point = |deg: f64, scale: f64| {
            let t = deg.to_radians();
            Vec3::new(
                (cx + scale * r * det::cos(t)) / 60.0,
                (cy + scale * r * det::sin(t)) / 4.0,
                0.0,
            )
        };
        let s = 2.0_f64.sqrt();
        let control = [
            point(35.0, 1.0),
            point(80.0, s),
            point(125.0, 1.0),
            point(170.0, s),
            point(215.0, 1.0),
        ];
        let w = 0.5_f64.sqrt();
        let curve = BSplineCurve::create_canonical(&CanonicalData {
            dim: 2,
            degree: 2,
            control_points: &control,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[3, 2, 3],
            knots: &[0.0, 0.5, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&[1.0, w, 1.0, w, 1.0]),
            trim: None,
        })
        .unwrap();
        Curve::from(curve)
    }

    fn middle_control_point(c: &mut Curve) -> Vec3 {
        let CurveKind::BSpline(base) = c.kind_mut() else {
            panic!("a B-spline trim");
        };
        base.get_or_create_gw_nurb().unwrap().cpts_mut()[1].to_euclid()
    }

    /// The plain check takes the exact trim for a reversal and moves its second
    /// control point onto the chord; judged on the surface it is left as it is.
    #[test]
    fn issue_891_exact_trim_is_not_straightened() {
        let k = Kernel::default();
        let plane = Surface::from(
            BSplineSurface::create_bilinear_surface(
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(60.0, 0.0, 0.0),
                Vec3::new(0.0, 4.0, 0.0),
                Vec3::new(60.0, 4.0, 0.0),
            )
            .unwrap(),
        );

        let mut plain = trim();
        let before = middle_control_point(&mut plain);
        fix_reversed(&k, &mut plain).unwrap();
        assert_ne!(middle_control_point(&mut plain), before);

        let mut on_surface = trim();
        fix_reversed_on(&k, &mut on_surface, Some(&plane)).unwrap();
        assert_eq!(middle_control_point(&mut on_surface), before);
    }

    /// The reversal test reads before it writes: it says a fix is needed exactly where the
    /// fix moves a point (the plain test of the exact trim), not where the fix leaves the
    /// curve as it is (on its surface); with the memos off every curve is taken mutably.
    #[test]
    fn the_reversal_test_reads_before_it_writes() {
        let k = Kernel {
            memoize_curve_caches: true,
            ..Kernel::default()
        };
        let plane = Surface::from(
            BSplineSurface::create_bilinear_surface(
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(60.0, 0.0, 0.0),
                Vec3::new(0.0, 4.0, 0.0),
                Vec3::new(60.0, 4.0, 0.0),
            )
            .unwrap(),
        );
        assert!(reversed_needs_fix(&k, &trim(), None).unwrap());
        assert!(!reversed_needs_fix(&k, &trim(), Some(&plane)).unwrap());
        let off = Kernel {
            memoize_curve_caches: false,
            ..Kernel::default()
        };
        assert!(reversed_needs_fix(&off, &trim(), Some(&plane)).unwrap());
    }

    /// A curve end off its vertex by more than the vertex's and the edge's tolerance fails
    /// as `EdgeEndOffVertex` with that gap and that tolerance, and `fix_tolerances` does
    /// not grow a vertex 100 tolerances or more away (review of #21132).
    #[test]
    fn an_edge_end_off_its_vertex_reports_the_gap_and_the_tolerance() {
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_box(&mut k, Vec3::ZERO, 2.0, 3.0, 4.0)
            .unwrap();
        let e = b.edge_list()[0];
        let owner = b.owner_identity(EntityRef::Edge(e));
        let keys = move |_: EntityRef| owner;
        validate_geometry(&k, &mut b, e, false, &keys).unwrap();
        let v = b.edge(e).unwrap().vertices[0];
        let tolerance = b.vertex(v).unwrap().tolerance + b.edge(e).unwrap().tolerance;
        let gap = 0.25;
        let moved = b.vertex(v).unwrap().point + Vec3::new(0.0, 0.0, gap);
        b.vertex_mut(v).unwrap().point = moved;
        for fix in [false, true] {
            let e = validate_geometry(&k, &mut b, e, fix, &keys).unwrap_err();
            let Some(&crate::error::topology::TopologyFailure::EdgeEndOffVertex {
                distance,
                tolerance: exceeded,
            }) = e.topology_failure()
            else {
                panic!("{e:?}");
            };
            assert!((distance - gap).abs() < 1e-9, "{distance}");
            assert_eq!(exceeded, tolerance);
            assert!(distance > exceeded);
            assert_eq!(e.kind(), crate::error::ErrorKind::NotWithinTolerance);
            assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR));
        }
    }

    #[test]
    fn vertex_ball_cannot_reach_a_separate_wire_edge() {
        use crate::curve::line::Line;
        use crate::geom::extent1d::Extent1d;
        use crate::topology::brep::p5::create_wire_edge_from_curve;
        use Curve;

        let mut k = Kernel::default();
        let mut body = Brep::new_with_infinite_region().unwrap();
        let interval = Extent1d::from_min_max(0.0, 1.0);
        for y in [0.0, 1.0] {
            let line = Line::create_line_segment(
                3,
                Vec3::new(0.0, y, 0.0),
                Vec3::new(2.0, y, 0.0),
                Some(&interval),
            )
            .unwrap();
            create_wire_edge_from_curve(&mut k, &mut body, Curve::from(line), interval).unwrap();
        }
        let vertex = body.vertex_list()[0];
        let mut reports = Reports {
            array: None,
            failed: false,
        };
        // a body tolerance whose limit is 1000 / 1500, so both radii are between 1 x and 2 x it
        body.set_tolerance(1.0 / 1500.0);
        body.vertex_mut(vertex).unwrap().tolerance = 0.9;
        check_vertex_exclusion(&k, &mut body, &mut reports).unwrap();
        assert!(!reports.failed);
        body.vertex_mut(vertex).unwrap().tolerance = 1.1;
        check_vertex_exclusion(&k, &mut body, &mut reports).unwrap();
        assert!(reports.failed);
    }

    #[test]
    fn distinct_boundary_ids_in_the_edge_zones_are_local_neighbours() {
        use crate::curve::line::Line;
        use crate::geom::extent1d::Extent1d;
        use crate::topology::brep::p5::create_wire_edge_from_curve;
        use Curve;

        for gap in [0.0, 1.5e-5] {
            let mut k = Kernel::default();
            let mut body = Brep::new_with_infinite_region().unwrap();
            let interval = Extent1d::from_min_max(0.0, 1.0);
            let mut edges = Vec::new();
            for y in [0.0, gap] {
                let curve = Line::create_line_segment(
                    3,
                    Vec3::new(0.0, y, 0.0),
                    Vec3::new(2.0, y, 0.0),
                    Some(&interval),
                )
                .unwrap();
                edges.push(
                    create_wire_edge_from_curve(&mut k, &mut body, Curve::from(curve), interval)
                        .unwrap(),
                );
            }
            let v = edge::start_vertex(&body, edges[0]).unwrap().unwrap();
            let other = edge::start_vertex(&body, edges[1]).unwrap().unwrap();
            assert_ne!(v, other, "separate boundary records");
            body.vertex_mut(v).unwrap().tolerance = 4e-5;
            let local = vertex_neighbourhood_edges(&k, &body, v).unwrap();
            assert!(local.edges.contains(&edges[1]), "gap {gap}");
            let mut reports = Reports {
                array: None,
                failed: false,
            };
            check_vertex_exclusion(&k, &mut body, &mut reports).unwrap();
            assert!(!reports.failed, "gap {gap}");
        }
    }

    #[test]
    fn widening_a_vertex_does_not_expand_its_neighbourhood_to_the_opposite_face() {
        let mut k = Kernel::default();
        let mut body =
            crate::primitive::api_primitives::create_box(&mut k, Vec3::ZERO, 1.0, 2.0, 3.0)
                .unwrap();
        let v = body.vertex_list()[0];
        let before = vertex_neighbourhood_edges(&k, &body, v).unwrap();
        body.vertex_mut(v).unwrap().tolerance = 2.0;
        let after = vertex_neighbourhood_edges(&k, &body, v).unwrap();
        assert_eq!(before.edges, after.edges);
        assert_eq!(after.edges.len(), 3, "only the three incident box edges");
        let mut reports = Reports {
            array: None,
            failed: false,
        };
        check_vertex_exclusion(&k, &mut body, &mut reports).unwrap();
        assert!(reports.failed);
    }

    #[test]
    fn inconclusive_exclusion_queries_preserve_operational_errors() {
        let failed: Result<()> = Err(crate::SolidError::invalid_input(
            "vertex exclusion test",
            "the geometric query cannot evaluate its curve",
        ));
        assert_eq!(exclusion_probe(failed).unwrap(), None);
        assert_eq!(exclusion_probe(Ok(7)).unwrap(), Some(7));
        let cancelled: Result<()> = Err(crate::SolidError::cancelled("vertex exclusion test"));
        assert!(exclusion_probe(cancelled).unwrap_err().is_cancelled());
        let unported: Result<()> = Err(crate::SolidError::unported(
            "vertex exclusion test",
            "topology.brep.validation",
        ));
        assert!(exclusion_probe(unported)
            .unwrap_err()
            .is_unported_or_cancelled());
    }

    /// (#35649 review) A clearance an operation asks for passes a defect of the kernel on; it was the
    /// same as a face not proved clear. The vertex check still reports it as a clearance it could not
    /// establish.
    #[test]
    fn a_defect_in_a_clearance_query_is_no_answer() {
        let why = "a face lost its loop";
        let defect = crate::error::offset::OffsetFailure::Defect { why };
        let defect = crate::error::Failure::new("offset", defect).into_error();
        let refused = crate::SolidError::invalid_input("vertex exclusion test", "no curve");
        assert!(defect.is_defect() && !refused.is_defect());
        assert_eq!(
            clearance_probe::<()>(Err(defect.clone())),
            Err(defect.clone())
        );
        assert_eq!(exclusion_probe::<()>(Err(defect.clone())), Ok(None));
        assert_eq!(clearance_probe::<()>(Err(refused.clone())), Ok(None));
        let asked = FaceContact::inconclusive::<()>(&Err(defect.clone())).or_defect();
        assert_eq!(asked.err(), Some(defect));
        let asked = FaceContact::inconclusive::<()>(&Err(refused)).or_defect();
        assert!(matches!(asked, Ok(FaceContact::Inconclusive(None))));
    }

    #[test]
    fn unevaluable_separate_curve_reports_each_uncertain_vertex_and_continues() {
        use crate::curve::line::Line;
        use crate::geom::extent1d::Extent1d;
        use crate::topology::brep::p5::create_wire_edge_from_curve;

        let mut k = Kernel::default();
        let mut body = Brep::new_with_infinite_region().unwrap();
        let interval = Extent1d::from_min_max(0.0, 1.0);
        let mut edges = Vec::new();
        for y in [0.0, 1.0, 2.0] {
            let line = Line::create_line_segment(
                3,
                Vec3::new(0.0, y, 0.0),
                Vec3::new(2.0, y, 0.0),
                Some(&interval),
            )
            .unwrap();
            edges.push(
                create_wire_edge_from_curve(&mut k, &mut body, Curve::from(line), interval)
                    .unwrap(),
            );
        }
        // A missing NURB gives a deterministic geometric query error. It must
        // yield an inconclusive-clearance finding, rather than abort the walk or
        // silently count the edge as clear of the other two wires' vertices.
        body.edge_mut(edges[0]).unwrap().curve = Some(Curve::from(BSplineCurve::new(3)));
        assert!(body
            .edge(edges[0])
            .unwrap()
            .curve
            .as_ref()
            .unwrap()
            .drop_point(
                &k,
                &interval,
                Vec3::new(0.0, 1.0, 0.0),
                None,
                body.tolerance(),
                None,
                SolverOperation::Minimize,
            )
            .is_err());
        // Only vertices at or past the ratio limit are decided by exclusion; give all a wide
        // ball that still clears the wires one unit apart.
        // The body tolerance makes the limit 0.4, so 0.5 is between 1 x and 2 x it.
        body.set_tolerance(4e-4);
        for v in body.vertex_list().to_vec() {
            body.vertex_mut(v).unwrap().tolerance = 0.5;
        }
        let expected: Vec<_> = body.vertex_list().iter().copied().skip(2).collect();
        let mut array = AssertArray::new();
        let mut reports = Reports {
            array: Some(&mut array),
            failed: false,
        };
        check_vertex_exclusion(&k, &mut body, &mut reports).unwrap();
        assert!(reports.failed);
        for vertex in expected {
            let owner = super::super::object_info(&body, EntityRef::Vertex(vertex).into())
                .unwrap()
                .0;
            assert!(
                array.reports().iter().any(|report| {
                    report.owner == Some(owner)
                        && report.test_index == 82
                        && report.message.as_deref()
                            == Some("Cannot establish vertex clearance from a non-adjacent edge")
                }),
                "missing inconclusive finding for {vertex:?}"
            );
        }
    }

    #[test]
    fn incident_curve_end_touching_a_separate_face_interior_is_local() {
        use crate::curve::line::Line;
        use crate::geom::extent1d::Extent1d;
        use crate::topology::brep::p5::create_wire_edge_from_curve;

        let mut k = Kernel::default();
        let mut body =
            crate::primitive::api_primitives::create_box(&mut k, Vec3::ZERO, 1.0, 2.0, 3.0)
                .unwrap();
        let interval = Extent1d::from_min_max(0.0, 1.0);
        // Like a cone pole touching its cap, this curve endpoint meets the
        // interior of a face with separate topology, away from its boundary.
        let line = Line::create_line_segment(
            3,
            Vec3::new(0.0, 1.0, 1.5),
            Vec3::new(-1.0, 1.0, 1.5),
            Some(&interval),
        )
        .unwrap();
        let wire =
            create_wire_edge_from_curve(&mut k, &mut body, Curve::from(line), interval).unwrap();
        let vertex = edge::start_vertex(&body, wire).unwrap().unwrap();
        let mut reports = Reports {
            array: None,
            failed: false,
        };
        check_vertex_exclusion(&k, &mut body, &mut reports).unwrap();
        assert!(!reports.failed, "the fixed curve endpoint meets the face");

        // Widening the vertex cannot make the opposite x=1 face adjacent:
        // the incident curve endpoint stays at x=0 with its original edge zone.
        body.vertex_mut(vertex).unwrap().tolerance = 2.0;
        check_vertex_exclusion(&k, &mut body, &mut reports).unwrap();
        assert!(reports.failed, "the ball reaches a separate opposite face");
    }

    fn key(e: EntityRef) -> crate::geom::object::ObjectRef {
        let (type_code, kind, i) = match e {
            EntityRef::Brep(x) => (16011, 0, x.index()),
            EntityRef::Region(x) => (16012, 1, x.index()),
            EntityRef::Shell(x) => (16013, 2, x.index()),
            EntityRef::Faceuse(x) => (16022, 3, x.index()),
            EntityRef::Face(x) => (16002, 4, x.index()),
            EntityRef::Loopuse(x) => (16004, 5, x.index()),
            EntityRef::Loop(x) => (16003, 6, x.index()),
            EntityRef::Edgeuse(x) => (16005, 7, x.index()),
            EntityRef::Edge(x) => (16016, 8, x.index()),
            EntityRef::Vertexuse(x) => (16006, 9, x.index()),
            EntityRef::Vertex(x) => (16021, 10, x.index()),
        };
        crate::geom::object::ObjectRef {
            type_code,
            key: crate::geom::attribute::ObjectKey(1 + (kind << 32) + u64::from(i)),
        }
    }

    /// A one-face B-rep on the 60 x 4 plane over [0,1]^2 bounded by the exact
    /// half circle trim of [`trim`] and the chord closing it, made through
    /// `MakeFaceWithCurves` from its UV curves.
    fn half_disc(k: &mut Kernel) -> Brep {
        half_disc_impl(k, true)
    }

    /// [`half_disc`] as `MakeFaceWithCurves` leaves it: every edge use untrimmed.
    fn half_disc_without_trims(k: &mut Kernel) -> Brep {
        half_disc_impl(k, false)
    }

    fn half_disc_impl(k: &mut Kernel, arc_trims: bool) -> Brep {
        use crate::geom::attribute::AttributeStore;
        use crate::topology::brep::p7::{make_face_with_curves, FaceCurvesInput};
        use crate::topology::edge as ed;
        use crate::topology::Region;
        let plane = Surface::from(
            BSplineSurface::create_bilinear_surface(
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(60.0, 0.0, 0.0),
                Vec3::new(0.0, 4.0, 0.0),
                Vec3::new(60.0, 4.0, 0.0),
            )
            .unwrap(),
        );
        let arc = trim();
        let ends = arc.ends(k).unwrap();
        let chord = Curve::from(
            BSplineCurve::create_canonical(&CanonicalData {
                dim: 2,
                degree: 1,
                control_points: &[ends.end, ends.start],
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &[2, 2],
                knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: None,
                trim: None,
            })
            .unwrap(),
        );
        let mut b = Brep::new();
        let region = b
            .add_region_record(Region {
                in_brep: true,
                ..Region::default()
            })
            .unwrap();
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attributes = AttributeStore::default();
        let mut env = ed::NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: None,
            key_of: &key,
        };
        let face_key = |f: FaceId| key(EntityRef::Face(f));
        b.set_infinite_region(Some(region));
        let made = make_face_with_curves(
            k,
            &mut b,
            None,
            FaceCurvesInput {
                loops: vec![2],
                uv_curves: Some(vec![arc.clone(), chord]),
                orientations: vec![OrientType::Same, OrientType::Same],
                ..Default::default()
            },
            plane,
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
            OrientType::Same,
            None,
            &face_key,
            &mut env,
        )
        .unwrap();
        assert!(made.face.is_some());
        if arc_trims {
            // MakeFaceWithCurves leaves the trims unset: give the arc's face edge uses
            // the exact trim (the edge whose middle is 1 from the circle's centre)
            for e in b.edge_list().to_vec() {
                let ivl = b.edge(e).unwrap().interval;
                let mid = b.edge(e).unwrap().curve.as_ref().unwrap();
                let mid = mid
                    .evaluate_point(k, 0.5 * (ivl.min() + ivl.max()))
                    .unwrap();
                if (mid.distance(Vec3::new(30.0, 2.0, 0.0)) - 1.0).abs() > 1e-9 {
                    continue;
                }
                for eu in b.edge(e).unwrap().edgeuses.clone() {
                    if eu1::face(&b, eu).unwrap().is_some() {
                        b.edgeuse_mut(eu).unwrap().uv_trim_curve = Some(arc.clone());
                    }
                }
            }
        }
        b
    }

    /// The middle control points of the B-rep's rational UV trims.
    fn rational_trim_middles(b: &mut Brep) -> Vec<Vec3> {
        let mut out = Vec::new();
        for e in b.edge_list().to_vec() {
            for eu in b.edge(e).unwrap().edgeuses.clone() {
                if let Some(t) = b.edgeuse_mut(eu).unwrap().uv_trim_curve.as_mut() {
                    let CurveKind::BSpline(base) = t.kind_mut() else {
                        continue;
                    };
                    let nurb = base.get_or_create_gw_nurb().unwrap();
                    if nurb.cpts().len() == 5 {
                        out.push(nurb.cpts()[1].to_euclid());
                    }
                }
            }
        }
        out
    }

    /// `ValidatePointers` on [`half_disc`]: its status and the arc trims' middle
    /// control points before and after.
    fn validate_half_disc() -> (PointerCheck, Vec<Vec3>, Vec<Vec3>) {
        let mut k = Kernel::default();
        let mut b = half_disc(&mut k);
        let before = rational_trim_middles(&mut b);
        let mut reports = AssertArray::new();
        let status = validate_pointers(&k, &mut b, Some(&mut reports), 2, true, &key).unwrap();
        assert!(reports.is_empty(), "{:?}", reports.reports());
        (status, before, rational_trim_middles(&mut b))
    }

    /// WR-406 (tangency-labs/solidcore#891) through the Kernel: `ValidatePointers`
    /// judges the exact half circle trim's end turns on the face's 60 x 4 plane and
    /// leaves it exact, where upstream judges them in raw (u, v), takes the trim for a
    /// reversal and moves its second control point onto the chord.
    #[test]
    fn issue_891_kernel_fix_keeps_the_exact_trim() {
        let (status, before, after) = validate_half_disc();
        assert_eq!(status, PointerCheck::Passed);
        assert_eq!(before.len(), 2);
        assert_eq!(after, before);
        assert_eq!(after[0], middle_control_point(&mut trim()));
    }

    /// A curve-on-surface edge has no certified box: its approximation's gap from the curve is
    /// measured at sample points (and forced passes keep spans out of tolerance), so its box
    /// bounds nothing, and even a ball far from it counts as reaching.
    #[test]
    fn a_curve_on_surface_has_no_certified_box_and_counts_as_reaching() {
        use crate::curve::crv_on_surf::CrvOnSurf;
        use crate::nurbs::nurbs_crv::allocate_nurb_curve;
        use crate::primitive::api_primitives::create_cylinder_surface;

        let k = Kernel::default();
        let mut uv = allocate_nurb_curve(1, 1, 3).unwrap();
        for (p, (x, y)) in uv.cpts_mut().iter_mut().zip([(10.0, 0.2), (190.0, 0.8)]) {
            p.x = x;
            p.y = y;
            p.z = f64::MAX;
            p.w = -f64::MAX;
        }
        uv.knots_mut().copy_from_slice(&[0.0, 0.0, 1.0, 1.0]);
        let uv = Curve::from(BSplineCurve::from_nurb(uv, 1, false));
        let cylinder = create_cylinder_surface(&k, Vec3::ZERO, 1.0, 1.0).unwrap();
        let on = CrvOnSurf::new(&k, uv, Surface::from(cylinder), None, 3).unwrap();
        let curve = Curve::from(on);
        let interval = curve.natural_interval();
        assert_eq!(curve.certified_bounding_box(&k, &interval).unwrap(), None);
        let far = Vec3::new(100.0, 100.0, 100.0);
        assert!(!curve_clears(&k, &curve, &interval, 1e-5, far, 0.1).unwrap());
    }

    /// A curve whose only box is the base class's sampled one (here an iso curve) proves no
    /// clearance, so even a ball far from it counts as reaching.
    #[test]
    fn a_curve_with_only_a_sampled_box_counts_as_reaching() {
        use crate::curve::iso_curve::IsoCurve;
        use crate::nurbs::b_spline_surface::p1::SurfParamType;

        let k = Kernel::default();
        let patch = BSplineSurface::create_bilinear_surface(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(1.0, 1.0, 1.0),
        )
        .unwrap();
        let curve = Curve::from(IsoCurve::new(patch, SurfParamType::U, 0.5, false, true));
        let interval = curve.natural_interval();
        assert_eq!(curve.certified_bounding_box(&k, &interval).unwrap(), None);
        let far = Vec3::new(100.0, 100.0, 100.0);
        assert!(!curve_clears(&k, &curve, &interval, 1e-5, far, 0.1).unwrap());
    }

    /// The wall of a cylinder of radius 2 from z = 0 to 3, and its top rim with its interval.
    fn cylinder_wall_and_top_rim(k: &mut Kernel) -> (Surface, Extent2d, Curve, Extent1d) {
        let b = crate::primitive::api_primitives::create_cylinder(k, Vec3::ZERO, 2.0, 3.0).unwrap();
        let wall = b
            .face_list()
            .iter()
            .map(|&f| b.face(f).unwrap())
            .find(|face| !matches!(face.surface.as_ref().unwrap().kind(), SurfaceKind::Plane(_)))
            .unwrap();
        let surface = wall
            .surface
            .as_ref()
            .unwrap()
            .clone_for_evaluation()
            .unwrap();
        let rim = b
            .edge_list()
            .iter()
            .map(|&e| b.edge(e).unwrap())
            .find(|edge| {
                let curve = edge.curve.as_ref().unwrap();
                matches!(curve.kind(), CurveKind::Ellipse(_))
                    && curve.evaluate_point(k, edge.interval.min()).unwrap().z == 3.0
            })
            .unwrap();
        (
            surface,
            wall.uv_domain,
            rim.curve.clone().unwrap(),
            rim.interval,
        )
    }

    /// A point on a cylinder's axis lies inside the box of the wall's control net, 2 from the
    /// wall: the proof by boxes reaches the answer by splitting the wall, clear for a ball of
    /// radius 1, not clear for one of 2.1 (which does reach it).
    #[test]
    fn a_ball_on_the_axis_of_a_round_wall_is_proved_clear_of_the_wall() {
        let mut k = Kernel::default();
        let (wall, domain, _, _) = cylinder_wall_and_top_rim(&mut k);
        let on_axis = Vec3::new(0.0, 0.0, 1.5);
        let whole = wall
            .calculate_bounding_box(&k, &domain, [true, false, false], true)
            .unwrap()
            .normal_box
            .unwrap();
        assert_eq!(box_distance(&whole, on_axis), 0.0);
        assert!(surface_clears(&k, &wall, &domain, 1e-5, on_axis, 1.0).unwrap());
        assert!(!surface_clears(&k, &wall, &domain, 1e-5, on_axis, 2.1).unwrap());
    }

    /// The same for a circle: its centre is a corner of the box of each quarter's control
    /// points, 2 from the circle. A ball there of radius 1.9 is clear of the rim, one of 2.1 is
    /// not.
    #[test]
    fn a_ball_at_the_centre_of_a_rim_is_proved_clear_of_the_rim() {
        let mut k = Kernel::default();
        let (_, _, rim, interval) = cylinder_wall_and_top_rim(&mut k);
        let centre = Vec3::new(0.0, 0.0, 3.0);
        let whole = rim.certified_bounding_box(&k, &interval).unwrap().unwrap();
        assert_eq!(box_distance(&whole, centre), 0.0);
        assert!(curve_clears(&k, &rim, &interval, 1e-5, centre, 1.9).unwrap());
        assert!(!curve_clears(&k, &rim, &interval, 1e-5, centre, 2.1).unwrap());
    }

    /// A surface kind with no certified box of a cell (here an offset surface, which is not its
    /// base's control net) is proved clear by its own box or not at all.
    #[test]
    fn a_surface_without_a_cell_box_is_clear_only_by_its_whole_box() {
        let mut k = Kernel::default();
        let (wall, domain, _, _) = cylinder_wall_and_top_rim(&mut k);
        let offset =
            crate::surface::surface::p1::base_create_offset_surface(&k, &wall, 0.5).unwrap();
        assert_eq!(offset.certified_bounding_box(&k, &domain).unwrap(), None);
        let on_axis = Vec3::new(0.0, 0.0, 1.5);
        assert!(!surface_clears(&k, &offset, &domain, 1e-5, on_axis, 1.0).unwrap());
        let far = Vec3::new(100.0, 100.0, 100.0);
        assert!(surface_clears(&k, &offset, &domain, 1e-5, far, 1.0).unwrap());
    }

    /// A round wall of radius 2 and length 100 about the z axis, and a ball whose centre lies
    /// 0.01 outside it halfway along: one of radius 0.009 is clear of the wall by 0.001, one of
    /// 0.011 reaches it. In place the wall's own box proves the first (the centre lies past the
    /// box's side). Turned 37 degrees about x and moved, the wall and the ball are the same, so
    /// the proof must give the same answers. Turned, the boxes of cells long along the tube are
    /// wide until their length is cut; halving each cell across its circumference as well (four
    /// cells for every one) ran out of boxes, and the clear ball counted as reaching.
    #[test]
    fn a_ball_clear_of_a_long_round_wall_stays_clear_when_both_are_turned_and_moved() {
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_cylinder(&mut k, Vec3::ZERO, 2.0, 100.0)
            .unwrap();
        let face = b
            .face_list()
            .iter()
            .map(|&f| b.face(f).unwrap())
            .find(|face| !matches!(face.surface.as_ref().unwrap().kind(), SurfaceKind::Plane(_)))
            .unwrap();
        let domain = face.uv_domain;
        let wall = face
            .surface
            .as_ref()
            .unwrap()
            .clone_for_evaluation()
            .unwrap();
        let centre = Vec3::new(0.0, 2.01, 50.0);
        let turn = 37.0_f64.to_radians();
        let place = crate::geom::axis2_placement::Axis2Placement::new(
            Vec3::new(12.3, -45.6, 78.9),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, det::cos(turn), det::sin(turn)),
        );
        let mut moved = wall.clone();
        moved.transform(&k, &place, None).unwrap();
        // The motion is rigid and moves the wall with the centre: each wall point goes where
        // the placement takes it.
        let (lo, hi) = (domain.min(), domain.max());
        for uv in [
            Point2::new(lo.x, lo.y),
            Point2::new(0.5 * (lo.x + hi.x), 0.5 * (lo.y + hi.y)),
            Point2::new(hi.x, hi.y),
        ] {
            let there = place.transform_point(wall.evaluate_point(&k, uv).unwrap());
            assert!(moved.evaluate_point(&k, uv).unwrap().distance(there) < 1e-12);
        }
        let moved_centre = place.transform_point(centre);
        assert!(surface_clears(&k, &wall, &domain, 1e-5, centre, 0.009).unwrap());
        assert!(!surface_clears(&k, &wall, &domain, 1e-5, centre, 0.011).unwrap());
        assert!(
            surface_clears(&k, &moved, &domain, 1e-5, moved_centre, 0.009).unwrap(),
            "the turned wall is 0.01 from the ball's centre, 0.001 past its radius"
        );
        assert!(!surface_clears(&k, &moved, &domain, 1e-5, moved_centre, 0.011).unwrap());
    }

    /// A flat strip wound `turns` times round the z axis, from radius 3.5 to 4.5, rising `pitch`
    /// a turn: a cubic B-spline along the turns (16 control points a turn, on the helix through
    /// them, z rising by the same step each) and linear across. Its domain is the unit square,
    /// u across and v along. Where the turns are clear of its clamped ends, the strip passes
    /// angle 0 at the heights of its control points there, `pitch` apart.
    fn helical_strip(turns: usize, pitch: f64) -> (Surface, Extent2d) {
        use crate::nurbs::math::{CPoint, NOW};
        let per_turn = 16_usize;
        let count = turns * per_turn + 1;
        let row = |radius: f64| -> Vec<CPoint> {
            (0..count)
                .map(|j| {
                    let a = std::f64::consts::TAU * j as f64 / per_turn as f64;
                    let z = pitch * j as f64 / per_turn as f64;
                    CPoint::new(radius * det::cos(a), radius * det::sin(a), z, NOW)
                })
                .collect()
        };
        let mut v = vec![0.0; 4];
        let spans = count - 3;
        v.extend((1..spans).map(|i| i as f64 / spans as f64));
        v.extend([1.0; 4]);
        let nurb = crate::nurbs::srf_basic::Surface::new(
            vec![row(3.5), row(4.5)],
            1,
            3,
            vec![0.0, 0.0, 1.0, 1.0],
            v,
        )
        .unwrap();
        (
            Surface::from(BSplineSurface::from_nurb(nurb, false)),
            Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        )
    }

    /// The helical strip of [`helical_strip`], 32 turns 0.01 apart and 1 wide, and a ball
    /// centred at radius 4 halfway between its two middle turns: the strip passes 0.005 below
    /// and above it (flat to within its rise, 0.01 a turn of 22). A ball of radius 0.004 is
    /// clear, one of 0.006 reaches. A cell of many turns is far longer along them (some 25 a
    /// turn) than across (1); cut in four, half its cuts go across, and the cells near the ball
    /// double at each level until the boxes run out.
    #[test]
    fn a_ball_between_the_turns_of_a_helical_strip_is_proved_clear_of_it() {
        let k = Kernel::default();
        let pitch = 0.01;
        let (strip, domain) = helical_strip(32, pitch);
        let centre = Vec3::new(4.0, 0.0, 16.5 * pitch);
        assert!(surface_clears(&k, &strip, &domain, 1e-5, centre, 0.004).unwrap());
        assert!(!surface_clears(&k, &strip, &domain, 1e-5, centre, 0.006).unwrap());
    }

    /// WR-446 (`WR-446`):
    /// the public `validate_pointers` must not make UV trim curves. [`half_disc`]
    /// starts with only the arc's exact trim, so upstream's check evaluates the
    /// clockwise chord edge use in UV space and creates its trim. The port makes none,
    /// keeping the status, the reports and the existing arc trims as they were.
    mod wr446_tests {
        use super::*;

        /// Every edge use that owns a UV trim curve (the `OrientType::Same` member of a
        /// mated pair), by typed id.
        fn trimmed_edgeuses(b: &Brep) -> Vec<EdgeuseId> {
            b.edgeuses()
                .iter()
                .filter(|(_, eu)| eu.uv_trim_curve.is_some())
                .map(|(id, _)| id)
                .collect()
        }

        /// Whether the edge use has a trim through the public getter, which reads its
        /// mate's slot when the edge use itself holds none.
        fn has_trim(b: &Brep, eu: EdgeuseId) -> bool {
            eu1::uv_trim_curve(b, eu).unwrap().0.is_some()
        }

        /// The edge uses of the chord: the edges whose middle is not 1 from the half
        /// circle's centre (30, 2, 0) on the 60 x 4 plane.
        fn chord_edgeuses(k: &Kernel, b: &Brep) -> Vec<EdgeuseId> {
            let mut out = Vec::new();
            for e in b.edge_list().to_vec() {
                let edge = b.edge(e).unwrap();
                let Some(curve) = edge.curve.as_ref() else {
                    continue;
                };
                let mid = curve
                    .evaluate_point(k, 0.5 * (edge.interval.min() + edge.interval.max()))
                    .unwrap();
                let is_arc = (mid.distance(Vec3::new(30.0, 2.0, 0.0)) - 1.0).abs() <= 1e-9;
                if !is_arc {
                    out.extend(edge.edgeuses.iter().copied());
                }
            }
            out
        }

        /// Nine finite evaluations of an existing UV trim (through the public getter,
        /// which resolves the mate's slot for an edge use that holds none).
        fn trim_samples(k: &Kernel, b: &Brep, eu: EdgeuseId) -> Vec<Vec3> {
            let (trim, _) = eu1::uv_trim_curve(b, eu).unwrap();
            let trim = trim.unwrap();
            let ivl = trim.natural_interval();
            (0..=8)
                .map(|i| {
                    let t = ivl.min() + (ivl.max() - ivl.min()) * f64::from(i) / 8.0;
                    trim.evaluate_point(k, t).unwrap()
                })
                .collect()
        }

        type ReversalRun = (PointerCheck, Vec<EdgeuseId>, Vec<(EdgeuseId, Vec<Vec3>)>);

        struct Run {
            status: PointerCheck,
            before: Vec<EdgeuseId>,
            after: Vec<EdgeuseId>,
            arc_before: Vec<(EdgeuseId, Vec<Vec3>)>,
            arc_after: Vec<(EdgeuseId, Vec<Vec3>)>,
        }

        /// One `validate_pointers` run on a fresh [`half_disc`].
        fn run() -> Run {
            let mut k = Kernel::default();
            let mut b = half_disc(&mut k);
            let before = trimmed_edgeuses(&b);
            let arc_before = before
                .iter()
                .map(|&eu| (eu, trim_samples(&k, &b, eu)))
                .collect();
            let mut reports = AssertArray::new();
            let status = validate_pointers(&k, &mut b, Some(&mut reports), 2, true, &key).unwrap();
            assert!(reports.is_empty(), "{:?}", reports.reports());
            let after = trimmed_edgeuses(&b);
            let arc_after = before
                .iter()
                .map(|&eu| (eu, trim_samples(&k, &b, eu)))
                .collect();
            Run {
                status,
                before,
                after,
                arc_before,
                arc_after,
            }
        }

        #[test]
        fn wr446_validation_does_not_make_uv_trims() {
            // Witness: the fixture really starts with the chord's trim missing.
            let mut k = Kernel::default();
            let b = half_disc(&mut k);
            let initial = trimmed_edgeuses(&b);
            let chord = chord_edgeuses(&k, &b);
            assert!(!chord.is_empty(), "no chord edge use in the fixture");
            assert!(!initial.is_empty(), "the fixture starts with no trim");
            for eu in &chord {
                assert!(
                    !initial.contains(eu),
                    "the chord edge use {eu:?} already has a trim; the fixture does not witness creation"
                );
            }

            let no_new = run();
            assert_eq!(no_new.status, PointerCheck::Passed);

            // No chord trim is made, and nothing present is removed.
            assert_eq!(
                no_new.before, no_new.after,
                "the check created or removed a UV trim"
            );
            assert!(no_new.after.iter().all(|id| !chord.contains(id)));

            // The existing arc trims are left as they were.
            assert_eq!(no_new.arc_before, no_new.arc_after);
        }

        /// Provide every edge use's trim through the public evaluator once, as setup.
        fn give_every_edgeuse_a_trim(k: &Kernel, b: &mut Brep) {
            let ids: Vec<_> = b.edgeuses().iter().map(|(id, _)| id).collect();
            for eu in ids {
                if !has_trim(b, eu) {
                    eu3::normalized_evaluate(k, b, eu, 0.0, true, false, true).unwrap();
                }
            }
        }

        fn all_present_run() -> ReversalRun {
            let mut k = Kernel::default();
            let mut b = half_disc(&mut k);
            give_every_edgeuse_a_trim(&k, &mut b);
            let all: Vec<_> = b.edgeuses().iter().map(|(id, _)| id).collect();
            for eu in &all {
                assert!(has_trim(&b, *eu), "edge use {eu:?} has no trim");
            }
            let raw_before = trimmed_edgeuses(&b);
            let geometry_before: Vec<_> = raw_before
                .iter()
                .map(|&eu| (eu, trim_samples(&k, &b, eu)))
                .collect();
            let mut reports = AssertArray::new();
            let status = validate_pointers(&k, &mut b, Some(&mut reports), 2, true, &key).unwrap();
            assert!(reports.is_empty(), "{:?}", reports.reports());
            let after_ids = trimmed_edgeuses(&b);
            assert_eq!(after_ids, raw_before, "the check changed the stored trims");
            let after: Vec<_> = after_ids
                .iter()
                .map(|&eu| (eu, trim_samples(&k, &b, eu)))
                .collect();
            assert_eq!(
                after, geometry_before,
                "the check changed the trim geometry"
            );
            (status, after_ids, after)
        }

        /// With every edge use already trimmed the check has no missing neighbour trim
        /// to make: it succeeds and keeps the stored trims and their geometry (asserted
        /// in the run). Two runs give the same status, topology and trim geometry.
        #[test]
        fn wr446_all_trims_present_is_inert() {
            let (s0, t0, g0) = all_present_run();
            let (s1, t1, g1) = all_present_run();
            assert_eq!(s0, PointerCheck::Passed);
            assert_eq!(s0, s1);
            assert_eq!(t0, t1);
            assert_eq!(g0, g1);
        }

        /// With no UV trim at all `sm_CheckEdgeuseGeometry` returns at its first test
        /// and makes no trim.
        #[test]
        fn wr446_no_trims_is_unchanged() {
            let mut k = Kernel::default();
            let mut b = half_disc_without_trims(&mut k);
            assert!(trimmed_edgeuses(&b).is_empty());
            let before = b.edgeuses().iter().count();
            let mut reports = AssertArray::new();
            let status = validate_pointers(&k, &mut b, Some(&mut reports), 2, true, &key).unwrap();
            assert_eq!(status, PointerCheck::Passed);
            assert!(reports.is_empty(), "{:?}", reports.reports());
            assert!(
                trimmed_edgeuses(&b).is_empty(),
                "the check made a trim with no witness"
            );
            assert_eq!(b.edgeuses().iter().count(), before);
        }
    }

    #[test]
    fn spatial_index_wide_vertex_clearance_passes_clear_and_catches_reaching() {
        use crate::curve::line::Line;
        use crate::topology::brep::p5::create_wire_edge_from_curve;

        let mut k = Kernel::default();
        let mut body =
            crate::primitive::api_primitives::create_box(&mut k, Vec3::ZERO, 4.0, 4.0, 4.0)
                .unwrap();
        // Add 10 separated wire edges spaced along y so the SpatialIndex builds a multi-node tree.
        let interval = Extent1d::from_min_max(0.0, 1.0);
        for i in 0..10u32 {
            let y = 10.0 + f64::from(i) * 3.0;
            let line = Line::create_line_segment(
                3,
                Vec3::new(0.0, y, 0.0),
                Vec3::new(2.0, y, 0.0),
                Some(&interval),
            )
            .unwrap();
            create_wire_edge_from_curve(&mut k, &mut body, Curve::from(line), interval).unwrap();
        }
        // Body tolerance 5e-4 -> wide_vertex_limit is 0.5, GROWTH_PAST_RATIO * limit is 1.0.
        body.set_tolerance(5e-4);
        let all_vertices = body.vertex_list().to_vec();
        for &v in &all_vertices {
            body.vertex_mut(v).unwrap().tolerance = 0.75;
        }
        let mut array = AssertArray::new();
        let mut reports = Reports {
            array: Some(&mut array),
            failed: false,
        };
        check_vertex_exclusion(&k, &mut body, &mut reports).unwrap();
        assert!(
            !reports.failed,
            "clear wide vertices should pass: {:?}",
            array.reports()
        );

        // Add a separate wire edge 0.5 units from box vertex (0, 0, 0) so only that wide vertex
        // reaches it.
        let near = Line::create_line_segment(
            3,
            Vec3::new(-0.5, 0.0, 0.0),
            Vec3::new(-0.5, 0.0, 1.0),
            Some(&interval),
        )
        .unwrap();
        create_wire_edge_from_curve(&mut k, &mut body, Curve::from(near), interval).unwrap();
        let mut array = AssertArray::new();
        let mut reports = Reports {
            array: Some(&mut array),
            failed: false,
        };
        check_vertex_exclusion(&k, &mut body, &mut reports).unwrap();
        assert!(reports.failed);
        assert!(
            array.reports().iter().any(|report| report.test_index == 82),
            "expected Test #82 clearance failure: {:?}",
            array.reports()
        );
    }

    #[test]
    fn edge_tube_clears_curved_face_whose_whole_box_overlaps_edge() {
        use crate::curve::line::Line;

        let mut k = Kernel::default();
        let cyl = crate::primitive::api_primitives::create_cylinder(&mut k, Vec3::ZERO, 10.0, 10.0)
            .unwrap();
        let cyl_face = cyl
            .face_list()
            .iter()
            .copied()
            .find(|&f| {
                matches!(
                    cyl.face(f).unwrap().surface.as_ref().unwrap().kind(),
                    SurfaceKind::Cone(_)
                )
            })
            .expect("cylindrical face");
        let face = cyl.face(cyl_face).unwrap();
        let surface = face
            .surface
            .as_ref()
            .unwrap()
            .clone_for_evaluation()
            .unwrap();
        let obstacle = Obstacle::Face {
            surface: &surface,
            domain: face.uv_domain,
            zone: tol::zone_tol3d(&k, face.tolerance),
        };
        let interval = Extent1d::from_min_max(0.0, 1.0);
        let line = Line::create_line_segment(
            3,
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(0.0, 0.0, 9.0),
            Some(&interval),
        )
        .unwrap();
        let curve = Curve::from(line);
        assert!(
            tube_clears_with(&k, &curve, &interval, &obstacle, 0.05, true).unwrap(),
            "axis line is 10 mm from cylinder wall and must clear 0.05 mm tube"
        );
        assert!(
            !tube_clears_with(&k, &curve, &interval, &obstacle, 10.5, true).unwrap(),
            "10.5 mm tube must reach cylinder wall"
        );
    }

    /// The tube of a straight edge 2 long, parallel to a round wall of radius 2 and length 100
    /// and 0.1 outside it halfway along: a tube of radius 0.05 is clear of the wall, one of 0.11
    /// reaches it. In place the wall's cells lie along the axes and the proof (with the wall's
    /// own cell boxes, as tolerance healing asks it) clears the first; turned 37 degrees about
    /// x and moved with the wall, the same pieces of the wall must be halved along its length,
    /// not across it as well, for the proof to end within its pairs.
    #[test]
    fn an_edge_tube_clear_of_a_long_round_wall_stays_clear_when_both_are_turned_and_moved() {
        use crate::curve::line::Line;

        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_cylinder(&mut k, Vec3::ZERO, 2.0, 100.0)
            .unwrap();
        let face = b
            .face_list()
            .iter()
            .map(|&f| b.face(f).unwrap())
            .find(|face| !matches!(face.surface.as_ref().unwrap().kind(), SurfaceKind::Plane(_)))
            .unwrap();
        let domain = face.uv_domain;
        let wall = face
            .surface
            .as_ref()
            .unwrap()
            .clone_for_evaluation()
            .unwrap();
        let interval = Extent1d::from_min_max(0.0, 1.0);
        for turn in [0.0_f64, 37.0] {
            let t = turn.to_radians();
            let place = crate::geom::axis2_placement::Axis2Placement::new(
                Vec3::new(12.3, -45.6, 78.9),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, det::cos(t), det::sin(t)),
            );
            let mut moved = wall.clone();
            moved.transform(&k, &place, None).unwrap();
            let line = Line::create_line_segment(
                3,
                place.transform_point(Vec3::new(0.0, 2.1, 49.0)),
                place.transform_point(Vec3::new(0.0, 2.1, 51.0)),
                Some(&interval),
            )
            .unwrap();
            let curve = Curve::from(line);
            let obstacle = Obstacle::Face {
                surface: &moved,
                domain,
                zone: tol::zone_tol3d(&k, 1e-5),
            };
            assert!(
                tube_clears_with(&k, &curve, &interval, &obstacle, 0.05, true).unwrap(),
                "turned {turn} degrees, the edge is 0.1 from the wall, 0.05 past the tube"
            );
            assert!(!tube_clears_with(&k, &curve, &interval, &obstacle, 0.11, true).unwrap());
        }
    }

    #[test]
    fn edge_tube_clears_planar_face_when_edge_sits_outside_trims_and_catches_interior() {
        use crate::curve::line::Line;
        use crate::topology::brep::p5::create_wire_edge_from_curve;

        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Vec3::ZERO, 10.0, 10.0, 10.0)
                .unwrap();
        let bottom = b
            .face_list()
            .iter()
            .copied()
            .find(|&f| {
                let face = b.face(f).unwrap();
                let s = face.surface.as_ref().unwrap();
                if !matches!(s.kind(), SurfaceKind::Plane(_)) {
                    return false;
                }
                let o = s.evaluate_point(&k, Point2::ZERO).unwrap();
                let du = s.evaluate_point(&k, Point2::new(1.0, 0.0)).unwrap() - o;
                let dv = s.evaluate_point(&k, Point2::new(0.0, 1.0)).unwrap() - o;
                let n = du.cross(dv);
                let nl = n.length();
                nl > 0.0 && (n.z / nl).abs() > 0.99 && o.z < 0.0 + 1e-6
            })
            .expect("bottom horizontal planar face");
        crate::topology::face::p3::create_uv_trim_curves(&k, &mut b, bottom, false, None).unwrap();
        let verts = crate::topology::face::p4::vertices(&b, bottom, None, false, None).unwrap();
        let (mut xmin, mut xmax) = (f64::INFINITY, f64::NEG_INFINITY);
        let (mut ymin, mut ymax) = (f64::INFINITY, f64::NEG_INFINITY);
        let mut z0 = 0.0;
        for v in verts {
            let p = b.vertex(v).unwrap().point;
            xmin = xmin.min(p.x);
            xmax = xmax.max(p.x);
            ymin = ymin.min(p.y);
            ymax = ymax.max(p.y);
            z0 = p.z;
        }
        let dom = b.face(bottom).unwrap().uv_domain;
        let widened = Extent2d::from_bounds(
            dom.min().x - 20.0,
            dom.min().y - 20.0,
            dom.max().x + 20.0,
            dom.max().y + 20.0,
        );
        {
            let face_mut = b.face_mut(bottom).unwrap();
            face_mut.uv_domain = widened;
            let s = face_mut.surface.as_mut().unwrap();
            if let SurfaceKind::Plane(p) = s.kind() {
                let mut p = p.clone();
                p.adjust_step_uv_domain(&widened).unwrap();
                *s = Surface::from(p);
            }
        }

        let interval = Extent1d::from_min_max(0.0, 1.0);
        let add_wire = |k: &mut Kernel, b: &mut Brep, p0: Vec3, p1: Vec3| {
            let line = Line::create_line_segment(3, p0, p1, Some(&interval)).unwrap();
            let e = create_wire_edge_from_curve(k, b, Curve::from(line), interval).unwrap();
            b.edge_mut(e).unwrap().tolerance = 0.01;
            e
        };
        let y_mid = 0.5 * (ymin + ymax);
        let e_ext = add_wire(
            &mut k,
            &mut b,
            Vec3::new(xmin - 5.0, ymin + 1.0, z0 + 0.001),
            Vec3::new(xmin - 5.0, ymax - 1.0, z0 + 0.001),
        );
        let e_int = add_wire(
            &mut k,
            &mut b,
            Vec3::new(0.5 * (xmin + xmax), ymin + 1.0, z0 + 0.001),
            Vec3::new(0.5 * (xmin + xmax), y_mid - 1.0, z0 + 0.001),
        );
        let e_cross = add_wire(
            &mut k,
            &mut b,
            Vec3::new(xmin - 3.0, ymax - 1.0, z0 + 0.001),
            Vec3::new(0.5 * (xmin + xmax), ymax - 1.0, z0 + 0.001),
        );

        let surf = b
            .face(bottom)
            .unwrap()
            .surface
            .as_ref()
            .unwrap()
            .clone_for_evaluation()
            .unwrap();
        let obstacle = Obstacle::Face {
            surface: &surf,
            domain: widened,
            zone: tol::zone_tol3d(&k, b.face(bottom).unwrap().tolerance),
        };
        let ext_curve = b.edge(e_ext).unwrap().curve.clone().unwrap();
        assert!(
            !tube_clears_with(&k, &ext_curve, &interval, &obstacle, 0.01, true).unwrap(),
            "untrimmed widened domain must overlap e_ext so planar_trimmed_face_clears runs"
        );
        assert!(
            !edge_tube_reaches_trimmed(&k, &mut b, e_ext).unwrap(),
            "exterior wire edge outside trims must clear bottom face"
        );
        assert!(
            edge_tube_reaches_trimmed(&k, &mut b, e_int).unwrap(),
            "interior wire edge inside trims must reach bottom face"
        );
        let cross_curve = b.edge(e_cross).unwrap().curve.clone().unwrap();
        assert!(
            !planar_trimmed_face_clears(&k, &mut b, bottom, &surf, &cross_curve, &interval, 0.01)
                .unwrap(),
            "crossing wire edge must fail planar_trimmed_face_clears against bottom face directly"
        );
        assert!(
            edge_tube_reaches_trimmed(&k, &mut b, e_cross).unwrap(),
            "crossing wire edge must reach bottom face"
        );
    }
}
