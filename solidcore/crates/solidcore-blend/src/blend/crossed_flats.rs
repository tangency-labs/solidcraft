//! Not upstream: a chamfer whose flat faces pass through each other (solidcraft#39335).
//!
//! The chamfer's session trims each band where it meets the blends at its own corners. Chamfers of
//! edges that share no corner can still meet, once they are wide. On a hexagonal prism of side `a`
//! an upright edge's chamfer takes `d` of the side beside it, and the chamfer of an end edge that
//! starts at that side's other corner takes `2 d / √3` of the side's end: they cross where
//! `d (1 + 2 / √3) > a`, from 9.282 up for `a = 20`. Untrimmed there,
//! each runs on through the other, which leaves a sliver turned inside out at that place, or the
//! whole body turned so. The body is closed and passes the level-2 check, which reads each face and
//! the edges between faces that meet, not two faces that cross.
//!
//! [`crosses_itself`] finds it on the result: two flat faces with straight edges cross where a
//! piece of the line their planes meet in lies inside both, clear of their boundaries. The faces
//! of a solid's boundary meet along edges only, so no sound result has such a piece. The blend is
//! then made as the part cut by each chamfer's plane, where it is that, else refused (the
//! operations layer's part).

use std::collections::BTreeSet;

use crate::curve::curve::CurveKind;
use crate::geom::tol::{brep_zone_tol_3d, SmallTopoType};
use crate::topology::face::p4 as face4;
use crate::topology::{edge, face, FaceId};
use crate::{Brep, Kernel, Result, Vec3};

/// The sine of the least angle between two planes read as crossing: under it the line they meet in
/// is not placed well by them.
const LEAST_SINE: f64 = 1e-6;

/// A flat face bounded by straight edges.
struct Flat {
    point: Vec3,
    normal: Vec3,
    /// Its edges, in no order: a point's side is read by parity.
    sides: Vec<[Vec3; 2]>,
    lo: Vec3,
    hi: Vec3,
}

impl Flat {
    /// `face` of `b`; `None` where it is not flat, has an edge that is not straight, or has one
    /// that it runs along twice.
    fn of(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<Flat>> {
        let Some(surface) = face::p2::surface(b, f)? else {
            return Ok(None);
        };
        let plane = surface.is_planar(k, crate::math::EFF_ZERO)?;
        if !plane.is_planar {
            return Ok(None);
        }
        let mut sides = Vec::new();
        for e in face4::edges(b, f, None, false, None)? {
            let straight = edge::evaluation_curve(b, e)?
                .is_some_and(|c| matches!(c.kind(), CurveKind::Line(_)));
            if !straight || edge::faces(b, e, None)?.len() != 2 {
                return Ok(None);
            }
            let (Some(start), Some(end)) = edge::start_end_vertices(b, e)? else {
                return Ok(None);
            };
            sides.push([b.vertex(start)?.point, b.vertex(end)?.point]);
        }
        let Some(&[first, _]) = sides.first() else {
            return Ok(None);
        };
        let (mut lo, mut hi) = (first, first);
        for p in sides.iter().flatten() {
            lo = Vec3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
            hi = Vec3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
        }
        Ok(Some(Flat {
            point: first,
            normal: plane.normal,
            sides,
            lo,
            hi,
        }))
    }

    /// Whether `p`, a point of its plane, is inside it and farther than `clear` from its edges.
    fn holds(&self, p: Vec3, clear: f64) -> bool {
        // read along the two axes its normal leans on least
        let n = self.normal;
        let (x, y, z) = (n.x.abs(), n.y.abs(), n.z.abs());
        let flat = |q: Vec3| {
            if z >= x && z >= y {
                (q.x, q.y)
            } else if y >= x {
                (q.x, q.z)
            } else {
                (q.y, q.z)
            }
        };
        let (px, py) = flat(p);
        let mut inside = false;
        for &[a, b] in &self.sides {
            let along = b - a;
            let t = (p - a).dot(along) / along.length_squared();
            let near = a + along * t.clamp(0.0, 1.0);
            // (an edge of no length has no `t`: its point alone)
            let near = if t.is_finite() { near } else { a };
            if (p - near).length() <= clear {
                return false;
            }
            let ((ax, ay), (bx, by)) = (flat(a), flat(b));
            if (ay > py) != (by > py) && px < ax + (py - ay) / (by - ay) * (bx - ax) {
                inside = !inside;
            }
        }
        inside
    }

    /// Whether the boxes of the two meet.
    fn near(&self, other: &Flat, clear: f64) -> bool {
        let apart = |lo: f64, hi: f64, lo2: f64, hi2: f64| lo > hi2 + clear || lo2 > hi + clear;
        !(apart(self.lo.x, self.hi.x, other.lo.x, other.hi.x)
            || apart(self.lo.y, self.hi.y, other.lo.y, other.hi.y)
            || apart(self.lo.z, self.hi.z, other.lo.z, other.hi.z))
    }

    /// Whether a piece of the line the two planes meet in lies inside both, longer than twice
    /// `clear` and that far from their edges.
    fn crosses(&self, other: &Flat, clear: f64) -> bool {
        let line = self.normal.cross(other.normal);
        let sine = line.length();
        if sine.is_nan() || sine < LEAST_SINE {
            return false;
        }
        let line = line * (1.0 / sine);
        // where either's boundary meets the line, by the distance along it
        let mut stops: Vec<(f64, Vec3)> = Vec::new();
        for (one, plane) in [(self, other), (other, self)] {
            for &[a, b] in &one.sides {
                let off = |p: Vec3| (p - plane.point).dot(plane.normal) / sine;
                let (da, db) = (off(a), off(b));
                for (p, d) in [(a, da), (b, db)] {
                    if d.abs() <= clear {
                        stops.push((p.dot(line), p));
                    }
                }
                if da * db < 0.0 {
                    let p = a + (b - a) * (da / (da - db));
                    stops.push((p.dot(line), p));
                }
            }
        }
        stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        // no boundary between two stops: the middle of each stretch tells for all of it
        stops.iter().zip(stops.iter().skip(1)).any(|(a, b)| {
            let middle = (a.1 + b.1) * 0.5;
            b.0 - a.0 > 2.0 * clear && self.holds(middle, clear) && other.holds(middle, clear)
        })
    }
}

/// Whether one of the faces `made` of `b` (by index in its face list), flat with straight edges,
/// crosses another such face of `b` away from their edges (the module documentation). A face that
/// is not flat, or has another edge, is not read.
///
/// # Errors
/// A cancellation, and the kernel's from reading a face.
pub fn crosses_itself(k: &Kernel, b: &Brep, made: &[usize]) -> Result<bool> {
    let clear = 2.0 * brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
    let made: BTreeSet<usize> = made.iter().copied().collect();
    let mut flats = Vec::new();
    for (i, &f) in b.face_list().iter().enumerate() {
        if let Some(flat) = Flat::of(k, b, f)? {
            flats.push((flat, made.contains(&i)));
        }
    }
    for (i, (one, _)) in flats.iter().enumerate().filter(|(_, (_, new))| *new) {
        k.check_cancelled("blend::crosses_itself")?;
        // two new faces once, from the later
        let others = flats
            .iter()
            .enumerate()
            .filter(|(j, (_, new))| !new || *j < i);
        for (_, (other, _)) in others {
            if one.near(other, clear) && one.crosses(other, clear) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}
