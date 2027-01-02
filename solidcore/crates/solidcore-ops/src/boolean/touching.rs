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
//! Where the boolean of the bodies as they are builds a valid body that holds as much, it is the one
//! kept ([`kept`]).

use std::cell::Cell;
use std::collections::BTreeMap;

use solidcore::boolean::apart::{boxes_meet, group_boxes, in_common, same_volume};
use solidcore::boolean::api_brep as sm;
use solidcore::geom::extent3d::Extent3d;
use solidcore::kernel::Kernel;
use solidcore::mass::enclosure::{faces_volume_sign_within_cells, VolumeSign};
use solidcore::query::api_queries::brep_is_closed_touching_solids;
use solidcore::topology::brep::p2::ArenaNotifyState;
use solidcore::topology::brep::p3::{brep_copy, delete_face, DeleteFaceOptions};
use solidcore::topology::face::p2::face_side_regions;
use solidcore::topology::face::p4::edges;
use solidcore::topology::topology_traverser::Marks;
use solidcore::topology::{EdgeId, FaceId, RegionId};
use solidcore::{Brep, Result as KernelResult};

use super::{boolean_as_one, finished, result, BooleanOp, Done};
use crate::body::{Body, Contract, Expect};
use crate::check::CheckLevel;
use crate::session::{read_body, read_locked, run};
use crate::{Error, Result};

/// The faces of each solid of `b`, in the order of its faces. `None` where a face lies between
/// two solids, which are then not bodies of their own, one of several solids has a hollow, or one
/// is several joined at an edge.
fn faces_of_solids(b: &Brep) -> KernelResult<Option<Vec<Vec<FaceId>>>> {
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
    if solids.len() > 1 {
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

/// `b` without the faces `others`, their edges and their vertices. The regions on a deleted face's
/// two sides become one: `keep` where it is one of them, else the kernel's choice (an empty one).
pub(crate) fn without(
    k: &mut Kernel,
    b: &mut Brep,
    others: &[FaceId],
    keep: Option<RegionId>,
) -> KernelResult<()> {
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
                region_to_keep: keep,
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

/// The solids of a body: their faces, and a box round each.
struct Solids {
    faces: Vec<Vec<FaceId>>,
    boxes: Vec<Option<Extent3d>>,
    /// Whether two of them touch at a face of each.
    face_to_face: bool,
}

impl Solids {
    /// Those of `body`, or `None` where they are not bodies of their own, or two touch at faces
    /// and one of the solids is not proved to face out.
    fn of(body: &Body) -> Result<Option<Self>> {
        read_body("touching_solids", body, |k, b| {
            let Some(faces) = faces_of_solids(b)? else {
                return Ok(None);
            };
            let (boxes, face_to_face) = group_boxes(k, b, &faces)?;
            // (#39345) a STEP file's body can hold a solid inside out beside sound ones. The
            // boolean of the whole body sets it right; taken alone it would be kept as it is,
            // and its volume taken off the others' in the check of the result
            if face_to_face {
                let mut read = brep_copy(k, b)?;
                for solid in &faces {
                    let cells = SIGN_CELLS.max(solid.len().saturating_mul(SIGN_CELLS_PER_FACE));
                    if !matches!(
                        faces_volume_sign_within_cells(k, &mut read, solid, cells)?,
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
        let breps = read_body("touching_solids", body, |k, b| {
            let mut breps: Vec<Brep> = Vec::new();
            for set in sets {
                k.check_cancelled("touching_solids")?;
                let others: Vec<FaceId> = self
                    .faces
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| !set.contains(i))
                    .flat_map(|(_, f)| f.iter().copied())
                    .collect();
                let mut one = brep_copy(k, b)?;
                without(k, &mut one, &others, None)?;
                if solids_in(&one) != set.len() {
                    return Ok(None);
                }
                breps.push(one);
            }
            Ok(Some(breps))
        })?;
        Ok(breps.map(|breps| breps.into_iter().map(|b| Body::held(b, None)).collect()))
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
    let Some(Taken(taken)) = taken else {
        return whole();
    };
    let (note, failed) = (crate::session::note(), crate::session::failed_so_far());
    let agreed = whole().and_then(|whole| Ok((agree(whole.as_ref(), taken.as_ref())?, whole)));
    match agreed {
        Ok((true, whole)) => Ok(whole),
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => Err(e),
        Ok((false, _)) | Err(_) => {
            crate::session::note_back(note);
            crate::session::failure_back(failed);
            KEPT.with(|n| n.set(n.get().wrapping_add(1)));
            Ok(taken)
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
    let of_several = (several(a), several(b));
    if of_several == (false, false) {
        return Ok(None);
    }
    match steps(a, b, of_several, op, contract) {
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => Err(e),
        Ok(done) => Ok(done),
        Err(_) => Ok(None),
    }
}

/// Those of `body` where two of them touch at faces.
fn face_to_face(body: &Body) -> Result<Option<Solids>> {
    Ok(Solids::of(body)?.filter(|solids| solids.face_to_face))
}

/// [`few_at_a_time`], with whether each of the two bodies has several solids.
fn steps(
    a: &Body,
    b: &Body,
    of_several: (bool, bool),
    op: BooleanOp,
    contract: Contract,
) -> Result<Option<Taken>> {
    // No two solids of a body of one touch, so the other body's tell alone whether any do. Only
    // then is the one solid asked for its box, which takes one of each of its faces (#33108).
    let (of_a, of_b) = match of_several {
        (false, _) => match face_to_face(b)? {
            Some(of_b) => (Solids::of(a)?, Some(of_b)),
            None => return Ok(None),
        },
        (_, false) => match face_to_face(a)? {
            Some(of_a) => (Some(of_a), Solids::of(b)?),
            None => return Ok(None),
        },
        _ => (Solids::of(a)?, Solids::of(b)?),
    };
    let (Some(of_a), Some(of_b)) = (of_a, of_b) else {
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
    let apart = volumes(&left)?.iter().sum::<f64>();
    let done = run("touching_solids", |k| {
        let breps: Vec<Brep> = left.iter().map(|b| b.take_held().0).collect();
        let solids: usize = breps.iter().map(solids_in).sum();
        let r = sm::combine_disjoint_breps(k, breps)?;
        // set side by side, one can be taken for a hollow of another it touches
        if solids_in(&r) != solids {
            return Ok(Done::Refused(Error::NotSolid));
        }
        finished(k, r, Expect::SOLID, contract)
    })?;
    let Some(made) = result(done, Ok(None))? else {
        return Ok(Some(Taken(None)));
    };
    // a body no record can be made of could not be kept
    made.to_record()?;
    // (a solid's shell filed as a hollow of its neighbour takes its volume off)
    Ok(same_volume(made.volume(MEASURED)?, apart).then_some(Taken(Some(made))))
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
            let faces = faces_of_solids(b)?.unwrap();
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
