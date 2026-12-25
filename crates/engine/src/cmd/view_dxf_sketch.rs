//! Shown sketches in the view drawing: the curves the viewport draws for each sketch it shows
//! (`view::sketch_shown`), as world polylines. Only profile curves are exported: drawn 2D
//! curves, text outlines and drawn 3D-sketch curves. Construction geometry, centerlines,
//! projected references, points, dimensions and constraints are viewport overlays and are left
//! out. The active sketch is drawn on top, as the viewport draws it.
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::{Plane, Vec3};
use solidcraft_sketch::{CurveKind, Sketch};
use std::collections::BTreeSet;

use crate::Session;
use crate::mesh_lines::{Part, Refused, Stage};
use crate::view::{sketch_curve_visible, sketch_shown};

/// Sampled sketch points kept for one export, at most.
const MAX_POINTS: usize = 4_000_000;

fn profile_curve(sk: &Sketch, i: usize) -> bool {
    sketch_curve_visible(sk, i) && sk.curves.get(i).is_some_and(|c| !c.construction && !c.centerline && (c.link.is_none() || sk.is_text_curve(i)))
}

/// A drawn 3D curve, not a point and not construction.
fn profile_wire(w: &solidcraft_sketch::Wire) -> bool {
    w.fit.len() > 1 && !w.construction
}

fn has_profile(sk: &Sketch) -> bool {
    (0..sk.curves.len()).any(|i| profile_curve(sk, i)) || sk.wires.iter().any(|w| profile_wire(w) && w.pts.len() > 1)
}

/// Does the current view have anything `file.export_view_dxf` draws: a visible body or a shown
/// sketch with a profile curve? The export dialog asks this before choosing a file.
pub fn exportable(s: &Session) -> bool {
    let Ok(world) = s.world_state() else { return false };
    world.bodies.iter().any(|b| s.body_visible(&b.name)) || world.sketches.iter().any(|ss| sketch_shown(s, ss.feature) && has_profile(&ss.sketch))
}

/// A curve's boundary segments joined end to end, so a circle is one run.
fn curve_parts(sk: &Sketch, i: usize, plane: &Plane, tolerance: f64) -> Vec<Vec<Vec3>> {
    let mut parts: Vec<Vec<Vec3>> = Vec::new();
    for seg in sk.segs(i) {
        let points: Vec<Vec3> = seg.polyline(tolerance).iter().map(|p| plane.to_world(*p)).collect();
        let Some(first) = points.first().copied() else { continue };
        match parts.last_mut() {
            Some(run) if run.last().is_some_and(|end| end.dist(first) <= tolerance * 1e-3) => run.extend(points.into_iter().skip(1)),
            _ => parts.push(points),
        }
    }
    parts
}

/// The shown sketches' profile curves, sampled at the export's chord `tolerance`.
pub(super) fn parts(s: &Session, tolerance: f64) -> Result<Vec<Part>, Refused> {
    let source = s.model.state();
    let world = s.world_state().map_err(|_| Refused::Invalid("the model cannot be placed"))?;
    let shown: Vec<_> = world.sketches.iter().filter(|ss| sketch_shown(s, ss.feature)).collect();
    let progress = Stage::new("dxf_projection", shown.len());
    // Borrow source keys once: looking up every placed wire by scanning its sketch
    // would make a drawing with many short wires take quadratic work.
    let closed_wires: BTreeSet<_> = source
        .sketches
        .iter()
        .flat_map(|sketch| {
            sketch
                .sketch
                .wires
                .iter()
                .filter(|wire| wire.arc.is_none() && wire.fit.first().zip(wire.fit.last()).is_some_and(|(a, b)| a == b))
                .map(move |wire| (sketch.feature, wire.id.as_str()))
        })
        .collect();
    let mut result = Vec::new();
    let mut total = 0usize;
    let mut add = |points: Vec<Vec3>, closed: bool, on_top: bool, result: &mut Vec<Part>| -> Result<(), Refused> {
        if points.len() < 2 {
            return Ok(());
        }
        if points.iter().any(|p| !p.is_finite()) {
            return Err(Refused::Invalid("a sketch contains invalid coordinates"));
        }
        total = total.saturating_add(points.len());
        if total > MAX_POINTS {
            return Err(Refused::SketchPoints(MAX_POINTS));
        }
        result.push(Part { points, closed, on_top });
        Ok(())
    };
    for ss in shown {
        progress.check()?;
        let on_top = s.active_sketch == Some(ss.feature);
        let sk = &ss.sketch;
        for i in (0..sk.curves.len()).filter(|i| profile_curve(sk, *i)) {
            let parts = curve_parts(sk, i, &ss.plane, tolerance);
            let closed = parts.len() == 1
                && sk.curves.get(i).is_some_and(|curve| match &curve.kind {
                    CurveKind::Circle { .. } | CurveKind::Ellipse { .. } | CurveKind::Spline { periodic: true, .. } => true,
                    CurveKind::Spline { periodic: false, .. } => {
                        curve.kind.ends().is_some_and(|(a, b)| a == b || matches!((sk.point(a), sk.point(b)), (Some(a), Some(b)) if a == b))
                    }
                    _ => false,
                });
            for points in parts {
                add(points, closed, on_top, &mut result)?;
            }
        }
        // 3D-sketch curves are in world coordinates already; included references are not drawn.
        for w in sk.wires.iter().filter(|w| profile_wire(w)) {
            // An exact repeat of authored end points declares a closed drawn wire.
            // Placing an open wire can round distinct ends together, so use the source.
            let closed = closed_wires.contains(&(ss.feature, w.id.as_str()));
            add(w.pts.clone(), closed, on_top, &mut result)?;
        }
        progress.advance(1)?;
    }
    Ok(result)
}
