//! Convert Mesh's Reconstruct method: the mesh fitted by `solidcraft-feature-mesh-fit`'s
//! [`untessellator`](solidcraft_feature_mesh_fit::untessellator) (painted into faces on planes,
//! cylinders, cones, spheres and tori, with the edges and vertices where they meet), and the solid
//! built from those faces by the kernel. Watched work (OK computing beside the window) sees its
//! progress as one bar through the fitter's stages and stops on Cancel at the fitter's next check.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

use solidcraft_feature_mesh_fit::groups::{Edit, Error, Groups, Grow, Kind, Regrouped, Stage, Wanted, Watch};
use solidcraft_feature_mesh_fit::untessellator::brep::{Brep, EdgeCurve, FaceSurface, Frame};
use solidcraft_geom::Mesh;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::api::faces;
use solidcraft_kernel::{Body, KernelError, MAX_TRIANGLES};

use crate::{MeshGroupAs, MeshGroupEdit, MeshGroups};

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

pub use solidcraft_feature_mesh_fit::groups;

/// One run of Reconstruct: the solid it made, or why it made none, and the triangles behind each
/// of its faces. The solid and the groups are of one fit.
pub struct MeshReading {
    made: Result<Reconstructed, KernelError>,
    fitted: Regrouped,
    mesh: Mesh,
}

impl MeshReading {
    /// The groups of the mesh's triangles, those the solid was built from.
    #[must_use]
    pub fn groups(&self) -> &Groups {
        &self.fitted.groups
    }

    /// The mesh fitted: its corners (mm) and its triangles, those the groups' numbers are of.
    #[must_use]
    pub fn mesh(&self) -> (&[Vec3], &[[u32; 3]]) {
        (&self.mesh.positions, self.mesh.triangle_indices())
    }

    /// The tolerance the surfaces were fitted to (mm), after the fitter's limits.
    #[must_use]
    pub fn tolerance(&self) -> f64 {
        self.fitted.tolerance
    }

    /// How many triangles were left as facets by hand, each a face of its own.
    pub(crate) fn facets_by_hand(&self) -> usize {
        use solidcraft_feature_mesh_fit::groups::State;
        self.groups().groups.iter().filter(|g| g.state == State::Faceted).map(|g| g.members.len()).sum()
    }

    /// Why no solid can be made of these groups.
    #[must_use]
    pub fn refusal(&self) -> Option<String> {
        self.made.as_ref().err().map(ToString::to_string)
    }

    /// The triangles a selection grows over from `seed`, ascending.
    #[must_use]
    pub fn grown(&self, seed: u32, by: Grow) -> Vec<u32> {
        self.fitted.grown(seed, by)
    }

    /// Puts single triangles a `stroke` over the mesh left alone in `chosen`, or out of it, with those
    /// around them.
    pub fn without_strays(&self, chosen: &mut std::collections::BTreeSet<u32>, stroke: &[u32]) {
        self.fitted.without_strays(chosen, stroke);
    }
}

/// The groups Reconstruct finds in a mesh body's triangles, repaired first when `repair` says so as the
/// conversion repairs them, and changed by `edits`. Where the kernel builds no solid of them the groups
/// are given all the same, with why ([`MeshReading::refusal`]).
///
/// # Errors
/// A mesh the repair or the fitter refuses, or a group no surface holds.
pub fn read_mesh(
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    tolerance: f64,
    repair: bool,
    edits: &[MeshGroupEdit],
) -> crate::Result<Arc<MeshReading>> {
    if repair {
        let (positions, triangles) = crate::eval::repaired_mesh(positions, triangles)?;
        return Ok(read(&positions, &triangles, tolerance, edits)?);
    }
    Ok(read(positions, triangles, tolerance, edits)?)
}

/// Most runs kept ([`KEPT`]).
const KEEP: usize = 2;
/// The last runs, newest last, each by the digest of all it was made from. The window shows a mesh's
/// groups before it converts the mesh, and a command lists them after: neither fits the mesh again.
static KEPT: Mutex<VecDeque<(String, Arc<MeshReading>)>> = Mutex::new(VecDeque::new());

/// `triangles` over `positions` rebuilt as a solid on fitted primitives within `tolerance` (mm), its
/// face groups changed by `edits`.
///
/// # Errors
/// A malformed, too large, open or several-body mesh or a group no surface holds (the fitter's words),
/// a solid the kernel does not build, or one whose volume is not the mesh's ([`holds_the_meshs_volume`]).
pub(crate) fn reconstruct(
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    tolerance: f64,
    edits: &[MeshGroupEdit],
) -> Result<Arc<MeshReading>, KernelError> {
    let reading = read(positions, triangles, tolerance, edits)?;
    match &reading.made {
        Ok(_) => Ok(reading),
        Err(why) => Err(why.clone()),
    }
}

impl MeshReading {
    /// What [`reconstruct`] made, which has a solid.
    pub(crate) fn made(&self) -> Result<&Reconstructed, KernelError> {
        self.made.as_ref().map_err(Clone::clone)
    }
}

/// [`reconstruct`], giving the groups also where the kernel builds no solid of them.
///
/// # Errors
/// As [`reconstruct`], but for a refused solid.
pub(crate) fn read(positions: &[Vec3], triangles: &[[u32; 3]], tolerance: f64, edits: &[MeshGroupEdit]) -> Result<Arc<MeshReading>, KernelError> {
    if triangles.len() > MAX_TRIANGLES {
        return Err(KernelError::Invalid(format!("the mesh has {} triangles, more than {MAX_TRIANGLES}", triangles.len())));
    }
    let key = run_digest(positions, triangles, tolerance, edits);
    let find = |kept: &VecDeque<(String, Arc<MeshReading>)>| kept.iter().find(|(k, _)| *k == key).map(|(_, r)| r.clone());
    if let Some(kept) = find(&KEPT.lock().unwrap_or_else(PoisonError::into_inner)) {
        return Ok(kept);
    }
    let reading = Arc::new(fit(positions, triangles, tolerance, edits)?);
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    if find(&kept).is_none() {
        while kept.len() >= KEEP {
            kept.pop_front();
        }
        kept.push_back((key, reading.clone()));
    }
    Ok(reading)
}

/// One run, watched by this thread's watch.
fn fit(positions: &[Vec3], triangles: &[[u32; 3]], tolerance: f64, edits: &[MeshGroupEdit]) -> Result<MeshReading, KernelError> {
    let edits = edits.iter().map(|e| edit(e, triangles.len())).collect::<Result<Vec<Edit>, KernelError>>()?;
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
    let stopped = || KernelError::Failed("mesh fitting cancelled".into());
    let refused = |e: Error| match e {
        Error::Cancelled => stopped(),
        Error::Refused(why) => KernelError::Invalid(why),
    };
    let mut fitted = solidcraft_kernel::guard("mesh fitting", || Regrouped::first(&points, triangles, tolerance, &edits, &watch).map_err(refused))?;
    // The kernel's check refuses some solids of the right shape: a round read by the rows of facets
    // beside it, or a wall read as a cone. The mesh is then built without such a reading, as it was
    // before there was one, so that what converted still does. The bar has run its course.
    let quiet = |_: Stage, _: usize, _: usize| {};
    let again = Watch::new(&cancelled, &quiet);
    let mesh = || Mesh { positions: positions.to_vec(), triangles: triangles.to_vec(), ..Default::default() };
    let reading = |made, fitted| MeshReading { made, fitted, mesh: mesh() };
    // the first choice is the likeliest, so what is said of it is what the user reads
    let mut refusal = None;
    loop {
        let made = built(&fitted);
        if cancelled() && made.is_err() {
            return Err(stopped());
        }
        let why = match made {
            Err(why) => refusal.take().unwrap_or(why),
            made => return Ok(reading(made, fitted)),
        };
        // The groups last tried are the ones shown when no choice is built.
        let mut last = reading(Err(why.clone()), fitted);
        fitted = match solidcraft_kernel::guard("mesh fitting", || last.fitted.next(&again).map_err(refused)) {
            Ok(Some(other)) => other,
            Err(_) if cancelled() => return Err(stopped()),
            Ok(None) | Err(_) => return Ok(last),
        };
        refusal = Some(why);
    }
}

/// `edit`, its runs of triangles read one by one, of a mesh of `count` triangles.
fn edit(edit: &MeshGroupEdit, count: usize) -> Result<Edit, KernelError> {
    let mut triangles = Vec::new();
    for &[first, last] in &edit.runs {
        if first > last || usize::try_from(last).map_or(true, |l| l >= count) {
            return Err(KernelError::Invalid(format!("a group names triangles {first} to {last}, and the mesh has {count}")));
        }
        triangles.extend(first..=last);
        if triangles.len() > count {
            return Err(KernelError::Invalid("a group names a triangle twice".into()));
        }
    }
    let wanted = match edit.wanted {
        MeshGroupAs::Fit => Wanted::Fit,
        MeshGroupAs::Plane => Wanted::On(Kind::Plane),
        MeshGroupAs::Cylinder => Wanted::On(Kind::Cylinder),
        MeshGroupAs::Cone => Wanted::On(Kind::Cone),
        MeshGroupAs::Sphere => Wanted::On(Kind::Sphere),
        MeshGroupAs::Torus => Wanted::On(Kind::Torus),
        MeshGroupAs::Facets => Wanted::Facets,
    };
    Ok(Edit { members: triangles, wanted })
}

/// Digest of all a run is made from.
fn run_digest(positions: &[Vec3], triangles: &[[u32; 3]], tolerance: f64, edits: &[MeshGroupEdit]) -> String {
    let mesh = crate::lineage::mesh_digest(positions, triangles);
    format!("{mesh}{:x}{}", tolerance.to_bits(), groups_digest(edits))
}

/// Digest of face groups made by hand.
pub(crate) fn groups_digest(groups: &[MeshGroupEdit]) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    for group in groups {
        hash.update([group.wanted as u8]);
        hash.update((group.runs.len() as u64).to_le_bytes());
        for end in group.runs.iter().flatten() {
            hash.update(end.to_le_bytes());
        }
    }
    format!("{:x}", hash.finalize())
}

/// `triangles`, ascending, as runs of [first, last].
#[must_use]
pub fn runs(triangles: &[u32]) -> Vec<[u32; 2]> {
    let mut runs: Vec<[u32; 2]> = Vec::new();
    for &t in triangles {
        match runs.last_mut() {
            Some([_, last]) if last.checked_add(1) == Some(t) => *last = t,
            _ => runs.push([t, t]),
        }
    }
    runs
}

/// Digest of a mesh's triangles by their corners' numbers: what a move of the mesh keeps.
#[must_use]
pub fn triangles_digest(triangles: &[[u32; 3]]) -> String {
    crate::lineage::mesh_digest(&[], triangles)
}

/// The area of a mesh (mm²).
#[must_use]
pub fn mesh_area(positions: &[Vec3], triangles: &[[u32; 3]]) -> f64 {
    let corner = |i: u32| usize::try_from(i).ok().and_then(|i| positions.get(i)).copied();
    let corners = triangles.iter().filter_map(|&[a, b, c]| Some([corner(a)?, corner(b)?, corner(c)?]));
    corners.map(|t| cad_geom::retained_triangle::area_and_signed_volume6(t, Vec3::new(0.0, 0.0, 0.0)).0).sum()
}

/// How far the area of a mesh that only moved may be off, over the area: the rounding of the move.
const SAME_AREA: f64 = 1e-6;

/// The edits of `groups`, if the mesh is the one they were made on: the same triangles over the same
/// corners, wherever it stands now.
///
/// # Errors
/// The mesh is another one.
pub fn edits_of<'g>(groups: &'g MeshGroups, positions: &[Vec3], triangles: &[[u32; 3]]) -> Result<&'g [MeshGroupEdit], KernelError> {
    let now = MeshGroups { mesh: triangles_digest(triangles), area: mesh_area(positions, triangles), edits: Vec::new() };
    if groups.is_of(&now) { Ok(&groups.edits) } else { Err(KernelError::Invalid(MESH_CHANGED.into())) }
}

impl MeshGroups {
    /// Whether both are of one mesh, wherever it stands.
    #[must_use]
    pub fn is_of(&self, other: &Self) -> bool {
        self.mesh == other.mesh && (self.area - other.area).abs() <= SAME_AREA * other.area
    }
}

/// Why a conversion with face groups made by hand is refused after its mesh became another one.
pub const MESH_CHANGED: &str = "the mesh changed since its face groups were edited, so its triangle numbers mean others now: edit the conversion and group the triangles again, or reset the groups";

/// The fitter's solid as a body, with what was read of the mesh.
fn built(fitted: &Regrouped) -> Result<Reconstructed, KernelError> {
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
