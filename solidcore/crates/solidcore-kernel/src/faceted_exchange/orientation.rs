//! Orientation and connected shells of source triangle meshes.
//!
//! Deviations: no upstream counterpart. No recursion.

use super::mesh::{bounds_of, Bounds, Mesh, Refusal};
use crate::mesh_reduce::volume::winding_number;
use crate::Vec3;
use std::collections::{BTreeMap, HashMap};

type Tri = [u32; 3];
type P = [f64; 3];

fn vertices(points: &[P], [a, b, c]: Tri) -> Result<[Vec3; 3], Refusal> {
    let get = |i: u32| {
        points
            .get(i as usize)
            .copied()
            .map(Vec3::from)
            .ok_or(Refusal::Invalid)
    };
    Ok([get(a)?, get(b)?, get(c)?])
}

fn edges([a, b, c]: Tri) -> [(u32, u32); 3] {
    [(a, b), (b, c), (c, a)]
}

fn reverse([a, b, c]: Tri) -> Tri {
    [a, c, b]
}

/// Orient each edge-connected sheet consistently. Only a closed component is
/// flipped as a whole; the sign of the volume of an open sheet is not meaningful.
pub fn orient(points: &[P], triangles: &mut [Tri]) -> Result<(), Refusal> {
    if !points.iter().flatten().all(|c| c.is_finite()) {
        return Err(Refusal::Invalid);
    }
    let key = |(a, b): (u32, u32)| (a.min(b), a.max(b));
    let mut uses: BTreeMap<_, Vec<usize>> = BTreeMap::new();
    for (i, &tri) in triangles.iter().enumerate() {
        vertices(points, tri)?;
        for edge in edges(tri) {
            uses.entry(key(edge)).or_default().push(i);
        }
    }
    let mut seen = vec![false; triangles.len()];
    for start in 0..triangles.len() {
        if std::mem::replace(seen.get_mut(start).ok_or(Refusal::Invalid)?, true) {
            continue;
        }
        let mut stack = vec![start];
        let mut members = Vec::new();
        let mut closed = true;
        while let Some(at) = stack.pop() {
            members.push(at);
            for edge in edges(*triangles.get(at).ok_or(Refusal::Invalid)?) {
                let Some(&[one, other]) = uses.get(&key(edge)).map(Vec::as_slice) else {
                    closed = false;
                    continue;
                };
                let next = if one == at { other } else { one };
                if std::mem::replace(seen.get_mut(next).ok_or(Refusal::Invalid)?, true) {
                    continue;
                }
                let n = triangles.get_mut(next).ok_or(Refusal::Invalid)?;
                if edges(*n).contains(&edge) {
                    *n = reverse(*n);
                }
                stack.push(next);
            }
        }
        if closed {
            // Use source order both for choosing the reference point and summing.
            members.sort_unstable();
            let mut origin = None;
            let mut volume = 0.;
            for &i in &members {
                let [a, b, c] = vertices(points, *triangles.get(i).ok_or(Refusal::Invalid)?)?;
                let o = *origin.get_or_insert(a);
                volume += (a - o).dot((b - o).cross(c - o));
            }
            if volume < 0. {
                for i in members {
                    let t = triangles.get_mut(i).ok_or(Refusal::Invalid)?;
                    *t = reverse(*t);
                }
            }
        }
    }
    Ok(())
}

/// Whether exactly coincident corners form a closed, consistently oriented mesh.
pub fn shown_closed(mesh: &Mesh) -> bool {
    let mut ids: HashMap<[u64; 3], u32> = HashMap::with_capacity(mesh.positions.len());
    let mut ways: HashMap<(u32, u32), (u32, i32)> =
        HashMap::with_capacity(mesh.triangles.len() * 2);
    for t in &mesh.triangles {
        let mut c = [0; 3];
        for (slot, i) in c.iter_mut().zip(t) {
            let Some(p) = mesh.positions.get(*i as usize) else {
                return false;
            };
            let next = ids.len() as u32;
            *slot = *ids.entry(p.map(|x| (x + 0.0).to_bits())).or_insert(next);
        }
        for (a, b) in edges(c) {
            let way = ways.entry((a.min(b), a.max(b))).or_default();
            way.0 += 1;
            way.1 += if a < b { 1 } else { -1 };
        }
    }
    !ways.is_empty() && ways.values().all(|(count, net)| *count == 2 && *net == 0)
}

fn root(group: &mut [usize], mut i: usize) -> usize {
    loop {
        let Some(&parent) = group.get(i) else {
            return i;
        };
        if parent == i {
            return i;
        }
        let grand = group.get(parent).copied().unwrap_or(parent);
        if let Some(slot) = group.get_mut(i) {
            *slot = grand;
        }
        i = grand;
    }
}

fn unite(group: &mut [usize], a: usize, b: usize) {
    let (a, b) = (root(group, a), root(group, b));
    if let Some(slot) = group.get_mut(a.max(b)) {
        *slot = a.min(b);
    }
}

fn exactly_welded(mesh: &Mesh) -> Mesh {
    let mut ids: HashMap<[u64; 3], u32> = HashMap::with_capacity(mesh.positions.len());
    let mut out = Mesh::default();
    for t in &mesh.triangles {
        let mut corners = [0; 3];
        for (slot, i) in corners.iter_mut().zip(t) {
            let Some(p) = mesh.positions.get(*i as usize).copied() else {
                return mesh.clone();
            };
            *slot = *ids
                .entry(p.map(|x| (x + 0.0).to_bits()))
                .or_insert_with(|| {
                    out.positions.push(p);
                    out.positions.len() as u32 - 1
                });
        }
        out.triangles.push(corners);
    }
    out
}

/// Closed pieces connected over exactly equal corners. An open mesh comes back whole.
pub fn islands(mesh: &Mesh) -> Vec<Mesh> {
    if !shown_closed(mesh) {
        return vec![mesh.clone()];
    }
    let mut ids: HashMap<[u64; 3], usize> = HashMap::with_capacity(mesh.positions.len());
    let corner: Vec<usize> = mesh
        .positions
        .iter()
        .map(|p| {
            let next = ids.len();
            *ids.entry(p.map(|x| (x + 0.0).to_bits())).or_insert(next)
        })
        .collect();
    let mut group: Vec<usize> = (0..ids.len()).collect();
    let of = |i: u32| corner.get(i as usize).copied().unwrap_or(0);
    for t in &mesh.triangles {
        for (a, b) in [(t[0], t[1]), (t[1], t[2])] {
            unite(&mut group, of(a), of(b));
        }
    }
    let mut pieces: BTreeMap<usize, Mesh> = BTreeMap::new();
    for t in &mesh.triangles {
        let piece = pieces.entry(root(&mut group, of(t[0]))).or_default();
        let corners: Vec<P> = t
            .iter()
            .filter_map(|i| mesh.positions.get(*i as usize).copied())
            .collect();
        if corners.len() == 3 {
            piece.push_face(&corners, &[[0, 1, 2]]);
        }
    }
    pieces
        .into_values()
        .map(|piece| exactly_welded(&piece))
        .collect()
}

/// Assign inward shells to the smallest enclosing outward shell, using only referenced
/// corners. A separate inside-out solid is not a void.
pub fn cavity_owners(shells: &[Mesh]) -> Result<Vec<Option<usize>>, Refusal> {
    let mut owners = vec![None; shells.len()];
    if shells.len() < 2 {
        return Ok(owners);
    }
    let volumes: Vec<f64> = shells.iter().map(Mesh::volume_mm3).collect();
    if !volumes.iter().any(|v| *v < 0.0) {
        return Ok(owners);
    }
    let bounds: Vec<Option<Bounds>> = shells
        .iter()
        .map(|shell| {
            bounds_of(
                shell
                    .triangles
                    .iter()
                    .flatten()
                    .filter_map(|&i| shell.positions.get(i as usize).copied()),
            )
        })
        .collect();
    let mut positive: Vec<(f64, usize)> = volumes
        .iter()
        .enumerate()
        .filter(|(_, v)| **v > 0.0)
        .map(|(i, v)| (*v, i))
        .collect();
    positive.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut solids: Vec<Option<Vec<[Vec3; 3]>>> = vec![None; shells.len()];
    let holes = volumes
        .iter()
        .enumerate()
        .zip(owners.iter_mut())
        .filter(|((_, v), _)| **v < 0.0);
    for ((hole, &volume), owner) in holes {
        let (Some(Some((a, b))), Some(corner)) = (
            bounds.get(hole),
            shells.get(hole).and_then(|shell| {
                shell
                    .triangles
                    .first()
                    .and_then(|t| shell.positions.get(t[0] as usize))
            }),
        ) else {
            continue;
        };
        for &(size, i) in &positive {
            let (Some(Some((lo, hi))), Some(shell), Some(solid)) =
                (bounds.get(i), shells.get(i), solids.get_mut(i))
            else {
                continue;
            };
            let fits = lo
                .iter()
                .zip(hi)
                .zip(a.iter().zip(b))
                .all(|((lo, hi), (a, b))| lo <= a && b <= hi);
            if size <= -volume || !fits {
                continue;
            }
            if solid.is_none() {
                *solid = Some(solid_triangles(shell)?);
            }
            let triangles = solid.as_deref().unwrap_or_default();
            if winding_number(triangles.iter().copied(), Vec3::from(*corner)).abs() > 0.5 {
                *owner = Some(i);
                break;
            }
        }
    }
    Ok(owners)
}

fn solid_triangles(shell: &Mesh) -> Result<Vec<[Vec3; 3]>, Refusal> {
    shell
        .triangles
        .iter()
        .map(|t| {
            let [Some(a), Some(b), Some(c)] = t.map(|i| shell.positions.get(i as usize).copied())
            else {
                return Err(Refusal::Invalid);
            };
            if ![a, b, c].iter().flatten().all(|x| x.is_finite()) {
                return Err(Refusal::Invalid);
            }
            Ok([a, b, c].map(Vec3::from))
        })
        .collect()
}

/// Orient a welded boundary out of its material, preserving owned cavities and turning
/// separate inside-out solids. Open sheets use the same orientation as [`orient`].
pub fn outward(mesh: &Mesh) -> Result<Mesh, Refusal> {
    let mut mesh = mesh.clone();
    mesh.weld()?;
    let shells = islands(&mesh);
    let owners = cavity_owners(&shells)?;
    if owners.iter().any(Option::is_some) {
        let mut boundary = Mesh::default();
        for (mut shell, owner) in shells.into_iter().zip(owners) {
            if owner.is_none() && shell.volume_mm3() < 0.0 {
                shell.turn_inside_out();
            }
            boundary.append(&shell);
        }
        return Ok(boundary);
    }
    orient(&mesh.positions, &mut mesh.triangles)?;
    Ok(mesh)
}
