//! Point and edge inputs that need a model-space witness, not a point on an edge's
//! drawing. The same hit drives preselection and the click. All coordinates here are
//! those of the placed bodies, including the session's uncommitted assembly moves.

use super::{Hit, Proj, body_shown, is_bead, ray_segment_closest, screen_box, section_planes, snap_allowed, wire_faces_absent};
use crate::SolveApp;
use crate::assemble_snap::REACH;
use cad_values::Vec3;
use egui::Pos2;
use solidcraft_engine::geom::Vec3Geom as _;
use solidcraft_engine::snap::SnapKind;
use solidcraft_kernel::{self as kernel, Body, api::body_values::EdgeCurveKind};

pub(crate) enum Target {
    Point,
    Edge,
}

pub(crate) struct Snap {
    pub hit: Hit,
    pub kind: Option<SnapKind>,
    pub edge_site: Option<EdgeSite>,
}

/// A visible overlap is a reason to show the command the hit itself, not to
/// choose between the candidates. Only the command can check every placement.
#[derive(Clone, Copy)]
pub(crate) enum EdgeSite {
    Interior,
    End,
    Shared,
}

/// Measure against the trimmed edge itself. The closest point on a supporting
/// circle can be on the missing side, especially in a nearly edge-on view.
fn on_edge(body: &Body, index: usize, o: Vec3, d: Vec3, proj: &Proj, pos: Pos2) -> Option<Vec3> {
    match body.edge_curve_kind(index) {
        EdgeCurveKind::Line => {
            let line = body.edge_line(index)?;
            Some(ray_segment_closest(o, d, line.start, line.end))
        }
        EdgeCurveKind::Circle { center, radius, .. } => {
            // Avoid a closest-curve solve for every hole in a perforated plate.
            let bounds = cad_geom::Aabb3 { min: center, max: center }.inflated(radius);
            if screen_box(proj, &bounds, REACH).is_some_and(|r| !r.contains(pos)) {
                return None;
            }
            // The projected box spans every possible foot on the view line. Keep
            // only its forward part when the perspective eye is near the circle.
            let [start, _, end] = cad_geom::affine::line_covering_box(o.into(), d.into(), bounds.min.into(), bounds.max.into())?;
            if cad_geom::affine::distance_along(o.into(), d.into(), end) <= 0.0 {
                return None;
            }
            let start = if cad_geom::affine::distance_along(o.into(), d.into(), start) < 0.0 { o } else { start.into() };
            kernel::segment_closest(start, end.into(), body, kernel::Members::Edges(&[index])).ok()?.map(|hit| hit.to)
        }
        _ => None,
    }
}

pub(crate) fn nearest(app: &SolveApp, proj: &Proj, pos: Pos2, target: Target) -> Option<Snap> {
    if !pos.is_finite() {
        return None;
    }
    let world = app.session.world_state().ok()?;
    let section = section_planes(app);
    let kept = |point| crate::view_pick::section_keeps(&section, point);
    let (o, d) = proj.ray(pos);
    let depth = |point: Vec3| cad_geom::affine::distance_along(o.into(), d.into(), point.into());
    let screen = |p: Pos2| [f64::from(p.x), f64::from(p.y)];
    kernel::guard("exact viewport snap", || {
        let mut candidates = Vec::new();
        let mut bodies = Vec::new();
        for b in &world.bodies {
            let body = &b.body;
            if !body_shown(app, &b.name) || is_bead(app, &b.name) || app.display_opacity(&b.name) <= 0.0 || app.session.body_disabled(&b.name) {
                continue;
            }
            let bounds = body.conservative_bounds().ok().map(|(bounds, _)| bounds);
            if bounds.as_ref().and_then(|bb| screen_box(proj, bb, REACH)).is_some_and(|r| !r.contains(pos)) {
                continue;
            }
            // A shaded mesh body can hide snaps, but offers none of its own.
            if app.body_drawn(&b.name) && !wire_faces_absent(app, b, false) {
                bodies.push((b, bounds));
            }
            if body.is_mesh() {
                continue;
            }
            let topology = body.topology();
            let mut offer = |at: Vec3, index: Option<usize>, kind: Option<SnapKind>| {
                let Some(p) = proj.to_screen(at).filter(|p| p.is_finite()) else { return };
                let gap = cad_geom::dimension::screen_distance(screen(pos), screen(p));
                if gap <= f64::from(REACH) && kept(at) {
                    // A Top camera stops a hair short of the pole. Treat sub-pixel
                    // differences as ties so the back rim of a through hole cannot
                    // win by a rounding error and move the pin to the far side.
                    candidates.push(((gap * 64.0).round(), depth(at), p, b, at, index, kind));
                }
            };
            match target {
                Target::Point => {
                    for i in 0..topology.vertex_count() {
                        if let Some(at) = body.vertex_point(i) {
                            offer(at, None, Some(SnapKind::Vertex));
                        }
                    }
                    // A centre is selectable even where the cursor ray goes straight
                    // through a hole. Split rims have the same analytic centre.
                    for i in 0..topology.edge_count() {
                        if let EdgeCurveKind::Circle { center, .. } = body.edge_curve_kind(i) {
                            offer(center, None, Some(SnapKind::Centre));
                        }
                    }
                }
                Target::Edge => {
                    for i in 0..topology.edge_count() {
                        if let Some(at) = on_edge(body, i, o, d, proj, pos) {
                            offer(at, Some(i), None);
                        }
                    }
                }
            }
        }
        candidates.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
        'candidate: for &(_, _, p, b, at, index, kind) in &candidates {
            // Test visibility on the ray through the snap, not through the cursor
            // (which may be several pixels away). Wireframe sees through faces.
            if !bodies.is_empty() {
                let (origin, dir) = proj.ray(p);
                // Start just before the kept interval so a face on the cut is still ahead of the ray.
                let along = |t| Vec3::from(cad_geom::affine::translated_point(origin.into(), cad_geom::vector::scaled(dir.into(), t)));
                let entry = crate::view_pick::section_entry(&section, origin, dir).map(|(t, _)| t);
                let from = entry.map_or(origin, |t| along((t - crate::view_pick::SECTION_EPS).max(0.0)));
                let distance = cad_geom::affine::distance_along(from.into(), dir.into(), at.into());
                let cut = entry.map(along);
                for &(other, bounds) in &bodies {
                    let body = &other.body;
                    let slack = body.ray_tolerance().max(1e-6 * proj.cam.half_height_at(at));
                    if distance <= slack || !body.ray_meets_exact_bounds(from, dir) {
                        continue;
                    }
                    // Inside a closed body the cap hides the snap even before the next face.
                    if let Some(point) = cut
                        && bounds.is_none_or(|bb| bb.contains(point))
                        && other.is_closed()
                        && cad_geom::affine::distance_along(point.into(), dir.into(), at.into()) > slack
                        && body.classify_point(point)? == kernel::PointClass::Inside
                    {
                        continue 'candidate;
                    }
                    if let Some(hit) = body.fire_ray(from, dir)?
                        && hit.depth + slack < distance
                        && kept(hit.point)
                    {
                        continue 'candidate;
                    }
                }
            }
            let hit = if let Some(index) = index {
                let Some(mid) = kernel::edge_middle(&b.body, index)? else { continue };
                Hit::Edge { body: b.name.clone(), index, mid, point: at }
            } else {
                Hit::Vertex { body: b.name.clone(), point: at }
            };
            if snap_allowed(app, true, &hit) {
                let edge_site = index.map(|index| {
                    let tol = b.body.tolerance();
                    // Inspect only the candidates already under the pointer. Don't replace
                    // an overlap with one body's unique midpoint, even at a vertex.
                    if candidates.iter().any(|(_, _, _, other, point, _, _)| other.name != b.name && at.dist(*point) <= tol) {
                        EdgeSite::Shared
                    } else if b
                        .body
                        .topology()
                        .edge_vertices(index)
                        .is_some_and(|ends| ends.into_iter().any(|v| b.body.vertex_point(v as usize).is_some_and(|p| at.dist(p) <= tol)))
                    {
                        EdgeSite::End
                    } else {
                        EdgeSite::Interior
                    }
                });
                return Ok(Some(Snap { hit, kind, edge_site }));
            }
        }
        Ok(None)
    })
    .ok()
    .flatten()
}
