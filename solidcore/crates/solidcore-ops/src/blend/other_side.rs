//! Not upstream (tangency-labs/solidcraft#43332): a chamfer that came out on the wrong side of its
//! cut. Where two faces meet along two edges (a flat cut on a cone's side), the blend executives
//! can cut the right corner off and then keep the corner and drop the part. The kernel says which
//! points of a part a chamfer cannot get to ([`solidcore::blend::chamfer_reach`]); here every pass of
//! a chamfer is held to them ([`Watch`]), and the part is built from what is known to come off it
//! ([`other_side`]).

use std::cell::RefCell;

use solidcore::blend::chamfer_reach::{between_twins, Between, ChamferReach, Witness};
use solidcore::blend::cone_flat_band::{own_lines, OwnLines};
use solidcore::blend::fillet_executive::session::{
    open_chains_one_offset, with_rail_ends_on_the_picked_edge,
};
use solidcore::blend::fillet_geom::p2::edges_apart_on_the_same_faces;
use solidcore::geom::attribute::{Attribute, Behavior};
use solidcore::query::api_queries::face_internal_point;
use solidcore::topology::brep::p3::brep_copy;
use solidcore::topology::{EdgeId, FaceId};
use solidcore::{Brep, EntityRef, Kernel, Point3};

use super::apex_cone::Sizes;
use super::{
    blend_expect, chamfer_sides_once, done, first_faces, half_way, run_out_mark, side_size,
    solids_and_shells, stops_the_work, without_run_out_marks, Along, InTurn, RunOutMade, Section,
    RUN_OUT_MADE_ID,
};
use crate::body::{make_box, Body, Contract, Expect, FinishJudge};
use crate::boolean::boolean;
use crate::measure::{locate_points, locate_points_with_tolerances, Located};
use crate::session::with_body;
use crate::sweep::{loft_with, Curve, LoftOptions};
use crate::{BooleanOp, ChamferSecond, Error, PointClass, Result};

/// Why a chamfer that lost the part's far side is not kept.
const WRONG_SIDE: &str = "the chamfer kept the corner it should cut off, not the part";

/// How far a piece that comes off the part may be from the chamfer's own lines, as a part of the smaller
/// distance asked ([`keeps_its_lines`]): well over what a trace is fitted to, well under what is seen.
const NEAR_ITS_LINES: f64 = 1e-3;

/// The same for a piece made with one pair of offsets: the tenth up to which such a chamfer stands on its
/// right side too (`one_pair_changes_the_sizes` in the kernel's `two_offsets`).
const NEAR_ENOUGH_ON_ONE_PAIR: f64 = 0.1;

/// A chamfer that came out on the wrong side of its cut: what should have been cut off.
pub(super) struct Chip {
    body: Body,
    /// Whether it was made with one pair of offsets for the whole edge, so its sizes are not those asked
    /// all along.
    one_pair: bool,
}

impl Chip {
    /// Of two, the one to build the part from: the first, but one that keeps its sizes before one that
    /// does not.
    pub(super) fn better(first: Option<Chip>, second: Option<Chip>) -> Option<Chip> {
        match (first, second) {
            (Some(a), Some(b)) if a.one_pair && !b.one_pair => Some(b),
            (a, b) => a.or(b),
        }
    }
}

/// What [`watching`] has seen on this thread.
enum Seen {
    /// It is not running.
    Off,
    /// It is, and no chamfer has come out on the wrong side.
    None,
    /// The first that has, as it came out.
    WrongSide(Box<Chip>),
}

thread_local! {
    static SEEN: RefCell<Seen> = const { RefCell::new(Seen::Off) };
}

/// `f`, and the first chamfer refused in it for the side it kept ([`Watch::refused`]), as it came
/// out: what should have been cut off.
pub(super) fn watching<T>(f: impl FnOnce() -> T) -> (T, Option<Chip>) {
    struct Restore(Option<Seen>);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Some(before) = self.0.take() {
                SEEN.with(|s| s.replace(before));
            }
        }
    }
    let mut restore = Restore(Some(SEEN.with(|s| s.replace(Seen::None))));
    let made = f();
    let seen = match restore.0.take() {
        Some(before) => SEEN.with(|s| s.replace(before)),
        None => Seen::Off,
    };
    let chip = match seen {
        Seen::WrongSide(chip) => Some(*chip),
        Seen::Off | Seen::None => None,
    };
    (made, chip)
}

/// Whether [`watching`] has seen a chamfer come out on the wrong side of its cut.
pub(super) fn seen_a_wrong_side() -> bool {
    SEEN.with(|s| matches!(*s.borrow(), Seen::WrongSide(_)))
}

/// The points of a part that one pass's chamfer cannot get to.
pub(super) struct Watch(Vec<Witness>);

impl Watch {
    /// Those of `b` for a pass of `edges` with `section`; `None` for one that is no chamfer, or whose reach the
    /// kernel does not bound. `b` is left as it was, trim curves included.
    ///
    /// # Errors
    /// A cancellation. A point that cannot be read is no reason to refuse a chamfer: the pass then
    /// runs unwatched, as before.
    pub(super) fn of(
        k: &Kernel,
        b: &mut Brep,
        edges: &[EdgeId],
        section: Section<'_>,
    ) -> solidcore::Result<Option<Watch>> {
        let Section::Chamfer { sizes, .. } = section else {
            return Ok(None);
        };
        let watched = b.with_rollback(
            |b| {
                let Some(reach) = ChamferReach::of(k, b, edges, sizes)? else {
                    return Ok(None);
                };
                reach.beyond(k, b, edges).map(Some)
            },
            |_| false,
        );
        match watched {
            Ok(points) => Ok(points.filter(|p| !p.is_empty()).map(Watch)),
            Err(e) if e.is_cancelled() => Err(e),
            Err(_) => Ok(None),
        }
    }

    /// Whether a point is gone from the boundary of `b`, the part after the pass.
    fn lost(&self, k: &Kernel, b: &Brep) -> bool {
        let unnamed: Vec<[f64; 3]> = self
            .0
            .iter()
            .filter(|w| !w.still_named(k, b))
            .map(|w| [w.at.x, w.at.y, w.at.z])
            .collect();
        !unnamed.is_empty()
            && locate_points(k, b, &unnamed)
                .iter()
                .any(|at| matches!(at, Ok(Located::InRegion { .. })))
    }

    /// The refusal of the pass's result `b` where it lost a point the chamfer cannot get to, noted
    /// for [`watching`].
    ///
    /// # Errors
    /// Those of the copy that is noted.
    pub(super) fn refused(&self, k: &mut Kernel, b: &Brep) -> solidcore::Result<Option<Error>> {
        if !self.lost(k, b) {
            return Ok(None);
        }
        if SEEN.with(|s| matches!(*s.borrow(), Seen::None)) {
            let chip = Chip {
                body: Body::new(brep_copy(k, b)?),
                one_pair: open_chains_one_offset(),
            };
            SEEN.with(|s| s.replace(Seen::WrongSide(Box::new(chip))));
        }
        Ok(Some(Error::Unsupported(WRONG_SIDE)))
    }
}

/// A chamfer as it was asked for.
#[derive(Clone, Copy)]
pub(super) struct Asked<'a> {
    pub(super) order: Option<&'a crate::Order>,
    pub(super) edges: &'a [usize],
    pub(super) sizes: Sizes<'a>,
    pub(super) contract: Contract,
    pub(super) judge: Option<FinishJudge>,
}

/// The chamfer of one edge, on a copy of the part.
struct Planned {
    snapshot: Body,
    /// The part's count of changes when it was copied.
    seen: u64,
    /// The first distance, and the second size.
    size: (f64, ChamferSecond),
    reach: ChamferReach,
    watch: Watch,
    middle: Point3,
    between: Option<Between>,
    /// Its own lines and the tool that cuts it, where they are worked out without a trace
    /// ([`own_lines`]).
    lines: Option<OwnLines>,
    expect: Expect,
}

/// `asked` of `body`, or `None` for more edges than one and for a chamfer that cannot be checked.
fn plan(body: &Body, asked: Asked<'_>) -> Result<Option<Planned>> {
    let &[edge] = asked.edges else {
        return Ok(None);
    };
    let (snapshot, order, seen) = if let Some(o) = asked.order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    let laid_out = with_body("other_side", &snapshot, |k, b| {
        let picked = order
            .as_ref()
            .map_or_else(|| b.edge_list(), |o| o.edges.as_slice())
            .get(edge)
            .copied()
            .filter(|e| b.edge_list().contains(e));
        let Some(e) = picked else {
            return Ok(Ok(None));
        };
        let (along, distance, second) = match asked.sizes {
            Sizes::Equal(d) => (None, d, ChamferSecond::Distance(d)),
            Sizes::Sides {
                along,
                distance,
                second,
            } => (Some(along), distance, second),
        };
        let first = match along {
            // (equal distances: either face is the first)
            None => solidcore::topology::edge::faces(b, e, None)?
                .first()
                .copied(),
            Some(along) => first_faces(k, b, order.as_ref(), &[e], along)?
                .and_then(|faces| faces.first().copied()),
        };
        let Some(first) = first else {
            return Ok(Ok(None));
        };
        let size = side_size(distance, second);
        let Some(reach) = ChamferReach::of(k, b, &[e], &[size])? else {
            return Ok(Ok(None));
        };
        let far = reach.beyond(k, b, &[e])?;
        let found = b.edge(e)?;
        let Some(curve) = found.curve.as_ref().filter(|_| !far.is_empty()) else {
            return Ok(Ok(None));
        };
        let middle =
            curve.evaluate_point(k, half_way(found.interval.min(), found.interval.max()))?;
        let between = between_twins(k, b, e, first, size)?;
        // (lines that cannot be worked out take nothing from the ways that do without)
        let lines = match own_lines(k, b, e, first, size) {
            Err(e) if e.is_cancelled() => return Err(e),
            Err(_) => None,
            Ok(lines) => lines,
        };
        let expect = blend_expect(k, b, asked.contract)?.judged_by(asked.judge);
        Ok(Ok::<_, Error>(Some((
            (distance, second),
            reach,
            Watch(far),
            middle,
            between,
            lines,
            expect,
        ))))
    })??;
    Ok(laid_out.map(
        |(size, reach, watch, middle, between, lines, expect)| Planned {
            snapshot,
            seen,
            size,
            reach,
            watch,
            middle,
            between,
            lines,
            expect,
        },
    ))
}

/// Whether the picked edge's faces also meet along another edge apart from it, so that
/// [`with_rail_ends_on_the_picked_edge`] can make a difference.
///
/// # Errors
/// The kernel's errors from the copy and the reads.
pub(super) fn has_a_twin(body: &Body, asked: Asked<'_>) -> Result<bool> {
    let (copy, order) = match asked.order {
        Some(o) => {
            let (copy, mapped) = body.copy_with_order(o)?;
            (copy, Some(mapped))
        }
        None => (body.copy()?, None),
    };
    with_body("other_side", &copy, |k, b| {
        let list: Vec<EdgeId> = order
            .as_ref()
            .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        for e in asked.edges.iter().filter_map(|&i| list.get(i)) {
            if b.edge_list().contains(e) && !edges_apart_on_the_same_faces(k, b, *e)?.is_empty() {
                return Ok(Ok::<_, Error>(true));
            }
        }
        Ok(Ok(false))
    })?
}

/// The chamfer `asked` of one edge of `body`, as the part less what the chamfer takes off it. That
/// is `chip`, a chamfer that came out on the wrong side, where it lies at the picked edge. Else it is
/// what the same chamfer takes off the part cut between the two edges its faces meet along: there
/// they meet along one, and no rail can end on the other. Where that fails too, or the two edges are
/// too close for a cut between them, and the faces are a flat and the outside of a cone, it is what a
/// tool made of the chamfer's own lines takes off ([`cut_by_its_lines`]): nothing is traced there.
/// Where those lines are known, a piece that is not cut along them is not taken ([`keeps_its_lines`]).
/// A `chip` made with one pair of offsets has other sizes than asked along the edge, so it comes last, and
/// only within a tenth of the lines where they are known.
///
/// The faces made are returned by index in `body`'s native face list. `None`, `body` untouched,
/// where none gives the chamfer asked for: the piece runs out of the chamfer's reach, the
/// picked edge is still there, a point out of its reach is gone, or the part comes apart.
///
/// # Errors
/// The kernel's errors from the reads and the booleans; the contract's refusals;
/// [`Error::ChangedMeanwhile`] where another call changed `body` meanwhile.
pub(super) fn other_side(
    body: &Body,
    asked: Asked<'_>,
    chip: Option<Chip>,
) -> Result<Option<Vec<usize>>> {
    let Some(planned) = plan(body, asked)? else {
        return Ok(None);
    };
    let (chip, one_pair) = match chip {
        Some(chip) if chip.one_pair => (None, Some(chip.body)),
        chip => (chip.map(|chip| chip.body), None),
    };
    if let Some(chip) = chip {
        match without(body, &planned, chip, asked.contract, NEAR_ITS_LINES) {
            Ok(None) => {}
            Err(e) if !stops_the_work(&e) => {}
            made => return made,
        }
    }
    let cut_apart = taken_when_cut_apart(&planned).and_then(|taken| match taken {
        Some(taken) => without(body, &planned, taken, asked.contract, NEAR_ITS_LINES),
        None => Ok(None),
    });
    match cut_apart {
        Ok(None) => {}
        Err(e) if !stops_the_work(&e) => {}
        made => return made,
    }
    let by_its_lines = cut_by_its_lines(body, &planned, asked.contract);
    match (by_its_lines, one_pair) {
        (Err(e), _) if stops_the_work(&e) => Err(e),
        (Ok(None) | Err(_), Some(chip)) => without(
            body,
            &planned,
            chip,
            asked.contract,
            NEAR_ENOUGH_ON_ONE_PAIR,
        ),
        (made, _) => made,
    }
}

/// `body` less a tool made of the chamfer's own lines ([`own_lines`]), where the part has nothing
/// else in the tool's way.
///
/// What the tool and the part share is looked at first. Of its faces only the chamfer may be inside the
/// part, and once: another side of the tool there, or an end of it, would cut the part where no
/// chamfer does.
fn cut_by_its_lines(
    body: &Body,
    planned: &Planned,
    contract: Contract,
) -> Result<Option<Vec<usize>>> {
    let Some(lines) = &planned.lines else {
        return Ok(None);
    };
    let sections: Vec<Vec<Curve>> = lines
        .tool
        .iter()
        .map(|corners| {
            let [p, q, corner] = corners.map(|x| [x.x, x.y, x.z]);
            [(p, q), (q, corner), (corner, p)]
                .map(|(start, end)| Curve::Line { start, end })
                .to_vec()
        })
        .collect();
    let options = LoftOptions {
        turns_matched: true,
        ..LoftOptions::default()
    };
    let tool = loft_with(&sections, 3, true, options)?;
    let part = planned.snapshot.copy()?;
    let Some(shared) = boolean(part, tool.copy()?, BooleanOp::Intersect)? else {
        return Ok(None);
    };
    let alone = shared.solid_count()? == 1
        && made_on(planned, &shared)?.is_some_and(|made| made.len() == 1);
    if !alone {
        return Ok(None);
    }
    // the tool's sides cross the part's faces, where the shared piece's lie on them
    let sides = with_body("other_side", &tool, |_, b| {
        Ok(Ok::<_, Error>(b.face_list().to_vec()))
    })??;
    less(body, planned, tool, sides, contract)
}

/// What the chamfer takes off the part cut between the picked edge and its twins.
fn taken_when_cut_apart(planned: &Planned) -> Result<Option<Body>> {
    let Some(between) = planned.between else {
        return Ok(None);
    };
    let far = make_box(between.corner, between.lengths)?;
    far.transform(&between.frame)?;
    let Some(half) = boolean(planned.snapshot.copy()?, far, BooleanOp::Subtract)? else {
        return Ok(None);
    };
    let (distance, second) = planned.size;
    let m = between.middle;
    let Ok(edges) = crate::pick::edges(&half, &[[m.x, m.y, m.z]], between.near)? else {
        return Ok(None);
    };
    let n = between.first;
    let chamfered = |kept: bool| -> Result<Body> {
        let left = half.copy()?;
        let run = || {
            chamfer_sides_once(
                &left,
                None,
                &edges,
                Along::Facing([n.x, n.y, n.z]),
                distance,
                second,
                Contract::Closed,
                InTurn::Yes,
            )
        };
        if kept {
            with_rail_ends_on_the_picked_edge(run)?;
        } else {
            run()?;
        }
        Ok(left)
    };
    let left = match chamfered(false) {
        Err(e) if !stops_the_work(&e) => chamfered(true),
        made => made,
    }?;
    boolean(half, left, BooleanOp::Subtract)
}

/// `body` less `taken`, where that is the chamfer planned ([`other_side`]), to within `near` of its lines.
fn without(
    body: &Body,
    planned: &Planned,
    taken: Body,
    contract: Contract,
    near: f64,
) -> Result<Option<Vec<usize>>> {
    match made_on(planned, &taken)? {
        Some(made) if keeps_its_lines(planned, &taken, near)? => {
            less(body, planned, taken, made, contract)
        }
        _ => Ok(None),
    }
}

/// Whether `taken`, a piece of the part, is cut along the chamfer's own lines, to within `near` of the
/// smaller distance asked. On a narrow flat the other edge is within the chamfer's reach, so a piece one
/// of whose ends is on that edge passes [`made_on`].
///
/// Both ends and the middle of each line are looked at. Where the part has such a point, it is on the
/// piece's boundary: a piece too small does not come to it, one too large has the middle inside. A
/// part that is hollow there has nothing to cut. True where the lines are not known.
fn keeps_its_lines(planned: &Planned, taken: &Body, near: f64) -> Result<bool> {
    let Some(lines) = &planned.lines else {
        return Ok(true);
    };
    let points: Vec<[f64; 3]> = lines.marks().iter().map(|x| [x.x, x.y, x.z]).collect();
    let room = lines.part_of_the_smaller(near);
    let there = with_body("other_side", &planned.snapshot, |k, b| {
        let hollow = |at: &std::result::Result<Located, _>| {
            matches!(
                at,
                Ok(Located::InRegion {
                    material: Some(false),
                    ..
                })
            )
        };
        let at = locate_points(k, b, &points);
        Ok(Ok::<_, Error>(
            at.iter().map(|at| !hollow(at)).collect::<Vec<bool>>(),
        ))
    })??;
    let wanted: Vec<([f64; 3], f64)> = points
        .into_iter()
        .zip(there)
        .filter(|&(_, there)| there)
        .map(|(p, _)| (p, room))
        .collect();
    with_body("other_side", taken, |k, b| {
        let at = locate_points_with_tolerances(k, b, &wanted);
        Ok(Ok::<_, Error>(
            at.iter().all(|at| matches!(at, Ok(Located::OnBoundary))),
        ))
    })?
}

/// The faces of `taken`, a piece of the part, that the chamfer made: those not on the part's boundary.
/// `None` where there are none, or the piece is not all within the chamfer's reach.
fn made_on(planned: &Planned, taken: &Body) -> Result<Option<Vec<FaceId>>> {
    // where each face of the piece is, and whether all of the piece is within the chamfer's reach
    let inner = with_body("other_side", taken, |k, b| {
        let tol = b.tolerance();
        for v in b.vertex_list().to_vec() {
            if !planned.reach.holds(b.vertex(v)?.point, tol) {
                return Ok(Ok(None));
            }
        }
        for e in b.edge_list().to_vec() {
            let e = b.edge(e)?;
            let Some(curve) = e.curve.as_ref() else {
                continue;
            };
            let at = curve.evaluate_point(k, half_way(e.interval.min(), e.interval.max()))?;
            if !planned.reach.holds(at, tol) {
                return Ok(Ok(None));
            }
        }
        let mut inner = Vec::new();
        for f in b.face_list().to_vec() {
            inner.push((f, face_internal_point(k, b, f)?));
        }
        Ok(Ok::<_, Error>(Some(inner)))
    })??;
    let Some(inner) = inner else {
        return Ok(None);
    };
    // the piece's faces on the part's boundary are the part's own; the others are the chamfer's
    let mut made = Vec::new();
    for (f, p) in inner {
        if planned.snapshot.classify_point([p.x, p.y, p.z])? == PointClass::Inside {
            made.push(f);
        }
    }
    Ok((!made.is_empty()).then_some(made))
}

/// `body` less `taken`, whose faces `made` are the chamfer's, where that leaves the part whole, without the
/// picked edge and with all that is out of the chamfer's reach.
fn less(
    body: &Body,
    planned: &Planned,
    taken: Body,
    made: Vec<FaceId>,
    contract: Contract,
) -> Result<Option<Vec<usize>>> {
    with_body("other_side", &taken, |_, b| {
        for f in made {
            b.add_attribute(
                EntityRef::Face(f),
                Attribute::application(RUN_OUT_MADE_ID, Behavior::Copy, RunOutMade),
            )?;
        }
        Ok(Ok::<_, Error>(()))
    })??;
    let whole = solids_and_shells(&planned.snapshot)?;
    let Some(out) = boolean(planned.snapshot.copy()?, taken, BooleanOp::Subtract)? else {
        return Ok(None);
    };
    let m = planned.middle;
    if solids_and_shells(&out)? != whole
        || out.classify_point([m.x, m.y, m.z])? != PointClass::Outside
    {
        return Ok(None);
    }
    let made = with_body("other_side", &out, |k, b| {
        if planned.watch.lost(k, b) {
            return Ok(Ok(None));
        }
        if let Err(e) = done(k, b, planned.expect, contract)? {
            return Ok(Err(e));
        }
        let faces = b.face_list().iter().copied().enumerate();
        let made: Vec<usize> = faces
            .filter(|&(_, f)| run_out_mark(b, f).is_some())
            .map(|(i, _)| i)
            .collect();
        without_run_out_marks(b)?;
        Ok(Ok::<_, Error>(Some(made)))
    })??;
    let Some(made) = made.filter(|made| !made.is_empty()) else {
        return Ok(None);
    };
    if !body.take_from_unchanged(&out, planned.seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(made))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blend::{blend, Blend, Corners};
    use solidcore::surface::procedural_blend::chamfer::ChamferSize;

    /// The top front edge of the box 10 by 10 by 10 at the origin.
    const EDGE: [f64; 3] = [5.0, 0.0, 10.0];

    fn cube() -> Body {
        make_box([0.0; 3], [10.0; 3]).unwrap()
    }

    fn edge_at(b: &Body, p: [f64; 3]) -> usize {
        crate::pick::edges(b, &[p], 1e-6).unwrap().unwrap()[0]
    }

    fn cut(a: &Body, b: &Body) -> Body {
        boolean(a.copy().unwrap(), b.copy().unwrap(), BooleanOp::Subtract)
            .unwrap()
            .unwrap()
    }

    /// `body` as a chip that has its sizes.
    fn exact(body: Body) -> Chip {
        Chip {
            body,
            one_pair: false,
        }
    }

    /// The box with its edge at `p` chamfered 1.
    fn chamfered(p: [f64; 3]) -> Body {
        let b = cube();
        let edge = [edge_at(&b, p)];
        blend(&b, Blend::Chamfer, &edge, &[1.0], &[], Corners::Filled).unwrap();
        b
    }

    /// A chamfer's result without the part's far edges is not accepted, and what came out is handed
    /// on. The same cut kept on its right side is accepted.
    #[test]
    fn a_result_without_the_far_edges_is_refused_and_the_right_one_is_not() {
        let cube = cube();
        let edge = edge_at(&cube, EDGE);
        let right = chamfered(EDGE);
        let corner = cut(&cube, &right);
        let watch = with_body("other_side", &cube, |k, b| {
            let e = b.edge_list()[edge];
            let sizes = [ChamferSize::Distances([1.0, 1.0])];
            let section = Section::Chamfer {
                sizes: &sizes,
                along: &[],
            };
            Ok(Ok::<_, Error>(Watch::of(k, b, &[e], section)?))
        })
        .unwrap()
        .unwrap()
        .unwrap();
        let refused = |b: &Body| {
            with_body("other_side", b, |k, b| {
                Ok(Ok::<_, Error>(watch.refused(k, b)?))
            })
            .unwrap()
            .unwrap()
        };
        let (none, chip) = watching(|| refused(&right));
        assert!(none.is_none() && chip.is_none());
        let (error, chip) = watching(|| refused(&corner));
        assert!(matches!(error, Some(Error::Unsupported(WRONG_SIDE))));
        // the corner: a prism of section 1/2, 10 long
        let chip = chip.unwrap();
        assert!(!chip.one_pair);
        assert!((chip.body.volume(1e-9).unwrap() - 5.0).abs() < 1e-6);
    }

    /// From the corner a chamfer kept, the part: the box less a prism of 5, with one face made. The
    /// corner of another edge, of the same volume, is not taken for it.
    #[test]
    fn the_part_is_built_from_the_corner_at_the_picked_edge_only() {
        let whole = cube();
        let edges = [edge_at(&whole, EDGE)];
        let asked = Asked {
            order: None,
            edges: &edges,
            sizes: Sizes::Equal(1.0),
            contract: Contract::Closed,
            judge: None,
        };
        let elsewhere = cut(&whole, &chamfered([5.0, 10.0, 0.0]));
        let made = other_side(&whole, asked, Some(exact(elsewhere))).unwrap();
        assert!(made.is_none());
        assert!((whole.volume(1e-9).unwrap() - 1000.0).abs() < 1e-6);
        let corner = cut(&whole, &chamfered(EDGE));
        let made = other_side(&whole, asked, Some(exact(corner))).unwrap();
        assert_eq!(made.map(|faces| faces.len()), Some(1));
        assert!((whole.volume(1e-9).unwrap() - 995.0).abs() < 1e-6);
    }

    /// A cone of radius 13 to 9.2, 18.7 high, with the flat y = -8.03 on it.
    fn shaft() -> Body {
        let cone = crate::body::make_cone([0.0; 3], 13.0, 9.2, 18.7).unwrap();
        cut(
            &cone,
            &make_box([-99.0, -99.0, -9.0], [198.0, 90.97, 40.0]).unwrap(),
        )
    }

    fn face_count(b: &Body) -> usize {
        with_body("other_side", b, |_, b| {
            Ok(Ok::<_, Error>(b.face_list().len()))
        })
        .unwrap()
        .unwrap()
    }

    /// The tool made of the chamfer's lines, on its own, whatever the traces do: on either edge of the flat
    /// it leaves the volume worked out by hand (`REFUSED_ON_FLATTED_CONES` in `tests/blend.rs`) and one
    /// new face. Two edges of a box give no such tool.
    #[test]
    fn the_chamfers_own_lines_cut_it_on_either_edge_of_a_flat_on_a_cone() {
        for side in [1.0, -1.0] {
            let part = shaft();
            let faces = face_count(&part);
            let edges = [edge_at(&part, [side * 7.663_491_4, -8.03, 9.35])];
            let asked = Asked {
                order: None,
                edges: &edges,
                sizes: Sizes::Sides {
                    along: Along::Facing([0.0, 1.0, 0.0]),
                    distance: 1.7,
                    second: ChamferSecond::Distance(1.38),
                },
                contract: Contract::Closed,
                judge: None,
            };
            let planned = plan(&part, asked).unwrap().unwrap();
            let made = cut_by_its_lines(&part, &planned, Contract::Closed).unwrap();
            assert_eq!(made.map(|faces| faces.len()), Some(1), "side {side}");
            assert_eq!(face_count(&part), faces + 1, "side {side}");
            let left = part.volume(1e-10).unwrap();
            assert!((left - 6_646.326_289).abs() < 1e-3, "side {side}: {left}");
        }
        let cube = cube();
        let edges = [edge_at(&cube, EDGE)];
        let asked = Asked {
            order: None,
            edges: &edges,
            sizes: Sizes::Equal(1.0),
            contract: Contract::Closed,
            judge: None,
        };
        assert!(plan(&cube, asked).unwrap().unwrap().lines.is_none());
    }

    /// Where the edge of [`shaft`] at +X is half way up.
    const ON_THE_SHAFT: [f64; 3] = [7.663_491_4, -8.03, 9.35];

    /// The chamfer of `edges` with `sizes`, the first along the face that looks to +Y most: on [`shaft`] the
    /// round one.
    fn two_distances(edges: &[usize], [distance, second]: [f64; 2]) -> Asked<'_> {
        Asked {
            order: None,
            edges,
            sizes: Sizes::Sides {
                along: Along::Facing([0.0, 1.0, 0.0]),
                distance,
                second: ChamferSecond::Distance(second),
            },
            contract: Contract::Closed,
            judge: None,
        }
    }

    /// What the chamfer of `sizes` takes off [`shaft`].
    fn corner_of(sizes: [f64; 2]) -> Body {
        let part = shaft();
        let edges = [edge_at(&part, ON_THE_SHAFT)];
        let planned = plan(&part, two_distances(&edges, sizes)).unwrap().unwrap();
        let made = cut_by_its_lines(&part, &planned, Contract::Closed).unwrap();
        assert!(made.is_some());
        cut(&shaft(), &part)
    }

    /// A corner cut off with other sizes than asked is not taken for the chamfer, though it is within its
    /// reach: with one distance too small, one too large, or both exchanged. The part is still built, with
    /// the sizes asked. One made with one pair of offsets is taken last and no further off than a tenth:
    /// 3 % off is, 30 % is not.
    #[test]
    fn a_corner_of_other_sizes_is_not_taken_for_the_chamfer_asked() {
        let part = shaft();
        let edges = [edge_at(&part, ON_THE_SHAFT)];
        let asked = two_distances(&edges, [1.7, 1.38]);
        let planned = plan(&part, asked).unwrap().unwrap();
        let keeps = |sizes, near| keeps_its_lines(&planned, &corner_of(sizes), near).unwrap();
        assert!(keeps([1.7, 1.38], NEAR_ITS_LINES));
        for sizes in [[1.2, 1.38], [1.7, 1.8], [1.38, 1.7], [1.75, 1.42]] {
            assert!(!keeps(sizes, NEAR_ITS_LINES), "{sizes:?}");
        }
        assert!(keeps([1.75, 1.42], NEAR_ENOUGH_ON_ONE_PAIR));
        assert!(!keeps([1.2, 1.38], NEAR_ENOUGH_ON_ONE_PAIR));
        for one_pair in [false, true] {
            let part = shaft();
            let chip = Chip {
                body: corner_of([1.2, 1.38]),
                one_pair,
            };
            let made = other_side(&part, asked, Some(chip)).unwrap();
            assert_eq!(made.map(|faces| faces.len()), Some(1));
            let left = part.volume(1e-10).unwrap();
            assert!((left - 6_646.326_289).abs() < 1e-3, "{one_pair}: {left}");
        }
    }

    /// Of two corners cut off, one with its sizes kept goes before one made with one pair of offsets, and
    /// else the first.
    #[test]
    fn a_corner_with_its_sizes_goes_before_one_of_one_pair_of_offsets() {
        let chip = |one_pair| {
            Some(Chip {
                body: cube(),
                one_pair,
            })
        };
        let of_one_pair = |a, b| Chip::better(a, b).map(|c| c.one_pair);
        assert_eq!(of_one_pair(chip(true), chip(false)), Some(false));
        assert_eq!(of_one_pair(chip(false), chip(true)), Some(false));
        assert_eq!(of_one_pair(chip(true), None), Some(true));
        assert_eq!(of_one_pair(None, chip(true)), Some(true));
        assert_eq!(of_one_pair(None, None), None);
    }

    /// The lines of a chamfer on the shaft, by either distance first, run from the flat to the cone within
    /// its ends. A block against the same cone, its top in the plane of that flat, meets it along the same
    /// edges in a hollow corner: a chamfer there fills it, and has no tool that cuts.
    #[test]
    fn a_hollow_corner_between_a_flat_and_a_cone_has_no_tool() {
        let lines = |part: &Body| {
            let edge = edge_at(part, ON_THE_SHAFT);
            with_body("other_side", part, |k, b| {
                let e = b.edge_list()[edge];
                let size = ChamferSize::Distances([1.7, 1.38]);
                let faces = solidcore::topology::edge::faces(b, e, None)?;
                let first = own_lines(k, b, e, faces[0], size)?;
                let second = own_lines(k, b, e, faces[1], size)?;
                Ok(Ok::<_, Error>([first, second]))
            })
            .unwrap()
            .unwrap()
        };
        for found in lines(&shaft()) {
            let found = found.unwrap();
            assert!(found.tool.len() > 64 && found.between.len() > 24);
            for [p, q] in found.between {
                assert!((p.y + 8.03).abs() < 1e-9 && p.z > 0.0 && p.z < 18.7);
                let radius = 13.0 - 3.8 * q.z / 18.7;
                assert!((q.x * q.x + q.y * q.y - radius * radius).abs() < 1e-9);
                assert!(q.z > 0.0 && q.z < 18.7);
            }
        }
        let cone = crate::body::make_cone([0.0; 3], 13.0, 9.2, 18.7).unwrap();
        let block = make_box([-30.0, -30.0, -1.0], [60.0, 21.97, 21.0]).unwrap();
        let beside = boolean(cone, block, BooleanOp::Union).unwrap().unwrap();
        assert_eq!(lines(&beside), [None, None]);
    }
}
