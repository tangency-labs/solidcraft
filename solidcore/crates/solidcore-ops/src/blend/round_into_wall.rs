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
//! edge where the face narrows to a point between them (a pocket's wall crossing a ledge's
//! rim a few degrees off tangent), is planned too: its column is the wall's own cylinder
//! carried on whole. The picked edges past the foot's ends lie between other faces than the
//! part without the walls has there, so they are no edges of the first blend: they are
//! blended next, on what the first blend left with the walls given back, and each ends at the
//! foot's end as a blend ends alone (the kernel's End there: cut square to the edge at the
//! vertex, or run on until it runs out on the wall). The result is a step at each end of the
//! foot: the blend of the narrowing face stops on the wall carried on and dies out at the
//! foot's end, and the blend past it ends there. A size at which the step is not built (the
//! first blend too large on the part without the walls, or none of it left, all of it under
//! the walls) is refused as too large, no size named ([`IntoWalls::TooLarge`]): smaller sizes
//! build, so a search for the largest that fits has its answer.

use solidcore::blend::round_into_wall::{plan, second_turn, WallColumn, WallPiece};
use solidcore::geom::attribute::{ids, Attribute, AttributeHandle, AttributeHandlers, Behavior};
use solidcore::{EntityRef, Vec3};

use super::{blend_expect, blend_impl_in, done, edge_point, Blend, BlendOptions, Corners, InTurn};
use crate::body::Expect;
use crate::session::with_body;
use crate::sweep::Curve;
use crate::{Body, BooleanOp, Error, Result, RoomReason};

/// The attribute id of the faces the blend on the part without its walls made, carried
/// through the join that gives the walls back; below [`super::past_opening`]'s.
const INTO_WALL_MADE_ID: u64 = ids::USER_1 - 9;

/// What [`blend_into_walls`] made of a blend the kernel plans.
pub(super) enum IntoWalls {
    /// Built: the faces the blend made, by index in the result's face list.
    Made(Vec<usize>),
    /// (tangency-labs/solidcraft#18424) Not built at this size, where a wall's foot is left
    /// open, and a smaller size is the answer (the step is built from the blend of the
    /// narrowing face on the part without its walls, which builds below some size): that
    /// blend is refused as too large there (the kernel's reason, where it gives one), the
    /// walls carried on take back all it made, so none of it is left
    /// ([`RoomReason::RunsIntoMaterial`]), or a step of the construction gives nothing,
    /// fails, or gives a result its check refuses (no reason). No size is named: none was
    /// built.
    TooLarge {
        /// The middle of one of the edges of the blend of the narrowing face.
        at: [f64; 3],
        /// Why there is no room.
        why: Option<RoomReason>,
    },
}

/// What [`blend_through`] made of a blend.
enum Through {
    /// Built.
    Made,
    /// Refused as too large for the faces beside its edges: the kernel's reason, where it
    /// gives one.
    TooLarge(Option<RoomReason>),
    /// No edge through one of the points, or refused for another reason.
    Refused,
}

/// The mark of [`INTO_WALL_MADE_ID`].
#[derive(Debug, Clone, PartialEq)]
struct IntoWallMade;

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

/// The blend `kind` of `size` on the edges of `on` through the points `mids` (within
/// `tolerance`), built in place, the faces it made marked ([`IntoWallMade`]): whether it was
/// built. Not [`Through::Made`], `on` is as it was.
///
/// # Errors
/// The blend's cancellation and the session running out of fuel.
fn blend_through(
    on: &Body,
    mids: &[[f64; 3]],
    tolerance: f64,
    kind: Blend,
    size: f64,
    options: BlendOptions,
) -> Result<Through> {
    let found = with_body("blend_into_walls", on, |k, b| {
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
                return Ok(Ok::<_, Error>(None));
            }
            for e in through {
                if let Some(i) = native.iter().position(|&n| n == e) {
                    if !at.contains(&i) {
                        at.push(i);
                    }
                }
            }
        }
        Ok(Ok(Some(at)))
    })??;
    let Some(at) = found else {
        return Ok(Through::Refused);
    };
    let sizes = vec![size; at.len()];
    let blended = match blend_impl_in(
        on,
        None,
        kind,
        &at,
        &sizes,
        &[],
        &[],
        Corners::Filled,
        options,
        InTurn::Yes,
    ) {
        Ok(made) => made.made,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Err(Error::TooLarge { why, .. }) => return Ok(Through::TooLarge(why)),
        Err(Error::NoRoom) => return Ok(Through::TooLarge(None)),
        Err(_) => return Ok(Through::Refused),
    };
    with_body("blend_into_walls", on, |_, b| {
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
    Ok(Through::Made)
}

/// The convex blend `kind` of `each` (one size) on the edges at `edges` of `body` (through
/// `order`), refused as running into a wall standing on a face beside it, built as the module
/// says. `body` takes the result ([`IntoWalls::Made`]). [`IntoWalls::TooLarge`], `body`
/// untouched, where a wall's foot is left open and the step is not built at this size.
/// `None`, `body` untouched, where the kernel plans no wall (with `open_only`: no wall whose
/// foot is left open), or, every foot closing into a loop, a sweep or a boolean gives
/// nothing, the edges are not found again without the walls, or the blend there is refused.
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
    open_only: bool,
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
        let columns = plan(k, b, &picked, size)?;
        if columns.is_empty() {
            return Ok(Ok(None));
        }
        let open = columns.iter().any(|c| c.open_ends.is_some());
        if open_only && !open {
            return Ok(Ok(None));
        }
        // (SolidCraft #18424) the picked edges past the end of a wall's foot left open: they
        // lie between other faces than the part without the walls has there, and are blended
        // next, on what the first blend left
        let Some(later) = second_turn(b, &picked, &columns)? else {
            return Ok(Ok(None));
        };
        let mut mids = Vec::with_capacity(picked.len());
        for &e in &picked {
            match edge_point(k, b, e)? {
                Some(p) => mids.push(p),
                None => return Ok(Ok(None)),
            }
        }
        let expect = blend_expect(k, b, options.contract)?.judged_by(options.judge);
        Ok(Ok::<_, Error>(Some((columns, mids, later, open, expect))))
    })??;
    let Some((columns, mids, later, open, expect)) = planned else {
        return Ok(None);
    };
    // the picked edges again, through their middles: those of the first blend, and those past
    // a foot's end
    let turn_of = |second: bool| -> Vec<[f64; 3]> {
        mids.iter()
            .zip(&later)
            .filter(|&(_, &l)| l == second)
            .map(|(m, _)| *m)
            .collect()
    };
    let (first, second) = (turn_of(false), turn_of(true));
    let Some(&at) = first.first() else {
        return Ok(None);
    };
    let planned = Planned {
        columns,
        first,
        second,
        at,
        open,
        expect,
    };
    match stepped(body, &snapshot, seen, planned, kind, size, options) {
        // (SolidCraft #18424) a foot left open, and the step is not built at this size (a
        // step of it gives nothing, fails, or its result is refused): too large, as smaller
        // sizes build there. A foot closing into a loop keeps the kernel's refusal.
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => Err(e),
        Ok(None) | Err(_) if open => Ok(Some(IntoWalls::TooLarge { at, why: None })),
        other => other,
    }
}

/// What [`blend_into_walls`] reads of the kernel's plan.
struct Planned {
    /// The walls' columns.
    columns: Vec<WallColumn>,
    /// The middles of the picked edges the first blend takes, on the part without the walls.
    first: Vec<[f64; 3]>,
    /// Those of the picked edges past a foot's open end, blended next.
    second: Vec<[f64; 3]>,
    /// The first of `first`.
    at: [f64; 3],
    /// Whether a wall's foot is left open.
    open: bool,
    /// What the result must be.
    expect: Expect,
}

/// [`blend_into_walls`]' construction from the kernel's plan, `snapshot` the copy of `body`
/// it was read on at `seen`: `None`, `body` untouched, where a step of it gives nothing.
fn stepped(
    body: &Body,
    snapshot: &Body,
    seen: u64,
    planned: Planned,
    kind: Blend,
    size: f64,
    options: BlendOptions,
) -> Result<Option<IntoWalls>> {
    let Planned {
        columns,
        first,
        second,
        at,
        open,
        expect,
    } = planned;
    // the part without the walls' solids: each column's box below the face cut away (all of
    // the part on that side within it, the walls' solids and anything else, given back whole at
    // the end: no side of the box lies on a wall, so the cut meets no wall along a face); and
    // what the part has within each column above the face
    let mut without = snapshot.copy()?;
    let mut back = Vec::new();
    for column in &columns {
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
            back.push(under);
        }
        let Some(cut) = crate::boolean::boolean(without, boxed, BooleanOp::Subtract)? else {
            return Ok(None);
        };
        without = cut;
        let profile: Vec<Curve> = column.pieces.iter().map(curve).collect();
        let mut above = swept(&profile, column.up, column.above)?;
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
            back.push(over);
        }
    }
    let tolerance = columns.iter().map(|c| c.tolerance).fold(0.0_f64, f64::max);
    // the caller's judge is asked of the body it keeps, the walls given back ([`done`] below)
    let inner = BlendOptions {
        judge: None,
        ..options
    };
    match blend_through(&without, &first, tolerance, kind, size, inner)? {
        Through::Made => {}
        // (SolidCraft #18424) too large without the walls, so too large with them: the
        // kernel's reason kept
        Through::TooLarge(why) if open => return Ok(Some(IntoWalls::TooLarge { at, why })),
        Through::TooLarge(_) | Through::Refused => return Ok(None),
    }
    // the part's material within each column given back
    let mut out = without;
    for kept in back {
        let Some(joined) = crate::boolean::boolean(out, kept, BooleanOp::Union)? else {
            return Ok(None);
        };
        out = joined;
    }
    // (SolidCraft #18424) a foot left open, and the walls carried on have taken back all the
    // first blend made (its whole face lay under them): too large for the narrowing face
    if open {
        let left = with_body("blend_into_walls", &out, |_, b| {
            let any = b.face_list().iter().any(|&f| {
                b.entity_attributes(EntityRef::Face(f))
                    .iter()
                    .any(|(_, a)| a.attribute_id() == INTO_WALL_MADE_ID)
            });
            Ok(Ok::<_, Error>(any))
        })??;
        if !left {
            return Ok(Some(IntoWalls::TooLarge {
                at,
                why: Some(RoomReason::RunsIntoMaterial),
            }));
        }
    }
    // (SolidCraft #18424) the picked edges past a foot's end, on what the first blend left,
    // the walls given back: each ends at the foot's end as a blend ends alone
    if !second.is_empty()
        && !matches!(
            blend_through(&out, &second, tolerance, kind, size, inner)?,
            Through::Made
        )
    {
        return Ok(None);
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
    let Some(made) = made else {
        return Ok(None);
    };
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(IntoWalls::Made(made)))
}
