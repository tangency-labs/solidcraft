//! Region growing on a fitted surface (js/regionGrow.js): grow, refit, grow again until the region settles.

use super::fit::{Fit, fit_region_as};
use super::geom::*;
use super::mesh::Mesh;
use super::surface::{Kind, Surface};
use super::watch::Watch;
use solidcraft_math::det::DetMath;
use std::collections::{HashSet, VecDeque};

pub type Region = HashSet<usize>;

/// Sorted facet list of a region (deterministic fitting and output).
pub fn sorted(region: &Region) -> Vec<usize> {
    let mut v: Vec<usize> = region.iter().copied().collect();
    v.sort_unstable();
    v
}

/// Meshes whose median bending edge is this steep or more are low-poly: wider barriers and tolerances.
pub const LOWPOLY_STEP: f64 = 18.0;

/// The dihedral (degrees) a fill of each type never grows across (regionGrow.CREASE_BARRIER, creaseTableFor).
pub fn crease_for(mesh: &Mesh, kind: Kind) -> f64 {
    let step = mesh.step_angle;
    if step < LOWPOLY_STEP {
        return match kind {
            Kind::Plane => 2.0,
            Kind::Torus => 45.0,
            _ => 30.0,
        };
    }
    match kind {
        Kind::Plane => 2.0,
        Kind::Torus => (2.0 * step).clamp(45.0, 80.0),
        _ => (2.0 * step).clamp(30.0, 80.0),
    }
}

/// (distance tolerance, cos of the angle tolerance) of growth (regionGrow.lowPolyDefaults).
pub fn tolerances(mesh: &Mesh) -> (f64, f64) {
    let (tol_scale, angle) = if mesh.step_angle < LOWPOLY_STEP { (0.5, 15.0) } else { (0.75, (1.5 * mesh.step_angle).max(15.0)) };
    (tol_scale * mesh.median_size, angle.to_radians().det_cos())
}

/// Facets joined to `seed` through `allowed` facets across edges below `crease`.
pub fn crease_component(seed: usize, allowed: &Region, mesh: &Mesh, crease: f64) -> Region {
    let mut out = Region::from([seed]);
    let mut stack = vec![seed];
    while let Some(t) = stack.pop() {
        for e in &mesh.adjacency[t] {
            if e.angle >= crease || out.contains(&e.neighbor) || !allowed.contains(&e.neighbor) {
                continue;
            }
            out.insert(e.neighbor);
            stack.push(e.neighbor);
        }
    }
    out
}

/// Up to `want` facets round `seed`, breadth first, never across `crease` or into taken facets.
pub fn neighbourhood(seed: usize, mesh: &Mesh, taken: &[bool], want: usize, crease: f64) -> Region {
    let mut out = Region::from([seed]);
    let mut queue = VecDeque::from([seed]);
    while let Some(t) = queue.pop_front() {
        if out.len() >= want {
            break;
        }
        for e in &mesh.adjacency[t] {
            if taken[e.neighbor] || out.contains(&e.neighbor) || e.angle >= crease {
                continue;
            }
            out.insert(e.neighbor);
            queue.push_back(e.neighbor);
            if out.len() >= want {
                break;
            }
        }
    }
    out
}

/// Layered breadth-first ring round `seed` (each layer in index order), at most `want` facets (seedFeatures.creaseRing).
pub fn crease_ring(seed: usize, mesh: &Mesh, want: usize, crease: f64, taken: Option<&[bool]>) -> Vec<usize> {
    let mut seen = Region::from([seed]);
    let mut ids = vec![seed];
    let mut frontier = vec![seed];
    while ids.len() < want && !frontier.is_empty() {
        let mut next = Vec::new();
        for &f in &frontier {
            for e in &mesh.adjacency[f] {
                let nb = e.neighbor;
                if seen.contains(&nb) || e.angle >= crease || taken.is_some_and(|x| x[nb]) {
                    continue;
                }
                seen.insert(nb);
                next.push(nb);
            }
        }
        next.sort_unstable();
        for &f in &next {
            if ids.len() >= want {
                break;
            }
            ids.push(f);
        }
        frontier = next;
    }
    ids
}

/// Flood from `start` through facets whose centroid lies within `tol_d` of the surface and whose normal is within
/// the angle tolerance of the surface's, never across `crease` or into taken facets.
fn grow_on(start: &Region, mesh: &Mesh, surface: &Surface, tol_d: f64, cos_tol: f64, taken: &[bool], crease: f64) -> Region {
    let fits = |t: usize| {
        let c = mesh.centroids[t];
        surface.distance(c).abs() <= tol_d && dot(mesh.normals[t], surface.normal(c)).abs() >= cos_tol
    };
    let mut region = Region::new();
    let mut queue = Vec::new();
    for &s in sorted(start).iter() {
        if !taken[s] && fits(s) {
            region.insert(s);
            queue.push(s);
        }
    }
    while let Some(t) = queue.pop() {
        for e in &mesh.adjacency[t] {
            let nb = e.neighbor;
            if taken[nb] || region.contains(&nb) || e.angle >= crease || !fits(nb) {
                continue;
            }
            region.insert(nb);
            queue.push(nb);
        }
    }
    region
}

pub struct Grown {
    pub region: Region,
    pub fit: Option<Fit>,
}

/// paintFrom: start from `seed_region` (cut to what the seed reaches without crossing a crease) or the dozen facets
/// round the seed, fit `kind`, then grow and refit up to four times until the region stops changing.
pub fn paint_from(seed: usize, kind: Kind, mesh: &Mesh, seed_region: Option<&Region>, taken: &[bool], watch: &Watch) -> Grown {
    let (tol_d, cos_tol) = tolerances(mesh);
    let crease = crease_for(mesh, kind);
    let mut region = match seed_region {
        Some(r) if !r.is_empty() => {
            let allowed: Region = r.iter().copied().filter(|&t| !taken[t]).collect();
            crease_component(seed, &allowed, mesh, crease)
        }
        _ => neighbourhood(seed, mesh, taken, 12, crease),
    };
    let Some(mut fit) = fit_region_as(kind, &sorted(&region), mesh) else {
        return Grown { region: Region::from([seed]), fit: None };
    };
    for _ in 0..4 {
        if watch.cancelled() {
            break;
        }
        let grown = grow_on(&region, mesh, &fit.surface, tol_d, cos_tol, taken, crease);
        if grown.is_empty() {
            break;
        }
        let Some(refit) = fit_region_as(kind, &sorted(&grown), mesh) else {
            break;
        };
        let stable = grown.len() == region.len();
        region = grown;
        fit = refit;
        if stable {
            break;
        }
    }
    Grown { region, fit: Some(fit) }
}

/// The piece of `region` joined to `seed` across edges below `crease`; the largest piece when the seed is not in it.
pub fn connected_piece(seed: usize, region: &Region, mesh: &Mesh, crease: f64) -> Region {
    if region.contains(&seed) {
        return crease_component(seed, region, mesh, crease);
    }
    let mut seen = Region::new();
    let mut best = Region::new();
    for t in sorted(region) {
        if seen.contains(&t) {
            continue;
        }
        let piece = crease_component(t, region, mesh, crease);
        seen.extend(piece.iter().copied());
        if piece.len() > best.len() {
            best = piece;
        }
    }
    best
}
