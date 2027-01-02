//! How far an edge of a sheet round a cylinder may move out before the sheet meets itself again
//! ([`room_to_a_turn`]).
//!
//! A face whose surface is less than a turn of a cylinder is continued to at most a turn by the
//! surface itself (`surface/continued.rs`, `OverATurn`). A face trimmed within a closed cylinder
//! has no such limit: its surface is the whole turn already, and [`super::curved`] only moves
//! the trim round on it. The room there is what the trim took away: from the picked edge out to
//! the first edge of the sheet itself on the same cylinder. It is read off the sheet's boundary
//! in closed form, the radius times the angle between two rulings, before anything is built.
//!
//! A face that is all of a surface less than a turn round keeps that surface's own limit, the
//! whole turn, where the face closes on itself. That limit is asked of one edge at a time, though,
//! so two of the face's sides moved out together, each coming to meet the other, would each be
//! given all of the turn: they share it here, and the distance named leaves them the gap their
//! edges need.
//!
//! It is told only where it is certain:
//! - the picked edge is a ruling, and the edges beside it run back from it square to it, round
//!   the axis. The geodesics square to a ruling are the cylinder's circles, so the edge moved out
//!   by `d` is the ruling `d / r` round, and the face grown sweeps the heights of the edge;
//! - every outer edge of the sheet's faces on this cylinder, joined to the picked edge's through
//!   edges they share, is a ruling or stays off those heights, by its control points' hull.
//!
//! Then the first ruling met whose heights overlap the edge's is where the sheet begins again,
//! and any longer extension laps it. A face across another surface, or not joined, is not taken
//! as the sheet's: extensions leave those as they are.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use std::f64::consts::TAU;

use crate::curve::curve::p2::CurveKind;
use crate::curve::curve::Curve;
use crate::curve::from_parameters::intersection_tolerance;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{det, Point3};
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::surface::cylinder_circle::Cylinder;
use crate::surface::implicit::Implicit;
use crate::surface::recognise::analytic_of;
use crate::surface::surface::Surface;
use crate::topology::brep::side_extend::faces_of;
use crate::topology::face::p2 as fp2;
use crate::topology::{Brep, EdgeId, FaceId};

use super::curved::{normal_at, winds_left};
use super::{is_straight, loops_of, Use};

/// How near a point must be to an edge to be on it, in multiples of the body's tolerance, as
/// `side_extend` takes it.
const ON_EDGE: f64 = 10.0;

/// The distance an application sews a sheet's faces again within, in multiples of the tolerance
/// its record of the body holds ([`gap_needed`]).
const SEWN: f64 = 10.0;

/// The gap that must stay between a moved edge and the one it comes round to, in a sheet of
/// tolerance `tol`. The stitcher glues two free vertices nearer than the distance it sews at
/// (`heal::stitch::p2`, `do_stitching`): [`SEWN`] times the record's tolerance, which is twice
/// the body's ([`intersection_tolerance`]), so 20 times `tol`. One `tol` more is kept, as a moved
/// edge strays by up to a tenth of it. Measured at the tolerance 1e-5: no tube of 24 built with a
/// gap of 1.9e-4, and 23 did with 2.1e-4.
fn gap_needed(tol: f64) -> f64 {
    SEWN * intersection_tolerance(tol) + tol
}

/// How much more than [`gap_needed`] is left at the distance named as building, in multiples of the
/// body's tolerance: every tube tried built with 30 in all, and one did not with 21.
const CLEAR: f64 = 9.0;

/// The room the edges of a sheet have round their cylinder ([`room_to_a_turn`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TurnRoom {
    /// The index of the picked edge that has the least room.
    pub pick: usize,
    /// The farthest the picked edges may move out together: past it the sheet meets itself
    /// round a full turn.
    pub limit: f64,
    /// The distance to name as building for every picked edge, short of the least of their limits
    /// by nine tolerances (half of that where two picked edges meet), and by the gap the edges need
    /// too where the limit is a face's own, at which it closes on itself; none where one of them may
    /// not build there: its room is not certain; its face's surface may not reach that far (a
    /// face trimmed within less than a turn of the cylinder, or one whose way out crosses the
    /// ruling its closed surface starts and ends at); or the distance is within the body's
    /// tolerance, which moves no edge.
    pub builds: Option<f64>,
}

/// The room of the sheet edges `picked` (each with its one face), all moved out by one distance
/// across their faces continued naturally, before the sheet meets itself again round its
/// cylinder (module docs): the least of theirs. An edge whose way round ends at another picked
/// edge, which comes to meet it, has half of the way. `None` where no edge's room is certain,
/// and for a face that is the whole box of a surface less than a turn round and ends its own
/// way at an edge not picked: the surface's own limit holds there.
///
/// # Errors
///
/// A cancellation or an unported path; any other failure to read the sheet is `None`.
pub fn room_to_a_turn(
    k: &Kernel,
    b: &Brep,
    picked: &[(FaceId, EdgeId)],
) -> Result<Option<TurnRoom>> {
    let mut least: Option<TurnRoom> = None;
    // the distance every edge so far builds at; none once one has none to name
    let mut all_build = Some(f64::INFINITY);
    for (pick, &(f, e)) in picked.iter().enumerate() {
        let room = match room_of(k, b, f, e, picked) {
            Ok(room) => room,
            Err(e) if e.is_unported() || e.is_cancelled() => return Err(e),
            Err(_) => None,
        };
        let Some((limit, builds)) = room else {
            // nothing says how far this one goes: another's distance is not named for it
            all_build = None;
            continue;
        };
        all_build = all_build.zip(builds).map(|(all, own)| all.min(own));
        if least.is_none_or(|l| limit < l.limit) {
            least = Some(TurnRoom {
                pick,
                limit,
                builds: None,
            });
        }
    }
    Ok(least.map(|l| TurnRoom {
        builds: all_build,
        ..l
    }))
}

/// The cylinder face `f` lies on exactly, if it does.
fn cylinder_of(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<Cylinder>> {
    let Some(s) = fp2::surface(b, f)? else {
        return Ok(None);
    };
    if s.reaches_past_trims() {
        return Ok(None);
    }
    Ok(
        analytic_of(k, s, b.tolerance())?.and_then(|a| match a.implicit {
            Implicit::Cone {
                origin,
                axis,
                radius,
                tan_angle,
            } if a.exact && tan_angle == 0.0 && radius > 0.0 => Some(Cylinder {
                origin,
                axis,
                radius,
            }),
            _ => None,
        }),
    )
}

/// The faces of `b` on cylinder `on` joined to `f` through edges they share, `f` first.
fn joined_faces(k: &Kernel, b: &Brep, f: FaceId, on: &Cylinder) -> Result<Vec<FaceId>> {
    let mut found = vec![f];
    let mut other = Vec::new();
    let mut next = 0;
    while let Some(&g) = found.get(next) {
        next += 1;
        for u in loops_of(k, b, g)?.iter().flatten() {
            for h in faces_of(b, u.edge)? {
                if found.contains(&h) || other.contains(&h) {
                    continue;
                }
                let same =
                    cylinder_of(k, b, h)?.is_some_and(|c| on.same_cylinder(&c, b.tolerance()));
                if same {
                    found.push(h);
                } else {
                    other.push(h);
                }
            }
        }
    }
    Ok(found)
}

/// The least and the greatest height along `on`'s axis of the hull of `c`'s control points,
/// which holds the curve. `None` for a curve with no net of its own or a weight not positive.
fn hull_heights(c: &Curve, on: &Cylinder) -> Result<Option<[f64; 2]>> {
    let (points, weights) = match c.kind() {
        CurveKind::BSpline(b) => b.control_polygon()?,
        CurveKind::Line(l) => l.base().control_polygon()?,
        CurveKind::Ellipse(e) => e.base().control_polygon()?,
        CurveKind::Hyperbola(h) => h.base().control_polygon()?,
        CurveKind::Parabola(p) => p.base().control_polygon()?,
        _ => return Ok(None),
    };
    if points.is_empty() || !weights.iter().all(|w| *w > 0.0) {
        return Ok(None);
    }
    Ok(Some(points.iter().fold(
        [f64::INFINITY, f64::NEG_INFINITY],
        |[lo, hi], p| {
            let h = on.height(*p);
            [lo.min(h), hi.max(h)]
        },
    )))
}

/// The two ends of use `u` where it is a ruling of `on`, else `None`.
fn ruling(k: &Kernel, u: &Use, on: &Cylinder, tol: f64) -> Result<Option<[Point3; 2]>> {
    if !is_straight(&u.curve, tol)? {
        return Ok(None);
    }
    let ends = [u.start(k)?, u.end(k)?];
    let [p, q] = ends;
    Ok(on.runs_along_axis(p, q, tol).then_some(ends))
}

/// A point of the ruling `s` closes along round its cylinder, where it does.
fn seam_of(k: &Kernel, s: &Surface) -> Result<Option<Point3>> {
    let dom = s.natural_uv_domain_with_nurb(k)?;
    for param in [SurfParamType::U, SurfParamType::V] {
        if s.is_closed(k, &dom, param, None, false)?.0 {
            return Ok(Some(s.evaluate_point(k, dom.min())?));
        }
    }
    Ok(None)
}

/// Whether every edge of `outer`, the outer loop of a face on `s` (cylinder `on`), lies on the
/// border of the box of `s`: a ruling on one of the two the box ends at, any other edge on one of
/// its end circles. A face with no other loop is then all of a surface less than a turn round.
/// Read off the outline, not the box the face keeps, which a trimmed face may keep whole.
fn fills_box(k: &Kernel, s: &Surface, outer: &[Use], on: &Cylinder, tol: f64) -> Result<bool> {
    let near = ON_EDGE * tol;
    let dom = s.natural_uv_domain_with_nurb(k)?;
    // opposite corners of the box: one on each end ruling, one on each end circle
    let corners = [
        s.evaluate_point(k, dom.min())?,
        s.evaluate_point(k, dom.max())?,
    ];
    for u in outer {
        let on_border = match ruling(k, u, on, tol)? {
            Some([p, _]) => corners.iter().any(|c| on.runs_along_axis(*c, p, near)),
            None => hull_heights(&u.curve, on)?.is_some_and(|[lo, hi]| {
                corners.iter().any(|c| {
                    let h = on.height(*c);
                    lo >= h - near && hi <= h + near
                })
            }),
        };
        if !on_border {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The room of edge `e` of face `f`: how far it may move, and the distance named as building
/// ([`TurnRoom`]).
fn room_of(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    e: EdgeId,
    picked: &[(FaceId, EdgeId)],
) -> Result<Option<(f64, Option<f64>)>> {
    let tol = b.tolerance();
    let near = ON_EDGE * tol;
    let gap = gap_needed(tol);
    let Some(on) = cylinder_of(k, b, f)? else {
        return Ok(None);
    };
    let Some(surface) = fp2::surface(b, f)? else {
        return Ok(None);
    };
    let loops = loops_of(k, b, f)?;
    let Some(outer) = loops.first() else {
        return Ok(None);
    };
    let n = outer.len();
    let Some(at) = outer.iter().position(|u| u.edge == e) else {
        return Ok(None);
    };
    let (Some(own), Some(before), Some(after)) = (
        outer.get(at),
        outer.get(if at == 0 { n - 1 } else { at - 1 }),
        outer.get(if at + 1 == n { 0 } else { at + 1 }),
    ) else {
        return Ok(None);
    };
    let Some([start, end]) = ruling(k, own, &on, tol)? else {
        return Ok(None);
    };
    let (h0, h1) = (on.height(start), on.height(end));
    let (low, high) = (h0.min(h1), h0.max(h1));
    // Which way round is out of the face: the face lies to its loop's left about the surface's
    // normal where the loop winds counter-clockwise about it.
    let (radial, round) = on.frame_at(start);
    let upward = match fp2::upward_faceuse(b, f)? {
        Some(fu) => b.faceuse(fu)?.orientation == OrientType::Same,
        None => true,
    };
    let left = winds_left(k, b, f, upward)?;
    let dom = surface.natural_uv_domain_with_nurb(k)?;
    let into = normal_at(k, surface, &dom, start)?.cross(own.direction(k, false)?);
    let inward = into.dot(round) * if left { 1.0 } else { -1.0 };
    let out = if inward < 0.0 { round } else { -round };
    // The edges beside it run back into the face square to it: carried on all the way round they
    // leave their height by less than what is still on an edge.
    let rise = near / (TAU * on.radius);
    for back in [-before.direction(k, true)?, after.direction(k, false)?] {
        if back.dot(on.axis).abs() > rise || back.dot(out) >= 0.0 {
            return Ok(None);
        }
    }

    // How far round `p` lies on the way out, in [0, a turn).
    let way_to = |p: Point3| {
        let (there, _) = on.frame_at(p);
        let turned = det::atan2(there.dot(out), there.dot(radial));
        on.radius * if turned < 0.0 { turned + TAU } else { turned }
    };
    let turn = TAU * on.radius;

    // The first ruling met on the way out, each picked one coming to meet this one.
    let mut least: Option<(f64, f64, bool, FaceId)> = None;
    for g in joined_faces(k, b, f, &on)? {
        let theirs = loops_of(k, b, g)?;
        let outer = fp2::outer_loops(b, g)?.len();
        for u in theirs.iter().take(outer).flatten() {
            if u.edge == e {
                continue;
            }
            let Some([p, q]) = ruling(k, u, &on, tol)? else {
                match hull_heights(&u.curve, &on)? {
                    Some([lo, hi]) if hi <= low + near || lo >= high - near => continue,
                    // it may stand in the way at a height of its own
                    _ => return Ok(None),
                }
            };
            let (a, c) = (on.height(p), on.height(q));
            if a.max(c).min(high) - a.min(c).max(low) <= near {
                continue;
            }
            let way = way_to(p);
            if way <= gap || turn - way <= near {
                // another edge along the picked one: no room between them, or no telling them
                // apart
                return Ok(None);
            }
            let meets = picked.iter().any(|(_, x)| *x == u.edge);
            let share = if meets { 0.5 } else { 1.0 };
            if least.is_none_or(|(w, s, ..)| (way - gap) * share < (w - gap) * s) {
                least = Some((way, share, meets, g));
            }
        }
    }
    let Some((way, share, meets, facing)) = least else {
        return Ok(None);
    };
    let whole = loops.len() == 1 && fills_box(k, surface, outer, &on, tol)?;
    let seam = seam_of(k, surface)?;
    // the face is all of a surface less than a turn round and ends its own way: the surface's own
    // limit is the same way's for this edge alone, and is shared with the picked edge it meets
    let own = seam.is_none() && whole && facing == f;
    if own && !meets {
        return Ok(None);
    }
    let reaches = match seam {
        None => whole,
        Some(p) => {
            let seam = way_to(p);
            seam >= way - near && turn - seam > near
        }
    };
    // (the surface's own limit lets the face close on itself, so no gap is kept for it there)
    let limit = if own {
        way * share
    } else {
        (way - gap) * share
    };
    let builds = (way - gap - CLEAR * tol) * share;
    // an edge moved no farther than the tolerance has not moved, which an extension refuses
    let named = reaches && builds > tol;
    Ok(Some((limit, named.then_some(builds))))
}
