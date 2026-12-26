//! Where a sheet's extension runs through another of its faces (main's #39926): the extension is
//! built as asked, and the caller says where. The crossing itself is scx's
//! (`scx_check::faces_cross_except`); here it is asked for the faces the extension changed, and what
//! the sheet already crossed before is left out.

use std::collections::BTreeSet;

use solidcraft_values::Vec3;

use crate::body::Body;
use crate::history::{Change, FaceOrigin};
use crate::{KernelError, Result};

/// A point of each pair of faces of `out` that cross where `body`, the sheet it was extended from,
/// did not: a face the extension changed or made, and another. `out` is as
/// [`crate::extend_surface`] gives it, its history over `[body]`. Faces that meet along an edge,
/// touch, or end on one another do not cross. None for a sheet of one face, whose extension is
/// tested against the face itself as it is built. A pair that cannot be read goes to the log: it
/// is no proof of a crossing. The point is one scx proves the crossing at, anywhere along it.
///
/// # Errors
/// [`KernelError::Stopped`] when the work is stopped; no other failure of the check is one of the
/// extension's.
pub fn extension_crossings(body: &Body, out: &Body) -> Result<Vec<Vec3>> {
    let (Some(history), Ok(brep)) = (out.history(), out.scx()) else { return Ok(Vec::new()) };
    let as_it_was = |f: &crate::history::FaceProv| f.change == Change::Kept;
    if out.face_count() < 2 || history.faces.iter().all(as_it_was) {
        return Ok(Vec::new());
    }
    let kept: Vec<scx_brep::FaceId> =
        history.faces.iter().enumerate().filter(|(_, f)| as_it_was(f)).filter_map(|(i, _)| out.face_id(i).ok()).collect();
    // Two faces that both stayed as they were cross no more than they did.
    let asked: BTreeSet<(scx_brep::FaceId, scx_brep::FaceId)> =
        kept.iter().enumerate().flat_map(|(i, a)| kept[i + 1..].iter().map(move |b| (*a, *b))).collect();
    let stopped = || KernelError::Stopped("crossing faces: cancelled".into());
    let found = match crate::scx::with_cx(|cx| scx_check::faces_cross_except(brep, &asked, cx)) {
        Ok(found) => found,
        Err(_) if crate::watch::stopped() => return Err(stopped()),
        Err(e) => {
            log::warn!("surface extend: the check for running through another face could not be made: {}", e.name());
            return Ok(Vec::new());
        }
    };
    let unread = found.undecided.iter().filter(|u| matches!(u, scx_check::Undecided::FacesCross { .. })).count();
    if unread > 0 {
        log::warn!("surface extend: {unread} pair(s) of faces could not be checked for running through each other");
    }
    // The face of `body` that face `i` of `out` was.
    let was = |i: usize| match history.faces.get(i).map(|f| f.origins.as_slice()) {
        Some([FaceOrigin::Face { operand: 0, face }]) => Some(*face),
        _ => None,
    };
    let tol = (10.0 * out.tolerance().max(body.tolerance())).max(1e-7 * body.size());
    let mut pairs = Vec::new();
    let mut points = Vec::new();
    for finding in &found.list {
        let scx_check::Finding::FacesCross { a, b, witness, .. } = finding else { continue };
        let (Some(a), Some(b)) = (out.face_index(*a), out.face_index(*b)) else { continue };
        if pairs.contains(&(a, b)) {
            continue;
        }
        let at = Vec3::new(witness.x, witness.y, witness.z);
        let mut before = 0;
        for i in [a, b] {
            let on = was(i).map(|f| body.point_lies_on_face(f, at, tol));
            if crate::watch::stopped() {
                return Err(stopped());
            }
            before += usize::from(matches!(on, Some(Ok(Some(_)))));
        }
        if before < 2 {
            pairs.push((a, b));
            points.push(at);
        }
    }
    Ok(points)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ExtendLimit, ExtendMode, ExtendOptions, extend_surface};
    use solidcraft_values::{Plane, Seg2, Vec2};
    use std::f64::consts::PI;

    /// The sheet of #39926, 10 mm deep: a flat 4 mm wide (y = 0, x from -2 to 2), a bend of radius
    /// 2 and 135 degrees on its left, one of radius 12 and 170 degrees on its right.
    fn bent_sheet() -> Body {
        let v = Vec2::new;
        let deg = PI / 180.0;
        let profile = vec![
            Seg2::Arc { center: v(-2.0, -2.0), radius: 2.0, start: 225.0 * deg, sweep: -135.0 * deg },
            Seg2::Line { a: v(-2.0, 0.0), b: v(2.0, 0.0) },
            Seg2::Arc { center: v(2.0, -12.0), radius: 12.0, start: 90.0 * deg, sweep: -170.0 * deg },
        ];
        crate::extrude_sheet(&Plane::XY, &[profile], 0.0, 10.0).unwrap()
    }

    fn apart(p: Vec3, q: Vec3) -> f64 {
        let [x, y, z] = [p.x - q.x, p.y - q.y, p.z - q.z];
        (x * x + y * y + z * z).sqrt()
    }

    fn tangent(distance: f64) -> ExtendOptions<'static> {
        ExtendOptions { mode: ExtendMode::Tangent, limit: ExtendLimit::Distance(distance), neighbours: true, angle: 0.0 }
    }

    /// The left bend ends at c = (-2 - r2, -2 - r2), r2 the root of 2, and runs off flat along
    /// (1, -1) / r2. From the large bend's centre (2, -12) that end lies at (-4 - r2, 10 - r2), so
    /// after t the strip is on the bend where t^2 - 14 r2 t + (4 + r2)^2 + (10 - r2)^2 = 144:
    /// t = 21.688, at (11.922, -18.750), over the whole depth, its middle z = 5. At 15 mm it stops
    /// before that, and at 21.6 mm just before.
    #[test]
    fn an_extension_through_the_sheets_other_bend_is_told_where() {
        let r2 = 2.0_f64.sqrt();
        let sheet = bent_sheet();
        let end = Vec3::new(-2.0 - r2, -2.0 - r2, 5.0);
        let (half, c) = (7.0 * r2, (4.0 + r2) * (4.0 + r2) + (10.0 - r2) * (10.0 - r2) - 144.0);
        let t = half + (half * half - c).sqrt();
        assert!((t - 21.688).abs() < 1e-3, "{t}");
        for d in [15.0, 21.6] {
            let out = extend_surface(&sheet, &[end], &tangent(d)).unwrap();
            let met = extension_crossings(&sheet, &out).unwrap();
            assert!(met.is_empty(), "{d}: {met:?}");
        }
        let out = extend_surface(&sheet, &[end], &tangent(25.0)).unwrap();
        let met = extension_crossings(&sheet, &out).unwrap();
        let want = Vec3::new(end.x + t / r2, end.y - t / r2, 5.0);
        assert!(matches!(met.as_slice(), [p] if apart(*p, want) < 1e-4), "{met:?}, not {want:?}");
        // The other end extended after that: the sheet crossed itself there before, so nothing is said.
        // (2 + 12 cos 80, -12 - 12 sin 80), in degrees.
        let far = Vec3::new(4.083_778_132, -23.817_693_036, 5.0);
        let again = extend_surface(&out, &[far], &tangent(5.0)).unwrap();
        let met = extension_crossings(&out, &again).unwrap();
        assert!(met.is_empty(), "{met:?}");
    }

    /// A strip folded from flat faces, in the plane XY: the floor y = 0 from x = 0 to 10, a wall up
    /// to y = 5, a lid back to x = 4 and a flap down to y = 2. The flap extended by 1 or 1.99 mm
    /// ends above the floor; by 2.01 or 3 mm it is through it at (4, 0).
    #[test]
    fn an_extension_that_stops_short_of_a_face_of_its_sheet_does_not_cross_it() {
        let v = Vec2::new;
        let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
        let profile =
            vec![line(v(0.0, 0.0), v(10.0, 0.0)), line(v(10.0, 0.0), v(10.0, 5.0)), line(v(10.0, 5.0), v(4.0, 5.0)), line(v(4.0, 5.0), v(4.0, 2.0))];
        let sheet = crate::extrude_sheet(&Plane::XY, &[profile], 0.0, 10.0).unwrap();
        let flap = Vec3::new(4.0, 2.0, 5.0);
        for (d, crosses) in [(1.0, false), (1.99, false), (2.01, true), (3.0, true)] {
            let out = extend_surface(&sheet, &[flap], &tangent(d)).unwrap_or_else(|e| panic!("{d}: {e}"));
            let met = extension_crossings(&sheet, &out).unwrap();
            assert_eq!(met.len(), usize::from(crosses), "{d}: {met:?}");
            assert!(met.iter().all(|p| apart(*p, Vec3::new(4.0, 0.0, 5.0)) < 1e-6), "{d}: {met:?}");
        }
    }
}
