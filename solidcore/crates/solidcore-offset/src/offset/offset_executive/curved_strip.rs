//! Not upstream: a chamfer beside curved faces whose inset is empty (solidcraft#38322).
//!
//! Upstream: none (solidcore-native).
//!
//! **The event.** `eliminated_strip` takes a chamfer out of an inset where the chamfer and its two
//! neighbours are planes, or are turned about one axis. A chamfer that runs on over a round, or
//! along the edge of a curved top, is neither, but it closes the same way: past one distance the
//! insets of its neighbours N1 and N2 meet before they reach the inset of the chamfer P, and no
//! point of P' is left between them.
//!
//! **How it is decided.** A point of P moved in by `d` is on the inset's boundary only where it
//! is at least `d` inside N1 and N2. Across the chamfer, from one rail to the other, the depth
//! below N1 grows and the depth below N2 falls, so the lesser of the two is greatest where they
//! are equal: on the ridge N1' ∩ N2' where the chamfer just closes. The chamfer is out at that
//! place along it where this greatest depth is no more than `d`. That is asked at [`STATIONS`]
//! places from one end to the other, each solved to rounding, and the chamfer is out only where
//! it is out at every one.
//!
//! Both rails must be convex, and N1 and N2 must turn towards each other round P (P's normal
//! between theirs), as for a plane strip.
//!
//! Of a chain of chamfers one can have closed while the next has not, and that inset does not
//! close up. The shell is then made again with these chamfers left in (`Kernel::curved_strips`).
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::error::{ignored, Result};
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::surface::face_evaluation::{face_domain, nearest, normal, point};
use crate::surface::face_surface::FaceSurface;
use crate::topology::edge;
use crate::topology::edgeuse::p2 as eu2;
use crate::topology::face::p2 as face2;
use crate::topology::{Brep, EdgeId, EdgeuseId, FaceId};

const OP: &str = "offset::curved_strip";

/// The places along a chamfer at which it is asked whether it has closed.
const STATIONS: u32 = 17;
/// The halvings of the way across the chamfer: as many as leave a chamfer 1 mm wide a tenth of
/// a nanometre.
const HALVINGS: u32 = 34;
/// The samples a side of the grid that starts the first closest point on a face.
const GRID: u32 = 8;

/// A face to measure depths below: its surface, the sign that turns the surface's normal out of
/// the material, and where the last closest point was.
struct Side {
    surface: FaceSurface,
    out: f64,
    at: Option<[f64; 2]>,
}

impl Side {
    fn of(b: &Brep, f: FaceId) -> Result<Option<Self>> {
        let (Some(surface), Some(fu)) = (face2::surface(b, f)?, face2::outer_faceuse(b, f)?) else {
            return Ok(None);
        };
        let out = if b.faceuse(fu)?.orientation == OrientType::Same {
            1.0
        } else {
            -1.0
        };
        Ok(Some(Self {
            surface: FaceSurface {
                surface: surface.clone(),
                uv_domain: face2::uv_domain(b, f)?,
                trims: false,
                scale: [1.0, 1.0],
            },
            out,
            at: None,
        }))
    }

    /// The point of the face nearest `p` and the normal out of the material there.
    fn foot(&mut self, k: &Kernel, p: Point3) -> Result<(Point3, Vec3)> {
        let start = match self.at {
            Some(uv) => uv,
            None => self.start(k, p)?,
        };
        let found = nearest(k, &self.surface, p, start)?;
        self.at = Some(found.uv);
        Ok((found.point, normal(k, &self.surface, found.uv)? * self.out))
    }

    /// The nearest to `p` of a grid over the face.
    fn start(&self, k: &Kernel, p: Point3) -> Result<[f64; 2]> {
        let [[u0, u1], [v0, v1]] = face_domain(&self.surface);
        let part = |lo: f64, hi: f64, i: u32| lo + (hi - lo) * f64::from(i) / f64::from(GRID);
        let mut best = ([u0, v0], f64::INFINITY);
        for i in 0..=GRID {
            for j in 0..=GRID {
                let uv = [part(u0, u1, i), part(v0, v1, j)];
                let away = point(k, &self.surface, uv)?.distance(p);
                if away < best.1 {
                    best = (uv, away);
                }
            }
        }
        Ok(best.0)
    }

    /// The signed distance of `p` from the face, negative inside the material, and the normal
    /// there.
    fn height(&mut self, k: &Kernel, p: Point3) -> Result<(f64, Vec3)> {
        let (foot, n) = self.foot(k, p)?;
        Ok((n.dot(p - foot), n))
    }
}

/// The points of edge `e` at [`STATIONS`] places, both ends among them.
fn places(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Option<Vec<Point3>>> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    let run = edge::interval(b, e)?;
    let mut points = Vec::new();
    for i in 0..STATIONS {
        let t = f64::from(i) / f64::from(STATIONS - 1);
        points.push(curve.evaluate_point(k, run.min() + (run.max() - run.min()) * t)?);
    }
    Ok(Some(points))
}

/// Whether the inset by `d` of the strip `p` between the faces `f1` and `f2`, met along its edge
/// uses `rails`, is empty (the module notes). `tan_tol_deg` is the tangency tolerance. A search
/// that fails shows nothing: the strip is offset as any other face.
///
/// # Errors
///
/// A stop of the kernel's token.
pub(super) fn closes(
    k: &Kernel,
    b: &mut Brep,
    p: FaceId,
    rails: [(EdgeuseId, EdgeId, FaceId); 2],
    d: f64,
    tan_tol_deg: f64,
) -> Result<bool> {
    Ok(ignored(closes_at_every_place(k, b, p, rails, d, tan_tol_deg))?.unwrap_or(false))
}

/// [`closes`], with the errors of its searches.
fn closes_at_every_place(
    k: &Kernel,
    b: &mut Brep,
    p: FaceId,
    [(ua, e1, f1), (ub, e2, f2)]: [(EdgeuseId, EdgeId, FaceId); 2],
    d: f64,
    tan_tol_deg: f64,
) -> Result<bool> {
    for u in [ua, ub] {
        if eu2::is_tangent_sector(k, b, u, tan_tol_deg, false, true)?
            || !eu2::is_convex_radial_sector(k, b, u, 5, false, 0.0)?
        {
            return Ok(false);
        }
    }
    let (Some(first), Some(mut second)) = (places(k, b, e1)?, places(k, b, e2)?) else {
        return Ok(false);
    };
    let (Some(&a), Some(&c), Some(&z)) = (first.first(), second.first(), second.last()) else {
        return Ok(false);
    };
    if a.distance(z) < a.distance(c) {
        second.reverse();
    }
    let (Some(mut strip), Some(mut n1), Some(mut n2)) =
        (Side::of(b, p)?, Side::of(b, f1)?, Side::of(b, f2)?)
    else {
        return Ok(false);
    };
    let tolerance = b.tolerance();
    let parallel = crate::math::det::sin(tan_tol_deg.to_radians());
    for (&from, &to) in first.iter().zip(&second) {
        k.check_cancelled(OP)?;
        let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
        let mut depth = f64::NEG_INFINITY;
        for _ in 0..HALVINGS {
            let at = 0.5 * (lo + hi);
            let (on, n) = strip.foot(k, from + (to - from) * at)?;
            let moved = on - n * d;
            let ((h1, a1), (h2, a2)) = (n1.height(k, moved)?, n2.height(k, moved)?);
            // P's normal lies between theirs, and they do not run parallel
            let across = a1.cross(a2);
            let size = across.length();
            if size.is_nan()
                || size <= parallel
                || across.dot(a1.cross(n)) <= 0.0
                || across.dot(n.cross(a2)) <= 0.0
            {
                return Ok(false);
            }
            depth = h1.max(h2);
            if h1 > h2 {
                lo = at;
            } else {
                hi = at;
            }
        }
        // a depth that is not a number shows nothing
        if depth.is_nan() || depth < -d - tolerance {
            return Ok(false);
        }
    }
    Ok(true)
}
