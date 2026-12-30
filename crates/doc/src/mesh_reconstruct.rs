//! Convert Mesh's Reconstruct method: the mesh fitted by `solidcraft-feature-mesh-fit`'s
//! [`untessellator`](solidcraft_feature_mesh_fit::untessellator) (painted into faces on planes,
//! cylinders, cones, spheres and tori, with the edges and vertices where they meet), and the solid
//! built from those faces by the kernel. Watched work (OK computing beside the window) sees its
//! progress as one bar through the fitter's stages and stops on Cancel at the fitter's next check.

use solidcraft_feature_mesh_fit::untessellator::brep::{Brep, EdgeCurve, FaceSurface, Frame};
use solidcraft_feature_mesh_fit::untessellator::watch::{Error, Stage, Watch};
use solidcraft_feature_mesh_fit::untessellator::{Reconstruction, reconstruct_watched};
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::api::faces;
use solidcraft_kernel::{Body, KernelError, MAX_TRIANGLES};

/// What Reconstruct made of a mesh.
pub(crate) struct Reconstructed {
    pub body: Body,
    /// Faces on a plane, cylinder, cone, sphere or torus.
    pub surface_faces: usize,
    /// Faces left as the mesh's planar facets: no primitive holds them, or their neighbours'
    /// surfaces do not meet them near the mesh.
    pub facet_faces: usize,
    /// The tolerance the surfaces were fitted to (mm), after the fitter's limits.
    pub tolerance: f64,
    /// Places read as two bands of cylinders or cones that could also be one round face.
    pub also_round: usize,
    /// Round faces that could also be two bands of cylinders or cones.
    pub also_bands: usize,
    /// How far those faces are from the middles of the sides of the mesh's facets, at most (mm).
    pub also_bands_off: f64,
}

/// `triangles` over `positions` rebuilt as a solid on fitted primitives within `tolerance` (mm).
///
/// # Errors
/// A malformed, too large, open or several-body mesh (the fitter's words), a solid the kernel does
/// not build, or one whose volume is not the mesh's ([`holds_the_meshs_volume`]).
pub(crate) fn reconstruct(positions: &[Vec3], triangles: &[[u32; 3]], tolerance: f64) -> Result<Reconstructed, KernelError> {
    if triangles.len() > MAX_TRIANGLES {
        return Err(KernelError::Invalid(format!("the mesh has {} triangles, more than {MAX_TRIANGLES}", triangles.len())));
    }
    let points: Vec<[f64; 3]> = positions.iter().map(|p| [p.x, p.y, p.z]).collect();
    // The kernel's watch is this thread's; the fitter asks it from the pool's threads too.
    let watching = solidcraft_kernel::watch::current();
    let cancelled = || watching.as_ref().is_some_and(|w| w.cancelled());
    let progress = |stage: Stage, done: usize, total: usize| {
        if let Some(w) = &watching {
            w.progress("reconstructing", overall(stage, done, total), OVERALL);
        }
    };
    let watch = Watch::new(&cancelled, &progress);
    let refused = |e: Error| match e {
        Error::Cancelled => KernelError::Failed("mesh fitting cancelled".into()),
        Error::Refused(why) => KernelError::Invalid(why),
    };
    let mut fitted = solidcraft_kernel::guard("mesh fitting", || reconstruct_watched(&points, triangles, tolerance, &watch).map_err(refused))?;
    // The kernel's check refuses some solids of the right shape: a round read by the rows of facets
    // beside it, or a wall read as a cone. The mesh is then built without such a reading, as it was
    // before there was one, so that what converted still does. The bar has run its course.
    let quiet = |_: Stage, _: usize, _: usize| {};
    let again = Watch::new(&cancelled, &quiet);
    let mut refusal = None;
    loop {
        // the first choice is the likeliest, so what is said of it is what the user reads
        let why = match built(&fitted) {
            Err(why) if !cancelled() => refusal.take().unwrap_or(why),
            made => return made,
        };
        fitted = match solidcraft_kernel::guard("mesh fitting", || fitted.or_else(&again).map_err(refused)) {
            Ok(Some(other)) => other,
            Err(e) if cancelled() => return Err(e),
            Ok(None) | Err(_) => return Err(why),
        };
        refusal = Some(why);
    }
}

/// The solid Convert Mesh's Reconstruct makes of a mesh within `tolerance` (mm), for reading its
/// surfaces: nothing is added to a design.
///
/// # Errors
/// As for the conversion.
pub fn reconstruct_mesh(positions: &[Vec3], triangles: &[[u32; 3]], tolerance: f64) -> Result<Body, KernelError> {
    reconstruct(positions, triangles, tolerance).map(|r| r.body)
}

/// The fitter's solid as a body, with what was read of the mesh.
fn built(fitted: &Reconstruction) -> Result<Reconstructed, KernelError> {
    let body = solidcraft_kernel::solid_from_faces(&solid(&fitted.brep))?;
    // A solid that cannot be measured is kept, as it was before its volume was compared.
    if let Ok(measured) = solidcraft_kernel::measure(&body) {
        holds_the_meshs_volume(measured.volume, fitted.brep.mesh_volume, fitted.brep.volume_gap)?;
    }
    Ok(Reconstructed {
        body,
        surface_faces: fitted.brep.surface_faces(),
        facet_faces: fitted.brep.facet_faces(),
        tolerance: fitted.tolerance,
        also_round: fitted.also_round,
        also_bands: fitted.also_bands,
        also_bands_off: fitted.also_bands_off,
    })
}

/// Refuses a solid whose `volume` differs from its `mesh`'s by more than `gap`, the most that can lie
/// between the facets and the surfaces fitted to them (all mm³): one of its faces is then not
/// where the facets it replaces are, such as the other side of its ball.
fn holds_the_meshs_volume(volume: f64, mesh: f64, gap: f64) -> Result<(), KernelError> {
    // The rounding of the two volumes themselves, where a mesh of planes leaves next to no gap.
    let off = (volume - mesh).abs();
    if off <= gap + 1e-9 * mesh.abs() || !(off.is_finite() && gap.is_finite()) {
        return Ok(());
    }
    Err(KernelError::Invalid(format!(
        "the reconstructed solid is not the mesh's shape: its volume is {volume:.2} mm³, the mesh's {mesh:.2} mm³, and its surfaces can account for {gap:.2} mm³ between them: convert the mesh with the Standard method instead"
    )))
}

/// The steps of the one progress bar Reconstruct shows: the fitter's stages one after another, so
/// the bar only moves forward instead of filling again for each stage.
const OVERALL: usize = 1000;

/// How far through the whole fit `done` of `total` of `stage` is, of [`OVERALL`]. Each stage has a
/// share of the bar about the time it takes on large meshes (painting, or fitting when one large
/// face holds most of the mesh, takes the longest; building the least).
fn overall(stage: Stage, done: usize, total: usize) -> usize {
    let (start, share) = match stage {
        Stage::Painting => (0, 300),
        Stage::Fitting => (300, 350),
        Stage::Joining => (650, 300),
        Stage::Building => (950, 50),
    };
    // a stage with nothing to count is done
    let within = (share * done.min(total)).checked_div(total).unwrap_or(share);
    start + within
}

fn frame(f: &Frame) -> faces::Frame {
    faces::Frame { origin: f.origin, axis: f.axis, ref_dir: f.ref_dir }
}

/// The fitter's one body as the kernel's faces.
fn solid(b: &Brep) -> faces::Solid {
    let edges = b
        .edges
        .iter()
        .map(|e| faces::Edge {
            start: e.start,
            end: e.end,
            curve: match &e.curve {
                EdgeCurve::Line { origin, dir, length } => faces::Curve::Line { origin: *origin, dir: *dir, length: *length },
                EdgeCurve::Circle { frame: f, radius } => faces::Curve::Circle { frame: frame(f), radius: *radius },
                EdgeCurve::BSpline { degree, control, knots } => {
                    faces::Curve::BSpline { degree: *degree, control: control.clone(), knots: knots.clone() }
                }
            },
        })
        .collect();
    let faces = b
        .faces
        .iter()
        .map(|f| faces::Face {
            surface: match &f.surface {
                FaceSurface::Plane { frame: fr } => faces::Surface::Plane { frame: frame(fr) },
                FaceSurface::Cylinder { frame: fr, radius } => faces::Surface::Cylinder { frame: frame(fr), radius: *radius },
                FaceSurface::Cone { frame: fr, radius, half_angle } => {
                    faces::Surface::Cone { frame: frame(fr), radius: *radius, half_angle: *half_angle }
                }
                FaceSurface::Sphere { frame: fr, radius } => faces::Surface::Sphere { frame: frame(fr), radius: *radius },
                FaceSurface::Torus { frame: fr, major, minor } => faces::Surface::Torus { frame: frame(fr), major: *major, minor: *minor },
            },
            same_sense: f.same_sense,
            loops: f.loops.clone(),
        })
        .collect();
    faces::Solid { tolerance: b.tolerance, vertices: b.vertices.clone(), edges, faces }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two balls of radius 8 and 7 joined 8.5 apart are 3159.47 mm³ and share 421.95 mm³. Their
    /// surface is about 1100 mm², so facets within 0.05 mm of it account for some 55 mm³: the part
    /// they share is refused, and the balls are not.
    #[test]
    fn a_solid_that_is_not_the_meshs_volume_is_refused_with_both() {
        assert!(holds_the_meshs_volume(3159.47, 3140.0, 55.0).is_ok());
        let refused = holds_the_meshs_volume(421.95, 3140.0, 55.0).unwrap_err().to_string();
        assert!(refused.contains("421.95") && refused.contains("3140.00") && refused.contains("Standard method"), "{refused}");
    }

    /// The bar only moves forward through the stages, whatever their counts, and ends full.
    #[test]
    fn the_one_bar_runs_through_the_stages_in_order() {
        let reports = [
            (Stage::Painting, 0, 31210),
            (Stage::Painting, 31210, 31210),
            (Stage::Fitting, 1, 116),
            (Stage::Fitting, 116, 116),
            (Stage::Joining, 6, 21),
            (Stage::Joining, 21, 21),
            (Stage::Building, 0, 0),
            (Stage::Building, 4, 4),
        ];
        let bar: Vec<usize> = reports.iter().map(|&(stage, done, total)| overall(stage, done, total)).collect();
        assert!(bar.windows(2).all(|w| w[0] <= w[1]), "{bar:?}");
        assert_eq!(bar.first(), Some(&0));
        assert_eq!(bar.last(), Some(&OVERALL));
        assert_eq!(overall(Stage::Fitting, 500, 116), overall(Stage::Joining, 0, 21), "a count past its total stays in its stage");
    }
}
