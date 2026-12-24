//! SUPERGROUPS: face groups that lie on one surface, so that an export can write that surface once and have each
//! group's face use it (in STEP, several ADVANCED_FACEs referencing one surface entity). Found after painting, by
//! fitting the union of groups: a supergroup's surface holds every vertex of every member, within the exactness of
//! the members' own fits. The members keep their own types: on a tessellated cone a narrow strip can fit a plane or
//! a cylinder on its own, and only its neighbours on the cone show what it is. (Not in the studio.)
//!
//! Candidate surfaces come from each group's own fit, and from the joint fit of groups that repeat round an axis
//! (a gear's teeth): such copies often lie on one surface of revolution about that axis. Each candidate collects the
//! groups whose vertices it holds; the candidate holding the most area wins and its groups are taken, then the next.

use super::fit::{Fit, fit_region_as};
use super::geom::*;
use super::grow::tolerances;
use super::mesh::Mesh;
use super::paint::Group;
use super::par::par_map;
use super::surface::{Kind, Surface};
use super::watch::Watch;
use cad_geom::det::DetMath;
use std::collections::BTreeSet;

/// A group lies on a surface when every vertex is within this many times its own fit's largest deviation of it (it
/// fits the shared surface about as well as its own), and never less than the tolerance (Mesh::exact); but never past
/// the bar of its own verdict (deviation.rs), so sharing a surface never turns a group from on its surface to
/// doubtful, or doubtful to likely wrong.
pub const ON_FACTOR: f64 = 4.0;
/// Lengths (x the diagonal) and angles (radians) within which two surfaces are copies about an axis.
pub const COPY_LEN: f64 = 1e-3;
pub const COPY_ANGLE: f64 = 0.5 * std::f64::consts::PI / 180.0;
/// Copies of one surface round an axis, at least this many, are fitted jointly as a candidate.
pub const COPIES_MIN: usize = 3;
/// Axes tried for copies: those of this many of the part's largest coaxial families of cylinders, cones and tori.
pub const COPY_AXES: usize = 5;

#[derive(Clone, Debug)]
pub struct SuperGroup {
    pub id: usize,
    /// The one surface every member lies on.
    pub surface: Surface,
    /// Largest distance of a member's vertex from it.
    pub max_deviation: f64,
    /// Member group ids, ascending.
    pub members: Vec<usize>,
}

impl SuperGroup {
    pub fn kind(&self) -> Kind {
        self.surface.kind()
    }
}

/// Every facet of `tris` faces as `s` does there (within growth's angle tolerance): a flat cap triangulated from its
/// rim alone has every vertex on the cylinder, but is not part of it.
pub(crate) fn faces_along(tris: &[usize], mesh: &Mesh, s: &Surface) -> bool {
    let cos_tol = tolerances(mesh).1;
    tris.iter().all(|&t| mesh.degenerate[t] || dot(mesh.normals[t], s.normal(mesh.centroids[t])).abs() >= cos_tol)
}

/// faces_along, allowing for a coarse mesh of a small radius: a facet with its corners on a curved surface faces
/// within the surface's normals at its corners, so it tilts from the normal at its centroid by up to the widest angle
/// between them, which on a small hole (00008948_003: radius 0.4, about 8 facets round, facets 0.49 across;
/// 00002498_000: octagons, a facet skewed along the axis tilting 25 degrees) is past growth's angle; each facet may
/// tilt that far, up to MAX_CHORD_TILT (a flat cap triangulated from its rim faces 90 degrees off and stays out).
/// Only for a group painted as the surface's type, or exactly on it (lies_on): elsewhere, on coarse gears, it lets
/// wrong surfaces through.
pub(crate) fn faces_along_coarse(tris: &[usize], mesh: &Mesh, s: &Surface) -> bool {
    let base = tolerances(mesh).1.det_acos();
    tris.iter().all(|&t| {
        if mesh.degenerate[t] {
            return true;
        }
        let c = mesh.centroids[t];
        // the widest angle between the surface's normals at the corners
        let n = [0, 1, 2].map(|k| s.normal(mesh.corner(t, k)));
        let spread = (0..3).map(|k| dot(n[k], n[(k + 1) % 3]).clamp(-1.0, 1.0).det_acos()).fold(0.0, f64::max);
        let tilt = base.max(spread).min(MAX_CHORD_TILT.to_radians());
        dot(mesh.normals[t], s.normal(c)).abs() >= tilt.det_cos()
    })
}

/// The most a facet may tilt from a curved surface it lies on (faces_along), in degrees.
const MAX_CHORD_TILT: f64 = 45.0;

/// Largest distance of the vertices of `tris` from `s`, stopping early past `limit`.
pub(crate) fn worst_distance(tris: &[usize], mesh: &Mesh, s: &Surface, limit: f64) -> f64 {
    let mut worst = 0.0f64;
    for &t in tris {
        for k in 0..3 {
            worst = worst.max(s.distance(mesh.corner(t, k)).abs());
            if worst > limit {
                return worst;
            }
        }
    }
    worst
}

/// `s` holds `tris`: every vertex within `tol`, every facet facing along it.
pub(crate) fn holds(tris: &[usize], mesh: &Mesh, s: &Surface, tol: f64) -> bool {
    worst_distance(tris, mesh, s, tol) <= tol && faces_along(tris, mesh, s)
}

/// The tolerance for a group whose own fit is off by `own` (NaN: no fit).
fn on_tol(own: f64, mesh: &Mesh) -> f64 {
    let own = if own.is_finite() { own } else { 0.0 };
    let tol = (ON_FACTOR * own).max(mesh.exact());
    let bar = [mesh.on_rel, super::deviation::doubt_rel(mesh.on_rel)].into_iter().map(|b| b * mesh.diagonal).find(|&b| own <= b);
    bar.map_or(tol, |b| tol.min(b))
}

fn parallel(a: V3, b: V3, angle: f64) -> bool {
    dot(a, b).abs() >= angle.det_cos()
}

/// A surface described about a candidate axis: what a rotation about the axis keeps (shape, the height and distance
/// of a reference point, a direction in the cylindrical frame there). None when the surface is symmetric about it.
struct Placed {
    kind: Kind,
    shape: Vec<f64>,
    z: f64,
    r: f64,
    /// (axial, radial, tangential) components; flippable for planes, cylinders and tori.
    dir: Option<(V3, bool)>,
}

fn place(s: &Surface, p: V3, a: V3, len: f64, angle: f64) -> Option<Placed> {
    let (q, d, flip, shape): (V3, Option<V3>, bool, Vec<f64>) = match *s {
        Surface::Plane { origin, normal } => (sub(p, scale(normal, dot(sub(p, origin), normal))), Some(normal), true, vec![]),
        Surface::Cylinder { axis, point, radius } => {
            let b = dot(axis, a);
            let w = sub(point, p);
            let q = if 1.0 - b * b < 1e-12 {
                add(point, scale(axis, -dot(w, axis)))
            } else {
                // the cylinder's axis point nearest the line
                let t = (b * dot(a, w) - dot(axis, w)) / (1.0 - b * b);
                add(point, scale(axis, t))
            };
            (q, Some(axis), true, vec![radius])
        }
        Surface::Cone { axis, apex, half_angle } => (apex, Some(axis), false, vec![half_angle]),
        Surface::Sphere { center, radius } => (center, None, false, vec![radius]),
        Surface::Torus { axis, center, major, minor } => (center, Some(axis), true, vec![major, minor]),
    };
    let w = sub(q, p);
    let z = dot(w, a);
    let rv = sub(w, scale(a, z));
    let r = norm(rv);
    let e_r = if r > len {
        scale(rv, 1.0 / r)
    } else {
        let d = d?;
        let perp = sub(d, scale(a, dot(d, a)));
        if norm(perp) < angle.det_sin() {
            return None;
        }
        normalize(perp)
    };
    let e_t = cross(a, e_r);
    Some(Placed { kind: s.kind(), shape, z, r: if r > len { r } else { 0.0 }, dir: d.map(|d| ([dot(d, a), dot(d, e_r), dot(d, e_t)], flip)) })
}

fn same_placed(x: &Placed, y: &Placed, len: f64, angle: f64) -> bool {
    if x.kind != y.kind || (x.z - y.z).abs() > len || (x.r - y.r).abs() > len {
        return false;
    }
    let shape_tol = if x.kind == Kind::Cone { angle } else { len };
    if x.shape.iter().zip(&y.shape).any(|(a, b)| (a - b).abs() > shape_tol) {
        return false;
    }
    match (x.dir, y.dir) {
        (None, None) => true,
        (Some((u, flip)), Some((v, _))) => {
            let close = |v: V3| (0..3).all(|i| (u[i] - v[i]).abs() <= angle);
            close(v) || (flip && close(neg(v)))
        }
        _ => false,
    }
}

/// Candidate axes: lines shared by the part's cylinders, cones and tori, largest families by area first.
fn copy_axes(groups: &[Group], mesh: &Mesh, len: f64, angle: f64) -> Vec<(V3, V3)> {
    let mut lines: Vec<(V3, V3, f64)> = Vec::new();
    for g in groups {
        let Some(f) = g.fit else { continue };
        let (axis, point) = match f.surface {
            Surface::Cylinder { axis, point, .. } => (axis, point),
            Surface::Cone { axis, apex, .. } => (axis, apex),
            Surface::Torus { axis, center, .. } => (axis, center),
            _ => continue,
        };
        let area: f64 = g.tris.iter().map(|&t| mesh.areas[t]).sum();
        let found = lines.iter_mut().find(|(a, p, _)| {
            let d = sub(point, *p);
            parallel(*a, axis, angle) && norm(sub(d, scale(*a, dot(d, *a)))) <= len
        });
        match found {
            Some(l) => l.2 += area,
            None => lines.push((normalize(axis), point, area)),
        }
    }
    let mut order: Vec<usize> = (0..lines.len()).collect();
    order.sort_by(|&i, &j| cmp_f64(lines[j].2, lines[i].2).then(i.cmp(&j)));
    order.into_iter().take(COPY_AXES).map(|i| (lines[i].0, lines[i].1)).collect()
}

/// Sets of typed groups that are copies of one surface round one of the part's axes.
fn copy_sets(groups: &[Group], mesh: &Mesh) -> Vec<Vec<usize>> {
    let (len, angle) = (COPY_LEN * mesh.diagonal, COPY_ANGLE);
    let mut sets = Vec::new();
    for (a, p) in copy_axes(groups, mesh, len, angle) {
        let placed: Vec<Option<Placed>> = groups.iter().map(|g| g.fit.and_then(|f| place(&f.surface, p, a, len, angle))).collect();
        let mut taken = vec![false; groups.len()];
        for i in 0..groups.len() {
            let Some(x) = &placed[i] else { continue };
            if taken[i] {
                continue;
            }
            let copies: Vec<usize> =
                (i..groups.len()).filter(|&j| !taken[j] && placed[j].as_ref().is_some_and(|y| same_placed(x, y, len, angle))).collect();
            if copies.len() >= COPIES_MIN {
                for &j in &copies {
                    taken[j] = true;
                }
                sets.push(copies);
            }
        }
    }
    sets
}

/// The simplest primitive that holds every vertex of `tris` within the tolerance of members of deviation `own`.
fn joint_fit(tris: &[usize], mesh: &Mesh, own: f64) -> Option<(Surface, f64)> {
    let tol = on_tol(own, mesh);
    Kind::ALL.into_iter().find_map(|k| {
        let f = fit_region_as(k, tris, mesh)?;
        let d = worst_distance(tris, mesh, &f.surface, tol);
        (d <= tol && faces_along(tris, mesh, &f.surface)).then_some((f.surface, d))
    })
}

/// Candidate surfaces: each group's fit, then each set of copies' joint fit.
fn candidates(mesh: &Mesh, groups: &[Group], watch: &Watch) -> Vec<Surface> {
    let mut out: Vec<Surface> = groups.iter().filter_map(|g| g.fit.map(|f| f.surface)).collect();
    let sets = copy_sets(groups, mesh);
    out.extend(
        par_map(sets.len(), |i| {
            if watch.cancelled() {
                return None;
            }
            let tris: Vec<usize> = sets[i].iter().flat_map(|&m| groups[m].tris.iter().copied()).collect();
            let own = sets[i].iter().map(|&m| groups[m].max_deviation).fold(0.0, f64::max);
            joint_fit(&tris, mesh, own).map(|(s, _)| s)
        })
        .into_iter()
        .flatten(),
    );
    out
}

/// A group of at most this many facets is a sliver: too few to pin its surface down by itself; and how many of a
/// neighbour's facets nearest it a sliver is fitted with.
const SLIVER_FACETS: usize = 4;
const SLIVER_REACH: usize = 64;

/// join_neighbours' candidates from slivers: a sliver's own fit is whatever its few facets happen to give (a cone's
/// strip with a few vertices inside a fillet's arc fits a torus no one else is on). A sliver of a richer type than a
/// curved neighbour, off the neighbour's own surface, holds what the neighbour's facets lack: vertices off it, so the
/// surface they share is that of the two together, of the sliver's type. (A plane neighbour is left out: a curved
/// strip off a plane is the ordinary crease between them, everywhere on a coarse curved part, and a plane's facets
/// that are a curve's chords are the fillet passes' (refine.rs).) For each such sliver and neighbour it
/// touches (`touching`, pairs), the fit of the sliver with the neighbour's facets nearest it (up to SLIVER_REACH,
/// grown from the sliver), when it holds both groups whole exactly (Mesh::exact).
fn sliver_candidates<'a>(
    mesh: &Mesh,
    groups: &[Group],
    owner: &[i64],
    touching: impl Iterator<Item = &'a (usize, usize)>,
    watch: &Watch,
) -> Vec<Surface> {
    let tol = mesh.exact();
    let pairs: Vec<(usize, usize)> = touching
        .flat_map(|&(a, b)| [(a, b), (b, a)])
        .filter(|&(a, b)| {
            groups[a].tris.len() <= SLIVER_FACETS
                && groups[a].kind.zip(groups[b].kind).is_some_and(|(ka, kb)| kb != Kind::Plane && ka as usize > kb as usize)
                && !groups[b].fit.is_some_and(|f| worst_distance(&groups[a].tris, mesh, &f.surface, tol) <= tol)
        })
        .collect();
    par_map(pairs.len(), |i| {
        if watch.cancelled() {
            return None;
        }
        let (a, b) = pairs[i];
        // the sliver and the neighbour's facets nearest it
        let mut near: Vec<usize> = groups[a].tris.clone();
        let mut seen: BTreeSet<usize> = near.iter().copied().collect();
        let mut k = 0;
        while k < near.len() && near.len() < groups[a].tris.len() + SLIVER_REACH {
            for e in &mesh.adjacency[near[k]] {
                if owner[e.neighbor] == b as i64 && seen.insert(e.neighbor) {
                    near.push(e.neighbor);
                }
            }
            k += 1;
        }
        groups[a]
            .kind
            .and_then(|k| fit_region_as(k, &near, mesh))
            .map(|f| f.surface)
            .filter(|s| worst_distance(&groups[a].tris, mesh, s, tol) <= tol && worst_distance(&groups[b].tris, mesh, s, tol) <= tol)
    })
    .into_iter()
    .flatten()
    .collect()
}

/// A group lies on a surface: every vertex within its tolerance (on_tol), every facet facing along it. A group whose
/// own fit is likely wrong (past deviation::doubt_rel) gets no tolerance from it: it lies on a surface only exactly (within the
/// tolerance, Mesh::exact), as a piece of a neighbour's face painted with the wrong type does. A group with every
/// vertex exactly on it may face along it as a coarse mesh does, whatever its type: the pieces of an octagonal hole
/// painted as tori and planes (00002498_000).
fn lies_on(g: &Group, s: &Surface, mesh: &Mesh) -> bool {
    let tol = if g.max_deviation > super::deviation::doubt_rel(mesh.on_rel) * mesh.diagonal { mesh.exact() } else { on_tol(g.max_deviation, mesh) };
    !g.tris.is_empty()
        && worst_distance(&g.tris, mesh, s, tol) <= tol
        && (faces_along(&g.tris, mesh, s)
            || ((g.kind == Some(s.kind()) || worst_distance(&g.tris, mesh, s, mesh.exact()) <= mesh.exact()) && faces_along_coarse(&g.tris, mesh, s)))
}

/// For each candidate, the groups lying on it: a flat face only where it is a chord of it (`Chords`).
fn holdings(mesh: &Mesh, groups: &[Group], candidates: &[Surface], watch: &Watch) -> Vec<Vec<usize>> {
    let chords = Chords::of(mesh, groups);
    par_map(candidates.len(), |c| {
        if watch.cancelled() {
            return Vec::new();
        }
        let s = &candidates[c];
        (0..groups.len()).filter(|&g| lies_on(&groups[g], s, mesh) && !chords.too_coarse(&groups[g], s, mesh)).collect()
    })
}

/// A flat face is no facet of a curved surface when it turns over WIDER times as far round it as any facet of the
/// part's own cylinders and cones does round its own, and stands over HIGHER times as far off it. A mesher steps round
/// by one angle, or keeps one chord height, for the whole part: the same angle gives the same turn at any radius, the
/// same height a smaller turn at a larger one. HIGHER leaves room for rounding to whole steps on a small hole.
const WIDER: f64 = 1.25;
const HIGHER: f64 = 2.0;

/// How coarsely the part's round faces are meshed: the most a facet turns round a cylinder or cone it is on (radians),
/// and the furthest one stands off it. The six flats of a nut have their corners on a cylinder too, about the axis of
/// its bore, but turn 60 degrees each where the bore's facets turn a few.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Chords {
    turn: f64,
    height: f64,
}

impl Chords {
    /// Of the cylinders and cones among `groups` that hold their own facets exactly, each of more than one flat's.
    pub(crate) fn of(mesh: &Mesh, groups: &[Group]) -> Chords {
        let mut most = Chords::default();
        for g in groups {
            let Some(s) = g.fit.map(|f| f.surface) else { continue };
            if matches!(s, Surface::Cylinder { .. } | Surface::Cone { .. }) && g.max_deviation <= mesh.exact() && g.tris.len() > 2 {
                let own = Chords::on(&g.tris, mesh, &s);
                most = Chords { turn: most.turn.max(own.turn), height: most.height.max(own.height) };
            }
        }
        most
    }

    /// Of `tris` on `s`.
    fn on(tris: &[usize], mesh: &Mesh, s: &Surface) -> Chords {
        let mut most = Chords::default();
        for &t in tris.iter().filter(|&&t| !mesh.degenerate[t]) {
            let p = [0, 1, 2].map(|k| mesh.corner(t, k));
            for (a, b) in [(p[0], p[1]), (p[1], p[2]), (p[2], p[0])] {
                most.turn = most.turn.max(dot(s.normal(a), s.normal(b)).clamp(-1.0, 1.0).det_acos());
                most.height = most.height.max(s.distance(scale(add(a, b), 0.5)).abs());
            }
        }
        most
    }

    /// Of the circles of the mesh round the axis of `s` that are not on `s`: the finest of them, for a part whose round
    /// faces are not found yet (a shaft and the round at its end can be one patch until it is split).
    fn round_axis_of(s: &Surface, mesh: &Mesh) -> Chords {
        let (axis, at) = match *s {
            Surface::Cylinder { axis, point, .. } => (axis, point),
            Surface::Cone { axis, apex, .. } => (axis, apex),
            _ => return Chords::default(),
        };
        let tol = mesh.exact();
        // a point's height along the axis, and the way out to it
        let place = |p: V3| {
            let d = sub(p, at);
            let h = dot(d, axis);
            (h, sub(d, scale(axis, h)))
        };
        let mut steps: Vec<Chords> = Vec::new();
        for t in (0..mesh.count).filter(|&t| !mesh.degenerate[t]) {
            for k in 0..3 {
                let (p, q) = (mesh.corner(t, k), mesh.corner(t, (k + 1) % 3));
                let ((h, u), (i, v)) = (place(p), place(q));
                let (r, w) = (norm(u), norm(v));
                if (h - i).abs() > tol || (r - w).abs() > tol || r <= tol || s.distance(p).abs() <= tol {
                    continue;
                }
                let turn = (dot(u, v) / (r * w)).clamp(-1.0, 1.0).det_acos();
                if turn > 0.0 {
                    steps.push(Chords { turn, height: r * (1.0 - (0.5 * turn).det_cos()) });
                }
            }
        }
        let finest = steps.iter().map(|c| c.turn).fold(f64::INFINITY, f64::min);
        let alike = steps.iter().filter(|c| c.turn <= WIDER * finest);
        alike.fold(Chords::default(), |most, c| Chords { turn: finest, height: most.height.max(c.height) })
    }

    /// Whether the flat face `g` is no facet of the cylinder or cone `s`: coarser both ways than the part's round faces
    /// are (WIDER, HIGHER), or than the circles round its axis where none is found yet. Never where there is nothing to
    /// tell by.
    pub(crate) fn too_coarse(&self, g: &Group, s: &Surface, mesh: &Mesh) -> bool {
        if g.kind != Some(Kind::Plane) || !matches!(s, Surface::Cylinder { .. } | Surface::Cone { .. }) {
            return false;
        }
        let part = if self.turn > 0.0 { *self } else { Chords::round_axis_of(s, mesh) };
        let own = Chords::on(&g.tris, mesh, s);
        part.turn > 0.0 && own.turn > WIDER * part.turn && own.height > (HIGHER * part.height).max(mesh.exact())
    }
}

/// The supergroups of a painted part (after join_neighbours: what is left are groups apart on one surface).
pub fn find_supergroups(mesh: &Mesh, groups: &[Group], watch: &Watch) -> Vec<SuperGroup> {
    let candidates = candidates(mesh, groups, watch);
    let holds = holdings(mesh, groups, &candidates, watch);
    let area: Vec<f64> = groups.iter().map(|g| g.tris.iter().map(|&t| mesh.areas[t]).sum()).collect();

    // the candidate holding the most area of the groups still free wins, then the next
    let mut free = vec![true; groups.len()];
    // candidates whose members split by verdict left fewer than two
    let mut used = vec![false; candidates.len()];
    let mut out: Vec<SuperGroup> = Vec::new();
    loop {
        if watch.cancelled() {
            break;
        }
        let mut best: Option<(f64, usize)> = None;
        for (c, h) in holds.iter().enumerate() {
            if watch.cancelled() {
                break;
            }
            if used[c] {
                continue;
            }
            let members: Vec<usize> = h.iter().copied().filter(|&g| free[g]).collect();
            if members.len() < 2 {
                continue;
            }
            let a: f64 = members.iter().map(|&g| area[g]).sum();
            if best.is_none_or(|(b, _)| a > b) {
                best = Some((a, c));
            }
        }
        let Some((_, c)) = best else { break };
        let mut members: Vec<usize> = holds[c].iter().copied().filter(|&g| free[g]).collect();
        let s0 = candidates[c];
        // the members' joint fit when it holds them as well, else the candidate itself
        let settle = |members: &[usize]| -> (Surface, f64) {
            let tris: Vec<usize> = members.iter().flat_map(|&g| groups[g].tris.iter().copied()).collect();
            let d0 = worst_distance(&tris, mesh, &s0, f64::INFINITY);
            match fit_region_as(s0.kind(), &tris, mesh) {
                Some(f) => {
                    let d = worst_distance(&tris, mesh, &f.surface, f64::INFINITY);
                    // as good for every member, and within each member's own tolerance
                    let holds_all = members.iter().all(|&g| {
                        let tol = on_tol(groups[g].max_deviation, mesh);
                        worst_distance(&groups[g].tris, mesh, &f.surface, tol) <= tol
                    });
                    if d <= d0 && holds_all && faces_along_coarse(&tris, mesh, &f.surface) { (f.surface, d) } else { (s0, d0) }
                }
                None => (s0, d0),
            }
        };
        let (mut surface, mut max_deviation) = settle(&members);
        // never doubtful members with members on the surface: those of the largest member's verdict stay
        let on = |g: usize, s: &Surface| worst_distance(&groups[g].tris, mesh, s, f64::INFINITY) <= mesh.exact();
        let Some(&lead) = members.iter().max_by(|&&a, &&b| area[a].total_cmp(&area[b]).then(b.cmp(&a))) else { break };
        let lead_on = on(lead, &surface);
        if members.iter().any(|&g| on(g, &surface) != lead_on) {
            members.retain(|&g| on(g, &surface) == lead_on);
            if members.len() < 2 {
                used[c] = true;
                continue;
            }
            (surface, max_deviation) = settle(&members);
        }
        for &g in &members {
            free[g] = false;
        }
        out.push(SuperGroup { id: 0, surface, max_deviation, members });
    }
    out.sort_by_key(|s| s.members[0]);
    for (id, s) in out.iter_mut().enumerate() {
        s.id = id;
    }
    out
}

/// JOINING, before supergroups. Neighbouring groups (sharing mesh edges below the surface type's crease) that one
/// surface holds are one face split in painting, and become one group carrying that surface. The surfaces tried are
/// the supergroups' candidates (each group's fit, and the joint fit of groups repeating round an axis), and a group
/// lies on one as a supergroup's member does. Neighbours join only with one verdict on the surface (on it with on
/// it, doubtful with doubtful): a group's verdict is its farthest corner's, and a doubtful neighbour must not take a
/// good face's area with it. The candidate whose joinable neighbours hold the most area joins them first, then the
/// next. Returns the groups, renumbered (a joined group takes its first member's place), with `owner` updated, and
/// how many groups were joined into another.
pub fn join_neighbours(mesh: &Mesh, groups: Vec<Group>, owner: &mut [i64], watch: &Watch) -> (Vec<Group>, usize) {
    let n = groups.len();
    // touching groups, with the steepest edge between them
    let mut steepest: std::collections::BTreeMap<(usize, usize), f64> = Default::default();
    for (a, g) in groups.iter().enumerate() {
        for &t in &g.tris {
            for e in &mesh.adjacency[t] {
                let o = owner[e.neighbor];
                if o >= 0 && o as usize != a {
                    let key = (a.min(o as usize), a.max(o as usize));
                    let s = steepest.entry(key).or_insert(0.0);
                    *s = s.max(e.angle);
                }
            }
        }
    }
    if steepest.is_empty() {
        return (groups, 0);
    }
    let area: Vec<f64> = groups.iter().map(|g| g.tris.iter().map(|&t| mesh.areas[t]).sum()).collect();
    let mut candidates = candidates(mesh, &groups, watch);
    candidates.extend(sliver_candidates(mesh, &groups, owner, steepest.keys(), watch));
    let holds = holdings(mesh, &groups, &candidates, watch);
    let class = |g: &Group, s: &Surface| {
        let d = worst_distance(&g.tris, mesh, s, f64::INFINITY) / mesh.diagonal;
        if d <= mesh.on_rel {
            0u8
        } else if d <= super::deviation::doubt_rel(mesh.on_rel) {
            1
        } else {
            2
        }
    };
    // the touching pieces (two groups or more) of the free groups a candidate holds
    let mut adj: Vec<Vec<(usize, f64)>> = vec![Vec::new(); n];
    for (&(a, b), &angle) in &steepest {
        adj[a].push((b, angle));
    }
    let mut bufs = PieceBufs::new(n);
    let mut pieces = |c: usize, free: &[bool]| -> Vec<Vec<usize>> {
        let s = candidates[c];
        let crease = super::grow::crease_for(mesh, s.kind());
        let members: Vec<usize> = holds[c].iter().copied().filter(|&g| free[g]).collect();
        if members.len() < 2 {
            return Vec::new();
        }
        touching_pieces(&members, &adj, crease, |g| class(&groups[g], &s), &mut bufs)
    };
    let mut free = vec![true; n];
    let mut joins: Vec<(Vec<usize>, Surface)> = Vec::new();
    loop {
        if watch.cancelled() {
            break;
        }
        let mut best: Option<(f64, usize, Vec<Vec<usize>>)> = None;
        for c in 0..candidates.len() {
            if watch.cancelled() {
                break;
            }
            let p = pieces(c, &free);
            let a: f64 = p.iter().flatten().map(|&g| area[g]).sum();
            if a > 0.0 && best.as_ref().is_none_or(|(b, _, _)| a > *b) {
                best = Some((a, c, p));
            }
        }
        let Some((_, c, p)) = best else { break };
        for piece in p {
            for &g in &piece {
                free[g] = false;
            }
            joins.push((piece, candidates[c]));
        }
    }
    if joins.is_empty() {
        return (groups, 0);
    }
    let joined = joins.iter().map(|(p, _)| p.len() - 1).sum();
    // each group's join (by its piece's first member)
    let mut join_of: Vec<Option<usize>> = vec![None; n];
    for (j, (piece, _)) in joins.iter().enumerate() {
        for &g in piece {
            join_of[g] = Some(j);
        }
    }
    let mut slots: Vec<Option<Group>> = groups.into_iter().map(Some).collect();
    let mut out = Vec::new();
    for r in 0..n {
        let mut g = match join_of[r] {
            None => match slots[r].take() {
                Some(g) => g,
                None => continue,
            },
            Some(j) if joins[j].0[0] != r => continue,
            Some(j) => {
                let (piece, candidate) = &joins[j];
                let members: Vec<Group> = piece.iter().filter_map(|&m| slots[m].take()).collect();
                let mut tris: Vec<usize> = members.iter().flat_map(|m| m.tris.iter().copied()).collect();
                tris.sort_unstable();
                // the joined group's own fit, of the candidate's type, when it holds the group at least as closely
                // and each member as a candidate must: the candidate only had to hold them within their tolerances
                let d0 = worst_distance(&tris, mesh, candidate, f64::INFINITY);
                let refit = fit_region_as(candidate.kind(), &tris, mesh)
                    .map(|f| f.surface)
                    .filter(|s| worst_distance(&tris, mesh, s, d0) <= d0 && members.iter().all(|m| lies_on(m, s, mesh)));
                let surface = &refit.unwrap_or(*candidate);
                let Some(largest) = members.iter().max_by_key(|m| m.tris.len()) else { continue };
                let (fit, max_deviation) = fit_on(&tris, mesh, surface);
                Group {
                    id: 0,
                    painted: largest.painted,
                    kind: Some(surface.kind()),
                    fit: Some(fit),
                    max_deviation,
                    typed_by: "joined: neighbours on one surface",
                    supergroup: None,
                    freeform: None,
                    tris,
                }
            }
        };
        g.id = out.len();
        for &t in &g.tris {
            owner[t] = g.id as i64;
        }
        out.push(g);
    }
    (out, joined)
}

/// Members of one supergroup that share an edge are one face: joined into the first of them, on the supergroup's
/// surface (outline smoothing, after the supergroups are found, can bring two members together). Groups are
/// renumbered, supergroups left with one member dissolved, `owner` follows. Returns how many groups were joined into
/// another.
pub fn join_touching_members(
    mesh: &Mesh,
    groups: Vec<Group>,
    supergroups: Vec<SuperGroup>,
    owner: &mut [i64],
) -> (Vec<Group>, Vec<SuperGroup>, usize) {
    let mut rep: Vec<usize> = (0..groups.len()).collect();
    for t in 0..mesh.count {
        for e in &mesh.adjacency[t] {
            let (a, b) = (owner[t], owner[e.neighbor]);
            if a < 0 || b < 0 || a == b {
                continue;
            }
            let (a, b) = (a as usize, b as usize);
            if groups[a].supergroup.is_some() && groups[a].supergroup == groups[b].supergroup {
                let (ra, rb) = (find(&mut rep, a), find(&mut rep, b));
                rep[ra.max(rb)] = ra.min(rb);
            }
        }
    }
    let roots: Vec<usize> = (0..groups.len()).map(|g| find(&mut rep, g)).collect();
    let joined = roots.iter().enumerate().filter(|&(g, &r)| g != r).count();
    if joined == 0 {
        return (groups, supergroups, 0);
    }
    let mut groups: Vec<Option<Group>> = groups.into_iter().map(Some).collect();
    for g in 0..groups.len() {
        let r = roots[g];
        if r != g {
            let moved = groups[g].take().map(|m| m.tris).unwrap_or_default();
            if let Some(into) = groups[r].as_mut() {
                into.tris.extend(moved);
            }
        }
    }
    // the groups that took others: on the supergroup's surface
    let took: BTreeSet<usize> = (0..roots.len()).filter(|&g| roots[g] != g).map(|g| roots[g]).collect();
    for &r in &took {
        let Some(g) = groups[r].as_mut() else { continue };
        let Some(surface) = g.supergroup.and_then(|s| supergroups.get(s)).map(|s| s.surface) else { continue };
        g.tris.sort_unstable();
        let (fit, max_deviation) = fit_on(&g.tris, mesh, &surface);
        g.kind = Some(surface.kind());
        g.fit = Some(fit);
        g.max_deviation = max_deviation;
        g.freeform = None;
        g.typed_by = "joined: touching members of one supergroup";
    }
    let mut groups: Vec<Group> = groups.into_iter().flatten().collect();
    let mut id = vec![usize::MAX; roots.len()];
    for (i, g) in groups.iter_mut().enumerate() {
        id[g.id] = i;
        g.id = i;
        for &t in &g.tris {
            owner[t] = i as i64;
        }
    }
    // supergroups keep their members still apart; one left is no supergroup
    let mut out: Vec<SuperGroup> = Vec::new();
    for mut sg in supergroups {
        let mut m: Vec<usize> = sg.members.iter().map(|&g| id[roots[g]]).collect();
        m.sort_unstable();
        m.dedup();
        sg.members = m;
        if sg.members.len() >= 2 {
            sg.id = out.len();
            out.push(sg);
        }
    }
    for g in groups.iter_mut() {
        g.supergroup = None;
    }
    for sg in &out {
        for &g in &sg.members {
            groups[g].supergroup = Some(sg.id);
        }
    }
    (groups, out, joined)
}

/// A given surface as the fit of `tris`, with its largest deviation.
pub(crate) fn fit_on(tris: &[usize], mesh: &Mesh, surface: &Surface) -> (Fit, f64) {
    let d = vertex_distances(tris, mesh, surface);
    let max_deviation = d.iter().copied().fold(0.0, f64::max);
    let residual = (d.iter().map(|x| x * x).sum::<f64>() / d.len().max(1) as f64).sqrt();
    let fit = Fit {
        surface: *surface,
        residual,
        score: f64::INFINITY,
        axis_cost: f64::INFINITY,
        start_only: false,
        rel_residual: residual / mesh.diagonal,
    };
    (fit, max_deviation)
}

/// Members of a supergroup take its surface (and so its type) as their own: one surface, one type, as an export
/// writes it. Membership already keeps each member's verdict (on_tol never passes its verdict's bar). Each member's
/// `supergroup` is set. Returns how many members changed surface.
pub fn adopt_shared(mesh: &Mesh, groups: &mut [Group], supergroups: &[SuperGroup]) -> usize {
    let mut adopted = 0;
    for sg in supergroups {
        for &m in &sg.members {
            let g = &mut groups[m];
            g.supergroup = Some(sg.id);
            let (fit, max_deviation) = fit_on(&g.tris, mesh, &sg.surface);
            g.fit = Some(fit);
            g.kind = Some(sg.surface.kind());
            g.max_deviation = max_deviation;
            g.typed_by = "shared: its supergroup's surface";
            adopted += 1;
        }
    }
    adopted
}

/// Distances of the distinct vertices of `tris` from `s`.
pub(crate) fn vertex_distances(tris: &[usize], mesh: &Mesh, s: &Surface) -> Vec<f64> {
    mesh.vertex_values(tris, |q| s.distance(q).abs())
}

/// Union-find root, with path compression.
fn find(parent: &mut [usize], i: usize) -> usize {
    let mut r = i;
    while parent[r] != r {
        r = parent[r];
    }
    let mut j = i;
    while parent[j] != r {
        let n = parent[j];
        parent[j] = r;
        j = n;
    }
    r
}

/// A group that is not one of the members being joined (touching_pieces' `cls` buffer).
const NOT_MEMBER: u8 = u8::MAX;

/// touching_pieces' buffers, indexed by group and reused across calls: union-find parents, and each member's verdict.
pub(crate) struct PieceBufs {
    rep: Vec<usize>,
    cls: Vec<u8>,
}

impl PieceBufs {
    pub(crate) fn new(n: usize) -> Self {
        PieceBufs { rep: (0..n).collect(), cls: vec![NOT_MEMBER; n] }
    }
}

#[cfg(test)]
thread_local!(pub(crate) static PROBES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });

/// The touching pieces (two groups or more) of `members` (ascending): groups joined by an edge below `crease` (`adj`:
/// each group's higher-numbered neighbours with the steepest edge) when their `class` is the same. Pieces ascend by
/// their lowest group, and list their groups ascending.
pub(crate) fn touching_pieces(
    members: &[usize],
    adj: &[Vec<(usize, f64)>],
    crease: f64,
    class: impl Fn(usize) -> u8,
    bufs: &mut PieceBufs,
) -> Vec<Vec<usize>> {
    for &g in members {
        bufs.rep[g] = g;
        bufs.cls[g] = class(g);
    }
    for &a in members {
        for &(b, angle) in &adj[a] {
            #[cfg(test)]
            PROBES.with(|p| p.set(p.get() + 1));
            if angle < crease && bufs.cls[b] == bufs.cls[a] {
                let (ra, rb) = (find(&mut bufs.rep, a), find(&mut bufs.rep, b));
                bufs.rep[ra.max(rb)] = ra.min(rb);
            }
        }
    }
    let mut by_root: std::collections::BTreeMap<usize, Vec<usize>> = Default::default();
    for &g in members {
        by_root.entry(find(&mut bufs.rep, g)).or_default().push(g);
        bufs.cls[g] = NOT_MEMBER;
    }
    by_root.into_values().filter(|p| p.len() >= 2).collect()
}

#[cfg(test)]
#[path = "supergroup_pieces_tests.rs"]
mod pieces_tests;
