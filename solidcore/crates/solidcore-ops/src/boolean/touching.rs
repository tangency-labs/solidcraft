//! Not upstream (tangency-labs/solidcraft#39345): a boolean of a body whose solids touch, one
//! solid at a time.
//!
//! A body can hold several solids side by side with faces on one another: a STEP file's stacked
//! boxes. Where a tool crosses the plane they meet in, the kernel's boolean gets two edges in one
//! place, one of each solid, and may pair a face of the one with the edge of the other. What came
//! out then depended on the order the solids were listed in: a refusal, an open body, or a body
//! without some of the material. One solid alone has no such edges, and what the operation leaves
//! of a set is what it leaves of its members: `(A + B) - T = (A - T) + (B - T)`, and the same for
//! what is in both. The results lie side by side as the solids did
//! ([`sm::combine_disjoint_breps`]). A union joins each solid the other operand meets to it, and
//! leaves the rest.
//!
//! Bodies of one solid, and of solids proved apart, are not taken here.

use std::collections::BTreeMap;

use solidcore::boolean::apart::proved_apart;
use solidcore::boolean::api_brep as sm;
use solidcore::kernel::Kernel;
use solidcore::topology::brep::p2::ArenaNotifyState;
use solidcore::topology::brep::p3::{brep_copy, delete_face, DeleteFaceOptions};
use solidcore::topology::face::p2::face_side_regions;
use solidcore::topology::topology_traverser::Marks;
use solidcore::topology::{FaceId, RegionId};
use solidcore::{Brep, Result as KernelResult};

use super::{boolean_as_one, finished, result, BooleanOp};
use crate::body::{Body, Contract, Expect};
use crate::session::{read_body, read_locked, run};
use crate::{Error, Result};

/// The faces of each solid of `b`, in the order of its faces. `None` where a face lies between
/// two solids, which are then not bodies of their own.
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
    Ok(Some(faces))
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

/// The solids of `body`, each a body of its own, where two of them are not proved apart. `None`
/// for any other body.
fn touching_solids(body: &Body) -> Result<Option<Vec<Body>>> {
    if body.solid_count()? < 2 {
        return Ok(None);
    }
    let Some(solids) = read_body("touching_solids", body, |k, b| {
        let Some(faces) = faces_of_solids(b)? else {
            return Ok(None);
        };
        let mut solids: Vec<Brep> = Vec::new();
        for (i, _) in faces.iter().enumerate() {
            let others: Vec<FaceId> = faces
                .iter()
                .enumerate()
                .filter(|&(j, _)| j != i)
                .flat_map(|(_, f)| f.iter().copied())
                .collect();
            let mut one = brep_copy(k, b)?;
            without(k, &mut one, &others)?;
            solids.push(one);
        }
        for (i, a) in solids.iter().enumerate() {
            for b in solids.iter().skip(i + 1) {
                if !proved_apart(k, a, b)? {
                    return Ok(Some(solids));
                }
            }
        }
        Ok(None)
    })?
    else {
        return Ok(None);
    };
    Ok(Some(
        solids.into_iter().map(|b| Body::held(b, None)).collect(),
    ))
}

/// Whether `a` and `b` are proved apart.
fn apart(a: &Body, b: &Body) -> Result<bool> {
    read_body("touching_solids", a, |k, a| {
        read_locked(b, |b| proved_apart(k, a, b))
    })
}

/// `a` op `b` where the solids of one of them touch, as the module says. `None` where neither
/// body's do, or a step gives nothing or is refused: the boolean of the two bodies as they are
/// answers.
///
/// # Errors
/// The cancellation, and the session running out of fuel.
pub(super) fn one_by_one(
    a: &Body,
    b: &Body,
    op: BooleanOp,
    contract: Contract,
) -> Result<Option<Option<Body>>> {
    match steps(a, b, op, contract) {
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => Err(e),
        Ok(done) => Ok(done),
        Err(_) => Ok(None),
    }
}

fn steps(a: &Body, b: &Body, op: BooleanOp, contract: Contract) -> Result<Option<Option<Body>>> {
    let (of_a, of_b) = (touching_solids(a)?, touching_solids(b)?);
    if of_a.is_none() && of_b.is_none() {
        return Ok(None);
    }
    let whole = |of: Option<Vec<Body>>, body: &Body| match of {
        Some(solids) => Ok(solids),
        None => body.copy().map(|one| vec![one]),
    };
    let (of_a, of_b) = (whole(of_a, a)?, whole(of_b, b)?);
    let mut left: Vec<Body> = Vec::new();
    match op {
        BooleanOp::Subtract => {
            for solid in of_a {
                let mut rest = Some(solid);
                for tool in &of_b {
                    let Some(at) = rest else { break };
                    rest = if apart(&at, tool)? {
                        Some(at)
                    } else {
                        boolean_as_one(at, tool.copy()?, op, contract)?
                    };
                }
                left.extend(rest);
            }
        }
        BooleanOp::Intersect => {
            for solid in &of_a {
                for tool in &of_b {
                    if !apart(solid, tool)? {
                        left.extend(boolean_as_one(solid.copy()?, tool.copy()?, op, contract)?);
                    }
                }
            }
        }
        BooleanOp::Union => {
            left = of_a;
            for tool in of_b {
                let mut joined = tool;
                let mut clear = Vec::new();
                for solid in left {
                    if apart(&solid, &joined)? {
                        clear.push(solid);
                        continue;
                    }
                    let Some(both) = boolean_as_one(solid, joined, op, contract)? else {
                        return Ok(None);
                    };
                    joined = both;
                }
                clear.push(joined);
                left = clear;
            }
        }
    }
    if left.len() < 2 {
        return Ok(Some(left.pop()));
    }
    let done = run("touching_solids", |k| {
        let breps = left.iter().map(|b| b.take_held().0).collect();
        let r = sm::combine_disjoint_breps(k, breps)?;
        finished(k, r, Expect::SOLID, contract)
    })?;
    result(done, Ok(None)).map(Some)
}
