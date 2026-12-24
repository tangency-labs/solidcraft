//! Convert Mesh's Reconstruct method: the mesh fitted by `solidcraft-feature-mesh-fit`'s
//! [`untessellator`](solidcraft_feature_mesh_fit::untessellator) (painted into faces on planes,
//! cylinders, cones, spheres and tori, with the edges and vertices where they meet), and the solid
//! built from those faces by the kernel. Watched work (OK computing beside the window) sees its
//! progress as one bar through the fitter's stages and stops on Cancel at the fitter's next check.

use solidcraft_feature_mesh_fit::untessellator::brep::{Brep, EdgeCurve, FaceSurface, Frame};
use solidcraft_feature_mesh_fit::untessellator::watch::{Error, Stage, Watch};
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::api::faces;
use solidcraft_kernel::{Body, KernelError, MAX_TRIANGLES, MeshSpec};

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
}

/// `triangles` over `positions` rebuilt as a solid on fitted primitives within `tolerance` (mm).
///
/// # Errors
/// A malformed, too large, open or several-body mesh (the fitter's words), or a solid the kernel
/// does not build.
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
    let fitted = solidcraft_kernel::guard("mesh fitting", || {
        solidcraft_feature_mesh_fit::untessellator::reconstruct_watched(&points, triangles, tolerance, &watch).map_err(refused)
    })?;
    let upright = solid(&fitted.brep);
    let made = |brep: &Brep, faces: &faces::Solid| -> Result<Reconstructed, KernelError> {
        let body = solidcraft_kernel::solid_from_faces(faces)?;
        Ok(Reconstructed { body, surface_faces: brep.surface_faces(), facet_faces: brep.facet_faces(), tolerance: fitted.tolerance })
    };
    let first = made(&fitted.brep, &upright);
    // Turning the balls and joining double corners is a second choice, taken only where it is
    // sound and the first is refused, isn't sound or leaves more faces as facets: a mesh that
    // converts soundly to surfaces alone converts as it always has. The bar has run its course.
    let quiet = |_: Stage, _: usize, _: usize| {};
    let again = Watch::new(&cancelled, &quiet);
    let Ok(turned) = solidcraft_kernel::guard("mesh fitting", || fitted.turned(&again).map_err(refused)) else {
        return first;
    };
    let turned_faces = solid(&turned);
    if turned_faces == upright {
        return first;
    }
    let sound = first.as_ref().is_ok_and(|one| is_sound(&one.body));
    if sound && fitted.brep.facet_faces() == 0 {
        return first;
    }
    match made(&turned, &turned_faces) {
        Ok(second) if is_sound(&second.body) && (!sound || second.facet_faces < fitted.brep.facet_faces()) => Ok(second),
        _ => first,
    }
}

/// Whether `body` has no fault and every face of it meshes for a mesh file at the standard
/// export chord (a fifth of a thousandth of its size).
fn is_sound(body: &Body) -> bool {
    let chord = (body.size() * 2e-4).clamp(1e-3, 1e3);
    body.validity().is_empty() && body.export_mesh(&MeshSpec::chord(chord)).is_ok_and(|(_, stats)| stats.unmeshed.is_empty())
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
