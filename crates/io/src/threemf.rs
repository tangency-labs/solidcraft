//! 3MF (3D Manufacturing Format, Core specification 1.3) packages: a zip with
//! `[Content_Types].xml`, `_rels/.rels` and the model part `3D/3dmodel.model`.
//!
//! Writing: one mesh object per body (shared vertices, outward winding), named after the body,
//! one build item each, colours as base materials. A body that is another one moved ([`MeshCopy`])
//! is an object that places the other's mesh with a component transform. Objects with face tags
//! also carry, per triangle, the B-rep face it lies on (`ft:face`, SolidCraft's face-tag
//! namespace; spec: docs/formats/3mf-face-tags.md) and are written at full `f64`
//! precision so the receiver gets the tessellation exactly. Reading: every build item becomes one mesh
//! (components flattened with their transforms), converted to millimetres. Components and build
//! items may name an object in another model part of the package (`p:path`, the 3MF Production
//! extension, which slicers use for multi-part projects); those parts are read too. A body's
//! colour comes from base materials or from a colour group (the Materials extension). Only the root
//! model's build counts (readers must ignore the others), and a part that can't be read fails
//! only the placements that need it. Bodies are named after their objects; a slicer project whose
//! objects have no name in the model names them in its settings (Bambu Studio's
//! `Metadata/model_settings.config`), and those names are used. Packages are untrusted: sizes,
//! entry counts, model parts, mesh sizes and component nesting are capped.
//!
//! Written into a slicer project ([`SlicerProject`], #34951): the design's objects with the print
//! settings of a Bambu Studio or OrcaSlicer project, so the slicer opens the file as its own project
//! with the printer, filament and process it was saved with.

use solidcraft_geom::prelude::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::io::{Cursor, Read, Write};

use cad_values::Vec3;
use quick_xml::Reader;
use quick_xml::events::attributes::Attribute;
use quick_xml::events::{BytesStart, Event};

use crate::design::deflate;
use crate::{IoError, Result};

/// Largest 3MF file we read by default. The limit in force is the one for STEP and import files,
/// which Preferences raise (#14548).
pub const MAX_3MF_BYTES: usize = 512 << 20;
/// Largest uncompressed part we read (zip bombs stop here).
const MAX_PART: u64 = 1 << 30;
const MAX_ENTRIES: usize = 10_000;
/// Most vertices or triangles in one file.
const MAX_ELEMENTS: usize = 20_000_000;
/// The most different triangle property attributes held while one object is read: past this many,
/// its triangles are not said to show one colour.
const MAX_PROPS: usize = 256;
/// A placement can require an object definition, a component reference and a
/// build item. Bound the model records across all parts before flattening.
const MAX_MODEL_RECORDS: usize = 3 * solidcraft_doc::MAX_PLACEMENTS;
const MAX_COMPONENT_DEPTH: usize = 16;
const MAX_XML_DEPTH: usize = 256;
/// A number in a transform reaches less than this.
const MAX_TRANSFORM: f64 = 1e12;

const CORE_NS: &str = "http://schemas.microsoft.com/3dmanufacturing/core/2015/02";
const MODEL_REL: &str = "http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel";
/// SolidCraft's face-tag namespace, version 1: `ft:face` on triangles, `ft:faces` on objects
/// (docs/formats/3mf-face-tags.md).
pub const FACE_TAGS_NS: &str = "https://github.com/bherbruck/solidcraft/formats/3mf-face-tags/2026/10";

/// A named triangle mesh (millimetres, counter-clockwise seen from outside).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshObject {
    pub name: String,
    pub positions: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
    /// Optional shading normals at triangle corners; independent of welded geometry.
    pub corner_normals: Vec<[Vec3; 3]>,
    pub color: Option<[f32; 3]>,
    /// 0 = opaque, 1 = invisible (written as the colour's alpha).
    pub transparency: f32,
    /// Colours of their own for some triangles (faces with appearances): colour 0..1 and
    /// transparency; `tri_looks` gives each triangle's entry + 1 (0: the object's own), and is
    /// empty when no triangle has one.
    pub looks: Vec<([f32; 3], f32)>,
    pub tri_looks: Vec<u32>,
    /// The B-rep face each triangle lies on, or empty for no face tags. A tagged object is
    /// written with exact (`f64`) coordinates.
    pub tri_faces: Vec<u32>,
    /// Number of B-rep faces (written as `ft:faces` when the object is tagged).
    pub faces: u32,
    /// Vertex index pairs the reader marked as fan diagonals: sides its polygon fan split
    /// added inside a face (an OBJ's `f` with more than three corners). The viewport keeps
    /// them out of the drawn edges; the 3MF writer leaves them out (a triangle file has
    /// nothing to mark).
    pub fan_diagonals: Vec<[u32; 2]>,
}

impl MeshObject {
    fn tagged(&self) -> bool {
        !self.tri_faces.is_empty()
    }

    /// No colour, see-through or face look of its own.
    fn plain(&self) -> bool {
        self.color.is_none() && self.transparency <= 0.0 && self.looks.is_empty()
    }
}

/// An object written as another object's mesh, moved ([`write_3mf_placed`]).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MeshCopy {
    /// The index of the object whose mesh it is, which is no copy itself.
    pub of: usize,
    /// The rigid motion from that object to this one, as 3MF writes a transform.
    pub transform: [f64; 12],
}

impl MeshCopy {
    /// Object `of` moved by the column-major matrix `m`. `None` when `m` is no rotation and
    /// translation: slicers differ in how they read a mirroring transform, so a mirrored body
    /// keeps a mesh of its own.
    pub(crate) fn new(of: usize, m: &solidcraft_doc::Mat) -> Option<Self> {
        // Moving no mesh at all only asks whether the matrix is a rigid motion.
        solidcraft_kernel::placed_mesh(&solidcraft_geom::Mesh::default(), m)?;
        let [x, y, z, t] = m;
        // `+ 0.0` turns -0 into 0.
        let transform = [x[0], x[1], x[2], y[0], y[1], y[2], z[0], z[1], z[2], t[0], t[1], t[2]].map(|v| v + 0.0);
        transform.iter().all(|v| v.abs() < MAX_TRANSFORM).then_some(MeshCopy { of, transform })
    }

    /// The component that places the mesh, its numbers in the shortest form that reads back exactly.
    fn component(&self) -> String {
        let t = self.transform.map(|v| v.to_string()).join(" ");
        format!("    <component objectid=\"{}\" transform=\"{t}\"/>\n", self.of + 2)
    }
}

fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&apos;"),
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => o.push(c),
        }
    }
    o
}

/// A triangle as written: its vertices, its colour entry (0: the object's own) and its face.
struct Tri {
    v: [u32; 3],
    look: u32,
    face: u32,
}

/// Shared vertices, merged at the precision they are written in (single, or double for tagged
/// objects), and non-degenerate triangles.
fn indexed(m: &MeshObject) -> (Vec<[f64; 3]>, Vec<Tri>) {
    let exact = m.tagged();
    let mut map = cad_geom::hash::BitsMap::<[u64; 3], u32>::with_capacity_and_hasher(m.positions.len(), Default::default());
    let mut verts: Vec<[f64; 3]> = Vec::new();
    let mut remap = Vec::with_capacity(m.positions.len());
    for p in &m.positions {
        // `+ 0.0` turns -0 into 0, so both merge.
        let v = if exact { [p.x + 0.0, p.y + 0.0, p.z + 0.0] } else { [p.x as f32 as f64 + 0.0, p.y as f32 as f64 + 0.0, p.z as f32 as f64 + 0.0] };
        let key = v.map(f64::to_bits);
        let next = u32::try_from(verts.len()).unwrap_or(u32::MAX);
        let i = *map.entry(key).or_insert_with(|| {
            verts.push(v);
            next
        });
        remap.push(i);
    }
    let tris = m
        .triangles
        .iter()
        .enumerate()
        .filter_map(|(k, t)| {
            let (a, b, c) = (*remap.get(t[0] as usize)?, *remap.get(t[1] as usize)?, *remap.get(t[2] as usize)?);
            (a != b && b != c && c != a).then(|| Tri {
                v: [a, b, c],
                look: m.tri_looks.get(k).copied().unwrap_or(0),
                face: m.tri_faces.get(k).copied().unwrap_or(0),
            })
        })
        .collect();
    (verts, tris)
}

/// Make a tessellation watertight: merge vertices closer than `eps` (or bit-equal vertices
/// including `-0.0` / `+0.0` when `eps <= 0.0` or non-finite) and split triangles at vertices
/// lying on their open sides (T-junctions between separately meshed faces, when `eps` is finite
/// and positive).
pub fn weld(positions: &[Vec3], triangles: &[[u32; 3]], eps: f64) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let (v, t, _) = weld_tagged(positions, triangles, &[], eps);
    (v, t)
}

/// [`weld`] keeping a tag per triangle (pieces of a split triangle keep its tag; missing tags
/// are 0).
pub fn weld_tagged(positions: &[Vec3], triangles: &[[u32; 3]], tags: &[u32], eps: f64) -> (Vec<Vec3>, Vec<[u32; 3]>, Vec<u32>) {
    let (verts, tris, tags, _) = weld_tagged_lines(positions, triangles, tags, eps, &[]);
    (verts, tris, tags)
}

/// [`weld_tagged`], and each of `lines` (polylines on the mesh, such as its B-rep edges) as the
/// welded vertices along it, in order, the vertices T-junction splits put on its sides included.
/// A line with a point no vertex is welded to is empty.
pub fn weld_tagged_lines(
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    tags: &[u32],
    eps: f64,
    lines: &[Vec<Vec3>],
) -> (Vec<Vec3>, Vec<[u32; 3]>, Vec<u32>, Vec<Vec<u32>>) {
    let is_finite = |p: Vec3| p.x.is_finite() && p.y.is_finite() && p.z.is_finite();
    let origin = positions.iter().copied().find(|&p| is_finite(p)).unwrap_or(Vec3::ZERO);
    const MAX_CELL: f64 = 4.5e18;
    let scaled = |p: Vec3, limit: f64| -> Option<[f64; 3]> {
        let d = p - origin;
        let q = [d.x / eps, d.y / eps, d.z / eps];
        q.into_iter().all(|c| c.is_finite() && c.abs() < limit).then_some(q)
    };
    let spatial = eps.is_finite() && eps > 0.0 && positions.iter().all(|&p| !is_finite(p) || scaled(p, MAX_CELL).is_some());
    let mut verts: Vec<Vec3> = Vec::new();
    let mut remap = Vec::with_capacity(positions.len());
    let mut paths: Vec<Vec<u32>>;
    if spatial {
        // Merge on a mesh-local grid of cell `eps` so large world translations cannot saturate `i64`.
        let mut grid: HashMap<[i64; 3], Vec<u32>> = HashMap::new();
        for p in positions {
            let Some(q) = scaled(*p, MAX_CELL) else {
                let i = u32::try_from(verts.len()).unwrap_or(u32::MAX);
                verts.push(*p);
                remap.push(i);
                continue;
            };
            let c = [q[0].round() as i64, q[1].round() as i64, q[2].round() as i64];
            let mut found = None;
            'search: for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        for &i in grid.get(&[c[0].saturating_add(dx), c[1].saturating_add(dy), c[2].saturating_add(dz)]).into_iter().flatten() {
                            if verts.get(i as usize).is_some_and(|q| q.dist(*p) <= eps) {
                                found = Some(i);
                                break 'search;
                            }
                        }
                    }
                }
            }
            let i = match found {
                Some(i) => i,
                None => {
                    let i = u32::try_from(verts.len()).unwrap_or(u32::MAX);
                    verts.push(*p);
                    grid.entry(c).or_default().push(i);
                    i
                }
            };
            remap.push(i);
        }
        // The lines' points: the vertex each was welded to.
        let find = |p: &Vec3| -> Option<u32> {
            let q = scaled(*p, MAX_CELL + 2.0)?;
            let c = [q[0].round() as i64, q[1].round() as i64, q[2].round() as i64];
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        for &i in grid.get(&[c[0].saturating_add(dx), c[1].saturating_add(dy), c[2].saturating_add(dz)]).into_iter().flatten() {
                            if verts.get(i as usize).is_some_and(|q| q.dist(*p) <= eps) {
                                return Some(i);
                            }
                        }
                    }
                }
            }
            None
        };
        paths = lines.iter().map(|l| l.iter().map(find).collect::<Option<Vec<u32>>>().unwrap_or_default()).collect();
    } else {
        // Exact bit-equality merge (`+ 0.0` normalizes -0.0 to 0.0).
        let key = |p: Vec3| [(p.x + 0.0).to_bits(), (p.y + 0.0).to_bits(), (p.z + 0.0).to_bits()];
        let mut seen: HashMap<[u64; 3], u32> = HashMap::with_capacity(positions.len());
        for p in positions {
            let next = u32::try_from(verts.len()).unwrap_or(u32::MAX);
            let i = *seen.entry(key(*p)).or_insert_with(|| {
                verts.push(*p);
                next
            });
            remap.push(i);
        }
        paths = lines.iter().map(|l| l.iter().map(|p| seen.get(&key(*p)).copied()).collect::<Option<Vec<u32>>>().unwrap_or_default()).collect();
    }
    for path in &mut paths {
        path.dedup();
    }
    // Every split side, with the vertices put on it (from its start).
    let mut split_sides: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
    let (tris, tags): (Vec<[u32; 3]>, Vec<u32>) = triangles
        .iter()
        .enumerate()
        .filter_map(|(k, t)| {
            let (a, b, c) = (*remap.get(t[0] as usize)?, *remap.get(t[1] as usize)?, *remap.get(t[2] as usize)?);
            (a != b && b != c && c != a).then_some(([a, b, c], tags.get(k).copied().unwrap_or(0)))
        })
        .unzip();
    // Folds first: while one is there its sides look matched, so a surface side running along
    // it would not be split at the vertices on it and would stay open once the fold goes.
    let (mut tris, mut tags) = cancel_folds(tris, tags);
    // T-junctions: split open sides at open-side vertices lying on them.
    if spatial {
        for pass in 0..8 {
            // A split can make a fold too (a piece of a split triangle on the same vertices as another,
            // the other way round): drop it before the next search, for the same reason as above.
            if pass > 0 {
                (tris, tags) = cancel_folds(tris, tags);
            }
            let mut half: HashMap<(u32, u32), (usize, u32)> = HashMap::new();
            for t in &tris {
                for (a, b, opp) in [(t[0], t[1], t[2]), (t[1], t[2], t[0]), (t[2], t[0], t[1])] {
                    let entry = half.entry((a, b)).or_insert((0, opp));
                    entry.0 += 1;
                }
            }
            let open: Vec<(u32, u32)> = half.keys().filter(|(a, b)| !half.contains_key(&(*b, *a))).copied().collect();
            if open.is_empty() || open.len() > 200_000 {
                break;
            }
            let mut cand: Vec<u32> = open.iter().flat_map(|(a, b)| [*a, *b]).collect();
            cand.sort_unstable();
            cand.dedup();
            let near = SideGrid::new(&cand, &verts, &open, eps);
            let mut around = Vec::new();
            // Vertices on each open side, ordered from its start.
            let mut splits: HashMap<(u32, u32), Vec<(f64, u32)>> = HashMap::new();
            for &(a, b) in &open {
                let (Some(pa), Some(pb)) = (verts.get(a as usize), verts.get(b as usize)) else { continue };
                let d = *pb - *pa;
                let l2 = d.dot(d);
                if !(l2 > 0.0) {
                    continue;
                }
                // The open-side vertices near the side, in the order of `cand`; all of them when the
                // grid cannot narrow it down. Exclude the owning triangle's opposite corner.
                let single_opp = half.get(&(a, b)).and_then(|&(count, opp)| (count == 1).then_some(opp));
                let looked = near.as_ref().is_some_and(|g| g.around(*pa, *pb, cand.len(), &mut around));
                let mut on: Vec<(f64, u32)> = if looked { around.as_slice() } else { cand.as_slice() }
                    .iter()
                    .filter(|v| **v != a && **v != b && Some(**v) != single_opp)
                    .filter_map(|v| {
                        let p = *verts.get(*v as usize)?;
                        let t = (p - *pa).dot(d) / l2;
                        (t > 1e-9 && t < 1.0 - 1e-9 && (*pa + d * t).dist(p) <= eps * 4.0).then_some((t, *v))
                    })
                    .collect();
                if !on.is_empty() {
                    on.sort_by(|x, y| x.0.total_cmp(&y.0));
                    splits.insert((a, b), on);
                }
            }
            if splits.is_empty() {
                break;
            }
            for (side, on) in &splits {
                split_sides.insert(*side, on.iter().map(|(_, v)| *v).collect());
            }
            let mut next = Vec::with_capacity(tris.len() + splits.len() * 2);
            let mut next_tags = Vec::with_capacity(next.capacity());
            for (t, tag) in tris.iter().zip(&tags) {
                // Rotate so the split side (if any) is (t0, t1); split one side per pass.
                let rot = [[t[0], t[1], t[2]], [t[1], t[2], t[0]], [t[2], t[0], t[1]]];
                match rot.iter().find_map(|r| splits.get(&(r[0], r[1])).filter(|s| s.iter().any(|(_, v)| *v != r[2])).map(|s| (r, s))) {
                    Some((r, s)) => {
                        let mut prev = r[0];
                        for (_, v) in s {
                            if prev != *v && *v != r[2] && r[2] != prev {
                                next.push([prev, *v, r[2]]);
                                next_tags.push(*tag);
                                prev = *v;
                            }
                        }
                        if prev != r[1] && r[1] != r[2] && r[2] != prev {
                            next.push([prev, r[1], r[2]]);
                            next_tags.push(*tag);
                        }
                    }
                    None => {
                        next.push(*t);
                        next_tags.push(*tag);
                    }
                }
            }
            tris = next;
            tags = next_tags;
        }
        (tris, tags) = cancel_folds(tris, tags);
        if !split_sides.is_empty() {
            for path in &mut paths {
                *path = expand_splits(path, &split_sides);
            }
        }
    }
    (verts, tris, tags, paths)
}

/// `path` with the vertices splits put on its sides (either way round) inserted, splits of
/// splits too (each pass of [`weld_tagged_lines`] splits a side at most once more).
fn expand_splits(path: &[u32], splits: &HashMap<(u32, u32), Vec<u32>>) -> Vec<u32> {
    let mut out: Vec<u32> = path.to_vec();
    for _ in 0..8 {
        let mut next = Vec::with_capacity(out.len());
        let mut changed = false;
        for (k, v) in out.iter().enumerate() {
            if let Some(prev) = k.checked_sub(1).and_then(|k| out.get(k)) {
                if let Some(on) = splits.get(&(*prev, *v)) {
                    next.extend(on.iter().copied());
                    changed = true;
                } else if let Some(on) = splits.get(&(*v, *prev)) {
                    next.extend(on.iter().rev().copied());
                    changed = true;
                }
            }
            next.push(*v);
        }
        out = next;
        if !changed {
            break;
        }
    }
    out
}

/// Drops each pair of triangles on the same three vertices that run opposite ways: a fold of no
/// area, left where welding collapsed a face's sliver triangles (thinner than the weld distance)
/// onto their neighbours. Each side of the pair is then used once more each way than the surface
/// needs, so the mesh is not manifold there; without the pair every side keeps one use each way.
/// Copies running the same way are kept: dropping one of them could open the mesh.
fn cancel_folds(tris: Vec<[u32; 3]>, tags: Vec<u32>) -> (Vec<[u32; 3]>, Vec<u32>) {
    let key = |t: &[u32; 3]| {
        let mut k = *t;
        k.sort_unstable();
        k
    };
    // The same cycle (one way round) whatever corner it starts at.
    let turn = |t: &[u32; 3]| {
        let mut r = *t;
        let first = r.iter().enumerate().min_by_key(|(_, v)| **v).map_or(0, |(i, _)| i);
        r.rotate_left(first);
        r
    };
    let mut by: HashMap<[u32; 3], Vec<usize>> = HashMap::new();
    for (i, t) in tris.iter().enumerate() {
        by.entry(key(t)).or_default().push(i);
    }
    let mut dropped = vec![false; tris.len()];
    let mut any = false;
    for group in by.values().filter(|g| g.len() > 1) {
        let Some(&first) = group.first() else { continue };
        let Some(one_way) = tris.get(first).map(turn) else { continue };
        let (fwd, back): (Vec<usize>, Vec<usize>) = group.iter().partition(|&&i| tris.get(i).map(turn) == Some(one_way));
        // Paired from the last ones, so where a surface triangle and a fold share vertices the
        // first one (the surface's, meshed before) is kept in its place.
        for (a, b) in fwd.iter().rev().zip(back.iter().rev()) {
            for i in [*a, *b] {
                if let Some(d) = dropped.get_mut(i) {
                    *d = true;
                    any = true;
                }
            }
        }
    }
    if !any {
        return (tris, tags);
    }
    let keep = |i: usize| !dropped.get(i).copied().unwrap_or(false);
    let tags = if tags.len() == tris.len() { tags.into_iter().enumerate().filter(|(i, _)| keep(*i)).map(|(_, t)| t).collect() } else { tags };
    let tris = tris.into_iter().enumerate().filter(|(i, _)| keep(*i)).map(|(_, t)| t).collect();
    (tris, tags)
}

/// The vertices of open sides binned on a grid, so the search for the vertices lying on a side
/// looks only in the cells around it rather than at every open-side vertex: on a finely meshed
/// body there are tens of thousands of open sides, and comparing each with every vertex took
/// seconds to minutes.
///
/// A vertex found is one the full search could find (within `4 * eps` of the side, between its
/// ends), so a side's box widened by more than that and its rounding holds all of them; the
/// vertices come out in ascending order, as the full search goes through them, so the splits
/// are the same, in the same order.
struct SideGrid {
    /// The edge of a cell: the mean length of the open sides, so a side spans a few cells.
    size: f64,
    /// The weld distance; a vertex on a side lies within `4 * eps` of it.
    eps: f64,
    cells: HashMap<[i64; 3], Vec<u32>>,
}

impl SideGrid {
    /// The grid of `cand` (ascending vertex indices); `None` when the sides have no usable
    /// length (then every side looks at every vertex, as before).
    fn new(cand: &[u32], verts: &[Vec3], open: &[(u32, u32)], eps: f64) -> Option<SideGrid> {
        let lengths: Vec<f64> =
            open.iter().filter_map(|(a, b)| Some(verts.get(*a as usize)?.dist(*verts.get(*b as usize)?))).filter(|l| l.is_finite()).collect();
        let mean = lengths.iter().sum::<f64>() / lengths.len().max(1) as f64;
        let size = mean.max(eps * 8.0);
        if !(size.is_finite() && size > 0.0) {
            return None;
        }
        let mut grid = SideGrid { size, eps, cells: HashMap::new() };
        for &v in cand {
            // A vertex that is not finite never lies on a finite side (its projection is NaN or
            // infinite), so it is left out of the grid.
            let Some(p) = verts.get(v as usize).copied().filter(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) else { continue };
            grid.cells.entry(grid.cell(p)).or_default().push(v);
        }
        Some(grid)
    }

    /// The cell of a point. Saturating casts keep the order of the coordinates, so a point
    /// inside a box falls in a cell between the cells of the box's corners.
    fn cell(&self, p: Vec3) -> [i64; 3] {
        [(p.x / self.size).floor() as i64, (p.y / self.size).floor() as i64, (p.z / self.size).floor() as i64]
    }

    /// The vertices in the cells around the side from `a` to `b`, ascending, into `out`. False
    /// when the side is not finite or its box covers more than `most` cells: looking at every
    /// vertex is then no slower.
    fn around(&self, a: Vec3, b: Vec3, most: usize, out: &mut Vec<u32>) -> bool {
        out.clear();
        let (lo, hi) = (a.min(b), a.max(b));
        let big = [lo.x, lo.y, lo.z, hi.x, hi.y, hi.z].iter().fold(0.0_f64, |m, x| m.max(x.abs()));
        // Twice the reach of `4 * eps`, plus far more than the rounding of the coordinates.
        let reach = 8.0 * self.eps + big * 1e-9;
        if !(big.is_finite() && reach.is_finite()) {
            return false;
        }
        let r = Vec3::new(reach, reach, reach);
        let (c0, c1) = (self.cell(lo - r), self.cell(hi + r));
        let span = |k: usize| i128::from(c1[k]) - i128::from(c0[k]) + 1;
        if span(0) * span(1) * span(2) > most as i128 {
            return false;
        }
        for x in c0[0]..=c1[0] {
            for y in c0[1]..=c1[1] {
                for z in c0[2]..=c1[2] {
                    out.extend(self.cells.get(&[x, y, z]).into_iter().flatten());
                }
            }
        }
        out.sort_unstable();
        true
    }
}

/// The model part's XML.
pub fn model_xml(objects: &[MeshObject]) -> String {
    model_xml_with(objects, &[])
}

/// The model part's XML with model metadata after `Application`: (3MF metadata name, such as
/// `Title` or `Designer`, and its text).
pub fn model_xml_with(objects: &[MeshObject], metadata: &[(&str, &str)]) -> String {
    model_xml_parts(objects, &[], metadata)
}

/// Vertices or triangles one thread writes at a time ([`write_lines`]).
const LINES: usize = 1 << 14;
/// The most threads that write one mesh.
const LINE_THREADS: usize = 16;

/// Appends what `line` writes for each of `items`, in their order: a large mesh's on several
/// threads, with the same text as on one.
fn write_lines<T: Sync>(x: &mut String, items: &[T], line: impl Fn(&mut String, &T) + Sync) {
    let run = |out: &mut String, items: &[T]| items.iter().for_each(|item| line(out, item));
    if items.len() <= 2 * LINES {
        return run(x, items);
    }
    let pieces: Vec<&[T]> = items.chunks(LINES).collect();
    let written = solidcraft_kernel::map_on_threads(&pieces, LINE_THREADS, |piece| {
        // About what a vertex's or a triangle's line takes.
        let mut out = String::with_capacity(piece.len() * 64);
        run(&mut out, piece);
        out
    });
    x.reserve(written.iter().flatten().map(String::len).sum());
    for (piece, text) in pieces.iter().zip(written) {
        match text {
            Some(text) => x.push_str(&text),
            // A thread that failed leaves its lines to this one.
            None => run(x, piece),
        }
    }
}

/// How [`model_xml_parts_as`] writes a part (two or more objects that go together).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PartsAs {
    /// One object whose `<components>` are the meshes of its objects (#8139): a reader that
    /// keeps an object's components together keeps them as parts of one object.
    #[default]
    Components,
    /// One object with one mesh that holds the triangles of each of its objects, each object
    /// indexed on its own so it stays a closed shell of its own, and its triangles keep its
    /// colour (#28199). Every slicer places such an object as one, where SuperSlicer
    /// 2.7.62 splits an object with components into its parts and drops each onto the bed,
    /// so a body that stood above or beside another ends up inside it. A part with a face
    /// tagged object is written as components: one mesh has one face numbering.
    OneMesh,
}

/// [`model_xml_parts_as`] with its parts written as [`PartsAs::Components`].
pub fn model_xml_parts(objects: &[MeshObject], parts: &[(String, Vec<usize>)], metadata: &[(&str, &str)]) -> String {
    model_xml_parts_as(objects, parts, metadata, PartsAs::Components)
}

/// [`model_xml_with`], with `parts`: each a name and the indices of two or more `objects` written
/// as one object, as `parts_as` says, built once, so a slicer loads them as one object (#8139).
/// An index out of range or already in an earlier part is left out of it, and a part left with
/// fewer than two objects is not made: those objects are built on their own, as every object not
/// in a part is.
pub fn model_xml_parts_as(objects: &[MeshObject], parts: &[(String, Vec<usize>)], metadata: &[(&str, &str)], parts_as: PartsAs) -> String {
    model_xml_placed(objects, &BTreeMap::new(), parts, metadata, parts_as)
}

/// [`model_xml_parts_as`], with `copies`: the objects, by index, that are another object's mesh
/// moved. Of such an object only the name is read; it is written as an object of that name with
/// that mesh as its one component, or in a part as a component of the part. With copies, parts
/// are written as components.
fn model_xml_placed(
    objects: &[MeshObject],
    copies: &BTreeMap<usize, MeshCopy>,
    parts: &[(String, Vec<usize>)],
    metadata: &[(&str, &str)],
    parts_as: PartsAs,
) -> String {
    model_xml_built(objects, copies, parts, metadata, parts_as, None).0
}

/// [`model_xml_placed`], written into `project` when one is given (#34951): the model names the
/// project's slicer as its `Application`, with the project's 3MF version, so that slicer opens the
/// file as its own project (Bambu Studio loads a file another program wrote as "geometry and colour
/// only", #8695), and the build takes the move given with it, onto the middle of the project's bed
/// ([`onto_bed`]).
/// Also returns each build item's object id and name, for the slicer's object list
/// ([`model_settings`]).
fn model_xml_built(
    objects: &[MeshObject],
    copies: &BTreeMap<usize, MeshCopy>,
    parts: &[(String, Vec<usize>)],
    metadata: &[(&str, &str)],
    parts_as: PartsAs,
    project: Option<(&SlicerProject, Option<Vec3>)>,
) -> (String, Vec<(usize, String)>) {
    let mut x = String::new();
    x.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let ft = if objects.iter().any(MeshObject::tagged) { format!(" xmlns:ft=\"{FACE_TAGS_NS}\"") } else { String::new() };
    let (project, onto_its_bed) = project.unzip();
    let version = project.and_then(|p| p.version.as_deref());
    let slicer_ns = if version.is_some() { format!(" xmlns:BambuStudio=\"{SLICER_NS}\"") } else { String::new() };
    let _ = writeln!(x, "<model unit=\"millimeter\" xml:lang=\"en-US\" xmlns=\"{CORE_NS}\"{ft}{slicer_ns}>");
    let _ = writeln!(x, " <metadata name=\"Application\">{}</metadata>", esc(project.map_or("SolidCraft", |p| p.application.as_str())));
    if let Some(version) = version {
        let _ = writeln!(x, " <metadata name=\"BambuStudio:3mfVersion\">{}</metadata>", esc(version));
    }
    for (name, text) in metadata {
        let _ = writeln!(x, " <metadata name=\"{}\">{}</metadata>", esc(name), esc(text));
    }
    x.push_str(" <resources>\n");
    let colored = objects.iter().any(|o| o.color.is_some() || o.transparency > 0.0 || !o.looks.is_empty());
    // Base material group id 1 (each object's own colour, then its faces' colours); objects
    // from 2. A see-through colour carries its alpha (#RRGGBBAA).
    let display = |c: [f32; 3], transparency: f32| {
        let c = c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
        let alpha = if transparency > 0.0 { format!("{:02X}", ((1.0 - transparency.clamp(0.0, 1.0)) * 255.0).round() as u8) } else { String::new() };
        format!("#{:02X}{:02X}{:02X}{alpha}", c[0], c[1], c[2])
    };
    let mut first = Vec::with_capacity(objects.len());
    if colored {
        x.push_str("  <basematerials id=\"1\">\n");
        let mut n = 0usize;
        for (k, o) in objects.iter().enumerate() {
            first.push(n);
            // a copy has the colours of the mesh it places
            if copies.contains_key(&k) {
                continue;
            }
            let _ =
                writeln!(x, "   <base name=\"{}\" displaycolor=\"{}\"/>", esc(&o.name), display(o.color.unwrap_or([0.7, 0.7, 0.7]), o.transparency));
            n += 1;
            for (i, (c, t)) in o.looks.iter().enumerate() {
                let _ = writeln!(x, "   <base name=\"{} face {}\" displaycolor=\"{}\"/>", esc(&o.name), i + 1, display(*c, *t));
                n += 1;
            }
        }
        x.push_str("  </basematerials>\n");
    }
    // Each part's kept members, in the order given (a member already in an earlier part, out of
    // range or named twice is left out), and the parts written as one mesh.
    let mut in_part = vec![false; objects.len()];
    let mut kept_parts: Vec<(&String, Vec<usize>)> = Vec::new();
    for (name, members) in parts {
        let mut kept: Vec<usize> = Vec::new();
        for &k in members {
            if k < objects.len() && !in_part[k] && !kept.contains(&k) {
                kept.push(k);
            }
        }
        if kept.len() < 2 {
            continue;
        }
        for &k in &kept {
            in_part[k] = true;
        }
        kept_parts.push((name, kept));
    }
    let one_mesh =
        |members: &[usize]| parts_as == PartsAs::OneMesh && copies.is_empty() && members.iter().all(|&k| objects.get(k).is_some_and(|o| !o.tagged()));
    let mut merged = vec![false; objects.len()];
    for (_, kept) in kept_parts.iter().filter(|(_, kept)| one_mesh(kept)) {
        for &k in kept {
            if let Some(slot) = merged.get_mut(k) {
                *slot = true;
            }
        }
    }
    for (k, o) in objects.iter().enumerate() {
        // a member of a part written as one mesh is written in that part's object only, and a
        // copy after the meshes (a component refers back)
        if merged.get(k).copied().unwrap_or(false) || copies.contains_key(&k) {
            continue;
        }
        let id = k + 2;
        let own = first.get(k).copied().unwrap_or(0);
        // An object with no colour of its own takes none, so it reads back as it was.
        let mat = if colored && !o.plain() { format!(" pid=\"1\" pindex=\"{own}\"") } else { String::new() };
        let faces = if o.tagged() { format!(" ft:faces=\"{}\"", o.faces.max(1)) } else { String::new() };
        let _ = writeln!(x, "  <object id=\"{id}\" type=\"model\" name=\"{}\"{mat}{faces}>", esc(&o.name));
        x.push_str("   <mesh>\n    <vertices>\n");
        let (verts, tris) = indexed(o);
        let tagged = o.tagged();
        write_lines(&mut x, &verts, |x, v| {
            // Shortest round-trip form: f64 comes back exactly, f32 as written before.
            if tagged {
                let _ = writeln!(x, "     <vertex x=\"{}\" y=\"{}\" z=\"{}\"/>", v[0], v[1], v[2]);
            } else {
                let _ = writeln!(x, "     <vertex x=\"{}\" y=\"{}\" z=\"{}\"/>", v[0] as f32, v[1] as f32, v[2] as f32);
            }
        });
        x.push_str("    </vertices>\n    <triangles>\n");
        write_lines(&mut x, &tris, |x, t| {
            let [a, b, c] = t.v;
            let _ = write!(x, "     <triangle v1=\"{a}\" v2=\"{b}\" v3=\"{c}\"");
            if colored && t.look > 0 && (t.look as usize) <= o.looks.len() {
                let _ = write!(x, " pid=\"1\" p1=\"{}\"", own + t.look as usize);
            }
            if tagged {
                let _ = write!(x, " ft:face=\"{}\"", t.face);
            }
            x.push_str("/>\n");
        });
        x.push_str("    </triangles>\n   </mesh>\n  </object>\n");
    }
    for (k, copy) in copies {
        if let (Some(o), Some(false)) = (objects.get(*k), in_part.get(*k)) {
            let _ = writeln!(x, "  <object id=\"{}\" type=\"model\" name=\"{}\">", k + 2, esc(&o.name));
            let _ = writeln!(x, "   <components>\n{}   </components>\n  </object>", copy.component());
        }
    }
    // Each part an object after the meshes it names (a component refers back), built in their
    // place; the meshes in it are not built on their own.
    let mut built: Vec<usize> = Vec::new();
    for (name, kept) in &kept_parts {
        let id = objects.len() + 2 + built.len();
        if one_mesh(kept) {
            let painted = colored && kept.iter().any(|&k| objects.get(k).is_some_and(|o| !o.plain()));
            one_mesh_object(&mut x, id, name, objects, kept, painted.then_some(first.as_slice()));
        } else {
            let _ = writeln!(x, "  <object id=\"{id}\" type=\"model\" name=\"{}\">", esc(name));
            x.push_str("   <components>\n");
            for &k in kept {
                match copies.get(&k) {
                    Some(copy) => x.push_str(&copy.component()),
                    None => {
                        let _ = writeln!(x, "    <component objectid=\"{}\"/>", k + 2);
                    }
                }
            }
            x.push_str("   </components>\n  </object>\n");
        }
        built.push(id);
    }
    x.push_str(" </resources>\n <build>\n");
    // Each build item's object id and name: the objects not in a part, then the parts.
    let mut items: Vec<(usize, String)> =
        (0..objects.len()).filter(|&k| !in_part[k]).map(|k| (k + 2, objects.get(k).map_or_else(String::new, |o| o.name.clone()))).collect();
    items.extend(built.iter().zip(&kept_parts).map(|(id, (name, _))| (*id, name.to_string())));
    // Written into a project, every item takes the one move onto its bed, so the objects keep their
    // places to each other.
    let moved = onto_its_bed.flatten().map_or_else(String::new, |m| format!(" transform=\"1 0 0 0 1 0 0 0 1 {} {} {}\"", m.x, m.y, m.z));
    for (id, _) in &items {
        let _ = writeln!(x, "  <item objectid=\"{id}\"{moved}/>");
    }
    x.push_str(" </build>\n</model>\n");
    (x, items)
}

/// The move that stands `objects` on a slicer's bed, measured on the vertices the file keeps: the
/// corners of the triangles [`indexed`] writes, at the precision it writes them
/// ([`cad_geom::print_bed::onto_bed_of_meshes`]). A position no written triangle uses is not
/// in the file's triangles, so it does not move the build (#34951 review). `None` for objects
/// with no triangle.
fn onto_bed(objects: &[MeshObject], centre: Option<[f64; 2]>) -> Option<Vec3> {
    let meshes = objects.iter().map(|o| {
        let (vertices, triangles) = indexed(o);
        (vertices, triangles.into_iter().map(|t| t.v))
    });
    cad_geom::print_bed::onto_bed_of_meshes(meshes, centre)
}

/// One object `id` named `name` whose mesh holds the triangles of `members` of `objects`
/// ([`PartsAs::OneMesh`]): each member indexed on its own (its vertices welded among its own
/// only, so two bodies that touch stay two closed shells), after the vertices of the members
/// before it. With `first` (the base material index of each object's own colour, when the file
/// is coloured) the object takes its first member's colour and each triangle its own member's
/// colour or face look.
fn one_mesh_object(x: &mut String, id: usize, name: &str, objects: &[MeshObject], members: &[usize], first: Option<&[usize]>) {
    let lead = members.first().and_then(|&k| first.and_then(|f| f.get(k))).copied();
    let mat = lead.map_or(String::new(), |own| format!(" pid=\"1\" pindex=\"{own}\""));
    let _ = writeln!(x, "  <object id=\"{id}\" type=\"model\" name=\"{}\"{mat}>", esc(name));
    x.push_str("   <mesh>\n    <vertices>\n");
    let meshes: Vec<(usize, (Vec<[f64; 3]>, Vec<Tri>))> = members.iter().filter_map(|&k| objects.get(k).map(|o| (k, indexed(o)))).collect();
    for (_, (verts, _)) in &meshes {
        write_lines(x, verts, |x, v| {
            let _ = writeln!(x, "     <vertex x=\"{}\" y=\"{}\" z=\"{}\"/>", v[0] as f32, v[1] as f32, v[2] as f32);
        });
    }
    x.push_str("    </vertices>\n    <triangles>\n");
    let mut base = 0u32;
    for (k, (verts, tris)) in &meshes {
        let own = first.and_then(|f| f.get(*k)).copied();
        let looks = objects.get(*k).map_or(0, |o| o.looks.len());
        write_lines(x, tris, |x, t| {
            let [a, b, c] = t.v.map(|i| i.saturating_add(base));
            let _ = write!(x, "     <triangle v1=\"{a}\" v2=\"{b}\" v3=\"{c}\"");
            if let Some(own) = own {
                let look = if t.look > 0 && (t.look as usize) <= looks { t.look as usize } else { 0 };
                let _ = write!(x, " pid=\"1\" p1=\"{}\"", own + look);
            }
            x.push_str("/>\n");
        });
        base = base.saturating_add(u32::try_from(verts.len()).unwrap_or(u32::MAX));
    }
    x.push_str("    </triangles>\n   </mesh>\n  </object>\n");
}

/// A 3MF package of meshes.
pub fn write_3mf(objects: &[MeshObject]) -> Result<Vec<u8>> {
    write_3mf_with(objects, &[])
}

/// A 3MF package of meshes with model metadata (see [`model_xml_with`]).
pub fn write_3mf_with(objects: &[MeshObject], metadata: &[(&str, &str)]) -> Result<Vec<u8>> {
    write_3mf_parts(objects, &[], metadata, None)
}

/// A 3MF package of meshes, some of them written as objects with parts (see [`model_xml_parts`]),
/// with `thumbnail` (a PNG) as the package thumbnail that file managers and slicers show.
pub fn write_3mf_parts(
    objects: &[MeshObject],
    parts: &[(String, Vec<usize>)],
    metadata: &[(&str, &str)],
    thumbnail: Option<&[u8]>,
) -> Result<Vec<u8>> {
    write_3mf_parts_as(objects, parts, metadata, thumbnail, PartsAs::Components)
}

/// [`write_3mf_parts`] with its parts written as `parts_as` says ([`model_xml_parts_as`]).
pub fn write_3mf_parts_as(
    objects: &[MeshObject],
    parts: &[(String, Vec<usize>)],
    metadata: &[(&str, &str)],
    thumbnail: Option<&[u8]>,
    parts_as: PartsAs,
) -> Result<Vec<u8>> {
    write_3mf_placed(objects, &BTreeMap::new(), parts, metadata, thumbnail, parts_as)
}

/// The Deflate level of a large model part: the ZIP writer's own, which packs a small one.
const MODEL_LEVEL: u32 = 6;

/// [`write_3mf_parts_as`], with the objects that are another object's mesh moved
/// ([`model_xml_placed`]).
pub(crate) fn write_3mf_placed(
    objects: &[MeshObject],
    copies: &BTreeMap<usize, MeshCopy>,
    parts: &[(String, Vec<usize>)],
    metadata: &[(&str, &str)],
    thumbnail: Option<&[u8]>,
    parts_as: PartsAs,
) -> Result<Vec<u8>> {
    if objects.is_empty() {
        return Err(IoError::Empty);
    }
    let model = solidcraft_profile::scope("export", "3mf_xml", || model_xml_placed(objects, copies, parts, metadata, parts_as));
    package(&model, thumbnail, &[])
}

/// [`write_3mf_parts_as`], written into the slicer project `project` (#34951): the design's
/// objects with the project's print settings, so the slicer opens the file as its own project, with
/// the printer, filament and process the project was saved with, and the objects on its bed. The
/// slicer's object list names each object, all on plate 1 and extruder 1.
///
/// # Errors
///
/// [`IoError::Empty`] for no objects, a move onto the bed that a 3MF can't hold
/// ([`MAX_TRANSFORM`]), and those of writing the package.
pub fn write_3mf_into_project(
    objects: &[MeshObject],
    parts: &[(String, Vec<usize>)],
    metadata: &[(&str, &str)],
    thumbnail: Option<&[u8]>,
    parts_as: PartsAs,
    project: &SlicerProject,
) -> Result<Vec<u8>> {
    if objects.is_empty() {
        return Err(IoError::Empty);
    }
    // Reading the file back, a number of a transform that is not under [`MAX_TRANSFORM`] refuses the
    // whole file, so the export stops here, before the old file is replaced.
    let onto_its_bed = onto_bed(objects, project.bed_centre);
    if onto_its_bed.is_some_and(|m| ![m.x, m.y, m.z].iter().all(|v| v.abs() < MAX_TRANSFORM)) {
        return bad(format!(
            "the objects are too far from the middle of the preset's printer bed to be moved onto it (a move of {MAX_TRANSFORM:e} mm or more): check the printer's bed shape in the slicer and where the bodies are"
        ));
    }
    let (model, items) = solidcraft_profile::scope("export", "3mf_xml", || {
        model_xml_built(objects, &BTreeMap::new(), parts, metadata, parts_as, Some((project, onto_its_bed)))
    });
    let object_list = model_settings(&items);
    let client = slice_info(&project.client);
    let settings = [(PROJECT_SETTINGS, project.settings.as_slice()), (SLICER_SETTINGS, object_list.as_bytes()), (SLICE_INFO, client.as_bytes())];
    package(&model, thumbnail, &settings)
}

/// The package of `model`, with `thumbnail` (a PNG) as its thumbnail and `settings`, a slicer
/// project's `.config` parts (name, bytes), after the model.
fn package(model: &str, thumbnail: Option<&[u8]>, settings: &[(&str, &[u8])]) -> Result<Vec<u8>> {
    let (png_type, thumbnail_rel) = match thumbnail {
        Some(_) => (
            " <Default Extension=\"png\" ContentType=\"image/png\"/>\n",
            " <Relationship Target=\"/Metadata/thumbnail.png\" Id=\"rel1\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/thumbnail\"/>\n",
        ),
        None => ("", ""),
    };
    // A slicer project's settings are JSON and XML in `.config` parts, which the slicers read by name.
    let config_type = if settings.is_empty() { "" } else { " <Default Extension=\"config\" ContentType=\"application/octet-stream\"/>\n" };
    let content_types = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\n <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\n <Default Extension=\"model\" ContentType=\"application/vnd.ms-package.3dmanufacturing-3dmodel+xml\"/>\n{png_type}{config_type}</Types>\n"
    );
    let rels = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n <Relationship Target=\"/3D/3dmodel.model\" Id=\"rel0\" Type=\"{MODEL_REL}\"/>\n{thumbnail_rel}</Relationships>\n"
    );
    let _packing = solidcraft_profile::span("export", "3mf_pack");
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let package = [("[Content_Types].xml", content_types.as_bytes()), ("_rels/.rels", rels.as_bytes()), ("3D/3dmodel.model", model.as_bytes())];
    let parts = package.into_iter().chain(thumbnail.map(|png| ("Metadata/thumbnail.png", png))).chain(settings.iter().copied());
    for (name, data) in parts {
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .last_modified_time(zip::DateTime::default())
            .large_file(data.len() as u64 >= u32::MAX as u64);
        // A large model is deflated on several threads. One cancelled there is packed as a small
        // one is, and the export ends before the file is written.
        if deflate::in_pieces(data.len())
            && let Ok(pieces) = deflate::deflated(data, MODEL_LEVEL)
        {
            let entry =
                solidcraft_format::container::single_entry(name, data, &pieces, || Ok(())).map_err(|e| IoError::Invalid(format!("3MF: {e}")))?;
            let mut entry = zip::ZipArchive::new(Cursor::new(entry)).map_err(|e| IoError::Invalid(format!("3MF: {e}")))?;
            let packed = entry.by_index_raw(0).map_err(|e| IoError::Invalid(format!("3MF: {e}")))?;
            zip.raw_copy_file(packed).map_err(|e| IoError::Invalid(format!("3MF: {e}")))?;
            continue;
        }
        zip.start_file(name, opts).map_err(|e| IoError::Invalid(format!("3MF: {e}")))?;
        zip.write_all(data).map_err(|e| IoError::Invalid(format!("3MF: {e}")))?;
    }
    zip.finish().map(|c| c.into_inner()).map_err(|e| IoError::Invalid(format!("3MF: {e}")))
}

// ---------------------------------------------------------------- slicer projects

/// Where a Bambu Studio or OrcaSlicer project keeps its printer, filament and process settings
/// (JSON).
const PROJECT_SETTINGS: &str = "Metadata/project_settings.config";
/// Settings that tell a project's print settings from other JSON: the names of its printer, process
/// and filament presets, and a value of each that every project gives. A project that Bambu Studio
/// or OrcaSlicer saves holds all of them; one is enough, so a trimmed or older one still reads.
const PRINT_SETTING_KEYS: [&str; 7] =
    ["printer_settings_id", "print_settings_id", "filament_settings_id", "printable_area", "nozzle_diameter", "layer_height", "filament_type"];
/// The project's slicer client header (and, once sliced, its plates' results).
const SLICE_INFO: &str = "Metadata/slice_info.config";
/// The namespace of Bambu Studio's model metadata, which OrcaSlicer writes too.
const SLICER_NS: &str = "http://schemas.bambulab.com/package/2021";
/// How much of a project's root model is read for its metadata, which comes before its objects.
const MODEL_HEAD_BYTES: u64 = 1 << 20;
/// The most a preset's settings may expand to: a project's own are well under 1 MB, and they stay in
/// memory, as text and as JSON, while the file is written.
const PRESET_PART: u64 = 32 << 20;
/// The most client header items a project's slice info is read for.
const MAX_CLIENT_ITEMS: usize = 64;

/// A slicer's project 3MF (Bambu Studio, OrcaSlicer) whose print settings a 3MF export keeps
/// (#34951): the printer, filament and process in `Metadata/project_settings.config`, the slicer
/// that wrote it, and the middle of its printer's bed. [`write_3mf_into_project`] writes the
/// design's objects with them.
///
/// Only those are taken. The project's own objects, its per-object settings (which name its
/// objects), its sliced plates, thumbnails and model metadata (such as the designer's account) are
/// left out, so nothing of the old model or its author goes into the file.
#[derive(Clone, Debug, PartialEq)]
pub struct SlicerProject {
    settings: Vec<u8>,
    application: String,
    version: Option<String>,
    bed_centre: Option<[f64; 2]>,
    client: Vec<(String, String)>,
}

impl SlicerProject {
    /// Whether the project's settings give the printer's bed (`printable_area`), whose middle
    /// [`write_3mf_into_project`] stands the objects on; without it they keep their place across it.
    pub fn gives_bed(&self) -> bool {
        self.bed_centre.is_some()
    }

    /// Reads `bytes`, a project 3MF that Bambu Studio or OrcaSlicer saved.
    ///
    /// # Errors
    ///
    /// [`IoError::Invalid`] for a file that is not a 3MF package, one with no print settings (a
    /// model that a slicer exported, or another program wrote) or settings that are not a JSON
    /// object with a print setting in it, one whose printer's bed is out of range, and one whose
    /// model names no slicer.
    pub fn read(bytes: &[u8]) -> Result<Self> {
        if let Err(e) = crate::limits::check(crate::limits::Kind::Step, bytes.len() as u64) {
            return bad(format!("the preset: {e}"));
        }
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| IoError::Invalid(format!("3MF: the preset is not a 3MF package: {e}")))?;
        if zip.len() > MAX_ENTRIES {
            return bad(format!("the preset has {} zip entries", zip.len()));
        }
        let Some(settings) = read_part_within(&mut zip, PROJECT_SETTINGS, PRESET_PART)? else {
            return bad(format!(
                "the preset has no print settings ({PROJECT_SETTINGS}): open it in Bambu Studio or OrcaSlicer and save it as a project (File > Save Project), not as an exported model"
            ));
        };
        let json: serde_json::Value = serde_json::from_slice(&settings)
            .map_err(|e| IoError::Invalid(format!("3MF: the preset's {PROJECT_SETTINGS} is not a slicer's settings (JSON): {e}")))?;
        // `null`, a list, a number, a string or an object of something else parse as JSON too, but
        // hold no printer, filament or process settings to write into the project
        if !json.as_object().is_some_and(holds_print_settings) {
            return bad(format!(
                "the preset has no print settings ({PROJECT_SETTINGS} holds no printer, filament or process settings): open it in Bambu Studio or OrcaSlicer and save it as a project (File > Save Project), not as an exported model"
            ));
        }
        let bed_centre = bed_centre(&json)?;
        let (application, version) = model_head(&mut zip)?;
        let Some(application) = application else {
            return bad(
                "the preset's model names no slicer (it has no Application metadata): open it in Bambu Studio or OrcaSlicer and save it as a project",
            );
        };
        // (the header comes before the plates, so the part's start is enough)
        let client = match read_part_start(&mut zip, SLICE_INFO, MODEL_HEAD_BYTES)? {
            Some(info) => client_header(&info),
            None => Vec::new(),
        };
        Ok(Self { settings, application, version, bed_centre, client })
    }
}

/// Whether `settings` holds a print setting ([`PRINT_SETTING_KEYS`]) with a value.
fn holds_print_settings(settings: &serde_json::Map<String, serde_json::Value>) -> bool {
    PRINT_SETTING_KEYS.iter().filter_map(|key| settings.get(*key)).any(has_value)
}

/// Whether a setting's JSON gives it a value: some text, a number, or a list (one entry for each
/// filament or extruder) with a value in it.
fn has_value(setting: &serde_json::Value) -> bool {
    use serde_json::Value;
    match setting {
        Value::String(s) => !s.trim().is_empty(),
        Value::Array(list) => list.iter().any(has_value),
        Value::Number(_) => true,
        Value::Null | Value::Bool(_) | Value::Object(_) => false,
    }
}

/// The root model's `Application` and `BambuStudio:3mfVersion` metadata. Only the model's start is
/// read: metadata comes before its objects, which a project may hold inline.
fn model_head(zip: &mut zip::ZipArchive<Cursor<&[u8]>>) -> Result<(Option<String>, Option<String>)> {
    let Some(idx) = part_index(zip, "3D/3dmodel.model") else {
        return Ok((None, None));
    };
    let part = zip.by_index(idx).map_err(|e| IoError::Invalid(format!("3MF: the preset's model: {e}")))?;
    let mut rd = Reader::from_reader(std::io::BufReader::new(part.take(MODEL_HEAD_BYTES)));
    let mut buf = Vec::new();
    let (mut application, mut version) = (None, None);
    // The metadata element being read, Application (true) or the 3MF version (false), with its
    // characters so far: plain text, CDATA and the references between them, which the reader
    // hands over one piece at a time, so the value is taken at the element's end (#36103 review).
    let mut open: Option<(bool, String)> = None;
    loop {
        match rd.read_event_into(&mut buf) {
            Ok(Event::Start(e)) if e.local_name().as_ref() == b"metadata" => {
                open = match attrs(&e).get("name").map(String::as_str) {
                    Some("Application") => Some((true, String::new())),
                    Some("BambuStudio:3mfVersion") => Some((false, String::new())),
                    _ => None,
                };
            }
            Ok(Event::Text(t)) => add_to(&mut open, &String::from_utf8_lossy(&t)),
            Ok(Event::CData(t)) => add_to(&mut open, &String::from_utf8_lossy(&t)),
            Ok(Event::GeneralRef(r)) => {
                if let Some(ch) = crate::svg::reference_char(&r) {
                    add_to(&mut open, ch.encode_utf8(&mut [0; 4]));
                }
            }
            Ok(Event::End(_)) => {
                if let Some((is_application, text)) = open.take() {
                    let text = text.trim();
                    if !text.is_empty() {
                        *(if is_application { &mut application } else { &mut version }) = Some(text.to_string());
                    }
                }
            }
            Ok(Event::Start(e) | Event::Empty(e)) if matches!(e.local_name().as_ref(), b"resources" | b"build") => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    Ok((application, version))
}

/// `piece` added to the characters of the metadata element being read, if one is.
fn add_to(open: &mut Option<(bool, String)>, piece: &str) {
    if let Some((_, text)) = open {
        text.push_str(piece);
    }
}

/// The middle of the printer's bed, from the project's `printable_area` (its corners, such as
/// `"0x0"`, `"256x0"`, `"256x256"`, `"0x256"`); `None` when it gives none.
///
/// Every build item is moved to it, so a corner that no coordinate of the file can hold (`inf`, or one
/// past what an `f32` holds, as coordinates are written) is an error: with corners whose sum
/// overflows, the export wrote an infinite move and said it was done, and no program could read the
/// file (#34951 review).
fn bed_centre(settings: &serde_json::Value) -> Result<Option<[f64; 2]>> {
    let Some(corners) = settings.get("printable_area").and_then(serde_json::Value::as_array) else {
        return Ok(None);
    };
    let mut bounds = solidcraft_geom::Aabb3::EMPTY;
    for corner in corners {
        let Some((x, y)) = corner.as_str().and_then(|c| c.split_once('x')) else {
            continue;
        };
        if let (Ok(x), Ok(y)) = (x.trim().parse::<f64>(), y.trim().parse::<f64>()) {
            if !((x as f32).is_finite() && (y as f32).is_finite()) {
                return bad(format!(
                    "the preset's printer bed is out of range (printable_area in {PROJECT_SETTINGS}): check the printer's bed shape in the slicer and save the project again"
                ));
            }
            bounds.add(Vec3::new(x, y, 0.0));
        }
    }
    let middle = bounds.center();
    Ok((!bounds.is_empty()).then_some([middle.x, middle.y]))
}

/// The project's slicer client header (`X-BBL-Client-Type`, `X-BBL-Client-Version`) from its
/// `slice_info.config`; never its plates, which describe the project's own sliced objects.
fn client_header(info: &[u8]) -> Vec<(String, String)> {
    let mut rd = Reader::from_reader(info);
    let mut buf = Vec::new();
    let mut items = Vec::new();
    loop {
        match rd.read_event_into(&mut buf) {
            Ok(Event::Start(e) | Event::Empty(e)) if e.local_name().as_ref() == b"header_item" => {
                let a = attrs(&e);
                if let (Some(k), Some(v)) = (a.get("key"), a.get("value")) {
                    items.push((k.clone(), v.clone()));
                }
                if items.len() >= MAX_CLIENT_ITEMS {
                    break;
                }
            }
            Ok(Event::Start(e)) if e.local_name().as_ref() == b"plate" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    items
}

/// The file's `slice_info.config`: the project's client header alone. OrcaSlicer opens a Bambu
/// project without one as an empty plate.
fn slice_info(client: &[(String, String)]) -> String {
    let mut x = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<config>\n  <header>\n");
    for (k, v) in client {
        let _ = writeln!(x, "    <header_item key=\"{}\" value=\"{}\"/>", esc(k), esc(v));
    }
    x.push_str("  </header>\n</config>\n");
    x
}

/// The slicer's object list (`model_settings.config`) for the build `items` (object id, name):
/// each object by its name on extruder 1, every one an instance on plate 1. Without it OrcaSlicer
/// opens a Bambu project as an empty plate.
fn model_settings(items: &[(usize, String)]) -> String {
    let mut x = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<config>\n");
    for (id, name) in items {
        let _ = writeln!(
            x,
            "  <object id=\"{id}\">\n    <metadata key=\"name\" value=\"{}\"/>\n    <metadata key=\"extruder\" value=\"1\"/>\n  </object>",
            esc(name)
        );
    }
    x.push_str("  <plate>\n    <metadata key=\"plater_id\" value=\"1\"/>\n    <metadata key=\"plater_name\" value=\"\"/>\n    <metadata key=\"locked\" value=\"false\"/>\n");
    for (n, (id, _)) in items.iter().enumerate() {
        let _ = writeln!(
            x,
            "    <model_instance>\n      <metadata key=\"object_id\" value=\"{id}\"/>\n      <metadata key=\"instance_id\" value=\"0\"/>\n      <metadata key=\"identify_id\" value=\"{}\"/>\n    </model_instance>",
            n + 1
        );
    }
    x.push_str("  </plate>\n</config>\n");
    x
}

// ---------------------------------------------------------------- reading

fn bad<T>(msg: impl Into<String>) -> Result<T> {
    Err(IoError::Invalid(format!("3MF: {}", msg.into())))
}

/// The name a part is looked up by: `%XX` escapes decoded, no leading `/`, in lower case (part
/// names are URIs and compare case-insensitively).
fn part_key(name: &str) -> String {
    let b = name.as_bytes();
    let hex = |k: usize| b.get(k).and_then(|h| char::from(*h).to_digit(16));
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while let Some(&c) = b.get(i) {
        match (c, hex(i + 1), hex(i + 2)) {
            (b'%', Some(hi), Some(lo)) => {
                out.push((hi * 16 + lo) as u8);
                i += 3;
            }
            (b'\\', ..) => {
                out.push(b'/');
                i += 1;
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).trim_start_matches('/').to_ascii_lowercase()
}

fn read_part(zip: &mut zip::ZipArchive<Cursor<&[u8]>>, name: &str) -> Result<Option<Vec<u8>>> {
    read_part_within(zip, name, MAX_PART)
}

/// The part `name` uncompressed, refused when it expands to more than `limit` bytes.
fn read_part_within(zip: &mut zip::ZipArchive<Cursor<&[u8]>>, name: &str, limit: u64) -> Result<Option<Vec<u8>>> {
    let Some(idx) = part_index(zip, name) else {
        return Ok(None);
    };
    match read_entry(zip, idx, name, limit)? {
        Some(data) => Ok(Some(data)),
        None if limit == MAX_PART => bad(format!("{name} expands to more than 1 GB")),
        None => bad(format!("{name} expands to more than {} MB", limit >> 20)),
    }
}

/// The first `limit` bytes of the part `name` uncompressed, for a part whose start holds all that is
/// asked of it: the rest is never expanded.
fn read_part_start(zip: &mut zip::ZipArchive<Cursor<&[u8]>>, name: &str, limit: u64) -> Result<Option<Vec<u8>>> {
    let Some(idx) = part_index(zip, name) else {
        return Ok(None);
    };
    let failed = |e: String| IoError::Invalid(format!("3MF {name}: {e}"));
    let mut start = Vec::new();
    zip.by_index(idx).map_err(|e| failed(e.to_string()))?.take(limit).read_to_end(&mut start).map_err(|e| failed(e.to_string()))?;
    Ok(Some(start))
}

/// The entry that holds the part `name`.
fn part_index(zip: &zip::ZipArchive<Cursor<&[u8]>>, name: &str) -> Option<usize> {
    let want = part_key(name);
    (0..zip.len()).find(|i| zip.name_for_index(*i).and_then(|n| n.ok()).is_some_and(|n| part_key(&n) == want))
}

/// Entry `idx` uncompressed, or `None` when it expands to more than `limit` bytes (zip bombs stop
/// there).
fn read_entry(zip: &mut zip::ZipArchive<Cursor<&[u8]>>, idx: usize, name: &str, limit: u64) -> Result<Option<Vec<u8>>> {
    let mut f = zip.by_index(idx).map_err(|e| IoError::Invalid(format!("3MF {name}: {e}")))?;
    if f.size() > limit {
        return Ok(None);
    }
    let mut out = Vec::with_capacity(f.size().min(16 << 20) as usize);
    (&mut f).take(limit.saturating_add(1)).read_to_end(&mut out).map_err(|e| IoError::Invalid(format!("3MF {name}: {e}")))?;
    Ok((out.len() as u64 <= limit).then_some(out))
}

fn attrs(e: &BytesStart) -> HashMap<String, String> {
    let mut m = HashMap::new();
    for a in e.attributes().flatten() {
        let k = String::from_utf8_lossy(a.key.local_name().as_ref()).to_string();
        let v = a
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .map(|v| v.to_string())
            .unwrap_or_else(|_| String::from_utf8_lossy(&a.value).to_string());
        m.insert(k, v);
    }
    m
}

/// Finite `f64` from an XML attribute, matching [`attrs`] normalization without heap allocation
/// on plain numeric values.
fn parse_attr_f64(a: &Attribute<'_>) -> Option<f64> {
    if a.value.iter().any(|&b| matches!(b, b'&' | b'\r' | b'\n' | b'\t')) {
        a.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok()?.trim().parse::<f64>().ok().filter(|v| v.is_finite())
    } else {
        std::str::from_utf8(&a.value).ok()?.trim().parse::<f64>().ok().filter(|v| v.is_finite())
    }
}

/// `u32` from an XML attribute, matching [`attrs`] normalization without heap allocation on plain
/// integer values.
fn parse_attr_u32(a: &Attribute<'_>) -> Option<u32> {
    if a.value.iter().any(|&b| matches!(b, b'&' | b'\r' | b'\n' | b'\t')) {
        a.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok()?.trim().parse::<u32>().ok()
    } else {
        std::str::from_utf8(&a.value).ok()?.trim().parse::<u32>().ok()
    }
}

/// Stream `<vertex x="…" y="…" z="…"/>` attributes into stack locals with zero heap allocations
/// on well-formed tags (falling back to `quick_xml`'s checked iterator on malformed, duplicate, or
/// unusually wide tags so semantics match [`attrs`] bit for bit).
fn parse_vertex_attrs(e: &BytesStart<'_>) -> Option<(f64, f64, f64)> {
    let (mut x, mut y, mut z) = (None, None, None);
    let mut seen: [&[u8]; 8] = [&[]; 8];
    let mut it = e.attributes();
    it.with_checks(false);
    for (seen_len, attr) in it.enumerate() {
        let Ok(a) = attr else {
            return parse_vertex_attrs_checked(e);
        };
        let raw_key = a.key.into_inner();
        if seen_len == seen.len() || seen[..seen_len].contains(&raw_key) {
            return parse_vertex_attrs_checked(e);
        }
        seen[seen_len] = raw_key;
        match a.key.local_name().as_ref() {
            b"x" => x = parse_attr_f64(&a),
            b"y" => y = parse_attr_f64(&a),
            b"z" => z = parse_attr_f64(&a),
            _ => {}
        }
    }
    Some((x?, y?, z?))
}

#[cold]
fn parse_vertex_attrs_checked(e: &BytesStart<'_>) -> Option<(f64, f64, f64)> {
    let (mut x, mut y, mut z) = (None, None, None);
    for a in e.attributes().flatten() {
        match a.key.local_name().as_ref() {
            b"x" => x = parse_attr_f64(&a),
            b"y" => y = parse_attr_f64(&a),
            b"z" => z = parse_attr_f64(&a),
            _ => {}
        }
    }
    Some((x?, y?, z?))
}

/// A triangle's property attributes: the group `pid` names and each corner's index in it.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Props {
    pid: Option<u32>,
    p: [Option<usize>; 3],
    /// One of them is there and is not a number: the triangle says no colour.
    malformed: bool,
}

impl Props {
    fn read(&mut self, name: &[u8], a: &Attribute<'_>) {
        let corner = match name {
            b"pid" => None,
            b"p1" => Some(0),
            b"p2" => Some(1),
            b"p3" => Some(2),
            _ => return,
        };
        let Some(value) = parse_attr_u32(a) else {
            self.malformed = true;
            return;
        };
        match corner.and_then(|c| self.p.get_mut(c)) {
            Some(slot) => *slot = usize::try_from(value).ok(),
            None => self.pid = Some(value),
        }
    }
}

/// Stream `<triangle v1="…" v2="…" v3="…"/>` attributes into stack locals with zero heap
/// allocations on well-formed tags, matching [`attrs`] semantics on all edge cases.
fn parse_triangle_attrs(e: &BytesStart<'_>) -> Option<([u32; 3], Props)> {
    let (mut v1, mut v2, mut v3) = (None, None, None);
    let mut props = Props::default();
    let mut seen: [&[u8]; 8] = [&[]; 8];
    let mut it = e.attributes();
    it.with_checks(false);
    for (seen_len, attr) in it.enumerate() {
        let Ok(a) = attr else {
            return parse_triangle_attrs_checked(e);
        };
        let raw_key = a.key.into_inner();
        if seen_len == seen.len() || seen[..seen_len].contains(&raw_key) {
            return parse_triangle_attrs_checked(e);
        }
        seen[seen_len] = raw_key;
        match a.key.local_name().as_ref() {
            b"v1" => v1 = parse_attr_u32(&a),
            b"v2" => v2 = parse_attr_u32(&a),
            b"v3" => v3 = parse_attr_u32(&a),
            name => props.read(name, &a),
        }
    }
    Some(([v1?, v2?, v3?], props))
}

#[cold]
fn parse_triangle_attrs_checked(e: &BytesStart<'_>) -> Option<([u32; 3], Props)> {
    let (mut v1, mut v2, mut v3) = (None, None, None);
    let mut props = Props::default();
    for a in e.attributes().flatten() {
        match a.key.local_name().as_ref() {
            b"v1" => v1 = parse_attr_u32(&a),
            b"v2" => v2 = parse_attr_u32(&a),
            b"v3" => v3 = parse_attr_u32(&a),
            name => props.read(name, &a),
        }
    }
    Some(([v1?, v2?, v3?], props))
}

/// Row-vector affine transform `[m00 m01 m02 m10 … m32]` (3MF order).
type Xf = [f64; 12];
const IDENTITY: Xf = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];

fn parse_xf(s: Option<&String>) -> Result<Xf> {
    let Some(s) = s else { return Ok(IDENTITY) };
    let v: Vec<f64> = s
        .split_whitespace()
        .map(|t| t.parse::<f64>().ok().filter(|x| x.is_finite() && x.abs() < MAX_TRANSFORM))
        .collect::<Option<_>>()
        .ok_or_else(|| IoError::Invalid(format!("3MF: bad transform `{s}`")))?;
    let mut m = IDENTITY;
    if v.len() != 12 {
        return bad(format!("transform with {} numbers", v.len()));
    }
    m.copy_from_slice(&v);
    Ok(m)
}

/// `xf` with its translation, given in a model's `unit`, in millimetres.
fn in_mm(mut xf: Xf, unit: f64) -> Xf {
    for t in xf.iter_mut().skip(9) {
        *t *= unit;
    }
    xf
}

fn apply(m: &Xf, p: Vec3) -> Vec3 {
    Vec3::new(p.x * m[0] + p.y * m[3] + p.z * m[6] + m[9], p.x * m[1] + p.y * m[4] + p.z * m[7] + m[10], p.x * m[2] + p.y * m[5] + p.z * m[8] + m[11])
}

/// `a` then `b`.
fn compose(a: &Xf, b: &Xf) -> Xf {
    let r = |i: usize| Vec3::new(a[i * 3], a[i * 3 + 1], a[i * 3 + 2]);
    let lin = |v: Vec3| Vec3::new(v.x * b[0] + v.y * b[3] + v.z * b[6], v.x * b[1] + v.y * b[4] + v.z * b[7], v.x * b[2] + v.y * b[5] + v.z * b[8]);
    let (x, y, z, t) = (lin(r(0)), lin(r(1)), lin(r(2)), apply(b, r(3)));
    [x.x, x.y, x.z, y.x, y.y, y.z, z.x, z.y, z.z, t.x, t.y, t.z]
}

fn det(m: &Xf) -> f64 {
    m[0] * (m[4] * m[8] - m[5] * m[7]) - m[1] * (m[3] * m[8] - m[5] * m[6]) + m[2] * (m[3] * m[7] - m[4] * m[6])
}

/// A model part named by `p:path`: its key ([`part_key`]) and the name as written, for messages.
struct PartName {
    key: String,
    path: String,
}

/// A component or build item: object `id` placed by `xf`, in model part `part` or, without one,
/// in the part that names it.
struct Ref {
    part: Option<PartName>,
    id: u32,
    xf: Xf,
}

#[derive(Default)]
struct Object {
    name: String,
    positions: Vec<Vec3>,
    triangles: Vec<[u32; 3]>,
    components: Vec<Ref>,
    material: Option<(u32, usize)>,
    /// The one colour all the triangles show, as bytes ([`triangles_colour`]).
    shown: Option<[u8; 4]>,
    /// The triangles show more than one colour, which one body cannot keep.
    painted: bool,
}

/// One model part. Positions and translations are in millimetres (converted with the part's
/// unit as it is read), so objects of parts in different units fit together. Objects are kept in
/// id order, so the parts they name are read, and reported, in the same order every run.
#[derive(Default)]
struct Model {
    objects: BTreeMap<u32, Object>,
    /// Each base material's colour and alpha, as bytes.
    materials: HashMap<u32, Vec<Option<[u8; 4]>>>,
    build: Vec<Ref>,
    /// The slice stacks of the slice extension, which are not read: their `vertex` elements are
    /// 2D points of a layer, not the vertices of a mesh.
    slice_stacks: usize,
    /// `<m:texture2dgroup>` elements of the materials extension, which are not read.
    texture_groups: usize,
    /// `<b:beamlattice>` elements of the beam lattice extension, which are not read.
    beam_lattices: usize,
}

/// The model parts of a package by key: the root model's key, the parts read, the parts that are
/// in the package but could not be read (with the error), and each part's name as first written.
struct Package {
    root: String,
    parts: HashMap<String, Model>,
    failed: HashMap<String, String>,
    names: HashMap<String, String>,
}

impl Package {
    /// Part `key` as the package names it.
    fn shown<'a>(&'a self, key: &'a str) -> &'a str {
        self.names.get(key).map_or(key, String::as_str)
    }
}

/// A `displaycolor`, or a colour group's `color` (`#RRGGBB` or `#RRGGBBAA`, sRGB) as bytes, opaque without an alpha.
fn rgba(s: &str) -> Option<[u8; 4]> {
    let ([r, g, b], a) = solidcraft_color::hex::parse(s.trim())?;
    Some([r, g, b, a.unwrap_or(u8::MAX)])
}

/// A colour channel byte as a 0–1 fraction.
fn fraction(v: u8) -> f32 {
    f32::from(v) / 255.0
}

#[cfg(test)]
fn color(s: &str) -> Option<[f32; 3]> {
    rgba(s).map(|[r, g, b, _]| [r, g, b].map(fraction))
}

fn unit_mm(u: &str) -> Option<f64> {
    Some(match u {
        "micron" => 1e-3,
        "millimeter" => 1.0,
        "centimeter" => 10.0,
        "inch" => 25.4,
        "foot" => 304.8,
        "meter" => 1000.0,
        _ => return None,
    })
}

/// The model part's name in `p:path`, if any.
fn part_name(a: &HashMap<String, String>) -> Option<PartName> {
    a.get("path").map(|p| PartName { key: part_key(p), path: p.clone() })
}

/// Model part `xml`. Only the `root` model's build items are read: the spec has readers ignore
/// the build sections of the other parts (slicers leave them empty or point them anywhere).
fn parse_model(xml: &[u8], root: bool, records: &mut usize) -> Result<Model> {
    let mut rd = Reader::from_reader(xml);
    rd.config_mut().trim_text(true);
    let mut m = Model::default();
    let mut unit = 1.0;
    let mut depth = 0usize;
    let mut cur: Option<(u32, Object)> = None;
    let mut cur_mat: Option<u32> = None;
    // The different property attributes of the current object's triangles, at most `MAX_PROPS`,
    // and whether there were more.
    let mut props = BTreeSet::new();
    let mut more_props = false;
    let mut elements = 0usize;
    let mut seen_model = false;
    // Inside a slice stack, whose elements are not read.
    let mut in_slice_stack = false;
    loop {
        let ev = rd.read_event().map_err(|e| IoError::Invalid(format!("3MF model XML: {e}")))?;
        let (e, empty) = match &ev {
            Event::Start(e) => (e, false),
            Event::Empty(e) => (e, true),
            Event::End(end) => {
                depth = depth.saturating_sub(1);
                match end.local_name().as_ref() {
                    b"object" => {
                        if let Some((id, mut o)) = cur.take() {
                            // A part defines its materials before the objects that use them.
                            match triangles_colour(&m, &o, &props) {
                                Ok(shown) if !more_props => o.shown = shown,
                                // Past [`MAX_PROPS`] not every property was kept, so one colour
                                // among the kept ones is not shown to be the only one.
                                Ok(_) => {}
                                Err(Painted) => o.painted = true,
                            }
                            m.objects.insert(id, o);
                        }
                    }
                    b"basematerials" | b"colorgroup" => cur_mat = None,
                    b"slicestack" => in_slice_stack = false,
                    _ => {}
                }
                continue;
            }
            Event::Eof => break,
            _ => continue,
        };
        if !empty {
            depth += 1;
            if depth > MAX_XML_DEPTH {
                return bad("XML nested too deeply");
            }
        }
        elements += 1;
        if elements > MAX_ELEMENTS * 2 {
            return bad("model too large");
        }
        let tag = e.local_name();
        if in_slice_stack {
            continue;
        }
        match tag.as_ref() {
            b"slicestack" => {
                m.slice_stacks += 1;
                in_slice_stack = !empty;
            }
            b"texture2dgroup" => {
                m.texture_groups += 1;
            }
            b"beamlattice" => {
                m.beam_lattices += 1;
            }
            b"vertex" => {
                let Some((_, o)) = cur.as_mut() else { return bad("vertex outside an object") };
                if o.positions.len() >= MAX_ELEMENTS {
                    return bad("too many vertices");
                }
                let Some((x, y, z)) = parse_vertex_attrs(e) else { return bad("vertex without x, y, z") };
                o.positions.push(Vec3::new(x, y, z) * unit);
            }
            b"triangle" => {
                let Some((_, o)) = cur.as_mut() else { return bad("triangle outside an object") };
                if o.triangles.len() >= MAX_ELEMENTS {
                    return bad("too many triangles");
                }
                let Some(tri) = parse_triangle_attrs(e) else { return bad("triangle without v1, v2, v3") };
                o.triangles.push(tri.0);
                if props.len() < MAX_PROPS || props.contains(&tri.1) {
                    props.insert(tri.1);
                } else {
                    more_props = true;
                }
            }
            b"model" => {
                let a = attrs(e);
                seen_model = true;
                if let Some(u) = a.get("unit") {
                    unit = unit_mm(u).ok_or_else(|| IoError::Invalid(format!("3MF: unknown unit `{u}`")))?;
                }
            }
            b"basematerials" => {
                let a = attrs(e);
                let gid = a
                    .get("id")
                    .and_then(|v| v.trim().parse::<u32>().ok())
                    .ok_or_else(|| IoError::Invalid("3MF: base materials without id".into()))?;
                m.materials.insert(gid, Vec::new());
                cur_mat = if empty { None } else { Some(gid) };
            }
            b"base" => {
                if let Some(g) = cur_mat.and_then(|g| m.materials.get_mut(&g)) {
                    let a = attrs(e);
                    g.push(a.get("displaycolor").and_then(|c| rgba(c)));
                }
            }
            // A colour group (the Materials extension) is named by `pid` and indexed by `pindex` as
            // base materials are: a part's resources share one numbering. One without an id can't be
            // named, so it is passed over.
            b"colorgroup" => {
                let id = attrs(e).get("id").and_then(|v| v.trim().parse::<u32>().ok());
                if let Some(gid) = id {
                    m.materials.insert(gid, Vec::new());
                }
                cur_mat = id.filter(|_| !empty);
            }
            b"color" => {
                if let Some(g) = cur_mat.and_then(|g| m.materials.get_mut(&g)) {
                    g.push(attrs(e).get("color").and_then(|c| rgba(c)));
                }
            }
            b"object" => {
                // These records allocate even when they carry no triangles. Count
                // repeated IDs too, and ignore build items of non-root parts as before.
                *records = records.saturating_add(1);
                if *records > MAX_MODEL_RECORDS {
                    return bad("too many object definitions, components or build items in model parts");
                }
                let a = attrs(e);
                let id = |k: &str| a.get(k).and_then(|v| v.trim().parse::<u32>().ok());
                let oid = id("id").ok_or_else(|| IoError::Invalid("3MF: object without id".into()))?;
                let o = Object {
                    name: a.get("name").cloned().unwrap_or_default(),
                    material: id("pid").map(|p| (p, a.get("pindex").and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(0))),
                    ..Default::default()
                };
                if empty {
                    m.objects.insert(oid, o);
                } else {
                    cur = Some((oid, o));
                    props.clear();
                    more_props = false;
                }
            }
            b"component" => {
                *records = records.saturating_add(1);
                if *records > MAX_MODEL_RECORDS {
                    return bad("too many object definitions, components or build items in model parts");
                }
                let Some((_, o)) = cur.as_mut() else { return bad("component outside an object") };
                let a = attrs(e);
                let target = a
                    .get("objectid")
                    .and_then(|v| v.trim().parse::<u32>().ok())
                    .ok_or_else(|| IoError::Invalid("3MF: component without objectid".into()))?;
                // The spec allows `p:path` only in the root model's components; a reader can still
                // follow it from any part (loops and depth are checked when placing).
                o.components.push(Ref { part: part_name(&a), id: target, xf: in_mm(parse_xf(a.get("transform"))?, unit) });
            }
            b"item" if root => {
                *records = records.saturating_add(1);
                if *records > MAX_MODEL_RECORDS {
                    return bad("too many object definitions, components or build items in model parts");
                }
                let a = attrs(e);
                let target = a
                    .get("objectid")
                    .and_then(|v| v.trim().parse::<u32>().ok())
                    .ok_or_else(|| IoError::Invalid("3MF: build item without objectid".into()))?;
                m.build.push(Ref { part: part_name(&a), id: target, xf: in_mm(parse_xf(a.get("transform"))?, unit) });
            }
            _ => {}
        }
    }
    if !seen_model {
        return bad("no <model> element");
    }
    Ok(m)
}

/// Queue the model parts `m` names that were not seen yet, noting how each is spelled (`m.build`
/// is empty but for the root).
fn queue_parts(m: &Model, names: &mut HashMap<String, String>, pending: &mut Vec<String>) -> Result<()> {
    for p in m.objects.values().flat_map(|o| &o.components).chain(&m.build).filter_map(|r| r.part.as_ref()) {
        if !names.contains_key(&p.key) {
            // A package holds no more parts than it has entries.
            if names.len() >= MAX_ENTRIES {
                return bad(format!("objects name more than {MAX_ENTRIES} model parts"));
            }
            names.insert(p.key.clone(), p.path.clone());
            pending.push(p.key.clone());
        }
    }
    Ok(())
}

/// An error reading model part `name`, saying which part it was.
fn in_part(name: &str, e: IoError) -> String {
    match e {
        IoError::Invalid(msg) => {
            let msg = msg.strip_prefix("3MF: ").or_else(|| msg.strip_prefix("3MF ")).unwrap_or(&msg);
            format!("3MF model part `{name}`: {msg}")
        }
        e => e.to_string(),
    }
}

/// Where Bambu Studio keeps a project's per-object settings, among them the objects' names (its
/// root model's objects have none): `<config><object id="N"><metadata key="name" value="…"/>`,
/// with `N` the root model object a build item places. The `<part>` elements inside describe the
/// object's volumes.
const SLICER_SETTINGS: &str = "Metadata/model_settings.config";

/// The object names in slicer settings `xml` ([`SLICER_SETTINGS`]), by object id. Only an
/// object's own `name` counts (the first, if there are several); its parts' names and all other
/// settings are left alone.
fn slicer_names(xml: &[u8]) -> std::result::Result<HashMap<u32, String>, String> {
    let mut rd = Reader::from_reader(xml);
    rd.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut names = HashMap::new();
    let mut depth = 0usize;
    let mut elements = 0usize;
    // The object being read: its id (if it has a usable one) and the depth of its element.
    let mut object: Option<(Option<u32>, usize)> = None;
    loop {
        let ev = rd.read_event_into(&mut buf).map_err(|e| e.to_string())?;
        let start = matches!(ev, Event::Start(_));
        match &ev {
            Event::Start(e) | Event::Empty(e) => {
                let at = depth + 1;
                if start {
                    depth = at;
                    if depth > MAX_XML_DEPTH {
                        return Err("XML nested too deeply".into());
                    }
                }
                elements += 1;
                if elements > MAX_ELEMENTS {
                    return Err("too many elements".into());
                }
                match (e.local_name().as_ref(), object) {
                    (b"object", None) if at == 2 && start => {
                        object = Some((attrs(e).get("id").and_then(|v| v.trim().parse::<u32>().ok()), at));
                    }
                    (b"metadata", Some((Some(id), d))) if at == d + 1 => {
                        let a = attrs(e);
                        if a.get("key").is_some_and(|k| k == "name")
                            && let Some(v) = a.get("value").map(|v| v.trim()).filter(|v| !v.is_empty())
                        {
                            names.entry(id).or_insert_with(|| v.to_string());
                        }
                    }
                    _ => {}
                }
            }
            Event::End(_) => {
                if object.is_some_and(|(_, d)| d == depth) {
                    object = None;
                }
                depth = depth.saturating_sub(1);
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(names)
}

/// The one colour all the triangles of `o` show, as bytes, where their attributes `props` give one.
/// A triangle with a `p1` takes that entry of its `pid` group (the object's group without one), and
/// each corner its own `p2` or `p3`; any other has the object's colour. [`Painted`] where they show
/// more than one.
fn triangles_colour(m: &Model, o: &Object, props: &BTreeSet<Props>) -> std::result::Result<Option<[u8; 4]>, Painted> {
    let entry = |group: u32, index: usize| m.materials.get(&group).and_then(|g| g.get(index).copied().flatten());
    let own = o.material.and_then(|(g, i)| entry(g, i));
    let mut colours = BTreeSet::new();
    for props in props {
        let group = props.pid.or(o.material.map(|(g, _)| g));
        for corner in props.p {
            colours.insert(match (props.p[0], group) {
                _ if props.malformed => None,
                (Some(first), Some(group)) => entry(group, corner.unwrap_or(first)),
                _ => own,
            });
        }
        if colours.len() > 1 {
            return Err(Painted);
        }
    }
    Ok(colours.into_iter().next().flatten())
}

/// The triangles of an object show more than one colour.
struct Painted;

/// Append object `id` of model part `part` (and its components) placed by `xf` to `out`. `true`
/// when one of them has triangles of more than one colour.
fn flatten<'a>(
    pkg: &'a Package,
    part: &'a str,
    id: u32,
    xf: &Xf,
    out: &mut MeshObject,
    stack: &mut Vec<(&'a str, u32)>,
    total: &mut usize,
) -> Result<bool> {
    // Loops are keyed by (part, object): parts number their objects on their own, so object 1 of
    // the root placing object 1 of another part is no loop.
    if stack.contains(&(part, id)) {
        return bad("components place each other in a loop");
    }
    if stack.len() > MAX_COMPONENT_DEPTH {
        return bad(format!("components nested more than {MAX_COMPONENT_DEPTH} deep"));
    }
    let Some(m) = pkg.parts.get(part) else {
        return Err(IoError::Invalid(pkg.failed.get(part).cloned().unwrap_or_else(|| format!("3MF: no model part `{}`", pkg.shown(part)))));
    };
    let o = m.objects.get(&id).ok_or_else(|| {
        IoError::Invalid(if part == pkg.root {
            format!("3MF: missing object {id}")
        } else {
            format!("3MF: missing object {id} in model part `{}`", pkg.shown(part))
        })
    })?;
    // Every placement costs at least one unit of the budget, so objects that only place other
    // objects cannot fan out (hundreds of components per level, nested) into endless visits.
    *total = total.saturating_add(o.triangles.len().max(1));
    if *total > MAX_ELEMENTS {
        return bad("too many triangles or placements after placing components");
    }
    let n = o.positions.len();
    // One object can be placed by thousands of build items and components, and each placement
    // needs its own transformed copy of the vertices. Copying only the vertices the triangles
    // reach keeps that cost tied to the triangle budget above; copying the whole vertex array
    // let an object with many vertices and one triangle multiply into tens of gigabytes.
    let mut used: Vec<u32> = o.triangles.iter().flatten().copied().collect();
    used.sort_unstable();
    used.dedup();
    if used.last().is_some_and(|v| *v as usize >= n) {
        return bad(format!("object {id}: triangle refers to a missing vertex"));
    }
    let base = u32::try_from(out.positions.len()).map_err(|_| IoError::Invalid("3MF: too many vertices".into()))?;
    if base as usize + used.len() > u32::MAX as usize {
        return bad("too many vertices");
    }
    for v in &used {
        let Some(p) = o.positions.get(*v as usize) else {
            return bad(format!("object {id}: triangle refers to a missing vertex"));
        };
        out.positions.push(apply(xf, *p));
    }
    // Vertices keep their relative order, so a mesh whose triangles use all of them is
    // numbered exactly as it was in the file.
    let at = |v: u32| used.binary_search(&v).ok().map(|i| base + i as u32);
    let flip = det(xf) < 0.0;
    for t in &o.triangles {
        let mut q = [0u32; 3];
        for (slot, v) in q.iter_mut().zip(t) {
            let Some(i) = at(*v) else {
                return bad(format!("object {id}: triangle refers to a missing vertex"));
            };
            *slot = i;
        }
        out.triangles.push(if flip { [q[0], q[2], q[1]] } else { q });
    }
    let look = o.shown.or_else(|| o.material.and_then(|(g, i)| m.materials.get(&g).and_then(|g| g.get(i).copied().flatten())));
    if out.color.is_none()
        && let Some([r, g, b, _]) = look
    {
        out.color = Some([r, g, b].map(fraction));
    }
    // A body has one look, so it is see-through only as far as its least see-through mesh, and
    // opaque with a mesh that names no colour.
    if !used.is_empty() {
        let through = look.map_or(0.0, |[.., a]| 1.0 - fraction(a));
        // No vertices before this object's: it is the body's first mesh.
        out.transparency = if base == 0 { through } else { out.transparency.min(through) };
    }
    stack.push((part, id));
    let mut painted = o.painted;
    for c in &o.components {
        // Without `p:path` a component is in the part that names it, not in the root.
        painted |= flatten(pkg, c.part.as_ref().map_or(part, |p| p.key.as_str()), c.id, &compose(&c.xf, xf), out, stack, total)?;
    }
    stack.pop();
    Ok(painted)
}

/// Meshes of a 3MF package (one per build item, in millimetres) and warnings.
pub fn read_3mf(bytes: &[u8]) -> Result<(Vec<MeshObject>, Vec<String>)> {
    // A 3MF package is read up to the limit for STEP and import files, which Preferences raise
    // (#14548). Its parts are capped apart: a part at most 1 GB, the model parts together at most
    // 1 GB, so a package that expands far does not.
    if let Err(e) = crate::limits::check(crate::limits::Kind::Step, bytes.len() as u64) {
        return bad(e);
    }
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| IoError::Invalid(format!("3MF is not a zip package: {e}")))?;
    if zip.len() > MAX_ENTRIES {
        return bad(format!("{} zip entries", zip.len()));
    }
    // The model part named by the package relationships, else the usual name.
    let mut root = "3D/3dmodel.model".to_string();
    if let Some(rels) = read_part(&mut zip, "_rels/.rels")? {
        let mut rd = Reader::from_reader(rels.as_slice());
        let mut buf = Vec::new();
        loop {
            match rd.read_event_into(&mut buf) {
                Ok(Event::Start(e)) | Ok(Event::Empty(e)) if e.local_name().as_ref() == b"Relationship" => {
                    let a = attrs(&e);
                    if a.get("Type").is_some_and(|t| t.ends_with("/3dmodel"))
                        && let Some(t) = a.get("Target")
                    {
                        root = t.trim_start_matches('/').to_string();
                        break;
                    }
                }
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
            buf.clear();
        }
    }
    let xml = read_part(&mut zip, &root)?.ok_or_else(|| IoError::Invalid(format!("3MF: no model part `{root}`")))?;
    let root_name = root;
    let root = part_key(&root_name);
    let mut model_records = 0;
    let model = parse_model(&xml, true, &mut model_records)?;
    // All model parts together may expand to 1 GB; only one is held as XML at a time.
    let mut model_bytes = xml.len() as u64;
    drop(xml);
    // The model parts objects name (production extension), each read once. The entries are
    // indexed first, so a package naming thousands of parts costs no scan per name. A name with
    // no entry is left out and a part that can't be read is noted: either way only the
    // placements that need it fail, and say why.
    let mut entries = HashMap::new();
    for i in 0..zip.len() {
        if let Some(Ok(n)) = zip.name_for_index(i) {
            entries.entry(part_key(&n)).or_insert(i);
        }
    }
    let mut names = HashMap::from([(root.clone(), root_name)]);
    let mut pending = Vec::new();
    queue_parts(&model, &mut names, &mut pending)?;
    let mut parts = HashMap::from([(root.clone(), model)]);
    let mut failed = HashMap::new();
    while let Some(key) = pending.pop() {
        let Some(&idx) = entries.get(&key) else { continue };
        let name = names.get(&key).cloned().unwrap_or_else(|| key.clone());
        let read = match read_entry(&mut zip, idx, &name, MAX_PART.saturating_sub(model_bytes)) {
            Ok(Some(xml)) => {
                model_bytes = model_bytes.saturating_add(xml.len() as u64);
                parse_model(&xml, false, &mut model_records)
            }
            // The package-wide caps refuse the whole package, not just this part.
            Ok(None) => return bad("model parts expand to more than 1 GB"),
            Err(e) => Err(e),
        };
        if model_records > MAX_MODEL_RECORDS {
            return bad("too many object definitions, components or build items in model parts");
        }
        match read {
            Ok(m) => {
                queue_parts(&m, &mut names, &mut pending)?;
                parts.insert(key, m);
            }
            Err(e) => {
                failed.insert(key, in_part(&name, e));
            }
        }
    }
    let pkg = Package { root, parts, failed, names };
    let Some(model) = pkg.parts.get(&pkg.root) else { return bad("no root model") };
    let mut out = Vec::new();
    let mut warnings = Vec::new();
    let slice_stacks: usize = pkg.parts.values().map(|m| m.slice_stacks).sum();
    if slice_stacks > 0 {
        warnings.push(format!("{slice_stacks} slice stack(s) of the 3MF slice extension are not read: a body comes from the meshes of the objects"));
    }
    let texture_groups: usize = pkg.parts.values().map(|m| m.texture_groups).sum();
    if texture_groups > 0 {
        warnings.push(format!("{texture_groups} texture group(s) of the 3MF materials extension are not read: bodies keep their solid colour"));
    }
    let beam_lattices: usize = pkg.parts.values().map(|m| m.beam_lattices).sum();
    if beam_lattices > 0 {
        warnings.push(format!("{beam_lattices} beam lattice(s) of the 3MF beam lattice extension are not read: only triangle meshes are imported"));
    }
    let leading_notes = warnings.len();
    let mut total = 0usize;
    // Bodies of root model objects without a name of their own: (index in `out`, object id).
    let mut unnamed = Vec::new();
    let mut painted_bodies = 0usize;
    for (k, item) in model.build.iter().enumerate() {
        let part = item.part.as_ref().map_or(pkg.root.as_str(), |p| p.key.as_str());
        let mut mo = MeshObject::default();
        match flatten(&pkg, part, item.id, &item.xf, &mut mo, &mut Vec::new(), &mut total) {
            Ok(painted) if !mo.triangles.is_empty() => {
                painted_bodies += usize::from(painted);
                let name = pkg.parts.get(part).and_then(|m| m.objects.get(&item.id)).map(|o| o.name.trim().to_string()).filter(|n| !n.is_empty());
                if name.is_none() && part == pkg.root {
                    unnamed.push((out.len(), item.id));
                }
                mo.name = name.unwrap_or_else(|| format!("Mesh{}", k + 1));
                out.push(mo);
            }
            Ok(_) => warnings.push(format!("build item {} has no triangles", k + 1)),
            Err(e) => warnings.push(format!("build item {}: {e}", k + 1)),
        }
    }
    if painted_bodies > 0 {
        warnings.push(format!("{painted_bodies} body(ies) have faces of more than one colour, which are left out: a mesh body has one colour"));
    }
    // A slicer project names its objects in its settings (#3858). Those are read only when a body
    // needs a name, within what the model parts left of the budget, and settings that can't be
    // read only leave the generic names.
    if !unnamed.is_empty()
        && let Some(&idx) = entries.get(&part_key(SLICER_SETTINGS))
    {
        let names = match read_entry(&mut zip, idx, SLICER_SETTINGS, MAX_PART.saturating_sub(model_bytes)) {
            Ok(Some(xml)) => slicer_names(&xml),
            Ok(None) => Err("it expands past what the model parts left of the 1 GB budget".into()),
            Err(e) => Err(e.to_string()),
        };
        match names {
            Ok(names) => {
                for (i, id) in unnamed {
                    if let (Some(o), Some(name)) = (out.get_mut(i), names.get(&id)) {
                        o.name.clone_from(name);
                    }
                }
            }
            Err(e) => warnings.push(format!("object names in `{SLICER_SETTINGS}` not read: {e}")),
        }
    }
    if out.is_empty() {
        // Extension notes lead `warnings` when present; the build-item failure itself comes after
        // them, and both are said.
        let notes = warnings[..leading_notes].join("; ");
        let message = match (warnings.get(leading_notes), notes.is_empty()) {
            (Some(failure), false) => format!("{failure} ({notes})"),
            (Some(failure), true) => failure.clone(),
            (None, false) => notes,
            (None, true) => "no meshes to build".into(),
        };
        return bad(message);
    }
    Ok((out, warnings))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn tetra(name: &str) -> MeshObject {
        MeshObject {
            name: name.into(),
            positions: vec![Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(0.0, 10.0, 0.0), Vec3::new(0.0, 0.0, 10.0)],
            triangles: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]],
            color: None,
            ..Default::default()
        }
    }

    /// #9449: a thumbnail is the package's standard thumbnail part, so file managers show it;
    /// without one the package has only the model.
    #[test]
    fn a_thumbnail_is_the_package_thumbnail() {
        let png: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
        let bytes = write_3mf_parts(&[tetra("Cube")], &[], &[], Some(png)).unwrap();
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes.as_slice())).unwrap();
        assert_eq!(read_part(&mut zip, "Metadata/thumbnail.png").unwrap().as_deref(), Some(png));
        let rels = String::from_utf8(read_part(&mut zip, "_rels/.rels").unwrap().unwrap()).unwrap();
        assert!(
            rels.contains(
                r#"Target="/Metadata/thumbnail.png" Id="rel1" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/thumbnail""#
            ),
            "{rels}"
        );
        let types = String::from_utf8(read_part(&mut zip, "[Content_Types].xml").unwrap().unwrap()).unwrap();
        assert!(types.contains(r#"<Default Extension="png" ContentType="image/png"/>"#), "{types}");
        let (read, warnings) = read_3mf(&bytes).unwrap();
        assert!(warnings.is_empty() && read.len() == 1, "{warnings:?}");

        let plain = write_3mf_parts(&[tetra("Cube")], &[], &[], None).unwrap();
        assert_eq!(zip::ZipArchive::new(Cursor::new(plain.as_slice())).unwrap().len(), 3);
    }

    /// #8139: objects in a part are written once as meshes and built once, as one object whose
    /// components are those meshes; the others are built on their own, as before. Read back, the
    /// part is one object named after it, with every triangle of its meshes.
    #[test]
    fn a_part_is_one_object_whose_components_are_its_meshes() {
        let objects = [tetra("Cube"), tetra("Dome"), tetra("Loose")];
        let x = model_xml_parts(&objects, &[("Bracket:1".into(), vec![0, 1])], &[]);
        assert_eq!(x.matches("<mesh>").count(), 3, "{x}");
        assert!(x.contains("<object id=\"5\" type=\"model\" name=\"Bracket:1\">"), "{x}");
        assert!(x.contains("<component objectid=\"2\"/>") && x.contains("<component objectid=\"3\"/>"), "{x}");
        let build = x.split("<build>").nth(1).unwrap_or_default();
        assert_eq!(build.matches("<item ").count(), 2, "{x}");
        assert!(build.contains("objectid=\"4\"") && build.contains("objectid=\"5\""), "{x}");
        let (read, warnings) = read_3mf(&write_3mf_parts(&objects, &[("Bracket:1".into(), vec![0, 1])], &[], None).unwrap()).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        let names: Vec<&str> = read.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(names, ["Loose", "Bracket:1"]);
        assert_eq!(read[1].triangles.len(), 8);
        // Without parts the file is as before: one built object per mesh.
        assert_eq!(model_xml_parts(&objects, &[], &[]), model_xml_with(&objects, &[]));
        assert_eq!(model_xml_with(&objects, &[]).split("<build>").nth(1).unwrap_or_default().matches("<item ").count(), 3);
        // A part of one object, an index out of range, or one already in a part makes nothing new.
        for parts in [vec![("One".to_string(), vec![2])], vec![("Out".to_string(), vec![0, 7])]] {
            assert_eq!(model_xml_parts(&objects, &parts, &[]), model_xml_with(&objects, &[]), "{parts:?}");
        }
        let x = model_xml_parts(&objects, &[("A".into(), vec![0, 1]), ("B".into(), vec![1, 2])], &[]);
        assert!(x.contains("name=\"A\"") && !x.contains("name=\"B\""), "{x}");
    }

    /// #28199: a part written as one mesh is one object with no components, whose mesh holds the
    /// triangles of every member, each member indexed on its own: two members on the same points
    /// (bodies that touch) keep their own vertices, so each stays a closed shell. Each triangle
    /// keeps its member's colour, the object takes the first member's. An object not in the part
    /// is built on its own as before, and a part with a face tagged member stays components.
    #[test]
    fn a_part_written_as_one_mesh_keeps_each_member_a_shell_of_its_own() {
        let mut cube = tetra("Cube");
        cube.color = Some([1.0, 0.0, 0.0]);
        let mut dome = tetra("Dome");
        dome.color = Some([0.0, 0.0, 1.0]);
        let objects = [cube, dome, tetra("Loose")];
        let parts = [("Bracket:1".to_string(), vec![0, 1])];
        let x = model_xml_parts_as(&objects, &parts, &[], PartsAs::OneMesh);
        assert!(!x.contains("<components>"), "{x}");
        assert_eq!(x.matches("<mesh>").count(), 2, "the part's mesh and Loose's: {x}");
        // base materials: Cube 0, Dome 1, Loose 2; Loose is id 4, the part id 5
        assert!(x.contains("<object id=\"5\" type=\"model\" name=\"Bracket:1\" pid=\"1\" pindex=\"0\">"), "{x}");
        let part = x.split("name=\"Bracket:1\"").nth(1).and_then(|r| r.split("</object>").next()).unwrap_or_default();
        assert_eq!(part.matches("<vertex ").count(), 8, "both members' vertices, not welded together: {part}");
        assert_eq!(part.matches("<triangle ").count(), 8, "{part}");
        assert_eq!(part.matches("p1=\"0\"").count(), 4, "Cube's triangles in its colour: {part}");
        assert_eq!(part.matches("p1=\"1\"").count(), 4, "Dome's triangles in its colour: {part}");
        assert!(part.contains("<triangle v1=\"4\" v2=\"6\" v3=\"5\""), "Dome's first triangle after Cube's vertices: {part}");
        let build = x.split("<build>").nth(1).unwrap_or_default();
        assert_eq!(build.matches("<item ").count(), 2, "{x}");
        assert!(build.contains("objectid=\"4\"") && build.contains("objectid=\"5\""), "{x}");
        // Read back: Loose, then the part with every triangle of its members.
        let bytes = write_3mf_parts_as(&objects, &parts, &[], None, PartsAs::OneMesh).unwrap();
        let (read, warnings) = read_3mf(&bytes).unwrap();
        // The part is one mesh of two colours, and reads back as one body with one of them.
        assert_eq!(warnings, ["1 body(ies) have faces of more than one colour, which are left out: a mesh body has one colour"]);
        assert_eq!(read.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(), ["Loose", "Bracket:1"]);
        assert_eq!(read[1].triangles.len(), 8);
        // Loose has no colour of its own and takes none from the file's base materials.
        assert_eq!((read[0].color, read[1].color), (None, Some([1.0, 0.0, 0.0])));
        // A part of plain members in a coloured file points at no material, nor do its triangles.
        let mut red = tetra("Red");
        red.color = Some([1.0, 0.0, 0.0]);
        let plain = [tetra("Cube"), tetra("Dome"), red];
        let x = model_xml_parts_as(&plain, &parts, &[], PartsAs::OneMesh);
        let part = x.split("name=\"Bracket:1\"").nth(1).and_then(|r| r.split("</object>").next()).unwrap_or_default();
        assert!(part.starts_with('>') && !part.contains("pid="), "{x}");
        // Components stay the default, and a part with a tagged member stays components.
        assert_eq!(model_xml_parts_as(&objects, &parts, &[], PartsAs::Components), model_xml_parts(&objects, &parts, &[]));
        let mut tagged = objects.clone();
        tagged[0].tri_faces = vec![1, 1, 1, 1];
        tagged[0].faces = 1;
        assert_eq!(model_xml_parts_as(&tagged, &parts, &[], PartsAs::OneMesh), model_xml_parts(&tagged, &parts, &[]));
    }

    /// #34441: a copy is an object of its own name whose component is the mesh it repeats, moved;
    /// in a part it is a component of the part. Neither adds a mesh or a colour. The motion is a
    /// quarter turn about Z and a move by (100, 0.1, -3): (x, y, z) goes to
    /// (100 - y, x + 0.1, z - 3).
    #[test]
    fn a_copy_places_the_mesh_it_repeats() {
        let turn = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [100.0, 0.1, -3.0, 1.0]];
        let mut red = tetra("Red");
        red.color = Some([1.0, 0.0, 0.0]);
        let named = |name: &str| MeshObject { name: name.into(), ..Default::default() };
        // the copy comes before the mesh it repeats: the mesh is still written first
        let objects = [named("Copy <1>"), red.clone(), tetra("Lid"), named("Red:2"), named("Lid:2")];
        let copies: BTreeMap<usize, MeshCopy> = [(0, 1), (3, 1), (4, 2)].into_iter().map(|(k, of)| (k, MeshCopy::new(of, &turn).unwrap())).collect();
        let parts = [("Box:2".to_string(), vec![3, 4])];
        let x = model_xml_placed(&objects, &copies, &parts, &[], PartsAs::Components);
        assert_eq!((x.matches("<mesh>").count(), x.matches("<base ").count()), (2, 2), "{x}");
        assert!(x.contains("<component objectid=\"3\" transform=\"0 1 0 -1 0 0 0 0 1 100 0.1 -3\"/>"), "{x}");
        let bytes = write_3mf_placed(&objects, &copies, &parts, &[], None, PartsAs::Components).unwrap();
        let (read, warnings) = read_3mf(&bytes).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(read.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(), ["Copy <1>", "Red", "Lid", "Box:2"]);
        let moved: Vec<Vec3> = red.positions.iter().map(|p| Vec3::new(100.0 - p.y, p.x + 0.1, p.z - 3.0)).collect();
        assert_eq!((&read[0].positions, &read[0].triangles, read[0].color), (&moved, &red.triangles, red.color));
        assert_eq!((&read[1].positions, read[1].color, read[2].color), (&red.positions, red.color, None));
        assert_eq!((read[3].positions.len(), read[3].triangles.len()), (8, 8));

        // A mirroring, a scaling and a move no reader takes are no copy.
        let mut mirror = turn;
        mirror[2][2] = -1.0;
        let mut twice = solidcraft_doc::IDENTITY;
        twice[0][0] = 2.0;
        let mut far = solidcraft_doc::IDENTITY;
        far[3][0] = 1e12;
        for m in [mirror, twice, far] {
            assert_eq!(MeshCopy::new(0, &m), None, "{m:?}");
        }
    }

    /// A see-through object writes its alpha; triangles of faces with colours of their own
    /// point at their entries.
    #[test]
    fn face_colours_and_alpha() {
        let mut t = tetra("T");
        t.color = Some([0.125, 0.25, 0.75]);
        t.transparency = 0.5;
        t.looks = vec![([1.0, 0.0, 0.0], 0.0)];
        t.tri_looks = vec![0, 1, 0, 0];
        let model = model_xml(&[t]);
        assert!(model.contains("displaycolor=\"#2040BF80\""), "{model}");
        assert!(model.contains("displaycolor=\"#FF0000\""), "{model}");
        assert_eq!(model.matches("p1=\"1\"").count(), 1, "{model}");
    }

    /// The alpha a see-through object is written with reads back as its transparency.
    #[test]
    fn a_see_through_colour_reads_back_see_through() {
        let mut t = tetra("T");
        t.color = Some([1.0, 0.0, 0.0]);
        t.transparency = 0.5;
        let mut solid = tetra("S");
        solid.color = Some([0.0, 1.0, 0.0]);
        let (read, _) = read_3mf(&write_3mf(&[t, solid]).unwrap()).unwrap();
        assert!((read[0].transparency - 0.5).abs() < 0.01, "{}", read[0].transparency);
        assert_eq!((read[0].color, read[1].color, read[1].transparency), (Some([1.0, 0.0, 0.0]), Some([0.0, 1.0, 0.0]), 0.0));
    }

    /// A body placing meshes of different materials is see-through only when all of them are, in
    /// whichever order the file lists them.
    #[test]
    fn a_body_with_an_opaque_member_reads_back_opaque() {
        let mesh = "<mesh><vertices><vertex x=\"0\" y=\"0\" z=\"0\"/><vertex x=\"1\" y=\"0\" z=\"0\"/><vertex x=\"0\" y=\"1\" z=\"0\"/>\
                    </vertices><triangles><triangle v1=\"0\" v2=\"1\" v3=\"2\"/></triangles></mesh>";
        let body = |id: u32, a: u32, b: u32| {
            format!("<object id=\"{id}\"><components><component objectid=\"{a}\"/><component objectid=\"{b}\"/></components></object>")
        };
        let model = format!(
            "<model unit=\"millimeter\" xmlns=\"{CORE_NS}\"><resources><basematerials id=\"1\">\
             <base name=\"glass\" displaycolor=\"#FF000080\"/><base name=\"paint\" displaycolor=\"#00FF00\"/></basematerials>\
             <object id=\"2\" pid=\"1\" pindex=\"0\">{mesh}</object><object id=\"3\" pid=\"1\" pindex=\"1\">{mesh}</object>\
             <object id=\"4\">{mesh}</object>{}{}{}{}</resources>\
             <build><item objectid=\"5\"/><item objectid=\"6\"/><item objectid=\"7\"/><item objectid=\"8\"/></build></model>",
            body(5, 2, 3),
            body(6, 3, 2),
            body(7, 2, 4),
            body(8, 2, 2),
        );
        let (read, _) = read_3mf(&package_bytes(&[("3D/3dmodel.model", model.as_bytes())])).unwrap();
        let through: Vec<bool> = read.iter().map(|o| o.transparency > 0.0).collect();
        assert_eq!(through, [false, false, false, true]);
    }

    /// A display colour reads as `#RRGGBB` or `#RRGGBBAA` with spaces around it, and nothing
    /// else does: `from_str_radix` alone would read `+F` as 15.
    #[test]
    fn display_colours_read_only_hex_digits() {
        assert_eq!(color(" #FF000080 "), Some([1.0, 0.0, 0.0]));
        assert_eq!(color("#00ff00"), Some([0.0, 1.0, 0.0]));
        for bad in ["#+F0000", "#0000+F", "FF0000", "#FF00", "#FF0000F"] {
            assert_eq!(color(bad), None, "{bad}");
        }
    }

    /// A body takes its colour from a colour group (the Materials extension) as from base materials:
    /// `pid` names the group and `pindex` the colour in it, the first when it is left out. A group
    /// without an id, an index past its end and a colour that can't be read leave the body plain.
    #[test]
    fn a_body_takes_its_colour_from_a_colour_group() {
        let object = |id: u32, look: &str| tet_object(id, "", 1.0).replacen(" type=", &format!(" {look} type="), 1);
        let model = format!(
            r##"<?xml version="1.0"?><model unit="millimeter" xmlns="{CORE_NS}" xmlns:m="http://schemas.microsoft.com/3dmanufacturing/material/2015/02"><resources><m:colorgroup><m:color color="#123456"/></m:colorgroup><m:colorgroup id="1"><m:color color="#FF0000FF"/><m:color color="#0000FF"/><m:color color="blue"/></m:colorgroup><basematerials id="2"><base name="g" displaycolor="#00FF00"/></basematerials>{}</resources><build>{}</build></model>"##,
            [
                (10, r#"pid="1""#),
                (11, r#"pid="1" pindex="1""#),
                (12, r#"pid="2" pindex="0""#),
                (13, r#"pid="1" pindex="2""#),
                (14, r#"pid="1" pindex="9""#),
                (15, "")
            ]
            .map(|(id, look)| object(id, look))
            .concat(),
            [10, 11, 12, 13, 14, 15].map(|id| format!(r#"<item objectid="{id}"/>"#)).concat(),
        );
        let (objects, warnings) = read_3mf(&package(&model, None)).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        let colors: Vec<_> = objects.iter().map(|o| o.color).collect();
        assert_eq!(colors, [Some([1.0, 0.0, 0.0]), Some([0.0, 0.0, 1.0]), Some([0.0, 1.0, 0.0]), None, None, None]);
    }

    /// A body has one colour, so an import says how many bodies lose the colours of their faces.
    #[test]
    fn a_body_with_faces_of_several_colours_is_named_in_a_warning() {
        // A tetrahedron of its object's colour, one triangle of it painted with entry `p1`.
        let object = |id: u32, p1: &str| {
            tet_object(id, "", 1.0).replacen(" type=", r#" pid="1" pindex="0" type="#, 1).replacen(r#"v3="1""#, &format!(r#"v3="1" p1="{p1}""#), 1)
        };
        // Two painted bodies, one of them placing its painted mesh as a component; and one whose
        // painted triangle has the colour of the rest.
        let model = format!(
            r##"<?xml version="1.0"?><model unit="millimeter" xmlns="{CORE_NS}"><resources><basematerials id="1"><base name="red" displaycolor="#FF0000"/><base name="blue" displaycolor="#0000FF"/><base name="red too" displaycolor="#FF0000"/></basematerials>{}{}<object id="5"><components><component objectid="2"/></components></object></resources><build><item objectid="2"/><item objectid="3"/><item objectid="5"/></build></model>"##,
            object(2, "1"),
            object(3, "2"),
        );
        let (objects, warnings) = read_3mf(&package(&model, None)).unwrap();
        assert_eq!(objects.len(), 3);
        assert_eq!(warnings, ["2 body(ies) have faces of more than one colour, which are left out: a mesh body has one colour"]);
    }

    /// More different triangle properties than are kept are no colours lost by themselves: the
    /// warning needs two colours among them.
    #[test]
    fn many_triangle_properties_of_one_colour_raise_no_warning() {
        let count = MAX_PROPS + 4;
        // Each triangle names an entry of its own; `second` is the colour of every other entry.
        let read = |second: &str| {
            let bases: String =
                (0..count).map(|i| format!(r#"<base name="m{i}" displaycolor="{}"/>"#, if i % 2 == 0 { "#FF0000" } else { second })).collect();
            let triangles: String = (0..count).map(|i| format!(r#"<triangle v1="0" v2="1" v3="2" p1="{i}"/>"#)).collect();
            let model = format!(
                r#"<?xml version="1.0"?><model unit="millimeter" xmlns="{CORE_NS}"><resources><basematerials id="1">{bases}</basematerials><object id="2" pid="1" pindex="0"><mesh><vertices><vertex x="0" y="0" z="0"/><vertex x="1" y="0" z="0"/><vertex x="0" y="1" z="0"/></vertices><triangles>{triangles}</triangles></mesh></object></resources><build><item objectid="2"/></build></model>"#
            );
            read_3mf(&package(&model, None)).unwrap().1
        };
        assert_eq!(read("#FF0000"), Vec::<String>::new());
        assert_eq!(read("#0000FF"), ["1 body(ies) have faces of more than one colour, which are left out: a mesh body has one colour"]);
    }

    /// A triangle's own `pid` and `p1` colour it in place of its object's (Core specification,
    /// triangle properties). A body takes one colour: the one all its triangles show, or else its
    /// object's.
    #[test]
    fn a_body_takes_the_colour_all_its_triangles_show() {
        // The four triangles of a tetrahedron, each with its own attributes.
        let object = |id: u32, look: &str, tris: [&str; 4]| {
            let mut x = tet_object(id, "", 1.0).replacen(" type=", &format!(" {look} type="), 1);
            for (v, a) in [
                (r#"v1="0" v2="2" v3="1""#, tris[0]),
                (r#"v1="0" v2="1" v3="3""#, tris[1]),
                (r#"v1="1" v2="2" v3="3""#, tris[2]),
                (r#"v1="0" v2="3" v3="2""#, tris[3]),
            ] {
                x = x.replacen(v, &format!("{v} {a}"), 1);
            }
            x
        };
        let read = |objects: &[String], ids: &[u32]| {
            let model = format!(
                r##"<?xml version="1.0"?><model unit="millimeter" xmlns="{CORE_NS}"><resources><basematerials id="1"><base name="grey" displaycolor="#808080"/><base name="red" displaycolor="#FF0000"/><base name="blue" displaycolor="#0000FF"/><base name="red too" displaycolor="#FF0000"/><base name="clear red" displaycolor="#FF000080"/></basematerials>{}</resources><build>{}</build></model>"##,
                objects.concat(),
                ids.iter().map(|id| format!(r#"<item objectid="{id}"/>"#)).collect::<String>(),
            );
            read_3mf(&package(&model, None)).unwrap()
        };
        let grey = Some([128.0 / 255.0; 3].map(|v: f64| v as f32));
        let (red, blue) = (Some([1.0, 0.0, 0.0]), Some([0.0, 0.0, 1.0]));
        let grey_object = r#"pid="1" pindex="0""#;
        // All red: over a grey object, with no object colour, by the object's group alone (`p1`),
        // through two entries of the same red, and with corners that all say so.
        let (objects, warnings) = read(
            &[
                object(2, grey_object, [r#"pid="1" p1="1""#; 4]),
                object(3, "", [r#"pid="1" p1="1""#; 4]),
                object(4, grey_object, [r#"p1="1""#; 4]),
                object(5, grey_object, [r#"p1="1""#, r#"p1="3""#, r#"p1="1""#, r#"p1="3""#]),
                object(6, grey_object, [r#"p1="1" p2="3" p3="1""#; 4]),
            ],
            &[2, 3, 4, 5, 6],
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(objects.iter().map(|o| o.color).collect::<Vec<_>>(), [red; 5]);
        // A see-through red on every triangle makes the body see-through.
        let (objects, _) = read(&[object(2, grey_object, [r#"p1="4""#; 4])], &[2]);
        assert_eq!(objects[0].color, red);
        assert!((objects[0].transparency - 127.0 / 255.0).abs() < 1e-6, "{}", objects[0].transparency);
        // Several colours keep the object's: two on the triangles, one triangle left to a blue
        // object, and corners that differ. A group that isn't there, or a property that is not a number,
        // colours nothing.
        let (objects, warnings) = read(
            &[
                object(2, grey_object, [r#"p1="1""#, r#"p1="2""#, r#"p1="1""#, r#"p1="1""#]),
                object(3, r#"pid="1" pindex="2""#, [r#"p1="1""#, "", r#"p1="1""#, r#"p1="1""#]),
                object(4, grey_object, [r#"p1="1" p2="2" p3="1""#; 4]),
                object(5, grey_object, [r#"pid="9" p1="1""#; 4]),
                object(6, grey_object, [r#"pid="x" p1="1""#; 4]),
                object(7, grey_object, [r#"p1="1" p2="x""#; 4]),
                object(8, grey_object, [r#"p1="1" p3="-1""#; 4]),
            ],
            &[2, 3, 4, 5, 6, 7, 8],
        );
        assert_eq!(objects.iter().map(|o| o.color).collect::<Vec<_>>(), [grey, blue, grey, grey, grey, grey, grey]);
        // The first three show several colours; the others show none.
        assert_eq!(warnings, ["3 body(ies) have faces of more than one colour, which are left out: a mesh body has one colour"]);
    }

    /// A package of these parts (name, contents).
    pub(crate) fn package_bytes(parts: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let o = zip::write::SimpleFileOptions::default();
        for (name, data) in parts {
            zip.start_file(*name, o).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    /// A package of these text parts (name, contents).
    fn package_parts(parts: &[(&str, &str)]) -> Vec<u8> {
        package_bytes(&parts.iter().map(|(n, d)| (*n, d.as_bytes())).collect::<Vec<_>>())
    }

    fn package(model: &str, rels: Option<&str>) -> Vec<u8> {
        let mut parts: Vec<(&str, &str)> = rels.map(|r| ("_rels/.rels", r)).into_iter().collect();
        parts.push(("3D/3dmodel.model", model));
        package_parts(&parts)
    }

    const PRODUCTION: &str = r#"xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02" xmlns:p="http://schemas.microsoft.com/3dmanufacturing/production/2015/06" requiredextensions="p""#;
    const OBJECTS_PART: &str = "3D/Objects/object_1.model";

    /// Object `id`: a tetrahedron with legs of `s` along the axes (volume s³/6).
    fn tet_object(id: u32, name: &str, s: f64) -> String {
        format!(
            r#"<object id="{id}" type="model" name="{name}"><mesh><vertices><vertex x="0" y="0" z="0"/><vertex x="{s}" y="0" z="0"/><vertex x="0" y="{s}" z="0"/><vertex x="0" y="0" z="{s}"/></vertices><triangles><triangle v1="0" v2="2" v3="1"/><triangle v1="0" v2="1" v3="3"/><triangle v1="1" v2="2" v3="3"/><triangle v1="0" v2="3" v3="2"/></triangles></mesh></object>"#
        )
    }

    /// A model part holding `objects`, in `unit`, with no build items of its own.
    fn model_part(unit: &str, objects: &str) -> String {
        format!(r#"<?xml version="1.0"?><model unit="{unit}" {PRODUCTION}><resources>{objects}</resources><build/></model>"#)
    }

    fn volume(o: &MeshObject) -> f64 {
        let p = |i: u32| o.positions[i as usize];
        o.triangles.iter().map(|t| p(t[0]).dot(p(t[1]).cross(p(t[2])))).sum::<f64>() / 6.0
    }

    /// The model parts (name, XML) of a multi-part project as slicers save it: the root model's
    /// object is two components in another model part, which holds the meshes.
    pub(crate) fn production_parts() -> [(&'static str, String); 2] {
        let root = format!(
            r#"<?xml version="1.0"?><model unit="millimeter" {PRODUCTION}><resources><object id="10" type="model" name="Pair"><components>
<component p:path="/3D/Objects/object_1.model" objectid="1"/>
<component p:path="/3D/Objects/object_1.model" objectid="2" transform="1 0 0 0 1 0 0 0 1 5 0 0"/>
</components></object></resources><build><item objectid="10" transform="1 0 0 0 1 0 0 0 1 0 0 2"/></build></model>"#
        );
        let objects = model_part("millimeter", &format!("{}{}", tet_object(1, "A", 1.0), tet_object(2, "B", 2.0)));
        [("3D/3dmodel.model", root), (OBJECTS_PART, objects)]
    }

    pub(crate) fn production_package() -> Vec<u8> {
        let [(r, root), (o, objects)] = production_parts();
        package_parts(&[(r, &root), (o, &objects)])
    }

    /// Objects kept in a model part of their own (3MF Production extension) come in with their
    /// components' and the build item's transforms (#2089).
    #[test]
    fn components_in_other_model_parts() {
        let (objs, warnings) = read_3mf(&production_package()).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(objs.len(), 1);
        let o = &objs[0];
        assert_eq!(o.name, "Pair");
        assert_eq!(o.triangles.len(), 8);
        assert!((volume(o) - (1.0 + 8.0) / 6.0).abs() < 1e-9, "{}", volume(o));
        // B moved 5 along x by its component, both 2 up by the build item.
        let max_x = o.positions.iter().map(|p| p.x).fold(f64::MIN, f64::max);
        assert!((max_x - 7.0).abs() < 1e-9, "{max_x}");
        assert!(o.positions.iter().all(|p| p.z >= 2.0 - 1e-9 && p.z <= 4.0 + 1e-9));
    }

    /// Build items can name another part too, part names compare without regard to case, and
    /// each part has its own unit: positions come out in millimetres, translations in the unit
    /// of the part that names them.
    #[test]
    fn build_items_in_other_model_parts_and_their_units() {
        let root = format!(
            r#"<model unit="millimeter" {PRODUCTION}><resources/><build>
<item p:path="/3D/Objects/object_1.model" objectid="1" transform="1 0 0 0 1 0 0 0 1 5 0 0"/>
<item p:path="/3d/objects/OBJECT_1.model" objectid="2"/></build></model>"#
        );
        let objects = model_part("centimeter", &format!("{}{}", tet_object(1, "A", 1.0), tet_object(2, "B", 2.0)));
        let (objs, warnings) = read_3mf(&package_parts(&[("3D/3dmodel.model", &root), (OBJECTS_PART, &objects)])).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        let names: Vec<&str> = objs.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(names, ["A", "B"]);
        // A: legs of 1 cm, moved 5 mm; B: legs of 2 cm.
        assert!((volume(&objs[0]) - 1000.0 / 6.0).abs() < 1e-6 && (volume(&objs[1]) - 8000.0 / 6.0).abs() < 1e-6);
        let xs = |o: &MeshObject| o.positions.iter().map(|p| p.x).fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(x), b.max(x)));
        assert_eq!(xs(&objs[0]), (5.0, 15.0));
        assert_eq!(xs(&objs[1]), (0.0, 20.0));
    }

    #[test]
    fn xml_attributes_skip_repeated_qualified_names() {
        let mut tag = String::from(r#"<object id="1" xmlns:a="urn:a" xmlns:b="urn:b""#);
        for i in 0..256 {
            tag.push_str(&format!(r#" extra{i}="{i}""#));
        }
        tag.push_str(r#" id="ignored" a:label="first" b:label="second" a:label="ignored" />"#);
        let mut rd = Reader::from_str(&tag);
        let Event::Empty(e) = rd.read_event().unwrap() else { panic!("expected empty object") };
        let a = attrs(&e);
        assert_eq!(a.get("id").map(String::as_str), Some("1"));
        // Distinct qualified names still use the existing last-local-name rule.
        assert_eq!(a.get("label").map(String::as_str), Some("second"));
        for i in 0..256 {
            assert_eq!(a.get(&format!("extra{i}")), Some(&i.to_string()));
        }
    }

    #[test]
    fn malformed_attribute_does_not_make_later_duplicate_valid() {
        let mut reader = Reader::from_str(r#"<vertex x=12 x="5" y="0" z="0"/>"#);
        let Event::Empty(e) = reader.read_event().unwrap() else { panic!("expected empty vertex") };
        let a = attrs(&e);
        assert_eq!(a.get("x"), None);
        assert_eq!(a.get("y").map(String::as_str), Some("0"));
        assert_eq!(a.get("z").map(String::as_str), Some("0"));
    }

    #[test]
    fn model_records_share_one_budget_across_parts() {
        let root = br#"<model><resources><object id="1"><components><component objectid="2"/></components></object></resources><build><item objectid="1"/></build></model>"#;
        let part = br#"<model><resources><object id="2"/></resources><build><item objectid="2"/></build></model>"#;
        let mut records = MAX_MODEL_RECORDS - 4;
        let model = parse_model(root, true, &mut records).unwrap();
        assert_eq!(model.objects.len(), 1);
        assert_eq!(model.build.len(), 1);
        assert_eq!(records, MAX_MODEL_RECORDS - 1);
        let model = parse_model(part, false, &mut records).unwrap();
        assert_eq!(model.objects.len(), 1);
        assert!(model.build.is_empty());
        assert_eq!(records, MAX_MODEL_RECORDS);
        let error = parse_model(part, false, &mut records).err().unwrap();
        assert!(error.to_string().contains("too many object definitions"));
        assert_eq!(records, MAX_MODEL_RECORDS + 1);
    }

    #[test]
    fn model_record_budget_counts_repeated_object_ids_and_empty_build_items() {
        let mut records = MAX_MODEL_RECORDS - 1;
        let repeated = br#"<model><resources><object id="1"/><object id="1"/></resources></model>"#;
        assert!(parse_model(repeated, true, &mut records).is_err());
        let mut records = MAX_MODEL_RECORDS - 1;
        let items = br#"<model><build><item objectid="1"/><item objectid="1"/></build></model>"#;
        assert!(parse_model(items, true, &mut records).is_err());
    }

    #[test]
    fn hostile_model_parts_are_errors() {
        let root = |components: &str| {
            format!(
                r#"<model unit="millimeter" {PRODUCTION}><resources><object id="10" type="model"><components>{components}</components></object></resources><build><item objectid="10"/></build></model>"#
            )
        };
        let to_objects = r#"<component p:path="/3D/Objects/object_1.model" objectid="1"/>"#;
        let tet = model_part("millimeter", &tet_object(1, "A", 1.0));
        let looped = model_part(
            "millimeter",
            r#"<object id="1" type="model"><components><component p:path="/3D/3dmodel.model" objectid="10"/></components></object>"#,
        );
        let many: String = (0..=MAX_ENTRIES).map(|i| format!(r#"<component p:path="/p{i}.model" objectid="1"/>"#)).collect();
        // Each with the message it must give: before the production extension was read, every
        // one of these failed alike, on the first `p:path`.
        let cases = [
            // A part that isn't in the package (named as written), one outside it and an empty name.
            (
                package_parts(&[("3D/3dmodel.model", &root(r#"<component p:path="/3D/Objects/Missing.model" objectid="1"/>"#))]),
                "no model part `/3D/Objects/Missing.model`",
            ),
            (
                package_parts(&[("3D/3dmodel.model", &root(r#"<component p:path="/../../etc/passwd" objectid="1"/>"#)), (OBJECTS_PART, &tet)]),
                "no model part `/../../etc/passwd`",
            ),
            (package_parts(&[("3D/3dmodel.model", &root(r#"<component p:path="" objectid="1"/>"#)), (OBJECTS_PART, &tet)]), "no model part ``"),
            // An object the part doesn't have.
            (
                package_parts(&[
                    ("3D/3dmodel.model", &root(r#"<component p:path="/3D/Objects/object_1.model" objectid="7"/>"#)),
                    (OBJECTS_PART, &tet),
                ]),
                "missing object 7 in model part `/3D/Objects/object_1.model`",
            ),
            // A part that is no model.
            (
                package_parts(&[("3D/3dmodel.model", &root(to_objects)), (OBJECTS_PART, "not xml")]),
                "model part `/3D/Objects/object_1.model`: no <model> element",
            ),
            // Parts that place each other in a loop.
            (package_parts(&[("3D/3dmodel.model", &root(to_objects)), (OBJECTS_PART, &looped)]), "components place each other in a loop"),
            // More part names than a package can hold.
            (package_parts(&[("3D/3dmodel.model", &root(&many))]), "objects name more than 10000 model parts"),
        ];
        for (i, (c, msg)) in cases.iter().enumerate() {
            let err = read_3mf(c).map(|_| ()).unwrap_err().to_string();
            assert!(err.contains(msg), "case {i}: {err}");
        }
        // A placement whose part is missing is reported; the others still come in.
        let two = format!(
            r#"<model unit="millimeter" {PRODUCTION}><resources/><build><item p:path="/3D/Objects/object_1.model" objectid="1"/><item p:path="/gone.model" objectid="1"/></build></model>"#
        );
        let (objs, warnings) = read_3mf(&package_parts(&[("3D/3dmodel.model", &two), (OBJECTS_PART, &tet)])).unwrap();
        assert_eq!(objs.len(), 1);
        assert!(warnings.iter().any(|w| w.contains("build item 2") && w.contains("gone.model")), "{warnings:?}");
    }

    /// The root model: `objects`, and a build of `items`.
    fn root_model(objects: &str, items: &str) -> String {
        format!(r#"<?xml version="1.0"?><model unit="millimeter" {PRODUCTION}><resources>{objects}</resources><build>{items}</build></model>"#)
    }

    /// Object `id` made of components: (`p:path`, or "" for none, and object id).
    fn assembly(id: u32, components: &[(&str, u32)]) -> String {
        let c: String = components
            .iter()
            .map(|(path, oid)| match *path {
                "" => format!(r#"<component objectid="{oid}"/>"#),
                path => format!(r#"<component p:path="{path}" objectid="{oid}"/>"#),
            })
            .collect();
        format!(r#"<object id="{id}" type="model"><components>{c}</components></object>"#)
    }

    /// A component without `p:path` in another part is in that part, not in the root, which has
    /// an object of the same id too (T1 of the review of #2127).
    #[test]
    fn components_without_a_path_stay_in_their_part() {
        let root =
            root_model(&format!("{}{}", tet_object(2, "Root", 5.0), assembly(10, &[("/3D/Objects/object_1.model", 1)])), r#"<item objectid="10"/>"#);
        let objects = model_part("millimeter", &format!("{}{}", assembly(1, &[("", 2)]), tet_object(2, "Child", 2.0)));
        let (objs, warnings) = read_3mf(&package_parts(&[("3D/3dmodel.model", &root), (OBJECTS_PART, &objects)])).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(objs.len(), 1);
        assert!((volume(&objs[0]) - 8.0 / 6.0).abs() < 1e-9, "the child's object 2, not the root's: {}", volume(&objs[0]));
    }

    /// Parts number their objects on their own, so root object 1 placing object 1 of another part
    /// is no loop (T2).
    #[test]
    fn the_same_id_in_two_parts_is_no_loop() {
        let root = root_model(&assembly(1, &[("/3D/Objects/object_1.model", 1)]), r#"<item objectid="1"/>"#);
        let objects = model_part("millimeter", &tet_object(1, "A", 1.0));
        let (objs, warnings) = read_3mf(&package_parts(&[("3D/3dmodel.model", &root), (OBJECTS_PART, &objects)])).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(objs.len() == 1 && (volume(&objs[0]) - 1.0 / 6.0).abs() < 1e-9);
    }

    /// A package shaped like a slicer project (Bambu Studio, OrcaSlicer): object UUIDs, printable
    /// build items, thumbnails, slicer configs, and the meshes in a part of their own with an empty
    /// build (T3). Each object on the plate is one body with all its volumes, named as in the
    /// slicer's config (#3858). The rest of the config (which volumes are modifiers) isn't read, so
    /// the modifier comes in as solid.
    #[test]
    fn slicer_project_package() {
        let ns = r#"xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02" xmlns:BambuStudio="http://schemas.bambulab.com/package/2021" xmlns:p="http://schemas.microsoft.com/3dmanufacturing/production/2015/06" requiredextensions="p""#;
        let uuid = |n: u32| format!("{n:08x}-61cb-4c03-9d28-80fed5dfa1dc");
        let component = |oid: u32| {
            format!(
                r#"<component p:path="/3D/Objects/object_1.model" objectid="{oid}" p:UUID="{}" transform="1 0 0 0 1 0 0 0 1 0 0 0"/>"#,
                uuid(100 + oid)
            )
        };
        let root = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<model unit="millimeter" xml:lang="en-US" {ns}>
 <metadata name="Application">BambuStudio-02.03.00.70</metadata>
 <metadata name="BambuStudio:3mfVersion">1</metadata>
 <resources>
  <object id="2" p:UUID="{}" type="model"><components>{}</components></object>
  <object id="4" p:UUID="{}" type="model"><components>{}{}</components></object>
 </resources>
 <build p:UUID="{}">
  <item objectid="2" p:UUID="{}" transform="1 0 0 0 1 0 0 0 1 128 128 0" printable="1"/>
  <item objectid="4" p:UUID="{}" transform="1 0 0 0 1 0 0 0 1 90 128 0" printable="1"/>
 </build>
</model>"#,
            uuid(2),
            component(1),
            uuid(4),
            component(3),
            component(5),
            uuid(200),
            uuid(201),
            uuid(202)
        );
        let mesh = |id: u32, s: f64| tet_object(id, "", s).replace(r#" name="""#, &format!(r#" p:UUID="{}""#, uuid(300 + id)));
        let objects = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<model unit="millimeter" xml:lang="en-US" {ns}>
 <metadata name="BambuStudio:3mfVersion">1</metadata>
 <resources>{}{}{}</resources>
 <build/>
</model>"#,
            mesh(1, 10.0),
            mesh(3, 20.0),
            mesh(5, 4.0)
        );
        let settings = r#"<?xml version="1.0" encoding="UTF-8"?>
<config>
  <object id="2"><metadata key="name" value="Cube"/><part id="1" subtype="normal_part"><metadata key="name" value="Cube"/></part></object>
  <object id="4"><metadata key="name" value="Bracket"/><part id="3" subtype="normal_part"/><part id="5" subtype="modifier_part"/></object>
  <plate><metadata key="plater_id" value="1"/><metadata key="thumbnail_file" value="Metadata/plate_1.png"/></plate>
</config>"#;
        let content_types = r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="model" ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml"/><Default Extension="png" ContentType="image/png"/></Types>"#;
        let rels = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/3dmodel.model" Id="rel-1" Type="{MODEL_REL}"/><Relationship Target="/Metadata/plate_1.png" Id="rel-2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/thumbnail"/></Relationships>"#
        );
        let model_rels = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/Objects/object_1.model" Id="rel-1" Type="{MODEL_REL}"/></Relationships>"#
        );
        let png: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
        let package = package_bytes(&[
            ("[Content_Types].xml", content_types.as_bytes()),
            ("_rels/.rels", rels.as_bytes()),
            ("3D/3dmodel.model", root.as_bytes()),
            ("3D/_rels/3dmodel.model.rels", model_rels.as_bytes()),
            (OBJECTS_PART, objects.as_bytes()),
            ("Metadata/model_settings.config", settings.as_bytes()),
            ("Metadata/project_settings.config", br#"{"layer_height": "0.2"}"#),
            ("Metadata/plate_1.png", png),
            ("Metadata/plate_1_small.png", png),
        ]);
        let (objs, warnings) = read_3mf(&package).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        let names: Vec<&str> = objs.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(names, ["Cube", "Bracket"]);
        assert_eq!((objs[0].triangles.len(), objs[1].triangles.len()), (4, 8));
        assert!((volume(&objs[0]) - 1000.0 / 6.0).abs() < 1e-6, "{}", volume(&objs[0]));
        assert!((volume(&objs[1]) - (8000.0 + 64.0) / 6.0).abs() < 1e-6, "{}", volume(&objs[1]));
        assert!(objs[0].positions.iter().all(|p| p.x >= 128.0 - 1e-9 && p.y >= 128.0 - 1e-9));
    }

    /// The body names and warnings of a package with slicer settings `settings` (or none): root
    /// objects 2 and 6 without a name and 4 named `Own`, each placing the tetrahedron of the
    /// objects part, one build item each, and a fourth build item placing that tetrahedron itself.
    fn named_by_settings(settings: Option<&str>) -> (Vec<String>, Vec<String>) {
        let path = "/3D/Objects/object_1.model";
        let own = assembly(4, &[(path, 1)]).replace(r#"type="model""#, r#"type="model" name="Own""#);
        let root = root_model(
            &format!("{}{own}{}", assembly(2, &[(path, 1)]), assembly(6, &[(path, 1)])),
            &format!(r#"<item objectid="2"/><item objectid="4"/><item objectid="6"/><item p:path="{path}" objectid="1"/>"#),
        );
        let part = model_part("millimeter", &tet_object(1, "", 1.0));
        let mut parts = vec![("3D/3dmodel.model", root.as_str()), (OBJECTS_PART, part.as_str())];
        parts.extend(settings.map(|s| (SLICER_SETTINGS, s)));
        let (objs, warnings) = read_3mf(&package_parts(&parts)).unwrap();
        (objs.into_iter().map(|o| o.name).collect(), warnings)
    }

    /// Slicer settings name the root objects that have no name of their own, by object id, with
    /// the object's first name, trimmed (#3858). A name in the model comes first; the names of
    /// an object's parts, settings outside an object, objects the build doesn't place and objects
    /// of other model parts change nothing.
    #[test]
    fn slicer_settings_name_unnamed_objects() {
        let settings = r#"<?xml version="1.0" encoding="UTF-8"?>
<config>
  <metadata key="name" value="Stray"/>
  <object id="2"><metadata key="name" value=" Left wall "/><metadata key="extruder" value="1"/><metadata key="name" value="Second"/>
    <part id="1" subtype="normal_part"><metadata key="name" value="Volume"/></part></object>
  <object id="4"><metadata key="name" value="From settings"/></object>
  <object id="6"><metadata key="name" value=""/><part id="1" subtype="normal_part"><metadata key="name" value="Volume only"/></part></object>
  <object id="1"><metadata key="name" value="Not a root object"/></object>
  <object id="9"><metadata key="name" value="Not placed"/></object>
  <object><metadata key="name" value="No id"/></object>
</config>"#;
        let (names, warnings) = named_by_settings(Some(settings));
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(names, ["Left wall", "Own", "Mesh3", "Mesh4"]);
        // Without settings, the generic names as before.
        assert_eq!(named_by_settings(None), (vec!["Mesh1".into(), "Own".into(), "Mesh3".into(), "Mesh4".into()], Vec::new()));
    }

    /// Settings that can't be read never fail the import: the bodies keep the generic names, with
    /// a warning saying why. They are read only when a body needs a name, so a package whose
    /// objects all have one opens without a word about them.
    #[test]
    fn broken_slicer_settings_only_warn() {
        let generic: Vec<String> = ["Mesh1", "Own", "Mesh3", "Mesh4"].map(String::from).into();
        let deep = format!("<config>{}", "<object>".repeat(MAX_XML_DEPTH + 1));
        for (settings, why) in
            [(r#"<config><object id="2"><metadata key="name" value="A"/></config>"#, "config"), (deep.as_str(), "nested too deeply")]
        {
            let (names, warnings) = named_by_settings(Some(settings));
            assert_eq!(names, generic);
            assert!(
                warnings.len() == 1
                    && warnings[0].starts_with("object names in `Metadata/model_settings.config` not read: ")
                    && warnings[0].contains(why),
                "{warnings:?}"
            );
        }
        let [(r, root), (o, objects)] = production_parts();
        let (objs, warnings) = read_3mf(&package_parts(&[(r, &root), (o, &objects), (SLICER_SETTINGS, "<config><object>")])).unwrap();
        assert!(warnings.is_empty() && objs[0].name == "Pair", "{warnings:?}");
    }

    /// Placements in every part draw on one budget (T4): three parts fanning out 300 ways each
    /// (27 million placements of an empty object) stop at it, and only the build item that went
    /// over fails.
    ///
    /// The clock is not read: the budget is spent inside the reader, so the reader stops on its
    /// own and the test says what it wants to know, not how long it took. The one object that
    /// survives and the warning that names the build item that went over are what show the budget
    /// works (#2999 dropped the clock from the sibling tests the same way).
    #[test]
    fn parts_share_the_placement_budget() {
        let fan = |id: u32, path: &str| assembly(id, &vec![(path, 1); 300]);
        let root = root_model(&fan(10, "/3D/Objects/a.model"), r#"<item p:path="/3D/Objects/a.model" objectid="9"/><item objectid="10"/>"#);
        let a = model_part("millimeter", &format!("{}{}", fan(1, "/3D/Objects/b.model"), tet_object(9, "Tet", 1.0)));
        let b = model_part("millimeter", &fan(1, "/3D/Objects/c.model"));
        let c = model_part("millimeter", r#"<object id="1" type="model"/>"#);
        let package =
            package_parts(&[("3D/3dmodel.model", &root), ("3D/Objects/a.model", &a), ("3D/Objects/b.model", &b), ("3D/Objects/c.model", &c)]);
        let (objs, warnings) = read_3mf(&package).unwrap();
        assert_eq!(objs.len(), 1);
        assert!(warnings.len() == 1 && warnings[0].starts_with("build item 2") && warnings[0].contains("placements"), "{warnings:?}");
    }

    /// A loop through three parts with different object ids is found, and a chain of parts deeper
    /// than the cap stops there while one level less still comes in (T5).
    #[test]
    fn loops_and_deep_chains_across_parts() {
        let read = |parts: &[(String, String)]| read_3mf(&package_parts(&parts.iter().map(|(n, x)| (n.as_str(), x.as_str())).collect::<Vec<_>>()));
        let part = |name: &str, objects: String| (name.to_string(), model_part("millimeter", &objects));
        let looped = [
            ("3D/3dmodel.model".to_string(), root_model("", r#"<item p:path="/3D/Objects/a.model" objectid="1"/>"#)),
            part("3D/Objects/a.model", assembly(1, &[("/3D/Objects/b.model", 2)])),
            part("3D/Objects/b.model", assembly(2, &[("/3D/Objects/c.model", 3)])),
            part("3D/Objects/c.model", assembly(3, &[("/3D/Objects/a.model", 1)])),
        ];
        let err = read(&looped).map(|_| ()).unwrap_err().to_string();
        assert!(err.contains("components place each other in a loop"), "{err}");
        // Object k of part k places object k + 1 of part k + 1; the last one is a mesh.
        let chain = |n: u32| {
            let name = |k: u32| format!("3D/Objects/c{k}.model");
            let mut parts = vec![("3D/3dmodel.model".to_string(), root_model("", &format!(r#"<item p:path="/{}" objectid="1"/>"#, name(1))))];
            for k in 1..=n {
                let object = if k == n { tet_object(k, "End", 1.0) } else { assembly(k, &[(format!("/{}", name(k + 1)).as_str(), k + 1)]) };
                parts.push(part(&name(k), object));
            }
            read(&parts)
        };
        let deepest = MAX_COMPONENT_DEPTH as u32 + 1;
        let (objs, warnings) = chain(deepest).unwrap();
        assert!(objs.len() == 1 && warnings.is_empty(), "{warnings:?}");
        let err = chain(deepest + 1).map(|_| ()).unwrap_err().to_string();
        assert!(err.contains(&format!("components nested more than {MAX_COMPONENT_DEPTH} deep")), "{err}");
    }

    /// A part that can't be read fails only the placements that need it, and none when only
    /// objects nobody places name it. The build sections of other parts are ignored, even ones
    /// pointing at a thumbnail or missing their object id (T6).
    #[test]
    fn broken_parts_and_the_builds_of_other_parts() {
        let root = root_model(
            &assembly(20, &[("/3D/Objects/unused.model", 1)]),
            r#"<item p:path="/3D/Objects/object_1.model" objectid="1"/><item p:path="/3D/Objects/Broken.model" objectid="1"/>"#,
        );
        let objects = format!(
            r#"<?xml version="1.0"?><model unit="millimeter" {PRODUCTION}><resources>{}</resources><build><item p:path="/Metadata/plate_1.png" objectid="1"/><item/></build></model>"#,
            tet_object(1, "A", 1.0)
        );
        let package = package_parts(&[
            ("3D/3dmodel.model", &root),
            (OBJECTS_PART, &objects),
            ("3D/Objects/broken.model", "not xml"),
            ("3D/Objects/unused.model", "<model><resources><object id="),
            ("Metadata/plate_1.png", "\u{89}PNG"),
        ]);
        let (objs, warnings) = read_3mf(&package).unwrap();
        assert_eq!(objs.len(), 1);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(
            warnings[0].starts_with("build item 2") && warnings[0].contains("model part `/3D/Objects/Broken.model`: no <model> element"),
            "{warnings:?}"
        );
    }

    /// Part names are URIs: a `%XX` escape matches the character it stands for, either way round.
    #[test]
    fn escaped_part_names() {
        let root = root_model("", r#"<item p:path="/3D/Objects/my%20part.model" objectid="1"/><item p:path="/3D/Objects/café.model" objectid="1"/>"#);
        let tet = model_part("millimeter", &tet_object(1, "A", 1.0));
        let package = package_parts(&[("3D/3dmodel.model", &root), ("3D/Objects/my part.model", &tet), ("3D/Objects/caf%C3%A9.model", &tet)]);
        let (objs, warnings) = read_3mf(&package).unwrap();
        assert!(warnings.is_empty() && objs.len() == 2, "{warnings:?}");
    }

    #[test]
    fn package_is_well_formed() {
        let mut t = tetra("A <&> \"b\"");
        t.color = Some([1.0, 0.5, 0.0]);
        let bytes = write_3mf(&[t, tetra("B")]).unwrap();
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes.as_slice())).unwrap();
        for part in ["[Content_Types].xml", "_rels/.rels", "3D/3dmodel.model"] {
            let data = read_part(&mut zip, part).unwrap().unwrap();
            // Every part parses as XML to the end.
            let mut rd = Reader::from_reader(data.as_slice());
            let mut buf = Vec::new();
            let mut depth = 0i32;
            loop {
                match rd.read_event_into(&mut buf).unwrap() {
                    Event::Start(_) => depth += 1,
                    Event::End(_) => depth -= 1,
                    Event::Eof => break,
                    _ => {}
                }
                buf.clear();
            }
            assert_eq!(depth, 0, "{part}");
        }
        let model = String::from_utf8(read_part(&mut zip, "3D/3dmodel.model").unwrap().unwrap()).unwrap();
        assert!(model.contains("unit=\"millimeter\"") && model.contains(CORE_NS));
        assert!(model.contains("displaycolor=\"#FF8000\"") && model.contains("pid=\"1\" pindex=\"0\""));
        assert!(model.contains("name=\"A &lt;&amp;&gt; &quot;b&quot;\""));
        assert_eq!(model.matches("<item ").count(), 2);
        let (objs, w) = read_3mf(&bytes).unwrap();
        assert!(w.is_empty());
        assert_eq!(objs.len(), 2);
        assert_eq!(objs[0].name, "A <&> \"b\"");
        assert_eq!(objs[0].color, Some([1.0, 128.0 / 255.0, 0.0]));
        assert_eq!(objs[0].triangles, tetra("").triangles);
    }

    #[test]
    fn components_transforms_and_units() {
        let model = r#"<?xml version="1.0"?>
<model unit="centimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02"><resources>
<object id="1" type="model" name="Tet"><mesh><vertices><vertex x="0" y="0" z="0"/><vertex x="1" y="0" z="0"/><vertex x="0" y="1" z="0"/><vertex x="0" y="0" z="1"/></vertices>
<triangles><triangle v1="0" v2="2" v3="1"/><triangle v1="0" v2="1" v3="3"/><triangle v1="1" v2="2" v3="3"/><triangle v1="0" v2="3" v3="2"/></triangles></mesh></object>
<object id="2" type="model" name="Pair"><components><component objectid="1"/><component objectid="1" transform="1 0 0 0 1 0 0 0 1 5 0 0"/></components></object>
</resources><build><item objectid="2" transform="-1 0 0 0 1 0 0 0 1 0 0 2"/></build></model>"#;
        let (objs, _) = read_3mf(&package(model, None)).unwrap();
        assert_eq!(objs.len(), 1);
        let o = &objs[0];
        assert_eq!(o.name, "Pair");
        assert_eq!(o.triangles.len(), 8);
        // Mirrored by the item, in mm: x in [-60, 0], z in [20, 30]; winding flipped back.
        let xs: Vec<f64> = o.positions.iter().map(|p| p.x).collect();
        assert!(xs.iter().any(|x| (*x + 60.0).abs() < 1e-9) && xs.iter().all(|x| *x <= 1e-9));
        assert!(o.positions.iter().all(|p| p.z >= 20.0 - 1e-9 && p.z <= 30.0 + 1e-9));
        let v6: f64 = o.triangles.iter().map(|t| o.positions[t[0] as usize].dot(o.positions[t[1] as usize].cross(o.positions[t[2] as usize]))).sum();
        assert!((v6 / 6.0 - 2.0 * 1000.0 / 6.0).abs() < 1e-6, "{}", v6 / 6.0);
    }

    /// The slice extension's stacks hold 2D `vertex` elements, one set a layer: they are not the
    /// vertices of a mesh. A package with a stack beside a mesh gives the mesh and says the stack
    /// was left out; it was refused as `vertex outside an object`.
    #[test]
    fn a_slice_stack_is_left_out_and_said() {
        let stack = r#"<s:slicestack id="7" zbottom="0"><s:slice ztop="0.5"><s:vertices><s:vertex x="0" y="0"/><s:vertex x="1" y="0"/><s:vertex x="1" y="1"/></s:vertices><s:polygon startv="0"><s:segment v2="1"/><s:segment v2="2"/><s:segment v2="0"/></s:polygon></s:slice></s:slicestack>"#;
        let model = |extensions: &str, resources: &str| {
            format!(
                r#"<model unit="millimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02" xmlns:s="http://schemas.microsoft.com/3dmanufacturing/slice/2015/07"{extensions}><resources>{resources}</resources><build><item objectid="1"/></build></model>"#
            )
        };
        let note = "1 slice stack(s) of the 3MF slice extension are not read";
        for extensions in ["", r#" requiredextensions="s""#, r#" recommendedextensions="s""#] {
            let (objs, warnings) = read_3mf(&package(&model(extensions, &format!("{stack}{}", tet_object(1, "Tet", 1.0))), None)).unwrap();
            assert_eq!((objs.len(), objs[0].triangles.len()), (1, 4), "{extensions}");
            assert!((volume(&objs[0]) - 1.0 / 6.0).abs() < 1e-12, "{extensions}");
            assert_eq!(warnings.len(), 1, "{warnings:?}");
            assert!(warnings[0].starts_with(note), "{warnings:?}");
        }
        // A stack after the object, and one with nothing in it, count too.
        let (objs, warnings) =
            read_3mf(&package(&model("", &format!("{}{stack}<s:slicestack id=\"8\"/>", tet_object(1, "Tet", 1.0))), None)).unwrap();
        assert_eq!(objs.len(), 1);
        assert!(warnings[0].starts_with("2 slice stack(s) of the 3MF slice extension"), "{warnings:?}");
        // An object that is only a stack gives no mesh, and the error says what was left out.
        let error = read_3mf(&package(&model(r#" requiredextensions="s""#, &format!("{stack}<object id=\"1\" slicestackid=\"7\"/>")), None))
            .unwrap_err()
            .to_string();
        assert!(error.contains(note), "{error}");
        // A build item that names an object the package does not have keeps its own cause in the error.
        let error =
            read_3mf(&package(&model("", "<s:slicestack id=\"8\"/>").replace("objectid=\"1\"", "objectid=\"9\""), None)).unwrap_err().to_string();
        assert!(error.contains("missing object 9") && error.contains(note), "{error}");
        // A vertex that is no part of a stack is still one outside an object.
        let error = read_3mf(&package(&model("", r#"<vertex x="0" y="0" z="0"/>"#), None)).unwrap_err().to_string();
        assert!(error.contains("vertex outside an object"), "{error}");
    }

    #[test]
    fn left_out_texture_and_beamlattice_warnings_and_multi_note_errors() {
        let model = |resources: &str, item_id: u32| {
            format!(
                r#"<model unit="millimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02" xmlns:m="http://schemas.microsoft.com/3dmanufacturing/material/2015/02" xmlns:b="http://schemas.microsoft.com/3dmanufacturing/beamlattice/2017/02"><resources>{resources}</resources><build><item objectid="{item_id}"/></build></model>"#
            )
        };
        // Texture groups and beam lattices emit left-out warnings alongside a valid object.
        let extras = r#"<m:texture2dgroup id="10" texid="1"/><b:beamlattice radius="1" minlength="0.1"/>"#;
        let (objs, warnings) = read_3mf(&package(&model(&format!("{extras}{}", tet_object(1, "Tet", 1.0)), 1), None)).unwrap();
        assert_eq!(objs.len(), 1);
        assert!(warnings.iter().any(|w| w.contains("1 texture group(s)")), "{warnings:?}");
        assert!(warnings.iter().any(|w| w.contains("1 beam lattice(s)")), "{warnings:?}");

        // Multiple leading notes with a failing build item preserve the build-item cause and both notes.
        let err = read_3mf(&package(&model(extras, 9), None)).unwrap_err().to_string();
        assert!(err.contains("missing object 9") && err.contains("1 texture group(s)") && err.contains("1 beam lattice(s)"), "{err}");
    }

    #[test]
    fn hostile_packages_are_errors() {
        let head = r#"<model unit="millimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02"><resources>"#;
        let cases = [
            format!(
                "{head}<object id=\"1\"><components><component objectid=\"1\"/></components></object></resources><build><item objectid=\"1\"/></build></model>"
            ),
            format!(
                "{head}<object id=\"1\"><mesh><vertices><vertex x=\"0\" y=\"0\" z=\"0\"/></vertices><triangles><triangle v1=\"0\" v2=\"7\" v3=\"9\"/></triangles></mesh></object></resources><build><item objectid=\"1\"/></build></model>"
            ),
            format!("{head}<object id=\"1\"><mesh><vertices><vertex x=\"NaN\" y=\"0\" z=\"0\"/></vertices></mesh></object></resources></model>"),
            format!("{head}</resources><build><item objectid=\"9\"/></build></model>"),
            format!("{head}<object id=\"1\"><components><component objectid=\"1\" transform=\"1 2\"/></components></object></resources></model>"),
            r#"<model unit="parsec"/>"#.to_string(),
            "<model><resources><object".to_string(),
            format!("{}{}", "<a>".repeat(1000), "</a>".repeat(1000)),
            "not xml at all".to_string(),
        ];
        for c in &cases {
            assert!(read_3mf(&package(c, None)).is_err(), "{c}");
        }
        assert!(read_3mf(b"").is_err());
        assert!(read_3mf(b"PK\x03\x04garbage").is_err());
        assert!(
            read_3mf(&package("<model/>", Some("<Relationships><Relationship Type=\"x/3dmodel\" Target=\"/missing.model\"/></Relationships>")))
                .is_err()
        );
    }

    /// Every placement needs its own transformed copy of the vertices, so an object with many
    /// vertices and one triangle used to cost its whole vertex array per build item: 100k
    /// vertices times 10,000 items asked for about 140 GB and the process aborted on the
    /// allocation, which no panic guard can intercept.
    #[test]
    fn many_placements_of_a_big_object_stay_bounded() {
        let verts: String = (0..100_000).map(|i| format!("<vertex x=\"{}\" y=\"{}\" z=\"0\"/>", i % 100, i / 100)).collect();
        let model = format!(
            "{}<object id=\"1\" type=\"model\"><mesh><vertices>{verts}</vertices>\
             <triangles><triangle v1=\"0\" v2=\"1\" v3=\"2\"/></triangles></mesh></object></resources><build>{}</build></model>",
            r#"<model unit="millimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02"><resources>"#,
            "<item objectid=\"1\"/>".repeat(10_000)
        );
        let (objs, _) = read_3mf(&package(&model, None)).unwrap();
        assert_eq!(objs.len(), 10_000);
        // Only the three vertices the one triangle reaches are copied per placement.
        assert!(objs.iter().all(|o| o.positions.len() == 3 && o.triangles.len() == 1), "{:?}", objs.first().map(|o| o.positions.len()));
    }

    /// Objects that only place other objects count toward the budget too: six levels of 300
    /// components over an empty object (300^6 placements, and no triangles to count) stop at the
    /// budget instead of running for days.
    #[test]
    fn nested_fan_out_of_empty_objects_is_bounded() {
        let components = |child: u32| (0..300).map(|_| format!(r#"<component objectid="{child}"/>"#)).collect::<String>();
        let mut objects = r#"<object id="1" type="model"/>"#.to_string();
        for id in 2..=7 {
            objects += &format!(r#"<object id="{id}" type="model"><components>{}</components></object>"#, components(id - 1));
        }
        let model = format!(r#"<model unit="millimeter" {PRODUCTION}><resources>{objects}</resources><build><item objectid="7"/></build></model>"#);
        let err = read_3mf(&package(&model, None)).unwrap_err().to_string();
        assert!(err.contains("placements"), "{err}");
    }

    /// Triangles are budgeted across every placement, so fan-out cannot outrun the cap.
    #[test]
    fn placements_share_the_triangle_budget() {
        let verts: String = (0..30_000).map(|i| format!("<vertex x=\"{}\" y=\"0\" z=\"0\"/>", i % 100)).collect();
        let tris: String = (0..10_000).map(|i| format!("<triangle v1=\"{}\" v2=\"{}\" v3=\"{}\"/>", 3 * i, 3 * i + 1, 3 * i + 2)).collect();
        let model = format!(
            "{}<object id=\"1\" type=\"model\"><mesh><vertices>{verts}</vertices><triangles>{tris}</triangles></mesh></object>\
             </resources><build>{}</build></model>",
            r#"<model unit="millimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02"><resources>"#,
            "<item objectid=\"1\"/>".repeat(4_000)
        );
        let (objs, warnings) = read_3mf(&package(&model, None)).unwrap();
        assert!(objs.len() < 4_000, "the shared budget must stop the later items: {} built", objs.len());
        assert!(warnings.iter().any(|w| w.contains("too many triangles")), "{warnings:?}");
    }

    /// [`weld_tagged`] as it was before the open-side vertices were binned on a grid: every open
    /// side looks at every open-side vertex. The reference the grid's result must equal.
    fn weld_tagged_all_pairs(positions: &[Vec3], triangles: &[[u32; 3]], tags: &[u32], eps: f64) -> (Vec<Vec3>, Vec<[u32; 3]>, Vec<u32>) {
        // Merge on a grid of cell `eps` (a vertex joins one already in its own or a neighbour cell).
        let cell = |p: Vec3| [(p.x / eps).round() as i64, (p.y / eps).round() as i64, (p.z / eps).round() as i64];
        let mut grid: HashMap<[i64; 3], Vec<u32>> = HashMap::new();
        let mut verts: Vec<Vec3> = Vec::new();
        let mut remap = Vec::with_capacity(positions.len());
        for p in positions {
            let c = cell(*p);
            let mut found = None;
            'search: for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        for &i in grid.get(&[c[0].saturating_add(dx), c[1].saturating_add(dy), c[2].saturating_add(dz)]).into_iter().flatten() {
                            if verts.get(i as usize).is_some_and(|q| q.dist(*p) <= eps) {
                                found = Some(i);
                                break 'search;
                            }
                        }
                    }
                }
            }
            let i = match found {
                Some(i) => i,
                None => {
                    let i = u32::try_from(verts.len()).unwrap_or(u32::MAX);
                    verts.push(*p);
                    grid.entry(c).or_default().push(i);
                    i
                }
            };
            remap.push(i);
        }
        let (tris, tags): (Vec<[u32; 3]>, Vec<u32>) = triangles
            .iter()
            .enumerate()
            .filter_map(|(k, t)| {
                let (a, b, c) = (*remap.get(t[0] as usize)?, *remap.get(t[1] as usize)?, *remap.get(t[2] as usize)?);
                (a != b && b != c && c != a).then_some(([a, b, c], tags.get(k).copied().unwrap_or(0)))
            })
            .unzip();
        let (mut tris, mut tags) = super::cancel_folds(tris, tags);
        // T-junctions: split open sides at open-side vertices lying on them.
        for _ in 0..8 {
            let mut half: HashMap<(u32, u32), usize> = HashMap::new();
            for t in &tris {
                for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                    *half.entry((a, b)).or_default() += 1;
                }
            }
            let open: Vec<(u32, u32)> = half.keys().filter(|(a, b)| !half.contains_key(&(*b, *a))).copied().collect();
            if open.is_empty() || open.len() > 200_000 {
                break;
            }
            let mut cand: Vec<u32> = open.iter().flat_map(|(a, b)| [*a, *b]).collect();
            cand.sort_unstable();
            cand.dedup();
            // Vertices on each open side, ordered from its start.
            let mut splits: HashMap<(u32, u32), Vec<(f64, u32)>> = HashMap::new();
            for &(a, b) in &open {
                let (Some(pa), Some(pb)) = (verts.get(a as usize), verts.get(b as usize)) else { continue };
                let d = *pb - *pa;
                let l2 = d.dot(d);
                if !(l2 > 0.0) {
                    continue;
                }
                let mut on: Vec<(f64, u32)> = cand
                    .iter()
                    .filter(|v| **v != a && **v != b)
                    .filter_map(|v| {
                        let p = *verts.get(*v as usize)?;
                        let t = (p - *pa).dot(d) / l2;
                        (t > 1e-9 && t < 1.0 - 1e-9 && (*pa + d * t).dist(p) <= eps * 4.0).then_some((t, *v))
                    })
                    .collect();
                if !on.is_empty() {
                    on.sort_by(|x, y| x.0.total_cmp(&y.0));
                    splits.insert((a, b), on);
                }
            }
            if splits.is_empty() {
                break;
            }
            let mut next = Vec::with_capacity(tris.len() + splits.len() * 2);
            let mut next_tags = Vec::with_capacity(next.capacity());
            for (t, tag) in tris.iter().zip(&tags) {
                // Rotate so the split side (if any) is (t0, t1); split one side per pass.
                let rot = [[t[0], t[1], t[2]], [t[1], t[2], t[0]], [t[2], t[0], t[1]]];
                match rot.iter().find_map(|r| splits.get(&(r[0], r[1])).map(|s| (r, s))) {
                    Some((r, s)) => {
                        let mut prev = r[0];
                        for (_, v) in s {
                            if prev != *v && *v != r[2] && r[2] != prev {
                                next.push([prev, *v, r[2]]);
                                next_tags.push(*tag);
                            }
                            prev = *v;
                        }
                        if prev != r[1] && r[1] != r[2] && r[2] != prev {
                            next.push([prev, r[1], r[2]]);
                            next_tags.push(*tag);
                        }
                    }
                    None => {
                        next.push(*t);
                        next_tags.push(*tag);
                    }
                }
            }
            tris = next;
            tags = next_tags;
        }
        // The folds are dropped after the search, the same way in both.
        let (tris, tags) = super::cancel_folds(tris, tags);
        (verts, tris, tags)
    }

    /// The weld of `positions` must be the all-pairs weld's, bit for bit: the same vertices, the
    /// same triangles in the same order and the same tags.
    fn assert_welds_as_all_pairs(positions: &[Vec3], triangles: &[[u32; 3]], eps: f64) -> usize {
        let tags: Vec<u32> = (0..triangles.len() as u32).map(|t| t * 7 + 1).collect();
        let (v, t, g) = weld_tagged(positions, triangles, &tags, eps);
        let (rv, rt, rg) = weld_tagged_all_pairs(positions, triangles, &tags, eps);
        let bits = |v: &[Vec3]| v.iter().map(|p| [p.x, p.y, p.z].map(f64::to_bits)).collect::<Vec<_>>();
        assert_eq!(bits(&v), bits(&rv), "vertices");
        assert_eq!(t, rt, "triangles");
        assert_eq!(g, rg, "tags");
        t.len()
    }

    /// The grid search of the T-junctions splits as the all-pairs search did, in the same order:
    /// on a cube whose six faces are meshed apart at six resolutions (every edge of the cube a
    /// row of T-junctions, split over several passes), with every vertex moved by a fraction of
    /// the weld distance and a few broken triangles (NaN, infinite, degenerate); and on the
    /// tessellation of a plate with nine holes cut through it.
    #[test]
    fn weld_grid_splits_as_the_all_pairs_search() {
        let eps = 1e-5;
        let (mut positions, mut triangles) = (Vec::new(), Vec::new());
        let (x, y, z) = (Vec3::new(10.0, 0.0, 0.0), Vec3::new(0.0, 10.0, 0.0), Vec3::new(0.0, 0.0, 10.0));
        let faces = [(Vec3::ZERO, y, x, 7), (z, x, y, 11), (Vec3::ZERO, x, z, 13), (y, z, x, 17), (Vec3::ZERO, z, y, 19), (x, y, z, 23)];
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut jitter = || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 11) as f64 / (1u64 << 53) as f64 - 0.5) * 0.4 * eps
        };
        for (o, u, v, n) in faces {
            let base = positions.len() as u32;
            for j in 0..=n {
                for i in 0..=n {
                    let p = o + u * (i as f64 / n as f64) + v * (j as f64 / n as f64);
                    positions.push(p + Vec3::new(jitter(), jitter(), jitter()));
                }
            }
            let at = |i: u32, j: u32| base + j * (n + 1) + i;
            for j in 0..n {
                for i in 0..n {
                    triangles.push([at(i, j), at(i + 1, j), at(i + 1, j + 1)]);
                    triangles.push([at(i, j), at(i + 1, j + 1), at(i, j + 1)]);
                }
            }
        }
        let k = positions.len() as u32;
        positions.extend([Vec3::new(f64::NAN, 0.0, 0.0), Vec3::new(f64::INFINITY, 1.0, 0.0), Vec3::new(5.0, 5.0, 20.0)]);
        triangles.extend([[k, 0, 1], [k + 1, 0, 1], [k + 2, k + 2, 0], [k + 2, 0, 1]]);
        let merged = triangles.len();
        assert!(assert_welds_as_all_pairs(&positions, &triangles, eps) > merged, "the cube's edges must be split");

        let plate = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(60.0, 60.0, 8.0)).unwrap();
        let mut body = plate;
        for i in 0..3 {
            for j in 0..3 {
                let at = Vec3::new(10.0 + 20.0 * i as f64, 10.0 + 20.0 * j as f64, -1.0);
                let hole = solidcraft_kernel::cylinder(at, Vec3::new(0.0, 0.0, 1.0), 3.0 + i as f64, 10.0).unwrap();
                body = solidcraft_kernel::boolean(&body, &hole, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
            }
        }
        let m = body.mesh(&solidcraft_kernel::MeshTolerance::chord(body.size() * 1e-5)).unwrap();
        assert_welds_as_all_pairs(&m.positions, &m.triangles, (body.size() * 1e-6).max(1e-7));
    }

    /// A face's sliver triangles thinner than the weld distance collapse onto their neighbours
    /// when welded, leaving a fold: two triangles on the same three vertices, running opposite
    /// ways (a phone case's corner faces imported from STEP did, at fine quality: 92 folds, 170
    /// sides used four times). The weld drops each fold, so a closed body stays closed and
    /// manifold; a copy running the same way is kept.
    #[test]
    fn weld_drops_folds_left_by_collapsed_slivers() {
        let manifold = |t: &[[u32; 3]]| {
            let mut uses: HashMap<(u32, u32), u32> = HashMap::new();
            for t in t {
                for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                    *uses.entry((a, b)).or_default() += 1;
                }
            }
            uses.iter().all(|(&(a, b), &n)| n == 1 && uses.get(&(b, a)) == Some(&1))
        };
        // A tetrahedron, closed and manifold.
        let mut positions = vec![Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)];
        let tetra = [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]];
        // On its face (1, 2, 3), a sliver strip: two triangles on points a hair off the face's
        // corners, which weld onto them as the same triangle, one each way.
        let hair = Vec3::new(1e-9, -1e-9, 1e-9);
        positions.extend([Vec3::new(1.0, 0.0, 0.0) + hair, Vec3::new(0.0, 1.0, 0.0) + hair, Vec3::new(0.0, 0.0, 1.0) + hair]);
        let mut triangles = tetra.to_vec();
        triangles.extend([[4, 5, 6], [4, 6, 5]]);
        let (v, t) = weld(&positions, &triangles, 1e-7);
        assert_eq!(v.len(), 4);
        assert_eq!(t, tetra.to_vec(), "the fold is gone, the tetrahedron kept as it was");
        assert!(manifold(&t));

        // A copy running the same way is not a fold: it stays.
        let mut same = tetra.to_vec();
        same.push([1, 2, 3]);
        let (_, t) = weld(&positions[..4], &same, 1e-7);
        assert_eq!(t.len(), 5);

        // The tags follow the triangles that stay.
        let tags: Vec<u32> = (10..16).collect();
        let (_, t, g) = weld_tagged(&positions, &triangles, &tags, 1e-7);
        assert_eq!((t.len(), g), (4, vec![10, 11, 12, 13]));

        // A fold along a side with a T-junction: the face (1, 2, 3) is meshed as two triangles
        // through v, the middle of side 1-2, so the face (0, 2, 1) must be split at v. A fold on
        // (1, 2, 0) makes side 2-1 look matched; dropped only at the end, it would leave that side
        // unsplit and the mesh open. Dropped first, the side is split and the mesh closes.
        let mut positions = vec![Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.5, 0.5, 0.0)];
        positions.extend([Vec3::new(1.0, 0.0, 0.0) + hair, Vec3::new(0.0, 1.0, 0.0) + hair, hair]);
        let triangles = [[0, 2, 1], [0, 1, 3], [1, 4, 3], [4, 2, 3], [2, 0, 3], [5, 6, 7], [5, 7, 6]];
        let (v, t) = weld(&positions, &triangles, 1e-7);
        assert_eq!(v.len(), 5);
        assert!(manifold(&t), "{t:?}");
    }

    /// A fold that a split makes is dropped before the next T-junction search: the piece (0, 3, 2)
    /// of triangle (0, 1, 2), split at 3 on its side 0-1, runs the other way round from a sliver
    /// (0, 2, 3). While both stand, side 0-2 looks matched, so surface triangle (2, 0, 7) is not
    /// split at 4, which lies on that side and ends two triangles of the face beyond. Dropped only
    /// at the end, the fold would leave that T-junction open.
    #[test]
    fn weld_drops_a_fold_made_by_a_split_before_the_next_search() {
        let positions = [
            Vec3::ZERO,
            Vec3::new(2.0, 0.0, 0.0),
            Vec3::new(0.5, 1.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.25, 0.5, 0.0),
            Vec3::new(-1.0, 1.0, 0.0),
            Vec3::new(1.0, -1.0, 0.0),
            Vec3::new(-1.0, 0.5, 0.0),
        ];
        let triangles = [[0, 1, 2], [0, 2, 3], [0, 4, 5], [4, 2, 5], [1, 3, 6], [3, 0, 6], [2, 0, 7]];
        let (v, t) = weld(&positions, &triangles, 1e-7);
        // No side used one way only has an end of such a side lying inside it.
        let mut half: HashMap<(u32, u32), u32> = HashMap::new();
        for t in &t {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                *half.entry((a, b)).or_default() += 1;
            }
        }
        let open: Vec<(u32, u32)> = half.keys().filter(|(a, b)| !half.contains_key(&(*b, *a))).copied().collect();
        for &(a, b) in &open {
            let (pa, pb) = (v[a as usize], v[b as usize]);
            for &(c, _) in &open {
                let p = v[c as usize];
                let d = pb - pa;
                let s = (p - pa).dot(d) / d.dot(d);
                assert!(!(s > 1e-9 && s < 1.0 - 1e-9 && (pa + d * s).dist(p) < 1e-9), "vertex {c} lies inside open side {a}-{b}: {t:?}");
            }
        }
    }

    /// A mesh written on several threads has the lines it has on one, in the same order, also where
    /// the last piece is short.
    #[test]
    fn lines_written_on_several_threads_are_the_same() {
        for n in [0, 1, 2 * LINES, 2 * LINES + 1, 5 * LINES, 5 * LINES + 7] {
            let items: Vec<u32> = (0..n as u32).collect();
            let line = |x: &mut String, i: &u32| {
                let _ = writeln!(x, "<{i} {}/>", *i as f32 / 7.0);
            };
            let (mut expected, mut found) = (String::from("before\n"), String::from("before\n"));
            items.iter().for_each(|i| line(&mut expected, i));
            write_lines(&mut found, &items, line);
            assert!(found == expected, "{n} items");
        }
    }

    /// A model large enough to be deflated in pieces is one plain Deflate entry that unpacks to the
    /// model's XML, the same file each time, and reads back with its bodies, colours and face tags;
    /// a small one is packed by the ZIP writer as before.
    #[test]
    fn a_large_model_is_packed_in_pieces_and_reads_back() {
        let sheet = |name: &str, side: u32, color: Option<[f32; 3]>| {
            let positions =
                (0..side * side).map(|i| Vec3::new(f64::from(i % side) * 0.37, f64::from(i / side) * 0.41, f64::from(i % 7) * 0.013)).collect();
            let at = |i: u32, j: u32| j * side + i;
            let triangles: Vec<[u32; 3]> = (0..side - 1)
                .flat_map(|j| {
                    (0..side - 1).flat_map(move |i| [[at(i, j), at(i + 1, j), at(i + 1, j + 1)], [at(i, j), at(i + 1, j + 1), at(i, j + 1)]])
                })
                .collect();
            MeshObject { name: name.into(), positions, triangles, color, ..Default::default() }
        };
        let mut painted = sheet("Painted", 160, Some([1.0, 0.0, 0.0]));
        painted.looks = vec![([0.0, 1.0, 0.0], 0.0)];
        painted.tri_looks = (0..painted.triangles.len() as u32).map(|k| k / 100 % 2).collect();
        let mut tagged = sheet("Tagged", 150, None);
        tagged.tri_faces = (0..tagged.triangles.len() as u32).map(|k| k / 500).collect();
        tagged.faces = tagged.triangles.len() as u32 / 500 + 1;
        let large = vec![painted, sheet("Plain", 200, None), tagged, sheet("Small", 3, Some([0.0, 0.0, 1.0]))];
        let small = vec![sheet("Small", 3, None)];
        let parts = [("Both".to_string(), vec![1, 3])];
        for (objects, parts, parts_as) in [
            (&large, &parts[..0], PartsAs::Components),
            (&large, &parts, PartsAs::Components),
            (&large, &parts, PartsAs::OneMesh),
            (&small, &parts[..0], PartsAs::Components),
        ] {
            let xml = model_xml_parts_as(objects, parts, &[], parts_as);
            assert_eq!(deflate::in_pieces(xml.len()), objects.len() > 1, "{} bytes of XML", xml.len());
            // (the reader takes no face tags, so they are looked for here)
            assert_eq!(xml.matches(" ft:face=\"").count(), objects.iter().map(|o| o.tri_faces.len()).sum::<usize>());
            let file = write_3mf_parts_as(objects, parts, &[], None, parts_as).unwrap();
            assert!(file == write_3mf_parts_as(objects, parts, &[], None, parts_as).unwrap(), "the same file each time");
            let mut package = zip::ZipArchive::new(Cursor::new(file.as_slice())).unwrap();
            let names: Vec<String> = package.file_names().map(|n| n.unwrap().into_owned()).collect();
            assert_eq!(names, ["[Content_Types].xml", "_rels/.rels", "3D/3dmodel.model"]);
            let mut entry = package.by_name("3D/3dmodel.model").unwrap();
            assert_eq!((entry.compression(), entry.size()), (zip::CompressionMethod::Deflated, xml.len() as u64));
            let mut unpacked = String::new();
            entry.read_to_string(&mut unpacked).unwrap();
            assert!(unpacked == xml, "the entry unpacks to the model's XML");
            drop(entry);
            if deflate::in_pieces(xml.len()) {
                let model = package.index_for_name("3D/3dmodel.model").unwrap();
                let mut packed = Vec::new();
                package.by_index_raw(model).unwrap().read_to_end(&mut packed).unwrap();
                let pieces = deflate::deflated(xml.as_bytes(), MODEL_LEVEL).unwrap();
                assert!(pieces.len() > 1 && packed == pieces.concat(), "packed in {} pieces", pieces.len());
            }
            let (read, warnings) = read_3mf(&file).unwrap();
            // A mesh body has one colour, so the painted one's second is left out, and said so.
            assert!(warnings.len() == usize::from(objects.len() > 1) && warnings.iter().all(|w| w.contains("more than one colour")), "{warnings:?}");
            let triangles = |objects: &[MeshObject]| objects.iter().map(|o| o.triangles.len()).sum::<usize>();
            assert_eq!(triangles(&read), triangles(objects));
            if parts.is_empty() {
                for (o, r) in objects.iter().zip(&read) {
                    assert_eq!((&r.name, r.color), (&o.name, o.color));
                }
            }
        }
    }

    /// A body far from the origin (a pattern spacing of "1e12 mm" gets there) welds without
    /// overflowing the grid's cell indices.
    #[test]
    fn weld_survives_extreme_coordinates() {
        let o = Vec3::new(1e12, 0.0, 0.0);
        let positions = [o, o + Vec3::new(0.1, 0.0, 0.0), o + Vec3::new(0.0, 0.1, 0.0), o + Vec3::new(0.0, 0.0, 0.1)];
        let triangles = [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]];
        let (v, t) = weld(&positions, &triangles, 1e-7);
        assert_eq!((v.len(), t.len()), (4, 4));
    }

    /// Fast-path `<vertex>` and `<triangle>` parsing matches `attrs`-based parsing bit for bit:
    /// plain numbers, XML character references, whitespace/tabs/newlines, duplicate attributes
    /// (first-wins for identical qualified names, last-wins for distinct qualified names with the
    /// same local name), wide tags (>8 attributes), invalid entities (`&amp;` fallback), invalid
    /// UTF-8, and missing/malformed attribute errors.
    #[test]
    fn parse_model_fast_path_matches_attrs_semantics() {
        let model = concat!(
            r#"<?xml version="1.0" encoding="UTF-8"?>"#,
            r#"<model unit="centimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02" xmlns:a="urn:a" xmlns:b="urn:b">"#,
            r#"<resources><object id="1" type="model" name="EdgeCases"><mesh><vertices>"#,
            // v0: plain negative and scientific notation
            r#"<vertex x="-1.25e-1" y="0.5" z="2.0"/>"#,
            // v1: XML numeric character references (&#49; = '1', &#46; = '.', &#53; = '5', &#x32; = '2')
            r#"<vertex x="&#49;&#46;&#53;" y="&#x32;" z="&#x20;0&#x09;"/>"#,
            // v2: tabs, CR, LF, and spaces around attribute values
            "<vertex x=\" \t\r\n 3.25 \n\t \" y=\"\r\n-4.5\t\" z=\" 0.75 \"/>",
            // v3: duplicate attributes — identical QName keeps first; distinct QNames keep last
            r#"<vertex x="6.5" x="999" a:y="10" b:y="7.25" a0="0" a1="1" a2="2" a3="3" a4="4" a5="5" a6="6" z="8.0"/>"#,
            r#"</vertices><triangles>"#,
            // t0: plain with extra attributes
            r#"<triangle v1="0" v2="1" v3="2" pid="1" p1="0"/>"#,
            // t1: entity + whitespace + duplicate QNames (identical first-wins, distinct last-wins)
            "<triangle v1=\"&#48;\" v1=\"9\" a:v2=\"9\" b:v2=\"\t1\r\n\" v3=\" \n3\t \"/>",
            r#"</triangles></mesh></object></resources>"#,
            r#"<build><item objectid="1"/></build></model>"#,
        );
        let (objs, warnings) = read_3mf(&package(model, None)).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(objs.len(), 1);
        let o = &objs[0];
        assert_eq!(o.name, "EdgeCases");
        // Centimetre model -> every coordinate multiplied by 10.0, checked bit-for-bit.
        let expected_positions = [
            Vec3::new(-1.25e-1, 0.5, 2.0) * 10.0,
            Vec3::new(1.5, 2.0, 0.0) * 10.0,
            Vec3::new(3.25, -4.5, 0.75) * 10.0,
            Vec3::new(6.5, 7.25, 8.0) * 10.0,
        ];
        let to_bits = |ps: &[Vec3]| ps.iter().map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]).collect::<Vec<_>>();
        assert_eq!(to_bits(&o.positions), to_bits(&expected_positions));
        assert_eq!(o.triangles, vec![[0, 1, 2], [0, 1, 3]]);

        // Cross-check the fast-path helpers directly against the original `attrs(&e)` logic.
        let sample_tags = [
            r#"<vertex x="1.5" y="-2.25" z="0"/>"#,
            r#"<vertex x="&#49;" y="1&amp;2" z="0"/>"#,
            r#"<vertex x=12 x="5" y="0" z="0"/>"#,
            r#"<vertex a:x="1" b:x="bad" y="0" z="0"/>"#,
            r#"<vertex a:x="1" b:x="2" y="0" z="0"/>"#,
            r#"<vertex a0="0" a1="1" a2="2" a3="3" a4="4" a5="5" a6="6" a7="7" x="3" y="4" z="5"/>"#,
        ];
        for tag in sample_tags {
            let mut rd = Reader::from_str(tag);
            let Event::Empty(e) = rd.read_event().unwrap() else { panic!("expected empty vertex") };
            let a = attrs(&e);
            let num = |k: &str| a.get(k).and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite());
            let ref_res = match (num("x"), num("y"), num("z")) {
                (Some(x), Some(y), Some(z)) => Some((x.to_bits(), y.to_bits(), z.to_bits())),
                _ => None,
            };
            let fast_res = parse_vertex_attrs(&e).map(|(x, y, z)| (x.to_bits(), y.to_bits(), z.to_bits()));
            assert_eq!(fast_res, ref_res, "vertex tag mismatch: {tag}");
        }

        // Missing, malformed, entity-fallback, duplicate-invalid, and invalid UTF-8 errors.
        let wrap = |inner: &str| format!(r#"<model unit="millimeter"><resources><object id="1"><mesh>{inner}</mesh></object></resources></model>"#);
        let error_cases = [
            (wrap(r#"<vertices><vertex x="1" y="2"/></vertices>"#), "vertex without x, y, z"),
            (wrap(r#"<vertices><vertex x="1&amp;2" y="0" z="0"/></vertices>"#), "vertex without x, y, z"),
            (wrap(r#"<vertices><vertex x="1&unknown;" y="0" z="0"/></vertices>"#), "vertex without x, y, z"),
            (wrap("<vertices><vertex x=\"1\t2\" y=\"0\" z=\"0\"/></vertices>"), "vertex without x, y, z"),
            (wrap(r#"<vertices><vertex x="NaN" y="0" z="0"/></vertices>"#), "vertex without x, y, z"),
            (wrap(r#"<vertices><vertex x="inf" y="0" z="0"/></vertices>"#), "vertex without x, y, z"),
            (wrap(r#"<vertices><vertex x=12 x="5" y="0" z="0"/></vertices>"#), "vertex without x, y, z"),
            (wrap(r#"<vertices><vertex a:x="1" b:x="bad" y="0" z="0"/></vertices>"#), "vertex without x, y, z"),
            (wrap(r#"<triangles><triangle v1="0" v2="1"/></triangles>"#), "triangle without v1, v2, v3"),
            (wrap(r#"<triangles><triangle v1="0&amp;1" v2="1" v3="2"/></triangles>"#), "triangle without v1, v2, v3"),
            (wrap(r#"<triangles><triangle v1="-1" v2="1" v3="2"/></triangles>"#), "triangle without v1, v2, v3"),
            (wrap(r#"<triangles><triangle v1=0 v1="0" v2="1" v3="2"/></triangles>"#), "triangle without v1, v2, v3"),
            (wrap(r#"<triangles><triangle a:v1="0" b:v1="bad" v2="1" v3="2"/></triangles>"#), "triangle without v1, v2, v3"),
            (r#"<model><resources><vertex x="0" y="0" z="0"/></resources></model>"#.to_string(), "vertex outside an object"),
            (r#"<model><resources><triangle v1="0" v2="1" v3="2"/></resources></model>"#.to_string(), "triangle outside an object"),
        ];
        for (xml, expected) in &error_cases {
            let err = read_3mf(&package(xml, None)).unwrap_err().to_string();
            assert!(err.contains(expected), "expected `{expected}`, got `{err}` for `{xml}`");
        }

        // Invalid UTF-8 byte inside attribute value must fail identically to `attrs`.
        let bad_utf8: &[u8] =
            b"<model unit=\"millimeter\"><resources><object id=\"1\"><mesh><vertices><vertex x=\"1\xff\" y=\"0\" z=\"0\"/></vertices></mesh></object></resources></model>";
        let mut records = 0;
        let err = parse_model(bad_utf8, true, &mut records).err().unwrap().to_string();
        assert!(err.contains("vertex without x, y, z"), "{err}");
    }

    #[test]
    #[ignore = "benchmark: run explicitly with -- --ignored --nocapture"]
    fn bench_threemf_parse_large_mesh() {
        use std::hint::black_box;
        use std::time::Instant;

        const NX: usize = 250;
        const NY: usize = 400;
        const VERTEX_COUNT: usize = NX * NY; // 100_000 vertices
        const TRIANGLE_COUNT: usize = NX * NY * 2; // 200_000 triangles
        const ITERS: usize = 5;

        let mut xml = String::with_capacity(VERTEX_COUNT * 48 + TRIANGLE_COUNT * 44 + 512);
        xml.push_str(
            r#"<?xml version="1.0" encoding="UTF-8"?><model unit="millimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02"><resources><object id="1" type="model" name="BenchMesh"><mesh><vertices>"#,
        );
        for i in 0..NX {
            let x = i as f64 * 0.375 - 12.125;
            for j in 0..NY {
                let y = j as f64 * 0.25 + 1.5;
                let z = ((i * 7 + j * 13) % 97) as f64 * 0.125 - 6.0;
                let _ = write!(&mut xml, r#"<vertex x="{x:.6}" y="{y:.6}" z="{z:.6}"/>"#);
            }
        }
        xml.push_str("</vertices><triangles>");
        for i in 0..NX {
            let ni = (i + 1) % NX;
            for j in 0..NY {
                let nj = (j + 1) % NY;
                let v00 = i * NY + j;
                let v10 = ni * NY + j;
                let v11 = ni * NY + nj;
                let v01 = i * NY + nj;
                let _ = write!(&mut xml, r#"<triangle v1="{v00}" v2="{v10}" v3="{v11}"/><triangle v1="{v00}" v2="{v11}" v3="{v01}"/>"#);
            }
        }
        xml.push_str(r#"</triangles></mesh></object></resources><build><item objectid="1"/></build></model>"#);

        let zip_bytes = package(&xml, None);

        let mut parse_checksum = 0u64;
        let t_parse = Instant::now();
        for _ in 0..ITERS {
            let mut records = 0;
            let model = parse_model(black_box(xml.as_bytes()), true, &mut records).unwrap();
            let obj = model.objects.get(&1).unwrap();
            assert_eq!(obj.positions.len(), VERTEX_COUNT);
            assert_eq!(obj.triangles.len(), TRIANGLE_COUNT);
            let mut c = (obj.positions.len() as u64) ^ ((obj.triangles.len() as u64) << 32);
            for p in &obj.positions {
                c = c.wrapping_add(p.x.to_bits() ^ p.y.to_bits().rotate_left(17) ^ p.z.to_bits().rotate_left(37));
            }
            for t in &obj.triangles {
                c = c.wrapping_add((t[0] as u64) ^ ((t[1] as u64) << 21) ^ ((t[2] as u64) << 42));
            }
            parse_checksum = black_box(c);
        }
        let parse_ms = t_parse.elapsed().as_secs_f64() * 1000.0;

        let mut read_checksum = 0u64;
        let t_read = Instant::now();
        for _ in 0..ITERS {
            let (objs, warnings) = read_3mf(black_box(&zip_bytes)).unwrap();
            assert!(warnings.is_empty());
            assert_eq!(objs.len(), 1);
            let obj = &objs[0];
            assert_eq!(obj.positions.len(), VERTEX_COUNT);
            assert_eq!(obj.triangles.len(), TRIANGLE_COUNT);
            let mut c = (obj.positions.len() as u64) ^ ((obj.triangles.len() as u64) << 32);
            for p in &obj.positions {
                c = c.wrapping_add(p.x.to_bits() ^ p.y.to_bits().rotate_left(17) ^ p.z.to_bits().rotate_left(37));
            }
            for t in &obj.triangles {
                c = c.wrapping_add((t[0] as u64) ^ ((t[1] as u64) << 21) ^ ((t[2] as u64) << 42));
            }
            read_checksum = black_box(c);
        }
        let read_ms = t_read.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(parse_checksum, read_checksum);

        println!(
            "bench_threemf_parse_large_mesh: vertices={VERTEX_COUNT} triangles={TRIANGLE_COUNT} iters={ITERS} \
             parse_model_total_ms={parse_ms:.3} parse_model_per_iter_ms={:.3} \
             read_3mf_total_ms={read_ms:.3} read_3mf_per_iter_ms={:.3} checksum={read_checksum:#018x}",
            parse_ms / ITERS as f64,
            read_ms / ITERS as f64,
        );
    }

    /// #20804: `weld_tagged_lines` at `0.0` merges bit-equal coordinates (including `-0.0` /
    /// `+0.0`) without collapsing arbitrarily close distinct vertices, drops degenerate triangles,
    /// cancels opposite-winding folds, and remaps tracked polylines cleanly.
    #[test]
    fn weld_at_zero_distance_merges_exact_bits_and_cancels_folds() {
        let positions = vec![
            Vec3::new(0.0, 0.0, 0.0),   // 0
            Vec3::new(-0.0, 0.0, -0.0), // 1 -> bit-equal to 0 after + 0.0
            Vec3::new(1e-12, 0.0, 0.0), // 2 -> distinct at eps = 0.0
            Vec3::new(1.0, 0.0, 0.0),   // 3
            Vec3::new(0.0, 1.0, 0.0),   // 4
            Vec3::new(1.0, 0.0, 0.0),   // 5 -> bit-equal to 3
            Vec3::new(0.0, 0.0, 1.0),   // 6
        ];
        let triangles = vec![
            [0, 1, 4], // becomes degenerate after 0 == 1
            [0, 3, 4], // kept (tag 10)
            [2, 5, 6], // kept with distinct vertex 2 (tag 20)
            [1, 6, 4], // opposite-winding pair (tag 30)
            [0, 4, 6], // cancels [1, 6, 4] (tag 40)
        ];
        let tags = vec![1, 10, 20, 30, 40];
        let lines = vec![vec![Vec3::new(-0.0, 0.0, -0.0), Vec3::new(0.0, 0.0, 0.0), Vec3::new(1e-12, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0)]];
        let (verts, tris, out_tags, paths) = weld_tagged_lines(&positions, &triangles, &tags, 0.0, &lines);
        assert_eq!(verts.len(), 5);
        assert_eq!(tris.len(), 2);
        assert_eq!(out_tags, vec![10, 20]);
        assert_eq!(paths.len(), 1);
        assert_eq!(paths[0].len(), 3, "duplicate -0.0/+0.0 point in path should dedup: {:?}", paths[0]);
        assert_ne!(verts[paths[0][0] as usize], verts[paths[0][1] as usize]);
        assert_eq!(verts[tris[1][0] as usize], Vec3::new(1e-12, 0.0, 0.0));
    }

    /// #20804: T-junction splitting along side `(r[0], r[1])` must skip emitting degenerate pieces
    /// when an open-side vertex on the split matches `r[2]` (the triangle's opposite corner),
    /// while still splitting non-degenerate open sides normally.
    #[test]
    fn weld_t_junction_split_skips_degenerate_pieces_at_third_vertex() {
        let positions = vec![
            Vec3::new(0.0, 0.0, 0.0),  // 0
            Vec3::new(2.0, 0.0, 0.0),  // 1
            Vec3::new(1.0, 0.02, 0.0), // 2 (sliver vertex within 4*eps of side 0-1)
            Vec3::new(0.0, 1.0, 0.0),  // 3
            Vec3::new(2.0, 1.0, 0.0),  // 4
            Vec3::new(1.0, 3.0, 0.0),  // 5
            Vec3::new(1.0, 1.02, 0.0), // 6 (valid split vertex within 4*eps of side 3-4)
            Vec3::new(1.0, 5.0, 0.0),  // 7
            Vec3::new(3.0, 5.0, 0.0),  // 8
        ];
        let triangles = vec![[0, 1, 2], [3, 4, 5], [6, 7, 8]];
        let tags = vec![7, 8, 9];
        let (_, tris, out_tags, _) = weld_tagged_lines(&positions, &triangles, &tags, 0.01, &[]);
        assert!(tris.iter().all(|t| t[0] != t[1] && t[1] != t[2] && t[2] != t[0]), "degenerate split emitted: {tris:?}");
        assert_eq!(tris.len(), out_tags.len());
        assert_eq!(out_tags.iter().filter(|&&t| t == 7).count(), 1, "sliver triangle 7 must be preserved intact: {out_tags:?}");
        assert_eq!(out_tags.iter().filter(|&&t| t == 8).count(), 2, "side 3-4 splits cleanly into 2 triangles: {out_tags:?}");
        assert!(out_tags.contains(&9));

        // Translated mesh near (1e8, 1e8, 1e8) at small retry tolerance must keep distinct vertices
        // separate instead of saturating the weld grid.
        let far = Vec3::new(1e8, 1e8, 1e8);
        let far_pos = vec![
            far + Vec3::new(0.0, 0.0, 0.0),
            far + Vec3::new(1.0, 0.0, 0.0),
            far + Vec3::new(0.0, 1.0, 0.0),
            far + Vec3::new(2.0, 0.0, 0.0),
            far + Vec3::new(2.0, 0.0, 1e-5),
            far + Vec3::new(3.0, 0.0, 0.0),
            far + Vec3::new(2.0, 1.0, 0.0),
        ];
        let (far_verts, far_tris, _, _) = weld_tagged_lines(&far_pos, &[[0, 1, 2], [4, 5, 6]], &[1, 2], 1e-11, &[]);
        assert_eq!(far_verts.len(), 7, "distant distinct vertices must not merge at eps=1e-11");
        assert_eq!(far_tris.len(), 2);
    }

    /// A slicer project holding `model` as its model and plain print settings.
    fn project_with_model(model: &str) -> Vec<u8> {
        let parts: [(&str, &[u8]); 2] =
            [("3D/3dmodel.model", model.as_bytes()), ("Metadata/project_settings.config", br#"{"layer_height": "0.12"}"#)];
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in parts {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    /// #36103 review: a project whose model writes the slicer's name as CDATA is read as that
    /// slicer's. The reader hands CDATA over as its own piece, which was not read, so the project
    /// was refused as naming no slicer.
    #[test]
    fn a_slicer_project_whose_name_is_cdata_names_its_slicer() {
        let model = r#"<?xml version="1.0" encoding="UTF-8"?>
<model unit="millimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02">
 <metadata name="Application"><![CDATA[BambuStudio-02.00.02.57]]></metadata>
 <metadata name="BambuStudio:3mfVersion">1</metadata>
 <resources/>
</model>
"#;
        let project = SlicerProject::read(&project_with_model(model)).unwrap();
        assert_eq!(project.application, "BambuStudio-02.00.02.57");
        assert_eq!(project.version.as_deref(), Some("1"));
    }

    /// #36103 review: a character reference inside the slicer's name or the 3MF version is read
    /// as its character, and the text after it is kept. The reader hands the text before a
    /// reference, the reference and the text after it over as three pieces, and only the first
    /// was kept ("Orca").
    #[test]
    fn a_slicer_project_with_references_in_its_metadata_names_its_slicer_whole() {
        let model = r#"<?xml version="1.0" encoding="UTF-8"?>
<model unit="millimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02">
 <metadata name="Application">Orca&#83;licer 2.3.1</metadata>
 <metadata name="BambuStudio:3mfVersion">&#49;</metadata>
 <resources/>
</model>
"#;
        let project = SlicerProject::read(&project_with_model(model)).unwrap();
        assert_eq!(project.application, "OrcaSlicer 2.3.1");
        assert_eq!(project.version.as_deref(), Some("1"));
    }

    /// A Bambu Studio project to write into (#34951), with `printable_area` (JSON) in its print
    /// settings when given. Besides the settings it holds what must not reach a file written into
    /// it: a model of its own (an object "OldLid", the designer's account), a sliced plate in its
    /// slice info, its object list, a plate thumbnail and per-object layer heights.
    fn slicer_project(printable_area: Option<&str>) -> Vec<u8> {
        let settings = match printable_area {
            Some(area) => format!(r#"{{"printable_area": {area}, "layer_height": "0.12", "filament_type": ["PETG"]}}"#),
            None => r#"{"layer_height": "0.12"}"#.to_string(),
        };
        let model = r#"<?xml version="1.0" encoding="UTF-8"?>
<model unit="millimeter" xml:lang="en-US" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02" xmlns:BambuStudio="http://schemas.bambulab.com/package/2021">
 <metadata name="Application">BambuStudio-02.00.02.57</metadata>
 <metadata name="BambuStudio:3mfVersion">1</metadata>
 <metadata name="DesignerUserId">4242</metadata>
 <resources>
  <object id="1" type="model" name="OldLid"><mesh><vertices><vertex x="0" y="0" z="0"/><vertex x="1" y="0" z="0"/><vertex x="0" y="1" z="0"/></vertices><triangles><triangle v1="0" v2="1" v3="2"/></triangles></mesh></object>
 </resources>
 <build><item objectid="1"/></build>
</model>
"#;
        let info = r#"<?xml version="1.0" encoding="UTF-8"?>
<config>
  <header>
    <header_item key="X-BBL-Client-Type" value="slicer"/>
    <header_item key="X-BBL-Client-Version" value="02.00.02.57"/>
  </header>
  <plate>
    <metadata key="index" value="1"/>
    <object identify_id="77" name="OldLid" skipped="false"/>
  </plate>
</config>
"#;
        let old_list: &[u8] = br#"<config><object id="1"><metadata key="name" value="OldLid"/></object></config>"#;
        let parts: [(&str, &[u8]); 6] = [
            ("3D/3dmodel.model", model.as_bytes()),
            ("Metadata/project_settings.config", settings.as_bytes()),
            ("Metadata/slice_info.config", info.as_bytes()),
            ("Metadata/model_settings.config", old_list),
            ("Metadata/plate_1.png", b"\x89PNG old plate"),
            ("Metadata/layer_heights_profile.txt", b"object_id=1|0.2"),
        ];
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in parts {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    /// Part `name` of the package `bytes` as text, if it has one.
    fn part_text(bytes: &[u8], name: &str) -> Option<String> {
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        read_part(&mut zip, name).unwrap().map(|b| String::from_utf8(b).unwrap())
    }

    /// `o` moved by `by`.
    fn shifted(o: MeshObject, by: Vec3) -> MeshObject {
        MeshObject { positions: o.positions.iter().map(|p| *p + by).collect(), ..o }
    }

    /// #34951: a 3MF written into a slicer project carries the project's print settings byte for
    /// byte and names the project's slicer, so Bambu Studio and OrcaSlicer open it as their own
    /// project, and nothing else of the project: not its objects, sliced plate, thumbnails,
    /// per-object settings or the designer's account. The slicer's list names each object once
    /// (a component of two bodies is one), all on plate 1, and the objects stand together on the
    /// middle of the 256 mm bed, keeping their places to each other.
    #[test]
    fn a_file_written_into_a_slicer_project_keeps_only_its_print_settings() {
        let preset = slicer_project(Some(r#"["0x0", "256x0", "256x256", "0x256"]"#));
        let project = SlicerProject::read(&preset).unwrap();
        let objects = [
            shifted(tetra("Base"), Vec3::new(-50.0, 20.0, 5.0)),
            shifted(tetra("Cap"), Vec3::new(-50.0, 20.0, 15.0)),
            shifted(tetra("Pin"), Vec3::new(-20.0, 20.0, 5.0)),
        ];
        let parts = [("Box:1".to_string(), vec![0, 1])];
        let bytes = write_3mf_into_project(&objects, &parts, &[("Title", "Box")], None, PartsAs::OneMesh, &project).unwrap();

        let settings = part_text(&preset, "Metadata/project_settings.config").unwrap();
        assert_eq!(part_text(&bytes, "Metadata/project_settings.config").as_deref(), Some(settings.as_str()));
        let model = part_text(&bytes, "3D/3dmodel.model").unwrap();
        assert!(model.contains(r#"<metadata name="Application">BambuStudio-02.00.02.57</metadata>"#), "{model}");
        assert!(model.contains(r#"<metadata name="BambuStudio:3mfVersion">1</metadata>"#), "{model}");
        assert!(model.contains(r#"<metadata name="Title">Box</metadata>"#), "{model}");
        assert!(!model.contains("DesignerUserId") && !model.contains("OldLid"), "{model}");
        for gone in ["Metadata/plate_1.png", "Metadata/layer_heights_profile.txt"] {
            assert_eq!(part_text(&bytes, gone), None, "{gone}");
        }
        let info = part_text(&bytes, "Metadata/slice_info.config").unwrap();
        assert!(info.contains(r#"key="X-BBL-Client-Version" value="02.00.02.57""#), "{info}");
        assert!(!info.contains("plate") && !info.contains("OldLid"), "{info}");
        let list = part_text(&bytes, "Metadata/model_settings.config").unwrap();
        assert_eq!(list.matches("<object id=").count(), 2, "{list}");
        assert_eq!(list.matches("<model_instance>").count(), 2, "{list}");
        assert!(list.contains(r#"value="Pin""#) && list.contains(r#"value="Box:1""#) && !list.contains("OldLid"), "{list}");

        let (read, _) = read_3mf(&bytes).unwrap();
        let mut names: Vec<&str> = read.iter().map(|o| o.name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ["Box:1", "Pin"]);
        let mut bounds = solidcraft_geom::Aabb3::EMPTY;
        for p in read.iter().flat_map(|o| o.positions.iter()) {
            bounds.add(*p);
        }
        let centre = bounds.center();
        assert!((centre.x - 128.0).abs() < 1e-4 && (centre.y - 128.0).abs() < 1e-4 && bounds.min.z.abs() < 1e-4, "{bounds:?}");
        let min_x = |name: &str| read.iter().filter(|o| o.name == name).flat_map(|o| o.positions.iter()).map(|p| p.x).fold(f64::INFINITY, f64::min);
        assert!((min_x("Pin") - min_x("Box:1") - 30.0).abs() < 1e-4, "the pin keeps its 30 mm from the box");
    }

    /// #34951: a 3MF with no print settings (a model a slicer exported, or one another program
    /// wrote) is refused as a preset, saying how to save one; and a project whose settings give no
    /// bed only stands the objects on it, where they are across it.
    #[test]
    fn a_preset_needs_print_settings_and_a_bed_only_moves_what_it_gives() {
        let plain = write_3mf(&[tetra("Cube")]).unwrap();
        let err = SlicerProject::read(&plain).unwrap_err().to_string();
        assert!(err.contains("no print settings") && err.contains("File > Save Project"), "{err}");

        let project = SlicerProject::read(&slicer_project(None)).unwrap();
        let raised = shifted(tetra("Cube"), Vec3::new(7.0, -3.0, 12.0));
        let bytes = write_3mf_into_project(&[raised], &[], &[], None, PartsAs::Components, &project).unwrap();
        let (read, _) = read_3mf(&bytes).unwrap();
        let mut bounds = solidcraft_geom::Aabb3::EMPTY;
        for p in read.iter().flat_map(|o| o.positions.iter()) {
            bounds.add(*p);
        }
        assert!((bounds.min.x - 7.0).abs() < 1e-4 && (bounds.min.y + 3.0).abs() < 1e-4 && bounds.min.z.abs() < 1e-4, "{bounds:?}");
    }

    /// #34951 review: print settings that parse as JSON but are not an object (`null`, a list, a
    /// number, a string), or are one with no print setting in it, hold no printer, filament or process settings, so the
    /// preset is refused as one with none, saying how to save a project. Before, it was read, and an export wrote those
    /// bytes as the project's settings. The same project with its own settings still reads.
    #[test]
    fn a_preset_whose_settings_are_not_an_object_is_refused() {
        let good = slicer_project(None);
        for settings in [
            "null",
            "[]",
            "[1, 2]",
            "3",
            "\"layer_height\"",
            "{}",
            " { } ",
            r#"{"title": "Lid", "plates": [1, 2]}"#,
            r#"{"layer_height": null, "printer_settings_id": " ", "printable_area": []}"#,
            r#"{"filament_type": [""]}"#,
            r#"{"filament_type": [null, " "], "nozzle_diameter": [[], [""]], "layer_height": {"value": 0.2}}"#,
        ] {
            let err = SlicerProject::read(&with_part(&good, PROJECT_SETTINGS, settings.as_bytes())).unwrap_err().to_string();
            assert!(
                err.contains("no print settings")
                    && err.contains("holds no printer, filament or process settings")
                    && err.contains("File > Save Project"),
                "{settings}: {err}"
            );
        }
        assert!(SlicerProject::read(&good).is_ok());
        // one value is enough, also beside empty entries (a printer's unused second extruder)
        for settings in [r#"{"filament_type": ["PETG"]}"#, r#"{"nozzle_diameter": ["", "0.4"]}"#, r#"{"layer_height": 0.2}"#] {
            assert!(SlicerProject::read(&with_part(&good, PROJECT_SETTINGS, settings.as_bytes())).is_ok(), "{settings}");
        }
    }

    /// #34951 review: a preset whose bed has no middle that a file can hold is refused, saying so:
    /// corners whose sum overflows, corners past what a coordinate is written as, and corners that
    /// are no numbers. Before, an export wrote an infinite move onto that bed and reported success,
    /// and the file could not be read back. A large bed that a file can hold still reads.
    #[test]
    fn a_preset_whose_bed_is_out_of_range_is_refused() {
        for area in [
            r#"["1e308x0", "1e308x256"]"#,
            r#"["0x-1e308", "256x-1e308"]"#,
            r#"["0x0", "1e40x256"]"#,
            r#"["infx0", "0x256"]"#,
            r#"["-infx0", "infx256"]"#,
        ] {
            let err = SlicerProject::read(&slicer_project(Some(area))).unwrap_err().to_string();
            assert!(err.contains("the preset's printer bed is out of range"), "{area}: {err}");
        }
        let large = SlicerProject::read(&slicer_project(Some(r#"["0x0", "1e6x0", "1e6x4e5", "0x4e5"]"#))).unwrap();
        assert_eq!(large.bed_centre, Some([5e5, 2e5]));
        // no corner that reads as one leaves the bed unknown, as before
        assert_eq!(SlicerProject::read(&slicer_project(Some(r#"["wide"]"#))).unwrap().bed_centre, None);
    }

    /// #36103 review: a finite bed whose middle is 1e12 mm away gives a move the reader refuses, so
    /// the export into it is refused, naming the bed; before, it was written and could not be
    /// opened again. Just under the limit it is written and reads back.
    #[test]
    fn a_move_onto_the_bed_that_no_reader_takes_is_refused() {
        let into = |x: &str| {
            let project = SlicerProject::read(&slicer_project(Some(&format!(r#"["{x}x0", "{x}x256"]"#)))).unwrap();
            write_3mf_into_project(&[tetra("Cube")], &[], &[], None, PartsAs::Components, &project)
        };
        for x in ["1.1e12", "-1.1e12", "1e30"] {
            let err = into(x).unwrap_err().to_string();
            assert!(err.contains("too far from the middle of the preset's printer bed"), "{x}: {err}");
        }
        assert_eq!(read_3mf(&into("9e11").unwrap()).unwrap().0.len(), 1);
    }

    /// `project` with the part `part` holding `data`.
    fn with_part(project: &[u8], part: &str, data: &[u8]) -> Vec<u8> {
        let mut from = zip::ZipArchive::new(Cursor::new(project)).unwrap();
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let mut write = |name: &str, data: &[u8]| {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(data).unwrap();
        };
        for i in 0..from.len() {
            let mut entry = from.by_index(i).unwrap();
            let name = entry.name().unwrap().into_owned();
            let mut own = Vec::new();
            entry.read_to_end(&mut own).unwrap();
            if name != part {
                write(&name, &own);
            }
        }
        write(part, data);
        zip.finish().unwrap().into_inner()
    }

    /// #36103 review: a preset is another program's file, read into memory before anything is
    /// written. Settings that expand past 32 MB (here 33 MB of spaces round a real setting, 33 kB in
    /// the file) are refused by their size; before, up to 1 GB of them was expanded and parsed. Of
    /// the slicer's own plates only the header before them is read: 4 MB of plates after it change
    /// nothing, and a header past the part's first 1 MB is not looked for.
    #[test]
    fn a_presets_parts_are_expanded_only_as_far_as_they_are_needed() {
        let good = slicer_project(None);
        let padded = format!("{{\"layer_height\": 0.2{}}}", " ".repeat(33 << 20));
        let bytes = with_part(&good, PROJECT_SETTINGS, padded.as_bytes());
        assert!(bytes.len() < 1 << 20, "{} bytes", bytes.len());
        let err = SlicerProject::read(&bytes).map(|_| ()).unwrap_err().to_string();
        assert!(err.contains("expands to more than 32 MB"), "{err}");

        let header = r#"<header><header_item key="X-BBL-Client-Type" value="slicer"/></header>"#;
        let plates = format!("<plate>{}</plate>", " ".repeat(4 << 20));
        let client = |info: String| SlicerProject::read(&with_part(&good, SLICE_INFO, info.as_bytes())).unwrap().client;
        let want = [("X-BBL-Client-Type".to_string(), "slicer".to_string())];
        assert_eq!(client(format!("<config>{header}{plates}</config>")), want);
        assert_eq!(client(format!("<config>{}{header}</config>", " ".repeat(2 << 20))), []);
    }

    /// #34951 review: the build is moved by the vertices the file keeps. Beside a tetrahedron, a
    /// position no triangle uses, (1000, 0, -20), and two used only by a triangle whose first two
    /// corners are one vertex, (-500, 0, 30) and (-500, 0, -30), are not in the file's triangles;
    /// the tetrahedron still stands on the middle of the 256 mm bed. Measured on every position
    /// (or on every triangle's corners), it was moved off the bed's middle and off z = 0.
    #[test]
    fn a_vertex_the_file_does_not_keep_does_not_move_the_build() {
        let project = SlicerProject::read(&slicer_project(Some(r#"["0x0", "256x0", "256x256", "0x256"]"#))).unwrap();
        let mut o = tetra("Cube");
        o.positions.extend([Vec3::new(1000.0, 0.0, -20.0), Vec3::new(-500.0, 0.0, 30.0), Vec3::new(-500.0, 0.0, -30.0)]);
        o.triangles.push([5, 5, 6]);
        let bytes = write_3mf_into_project(&[o], &[], &[], None, PartsAs::Components, &project).unwrap();
        let (read, _) = read_3mf(&bytes).unwrap();
        let mut bounds = solidcraft_geom::Aabb3::EMPTY;
        for o in &read {
            for t in &o.triangles {
                for &i in t {
                    bounds.add(o.positions[i as usize]);
                }
            }
        }
        let centre = bounds.center();
        assert!((centre.x - 128.0).abs() < 1e-4 && (centre.y - 128.0).abs() < 1e-4 && bounds.min.z.abs() < 1e-4, "{bounds:?}");
        assert!((bounds.max.x - bounds.min.x - 10.0).abs() < 1e-4, "only the tetrahedron is written: {bounds:?}");
    }
}
