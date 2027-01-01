//! Misaligned concentric constraints: two parts whose holes are spaced a little differently, such
//! as a metric pattern on an inch one. A concentric constraint with a `misalignment` may leave its
//! axes that far apart. The gap is worked out from the holes on each part, so it does not depend on
//! where the parts stand, and is kept as the joint's lateral offset for the solver to close.

use super::*;

/// The lateral offset of each misaligned concentric constraint, by index into the joints, as the
/// holes are now. A gap larger than the constraint allows gives no offset, so it stays a conflict.
///
/// Of the concentric constraints between one pair of parts, the first without a `misalignment` is
/// exact and the next turns the parts about it. When all have one, the first two share the gap
/// between them equally.
pub fn misalignment_offsets(doc: &Document, st: &ModelState) -> Vec<(usize, [f64; 2])> {
    let joints = &doc.assembly.joints;
    let concentric = |j: &Joint| j.constraint == Some(Constraint::Concentric) && !j.suppressed;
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
    let (exact, clock) = (*set.first()?, *set.get(1)?);
    // A constraint's origins on the parts that hold `j`'s side a and side b.
    let ordered = |k: &'_ Joint| if k.a.occurrences().eq(j.a.occurrences()) { (k.a.clone(), k.b.clone()) } else { (k.b.clone(), k.a.clone()) };
    let frame = |o: &JointOrigin| resolve_origin(doc, st, o).ok();
    let column = |m: &Mat, k: usize| Vec3::new(m[k][0], m[k][1], m[k][2]);
    let (datum_a, datum_b) = ordered(exact);
    let (datum_a, datum_b) = (frame(&datum_a)?, frame(&datum_b)?);
    // From the exact constraint's axis to `k`'s, on each part.
    let apart = |k: &Joint| {
        let (a, b) = ordered(k);
        let radial = |o: &JointOrigin, datum: &Mat| {
            let (d, z) = (column(&frame(o)?, 3) - column(datum, 3), column(datum, 2));
            Some(d - z * d.dot(z))
        };
        Some((radial(&a, &datum_a)?, radial(&b, &datum_b)?))
    };
    let (clock_a, clock_b) = apart(clock)?;
    let (len_a, len_b) = (clock_a.length(), clock_b.length());
    if len_a <= CONFLICT_MM || len_b <= CONFLICT_MM {
        return None;
    }
    let (u_a, u_b) = (clock_a * (1.0 / len_a), clock_b * (1.0 / len_b));
    let datums = matches!(exact.a.snap, Snap::Plane { .. } | Snap::Axis { .. }) && matches!(exact.b.snap, Snap::Plane { .. } | Snap::Axis { .. });
    let n_a = column(&datum_a, 2);
    let n_b = column(&datum_b, 2) * if exact.flip != datums { 1.0 } else { -1.0 };
    let shared = exact.misalignment.is_some();
    let mut d = if shared { u_a * ((len_a - len_b) / 2.0) } else { Vec3::new(0.0, 0.0, 0.0) };
    if j.id != exact.id {
        let (v_a, v_b) = apart(j)?;
        // Part b's hole as part a sees it once the parts are turned onto each other.
        let turned = u_a * v_b.dot(u_b) + n_a.cross(u_a) * v_b.dot(n_b.cross(u_b));
        d = d + turned - v_a;
    }
    let own = frame(&j.a)?;
    Some(([d.dot(column(&own, 0)), d.dot(column(&own, 1))], d.length()))
}
