//! Convert Mesh's Reconstruct method: each separate part of the mesh fitted by `solidcraft-feature-mesh-fit`'s
//! [`untessellator`](solidcraft_feature_mesh_fit::untessellator) (painted into faces on planes,
//! cylinders, cones, spheres and tori, with the edges and vertices where they meet), and its solid
//! built from those faces by the kernel. The fitter takes one closed surface at a time, so a part
//! with hollows is fitted surface by surface. Watched work (OK computing beside the window) sees its
//! progress as one bar through the fitter's stages and stops on Cancel at the fitter's next check.

use std::borrow::Cow;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use solidcraft_feature_mesh_fit::untessellator::brep::{Brep, EdgeCurve, FaceSurface, Frame};
use solidcraft_feature_mesh_fit::untessellator::watch::{Error, Stage, Watch};
use solidcraft_feature_mesh_fit::untessellator::{Reconstruction, reconstruct_watched};
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::api::faces;
use solidcraft_kernel::mesh_fit::{MeshFitError, separate_mesh_parts};
use solidcraft_kernel::{Body, KernelError, MAX_TRIANGLES};

/// What Reconstruct made of one separate part of a mesh.
pub(crate) struct Reconstructed<'a> {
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
    /// The part's own corners and facets, which its faces are named after: the mesh's as they are
    /// when it is one part.
    pub positions: Cow<'a, [Vec3]>,
    pub triangles: Cow<'a, [[u32; 3]]>,
}

/// Each separate part of `triangles` over `positions` rebuilt as a solid on fitted primitives
/// within `tolerance` (mm), in the order of their first facets; the hollows inside a part are its
/// solid's.
///
/// # Errors
/// A malformed, too large or open mesh (the fitter's words), a hollow that lies in no part, a solid
/// the kernel does not build, or one whose volume is not its part's ([`holds_the_meshs_volume`]). In a
/// mesh of several parts the refusal names the part, the first of them that is refused: none is left out.
pub(crate) fn reconstruct<'a>(positions: &'a [Vec3], triangles: &'a [[u32; 3]], tolerance: f64) -> Result<Vec<Reconstructed<'a>>, KernelError> {
    if triangles.len() > MAX_TRIANGLES {
        return Err(KernelError::Invalid(format!("the mesh has {} triangles, more than {MAX_TRIANGLES}", triangles.len())));
    }
    let parts = separate_mesh_parts(positions, triangles).map_err(|e| match e {
        MeshFitError::Cancelled(_) => cancelled(),
        MeshFitError::Failed(why) => KernelError::Invalid(why.into_owned()),
    })?;
    // The first part refused so far: the parts after it stop, those before it go on, so the refusal
    // reported is the same one on every run.
    let refused = AtomicUsize::new(usize::MAX);
    // Of the facets that are fitted: a collapsed one is in no part, and the bar would stop short.
    let fitted: usize = parts.iter().flat_map(|part| &part.shells).map(Vec::len).sum();
    let bar = Bar::new(if parts.is_empty() { triangles.len() } else { fitted });
    if parts.is_empty() {
        let made = rebuild(positions, &[triangles], tolerance, &bar, &|| false)?;
        return Ok(vec![made.of(Cow::Borrowed(positions), Cow::Borrowed(triangles))]);
    }
    let count = parts.len();
    let parts: Vec<_> = parts.into_iter().enumerate().collect();
    let made = solidcraft_kernel::map_on_threads(&parts, PARTS_AT_ONCE, |(k, part)| {
        let stop = || refused.load(Ordering::Relaxed) < *k;
        let shells: Vec<&[[u32; 3]]> = part.shells.iter().map(Vec::as_slice).collect();
        rebuild(&part.positions, &shells, tolerance, &bar, &stop).inspect_err(|_| {
            refused.fetch_min(*k, Ordering::Relaxed);
        })
    });
    let mut out = Vec::with_capacity(count);
    for ((k, part), made) in parts.into_iter().zip(made) {
        let made = made
            .unwrap_or_else(|| Err(KernelError::Internal("mesh fitting worker failed".into())))
            .map_err(|e| if solidcraft_kernel::watch::cancelled() { e } else { of_part(e, k, count, &part.positions) })?;
        out.push(made.of(Cow::Owned(part.positions), Cow::Owned(part.shells.concat())));
    }
    Ok(out)
}

/// The most parts rebuilt side by side. The fitter's own stages use the threads they need too.
const PARTS_AT_ONCE: usize = 16;

/// A part's solid, before the corners and facets it was made from are kept with it.
struct Rebuilt {
    body: Body,
    surface_faces: usize,
    facet_faces: usize,
    tolerance: f64,
    also_round: usize,
    also_bands: usize,
    also_bands_off: f64,
}

impl Rebuilt {
    fn of<'a>(self, positions: Cow<'a, [Vec3]>, triangles: Cow<'a, [[u32; 3]]>) -> Reconstructed<'a> {
        let Rebuilt { body, surface_faces, facet_faces, tolerance, also_round, also_bands, also_bands_off } = self;
        Reconstructed { body, surface_faces, facet_faces, tolerance, also_round, also_bands, also_bands_off, positions, triangles }
    }
}

/// The solid of one part: its outside, the first of `shells`, and the hollows in it, each shell
/// fitted on its own. It ends as cancelled where `stop` says so.
///
/// The kernel's check refuses some solids of the right shape: a round read by the rows of facets
/// beside it, or a wall read as a cone. The part is then built without such a reading, as it was
/// before there was one, so that what converted still does.
fn rebuild(positions: &[Vec3], shells: &[&[[u32; 3]]], tolerance: f64, bar: &Bar, stop: &(dyn Fn() -> bool + Sync)) -> Result<Rebuilt, KernelError> {
    let points: Vec<[f64; 3]> = positions.iter().map(|p| [p.x, p.y, p.z]).collect();
    let cancelled_now = || stop() || bar.cancelled();
    let mut fitted = Vec::with_capacity(shells.len());
    for &shell in shells {
        let step = AtomicUsize::new(0);
        let progress = |stage: Stage, done: usize, total: usize| {
            let now = overall(stage, done, total);
            let before = step.fetch_max(now, Ordering::Relaxed);
            bar.forward(shell.len(), now.saturating_sub(before));
        };
        let watch = Watch::new(&cancelled_now, &progress);
        fitted.push(solidcraft_kernel::guard("mesh fitting", || reconstruct_watched(&points, shell, tolerance, &watch).map_err(refused))?);
    }
    // The kernel does not ask `stop`: a part after a refused one is not built for nothing.
    if stop() {
        return Err(cancelled());
    }
    // The first choice is the likeliest, so what is said of it is what the user reads.
    let why = match built(&fitted) {
        Err(why) if !cancelled_now() => why,
        made => return made,
    };
    // The bar has run its course.
    let quiet = |_: Stage, _: usize, _: usize| {};
    let again = Watch::new(&cancelled_now, &quiet);
    // A part of one surface is its solid: the first other reading of it that is built is the part's.
    if fitted.len() == 1 {
        let other = fitted.pop().map(|first| next_built(first, &again, &cancelled_now)).transpose()?.flatten();
        return other.map(|(_, made)| made).ok_or(why);
    }
    // Of a part with hollows, each surface is built as a solid of its own: that names the ones whose
    // reading the check refuses, and only those are read another way.
    let mut changed = false;
    let mut settled = Vec::with_capacity(fitted.len());
    for first in fitted {
        if built(std::slice::from_ref(&first)).is_ok() {
            settled.push(first);
            continue;
        }
        let Some((other, _)) = next_built(first, &again, &cancelled_now)? else { return Err(why) };
        settled.push(other);
        changed = true;
    }
    if !changed {
        return Err(why);
    }
    built(&settled).map_err(|_| if cancelled_now() { cancelled() } else { why })
}

/// The first reading of a surface after `first` that the kernel builds as a solid of its own, and that
/// solid; none when it builds none of them.
///
/// # Errors
/// Only when the work is to stop.
fn next_built(first: Reconstruction, again: &Watch, cancelled_now: &dyn Fn() -> bool) -> Result<Option<(Reconstruction, Rebuilt)>, KernelError> {
    let mut last = first;
    loop {
        let next = solidcraft_kernel::guard("mesh fitting", || last.or_else(again).map_err(refused));
        if cancelled_now() {
            return Err(cancelled());
        }
        let Ok(Some(other)) = next else { return Ok(None) };
        if let Ok(made) = built(std::slice::from_ref(&other)) {
            return Ok(Some((other, made)));
        }
        last = other;
    }
}

/// The fitter's surfaces of one part as a body, with what was read of the mesh: its outside, the first
/// of `fitted`, and the hollows in it.
fn built(fitted: &[Reconstruction]) -> Result<Rebuilt, KernelError> {
    let mut solids = fitted.iter().map(|f| solid(&f.brep));
    let mut outside = solids.next().ok_or_else(|| KernelError::Internal("a part of the mesh has no shell".into()))?;
    outside.voids = solids.collect();
    let body = solidcraft_kernel::solid_from_faces(&outside)?;
    // A solid that cannot be measured is kept, as it was before its volume was compared.
    if let Ok(measured) = solidcraft_kernel::measure(&body) {
        let [mesh, gap] = enclosed(fitted.iter().map(|f| [f.brep.mesh_volume, f.brep.volume_gap]));
        holds_the_meshs_volume(measured.volume, mesh, gap)?;
    }
    Ok(Rebuilt {
        body,
        surface_faces: fitted.iter().map(|f| f.brep.surface_faces()).sum(),
        facet_faces: fitted.iter().map(|f| f.brep.facet_faces()).sum(),
        tolerance: fitted.iter().map(|f| f.tolerance).fold(0.0, f64::max),
        also_round: fitted.iter().map(|f| f.also_round).sum(),
        also_bands: fitted.iter().map(|f| f.also_bands).sum(),
        also_bands_off: fitted.iter().map(|f| f.also_bands_off).fold(0.0, f64::max),
    })
}

fn refused(e: Error) -> KernelError {
    match e {
        Error::Cancelled => cancelled(),
        Error::Refused(why) => KernelError::Invalid(why),
    }
}

fn cancelled() -> KernelError {
    KernelError::Failed("mesh fitting cancelled".into())
}

/// A refusal of part `k` of `count`, saying which one it is and where: the middle of its corners' box.
fn of_part(e: KernelError, k: usize, count: usize, positions: &[Vec3]) -> KernelError {
    let at = cad_geom::placement3::middle(positions).unwrap_or(Vec3::ZERO);
    let named = |why: String| format!("part {} of {count}, around ({:.1}, {:.1}, {:.1}) mm: {why}", k + 1, at.x, at.y, at.z);
    match e {
        KernelError::Invalid(why) => KernelError::Invalid(named(why)),
        KernelError::Failed(why) => KernelError::Failed(named(why)),
        KernelError::Internal(why) => KernelError::Internal(named(why)),
        other => other,
    }
}

/// The one progress bar of every shell fitted, side by side or in turn: each moves it by its share
/// of the mesh's facets, and it never moves back.
struct Bar {
    /// The kernel's watch is this thread's; the fitter asks it from the pool's threads too.
    watching: Option<std::sync::Arc<dyn solidcraft_kernel::watch::Watch>>,
    facets: u64,
    /// The steps made so far, each counted once for every facet of its shell.
    made: Mutex<u64>,
}

impl Bar {
    fn new(facets: usize) -> Bar {
        Bar { watching: solidcraft_kernel::watch::current(), facets: facets as u64, made: Mutex::new(0) }
    }

    fn cancelled(&self) -> bool {
        self.watching.as_ref().is_some_and(|w| w.cancelled())
    }

    /// A shell of `facets` facets made `steps` more of its own [`OVERALL`] steps.
    fn forward(&self, facets: usize, steps: usize) {
        let Some(w) = &self.watching else { return };
        // Told under the lock, so the bar hears the steps in the order they were made.
        let mut made = self.made.lock().unwrap_or_else(PoisonError::into_inner);
        *made += facets as u64 * steps as u64;
        let done = made.checked_div(self.facets).unwrap_or(0);
        w.progress("reconstructing", usize::try_from(done).unwrap_or(OVERALL).min(OVERALL), OVERALL);
    }
}

/// What the shells of one part enclose, given each one's volume and how much of it its surfaces can
/// account for: the outside, the first of them, less the hollows in it, whose allowances add up (mm³).
fn enclosed(shells: impl Iterator<Item = [f64; 2]>) -> [f64; 2] {
    shells.enumerate().fold([0.0; 2], |[volume, gap], (k, [v, g])| [if k == 0 { v } else { volume - v }, gap + g])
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

/// The fitter's one body as the kernel's faces, normals out of it: a hollow comes out as the solid
/// that fills it, since the fitter turns every mesh outward.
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
    faces::Solid { tolerance: b.tolerance, vertices: b.vertices.clone(), edges, faces, voids: Vec::new() }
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

    /// A part of 1000 mm³ with hollows of 100 and 50 mm³ encloses 850, and what the surfaces of its
    /// three shells can account for adds up to 6.5. The solid with a hollow left out, or filled the
    /// wrong way round, is therefore refused.
    #[test]
    fn a_part_with_hollows_is_held_to_what_is_left_of_its_volume() {
        let [mesh, gap] = enclosed([[1000.0, 5.0], [100.0, 1.0], [50.0, 0.5]].into_iter());
        assert!((mesh - 850.0).abs() < 1e-9 && (gap - 6.5).abs() < 1e-9, "{mesh} {gap}");
        assert!(holds_the_meshs_volume(856.0, mesh, gap).is_ok());
        for wrong in [1000.0, 950.0, 1150.0] {
            assert!(holds_the_meshs_volume(wrong, mesh, gap).is_err(), "{wrong}");
        }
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

    /// The parts fitted side by side move the same bar, each by its share of the facets: a part of
    /// three facets counts three times one of a single facet, and it is full once both are done.
    #[test]
    fn parts_side_by_side_share_the_bar_by_their_facets() {
        #[derive(Default)]
        struct Told(Mutex<Vec<usize>>);
        impl solidcraft_kernel::watch::Watch for Told {
            fn cancelled(&self) -> bool {
                false
            }
            fn progress(&self, _: &'static str, done: usize, total: usize) {
                assert_eq!(total, OVERALL);
                self.0.lock().unwrap().push(done);
            }
        }
        let told = std::sync::Arc::new(Told::default());
        solidcraft_kernel::watch::watching(told.clone(), || {
            let bar = Bar::new(4);
            bar.forward(3, 400);
            bar.forward(1, 1000);
            bar.forward(3, 600);
        });
        assert_eq!(*told.0.lock().unwrap(), [300, 550, 1000]);
    }

    /// A refused part is named by its place in the file and where it stands.
    #[test]
    fn a_refused_part_is_named_with_its_place() {
        let corners = [Vec3::new(1.0, 2.0, 3.0), Vec3::new(3.0, 2.0, 7.0)];
        let refused = of_part(KernelError::Invalid("why".into()), 1, 5, &corners).to_string();
        assert!(refused.contains("part 2 of 5, around (2.0, 2.0, 5.0) mm: why"), "{refused}");
    }
}
