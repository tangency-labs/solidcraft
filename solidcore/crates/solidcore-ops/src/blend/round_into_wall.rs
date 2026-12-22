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
//! A round on a bore's wall that runs into the bore's flat floor is built the same way
//! (solidcraft#22150, [`WallColumn::bore`]): the bore is cut on below its floor, the round made
//! there, and the part's material below the floor given back. It is tried after the walls on flat
//! faces: one of those can be planned that the round stays clear of, a groove's side.

use solidcore::blend::round_into_wall::{plan, plan_bores, WallColumn, WallPiece};
use solidcore::geom::attribute::{ids, Attribute, AttributeHandle, AttributeHandlers, Behavior};
use solidcore::kernel::Kernel;
use solidcore::topology::{Brep, EdgeId};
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

/// One of the kernel's plans: [`plan`] or [`plan_bores`].
type Planner = fn(&Kernel, &mut Brep, &[EdgeId], f64) -> solidcore::Result<Vec<WallColumn>>;

/// The columns planned, the picked edges' middles, and what the result is checked against.
type Planned = (Vec<WallColumn>, Vec<[f64; 3]>, crate::body::Expect);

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
    split: SplitEnds,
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
    let planned = |planner: Planner| -> Result<Option<Planned>> {
        with_body("blend_into_walls", &snapshot, |k, b| {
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
            let columns = planner(k, b, &picked, size)?;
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
        })?
    };
    let attempt =
        |columns: &[WallColumn], mids: &[[f64; 3]], expect: crate::body::Expect| match build(
            &snapshot, columns, mids, expect, kind, size, options, split,
        ) {
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => Err(e),
            Ok(built) => Ok(built),
            Err(_) => Ok(None),
        };
    let mut built = None;
    if let Some((columns, mids, expect)) = planned(plan)? {
        built = attempt(&columns, &mids, expect)?;
        // (T-7242) the open runs' columns are new: where they fail (a boolean or the blend on the
        // part without them), the closed loops' columns alone, as before them; the refusal stands
        // only where those refuse too
        if built.is_none() && !leaning_only && columns.iter().any(|c| !c.half_spaces.is_empty()) {
            let closed: Vec<WallColumn> = columns
                .into_iter()
                .filter(|c| c.half_spaces.is_empty())
                .collect();
            if !closed.is_empty() {
                built = attempt(&closed, &mids, expect)?;
            }
        }
    }
    // (solidcraft#22150) no wall on a flat face is in the way, or carrying those on does not
    // build it: a groove's side is planned from its distance to the edge, and the round can stay
    // clear of it and run into the bore's floor. A round's only: a chamfer past the face it runs
    // along keeps its refusal
    if built.is_none() && !leaning_only && kind == Blend::Round {
        if let Some((columns, mids, expect)) = planned(plan_bores)? {
            built = attempt(&columns, &mids, expect)?;
        }
    }
    let Some((out, made)) = built else {
        return Ok(None);
    };
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(made))
}

// whether the tests force the build with open runs' columns to fail, to check the fallback to
// the closed loops' columns
#[cfg(test)]
thread_local! {
    static FAIL_OPEN_RUNS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    // how many builds FAIL_OPEN_RUNS failed
    static FAILED_OPEN_RUNS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// [`blend_into_walls`]'s steps for the planned `columns` on a copy of `snapshot`: the part
/// without the walls, the blend there through the edges at `mids`, the walls given back. The
/// body built and the faces the blend made, by index in its face list; `None` where a sweep
/// or a boolean gives nothing, the edges are not found again or the blend there is refused.
#[allow(clippy::too_many_arguments)]
fn build(
    snapshot: &Body,
    columns: &[WallColumn],
    mids: &[[f64; 3]],
    expect: crate::body::Expect,
    kind: Blend,
    size: f64,
    options: BlendOptions,
    split: SplitEnds,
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
        if let Some(wide) = column.bore {
            let slab = |radius: f64| {
                let circle: Vec<Curve> = column
                    .pieces
                    .iter()
                    .map(|piece| match curve(piece) {
                        Curve::Arc {
                            center,
                            axis,
                            reference,
                            start,
                            end,
                            ..
                        } => Curve::Arc {
                            center,
                            axis,
                            reference,
                            radius,
                            start,
                            end,
                        },
                        other => other,
                    })
                    .collect();
                swept(&circle, column.up, column.above)
            };
            // the round reaches out past the bore below its floor too, so what is given back
            // reaches further than what is cut
            let given =
                crate::boolean::boolean(snapshot.copy()?, slab(wide)?, BooleanOp::Intersect)?;
            let Some(given) = given else {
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
        split,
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
    Ok(made.map(|made| (out, made)))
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
