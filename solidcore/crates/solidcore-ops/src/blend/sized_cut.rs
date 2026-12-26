//! Not upstream: a chamfer of two sizes, or of a distance and an angle, on a straight convex edge
//! beside a round face, built at the size asked wherever that size fits (solidcraft#40686), and one
//! of equal sizes (solidcraft#41488). The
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

/// The chamfer `asked` as `executives` build it on the body they are given, or cut at its size:
/// before them where they have no offsets for it, and after them where they refuse it or their
/// chamfer lies elsewhere. What the executives answer, or `cut` of the faces the cut made, by index
/// in the result's face list.
///
/// # Errors
/// Those of `executives`; a cancel, a spent budget or a change of the body meanwhile as it comes.
pub(super) fn at_the_size_asked<T>(
    asked: Asked<'_>,
    executives: impl Fn(&Body, Option<&crate::Order>) -> Result<T>,
    cut: impl Fn(Vec<usize>) -> T,
) -> Result<T> {
    let Some(planned) = or_none(planned(asked))? else {
        return executives(asked.body, asked.order);
    };
    let seen = planned.seen;
    if !planned.cut.held {
        return match cut_to_size(planned, asked.contract)? {
            Some((out, faces)) => install(asked.body, &out, seen).map(|()| cut(faces)),
            None => executives(asked.body, asked.order),
        };
    }
    // on a copy, so that one result is installed, once, on the body the cut was planned on
    let (made, order, now) = copied(asked)?;
    if now != seen {
        return Err(Error::ChangedMeanwhile);
    }
    match executives(&made, order.as_ref()) {
        Ok(theirs) => {
            // the executives' chamfer stands wherever it cannot be read again
            let (noted, code) = (note(), code_now());
            let read = elsewhere(&made, &planned.cut).map(|other| other.then_some(()));
            let out = if or_none(read)?.is_some() {
                cut_to_size(planned, asked.contract)?
            } else {
                note_back(noted);
                code_back(code);
                None
            };
            match out {
                Some((out, faces)) => install(asked.body, &out, seen).map(|()| cut(faces)),
                None => install(asked.body, &made, seen).map(|()| theirs),
            }
        }
        Err(
            e @ (Error::Cancelled
            | Error::OutOfFuel { .. }
            | Error::ChangedMeanwhile
            | Error::Argument),
        ) => Err(e),
        Err(refused) => match cut_to_size(planned, asked.contract)? {
            Some((out, faces)) => install(asked.body, &out, seen).map(|()| cut(faces)),
            None => Err(refused),
        },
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

/// A copy of the body `asked` is of, its order there, and how often the body had been opened to
/// change when the copy was taken.
fn copied(asked: Asked<'_>) -> Result<(Body, Option<crate::Order>, u64)> {
    if let Some(o) = asked.order {
        let (copy, mapped, seen) = asked.body.copy_counted_with_order(o)?;
        Ok((copy, Some(mapped), seen))
    } else {
        let (copy, seen) = asked.body.copy_counted()?;
        Ok((copy, None, seen))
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
    let (snapshot, order, seen) = copied(asked)?;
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

/// [`cut_from`]'s result on the body `planned` was planned on, and the face its middle lies on, by
/// index in the result's face list; `None` where the cut is not made.
///
/// # Errors
/// A cancel and a spent budget.
fn cut_to_size(planned: Planned, contract: Contract) -> Result<Option<(Body, Vec<usize>)>> {
    let (noted, code) = (note(), code_now());
    let made = solidcore::attempts::run_opt("ops.chamfer_sides.cut_to_size", || {
        let Planned {
            snapshot,
            cut,
            expect,
            ..
        } = planned;
        let Some(out) = cut_from(snapshot, &cut, expect, contract)? else {
            return Ok(None);
        };
        let at = cut.run.face_point;
        // (a face that is not found is not reported: the cut is right all the same)
        let picked = crate::pick::faces(&out, &[[at.x, at.y, at.z]], cut.run.tolerance);
        let faces = or_none(picked.map(std::result::Result::ok))?.unwrap_or_default();
        Ok(Some((out, faces)))
    });
    let out = or_none(made)?;
    if out.is_none() {
        note_back(noted);
        code_back(code);
    }
    Ok(out)
}

/// `body` given `made`, where it is still as it was `seen`.
///
/// # Errors
/// [`Error::ChangedMeanwhile`], `body` untouched, where another call changed it since.
fn install(body: &Body, made: &Body, seen: u64) -> Result<()> {
    if body.take_from_unchanged(made, seen) {
        Ok(())
    } else {
        Err(Error::ChangedMeanwhile)
    }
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

#[cfg(test)]
mod tests {
    use super::{at_the_size_asked, planned, Asked};
    use crate::blend::{blend, chamfer_sides, side_size, Along, Blend, ChamferSecond, Corners};
    use crate::body::Contract;
    use crate::session::read_body;
    use crate::{Body, BooleanOp, Error};

    /// A shaft of radius 2.182 and length 5 with a flat whose plane is 0.973 from its axis, the
    /// larger part kept, and the flat's edge on the side of +x: at x = sqrt(2.182² - 0.973²).
    fn shaft() -> (Body, usize) {
        let part = crate::boolean::boolean(
            crate::make_cylinder([0.0, -0.973, 0.0], 2.182, 5.0).unwrap(),
            crate::make_box([-5.0, 0.0, -1.0], [10.0, 5.0, 7.0]).unwrap(),
            BooleanOp::Subtract,
        )
        .unwrap()
        .unwrap();
        let edge = crate::pick::edges(&part, &[[1.953_047_618_5, 0.0, 2.5]], 1e-6)
            .unwrap()
            .unwrap()[0];
        (part, edge)
    }

    /// Another call's change of the body while the executives run is kept, and the chamfer refused
    /// for it: the cut is of the body as it was before that change.
    #[test]
    fn a_change_while_a_sized_chamfer_is_built_is_not_undone() {
        let (part, edge) = shaft();
        let asked = Asked {
            body: &part,
            order: None,
            edges: &[edge],
            along: Along::Facing([0.0, 1.0, 0.0]),
            size: side_size(0.359, ChamferSecond::Distance(0.4)),
            contract: Contract::Closed,
        };
        let plan = planned(asked)
            .unwrap()
            .expect("a chamfer beside a round face");
        assert!(plan.cut.held, "the executives are asked first");
        let before = part.edits_now();
        // (executives that build nothing: their chamfer is read as elsewhere, and the cut made)
        let made = at_the_size_asked(
            asked,
            |_, _| crate::session::with_body("the other edit", &part, |_, _| Ok(())),
            |_| (),
        );
        assert_eq!(made, Err(Error::ChangedMeanwhile));
        assert_eq!(part.edits_now(), before + 1, "only the other edit was kept");
        assert_eq!(
            at_the_size_asked(asked, |_, _| Ok(()), |_| ()),
            Ok(()),
            "with no edit it is cut"
        );
    }

    /// solidcraft#41488: an equal chamfer that ends past the middle of the flat (3 of its 3.906) is
    /// built, and its face reported as made: the one the chamfer's middle lies on.
    #[test]
    fn an_equal_chamfer_past_the_middle_of_the_flat_names_the_face_it_made() {
        let (part, edge) = shaft();
        let count = || read_body("faces", &part, |_, b| Ok(b.face_list().len())).unwrap();
        let faces = count();
        let made = blend(&part, Blend::Chamfer, &[edge], &[3.0], &[], Corners::Filled).unwrap();
        assert_eq!(count(), faces + 1);
        assert_eq!((made.dropped, made.holes.len()), (vec![false], 0));
        // halfway from (1.953048 - 3, 0) on the flat to the point of the shaft 3 from the edge
        let to = crate::pick::faces(&part, &[[0.015_849_047_6, -1.434_871_914_0, 2.5]], 1e-6);
        assert_eq!(made.made, to.unwrap().unwrap());
    }

    /// An angle outside 0 to 180 degrees is refused before anything is cut. 8.281822894658362
    /// radians meets the round face where 1.9986375874787754, which fits, does.
    #[test]
    fn a_chamfer_beside_a_round_face_refuses_an_angle_that_is_none() {
        let degree = std::f64::consts::PI / 180.0;
        for angle in [8.281_822_894_658_362, 190.0 * degree, -10.0 * degree] {
            let (part, edge) = shaft();
            let faces = part.own_order().faces.len();
            for first in 0..faces {
                let before = part.edits_now();
                let made =
                    chamfer_sides(&part, &[edge], &[first], 0.359, ChamferSecond::Angle(angle));
                assert_eq!(made, Err(Error::Argument), "{angle}, face {first}");
                assert_eq!(
                    part.edits_now(),
                    before,
                    "{angle}, face {first}: left alone"
                );
            }
        }
    }
}
