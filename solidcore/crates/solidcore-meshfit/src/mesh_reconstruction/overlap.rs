//! Parts of a mesh that run through each other, each a closed shell of its own, united into one
//! solid. Their own facets would give a body whose shells overlap, with the shared volume counted
//! twice.
//!
//! A part is a shell that encloses material, with the cavities inside it. Two parts share
//! material when an edge of one passes through a triangle of the other, or a corner, a side's
//! middle or a triangle's centre of one lies inside the other: each by more than the source's
//! rounding, so parts that only touch stay as they are. Each part is then fitted on its own and
//! the kernel's Boolean joins them.
//!
//! Deviations: no upstream counterpart. No recursion: a part is one solid, which [`fit`] does
//! not split again.

use solidcore_faceted::mesh_reduce::volume::winding_number;
use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::math::{Vec3, det};
use solidcore_kernel::{Brep, Result, SolidError};

use super::geometry::normalize;
use super::{
    MAX_WALL_WORK, Overlaps, ReconstructionError, ReconstructionKind, TriMesh, fit, invalid,
    native, parts,
};

/// The most parts joined one Boolean at a time.
const MAX_UNITED: usize = 256;

/// What the mesh's shells ask for before its facets are kept as they are.
pub(super) enum Shells {
    /// No two parts share material.
    Apart,
    /// Parts shared material, and this solid is their union.
    United(Box<Brep>, ReconstructionKind),
    /// Parts share material, or are too many triangles to tell, and were not united.
    Overlapping,
}

/// Unite the parts of `mesh` that share material, or with [`Overlaps::Keep`] only say whether any do.
///
/// # Errors
/// Cancellation, and a kernel stop that no refusal stands for.
pub(super) fn resolve(
    k: &mut Kernel,
    mesh: &TriMesh,
    tolerance: f64,
    overlaps: Overlaps,
) -> std::result::Result<Shells, ReconstructionError> {
    let Some(solids) = solids(k, mesh)? else {
        return Ok(Shells::Apart);
    };
    let size = mesh.size();
    // The source's rounding, as the fitted caps and walls read it.
    let epsilon = (size.max(1.) * 1e-7).min(tolerance * 0.01).max(1e-9);
    let Some(order) = sharing(k, &solids, epsilon)? else {
        return Ok(Shells::Overlapping);
    };
    if order.is_empty() {
        return Ok(Shells::Apart);
    }
    if overlaps == Overlaps::Keep || solids.len() > MAX_UNITED {
        return Ok(Shells::Overlapping);
    }
    let mut kind = ReconstructionKind::Analytic;
    let mut result: Option<Brep> = None;
    let (mut largest, mut sum) = (0f64, 0.);
    for solid in order.iter().filter_map(|&i| solids.get(i)) {
        k.check_cancelled("reconstruct mesh")?;
        let part = match fit(k, solid, tolerance) {
            Ok(part) => part,
            Err(ReconstructionError::FacetedValidity { .. }) => return Ok(Shells::Overlapping),
            Err(ReconstructionError::Kernel(error)) => return refused(error),
        };
        if part.kind == ReconstructionKind::Faceted {
            kind = ReconstructionKind::Faceted;
        }
        let volume = solid.volume();
        largest = largest.max(volume);
        sum += volume;
        result = Some(match result {
            None => part.body,
            Some(previous) => match native::union(k, previous, part.body) {
                Ok(body) => body,
                Err(error) => return refused(error),
            },
        });
    }
    let Some(mut body) = result else {
        return Ok(Shells::Apart);
    };
    // Where two of the parts meet along an edge alone, the union has four faces on that edge and is
    // not taken: designs saved by 0.72.0 name the faces of such a mesh by its facets, and nothing in
    // them says so (#38968).
    if !native::is_valid(k, &mut body)? {
        return Ok(Shells::Overlapping);
    }
    let Some(volume) = native::volume(k, &mut body)? else {
        return Ok(Shells::Overlapping);
    };
    // A union holds at least its largest part and at most all of them.
    let bound = det::powi(size, 2) * tolerance * 4.;
    if volume < largest - bound || volume > sum + bound {
        return Ok(Shells::Overlapping);
    }
    Ok(Shells::United(Box::new(body), kind))
}

/// A kernel failure fitting or joining the parts leaves them as they are, which the caller says;
/// a stop the caller asked for, and work given up, stay errors.
fn refused(error: SolidError) -> std::result::Result<Shells, ReconstructionError> {
    solidcore_kernel::error::native_failure::<()>(Err(error))?;
    Ok(Shells::Overlapping)
}

/// The box of `points`, from the lowest to the highest corner.
fn bounds(points: &[Vec3]) -> (Vec3, Vec3) {
    let first = points.first().copied().unwrap_or(Vec3::ZERO);
    points.iter().fold((first, first), |(lo, hi), p| {
        (
            Vec3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z)),
            Vec3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z)),
        )
    })
}

/// Whether two boxes come within `margin` of each other; a negative margin asks for an overlap
/// deeper than it.
fn boxes_meet(a: (Vec3, Vec3), b: (Vec3, Vec3), margin: f64) -> bool {
    a.0.x <= b.1.x + margin
        && b.0.x <= a.1.x + margin
        && a.0.y <= b.1.y + margin
        && b.0.y <= a.1.y + margin
        && a.0.z <= b.1.z + margin
        && b.0.z <= a.1.z + margin
}

fn corners(mesh: &TriMesh) -> impl Iterator<Item = [Vec3; 3]> + '_ {
    mesh.triangles.iter().filter_map(|&[a, b, c]| {
        Some([
            *mesh.positions.get(a as usize)?,
            *mesh.positions.get(b as usize)?,
            *mesh.positions.get(c as usize)?,
        ])
    })
}

/// The mesh's parts, each shell that encloses material with the cavities in it. `None` when
/// there are fewer than two, or the shells do not say what they enclose (which the faceted build
/// refuses in its own words).
fn solids(k: &Kernel, mesh: &TriMesh) -> Result<Option<Vec<TriMesh>>> {
    let Some(shells) = parts::components(mesh, usize::MAX)? else {
        return Ok(None);
    };
    if shells.len() < 2 {
        return Ok(None);
    }
    let (mut outer, mut cavities) = (Vec::new(), Vec::new());
    for shell in shells {
        let volume = shell.volume();
        if !volume.is_finite() || volume == 0. {
            return Ok(None);
        }
        if volume > 0. {
            outer.push((volume, bounds(&shell.positions), shell));
        } else {
            cavities.push(shell);
        }
    }
    if outer.len() < 2 {
        return Ok(None);
    }
    // The smallest shell around a cavity holds it.
    outer.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut holds: Vec<Vec<TriMesh>> = outer.iter().map(|_| Vec::new()).collect();
    for cavity in cavities {
        k.check_cancelled("reconstruct mesh")?;
        let Some(&q) = cavity.positions.first() else {
            return Ok(None);
        };
        let Some(slot) = outer.iter().position(|(_, b, shell)| {
            boxes_meet(*b, (q, q), 0.) && winding_number(corners(shell), q).abs() > 0.5
        }) else {
            return Ok(None);
        };
        if let Some(list) = holds.get_mut(slot) {
            list.push(cavity);
        }
    }
    let mut out = Vec::new();
    for ((_, _, mut solid), list) in outer.into_iter().zip(holds) {
        for cavity in list {
            let offset =
                u32::try_from(solid.positions.len()).map_err(|_| invalid("part vertex budget"))?;
            solid.positions.extend(cavity.positions);
            solid
                .triangles
                .extend(cavity.triangles.iter().map(|t| t.map(|i| i + offset)));
        }
        out.push(solid);
    }
    Ok(Some(out))
}

struct Facet {
    corners: [Vec3; 3],
    bounds: (Vec3, Vec3),
}

struct Part {
    bounds: (Vec3, Vec3),
    /// Sorted by the low end of their boxes along x.
    facets: Vec<Facet>,
}

/// An order to join the parts in, each after one it shares material with where there is one.
/// Empty when no two share material; `None` when telling would take more than the work bound.
fn sharing(k: &Kernel, solids: &[TriMesh], epsilon: f64) -> Result<Option<Vec<usize>>> {
    let shapes: Vec<Part> = solids
        .iter()
        .map(|solid| {
            let mut facets: Vec<Facet> = corners(solid)
                .map(|corners| Facet {
                    corners,
                    bounds: bounds(&corners),
                })
                .collect();
            facets.sort_by(|a, b| a.bounds.0.x.total_cmp(&b.bounds.0.x));
            Part {
                bounds: bounds(&solid.positions),
                facets,
            }
        })
        .collect();
    let mut by_x: Vec<(usize, &Part)> = shapes.iter().enumerate().collect();
    by_x.sort_by(|a, b| a.1.bounds.0.x.total_cmp(&b.1.bounds.0.x));
    let mut shares = vec![Vec::new(); shapes.len()];
    let mut any = false;
    let mut work = 0usize;
    for (at, &(i, a)) in by_x.iter().enumerate() {
        for &(j, b) in by_x.iter().skip(at + 1) {
            if b.bounds.0.x >= a.bounds.1.x {
                break;
            }
            k.check_cancelled("reconstruct mesh")?;
            work = work.saturating_add(1);
            if !boxes_meet(a.bounds, b.bounds, -epsilon) {
                continue;
            }
            let found = match reaches(k, a, b, epsilon, &mut work)? {
                Some(false) => reaches(k, b, a, epsilon, &mut work)?,
                found => found,
            };
            let Some(found) = found else {
                return Ok(None);
            };
            if found {
                any = true;
                if let Some(list) = shares.get_mut(i) {
                    list.push(j);
                }
                if let Some(list) = shares.get_mut(j) {
                    list.push(i);
                }
            }
        }
    }
    let mut order = Vec::new();
    if !any {
        return Ok(Some(order));
    }
    let mut seen = vec![false; shapes.len()];
    for seed in 0..shapes.len() {
        let mut next = order.len();
        if let Some(seen @ false) = seen.get_mut(seed) {
            *seen = true;
            order.push(seed);
        }
        while let Some(&i) = order.get(next) {
            next += 1;
            for &j in shares.get(i).into_iter().flatten() {
                if let Some(seen @ false) = seen.get_mut(j) {
                    *seen = true;
                    order.push(j);
                }
            }
        }
    }
    Ok(Some(order))
}

/// Whether `a`'s surface goes into `b`'s material: an edge through a triangle, or a point of it
/// inside. `None` past the work bound.
fn reaches(k: &Kernel, a: &Part, b: &Part, epsilon: f64, work: &mut usize) -> Result<Option<bool>> {
    for facet in &a.facets {
        if !boxes_meet(facet.bounds, b.bounds, epsilon) {
            continue;
        }
        k.check_cancelled("reconstruct mesh")?;
        let end = b
            .facets
            .partition_point(|other| other.bounds.0.x <= facet.bounds.1.x);
        *work = work.saturating_add(end);
        if *work > MAX_WALL_WORK {
            return Ok(None);
        }
        let [p, q, r] = facet.corners;
        for other in b.facets.iter().take(end) {
            if boxes_meet(facet.bounds, other.bounds, 0.)
                && [(p, q), (q, r), (r, p)]
                    .iter()
                    .any(|&(from, to)| passes_through(from, to, other.corners, epsilon))
            {
                return Ok(Some(true));
            }
        }
    }
    // Parts flush with each other cross nowhere: a part wholly or partly inside the other shows
    // it at a point clear of the other's surface.
    for facet in &a.facets {
        if !boxes_meet(facet.bounds, b.bounds, 0.) {
            continue;
        }
        let [p, q, r] = facet.corners;
        for point in [
            (p + q + r) / 3.,
            (p + q) * 0.5,
            (q + r) * 0.5,
            (r + p) * 0.5,
            p,
            q,
            r,
        ] {
            if !boxes_meet((point, point), b.bounds, -epsilon) {
                continue;
            }
            k.check_cancelled("reconstruct mesh")?;
            *work = work.saturating_add(b.facets.len());
            if *work > MAX_WALL_WORK {
                return Ok(None);
            }
            if winding_number(b.facets.iter().map(|f| f.corners), point) > 0.5
                && !b.facets.iter().any(|f| on_facet(point, f.corners, epsilon))
            {
                return Ok(Some(true));
            }
        }
    }
    Ok(Some(false))
}

/// The unit normal of a triangle and, for each side, how far `point` lies inside that side.
fn inside_sides(point: Vec3, [a, b, c]: [Vec3; 3], normal: Vec3) -> Option<[f64; 3]> {
    let side = |u: Vec3, v: Vec3| Some(normalize(normal.cross(v - u))?.dot(point - u));
    Some([side(a, b)?, side(b, c)?, side(c, a)?])
}

/// Whether the segment passes from one side of the triangle to the other through its inside,
/// every end and the crossing clear by more than `epsilon`.
fn passes_through(from: Vec3, to: Vec3, triangle: [Vec3; 3], epsilon: f64) -> bool {
    let [a, b, c] = triangle;
    let Some(normal) = normalize((b - a).cross(c - a)) else {
        return false;
    };
    let (d0, d1) = (normal.dot(from - a), normal.dot(to - a));
    if !((d0 > epsilon && d1 < -epsilon) || (d0 < -epsilon && d1 > epsilon)) {
        return false;
    }
    let at = from + (to - from) * (d0 / (d0 - d1));
    inside_sides(at, triangle, normal).is_some_and(|sides| sides.iter().all(|&s| s > epsilon))
}

/// Whether `point` lies on the triangle, to within `epsilon`.
fn on_facet(point: Vec3, triangle: [Vec3; 3], epsilon: f64) -> bool {
    let [a, b, c] = triangle;
    let Some(normal) = normalize((b - a).cross(c - a)) else {
        return false;
    };
    normal.dot(point - a).abs() <= epsilon
        && inside_sides(point, triangle, normal)
            .is_some_and(|sides| sides.iter().all(|&s| s >= -epsilon))
}
