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
//! place along it where this greatest depth is no more than `d`. That is asked at places from one
//! end to the other ([`stations`]): some in every span of the rails' curves and of the three faces,
//! as a bulge in a wall leaves the chamfer wider there. From each place nearer to staying open
//! than the ones beside it the widest place is searched for between those ([`widest`]). The
//! chamfer is out only where it is out at all of them. That is a sampled check, not a certificate.
//!
//! Both rails must be convex, and N1 and N2 must turn towards each other round P (P's normal
//! between theirs), as for a plane strip.
//!
//! Of a chain of chamfers running on into each other one can have closed while the next has not.
//! The two do not close up then, so a chamfer is taken out only where its whole chain has closed
//! ([`closes_on_both_ways`]). Only a shell asks for this (`Kernel::curved_strips`), and one that is
//! refused with chamfers taken out is made again with them left in.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::curve::curve::{Curve, CurveKind};
use crate::error::{ignored, Result};
use crate::geom::extent1d::Extent1d;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::surface::face_evaluation::{face_domain, nearest, normal, point};
use crate::surface::face_surface::FaceSurface;
use crate::surface::surface::SurfaceKind;
use crate::topology::edge;
use crate::topology::edgeuse::{p1 as eu, p2 as eu2};
use crate::topology::face::p2 as face2;
use crate::topology::{Brep, EdgeId, EdgeuseId, FaceId};

use super::eliminated_strip::neighbour;

const OP: &str = "offset::curved_strip";

/// The fewest parts a chamfer is cut into along its edge to ask whether it has closed.
const PARTS: u32 = 64;
/// The parts for each span of the rails and the faces.
const PARTS_A_SPAN: u32 = 3;
/// The most places tried across the chamfer: halving alone leaves a chamfer 1 mm wide a tenth of a
/// nanometre.
const ACROSS: u32 = 34;
/// The steps of the search for the widest place between two of them: each keeps 0.618 of the way, so
/// they leave a 10 000th of it.
const NARROWINGS: u32 = 20;
/// The most, in degrees, that two strips of one chain turn where they meet. A chamfer held at an
/// angle turns a little where the angle between its faces starts to change (0.2 mm along a round of
/// 1.5 mm: under a degree), which the tangency tolerance takes for a corner.
const CHAIN_TURN_DEG: f64 = 10.0;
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

/// The knots of `curve` over `run` as parts of the way along it, between 0 and 1; none for a curve
/// that is not a spline.
fn joins(curve: &Curve, run: &Extent1d) -> Vec<f64> {
    let CurveKind::BSpline(spline) = curve.kind() else {
        return Vec::new();
    };
    let Ok(nurb) = spline.nurb_ref() else {
        return Vec::new();
    };
    let length = run.max() - run.min();
    let mut parts: Vec<f64> = nurb
        .knots()
        .iter()
        .map(|u| (u - run.min()) / length)
        .filter(|t| *t > 0.0 && *t < 1.0)
        .collect();
    parts.dedup();
    parts
}

/// The most spans either way over the face of `side`; one where it is not a spline.
fn spans(side: &Side) -> usize {
    let SurfaceKind::BSpline(spline) = side.surface.surface.kind() else {
        return 1;
    };
    let Some(nurb) = spline.gw_nurb() else {
        return 1;
    };
    let [u, v] = face_domain(&side.surface);
    let within = |knots: &[f64], [lo, hi]: [f64; 2]| {
        let mut inside: Vec<f64> = knots
            .iter()
            .copied()
            .filter(|k| *k > lo && *k < hi)
            .collect();
        inside.dedup();
        inside.len().saturating_add(1)
    };
    within(nurb.u_knots(), u).max(within(nurb.v_knots(), v))
}

/// The places along the chamfer, 0 at one end and 1 at the other, at which it is asked whether it
/// has closed: even ones, [`PARTS_A_SPAN`] for as many spans as the rails or the faces have, and the
/// knots of the rails with the middles between them.
fn stations(rails: [Vec<f64>; 2], sides: [&Side; 3]) -> Vec<f64> {
    let most = sides.iter().map(|side| spans(side));
    let most = most
        .chain(rails.iter().map(|r| r.len().saturating_add(1)))
        .max();
    let most = u32::try_from(most.unwrap_or(1)).unwrap_or(u32::MAX);
    let parts = PARTS.max(most.saturating_mul(PARTS_A_SPAN));
    let mut at: Vec<f64> = (0..=parts)
        .map(|i| f64::from(i) / f64::from(parts))
        .collect();
    for rail in rails {
        let mut before = 0.0;
        for t in rail.into_iter().chain([1.0]) {
            at.extend([0.5 * (before + t), t]);
            before = t;
        }
    }
    at.sort_by(f64::total_cmp);
    at.dedup();
    at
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

/// Whether every strip that `p` runs on into, both ways along its chain, closes at `d` as well.
/// `uses` are the four edge uses of `p` and `rail` one of its rails. The chain goes on where the
/// strip's end turns no more than [`CHAIN_TURN_DEG`], and ends at a corner or back at `p`. A strip it runs on into that
/// has not four edges is not known to close, and a search that fails shows nothing.
///
/// # Errors
///
/// A stop of the kernel's token.
pub(super) fn closes_on_both_ways(
    k: &Kernel,
    b: &mut Brep,
    p: FaceId,
    uses: &[EdgeuseId],
    rail: EdgeuseId,
    d: f64,
    tan_tol_deg: f64,
) -> Result<bool> {
    Ok(ignored(chain_closes(k, b, p, uses, rail, d, tan_tol_deg))?.unwrap_or(false))
}

/// [`closes_on_both_ways`], with the errors of its searches.
fn chain_closes(
    k: &Kernel,
    b: &mut Brep,
    p: FaceId,
    uses: &[EdgeuseId],
    rail: EdgeuseId,
    d: f64,
    tan_tol_deg: f64,
) -> Result<bool> {
    let first = uses.iter().position(|&u| u == rail).unwrap_or(0) % 2;
    let ends: Vec<EdgeuseId> = uses.iter().skip(1 - first).step_by(2).copied().collect();
    let mut passed = vec![p];
    for end in ends {
        let (mut at, mut out) = (p, end);
        while eu2::is_tangent_sector(k, b, out, CHAIN_TURN_DEG, false, true)? {
            k.check_cancelled(OP)?;
            let Some((edge, next)) = neighbour(b, at, out)? else {
                return Ok(false);
            };
            if passed.contains(&next) {
                break;
            }
            passed.push(next);
            let Some((rails, far)) = strip_from(b, next, edge)? else {
                return Ok(false);
            };
            if !closes(k, b, next, rails, d, tan_tol_deg)? {
                return Ok(false);
            }
            (at, out) = (next, far);
        }
    }
    Ok(true)
}

/// Of the four-edged face `p` entered over its edge `from`: its two rails, each with its edge and
/// the face beyond, and the use of the edge opposite `from`.
#[allow(clippy::type_complexity)]
fn strip_from(
    b: &Brep,
    p: FaceId,
    from: EdgeId,
) -> Result<Option<([(EdgeuseId, EdgeId, FaceId); 2], EdgeuseId)>> {
    let Some(fu) = face2::outer_faceuse(b, p)? else {
        return Ok(None);
    };
    let loopuses = b.faceuse(fu)?.loopuses.clone();
    let [lu] = loopuses.as_slice() else {
        return Ok(None);
    };
    let uses = eu::loopuse_edgeuses(b, *lu)?;
    let mut beside = Vec::new();
    for &u in &uses {
        let Some((e, f)) = neighbour(b, p, u)? else {
            return Ok(None);
        };
        beside.push((u, e, f));
    }
    let Some(at) = beside.iter().position(|&(_, e, _)| e == from) else {
        return Ok(None);
    };
    let round: Vec<_> = beside.iter().cycle().skip(at).take(beside.len()).collect();
    let [_, one, (far, _, _), other] = round.as_slice() else {
        return Ok(None);
    };
    Ok(Some(([**one, **other], *far)))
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
    let (Some(strip), Some(n1), Some(n2)) = (Side::of(b, p)?, Side::of(b, f1)?, Side::of(b, f2)?)
    else {
        return Ok(false);
    };
    let (Some(c1), Some(c2)) = (edge::curve(b, e1)?, edge::curve(b, e2)?) else {
        return Ok(false);
    };
    let (run1, run2) = (edge::interval(b, e1)?, edge::interval(b, e2)?);
    let (a, c, z) = (
        c1.evaluate_point(k, run1.min())?,
        c2.evaluate_point(k, run2.min())?,
        c2.evaluate_point(k, run2.max())?,
    );
    let back = a.distance(z) < a.distance(c);
    let mut other = joins(c2, &run2);
    if back {
        other = other.iter().rev().map(|t| 1.0 - t).collect();
    }
    let at = stations([joins(c1, &run1), other], [&strip, &n1, &n2]);
    let mut across = Across {
        rails: [(c1, run1, false), (c2, run2, back)],
        strip,
        n1,
        n2,
        d,
        slack: b.tolerance(),
        parallel: crate::math::det::sin(tan_tol_deg.to_radians()),
    };
    let mut room = Vec::new();
    for &t in &at {
        match across.room(k, t)? {
            Some(left) if left >= -across.slack => room.push(left),
            _ => return Ok(false),
        }
    }
    widest(k, &mut across, &at, &room)
}

/// Whether the chamfer has closed between the places `at` too, where `room` is what
/// [`Across::room`] gives at each: from every place with no more of it than the ones beside it, and
/// not so much that the way it changes there could not use it up, the least is searched for between
/// those (golden section, Kiefer 1953).
fn widest(k: &Kernel, across: &mut Across<'_>, at: &[f64], room: &[f64]) -> Result<bool> {
    /// How many times over the change to the places beside it may go on between them.
    const CHANGE: f64 = 4.0;
    const KEPT: f64 = 0.618_033_988_749_894_9;
    let slack = across.slack;
    for (i, (&t, &here)) in at.iter().zip(room).enumerate() {
        let before = i.checked_sub(1).and_then(|j| at.get(j).zip(room.get(j)));
        let next = i.saturating_add(1);
        let after = at.get(next).zip(room.get(next));
        let beside = [before, after];
        if beside.iter().flatten().any(|(_, &r)| r < here) {
            continue;
        }
        let change = beside
            .iter()
            .flatten()
            .fold(0.0_f64, |m, (_, &r)| m.max(r - here));
        if here > CHANGE * change {
            continue;
        }
        let (mut lo, mut hi) = (before.map_or(t, |(&t, _)| t), after.map_or(t, |(&t, _)| t));
        let mut ask = |t: f64| across.room(k, t);
        let (mut x, mut y) = (hi - KEPT * (hi - lo), lo + KEPT * (hi - lo));
        let (Some(mut at_x), Some(mut at_y)) = (ask(x)?, ask(y)?) else {
            return Ok(false);
        };
        for _ in 0..NARROWINGS {
            if at_x.min(at_y) < -slack {
                return Ok(false);
            }
            if at_x < at_y {
                (hi, y, at_y) = (y, x, at_x);
                x = hi - KEPT * (hi - lo);
                let Some(next) = ask(x)? else {
                    return Ok(false);
                };
                at_x = next;
            } else {
                (lo, x, at_x) = (x, y, at_y);
                y = lo + KEPT * (hi - lo);
                let Some(next) = ask(y)? else {
                    return Ok(false);
                };
                at_y = next;
            }
        }
    }
    Ok(true)
}

/// A chamfer and the two faces beside it, asked across at places along it.
struct Across<'a> {
    /// The curve of each rail, its run, and whether it runs against the first.
    rails: [(&'a Curve, Extent1d, bool); 2],
    strip: Side,
    n1: Side,
    n2: Side,
    d: f64,
    slack: f64,
    parallel: f64,
}

impl Across<'_> {
    /// By how much the chamfer has closed at the part `t` of the way along it: `d` less the greatest
    /// depth below both neighbours of a point of its inset there, below 0 where some of it is left.
    /// `None` where the three faces do not lie as a chamfer's do.
    fn room(&mut self, k: &Kernel, t: f64) -> Result<Option<f64>> {
        k.check_cancelled(OP)?;
        let [from, to] = self.rails.each_ref().map(|(curve, run, back)| {
            let t = if *back { 1.0 - t } else { t };
            curve.evaluate_point(k, run.min() + (run.max() - run.min()) * t)
        });
        let (from, to) = (from?, to?);
        // the way across, and the heights over the neighbours at its ends once known
        let (mut lo, mut hi) = ((0.0_f64, None::<[f64; 2]>), (1.0_f64, None::<[f64; 2]>));
        let mut most = f64::INFINITY;
        for step in 0..ACROSS {
            // halving, and in turn with it the place the ends' heights point to
            let half = 0.5 * (lo.0 + hi.0);
            let at = match (lo.1, hi.1) {
                (Some([a1, a2]), Some([z1, z2])) if step % 2 == 0 => {
                    let part = (a1 - a2) / ((a1 - a2) + (z2 - z1));
                    let there = lo.0 + (hi.0 - lo.0) * part;
                    if there > lo.0 && there < hi.0 {
                        there
                    } else {
                        half
                    }
                }
                _ => half,
            };
            let (on, n) = self.strip.foot(k, from + (to - from) * at)?;
            let moved = on - n * self.d;
            let ((h1, a1), (h2, a2)) = (self.n1.height(k, moved)?, self.n2.height(k, moved)?);
            // P's normal lies between theirs, and they do not run parallel
            let across = a1.cross(a2);
            let size = across.length();
            if size.is_nan()
                || size <= self.parallel
                || across.dot(a1.cross(n)) <= 0.0
                || across.dot(n.cross(a2)) <= 0.0
                || h1.is_nan()
                || h2.is_nan()
            {
                return Ok(None);
            }
            most = most.min(h1.max(h2));
            if h1 > h2 {
                lo = (at, Some([h1, h2]));
            } else {
                hi = (at, Some([h1, h2]));
            }
            // the height at the ridge lies between the lower ones at the ends and `most`
            if let (Some([_, low]), Some([high, _])) = (lo.1, hi.1) {
                if most - low.max(high) <= 0.01 * self.slack {
                    break;
                }
            }
        }
        Ok(Some(most + self.d))
    }
}
