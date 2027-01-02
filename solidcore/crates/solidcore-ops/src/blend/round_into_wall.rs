//! Not upstream (tangency-labs/solidcore#3466, T-6921): a convex blend refused because its
//! contact line on a flat face runs off that face across a concave edge into the wall standing
//! on it ([`RoomReason::RunsIntoMaterial`](crate::RoomReason::RunsIntoMaterial)), or because
//! that face narrows to a point where the wall's foot touches the blended edge
//! ([`Error::FaceClosesToPoint`]), built as the part is drawn: the blend on the part without
//! the wall's solid, the part's material within the wall carried on through the face given
//! back.
//!
//! The kernel plans it ([`solidcore::blend::round_into_wall`]: each wall loop the blend runs
//! into, as a column square to the face); here the steps are built with the booleans: each
//! column below the face cut from the part, the blend on what is left, and the part's material
//! within each whole column joined back on. Inside a column the result is the part as it was;
//! outside, the blend on the part without the walls: the blend keeps its size and stops on the
//! walls carried on.
//!
//! (tangency-labs/solidcraft#18424) A wall's foot left open, ending at both ends on the picked
//! edge where the face narrows to a point between them (a pocket's wall crossing a ledge's rim
//! a few degrees off tangent), is planned too: its column is the wall's own cylinder carried
//! on whole (a wall standing outside its circle only, the picked edges within it: the kernel
//! plans no post's). The picked edges past the foot's ends lie between other faces than the
//! part without the walls has there, so they are no edges of the first blend: they are blended
//! next, on what the first blend left with the walls given back, and each ends at the foot's
//! end as a blend ends alone (the kernel's End there: cut square to the edge at the vertex, or
//! run on until it runs out on the wall). The result is a step at each end of the foot: the
//! blend of the narrowing face stops on the wall carried on and dies out at the foot's end,
//! and the blend past it ends there.
//!
//! Such a column is the part's material outside the wall's circle, all round, and its box
//! below is the one over the whole part. So the kernel names the order
//! ([`solidcore::blend::round_into_wall::turns`]): only the picked edges of the planned faces,
//! with those they meet in corners, are blended on the part without the walls, each such set
//! as a blend of its own, its faces marked as its own; every other picked edge is blended
//! next, with those past a foot's end (the cut takes away an edge on the walls' side of the
//! face, and the column gives back what a blend took off an edge within it). Each first blend
//! must leave a face once the walls are given back: one the walls take back whole is too
//! large, whatever the others left.
//!
//! A size at which the step is not built (a blend refused, or one of the first blends with
//! nothing left, all of it under the walls) is refused as too large, no size named
//! ([`IntoWalls::TooLarge`]): smaller sizes build, so a search for the largest that fits has
//! its answer. A step that fails with an error of its own (a sweep, a boolean, the check of
//! the body built) is no refusal of the size: its error is the answer
//! ([`IntoWalls::Failed`]).
//!
//! (T-7242) An open run of planar walls with one leaning over the face (an overhang) is
//! planned too, each wall carried on through the face along its own slope: its column is the
//! slab below the face cut to the walls' half-spaces, their common part or their union. A round
//! wall whose axis lies along the face joins such a run, carried on as its whole cylinder. As a
//! caller's last try ([`LastWalls::SquareRuns`], [`super::BlendOptions::square_wall_runs`]), so is an open
//! run of walls all square to the face that a straight picked edge runs into at its end (a
//! window's sides): then the edges the first blends find must run no further than the picked
//! edges' ends ([`run_no_further`]), and where that gives nothing the outlines are drawn in
//! close beside the walls ([`WallColumn::drawn_in`]) once more.
//!
//! Both kinds are columns of feet that close no loop ([`WallColumn::open`]), and two things
//! hold for both. A blend refused as having no room on its face is built here only beside a wall
//! that leaves none at any size ([`WallColumn::leaves_no_room`]: a wall leaning over the
//! face, a wall whose foot ends on the picked edge). And where the build with such columns
//! gives nothing, the blend is built again with the columns of the faces whose every foot
//! closes into a loop, alone: the plan as it was before feet that close no loop were planned,
//! so a blend that built then is not refused because of them.
//!
//! A wall standing on a sphere is planned apart ([`plan_on_spheres`]) and has no column: its
//! solid (the part within a box round its foot, less the ball) is cut from the part, and carried
//! on by moving its faces on the sphere into the ball ([`crate::offset::offset_faces`]).
//!
//! A round on a bore's wall that runs into the bore's flat floor is one more plan
//! (solidcraft#22150, [`WallColumn::bore`]): the bore is cut on below its floor, the round made
//! there, and the part's material below the floor given back; the picked edges off the bore's
//! wall are blended after that, as that material would give their blends back too. It is tried
//! after the plans above ([`past_bores`]): a wall on a flat face can be planned that the round
//! stays clear of, a groove's side.

use solidcore::blend::blend_refusal::chain_continuation;
use solidcore::blend::fillet_executive::session::BAND_CHAIN_TANGENCY;
use solidcore::blend::round_into_wall::{
    any_on_an_edge, carried_round_edges, edge_samples, end_points, join_pieces, on_feet, on_picked,
    picked_points, plan, plan_bores, plan_on_spheres, run_no_further, sphere_faces, turns,
    turns_before_face, EarlierRound, SphereWall, WallColumn, WallPiece,
};
use solidcore::geom::attribute::{ids, Attribute, AttributeHandle, AttributeHandlers, Behavior};
use solidcore::kernel::Kernel;
use solidcore::topology::{edge, Brep, EdgeId, VertexId};
use solidcore::{EntityRef, Vec3};

use super::{
    blend_expect, blend_impl_in, done, edge_point, left_sharp_before, Blend, BlendOptions, Corners,
    InTurn, SplitEnds,
};
use crate::body::Expect;
use crate::session::{read_body, with_body};
use crate::sweep::Curve;
use crate::{Body, BooleanOp, Error, RefusedAt, Result, RoomReason};

/// The attribute id of the faces the blends made ([`IntoWallMade`]), carried through the join
/// that gives the walls back; below [`super::past_opening`]'s.
const INTO_WALL_MADE_ID: u64 = ids::USER_1 - 9;

/// What [`blend_into_walls`] made of a blend the kernel plans.
pub(super) enum IntoWalls {
    /// Built: the faces the blend made, by index in the result's face list.
    Made(Vec<usize>),
    /// (tangency-labs/solidcraft#18424) Not built at this size, where a wall's foot is left
    /// open, and a smaller size is the answer (the step is built from the blend of the
    /// narrowing face on the part without its walls, which builds below some size): one of
    /// the step's blends is refused as too large (the kernel's reason, where it gives one),
    /// the walls carried on take back all that one of the blends on the part without them
    /// made, so none of it is left ([`RoomReason::RunsIntoMaterial`]), or a step of the
    /// construction gives nothing (no reason). Whatever the feet, not built either where the
    /// walls given back leave a picked edge sharp ([`RoomReason::RunsIntoMaterial`]): there a
    /// smaller size need not be the answer. No size is named: none was built.
    TooLarge {
        /// The middle of a picked edge of the blend refused or taken back, or of the edge left
        /// sharp; of the first blend's first edge where a step gives nothing.
        at: [f64; 3],
        /// Why there is no room.
        why: Option<RoomReason>,
    },
    /// (tangency-labs/solidcraft#18424) Not built, where a wall's foot is left open: a step of
    /// the construction failed with this error (a sweep's or a boolean's, or the check of the
    /// body built refusing it). No refusal of the size: the error is the blend's.
    Failed(Error),
}

/// Which more walls [`blend_into_walls`] plans as the last answer to a refusal, the build without
/// them having been tried first.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum LastWalls {
    /// None: not the last answer.
    No,
    /// The open runs of walls all square to the face. `only`: with those runs alone, for a blend
    /// refused beside such a wall and not as running into one: the part's other walls, on which
    /// it may end, stay.
    SquareRuns { only: bool },
    /// The round walls whose axis lies along the face.
    Round,
}

/// Which edges [`blend_into_walls`] blends where the cut that took the walls away parted a picked
/// edge (tangency-labs/solidcraft#39360): those through the picked edges' middles, or all its
/// pieces, joined.
#[derive(Clone, Copy)]
pub(super) enum Pieces<'a> {
    /// The middles', and all where that blend leaves part of a picked edge sharp. Where it is
    /// refused the caller's other answers come first, and the cell is set.
    WhereSharp(&'a std::cell::Cell<bool>),
    /// All, the middles' having been refused.
    All,
    /// The middles', and all where that blend is refused or leaves part sharp.
    Either,
}

/// Picked edges blended together.
struct Set {
    /// Their middles.
    mids: Vec<[f64; 3]>,
    /// The edges, on the body as it was given.
    picked: Vec<EdgeId>,
}

/// The edges of a [`Set`] found again on another body, by index in its edge list.
struct Found {
    /// Those through the middles.
    at: Vec<usize>,
    /// Whether those run no further than the picked edges did.
    stops: bool,
    /// The other pieces of the picked edges.
    missed: Vec<usize>,
}

/// What [`blend_through`] made of a blend.
enum Through {
    /// Built.
    Made,
    /// Refused as too large for the faces beside its edges: the kernel's reason and the
    /// middle of the edge it was found for, where it gives them.
    TooLarge {
        /// Why there is no room.
        why: Option<RoomReason>,
        /// The middle of the edge of `on` the refusal was found for.
        at: Option<[f64; 3]>,
    },
    /// No edge through one of the points, or refused for another reason.
    Refused,
}

/// The mark of [`INTO_WALL_MADE_ID`]: a face one of [`build`]'s blends made.
#[derive(Debug, Clone, PartialEq)]
struct IntoWallMade {
    /// Which blend: its place among the blends on the part without the walls, or their
    /// count for the blend after the walls are given back.
    blend: usize,
}

impl AttributeHandlers for IntoWallMade {}

fn a3(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// A planned piece as the sweep's curve.
fn curve(piece: &WallPiece) -> Curve {
    match piece {
        WallPiece::Line { a, b } => Curve::Line {
            start: a3(*a),
            end: a3(*b),
        },
        WallPiece::Arc {
            center,
            axis,
            reference,
            radius,
            sweep,
        } => Curve::Arc {
            center: a3(*center),
            axis: a3(*axis),
            reference: a3(*reference),
            radius: *radius,
            start: 0.0,
            end: *sweep,
        },
        WallPiece::Nurbs {
            degree,
            points,
            knots,
        } => Curve::Nurbs {
            degree: *degree,
            points: points.clone(),
            knots: knots.clone(),
        },
    }
}

/// `profile` swept `distance` along `up`, capped.
fn swept(profile: &[Curve], up: Vec3, distance: f64) -> Result<Body> {
    crate::sweep::extrude(
        profile,
        a3(up),
        distance,
        0.0,
        crate::sweep::DraftCorner::default(),
        true,
    )
}

/// The blend of `steps` on the edges `set` of `snapshot`, the body as it was given, found again
/// on `on` through their middles (within `tolerance`), built in place, the faces it made marked
/// as blend `blend`'s ([`IntoWallMade`]): whether it was built.
/// `columns`: on the part without the walls of these columns, where the edges found must run
/// no further than the picked edges' end points ([`Steps::ends`], [`run_no_further`]), where
/// those are asked; [`Through::Refused`] where one does.
///
/// (tangency-labs/solidcraft#39360) The cut of a wall's box can part a picked edge. The blend of
/// the piece through its middle may run on over the others, and a design saved with it has a face
/// for each piece, which its later features name: it stands where it leaves none of them sharp.
/// Else the pieces are joined and blended whole, as [`Steps::pieces`] says.
///
/// # Errors
/// The blend's cancellation and the session running out of fuel, and those of joining the pieces.
fn blend_through(
    on: &Body,
    snapshot: &Body,
    set: &Set,
    blend: usize,
    tolerance: f64,
    steps: Steps<'_>,
    columns: Option<&[WallColumn]>,
) -> Result<Through> {
    let find = || find_again(on, snapshot, set, tolerance, steps, columns);
    let Some(mut found) = find()? else {
        return Ok(Through::Refused);
    };
    if found.missed.is_empty() {
        if !found.stops {
            return Ok(Through::Refused);
        }
        return blend_edges(on, &found.at, blend, steps);
    }
    // points along the picked edges and the pieces missed, outside the walls given back: none
    // may lie on an edge of the body blended
    let within = columns.unwrap_or_default();
    let mut asked = with_body("blend_into_walls", snapshot, |k, b| {
        Ok(Ok::<_, Error>(picked_points(k, b, &set.picked, within)?))
    })??;
    asked.extend(with_body("blend_into_walls", on, |k, b| {
        let native = b.edge_list();
        let missed: Vec<EdgeId> = found
            .missed
            .iter()
            .filter_map(|&i| native.get(i).copied())
            .collect();
        Ok(Ok::<_, Error>(picked_points(k, b, &missed, within)?))
    })??);
    let sharp = |body: &Body| {
        with_body("blend_into_walls", body, |k, b| {
            Ok(Ok::<_, Error>(any_on_an_edge(k, b, &asked, tolerance)?))
        })?
    };
    if found.stops && !matches!(steps.pieces, Pieces::All) {
        let first = on.copy()?;
        match blend_edges(&first, &found.at, blend, steps)? {
            Through::Made => {
                if !sharp(&first)? {
                    on.take_from(&first);
                    return Ok(Through::Made);
                }
            }
            refused => {
                if let Pieces::WhereSharp(missed) = steps.pieces {
                    missed.set(true);
                    return Ok(refused);
                }
            }
        }
    }
    let picked_ends = with_body("blend_into_walls", snapshot, |_, b| {
        Ok(Ok::<_, Error>(end_points(b, &set.picked)?))
    })??;
    let joined = with_body("blend_into_walls", on, |k, b| {
        let native = b.edge_list().to_vec();
        let pieces: Vec<EdgeId> = found
            .at
            .iter()
            .chain(&found.missed)
            .filter_map(|&i| native.get(i).copied())
            .collect();
        Ok(Ok::<_, Error>(join_pieces(
            k,
            b,
            &pieces,
            &picked_ends,
            tolerance,
        )?))
    })??;
    if joined {
        let Some(again) = find()? else {
            return Ok(Through::Refused);
        };
        found = again;
    }
    let every: Vec<usize> = found.at.iter().chain(&found.missed).copied().collect();
    let stops = with_body("blend_into_walls", on, |k, b| {
        let native = b.edge_list();
        let every: Vec<EdgeId> = every
            .iter()
            .filter_map(|&i| native.get(i).copied())
            .collect();
        let stops = match (steps.ends, columns) {
            (Some(ends), Some(columns)) => run_no_further(b, &every, columns, ends)?,
            _ => true,
        };
        let runs_on =
            steps.square_only && chain_continuation(k, b, &every, BAND_CHAIN_TANGENCY)?.is_some();
        Ok(Ok::<_, Error>(stops && !runs_on))
    })??;
    if !stops {
        return Ok(Through::Refused);
    }
    match blend_edges(on, &every, blend, steps)? {
        Through::Made if sharp(on)? => Ok(Through::Refused),
        made => Ok(made),
    }
}

/// The edges of `set` found again on `on` (within `tolerance`). `None` where no edge runs through
/// one of the middles. `snapshot`: the body as it was given. `columns`: as [`blend_through`]'s.
fn find_again(
    on: &Body,
    snapshot: &Body,
    set: &Set,
    tolerance: f64,
    steps: Steps<'_>,
    columns: Option<&[WallColumn]>,
) -> Result<Option<Found>> {
    let samples = with_body("blend_into_walls", on, |k, b| {
        Ok(Ok::<_, Error>(edge_samples(k, b)?))
    })??;
    let pieces = with_body("blend_into_walls", snapshot, |k, b| {
        Ok(Ok::<_, Error>(on_picked(
            k,
            b,
            &set.picked,
            &samples,
            tolerance,
        )?))
    })??;
    with_body("blend_into_walls", on, |k, b| {
        let native = b.edge_list().to_vec();
        let mut at = Vec::new();
        let mut found = Vec::new();
        for m in &set.mids {
            let through = solidcore::blend::past_opening::edges_through(
                k,
                b,
                Vec3::new(m[0], m[1], m[2]),
                tolerance,
            )?;
            if through.is_empty() {
                return Ok(Ok::<_, Error>(None));
            }
            for e in through {
                if let Some(i) = native.iter().position(|&n| n == e) {
                    if !at.contains(&i) {
                        at.push(i);
                        found.push(e);
                    }
                }
            }
        }
        // (an open run of square walls) an edge found that runs on past the picked edges'
        // ends, but not within the columns, is joined to an edge not picked where the walls
        // between them were taken away (the next window's), whose blend would stay
        let stops = match (steps.ends, columns) {
            (Some(ends), Some(columns)) => run_no_further(b, &found, columns, ends)?,
            _ => true,
        };
        let runs_on =
            steps.square_only && chain_continuation(k, b, &found, BAND_CHAIN_TANGENCY)?.is_some();
        let stops = stops && !runs_on;
        let missed = pieces
            .iter()
            .enumerate()
            .filter(|&(i, &piece)| piece && !at.contains(&i))
            .map(|(i, _)| i)
            .collect();
        Ok(Ok(Some(Found { at, stops, missed })))
    })?
}

/// The blend of `steps` on the edges of `on` at `at`, in place, as [`blend_through`] says.
fn blend_edges(on: &Body, at: &[usize], blend: usize, steps: Steps<'_>) -> Result<Through> {
    let Steps {
        kind,
        size,
        options,
        split,
        in_turn,
        ..
    } = steps;
    let sizes = vec![size; at.len()];
    let blended = match blend_impl_in(
        on,
        None,
        kind,
        at,
        &sizes,
        &[],
        &[],
        Corners::Filled,
        options,
        in_turn,
        split,
    ) {
        Ok(made) => made.made,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        // a blend that failed, whatever size it was given since (#10843): the wall is not why.
        // Pinned by `a_slanted_end_of_a_rounded_slope_rounds_at_every_size`
        Err(e) if e.is_a_failure_given_a_size() => return Ok(Through::Refused),
        Err(Error::TooLarge { why, at, .. }) => return Ok(Through::TooLarge { why, at }),
        // no room, with its reason, and the edge where the kernel names one
        Err(Error::NoRoomBecause { why, at, .. }) => {
            return Ok(Through::TooLarge {
                why: Some(why),
                at: at.and_then(|a| match a {
                    RefusedAt::Edge(middle) => Some(middle),
                    RefusedAt::Point(_) => None,
                }),
            });
        }
        Err(e) if e.is_no_room() => {
            return Ok(Through::TooLarge {
                why: None,
                at: None,
            })
        }
        Err(_) => return Ok(Through::Refused),
    };
    with_body("blend_into_walls", on, |_, b| {
        let faces = b.face_list().to_vec();
        for i in &blended {
            if let Some(&f) = faces.get(*i) {
                b.add_attribute(
                    EntityRef::Face(f),
                    Attribute::application(
                        INTO_WALL_MADE_ID,
                        Behavior::Copy,
                        IntoWallMade { blend },
                    ),
                )?;
            }
        }
        Ok(Ok::<_, Error>(()))
    })??;
    Ok(Through::Made)
}

/// The convex blend `kind` of `each` (one size) on the edges at `edges` of `body` (through
/// `order`), refused as running into a wall standing on a face beside it, built as the module
/// says. `body` takes the result ([`IntoWalls::Made`]). [`IntoWalls::TooLarge`], `body`
/// untouched, where a wall's foot is left open on its cylinder and the step is not built at
/// this size, or the walls given back leave a picked edge sharp; [`IntoWalls::Failed`], `body`
/// untouched, where a step of it failed with an error
/// of its own. `None`, `body` untouched, where the kernel plans no wall, or, no foot left open
/// on a cylinder, a sweep or a boolean gives nothing or fails, the edges are not found again
/// without the walls, or the blend there is refused.
///
/// `no_room`: the blend was refused as having no room on its face. It is built only where a
/// planned wall leaves none at any size ([`WallColumn::leaves_no_room`]: one leaning over its
/// face, T-7242, or one whose foot is left open, ending on the picked edge,
/// tangency-labs/solidcraft#18424), and not with the loops' columns alone: a refusal beside
/// walls square to the face on feet that close into loops stands. `split`: the End split along
/// a notch's line the blends are built with ([`SplitEnds`]). `last`: the walls planned too as the
/// last answer to the refusal ([`LastWalls`]); `None` where none of them is planned. `pieces`:
/// which edges are blended where the cut parts a picked one ([`Pieces`]).
///
/// # Errors
/// The blend's cancellation, the session running out of fuel, and [`Error::ChangedMeanwhile`]
/// where `body` changed while this was built.
pub(super) fn blend_into_walls(
    body: &Body,
    order: Option<&crate::Order>,
    kind: Blend,
    edges: &[usize],
    each: &[f64],
    options: BlendOptions,
    no_room: bool,
    split: SplitEnds,
    last: LastWalls,
    pieces: Pieces<'_>,
) -> Result<Option<IntoWalls>> {
    let Some(&size) = each.first() else {
        return Ok(None);
    };
    if each.iter().any(|&r| r != size) || !matches!(kind, Blend::Round | Blend::Chamfer) {
        return Ok(None);
    }
    let (snapshot, copied_order, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    let part = Part {
        body,
        snapshot: &snapshot,
        order: copied_order.as_ref(),
        seen,
    };
    let answer = into_planned_walls(
        part, kind, edges, size, options, no_room, split, last, pieces,
    )?;
    // (solidcraft#22150) no wall on a flat face is in the way, or carrying those on does not
    // build it: a groove's side is planned from its distance to the edge, and the round can stay
    // clear of it and run into the bore's floor. A round's only: a chamfer past the face it runs
    // along keeps its refusal. A lone round that keeps the far edge of the face it is wider than
    // ([`EdgeOverflow`]) does not run past it: the run-outs tried next keep that edge
    let keep_edges = edges.len() == 1 && options.edge_overflow.keeps_edges();
    // (not in the last answers either: the call before them tried it)
    let last_answer = last != LastWalls::No;
    if answer.is_some() || kind != Blend::Round || no_room || last_answer || keep_edges {
        return Ok(answer);
    }
    past_bores(part, edges, size, options, split, pieces)
}

/// The part a blend into walls is made on.
#[derive(Clone, Copy)]
struct Part<'a> {
    /// The caller's body, which takes the result.
    body: &'a Body,
    /// A copy of it, which the plan and the build read.
    snapshot: &'a Body,
    /// The caller's order, on the copy.
    order: Option<&'a crate::Order>,
    /// How often the body had been opened to change when it was copied.
    seen: u64,
}

/// The edges at `edges` of `b` (through `order`), where all of them are convex; `None` where one
/// is concave (a blend that adds material is the overflow's, not this) or not found.
///
/// # Errors
/// The kernel's errors reading the edges.
fn convex_edges(
    k: &Kernel,
    b: &mut Brep,
    order: Option<&crate::Order>,
    edges: &[usize],
) -> solidcore::Result<Option<Vec<EdgeId>>> {
    let edge_order = order.map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
    let mut picked = Vec::new();
    for &i in edges {
        match edge_order.get(i) {
            Some(&e) if b.edge_list().contains(&e) => picked.push(e),
            _ => return Ok(None),
        }
    }
    for &e in &picked {
        if solidcore::blend::fillet_solver::p5::is_concave_edge(k, b, e)? {
            return Ok(None);
        }
    }
    Ok(Some(picked))
}

/// The middle of each of `picked`, by which it is found again. `None` where one has none.
///
/// # Errors
/// The kernel's errors reading the edges.
fn middles(k: &Kernel, b: &Brep, picked: &[EdgeId]) -> solidcore::Result<Option<Vec<[f64; 3]>>> {
    let mut mids = Vec::new();
    for &e in picked {
        match edge_point(k, b, e)? {
            Some(p) => mids.push(p),
            None => return Ok(None),
        }
    }
    Ok(Some(mids))
}

/// The round of `size` on the edges at `edges` of a bore's wall, refused as running into the bore's
/// flat floor (solidcraft#22150): built on the bore carried on below the floor, the material there
/// given back, and then every other picked edge blended on that ([`turns`]). `None`, the body
/// untouched, where no such floor is planned or a step gives nothing or fails.
///
/// # Errors
/// As [`blend_into_walls`].
fn past_bores(
    part: Part<'_>,
    edges: &[usize],
    size: f64,
    options: BlendOptions,
    split: SplitEnds,
    pieces: Pieces<'_>,
) -> Result<Option<IntoWalls>> {
    let planned = with_body("blend_into_walls", part.snapshot, |k, b| {
        let Some(picked) = convex_edges(k, b, part.order, edges)? else {
            return Ok(Ok(None));
        };
        let columns = plan_bores(k, b, &picked, size)?;
        if columns.is_empty() {
            return Ok(Ok(None));
        }
        let Some(order) = turns(k, b, &picked, &columns, size)? else {
            return Ok(Ok(None));
        };
        let Some(mids) = middles(k, b, &picked)? else {
            return Ok(Ok(None));
        };
        let expect = blend_expect(k, b, options.contract)?.judged_by(options.judge);
        Ok(Ok::<_, Error>(Some((columns, order, picked, mids, expect))))
    })??;
    let Some((columns, order, picked, mids, expect)) = planned else {
        return Ok(None);
    };
    let through = |places: &[usize]| Set {
        mids: places
            .iter()
            .filter_map(|&i| mids.get(i).copied())
            .collect(),
        picked: places
            .iter()
            .filter_map(|&i| picked.get(i).copied())
            .collect(),
    };
    let first: Vec<Set> = order.first.iter().map(|set| through(set)).collect();
    let steps = Steps {
        ends: None,
        expect,
        kind: Blend::Round,
        size,
        options,
        split,
        square_only: false,
        pieces,
        in_turn: InTurn::Yes,
    };
    match build(
        part.snapshot,
        &columns,
        &[],
        &first,
        &through(&order.second),
        steps,
    ) {
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => Err(e),
        Ok(Some(Built::Made(out, made))) => {
            if part.body.take_from_unchanged(&out, part.seen) {
                Ok(Some(IntoWalls::Made(made)))
            } else {
                Err(Error::ChangedMeanwhile)
            }
        }
        // the kernel's refusal stands
        Ok(Some(Built::TooLarge { .. }) | None) | Err(_) => Ok(None),
    }
}

/// [`blend_into_walls`] on the walls that [`plan`] and [`plan_on_spheres`] find.
///
/// # Errors
/// As [`blend_into_walls`].
fn into_planned_walls(
    part: Part<'_>,
    kind: Blend,
    edges: &[usize],
    size: f64,
    options: BlendOptions,
    no_room: bool,
    split: SplitEnds,
    last: LastWalls,
    pieces: Pieces<'_>,
) -> Result<Option<IntoWalls>> {
    let Part {
        body,
        snapshot,
        order: copied_order,
        seen,
    } = part;
    let square_runs = matches!(last, LastWalls::SquareRuns { .. });
    let square_only = last == LastWalls::SquareRuns { only: true };
    let round_walls = last == LastWalls::Round;
    let planned = with_body("blend_into_walls", snapshot, |k, b| {
        let Some(picked) = convex_edges(k, b, copied_order, edges)? else {
            return Ok(Ok(None));
        };
        let mut columns = plan(k, b, &picked, size, square_runs, round_walls)?;
        if round_walls && !columns.iter().any(WallColumn::round) {
            return Ok(Ok(None));
        }
        if square_only {
            columns.retain(|c| !c.half_spaces.is_empty() && !c.leans());
        }
        // walls on a sphere: a round's only, and not where there was no room on a flat face. Not
        // in the last answer either: the call before it tried them
        let spheres = if kind == Blend::Round && !no_room && !square_runs {
            plan_on_spheres(k, b, &picked, size)?
        } else {
            Vec::new()
        };
        if columns.is_empty() && spheres.is_empty() {
            return Ok(Ok(None));
        }
        // the last answer only where it plans an open run of square walls, which the first
        // did not
        if square_runs
            && !columns
                .iter()
                .any(|c| !c.half_spaces.is_empty() && !c.leans())
        {
            return Ok(Ok(None));
        }
        // material given back in one face's column must not undo the blend of another's edge
        if square_runs {
            for column in &columns {
                if column.holds_another(k, b, &picked, size)? {
                    return Ok(Ok(None));
                }
            }
        }
        // a blend refused for no room on its face is built here only where a planned wall
        // leaves none at any size: one leaning over that face (T-7242), or one whose foot is
        // left open, ending on the picked edge where the face narrows to a point (SolidCraft
        // #18424). A refusal beside walls square to the face on closed loops stands
        if no_room && !columns.iter().any(WallColumn::leaves_no_room) {
            return Ok(Ok(None));
        }
        // (SolidCraft #18424) the order: the picked edges of the planned faces first, on
        // the part without the walls (each set that meets in corners a blend of its own),
        // and, where a wall's foot is left open, every other picked edge next, on what
        // those left. `None` where no order builds them all
        let order = turns(k, b, &picked, &columns, size)?;
        // material given back in a round wall's column must not undo a blend made before it
        if let Some(order) = &order {
            let first: Vec<EdgeId> = order
                .first
                .iter()
                .flatten()
                .filter_map(|&i| picked.get(i).copied())
                .collect();
            for column in columns.iter().filter(|c| c.round()) {
                if column.holds_above(k, b, &first, size)? {
                    return Ok(Ok(None));
                }
            }
        }
        // the loops' columns on the faces whose every foot closes into a loop, alone, and their
        // order (see below)
        let closed: Vec<WallColumn> = if !no_room && columns.iter().any(WallColumn::open) {
            columns
                .iter()
                .filter(|c| {
                    !c.open()
                        && !columns
                            .iter()
                            .any(|o| o.open_ends.is_some() && o.face == c.face)
                })
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        let closed = if closed.is_empty() {
            None
        } else {
            turns(k, b, &picked, &closed, size)?
        };
        let Some(mids) = middles(k, b, &picked)? else {
            return Ok(Ok(None));
        };
        let ends = if square_runs {
            Some(end_points(b, &picked)?)
        } else {
            None
        };
        let expect = blend_expect(k, b, options.contract)?.judged_by(options.judge);
        Ok(Ok::<_, Error>(Some((
            columns, spheres, picked, mids, order, closed, ends, expect,
        ))))
    })??;
    let Some((columns, spheres, picked, mids, order, closed, ends, expect)) = planned else {
        return Ok(None);
    };
    let ends = ends.as_deref();
    let take = |out: &Body, made: Vec<usize>| {
        if body.take_from_unchanged(out, seen) {
            Ok(Some(IntoWalls::Made(made)))
        } else {
            Err(Error::ChangedMeanwhile)
        }
    };
    // (SolidCraft #18424) whether a wall's foot is left open on its cylinder: the step is
    // built from the blend of the narrowing face on the part without its walls, which builds
    // below some size, so a size at which it is not built is too large
    let stepped = columns.iter().any(|c| c.open_ends.is_some());
    // what stands where nothing is built: the kernel's refusal (`None`), too large, or the
    // error of a step that failed
    let mut refusal = None;
    // the picked edges again, through their middles: those of each first blend, and those
    // blended next
    let through = |places: &[usize]| Set {
        mids: places
            .iter()
            .filter_map(|&i| mids.get(i).copied())
            .collect(),
        picked: places
            .iter()
            .filter_map(|&i| picked.get(i).copied())
            .collect(),
    };
    // a round wall's own rim first, on the part as it is, then the others on what that left,
    // planned again there: fewer edges each time
    if let Some(order) = order.as_ref().filter(|o| !o.before.is_empty()) {
        let rest: Vec<usize> = (0..picked.len())
            .filter(|i| !order.before.contains(i))
            .collect();
        let tolerance = columns.iter().map(|c| c.tolerance).fold(0.0_f64, f64::max);
        let steps = Steps {
            ends: None,
            expect,
            kind,
            size,
            options: BlendOptions {
                judge: None,
                ..options
            },
            split,
            square_only,
            pieces,
            in_turn: InTurn::Yes,
        };
        let out = snapshot.copy()?;
        let rim = through(&order.before);
        let Through::Made =
            blend_through(&out, snapshot, &rim, usize::MAX, tolerance, steps, None)?
        else {
            return Ok(None);
        };
        let Some(found) = find_again(&out, snapshot, &through(&rest), tolerance, steps, None)?
        else {
            return Ok(None);
        };
        let at: Vec<usize> = found.at.into_iter().chain(found.missed).collect();
        let sizes = vec![size; at.len()];
        return match blend_into_walls(
            &out, None, kind, &at, &sizes, options, no_room, split, last, pieces,
        )? {
            Some(IntoWalls::Made(made)) => take(&out, made),
            other => Ok(other),
        };
    }
    let every_edge = || Set {
        mids: mids.clone(),
        picked: picked.clone(),
    };
    let steps = Steps {
        ends,
        expect,
        kind,
        size,
        options,
        split,
        square_only,
        pieces,
        in_turn: InTurn::Yes,
    };
    // (#36232) with walls on a sphere alone the flat faces' columns are not tried
    if let Some(order) = order.as_ref().filter(|_| !columns.is_empty()) {
        let first: Vec<Set> = order.first.iter().map(|set| through(set)).collect();
        let second = through(&order.second);
        let columns = &order.columns;
        if let Some(&at) = first.iter().flat_map(|set| &set.mids).next() {
            let built = build(snapshot, columns, &[], &first, &second, steps);
            // another opening within the columns' outlines (the next window, a thin wall
            // away), or another feature within one carried on past a leaning wall: once more
            // with the outlines close beside the walls, where the first gave nothing
            let gave_nothing = matches!(built, Ok(None) | Err(_))
                && !matches!(built, Err(Error::Cancelled | Error::OutOfFuel { .. }));
            // the leaning walls' outlines first, then every one
            for leaning_only in [true, false] {
                let drawn = |c: &WallColumn| c.beside.is_some() && c.leans() == leaning_only;
                if !gave_nothing || !columns.iter().any(drawn) {
                    continue;
                }
                let near: Vec<WallColumn> = columns
                    .iter()
                    .map(|c| {
                        c.drawn_in()
                            .filter(|_| !leaning_only || c.leans())
                            .unwrap_or_else(|| c.clone())
                    })
                    .collect();
                match build(snapshot, &near, &[], &first, &second, steps) {
                    Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
                    Ok(Some(Built::Made(out, made))) => return take(&out, made),
                    Ok(Some(Built::TooLarge { .. }) | None) | Err(_) => {}
                }
            }
            match built {
                Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
                Ok(Some(Built::Made(out, made))) => return take(&out, made),
                // a blend too large, or none of a first blend left with the walls
                Ok(Some(Built::TooLarge { at, why })) => {
                    refusal = Some(IntoWalls::TooLarge { at, why });
                }
                // (SolidCraft #18424) a foot left open, and a step gives nothing at this
                // size: too large, as smaller sizes build there
                Ok(None) if stepped => {
                    refusal = Some(IntoWalls::TooLarge { at, why: None });
                }
                // and a step that failed (a sweep, a boolean, the check of the body built):
                // no refusal of the size, so its own error
                Err(e) if stepped => refusal = Some(IntoWalls::Failed(e)),
                // a foot closing into a loop and an open run of planes keep the kernel's
                // refusal
                Ok(None) | Err(_) => {}
            }
        }
    }
    // the columns of feet that close no loop are new (T-7242's open runs of planes, SolidCraft
    // #18424's cylinders carried on): where the build with them gives nothing (a boolean, the
    // blend on the part without the walls, no order for the two turns), the plan as it was
    // before them, alone: the loops' columns on the faces whose every foot closes into a loop
    // (a face with a foot left open on a cylinder had no plan), every picked edge in the one
    // blend. The refusal stands only where those refuse too. A blend refused for no room was
    // not built before them, and is built with them only
    if let Some(order) = &closed {
        let first: Vec<Set> = order.first.iter().map(|set| through(set)).collect();
        match build(
            snapshot,
            &order.columns,
            &[],
            &first,
            &through(&order.second),
            steps,
        ) {
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            Ok(Some(Built::Made(out, made))) => return take(&out, made),
            Ok(Some(Built::TooLarge { .. }) | None) | Err(_) => {}
        }
    }
    // (#36232) walls on a sphere, with the flat faces' columns: only where those alone do not
    // build. The blends in the order above; where no order builds the picked edges beside a
    // foot left open, every picked edge in the one blend, beside the faces whose feet that
    // order does not concern (a face with a foot left open on a cylinder had no plan before)
    if !spheres.is_empty() {
        let (flat, first, second) = match &order {
            Some(order) => (
                order.columns.clone(),
                order.first.iter().map(|set| through(set)).collect(),
                through(&order.second),
            ),
            None => (
                columns
                    .iter()
                    .filter(|c| {
                        !columns
                            .iter()
                            .any(|o| o.open_ends.is_some() && o.face == c.face)
                    })
                    .cloned()
                    .collect(),
                vec![every_edge()],
                through(&[]),
            ),
        };
        match build(snapshot, &flat, &spheres, &first, &second, steps) {
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            Ok(Some(Built::Made(out, made))) => return take(&out, made),
            // as on `main`: the error stands where the kernel's refusal would
            Err(e) if refusal.is_none() => return Err(e),
            Ok(Some(Built::TooLarge { .. }) | None) | Err(_) => {}
        }
    }
    Ok(refusal)
}

/// Which run of joined edges each edge is in, as the place of the run's first, by the vertices
/// each `ends` at.
fn joined_runs(ends: &[[Option<VertexId>; 2]]) -> Vec<usize> {
    let mut run: Vec<usize> = (0..ends.len()).collect();
    for (i, at) in ends.iter().enumerate() {
        for (j, other) in ends.iter().enumerate().skip(i + 1) {
            if !at.iter().flatten().any(|v| other.contains(&Some(*v))) {
                continue;
            }
            if let (Some(&a), Some(&c)) = (run.get(i), run.get(j)) {
                let (first, second) = (a.min(c), a.max(c));
                for r in run.iter_mut().filter(|r| **r == second) {
                    *r = first;
                }
            }
        }
    }
    run
}

/// Which run of joined edges each of `edges` of `body` (through `order`) is in, as the place in
/// `edges` of the run's first, where a blend of `size` on them runs into an open run of walls
/// square to its face and they are more than one run: a window's top and bottom edges. `None`
/// where no such walls are planned, an edge is concave or not found, or all are one run.
///
/// Such edges are built a run at a time ([`super::square_walls`]): [`build`] gives a
/// column's material back as it was before the blend, and the column of one run's walls holds
/// the edges of another (the box below a window's ceiling holds its sill), whose blend the
/// material given back would undo.
///
/// # Errors
/// The kernel's errors copying the body, reading the edges and planning the walls.
pub(super) fn separate_square_runs(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    size: f64,
) -> Result<Option<Vec<usize>>> {
    // one run of joined edges, as most blends are, is told from the body as it is
    let runs = read_body("separate_square_runs", body, |_, b| {
        let edge_order = order.map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let mut ends = Vec::new();
        for &i in edges {
            match edge_order.get(i) {
                Some(&e) if b.edge_list().contains(&e) => {
                    ends.push([edge::start_vertex(b, e)?, edge::end_vertex(b, e)?]);
                }
                _ => return Ok(None),
            }
        }
        let run = joined_runs(&ends);
        Ok(run.iter().any(|&r| r != 0).then_some(run))
    })?;
    let Some(run) = runs else {
        return Ok(None);
    };
    // the rest on a copy: opened to change, the body itself would count as changed, and the result
    // of a later try of this blend would not be kept ([`crate::body::expecting_unchanged`])
    let (copy, mapped) = match order {
        Some(o) => {
            let (copy, mapped, _) = body.copy_counted_with_order(o)?;
            (copy, Some(mapped))
        }
        None => (body.copy()?, None),
    };
    with_body("separate_square_runs", &copy, |k, b| {
        let edge_order = mapped.map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let mut picked = Vec::with_capacity(edges.len());
        for &i in edges {
            match edge_order.get(i) {
                Some(&e) if b.edge_list().contains(&e) => picked.push(e),
                _ => return Ok(Ok(None)),
            }
        }
        for &e in &picked {
            if solidcore::blend::fillet_solver::p5::is_concave_edge(k, b, e)? {
                return Ok(Ok(None));
            }
        }
        let square = plan(k, b, &picked, size, true, false)?
            .iter()
            .any(|c| !c.half_spaces.is_empty() && !c.leans());
        Ok(Ok::<_, Error>(square.then_some(run)))
    })?
}

/// Whether a blend of `each` on `edges` of `body` (through `order`) has an open run of walls
/// square to its face planned: where not, [`super::square_walls`] builds nothing.
///
/// # Errors
/// The kernel's errors copying the body, reading the edges and planning the walls.
pub(super) fn plans_square_runs(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    each: &[f64],
) -> Result<bool> {
    let Some(&size) = each.first() else {
        return Ok(false);
    };
    if each.iter().any(|&r| r != size) {
        return Ok(false);
    }
    // on a copy: planning opens the body to change, which the caller's other tries would take for
    // another call's edit
    let order = order.cloned().unwrap_or_else(|| body.own_order());
    let (copy, order, _) = body.copy_counted_with_order(&order)?;
    with_body("plans_square_runs", &copy, |k, b| {
        let mut picked = Vec::with_capacity(edges.len());
        for &i in edges {
            match order.edges.get(i) {
                Some(&e) if b.edge_list().contains(&e) => picked.push(e),
                _ => return Ok(false),
            }
        }
        for &e in &picked {
            if solidcore::blend::fillet_solver::p5::is_concave_edge(k, b, e)? {
                return Ok(false);
            }
        }
        Ok(plan(k, b, &picked, size, true, false)?
            .iter()
            .any(|c| !c.half_spaces.is_empty() && !c.leans()))
    })
}

// whether the tests force the build with the columns of feet that close no loop to fail, to
// check the fallback to the closed loops' columns
#[cfg(test)]
thread_local! {
    static FAIL_OPEN_RUNS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    // how many builds FAIL_OPEN_RUNS failed
    static FAILED_OPEN_RUNS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    // the test the tests have the check of the body built fail, to check what a step's error
    // becomes
    static FAIL_CHECK: std::cell::Cell<Option<crate::SolidTest>> =
        const { std::cell::Cell::new(None) };
}

/// How [`build`] blends, the same for each of its blends.
#[derive(Clone, Copy)]
struct Steps<'a> {
    /// The picked edges' end points, where the edges a first blend finds on the part without
    /// the walls must run no further ([`run_no_further`]): asked only for the last answer
    /// with open runs of square walls; `None` elsewhere.
    ends: Option<&'a [Vec3]>,
    /// What the body built must pass.
    expect: Expect,
    /// The blend.
    kind: Blend,
    /// Its one size.
    size: f64,
    /// Its options.
    options: BlendOptions,
    /// The End split along a notch's line ([`SplitEnds`]).
    split: SplitEnds,
    /// With the open runs of square walls alone ([`blend_into_walls`]): the blend must end by
    /// itself without the walls. Not built where its edge runs on smoothly there (it would be
    /// capped square to the edge, not on the walls) or it cuts the material under them. No foot
    /// is left open on a cylinder then, so one blend holds every picked edge ([`turns`]).
    square_only: bool,
    /// Which edges are blended where the cut parts a picked one.
    pieces: Pieces<'a>,
    /// Whether the blend is one that is never itself built in turns or into walls: every one but
    /// that after the walls are given back beside loops alone, whose edges can run into walls of
    /// their own (a plate with a post on each side).
    in_turn: InTurn,
}

/// What [`build`] made of the planned columns.
enum Built {
    /// The body built, and the faces the blend made, by index in its face list.
    Made(Box<Body>, Vec<usize>),
    /// (tangency-labs/solidcraft#18424) Not built, a wall's foot left open on its cylinder:
    /// one of the blends is refused as too large (the kernel's reason, where it gives one),
    /// or the walls carried on take back all that one of the blends on the part without them
    /// made ([`RoomReason::RunsIntoMaterial`]). Whatever the feet, not built either where the
    /// walls given back leave a picked edge sharp ([`left_sharp_before`], the same reason).
    TooLarge {
        /// The middle of a picked edge of that blend, or of the edge left sharp.
        at: [f64; 3],
        /// Why there is no room.
        why: Option<RoomReason>,
    },
}

/// The walls' material `over`, carried on through the face of `column`, with the rounds made
/// earlier along those walls ([`WallColumn::rounds`]) carried on too where the blend ends on them
/// ([`EarlierRound::ends_blend`]), and `under`, the part in front of that face. A chamfer past
/// them ends on the wall alone, and there the material stays sharp. `None` where such a round
/// cannot be carried on.
///
/// Where a round turns before the face, the part's own round is replaced from there on
/// ([`rounds_in_one_piece`]). Where that does not build, the two rounds meet at the face, a hair
/// apart.
fn with_rounds_carried_on(
    mut over: Body,
    under: Option<Body>,
    column: &WallColumn,
    steps: Steps<'_>,
) -> Result<Option<(Body, Option<Body>)>> {
    let mut turning = Vec::new();
    for earlier in &column.rounds {
        if !earlier.ends_blend(steps.size, steps.kind == Blend::Round, column.tolerance) {
            continue;
        }
        let carried = match carried_round(&over, earlier, column, steps) {
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            Ok(Some(carried)) => carried,
            Ok(None) | Err(_) => return Ok(None),
        };
        if carried.turns.is_some() && under.is_some() {
            turning.push((earlier, carried));
            continue;
        }
        let Some(rounded) = boolean_or_none(over, carried.taken, BooleanOp::Subtract)? else {
            return Ok(None);
        };
        over = rounded;
    }
    if let Some(under) = under.as_ref().filter(|_| !turning.is_empty()) {
        if let Some(whole) = rounds_in_one_piece(&over, under, &turning, column)? {
            return Ok(Some((whole, None)));
        }
        for (_, carried) in turning {
            let Some(rounded) = boolean_or_none(over, carried.taken, BooleanOp::Subtract)? else {
                return Ok(None);
            };
            over = rounded;
        }
    }
    Ok(Some((over, under)))
}

/// `over` and `under` of [`with_rounds_carried_on`] joined, with the rounds `turning`, which turn
/// before the face ([`turns_before_face`]), each in one piece. The part's own rounds run on
/// straight to the face, and the ball does not. So from the section where each turns, its corner is
/// filled sharp again, and all of them are then cut as carried on: there is no seam at the face,
/// where the two differ by a hair. `None` where a step does not build.
///
/// # Errors
/// A cancel and a spent budget, and a body that can't be copied.
fn rounds_in_one_piece(
    over: &Body,
    under: &Body,
    turning: &[(&EarlierRound, CarriedRound)],
    column: &WallColumn,
) -> Result<Option<Body>> {
    let front = swept(&rectangle(column.box_corners), column.up, column.below)?;
    let Some(mut whole) = boolean_or_none(under.copy()?, over.copy()?, BooleanOp::Union)? else {
        return Ok(None);
    };
    let mut cuts = Vec::new();
    for (earlier, carried) in turning {
        let Some(start) = carried.turns else {
            continue;
        };
        let [corner, behind] = earlier.parted(column.up, start);
        let corner = swept(&rectangle(corner.corners), earlier.along, corner.length)?;
        let behind = swept(&rectangle(behind.corners), -earlier.along, behind.length)?;
        let corner = boolean_or_none(corner, front.copy()?, BooleanOp::Intersect)?;
        let behind = boolean_or_none(behind, front.copy()?, BooleanOp::Intersect)?;
        let (Some(corner), Some(behind)) = (corner, behind) else {
            return Ok(None);
        };
        // the part keeps its own round behind the section
        let cut = boolean_or_none(carried.taken.copy()?, behind, BooleanOp::Subtract)?;
        let filled = boolean_or_none(whole, corner, BooleanOp::Union)?;
        let (Some(cut), Some(filled)) = (cut, filled) else {
            return Ok(None);
        };
        cuts.push(cut);
        whole = filled;
    }
    for cut in cuts {
        let Some(rounded) = boolean_or_none(whole, cut, BooleanOp::Subtract)? else {
            return Ok(None);
        };
        whole = rounded;
    }
    Ok(Some(whole))
}

/// The boolean of `a` and `b`; `None` where it fails: it does not build this way.
///
/// # Errors
/// A cancel and a spent budget.
fn boolean_or_none(a: Body, b: Body, op: BooleanOp) -> Result<Option<Body>> {
    match crate::boolean::boolean(a, b, op) {
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => Err(e),
        made => Ok(made.unwrap_or(None)),
    }
}

/// An earlier round carried on ([`carried_round`]).
struct CarriedRound {
    /// What the round takes off the walls' material and the block it starts on.
    taken: Body,
    /// Where it turns before the face ([`turns_before_face`]).
    turns: Option<f64>,
}

/// The round `earlier` carried on through `over`, as [`with_rounds_carried_on`] says. It starts
/// back on a block put against the material, as it did on the part. `None` where a step gives
/// nothing.
fn carried_round(
    over: &Body,
    earlier: &EarlierRound,
    column: &WallColumn,
    steps: Steps<'_>,
) -> Result<Option<CarriedRound>> {
    let [block, window] = earlier
        .stock(column.up, steps.size, steps.kind == Blend::Round)
        .map(|part| swept(&rectangle(part.corners), earlier.along, part.length));
    let (block, window) = (block?, window?);
    let Some(near) = crate::boolean::boolean(over.copy()?, window, BooleanOp::Intersect)? else {
        return Ok(None);
    };
    let Some(sharp) = crate::boolean::boolean(near, block, BooleanOp::Union)? else {
        return Ok(None);
    };
    let round = sharp.copy()?;
    let edges = with_body("blend_into_walls", &round, |k, b| {
        let chain = carried_round_edges(k, b, earlier, column.tolerance)?;
        Ok(Ok::<_, Error>(
            b.edge_list()
                .iter()
                .enumerate()
                .filter(|(_, e)| chain.contains(e))
                .map(|(i, _)| i)
                .collect::<Vec<usize>>(),
        ))
    })??;
    if edges.is_empty() {
        return Ok(None);
    }
    blend_impl_in(
        &round,
        None,
        Blend::Round,
        &edges,
        &vec![earlier.radius; edges.len()],
        &[],
        &[],
        Corners::Filled,
        BlendOptions {
            judge: None,
            ..steps.options
        },
        InTurn::Yes,
        SplitEnds::No,
    )?;
    let turns = with_body("blend_into_walls", &round, |k, b| {
        Ok(Ok::<_, Error>(turns_before_face(
            k,
            b,
            earlier,
            column.up,
            column.tolerance,
        )?))
    })??;
    let Some(taken) = crate::boolean::boolean(sharp, round, BooleanOp::Subtract)? else {
        return Ok(None);
    };
    Ok(Some(CarriedRound { taken, turns }))
}

/// The rectangle through `corners` as a sweep's profile.
fn rectangle([c0, c1, c2, c3]: [Vec3; 4]) -> Vec<Curve> {
    [(c0, c1), (c1, c2), (c2, c3), (c3, c0)]
        .into_iter()
        .map(|(a, b)| Curve::Line {
            start: a3(a),
            end: a3(b),
        })
        .collect()
}

/// The solid of the wall `wall` standing on a sphere of `snapshot`, outside the ball, and the
/// same solid carried on into the ball. `None` where that solid is not the wall's alone (another
/// piece of the part, or an outline on the sphere off the wall's feet), or the offset that
/// carries it on is refused, as one whose walls have no certified extension is.
fn carried_into_ball(snapshot: &Body, wall: &SphereWall) -> Result<Option<(Body, Body)>> {
    let boxed = swept(&rectangle(wall.box_corners), wall.up, wall.height)?;
    let Some(near) = crate::boolean::boolean(snapshot.copy()?, boxed, BooleanOp::Intersect)? else {
        return Ok(None);
    };
    let ball = crate::make_sphere(a3(wall.center), wall.radius)?;
    let Some(stump) = crate::boolean::boolean(near, ball, BooleanOp::Subtract)? else {
        return Ok(None);
    };
    if stump.solid_count()? != 1 {
        return Ok(None);
    }
    let (_, order) = stump.to_record()?;
    let (faces, outline) = with_body("blend_into_walls", &stump, |k, b| {
        let (on, outline) = sphere_faces(k, b, wall)?;
        let at: Vec<usize> = order
            .faces
            .iter()
            .enumerate()
            .filter(|(_, f)| on.contains(f))
            .map(|(i, _)| i)
            .collect();
        Ok(Ok::<_, Error>((at, outline)))
    })??;
    if faces.is_empty() || outline.is_empty() {
        return Ok(None);
    }
    let alone = with_body("blend_into_walls", snapshot, |k, b| {
        Ok(Ok::<_, Error>(on_feet(k, b, wall, &outline)?))
    })??;
    if !alone {
        return Ok(None);
    }
    let carried = stump.copy()?;
    let (_, order) = carried.to_record()?;
    match crate::offset::offset_faces(&carried, &order, &faces, wall.depth) {
        Ok(()) => Ok(Some((stump, carried))),
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => Err(e),
        Err(_) => Ok(None),
    }
}

/// [`blend_into_walls`]'s steps for the planned `columns` and the walls on `spheres`, on a copy
/// of `snapshot`: the part without the walls, the blends there, each through the edges at one
/// of `first`, the walls given back, and (tangency-labs/solidcraft#18424) the blend through
/// the edges at `second` on that. `None` where a sweep or a boolean gives nothing, a wall on a
/// sphere is not carried on, the edges are not found again, a blend is refused, or an edge of
/// a first blend runs on past [`Steps::ends`], the picked edges' end points
/// ([`run_no_further`]; not asked where `None`), or where [`Steps::square_only`] says.
/// [`Built::TooLarge`] where an edge of `first` is left sharp ([`left_sharp_before`]) short of
/// the walls it runs into ([`WallColumn::ends_before`]): a column holds
/// whatever the part has within it, a picked edge within the column too, and the material
/// given back there undoes that edge's blend.
///
/// # Errors
/// Those of the sweeps, the booleans and the blends, and the check of the body built
/// refusing it.
fn build(
    snapshot: &Body,
    columns: &[WallColumn],
    spheres: &[SphereWall],
    first: &[Set],
    second: &Set,
    steps: Steps<'_>,
) -> Result<Option<Built>> {
    let built = build_once(snapshot, columns, spheres, first, second, steps, true)?;
    // where the blend stays within no earlier round but only just reaches its end, the wall is
    // there too, and a round that cannot be carried on leaves every column its sharp walls
    let round = steps.kind == Blend::Round;
    let mut carried = false;
    for column in columns {
        for earlier in &column.rounds {
            if earlier.holds_blend(steps.size, round, column.tolerance) {
                return Ok(built);
            }
            carried |= earlier.ends_blend(steps.size, round, column.tolerance);
        }
    }
    if built.is_some() || !carried {
        return Ok(built);
    }
    build_once(snapshot, columns, spheres, first, second, steps, false)
}

/// [`build`] with the rounds made earlier along the walls carried on ([`with_rounds_carried_on`])
/// where `carry` says so, and with the walls sharp where not.
fn build_once(
    snapshot: &Body,
    columns: &[WallColumn],
    spheres: &[SphereWall],
    first: &[Set],
    second: &Set,
    steps: Steps<'_>,
    carry: bool,
) -> Result<Option<Built>> {
    let Steps {
        expect,
        options,
        square_only,
        ..
    } = steps;
    #[cfg(test)]
    if FAIL_OPEN_RUNS.with(std::cell::Cell::get) && columns.iter().any(WallColumn::open) {
        FAILED_OPEN_RUNS.with(|n| n.set(n.get() + 1));
        return Ok(None);
    }
    // (SolidCraft #18424) whether a wall's foot is left open on its cylinder
    let open = columns.iter().any(|c| c.open_ends.is_some());
    // the part without the walls' solids: each column's box below the face cut away (all of
    // the part on that side within it, the walls' solids and anything else, given back whole at
    // the end: no side of the box lies on a wall, so the cut meets no wall along a face); and
    // what the part has within each column above the face
    let mut without = snapshot.copy()?;
    let mut back = Vec::new();
    // the material under the walls, which the blend must leave whole (`square_only`)
    let mut whole = Vec::new();
    // (T-7242) the pieces of the leaning walls' columns, joined to one another as they come
    // (small bodies) and joined to the part once at the end: one boolean with the whole part
    // in place of one per piece
    let mut leaning: Option<Body> = None;
    for column in columns {
        if let Some(wide) = column.bore {
            // the round reaches out past the bore below its floor too, so what is given back
            // reaches further than what is cut
            let circle: Vec<Curve> = column
                .pieces
                .iter()
                .map(|piece| match piece {
                    WallPiece::Arc {
                        center,
                        axis,
                        reference,
                        sweep,
                        ..
                    } => curve(&WallPiece::Arc {
                        center: *center,
                        axis: *axis,
                        reference: *reference,
                        radius: wide,
                        sweep: *sweep,
                    }),
                    other => curve(other),
                })
                .collect();
            let slab = swept(&circle, column.up, column.above)?;
            let Some(given) =
                crate::boolean::boolean(snapshot.copy()?, slab, BooleanOp::Intersect)?
            else {
                return Ok(None);
            };
            back.push(given);
            let profile: Vec<Curve> = column.pieces.iter().map(curve).collect();
            let carried_on = swept(&profile, column.up, column.above)?;
            let Some(cut) = crate::boolean::boolean(without, carried_on, BooleanOp::Subtract)?
            else {
                return Ok(None);
            };
            without = cut;
            continue;
        }
        let [c0, c1, c2, c3] = column.box_corners;
        let rect: Vec<Curve> = [(c0, c1), (c1, c2), (c2, c3), (c3, c0)]
            .into_iter()
            .map(|(a, b)| Curve::Line {
                start: a3(a),
                end: a3(b),
            })
            .collect();
        let boxed = swept(&rect, column.up, column.below)?;
        let mut under =
            crate::boolean::boolean(snapshot.copy()?, boxed.copy()?, BooleanOp::Intersect)?;
        let Some(cut) = crate::boolean::boolean(without, boxed, BooleanOp::Subtract)? else {
            return Ok(None);
        };
        without = cut;
        let profile: Vec<Curve> = column.pieces.iter().map(curve).collect();
        // (T-7242) an open run of planar walls at any slope, each carried on along its own
        // slope: the box's slab below the face, cut to every wall's half-space on its material
        // side, so the column has the outline of the box cut above
        let mut above = if column.half_spaces.is_empty() {
            swept(&profile, column.up, column.above)?
        } else {
            let down: Vec<Curve> = [(c0, c1), (c1, c2), (c2, c3), (c3, c0)]
                .into_iter()
                .map(|(a, b)| Curve::Line {
                    start: a3(a - column.up * column.above),
                    end: a3(b - column.up * column.above),
                })
                .collect();
            let slab = swept(&down, column.up, column.above)?;
            // the walls' material: the common part of their half-spaces where they bound a
            // convex piece, their union where the run wraps round a gap
            let mut walls: Option<Body> = None;
            for h in &column.half_spaces {
                let pieces: Vec<Curve> = h.pieces.iter().map(curve).collect();
                let half = swept(&pieces, h.slope, h.length)?;
                walls = match walls {
                    None => Some(half),
                    Some(acc) => {
                        let op = if column.convex {
                            BooleanOp::Intersect
                        } else {
                            BooleanOp::Union
                        };
                        let Some(joined) = crate::boolean::boolean(acc, half, op)? else {
                            return Ok(None);
                        };
                        Some(joined)
                    }
                };
            }
            let Some(walls) = walls else {
                return Ok(None);
            };
            let Some(col) = crate::boolean::boolean(slab, walls, BooleanOp::Intersect)? else {
                return Ok(None);
            };
            col
        };
        if column.outside {
            // (T-7366) a cavity's walls stand outside its floor's outline: the column is the
            // material outside the loop, the box's outline less the loop, through the face
            let below_face = column.up * column.above;
            let moved: Vec<Curve> = [(c0, c1), (c1, c2), (c2, c3), (c3, c0)]
                .into_iter()
                .map(|(a, b)| Curve::Line {
                    start: a3(a - below_face),
                    end: a3(b - below_face),
                })
                .collect();
            let whole = swept(&moved, column.up, column.above)?;
            let Some(ring) = crate::boolean::boolean(whole, above, BooleanOp::Subtract)? else {
                return Ok(None);
            };
            above = ring;
        }
        let mut over = crate::boolean::boolean(snapshot.copy()?, above, BooleanOp::Intersect)?;
        let mut joined = false;
        if carry {
            if let Some(sharp) = over {
                let under_given = under.is_some();
                let Some((rounded, before)) = with_rounds_carried_on(sharp, under, column, steps)?
                else {
                    return Ok(None);
                };
                joined = under_given && before.is_none();
                (over, under) = (Some(rounded), before);
            }
        }
        if let Some(under) = under {
            if column.half_spaces.is_empty() {
                back.push(under);
            } else {
                leaning = match leaning {
                    None => Some(under),
                    Some(acc) => {
                        let Some(joined) = crate::boolean::boolean(acc, under, BooleanOp::Union)?
                        else {
                            return Ok(None);
                        };
                        Some(joined)
                    }
                };
            }
        }
        if let Some(over) = over {
            if square_only {
                // joined to the part in front of the face: what lies behind it, alone
                let behind = if joined {
                    let front = swept(&rect, column.up, column.below)?;
                    crate::boolean::boolean(over.copy()?, front, BooleanOp::Subtract)?
                } else {
                    Some(over.copy()?)
                };
                whole.extend(behind);
            }
            if column.half_spaces.is_empty() {
                back.push(over);
            } else {
                leaning = match leaning {
                    None => Some(over),
                    Some(acc) => {
                        let Some(joined) = crate::boolean::boolean(acc, over, BooleanOp::Union)?
                        else {
                            return Ok(None);
                        };
                        Some(joined)
                    }
                };
            }
        }
    }
    // a wall on a sphere: its solid outside the ball cut away, so the sphere runs on across its
    // foot, and what the part has within that solid carried on into the ball
    for wall in spheres {
        let Some((stump, carried)) = carried_into_ball(snapshot, wall)? else {
            return Ok(None);
        };
        let Some(kept) = crate::boolean::boolean(snapshot.copy()?, carried, BooleanOp::Intersect)?
        else {
            return Ok(None);
        };
        back.push(kept);
        let Some(cut) = crate::boolean::boolean(without, stump, BooleanOp::Subtract)? else {
            return Ok(None);
        };
        without = cut;
    }
    // the picked edges again, through their middles
    let tolerance = columns
        .iter()
        .map(|c| c.tolerance)
        .chain(spheres.iter().map(|w| w.tolerance))
        .fold(0.0_f64, f64::max);
    // the caller's judge is asked of the body it keeps, the walls given back ([`done`] below)
    let inner = Steps {
        options: BlendOptions {
            judge: None,
            ..options
        },
        ..steps
    };
    for (blend, set) in first.iter().enumerate() {
        let Some(&at) = set.mids.first() else {
            return Ok(None);
        };
        match blend_through(
            &without,
            snapshot,
            set,
            blend,
            tolerance,
            inner,
            Some(columns),
        )? {
            Through::Made => {}
            // (SolidCraft #18424) too large without the walls, so too large with them: the
            // kernel's reason kept
            Through::TooLarge { why, .. } if open => {
                return Ok(Some(Built::TooLarge { at, why }));
            }
            Through::TooLarge { .. } | Through::Refused => return Ok(None),
        }
    }
    for under in whole {
        if crate::boolean::boolean(under, without.copy()?, BooleanOp::Subtract)?.is_some() {
            return Ok(None);
        }
    }
    // the part's material within each column given back
    let mut out = without;
    for kept in back.into_iter().chain(leaning) {
        let joined = match crate::boolean::boolean(out.copy()?, kept.copy()?, BooleanOp::Union) {
            // the new blend's edge crosses that of a round carried on a few tolerances from the
            // corner both run to: once more at a finer tolerance, where the crossing is clear of it
            Err(
                refused @ (Error::SolidLeaks { .. }
                | Error::NotSolid
                | Error::NoSectorForNewEdgeuse),
            ) => match crate::boolean::union_at_a_finer_tolerance(&out, &kept) {
                Ok(Some(joined)) => Some(joined),
                Err(stop @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(stop),
                Ok(None) | Err(_) => return Err(refused),
            },
            joined => joined?,
        };
        let Some(joined) = joined else {
            return Ok(None);
        };
        out = joined;
    }
    // (SolidCraft #18424) a foot left open, and the walls carried on have taken back all that
    // one of the first blends made (its whole face lay under them): too large for the face it
    // runs into the walls on, whatever is left of the others
    if open {
        let left = with_body("blend_into_walls", &out, |_, b| {
            let mut left = Vec::new();
            for &f in b.face_list() {
                for (_, a) in b.entity_attributes(EntityRef::Face(f)) {
                    if a.attribute_id() != INTO_WALL_MADE_ID {
                        continue;
                    }
                    if let Some(mark) = a.application_value::<IntoWallMade>() {
                        if !left.contains(&mark.blend) {
                            left.push(mark.blend);
                        }
                    }
                }
            }
            Ok(Ok::<_, Error>(left))
        })??;
        for (blend, set) in first.iter().enumerate() {
            if left.contains(&blend) {
                continue;
            }
            let Some(&at) = set.mids.first() else {
                return Ok(None);
            };
            return Ok(Some(Built::TooLarge {
                at,
                why: Some(RoomReason::RunsIntoMaterial),
            }));
        }
    }
    // (SolidCraft #18424) the picked edges blended next, on what the first blends left, the
    // walls given back: those past a foot's end, each ending there as a blend ends alone,
    // and those that meet no edge of a planned face. Beside loops alone, those whose blend the
    // walls given back would undo
    if let Some(&at) = second.mids.first() {
        let after = Steps {
            // (a bore's too: its other edges are blended as ever)
            in_turn: if open || columns.iter().any(|c| c.bore.is_some()) {
                InTurn::Yes
            } else {
                InTurn::No
            },
            ..inner
        };
        match blend_through(&out, snapshot, second, first.len(), tolerance, after, None)? {
            Through::Made => {}
            // too large on the body with its walls: the kernel's reason kept, and its edge.
            // Beside loops alone, the refusal the blend had with its walls stands
            Through::TooLarge { .. } if !open => return Ok(None),
            Through::TooLarge { why, at: found } => {
                return Ok(Some(Built::TooLarge {
                    at: found.unwrap_or(at),
                    why,
                }));
            }
            Through::Refused => return Ok(None),
        }
    }
    // the walls given back have taken back a first blend along a picked edge within their
    // column: too large there, as where a foot is left open
    let (places, picked) = with_body("blend_into_walls", snapshot, |_, b| {
        let native = b.edge_list();
        let picked = first
            .iter()
            .flat_map(|set| set.picked.iter().zip(&set.mids));
        Ok(Ok::<(Vec<usize>, Vec<(EdgeId, [f64; 3])>), Error>(
            picked
                .filter_map(|(&e, &mid)| Some((native.iter().position(|&n| n == e)?, (e, mid))))
                .unzip(),
        ))
    })??;
    let ends_before = |i: usize, p| {
        picked
            .get(i)
            .is_some_and(|&(e, _)| columns.iter().any(|c| c.ends_before(e, p)))
    };
    let sharp = left_sharp_before(snapshot, &places, &out, ends_before)?;
    if let Some(&(_, at)) = sharp.and_then(|i| picked.get(i)) {
        return Ok(Some(Built::TooLarge {
            at,
            why: Some(RoomReason::RunsIntoMaterial),
        }));
    }
    let made = with_body("blend_into_walls", &out, |k, b| {
        #[cfg(test)]
        if let Some(test) = FAIL_CHECK.with(std::cell::Cell::get) {
            return Ok(Err(Error::NotSolidBecause(test, None)));
        }
        if let Err(e) = done(k, b, expect, options.contract)? {
            return Ok(Err(e));
        }
        let mut made = Vec::new();
        for (i, f) in b.face_list().to_vec().into_iter().enumerate() {
            let marks: Vec<AttributeHandle> = b
                .entity_attributes(EntityRef::Face(f))
                .iter()
                .filter(|(_, a)| a.attribute_id() == INTO_WALL_MADE_ID)
                .map(|&(h, _)| h)
                .collect();
            if !marks.is_empty() {
                made.push(i);
            }
            for h in marks {
                b.remove_attribute(EntityRef::Face(f), h)?;
            }
        }
        if made.is_empty() {
            return Ok(Ok(None));
        }
        Ok(Ok(Some(made)))
    })??;
    Ok(made.map(|made| Built::Made(Box::new(out), made)))
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)] // the test's closed-form oracle, not ops geometry
mod tests {
    use super::*;
    use crate::sweep::{extrude, DraftCorner};
    use crate::{make_cylinder, session, CheckLevel};
    use solidcore::kernel::UpstreamFixes;

    /// The disc's radius (5 thick, z 0 to 5) and the boss's (3 tall, under the disc, its axis
    /// 5 along x so its foot touches the disc's rim at (10, 0, 0)), as in ops'
    /// `tests/blend.rs` `round_into_wall`.
    const DISC: f64 = 10.0;
    const BOSS: f64 = 5.0;

    /// The disc and boss, and under the disc a block x -8..-5, y -1.5..1.5 hanging 3 with a
    /// 10 degree draft: its four walls lean, so they are an open run's column (half-spaces) in
    /// the plan, beside the boss's closed loop. Its foot is 2 or more from the rim, past a round
    /// of 1, and its walls lean away below the disc: it takes nothing from the rim round.
    fn boss_and_drafted_block() -> Body {
        let disc = make_cylinder([0.0, 0.0, 0.0], DISC, 5.0).unwrap();
        let boss = make_cylinder([BOSS, 0.0, -3.0], BOSS, 3.0).unwrap();
        let corners = [[-8.0, -1.5], [-5.0, -1.5], [-5.0, 1.5], [-8.0, 1.5]];
        let square: Vec<Curve> = (0..4)
            .map(|i| Curve::Line {
                start: [corners[i][0], corners[i][1], 0.0],
                end: [corners[(i + 1) % 4][0], corners[(i + 1) % 4][1], 0.0],
            })
            .collect();
        let block = extrude(
            &square,
            [0.0, 0.0, -1.0],
            3.0,
            10.0_f64.to_radians(),
            DraftCorner::default(),
            true,
        )
        .unwrap();
        let part = crate::boolean::boolean(disc, boss, BooleanOp::Union)
            .unwrap()
            .unwrap();
        crate::boolean::boolean(part, block, BooleanOp::Union)
            .unwrap()
            .unwrap()
    }

    /// The volume a round `r` of the disc's bottom rim takes off, less what lies within the
    /// boss's cylinder carried on up (`tests/blend.rs` `round_into_wall::taken` with its
    /// `round_section`): about the disc's axis the round's section is `r (1 - cos theta)` tall
    /// at `rho = DISC - r (1 - sin theta)`, outside the boss over the angle where
    /// `rho^2 - 2 BOSS rho cos(phi) + BOSS^2 > BOSS^2`. Midpoint rule on 400000 points.
    fn taken(r: f64) -> f64 {
        let angle = |rho: f64| {
            let c = (rho * rho) / (2.0 * BOSS * rho);
            if c >= 1.0 {
                std::f64::consts::TAU
            } else {
                std::f64::consts::TAU - 2.0 * det_acos(c)
            }
        };
        let n = 400_000_u32;
        let mut sum = 0.0;
        for i in 0..n {
            let theta = (f64::from(i) + 0.5) / f64::from(n) * std::f64::consts::FRAC_PI_2;
            let (sin, cos) = (
                solidcore::math::det::sin(theta),
                solidcore::math::det::cos(theta),
            );
            let rho = DISC - r * (1.0 - sin);
            let drho = r * cos * std::f64::consts::FRAC_PI_2;
            sum += rho * angle(rho) * r * (1.0 - cos) * drho;
        }
        sum / f64::from(n)
    }

    fn det_acos(c: f64) -> f64 {
        solidcore::math::det::acos(c)
    }

    /// The index of the disc's bottom rim (through (-10, 0, 0)) in `b`'s edge list.
    fn rim(b: &Body) -> usize {
        with_body("rim", b, |k, brep| {
            let q = Vec3::new(-DISC, 0.0, 0.0);
            for (i, &e) in brep.edge_list().to_vec().iter().enumerate() {
                let d = solidcore::query::api_queries::edge_closest_point(k, brep, e, q)?
                    .closest
                    .distance;
                if d < 1e-9 {
                    return Ok(Ok::<_, Error>(Some(i)));
                }
            }
            Ok(Ok(None))
        })
        .unwrap()
        .unwrap()
        .unwrap()
    }

    /// rev-49 and krev on #34792: the rim round into a boss touching the rim, which main builds
    /// through the boss's closed loop, still builds where the open run's column (the drafted
    /// block's leaning walls, new with T-7242) fails: the build is forced to fail whenever an
    /// open run's column is planned, and the closed loop's columns alone are built, as main
    /// does. The same round with the open run's column built takes the same: the block lies
    /// clear of the round.
    #[test]
    fn a_boss_round_main_builds_still_builds_when_the_open_runs_column_fails() {
        session::set_thread_fixes(UpstreamFixes::NAMES.iter().copied()).unwrap();
        let expect = taken(1.0);
        for fail in [false, true] {
            let b = boss_and_drafted_block();
            let before = b.volume(1e-10).unwrap();
            let e = rim(&b);
            FAIL_OPEN_RUNS.with(|f| f.set(fail));
            FAILED_OPEN_RUNS.with(|n| n.set(0));
            let made = crate::blend::blend(&b, Blend::Round, &[e], &[1.0], &[], Corners::Filled);
            FAIL_OPEN_RUNS.with(|f| f.set(false));
            // the open run's column was planned, and (forced) failed
            if fail {
                assert!(
                    FAILED_OPEN_RUNS.with(std::cell::Cell::get) > 0,
                    "no open run planned"
                );
            }
            made.unwrap_or_else(|err| panic!("fail {fail}: {err:?}"));
            assert!(b.check(CheckLevel::All).unwrap().is_valid(), "fail {fail}");
            assert_eq!(b.solid_count().unwrap(), 1, "fail {fail}");
            let got = before - b.volume(1e-10).unwrap();
            assert!(
                ((got - expect) / expect).abs() < 1e-7,
                "fail {fail}: took {got}, expected {expect}"
            );
        }
    }

    /// The post's radius, and how far along x its axis stands, of [`boss_and_post`].
    const POST: f64 = 6.0;
    const POST_AT: f64 = 7.0;

    /// The disc and boss, and on the disc a post 3 tall whose wall crosses the disc's top rim
    /// 43 degrees off tangent, reaching out past it: the wall stands on the disc's top along
    /// an arc that ends on the top rim at both ends, a foot left open
    /// (tangency-labs/solidcraft#18424) of a wall standing within its circle.
    fn boss_and_post() -> Body {
        let disc = make_cylinder([0.0, 0.0, 0.0], DISC, 5.0).unwrap();
        let boss = make_cylinder([BOSS, 0.0, -3.0], BOSS, 3.0).unwrap();
        let post = make_cylinder([POST_AT, 0.0, 5.0], POST, 3.0).unwrap();
        let part = crate::boolean::boolean(disc, boss, BooleanOp::Union)
            .unwrap()
            .unwrap();
        crate::boolean::boolean(part, post, BooleanOp::Union)
            .unwrap()
            .unwrap()
    }

    /// The volume a round `r` of a rim of the disc takes off outside the cylinder of radius
    /// `radius` about an axis `at` from the disc's ([`taken`]'s section and rule): outside it
    /// over the angle where `rho^2 - 2 at rho cos(phi) + at^2 > radius^2`.
    fn taken_outside(r: f64, at: f64, radius: f64) -> f64 {
        let angle = |rho: f64| {
            let c = (rho * rho + at * at - radius * radius) / (2.0 * at * rho);
            if c >= 1.0 {
                std::f64::consts::TAU
            } else {
                std::f64::consts::TAU - 2.0 * det_acos(c)
            }
        };
        let n = 400_000_u32;
        let mut sum = 0.0;
        for i in 0..n {
            let theta = (f64::from(i) + 0.5) / f64::from(n) * std::f64::consts::FRAC_PI_2;
            let (sin, cos) = (
                solidcore::math::det::sin(theta),
                solidcore::math::det::cos(theta),
            );
            let rho = DISC - r * (1.0 - sin);
            let drho = r * cos * std::f64::consts::FRAC_PI_2;
            sum += rho * angle(rho) * r * (1.0 - cos) * drho;
        }
        sum / f64::from(n)
    }

    /// The index of the edge of `b` through `q` in its edge list.
    fn edge_through(b: &Body, q: [f64; 3]) -> usize {
        with_body("edge_through", b, |k, brep| {
            let q = Vec3::new(q[0], q[1], q[2]);
            for (i, &e) in brep.edge_list().to_vec().iter().enumerate() {
                let d = solidcore::query::api_queries::edge_closest_point(k, brep, e, q)?
                    .closest
                    .distance;
                if d < 1e-9 {
                    return Ok(Ok::<_, Error>(Some(i)));
                }
            }
            Ok(Ok(None))
        })
        .unwrap()
        .unwrap()
        .unwrap()
    }

    /// A post standing across the rim is no wall carried on as its cylinder
    /// (tangency-labs/solidcraft#18424): its foot is left open with both ends on the top rim,
    /// but the rim runs on outside the post's circle, so the box round the circle would cross
    /// it, and the round built on the part without the post stopped at the box's side, 8
    /// degrees of the rim short of the post (it took 22.57135 here where 22.82621 is right).
    /// The plan leaves the post alone: the bottom rim's round into the boss is built through
    /// the boss's closed loop, and the kernel ends the top rim's round on the post's wall. No
    /// column of a foot that closes no loop is planned (forcing those to fail changes
    /// nothing), and the bottom round is cut off by the boss's cylinder, the top round by the
    /// post's.
    #[test]
    fn a_post_standing_across_the_rim_is_not_carried_on_as_its_cylinder() {
        session::set_thread_fixes(UpstreamFixes::NAMES.iter().copied()).unwrap();
        let expect = taken(1.0) + taken_outside(1.0, POST_AT, POST);
        for fail in [false, true] {
            let b = boss_and_post();
            let before = b.volume(1e-10).unwrap();
            let picks = [rim(&b), edge_through(&b, [-DISC, 0.0, 5.0])];
            FAIL_OPEN_RUNS.with(|f| f.set(fail));
            FAILED_OPEN_RUNS.with(|n| n.set(0));
            let made =
                crate::blend::blend(&b, Blend::Round, &picks, &[1.0, 1.0], &[], Corners::Filled);
            FAIL_OPEN_RUNS.with(|f| f.set(false));
            assert_eq!(
                FAILED_OPEN_RUNS.with(std::cell::Cell::get),
                0,
                "fail {fail}: the post's foot was planned"
            );
            made.unwrap_or_else(|err| panic!("fail {fail}: {err:?}"));
            assert!(b.check(CheckLevel::All).unwrap().is_valid(), "fail {fail}");
            assert_eq!(b.solid_count().unwrap(), 1, "fail {fail}");
            let got = before - b.volume(1e-10).unwrap();
            assert!(
                ((got - expect) / expect).abs() < 1e-7,
                "fail {fail}: took {got}, expected {expect}"
            );
        }
    }

    /// `tests/blend.rs` `round_into_wall::lune_ledge` at `off` = 1
    /// (tangency-labs/solidcraft#18424): a plate of radius 20 from z = 0 to 8 bored from
    /// below, a countersink from radius 13 at z = 0 to 10 at z = 3, a bore of radius 10 on up
    /// to z = 5, and beside it a pocket of radius 10 from z = 3 to 5, its axis 1 along -x. The
    /// pocket's wall stands on its floor, the ledge, along an arc that ends at both ends on
    /// the countersink's rim, where the ledge closes to a point.
    fn lune_ledge() -> Body {
        let mut b = make_cylinder([0.0, 0.0, 0.0], 20.0, 8.0).unwrap();
        for tool in [
            crate::make_cone([0.0, 0.0, 0.0], 13.0, 10.0, 3.0).unwrap(),
            make_cylinder([0.0, 0.0, 1.0], 10.0, 4.0).unwrap(),
            make_cylinder([-1.0, 0.0, 3.0], 10.0, 2.0).unwrap(),
        ] {
            b = crate::boolean::boolean(b, tool, BooleanOp::Subtract)
                .unwrap()
                .unwrap();
        }
        b
    }

    /// A step whose body fails its check is no refusal of the size
    /// (tangency-labs/solidcraft#18424): the rim round of [`lune_ledge`] at 0.3, which
    /// builds as the step, with the check of the body built made to fail. The blend's error is
    /// the check's, naming its test, and the body is untouched. It was a refusal as too large
    /// with no size, which a search for the largest size that fits reads as a size to go
    /// under, and the failed check and its test were lost.
    #[test]
    fn a_step_whose_body_fails_its_check_gives_the_check_s_error() {
        session::set_thread_fixes(UpstreamFixes::NAMES.iter().copied()).unwrap();
        let rim = |b: &Body| {
            // the ledge's edge, and the bore's either side of the bore's seam
            let c = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
            [
                edge_through(b, [-10.0, 0.0, 3.0]),
                edge_through(b, [c, c, 3.0]),
                edge_through(b, [c, -c, 3.0]),
            ]
        };
        let b = lune_ledge();
        let before = b.volume(1e-10).unwrap();
        let picks = rim(&b);
        FAIL_CHECK.with(|f| f.set(Some(crate::SolidTest::Invalid)));
        let made = crate::blend::blend(&b, Blend::Round, &picks, &[0.3; 3], &[], Corners::Filled);
        FAIL_CHECK.with(|f| f.set(None));
        assert_eq!(
            made.err(),
            Some(Error::NotSolidBecause(crate::SolidTest::Invalid, None))
        );
        assert_eq!(b.volume(1e-10).unwrap(), before);
        // the check as it is passes the step, which takes what `tests/blend.rs`
        // `round_into_wall::step_takes` gives for it in closed form
        crate::blend::blend(&b, Blend::Round, &picks, &[0.3; 3], &[], Corners::Filled).unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        let (got, expect) = (before - b.volume(1e-10).unwrap(), 2.803_182_462);
        assert!(
            ((got - expect) / expect).abs() < 1e-7,
            "took {got}, expected {expect}"
        );
    }
}
