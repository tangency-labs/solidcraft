//! Misaligned concentric constraints: two parts whose holes are spaced a little differently, such
//! as a metric pattern on an inch one. A concentric constraint with a `misalignment` may leave its
//! axes that far apart. The gap is worked out from the holes on each part, so it does not depend on
//! where the parts stand, and is kept as the joint's lateral offset for the solver to close.

use super::*;
use cad_geom::misaligned_holes::hole_offset;

/// The lateral offset of each misaligned concentric constraint, by index into the joints, as the
/// holes are now. A gap larger than the constraint allows gives no offset, so it stays a conflict.
///
/// Of the concentric constraints between one pair of parts, the first without a `misalignment` is
/// exact and the next turns the parts about it. When all have one, the first two share the gap
/// between them equally.
pub fn misalignment_offsets(doc: &Document, st: &ModelState) -> Vec<(usize, [f64; 2])> {
    let joints = &doc.assembly.joints;
    // A constraint waiting for a rolled-back Capture Position marker is not solved, so it is no
    // reference either.
    let waiting = doc.joints_waiting_for_marker();
    let concentric = |j: &Joint| j.constraint == Some(Constraint::Concentric) && !j.suppressed && !waiting.contains(&j.id);
    let side = |o: &JointOrigin| o.occurrences().collect::<Vec<_>>();
    let same_parts = |x: &Joint, y: &Joint| {
        let (a, b) = (side(&y.a), side(&y.b));
        (side(&x.a) == a && side(&x.b) == b) || (side(&x.a) == b && side(&x.b) == a)
    };
    let mut out = Vec::new();
    for (i, j) in joints.iter().enumerate() {
        let Some(max) = j.misalignment.filter(|_| concentric(j)) else { continue };
        let mut set: Vec<&Joint> = joints.iter().filter(|k| concentric(k) && same_parts(j, k)).collect();
        set.sort_by_key(|k| k.misalignment.is_some());
        let offset = offset_of(doc, st, j, &set).filter(|(_, len)| *len <= max + CONFLICT_MM).map_or([0.0; 2], |(xy, _)| xy);
        out.push((i, offset));
    }
    out
}

/// The offset `j` needs among the constraints `set` between its two parts, and its length.
fn offset_of(doc: &Document, st: &ModelState, j: &Joint, set: &[&Joint]) -> Option<([f64; 2], f64)> {
    let exact = *set.first()?;
    // A constraint's origins on the parts that hold `j`'s side a and side b.
    let ordered = |k: &'_ Joint| if k.a.occurrences().eq(j.a.occurrences()) { (k.a.clone(), k.b.clone()) } else { (k.b.clone(), k.a.clone()) };
    let frame = |o: &JointOrigin| resolve_origin(doc, st, o).ok();
    let column = |m: &Mat, k: usize| Vec3::new(m[k][0], m[k][1], m[k][2]);
    let axis = |m: Mat| (column(&m, 3), column(&m, 2));
    let (datum_a, datum_b) = ordered(exact);
    let (datum_a, datum_b) = (axis(frame(&datum_a)?), axis(frame(&datum_b)?));
    let (mut others, mut own) = (Vec::new(), None);
    for k in &set[1..] {
        let (a, b) = ordered(k);
        let (Some(a), Some(b)) = (frame(&a), frame(&b)) else { continue };
        if k.id == j.id {
            own = Some(others.len());
        }
        others.push((column(&a, 3), column(&b, 3)));
    }
    if own.is_none() && j.id != exact.id {
        return None;
    }
    let datums = matches!(exact.a.snap, Snap::Plane { .. } | Snap::Axis { .. }) && matches!(exact.b.snap, Snap::Plane { .. } | Snap::Axis { .. });
    let m = frame(&j.a)?;
    hole_offset(datum_a, datum_b, exact.flip == datums, &others, own, exact.misalignment.is_some(), [column(&m, 0), column(&m, 1)], CONFLICT_MM)
}
