//! A closed mesh told apart into its separate parts, each with the hollows in it, for a fitter
//! that takes one closed surface at a time (Convert Mesh's Reconstruct method, #36008).
//!
//! A mesh file lists facets only: a plate of five parts, and one part with a hollow in it, are
//! both several closed shells. The shells are found through the sides two facets share. Which way
//! a shell is wound says whether it is the outside of a part or a hollow, as Convert Mesh's
//! Standard method reads it ([`super::faceted`]), and a hollow belongs to the smallest part
//! around it.
//!
//! Deviations: no upstream counterpart. No recursion.

use std::collections::{BTreeMap, BTreeSet};

use solidcore_faceted::mesh_reduce::volume::Volume;
use solidcore_kernel::Result;
use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::math::Vec3;

use super::faceted::{ShellBox, check_crossings, winding};
use super::geometry::normalize;
use super::{ReconstructionError, TriMesh, invalid, mesh_size};

/// Corners this share of the mesh's diagonal apart are one, as the fitter joins them
/// (untessellator's `weld`): what it reads as one body is one part here too.
const JOIN: f64 = 1e-6;

/// How many of a hollow's largest facets [`middle`] looks behind for a point inside it.
const MIDDLE_TRIES: usize = 8;

/// A separate part of a mesh, over corners of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct MeshPart {
    /// The corners the part's shells use, in the mesh's order.
    pub positions: Vec<Vec3>,
    /// The part's outside first, wound outward, then each hollow in it, wound into the hollow.
    pub shells: Vec<Vec<[u32; 3]>>,
}

/// The separate parts of the closed mesh `triangles` over `positions`, in the order of their
/// first facets. Empty for a mesh of one closed surface, and for one whose surfaces are not all
/// closed and consistently wound: it stays whole, for its fitter to take or to refuse.
///
/// Parts that touch along an edge are told apart; so are parts that pass through each other,
/// which share no corner.
///
/// # Errors
/// A hollow that crosses the outside of a part and lies in no other, a shell wound as a hollow
/// that lies in no part, a part so small beside the whole mesh that all its corners are joined
/// into one, and cancellation.
pub fn separate_parts(
    k: &Kernel,
    positions: &[Vec3],
    triangles: &[[u32; 3]],
) -> std::result::Result<Vec<MeshPart>, ReconstructionError> {
    let Some((mut mesh, folded)) = joined(positions, triangles) else {
        return Ok(Vec::new());
    };
    k.check_cancelled("reconstruct mesh")?;
    let Some(shells) = closed_shells(&mesh).filter(|shells| shells.len() > 1) else {
        return Ok(Vec::new());
    };
    let mut volumes: Vec<f64> = shells.iter().map(|shell| volume(&mesh, shell)).collect();
    // Facets folded flat on each other bound no part: the fitter says so.
    if volumes.iter().any(|v| !v.is_finite() || *v == 0.) {
        return Ok(Vec::new());
    }
    let inside_out = volumes.iter().sum::<f64>() < 0.;
    if loses_a_part(positions, &folded, inside_out) {
        return Err(invalid(
            "one of the separate parts is smaller than a millionth of the whole mesh and would be lost: convert it without the parts far from it",
        )
        .into());
    }
    if inside_out {
        // The whole mesh is written inside out.
        for triangle in &mut mesh.triangles {
            let [a, b, c] = *triangle;
            *triangle = [a, c, b];
        }
        for v in &mut volumes {
            *v = -*v;
        }
    }
    let mut parts: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (shell, holder) in holders(k, &mesh, &shells, &volumes)?
        .into_iter()
        .enumerate()
    {
        match holder {
            Some(part) => parts.entry(part).or_default().push(shell),
            None => {
                parts.entry(shell).or_default();
            }
        }
    }
    let mut out = Vec::new();
    for (outside, hollows) in parts {
        k.check_cancelled("reconstruct mesh")?;
        let of_part = std::iter::once(outside).chain(hollows);
        out.push(part(&mesh, of_part.filter_map(|s| shells.get(s)))?);
    }
    Ok(out)
}

/// `triangles` over `positions` with corners closer than [`JOIN`] made one (the first of them),
/// and the facets that no longer have three, which are left out of it, over the corners they were
/// written with. `None` where a corner is not there or is not a finite point.
fn joined(positions: &[Vec3], triangles: &[[u32; 3]]) -> Option<(TriMesh, Vec<[u32; 3]>)> {
    let finite = |p: &Vec3| p.to_array().iter().all(|c| c.is_finite());
    let corners = triangles
        .iter()
        .flatten()
        .map(|&i| positions.get(i as usize).copied().filter(finite))
        .collect::<Option<Vec<_>>>()?;
    let grid = JOIN * mesh_size(&corners).max(1e-300);
    let cell = |c: f64| (c / grid + 0.5).floor() as i64;
    // A corner no facet uses is joined to none: it would take the place of one that is used, and
    // it may be no finite point.
    let mut used: Vec<u32> = triangles.iter().flatten().copied().collect();
    used.sort_unstable();
    used.dedup();
    let mut cells: Vec<([i64; 3], u32)> = used
        .into_iter()
        .filter_map(|i| {
            let p = positions.get(i as usize)?;
            Some(([cell(p.x), cell(p.y), cell(p.z)], i))
        })
        .collect();
    cells.sort_unstable();
    let mut first: Vec<u32> = (0u32..).take(positions.len()).collect();
    for same in cells.chunk_by(|a, b| a.0 == b.0) {
        let &(_, one) = same.first()?;
        for &(_, i) in same {
            *first.get_mut(i as usize)? = one;
        }
    }
    let (mut kept, mut folded) = (Vec::new(), Vec::new());
    for &written in triangles {
        let [a, b, c] = written;
        let (&a, &b, &c) = (
            first.get(a as usize)?,
            first.get(b as usize)?,
            first.get(c as usize)?,
        );
        if a != b && b != c && c != a {
            kept.push([a, b, c]);
        } else {
            folded.push(written);
        }
    }
    let mesh = TriMesh {
        positions: positions.to_vec(),
        triangles: kept,
    };
    Some((mesh, folded))
}

/// Whether a whole part of the mesh lies in the facets [`joined`] left out as `folded`: a closed
/// shell of them that encloses something, wound as the outsides of the mesh are (`inside_out` or
/// not). A part that small, beside parts far apart, would be gone without a word, while a sliver
/// or a speck of a hollow between corners that are kept takes nothing away.
fn loses_a_part(positions: &[Vec3], folded: &[[u32; 3]], inside_out: bool) -> bool {
    let mut corner_of = BTreeMap::new();
    let mut mesh = TriMesh::default();
    for triangle in folded {
        // A file that writes each facet's corners on their own writes one corner alike each time.
        let of = triangle.map(|i| {
            let p = positions.get(i as usize).copied().unwrap_or(Vec3::ZERO);
            let next = mesh.positions.len() as u32;
            *corner_of
                .entry(p.to_array().map(|c| (c + 0.).to_bits()))
                .or_insert_with(|| {
                    mesh.positions.push(p);
                    next
                })
        });
        let [a, b, c] = of;
        if a != b && b != c && c != a {
            mesh.triangles.push(of);
        }
    }
    let Some(shells) = shells_of(&mesh) else {
        return false;
    };
    shells.iter().any(|(shell, closed)| {
        let corners: Vec<Vec3> = shell
            .iter()
            .filter_map(|&i| corners(&mesh, i))
            .flatten()
            .collect();
        let size = mesh_size(&corners);
        let volume = volume(&mesh, shell);
        let outward = if inside_out { -volume } else { volume };
        *closed && outward > 1e-9 * size * size * size
    })
}

/// The shells of `mesh` where they are all closed ([`shells_of`]), `None` where one is not.
fn closed_shells(mesh: &TriMesh) -> Option<Vec<Vec<usize>>> {
    shells_of(mesh)?
        .into_iter()
        .map(|(shell, closed)| closed.then_some(shell))
        .collect()
}

/// The shells of `mesh`, each as its triangles, in the order of their first ones, and whether it
/// is closed: whether it runs along each of its sides as often one way as the other. Else it is
/// open, or its facets do not agree on which way is out. A side two facets share joins them; one
/// of more facets, where shells touch along an edge, does not.
fn shells_of(mesh: &TriMesh) -> Option<Vec<(Vec<usize>, bool)>> {
    // Each facet's sides (the two corners in order, whether the facet runs from the lower one),
    // sorted so that the facets of a side stand together.
    let mut sides: Vec<((u32, u32), bool, usize)> = mesh
        .triangles
        .iter()
        .enumerate()
        .flat_map(|(i, &[a, b, c])| {
            [(a, b), (b, c), (c, a)].map(|(a, b)| ((a.min(b), a.max(b)), a < b, i))
        })
        .collect();
    sides.sort_unstable();
    let mut beside: Vec<(usize, usize)> = sides
        .chunk_by(|x, y| x.0 == y.0)
        .filter_map(|side| match side {
            &[(_, _, a), (_, _, b)] => Some([(a, b), (b, a)]),
            _ => None,
        })
        .flatten()
        .collect();
    beside.sort_unstable();
    let mut shell_of = vec![None; mesh.triangles.len()];
    let mut shells = Vec::new();
    for seed in 0..mesh.triangles.len() {
        let slot = shell_of.get_mut(seed)?;
        if slot.is_some() {
            continue;
        }
        *slot = Some(shells.len());
        let (mut waiting, mut shell) = (vec![seed], Vec::new());
        while let Some(i) = waiting.pop() {
            shell.push(i);
            let from = beside.partition_point(|&(of, _)| of < i);
            for &(_, next) in beside.get(from..)?.iter().take_while(|&&(of, _)| of == i) {
                let slot = shell_of.get_mut(next)?;
                if slot.is_none() {
                    *slot = Some(shells.len());
                    waiting.push(next);
                }
            }
        }
        shell.sort_unstable();
        shells.push((shell, true));
    }
    for side in sides.chunk_by(|x, y| x.0 == y.0) {
        if let [one, other] = side {
            if one.1 == other.1 {
                shells.get_mut((*shell_of.get(one.2)?)?)?.1 = false;
            }
            continue;
        }
        let mut balance = BTreeMap::<usize, i64>::new();
        for &(_, forward, i) in side {
            let shell = (*shell_of.get(i)?)?;
            *balance.entry(shell).or_default() += if forward { 1 } else { -1 };
        }
        for (shell, _) in balance.into_iter().filter(|&(_, b)| b != 0) {
            shells.get_mut(shell)?.1 = false;
        }
    }
    Some(shells)
}

/// For each shell, the part whose hollow it is; `None` for the outside of a part.
fn holders(
    k: &Kernel,
    mesh: &TriMesh,
    shells: &[Vec<usize>],
    volumes: &[f64],
) -> std::result::Result<Vec<Option<usize>>, ReconstructionError> {
    let mut held = vec![None; shells.len()];
    let volume_of = |shell: usize| volumes.get(shell).copied().unwrap_or(0.);
    let (mut outsides, hollows): (Vec<usize>, Vec<usize>) =
        (0..shells.len()).partition(|&shell| volume_of(shell) > 0.);
    if hollows.is_empty() {
        return Ok(held);
    }
    // The hollows that cross a part's outside, each with the parts that hold it whole.
    let crossing: BTreeMap<usize, BTreeSet<usize>> =
        check_crossings(k, mesh, &outsides, volumes, shells)?;
    outsides.sort_by(|&a, &b| volume_of(a).total_cmp(&volume_of(b)).then(a.cmp(&b)));
    let boxes: Vec<_> = outsides
        .iter()
        .map(|&part| shells.get(part).and_then(|ts| ShellBox::of(mesh, ts)))
        .collect();
    for hollow in hollows {
        let shell = shells
            .get(hollow)
            .ok_or_else(|| invalid("missing shell facet"))?;
        let place = middle(k, mesh, shell)?.ok_or_else(|| {
            invalid("a hollow of the mesh is too thin to tell which part it is in")
        })?;
        for (&part, bounds) in outsides.iter().zip(&boxes) {
            k.check_cancelled("reconstruct mesh")?;
            // Neither surface crosses the other, so the larger one is not inside the hollow, and
            // one point inside the hollow speaks for all of it.
            let holds = if let Some(whole) = crossing.get(&hollow) {
                whole.contains(&part)
            } else {
                volume_of(part) > -volume_of(hollow)
                    && !bounds.as_ref().is_some_and(|b| b.excludes(place))
                    && winds(mesh, shells.get(part), place)?
            };
            if holds {
                *held
                    .get_mut(hollow)
                    .ok_or_else(|| invalid("missing shell facet"))? = Some(part);
                break;
            }
        }
        if held.get(hollow).copied().flatten().is_none() {
            return Err(invalid(
                "a part of the mesh is wound inside out, or a hollow lies in no part: turn on Repair mesh first",
            )
            .into());
        }
    }
    Ok(held)
}

/// Whether `shell` winds round `at`: whether `at`, off its surface, is inside it.
fn winds(mesh: &TriMesh, shell: Option<&Vec<usize>>, at: Vec3) -> Result<bool> {
    let shell = shell.ok_or_else(|| invalid("missing shell facet"))?;
    Ok(winding(mesh, shell, at)?.abs() > 0.5)
}

/// A point inside the closed shell of a hollow, away from its surface: from the middle of one of
/// its largest facets, half the way across. A corner would not do, as a hollow may touch the wall
/// round it there. `None` where the way across is not found behind any of [`MIDDLE_TRIES`] facets.
fn middle(k: &Kernel, mesh: &TriMesh, shell: &[usize]) -> Result<Option<Vec3>> {
    let mut facets: Vec<(f64, usize, [Vec3; 3])> = shell
        .iter()
        .filter_map(|&i| {
            let [a, b, c] = corners(mesh, i)?;
            Some(((b - a).cross(c - a).length(), i, [a, b, c]))
        })
        .collect();
    facets.sort_by(|x, y| y.0.total_cmp(&x.0).then(x.1.cmp(&y.1)));
    for &(_, own, [a, b, c]) in facets.iter().take(MIDDLE_TRIES) {
        k.check_cancelled("reconstruct mesh")?;
        // A hollow's facets look into it.
        let Some(inward) = normalize((b - a).cross(c - a)) else {
            continue;
        };
        let from = (a + b + c) / 3.;
        let across = facets
            .iter()
            .filter(|&&(_, i, _)| i != own)
            .filter_map(|&(_, _, facet)| ray_hit(from, inward, facet))
            .fold(f64::INFINITY, f64::min);
        if !across.is_finite() {
            continue;
        }
        let place = from + inward * (across / 2.);
        // A ray through a side can miss both facets there, and end behind the shell.
        if winding(mesh, shell, place)?.abs() > 0.5 {
            return Ok(Some(place));
        }
    }
    Ok(None)
}

/// How far along the unit direction `dir` from `from` the ray meets the triangle, its sides
/// included; `None` where it misses, runs along it or meets it behind `from`. The hit is worked
/// out as `from + dir * t = a + (b - a) * u + (c - a) * v`, solved by Cramer's rule.
fn ray_hit(from: Vec3, dir: Vec3, [a, b, c]: [Vec3; 3]) -> Option<f64> {
    const SIDE: f64 = 1e-9;
    let (ab, ac) = (b - a, c - a);
    let p = dir.cross(ac);
    let det = ab.dot(p);
    if det == 0. {
        return None;
    }
    let to = from - a;
    let q = to.cross(ab);
    let (u, v, t) = (to.dot(p) / det, dir.dot(q) / det, ac.dot(q) / det);
    (u >= -SIDE && v >= -SIDE && u + v <= 1. + SIDE && t > 0.).then_some(t)
}

/// The corners of triangle `i`.
fn corners(mesh: &TriMesh, i: usize) -> Option<[Vec3; 3]> {
    let [a, b, c] = mesh
        .triangles
        .get(i)?
        .map(|v| mesh.positions.get(v as usize).copied());
    Some([a?, b?, c?])
}

/// The volume a closed shell encloses, negative for one wound inward, about a corner of its own.
fn volume(mesh: &TriMesh, shell: &[usize]) -> f64 {
    let origin = shell.first().and_then(|&i| corners(mesh, i));
    let mut volume = Volume::new(origin.map_or(Vec3::ZERO, |[a, _, _]| a));
    for facet in shell.iter().filter_map(|&i| corners(mesh, i)) {
        volume.add(facet);
    }
    volume.value()
}

/// `shells` over the corners they use, numbered in the mesh's order.
fn part<'a>(mesh: &TriMesh, shells: impl Iterator<Item = &'a Vec<usize>>) -> Result<MeshPart> {
    let missing = || invalid("missing shell facet");
    let shells = shells
        .map(|shell| {
            shell
                .iter()
                .map(|&i| mesh.triangles.get(i).copied())
                .collect::<Option<Vec<_>>>()
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(missing)?;
    let used: BTreeSet<u32> = shells.iter().flatten().flatten().copied().collect();
    let used: Vec<u32> = used.into_iter().collect();
    let positions = used
        .iter()
        .map(|&v| mesh.positions.get(v as usize).copied())
        .collect::<Option<Vec<_>>>()
        .ok_or_else(missing)?;
    let own = |v: u32| {
        let at = used.binary_search(&v).ok()?;
        u32::try_from(at).ok()
    };
    let shells = shells
        .into_iter()
        .map(|shell| {
            shell
                .into_iter()
                .map(|[a, b, c]| Some([own(a)?, own(b)?, own(c)?]))
                .collect::<Option<Vec<_>>>()
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(missing)?;
    Ok(MeshPart { positions, shells })
}

#[cfg(test)]
#[path = "shells_tests.rs"]
mod tests;
