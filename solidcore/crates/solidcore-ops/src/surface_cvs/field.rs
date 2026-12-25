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
    control_net, edge_sides, face_sheet, first_side, follow_and_splice, kernel_surface,
    sheet_sided_loop, splice, untrimmed, Edit,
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
