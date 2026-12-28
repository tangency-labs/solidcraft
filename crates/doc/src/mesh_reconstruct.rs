//! Convert Mesh's Reconstruct method: the mesh fitted by `solidcraft-feature-mesh-fit`'s
//! [`untessellator`](solidcraft_feature_mesh_fit::untessellator) (painted into faces on planes,
//! cylinders, cones, spheres and tori, with the edges and vertices where they meet), and the solid
//! built from those faces by the kernel. Watched work (OK computing beside the window) sees its
//! progress as one bar through the fitter's stages and stops on Cancel at the fitter's next check.
//!
//! The solid must have the mesh's shape (#36372): once built, it is measured against the mesh both ways
//! ([`mesh_shape::stray`]). One that has left it is built only if no other reading of the mesh keeps to it,
//! and then says how far off it is and where: a right round of a coarse mesh can stand as far off its facets.

use cad_geom::mesh_shape::{self, Pieces as _, Stray};
use solidcraft_feature_mesh_fit::untessellator::brep::{Brep, EdgeCurve, FaceSurface, Frame};
use solidcraft_feature_mesh_fit::untessellator::watch::{Error, Stage, Watch};
use solidcraft_feature_mesh_fit::untessellator::{Reconstruction, reconstruct_watched};
use solidcraft_geom::Mesh;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::api::faces;
use solidcraft_kernel::{Body, KernelError, MAX_TRIANGLES, MeshTolerance};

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
    /// What to say of a solid that is off the mesh, or that could not be compared with it.
    pub off_the_mesh: Option<String>,
}

/// `triangles` over `positions` rebuilt as a solid on fitted primitives within `tolerance` (mm): the first
/// reading of the mesh whose solid keeps to it, else the first the kernel builds, with
/// [`Reconstructed::off_the_mesh`].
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
    // The checks refuse some readings, and the kernel's some solids of the right shape: a round read by
    // the rows of facets beside it, or a wall read as a cone. The mesh is then built without such a reading, as it was
    // before there was one, so that what converted still does. The bar has run its course.
    let quiet = |_: Stage, _: usize, _: usize| {};
    let again = Watch::new(&cancelled, &quiet);
    let source = Mesh { positions: positions.to_vec(), triangles: triangles.to_vec(), ..Mesh::default() };
    let (mut off, mut refusal) = (None, None);
    loop {
        // the first choice is the likeliest, so what is built or said of it is what the user gets
        match built(&fitted, &source) {
            Ok(made) if made.off_the_mesh.is_none() => return Ok(made),
            Ok(made) => off = off.or(Some(made)),
            Err(why) if cancelled() => return Err(why),
            Err(why) => refusal = refusal.or(Some(why)),
        }
        fitted = match solidcraft_kernel::guard("mesh fitting", || fitted.or_else(&again).map_err(refused)) {
            Ok(Some(other)) => other,
            Err(e) if cancelled() => return Err(e),
            Ok(None) | Err(_) => {
                let why = refusal.unwrap_or_else(|| KernelError::Failed("the mesh could not be reconstructed".into()));
                return off.ok_or(why);
            }
        };
    }
}

/// The fitter's solid as a body, with what was read of the mesh `source`.
fn built(fitted: &Reconstruction, source: &Mesh) -> Result<Reconstructed, KernelError> {
    let body = solidcraft_kernel::solid_from_faces(&solid(&fitted.brep))?;
    // A solid that cannot be measured is kept, as it was before its volume was compared.
    if let Ok(measured) = solidcraft_kernel::measure(&body) {
        holds_the_meshs_volume(measured.volume, fitted.brep.mesh_volume, fitted.brep.volume_gap)?;
    }
    let off_the_mesh = match stray(&body, source, fitted.tolerance) {
        Ok(None) => None,
        Ok(Some(Stray { distance, at })) => Some(format!(
            "the solid is {distance:.3} mm off the mesh near ({:.3}, {:.3}, {:.3}), past the {} mm tolerance: compare its shape there, or use the Standard method, which keeps to the mesh",
            at.x, at.y, at.z, fitted.tolerance
        )),
        Err(stopped) if OnThreads.stopped() => return Err(stopped),
        Err(_) => {
            Some("part of the solid could not be compared with the mesh: check its shape, or use the Standard method, which keeps to the mesh".into())
        }
    };
    Ok(Reconstructed {
        body,
        surface_faces: fitted.brep.surface_faces(),
        facet_faces: fitted.brep.facet_faces(),
        tolerance: fitted.tolerance,
        also_round: fitted.also_round,
        also_bands: fitted.also_bands,
        also_bands_off: fitted.also_bands_off,
        off_the_mesh,
    })
}

/// Where `body` is off the mesh `source` it was fitted to, or the mesh off it, by more than `tolerance`, a quarter of it
/// for the body's own chord mesh, and what a round stands off the facets that are chords of it
/// ([`mesh_shape::stray`]).
///
/// # Errors
/// The body or one of its faces ([`without_triangles`]) does not mesh, or the work was cancelled.
fn stray(body: &Body, source: &Mesh, tolerance: f64) -> Result<Option<Stray>, KernelError> {
    let made = body.mesh(&MeshTolerance::chord(tolerance * mesh_shape::CHORD))?;
    let missing = without_triangles(&made, body.face_count());
    if missing > 0 {
        return Err(KernelError::Failed(format!("{missing} of the solid's faces have no mesh to compare")));
    }
    mesh_shape::stray(source, &made, tolerance, &OnThreads).map_err(|_| KernelError::Failed("measuring the reconstructed solid cancelled".into()))
}

/// How many of a body's `faces` have no triangle in its mesh `made`. [`Body::mesh`] leaves out a face it cannot mesh
/// and gives the others, and what is left out is compared with nothing: a small face that is off, or that lies close
/// beside another, would pass unseen (#36372 review).
fn without_triangles(made: &Mesh, faces: usize) -> usize {
    let mut meshed = vec![false; faces];
    for &face in &made.tri_face {
        if let Some(seen) = usize::try_from(face).ok().and_then(|f| meshed.get_mut(f)) {
            *seen = true;
        }
    }
    meshed.iter().filter(|seen| !**seen).count()
}

/// The kernel's pool for the measurement, which stops on Cancel: before its next piece, and within a long one.
struct OnThreads;

impl mesh_shape::Pieces for OnThreads {
    fn map<R: Send>(&self, count: usize, piece: impl Fn(usize) -> R + Sync) -> Option<Vec<R>> {
        let all: Vec<usize> = (0..count).collect();
        let parts = solidcraft_kernel::map_on_threads(&all, 16, |&i| (!self.stopped()).then(|| piece(i)));
        parts.into_iter().map(Option::flatten).collect()
    }

    /// The pool's threads run under the watch of the one that started them.
    fn stopped(&self) -> bool {
        solidcraft_kernel::watch::current().is_some_and(|w| w.cancelled())
    }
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
    use cad_geom::det::DetMath;
    use solidcraft_kernel::{BoolOp, boolean, box_solid, cylinder};

    /// A round pin of `n` flat sides as a mesh, its axis along z.
    fn pin(radius: f64, height: f64, n: u32) -> Mesh {
        let mut mesh = Mesh::default();
        for z in [0.0, height] {
            mesh.positions.extend((0..n).map(|i| {
                let a = std::f64::consts::TAU * f64::from(i) / f64::from(n);
                Vec3::new(radius * a.det_cos(), radius * a.det_sin(), z)
            }));
        }
        mesh.positions.extend([Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, height)]);
        for i in 0..n {
            let j = (i + 1) % n;
            mesh.triangles.extend([[i, j, n + j], [i, n + j, n + i], [2 * n, j, i], [2 * n + 1, n + i, n + j]]);
        }
        mesh
    }

    /// (#36372 review) A face the kernel could not mesh is counted, whichever it is, since nothing of it is compared: a
    /// block's six faces are all there, and without the triangles of its first, its last or both, one or two are missing.
    #[test]
    fn a_face_without_triangles_is_not_taken_as_compared() {
        let block = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(30.0, 20.0, 10.0)).unwrap();
        let whole = block.mesh(&MeshTolerance::chord(0.01)).unwrap();
        assert_eq!((block.face_count(), without_triangles(&whole, 6)), (6, 0));
        for gone in [vec![0], vec![5], vec![0, 5]] {
            let mut part = whole.clone();
            let kept = whole.triangles.iter().zip(&whole.tri_face).filter(|(_, f)| !gone.contains(*f));
            (part.triangles, part.tri_face) = kept.map(|(t, f)| (*t, *f)).unzip();
            assert_eq!(without_triangles(&part, 6), gone.len(), "without {gone:?}");
        }
    }

    /// (#36372) A solid is measured against its mesh from both sides, so what it lost and what it gained are both
    /// found, with how far it is off: a block 0.05 mm too tall, one without the mesh's bore, and one with a bore the mesh
    /// has not. The same block is not off, nor is one within the tolerance.
    #[test]
    fn a_solid_that_left_its_mesh_is_found_from_either_side() {
        let v = Vec3::new;
        let block = |top: f64| box_solid(v(0.0, 0.0, 0.0), v(30.0, 20.0, top)).unwrap();
        let bore = |b: &Body| boolean(b, &cylinder(v(15.0, 10.0, -1.0), v(0.0, 0.0, 1.0), 4.0, 12.0).unwrap(), BoolOp::Cut).unwrap().unwrap();
        let mesh = |b: &Body| b.mesh(&MeshTolerance::chord(0.01)).unwrap();
        let (plain, bored) = (block(10.0), bore(&block(10.0)));
        assert!(stray(&plain, &mesh(&plain), 0.01).unwrap().is_none());
        assert!(stray(&bored, &mesh(&bored), 0.01).unwrap().is_none());
        assert!(stray(&block(10.009), &mesh(&plain), 0.01).unwrap().is_none(), "within the tolerance");
        let taller = stray(&block(10.05), &mesh(&plain), 0.01).unwrap().unwrap();
        assert!((taller.distance - 0.05).abs() < 1e-9 && taller.at.z > 9.9, "{} at {:?}", taller.distance, taller.at);
        // in the bore's middle the block's surface is as far as the bore's nearer end, 3 mm or more from some facet
        for (what, body, source) in [("the mesh's bore lost", &plain, &bored), ("a bore the mesh has not", &bored, &plain)] {
            let far = stray(body, &mesh(source), 0.01).unwrap().unwrap_or_else(|| panic!("{what} was not found"));
            assert!(far.distance > 3.0, "{what}: {} at {:?}", far.distance, far.at);
        }
    }

    /// (#36372) A coarse mesh's facets are chords of the curved face they came from: a pin of 8 or 12 sides rebuilt round
    /// stands up to 0.76 mm off them by design and is the mesh's shape, its flat ends with it. A pin 2 mm larger
    /// is not: it is off by more than the facets' own bends can say. Nor is one 0.05 mm longer: that allowance is for the
    /// round beside its facets, not past where they end. The longer pin's rim is `s` out from the facet's end, `s` the
    /// height of the arc over its chord, and 0.05 mm above it, so its farthest point is `hypot(s, 0.05)` from the mesh. The
    /// points taken on the rim are 0.0447 rad apart at most with the middles of their chords between them, for a chord error
    /// of 0.0025 mm, so the nearest one to the arc's middle loses no more than 0.0032 mm of that.
    #[test]
    fn a_coarse_meshs_own_chords_are_not_a_change_of_shape() {
        let up = Vec3::new(0.0, 0.0, 1.0);
        for sides in [8, 12] {
            let source = pin(10.0, 20.0, sides);
            let round = |radius: f64, height: f64| cylinder(Vec3::new(0.0, 0.0, 0.0), up, radius, height).unwrap();
            assert!(stray(&round(10.0, 20.0), &source, 0.01).unwrap().is_none(), "{sides} sides");
            let sagitta = 10.0 * (1.0 - (std::f64::consts::PI / f64::from(sides)).det_cos());
            let larger = stray(&round(12.0, 20.0), &source, 0.01).unwrap().unwrap();
            assert!((larger.distance - 2.0 - sagitta).abs() < 1e-2, "{sides} sides: {} against {}", larger.distance, 2.0 + sagitta);
            let longer = stray(&round(10.0, 20.05), &source, 0.01).unwrap().unwrap();
            let rim = (sagitta * sagitta + 0.05 * 0.05).sqrt();
            assert!((longer.at.z - 20.05).abs() < 1e-9, "{sides} sides: {:?}", longer.at);
            assert!(longer.distance <= rim + 1e-9 && longer.distance >= rim - 0.0032, "{sides} sides: {} against {rim}", longer.distance);
        }
    }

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
