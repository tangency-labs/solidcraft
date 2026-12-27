//! Not upstream: a check's geometric tests worked out ahead, beside each other.
//!
//! The geometric tests of a face, an edge or a vertex read its neighbourhood only
//! ([`crate::geom::check_memo`]), so those a check has to run (the entities the memo does not
//! know as clean: the ones an operation made or changed) are dealt out over parts, and the
//! parts worked out on several threads ([`crate::beside`]), each on a copy of the body and a
//! kernel of its own. A test between two entities (an edge and the faces it bounds, a vertex
//! and its edges and faces) runs with the edge or the vertex, which is tested whenever one of
//! its faces is not clean; the tests between a face's own loops and edges run with the face.
//!
//! What is taken from the parts is which entities' tests all passed, with no report, no warning,
//! no error and no gap within rounding of its limit ([`settle`], [`super::near_limit`]). The
//! check then runs as ever, its structural and body-wide tests among them, and passes over the
//! geometric tests of those entities as it does over those of clean ones. An entity with a test
//! that did not pass is tested by the check itself, in its own order and words, and so is every
//! entity at one of its vertices, since the tests at a vertex share the gaps cached on its uses:
//! what a refused body reports never comes from here. An edge that fails for its curves alone
//! ([`fails_by_its_curves`]) is tested again by itself: those tests read no gap.
//!
//! How the tests are dealt out follows from the body alone, never from how many threads there
//! are.

use std::cmp::Reverse;
use std::collections::BTreeSet;

use super::super::pointers;
use super::{base, brep, edge, face, loops, vertex, Cx, FaceSurfaceCache, NetGapCache, Rep};
use crate::curve::curve::{Curve, CurveKind};
use crate::error::{EntityRef, Result};
use crate::geom::assert_array::{labels, AssertArray, AssertReport};
use crate::geom::check_memo;
use crate::geom::object::ObjectRef;
use crate::kernel::Kernel;
use crate::query::brep::BrepQuery;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p9;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p2 as face2;
use crate::topology::{Brep, EdgeId, FaceId, LoopId, VertexId};

/// The most parts the tests are dealt out over.
const MOST_PARTS: u32 = 32;

/// The work a part is worth its copy of the body for, in [`plan`]'s weights.
const WORTH_A_PART: u32 = 4;

/// What a check knows of the body before its passes: the faces it built trims for, and the
/// geometric tests that passed ahead of it.
#[derive(Debug, Default)]
pub(crate) struct Settled {
    /// The faces whose trims the check built, or tried to, before its passes
    /// ([`super::give_face_trims`]), which its `ValidatePointers` checks on a copy.
    pub(crate) given: BTreeSet<FaceId>,
    /// The tests that passed ahead ([`settle`]).
    pub(super) ahead: Ahead,
    /// Whether the faces' seams are tested apart from their other tests ([`Item::Seams`]).
    pub(super) seams_apart: bool,
}

/// The tests that passed ahead of a check ([`settle`]).
#[derive(Debug, Default)]
pub(super) struct Ahead {
    items: BTreeSet<Item>,
    /// The loops of the faces whose tests did.
    loops: BTreeSet<LoopId>,
}

impl Ahead {
    fn has(&self, item: Item) -> bool {
        self.items.contains(&item)
    }
}

impl Settled {
    /// Whether the infinite region was found to be the body's own.
    pub(super) fn region(&self) -> bool {
        self.ahead.has(Item::Region)
    }

    /// Whether face `f`'s geometric tests in `ValidatePointers` passed, ahead or on a body
    /// before.
    pub(crate) fn face_pointers(&self, k: &Kernel, f: FaceId) -> bool {
        self.ahead.has(Item::Pointers(f)) || check_memo::face_clean(k, f)
    }

    /// Whether face `f`'s geometric tests passed, ahead or on a body before.
    pub(super) fn face(&self, k: &Kernel, f: FaceId) -> bool {
        self.ahead.has(Item::Face(f)) || check_memo::face_clean(k, f)
    }

    /// Whether face `f`'s seams passed ahead.
    pub(super) fn seams(&self, f: FaceId) -> bool {
        self.ahead.has(Item::Seams(f))
    }

    /// Whether loop `l`'s geometric tests passed, ahead or on a body before.
    pub(super) fn loop_(&self, k: &Kernel, l: LoopId) -> bool {
        self.ahead.loops.contains(&l) || check_memo::loop_clean(k, l)
    }

    /// Whether edge `e`'s geometric tests passed, ahead or on a body before.
    pub(crate) fn edge(&self, k: &Kernel, e: EdgeId) -> bool {
        self.ahead.has(Item::Edge { e, whole: true }) || check_memo::edge_clean(k, e)
    }

    /// Whether the gaps of edge `e`'s uses and the order of the faces round it passed ahead.
    pub(super) fn edge_gaps(&self, e: EdgeId) -> bool {
        self.ahead.has(Item::Edge { e, whole: true })
            || self.ahead.has(Item::Edge { e, whole: false })
    }

    /// Whether vertex `v`'s geometric tests passed, ahead or on a body before.
    pub(super) fn vertex(&self, k: &Kernel, v: VertexId) -> bool {
        self.ahead.has(Item::Vertex(v)) || check_memo::vertex_clean(k, v)
    }
}

/// One entity's tests in a part.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Item {
    /// The ray that finds the infinite region (`SmBrep` test 8).
    Region,
    /// The face's tests in `ValidatePointers`.
    Pointers(FaceId),
    /// The face's tests, but for its seams, and its loops'.
    Face(FaceId),
    /// The face's seams (tests 29, 31 and 36): on a closed face a curve search of their own.
    Seams(FaceId),
    /// The tolerance pass on the edge's uses, and its tests: all of them, or for one that is
    /// clean itself beside a face that is not, the order of the faces round it.
    Edge { e: EdgeId, whole: bool },
    /// The vertex's tests.
    Vertex(VertexId),
}

/// What a part found ([`part_passes`]).
#[derive(Debug, Default)]
struct Found {
    /// The items whose tests all pass.
    passed: Vec<Item>,
    /// The items that fail by their curves alone ([`fails_by_its_curves`]).
    by_curves: Vec<Item>,
}

/// The body a check runs on, as every part reads it.
struct Asked<'a> {
    b: &'a Brep,
    level: u8,
    stitched: bool,
    keys: &'a (dyn Fn(EntityRef) -> ObjectRef + Sync),
    given: &'a BTreeSet<FaceId>,
}

/// Which of the geometric tests the check of `b` has still to run pass, worked out beside each
/// other (see the module). None where nothing is worth sharing out, or where [`crate::beside`]
/// shares nothing out for `k`: the check then runs them all itself. `b` is only read. Asked
/// between [`check_memo::begin`] and the check's passes, whose clean entities it leaves out.
pub(super) fn settle(
    k: &Kernel,
    b: &Brep,
    level: u8,
    stitched: bool,
    keys: &(dyn Fn(EntityRef) -> ObjectRef + Sync),
    given: &BTreeSet<FaceId>,
) -> Ahead {
    if crate::beside::declines(k) {
        return Ahead::default();
    }
    // (a link the plan cannot follow is the check's to report)
    let Ok(Some(parts)) = plan(k, b) else {
        return Ahead::default();
    };
    let asked = Asked {
        b,
        level,
        stitched,
        keys,
        given,
    };
    let made = crate::beside::work_beside(k, parts.len(), |wk, i| {
        parts
            .get(i)
            .map(|part| part_passes(wk, &asked, part))
            .unwrap_or_default()
    });
    let Some(made) = made else {
        return Ahead::default();
    };
    let passed: BTreeSet<Item> = made
        .iter()
        .flat_map(|(found, _)| found.passed.iter().copied())
        .collect();
    let by_curves: BTreeSet<Item> = made
        .iter()
        .flat_map(|(found, _)| found.by_curves.iter().copied())
        .collect();
    let failed: Vec<Item> = parts
        .iter()
        .flatten()
        .copied()
        .filter(|item| !passed.contains(item) && !by_curves.contains(item))
        .collect();
    for (_, counted) in &made {
        k.work_counters.add_counted(counted);
    }
    // (a link that cannot be followed: nothing is taken)
    clear_of(b, passed, &failed).unwrap_or_default()
}

/// `passed` without the items at a vertex of one of `failed`: the check runs those too, so that
/// it meets the gaps cached there as it would had nothing been worked out ahead.
///
/// # Errors
/// Those of the links.
fn clear_of(b: &Brep, passed: BTreeSet<Item>, failed: &[Item]) -> Result<Ahead> {
    let mut touched: BTreeSet<VertexId> = BTreeSet::new();
    for &item in failed {
        touched.extend(vertices_of(b, item)?);
    }
    let mut out = Ahead::default();
    for item in passed {
        if !touched.is_empty() && vertices_of(b, item)?.iter().any(|v| touched.contains(v)) {
            continue;
        }
        if let Item::Face(f) = item {
            out.loops.extend(face2::loops(b, f, false, None)?);
        }
        out.items.insert(item);
    }
    Ok(out)
}

/// The vertices at whose uses `item`'s tests read a cached gap.
fn vertices_of(b: &Brep, item: Item) -> Result<Vec<VertexId>> {
    Ok(match item {
        Item::Region => Vec::new(),
        Item::Pointers(f) | Item::Face(f) | Item::Seams(f) => {
            crate::topology::face::p4::vertices(b, f, None, false, None)?
        }
        Item::Edge { e, .. } => b.edge(e)?.vertices.to_vec(),
        Item::Vertex(v) => vec![v],
    })
}

/// The tests to run, dealt out over parts of about the same work; `None` where no curved face is
/// among them (a check of flat faces costs about what the copies would).
fn plan(k: &Kernel, b: &Brep) -> Result<Option<Vec<Vec<Item>>>> {
    let mut items: Vec<(u32, Item)> = Vec::new();
    let mut curved = false;
    // the edges of the faces to test: their uses' gaps are, whether or not the edge is clean
    let mut beside: BTreeSet<EdgeId> = BTreeSet::new();
    for &f in b.face_list() {
        if check_memo::face_clean(k, f) && check_memo::face_tolerances_clean(k, f) {
            continue;
        }
        let weight = match b.face(f)?.surface.as_ref().map(Surface::kind) {
            Some(SurfaceKind::Plane(_)) => 1,
            Some(SurfaceKind::ProceduralBlend(_)) => 8,
            Some(_) => 4,
            None => return Ok(None),
        };
        curved |= weight > 1;
        let mut uses = 0_u32;
        if let Some(fu) = face2::upward_faceuse(b, f)? {
            for eu in eu1::faceuse_edgeuses(b, fu, false, None)? {
                uses = uses.saturating_add(1);
                beside.extend(b.edgeuse(eu)?.edge);
            }
        }
        items.push((weight + uses / 8, Item::Face(f)));
        items.push(((weight + uses / 8).div_ceil(2), Item::Pointers(f)));
        // (a flat face has no seam; its test only says so)
        items.push((weight, Item::Seams(f)));
    }
    if !curved {
        return Ok(None);
    }
    for &e in b.edge_list() {
        let whole = !check_memo::edge_clean(k, e);
        if !whole && !beside.contains(&e) {
            continue;
        }
        let line = matches!(
            b.edge(e)?.curve.as_ref().map(Curve::kind),
            Some(CurveKind::Line(_))
        );
        items.push((if line { 1 } else { 4 }, Item::Edge { e, whole }));
    }
    for &v in b.vertex_list() {
        if !check_memo::vertex_clean(k, v) {
            items.push((1, Item::Vertex(v)));
        }
    }
    items.push((4, Item::Region));
    // the heavy ones first, each to the part with the least so far
    items.sort_by_key(|&(weight, _)| Reverse(weight));
    let total = items
        .iter()
        .fold(0_u32, |sum, &(weight, _)| sum.saturating_add(weight));
    let count = (total / WORTH_A_PART).clamp(2, MOST_PARTS);
    let mut parts: Vec<(u32, Vec<Item>)> = (0..count).map(|_| (0, Vec::new())).collect();
    for (weight, item) in items {
        if let Some((load, part)) = parts.iter_mut().min_by_key(|(load, _)| *load) {
            *load = load.saturating_add(weight);
            part.push(item);
        }
    }
    Ok(Some(
        parts
            .into_iter()
            .map(|(_, part)| part)
            .filter(|part| !part.is_empty())
            .collect(),
    ))
}

/// The items of `part` whose tests all pass, on a copy of the body and a kernel of its own made
/// here, so that nothing depends on which thread took the part or on what it did before.
fn part_passes(wk: &Kernel, asked: &Asked<'_>, part: &[Item]) -> Found {
    let mut found = Found::default();
    // (an error on the way leaves the rest of the part to the check, which meets it itself)
    let _ = run_part(wk, asked, part, &mut found);
    found
}

/// Whether an edge's tests that did not pass, with the reports `reports` of its own and `near` as
/// [`Rep`] has it, failed for the shape of its 3D curve and its UV trims alone. Those tests read the
/// curves and no gap cached on a vertex's uses, and the edge's gaps are all within their limits, so
/// the entities at its vertices need not be tested again with it.
fn fails_by_its_curves(item: Item, near: Option<bool>, reports: &[AssertReport]) -> bool {
    matches!(item, Item::Edge { whole: true, .. })
        && near == Some(false)
        && !reports.is_empty()
        && reports
            .iter()
            .all(|r| r.reporting_type == labels::B_SPLINE_CURVE_TYPE)
}

/// [`part_passes`] into `found`.
///
/// # Errors
/// Those of the copy and of the tests; a cancellation.
fn run_part(wk: &Kernel, asked: &Asked<'_>, part: &[Item], found: &mut Found) -> Result<()> {
    let mut own = wk.metadata_view(&wk.context);
    let k = &mut own;
    let mut copy = asked.b.clone_standing_for_self_keeping_definitions()?;
    // a trimmed surface cache is one caller's at a time: each part keeps its own
    for f in copy.face_list().to_vec() {
        if let Some(surface) = copy.face_mut(f)?.surface.as_mut() {
            surface.detach_for_edit();
        }
    }
    let b = &mut copy;
    // as `ValidatePointers` does: the faces the check built trims for are checked on a copy
    // made before anything is written
    let gives = |i: &Item| matches!(i, Item::Pointers(f) if asked.given.contains(f));
    let mut standing = if part.iter().any(gives) {
        Some(b.clone_standing_for_self()?)
    } else {
        None
    };
    let (mut faces, mut edges, mut vertices) = (Vec::new(), Vec::new(), Vec::new());
    for item in part {
        match *item {
            Item::Region | Item::Pointers(_) => {}
            Item::Face(f) | Item::Seams(f) => faces.push(f),
            Item::Edge { e, .. } => edges.push(e),
            Item::Vertex(v) => vertices.push(v),
        }
    }
    // (nothing is settled in here: every test of the part runs)
    let settled = Settled {
        seams_apart: true,
        ..Settled::default()
    };
    let mut reports = AssertArray::new();
    let mut cx = Cx {
        rep: Rep {
            array: Some(&mut reports),
            level: asked.level,
            stitched: asked.stitched,
            near: Some(false),
        },
        keys: asked.keys,
        given: &settled,
        index: base::Index::for_local(b, &faces, &edges, &vertices),
        edge_sets: edge::EdgeSets::default(),
        net_gaps: NetGapCache::default(),
        face_surfaces: FaceSurfaceCache::default(),
    };
    for &item in part {
        k.check_cancelled("topology::brep::validation::assert_valid::parts")?;
        let before = cx.rep.array.as_ref().map_or(0, |a| a.len());
        cx.rep.near = Some(false);
        let (passes, failed) = match item_passes(k, b, &mut standing, asked.given, &mut cx, item) {
            Ok(passes) => (passes, !passes),
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => (false, false),
        };
        // no report, no warning, and no gap within rounding of its limit, which is the check's
        // own to judge
        let silent = cx.rep.array.as_ref().map_or(0, |a| a.len()) == before;
        if passes && silent && cx.rep.near == Some(false) {
            found.passed.push(item);
        } else if failed {
            let reports = cx
                .rep
                .array
                .as_ref()
                .and_then(|a| a.reports().get(before..));
            if fails_by_its_curves(item, cx.rep.near, reports.unwrap_or_default()) {
                found.by_curves.push(item);
            }
        }
    }
    wk.work_counters
        .add_counted(&k.work_counters.take_counted());
    Ok(())
}

/// Whether the tests of `item` pass, each as the check runs it. A failed test that only reports
/// (a warning) is in `cx`'s list.
///
/// # Errors
/// The tests'.
fn item_passes(
    k: &mut Kernel,
    b: &mut Brep,
    standing: &mut Option<Brep>,
    given: &BTreeSet<FaceId>,
    cx: &mut Cx<'_>,
    item: Item,
) -> Result<bool> {
    match item {
        Item::Region => {
            let query = BrepQuery::of_brep(b);
            let found = p9::find_infinite_region_near(k, b, &query)?;
            Ok(found.is_some() && found == b.infinite_region())
        }
        Item::Pointers(f) => pointers::face_passes(k, b, standing, given, f),
        Item::Seams(f) => face::face_seams(k, b, cx, f),
        Item::Face(f) => {
            let mut ok = face::face(k, b, cx, f)?;
            for l in face2::loops(b, f, false, None)? {
                ok &= loops::loop_(k, b, cx, l)?;
            }
            Ok(ok)
        }
        Item::Edge { e, whole } => {
            if whole && !pointers::edge_passes(k, b, e, cx.keys)? {
                return Ok(false);
            }
            let mut ok = brep::edge_tolerances(k, b, cx, &[e])?;
            ok &= if whole {
                edge::edge(k, b, cx, e)?
            } else {
                edge::radial_order_alone(k, b, cx, e)?
            };
            Ok(ok)
        }
        Item::Vertex(v) => vertex::vertex(k, b, cx, v),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::assert_array::ReportSpec;

    fn report(test_class: i64, test_index: u64) -> AssertReport {
        AssertReport::new(ReportSpec {
            test_index,
            test_class,
            ..ReportSpec::default()
        })
        .unwrap()
    }

    /// Only an edge whose every failed test is a curve's, with its gaps clear of their limits, is
    /// tested again without its neighbours.
    #[test]
    fn an_edge_is_tested_again_by_itself_only_for_its_curves() {
        let edge = |whole| Item::Edge {
            e: EdgeId::from_index(0),
            whole,
        };
        let sharp = report(labels::B_SPLINE_CURVE_TYPE, 13);
        let off_its_face = report(labels::EDGE_TYPE, 13);
        let clear = Some(false);
        let one = std::slice::from_ref(&sharp);
        assert!(fails_by_its_curves(edge(true), clear, one));
        assert!(!fails_by_its_curves(edge(false), clear, one));
        assert!(!fails_by_its_curves(edge(true), Some(true), one));
        assert!(!fails_by_its_curves(edge(true), clear, &[]));
        assert!(!fails_by_its_curves(
            edge(true),
            clear,
            &[sharp, off_its_face]
        ));
    }
}
