//! Not upstream: a chamfer of two sizes, or of a distance and an angle, on a straight convex edge
//! beside a round face, built at the size asked wherever that size fits (solidcraft#40686), and one
//! of equal sizes (solidcraft#41488). The
//! blend executives hold a chamfer by its offsets from its two faces. Beside a round face some
//! chamfers that fit have no offsets, and the executives built another size with no message; others
//! they refuse, or build at the faces' other crossing. Each is one flat cut. The kernel decides
//! where that holds and lays the cut out ([`plan_sized_chamfer_cut`]); this checks that the piece
//! it takes is the chamfer's alone, and cuts it. Where the cut is not made, the executives'
//! answer stands.

use solidcore::blend::run_out::{
    beside_a_round_face, held_by_no_offsets, plan_sized_chamfer_cut, AcrossChamfer, SizedChamferCut,
};
use solidcore::geom::vector3d::Point3;
use solidcore::kernel::Kernel;
use solidcore::query::api_queries::face_internal_point;
use solidcore::surface::procedural_blend::chamfer::ChamferSize;
use solidcore::topology::{edge, Brep};

use super::{
    blend_expect, blend_pieces, done, each_once, first_faces, run_out_mark, without_run_out_marks,
    Along, Prism,
};
use crate::body::{Body, Contract, Expect, FinishJudge};
use crate::boolean::boolean;
use crate::session::{code_back, code_now, note, note_back, read_body, with_body};
use crate::{BooleanOp, Error, FitKind, PointClass, Result, RoomReason};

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
    /// Who judges the result of a cut ([`crate::BlendOptions::judge`]), as the executives' is.
    pub(super) judge: Option<FinishJudge>,
}

/// A copy of the body, how often the body had been opened to change when it was taken, and the cuts
/// planned on it.
struct Planned {
    snapshot: Body,
    seen: u64,
    /// By edge asked: a cut for each that is this construction's.
    cuts: Vec<SizedChamferCut>,
    /// Where the chamfer of each edge beside a round face lies; `None` for a size that has no
    /// chamfer there.
    across: Vec<Option<AcrossChamfer>>,
    /// Whether every edge asked has one and no two meet at a vertex, so that the cuts are the whole
    /// chamfer.
    whole: bool,
    expect: Expect,
}

/// Why a chamfer of several edges is refused that would come out at another size.
const NOT_TOGETHER: &str = "the chamfers of these edges do not come out at the size asked when they are made together: make them smaller, or chamfer the edges one at a time";

/// Why a chamfer is refused that would come out at another size though the faces are large enough.
const NOT_AT_SIZE: &str =
    "the chamfer does not come out at the size asked on this edge: make it smaller";

/// The chamfer `asked` as `executives` build it on the body they are given, or cut at its size:
/// before them where they have no offsets for it, and after them where they refuse it or their
/// chamfer lies elsewhere. The chamfers of several edges are cut one after the other, where nothing
/// one takes is another's (solidcraft#41202). Where the cut is not made and a chamfer of the
/// executives lies elsewhere, it is refused (solidcraft#41301). What the executives answer, or `chamfer`
/// of the faces the cuts made, by index in the result's face list.
///
/// # Errors
/// Those of `executives`; [`Error::NoRoom`] and [`Error::Unsupported`] for chamfers that lie
/// elsewhere, [`Error::TooLarge`] for one that ends past a face beside its edge; a cancel, a spent
/// budget or a change of the body meanwhile as it comes.
pub(super) fn at_the_size_asked<T>(
    asked: Asked<'_>,
    executives: impl Fn(&Body, Option<&crate::Order>) -> Result<T>,
    chamfer: impl Fn(Vec<usize>) -> T,
) -> Result<T> {
    let Some(planned) = or_none(planned(asked))? else {
        return executives(asked.body, asked.order);
    };
    let (seen, together) = (planned.seen, asked.edges.len() > 1);
    let equal = matches!(asked.size, ChamferSize::Distances([a, b]) if a == b);
    let held = planned.cuts.iter().all(|cut| cut.held);
    if !held {
        if let Some((out, faces)) = cut_to_size(&planned, asked.contract)? {
            return install(asked.body, &out, seen).map(|()| chamfer(faces));
        }
    }
    // on a copy, so that one result is installed, once, on the body the cuts were planned on
    let (made, order, now) = copied(asked)?;
    if now != seen {
        return Err(Error::ChangedMeanwhile);
    }
    let cut = || {
        if held {
            cut_to_size(&planned, asked.contract)
        } else {
            Ok(None)
        }
    };
    match executives(&made, order.as_ref()) {
        Ok(theirs) => {
            // the executives' chamfer stands wherever it cannot be read again
            let (noted, code) = (note(), code_now());
            let read = elsewhere(&made, &planned.across).map(|other| other.then_some(()));
            let out = if or_none(read)?.is_some() {
                let out = cut()?;
                if out.is_none() {
                    if let Some(why) = or_none(not_as_asked(&made, &planned, together, equal))? {
                        return Err(why);
                    }
                }
                out
            } else {
                note_back(noted);
                code_back(code);
                None
            };
            match out {
                Some((out, faces)) => install(asked.body, &out, seen).map(|()| chamfer(faces)),
                None => install(asked.body, &made, seen).map(|()| theirs),
            }
        }
        Err(
            e @ (Error::Cancelled
            | Error::OutOfFuel { .. }
            | Error::ChangedMeanwhile
            | Error::Argument),
        ) => Err(e),
        Err(refused) => match cut()? {
            Some((out, faces)) => install(asked.body, &out, seen).map(|()| chamfer(faces)),
            None => Err(refused),
        },
    }
}

/// The equal chamfer `asked` that everything else has refused, cut at its size where the faces beside
/// one of its edges hold it by no offsets, so that no construction by offsets could build it: the
/// faces it made, by index in the result's own face list. `None`, the body untouched, where the cut is not
/// made.
///
/// # Errors
/// A cancel, a spent budget, and [`Error::ChangedMeanwhile`] where another call changed the body.
pub(super) fn where_refused(asked: Asked<'_>) -> Result<Option<Vec<usize>>> {
    let Some(planned) = or_none(planned(asked))? else {
        return Ok(None);
    };
    if planned.cuts.iter().all(|cut| cut.held) {
        return Ok(None);
    }
    let Some((out, _)) = cut_to_size(&planned, asked.contract)? else {
        return Ok(None);
    };
    let made = or_none(read_body("chamfer_at_size", &out, |k, b| {
        let mut made = Vec::new();
        for chamfer in planned.across.iter().flatten() {
            let on = chamfer.faces_on_its_plane(k, b)?;
            made.extend(
                (0..)
                    .zip(b.face_list())
                    .filter_map(|(i, f)| on.contains(f).then_some(i)),
            );
        }
        Ok(Some(made))
    }))?;
    let Some(made) = made.filter(|made| !made.is_empty()) else {
        return Ok(None);
    };
    install(asked.body, &out, planned.seen)?;
    Ok(Some(made))
}

/// `refused`, the refusal of the chamfer `asked` as too large, with why where no offsets hold an edge's
/// ([`RoomReason::TooLargeForRoundFace`]). It names no size then: the kernel's is the largest only
/// among those that end on the round face.
///
/// # Errors
/// A cancel, a spent budget, and a change of the body meanwhile.
pub(super) fn why_refused(asked: Asked<'_>, refused: Error) -> Result<Error> {
    let Error::TooLarge {
        kind,
        at,
        face,
        why: Some(RoomReason::BallDoesNotFit),
        ..
    } = refused
    else {
        return Ok(refused);
    };
    let (noted, code) = (note(), code_now());
    let unheld = or_none(copied(asked).and_then(|(copy, order, _)| {
        with_body("chamfer_at_size", &copy, |k, b| {
            let list = order
                .as_ref()
                .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
            let Ok(edges) = each_once(&list, asked.edges) else {
                return Ok(None);
            };
            let faces = first_faces(k, b, order.as_ref(), &edges, asked.along)?;
            for (&e, &first) in edges.iter().zip(faces.iter().flatten()) {
                if held_by_no_offsets(k, b, e, first, asked.size)? {
                    return Ok(Some(()));
                }
            }
            Ok(None)
        })
    }))?;
    note_back(noted);
    code_back(code);
    if unheld.is_none() {
        return Ok(refused);
    }
    Ok(Error::TooLarge {
        size: 0.0,
        kind,
        at,
        face,
        why: Some(RoomReason::TooLargeForRoundFace),
        builds: false,
        below: None,
    })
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

/// The cuts of the chamfer `asked`, planned on a copy of the body; `None` where none of its edges is
/// that construction's ([`plan_sized_chamfer_cut`]).
fn planned(asked: Asked<'_>) -> Result<Option<Planned>> {
    // a cheap read first, so a chamfer between flat faces costs no copy
    let candidate = read_body("chamfer_at_size", asked.body, |_, b| {
        let list = asked
            .order
            .map_or_else(|| b.edge_list(), |o| o.edges.as_slice());
        for &edge in asked.edges {
            if let Some(&e) = list.get(edge) {
                if b.edge_list().contains(&e) && beside_a_round_face(b, e)? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    })?;
    if !candidate {
        return Ok(None);
    }
    let (snapshot, order, seen) = copied(asked)?;
    let laid_out = with_body("chamfer_at_size", &snapshot, |k, b| {
        let list = order
            .as_ref()
            .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        // (edges the executives refuse as input are theirs to refuse)
        let Ok(edges) = each_once(&list, asked.edges) else {
            return Ok(Ok(None));
        };
        let Some(faces) = first_faces(k, b, order.as_ref(), &edges, asked.along)? else {
            return Ok(Ok(None));
        };
        let (mut cuts, mut across) = (Vec::new(), Vec::new());
        let mut ends = Vec::new();
        for (&e, &first) in edges.iter().zip(&faces) {
            if let Some(plan) = plan_sized_chamfer_cut(k, b, e, first, asked.size)? {
                cuts.extend(plan.cut);
                across.push(plan.across);
            }
            ends.extend(edge::start_vertex(b, e)?);
            ends.extend(edge::end_vertex(b, e)?);
        }
        if across.is_empty() {
            return Ok(Ok(None));
        }
        let apart = ends
            .iter()
            .enumerate()
            .all(|(i, v)| !ends.iter().skip(i + 1).any(|other| other == v));
        let whole = cuts.len() == edges.len() && apart;
        let expect = blend_expect(k, b, asked.contract)?.judged_by(asked.judge);
        Ok(Ok::<_, Error>(Some((cuts, across, whole, expect))))
    })??;
    Ok(laid_out.map(|(cuts, across, whole, expect)| Planned {
        snapshot,
        seen,
        cuts,
        across,
        whole,
        expect,
    }))
}

/// Whether a chamfer on `made` can be another than the one asked: its edge is still there, none of
/// the points across that one's face is on the body, or the size has no chamfer.
fn elsewhere(made: &Body, across: &[Option<AcrossChamfer>]) -> Result<bool> {
    for chamfer in across {
        let Some(chamfer) = chamfer else {
            return Ok(true);
        };
        if any_on(made, [chamfer.edge])? || !any_on(made, chamfer.points())? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether one of the points `at` is on the boundary of `body`.
fn any_on(body: &Body, at: impl IntoIterator<Item = Point3>) -> Result<bool> {
    for p in at {
        if body.classify_point([p.x, p.y, p.z])? == PointClass::OnBoundary {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether `made` has a face on the plane of `chamfer`'s that is that chamfer's, cut through what was
/// material in `before`: not a face `before` has there already.
fn has_its_face(made: &Body, before: &Body, chamfer: &AcrossChamfer) -> Result<bool> {
    let on = |k: &Kernel, b: &Brep| chamfer.faces_on_its_plane(k, b);
    if read_body("chamfer_at_size", made, |k, b| {
        on(k, b).map(|f| f.is_empty())
    })? {
        return Ok(false);
    }
    // (a point inside a face can be read only with the curves it is missing made)
    let inside = with_body("chamfer_at_size", &made.copy()?, |k, b| {
        on(k, b)?
            .into_iter()
            .map(|f| face_internal_point(k, b, f).map(|p| [p.x, p.y, p.z]))
            .collect::<solidcore::Result<Vec<_>>>()
            .map(Ok::<_, Error>)
    })??;
    for p in inside {
        if before.classify_point(p)? == PointClass::Inside {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether `made` was cut within a hair of `chamfer`'s plane, all the way across at one place along the
/// edge: there its boundary lies between the two sides of each point ([`AcrossChamfer::beside`]),
/// where `before` had material. A chamfer as wide as its whole round face, and a few thousandths of a
/// millimetre more, ends at the end of that face.
fn a_hair_off(made: &Body, before: &Body, chamfer: &AcrossChamfer) -> Result<bool> {
    'places: for across in chamfer.beside() {
        for sides in across {
            let mut left = 0;
            for p in sides.map(|p| [p.x, p.y, p.z]) {
                if before.classify_point(p)? != PointClass::Inside {
                    continue 'places;
                }
                left += usize::from(made.classify_point(p)? == PointClass::Inside);
            }
            if left != 1 {
                continue 'places;
            }
        }
        return Ok(true);
    }
    Ok(false)
}

/// Why `made` is refused, where a chamfer of it is not the one asked: its edge is still there, or
/// neither a point of that one's face nor any new face on its plane is, nor one a hair off it
/// ([`a_hair_off`]). A chamfer that is cut short by another face, or has a hole through it, keeps a
/// face on its plane. Asked larger than a face beside its edge where an end of it lies past that face;
/// which of the two is said only where the sizes are not `equal`.
fn not_as_asked(
    made: &Body,
    planned: &Planned,
    together: bool,
    equal: bool,
) -> Result<Option<Error>> {
    let mut why = None;
    for chamfer in &planned.across {
        let Some(chamfer) = chamfer else {
            return Ok(Some(Error::NoRoom));
        };
        if !any_on(made, [chamfer.edge])?
            && (any_on(made, chamfer.points())?
                || has_its_face(made, &planned.snapshot, chamfer)?
                || a_hair_off(made, &planned.snapshot, chamfer)?)
        {
            continue;
        }
        for (end, past) in chamfer
            .ends
            .into_iter()
            .zip([RoomReason::PastFirstFace, RoomReason::PastSecondFace])
        {
            if !any_on(&planned.snapshot, [end])? {
                let at = chamfer.edge;
                return Ok(Some(Error::TooLarge {
                    size: 0.0,
                    kind: if equal {
                        FitKind::Distance
                    } else {
                        FitKind::Scale
                    },
                    at: Some([at.x, at.y, at.z]),
                    face: None,
                    why: Some(if equal { RoomReason::PastFace } else { past }),
                    builds: false,
                    below: None,
                }));
            }
        }
        why = Some(Error::Unsupported(if together {
            NOT_TOGETHER
        } else {
            NOT_AT_SIZE
        }));
    }
    Ok(why)
}

/// The body `planned` was planned on with each of its cuts made ([`cut_from`]); `None` where they are
/// not the whole chamfer, or one is not made. With it the faces their middles lie on, by index in its
/// face list.
///
/// # Errors
/// A cancel and a spent budget.
fn cut_to_size(planned: &Planned, contract: Contract) -> Result<Option<(Body, Vec<usize>)>> {
    if !planned.whole {
        return Ok(None);
    }
    let (noted, code) = (note(), code_now());
    let made = solidcore::attempts::run_opt("ops.chamfer_sides.cut_to_size", || {
        let mut part = planned.snapshot.copy()?;
        for cut in &planned.cuts {
            // (a piece that another chamfer has cut into is bounded by it too, and not taken)
            let Some(out) = cut_from(part, cut)? else {
                return Ok(None);
            };
            part = out;
        }
        with_body("chamfer_at_size", &part, |k, b| {
            done(k, b, planned.expect, contract)
        })??;
        let mut faces = Vec::new();
        for cut in &planned.cuts {
            let at = cut.run.face_point;
            // (a face that is not found is not reported: the cut is right all the same)
            let picked = crate::pick::faces(&part, &[[at.x, at.y, at.z]], cut.run.tolerance);
            faces.extend(or_none(picked.map(std::result::Result::ok))?.unwrap_or_default());
        }
        faces.sort_unstable();
        faces.dedup();
        Ok(Some((part, faces)))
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
/// The kernel's errors from the prism, the booleans and the pieces.
fn cut_from(part: Body, cut: &SizedChamferCut) -> Result<Option<Body>> {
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
    with_body("chamfer_at_size", &out, |_, b| without_run_out_marks(b))?;
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::{at_the_size_asked, planned, Asked};
    use crate::blend::{
        blend, blend_with, chamfer_sides, side_size, Along, Blend, BlendOptions, ChamferSecond,
        Corners,
    };
    use crate::body::{Contract, FinishJudge};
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
            judge: None,
        };
        let plan = planned(asked)
            .unwrap()
            .expect("a chamfer beside a round face");
        assert!(plan.cuts[0].held, "the executives are asked first");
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
    ///
    /// The shaft's side is two faces, split by the cylinder's seam at +x: 26.48 degrees of it from the
    /// edge to the seam, and the rest. The chamfer reaches the side 86.86 degrees on from the edge, so
    /// the first of the two goes whole and the chamfer's face comes instead: as many faces as before.
    /// Of the section, 11.579678 (the disc less its part past the flat), it takes the triangle between
    /// its two ends and the edge, 4.304616, and the sliver between that and the circle, 1.231772.
    #[test]
    fn an_equal_chamfer_past_the_middle_of_the_flat_names_the_face_it_made() {
        let (part, edge) = shaft();
        let count = || read_body("faces", &part, |_, b| Ok(b.face_list().len())).unwrap();
        let volume = || part.volume(1e-9).unwrap();
        // 13 degrees from the seam, between it and the edge
        let short = || crate::pick::faces(&part, &[[2.126_075_481_4, -0.482_156_799_4, 2.5]], 1e-6);
        let faces = count();
        assert!(short().unwrap().is_ok());
        assert!((volume() - 57.898_389_861).abs() < 1e-6, "{}", volume());
        let made = blend(&part, Blend::Chamfer, &[edge], &[3.0], &[], Corners::Filled).unwrap();
        assert!((volume() - 30.216_453_466).abs() < 1e-6, "{}", volume());
        assert!(short().unwrap().is_err(), "the side's short face is gone");
        assert_eq!(count(), faces);
        assert_eq!((made.dropped, made.holes.len()), (vec![false], 0));
        // halfway from (1.953048 - 3, 0) on the flat to the point of the shaft 3 from the edge
        let to = crate::pick::faces(&part, &[[0.015_849_047_6, -1.434_871_914_0, 2.5]], 1e-6);
        assert_eq!(made.made, to.unwrap().unwrap());
    }

    /// The caller's judge ([`BlendOptions::judge`]) is asked of a chamfer cut at its size, as it is of
    /// one the executives build: it gets the part as cut, whose volume is worked out at
    /// [`an_equal_chamfer_past_the_middle_of_the_flat_names_the_face_it_made`]. One that does not pass
    /// the part leaves the level-2 check to decide, which passes it.
    #[test]
    fn a_callers_judge_is_asked_of_an_equal_chamfer_cut_at_its_size() {
        use std::sync::Mutex;
        /// The volume of each part the judge got.
        static SEEN: Mutex<Vec<f64>> = Mutex::new(Vec::new());
        fn seen(part: &Body) {
            let volume = part.volume(1e-9).unwrap();
            SEEN.lock().unwrap().push(volume);
        }
        // (each has the judge's signature, `fn(Body) -> Option<bool>`)
        #[allow(clippy::needless_pass_by_value, clippy::unnecessary_wraps)]
        fn passes(part: Body) -> Option<bool> {
            seen(&part);
            Some(true)
        }
        #[allow(clippy::needless_pass_by_value, clippy::unnecessary_wraps)]
        fn fails(part: Body) -> Option<bool> {
            seen(&part);
            Some(false)
        }
        const CUT: f64 = 30.216_453_466;
        for judge in [passes as fn(Body) -> Option<bool>, fails] {
            let (part, edge) = shaft();
            let options = BlendOptions {
                judge: Some(FinishJudge(judge)),
                ..BlendOptions::default()
            };
            let (kind, corners) = (Blend::Chamfer, Corners::Filled);
            blend_with(&part, kind, &[edge], &[3.0], &[], corners, options).unwrap();
            assert!((part.volume(1e-9).unwrap() - CUT).abs() < 1e-6);
            let seen = std::mem::take(&mut *SEEN.lock().unwrap());
            assert!(seen.iter().any(|v| (v - CUT).abs() < 1e-6), "{seen:?}");
        }
    }

    /// A chamfer longer than its round face is across lies nowhere on that face: what the executives
    /// build for it is refused as too large, and the body left alone.
    #[test]
    fn a_chamfer_longer_than_its_round_face_is_across_is_refused() {
        let (part, edge) = shaft();
        let asked = |d| Asked {
            body: &part,
            order: None,
            edges: std::slice::from_ref(&edge),
            along: Along::Facing([0.0, 1.0, 0.0]),
            size: side_size(0.359, ChamferSecond::Distance(d)),
            contract: Contract::Closed,
            judge: None,
        };
        let before = part.edits_now();
        // (the round face goes on 4.36 across: no chamfer of 4.4 there)
        assert_eq!(
            at_the_size_asked(asked(4.4), |_, _| Ok(()), |_| ()),
            Err(Error::NoRoom)
        );
        assert_eq!(part.edits_now(), before, "left alone");
    }

    /// Chamfers that meet at a corner are not cut one after the other: where the executives' lie
    /// elsewhere the chamfer is refused, and the body left alone. Each of two edges that meet
    /// nowhere is cut at its size.
    #[test]
    fn chamfers_that_meet_and_come_out_at_another_size_are_refused() {
        let (part, edge) = shaft();
        let pick = |at: [f64; 3]| crate::pick::edges(&part, &[at], 1e-6).unwrap().unwrap()[0];
        let (across, far) = (pick([0.0, 0.0, 0.0]), pick([-1.953_047_618_5, 0.0, 2.5]));
        let (meeting, clear) = ([edge, across], [edge, far]);
        let asked = |edges| Asked {
            body: &part,
            order: None,
            edges,
            along: Along::Facing([0.0, 1.0, 0.0]),
            size: side_size(0.359, ChamferSecond::Distance(0.4)),
            contract: Contract::Closed,
            judge: None,
        };
        let before = part.edits_now();
        assert_eq!(
            at_the_size_asked(asked(&meeting), |_, _| Ok(()), |_| ()),
            Err(Error::Unsupported(super::NOT_TOGETHER))
        );
        assert_eq!(part.edits_now(), before, "left alone");
        let volume = part.volume(1e-9).unwrap();
        assert_eq!(
            at_the_size_asked(asked(&clear), |_, _| Ok(()), |_| ()),
            Ok(())
        );
        assert!(part.volume(1e-9).unwrap() < volume - 0.5);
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
