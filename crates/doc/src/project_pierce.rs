//! The curves Pierce constraints (#3599) read from other sketches, found again with the sketch's links. A Pierce holds a point of this sketch where
//! a curve of an earlier sketch crosses this sketch's plane; the constraint keeps that curve in
//! world coordinates (`world`), and the solve puts the point where it crosses (`place_pierced_points`
//! in the sketch crate). Here the curve is read again from the model before the sketch, so the point
//! follows the other sketch. The crossings themselves are the kernel's, on the curve's exact pieces
//! (as Intersect finds them), laid into the curve's polyline so the solve reads the exact point.
//!
//! The other sketch is brought into this sketch's frame first. Each sketch of the model is in its
//! own component's coordinates, so a curve of a component placed elsewhere must be moved into
//! this sketch's frame before the plane cuts it.

use super::{Plane, Vec3};
use solidcraft_geom::prelude::*;
use solidcraft_sketch::{ConstraintKind, Sketch};

use crate::eval::{ModelState, SolvedSketch};
use crate::{DocError, Document, Mat, Result};

/// The pierced curve `curve` of sketch `sketch` in the coordinates of the sketch being edited,
/// as a Pierce constraint on `plane` keeps it: its polyline with the exact crossings with `plane`
/// laid in. `st` is the model with each sketch in its own component's coordinates (as evaluation
/// builds it); `author` is the edited sketch's component and the frame it is evaluated in.
pub fn pierced_curve(doc: &Document, st: &ModelState, author: (u64, &Mat), sketch: u64, curve: &str, plane: &Plane) -> Result<Vec<Vec3>> {
    let ss = st.sketch(sketch).ok_or_else(|| DocError::Invalid(format!("sketch {sketch} is not before this sketch")))?;
    let moved = in_author_frame(doc, ss, author)?;
    let ss = moved.as_ref().unwrap_or(ss);
    let ci = ss.sketch.curve_index(curve).ok_or_else(|| DocError::Invalid(format!("sketch {sketch} has no curve `{curve}`")))?;
    let world: Vec<Vec3> = ss.sketch.polyline(ci).iter().map(|p| ss.plane.to_world(*p)).collect();
    let pieces = super::sketch_curves(ss, ci);
    let hits = if pieces.is_empty() {
        Vec::new()
    } else {
        let refs: Vec<_> = pieces.iter().map(|piece| (&piece.curve, piece.interval)).collect();
        solidcraft_kernel::curves::piece_plane_crossings(&refs, plane).map_err(|e| DocError::Invalid(e.to_string()))?
    };
    Ok(solidcraft_sketch::pierce::with_exact_crossings(plane, &world, &hits))
}

/// The other sketch `ss` placed where its component puts it in `author`'s frame, or `None` when
/// that is where it is already (the same component, or no placements).
fn in_author_frame(doc: &Document, ss: &SolvedSketch, (component, frame): (u64, &Mat)) -> Result<Option<SolvedSketch>> {
    let source = doc.features.iter().find(|f| f.id == ss.feature).map_or(0, |f| f.component);
    if source == component || doc.occurrences.is_empty() {
        return Ok(None);
    }
    let inverse = crate::mat_inverse(frame).ok_or_else(|| DocError::Invalid("the sketch's component frame is invalid".into()))?;
    let m = crate::mat_mul(&inverse, &doc.component_transform(source));
    if crate::is_identity(&m) {
        return Ok(None);
    }
    let mut placed = ss.clone();
    placed.plane = crate::eval::placed_plane(&m, &ss.plane)?;
    Ok(Some(placed))
}

/// Read every Pierce constraint's curve again from `st` (the model before the sketch, each sketch
/// in its own component's coordinates) for the sketch's plane `plane` in `author`'s frame. When
/// the curve is gone or no longer crosses the plane, the constraint keeps the curve it was made
/// with, as a lost link keeps its stored geometry, so the point goes back to that crossing; a
/// warning names the curve.
pub(crate) fn refresh_pierces(doc: &Document, st: &ModelState, author: (u64, &Mat), plane: &Plane, sk: &mut Sketch) -> Vec<String> {
    let mut warn = Vec::new();
    for c in &mut sk.constraints {
        let id = c.id.clone();
        let ConstraintKind::Pierce { sketch, curve, plane: own, world, .. } = &mut c.kind else { continue };
        match pierced_curve(doc, st, author, *sketch, curve, plane) {
            Ok(found) if solidcraft_sketch::pierce::pierce_point_world(plane, &found).is_some() => {
                *own = *plane;
                *world = found;
            }
            Ok(_) => warn
                .push(format!("pierce {id}: curve `{curve}` of sketch {sketch} no longer crosses this sketch's plane; its point goes back to where the pierce was made")),
            Err(e) => warn.push(format!("pierce {id}: {e}; its point goes back to where the pierce was made")),
        }
    }
    warn
}
