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
//! A wall standing on a sphere is planned apart ([`plan_on_spheres`]) and has no column: its
//! solid (the part within a box round its foot, less the ball) is cut from the part, and carried
//! on by moving its faces on the sphere into the ball ([`crate::offset::offset_faces`]).

use solidcore::blend::round_into_wall::{
    all_on, any_on_an_edge, edge_samples, end_points, join_pieces, on_feet, on_picked,
    picked_points, plan, plan_on_spheres, run_no_further, sphere_faces, SphereWall, WallColumn,
    WallPiece,
};
use solidcore::geom::attribute::{ids, Attribute, AttributeHandle, AttributeHandlers, Behavior};
use solidcore::topology::{edge, EdgeId};
use solidcore::{EntityRef, Vec3};

use super::{
    blend_expect, blend_impl_in, done, edge_point, Blend, BlendOptions, Corners, InTurn, SplitEnds,
};
use crate::session::with_body;
use crate::sweep::Curve;
use crate::{Body, BooleanOp, Error, Result};

/// The attribute id of the faces the blend on the part without its walls made, carried
/// through the join that gives the walls back; below [`super::past_opening`]'s.
const INTO_WALL_MADE_ID: u64 = ids::USER_1 - 9;

/// The mark of [`INTO_WALL_MADE_ID`].
#[derive(Debug, Clone, PartialEq)]
struct IntoWallMade;

impl AttributeHandlers for IntoWallMade {}

/// Which edges [`blend_into_walls`] blends on the part without the walls, where the cut parted a
/// picked edge (#39360): those through the picked edges' middles, or all its pieces, joined.
#[derive(Clone, Copy)]
pub(super) enum Pieces<'a> {
    /// The middles', and all where that blend leaves part of a picked edge sharp. Where it is
    /// refused the caller's other answers come first, and the cell is set if there are pieces to
    /// join.
    WhereSharp(&'a std::cell::Cell<bool>),
    /// All, the middles' having been refused.
    All,
    /// The middles', and all where that blend is refused or leaves part sharp.
    Either,
}

/// The picked edges found again on the part without the walls: those through their middles, all
/// the pieces, and points along what was asked for outside the walls given back, none of which may
/// lie on an edge of the blended body.
type Found = (Option<Vec<usize>>, Option<Vec<usize>>, Vec<Vec3>);

/// What [`blend_and_give_back`] built.
enum GivenBack {
    /// The body, and the faces the blend made by index in its face list.
    Built(Box<Body>, Vec<usize>),
    /// Nothing: the blend left part of the edges asked for sharp.
    Sharp,
    /// Nothing: the blend or a boolean was refused.
    Refused,
}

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

/// The convex blend `kind` of `each` (one size) on the edges at `edges` of `body` (through
/// `order`), refused as running into a wall standing on a face beside it, built as the module
/// says. `body` takes the result; the faces the blend made, by index in its face list. `None`,
/// `body` untouched, where the kernel plans no wall, a sweep or a boolean gives nothing, the
/// edges are not found again without the walls, or the blend there is refused.
///
/// `leaning_only`: build only where a planned wall leans over its face (T-7242), for a blend
/// refused for no room. `square_runs`: the last answer to the refusal, with the open runs of
/// walls all square to the face planned too; `None` where none is planned (the build without
/// them was tried first). `pieces`: which edges are blended ([`Pieces`]).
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
    leaning_only: bool,
    split: SplitEnds,
    square_runs: bool,
    pieces: Pieces<'_>,
) -> Result<Option<Vec<usize>>> {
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
    let planned = with_body("blend_into_walls", &snapshot, |k, b| {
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
        // convex edges only: a blend that adds material is the overflow's, not this
        for &e in &picked {
            if solidcore::blend::fillet_solver::p5::is_concave_edge(k, b, e)? {
                return Ok(Ok(None));
            }
        }
        let columns = plan(k, b, &picked, size, square_runs)?;
        // walls on a sphere: a round's only, and not where there was no room on a flat face. Not
        // in the last answer either: the call before it tried them
        let spheres = if kind == Blend::Round && !leaning_only && !square_runs {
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
        // (T-7242) a blend refused for no room on its face is built here only where a wall
        // leans over that face: a refusal beside walls square to it stands
        if leaning_only && !columns.iter().any(WallColumn::leans) {
            return Ok(Ok(None));
        }
        let mut mids = Vec::with_capacity(picked.len());
        for &e in &picked {
            match edge_point(k, b, e)? {
                Some(p) => mids.push(p),
                None => return Ok(Ok(None)),
            }
        }
        let ends = if square_runs {
            Some(end_points(b, &picked)?)
        } else {
            None
        };
        let expect = blend_expect(k, b, options.contract)?.judged_by(options.judge);
        Ok(Ok::<_, Error>(Some((
            columns, spheres, picked, mids, ends, expect,
        ))))
    })??;
    let Some((columns, spheres, picked, mids, ends, expect)) = planned else {
        return Ok(None);
    };
    let ends = ends.as_deref();
    let attempt = |columns: &[WallColumn]| match build(
        &snapshot,
        columns,
        &[],
        &picked,
        &mids,
        ends,
        expect,
        kind,
        size,
        options,
        split,
        pieces,
    ) {
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => Err(e),
        Ok(Some(built)) => Ok(Some(built)),
        Ok(None) | Err(_) => Ok(None),
    };
    let mut built = if columns.is_empty() {
        None
    } else {
        attempt(&columns)?
    };
    // another opening within the columns' outlines (the next window, a thin wall away): once
    // more with the outlines close beside the walls
    if built.is_none() && square_runs && columns.iter().any(|c| c.beside.is_some()) {
        let near: Vec<WallColumn> = columns
            .iter()
            .map(|c| c.drawn_in().unwrap_or_else(|| c.clone()))
            .collect();
        built = attempt(&near)?;
    }
    // (T-7242) the open runs' columns are new: where they fail (a boolean or the blend on the
    // part without them), the closed loops' columns alone, as before them; the refusal stands
    // only where those refuse too
    let built = match built {
        Some(built) => Some(built),
        None if columns.iter().any(|c| !c.half_spaces.is_empty()) => {
            let closed: Vec<WallColumn> = columns
                .iter()
                .filter(|c| c.half_spaces.is_empty())
                .cloned()
                .collect();
            if closed.is_empty() || leaning_only {
                None
            } else {
                match build(
                    &snapshot,
                    &closed,
                    &[],
                    &picked,
                    &mids,
                    ends,
                    expect,
                    kind,
                    size,
                    options,
                    split,
                    pieces,
                ) {
                    Err(e) if spheres.is_empty() => return Err(e),
                    Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
                    Ok(built) => built,
                    Err(_) => None,
                }
            }
        }
        None => None,
    };
    // walls on a sphere, with the flat faces' columns: only where those alone do not build
    let built = match built {
        None if !spheres.is_empty() => build(
            &snapshot, &columns, &spheres, &picked, &mids, ends, expect, kind, size, options,
            split, pieces,
        )?,
        built => built,
    };
    let Some((out, made)) = built else {
        return Ok(None);
    };
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(made))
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
/// The kernel's errors reading the edges and planning the walls.
pub(super) fn separate_square_runs(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    size: f64,
) -> Result<Option<Vec<usize>>> {
    with_body("separate_square_runs", body, |k, b| {
        let edge_order = order.map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let mut picked = Vec::with_capacity(edges.len());
        for &i in edges {
            match edge_order.get(i) {
                Some(&e) if b.edge_list().contains(&e) => picked.push(e),
                _ => return Ok(Ok(None)),
            }
        }
        let mut ends = Vec::with_capacity(picked.len());
        for &e in &picked {
            if solidcore::blend::fillet_solver::p5::is_concave_edge(k, b, e)? {
                return Ok(Ok(None));
            }
            ends.push([edge::start_vertex(b, e)?, edge::end_vertex(b, e)?]);
        }
        let mut run: Vec<usize> = (0..picked.len()).collect();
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
        if run.iter().all(|&r| r == 0) {
            return Ok(Ok(None));
        }
        let square = plan(k, b, &picked, size, true)?
            .iter()
            .any(|c| !c.half_spaces.is_empty() && !c.leans());
        Ok(Ok::<_, Error>(square.then_some(run)))
    })?
}

// whether the tests force the build with open runs' columns to fail, to check the fallback to
// the closed loops' columns
#[cfg(test)]
thread_local! {
    static FAIL_OPEN_RUNS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    // how many builds FAIL_OPEN_RUNS failed
    static FAILED_OPEN_RUNS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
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
/// of `snapshot`: the part without the walls, the blend there on the edges `picked` of
/// `snapshot`, whose middles are `mids`, the walls given back. The body built and the faces the
/// blend made, by index in its face list; `None` where a sweep or a boolean gives nothing, a wall
/// on a sphere is not carried on, the edges are not found again along their whole length or the
/// blend there is refused, or where an edge there runs on past `ends`, the picked edges' end points ([`run_no_further`]; not asked where `None`).
#[allow(clippy::too_many_arguments)]
fn build(
    snapshot: &Body,
    columns: &[WallColumn],
    spheres: &[SphereWall],
    picked: &[EdgeId],
    mids: &[[f64; 3]],
    ends: Option<&[Vec3]>,
    expect: crate::body::Expect,
    kind: Blend,
    size: f64,
    options: BlendOptions,
    split: SplitEnds,
    pieces: Pieces<'_>,
) -> Result<Option<(Body, Vec<usize>)>> {
    #[cfg(test)]
    if FAIL_OPEN_RUNS.with(std::cell::Cell::get)
        && columns.iter().any(|c| !c.half_spaces.is_empty())
    {
        FAILED_OPEN_RUNS.with(|n| n.set(n.get() + 1));
        return Ok(None);
    }
    // the part without the walls' solids: each column's box below the face cut away (all of
    // the part on that side within it, the walls' solids and anything else, given back whole at
    // the end: no side of the box lies on a wall, so the cut meets no wall along a face); and
    // what the part has within each column above the face
    let mut without = snapshot.copy()?;
    let mut back = Vec::new();
    // (T-7242) the pieces of the leaning walls' columns, joined to one another as they come
    // (small bodies) and joined to the part once at the end: one boolean with the whole part
    // in place of one per piece
    let mut leaning: Option<Body> = None;
    for column in columns {
        let [c0, c1, c2, c3] = column.box_corners;
        let rect: Vec<Curve> = [(c0, c1), (c1, c2), (c2, c3), (c3, c0)]
            .into_iter()
            .map(|(a, b)| Curve::Line {
                start: a3(a),
                end: a3(b),
            })
            .collect();
        let boxed = swept(&rect, column.up, column.below)?;
        if let Some(under) =
            crate::boolean::boolean(snapshot.copy()?, boxed.copy()?, BooleanOp::Intersect)?
        {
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
        if let Some(over) = crate::boolean::boolean(snapshot.copy()?, above, BooleanOp::Intersect)?
        {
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
    // the picked edges again: those through their middles, and every other piece of them, where
    // taking the walls away parted them (#39360)
    let tolerance = columns
        .iter()
        .map(|c| c.tolerance)
        .chain(spheres.iter().map(|w| w.tolerance))
        .fold(0.0_f64, f64::max);
    let picked_again = |without: &Body| -> Result<Found> {
        let samples = with_body("blend_into_walls", without, |k, b| {
            Ok(Ok::<_, Error>(edge_samples(k, b)?))
        })??;
        let (pieces, mut asked) = with_body("blend_into_walls", snapshot, |k, b| {
            Ok(Ok::<_, Error>((
                on_picked(k, b, picked, &samples, tolerance)?,
                picked_points(k, b, picked, columns)?,
            )))
        })??;
        with_body("blend_into_walls", without, |k, b| {
            let native = b.edge_list().to_vec();
            let mut at = Vec::new();
            for m in mids {
                let through = solidcore::blend::past_opening::edges_through(
                    k,
                    b,
                    Vec3::new(m[0], m[1], m[2]),
                    tolerance,
                )?;
                if through.is_empty() {
                    return Ok(Ok::<_, Error>((None, None, Vec::new())));
                }
                for e in through {
                    if let Some(i) = native.iter().position(|&n| n == e) {
                        if !at.contains(&i) {
                            at.push(i);
                        }
                    }
                }
            }
            // whether the blend would stop at the picked edges' ends
            let stops = |at: &[usize]| -> solidcore::Result<bool> {
                let found: Vec<EdgeId> =
                    at.iter().filter_map(|&i| native.get(i).copied()).collect();
                match ends {
                    Some(ends) => run_no_further(b, &found, columns, ends),
                    None => Ok(true),
                }
            };
            let mut every = at.clone();
            let mut missed = Vec::new();
            for (i, (&piece, &e)) in pieces.iter().zip(&native).enumerate() {
                if piece && !at.contains(&i) {
                    every.push(i);
                    missed.push(e);
                }
            }
            let (at_stops, every_stops) = (stops(&at)?, stops(&every)?);
            let all: Vec<EdgeId> = every
                .iter()
                .filter_map(|&i| native.get(i).copied())
                .collect();
            let every_does = every_stops && all_on(k, b, &all, &asked, tolerance)?;
            // a short piece may lie between the picked edges' points
            asked.extend(picked_points(k, b, &missed, columns)?);
            Ok(Ok((
                at_stops.then_some(at),
                every_does.then_some(every),
                asked,
            )))
        })?
    };
    let (middles, every, mut asked) = picked_again(&without)?;
    // The blend on the edges through the middles first: it may run on over a piece they missed,
    // and a design saved with it has a face for each edge, which its later features name
    if let (Some(at), Pieces::WhereSharp(_) | Pieces::Either) = (&middles, pieces) {
        let mut kept = Vec::new();
        for b in back.iter().chain(&leaning) {
            kept.push(b.copy()?);
        }
        let first = blend_and_give_back(
            without.copy()?,
            at,
            kept,
            &asked,
            tolerance,
            expect,
            kind,
            size,
            options,
            split,
        );
        match (first, pieces) {
            (Ok(GivenBack::Built(out, made)), _) => return Ok(Some((*out, made))),
            (Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })), _) => return Err(e),
            (Ok(GivenBack::Refused) | Err(_), Pieces::WhereSharp(missed)) => {
                if every.as_ref().is_some_and(|every| every != at) {
                    missed.set(true);
                }
                return Ok(None);
            }
            _ => {}
        }
    }
    let Some(mut at) = every else {
        return Ok(None);
    };
    let picked_ends = with_body("blend_into_walls", snapshot, |_, b| {
        Ok(Ok::<_, Error>(end_points(b, picked)?))
    })??;
    let joined = with_body("blend_into_walls", &without, |k, b| {
        let native = b.edge_list().to_vec();
        let pieces: Vec<EdgeId> = at.iter().filter_map(|&i| native.get(i).copied()).collect();
        Ok(Ok::<_, Error>(join_pieces(
            k,
            b,
            &pieces,
            &picked_ends,
            tolerance,
        )?))
    })??;
    if joined {
        let (_, Some(again), points) = picked_again(&without)? else {
            return Ok(None);
        };
        (at, asked) = (again, points);
    } else if middles.as_ref() == Some(&at) {
        return Ok(None);
    }
    let kept = back.into_iter().chain(leaning).collect();
    let last = blend_and_give_back(
        without, &at, kept, &asked, tolerance, expect, kind, size, options, split,
    )?;
    Ok(match last {
        GivenBack::Built(out, made) => Some((*out, made)),
        GivenBack::Sharp | GivenBack::Refused => None,
    })
}

/// The last steps of [`build`]: the blend on the edges `at` of `without`, the part without its
/// walls, and the walls' solids `back` joined on again. [`GivenBack::Sharp`] where one of the points
/// `asked`, on the edges to be blended, still lies on an edge of the body blended.
#[allow(clippy::too_many_arguments)]
fn blend_and_give_back(
    without: Body,
    at: &[usize],
    back: Vec<Body>,
    asked: &[Vec3],
    tolerance: f64,
    expect: crate::body::Expect,
    kind: Blend,
    size: f64,
    options: BlendOptions,
    split: SplitEnds,
) -> Result<GivenBack> {
    let sizes = vec![size; at.len()];
    // the caller's judge is asked of the body it keeps, the walls given back ([`done`] below)
    let inner = BlendOptions {
        judge: None,
        ..options
    };
    let blended = match blend_impl_in(
        &without,
        None,
        kind,
        at,
        &sizes,
        &[],
        &[],
        Corners::Filled,
        inner,
        InTurn::Yes,
        split,
    ) {
        Ok(made) => made.made,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Err(_) => return Ok(GivenBack::Refused),
    };
    let sharp = with_body("blend_into_walls", &without, |k, b| {
        Ok(Ok::<_, Error>(any_on_an_edge(k, b, asked, tolerance)?))
    })??;
    if sharp {
        return Ok(GivenBack::Sharp);
    }
    with_body("blend_into_walls", &without, |_, b| {
        let faces = b.face_list().to_vec();
        for i in &blended {
            if let Some(&f) = faces.get(*i) {
                b.add_attribute(
                    EntityRef::Face(f),
                    Attribute::application(INTO_WALL_MADE_ID, Behavior::Copy, IntoWallMade),
                )?;
            }
        }
        Ok(Ok::<_, Error>(()))
    })??;
    // the part's material within each column given back
    let mut out = without;
    for kept in back {
        let Some(joined) = crate::boolean::boolean(out, kept, BooleanOp::Union)? else {
            return Ok(GivenBack::Refused);
        };
        out = joined;
    }
    let made = with_body("blend_into_walls", &out, |k, b| {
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
    Ok(match made {
        Some(made) => GivenBack::Built(Box::new(out), made),
        None => GivenBack::Refused,
    })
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
}
