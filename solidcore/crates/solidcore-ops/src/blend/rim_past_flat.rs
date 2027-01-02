//! Not upstream (tangency-labs/solidcraft#45171): the chamfer of a circular rim that runs past
//! its flat face onto a round at the flat's edge, built as the cut by the chamfer's cone. The
//! blend executives carry the chamfer onto the round as they roll a ball, which takes too much
//! off, or refuse it. The kernel decides where that happens and lays out the cone and the faces
//! it may end on ([`solidcore::blend::rim_cone::past_flat`]); this turns the cone's section
//! about the axis, checks that the part's material within it is bounded by those faces alone,
//! and cuts it. Edges asked with such a rim are chamfered first, as a chamfer of their own.

use solidcore::blend::rim_cone::past_flat::{may_run_past, plan, PastFlat, Pick};
use solidcore::geom::attribute::{ids, Attribute, AttributeHandlers, Behavior};
use solidcore::surface::procedural_blend::chamfer::ChamferSize;
use solidcore::topology::{Brep, FaceId};
use solidcore::EntityRef;

use super::rim_cone::{picked, tool};
use super::{
    blend_expect, done, first_faces, index_repeated, side_size, solids_and_shells, stops, Along,
    Blended,
};
use crate::body::{Body, Contract, Expect, FinishJudge};
use crate::boolean::boolean;
use crate::session::{read_body, with_body};
use crate::{BooleanOp, ChamferSecond, Error, FitKind, Result, RoomReason};

/// The attribute id of [`Bounds`]: ops' own, below `ids::USER_1` (`-1..=-13` are used).
const BOUNDS_ID: u64 = ids::USER_1 - 14;

/// The attribute id of [`OthersMade`], below [`BOUNDS_ID`].
const OTHERS_MADE_ID: u64 = ids::USER_1 - 15;

/// The rims (by place in the plan) whose cone may end on a face, put on it before the cuts and
/// handed on through every split and copy.
#[derive(Debug, Clone, PartialEq)]
struct Bounds(Vec<usize>);

impl AttributeHandlers for Bounds {}

/// A face made by the chamfer of the edges asked beside the rims, so it is found again once the
/// rims are cut.
#[derive(Debug, Clone, PartialEq)]
struct OthersMade;

impl AttributeHandlers for OthersMade {}

/// The sizes a chamfer was asked by.
#[derive(Clone, Copy)]
pub(super) enum Sizes<'a> {
    /// Each edge's own distance, alike on both its faces.
    Each(&'a [f64]),
    /// The first distance along the face `along` names, the second size as given.
    Sides {
        along: Along<'a>,
        distance: f64,
        second: ChamferSecond,
    },
}

/// The edges asked that are no such rim's, on the copy the rims are cut from.
pub(super) struct Others<'a> {
    /// Their places among the edges asked.
    pub(super) asked: &'a [usize],
    /// Their places in the copy's native edge list.
    pub(super) edges: &'a [usize],
    /// The face each one's first distance is along, by its place in the copy's native face list;
    /// empty for [`Sizes::Each`].
    pub(super) along: &'a [usize],
}

/// What the kernel planned on a copy of the body.
struct Planned {
    snapshot: Body,
    seen: u64,
    rims: Vec<PastFlat>,
    expect: Expect,
    asked: Vec<usize>,
    edges: Vec<usize>,
    along: Vec<usize>,
}

/// The chamfer of `body`'s edges `edges` (through `order`, or the body's own edge order) of
/// `sizes`, where one of the rims they go round runs past its flat onto a round
/// ([`plan`]). Each such rim is the cut by its cone, on what the chamfer of the other edges
/// (`others`, built on a copy of `body`) left. `None`, `body` untouched, where there is no such
/// rim, or where the part stands over the flat within a rim's cone (a face that rises before it
/// falls away). A read of `body` ([`may_run_past`]) comes first, so any other chamfer costs no copy.
///
/// # Errors
/// Once a rim is planned, `body` untouched: [`Error::TooLarge`] (no size named, why
/// [`RoomReason::RailLeavesFace`], where the flat ends) where its cone meets anything but the
/// rim's wall, the flat and the faces that fall away from it smoothly, or cuts the part in two;
/// what `others` is refused for; [`Error::Unsupported`] where a boolean gives nothing. The
/// kernel's errors from the revolve, the booleans and the checks; the contract's refusals;
/// [`Error::ChangedMeanwhile`] where another call changed `body` meanwhile.
pub(super) fn chamfer_past_the_flat(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    sizes: Sizes<'_>,
    contract: Contract,
    judge: Option<FinishJudge>,
    others: impl FnOnce(&Body, Others<'_>) -> Result<Blended>,
) -> Result<Option<Blended>> {
    if index_repeated(edges) {
        return Ok(None);
    }
    // what cannot be read or planned is no plan: the blend goes on as before
    let planned = match planned(body, order, edges, sizes, contract) {
        Err(e) if stops(&e) => return Err(e),
        Err(_) | Ok(None) => return Ok(None),
        Ok(Some(planned)) => planned,
    };
    let Planned {
        snapshot,
        seen,
        rims,
        expect,
        asked,
        edges: places,
        along,
    } = planned;
    let mut dropped = vec![false; edges.len()];
    if !places.is_empty() {
        let made = others(
            &snapshot,
            Others {
                asked: &asked,
                edges: &places,
                along: &along,
            },
        )?;
        for (&i, &gone) in asked.iter().zip(&made.dropped) {
            if let Some(d) = dropped.get_mut(i) {
                *d = gone;
            }
        }
        with_body("chamfer_past_the_flat", &snapshot, |_, b| {
            let faces = b.face_list().to_vec();
            for f in made.made.iter().filter_map(|&i| faces.get(i).copied()) {
                b.add_attribute(
                    EntityRef::Face(f),
                    Attribute::application(OTHERS_MADE_ID, Behavior::Copy, OthersMade),
                )?;
            }
            Ok(Ok::<_, Error>(()))
        })??;
    }
    let mut out = snapshot;
    for (i, rim) in rims.iter().enumerate() {
        out = match cut(out, i, rim)? {
            Some(cut) => cut,
            None => return Ok(None),
        };
    }
    let made = with_body("chamfer_past_the_flat", &out, |k, b| {
        if let Err(e) = done(k, b, expect.judged_by(judge), contract)? {
            return Ok(Err(e));
        }
        let mut made = Vec::new();
        for (i, &f) in b.face_list().iter().enumerate() {
            let mut ours = marked(b, f, OTHERS_MADE_ID);
            for rim in &rims {
                ours = ours || rim.cone.is_cone_face(b, f)?;
            }
            if ours {
                made.push(i);
            }
        }
        without_marks(b)?;
        Ok(Ok(made))
    })??;
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(Blended {
        dropped,
        holes: Vec::new(),
        made,
    }))
}

/// The rims planned on a copy of `body`, the faces their cones may end on marked there, and
/// where the other edges asked are in it. `None` where no rim is planned.
///
/// # Errors
/// The kernel's errors from the read, the copy and the plan.
fn planned(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    sizes: Sizes<'_>,
    contract: Contract,
) -> Result<Option<Planned>> {
    let size_of = |i: usize| match sizes {
        Sizes::Each(each) => each.get(i).map(|&d| ChamferSize::Distances([d, d])),
        Sizes::Sides {
            distance, second, ..
        } => Some(side_size(distance, second)),
    };
    let candidate = read_body("chamfer_past_the_flat", body, |k, b| {
        let edge_order = order.map_or_else(|| b.edge_list(), |o| o.edges.as_slice());
        let Some(picked) = picked(b, edge_order, edges) else {
            return Ok(Ok(false));
        };
        let reaches: Vec<_> = picked
            .iter()
            .enumerate()
            .filter_map(|(i, &e)| Some((e, size_of(i)?.right_wedge_reach())))
            .collect();
        Ok(Ok::<_, Error>(may_run_past(k, b, &reaches)?))
    })??;
    if !candidate {
        return Ok(None);
    }
    let (snapshot, copied_order, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    let laid_out = with_body("chamfer_past_the_flat", &snapshot, |k, b| {
        let edge_order = copied_order
            .as_ref()
            .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let Some(picked) = picked(b, &edge_order, edges) else {
            return Ok(Ok(None));
        };
        let firsts = match sizes {
            Sizes::Each(_) => None,
            Sizes::Sides { along, .. } => {
                match first_faces(k, b, copied_order.as_ref(), &picked, along)? {
                    Some(faces) if faces.len() == picked.len() => Some(faces),
                    _ => return Ok(Ok(None)),
                }
            }
        };
        let mut picks = Vec::new();
        for (i, &edge) in picked.iter().enumerate() {
            let Some(size) = size_of(i) else {
                return Ok(Ok(None));
            };
            picks.push(Pick {
                edge,
                first: firsts.as_ref().and_then(|faces| faces.get(i).copied()),
                size,
            });
        }
        let rims = plan(k, b, &picks)?;
        if rims.is_empty() {
            return Ok(Ok(None));
        }
        let expect = blend_expect(k, b, contract)?;
        // where the other edges are, and the faces their first distances are along
        let (mut asked, mut places, mut along) = (Vec::new(), Vec::new(), Vec::new());
        for (i, e) in picked.iter().enumerate() {
            if rims.iter().any(|rim| rim.picks.contains(&i)) {
                continue;
            }
            let Some(place) = b.edge_list().iter().position(|n| n == e) else {
                return Ok(Ok(None));
            };
            if let Some(faces) = &firsts {
                let first = faces.get(i);
                let Some(face) = b.face_list().iter().position(|n| Some(n) == first) else {
                    return Ok(Ok(None));
                };
                along.push(face);
            }
            asked.push(i);
            places.push(place);
        }
        for f in b.face_list().to_vec() {
            let of: Vec<usize> = rims
                .iter()
                .enumerate()
                .filter(|(_, rim)| rim.bounds.contains(&f))
                .map(|(i, _)| i)
                .collect();
            if !of.is_empty() {
                b.add_attribute(
                    EntityRef::Face(f),
                    Attribute::application(BOUNDS_ID, Behavior::Copy, Bounds(of)),
                )?;
            }
        }
        Ok(Ok::<_, Error>(Some((rims, expect, asked, places, along))))
    })??;
    Ok(laid_out.map(|(rims, expect, asked, edges, along)| Planned {
        snapshot,
        seen,
        rims,
        expect,
        asked,
        edges,
        along,
    }))
}

/// `part` less what the cone of `rim` (the plan's rim `i`) takes off it, once that is the
/// chamfer's alone: a ring no larger than the whole rim's on an endless flat, every face of it on
/// the cone or on a face the plan let the cone end on, the part left in as many pieces as it was.
///
/// # Errors
/// As [`chamfer_past_the_flat`] once a rim is planned.
fn cut(part: Body, i: usize, rim: &PastFlat) -> Result<Option<Body>> {
    let cone = &rim.cone;
    let too_large = || Error::TooLarge {
        size: 0.0,
        kind: FitKind::Distance,
        at: Some([rim.at.x, rim.at.y, rim.at.z]),
        face: None,
        why: Some(RoomReason::RailLeavesFace),
        builds: false,
        below: None,
    };
    let cutter = tool(cone)?;
    let Some(within) = boolean(part.copy()?, cutter.copy()?, BooleanOp::Intersect)? else {
        return Err(Error::Unsupported(
            "the cone of a chamfer past its flat holds none of the part",
        ));
    };
    let taken = within.volume(1e-8)?;
    // whether the ring is bounded by the cone and the marked faces alone; `None` where the part
    // is up to the section's top there, or more than the ring: it stands over the flat
    let alone = read_body("chamfer_past_the_flat", &within, |_, b| {
        let (mut on_cone, mut other) = (false, false);
        for &f in b.face_list() {
            if cone.is_cone_face(b, f)? {
                on_cone = true;
            } else if cone.is_over_the_flat(b, f)? {
                return Ok(None);
            } else if !bounds(b, f, i) {
                other = true;
            }
        }
        Ok(Some(on_cone && !other))
    })?;
    let fits = cone.takes_only_the_ring(taken);
    let Some(alone) = alone.filter(|_| fits || taken <= 0.0) else {
        return Ok(None);
    };
    if !(alone && fits) {
        return Err(too_large());
    }
    let pieces = solids_and_shells(&part)?;
    let Some(out) = boolean(part, cutter, BooleanOp::Subtract)? else {
        return Err(Error::Unsupported(
            "the cut of a chamfer past its flat leaves none of the part",
        ));
    };
    if solids_and_shells(&out)? != pieces {
        return Err(too_large());
    }
    Ok(Some(out))
}

/// Whether the plan's rim `i` may end on face `f` of `b` ([`Bounds`]).
fn bounds(b: &Brep, f: FaceId, i: usize) -> bool {
    b.entity_attributes(EntityRef::Face(f))
        .iter()
        .filter(|(_, a)| a.attribute_id() == BOUNDS_ID)
        .filter_map(|(_, a)| a.application_value::<Bounds>())
        .any(|of| of.0.contains(&i))
}

/// Whether face `f` of `b` carries an attribute `id`.
fn marked(b: &Brep, f: FaceId, id: u64) -> bool {
    b.entity_attributes(EntityRef::Face(f))
        .iter()
        .any(|(_, a)| a.attribute_id() == id)
}

/// Takes this module's marks off `b`'s faces.
fn without_marks(b: &mut Brep) -> solidcore::Result<()> {
    for f in b.face_list().to_vec() {
        let ours: Vec<_> = b
            .entity_attributes(EntityRef::Face(f))
            .iter()
            .filter(|(_, a)| matches!(a.attribute_id(), BOUNDS_ID | OTHERS_MADE_ID))
            .map(|&(handle, _)| handle)
            .collect();
        for handle in ours {
            b.remove_attribute(EntityRef::Face(f), handle)?;
        }
    }
    Ok(())
}
