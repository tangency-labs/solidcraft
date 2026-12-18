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

use solidcore::blend::round_into_wall::{plan, WallColumn, WallPiece};
use solidcore::geom::attribute::{ids, Attribute, AttributeHandle, AttributeHandlers, Behavior};
use solidcore::{EntityRef, Vec3};

use super::{blend_expect, blend_impl_in, done, edge_point, Blend, BlendOptions, Corners, InTurn};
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
/// refused for no room.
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
        let columns = plan(k, b, &picked, size)?;
        if columns.is_empty() {
            return Ok(Ok(None));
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
        let expect = blend_expect(k, b, options.contract)?.judged_by(options.judge);
        Ok(Ok::<_, Error>(Some((columns, mids, expect))))
    })??;
    let Some((columns, mids, expect)) = planned else {
        return Ok(None);
    };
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
    // the picked edges again, through their middles
    let tolerance = columns.iter().map(|c| c.tolerance).fold(0.0_f64, f64::max);
    let found = with_body("blend_into_walls", &without, |k, b| {
        let native = b.edge_list().to_vec();
        let mut at = Vec::new();
        for m in &mids {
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
        return Ok(None);
    };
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
        &at,
        &sizes,
        &[],
        &[],
        Corners::Filled,
        inner,
        InTurn::Yes,
    ) {
        Ok(made) => made.made,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Err(_) => return Ok(None),
    };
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
    for kept in back.into_iter().chain(leaning) {
        let Some(joined) = crate::boolean::boolean(out, kept, BooleanOp::Union)? else {
            return Ok(None);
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
    let Some(made) = made else {
        return Ok(None);
    };
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(made))
}
