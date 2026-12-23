//! Convert Mesh's Reconstruct method: the mesh fitted by `solidcraft-feature-mesh-fit`'s
//! [`untessellator`](solidcraft_feature_mesh_fit::untessellator) (painted into faces on planes,
//! cylinders, cones, spheres and tori, with the edges and vertices where they meet), and the solid
//! built from those faces by the kernel. Watched work (OK computing beside the window) sees its
//! progress as one bar through the fitter's stages and stops on Cancel at the fitter's next check.
//!
//! The solid must have the mesh's shape (#36372): once built, it is measured against the mesh both ways
//! ([`stray`]), and one that has left it is refused, with how far and where.

use solidcraft_feature_mesh_fit::untessellator::brep::{Brep, EdgeCurve, FaceSurface, Frame};
use solidcraft_feature_mesh_fit::untessellator::watch::{Error, Stage, Watch};
use solidcraft_geom::Mesh;
use solidcraft_geom::compare::TriangleTree;
use solidcraft_geom::prelude::*;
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
}

/// `triangles` over `positions` rebuilt as a solid on fitted primitives within `tolerance` (mm).
///
/// # Errors
/// A malformed, too large, open or several-body mesh (the fitter's words), a solid the kernel does not
/// build, or one that is not the mesh's shape.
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
    let fitted = solidcraft_kernel::guard("mesh fitting", || {
        solidcraft_feature_mesh_fit::untessellator::reconstruct_watched(&points, triangles, tolerance, &watch).map_err(|e| match e {
            Error::Cancelled => KernelError::Failed("mesh fitting cancelled".into()),
            Error::Refused(why) => KernelError::Invalid(why),
        })
    })?;
    let body = solidcraft_kernel::solid_from_faces(&solid(&fitted.brep))?;
    let source = Mesh { positions: positions.to_vec(), triangles: triangles.to_vec(), ..Mesh::default() };
    if let Some(Stray { distance, at }) = stray(&body, &source, fitted.tolerance)? {
        return Err(KernelError::Invalid(format!(
            "the reconstructed solid is {distance:.3} mm off the mesh near ({:.3}, {:.3}, {:.3}), past the {} mm tolerance, so it would not be the same shape: use a smaller tolerance, or convert the mesh with the Standard method instead",
            at.x, at.y, at.z, fitted.tolerance
        )));
    }
    Ok(Reconstructed { body, surface_faces: fitted.brep.surface_faces(), facet_faces: fitted.brep.facet_faces(), tolerance: fitted.tolerance })
}

/// Where a solid leaves its mesh by most: how far (mm), and the point.
struct Stray {
    distance: f64,
    at: Vec3,
}

/// Where `body` is off the mesh `source`, or the mesh off it, by more than `tolerance` and what a curved face
/// stands off the facets it was fitted to ([`chords`]). Both surfaces are taken at the corners and the middles of
/// their triangles, each measured to the nearest point of the other, so a hole filled, a boss lost and a face
/// bulging or left out are all found.
///
/// # Errors
/// The body does not mesh, or the work was cancelled.
fn stray(body: &Body, source: &Mesh, tolerance: f64) -> Result<Option<Stray>, KernelError> {
    let fine = tolerance / 4.0;
    let made = body.mesh(&MeshTolerance::chord(fine))?;
    let (on_mesh, on_solid) = (TriangleTree::new(source), TriangleTree::new(&made));
    let past = |distance: f64, chord: f64, at: Vec3| (distance > tolerance + fine + chord).then_some(Stray { distance, at });
    // the mesh's middles: how far each is off the solid, and whether it is on a curved face there
    let flat = flat_faces(&made);
    let middles = on_threads(source.triangles.len(), |t| {
        let at = middle(source, t)?;
        let (distance, on) = on_solid.nearest(at)?;
        let face = *made.tri_face.get(on as usize)?;
        Some((distance, at, !flat.get(face as usize).copied().unwrap_or(false)))
    })?;
    let chords = chords(source, &middles.iter().map(|m| m.is_some_and(|(_, _, curved)| curved)).collect::<Vec<_>>());
    let mut off: Vec<Stray> =
        middles.iter().zip(&chords.own).filter_map(|(m, &chord)| m.and_then(|(distance, at, _)| past(distance, chord, at))).collect();
    // the mesh's own corners are on the part: only a facet's middle stands off a curved face
    let mut used = vec![false; source.positions.len()];
    source.triangles.iter().flatten().for_each(|&v| used.get_mut(v as usize).into_iter().for_each(|u| *u = true));
    off.extend(
        on_threads(source.positions.len(), |v| {
            let at = *source.positions.get(v).filter(|_| used.get(v) == Some(&true))?;
            past(on_solid.nearest(at).map_or(f64::INFINITY, |(d, _)| d), 0.0, at)
        })?
        .into_iter()
        .flatten(),
    );
    // the solid's corners, then its middles
    let corners = made.positions.len();
    off.extend(
        on_threads(corners + made.triangles.len(), |i| {
            let at = if i < corners { *made.positions.get(i)? } else { middle(&made, i - corners)? };
            let (distance, facet) = on_mesh.nearest(at)?;
            past(distance, chords.near.get(facet as usize).copied().unwrap_or(0.0), at)
        })?
        .into_iter()
        .flatten(),
    );
    Ok(off.into_iter().max_by(|a, b| a.distance.total_cmp(&b.distance)))
}

/// The middle of the mesh's triangle `t`.
fn middle(mesh: &Mesh, t: usize) -> Option<Vec3> {
    let [a, b, c] = mesh.tri(mesh.triangles.get(t)?)?;
    Some((a + b + c) / 3.0)
}

/// `of` for each index below `count`, worked out on the pool.
///
/// # Errors
/// The work was cancelled.
fn on_threads<T: Send>(count: usize, of: impl Fn(usize) -> Option<T> + Sync) -> Result<Vec<Option<T>>, KernelError> {
    const CHUNK: usize = 4096;
    let watching = solidcraft_kernel::watch::current();
    let starts: Vec<usize> = (0..count).step_by(CHUNK).collect();
    let parts = solidcraft_kernel::map_on_threads(&starts, 16, |&start| {
        let mut out = Vec::with_capacity(CHUNK.min(count - start));
        for i in start..count.min(start + CHUNK) {
            if i % 64 == 0 && watching.as_ref().is_some_and(|w| w.cancelled()) {
                return None;
            }
            out.push(of(i));
        }
        Some(out)
    });
    let mut all = Vec::with_capacity(count);
    for part in parts {
        all.extend(part.flatten().ok_or_else(|| KernelError::Failed("measuring the reconstructed solid cancelled".into()))?);
    }
    Ok(all)
}

/// Whether each face of a solid's mesh is flat: one normal at every corner.
fn flat_faces(made: &Mesh) -> Vec<bool> {
    let mut faces: Vec<(Option<Vec3>, bool)> = Vec::new();
    for (corners, &face) in made.triangles.iter().zip(&made.tri_face) {
        let face = face as usize;
        if faces.len() <= face {
            faces.resize(face + 1, (None, true));
        }
        for n in corners.iter().filter_map(|&i| made.normals.get(i as usize)) {
            let (first, flat) = &mut faces[face];
            *flat &= first.get_or_insert(*n).dot(*n) > 1.0 - 1e-12;
        }
    }
    faces.into_iter().map(|(_, flat)| flat).collect()
}

/// The sharpest bend between two facets still taken for one curved face's (degrees): the eight sides of the coarsest
/// round a mesh is likely to hold bend 45.
const SMOOTH_BEND: f64 = 50.0;

/// How far a solid may stand off each facet of its mesh by design: a coarse mesh's facets are chords of the curved face
/// they came from.
struct Chords {
    /// Off the facet's own middle.
    own: Vec<f64>,
    /// Off the facet or one that shares a corner with it: the rim of a flat end follows the round beside it.
    near: Vec<f64>,
}

/// The [`Chords`] of `source`, given which facets have their middle on a `curved` face of the solid. How far they stand
/// off goes by the mesh alone, so a fitted surface that bulges past what the facets say is not excused by itself. Where two facets `h` wide bend by `b` along the edge they share, the arc through them turns at
/// most `2 b` in either, and stands at most `h / 2 * tan(b / 2)` off its middle; `h` is the narrower one's, since a
/// wide plane running into a fillet is no part of its arc. Bends across a facet's edges add up (a sphere's facet
/// has three).
fn chords(source: &Mesh, curved: &[bool]) -> Chords {
    use std::collections::HashMap;
    // corners by their place: a file may repeat a point for each facet that has it
    let mut places: HashMap<[u64; 3], u32> = HashMap::new();
    let mut place = |p: Vec3| {
        let next = places.len() as u32;
        *places.entry([p.x, p.y, p.z].map(|c| (c + 0.0).to_bits())).or_insert(next)
    };
    // each facet's corners by place, its unit normal and twice its area; None for one with no area
    let facets: Vec<Option<([u32; 3], Vec3, f64)>> = source
        .triangles
        .iter()
        .map(|t| {
            let [a, b, c] = source.tri(t)?;
            let across = (b - a).cross(c - a);
            let area = across.length();
            (area > 0.0).then(|| ([a, b, c].map(&mut place), across / area, area))
        })
        .collect();
    let mut sides: HashMap<[u32; 2], (usize, f64)> = HashMap::new();
    let mut own = vec![0.0; facets.len()];
    let smooth = cad_geom::det::cos(SMOOTH_BEND.to_radians());
    for (t, (corners, facet)) in source.triangles.iter().zip(&facets).enumerate() {
        let (Some(points), Some(([a, b, c], normal, area))) = (source.tri(corners), facet) else { continue };
        let [pa, pb, pc] = points;
        for (from, to, length) in [(a, b, (pb - pa).length()), (b, c, (pc - pb).length()), (c, a, (pa - pc).length())] {
            let wide = area / length;
            let Some((other, its)) = sides.insert([*from.min(to), *from.max(to)], (t, wide)) else { continue };
            let Some(Some((_, across, _))) = facets.get(other) else { continue };
            let cos = normal.dot(*across);
            if cos < smooth {
                continue;
            }
            // tan(b / 2) from cos b
            let chord = 0.5 * wide.min(its) * ((1.0 - cos).max(0.0) / (1.0 + cos)).sqrt();
            for t in [t, other] {
                if curved.get(t) == Some(&true) {
                    own[t] += chord;
                }
            }
        }
    }
    let mut at_place = vec![0.0f64; places.len()];
    for (facet, chord) in facets.iter().zip(&own) {
        for &v in facet.iter().flat_map(|(corners, ..)| corners) {
            at_place[v as usize] = at_place[v as usize].max(*chord);
        }
    }
    let near = facets.iter().map(|f| f.iter().flat_map(|(corners, ..)| corners).map(|&v| at_place[v as usize]).fold(0.0, f64::max)).collect();
    Chords { own, near }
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
    /// round's middle, not for the mesh's corners.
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
            assert!((longer.distance - 0.05).abs() < 1e-9, "{sides} sides: {}", longer.distance);
        }
    }

    /// (#36372) The allowance for chords goes by the mesh's bends, not by the solid: two wide planes meeting at a
    /// shallow angle are two flat faces, and each is held to the tolerance, while the same two facets in the middle of a
    /// curved face are chords of it. A box's edges are too sharp to be either.
    #[test]
    fn a_wide_plane_beside_a_shallow_slope_is_held_to_the_tolerance() {
        // two strips 100 wide and 10 long, bending by 10 degrees along the edge x = 0, and a square step at the end
        let slope = 10.0f64.to_radians();
        let far = [100.0 * slope.det_cos(), -100.0 * slope.det_sin()];
        let rows = [[-100.0, 0.0], [0.0, 0.0], far, [far[0] - 10.0 * slope.det_sin(), far[1] - 10.0 * slope.det_cos()]];
        let mut mesh = Mesh::default();
        for [x, z] in rows {
            mesh.positions.extend([Vec3::new(x, 0.0, z), Vec3::new(x, 10.0, z)]);
        }
        for i in [0u32, 2, 4] {
            mesh.triangles.extend([[i, i + 2, i + 3], [i, i + 3, i + 1]]);
        }
        assert!(chords(&mesh, &[false; 6]).near.iter().all(|&c| c == 0.0));
        let Chords { own: bent, near } = chords(&mesh, &[true, true, true, true, false, false]);
        // an arc turning 20 degrees in 100 mm stands 50 tan(5) off its chord's middle
        let expected = 50.0 * (slope / 2.0).det_tan();
        let bends = |t: usize| t == 0 || t == 3;
        assert!(bent.iter().enumerate().all(|(t, c)| (c - if bends(t) { expected } else { 0.0 }).abs() < 1e-9), "{bent:?} against {expected}");
        assert!(near.iter().all(|c| (c - expected).abs() < 1e-9 || *c == 0.0) && near.iter().filter(|c| **c > 0.0).count() > 2, "{near:?}");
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
