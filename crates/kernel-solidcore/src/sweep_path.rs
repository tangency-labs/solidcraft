//! Sweeps along 3D point paths (3D sketch curves: projected, intersection and included curves)
//! and the laws that place a profile along a path: the rotation-minimising frame and the sweep
//! options (orientation, twist, end scale, guide rails; see [`SweepOptions`]) give the stations
//! SMLib's controlled sweeps skin through ([`crate::smlib_sweeps`]). A solid along points is
//! SMLib's sweep along the lines between them ([`sweep_path_with`]).

use cad_geom::det::DetMath;
use solidcore_record::{Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_geom::prelude::*;

use crate::body::Body;
use crate::numbered::NumberedLoop;
use crate::{KernelError, Result};

/// Most path points accepted.
const MAX_PATH_POINTS: usize = 100_000;
/// A turn sharper than this between path segments is a corner (radians).
const CORNER: f64 = 0.35;
/// Samples per profile segment where a closed sweep checks that its last section lands on its first.
const SEG_SAMPLES: usize = 12;

pub use solidcraft_kernel_api::{RailFit, SweepOrientation};

/// The sweep options (orientation, twist, end scale, guide rails): kernel-api's
/// [`solidcraft_kernel_api::SweepOptions`], with its limits and [`SweepOptions::check`], under the
/// name the adapter's sweeps have always taken.
///
/// `rails` are guide rails, as polylines from the end nearest the profile. Each station of the
/// path is square to it; a rail meets the station's plane at one point. With one rail, the
/// profile turns about the path so that its point where the rail starts stays on the rail, and
/// is scaled (or stretched, see [`RailFit`]) by how far the rail is from the path compared with
/// the start. With two rails, the profile's points where the rails start stay on both: it moves
/// with the first rail, turns with the line between them and scales (stretches) with their
/// distance apart. Rails decide the profile's turn and size, so they take the default
/// orientation, no twist and scale 1, and a path without sharp corners.
pub use solidcraft_kernel_api::SweepOptions;

/// A linear map of world vectors (columns) plus the station it is centred at.
#[derive(Clone, Copy)]
pub(crate) struct Station {
    pub at: Vec3,
    pub m: [Vec3; 3],
}

impl Station {
    pub(crate) fn apply(&self, v: Vec3) -> Vec3 {
        self.m[0] * v.x + self.m[1] * v.y + self.m[2] * v.z
    }
}

pub(crate) fn clean(path: &[Vec3]) -> Result<Vec<Vec3>> {
    if path.len() < 2 || path.len() > MAX_PATH_POINTS {
        return Err(KernelError::Invalid("a sweep path needs 2…100000 points".into()));
    }
    let mut out: Vec<Vec3> = Vec::with_capacity(path.len());
    for p in path {
        if !(p.is_finite() && p.x.abs() < 1e9 && p.y.abs() < 1e9 && p.z.abs() < 1e9) {
            return Err(KernelError::Invalid("the sweep path has a bad point".into()));
        }
        if out.last().is_none_or(|l| l.dist(*p) > 1e-9) {
            out.push(*p);
        }
    }
    if out.len() < 2 {
        return Err(KernelError::Invalid("the sweep path has no length".into()));
    }
    Ok(out)
}

/// The cyclic correspondence of a loop's last section to its first. Matching whole curves
/// (rather than vertices alone) prevents sewing an incompatible twist or scale shut.
pub(crate) fn closing_offset(plane: &Plane, profile: &NumberedLoop, st: &[Station]) -> Result<usize> {
    let fail =
        || KernelError::Invalid("a sweep along a closed path must return to its starting profile; adjust the twist, end scale or rails".into());
    let (Some(first), Some(last)) = (st.first(), st.last()) else { return Err(fail()) };
    let n = profile.lp.segs.len();
    if n == 0 || n > 4096 {
        return Err(fail());
    }
    let at = |s: &Station, q: Vec2| s.at + s.apply(plane.to_world(q) - first.at);
    let tol = (profile.lp.signed_area().abs().sqrt() * 1e-7).clamp(1e-8, 1e-5);
    // Filter offsets by the first corner before comparing all the curve samples.
    let start = profile.lp.segs.first().map(Seg2::start).ok_or_else(fail)?;
    (0..n)
        .filter(|k| profile.lp.segs.get(*k).is_some_and(|s| at(last, start).dist(at(first, s.start())) <= tol))
        .find(|k| {
            profile.lp.segs.iter().enumerate().all(|(j, a)| {
                profile.lp.segs.get((j + k) % n).is_some_and(|b| {
                    (0..SEG_SAMPLES).all(|i| {
                        let t = i as f64 / (SEG_SAMPLES - 1) as f64;
                        at(last, a.point_at(t)).dist(at(first, b.point_at(t))) <= tol
                    })
                })
            })
        })
        .ok_or_else(fail)
}

/// Rotation-minimising frames (double reflection) at the points, for the given unit tangents;
/// each station maps the first frame onto its own.
fn frames(pts: &[Vec3], tangents: &[Vec3]) -> Option<Vec<[Vec3; 3]>> {
    let t0 = *tangents.first()?;
    let helper = if t0.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    let mut r = t0.cross(helper).normalized()?;
    let mut out = vec![[t0, r, t0.cross(r)]];
    for i in 0..pts.len().saturating_sub(1) {
        let (x0, x1, ti, tn) = (*pts.get(i)?, *pts.get(i + 1)?, *tangents.get(i)?, *tangents.get(i + 1)?);
        let v1 = x1 - x0;
        let c1 = v1.dot(v1);
        let (rl, tl) = if c1 > 1e-24 { (r - v1 * (2.0 / c1 * v1.dot(r)), ti - v1 * (2.0 / c1 * v1.dot(ti))) } else { (r, ti) };
        let v2 = tn - tl;
        let c2 = v2.dot(v2);
        r = if c2 > 1e-24 { rl - v2 * (2.0 / c2 * v2.dot(rl)) } else { rl };
        // Keep it exactly perpendicular and unit.
        r = (r - tn * r.dot(tn)).normalized()?;
        out.push([tn, r, tn.cross(r)]);
    }
    close_frames(pts, &mut out);
    Some(out)
}

/// On a closed path the rotation-minimising frame carried once round generally comes back
/// turned about the tangent (the path's holonomy: any non-planar loop). Spread that turn evenly
/// along the length run, so the last frame is the first again and the seam closes with no jump
/// and the least twist. Paths that already close (planar loops) are left exactly as they were.
fn close_frames(pts: &[Vec3], f: &mut [[Vec3; 3]]) {
    if f.len() != pts.len() || pts.len() < 2 {
        return;
    }
    let (Some(p0), Some(pn)) = (pts.first(), pts.last()) else { return };
    let total: f64 = pts.windows(2).map(|w| w[0].dist(w[1])).sum();
    if !(total > 0.0) || p0.dist(*pn) > 1e-7 * (1.0 + total) {
        return;
    }
    let (Some(first), Some(last)) = (f.first().copied(), f.last().copied()) else { return };
    // A closed path's first and last tangents must agree before spreading the turn.
    if first[0].dist(last[0]) > 1e-9 {
        return;
    }
    let angle = last[1].cross(first[1]).dot(first[0]).det_atan2(last[1].dot(first[1]));
    if !angle.is_finite() || angle.abs() <= 1e-9 {
        return;
    }
    let mut run = 0.0;
    for (i, fi) in f.iter_mut().enumerate() {
        if let Some(prev) = i.checked_sub(1).and_then(|j| pts.get(j)).zip(pts.get(i)) {
            run += prev.0.dist(*prev.1);
        }
        let (sin, cos) = (angle * run / total).det_sin_cos();
        let [t, r, _] = *fi;
        let r = r * cos + t.cross(r) * sin;
        *fi = [t, r, t.cross(r)];
    }
    // The end is the start again, exactly.
    if let Some(end) = f.last_mut() {
        *end = first;
    }
}

/// Frames square to the path whose turn about it keeps `d`'s projection: none where the path
/// runs along `d`.
fn frames_toward(tangents: &[Vec3], d: Vec3) -> Result<Vec<[Vec3; 3]>> {
    let d = d.normalized().ok_or_else(|| KernelError::Invalid("the sweep orientation direction has no length".into()))?;
    tangents
        .iter()
        .map(|t| {
            let across = d - *t * t.dot(d);
            // Within about 0.06 degrees of the direction the profile's turn is undefined.
            if across.len() < 1e-3 {
                return Err(KernelError::Invalid("the sweep path runs along the orientation direction".into()));
            }
            let r = across.normalized().ok_or_else(|| KernelError::Invalid("the sweep path runs along the orientation direction".into()))?;
            Ok([*t, r, t.cross(r)])
        })
        .collect()
}

/// Kept as drawn (parallel), the profile flattens to nothing where the path runs along its
/// plane: the path, by its directions of travel `tangents` (the first leaving the profile), has to
/// cross the plane at 5 degrees or more all the way.
///
/// With `turning` (any orientation but parallel) the profile is instead carried by motions that
/// take the path's direction where it starts onto its direction farther along, so the angle
/// between its plane and the path stays what it is at the start. `tangents` is then the start
/// direction alone, and a profile the path starts in (the caller's test) whose plane holds it
/// (to 1e-6 rad) lies along the path everywhere and sweeps no volume, for example a circle drawn on XZ swept round a coil's end
/// section, a circle in XZ.
pub(crate) fn crossing_check(plane: &Plane, tangents: &[Vec3], turning: bool) -> Result<()> {
    let n = plane.normal().normalized().ok_or_else(|| KernelError::Invalid("sweep frame".into()))?;
    let t0 = *tangents.first().ok_or_else(|| KernelError::Invalid("sweep path".into()))?;
    if turning {
        let t = t0.normalized().ok_or_else(|| KernelError::Invalid("a path segment has no direction".into()))?;
        if n.dot(t).abs() < 1e-6 {
            return Err(KernelError::Invalid(
                "the profile lies along the path where the sweep starts (its plane holds the path's direction there), so carried along the path it would sweep no volume: draw the profile across the path".into(),
            ));
        }
        return Ok(());
    }
    let axis = if n.dot(t0) < 0.0 { n * -1.0 } else { n };
    if tangents.iter().any(|t| t.dot(axis) < 5f64.to_radians().det_sin()) {
        return Err(KernelError::Invalid(
            "kept parallel, the profile would lie along the sweep path: the path must keep crossing the profile's plane (by 5 deg or more)".into(),
        ));
    }
    Ok(())
}

/// Stations shaped by sweep options: each maps a world vector at the first station to its image
/// at its own (twisted and scaled about the path's start tangent through the first station, then
/// turned by the orientation's frames), optionally stretched across a corner (mitre). Twist and
/// scale grow with the length run along `pts`.
pub(crate) fn controlled_stations(
    plane: &Plane,
    pts: &[Vec3],
    tangents: &[Vec3],
    mitre: &[Option<(Vec3, f64)>],
    ctl: &SweepOptions,
) -> Result<Vec<Station>> {
    if !ctl.rails.is_empty() {
        return railed_stations(plane, pts, tangents, mitre, ctl);
    }
    let bad = || KernelError::Invalid("sweep path".into());
    let t0 = *tangents.first().ok_or_else(bad)?;
    let f: Vec<[Vec3; 3]> = match ctl.orientation {
        SweepOrientation::Perpendicular => frames(pts, tangents).ok_or_else(|| KernelError::Invalid("the sweep path doubles back".into()))?,
        SweepOrientation::Parallel => vec![[Vec3::X, Vec3::Y, Vec3::Z]; pts.len()],
        SweepOrientation::Direction(d) => frames_toward(tangents, d)?,
    };
    let f0 = *f.first().ok_or_else(bad)?;
    // Twist and scale act about the path where it leaves the profile (its start tangent): the
    // same axis whatever plane the profile was drawn on (solidcraft#12337). Where the profile is
    // square to the path this is its normal, pointing the way the path leaves it.
    let axis = t0.normalized().ok_or_else(|| KernelError::Invalid("sweep frame".into()))?;
    if ctl.orientation == SweepOrientation::Parallel {
        crossing_check(plane, tangents, false)?;
    }
    let mut run = Vec::with_capacity(pts.len());
    let mut total = 0.0;
    for (i, p) in pts.iter().enumerate() {
        if let Some(prev) = i.checked_sub(1).and_then(|j| pts.get(j)) {
            total += prev.dist(*p);
        }
        run.push(total);
    }
    if !(total > 1e-12) {
        return Err(KernelError::Invalid("the sweep path has no length".into()));
    }
    let mut out = Vec::with_capacity(f.len());
    for (i, fi) in f.iter().enumerate() {
        let u = run.get(i).copied().unwrap_or(total) / total;
        let (sin, cos) = (ctl.twist * u).det_sin_cos();
        let k = 1.0 + (ctl.scale - 1.0) * u;
        let shape = |v: Vec3| {
            let along = axis * v.dot(axis);
            let r = (v - along) * k;
            along + r * cos + axis.cross(r) * sin
        };
        let col = |e: Vec3| {
            let v = shape(e);
            fi[0] * f0[0].dot(v) + fi[1] * f0[1].dot(v) + fi[2] * f0[2].dot(v)
        };
        let mut m = [col(Vec3::X), col(Vec3::Y), col(Vec3::Z)];
        if ctl.orientation != SweepOrientation::Parallel
            && let Some(Some((b, s))) = mitre.get(i)
        {
            for c in &mut m {
                *c += *b * ((s - 1.0) * c.dot(*b));
            }
        }
        out.push(Station { at: *pts.get(i).ok_or_else(bad)?, m });
    }
    Ok(out)
}

/// Where a rail polyline crosses the plane through `p` square to `t`: the first crossing at or
/// after `from` (segment index and fraction along it), with the position it was found at, so a
/// walk along the path finds each rail point after the last. Within `tol` of the plane a rail's
/// first and last points count as on it (a rail drawn to end where the path ends).
pub(crate) fn rail_crossing(rail: &[Vec3], p: Vec3, t: Vec3, from: (usize, f64), tol: f64) -> Option<(Vec3, (usize, f64))> {
    let f = |q: Vec3| (q - p).dot(t);
    let (k0, u0) = from;
    if k0 == 0 && u0 == 0.0 && rail.first().is_some_and(|q| f(*q).abs() <= tol) {
        return rail.first().map(|q| (*q, (0, 0.0)));
    }
    for k in k0..rail.len().saturating_sub(1) {
        let (a, b) = (*rail.get(k)?, *rail.get(k + 1)?);
        let a = if k == k0 { a.lerp(b, u0) } else { a };
        let (fa, fb) = (f(a), f(b));
        if fa == 0.0 && (k != k0 || u0 == 0.0) {
            return Some((a, (k, if k == k0 { u0 } else { 0.0 })));
        }
        if (fa < 0.0) != (fb < 0.0) || fb == 0.0 {
            let s = fa / (fa - fb);
            let q = a.lerp(b, s);
            // The fraction along the whole segment, for the next walk.
            let base = if k == k0 { u0 } else { 0.0 };
            return Some((q, (k, base + (1.0 - base) * s)));
        }
    }
    let last = rail.last()?;
    (f(*last).abs() <= tol).then(|| (*last, (rail.len().saturating_sub(2), 1.0)))
}

/// Stations shaped by guide rails (see [`SweepOptions`]): each is square to the path, turned
/// about it to follow the rail (the line between the rails) and scaled or stretched by the
/// rail's distance across (the rails' distance apart) against the start's. A rail has to meet
/// the plane of every station, in order along its length.
fn railed_stations(plane: &Plane, pts: &[Vec3], tangents: &[Vec3], mitre: &[Option<(Vec3, f64)>], ctl: &SweepOptions) -> Result<Vec<Station>> {
    // A polyline path's points bend it a little (its arcs' chords); a corner is a bend past
    // [`CORNER`], where the stations would have to be mitred.
    let corner = 1.0 / (CORNER / 2.0).det_cos();
    if mitre.iter().flatten().any(|(_, s)| *s > corner + 1e-12) {
        return Err(KernelError::Invalid("not supported yet: guide rails along a path with sharp corners".into()));
    }
    let rails: Vec<Vec<Vec3>> = ctl.rails.iter().map(|r| clean(r)).collect::<Result<_>>()?;
    let len: f64 = pts.windows(2).map(|w| w[0].dist(w[1])).sum();
    let tol = 1e-3f64.max(1e-6 * len);
    // How far along the path each station lies, for a rail's tail (see [`level_tail`]).
    let run: Vec<f64> = pts
        .iter()
        .scan((0.0, None::<Vec3>), |(acc, prev), p| {
            *acc += prev.map_or(0.0, |q: Vec3| q.dist(*p));
            *prev = Some(*p);
            Some(*acc)
        })
        .collect();
    let met: Vec<RailHits> = rails.iter().map(|rail| rail_hits(rail, plane, pts, tangents, &run, tol)).collect::<Result<_>>()?;
    // The first of two rails carries the profile, so past its end the profile leaves the
    // stations' planes. A sweep only #38330 lets build is kept on them; one that built before
    // stays as it was.
    let square = met.iter().any(|m| m.beside);
    // At each station: the anchor the profile moves with, and the vector across that turns and
    // sizes it (to the rail, or from the first rail to the second).
    let mut across = Vec::with_capacity(pts.len());
    for (i, (p, t)) in pts.iter().zip(tangents).enumerate() {
        let hits: Vec<Vec3> = met.iter().filter_map(|m| m.at.get(i).copied()).collect();
        let (anchor, v) = match hits[..] {
            [r] => (*p, r - *p),
            [a, b] if square => (cad_geom::polyline::square_onto(a, *p, *t).unwrap_or(a), b - a),
            [a, b] => (a, b - a),
            _ => return Err(KernelError::Invalid("a sweep takes one or two guide rails".into())),
        };
        across.push((anchor, v - *t * v.dot(*t)));
    }
    let (Some(&(a0, d0)), Some(&t0)) = (across.first(), tangents.first()) else { return Err(KernelError::Invalid("sweep path".into())) };
    let s0 = *pts.first().ok_or_else(|| KernelError::Invalid("sweep path".into()))?;
    let near = |d: Vec3| d.len() <= 1e-6 * (1.0 + len);
    if near(d0) {
        return Err(KernelError::Invalid(if rails.len() == 1 {
            "the guide rail starts on the path: it has to start away from the path, at the point of the profile it guides".into()
        } else {
            "the two guide rails start at the same point".into()
        }));
    }
    let u0 = d0.normalized().ok_or_else(|| KernelError::Invalid("guide rail".into()))?;
    let mut out = Vec::with_capacity(pts.len());
    for ((anchor, d), t) in across.iter().zip(tangents) {
        if near(*d) {
            return Err(KernelError::Invalid(if rails.len() == 1 {
                format!("the guide rail meets the path near ({:.3}, {:.3}, {:.3}): the profile would shrink to nothing", anchor.x, anchor.y, anchor.z)
            } else {
                format!("the guide rails meet near ({:.3}, {:.3}, {:.3}): the profile would shrink to nothing", anchor.x, anchor.y, anchor.z)
            }));
        }
        let u = d.normalized().ok_or_else(|| KernelError::Invalid("guide rail".into()))?;
        let m = rail_frame(t0, u0, *t, u, d.len() / d0.len(), ctl.rail_fit);
        let st = Station { at: Vec3::default(), m };
        // The anchor's start position lands on the anchor.
        out.push(Station { at: *anchor - st.apply(a0 - s0), m });
    }
    Ok(out)
}

/// Where a rail meets the plane of each station of the path (`at`), and whether that took one of
/// #38330's rules, for a rail that starts with the profile (`beside`): without them it is refused.
struct RailHits {
    at: Vec<Vec3>,
    beside: bool,
}

/// Where a rail meets the plane of each station of the path, in order along it (`run`: how far
/// along each station lies). A rail that starts with the profile, in the plane through the path's
/// start parallel to the profile's (`plane`), runs beside the path from there even where the path
/// leans toward it and so leaves the rail's first point past the planes of the first stations:
/// those take the rail's head ([`level_head`], #38330). Only a rail refused without it does.
fn rail_hits(rail: &[Vec3], plane: &Plane, pts: &[Vec3], tangents: &[Vec3], run: &[f64], tol: f64) -> Result<RailHits> {
    let (starts, copy) = cad_geom::polyline::rail_beside_path(rail, pts, plane.normal(), tol).unwrap_or((false, false));
    let met = rail_hits_after(rail, pts, tangents, run, tol, copy, Vec::new());
    if met.is_ok() || !starts {
        return met;
    }
    // Followed from its start, a rail that stops short farther on is refused for that.
    level_head(rail, pts, tangents, run, tol).map_or(met, |head| rail_hits_after(rail, pts, tangents, run, tol, copy, head))
}

/// [`rail_hits`] from the first station `hits` has no point for on. `copy`: the rail ends as it
/// starts, as a moved copy of the path does (see [`level_tail`]).
fn rail_hits_after(rail: &[Vec3], pts: &[Vec3], tangents: &[Vec3], run: &[f64], tol: f64, copy: bool, mut hits: Vec<Vec3>) -> Result<RailHits> {
    let len = run.last().copied().unwrap_or(0.0);
    let mut cursor = (0usize, 0.0f64);
    let mut beside = !hits.is_empty();
    // Once the rail has run out: how far along the path its tail starts, and the tail.
    let mut tail: Option<(f64, Vec<Vec3>)> = None;
    for (i, (p, t)) in pts.iter().zip(tangents).enumerate().skip(hits.len()) {
        if tail.is_none() {
            if let Some((q, at)) = rail_crossing(rail, *p, *t, cursor, tol) {
                cursor = at;
                hits.push(q);
                continue;
            }
            let found = i.checked_sub(1).and_then(|h| Some((*run.get(h)?, level_tail(rail, cursor, *hits.last()?, pts, tangents, run, h, copy)?)));
            tail = found.map(|(from, (points, by_copy))| {
                beside |= by_copy;
                (from, points)
            });
        }
        let Some((from, tail)) = &tail else { return Err(rail_falls_short(rail, pts, tangents, i)) };
        let here = run.get(i).copied().unwrap_or(len);
        let w = if len > *from { (here - from) / (len - from) } else { 1.0 };
        let q = cad_geom::polyline::polyline_point_at(tail, w).or_else(|| tail.last().copied());
        hits.push(q.ok_or_else(|| KernelError::Invalid("guide rail".into()))?);
    }
    Ok(RailHits { at: hits, beside })
}

/// Where the stations a rail starts past take it (#38330), up to the first whose plane is still
/// ahead of the rail's first point: the rail's head, from its first point to that plane, shared out
/// by length along the path as [`level_tail`] shares out the tail, each point brought square onto
/// its station's plane, so the path's start takes the rail's start. The rail's start has to lie
/// near the first plane, with no more of the path before the rail than about twice what it starts
/// past it. None along a closed path, whose rail starts where it ends.
fn level_head(rail: &[Vec3], pts: &[Vec3], tangents: &[Vec3], run: &[f64], tol: f64) -> Option<Vec<Vec3>> {
    let (first, start) = (*rail.first()?, *pts.first()?);
    if start.dist(*pts.last()?) <= tol {
        return None;
    }
    let j = cad_geom::polyline::first_plane_ahead(pts, tangents, first)?;
    let (p, t, left) = (*pts.get(j)?, *tangents.get(j)?, *run.get(j)?);
    let step = left - *run.get(j.checked_sub(1)?)?;
    if !cad_geom::polyline::rail_end_near(first, p, t * -1.0, (start, *tangents.first()? * -1.0), left, step)? {
        return None;
    }
    let (hit, (k, _)) = rail_crossing(rail, p, t, (0, 0.0), tol)?;
    let mut head: Vec<Vec3> = rail.iter().take(k + 1).copied().collect();
    head.push(hit);
    cad_geom::polyline::rail_head_points(&head, pts, tangents, run.get(..j)?, left)
}

/// The rest of a rail that runs out between the planes of stations `h` and `h + 1` when it ends
/// level with the path's end (#34925): from where it met station `h`'s plane (`hit`, at `cursor`)
/// to its last point, which the later stations share out by their length along the path (`run`),
/// so the path's end takes the rail's end. A rail drawn beside a bending path to end where the
/// path ends meets the plane square to the path's end only when the path ends square to the line
/// between them (a copy of the path moved sideways does not), so its end counts as level when
/// [`cad_geom::polyline::rail_end_levels`] says so: between the planes through the path's end
/// square to its end and to its start (or a little short of the start's, for a path that starts
/// leaning toward its bend), near the end plane, and with no more of the path left than about
/// twice its shortfall. The end of a moved `copy` of the path (#38330) is level whichever way the
/// path bends, by the last two alone; `true` beside the tail says that only this made it level. A
/// rail stopping short beside a straight path, lost partway along, or turning back, has no tail.
fn level_tail(
    rail: &[Vec3],
    cursor: (usize, f64),
    hit: Vec3,
    pts: &[Vec3],
    tangents: &[Vec3],
    run: &[f64],
    h: usize,
    copy: bool,
) -> Option<(Vec<Vec3>, bool)> {
    let (p, t) = (*pts.get(h)?, *tangents.get(h)?);
    let ends = (*pts.last()?, *tangents.last()?, *tangents.first()?);
    let (at, next, len) = (*run.get(h)?, *run.get(h + 1)?, *run.last()?);
    let (last, left, step) = (*rail.last()?, len - at, next - at);
    let by_copy = !cad_geom::polyline::rail_end_levels(last, p, t, ends, left, step)?;
    if by_copy && !(copy && cad_geom::polyline::rail_end_near(last, p, t, (ends.0, ends.1), left, step)?) {
        return None;
    }
    let mut tail = vec![hit];
    tail.extend(rail.iter().skip(cursor.0 + 1).copied());
    Some((tail, by_copy))
}

/// The refusal for a rail that does not meet the plane of station `i`: where the rail ends
/// between the planes of stations `i - 1` and `i`, how far along the path (in mm) it stops short
/// of the path's end and how much of the path it covers, never rounded up to the whole path
/// (solidcraft#33928); otherwise the share of the path whose planes it did reach.
fn rail_falls_short(rail: &[Vec3], pts: &[Vec3], tangents: &[Vec3], i: usize) -> KernelError {
    let end = rail.last().copied().unwrap_or_default();
    let (total, ends_between, reached) =
        if rail.is_empty() { (0.0, None, 0.0) } else { cad_geom::polyline::polyline_stop_between(pts, tangents, i, end) };
    let tail = "the rail has to run the whole length of the path";
    let percent = |s: f64| if total > 0.0 { (100.0 * s / total).clamp(0.0, 99.9) } else { 0.0 };
    match ends_between {
        Some(s) => {
            // A shortfall under the last shown digit is said as such, never as 0 mm.
            let rounded = format!("{:.3}", total - s);
            let rounded = rounded.trim_end_matches('0').trim_end_matches('.');
            let short = if rounded == "0" { "less than 0.001" } else { rounded };
            KernelError::Invalid(format!(
                "a guide rail stops {short} mm short of the path's end (it reaches the path's plane {:.1}% of the way along it): {tail}",
                percent(s)
            ))
        }
        None => KernelError::Invalid(format!("a guide rail reaches the path's plane only {:.1}% of the way along it: {tail}", percent(reached))),
    }
}

/// How guide rails turn and size a section (by columns): the way `along` (unit) turns onto
/// `along_to`, the way across to the rail `across` (unit, square to `along`) turns onto
/// `across_to` and sizes by `k`; the third way follows, sized by `k` as well ([`RailFit::Scale`])
/// or kept ([`RailFit::Stretch`]). A sweep's stations and a loft's share it.
pub(crate) fn rail_frame(along: Vec3, across: Vec3, along_to: Vec3, across_to: Vec3, k: f64, fit: RailFit) -> [Vec3; 3] {
    let k_other = match fit {
        RailFit::Scale | RailFit::LeaningWarp => k,
        RailFit::Stretch => 1.0,
    };
    let (w0, w1) = (along.cross(across), along_to.cross(across_to));
    let map = |v: Vec3| along_to * v.dot(along) + across_to * (k * v.dot(across)) + w1 * (k_other * v.dot(w0));
    [map(Vec3::X), map(Vec3::Y), map(Vec3::Z)]
}

/// Sweep a planar region along a 3D polyline path. The profile keeps its relation to the path
/// (it need not touch it); the path should start near the profile.
pub fn sweep_path(plane: &Plane, region: &Region2, path: &[Vec3]) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "sweep_path");
    sweep_path_with(plane, region, path, &SweepOptions::default())
}

/// [`sweep_path`] with sweep options: orientation, twist and end scale.
pub fn sweep_path_with(plane: &Plane, region: &Region2, path: &[Vec3], ctl: &SweepOptions) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "sweep_path_with");
    ctl.check()?;
    smlib_sweep_points(plane, region, &crate::PointPath::polyline(path.to_vec()), ctl)
}

/// [`crate::sweep_point_path_with`] through SMLib: each curve held exactly as its segments (a
/// drawn 3D spline's spans, a sketch curve's or an edge's curve), each polyline as the lines
/// between its points ([`crate::PointPath::segs`]), swept by [`crate::sweep_with`], which mitres
/// the corners. A polyline is the path its points make, however smooth they run: a curve that
/// reaches the kernel only as points is followed as those points.
pub(crate) fn smlib_sweep_points(plane: &Plane, region: &Region2, path: &crate::PointPath, ctl: &SweepOptions) -> Result<Body> {
    let segs = crate::point_path::path_segs(path)?;
    if segs.is_empty() || segs.len() > 1000 {
        return Err(KernelError::Invalid("the path needs 1…1000 segments".into()));
    }
    crate::sweep_with(plane, region, &segs, ctl)
}

#[cfg(test)]
mod tests {
    use cad_geom::det::DetMath;
    use solidcraft_geom::prelude::*;
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

    use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};

    use super::{SweepOptions, SweepOrientation, sweep_path, sweep_path_with};

    fn circle(r: f64) -> Region2 {
        Region2 { outer: Loop2::circle(Vec2::ZERO, r), holes: Vec::new() }
    }

    #[test]
    fn sweeps_along_3d_paths() {
        // A polyline through 41 points of a quarter of a helix-like 3D curve: the profile swept
        // along its 40 lines, mitred at each point, so volume = area × length.
        let path: Vec<Vec3> = (0..=40)
            .map(|i| {
                let t = i as f64 / 40.0 * std::f64::consts::FRAC_PI_2;
                Vec3::new(30.0 * t.det_sin(), 30.0 * (1.0 - t.det_cos()), 10.0 * t)
            })
            .collect();
        let t0 = (path[1] - path[0]).normalized().unwrap();
        let plane = Plane::from_normal(path[0], t0).unwrap();
        let b = sweep_path(&plane, &circle(2.0), &path).unwrap();
        let len: f64 = path.windows(2).map(|w| w[0].dist(w[1])).sum();
        let v = b.mesh(&crate::MeshTolerance::chord(0.01)).unwrap().measure().volume;
        let want = std::f64::consts::PI * 4.0 * len;
        assert!((v - want).abs() < 0.02 * want, "{v} vs {want}");
        // The path is its lines (no wall is fitted through the points): a wall per profile
        // segment (the circle is one closed arc, one edge in SMLib) along each of the 40 lines,
        // and two caps.
        assert_eq!(b.faces(0.01).unwrap().len(), 40 + 2, "walls along each line");
        // An L-shaped path (a sharp corner) with a holed square: mitred ruled walls.
        let path = [Vec3::ZERO, Vec3::new(0.0, 0.0, 20.0), Vec3::new(20.0, 0.0, 20.0)];
        let plane = Plane::from_normal(Vec3::ZERO, Vec3::Z).unwrap();
        let sq = |h: f64| Loop2::polygon(&[Vec2::new(-h, -h), Vec2::new(h, -h), Vec2::new(h, h), Vec2::new(-h, h)]);
        let region = Region2 { outer: sq(3.0), holes: vec![sq(1.0).reversed()] };
        let b = sweep_path(&plane, &region, &path).unwrap();
        let v = b.mesh(&crate::MeshTolerance::chord(0.01)).unwrap().measure().volume;
        let want = 32.0 * 40.0;
        assert!((v - want).abs() < 0.03 * want, "{v} vs {want}");
        assert!(sweep_path(&plane, &region, &[Vec3::ZERO]).is_err());
        assert!(sweep_path(&plane, &region, &[Vec3::ZERO, Vec3::new(f64::NAN, 0.0, 0.0)]).is_err());
    }

    /// A profile at a slant to its path (drawn flat, the path rising steeply from it) swept
    /// along a polyline whose lines are shorter than the slant: each section reaches past both
    /// mitres of its line, so each line's walls are carried on far enough past the corner for
    /// all of it to meet the mitre. The square's centre is on the path, so the volume is the
    /// section square to the path times the path's length, `16 cos(slant) L`; a line carried
    /// short of a mitre leaves a notch with a face of its section in it. Every face is named.
    #[test]
    fn a_slanted_profile_meets_itself_at_every_mitre() {
        use crate::history::FaceOrigin;
        let path: Vec<Vec3> = (0..=20).map(|i| Vec3::new((f64::from(i) * 0.2).det_sin() * 10.0, 0.0, f64::from(i))).collect();
        let b = sweep_path(&Plane::XY, &square(2.0), &path).unwrap();
        let len: f64 = path.windows(2).map(|w| w[0].dist(w[1])).sum();
        let slant = (path[1] - path[0]).normalized().unwrap().z;
        let want = 16.0 * slant * len;
        let v = b.mesh(&crate::MeshTolerance::chord(0.01)).unwrap().measure().volume;
        assert!((v - want).abs() < 1e-6 * want, "{v} vs {want}");
        let h = b.history().unwrap();
        let caps = |end: bool| h.faces.iter().filter(|f| f.origins == [FaceOrigin::Cap { end }]).count();
        assert_eq!((caps(false), caps(true)), (1, 1));
        for (i, f) in h.faces.iter().enumerate() {
            assert!(matches!(f.origins[..], [FaceOrigin::Profile { .. }] | [FaceOrigin::Cap { .. }]), "face {i}: {f:?}");
        }
    }

    fn square(h: f64) -> Region2 {
        Region2 { outer: Loop2::polygon(&[Vec2::new(-h, -h), Vec2::new(h, -h), Vec2::new(h, h), Vec2::new(-h, h)]), holes: Vec::new() }
    }

    fn up(h: f64) -> [crate::PathSeg; 1] {
        [crate::PathSeg::Line { a: Vec3::ZERO, b: Vec3::new(0.0, 0.0, h) }]
    }

    /// A circle swept along a line to an end scale is a cone frustum: its volume and lateral
    /// area are analytic, for the solid and for the surface sweep.
    #[test]
    fn scaled_sweep_is_a_frustum() {
        let (big, h, k) = (10.0, 40.0, 0.5);
        let small = big * k;
        let ctl = SweepOptions { scale: k, ..SweepOptions::default() };
        let b = crate::sweep_with(&Plane::XY, &circle(big), &up(h), &ctl).unwrap();
        let m = b.mesh(&crate::MeshTolerance::chord(0.005)).unwrap().measure();
        let volume = PI * h * (big * big + big * small + small * small) / 3.0;
        let lateral = PI * (big + small) * (h * h + (big - small).det_powi(2)).sqrt();
        let caps = PI * (big * big + small * small);
        assert!((m.volume - volume).abs() < 2e-3 * volume, "volume {} vs {volume}", m.volume);
        assert!((m.area - caps - lateral).abs() < 2e-3 * lateral, "lateral {} vs {lateral}", m.area - caps);
        // The end cap is the scaled circle.
        let top = b
            .mesh(&crate::MeshTolerance::chord(0.005))
            .unwrap()
            .positions
            .iter()
            .filter(|p| (p.z - h).abs() < 1e-6)
            .map(|p| p.x.det_hypot(p.y))
            .fold(0.0, f64::max);
        assert!((top - small).abs() < 1e-3, "end radius {top}");
        // The surface sweep of the circle's curve: the frustum's lateral face alone.
        let sheet = crate::sweep_sheet_with(&Plane::XY, std::slice::from_ref(&circle(big).outer.segs), &up(h), &ctl).unwrap();
        let a = crate::measure(&sheet).unwrap().area;
        assert!((a - lateral).abs() < 2e-3 * lateral, "sheet {a} vs {lateral}");
    }

    /// The corners of a twisted square: each seam edge's angle at `z`.
    fn corner_angles(b: &crate::Body, z: f64) -> Vec<f64> {
        let mesh = b.mesh(&crate::MeshTolerance::chord(0.002)).unwrap();
        let mut out = Vec::new();
        for e in &mesh.edges {
            for w in e.windows(2) {
                let (a, c) = (w[0], w[1]);
                if (a.z - z) * (c.z - z) <= 0.0 && (a.z - c.z).abs() > 1e-9 {
                    let p = a.lerp(c, (z - a.z) / (c.z - a.z));
                    out.push(p.y.det_atan2(p.x));
                }
            }
        }
        out
    }

    /// A square swept along a line with a twist: the section halfway along is turned by half the
    /// twist, the end by all of it; the volume is the prism's.
    #[test]
    fn twisted_sweep_turns_in_proportion() {
        let (h, twist) = (40.0, 90f64.to_radians());
        let ctl = SweepOptions { twist, ..SweepOptions::default() };
        let b = crate::sweep_with(&Plane::XY, &square(5.0), &up(h), &ctl).unwrap();
        // Twisted walls are saddles: a fine mesh to measure them.
        let v = b.mesh(&crate::MeshTolerance::chord(0.0005)).unwrap().measure().volume;
        assert!((v - 100.0 * h).abs() < 2e-3 * 100.0 * h, "volume {v}");
        // Corners start at 45 deg (and 135, -45, -135): each seam turns by the twist so far.
        let off = |a: f64, want: f64| {
            let d = (a - want).rem_euclid(FRAC_PI_2);
            d.min(FRAC_PI_2 - d)
        };
        for (z, turned) in [(h / 2.0, twist / 2.0), (h, twist), (h / 4.0, twist / 4.0)] {
            let angles = corner_angles(&b, z);
            assert!(angles.len() >= 4, "seams at {z}: {angles:?}");
            for a in &angles {
                assert!(off(*a, FRAC_PI_4 + turned) < 0.2f64.to_radians(), "at {z}: {} vs {}", a.to_degrees(), (FRAC_PI_4 + turned).to_degrees());
            }
        }
        // Right hand about the direction of travel: a positive twist going up turns
        // counter-clockwise seen from above (the corner at 45 deg reaches 90 deg + 45 deg).
        let end = corner_angles(&b, h);
        assert!(end.iter().any(|a| (a - (FRAC_PI_4 + twist)).abs() < 0.2f64.to_radians()), "{end:?}");
        // One wall per side and two caps, as an untwisted sweep.
        assert_eq!(b.faces(0.01).unwrap().len(), 6);
    }

    /// The twist turns the profile about the path, whichever plane it was drawn on
    /// (solidcraft#12337): a line along Y swept 40 along X with a quarter turn is the same
    /// helicoid strip drawn on the XY plane (the path's plane) as on the YZ plane (square to the
    /// path): its far end stands along Z, and its area is the strip's,
    /// 40 ∫₀²⁰ √(1 + (kr)²) dr with k = (π/2)/40, which is 875.9.
    #[test]
    fn twist_turns_about_the_path_whatever_the_profiles_plane() {
        let ctl = SweepOptions { twist: FRAC_PI_2, ..SweepOptions::default() };
        let path = [crate::PathSeg::Line { a: Vec3::ZERO, b: Vec3::new(40.0, 0.0, 0.0) }];
        let k = FRAC_PI_2 / 40.0;
        let strip = |r: f64| 0.5 * r * (1.0 + (k * r).det_powi(2)).sqrt() + (k * r).det_asinh() / (2.0 * k);
        let area = 40.0 * strip(20.0);
        for (plane, line) in [
            (Plane::XY, solidcore_record::Seg2::Line { a: Vec2::ZERO, b: Vec2::new(0.0, 20.0) }),
            (Plane::YZ, solidcore_record::Seg2::Line { a: Vec2::ZERO, b: Vec2::new(20.0, 0.0) }),
        ] {
            let sheet = crate::sweep_sheet_with(&plane, &[vec![line]], &path, &ctl).unwrap_or_else(|e| panic!("{plane:?}: {e}"));
            let mesh = sheet.mesh(&crate::MeshTolerance::chord(0.002)).unwrap();
            let (zmax, ymax) = mesh.positions.iter().fold((0.0f64, 0.0f64), |(z, y), p| (z.max(p.z), y.max(p.y)));
            assert!((zmax - 20.0).abs() < 0.05 && (ymax - 20.0).abs() < 0.05, "{plane:?}: y to {ymax}, z to {zmax}");
            let a = crate::measure(&sheet).unwrap().area;
            assert!((a - area).abs() < 0.01 * area, "{plane:?}: area {a} vs {area}");
        }
    }

    /// Parallel keeps the profile as drawn along a curved path: the volume is its area times
    /// the path's rise across the profile's plane.
    #[test]
    fn parallel_sweep_keeps_the_profile_square_to_its_normal() {
        // An eighth of a circle: the path ends leaning 45 deg from the profile's normal.
        let r = 30.0;
        let path: Vec<Vec3> = (0..=60)
            .map(|i| {
                let t = i as f64 / 60.0 * FRAC_PI_4;
                Vec3::new(r * (1.0 - t.det_cos()), 0.0, r * t.det_sin())
            })
            .collect();
        let rise = r * FRAC_PI_4.det_sin();
        let ctl = SweepOptions { orientation: SweepOrientation::Parallel, ..SweepOptions::default() };
        let b = sweep_path_with(&Plane::XY, &square(3.0), &path, &ctl).unwrap();
        let mesh = b.mesh(&crate::MeshTolerance::chord(0.005)).unwrap();
        let v = mesh.measure().volume;
        let want = 36.0 * rise;
        assert!((v - want).abs() < 5e-3 * want, "volume {v} vs {want}");
        // The end cap is still horizontal: the body tops out flat at the path's end.
        let top: Vec<&Vec3> = mesh.positions.iter().filter(|p| (p.z - rise).abs() < 1e-6).collect();
        assert!(top.len() >= 4, "flat top");
        assert!(mesh.positions.iter().all(|p| p.z <= rise + 1e-6));
        // A path that turns to run along the profile's plane (a quarter circle) is refused.
        let quarter: Vec<Vec3> = (0..=60)
            .map(|i| {
                let t = i as f64 / 60.0 * FRAC_PI_2;
                Vec3::new(r * (1.0 - t.det_cos()), 0.0, r * t.det_sin())
            })
            .collect();
        assert!(sweep_path_with(&Plane::XY, &square(3.0), &quarter, &ctl).is_err());
    }

    /// A direction keeps the square's sides lined up with it along a curved path; in a plane
    /// square to the direction, that is the rotation-minimising frame too.
    #[test]
    fn direction_orientation_follows_the_vector() {
        let r = 30.0;
        let path: Vec<Vec3> = (0..=60)
            .map(|i| {
                let t = i as f64 / 60.0 * FRAC_PI_2;
                Vec3::new(r * (1.0 - t.det_cos()), 0.0, r * t.det_sin())
            })
            .collect();
        let ctl = SweepOptions { orientation: SweepOrientation::Direction(Vec3::Y), ..SweepOptions::default() };
        let b = sweep_path_with(&Plane::XY, &square(3.0), &path, &ctl).unwrap();
        let mesh = b.mesh(&crate::MeshTolerance::chord(0.005)).unwrap();
        let len = r * FRAC_PI_2;
        assert!((mesh.measure().volume - 36.0 * len).abs() < 5e-3 * 36.0 * len);
        // The sides facing ±Y stay at y = ±3.
        assert!(mesh.positions.iter().all(|p| p.y.abs() <= 3.0 + 1e-6));
        // The path running along the direction is refused.
        let along = SweepOptions { orientation: SweepOrientation::Direction(Vec3::Z), ..SweepOptions::default() };
        assert!(crate::sweep_with(&Plane::XY, &square(3.0), &up(10.0), &along).is_err());
    }

    /// Out-of-range options are refused, never a panic; the default options are a plain sweep.
    #[test]
    fn sweep_options_refuse_hostile_values() {
        let bad = [
            SweepOptions { twist: f64::NAN, ..SweepOptions::default() },
            SweepOptions { twist: 1e9, ..SweepOptions::default() },
            SweepOptions { twist: SweepOptions::MAX_TWIST * 1.01, ..SweepOptions::default() },
            SweepOptions { scale: 0.0, ..SweepOptions::default() },
            SweepOptions { scale: -1.0, ..SweepOptions::default() },
            SweepOptions { scale: f64::INFINITY, ..SweepOptions::default() },
            SweepOptions { scale: 1e6, ..SweepOptions::default() },
            SweepOptions { orientation: SweepOrientation::Direction(Vec3::ZERO), ..SweepOptions::default() },
            SweepOptions { orientation: SweepOrientation::Direction(Vec3::new(f64::NAN, 0.0, 1.0)), ..SweepOptions::default() },
        ];
        for ctl in bad {
            assert!(crate::sweep_with(&Plane::XY, &circle(2.0), &up(10.0), &ctl).is_err(), "{ctl:?}");
            assert!(crate::sweep_sheet_with(&Plane::XY, std::slice::from_ref(&circle(2.0).outer.segs), &up(10.0), &ctl).is_err(), "{ctl:?}");
            assert!(sweep_path_with(&Plane::XY, &circle(2.0), &[Vec3::ZERO, Vec3::new(0.0, 0.0, 10.0)], &ctl).is_err(), "{ctl:?}");
        }
        // The largest twist still builds (a holed profile: ruled walls through dense stations).
        let holed = Region2 { outer: square(3.0).outer, holes: vec![Loop2::circle(Vec2::ZERO, 1.0).reversed()] };
        let max = SweepOptions { twist: SweepOptions::MAX_TWIST, scale: 0.5, ..SweepOptions::default() };
        assert!(crate::sweep_with(&Plane::XY, &holed, &up(10.0), &max).is_ok());
        assert!(SweepOptions::default().is_default());
    }

    /// A closed space curve sampled at `n` points, the last the first again.
    fn closed_curve(n: usize, f: impl Fn(f64) -> Vec3) -> Vec<Vec3> {
        let mut out: Vec<Vec3> = (0..n).map(|i| f(std::f64::consts::TAU * i as f64 / n as f64)).collect();
        out.extend(out.first().copied());
        out
    }

    /// Closed non-planar rails: a trefoil knot, a saddle-shaped loop and a tilted circle with a
    /// wobble. Each has a holonomy (the rotation-minimising frame comes back turned, by about
    /// 2.2, 0.17 and 0.87 rad); mirror-symmetric loops have none, so these have no mirror.
    fn closed_rails(n: usize) -> Vec<(&'static str, Vec<Vec3>)> {
        let tilt = 30f64.to_radians();
        vec![
            (
                "trefoil",
                closed_curve(n, |t| {
                    Vec3::new(t.det_sin() + 2.0 * (2.0 * t).det_sin(), t.det_cos() - 2.0 * (2.0 * t).det_cos(), -(3.0 * t).det_sin()) * 10.0
                }),
            ),
            (
                "saddle",
                closed_curve(n, |t| {
                    Vec3::new(30.0 * t.det_cos(), 30.0 * t.det_sin(), 15.0 * (2.0 * t).det_cos() + 8.0 * (3.0 * t).det_sin() + 6.0 * t.det_cos())
                }),
            ),
            (
                "wobble",
                closed_curve(n, |t| {
                    let (x, y, z) = (25.0 * t.det_cos() + 3.0 * (2.0 * t).det_cos(), 25.0 * t.det_sin(), 6.0 * (3.0 * t).det_sin());
                    Vec3::new(x, y * tilt.det_cos() - z * tilt.det_sin(), y * tilt.det_sin() + z * tilt.det_cos())
                }),
            ),
        ]
    }

    fn polyline_length(p: &[Vec3]) -> f64 {
        p.windows(2).map(|w| w[0].dist(w[1])).sum()
    }

    /// Along a closed non-planar path the frames' closing turn is spread evenly by length, the
    /// last frame is the first exactly, and the turn is the least that closes (at most half a
    /// turn).
    #[test]
    fn closed_path_frames_spread_the_holonomy() {
        for (name, rail) in closed_rails(120) {
            let mut tangents = Vec::with_capacity(rail.len());
            let n = rail.len() - 1;
            for i in 0..=n {
                let prev = rail[(i + n - 1) % n];
                let next = rail[(i + 1) % n];
                tangents.push((next - prev).normalized().unwrap());
            }
            let closed = super::frames(&rail, &tangents).unwrap();
            assert_eq!(closed.first(), closed.last(), "{name}: the seam frames differ");
            // The same frames left open (the end nudged off the start): the plain carried frames.
            let mut nudged = rail.clone();
            *nudged.last_mut().unwrap() += Vec3::new(0.0, 0.0, 1e-3);
            let open = super::frames(&nudged, &tangents).unwrap();
            let about = |a: Vec3, b: Vec3, t: Vec3| a.cross(b).dot(t).det_atan2(a.dot(b));
            let holonomy = about(open.last().unwrap()[1], open.first().unwrap()[1], tangents[0]);
            assert!(holonomy.abs() > 1e-3, "{name}: holonomy {holonomy}");
            let total = polyline_length(&rail);
            let mut run = 0.0;
            for i in 0..rail.len() {
                if i > 0 {
                    run += rail[i - 1].dist(rail[i]);
                }
                if i + 1 == rail.len() {
                    break;
                }
                let turned = about(open[i][1], closed[i][1], tangents[i]);
                assert!((turned - holonomy * run / total).abs() < 1e-4, "{name}: station {i} turned {turned}");
                let [t, r, b] = closed[i];
                assert!(t.dot(r).abs() < 1e-12 && (r.len() - 1.0).abs() < 1e-12 && b.dist(t.cross(r)) < 1e-12);
            }
        }
    }

    /// A closed smooth non-planar rail (trefoil knot) swept with a square closes cleanly without
    /// caps once the holonomy is spread evenly along the loop.
    #[test]
    fn closed_non_planar_path_sweeps_closed_solid() {
        let (_, rail) = closed_rails(80).into_iter().next().unwrap();
        let mut tangents = Vec::with_capacity(rail.len());
        let n = rail.len() - 1;
        for i in 0..=n {
            let prev = rail[(i + n - 1) % n];
            let next = rail[(i + 1) % n];
            tangents.push((next - prev).normalized().unwrap());
        }
        let plane = Plane::from_normal(rail[0], tangents[0]).unwrap();
        let ctl = SweepOptions::default();
        let st = super::controlled_stations(&plane, &rail, &tangents, &[], &ctl).unwrap();
        let profile = crate::numbered::NumberedLoop { lp: square(1.2).outer, from: Vec::new() };
        assert!(super::closing_offset(&plane, &profile, &st).is_ok());
    }
}
