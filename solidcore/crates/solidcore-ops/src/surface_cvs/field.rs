//! [`field_face`]: one spline face of a body displaced in place by an offset field
//! ([`solidcore::nurbs::offset_field::OffsetField`]), the edit Edit Face keeps and replays.
//!
//! The face must be a B-spline face that is its surface's whole box: an analytic face (a plane, a
//! cylinder, a torus) is never turned into a spline to be edited. The field is added to the face's
//! surface exactly, on its own parameter box. A side whose field row is zero does not move, so its
//! edge and the faces across it stay as they are (the field's locks keep continuity there as
//! well). A side the field moves is followed by the faces across it as a control-point move is
//! ([`super::move_face_cvs`]); it needs the field made on the face's own net as it is now, since
//! the points that move are named by the net.

use solidcore::nurbs::b_spline_surface::BSplineSurface;
use solidcore::nurbs::offset_field::OffsetField;
use solidcore_record::brep::Brep;

use super::{
    control_net, face_sheet, first_side, follow_and_splice, kernel_surface, untrimmed,
    untrimmed_face,
};
use crate::error::status;
use crate::session::run;
use crate::surface::{record, sheet_starting};
use crate::{Error, Result};

/// Whether a field row or column of displacements is all zero.
fn still<'a>(mut vectors: impl Iterator<Item = &'a solidcore::Vec3>) -> bool {
    vectors.all(|d| d.x == 0.0 && d.y == 0.0 && d.z == 0.0)
}

/// The body record `body` with spline face `face` displaced by `field`, every other face as it
/// was, unless a side the field moves carries an edge into it (that face then follows, as a
/// control-point move's neighbours do).
///
/// # Errors
/// [`Error::Argument`] for a face past the record's list or not on a B-spline surface of its own
/// (an analytic face, which is never converted to be edited); [`Error::Unsupported`] for a trimmed
/// face, a rational surface, or a field that moves a side of a face whose net changed since the
/// field was made; the kernel's refusal of the field (its net not matching its knots) as its
/// status; as [`super::move_face_cvs`] for the faces that follow a moved side.
pub fn field_face(body: &Brep, face: usize, field: &OffsetField) -> Result<Brep> {
    let record_face = body.faces.get(face).ok_or(Error::Argument)?;
    // a spline face that is its whole box, checked on the face itself before any sheet is made
    untrimmed_face(record_face)?;
    let sheet = face_sheet(body, face)?;
    let first = first_side(&sheet)?;
    let ((u, v), points) = untrimmed(&sheet)?;
    if points.is_rational() {
        return Err(Error::Unsupported(
            "a rational surface takes no offset field",
        ));
    }
    let original = kernel_surface(u, v, points)?;
    let displaced = field.apply(&original).map_err(status)?;
    let made = record(run("surface_cvs::field_face", |k| {
        sheet_starting(k, BSplineSurface::from_gw_nurb(&displaced), first)
    }))?;
    // The sides the field moves, and the boundary points of the displaced net on them.
    let rows = field.vectors.len();
    let cols = field.vectors.first().map_or(0, Vec::len);
    let row = |i: usize| field.vectors.get(i).map(|r| r.iter());
    let column = |j: usize| field.vectors.iter().filter_map(move |r| r.get(j));
    let moves_u_min = row(0).is_some_and(|r| !still(r));
    let moves_u_max = row(rows.saturating_sub(1)).is_some_and(|r| !still(r));
    let moves_v_min = !still(column(0));
    let moves_v_max = !still(column(cols.saturating_sub(1)));
    let mut picked = Vec::new();
    if moves_u_min || moves_u_max || moves_v_min || moves_v_max {
        let before = control_net(&sheet)?;
        let after = control_net(&made)?;
        if (after.rows, after.cols) != (before.rows, before.cols) {
            return Err(Error::Unsupported(
                "the edit moves a side of a face whose net changed since it was made",
            ));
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
