//! The mesher: a closed triangle mesh within a proved distance of the solid's surface, and an
//! enclosure of the solid's volume, from one pass over a uniform grid.
//!
//! The grid's edge `e` is a power of two with `4 e` at most the tolerance, and its origin a whole
//! number of edges, so every grid point and every edge midpoint is a double, and a float as long
//! as it stays within 2^23 edges of the origin (checked). An octree over the grid drops every box
//! [`Solid::box_state`] proves inside or outside; the cells left at the finest level are the
//! *unknown* cells. Each unknown cell is split into six tetrahedra around its main diagonal (the
//! Kuhn split, the same in every cell, so the faces of neighbouring cells match), each corner gets
//! its exact side ([`Solid::inside`]), and every tetrahedron with corners on both sides gets one
//! or two triangles through the midpoints of its edges that change side. A cell that gets
//! triangles is *mixed*.
//!
//! # The bound
//! - Mesh to surface: a triangle lies in a tetrahedron with an inside and an outside corner, and the
//!   segment between them crosses the surface, so every point of the triangle is within the
//!   tetrahedron's diameter, `sqrt 3 e`, of the surface.
//! - Surface to mesh: a proved box holds no point of the surface, so every surface point is in an
//!   unknown cell. The pass is accepted only when every unknown cell is in the 3 x 3 x 3 block of
//!   some mixed cell, so a surface point is within the diagonal of two cells, `2 sqrt 3 e`, of a
//!   triangle. Otherwise the grid is halved and the pass repeated.
//!
//! Both are under `4 e`, the bound reported. Coordinates are written as floats exactly, so the
//! bound holds for an STL of the mesh too.
//!
//! # Closed
//! Each corner has one side, each tetrahedron's triangles separate its inside corners from its
//! outside ones, and a face shared by two cells, or by an unknown cell and a proved box, is cut the
//! same way from both. So every edge of the mesh is used by two triangles, in opposite directions.
//! The pass checks this, and that each vertex's triangles form one fan, before it returns a mesh.
//!
//! # Volume
//! Proved-inside boxes are wholly solid, proved-outside boxes hold none, and the solid's volume
//! lies between the inside boxes' volume and that plus the unknown cells'. The unknown cells are
//! halved once more for it, within the cell budget, each half proved the same way.

use std::collections::{HashMap, HashSet};

use solidcraft_math::interval::Ivl;

use crate::field::{BoxState, Solid};
use crate::{LatticeError, LatticeMesh, Limits};

type Index = [u32; 3];

/// The deepest octree: indices and doubled indices stay within a `u32`.
const MAX_DEPTH: u32 = 29;
/// Grid indices whose doubled value is at most this keep every midpoint a float exactly.
const FLOAT_EXACT: i64 = 1 << 24;

struct Grid {
    edge: f64,
    origin: [i64; 3],
    depth: u32,
}

impl Grid {
    fn count(&self) -> u32 {
        1 << self.depth
    }

    /// The coordinate of grid line `i` on an axis: exact, the edge being a power of two.
    #[allow(clippy::cast_precision_loss)]
    fn coordinate(&self, axis: usize, i: i64) -> f64 {
        self.edge * (self.origin[axis] + i) as f64
    }

    fn point(&self, index: Index) -> [f64; 3] {
        std::array::from_fn(|axis| self.coordinate(axis, i64::from(index[axis])))
    }
}

struct Pass<'a> {
    solid: &'a Solid,
    grid: &'a Grid,
    limits: &'a Limits,
    tolerance: f64,
    signs: HashMap<Index, bool>,
    vertices: HashMap<(Index, Index), u32>,
    /// Each vertex at twice its grid position, for exact orientation tests.
    doubled: Vec<[i64; 3]>,
    positions: Vec<[f32; 3]>,
    triangles: Vec<[u32; 3]>,
}

impl Pass<'_> {
    fn sign(&mut self, corner: Index) -> Result<bool, LatticeError> {
        if let Some(&s) = self.signs.get(&corner) {
            return Ok(s);
        }
        let s = self.solid.inside(self.grid.point(corner))?;
        self.signs.insert(corner, s);
        Ok(s)
    }

    /// The vertex at the midpoint of the grid edge `a` to `b`.
    fn vertex(&mut self, a: Index, b: Index) -> Result<u32, LatticeError> {
        let key = if a < b { (a, b) } else { (b, a) };
        if let Some(&v) = self.vertices.get(&key) {
            return Ok(v);
        }
        if self.positions.len() >= self.limits.max_vertices {
            return Err(LatticeError::VertexBudget { tolerance: self.tolerance, max: self.limits.max_vertices });
        }
        let doubled: [i64; 3] = std::array::from_fn(|i| 2 * self.grid.origin[i] + i64::from(a[i]) + i64::from(b[i]));
        if doubled.iter().any(|d| d.abs() > FLOAT_EXACT) {
            return Err(LatticeError::GridRange { edge: self.grid.edge });
        }
        #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
        let position: [f32; 3] = doubled.map(|d| (0.5 * self.grid.edge * d as f64) as f32);
        let id = u32::try_from(self.positions.len()).map_err(|_| LatticeError::VertexBudget { tolerance: self.tolerance, max: self.limits.max_vertices })?;
        self.positions.push(position);
        self.doubled.push(doubled);
        self.vertices.insert(key, id);
        Ok(id)
    }

    /// Adds the triangle, wound so its normal points along `outward`.
    fn triangle(&mut self, mut t: [u32; 3], outward: [i64; 3]) -> Result<(), LatticeError> {
        let p = t.map(|v| self.doubled.get(v as usize).copied().unwrap_or_default());
        let a: [i64; 3] = std::array::from_fn(|i| p[1][i] - p[0][i]);
        let b: [i64; 3] = std::array::from_fn(|i| p[2][i] - p[0][i]);
        let n: [i64; 3] = std::array::from_fn(|i| {
            let (j, k) = ((i + 1) % 3, (i + 2) % 3);
            a[j] * b[k] - a[k] * b[j]
        });
        let dot: i64 = (0..3).map(|i| n[i] * outward[i]).sum();
        if dot == 0 {
            return Err(LatticeError::Topology("a triangle has no outward side".into()));
        }
        if dot < 0 {
            t.swap(1, 2);
        }
        self.triangles.push(t);
        Ok(())
    }

    /// Cuts the unknown cell at `index`; whether it got triangles.
    fn polygonise(&mut self, index: Index) -> Result<bool, LatticeError> {
        let corners: [Index; 8] = std::array::from_fn(|bits| std::array::from_fn(|i| index[i] + ((bits >> i) & 1) as u32));
        let mut signs = [false; 8];
        for (s, c) in signs.iter_mut().zip(corners) {
            *s = self.sign(c)?;
        }
        if signs.iter().all(|s| *s) || signs.iter().all(|s| !*s) {
            return Ok(false);
        }
        for [a, b] in [[0, 1], [0, 2], [1, 0], [1, 2], [2, 0], [2, 1]] {
            let tetra = [0usize, 1 << a, (1 << a) | (1 << b), 7];
            let inside: Vec<usize> = tetra.iter().copied().filter(|&i| signs[i]).collect();
            let outside: Vec<usize> = tetra.iter().copied().filter(|&i| !signs[i]).collect();
            if inside.is_empty() || outside.is_empty() {
                continue;
            }
            // From the inside corners' centre towards the outside corners', scaled to integers.
            let outward: [i64; 3] = std::array::from_fn(|axis| {
                let sum = |set: &[usize]| set.iter().map(|&i| i64::from(corners[i][axis])).sum::<i64>();
                #[allow(clippy::cast_possible_wrap)]
                let (ni, no) = (inside.len() as i64, outside.len() as i64);
                sum(&outside) * ni - sum(&inside) * no
            });
            match (inside.as_slice(), outside.as_slice()) {
                ([one], others) | (others, [one]) if others.len() == 3 => {
                    let v = [
                        self.vertex(corners[*one], corners[others[0]])?,
                        self.vertex(corners[*one], corners[others[1]])?,
                        self.vertex(corners[*one], corners[others[2]])?,
                    ];
                    self.triangle(v, outward)?;
                }
                ([i, j], [k, l]) => {
                    let v = [
                        self.vertex(corners[*i], corners[*k])?,
                        self.vertex(corners[*i], corners[*l])?,
                        self.vertex(corners[*j], corners[*k])?,
                        self.vertex(corners[*j], corners[*l])?,
                    ];
                    self.triangle([v[0], v[1], v[3]], outward)?;
                    self.triangle([v[0], v[3], v[2]], outward)?;
                }
                _ => return Err(LatticeError::Topology("a tetrahedron's corners did not split".into())),
            }
        }
        Ok(true)
    }
}

/// Checks that every edge is used twice in opposite directions and every vertex's triangles form
/// one fan; returns the number of connected pieces.
fn check_closed(positions: usize, triangles: &[[u32; 3]]) -> Result<usize, LatticeError> {
    let mut edges: HashMap<(u32, u32), (u32, i32)> = HashMap::with_capacity(triangles.len() * 3 / 2);
    let mut links: Vec<Vec<(u32, u32)>> = vec![Vec::new(); positions];
    for &[a, b, c] in triangles {
        for (v, x, y) in [(a, b, c), (b, c, a), (c, a, b)] {
            links.get_mut(v as usize).ok_or_else(|| LatticeError::Topology("a triangle names a missing vertex".into()))?.push((x, y));
            let (key, sense) = if v < x { ((v, x), 1) } else { ((x, v), -1) };
            let entry = edges.entry(key).or_default();
            entry.0 += 1;
            entry.1 += sense;
        }
    }
    if edges.values().any(|&(count, sense)| count != 2 || sense != 0) {
        return Err(LatticeError::Topology("an edge is open or used the same way twice".into()));
    }
    let mut parent: Vec<usize> = (0..positions).collect();
    fn root(parent: &mut [usize], mut v: usize) -> usize {
        loop {
            let p = parent.get(v).copied().unwrap_or(v);
            if p == v {
                return v;
            }
            // Path halving: point at the grandparent and step to it.
            let up = parent.get(p).copied().unwrap_or(p);
            if let Some(slot) = parent.get_mut(v) {
                *slot = up;
            }
            v = up;
        }
    }
    for (v, link) in links.iter().enumerate() {
        if link.is_empty() {
            return Err(LatticeError::Topology("a vertex is in no triangle".into()));
        }
        // The link of a vertex: each triangle gives the edge opposite it. One fan is one cycle.
        let mut next: HashMap<u32, u32> = HashMap::with_capacity(link.len());
        for &(x, y) in link {
            if next.insert(x, y).is_some() {
                return Err(LatticeError::Topology("a vertex joins two sheets".into()));
            }
        }
        let start = link.first().map(|l| l.0).unwrap_or_default();
        let (mut at, mut steps) = (start, 0usize);
        loop {
            at = *next.get(&at).ok_or_else(|| LatticeError::Topology("a vertex's fan is open".into()))?;
            steps += 1;
            if at == start || steps > link.len() {
                break;
            }
        }
        if at != start || steps != link.len() {
            return Err(LatticeError::Topology("a vertex joins two sheets".into()));
        }
        for &(x, _) in link {
            let (rv, rx) = (root(&mut parent, v), root(&mut parent, x as usize));
            if rv != rx
                && let Some(slot) = parent.get_mut(rv)
            {
                *slot = rx;
            }
        }
    }
    let pieces = (0..positions).filter(|&v| root(&mut parent, v) == v).count();
    Ok(pieces)
}

/// The most levels the volume enclosure halves the unknown cells by, past the mesh's grid.
const VOLUME_LEVELS: u32 = 1;

/// The volume enclosure: the proved-inside volume `solid`, and the unknown cells (lower corners,
/// side `side`) halved up to [`VOLUME_LEVELS`] times while `budget` boxes allow, each half again
/// proved inside, outside or unknown. Returns the enclosure and the boxes classified.
fn volume(solid: &Solid, mut boxes: Vec<[f64; 3]>, mut side: f64, mut inside: Ivl, budget: usize) -> ([f64; 2], usize) {
    let mut used = 0usize;
    for _ in 0..VOLUME_LEVELS {
        let more = boxes.len().saturating_mul(8);
        if more > budget.saturating_sub(used) {
            break;
        }
        used += more;
        let half = 0.5 * side;
        let child = Ivl::from(half) * Ivl::from(half) * Ivl::from(half);
        let mut next = Vec::with_capacity(boxes.len() * 4);
        for lo in boxes {
            for bits in 0..8u32 {
                let a: [f64; 3] = std::array::from_fn(|i| if (bits >> i) & 1 == 1 { lo[i] + half } else { lo[i] });
                let b: [f64; 3] = std::array::from_fn(|i| a[i] + half);
                match solid.box_state(a, b) {
                    BoxState::Inside => inside = inside + child,
                    BoxState::Outside => {}
                    BoxState::Unknown => next.push(a),
                }
            }
        }
        boxes = next;
        side = half;
    }
    #[allow(clippy::cast_precision_loss)]
    let unknown = Ivl::from(side) * Ivl::from(side) * Ivl::from(side) * Ivl::from(boxes.len() as f64);
    ([inside.lo.max(0.0), (inside + unknown).hi], used)
}

/// The largest power of two at most `x` (`x` positive and normal).
fn power_of_two_below(x: f64) -> f64 {
    let mut e = 1.0f64;
    while e > x {
        e *= 0.5;
    }
    while e * 2.0 <= x {
        e *= 2.0;
    }
    e
}

pub(crate) fn mesh(solid: &Solid, tolerance: f64, limits: &Limits) -> Result<LatticeMesh, LatticeError> {
    let region = solid.region;
    let edge = power_of_two_below(tolerance / 4.0);
    let mut origin = [0i64; 3];
    for (o, &lo) in origin.iter_mut().zip(&region.min) {
        let cells = (lo / edge).floor();
        if !(cells.abs() < 1e15) {
            return Err(LatticeError::GridRange { edge });
        }
        #[allow(clippy::cast_possible_truncation)]
        {
            *o = cells as i64 - 1;
        }
    }
    let mut grid = Grid { edge, origin, depth: 0 };
    while (0..3).any(|i| grid.coordinate(i, i64::from(grid.count())) <= region.max[i]) {
        grid.depth += 1;
        if grid.depth > MAX_DEPTH {
            return Err(LatticeError::GridRange { edge });
        }
    }
    let mut cells = 0usize;
    loop {
        let reach = (0..3).map(|i| (2 * (grid.origin[i] + i64::from(grid.count()))).abs().max((2 * grid.origin[i]).abs())).max().unwrap_or(0);
        if reach > FLOAT_EXACT {
            return Err(LatticeError::GridRange { edge: grid.edge });
        }
        let count = grid.count();
        let mut pending = vec![([0u32; 3], count)];
        let mut unknown = Vec::new();
        let mut solid_volume = Ivl::from(0.0);
        while let Some((index, width)) = pending.pop() {
            cells += 1;
            if cells > limits.max_cells {
                return Err(LatticeError::CellBudget { tolerance, max: limits.max_cells });
            }
            let lo = grid.point(index);
            let hi: [f64; 3] = std::array::from_fn(|i| grid.coordinate(i, i64::from(index[i]) + i64::from(width)));
            match solid.box_state(lo, hi) {
                BoxState::Outside => {}
                BoxState::Inside => {
                    let side = Ivl::from(grid.edge) * Ivl::from(f64::from(width));
                    solid_volume = solid_volume + side * side * side;
                }
                BoxState::Unknown if width == 1 => unknown.push(index),
                BoxState::Unknown => {
                    let half = width / 2;
                    for bits in 0..8u32 {
                        pending.push((std::array::from_fn(|i| index[i] + half * ((bits >> i) & 1)), half));
                    }
                }
            }
        }
        if unknown.is_empty() {
            return Err(LatticeError::Empty);
        }
        let mut pass = Pass {
            solid,
            grid: &grid,
            limits,
            tolerance,
            signs: HashMap::new(),
            vertices: HashMap::new(),
            doubled: Vec::new(),
            positions: Vec::new(),
            triangles: Vec::new(),
        };
        let mut mixed = HashSet::new();
        for &cell in &unknown {
            if pass.polygonise(cell)? {
                mixed.insert(cell);
            }
        }
        let near_mixed = |cell: &Index| {
            (-1i64..=1).any(|x| {
                (-1i64..=1).any(|y| {
                    (-1i64..=1).any(|z| {
                        let c = [i64::from(cell[0]) + x, i64::from(cell[1]) + y, i64::from(cell[2]) + z];
                        c.iter().all(|&v| (0..i64::from(count)).contains(&v))
                            && mixed.contains(&c.map(|v| u32::try_from(v).unwrap_or(u32::MAX)))
                    })
                })
            })
        };
        if !pass.triangles.is_empty() && unknown.iter().all(near_mixed) {
            let pieces = check_closed(pass.positions.len(), &pass.triangles)?;
            let boxes: Vec<[f64; 3]> = unknown.iter().map(|&c| grid.point(c)).collect();
            let (volume, used) = volume(solid, boxes, grid.edge, solid_volume, limits.max_cells.saturating_sub(cells));
            return Ok(LatticeMesh {
                positions: pass.positions,
                triangles: pass.triangles,
                deviation: 4.0 * grid.edge,
                volume,
                pieces,
                cells: cells + used,
            });
        }
        // Some surface may lie in an unknown cell far from every triangle: halve the grid.
        grid.depth += 1;
        grid.edge *= 0.5;
        grid.origin = grid.origin.map(|o| 2 * o);
        if grid.depth > MAX_DEPTH {
            return Err(LatticeError::GridRange { edge: grid.edge });
        }
    }
}
