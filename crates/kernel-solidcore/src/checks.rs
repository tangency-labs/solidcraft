//! solidcore's checks of an operation's inputs, the same whichever kernel runs it: the router
//! (`crates/kernel`) runs them before it asks a registered kernel, and solidcore's own operation
//! before it builds. Each refuses what it checks with [`KernelError::Invalid`].

use solidcore_record::{Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_geom::prelude::*;
use solidcraft_kernel_api::{DraftCorner, Taper};

use crate::{KernelError, MAX_BLEND_EDGES, Result};

/// The smallest and the largest size, in mm, that a fillet or a chamfer takes.
const BLEND_SIZE: (f64, f64) = (1e-6, 1e6);

/// Whether `x` is a size, in mm, that a fillet or a chamfer takes: finite, over 0.000001 and under 1000000.
pub(crate) fn blend_size_ok(x: f64) -> bool {
    x.is_finite() && x > BLEND_SIZE.0 && x < BLEND_SIZE.1
}

/// The refusal of `x`, a size that [`blend_size_ok`] turned down. A number that is not positive
/// is refused in the words `positive`, which names the size; a positive number outside the range
/// is refused with the range, as `subject` ("the chord length") must lie in it.
pub(crate) fn blend_size_refusal(x: f64, subject: &str, positive: &str) -> KernelError {
    if x.is_finite() && x > 0.0 {
        KernelError::Invalid(format!("{subject} must be between {} mm and {} mm", BLEND_SIZE.0, BLEND_SIZE.1))
    } else {
        KernelError::Invalid(positive.to_owned())
    }
}

/// A G2 fillet of `edges` (points on them) of `radius`: refused unless its inputs are ones solidcore takes.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn fillet_g2(edges: &[Vec3], radius: f64) -> Result<()> {
    if !blend_size_ok(radius) {
        return Err(blend_size_refusal(radius, "G2 fillet size", "G2 fillet size must be positive and finite"));
    }
    if edges.is_empty() || edges.len() > MAX_BLEND_EDGES || edges.iter().any(|p| ![p.x, p.y, p.z].into_iter().all(f64::is_finite)) {
        return Err(KernelError::Invalid(format!("G2 fillet needs 1 to {MAX_BLEND_EDGES} finite edge points")));
    }
    Ok(())
}

/// A fillet of `radius` with G2 corner patches, with or without curvature-continuous sections: refused unless its inputs are ones solidcore takes.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn fillet_g2_corners(radius: f64) -> Result<()> {
    if !(radius.is_finite() && radius > 0.0) {
        return Err(KernelError::Invalid("the blend radius must be finite and positive".into()));
    }
    Ok(())
}

/// A conic fillet of `edges` set back `distances` on the two faces: refused unless its inputs are ones solidcore takes.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn fillet_two_distances(edges: &[Vec3], distances: [f64; 2]) -> Result<()> {
    if let Some(bad) = distances.into_iter().find(|d| !blend_size_ok(*d)) {
        return Err(blend_size_refusal(bad, "fillet distances", "fillet distances must be positive"));
    }
    if edges.is_empty() || edges.len() > MAX_BLEND_EDGES {
        return Err(KernelError::Invalid(format!("select 1…{MAX_BLEND_EDGES} edges")));
    }
    Ok(())
}

/// A fillet of the edge at `edge_at` with the radius `spline` along it from `start`: refused unless its inputs are ones solidcore takes.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn fillet_variable(edge_at: Vec3, start: Vec3, spline: &crate::RadiusSpline) -> Result<()> {
    spline.check()?;
    if !(edge_at.is_finite() && start.is_finite()) {
        return Err(KernelError::Invalid("the edge pick and the start point must be finite".into()));
    }
    Ok(())
}

/// A fillet of the chain of `edges` with the radius `spline` along it from `start`: refused unless its inputs are ones solidcore takes.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn fillet_variable_chain(edges: &[Vec3], start: Vec3, spline: &crate::RadiusSpline) -> Result<()> {
    spline.check()?;
    if edges.is_empty() || !(edges.iter().all(|p| p.is_finite()) && start.is_finite()) {
        return Err(KernelError::Invalid("the edge picks and the start point must be finite, and at least one edge picked".into()));
    }
    Ok(())
}

/// A fillet of each of `chains` with the radius `spline` along it from `start`: refused unless its inputs are ones solidcore takes.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn fillet_variable_chains(chains: &[Vec<Vec3>], start: Vec3, spline: &crate::RadiusSpline) -> Result<()> {
    if chains.is_empty() {
        return Err(KernelError::Invalid("at least one edge must be picked".into()));
    }
    chains.iter().try_for_each(|edges| fillet_variable_chain(edges, start, spline))
}

/// A fillet of `edges` `chord` wide: refused unless its inputs are ones solidcore takes.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn fillet_chord(edges: &[Vec3], chord: f64) -> Result<()> {
    if !blend_size_ok(chord) {
        return Err(blend_size_refusal(chord, "the chord length", "the chord length must be positive"));
    }
    if edges.is_empty() || edges.len() > MAX_BLEND_EDGES {
        return Err(KernelError::Invalid(format!("select 1…{MAX_BLEND_EDGES} edges")));
    }
    Ok(())
}

/// A fillet of each edge with its own radius: refused unless its inputs are ones solidcore takes.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn fillet_radii(edges: &[(Vec3, f64)]) -> Result<()> {
    if edges.is_empty() || edges.len() > MAX_BLEND_EDGES {
        return Err(KernelError::Invalid(format!("select 1…{MAX_BLEND_EDGES} edges")));
    }
    if edges.iter().any(|(p, _)| !p.is_finite()) {
        return Err(KernelError::Invalid("the edge points must be finite".into()));
    }
    if let Some((_, bad)) = edges.iter().find(|(_, r)| !blend_size_ok(*r)) {
        return Err(blend_size_refusal(*bad, "fillet size", "fillet size must be positive"));
    }
    Ok(())
}

/// A chamfer of the corners at `vertices`: refused unless its inputs are ones solidcore takes.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn chamfer_vertices(vertices: &[Vec3]) -> Result<()> {
    if vertices.is_empty() {
        return Err(KernelError::Invalid("Vertex Chamfer: pick a vertex".into()));
    }
    Ok(())
}

/// A patch over the loop of edges picked at `at`: refused unless its inputs are ones solidcore takes.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn patch_edges(at: &[Vec3]) -> Result<()> {
    if at.is_empty() || at.len() > 10_000 {
        return Err(KernelError::Invalid("pick the edges of a closed loop".into()));
    }
    Ok(())
}

/// A patch over the loop of edges picked at `at`, as `spec` asks: refused unless its inputs are ones
/// solidcore takes.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn patch_edges_with(at: &[Vec3], spec: &crate::PatchSpec) -> Result<()> {
    use solidcraft_geom::fill_general::MAX_FILL_POINTS;
    patch_edges(at)?;
    // A range test also throws out NaN.
    if !(solidcraft_geom::fill::MIN_CROWN..=solidcraft_geom::fill::MAX_CROWN).contains(&spec.crown) {
        return Err(KernelError::Invalid("a patch's crown must be between -0.9 and 3".into()));
    }
    if spec.edges.len() > 10_000 || spec.edges.iter().any(|(p, _)| !p.is_finite()) {
        return Err(KernelError::Invalid("pick at most 10000 edges, each by a finite point, for their continuity".into()));
    }
    if spec.mirrors.len() > 10_000 || spec.mirrors.iter().any(|(p, _)| !p.is_finite()) {
        return Err(KernelError::Invalid("pick at most 10000 edges, each by a finite point, for their mirror plane".into()));
    }
    if spec.points.len() > MAX_FILL_POINTS || spec.points.iter().any(|p| !p.is_finite()) {
        return Err(KernelError::Invalid(format!("a patch passes through at most {MAX_FILL_POINTS} finite points")));
    }
    Ok(())
}

/// A cap over the rim picked at `at` on a support face, to `tolerance`: refused unless its inputs
/// are ones solidcore takes.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn patch_edges_on_face(at: &[Vec3], tolerance: f64) -> Result<()> {
    if at.is_empty() || at.len() > 4096 || at.iter().any(|p| !p.is_finite()) || !tolerance.is_finite() || !(1e-9..=1.0).contains(&tolerance) {
        return Err(KernelError::Invalid("a supported cap needs 1..4096 finite edge picks and a bounded tolerance".into()));
    }
    Ok(())
}

/// The faces picked at `at` copied out: refused unless some are picked.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn copy_faces(at: &[Vec3]) -> Result<()> {
    if at.is_empty() {
        return Err(KernelError::Invalid("pick the faces to copy".into()));
    }
    Ok(())
}

/// Faces of a body turned over: refused on a solid (`surface` false), whose faces face out.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn reverse_faces(surface: bool) -> Result<()> {
    if !surface {
        return Err(KernelError::Invalid("a solid's faces face out: unstitch it into surfaces first".into()));
    }
    Ok(())
}

/// The faces `faces` deleted: refused unless some are given.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn remove_faces(faces: &[usize]) -> Result<()> {
    if faces.is_empty() {
        return Err(KernelError::Invalid("no faces given".into()));
    }
    Ok(())
}

/// `bodies` (how many) sewn together: refused when there are none.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn stitch(bodies: usize) -> Result<()> {
    if bodies == 0 {
        return Err(KernelError::Invalid("nothing to stitch".into()));
    }
    Ok(())
}

/// Edges of a surface moved out by `distance`: refused unless it is finite and positive.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn extend(distance: f64) -> Result<()> {
    if !(distance.is_finite() && distance > 0.0) {
        return Err(KernelError::Invalid("the extension distance must be positive".into()));
    }
    Ok(())
}

/// A blend between two edge chains sampled at `samples` stations, aligned and seamed at the
/// points given: refused unless its inputs are ones solidcore takes.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn blend_between(samples: usize, align: Option<[Vec3; 2]>, seam: Option<[Vec3; 2]>) -> Result<()> {
    if !(5..=401).contains(&samples) {
        return Err(KernelError::Invalid("a blend needs 5 to 401 stations".into()));
    }
    if align.iter().chain(&seam).flatten().any(|p| !p.is_finite()) {
        return Err(KernelError::Invalid("`align` and `seam` points must be finite".into()));
    }
    Ok(())
}

/// The most curve chains a sheet is made from.
pub(crate) const MAX_CHAINS: usize = 10_000;

/// Curve chains a sheet is made from (`what` naming the operation): refused unless there are
/// 1…10 000 of them, each of 1…4096 finite curves running end to end.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn chains(chains: &[Vec<Seg2>], what: &str) -> Result<()> {
    if chains.is_empty() || chains.len() > MAX_CHAINS {
        return Err(KernelError::Invalid(format!("pick the curves or profiles to {what}")));
    }
    for c in chains {
        if c.is_empty() || c.len() > 4096 {
            return Err(KernelError::Invalid("a curve chain has no curves, or too many".into()));
        }
        if c.iter().any(|s| !(s.start().is_finite() && s.end().is_finite())) {
            return Err(KernelError::Invalid("a curve chain is not finite".into()));
        }
        if c.windows(2).any(|w| w[0].end().dist(w[1].start()) > 1e-6) {
            return Err(KernelError::Invalid("a curve chain has a gap: its curves must run end to end".into()));
        }
    }
    Ok(())
}

/// A sheet extrusion of `chains` on `plane` from `start` to `end`: its nearer and farther ends,
/// refused unless the frame is orthonormal, the ends are finite and apart, and the chains run
/// end to end.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn extrude_sheet(plane: &Plane, chains: &[Vec<Seg2>], start: f64, end: f64) -> Result<(f64, f64)> {
    if !crate::build::frame_ok(plane) {
        return Err(KernelError::Invalid("extrude frame is not finite and orthonormal".into()));
    }
    if !(start.is_finite() && end.is_finite() && start.abs() < 1e7 && end.abs() < 1e7) {
        return Err(KernelError::Invalid("extrude distance is not finite".into()));
    }
    let (lo, hi) = if end >= start { (start, end) } else { (end, start) };
    if hi - lo < 1e-6 {
        return Err(KernelError::Invalid("extrude distance is zero".into()));
    }
    self::chains(chains, "extrude")?;
    Ok((lo, hi))
}

/// [`crate::extrude_sheet_tapered`]'s inputs as its walls are built from them: `plane` moved to
/// `start` and each region's [`Taper`] from there to `end`. Refused unless the frame is orthonormal,
/// the ends are finite, there is one corner rule a region and every loop closes.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub(crate) fn tapered_sheet(
    plane: &Plane,
    regions: &[Region2],
    corners: &[DraftCorner],
    start: f64,
    end: f64,
    taper: f64,
) -> Result<(Plane, Vec<Taper>)> {
    if !crate::build::frame_ok(plane) {
        return Err(KernelError::Invalid("extrude frame is not finite and orthonormal".into()));
    }
    if !(start.is_finite() && end.is_finite() && start.abs() < 1e7 && end.abs() < 1e7) {
        return Err(KernelError::Invalid("extrude distance is not finite".into()));
    }
    if regions.is_empty() || regions.len() > MAX_CHAINS {
        return Err(KernelError::Invalid("pick the profiles to extrude".into()));
    }
    if corners.len() != regions.len() {
        return Err(KernelError::Invalid("a tapered extrude takes one corner rule for each profile".into()));
    }
    let loops: Vec<Vec<Seg2>> = crate::numbered::profile_loops(regions).map(|l| l.segs.clone()).collect();
    self::chains(&loops, "extrude")?;
    let closes = |c: &Vec<Seg2>| c.first().zip(c.last()).is_some_and(|(first, last)| last.end().dist(first.start()) <= 1e-6);
    if !loops.iter().all(closes) {
        return Err(KernelError::Invalid("a taper needs closed profiles: a chain of curves is open".into()));
    }
    let dir_sign = if end >= start { 1.0 } else { -1.0 };
    let of = |&corner: &DraftCorner| Taper { from: 0.0, to: (end - start).abs(), foot: 0.0, dir_sign, angle: taper, corner };
    Ok((plane.offset(start), corners.iter().map(of).collect()))
}

/// The walls of `regions` on `plane` from `start` to `end` along its normal, leaning by `taper`
/// (radians), each region's sharp corners closed by its rule in `corners`: the plane moved to the
/// start and each region's [`Taper`] from there, as a kernel is asked for them. Refused with the
/// inputs [`crate::extrude_sheet_tapered`] refuses before it builds a region: with those of the
/// frame, the ends and the loops, a distance of zero, an angle out of range and a region with no
/// area. Every region is checked here at once; solidcore's own checks each as it builds it.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused; [`KernelError::Failed`] where the kernel gives
/// no tolerance to tell an area by.
pub fn extrude_sheet_tapered(
    plane: &Plane,
    regions: &[Region2],
    corners: &[DraftCorner],
    start: f64,
    end: f64,
    taper: f64,
) -> Result<(Plane, Vec<Taper>)> {
    let (base, tapers) = tapered_sheet(plane, regions, corners, start, end, taper)?;
    regions.iter().zip(&tapers).try_for_each(|(region, t)| crate::build::taper_ok(region, t))?;
    Ok((base, tapers))
}

/// A Thicken of the sheet `body` by `from_thickness` at `from`, changing at a constant rate to
/// `to_thickness` at `to`: the thickness where it is the same all over the sheet (a plain
/// [`crate::thicken`]'s), `None` where it varies. Refused unless the points are apart, the
/// thickness stays on one side of zero on the sheet and, where it varies, the sheet is open and its
/// faces lie on one plane, turned one way. Of a body another kernel holds no record is read where
/// that kernel gives its box, its faces' planes and whether it is a sheet, but for the reach along
/// a line that is not an axis, which solidcore measures on its own form of the body.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused, or a mesh body; [`KernelError::Failed`] where
/// the sheet's reach can't be measured.
pub fn thicken_tapered(body: &crate::Body, from: Vec3, from_thickness: f64, to: Vec3, to_thickness: f64) -> Result<Option<f64>> {
    use crate::thicken_taper::{Asked, asked};
    body.brep_query("thicken", || {
        Ok(match asked(body, from, from_thickness, to, to_thickness)? {
            Asked::Even(thickness) => Some(thickness),
            Asked::Varying { .. } => None,
        })
    })
}

/// A sheet revolution of `chains` on `plane` about the axis through `axis_origin` along
/// `axis_dir`, from `start` round `sweep` (radians): refused unless the frame and axis are
/// finite, the angles are a full turn at most and not zero, and the chains run end to end.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn revolve_sheet(plane: &Plane, chains: &[Vec<Seg2>], axis_origin: Vec2, axis_dir: Vec2, start: f64, sweep: f64) -> Result<()> {
    use std::f64::consts::TAU;
    if !crate::build::frame_ok(plane) || !axis_origin.is_finite() || !axis_dir.is_finite() {
        return Err(KernelError::Invalid("revolve frame is not finite and orthonormal".into()));
    }
    if !(start.is_finite() && sweep.is_finite() && start.abs() <= TAU && sweep.abs() <= TAU + 1e-9) {
        return Err(KernelError::Invalid("revolve angles must be finite, a full turn at most".into()));
    }
    if sweep.abs() < 1e-6 {
        return Err(KernelError::Invalid("revolve angle is zero".into()));
    }
    self::chains(chains, "revolve")
}

/// A sheet sweep of `chains` on `plane` along `path` with the options `ctl`: refused unless the
/// options are ones solidcore takes, the frame is orthonormal, the chains run end to end and the
/// path has 1…1000 segments.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn sweep_sheet(plane: &Plane, chains: &[Vec<Seg2>], path: &[crate::PathSeg], ctl: &crate::SweepOptions) -> Result<()> {
    ctl.check()?;
    if !crate::build::frame_ok(plane) {
        return Err(KernelError::Invalid("sweep frame is not finite and orthonormal".into()));
    }
    self::chains(chains, "sweep")?;
    if path.is_empty() || path.len() > 1000 {
        return Err(KernelError::Invalid("the path needs 1…1000 segments".into()));
    }
    Ok(())
}
