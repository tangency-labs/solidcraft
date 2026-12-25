//! [`field_face`]: one spline face of a body displaced in place by an offset field
//! ([`solidcore::nurbs::offset_field::OffsetField`]), the edit Edit Face keeps and replays.
//!
//! The face is edited on its control net as [`face_sheet`] makes it: a B-spline face that is its
//! surface's whole box on that surface, an analytic face (a plane, cylinder, cone, sphere or
//! torus) on its exact NURBS form, which the edit then keeps (Edit Face is asked for: the kernel
//! never converts a face on its own). The field is added to the face's surface exactly, on its own
//! parameter box; a rational net (an analytic face's form) takes it as its points moved, their
//! weights kept ([`OffsetField::apply`]). A side the field leaves where it was (its boundary
//! curve read on the displaced face against the face's) does not move, so its edge and the faces
//! across it stay as they are (the field's locks keep continuity there as well). A side the field
//! moves is followed by the faces across it as a control-point move is
//! ([`super::move_face_cvs`]). Where the face's net is no longer the field's, the two are added on
//! their combined knots; a side that moves is then taken as the new surface's edge only where no
//! other face uses it, since the points of a neighbour's row are named by the net.

use solidcore::nurbs::b_spline_surface::BSplineSurface;
use solidcore::nurbs::crv_basic::Boundary;
use solidcore::nurbs::offset_field::{moved_sides, Locks, OffsetField};
use solidcore_record::brep::Brep;

use super::{
    control_net, edge_sides, face_sheet, falloff_weight, first_side, follow_and_splice,
    kernel_surface, sheet_sided_loop, splice, untrimmed, Edit, Falloff,
};
use crate::error::status;
use crate::session::run;
use crate::surface::{record, sheet_starting};
use crate::{Error, Result};

/// An offset field from its plain parts, as a client keeps it: the u and v degrees, the u and v
/// knots on `[0, 1]`, and `count[0] * count[1]` displacements row by row (the u index first).
/// The knots are checked against the net when the field is applied.
///
/// # Errors
/// [`Error::Argument`] when the displacements are not `count[0] * count[1]`, or a count is 0.
pub fn offset_field(
    degrees: [usize; 2],
    knots: [Vec<f64>; 2],
    count: [usize; 2],
    vectors: &[[f64; 3]],
) -> Result<OffsetField> {
    let [nu, nv] = count;
    if nu == 0 || nv == 0 || nu.checked_mul(nv) != Some(vectors.len()) {
        return Err(Error::Argument);
    }
    let rows = vectors
        .chunks(nv)
        .map(|r| {
            r.iter()
                .map(|&[x, y, z]| solidcore::math::Vec3::new(x, y, z))
                .collect()
        })
        .collect();
    let [u_knots, v_knots] = knots;
    Ok(OffsetField {
        degrees: (degrees[0], degrees[1]),
        u_knots,
        v_knots,
        vectors: rows,
    })
}

/// `field` with the points `moves` names (net index, weight) displaced by `by` more, each by its
/// weight of it ([`OffsetField::plus`]): the moves of an Edit Face that follow an expression.
///
/// # Errors
/// The kernel's refusal (a point outside the field's net, a number that is not finite) as its
/// status.
pub fn field_plus(
    field: &OffsetField,
    moves: &[((usize, usize), f64)],
    [x, y, z]: [f64; 3],
) -> Result<OffsetField> {
    field
        .plus(moves, solidcore::math::Vec3::new(x, y, z))
        .map_err(status)
}

/// The points a move of `picks` takes on a net of `count` points (u and v), each with its weight:
/// 1 at a pick, and with `falloff` less at each index step from the nearest one
/// ([`falloff_weight`]), a step going to any of a point's eight neighbours. Points tied together
/// (`ties`, as [`super::Net::ties`] lists them) are one point, so the steps go on over a closed
/// face's seam and tied points weigh the same. A point `locks` holds stays where it is, and so
/// does every point tied to it, unless it is a pick (which the field then refuses).
///
/// # Errors
/// [`Error::Argument`] for no picks, a pick outside the net, or a net of no points or more than
/// [`super::REBUILD_MAX_SAMPLES`].
pub fn soft_points(
    count: [usize; 2],
    ties: &[Vec<(usize, usize)>],
    picks: &[(usize, usize)],
    falloff: Falloff,
    locks: Locks,
) -> Result<Vec<((usize, usize), f64)>> {
    let [rows, cols] = count;
    let total = rows
        .checked_mul(cols)
        .filter(|&n| n > 0 && n <= super::REBUILD_MAX_SAMPLES)
        .ok_or(Error::Argument)?;
    let place = |(i, j): (usize, usize)| (i < rows && j < cols).then(|| i * cols + j);
    let mut group_of = vec![usize::MAX; total];
    for (g, group) in ties.iter().enumerate() {
        for n in group.iter().filter_map(|&at| place(at)) {
            if let Some(slot) = group_of.get_mut(n) {
                *slot = g;
            }
        }
    }
    let mut steps = vec![usize::MAX; total];
    // Marks point `n` and the points tied to it as `d` steps out, once.
    let mark = |n: usize, d: usize, steps: &mut Vec<usize>, out: &mut Vec<usize>| {
        let tied = group_of.get(n).and_then(|&g| ties.get(g));
        let tied = tied.into_iter().flatten().filter_map(|&at| place(at));
        for m in std::iter::once(n).chain(tied) {
            if let Some(slot) = steps.get_mut(m).filter(|slot| **slot == usize::MAX) {
                *slot = d;
                out.push(m);
            }
        }
    };
    // Whether a lock holds point `n` or a point tied to it: they are one point.
    let held = |n: usize| {
        let tied = group_of.get(n).and_then(|&g| ties.get(g));
        std::iter::once((n / cols, n % cols))
            .chain(tied.into_iter().flatten().copied())
            .any(|at| locks.holds(at, (rows, cols)))
    };
    let mut front = Vec::new();
    for &at in picks {
        mark(place(at).ok_or(Error::Argument)?, 0, &mut steps, &mut front);
    }
    if front.is_empty() {
        return Err(Error::Argument);
    }
    let mut points: Vec<((usize, usize), f64)> =
        front.iter().map(|&n| ((n / cols, n % cols), 1.0)).collect();
    let mut d = 0;
    while !front.is_empty() {
        d += 1;
        let weight = falloff_weight(Some(falloff), d);
        if weight <= 0.0 {
            break;
        }
        let mut next = Vec::new();
        for n in front {
            let (i, j) = (n / cols, n % cols);
            for a in i.saturating_sub(1)..=(i + 1).min(rows - 1) {
                for b in j.saturating_sub(1)..=(j + 1).min(cols - 1) {
                    mark(a * cols + b, d, &mut steps, &mut next);
                }
            }
        }
        points.extend(
            next.iter()
                .filter(|&&n| !held(n))
                .map(|&n| ((n / cols, n % cols), weight)),
        );
        front = next;
    }
    points.sort_by_key(|(at, _)| *at);
    Ok(points)
}

/// The offset field of face `face` of `body` (on its net as [`face_sheet`] makes it) with the control points `moves` names (net
/// index `(i, j)` and displacement) moved and every other point still
/// ([`OffsetField::from_moves`] on the face's own surface): the field an Edit Face keeps.
///
/// # Errors
/// As [`field_face`] for the face; the kernel's refusal of a move (outside the net, not finite,
/// held by a lock) as its status.
pub fn field_of_moves(
    body: &Brep,
    face: usize,
    moves: &[((usize, usize), [f64; 3])],
    locks: Locks,
) -> Result<OffsetField> {
    let sheet = face_sheet(body, face)?;
    let ((u, v), points) = untrimmed(&sheet)?;
    let base = kernel_surface(u, v, points)?;
    let moves: Vec<((usize, usize), solidcore::math::Vec3)> = moves
        .iter()
        .map(|&(at, [x, y, z])| (at, solidcore::math::Vec3::new(x, y, z)))
        .collect();
    OffsetField::from_moves(&base, &moves, locks).map_err(status)
}

/// The body record `body` with face `face` displaced by `field` (on its net as [`face_sheet`]
/// makes it: an analytic face on its exact NURBS form, which it keeps), every other face as it
/// was, unless a side the field moves carries an edge into it (that face then follows, as a
/// control-point move's neighbours do).
///
/// # Errors
/// As [`face_sheet`] for the face (past the record's list, trimmed, with no exact NURBS form);
/// [`Error::Unsupported`] for a field that moves a side of a face whose net changed since the
/// field was made, where another face uses that side's edge (or the face uses it twice, or the
/// side has no one edge); the kernel's refusal of the field (its net not matching its knots, a
/// rational net other than the one it was made on) as its status; as [`super::move_face_cvs`] for the
/// faces that follow a moved side.
pub fn field_face(body: &Brep, face: usize, field: &OffsetField) -> Result<Brep> {
    let sheet = face_sheet(body, face)?;
    let first = first_side(&sheet)?;
    let ((u, v), points) = untrimmed(&sheet)?;
    let original = kernel_surface(u, v, points)?;
    let displaced = field.apply(&original).map_err(status)?;
    let made = record(run("surface_cvs::field_face", |k| {
        sheet_starting(k, BSplineSurface::from_gw_nurb(&displaced), first)
    }))?;
    // The sides the field moved, read off the displaced face against the face, and the
    // boundary points of the displaced net on them.
    let sides = moved_sides(&original, &displaced).map_err(status)?;
    let [moves_u_min, moves_u_max, moves_v_min, moves_v_max] = sides;
    let mut picked = Vec::new();
    if moves_u_min || moves_u_max || moves_v_min || moves_v_max {
        let before = control_net(&sheet)?;
        let after = control_net(&made)?;
        if (after.rows, after.cols) != (before.rows, before.cols) {
            return onto_another_net(body, face, made, sides, (after.rows, after.cols));
        }
        let (last_i, last_j) = (after.rows.saturating_sub(1), after.cols.saturating_sub(1));
        for i in 0..after.rows {
            for j in 0..after.cols {
                if (moves_u_min && i == 0)
                    || (moves_u_max && i == last_i)
                    || (moves_v_min && j == 0)
                    || (moves_v_max && j == last_j)
                {
                    picked.push((i, j));
                }
            }
        }
    }
    follow_and_splice(body, face, &sheet, made, &picked)
}

/// [`field_face`]'s record where the displaced face's net (`dims`) is not the face's and the sides
/// `moved` (`[u_min, u_max, v_min, v_max]`) move: their edges taken from `made`, the displaced
/// face's sheet. No point of a neighbour is named, so a moved side must have one edge, used by
/// this face alone, once.
///
/// # Errors
/// [`Error::Unsupported`] for a moved side that is not so; as [`splice`].
fn onto_another_net(
    body: &Brep,
    face: usize,
    made: Brep,
    moved: [bool; 4],
    dims: (usize, usize),
) -> Result<Brep> {
    const CHANGED: Error =
        Error::Unsupported("the edit moves a side of a face whose net changed since it was made");
    let old_face = body.faces.get(face).ok_or(Error::Argument)?;
    let [new_face] = made.faces.as_slice() else {
        return Err(Error::Argument);
    };
    let on_sides = edge_sides(sheet_sided_loop(old_face, new_face, false)?)?;
    // Every side with one edge of this face alone is taken from `made`, its pcurve with it (a
    // still side is the same curve there); a moved side must be one.
    let mut changed = Vec::new();
    for (side, moves) in [
        Boundary::Left,
        Boundary::Right,
        Boundary::Bottom,
        Boundary::Top,
    ]
    .into_iter()
    .zip(moved)
    {
        let mut here = on_sides.iter().filter(|(_, s)| *s == side);
        let own = match (here.next(), here.next()) {
            (Some(&(edge, _)), None) => {
                body.edges.get(edge).ok_or(Error::Argument)?.uses.len() == 1
            }
            _ => false,
        };
        if own {
            changed.push(side);
        } else if moves {
            return Err(CHANGED);
        }
    }
    // A corner can have moved only where both its sides did.
    let [u_min, u_max, v_min, v_max] = moved;
    let (last_i, last_j) = (dims.0.saturating_sub(1), dims.1.saturating_sub(1));
    let corners = [
        (u_min && v_min, (0, 0)),
        (u_min && v_max, (0, last_j)),
        (u_max && v_min, (last_i, 0)),
        (u_max && v_max, (last_i, last_j)),
    ]
    .into_iter()
    .filter_map(|(moves, corner)| moves.then_some(corner))
    .collect();
    let edit = Edit {
        face,
        moved: made,
        changed,
        corners,
        dims,
        in_order: false,
    };
    splice(body, &[edit], false)
}

#[cfg(test)]
mod soft_tests {
    use super::super::Shape;
    use super::*;
    use solidcore::nurbs::offset_field::Lock;

    fn weights(
        count: [usize; 2],
        ties: &[Vec<(usize, usize)>],
        picks: &[(usize, usize)],
        radius: u32,
        shape: Shape,
        locks: Locks,
    ) -> Vec<f64> {
        let mut table = vec![0.0; count[0] * count[1]];
        for ((i, j), w) in
            soft_points(count, ties, picks, Falloff { radius, shape }, locks).unwrap()
        {
            table[i * count[1] + j] = w;
        }
        table
    }

    /// On an open net the steps are the larger of the two index distances: the table
    /// [`super::super::net_weights`] gives.
    #[test]
    fn on_an_open_net_the_steps_are_the_index_distance() {
        use super::super::{net_weights, Picks};
        let picks = vec![(1, 1), (4, 5)];
        for shape in [Shape::Linear, Shape::Smooth] {
            for radius in [0, 1, 3, 4096] {
                let table = net_weights(
                    6,
                    7,
                    &Picks::Cvs(picks.clone()),
                    Some(Falloff { radius, shape }),
                );
                assert_eq!(
                    weights([6, 7], &[], &picks, radius, shape, Locks::default()),
                    table.unwrap(),
                    "{shape:?} {radius}"
                );
            }
        }
    }

    /// A net closed along v (columns 0 and 8 one line): from column 7, column 0 is one step on and
    /// column 1 two, and both ends of the seam weigh the same.
    #[test]
    fn steps_go_on_over_a_seam() {
        let ties = vec![vec![(0, 0), (0, 8)]];
        let got = weights([1, 9], &ties, &[(0, 7)], 2, Shape::Linear, Locks::default());
        let third = |n: f64| n / 3.0;
        let want = [
            third(2.0),
            third(1.0),
            0.0,
            0.0,
            0.0,
            third(1.0),
            third(2.0),
            1.0,
            third(2.0),
        ];
        for (g, w) in got.iter().zip(want) {
            assert!((g - w).abs() < 1e-15, "{got:?}");
        }
    }

    /// A locked side's points stay, but a pick on it is kept for the field to refuse.
    #[test]
    fn a_locked_side_is_left_where_it_is() {
        let locks = Locks {
            u_min: Lock::G1,
            ..Locks::default()
        };
        let got = weights([5, 1], &[], &[(2, 0)], 9, Shape::Linear, locks);
        assert_eq!((got[0], got[1], got[2]), (0.0, 0.0, 1.0));
        assert!(got[3] > got[4] && got[4] > 0.0);
        let held = weights([5, 1], &[], &[(0, 0)], 0, Shape::Linear, locks);
        assert_eq!(held, [1.0, 0.0, 0.0, 0.0, 0.0]);
    }

    /// A net closed along v with a lock on one side of its seam only: neither end of the seam
    /// weighs anything, whichever side the lock is on, and the steps still go on past it.
    #[test]
    fn a_lock_on_one_side_of_a_seam_holds_both_its_ends() {
        let ties = vec![vec![(0, 0), (0, 8)]];
        let (min, max) = (
            Locks {
                v_min: Lock::G0,
                ..Locks::default()
            },
            Locks {
                v_max: Lock::G0,
                ..Locks::default()
            },
        );
        for locks in [min, max] {
            let got = weights([1, 9], &ties, &[(0, 7)], 2, Shape::Linear, locks);
            assert_eq!((got[0], got[8], got[7]), (0.0, 0.0, 1.0), "{got:?}");
            assert!(got[1] > 0.0 && got[6] > got[5] && got[5] > 0.0, "{got:?}");
        }
    }

    #[test]
    fn no_picks_or_a_pick_outside_the_net_is_refused() {
        let falloff = Falloff {
            radius: 1,
            shape: Shape::Smooth,
        };
        for picks in [&[][..], &[(2, 0)], &[(0, 2)]] {
            assert!(soft_points([2, 2], &[], picks, falloff, Locks::default()).is_err());
        }
        assert!(soft_points([0, 2], &[], &[(0, 0)], falloff, Locks::default()).is_err());
    }
}
