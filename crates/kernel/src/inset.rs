//! Inset Surface: a surface body trimmed back from its boundary edges by a distance measured
//! along it, the surface itself unchanged (main's #36052 and #36100). What is kept is the region
//! at least that distance from every one of its edges (points picked in it say which, where there
//! are several), rounded about each corner where the outline turns in.
//!
//! On scx a flat sheet is inset: its outline, over every face of it, is shrunk in the plane
//! ([`crate::planar_openings::offset_planar_regions`], scx's planar boolean), and the faces are cut
//! along what is left ([`crate::trim_dropped_keep`]), so each kept piece is still the face it came
//! from. A curved sheet, a bent one and an outline with curves other than lines and arcs are refused
//! by name: main's geodesic offsets of an outline on a curved face are solidcore's own.
//!
//! Where a point picked is nearer than the distance to an edge, the inset is refused, never a band
//! kept instead; and what the cut gives is weighed against the shrunk outline.

use solidcraft_geom::prelude::*;
use solidcraft_values::{Region2, Seg2, Vec3};

use crate::body::Body;
use crate::scx::gaps::{Gap, unported};
use crate::{BoolOp, KernelError, Result, TrimKeep};

const NAME: &str = "inset surface";

/// The sheet `body` trimmed back from its boundary edges by `distance` (mm, > 0) measured along
/// it, keeping the regions of what is left that `keep` (points on the sheet) lie in. `face` is 0:
/// the whole sheet is inset, every face of it, and an edge two of its faces share is no boundary.
/// `tolerance` (mm) is how closely main fits its offsets; a flat sheet's are exact, so it only says
/// how closely the result's area is checked. See the module notes.
///
/// # Errors
/// [`KernelError::Invalid`] for a `face` other than 0, a distance or tolerance that is not a
/// positive number, no point to keep, a point picked within the distance of an edge and a distance
/// too large for the sheet; not supported yet for a sheet that is not flat or whose outline has
/// other curves than lines and arcs; [`KernelError::Stopped`] for work that was cancelled.
pub fn inset_face(body: &Body, face: usize, distance: f64, keep: &[Vec3], tolerance: f64) -> Result<Body> {
    let made = inset_unless_stopped(body, face, distance, keep, tolerance);
    // Work stopped part way is a cancel whatever the step under way made of it.
    if crate::watch::stopped() {
        return Err(KernelError::Stopped("inset surface: cancelled".into()));
    }
    made
}

fn inset_unless_stopped(body: &Body, face: usize, distance: f64, keep: &[Vec3], tolerance: f64) -> Result<Body> {
    body.require_brep(NAME)?;
    if !(distance.is_finite() && distance > 0.0) {
        return Err(KernelError::Invalid(format!("{NAME}: the distance must be a positive number")));
    }
    if !(tolerance.is_finite() && tolerance > 0.0) {
        return Err(KernelError::Invalid(format!("{NAME}: the tolerance must be a positive number")));
    }
    if keep.is_empty() {
        return Err(KernelError::Invalid(format!("{NAME}: pick a point on the part of the face to keep")));
    }
    if keep.iter().any(|p| !p.is_finite()) {
        return Err(KernelError::Invalid(format!("{NAME}: a point to keep is not finite")));
    }
    if face != 0 {
        return Err(KernelError::Invalid(format!("{NAME}: the whole sheet is inset; name its first face (0)")));
    }
    if body.face_count() == 0 {
        return Err(KernelError::Invalid(format!("{NAME}: the body has no face")));
    }
    let curved = || KernelError::from(unported(Gap::SheetsAndWires, "an inset of a surface that is not flat"));
    let plane = body.planar_face(0).ok_or_else(curved)?;
    let faces = crate::prism::face_regions_on(body, &plane)?;
    if faces.len() != body.face_count() {
        return Err(curved());
    }
    if faces.iter().flat_map(Region2::loops).flat_map(|l| &l.segs).any(|s| !matches!(s, Seg2::Line { .. } | Seg2::Arc { .. })) {
        return Err(unported(Gap::SheetsAndWires, "an inset of a surface whose outline has curves other than lines and arcs").into());
    }
    let inside = crate::planar_openings::offset_planar_regions(&faces, -distance)?;
    // The regions the points pick, each once. A point outside every one of them lies nearer than
    // the distance to an edge.
    let mut picked: Vec<usize> = Vec::new();
    for k in keep {
        let p = plane.to_local(*k);
        let mut found = None;
        for (i, r) in inside.iter().enumerate() {
            if crate::prism::region_place(r, p)? != solidcraft_kernel_api::RegionPlace::Outside {
                found = Some(i);
                break;
            }
        }
        let i = found.ok_or_else(|| too_far(distance))?;
        if !picked.contains(&i) {
            picked.push(i);
        }
    }
    let kept: Vec<Region2> = picked.iter().filter_map(|&i| inside.get(i).cloned()).collect();
    // A point well inside each face's part of what is kept picks it: a point given may lie on the
    // cut itself.
    let mut points = Vec::new();
    for f in &faces {
        let parts = crate::planar_regions_boolean(std::slice::from_ref(f), &kept, BoolOp::Intersect, OVERLAP)?;
        points.extend(parts.iter().map(|r| plane.to_world(r.interior_point())));
    }
    let lines: Vec<Vec<Seg2>> = kept.iter().flat_map(Region2::loops).map(|l| l.segs.clone()).collect();
    let cut = crate::surface_trim::trim_dropped_keep(body, &plane, &lines, TrimKeep::Regions(&points))?;
    let want: f64 = kept.iter().map(solidcraft_geom::Region2Geom::area).sum();
    let got = crate::measure(&cut)?.area;
    if (got - want).abs() > (want * 1e-6).max(tolerance * body.size()) {
        return Err(KernelError::Failed(format!(
            "{NAME}: at {distance} mm the cut does not come out that far from the surface's edges everywhere; try another distance"
        )));
    }
    Ok(cut)
}

/// How closely the faces are cut into the parts that are kept, to pick each (mm).
const OVERLAP: f64 = 1e-7;

fn too_far(distance: f64) -> KernelError {
    KernelError::Invalid(format!(
        "inset surface: at {distance} mm what is kept would reach the face's edges: pick a point at least that far inside the face, or use a smaller distance"
    ))
}
