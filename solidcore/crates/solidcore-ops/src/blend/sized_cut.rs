//! Not upstream: a chamfer of two sizes, or of a distance and an angle, on a straight convex edge
//! beside a round face, built at the size asked wherever that size fits (solidcraft#40686). The
//! blend executives hold a chamfer by its offsets from its two faces. Beside a round face some
//! chamfers that fit have no offsets, and the executives built another size with no message; others
//! they refuse, or build at the faces' other crossing. Each is one flat cut. The kernel decides
//! where that holds and lays the cut out ([`plan_sized_chamfer_cut`]); this checks that the piece
//! it takes is the chamfer's alone, and cuts it. Where the cut is not made, the executives'
//! answer stands.

use solidcore::blend::run_out::{beside_a_round_face, plan_sized_chamfer_cut, SizedChamferCut};
use solidcore::surface::procedural_blend::chamfer::ChamferSize;

use super::{
    blend_expect, blend_pieces, done, first_faces, run_out_mark, without_run_out_marks, Along,
    Prism,
};
use crate::body::{Body, Contract, Expect};
use crate::boolean::boolean;
use crate::session::{code_back, code_now, note, note_back, read_body, with_body};
use crate::{BooleanOp, Error, PointClass, Result};

/// The faces of the piece a chamfer takes off an edge that are neither the edge's walls nor the
/// chamfer's own: the one at each end.
const ENDS: usize = 2;

/// The chamfer asked for: `body`'s edges `edges` (through `order`, or the body's own edge order),
/// the first size along the face `along` names.
#[derive(Clone, Copy)]
pub(super) struct Asked<'a> {
    pub(super) body: &'a Body,
    pub(super) order: Option<&'a crate::Order>,
    pub(super) edges: &'a [usize],
    pub(super) along: Along<'a>,
    pub(super) size: ChamferSize,
    pub(super) contract: Contract,
}

/// A copy of the body, how often the body had been opened to change when it was taken, and the cut
/// planned on it.
struct Planned {
    snapshot: Body,
    seen: u64,
    cut: SizedChamferCut,
    expect: Expect,
}

/// The chamfer `asked` as `executives` build it, or cut at its size: before them where they have no
/// offsets for it, and after them where they refuse it or their chamfer lies elsewhere.
///
/// # Errors
/// Those of `executives`; a cancel, a spent budget or a change of the body meanwhile as it comes.
pub(super) fn at_the_size_asked(
    asked: Asked<'_>,
    executives: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let Some(planned) = or_none(planned(asked))? else {
        return executives();
    };
    if !planned.cut.held {
        if cut_and_installed(
            asked.body,
            planned.snapshot,
            planned.seen,
            &planned.cut,
            planned.expect,
            asked.contract,
        )? {
            return Ok(());
        }
        return executives();
    }
    match executives() {
        Ok(()) => {
            // the executives' chamfer stands wherever it cannot be read again
            let (noted, code) = (note(), code_now());
            let read = asked
                .body
                .copy_counted()
                .and_then(|(made, seen)| Ok(elsewhere(&made, &planned.cut)?.then_some(seen)));
            match or_none(read)? {
                Some(seen) => {
                    cut_and_installed(
                        asked.body,
                        planned.snapshot,
                        seen,
                        &planned.cut,
                        planned.expect,
                        asked.contract,
                    )?;
                }
                None => {
                    note_back(noted);
                    code_back(code);
                }
            }
            Ok(())
        }
        Err(
            e @ (Error::Cancelled
            | Error::OutOfFuel { .. }
            | Error::ChangedMeanwhile
            | Error::Argument),
        ) => Err(e),
        Err(refused) => {
            let (noted, code) = (note(), code_now());
            // the body as they left it, planned again
            if let Some(again) = or_none(self::planned(asked))? {
                if cut_and_installed(
                    asked.body,
                    again.snapshot,
                    again.seen,
                    &again.cut,
                    again.expect,
                    asked.contract,
                )? {
                    return Ok(());
                }
            }
            note_back(noted);
            code_back(code);
            Err(refused)
        }
    }
}

/// `tried`, any failure but a cancel, a spent budget or a changed body as `None`.
fn or_none<T>(tried: Result<Option<T>>) -> Result<Option<T>> {
    match tried {
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => Err(e),
        Err(_) => Ok(None),
        made => made,
    }
}

/// The cut of the chamfer `asked`, planned on a copy of the body; `None` where it is not that
/// construction's ([`plan_sized_chamfer_cut`]).
fn planned(asked: Asked<'_>) -> Result<Option<Planned>> {
    let &[edge] = asked.edges else {
        return Ok(None);
    };
    // a cheap read first, so a chamfer between flat faces costs no copy
    let candidate = read_body("chamfer_at_size", asked.body, |_, b| {
        let list = asked
            .order
            .map_or_else(|| b.edge_list(), |o| o.edges.as_slice());
        match list.get(edge) {
            Some(&e) if b.edge_list().contains(&e) => beside_a_round_face(b, e),
            _ => Ok(false),
        }
    })?;
    if !candidate {
        return Ok(None);
    }
    let (snapshot, order, seen) = if let Some(o) = asked.order {
        let (copy, mapped, seen) = asked.body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = asked.body.copy_counted()?;
        (copy, None, seen)
    };
    let laid_out = with_body("chamfer_at_size", &snapshot, |k, b| {
        let list = order
            .as_ref()
            .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let Some(&e) = list.get(edge) else {
            return Ok(Ok(None));
        };
        let Some(faces) = first_faces(k, b, order.as_ref(), &[e], asked.along)? else {
            return Ok(Ok(None));
        };
        let &[first] = faces.as_slice() else {
            return Ok(Ok(None));
        };
        let Some(cut) = plan_sized_chamfer_cut(k, b, e, first, asked.size)? else {
            return Ok(Ok(None));
        };
        let expect = blend_expect(k, b, asked.contract)?;
        Ok(Ok::<_, Error>(Some((cut, expect))))
    })??;
    Ok(laid_out.map(|(cut, expect)| Planned {
        snapshot,
        seen,
        cut,
        expect,
    }))
}

/// Whether the chamfer on `made` is not the one asked: none of the points across that one's face
/// is on the body.
fn elsewhere(made: &Body, cut: &SizedChamferCut) -> Result<bool> {
    for p in cut.on_chamfer {
        if made.classify_point([p.x, p.y, p.z])? == PointClass::OnBoundary {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `body` given [`cut_from`]'s result where it is still as it was `seen`; false, `body` untouched,
/// where the cut is not made.
///
/// # Errors
/// [`Error::ChangedMeanwhile`] where another call changed `body` meanwhile; a cancel and a spent
/// budget.
fn cut_and_installed(
    body: &Body,
    snapshot: Body,
    seen: u64,
    cut: &SizedChamferCut,
    expect: Expect,
    contract: Contract,
) -> Result<bool> {
    let (noted, code) = (note(), code_now());
    let made = solidcore::attempts::run_opt("ops.chamfer_sides.cut_to_size", || {
        cut_from(snapshot, cut, expect, contract)
    });
    let Some(out) = or_none(made)? else {
        note_back(noted);
        code_back(code);
        return Ok(false);
    };
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(true)
}

/// `part` less the piece of it `cut`'s section holds beside the edge. `None` where that piece is
/// not the chamfer's alone: another face bounds it (a hole's, a pin's, a step's), or it has more
/// than one part; and where an end of the chamfer is not on the part (a wall too short for it).
///
/// # Errors
/// The kernel's errors from the prism, the booleans and the pieces; the contract's refusals.
fn cut_from(
    part: Body,
    cut: &SizedChamferCut,
    expect: Expect,
    contract: Contract,
) -> Result<Option<Body>> {
    let solids = part.solid_count()?;
    let run = &cut.run;
    for p in run.backs {
        if part.classify_point([p.x, p.y, p.z])? != PointClass::OnBoundary {
            return Ok(None);
        }
    }
    let prism = Prism::of(run).body(run)?;
    let Some(within) = boolean(part.copy()?, prism, BooleanOp::Intersect)? else {
        return Ok(None);
    };
    let mut pieces = blend_pieces(&within, run)?;
    let (Some(piece), true) = (pieces.pop(), pieces.is_empty()) else {
        return Ok(None);
    };
    let alone = read_body("chamfer_at_size", &piece, |_, b| {
        let mut ends = 0;
        let mut own = false;
        for &f in b.face_list() {
            if run_out_mark(b, f).is_some() {
                own = true;
            } else if !cut.on_a_wall(b, f)? {
                ends += 1;
            }
        }
        Ok(Some(own && ends == ENDS))
    })?;
    if alone != Some(true) {
        return Ok(None);
    }
    let Some(out) = boolean(part, piece, BooleanOp::Subtract)? else {
        return Ok(None);
    };
    if out.solid_count()? != solids {
        return Ok(None);
    }
    with_body("chamfer_at_size", &out, |k, b| {
        if let Err(e) = done(k, b, expect, contract)? {
            return Ok(Err(e));
        }
        without_run_out_marks(b)?;
        Ok(Ok(()))
    })??;
    Ok(Some(out))
}
