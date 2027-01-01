//! Not upstream (tangency-labs/solidcraft#39345): a boolean of a body whose solids touch, a
//! few solids at a time.
//!
//! A body can hold several solids side by side with faces on one another: a STEP file's stacked
//! boxes. Where a tool crosses the plane they meet in, the kernel's boolean gets two edges in one
//! place, one of each solid, and may pair a face of the one with the edge of the other. What came
//! out then depended on the order the solids were listed in: a refusal, an open body, or a body
//! without some of the material. One solid alone has no such edges, and what the operation leaves
//! of a set is what it leaves of its members: `(A + B) - T = (A - T) + (B - T)`, and the same for
//! what is in both. The results lie side by side as the solids did
//! ([`sm::combine_disjoint_breps`]). A union joins the solids of the one that meet solids of the
//! other, and leaves the rest.
//!
//! Solids that don't touch stay together: they are taken in as few bodies as greedy colouring
//! finds, no two touching solids in one, and those clear of the other operand in one body that
//! is left alone. Bodies in which no two solids touch at faces are not taken here: the boolean
//! handles solids that touch along a line or at a point.
//!
//! A blend of such a body's edges is made of the solids that hold them, each on its own
//! ([`where_picked`], #41633).
//!
//! Where the boolean of the bodies as they are builds a valid body that holds as much, it is the one
//! kept ([`kept`]).

use std::cell::Cell;
use std::collections::BTreeMap;

use solidcore::boolean::apart::{boxes_meet, group_boxes, in_common, same_volume, touches_itself};
use solidcore::boolean::api_brep as sm;
use solidcore::geom::extent3d::Extent3d;
use solidcore::kernel::Kernel;
use solidcore::mass::enclosure::{faces_volume_sign_within_cells, VolumeSign};
use solidcore::query::api_queries::brep_is_closed_touching_solids;
use solidcore::topology::brep::p2::ArenaNotifyState;
use solidcore::topology::brep::p3::{
    brep_copy_mapped, brep_copy_with_source_map, delete_face, DeleteFaceOptions,
};
use solidcore::topology::face::p2::face_side_regions;
use solidcore::topology::face::p4::edges;
use solidcore::topology::topology_traverser::Marks;
use solidcore::topology::{edge, EdgeId, FaceId, RegionId};
use solidcore::{Brep, EntityRef, Result as KernelResult};

use super::{boolean_as_one, finished, result, BooleanOp, Done};
use crate::body::{Body, Contract, Expect};
use crate::check::CheckLevel;
use crate::session::{read_body, read_locked, run};
use crate::split::copies_of;
use crate::{Error, Result};

/// The faces of each solid of `b`, in the order of its faces. `None` where a face lies between
/// two solids, which are then not bodies of their own, one of several solids has a hollow and they
/// are not to be taken so (`hollow`), or one is several joined at an edge.
fn faces_of_solids(b: &Brep, hollow: bool) -> KernelResult<Option<Vec<Vec<FaceId>>>> {
    let mut solids: BTreeMap<RegionId, usize> = BTreeMap::new();
    let mut faces: Vec<Vec<FaceId>> = Vec::new();
    for &f in b.face_list() {
        let mut of = None;
        for side in face_side_regions(b, f)?.into_iter().flatten() {
            if b.region(side)?.is_void() != 0 || of == Some(side) {
                continue;
            }
            if of.is_some() {
                return Ok(None);
            }
            of = Some(side);
        }
        // a face with no material beside it is a sheet's
        let Some(of) = of else {
            return Ok(None);
        };
        let at = *solids.entry(of).or_insert_with(|| {
            faces.push(Vec::new());
            faces.len() - 1
        });
        if let Some(list) = faces.get_mut(at) {
            list.push(f);
        }
    }
    // (#39345) a body read from a file can have a solid's shell filed as a hollow of the solid it
    // touches: its volume then counts against the other's. Beside other solids, one with a
    // second shell is not taken out
    if solids.len() > 1 && !hollow {
        for &solid in solids.keys() {
            if b.region(solid)?.get_shells(None, |_, _| Ok(true))?.len() != 1 {
                return Ok(None);
            }
        }
    }
    // two solids that touch can be read as one, their shells joined at the edges they share, and one
    // of the two can be inside out: the volume of both together doesn't tell
    for solid in &faces {
        let mut uses: BTreeMap<EdgeId, usize> = BTreeMap::new();
        for &f in solid {
            for e in edges(b, f, None, false, None)? {
                let n = uses.entry(e).or_default();
                *n += 1;
                if *n > 2 {
                    return Ok(None);
                }
            }
        }
    }
    Ok(Some(faces))
}

/// How many regions of material `b` has.
fn solids_in(b: &Brep) -> usize {
    b.regions().iter().filter(|(_, r)| r.is_void() == 0).count()
}

/// `b` without the faces `others`.
fn without(k: &mut Kernel, b: &mut Brep, others: &[FaceId]) -> KernelResult<()> {
    let editing = b.editing_enabled();
    b.set_editing_enabled(true);
    let mut deleted = Ok(());
    {
        let mut state = ArenaNotifyState::new(b);
        let mut env = state.env(None);
        let mut marks = Marks::default();
        for &f in others {
            let options = DeleteFaceOptions {
                delete_edges_vertices: true,
                ..DeleteFaceOptions::default()
            };
            if let Err(e) = delete_face(k, b, &mut env, &mut marks, f, options) {
                deleted = Err(e);
                break;
            }
        }
    }
    b.set_editing_enabled(editing);
    b.refresh_cached_topology();
    deleted
}

/// How many cells the sign of one solid's volume may take, and how many for each of its faces where
/// that is more. A sound solid of 12 to 18 faces is proved in at most about 1,500. One that bounds
/// next to nothing is never proved, and would use up the 131,072 the sign has by itself.
const SIGN_CELLS: usize = 4096;
const SIGN_CELLS_PER_FACE: usize = 256;

/// Some solids of a body as one of their own, and its lists in the ids that body has.
type Named = (Body, crate::Order);

/// The solids of a body: their faces, and a box round each.
struct Solids {
    faces: Vec<Vec<FaceId>>,
    boxes: Vec<Option<Extent3d>>,
    /// Whether two of them touch at a face of each.
    face_to_face: bool,
}

impl Solids {
    /// Those of `body`, or `None` where they are not bodies of their own, or two touch at faces
    /// and one of the solids is not proved to face out. With `hollow`, solids with hollows too:
    /// each is then to be checked, taken alone.
    fn of(body: &Body, hollow: bool) -> Result<Option<Self>> {
        read_body("touching_solids", body, |k, b| {
            let Some(faces) = faces_of_solids(b, hollow)? else {
                return Ok(None);
            };
            let (boxes, face_to_face) = group_boxes(k, b, &faces)?;
            // (#39345) a STEP file's body can hold a solid inside out beside sound ones. The
            // boolean of the whole body sets it right; taken alone it would be kept as it is,
            // and its volume taken off the others' in the check of the result
            if face_to_face {
                let (mut read, map) = brep_copy_mapped(k, b)?;
                for solid in &faces {
                    let Some(solid) = copies_of(&map, solid, EntityRef::Face, |e| match e {
                        EntityRef::Face(f) => Some(f),
                        _ => None,
                    }) else {
                        return Ok(None);
                    };
                    let cells = SIGN_CELLS.max(solid.len().saturating_mul(SIGN_CELLS_PER_FACE));
                    if !matches!(
                        faces_volume_sign_within_cells(k, &mut read, &solid, cells)?,
                        VolumeSign::Positive(_)
                    ) {
                        return Ok(None);
                    }
                }
            }
            Ok(Some(Self {
                faces,
                boxes,
                face_to_face,
            }))
        })
    }

    /// Whether solids `i` and `j` may touch.
    fn touch(&self, i: usize, j: usize) -> bool {
        boxes_meet(
            self.boxes.get(i).and_then(Option::as_ref),
            self.boxes.get(j).and_then(Option::as_ref),
        )
    }

    /// Which of them come near a solid of `other`, and which don't. One without a box is near.
    fn beside(&self, other: &Self) -> (Vec<usize>, Vec<usize>) {
        (0..self.faces.len()).partition(|&i| {
            let at = self.boxes.get(i).and_then(Option::as_ref);
            other.boxes.iter().any(|b| boxes_meet(at, b.as_ref()))
        })
    }

    /// `of` in sets, no two that may touch in one.
    fn apart(&self, of: &[usize]) -> Vec<Vec<usize>> {
        let mut sets: Vec<Vec<usize>> = Vec::new();
        for &i in of {
            match sets
                .iter_mut()
                .find(|set| !set.iter().any(|&j| self.touch(i, j)))
            {
                Some(set) => set.push(i),
                None => sets.push(vec![i]),
            }
        }
        sets
    }

    /// Each of `sets` of these solids of `body` as a body. `None` where one does not come out as
    /// that many solids.
    fn bodies(&self, body: &Body, sets: &[Vec<usize>]) -> Result<Option<Vec<Body>>> {
        let named = self.bodies_named(body, sets)?;
        Ok(named.map(|all| all.into_iter().map(|(body, _)| body).collect()))
    }

    /// [`Solids::bodies`], each with its own lists in the ids that `body` has for the same faces, edges
    /// and vertices: the copies have ids of their own.
    fn bodies_named(&self, body: &Body, sets: &[Vec<usize>]) -> Result<Option<Vec<Named>>> {
        let breps = read_body("touching_solids", body, |k, b| {
            let mut breps: Vec<(Brep, crate::Order)> = Vec::new();
            for set in sets {
                k.check_cancelled("touching_solids")?;
                let ours: Vec<FaceId> = set
                    .iter()
                    .filter_map(|&i| self.faces.get(i))
                    .flatten()
                    .copied()
                    .collect();
                let (mut one, map) = brep_copy_with_source_map(k, b)?;
                let of = |e: EntityRef| map.get_at(Some(e)).ok().flatten();
                let others: Vec<FaceId> = one
                    .face_list()
                    .iter()
                    .copied()
                    .filter(|&f| {
                        !matches!(of(EntityRef::Face(f)), Some(EntityRef::Face(f)) if ours.contains(&f))
                    })
                    .collect();
                without(k, &mut one, &others)?;
                if solids_in(&one) != set.len() {
                    return Ok(None);
                }
                let faces = copies_of(&map, one.face_list(), EntityRef::Face, |e| match e {
                    EntityRef::Face(f) => Some(f),
                    _ => None,
                });
                let edges = copies_of(&map, one.edge_list(), EntityRef::Edge, |e| match e {
                    EntityRef::Edge(e) => Some(e),
                    _ => None,
                });
                let vertices = copies_of(&map, one.vertex_list(), EntityRef::Vertex, |e| match e {
                    EntityRef::Vertex(v) => Some(v),
                    _ => None,
                });
                let (Some(faces), Some(edges), Some(vertices)) = (faces, edges, vertices) else {
                    return Ok(None);
                };
                let order = crate::Order {
                    split_edges: 0,
                    faces,
                    edges,
                    vertices,
                };
                breps.push((one, order));
            }
            Ok(Some(breps))
        })?;
        Ok(breps.map(|breps| {
            let held = breps
                .into_iter()
                .map(|(b, order)| (Body::held(b, None), order));
            held.collect()
        }))
    }
}

thread_local! {
    static KEPT: Cell<u64> = const { Cell::new(0) };
}

/// How many booleans on this thread so far gave the body made of the solids taken a few at a time,
/// where the boolean of the bodies as they are was refused or came out wrong. For a caller that asks
/// more of such a result.
#[must_use]
pub fn kept_so_far() -> u64 {
    KEPT.with(Cell::get)
}

/// What the operation leaves, the solids taken a few at a time: `None` inside is nothing.
pub(super) struct Taken(pub(super) Option<Body>);

/// The body of an operation: `whole`, the boolean of the bodies as they are, where nothing was
/// `taken` a few solids at a time, or where it is closed, valid and holds as much as what was.
/// Later features and saved designs know the faces and the order of the solids it leaves. What was
/// `taken` where `whole` is refused, open or not valid, or holds more or less.
///
/// # Errors
/// Those of `whole` where nothing was taken; the cancellation, and the session running out of
/// fuel.
pub(super) fn kept(
    taken: Option<Taken>,
    whole: impl FnOnce() -> Result<Option<Body>>,
) -> Result<Option<Body>> {
    let Some(taken) = taken else {
        return whole();
    };
    kept_or_whole(taken, whole).map(|(body, _)| body)
}

/// [`kept`] where something was `taken`, and whether it is `whole` that is kept.
fn kept_or_whole(
    Taken(taken): Taken,
    whole: impl FnOnce() -> Result<Option<Body>>,
) -> Result<(Option<Body>, bool)> {
    let (note, failed) = (crate::session::note(), crate::session::failed_so_far());
    let agreed = whole().and_then(|whole| Ok((agree(whole.as_ref(), taken.as_ref())?, whole)));
    match agreed {
        Ok((true, whole)) => Ok((whole, true)),
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => Err(e),
        Ok((false, _)) | Err(_) => {
            crate::session::note_back(note);
            crate::session::failure_back(failed);
            KEPT.with(|n| n.set(n.get().wrapping_add(1)));
            Ok((taken, false))
        }
    }
}

/// Whether `whole` is closed, can be recorded, holds as much as `taken` and, read back from its
/// record, passes the kernel's check where `taken` does; or both are nothing.
fn agree(whole: Option<&Body>, taken: Option<&Body>) -> Result<bool> {
    let (Some(whole), Some(taken)) = (whole, taken) else {
        return Ok(whole.is_none() && taken.is_none());
    };
    if !read_body("touching_solids", whole, |_, b| {
        brep_is_closed_touching_solids(b)
    })? || !same_volume(whole.volume(MEASURED)?, taken.volume(MEASURED)?)
    {
        return Ok(false);
    }
    // as it is read back from its record, which is what is kept of it: that puts right the order
    // of the faces round an edge, and leaves a loop that bounds nothing. On a copy: making the
    // record adds the trims a body lacks
    let sound = |body: &Body| {
        let (record, _) = body.copy()?.to_record()?;
        let (kept, _) = Body::from_record(&record, true)?;
        Ok::<_, Error>(kept.check(CheckLevel::Geometry)?.is_valid())
    };
    Ok(sound(whole)? || !sound(taken)?)
}

/// `a` op `b` where solids of one of them touch, as the module says. `None` where none do, or a
/// step is refused: the boolean of the two bodies as they are answers.
///
/// # Errors
/// The cancellation, and the session running out of fuel.
pub(super) fn few_at_a_time(
    a: &Body,
    b: &Body,
    op: BooleanOp,
    contract: Contract,
) -> Result<Option<Taken>> {
    // every boolean asks this first, so it only counts the regions of material
    let several = |body: &Body| !body.is_poisoned() && read_locked(body, |b| solids_in(b) > 1);
    if !several(a) && !several(b) {
        return Ok(None);
    }
    match steps(a, b, op, contract) {
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => Err(e),
        Ok(done) => Ok(done),
        Err(_) => Ok(None),
    }
}

fn steps(a: &Body, b: &Body, op: BooleanOp, contract: Contract) -> Result<Option<Taken>> {
    let (Some(of_a), Some(of_b)) = (Solids::of(a, false)?, Solids::of(b, false)?) else {
        return Ok(None);
    };
    if !of_a.face_to_face && !of_b.face_to_face {
        return Ok(None);
    }
    let ((met_a, clear_a), (met_b, clear_b)) = (of_a.beside(&of_b), of_b.beside(&of_a));
    if met_a.is_empty() || met_b.is_empty() {
        return Ok(None);
    }
    let mut left: Vec<Body> = Vec::new();
    if op != BooleanOp::Intersect && !clear_a.is_empty() {
        let Some(clear) = of_a.bodies(a, &[clear_a])? else {
            return Ok(None);
        };
        left.extend(clear);
    }
    if op == BooleanOp::Union {
        if !clear_b.is_empty() {
            let Some(clear) = of_b.bodies(b, &[clear_b])? else {
                return Ok(None);
            };
            left.extend(clear);
        }
        let singly = |met: Vec<usize>| met.into_iter().map(|i| vec![i]).collect::<Vec<_>>();
        let (Some(ours), Some(theirs)) = (
            of_a.bodies(a, &singly(met_a))?,
            of_b.bodies(b, &singly(met_b))?,
        ) else {
            return Ok(None);
        };
        let Some(joined) = united(ours, theirs, contract)? else {
            return Ok(None);
        };
        left.extend(joined);
    } else {
        let (Some(ours), Some(theirs)) = (
            of_a.bodies(a, &of_a.apart(&met_a))?,
            of_b.bodies(b, &of_b.apart(&met_b))?,
        ) else {
            return Ok(None);
        };
        for one in ours {
            if op == BooleanOp::Subtract {
                let mut rest = Some(one);
                for tool in &theirs {
                    let Some(at) = rest else { break };
                    rest = boolean_as_one(at, tool.copy()?, op, contract)?;
                }
                left.extend(rest);
            } else {
                for other in &theirs {
                    left.extend(boolean_as_one(one.copy()?, other.copy()?, op, contract)?);
                }
            }
        }
    }
    if left.is_empty() {
        return Ok(Some(Taken(None)));
    }
    Ok(set_side_by_side(&left, contract)?.map(|made| Taken(Some(made))))
}

/// `bodies` put in one body, each solid with its hollows one of it, and those bodies left empty.
/// `None` where what comes out holds more or less than they did.
///
/// # Errors
/// [`Error::NotSolid`] where it has more or fewer solids; those of [`finished`] and of making its
/// record.
fn set_side_by_side(bodies: &[Body], contract: Contract) -> Result<Option<Body>> {
    let apart = volumes(bodies)?.iter().sum::<f64>();
    let done = run("touching_solids", |k| {
        let breps: Vec<Brep> = bodies.iter().map(|b| b.take_held().0).collect();
        let solids: usize = breps.iter().map(solids_in).sum();
        let r = sm::combine_disjoint_breps(k, breps)?;
        // set side by side, one can be taken for a hollow of another it touches
        if solids_in(&r) != solids {
            return Ok(Done::Refused(Error::NotSolid));
        }
        finished(k, r, Expect::SOLID, contract)
    })?;
    let Some(made) = result(done, Ok(None))? else {
        return Err(Error::Empty);
    };
    // a body no record can be made of could not be kept
    made.to_record()?;
    // (a solid's shell filed as a hollow of its neighbour takes its volume off)
    Ok(same_volume(made.volume(MEASURED)?, apart).then_some(made))
}

/// `done`, what an operation made of some solids of a body on their own, and its others, as one body; or
/// `whole`, what it makes of the body as it is, where that is as good ([`kept`]), and whether it is
/// that one.
///
/// # Errors
/// Those of putting them in one body, where `whole` is refused or does not hold as much.
pub(crate) fn together(
    done: &[Body],
    contract: Contract,
    whole: impl FnOnce() -> Result<Body>,
) -> Result<(Body, bool)> {
    let apart = set_side_by_side(done, contract)?.ok_or(Error::NotSolid)?;
    let solids = read_locked(&apart, |b| solids_in(b));
    let whole = || {
        let whole = whole()?;
        // one left full can have grown together with one it touches
        if read_locked(&whole, |b| solids_in(b)) != solids {
            return Err(Error::NotSolid);
        }
        Ok(Some(whole))
    };
    let (made, is_whole) = kept_or_whole(Taken(Some(apart)), whole)?;
    Ok((made.ok_or(Error::Empty)?, is_whole))
}

/// The picks of an operation on some edges of a body that are on the body `run` is given in
/// [`where_picked`]: one of its touching solids, or all of it.
#[derive(Default)]
pub(crate) struct Picks {
    /// The edges, by index in that body's own list, and the place of each among those picked.
    pub(crate) edges: Vec<usize>,
    pub(crate) places: Vec<usize>,
    /// The vertices, in the same way.
    pub(crate) vertices: Vec<usize>,
    pub(crate) corners: Vec<usize>,
    /// Whether that body is one of several solids.
    pub(crate) alone: bool,
}

/// What is picked of a body for [`where_picked`]: edges and vertices through `order`, or by their index
/// in the body's own lists.
pub(crate) struct Wanted<'a> {
    pub(crate) order: Option<&'a crate::Order>,
    pub(crate) edges: &'a [usize],
    pub(crate) vertices: &'a [usize],
    /// Whether all of it must be on one solid, as the edges of one chain are.
    pub(crate) on_one: bool,
}

/// What `run` makes of the solids of `body` that hold the edges and vertices `wanted`, each on its own, where two of its solids touch at
/// faces. `body` takes them, put back beside its other solids; or what `run` makes of the whole
/// body, where that is as good ([`kept`]). What `run` gave of each comes back with the picks it had.
/// `before_taken` is given the body put together of the solids, where that is the one kept, before
/// `body` takes it. `None`, `body` untouched, where no solids touch, a pick is on none or on two of
/// them, or they are not bodies of their own.
///
/// # Errors
/// Those of `run` on one of the solids, those of `before_taken`, and [`Error::ChangedMeanwhile`] where `body` changed while
/// this was built.
pub(crate) fn where_picked<T>(
    body: &Body,
    wanted: &Wanted<'_>,
    contract: Contract,
    run: impl Fn(&Body, &Picks) -> Result<T>,
    before_taken: impl FnOnce(&Body) -> Result<()>,
) -> Result<Option<Vec<(Picks, T)>>> {
    let &Wanted {
        order,
        edges,
        vertices,
        on_one,
    } = wanted;
    if edges.is_empty() || body.is_poisoned() || !read_locked(body, |b| solids_in(b) > 1) {
        return Ok(None);
    }
    let ends = |e: &Error| matches!(e, Error::Cancelled | Error::OutOfFuel { .. });
    let seen = body.edits_now();
    let own = body.own_order();
    let named = order.unwrap_or(&own);
    let (picked, rest) = match taken_out(body, named, edges) {
        Ok(Some(taken)) => taken,
        Err(e) if ends(&e) => return Err(e),
        Ok(None) | Err(_) => return Ok(None),
    };
    if on_one && picked.len() != 1 {
        return Ok(None);
    }
    let (picked, lists): (Vec<Body>, Vec<crate::Order>) = picked.into_iter().unzip();
    let Some(shares) = shared_out(named, &lists, edges, vertices, true) else {
        return Ok(None);
    };
    let mut done = Vec::new();
    for (picks, solid) in shares.into_iter().zip(&picked) {
        let made = run(solid, &picks)?;
        done.push((picks, made));
    }
    let bodies: Vec<Body> = picked.into_iter().chain(rest).collect();
    let mut of_whole = None;
    let made = together(&bodies, contract, || {
        let (copy, copied) = body.copy_with_order(named)?;
        let list = copy.own_order();
        let picks = shared_out(&copied, std::slice::from_ref(&list), edges, vertices, false)
            .and_then(|mut all| all.pop())
            .ok_or(Error::Argument)?;
        let made = run(&copy, &picks)?;
        of_whole = Some((picks, made));
        Ok(copy)
    });
    let (made, is_whole) = match made {
        Ok(made) => made,
        Err(e) if ends(&e) => return Err(e),
        Err(_) => return Ok(None),
    };
    // nothing after `body` has taken it can be refused or cancelled
    if !is_whole {
        before_taken(&made)?;
    }
    if !body.take_from_unchanged(&made, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(match of_whole {
        Some(all) if is_whole => vec![all],
        _ => done,
    }))
}

/// The solids of `body` with the `edges` named through `order`, each as a body of its own with its lists
/// in the ids of `body` ([`Solids::bodies_named`]), and all its others as one body. `None` where no two solids touch at faces, an edge is on
/// none or on two of them, or they are not bodies of their own.
fn taken_out(
    body: &Body,
    order: &crate::Order,
    edges: &[usize],
) -> Result<Option<(Vec<Named>, Option<Body>)>> {
    let Some(solids) = Solids::of(body, true)?.filter(|s| s.face_to_face) else {
        return Ok(None);
    };
    let on = read_body("touching_solids", body, |_, b| {
        let mut on: Vec<usize> = Vec::new();
        for &i in edges {
            let Some(&e) = order.edges.get(i).filter(|e| b.edge_list().contains(e)) else {
                return Ok(None);
            };
            let beside = edge::faces(b, e, None)?;
            let has = |of: &Vec<FaceId>| beside.iter().any(|f| of.contains(f));
            let Some((n, _)) = only_one(solids.faces.iter().map(|of| has(of).then_some(0))) else {
                return Ok(None);
            };
            if !on.contains(&n) {
                on.push(n);
            }
        }
        Ok(Some(on))
    })?;
    let Some(on) = on else {
        return Ok(None);
    };
    let others: Vec<usize> = (0..solids.faces.len())
        .filter(|i| !on.contains(i))
        .collect();
    let mut sets: Vec<Vec<usize>> = on.into_iter().map(|i| vec![i]).collect();
    let picked = sets.len();
    if !others.is_empty() {
        sets.push(others);
    }
    let Some(mut bodies) = solids.bodies_named(body, &sets)? else {
        return Ok(None);
    };
    let rest = if bodies.len() > picked {
        bodies.pop().map(|(rest, _)| rest)
    } else {
        None
    };
    for (one, _) in &bodies {
        // several read as one, joined at an edge
        if read_body("touching_solids", one, |k, b| touches_itself(k, b))? {
            return Ok(None);
        }
        // a solid's shell filed as a hollow of one it touches is no hollow
        let hollow = read_locked(one, |b| b.regions().iter().count() > 2);
        if hollow && !one.check(CheckLevel::Geometry)?.is_valid() {
            return Ok(None);
        }
    }
    Ok(Some((bodies, rest)))
}

/// The picks of `edges` and `vertices`, named through `order`, on each of the bodies with these
/// `lists` of their own, in the ids of `order`; `None` where one is on none or on more than one.
fn shared_out(
    order: &crate::Order,
    lists: &[crate::Order],
    edges: &[usize],
    vertices: &[usize],
    alone: bool,
) -> Option<Vec<Picks>> {
    let mut shares: Vec<Picks> = lists
        .iter()
        .map(|_| Picks {
            alone,
            ..Picks::default()
        })
        .collect();
    for (place, &i) in edges.iter().enumerate() {
        let e = order.edges.get(i)?;
        let (n, at) = only_one(lists.iter().map(|l| l.edges.iter().position(|x| x == e)))?;
        let picks = shares.get_mut(n)?;
        picks.edges.push(at);
        picks.places.push(place);
    }
    for (place, &i) in vertices.iter().enumerate() {
        let v = order.vertices.get(i)?;
        let (n, at) = only_one(lists.iter().map(|l| l.vertices.iter().position(|x| x == v)))?;
        let picks = shares.get_mut(n)?;
        picks.vertices.push(at);
        picks.corners.push(place);
    }
    Some(shares)
}

/// The place and the value of the one of `found` that is there; `None` for none or more.
fn only_one(found: impl Iterator<Item = Option<usize>>) -> Option<(usize, usize)> {
    let mut there = found.enumerate().filter_map(|(n, at)| Some((n, at?)));
    let one = there.next()?;
    there.next().is_none().then_some(one)
}

/// How finely the volumes compared are measured, relative to each.
const MEASURED: f64 = 1e-7;

fn volumes(bodies: &[Body]) -> Result<Vec<f64>> {
    bodies.iter().map(|b| b.volume(MEASURED)).collect()
}

/// The union of the single solids `ours` with the single solids `theirs`: two are joined where
/// the union of the one and the other is one solid, and with them all that are joined to
/// either. Solids that only touch solids of their own body stay apart from them. `None` where a
/// union gives nothing or drops one of the two, or the joined solids don't hold what the solids do:
/// all of them, less what each of the one has in common with each of the other, which the union of
/// the two gives.
#[allow(
    clippy::float_arithmetic,
    reason = "a check of measured volumes, no geometry made"
)]
fn united(ours: Vec<Body>, theirs: Vec<Body>, contract: Contract) -> Result<Option<Vec<Body>>> {
    let first = ours.len();
    let solids: Vec<Body> = ours.into_iter().chain(theirs).collect();
    let union = |a: Body, b: &Body| boolean_as_one(a, b.copy()?, BooleanOp::Union, contract);
    let mut joins: Vec<(usize, usize)> = Vec::new();
    let alone = volumes(&solids)?;
    let mut held: f64 = alone.iter().sum();
    for ((i, a), of_a) in solids.iter().enumerate().zip(&alone).take(first) {
        for ((j, b), of_b) in solids.iter().enumerate().zip(&alone).skip(first) {
            let Some(both) = union(a.copy()?, b)? else {
                return Ok(None);
            };
            // a union that dropped the smaller of the two whole looks like one that holds it in
            // the larger: what they have in common tells the two apart
            let (common, all) = in_common(*of_a, *of_b, both.volume(MEASURED)?);
            if all {
                let shared = boolean_as_one(a.copy()?, b.copy()?, BooleanOp::Intersect, contract)?;
                let shared = volumes(shared.as_slice())?.iter().sum::<f64>();
                if !same_volume(common, shared) {
                    return Ok(None);
                }
            }
            held -= common;
            if both.solid_count()? == 1 {
                joins.push((i, j));
            }
        }
    }
    let mut done: Vec<Body> = Vec::new();
    let mut taken: Vec<usize> = Vec::new();
    for (i, solid) in solids.iter().enumerate() {
        if taken.contains(&i) {
            continue;
        }
        let mut here = vec![i];
        let mut joined = solid.copy()?;
        while let Some((next, other)) = joins
            .iter()
            .flat_map(|&(i, j)| [(i, j), (j, i)])
            .find(|(from, to)| here.contains(from) && !here.contains(to))
            .and_then(|(_, to)| solids.get(to).map(|b| (to, b)))
        {
            let Some(both) = union(joined, other)? else {
                return Ok(None);
            };
            joined = both;
            here.push(next);
        }
        taken.extend(here);
        done.push(joined);
    }
    let joined = volumes(&done)?.iter().sum::<f64>();
    Ok(same_volume(joined, held).then_some(done))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boolean::boolean;
    use crate::{make_box, make_cone, make_cylinder, make_sphere, make_torus};
    use solidcore::topology::brep::p3::brep_copy;

    /// Round bodies about z that reach past z = 0 and z = -10 or open at z = 0, by name.
    fn rounds() -> [(&'static str, Body); 4] {
        [
            ("cylinder", make_cylinder([0.0, 0.0, -15.0], 8.0, 30.0)),
            ("cone", make_cone([0.0, 0.0, -15.0], 5.0, 11.0, 30.0)),
            ("sphere", make_sphere([0.0; 3], 8.0)),
            ("torus", make_torus([0.0; 3], 9.0, 3.0)),
        ]
        .map(|(name, body)| (name, body.unwrap()))
    }

    fn made(a: Body, b: Body, op: BooleanOp) -> Body {
        boolean(a, b, op).unwrap().unwrap()
    }

    /// How many solids `body` has, and whether two of them touch at faces.
    fn solids_and_touch(body: &Body) -> (usize, bool) {
        let solids = read_body("touching_solids", body, |k, b| {
            let faces = faces_of_solids(b, false)?.unwrap();
            let (boxes, face_to_face) = group_boxes(k, b, &faces)?;
            Ok(Some(Solids {
                faces,
                boxes,
                face_to_face,
            }))
        });
        let solids = solids.unwrap().unwrap();
        (solids.faces.len(), solids.face_to_face)
    }

    /// solidcraft#44480: a plug in the hole it fills touches the wall of the hole, whichever of the
    /// two comes first.
    #[test]
    fn a_round_plug_and_the_hole_round_it_touch() {
        let block = || make_box([-20.0, -20.0, -10.0], [40.0, 40.0, 10.0]).unwrap();
        for (name, round) in rounds() {
            let hole = made(block(), round.copy().unwrap(), BooleanOp::Subtract);
            let plug = made(round, block(), BooleanOp::Intersect);
            for both in [[&hole, &plug], [&plug, &hole]] {
                let mut k = Kernel::default();
                let parts = both.map(|b| brep_copy(&mut k, &b.kernel()).unwrap());
                let body = Body::from_kernel(
                    sm::combine_disjoint_breps(&mut k, parts.into_iter().collect()).unwrap(),
                );
                assert_eq!(solids_and_touch(&body), (2, true), "{name}");
            }
        }
    }

    /// `body` slit in two by a gap of 1 that runs across the x and y axes, so that the boxes of the
    /// halves overlap.
    fn slit(body: Body) -> Body {
        let gap = make_box([-50.0, -0.5, -50.0], [100.0, 1.0, 100.0]).unwrap();
        gap.transform(&[
            [0.8, -0.6, 0.0, 0.0],
            [0.6, 0.8, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
        .unwrap();
        made(body, gap, BooleanOp::Subtract)
    }

    /// solidcraft#44480: the two halves of a round body lie on one round surface, but their faces
    /// there face the same way, so they do not touch.
    #[test]
    fn the_halves_of_a_slit_round_body_do_not_touch() {
        for (name, round) in rounds() {
            assert_eq!(solids_and_touch(&slit(round)), (2, false), "{name}");
        }
    }

    /// The same of a ring whose tube reaches past its axis: which side its faces are on is not
    /// asked there, and the halves count as touching.
    #[test]
    fn the_halves_of_a_ring_with_no_hole_count_as_touching() {
        let ring = make_torus([0.0; 3], 4.0, 2.0).unwrap();
        let (_, order) = ring.to_record().unwrap();
        crate::offset::offset_faces(&ring, &order, &[0], 3.0).unwrap();
        assert_eq!(solids_and_touch(&slit(ring)), (2, true));
    }
}
