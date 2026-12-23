//! solidcore's checks of an operation's inputs, the same whichever kernel runs it: the router
//! (`crates/kernel`) runs them before it asks a registered kernel, and solidcore's own operation
//! before it builds. Each refuses what it checks with [`KernelError::Invalid`].

use solidcore_record::{Plane, Seg2, Vec2, Vec3};
use solidcraft_geom::prelude::*;

use crate::{KernelError, Result};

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

/// The most edges of one body that a blend following tangent chains takes, and a chamfer or a
/// chord, two-distance or curvature fillet with or without them. Other fillets of exactly the
/// picked edges take [`solidcraft_smlib::MAX_POINTS`].
pub(crate) const BLEND_EDGES_MAX: usize = 1000;

/// Refuses a blend of `count` edges of one body when that is none or more than `most`, what the
/// asking blend takes. Too many are refused with both numbers and the way out: one picked face
/// stands for every edge around it and its holes, over a thousand on a perforated plate (#38247).
pub(crate) fn blend_edge_count(count: usize, most: usize) -> Result<()> {
    if count == 0 {
        return Err(KernelError::Invalid(format!("select 1…{most} edges")));
    }
    if count > most {
        return Err(KernelError::Invalid(format!(
            "this blend has {count} edges on one body and takes at most {most} with these settings: pick fewer edges and blend the rest in another feature (a picked face counts every edge around it and its holes)"
        )));
    }
    Ok(())
}

/// A G2 fillet of `edges` (points on them) of `radius`: refused unless its inputs are ones solidcore takes.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn fillet_g2(edges: &[Vec3], radius: f64) -> Result<()> {
    if !blend_size_ok(radius) {
        return Err(blend_size_refusal(radius, "G2 fillet size", "G2 fillet size must be positive and finite"));
    }
    blend_edge_count(edges.len(), BLEND_EDGES_MAX)?;
    if edges.iter().any(|p| !p.is_finite()) {
        return Err(KernelError::Invalid("the edge points must be finite".into()));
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
    blend_edge_count(edges.len(), BLEND_EDGES_MAX)?;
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

/// A fillet of `edges` `chord` wide: refused unless its inputs are ones solidcore takes.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn fillet_chord(edges: &[Vec3], chord: f64) -> Result<()> {
    if !blend_size_ok(chord) {
        return Err(blend_size_refusal(chord, "the chord length", "the chord length must be positive"));
    }
    blend_edge_count(edges.len(), BLEND_EDGES_MAX)?;
    Ok(())
}

/// A fillet of each edge with its own radius: refused unless its inputs are ones solidcore takes.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn fillet_radii(edges: &[(Vec3, f64)]) -> Result<()> {
    blend_edge_count(edges.len(), BLEND_EDGES_MAX)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Every fillet that is checked here takes 1 to [`BLEND_EDGES_MAX`] edges, and refuses more
    /// with how many it was given and how many it takes (#38247).
    #[test]
    fn a_blend_of_too_many_edges_names_the_count_and_the_limit() {
        let checks: [(&str, fn(&[Vec3]) -> Result<()>); 4] = [
            ("G2", |e| fillet_g2(e, 1.0)),
            ("two distances", |e| fillet_two_distances(e, [1.0, 2.0])),
            ("chord", |e| fillet_chord(e, 1.0)),
            ("own radii", |e| fillet_radii(&e.iter().map(|p| (*p, 1.0)).collect::<Vec<_>>())),
        ];
        for (what, check) in checks {
            let at = |n: usize| check(&vec![Vec3::new(1.0, 2.0, 3.0); n]);
            assert!(at(1).is_ok() && at(BLEND_EDGES_MAX).is_ok(), "{what}");
            let none = at(0).unwrap_err().to_string();
            assert!(none.contains("select 1…1000 edges"), "{what}: {none}");
            let over = at(1379).unwrap_err().to_string();
            assert!(over.contains("this blend has 1379 edges") && over.contains("at most 1000"), "{what}: {over}");
        }
        let nowhere = fillet_g2(&[Vec3::new(f64::NAN, 0.0, 0.0)], 1.0).unwrap_err().to_string();
        assert!(nowhere.contains("must be finite"), "{nowhere}");
    }
}
