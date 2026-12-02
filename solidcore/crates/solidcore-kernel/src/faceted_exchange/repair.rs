//! A damaged triangle mesh (an STL or 3MF from elsewhere) made the closed boundary of a solid,
//! keeping its shape.
//!
//! Meshes from other programs often fail to bound a solid in small ways: corners that should be
//! one lie a hair apart, a facet is there twice or is missing, a face meets its neighbour part
//! way along an edge, some facets look inwards, a hole was never closed, or a few loose facets
//! float beside the part. [`repair`] puts these right, trying the smallest change first and
//! going on only while the mesh is still open:
//!
//! 1. Corners within a micrometre ([`SAME_CORNER`]) become one, and a facet given twice is
//!    there once; a facet given once each way (a fin of no thickness) goes. Open corners are
//!    not pulled together over larger gaps: on a fine mesh that zips the wrong corners together
//!    and makes edges of three or four facets. A crack is closed by step 4 instead, with facets
//!    over the corners it has. An open edge with an open corner of another face on it (to a
//!    micrometre, between its ends) is split there, so faces that meet part way along an edge
//!    share whole edges (a T-junction, common in exports from CAD).
//! 2. Each sheet is turned one way ([`difference::orient`]), so a hole's rim runs one way.
//! 3. An edge that more than two facets share (a fin, a flap, a wall inside the part) keeps the
//!    two that best continue each other: one each way along it, held to the rest by the most
//!    ordinary edges, bending least. The others go, and the holes they leave are filled next
//!    (cutting and stitching, A. Guéziec, G. Taubin, F. Lazarus, B. Horn, "Cutting and
//!    Stitching: Converting Sets of Polygons to Manifold Surfaces", IEEE TVCG 2001). A sheet
//!    that meets the others only at corners round a hole, and looks the other way, is turned,
//!    so that every rim runs one way round; where a rim still runs no way round (a sheet folded
//!    over at its edge), the facets along it go, a ring at a time, up to [`MOST_RINGS`].
//! 4. Each hole, a loop of edges that only one facet has, is filled with new facets over the
//!    rim's own corners. A loop of up to [`MOST_OPTIMAL`] edges gets the triangulation of least
//!    bending: the one whose largest angle against its neighbours (the facets round the hole,
//!    and its own) is least, and of those the one of least area (P. Liepa, "Filling Holes in
//!    Meshes", SGP 2003). A larger loop is filled ear by ear, the sharpest corner first.
//! 5. What is still open and small beside the rest (under [`DEBRIS_SHARE`] of the area) is
//!    loose debris and goes.
//! 6. Each closed shell is turned to look out of its material, a cavity into it ([`outward`]).
//!
//! No corner of the mesh moves except where step 1 makes nearby corners one, and nothing is
//! smoothed or remeshed: the new facets lie only where the mesh had no surface. Facets that
//! cross each other are not separated.
//!
//! Deviations: no upstream counterpart. No recursion.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::difference;
use super::mend::outward;
use super::mesh::{weld, Mesh};

type V3 = [f64; 3];
type Tri = [u32; 3];

/// Most triangles a mesh to repair may have.
pub const MOST_TRIANGLES: usize = 1_000_000;
/// Most edges of a hole filled with the triangulation of least bending, whose work grows with
/// the cube of the count; a larger hole is filled ear by ear.
pub const MOST_OPTIMAL: usize = 300;
/// Most steps all the optimal fills of one repair may take together.
const MOST_FILL_WORK: u64 = 600_000_000;
/// An edge-connected piece still open after the holes are filled is loose debris when its area
/// is less than this share of the whole mesh's.
pub const DEBRIS_SHARE: f64 = 0.01;
/// Corners nearer than this (mm) are one corner: a micrometre, far below what a printer or a
/// mill resolves, and above the rounding of single-precision coordinates (what STL holds) a
/// metre from the origin.
pub const SAME_CORNER: f64 = 1e-3;
/// Largest coordinate (mm) a mesh may have.
const FARTHEST: f64 = 1e9;

/// Why a mesh was not repaired.
#[derive(thiserror::Error, Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepairError {
    /// A corner that is not finite or is too far out, a triangle naming a corner the mesh
    /// does not have, or no triangles.
    #[error("the mesh has corners that are not finite, triangles that name missing corners, or no triangles")]
    Invalid,
    /// More triangles than [`MOST_TRIANGLES`], or holes too large to fill within the work limit.
    #[error("the mesh is too large to repair")]
    Limit,
    /// The caller cancelled the repair.
    #[error("the repair was cancelled")]
    Cancelled,
}

/// What a repair did, and what it could not put right.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RepairReport {
    /// Triangles of the mesh given.
    pub triangles_before: usize,
    /// Triangles of the repaired mesh.
    pub triangles_after: usize,
    /// Facets given more than once taken out in step 1: of copies that look the same way one
    /// stays, and a copy looking each way (a fin of no thickness) both go.
    pub facets_doubled: usize,
    /// Open edges split in step 1 at a corner of another face that lies on them.
    pub edges_split: usize,
    /// Facets taken off edges of more than two facets in step 3.
    pub facets_unhooked: usize,
    /// Sheets turned in step 3 so that the rims of the holes they share run one way.
    pub sheets_turned: usize,
    /// Facets taken off rims that run no way round in step 3.
    pub facets_eroded: usize,
    /// Holes filled in step 4 (holes of one facet that step 1 closes are not counted).
    pub holes_filled: usize,
    /// Triangles those fills added.
    pub triangles_added: usize,
    /// Loose open pieces taken out.
    pub pieces_removed: usize,
    /// Edges that still have one triangle: 0 when the repaired mesh is closed.
    pub open_edges: usize,
    /// Edges that still have more than two triangles.
    pub crowded_edges: usize,
}

impl RepairReport {
    /// Whether the repaired mesh is closed: every edge has two triangles.
    pub fn closed(&self) -> bool {
        self.open_edges == 0 && self.crowded_edges == 0
    }
}

/// A repaired mesh and what the repair did.
#[derive(Clone, Debug)]
pub struct Repaired {
    /// The mesh, closed and facing out when [`RepairReport::closed`].
    pub mesh: Mesh,
    /// What was done.
    pub report: RepairReport,
}

/// `triangles` over `positions` (mm) repaired as the module says. A mesh that cannot be closed
/// comes back as far as it got, with the edges still open or crowded counted in the report.
/// `cancelled` is asked between steps and between holes.
///
/// # Errors
/// [`RepairError::Invalid`] for malformed input, [`RepairError::Limit`] past the work limits,
/// [`RepairError::Cancelled`] when `cancelled` says so.
pub fn repair(
    positions: &[V3],
    triangles: &[Tri],
    cancelled: &dyn Fn() -> bool,
) -> Result<Repaired, RepairError> {
    if triangles.len() > MOST_TRIANGLES {
        return Err(RepairError::Limit);
    }
    if triangles.is_empty()
        || !positions
            .iter()
            .flatten()
            .all(|c| c.is_finite() && c.abs() < FARTHEST)
    {
        return Err(RepairError::Invalid);
    }
    if triangles
        .iter()
        .flatten()
        .any(|i| *i as usize >= positions.len())
    {
        return Err(RepairError::Invalid);
    }
    let stop = || {
        if cancelled() {
            Err(RepairError::Cancelled)
        } else {
            Ok(())
        }
    };
    let mut report = RepairReport {
        triangles_before: triangles.len(),
        ..RepairReport::default()
    };

    // 1. Corners a hair apart made one, and facets given twice put right; nothing else moves.
    stop()?;
    let (points, mut tris) =
        weld(positions, triangles, SAME_CORNER).map_err(|_| RepairError::Invalid)?;
    report.facets_doubled = drop_doubles(&mut tris);
    if tris.is_empty() {
        return Err(RepairError::Invalid);
    }
    // A face that meets its neighbour part way along an edge: the edge is split at that corner,
    // so the two share whole edges.
    stop()?;
    report.edges_split = split_at_corners(&points, &mut tris);

    // 2. Each sheet one way, so the rim of every hole runs one way round.
    stop()?;
    difference::orient(&points, &mut tris).map_err(|_| RepairError::Invalid)?;

    // 3. An edge of more than two facets keeps the pair that continue each other best; the
    // others (flaps, fins, walls inside) go, and the holes they leave are filled below. The
    // sheets are turned one way again over the edges that pairing made ordinary.
    stop()?;
    report.facets_unhooked = untangle(&points, &mut tris);
    if report.facets_unhooked > 0 {
        difference::orient(&points, &mut tris).map_err(|_| RepairError::Invalid)?;
    }
    // Sheets that meet only at corners round a hole can still look opposite ways; then the
    // hole's rim does not run one way round. Such a sheet is turned.
    stop()?;
    report.sheets_turned = balance_rims(&mut tris);
    // What still does not run one way round a hole (a sheet folded over at its rim) loses the
    // facets along that stretch of rim, a ring at a time, so the hole's rim runs one way.
    stop()?;
    report.facets_eroded = erode_tangled_rims(&mut tris);

    // 4. The holes.
    stop()?;
    let mut work = 0u64;
    let kept = tris.len();
    let mut hole_of = Vec::new();
    for (hole, fill) in fill_holes(&points, &tris, &mut work, &stop)?
        .into_iter()
        .enumerate()
    {
        hole_of.extend(std::iter::repeat_n(hole, fill.len()));
        tris.extend(fill);
    }
    // A fill that closes a piece round no material (a lone sheet given its back) closes nothing.
    stop()?;
    let flat = flat_pieces(&points, &tris);
    let mut index = 0;
    tris.retain(|_| {
        let keep = index < kept || !flat.get(index).copied().unwrap_or(false);
        index += 1;
        keep
    });
    let mut index = 0;
    hole_of.retain(|_| {
        let keep = !flat.get(kept + index).copied().unwrap_or(false);
        index += 1;
        keep
    });
    report.triangles_added = hole_of.len();
    hole_of.dedup();
    report.holes_filled = hole_of.len();

    // 5. Loose debris.
    stop()?;
    report.pieces_removed = remove_debris(&points, &mut tris);

    // 6. Every shell facing out.
    stop()?;
    let uses = edge_uses(&tris);
    report.open_edges = uses.values().filter(|n| **n == 1).count();
    report.crowded_edges = uses.values().filter(|n| **n > 2).count();
    let mut mesh = Mesh {
        positions: points,
        triangles: tris,
    };
    if report.closed() {
        mesh = outward(&mesh).map_err(|_| RepairError::Invalid)?;
    }
    report.triangles_after = mesh.triangles.len();
    Ok(Repaired { mesh, report })
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(u: V3, v: V3) -> V3 {
    [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ]
}

fn key(a: u32, b: u32) -> (u32, u32) {
    (a.min(b), a.max(b))
}

fn sides([a, b, c]: Tri) -> [(u32, u32); 3] {
    [(a, b), (b, c), (c, a)]
}

/// How many triangles use each edge.
fn edge_uses(triangles: &[Tri]) -> HashMap<(u32, u32), u32> {
    let mut uses = HashMap::new();
    for t in triangles {
        for (a, b) in sides(*t) {
            *uses.entry(key(a, b)).or_insert(0) += 1;
        }
    }
    uses
}

/// A triangle's doubled-area vector over corners `a`, `b`, `c` of `points`, zero when one is
/// missing.
fn area_vector(points: &[V3], a: u32, b: u32, c: u32) -> V3 {
    match (
        points.get(a as usize),
        points.get(b as usize),
        points.get(c as usize),
    ) {
        (Some(&a), Some(&b), Some(&c)) => cross(sub(b, a), sub(c, a)),
        _ => [0.0; 3],
    }
}

/// The unit normal of a doubled-area vector, `None` for a triangle of no area.
fn unit(n: V3) -> Option<V3> {
    let length = dot(n, n).sqrt();
    (length > 1e-300 && length.is_finite()).then(|| n.map(|x| x / length))
}

/// The angle (radians) between two facets' normals: 0 where they lie flat, π where one folds
/// back onto the other. A facet of no area bends against nothing.
fn bend(a: Option<V3>, b: Option<V3>) -> f64 {
    match (a, b) {
        (Some(a), Some(b)) => dot(a, b).clamp(-1.0, 1.0).acos(),
        _ => 0.0,
    }
}

/// Every edge of more than two facets left with two: of the facets that run along it one way
/// and those that run the other, the pair held to the rest of the mesh by the most edges of two
/// facets, and of those the pair that bends least from one to the other. The other facets on the
/// edge go. Returns how many went.
fn untangle(points: &[V3], tris: &mut Vec<Tri>) -> usize {
    let mut on: BTreeMap<(u32, u32), Vec<usize>> = BTreeMap::new();
    for (index, t) in tris.iter().enumerate() {
        for (a, b) in sides(*t) {
            on.entry(key(a, b)).or_default().push(index);
        }
    }
    let ordinary = |t: Tri| {
        sides(t)
            .iter()
            .filter(|(a, b)| on.get(&key(*a, *b)).is_some_and(|f| f.len() == 2))
            .count()
    };
    let normal = |t: Tri| unit(area_vector(points, t[0], t[1], t[2]));
    let mut gone: BTreeSet<usize> = BTreeSet::new();
    for (&(a, b), facets) in &on {
        let live: Vec<usize> = facets
            .iter()
            .copied()
            .filter(|f| !gone.contains(f))
            .collect();
        if live.len() <= 2 {
            continue;
        }
        let runs = |f: usize| tris.get(f).is_some_and(|t| sides(*t).contains(&(a, b)));
        let (forth, back): (Vec<usize>, Vec<usize>) = live.iter().partition(|f| runs(**f));
        // (held, -bend, first, second): the best pair has the most ordinary edges, then bends least.
        let mut best: Option<(usize, f64, usize, usize)> = None;
        for &f in &forth {
            for &g in &back {
                let (Some(&tf), Some(&tg)) = (tris.get(f), tris.get(g)) else {
                    continue;
                };
                let held = ordinary(tf) + ordinary(tg);
                let bent = bend(normal(tf), normal(tg));
                let better = match best {
                    None => true,
                    Some((h, b, _, _)) => held > h || (held == h && bent < b),
                };
                if better {
                    best = Some((held, bent, f, g));
                }
            }
        }
        let keep: [usize; 2] = match best {
            Some((_, _, f, g)) => [f, g],
            // All run one way: none of them pair; the best held stays.
            None => {
                let one = live
                    .iter()
                    .copied()
                    .max_by_key(|f| tris.get(*f).map_or(0, |t| ordinary(*t)))
                    .unwrap_or(0);
                [one, one]
            }
        };
        gone.extend(live.into_iter().filter(|f| !keep.contains(f)));
    }
    if gone.is_empty() {
        return 0;
    }
    let mut index = 0;
    tris.retain(|_| {
        let keep = !gone.contains(&index);
        index += 1;
        keep
    });
    gone.len()
}

/// Most grid cells one open edge is looked up in; a longer edge is checked against every open
/// corner.
const MOST_CELLS: i64 = 4096;
/// Most rounds of [`split_at_corners`]: a facet is split along one edge a round.
const MOST_SPLIT_ROUNDS: usize = 3;

/// Open edges split where open corners lie on them (within [`SAME_CORNER`], strictly between
/// their ends) and the stretches between those corners are open edges of another face (or no
/// edge, where a hole is beside them), never edges of two facets: the
/// facet along the edge becomes a fan from its third corner over the corners on it, in order, and
/// meets that face edge for edge. Nothing moves. Returns how many edges were split.
fn split_at_corners(points: &[V3], tris: &mut Vec<Tri>) -> usize {
    let mut split = 0;
    for _ in 0..MOST_SPLIT_ROUNDS {
        let uses = edge_uses(tris);
        let mut open: BTreeSet<u32> = BTreeSet::new();
        let mut lengths = 0.0;
        let mut count = 0usize;
        for t in tris.iter() {
            for (a, b) in sides(*t) {
                if uses.get(&key(a, b)) == Some(&1) {
                    open.insert(a);
                    open.insert(b);
                    if let (Some(&p), Some(&q)) = (points.get(a as usize), points.get(b as usize)) {
                        let d = sub(q, p);
                        lengths += dot(d, d).sqrt();
                        count += 1;
                    }
                }
            }
        }
        if open.is_empty() {
            break;
        }
        // Open corners by the cell of a grid as fine as an open edge is long on average.
        let cell = (lengths / count.max(1) as f64).max(SAME_CORNER * 4.0);
        let at = |p: V3| p.map(|x| (x / cell).floor() as i64);
        let mut grid: BTreeMap<[i64; 3], Vec<u32>> = BTreeMap::new();
        for &c in &open {
            if let Some(&p) = points.get(c as usize) {
                grid.entry(at(p)).or_default().push(c);
            }
        }
        // The corners on an open edge from `a` to `b`, by how far along it they are.
        let on_edge = |a: u32, b: u32| -> Vec<u32> {
            let (Some(&p), Some(&q)) = (points.get(a as usize), points.get(b as usize)) else {
                return Vec::new();
            };
            let d = sub(q, p);
            let length2 = dot(d, d);
            if length2 <= 0.0 {
                return Vec::new();
            }
            let test = |c: u32| -> Option<(f64, u32)> {
                if c == a || c == b {
                    return None;
                }
                let r = points.get(c as usize).copied()?;
                let t = dot(sub(r, p), d) / length2;
                let off = sub(sub(r, p), d.map(|x| x * t));
                let margin = SAME_CORNER / length2.sqrt();
                (t > margin && t < 1.0 - margin && dot(off, off) <= SAME_CORNER * SAME_CORNER)
                    .then_some((t, c))
            };
            let ([px, py, pz], [qx, qy, qz]) = (p, q);
            let [lx, ly, lz] = at([
                px.min(qx) - SAME_CORNER,
                py.min(qy) - SAME_CORNER,
                pz.min(qz) - SAME_CORNER,
            ]);
            let [hx, hy, hz] = at([
                px.max(qx) + SAME_CORNER,
                py.max(qy) + SAME_CORNER,
                pz.max(qz) + SAME_CORNER,
            ]);
            let cells = (hx - lx + 1)
                .saturating_mul(hy - ly + 1)
                .saturating_mul(hz - lz + 1);
            let mut found: Vec<(f64, u32)> = if cells > MOST_CELLS {
                open.iter().filter_map(|c| test(*c)).collect()
            } else {
                let mut found = Vec::new();
                for x in lx..=hx {
                    for y in ly..=hy {
                        for z in lz..=hz {
                            found.extend(
                                grid.get(&[x, y, z])
                                    .into_iter()
                                    .flatten()
                                    .filter_map(|c| test(*c)),
                            );
                        }
                    }
                }
                found
            };
            found.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
            found.dedup_by_key(|f| f.1);
            found.into_iter().map(|(_, c)| c).collect()
        };
        let mut next = Vec::new();
        let mut any = false;
        for t in tris.iter() {
            let cut = sides(*t).into_iter().enumerate().find_map(|(i, (a, b))| {
                if uses.get(&key(a, b)) != Some(&1) {
                    return None;
                }
                let on = on_edge(a, b);
                // A T-junction: another face runs along the edge over these corners. Each stretch
                // between them is an open edge of that face, or no edge where a hole is beside it;
                // a stretch two facets have already would get a third, so then the edge stays.
                let corners: Vec<u32> = std::iter::once(a)
                    .chain(on.iter().copied())
                    .chain(std::iter::once(b))
                    .collect();
                let stretches: Vec<u32> = corners
                    .windows(2)
                    .filter_map(|w| match w {
                        [x, y] => Some(uses.get(&key(*x, *y)).copied().unwrap_or(0)),
                        _ => None,
                    })
                    .collect();
                let meets = stretches.iter().all(|n| *n <= 1) && stretches.contains(&1);
                (!on.is_empty() && meets).then_some((i, a, b, on))
            });
            match cut {
                Some((i, a, b, on)) => {
                    // The corner across from the split edge.
                    let apex = t.get((i + 2) % 3).copied().unwrap_or(a);
                    let mut from = a;
                    for c in on.into_iter().chain(std::iter::once(b)) {
                        next.push([from, c, apex]);
                        from = c;
                    }
                    split += 1;
                    any = true;
                }
                None => next.push(*t),
            }
        }
        *tris = next;
        if !any {
            break;
        }
    }
    split
}

/// Facets over the same three corners made one: those that look one way cancel those that look
/// the other, pair by pair (a fin of no thickness, or a face inside where two parts touch), and
/// of what is left one stays. Returns how many went.
fn drop_doubles(tris: &mut Vec<Tri>) -> usize {
    let sorted = |mut t: Tri| {
        t.sort_unstable();
        t
    };
    // Whether a facet runs round its sorted corners the way they are sorted.
    let forward = |t: Tri| {
        let s = sorted(t);
        sides(t).contains(&(s[0], s[1]))
    };
    let mut count: BTreeMap<Tri, (usize, usize)> = BTreeMap::new();
    for t in tris.iter() {
        let entry = count.entry(sorted(*t)).or_default();
        if forward(*t) {
            entry.0 += 1;
        } else {
            entry.1 += 1;
        }
    }
    if count.values().all(|(f, b)| f + b == 1) {
        return 0;
    }
    let before = tris.len();
    // Which way the one kept looks, if any is.
    let mut keep: BTreeMap<Tri, Option<bool>> = count
        .into_iter()
        .map(|(t, (f, b))| (t, (f != b).then_some(f > b)))
        .collect();
    tris.retain(|t| match keep.get_mut(&sorted(*t)) {
        Some(slot) if *slot == Some(forward(*t)) => {
            *slot = None;
            true
        }
        _ => false,
    });
    before - tris.len()
}

/// Most sheets [`balance_rims`] turns.
const MOST_TURNS: usize = 64;

/// The sheets of the mesh (triangles joined over edges of exactly two) turned, one at a time,
/// while turning one makes the open edges' ends meet better: at every corner as many open edges
/// should arrive as leave, as round a hole whose rim runs one way. Each time the sheet that does
/// most for that is turned, the one of fewest facets among equals. Returns how many were.
fn balance_rims(tris: &mut [Tri]) -> usize {
    let mut turned = 0;
    for _ in 0..MOST_TURNS {
        let uses = edge_uses(tris);
        // The sheets.
        let mut group: Vec<usize> = (0..tris.len()).collect();
        let mut first: HashMap<(u32, u32), usize> = HashMap::new();
        for (index, t) in tris.iter().enumerate() {
            for (a, b) in sides(*t) {
                if uses.get(&key(a, b)) != Some(&2) {
                    continue;
                }
                if let Some(&other) = first.get(&key(a, b)) {
                    let (x, y) = (root(&mut group, index), root(&mut group, other));
                    if let Some(slot) = group.get_mut(x) {
                        *slot = y;
                    }
                } else {
                    first.insert(key(a, b), index);
                }
            }
        }
        // Open edges leaving less those arriving, at each corner; and each sheet's open edges.
        let mut net: BTreeMap<u32, i64> = BTreeMap::new();
        let mut rims: BTreeMap<usize, Vec<(u32, u32)>> = BTreeMap::new();
        for (index, t) in tris.iter().enumerate() {
            for (a, b) in sides(*t) {
                if uses.get(&key(a, b)) == Some(&1) {
                    *net.entry(a).or_insert(0) += 1;
                    *net.entry(b).or_insert(0) -= 1;
                    rims.entry(root(&mut group, index))
                        .or_default()
                        .push((a, b));
                }
            }
        }
        if net.values().all(|n| *n == 0) {
            break;
        }
        let size = |sheet: usize, group: &mut [usize]| {
            (0..tris.len()).filter(|i| root(group, *i) == sheet).count()
        };
        // How much turning a sheet lowers the sum of the corners' imbalances.
        let mut best: Option<(i64, usize, usize)> = None;
        for (&sheet, rim) in &rims {
            if !rim
                .iter()
                .any(|(a, b)| net.get(a) != Some(&0) || net.get(b) != Some(&0))
            {
                continue;
            }
            let mut change: BTreeMap<u32, i64> = BTreeMap::new();
            for &(a, b) in rim {
                *change.entry(a).or_insert(0) -= 2;
                *change.entry(b).or_insert(0) += 2;
            }
            let gain: i64 = change
                .iter()
                .map(|(c, d)| {
                    let n = net.get(c).copied().unwrap_or(0);
                    n.abs() - (n + d).abs()
                })
                .sum();
            if gain <= 0 {
                continue;
            }
            let facets = size(sheet, &mut group);
            if best.is_none_or(|(g, f, _)| gain > g || (gain == g && facets < f)) {
                best = Some((gain, facets, sheet));
            }
        }
        let Some((_, _, sheet)) = best else { break };
        for index in 0..tris.len() {
            if root(&mut group, index) == sheet {
                if let Some(t) = tris.get_mut(index) {
                    t.swap(1, 2);
                }
            }
        }
        turned += 1;
    }
    turned
}

/// Most rings of facets [`erode_tangled_rims`] takes off.
pub const MOST_RINGS: usize = 4;

/// The facets on open edges that close no loop taken out, ring by ring, until every open edge
/// is on a loop or [`MOST_RINGS`] rings have gone. Returns how many facets went.
fn erode_tangled_rims(tris: &mut Vec<Tri>) -> usize {
    let mut eroded = 0;
    for _ in 0..MOST_RINGS {
        let uses = edge_uses(tris);
        let mut onward: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for t in tris.iter() {
            for (a, b) in sides(*t) {
                if uses.get(&key(a, b)) == Some(&1) {
                    onward.entry(b).or_default().push(a);
                }
            }
        }
        let (_, dead) = loops(onward);
        if dead.is_empty() {
            break;
        }
        // A dead edge runs from b to a against the facet's a to b.
        let along: BTreeSet<(u32, u32)> = dead.iter().map(|(b, a)| (*a, *b)).collect();
        let before = tris.len();
        tris.retain(|t| !sides(*t).iter().any(|side| along.contains(side)));
        if tris.len() == before {
            break;
        }
        eroded += before - tris.len();
    }
    eroded
}

/// The holes of a mesh whose sheets run one way, each filled. One list of new triangles per hole.
fn fill_holes(
    points: &[V3],
    tris: &[Tri],
    work: &mut u64,
    stop: &dyn Fn() -> Result<(), RepairError>,
) -> Result<Vec<Vec<Tri>>, RepairError> {
    let uses = edge_uses(tris);
    // Each open edge as the fill runs along it (against the facet there), with that facet's
    // normal, which the fill bends against.
    let mut onward: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    let mut rim: HashMap<(u32, u32), Option<V3>> = HashMap::new();
    for t in tris {
        for (a, b) in sides(*t) {
            if uses.get(&key(a, b)) == Some(&1) {
                onward.entry(b).or_default().push(a);
                rim.insert((b, a), unit(area_vector(points, t[0], t[1], t[2])));
            }
        }
    }
    // A fill that would lay a facet on one the mesh has closes nothing: it doubles a sheet.
    let sorted = |mut t: Tri| {
        t.sort_unstable();
        t
    };
    let existing: BTreeSet<Tri> = tris.iter().map(|t| sorted(*t)).collect();
    let mut filled = Vec::new();
    for hole in loops(onward).0 {
        stop()?;
        let fill = match hole.len() {
            0..=2 => continue,
            3 => vec![[hole[0], hole[1], hole[2]]],
            n if n <= MOST_OPTIMAL => least_bending(points, &hole, &rim, &uses, work)?,
            _ => by_ears(points, &hole, &uses),
        };
        if !fill.is_empty() && !fill.iter().any(|t| existing.contains(&sorted(*t))) {
            filled.push(fill);
        }
    }
    Ok(filled)
}

/// The simple loops the directed edges `onward` (from a corner to the corners after it) make
/// up, and the edges of paths that close no loop. Where a corner has more than one way on, the walk closes a loop whenever it comes back to
/// a corner it has been at, so each loop passes each corner once. Edges that lead nowhere are
/// left out of the loops.
fn loops(mut onward: BTreeMap<u32, Vec<u32>>) -> (Vec<Vec<u32>>, Vec<(u32, u32)>) {
    let starts: Vec<u32> = onward.keys().copied().collect();
    let mut out = Vec::new();
    let mut dead = Vec::new();
    for start in starts {
        // Each walk takes at least one edge from `start`, so this ends.
        while onward.get(&start).is_some_and(|ends| !ends.is_empty()) {
            let mut path = vec![start];
            let mut at: HashMap<u32, usize> = HashMap::from([(start, 0)]);
            while let Some(&here) = path.last() {
                // A corner with no way on ends a path that is no loop: its edges lead nowhere.
                let Some(next) = onward.get_mut(&here).and_then(Vec::pop) else {
                    dead.extend(path.windows(2).filter_map(|w| match w {
                        [a, b] => Some((*a, *b)),
                        _ => None,
                    }));
                    break;
                };
                if let Some(&from) = at.get(&next) {
                    // Back at a corner of the path: the path from there is a loop, and the walk
                    // goes on from that corner.
                    let cycle = path.get(from..).map(<[u32]>::to_vec).unwrap_or_default();
                    path.truncate(from);
                    for corner in cycle.iter().skip(1) {
                        at.remove(corner);
                    }
                    out.push(cycle);
                    path.push(next);
                    if path.len() == 1 && onward.get(&start).is_none_or(Vec::is_empty) {
                        break;
                    }
                } else {
                    at.insert(next, path.len());
                    path.push(next);
                }
            }
        }
    }
    (out, dead)
}

/// What a part of a fill weighs: its largest bend, then its area.
#[derive(Clone, Copy, Default)]
struct Weight {
    bend: f64,
    area: f64,
}

impl Weight {
    fn less(self, other: Self) -> bool {
        const SAME_BEND: f64 = 1e-9;
        if (self.bend - other.bend).abs() > SAME_BEND {
            self.bend < other.bend
        } else {
            self.area < other.area
        }
    }
}

/// A hole's loop of corners filled with the triangulation of least bending (Liepa 2003): the
/// fill of the corners `i..=k` closed by the chord `k`–`i` is the best over the corner `m`
/// between them of the fills of `i..=m` and `m..=k` and the triangle `i, m, k`; the triangle
/// bends against those two fills' facets on its chords (the rim's facet on an edge of the loop),
/// and the whole fill also against the rim's facet on the loop's last edge.
fn least_bending(
    points: &[V3],
    hole: &[u32],
    rim: &HashMap<(u32, u32), Option<V3>>,
    edges: &HashMap<(u32, u32), u32>,
    work: &mut u64,
) -> Result<Vec<Tri>, RepairError> {
    let n = hole.len();
    let steps = (n as u64).pow(3) / 6;
    *work = work.saturating_add(steps);
    if *work > MOST_FILL_WORK {
        return Err(RepairError::Limit);
    }
    let corner = |i: usize| hole.get(i).copied().unwrap_or(0);
    // The facet next to the chord or edge `i`–`k` (`i < k`) that the fill of `i..=k` ends on.
    let rim_normal = |i: usize, k: usize| rim.get(&(corner(i), corner(k))).copied().flatten();
    let at = |i: usize, k: usize| i * n + k;
    let mut weight = vec![Weight::default(); n * n];
    let mut best = vec![usize::MAX; n * n];
    let mut normal: Vec<Option<V3>> = vec![None; n * n];
    for i in 0..n.saturating_sub(1) {
        if let Some(slot) = normal.get_mut(at(i, i + 1)) {
            *slot = rim_normal(i, i + 1);
        }
    }
    for span in 2..n {
        for i in 0..n - span {
            let k = i + span;
            let mut chosen: Option<(Weight, usize, Option<V3>)> = None;
            for m in i + 1..k {
                let (Some(&left), Some(&right)) = (weight.get(at(i, m)), weight.get(at(m, k)))
                else {
                    continue;
                };
                let doubled = area_vector(points, corner(i), corner(m), corner(k));
                let own = unit(doubled);
                let neighbours = [
                    normal.get(at(i, m)).copied().flatten(),
                    normal.get(at(m, k)).copied().flatten(),
                ];
                let mut bent = neighbours
                    .iter()
                    .map(|other| bend(own, *other))
                    .fold(0.0, f64::max);
                // A chord along an edge the mesh has would give that edge a third facet: the
                // fill crosses the mesh there, worse than any bend.
                let taken = |a: usize, b: usize| edges.contains_key(&key(corner(a), corner(b)));
                let crossing = (m > i + 1 && taken(i, m))
                    || (k > m + 1 && taken(m, k))
                    || (span < n - 1 && taken(i, k));
                if crossing {
                    bent = 2.0 * std::f64::consts::PI;
                } else if own.is_none() {
                    // A facet of no area is the worst choice, taken only when nothing else fits.
                    bent = std::f64::consts::PI;
                }
                if span == n - 1 {
                    bent = bent.max(bend(own, rim_normal(k, i)));
                }
                let total = Weight {
                    bend: left.bend.max(right.bend).max(bent),
                    area: left.area + right.area + dot(doubled, doubled).sqrt() / 2.0,
                };
                if chosen.is_none_or(|(w, _, _)| total.less(w)) {
                    chosen = Some((total, m, own));
                }
            }
            if let Some((w, m, own)) = chosen {
                if let Some(slot) = weight.get_mut(at(i, k)) {
                    *slot = w;
                }
                if let Some(slot) = best.get_mut(at(i, k)) {
                    *slot = m;
                }
                if let Some(slot) = normal.get_mut(at(i, k)) {
                    *slot = own;
                }
            }
        }
    }
    let mut fill = Vec::new();
    let mut spans = vec![(0, n - 1)];
    while let Some((i, k)) = spans.pop() {
        if k < i + 2 {
            continue;
        }
        let Some(&m) = best.get(at(i, k)) else {
            continue;
        };
        if m == usize::MAX {
            continue;
        }
        fill.push([corner(i), corner(m), corner(k)]);
        spans.push((i, m));
        spans.push((m, k));
    }
    Ok(fill)
}

/// A large hole's loop of corners filled one ear at a time: the corner where the rim turns most
/// sharply is cut off with the triangle over it and its two neighbours, until three are left.
fn by_ears(points: &[V3], hole: &[u32], edges: &HashMap<(u32, u32), u32>) -> Vec<Tri> {
    let n = hole.len();
    let corner = |i: usize| hole.get(i).copied().unwrap_or(0);
    let angle = |a: usize, b: usize, c: usize| {
        let (Some(&pa), Some(&pb), Some(&pc)) = (
            points.get(corner(a) as usize),
            points.get(corner(b) as usize),
            points.get(corner(c) as usize),
        ) else {
            return std::f64::consts::PI;
        };
        let (u, v) = (sub(pa, pb), sub(pc, pb));
        let lengths = (dot(u, u) * dot(v, v)).sqrt();
        if lengths <= 0.0 {
            std::f64::consts::PI
        } else {
            (dot(u, v) / lengths).clamp(-1.0, 1.0).acos()
        }
    };
    // The ring as it shrinks: each corner's neighbours still on it.
    let mut before: Vec<usize> = (0..n)
        .map(|i| if i == 0 { n.saturating_sub(1) } else { i - 1 })
        .collect();
    let mut after: Vec<usize> = (0..n).map(|i| if i + 1 == n { 0 } else { i + 1 }).collect();
    let mut on: Vec<bool> = vec![true; n];
    let mut fill = Vec::new();
    // Each ear takes one corner off the ring, until three are left.
    for _ in 3..n {
        let sharpest = (0..n)
            .filter(|i| on.get(*i).copied().unwrap_or(false))
            .map(|i| {
                let (b, a) = (
                    before.get(i).copied().unwrap_or(i),
                    after.get(i).copied().unwrap_or(i),
                );
                // An ear whose new edge the mesh has already would cross it: taken last.
                let crossing = edges.contains_key(&key(corner(b), corner(a)));
                (angle(b, i, a) + if crossing { 4.0 } else { 0.0 }, i)
            })
            .min_by(|x, y| x.0.total_cmp(&y.0))
            .map(|(_, i)| i);
        let Some(ear) = sharpest else { break };
        let (b, a) = (
            before.get(ear).copied().unwrap_or(ear),
            after.get(ear).copied().unwrap_or(ear),
        );
        fill.push([corner(b), corner(ear), corner(a)]);
        if let Some(slot) = on.get_mut(ear) {
            *slot = false;
        }
        if let Some(slot) = after.get_mut(b) {
            *slot = a;
        }
        if let Some(slot) = before.get_mut(a) {
            *slot = b;
        }
    }
    let last: Vec<usize> = (0..n)
        .filter(|i| on.get(*i).copied().unwrap_or(false))
        .collect();
    if let [x, y, z] = last[..] {
        fill.push([corner(x), corner(y), corner(z)]);
    }
    fill
}

/// The group `i` is in: the index its chain of parents ends at (union–find).
fn root(group: &mut [usize], mut i: usize) -> usize {
    loop {
        let up = group.get(i).copied().unwrap_or(i);
        if up == i {
            return i;
        }
        // Point past the parent, halving the path.
        let above = group.get(up).copied().unwrap_or(up);
        if let Some(slot) = group.get_mut(i) {
            *slot = above;
        }
        i = up;
    }
}

/// The edge-connected piece of each triangle, as the index of one triangle of it.
fn pieces(tris: &[Tri]) -> Vec<usize> {
    let mut group: Vec<usize> = (0..tris.len()).collect();
    let mut first: HashMap<(u32, u32), usize> = HashMap::new();
    for (index, t) in tris.iter().enumerate() {
        for (a, b) in sides(*t) {
            if let Some(&other) = first.get(&key(a, b)) {
                let (x, y) = (root(&mut group, index), root(&mut group, other));
                if let Some(slot) = group.get_mut(x) {
                    *slot = y;
                }
            } else {
                first.insert(key(a, b), index);
            }
        }
    }
    (0..tris.len()).map(|i| root(&mut group, i)).collect()
}

/// What each piece holds: its area, its signed volume (about its first corner), and whether it
/// has an edge without two triangles.
#[derive(Clone, Copy, Default)]
struct Piece {
    area: f64,
    volume: f64,
    open: bool,
    origin: Option<V3>,
}

fn measure(points: &[V3], tris: &[Tri], piece: &[usize]) -> BTreeMap<usize, Piece> {
    let uses = edge_uses(tris);
    let mut out: BTreeMap<usize, Piece> = BTreeMap::new();
    for (t, of) in tris.iter().zip(piece) {
        let entry = out.entry(*of).or_default();
        let [Some(&a), Some(&b), Some(&c)] = t.map(|i| points.get(i as usize)) else {
            continue;
        };
        let o = *entry.origin.get_or_insert(a);
        let n = cross(sub(b, a), sub(c, a));
        entry.area += dot(n, n).sqrt() / 2.0;
        entry.volume += dot(sub(a, o), cross(sub(b, o), sub(c, o))) / 6.0;
        entry.open |= sides(*t)
            .iter()
            .any(|(x, y)| uses.get(&key(*x, *y)) != Some(&2));
    }
    out
}

/// Which triangles are in a piece that encloses next to nothing: a surface folded onto itself,
/// its mean thickness (three times its volume over its area) under a millionth of the mesh's
/// size.
fn flat_pieces(points: &[V3], tris: &[Tri]) -> Vec<bool> {
    let size = {
        let mut low = [f64::INFINITY; 3];
        let mut high = [f64::NEG_INFINITY; 3];
        for p in points {
            for axis in 0..3 {
                if let (Some(l), Some(h), Some(c)) =
                    (low.get_mut(axis), high.get_mut(axis), p.get(axis))
                {
                    *l = l.min(*c);
                    *h = h.max(*c);
                }
            }
        }
        let d = sub(high, low);
        dot(d, d).sqrt()
    };
    let piece = pieces(tris);
    let measured = measure(points, tris, &piece);
    piece
        .iter()
        .map(|of| {
            measured
                .get(of)
                .is_some_and(|p| 3.0 * p.volume.abs() <= 1e-6 * size * p.area)
        })
        .collect()
}

/// The edge-connected pieces that are still open and small beside the whole taken out. Returns
/// how many were.
fn remove_debris(points: &[V3], tris: &mut Vec<Tri>) -> usize {
    if edge_uses(tris).values().all(|n| *n == 2) {
        return 0;
    }
    let piece = pieces(tris);
    let measured = measure(points, tris, &piece);
    let total: f64 = measured.values().map(|p| p.area).sum();
    let debris: BTreeSet<usize> = measured
        .iter()
        .filter(|(_, p)| p.open && p.area < DEBRIS_SHARE * total)
        .map(|(of, _)| *of)
        .collect();
    if debris.is_empty() {
        return 0;
    }
    let mut index = 0;
    tris.retain(|_| {
        let keep = piece.get(index).is_none_or(|of| !debris.contains(of));
        index += 1;
        keep
    });
    debris.len()
}

#[cfg(test)]
#[path = "repair_tests.rs"]
mod tests;
