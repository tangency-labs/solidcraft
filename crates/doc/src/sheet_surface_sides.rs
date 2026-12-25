//! A side of a sheet metal body moved in the plane of its sheet (Offset Face, Press Pull), read
//! back onto the sheet: the same lines of its panels' outlines are moved, with the ends of the
//! bends there, and the sheet is built again. It is kept only where that body is the one the
//! feature left, so the flat pattern is never another part's. The body itself stays as the feature
//! left it: built from the sheet, an end across a bend would be in pieces, one for each panel and
//! bend, and later picks of it would be lost.

use cad_values::{Loop2, Vec2, Vec3};
use solidcraft_feature_sheet_metal::{Anchor, JointKind, Query, Surface};
use solidcraft_kernel::api::topology::TopoLoop;
use solidcraft_kernel::{Body, FaceSurface, face_surface};

use crate::sheet_surface_convert::SheetFace;
use crate::{DocError, Result, SurfaceSheet};

/// The faces a feature moved, each by a point on it before, and how far out it moved them.
pub(crate) struct MovedSides {
    pub at: Vec<Vec3>,
    pub by: f64,
}

/// A side of a panel that moves: a point of its line and its way out, in the panel's chart.
struct Side {
    panel: usize,
    on: Vec2,
    out: Vec2,
}

impl MovedSides {
    /// The sheet `sk` of the body `was`, moved as the feature moved the body to `now`, and its body
    /// built again; none where the sheet has no such side, or where that body is not `now`.
    pub fn on_sheet(&self, sk: &SurfaceSheet, was: &Body, now: &Body) -> Result<Option<(SurfaceSheet, Body)>> {
        if !follows_moves(sk) {
            return Ok(None);
        }
        let tol = crate::sheet_surface_cuts::tolerance(was);
        let Some(mut out) = unless_stopped(self.moved(sk, was, now, tol))?.flatten() else { return Ok(None) };
        // A sheet that can't be built so isn't what the feature left.
        let Some(built) = unless_stopped(out.build())? else { return Ok(None) };
        out.side_moved = true;
        Ok(same_solid(&built, now, tol)?.then_some((out, built)))
    }

    fn moved(&self, sk: &SurfaceSheet, was: &Body, now: &Body, tol: f64) -> Result<Option<SurfaceSheet>> {
        let dev = sk.develop().map_err(|e| DocError::Invalid(e.to_string()))?;
        let frames = crate::sheet_surface_cuts::frames(sk, &dev)?;
        let (query, after) = (Query::of(was), Query::of(now));
        // The plane of each picked face: a point on it and its way out of the body.
        let mut planes: Vec<(Vec3, Vec3)> = Vec::new();
        for p in &self.at {
            let Some(f) = was.face_at_point(*p)? else { return Ok(None) };
            if !matches!(face_surface(was, f), Some(FaceSurface::Plane { .. })) {
                return Ok(None);
            }
            let Some((on, way)) = query.face_uv(f, *p, tol * 100.0).and_then(|uv| Some((query.face_point(f, uv)?, query.face_normal(f, uv)?))) else {
                return Ok(None);
            };
            planes.push((on, way));
        }
        let mut out = sk.clone();
        let mut sides: Vec<Side> = Vec::new();
        for (i, frame) in frames.iter().enumerate() {
            let (Some(frame), Some(panel)) = (frame, sk.sheet.panels.get(i)) else { continue };
            if !matches!(panel.surface, Surface::Plane) {
                continue;
            }
            let mut region = panel.region.clone();
            let mut found = false;
            for (on, out_of) in &planes {
                let way = frame.inverse().vector(*out_of);
                // Square to the sheet: a face along it is its thickness.
                if way.z.abs() > 1e-9 {
                    continue;
                }
                let way = Vec2::new(way.x, way.y);
                let at = frame.inverse().point(*on);
                let at = Vec2::new(at.x, at.y);
                // The faces beside a picked one on its plane move with it (the ends of a plate, its
                // bend and its flange are three): a side on the plane moved where the body has a
                // face now, at the middle of the thickness.
                let holds = |p: Vec2| {
                    let there = frame.point(Vec3::new(p.x, p.y, sk.sheet.thickness / 2.0)) + *out_of * self.by;
                    !after.faces_at(there, tol * 10.0).is_empty()
                };
                let mut corners: Vec<(Vec2, Vec2)> = Vec::new();
                for l in std::iter::once(&mut region.outer).chain(&mut region.holes) {
                    // An outline runs on under a bend, to where the two panels would meet, off the
                    // body: its side is known by the stretch that is on the body.
                    let moves = cad_geom::sketch::side_lines(&l.segs, at, way, tol * 10.0, holds);
                    if !moves.contains(&true) {
                        continue;
                    }
                    let Some(segs) = cad_geom::sketch::loop_with_lines_moved(&l.segs, &moves, way * self.by, tol) else { return Ok(None) };
                    corners.extend(
                        l.segs
                            .iter()
                            .zip(&segs)
                            .map(|(s, t)| (cad_geom::sketch::seg_start(s), cad_geom::sketch::seg_start(t)))
                            .filter(|(p, q)| p != q),
                    );
                    *l = Loop2 { segs };
                }
                if corners.is_empty() {
                    continue;
                }
                sides.push(Side { panel: i, on: at, out: way });
                found = true;
                // The sketch lines that made the outline go with it, so its sides keep their names:
                // side by side, for a corner between two that move goes with each.
                for (_, _, a, b) in out.sketch_curves.iter_mut().filter(|c| c.0 == panel.name) {
                    for p in [a, b] {
                        *p = cad_geom::sketch::with_corner(*p, &corners, tol * 10.0);
                    }
                }
            }
            if !found {
                continue;
            }
            let origins = sk.panel_origins(i);
            out.set_panel_region(i, region, origins)?;
        }
        if sides.is_empty() {
            return Ok(None);
        }
        for joint in &mut out.sheet.joints {
            let JointKind::Bend(bend) = &mut joint.kind else { continue };
            // Where along the joint a panel's moved sides cross it, and how far they go along it.
            let crossed = |an: &Anchor| -> Vec<(f64, f64)> {
                sides
                    .iter()
                    .filter(|s| s.panel == an.panel)
                    .filter_map(|s| cad_geom::sketch::crossing_along(an.origin, an.dir, s.on, s.out))
                    .map(|(at, per)| (at, self.by * per))
                    .collect()
            };
            let (a, b) = (crossed(&joint.a), crossed(&joint.b));
            let at = |u: f64, by: &[(f64, f64)]| by.iter().find(|(at, _)| (at - u).abs() <= tol * 10.0).map(|x| x.1);
            let both: Vec<(f64, f64)> = a.iter().chain(&b).copied().collect();
            let shift = |u: f64| at(u, &both).unwrap_or(0.0);
            let (start, end) = (shift(0.0), shift(bend.length));
            let ends = &mut bend.ends;
            // Each end of the zone goes with the side of the panel it lies along, or, where that
            // panel runs on past the bend, with the other's.
            for (u, by) in [(&mut ends.near.0, &a), (&mut ends.near.1, &a), (&mut ends.far.0, &b), (&mut ends.far.1, &b)] {
                *u += at(*u, by).unwrap_or_else(|| shift(*u)) - start;
            }
            bend.length += end - start;
            if bend.length <= tol {
                return Ok(None);
            }
            for an in [&mut joint.a, &mut joint.b] {
                an.origin += an.dir * start;
            }
        }
        Ok(Some(out))
    }
}

/// Whether a moved side is read back onto the sheet `sk`. Not onto one with a perforation field:
/// its holes lie where the field's grid puts them on the flat's outline, so a larger outline would
/// have more of them than were made, and no body shows it, as the holes are not cut into it.
pub(crate) fn follows_moves(sk: &SurfaceSheet) -> bool {
    sk.perforations.is_empty()
}

/// What each face of `now` was made for, as the sheet says it (`parts`) of the faces of `built`, the
/// same solid built from it: a face of `now` that one face of `built` lies on was made for the same.
/// One that several lie on (an end across a bend, in pieces in `built`) has none. Empty, nothing
/// known, where `parts` isn't `built`'s or no face is found.
pub(crate) fn parts_on(built: &Body, parts: &[Option<SheetFace>], now: &Body, tol: f64) -> Vec<Option<SheetFace>> {
    if parts.len() != built.face_count() {
        return Vec::new();
    }
    let (q, own) = (Query::of(now), Query::of(built));
    let (sag, near) = ((now.size() * 1e-4).max(1e-4), tol * 10.0);
    let mut on: Vec<Vec<usize>> = vec![Vec::new(); now.face_count()];
    for f in 0..parts.len() {
        let edges = own.face_loops(f).unwrap_or_default().into_iter().flat_map(|l| match l {
            TopoLoop::Edges(edges) => edges.iter().map(|&(e, _)| e as usize).collect(),
            TopoLoop::Vertex(_) => Vec::new(),
        });
        let outline: Vec<Vec3> = edges.flat_map(|e| own.edge_points(e, sag).unwrap_or_default()).map(|(_, p)| p).collect();
        // Of the faces that meet at a point of its outline, the one that holds all of it.
        let there = outline.first().map(|p| q.faces_at(*p, near)).unwrap_or_default();
        let holder = there.into_iter().find(|&(_, g)| outline.iter().all(|p| q.face_contains(g, *p, near)));
        if let Some(here) = holder.and_then(|(_, g)| on.get_mut(g)) {
            here.push(f);
        }
    }
    let out: Vec<Option<SheetFace>> = on
        .iter()
        .map(|here| match here.as_slice() {
            [f] => parts.get(*f).cloned().flatten(),
            _ => None,
        })
        .collect();
    if out.iter().all(Option::is_none) { Vec::new() } else { out }
}

/// What `r` holds, none where it failed: the sheet is left as it was then. Only a stopped
/// evaluation fails.
fn unless_stopped<T>(r: Result<T>) -> Result<Option<T>> {
    let stopped =
        || solidcraft_kernel::stop_token().is_some_and(|t| t.is_cancelled()) || solidcraft_kernel::watch::cancelled() || crate::progress::cancelled();
    match r {
        Ok(x) => Ok(Some(x)),
        Err(e) if stopped() => Err(e),
        Err(_) => Ok(None),
    }
}

/// Whether bodies `a` and `b` are one solid: they weigh the same, and every edge of each lies on
/// the other's faces. Two that can't be weighed aren't known to be.
pub(crate) fn same_solid(a: &Body, b: &Body, tol: f64) -> Result<bool> {
    Ok(unless_stopped(weigh_alike(a, b, tol))?.unwrap_or(false))
}

fn weigh_alike(a: &Body, b: &Body, tol: f64) -> Result<bool> {
    let volume = |x: &Body| solidcraft_kernel::measure_mass(x).map(|m| m.volume);
    let (v, w) = (volume(a)?, volume(b)?);
    if (v - w).abs() > 1e-6 * w.abs().max(1.0) || a.shell_count() != b.shell_count() {
        return Ok(false);
    }
    let sag = (b.size() * 1e-4).max(1e-4);
    let on = |x: &Body, y: &Body| {
        let q = Query::of(x);
        let points: Vec<Vec3> = (0..x.edge_count()).flat_map(|e| q.edge_points(e, sag).unwrap_or_default()).map(|(_, p)| p).collect();
        !points.is_empty() && y.nearest_distances(&points).iter().all(|d| *d <= tol * 10.0)
    };
    Ok(on(a, b) && on(b, a))
}
