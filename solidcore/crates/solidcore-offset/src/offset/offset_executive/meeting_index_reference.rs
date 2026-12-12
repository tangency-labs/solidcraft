//! The pair loop of `meeting_planar_insets` before #27516, as it was, for the parity tests: the
//! opposite-normals, gap and cap tests on every pair of offset faces, the cap test scanning
//! every planar face. Only the overlap queries are left out (they run on the kept pairs, as
//! now), and the counts are added.

use super::super::p2::PlanarWall;
use super::MeetingCounts;
use crate::math::{Point3, Vec3};

/// The kept pairs `(i, j, gap)` in face order, and what it took.
pub(super) fn old_pairs(
    planar: &[PlanarWall],
    tolerance: f64,
    wall: f64,
) -> (Vec<(usize, usize, f64)>, MeetingCounts) {
    let mut counts = MeetingCounts::default();
    let capped =
        |counts: &mut MeetingCounts, a: usize, b: usize, pa: Point3, ma: Vec3, gap: f64| {
            let (Some(wa), Some(wb)) = (planar.get(a), planar.get(b)) else {
                return false;
            };
            let (ea, eb) = (&wa.edges, &wb.edges);
            planar.iter().any(|c| {
                counts.cap_scans += 1;
                let ec = &c.edges;
                let depth = (c.at - pa).dot(ma);
                depth > tolerance
                    && depth < gap - tolerance
                    && ec.iter().any(|e| ea.contains(e))
                    && ec.iter().any(|e| eb.contains(e))
            })
        };
    let mut pairs = Vec::new();
    for (i, wa) in planar.iter().enumerate() {
        if !wa.offset {
            continue;
        }
        let (pa, ma, ea) = (wa.at, wa.inward, wa.extent);
        for (j, wb) in planar.iter().enumerate().skip(i + 1) {
            if !wb.offset {
                continue;
            }
            counts.pairs += 1;
            let (pb, mb, eb) = (wb.at, wb.inward, wb.extent);
            if (ma + mb).length() * ea.union(&eb).max_dimension() > tolerance {
                continue;
            }
            let gap = (pb - pa).dot(ma);
            if !(gap > tolerance && (gap - 2.0 * wall).abs() <= tolerance) {
                continue;
            }
            if !capped(&mut counts, i, j, pa, ma, gap) {
                continue;
            }
            pairs.push((i, j, gap));
        }
    }
    (pairs, counts)
}
