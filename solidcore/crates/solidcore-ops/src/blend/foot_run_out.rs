//! Not upstream (tangency-labs/solidcraft#43894): a round or chamfer of a round post's foot refused
//! because its contact line leaves the floor past a corner of the opening the foot ends at. The
//! kernel plans it ([`solidcore::blend::foot_run_out`]: the section turned about the post's axis, and
//! the slabs of the part below and above the floor that are to be uniform prisms); here the
//! section is turned, the part below the floor moved up through it, and what the two share joined
//! to the part. The blend so ends at the walls of the opening, each only where it stands.

use solidcore::blend::foot_run_out::{plan, FootRunOut};
use solidcore::blend::run_out::{slab_is_prism, BackingSlab, SectionPiece};
use solidcore_record::{Loop2, Plane, Region2, Vec2};

use super::{
    blend_expect, done, marked_pieces, room, rounds_cross, run_out_kind, run_out_mark, slab_fill,
    solids_and_shells, without_run_out_marks, Blend, BlendOptions, Prism,
};
use crate::session::{read_body, with_body};
use crate::{Body, BooleanOp, Contract, Error, PointClass, Result};
use solidcore::{SolidError, Vec3};

/// What `part` has within `s`, where that is a uniform prism along the slab's normal.
///
/// # Errors
/// The kernel's, from the slab, the boolean and the test.
fn prism_within(part: &Body, s: &BackingSlab) -> Result<Option<Body>> {
    let r = |v: Vec3| solidcore_record::Vec3::new(v.x, v.y, v.z);
    let plane = Plane {
        origin: r(s.origin),
        x: r(s.x),
        y: r(s.y),
    };
    let rect = Region2 {
        outer: Loop2::polygon(&s.rect.map(|[a, b]| Vec2::new(a, b))),
        holes: Vec::new(),
    };
    let [lo, hi] = s.levels;
    let slab = crate::prism::extrude_planar_regions(&plane, &[rect], lo, hi)?;
    let Some(within) = crate::boolean::boolean(part.copy()?, slab, BooleanOp::Intersect)? else {
        return Ok(None);
    };
    Ok(read_body("blend_foot_run_out", &within, |k, b| slab_is_prism(k, b, s))?.then_some(within))
}

/// The strip behind a round's two faces, turned as its section is.
///
/// # Errors
/// The kernel's, from the turn.
fn turned_strip(p: &FootRunOut) -> Result<Option<Body>> {
    let (Some(strip), Some(about)) = (&p.strip, p.run.about) else {
        return Ok(None);
    };
    let a3 = |v: Vec3| [v.x, v.y, v.z];
    let profile: Vec<crate::sweep::Curve> = strip
        .iter()
        .filter_map(|piece| match *piece {
            SectionPiece::Line { start, end } => Some(crate::sweep::Curve::Line {
                start: a3(start),
                end: a3(end),
            }),
            SectionPiece::Arc { .. } => None,
        })
        .collect();
    crate::sweep::revolve(
        &profile,
        a3(about.origin),
        a3(about.direction),
        std::f64::consts::TAU,
        true,
    )
    .map(Some)
}

/// The blend of `kind` and one size `each` on the foot's arcs at `edges` of `body` (through
/// `order`), built as the module says. `body` takes the result; the faces the blend made, by index
/// in its face list. `None`, `body` untouched, where the kernel plans none, the part is no uniform
/// prism beside the floor, something stands in the blend's way, or a piece of the fill lies along
/// an arc that was not asked for.
///
/// # Errors
/// The kernel's errors from the plan, the turns, the booleans and the checks;
/// [`Error::ChangedMeanwhile`] where `body` changed while this was built.
pub(super) fn blend_foot_past_corner(
    body: &Body,
    order: Option<&crate::Order>,
    kind: Blend,
    edges: &[usize],
    each: &[f64],
    options: BlendOptions,
) -> Result<Option<Vec<usize>>> {
    let (Some(run_kind), Some(&size)) = (run_out_kind(kind), each.first()) else {
        return Ok(None);
    };
    if each.iter().any(|&d| d != size) {
        return Ok(None);
    }
    let (snapshot, copied_order, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    let planned = with_body("blend_foot_run_out", &snapshot, |k, b| {
        let edge_order = copied_order
            .as_ref()
            .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let mut picked = Vec::with_capacity(edges.len());
        for &i in edges {
            match edge_order.get(i) {
                Some(&e) if b.edge_list().contains(&e) => picked.push(e),
                _ => return Ok(Ok(None)),
            }
        }
        let Some(p) = plan(k, b, &picked, run_kind, size)? else {
            return Ok(Ok(None));
        };
        let expect = blend_expect(k, b, options.contract)?.judged_by(options.judge);
        Ok(Ok::<_, Error>(Some((p, expect))))
    })??;
    let Some((p, expect)) = planned else {
        return Ok(None);
    };
    let Some(below) = prism_within(&snapshot, &p.below)? else {
        return Ok(None);
    };
    if prism_within(&snapshot, &p.above)?.is_none() {
        return Ok(None);
    }
    let Some(fill) = slab_fill(&Prism::of(&p.run), &p.below, below, &p.run)? else {
        return Ok(None);
    };
    // the pieces along the arcs asked for, none of them along another
    let mut pieces = Vec::new();
    let mut held = vec![false; p.asked.len()];
    for (piece, _) in marked_pieces(&fill)? {
        let mut ours = false;
        for (at, held) in p.asked.iter().zip(&mut held) {
            if piece.classify_point([at.x, at.y, at.z])? == PointClass::Inside {
                ours = true;
                *held = true;
            }
        }
        if !ours {
            continue;
        }
        for at in &p.others {
            if piece.classify_point([at.x, at.y, at.z])? == PointClass::Inside {
                return Ok(None);
            }
        }
        pieces.push(piece);
    }
    if held.contains(&false) {
        return Ok(None);
    }
    let strip = turned_strip(&p)?;
    let mut blended = snapshot.copy()?;
    for piece in pieces {
        // nothing of the part stands where the blend is to be
        let clear = match &strip {
            Some(strip) => {
                crate::boolean::boolean(piece.copy()?, strip.copy()?, BooleanOp::Subtract)?
            }
            None => Some(piece.copy()?),
        };
        let Some(clear) = clear else {
            return Ok(None);
        };
        if crate::boolean::boolean(clear, snapshot.copy()?, BooleanOp::Intersect)?.is_some() {
            return Ok(None);
        }
        let Some(next) = crate::boolean::boolean(blended, piece, BooleanOp::Union)? else {
            return Ok(None);
        };
        blended = next;
    }
    // air behind the round's faces is air again
    if let Some(strip) = strip {
        if let Some(void) = crate::boolean::boolean(strip, snapshot.copy()?, BooleanOp::Subtract)? {
            if crate::boolean::boolean(blended.copy()?, void.copy()?, BooleanOp::Intersect)?
                .is_some()
            {
                let Some(kept) = crate::boolean::boolean(blended, void, BooleanOp::Subtract)?
                else {
                    return Ok(None);
                };
                blended = kept;
            }
        }
    }
    // it joins nothing loose and closes nothing off
    if solids_and_shells(&blended)? != solids_and_shells(&snapshot)? {
        return Ok(None);
    }
    let made = with_body("blend_foot_run_out", &blended, |k, b| {
        let marked = |b: &solidcore::Brep| -> Vec<(usize, solidcore::FaceId)> {
            let faces = b.face_list().iter().copied().enumerate();
            faces
                .filter(|&(_, f)| run_out_mark(b, f).is_some())
                .collect()
        };
        if options.contract == Contract::Proved {
            let faces: Vec<_> = marked(b).into_iter().map(|(_, f)| f).collect();
            match rounds_cross(k, b, &faces) {
                Ok(()) => {}
                Err(e @ SolidError::RoundRefused { .. }) => {
                    return Ok(Err(room::refusal(b, e, false)));
                }
                Err(e) => return Err(e),
            }
        }
        if let Err(e) = done(k, b, expect, options.contract)? {
            return Ok(Err(e));
        }
        let made = marked(b);
        without_run_out_marks(b)?;
        Ok(Ok(made.into_iter().map(|(i, _)| i).collect::<Vec<_>>()))
    })??;
    if made.is_empty() {
        return Ok(None);
    }
    if !body.take_from_unchanged(&blended, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(made))
}
