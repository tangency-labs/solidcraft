//! Giving boundary facets back (not in the studio).
//!
//! Painting can end a group a strip too far: on gear40mm, 4 of 80 identical tooth flanks took one facet strip of
//! the neighbouring face along with them, and no surface fitted them any more. A group without an exact surface
//! (none within the tolerance (Mesh::exact)) gives back the facets on its boundary that a neighbour's surface holds
//! as closely as its own facets (every vertex within that, or the bar; the facet facing along it), up to LAYERS
//! deep; when what is left then fits one surface exactly, the facets go to that neighbour and the group takes the
//! surface. A group its exact neighbours' surfaces cover entirely is given away to them (on gallery part
//! 00006241_002, two pieces of a cylinder with a few facets of their fillet's edge, painted as spheres).

use super::fit::fit_region_as;
use super::geom::*;
use super::mesh::{Mesh, exact_key};
use super::paint::Group;
use super::par::par_map;
use super::supergroup::{faces_along_coarse, fit_on, holds, worst_distance};
use super::surface::{Kind, Surface};
use super::watch::Watch;
use cad_geom::bands::{self, RunKind, chord, half_step, half_turn, rise, turn_rising_alike, two_circles};
use cad_geom::det::DetMath;
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};

/// How many facets deep a group gives back from its boundary.
const LAYERS: usize = 2;
/// A group gives back at most this share of its facets: more is a different group, not a boundary fix.
const AT_MOST: f64 = 0.25;

/// The simplest surface of `kinds` holding `tris` within `tol`, every facet facing along it.
fn holding(tris: &[usize], mesh: &Mesh, tol: f64, kinds: &[Kind]) -> Option<Surface> {
    kinds.iter().find_map(|&k| {
        let s = fit_region_as(k, tris, mesh)?.surface;
        holds(tris, mesh, &s, tol).then_some(s)
    })
}

/// A group's surface holds facet t: every vertex within `near`, the facet facing along it. The surface is its
/// analytic fit or, without one, its fitted freeform surface (an extrusion); a group with neither holds nothing.
fn holds_facet(g: &Group, t: usize, mesh: &Mesh, near: f64) -> bool {
    if let Some(fit) = g.fit {
        return holds(&[t], mesh, &fit.surface, near);
    }
    let Some(s) = g.freeform.as_ref().and_then(|f| f.surface.as_ref()) else {
        return false;
    };
    let cos = super::grow::tolerances(mesh).1;
    let sin = (1.0 - cos * cos).max(0.0).sqrt();
    (mesh.degenerate[t] || s.faces_along(mesh.normals[t], sin)) && (0..3).all(|k| s.distance(mesh.corner(t, k)) <= near)
}

/// The groups but the empty ones, numbered in order, with `owner` following.
fn renumber(groups: &mut Vec<Group>, owner: &mut [i64]) {
    groups.retain(|g| !g.tris.is_empty());
    for (id, g) in groups.iter_mut().enumerate() {
        g.id = id;
        for &t in &g.tris {
            owner[t] = id as i64;
        }
    }
}

/// A group has a surface: an analytic fit, or a fitted freeform surface.
fn has_surface(g: &Group) -> bool {
    g.fit.is_some() || g.freeform.as_ref().is_some_and(|f| f.surface.is_some())
}

/// The facets of group `gi` its neighbours' surfaces spread over from its boundary, up to `layers` deep, each with
/// the neighbour taking it: a facet on a neighbour's surface (every vertex within that neighbour's own deviation, or
/// the exact bar; facing along it), next to that neighbour or to a facet already going to it. With `exact_only`,
/// only neighbours on an exact surface spread.
fn spread(mesh: &Mesh, groups: &[Group], owner: &[i64], gi: usize, layers: usize, exact_only: bool) -> BTreeMap<usize, usize> {
    let tol = mesh.exact();
    let mut give: BTreeMap<usize, usize> = BTreeMap::new();
    for _ in 0..layers {
        let mut next: Vec<(usize, usize)> = Vec::new();
        for &t in &groups[gi].tris {
            if give.contains_key(&t) {
                continue;
            }
            for e in &mesh.adjacency[t] {
                let n = e.neighbor;
                let h = if owner[n] == gi as i64 {
                    match give.get(&n) {
                        Some(&h) => h,
                        None => continue,
                    }
                } else if owner[n] >= 0 {
                    owner[n] as usize
                } else {
                    continue;
                };
                let hg = &groups[h];
                if !has_surface(hg) || (exact_only && !(hg.max_deviation <= tol)) {
                    continue;
                }
                // as close as the neighbour's own facets (at least the exact bar)
                let near = tol.max(hg.max_deviation);
                if holds_facet(hg, t, mesh, near) {
                    next.push((t, h));
                    break;
                }
            }
        }
        if next.is_empty() {
            break;
        }
        give.extend(next);
    }
    give
}

/// Moves facets to the neighbours taking them, refitting each neighbour's deviation on its own surface.
fn hand_over(mesh: &Mesh, groups: &mut [Group], owner: &mut [i64], give: &BTreeMap<usize, usize>) {
    let mut touched: Vec<usize> = Vec::new();
    for (&t, &h) in give {
        groups[h].tris.push(t);
        owner[t] = h as i64;
        touched.push(h);
    }
    touched.sort_unstable();
    touched.dedup();
    for h in touched {
        let hg = &mut groups[h];
        hg.tris.sort_unstable();
        if let Some(f) = hg.fit {
            let (fit, max_deviation) = fit_on(&hg.tris, mesh, &f.surface);
            hg.fit = Some(fit);
            hg.max_deviation = max_deviation;
        } else if let Some(s) = hg.freeform.as_ref().and_then(|f| f.surface.as_ref()) {
            hg.max_deviation =
                hg.tris.iter().flat_map(|&t| (0..3).map(move |k| (t, k))).map(|(t, k)| s.distance(mesh.corner(t, k))).fold(0.0, f64::max);
        }
    }
}

/// Gives facets of groups without an exact surface back to the neighbours they lie on: all of a group when its
/// exact neighbours' surfaces spread over the whole of it (a piece of a cylinder and its fillet's edge, painted as
/// a sphere), or its boundary facets up to LAYERS deep when what is left then fits one surface exactly. A
/// neighbour's surface is its analytic fit or its fitted freeform surface (run again once the freeform forms are
/// fitted, an extrusion takes back what a flank took of it). Without `dissolve`, no group is given away entirely,
/// and groups in a supergroup keep their facets: ids stay as they are. Returns the groups (a group given away
/// entirely gone, the rest renumbered) and how many groups were refined. `owner` follows.
pub fn give_back(mesh: &Mesh, mut groups: Vec<Group>, owner: &mut [i64], dissolve: bool, watch: &Watch) -> (Vec<Group>, usize) {
    let tol = mesh.exact();
    let exact = |g: &Group| has_surface(g) && g.max_deviation <= tol;
    let mut refined = 0;
    for gi in 0..groups.len() {
        if watch.cancelled() {
            break;
        }
        if exact(&groups[gi]) || groups[gi].tris.is_empty() || (!dissolve && groups[gi].supergroup.is_some()) {
            continue;
        }
        let all = spread(mesh, &groups, owner, gi, usize::MAX, true);
        if dissolve && all.len() == groups[gi].tris.len() {
            hand_over(mesh, &mut groups, owner, &all);
            groups[gi].tris.clear();
            refined += 1;
            continue;
        }
        if groups[gi].tris.len() < 4 {
            continue;
        }
        let give = spread(mesh, &groups, owner, gi, LAYERS, false);
        if give.is_empty() || give.len() as f64 > AT_MOST * groups[gi].tris.len() as f64 {
            continue;
        }
        let rest: Vec<usize> = groups[gi].tris.iter().copied().filter(|t| !give.contains_key(t)).collect();
        let Some(surface) = holding(&rest, mesh, tol, &Kind::ALL) else {
            continue;
        };
        let (fit, max_deviation) = fit_on(&rest, mesh, &surface);
        let g = &mut groups[gi];
        g.tris = rest;
        g.kind = Some(surface.kind());
        g.fit = Some(fit);
        g.max_deviation = max_deviation;
        g.freeform = None;
        g.typed_by = "refined: boundary facets given to the neighbours they lie on";
        hand_over(mesh, &mut groups, owner, &give);
        refined += 1;
    }
    renumber(&mut groups, owner);
    (groups, refined)
}

/// A sliver (at most validate::SLIVER facets) whose every vertex lies on a larger neighbour's exact analytic
/// surface joins that neighbour, when its facets face along that surface within twice growth's angle tolerance. A
/// coarse mesh's chord facet at a cylinder's end (00009988_002: a 30 degree chord, its corners on the cylinder, its
/// normal 15.0 degrees off it) misses the usual facing check by a hair and stays a one-facet plane; a flat cap facet
/// with its corners on the rim faces 90 degrees off and stays out. Returns the groups (renumbered) and how many
/// slivers joined a neighbour. `owner` follows.
pub fn adopt_slivers(mesh: &Mesh, mut groups: Vec<Group>, owner: &mut [i64], watch: &Watch) -> (Vec<Group>, usize) {
    use super::supergroup::worst_distance;
    let tol = mesh.exact();
    let cos = (2.0 * super::grow::tolerances(mesh).1.det_acos()).det_cos();
    let mut adopted = 0;
    for gi in 0..groups.len() {
        if watch.cancelled() {
            break;
        }
        let n = groups[gi].tris.len();
        if n == 0 || n > super::validate::SLIVER {
            continue;
        }
        let near = next_to(mesh, owner, &groups[gi].tris, gi);
        let tris = &groups[gi].tris;
        let best = near
            .into_iter()
            .filter_map(|h| {
                let hg = &groups[h];
                let fit = hg.fit?;
                if hg.tris.len() <= n || !(hg.max_deviation <= tol) {
                    return None;
                }
                let d = worst_distance(tris, mesh, &fit.surface, tol);
                let facing = tris.iter().all(|&t| mesh.degenerate[t] || dot(mesh.normals[t], fit.surface.normal(mesh.centroids[t])).abs() >= cos);
                (d <= tol && facing).then_some((d, h))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let Some((_, h)) = best else { continue };
        let Some(surface) = groups[h].fit.map(|f| f.surface) else { continue };
        let moved = std::mem::take(&mut groups[gi].tris);
        let hg = &mut groups[h];
        hg.tris.extend(&moved);
        hg.tris.sort_unstable();
        let (fit, max_deviation) = fit_on(&hg.tris, mesh, &surface);
        hg.fit = Some(fit);
        hg.max_deviation = max_deviation;
        for &t in &moved {
            owner[t] = h as i64;
        }
        adopted += 1;
    }
    renumber(&mut groups, owner);
    (groups, adopted)
}

/// Every group takes the simplest type holding it exactly (every vertex within the tolerance (Mesh::exact), every
/// facet facing along it), of a plausible size when its own is, when that is simpler than its own: a piece of a
/// cylinder painted on its own can fit a torus closely too, and then never joins the rest of its cylinder. Returns
/// how many groups changed type.
pub fn simplest_types(mesh: &Mesh, groups: &mut [Group], watch: &Watch) -> usize {
    let tol = mesh.exact();
    let found = par_map(groups.len(), |i| {
        if watch.cancelled() {
            return None;
        }
        let g = &groups[i];
        let own = g.kind?.rank();
        // a supergroup's members keep its surface's type
        if own == 0 || g.tris.len() < 3 || g.supergroup.is_some() {
            return None;
        }
        // of a plausible size (implausible) when its own is: a narrow strip of a surface is held by a simpler one
        // wider than the part too, tilted and further off. A group already on a surface that large (a real arc wider
        // than the part) may still take a simpler one
        let at = mesh.centroids[g.tris[0]];
        let plausible_own = g.fit.is_some_and(|f| !implausible(&f.surface, at, mesh.diagonal));
        Kind::ALL[..own].iter().find_map(|&k| {
            let s = fit_region_as(k, &g.tris, mesh)?.surface;
            (holds(&g.tris, mesh, &s, tol) && !(plausible_own && implausible(&s, at, mesh.diagonal))).then_some(s)
        })
    });
    let mut changed = 0;
    for (g, s) in groups.iter_mut().zip(found) {
        let Some(s) = s else { continue };
        let (fit, max_deviation) = fit_on(&g.tris, mesh, &s);
        g.kind = Some(s.kind());
        g.fit = Some(fit);
        g.max_deviation = max_deviation;
        g.typed_by = "simplest: the simplest type holding it exactly";
        changed += 1;
    }
    changed
}

/// The triangles between the middles of the sides of `tris`, as a mesh of their own.
fn middles(tris: &[usize], mesh: &Mesh) -> Option<Mesh> {
    let middle = |t: usize, k: usize| scale(add(mesh.corner(t, k), mesh.corner(t, (k + 1) % 3)), 0.5);
    Mesh::new(tris.iter().flat_map(|&t| (0..3).flat_map(move |k| middle(t, k))).collect()).ok()
}

/// Every group on a sphere whose facets cut across it (the middle of a side further off than the tolerance
/// (Mesh::exact)) takes the cylinder or cone that holds its vertices and lies much nearer between them. A band of
/// facets between two circles round one axis (a frustum meshed with one row) has every vertex on a sphere as
/// exactly as on the cone its straight sides run along; only between the vertices are the two apart. Two bands
/// taken as spheres made a solid that failed the check. This may give a cone whose apex is far off
/// (plausible_types keeps such a cone too, having no simpler type for it).
///
/// On a mesh with few steps round the axis the middles of the steps lie as far inside the cone as inside the sphere,
/// so there the height of the arc between the two circles tells (row_beside_round), and the group is typed
/// ALSO_ONE_ROUND for the conversion to say: such a row fits a ball's zone as well. Returns how many groups changed
/// type.
pub fn ruled_bands(mesh: &Mesh, groups: &mut [Group]) -> usize {
    let tol = mesh.exact();
    let found = par_map(groups.len(), |i| {
        let g = &groups[i];
        let round = g.fit?.surface;
        if g.supergroup.is_some() || !matches!(round, Surface::Sphere { .. }) {
            return None;
        }
        let between = middles(&g.tris, mesh)?;
        let all: Vec<usize> = (0..between.count).collect();
        let far = worst_distance(&all, &between, &round, f64::INFINITY);
        if far <= tol {
            return None;
        }
        [Kind::Cylinder, Kind::Cone].into_iter().find_map(|k| {
            let s = fit_region_as(k, &g.tris, mesh)?.surface;
            if !holds(&g.tris, mesh, &s, tol) {
                return None;
            }
            if 2.0 * worst_distance(&all, &between, &s, f64::INFINITY) < far {
                return Some((s, "ruled band: its facets lie along it, not across a sphere"));
            }
            row_beside_round(&g.tris, mesh, &s, &round).then_some((s, ALSO_ONE_ROUND))
        })
    });
    let mut changed = 0;
    for (g, found) in groups.iter_mut().zip(found) {
        let Some((s, typed_by)) = found else { continue };
        let (fit, max_deviation) = fit_on(&g.tris, mesh, &s);
        g.kind = Some(s.kind());
        g.fit = Some(fit);
        g.max_deviation = max_deviation;
        g.typed_by = typed_by;
        changed += 1;
    }
    changed
}

/// How ruled_bands types a band only the height of the arc shows to be no zone of a ball: its corners are on that
/// ball too, so the mesh does not say which it was.
pub(crate) const ALSO_ONE_ROUND: &str = "one band, also on a sphere: a cylinder or cone";

/// Whether `tris`, held by the cylinder or cone `ruled` and the sphere `round` alike, are one row of facets between two
/// circles round the axis of `ruled`, and the arc of `round` between those circles stands off the row by more than the
/// tolerance (Mesh::exact). Not when a facet beside them leads on along `round`: they are one row of a ball then.
fn row_beside_round(tris: &[usize], mesh: &Mesh, ruled: &Surface, round: &Surface) -> bool {
    let tol = mesh.exact();
    let Surface::Sphere { radius, .. } = *round else { return false };
    let (origin, axis) = match *ruled {
        Surface::Cylinder { axis, point, .. } => (point, axis),
        Surface::Cone { axis, apex, .. } => (apex, axis),
        Surface::Plane { .. } | Surface::Sphere { .. } | Surface::Torus { .. } => return false,
    };
    let facet = |t: usize| [0, 1, 2].map(|k| mesh.corner(t, k));
    let Some(circles) = two_circles(tris.iter().flat_map(|&t| facet(t)), origin, axis, tol) else { return false };
    let own: BTreeSet<usize> = tris.iter().copied().collect();
    // a facet of a flat end has its corners on the row's own circle, or on the axis off the sphere
    let goes_on = tris.iter().flat_map(|&t| &mesh.adjacency[t]).map(|e| e.neighbor).filter(|t| !own.contains(t)).any(|t| {
        worst_distance(&[t], mesh, round, tol) <= tol && two_circles(tris.iter().flat_map(|&t| facet(t)).chain(facet(t)), origin, axis, tol).is_none()
    });
    rise(half_turn(circles, radius), radius) > tol && !goes_on
}

/// A surface no CAD face of the part is likely on: a radius past the part's diagonal (a cylinder, a sphere, either
/// radius of a torus) or a cone's apex further than that from `at`. Fitted to a few facets or to a coarse mesh, a
/// torus or cone can bend that little and hold them closely: 00002498_000's octagonal holes of radius 6.35, painted
/// as tori of radii 1360 and 1354.
fn implausible(s: &Surface, at: V3, diagonal: f64) -> bool {
    match *s {
        Surface::Plane { .. } => false,
        Surface::Cylinder { radius, .. } | Surface::Sphere { radius, .. } => radius > diagonal,
        Surface::Torus { major, minor, .. } => major > diagonal || minor > diagonal,
        Surface::Cone { apex, .. } => norm(sub(apex, at)) > diagonal,
    }
}

/// Every group on an implausible surface takes the simplest plausible type, simpler than its own, holding it within the tolerance
/// (Mesh::exact), its facets facing along it as a coarse mesh of it does, though the implausible one held it
/// closer: a cylinder of the hole's radius rather than a torus of a thousand. Only types change, no facet moves.
/// Groups in a supergroup keep its surface. Returns how many groups changed type.
pub fn plausible_types(mesh: &Mesh, groups: &mut [Group]) -> usize {
    use super::supergroup::{faces_along_coarse, worst_distance};
    let tol = mesh.exact();
    let found = par_map(groups.len(), |i| {
        let g = &groups[i];
        let fit = g.fit?;
        if g.supergroup.is_some() || g.tris.len() < 3 {
            return None;
        }
        let at = mesh.centroids[g.tris[0]];
        if !implausible(&fit.surface, at, mesh.diagonal) {
            return None;
        }
        // only a simpler type: a real arc may be wider than the part (00008022_013: cylinders of radius 228 on a
        // diagonal of 211), and no torus is a better account of it
        Kind::ALL[..fit.surface.kind().rank()].iter().find_map(|&k| {
            let s = fit_region_as(k, &g.tris, mesh)?.surface;
            (!implausible(&s, at, mesh.diagonal) && worst_distance(&g.tris, mesh, &s, tol) <= tol && faces_along_coarse(&g.tris, mesh, &s))
                .then_some(s)
        })
    });
    let mut changed = 0;
    for (g, s) in groups.iter_mut().zip(found) {
        let Some(s) = s else { continue };
        let (fit, max_deviation) = fit_on(&g.tris, mesh, &s);
        g.kind = Some(s.kind());
        g.fit = Some(fit);
        g.max_deviation = max_deviation;
        g.typed_by = "plausible: the simplest type of a plausible size holding it";
        changed += 1;
    }
    changed
}

/// How much more one row of facets must turn than the other for the three circles bounding them to be no sign of a
/// sphere or torus: a CAD program's mesher steps evenly along an arc.
const UNEVEN: f64 = 1.25;

/// How many steps round the axis the longer row must turn more than, for uneven rows to be two bands. A mesher with
/// equal steps both ways makes no row longer than one step, but leaves a short last row where a plane cuts a ball or
/// ring, so uneven rows alone show nothing there; twice leaves room for steps along the arc coarser than round. Rows
/// within it stay the sphere, cones among them; on a torus Rows::cut_short asks whether a whole row could be so long.
const STEPS_ROUND: f64 = 2.0;

/// The same as UNEVEN for a torus that is no sphere. Three circles round one axis are on a sphere only by a rare
/// chance, but always on some torus, so a torus through them says nothing by itself: rows that differ by more than
/// this, and by more than the tolerance leaves open, are no arc divided evenly.
const UNEVEN_RING: f64 = 1.05;

/// How part_uneven_bands types two bands whose corners are on the sphere or torus too, so the mesh does not say which
/// it was.
pub(crate) const ALSO_ROUND: &str = "uneven bands, also on one sphere or torus: two cylinders or cones";

/// How part_uneven_bands types a sphere or torus it leaves whole though its two rows may as well be two bands: it stands off
/// the middles of the facets' sides, which the conversion has to say.
pub(crate) const ALSO_BANDS: &str = "a sphere or torus in two rows, which may be two cylinders or cones";

/// How part_uneven_bands types a sphere or torus it leaves whole because the mesh shows that its two uneven rows are one
/// round (made_round).
const MADE_ROUND: &str = "a sphere or torus in two uneven rows, as the mesh shows";

/// How part_uneven_bands and round_beside_bands type a sphere or torus they leave as facets.
const UNDECIDED: &str = "undecided: a round goes on past a band read with it";

/// The corners of each of `tris`.
fn facets<'a>(tris: &'a [usize], mesh: &'a Mesh) -> impl Iterator<Item = [V3; 3]> + 'a {
    tris.iter().map(move |&t| [0, 1, 2].map(|k| mesh.corner(t, k)))
}

/// The furthest the middle of a side of `tris` is from `s`.
pub(crate) fn middle_off(tris: &[usize], mesh: &Mesh, s: &Surface) -> f64 {
    bands::middle_off(facets(tris, mesh), &s.analytic())
}

/// The line a cylinder, cone or torus is round: a point on it and its direction.
fn line_round(s: &Surface) -> Option<(V3, V3)> {
    match *s {
        Surface::Cylinder { axis, point, .. } => Some((point, axis)),
        Surface::Cone { axis, apex, .. } => Some((apex, axis)),
        Surface::Torus { axis, center, .. } => Some((center, axis)),
        Surface::Plane { .. } | Surface::Sphere { .. } => None,
    }
}

/// Edges that bend less than this (degrees) are inside one flat face.
const FLAT_EDGE: f64 = 0.5;
/// A flat face stands this many times further off a curved surface than that one's own facets do, or it may be one of
/// them. The flat that closes a ball at its pole, a step wide each way, stands twice as far off as the ball's rows.
const FLAT_OFF: f64 = 2.5;

/// The flat pieces of `tris`, each with how far it stands off `s`, the nearest first.
fn flat_pieces(tris: &[usize], mesh: &Mesh, s: &Surface) -> Vec<(f64, Vec<usize>)> {
    let mut left: BTreeSet<usize> = tris.iter().copied().collect();
    let mut parts = Vec::new();
    while let Some(first) = left.pop_first() {
        let mut part = vec![first];
        let mut i = 0;
        while let Some(&t) = part.get(i) {
            i += 1;
            part.extend(mesh.adjacency[t].iter().filter(|e| e.angle < FLAT_EDGE && left.remove(&e.neighbor)).map(|e| e.neighbor));
        }
        part.sort_unstable();
        let off = middle_off(&part, mesh, s);
        parts.push((off, part));
    }
    parts.sort_by(|a, b| a.0.total_cmp(&b.0));
    parts
}

/// The facets of `parts` together.
fn together(parts: Vec<(f64, Vec<usize>)>) -> Vec<usize> {
    let mut tris: Vec<usize> = parts.into_iter().flat_map(|(_, part)| part).collect();
    tris.sort_unstable();
    tris
}

/// A flat piece as a face; None for the two triangles of a row's step.
fn flat_face(part: &[usize], mesh: &Mesh) -> Option<Band> {
    (part.len() > 2).then(|| holding(part, mesh, mesh.exact(), &[Kind::Plane])).flatten().map(|plane| (part.to_vec(), plane))
}

/// The corners of `part` are all on one circle round the axis of `s`, a surface no facet reaches across the axis of: a
/// cylinder, a cone, or a ring about a circle. (A ball has facets at its poles, and so has a ring about a point.)
fn across_the_axis(part: &[usize], mesh: &Mesh, s: &Surface) -> bool {
    let tol = mesh.exact();
    let about_a_point = matches!(*s, Surface::Torus { major, .. } if major.abs() <= tol);
    line_round(s).filter(|_| !about_a_point).is_some_and(|(origin, axis)| {
        // the point on the axis is one circle, so the corners are on one other
        two_circles(facets(part, mesh).flatten().chain([origin]), origin, axis, tol).is_some()
    })
}

/// The flat faces among `tris`, whose corners are on the curved surface `s` though they stand far off it, and the rest.
fn flats_on(tris: &[usize], mesh: &Mesh, s: &Surface) -> Option<(Vec<Band>, Vec<usize>)> {
    let tol = mesh.exact();
    if middle_off(tris, mesh, s) <= tol {
        return None;
    }
    let (mut flats, mut parts) = (Vec::new(), Vec::new());
    for (off, part) in flat_pieces(tris, mesh, s) {
        match flat_face(&part, mesh).filter(|_| off > tol && across_the_axis(&part, mesh, s)) {
            Some(flat) => flats.push(flat),
            None => parts.push((off, part)),
        }
    }
    // the surface's own facets stand about alike off it: past the first gap, each is a flat face, or none is
    if let Some(gap) = parts.windows(2).position(|w| w[1].0 > tol && w[1].0 > FLAT_OFF * w[0].0) {
        let far: Option<Vec<Band>> = parts.iter().skip(gap + 1).map(|(_, part)| flat_face(part, mesh)).collect();
        if let Some(far) = far {
            flats.extend(far);
            parts.truncate(gap + 1);
        }
    }
    (!flats.is_empty() && !parts.is_empty()).then(|| (flats, together(parts)))
}

/// `tris`, on the cone or cylinder `s`, without the flat ends among them.
pub(crate) fn without_flat_ends(tris: &[usize], mesh: &Mesh, s: &Surface) -> Vec<usize> {
    flats_on(tris, mesh, s).map_or_else(|| tris.to_vec(), |(_, rest)| rest)
}

/// As flats_on, where the other facets stand far off `s` as well: a long wall does, off the ball or ring through its
/// circles. So every flat face counts, but only where the rest is one row (one_row) or two uneven ones (rows_on_round),
/// so that `s` is not their surface: a coarse ball with a flat at its pole has more rows, or even ones.
fn flats_beside_rows(tris: &[usize], mesh: &Mesh, s: &Surface) -> Option<(Vec<Band>, Vec<usize>)> {
    let tol = mesh.exact();
    if tube_radius(s).is_none() || middle_off(tris, mesh, s) <= tol {
        return None;
    }
    let (mut flats, mut parts) = (Vec::new(), Vec::new());
    for (off, part) in flat_pieces(tris, mesh, s) {
        match flat_face(&part, mesh).filter(|_| off > tol) {
            Some(flat) => flats.push(flat),
            None => parts.push((off, part)),
        }
    }
    if flats.is_empty() || parts.is_empty() {
        return None;
    }
    let rest = together(parts);
    let uneven = || rows_on_round(&rest, mesh, s).is_some_and(|rows| rows.off_round(tol));
    (one_row(&rest, mesh, s).is_some() || uneven()).then_some((flats, rest))
}

/// The cone, ball or ring a group is on; None for one on another surface or none, or in a supergroup, which keeps its
/// surface.
fn bent(g: &Group) -> Option<Surface> {
    let s = g.fit?.surface;
    let bends = matches!(s, Surface::Cone { .. } | Surface::Sphere { .. } | Surface::Torus { .. });
    (bends && g.supergroup.is_none() && !g.tris.is_empty()).then_some(s)
}

/// The thin triangles at the rim of a flat end hardly stand off the round beside it, so the round can hold a few while
/// the rest of the end is a plane already. Facets that go on flat from a plane beside them, on it and off their own
/// group's surface, are given to it. Returns the groups that gave some. `owner` follows.
pub fn end_slivers(mesh: &Mesh, groups: &mut Vec<Group>, owner: &mut [i64]) -> Vec<usize> {
    let tol = mesh.exact();
    let mut gave = Vec::new();
    for gi in 0..groups.len() {
        let Some(s) = groups.get(gi).and_then(bent) else { continue };
        if middle_off(&groups[gi].tris, mesh, &s) <= tol {
            continue;
        }
        let (mut rest, mut given) = (Vec::new(), BTreeMap::<usize, Vec<usize>>::new());
        for (off, part) in flat_pieces(&groups[gi].tris, mesh, &s) {
            let plane = |t: usize| {
                let on = |h: &usize| {
                    groups.get(*h).is_some_and(|g| {
                        let plane = g.fit.map(|f| f.surface).filter(|p| matches!(p, Surface::Plane { .. }));
                        g.supergroup.is_none() && plane.is_some_and(|p| holds(&part, mesh, &p, tol))
                    })
                };
                mesh.adjacency[t].iter().filter(|e| e.angle < FLAT_EDGE).filter_map(|e| usize::try_from(owner[e.neighbor]).ok()).find(on)
            };
            match part.iter().find_map(|&t| plane(t)).filter(|_| off > tol) {
                Some(h) => given.entry(h).or_default().extend(part),
                None => rest.push((off, part)),
            }
        }
        if given.is_empty() || rest.is_empty() {
            continue;
        }
        given.insert(gi, together(rest));
        for (h, mut tris) in given {
            let g = &groups[h];
            let (Some(on), painted, typed_by) = (g.fit.map(|f| f.surface), g.painted, g.typed_by) else { continue };
            if h != gi {
                tris.extend(&g.tris);
                tris.sort_unstable();
            }
            put_face(mesh, groups, owner, h, (tris, on), painted, typed_by);
        }
        gave.push(gi);
    }
    gave
}

/// A FLAT END IS NO CONE'S. All corners of a flat end are on the circle where the row beside it ends, so the cone, ball
/// or ring of that row holds them, however the end is cut into triangles; as one face the two would run on to a point.
/// A flat face across the axis of such a group, or much further off its surface than its other facets (flats_on), or
/// one that closes rows that are not on that surface either (flats_beside_rows), becomes a group of its own. Groups in a
/// supergroup keep its surface. Returns the groups that gave one, with those they came apart into. `owner` follows.
pub fn flat_ends(mesh: &Mesh, groups: &mut Vec<Group>, owner: &mut [i64]) -> Vec<usize> {
    let found = par_map(groups.len(), |i| {
        let g = &groups[i];
        let s = bent(g)?;
        let (flats, rest) = flats_on(&g.tris, mesh, &s).or_else(|| flats_beside_rows(&g.tris, mesh, &s))?;
        Some((s, flats, rest))
    });
    let mut gave = Vec::new();
    for (gi, found) in found.into_iter().enumerate() {
        let Some((s, flats, rest)) = found else { continue };
        let (painted, typed_by) = (groups[gi].painted, groups[gi].typed_by);
        for (k, part) in mesh.parts(&rest).into_iter().enumerate() {
            let id = if k == 0 { gi } else { groups.len() };
            put_face(mesh, groups, owner, id, (part, s), painted, typed_by);
            gave.push(id);
        }
        for flat in flats {
            put_face(mesh, groups, owner, groups.len(), flat, Some(Kind::Plane), "flat: far off the surface through its rim");
        }
    }
    gave
}

/// The plane, cylinder or cone that `tris`, on a sphere or a ring, are one row of facets of: their
/// corners are on two circles round its axis, and it runs much nearer to them than the sphere, which misses them by
/// more than the tolerance.
fn one_row(tris: &[usize], mesh: &Mesh, sphere: &Surface) -> Option<Surface> {
    let tol = mesh.exact();
    let far = middle_off(tris, mesh, sphere);
    if far <= tol {
        return None;
    }
    [Kind::Plane, Kind::Cylinder, Kind::Cone].into_iter().find_map(|k| {
        let s = fit_region_as(k, tris, mesh)?.surface;
        let row = match line_round(&s) {
            Some((origin, axis)) => two_circles(facets(tris, mesh).flatten(), origin, axis, tol).is_some() && determined(mesh, tris, &s, &[], tol),
            None => true,
        };
        (row && holds(tris, mesh, &s, tol) && 2.0 * middle_off(tris, mesh, &s) < far).then_some(s)
    })
}

/// ONE ROW IS NO BALL. Any two circles round one axis lie on a sphere, so the corners of a single row of facets do,
/// whatever it is a row of; and a few facets of a long wall pin a sphere down where they leave a cone's axis open, or
/// its apex further off than is plausible. A ring without a hole is held no better, nor is one with a hole, unless a face
/// beside the row runs on smoothly from it (runs_smoothly_into), as beside a fillet. Groups on one such surface, touching
/// or in one supergroup, are taken together: where all of them are one row (one_row), they take the plane, cylinder or
/// cone it lies along, those that touch as one group. Where there are other rows of the ball, it stands. Groups given
/// away are left empty and leave their supergroup, for the caller to drop. Returns how many rows were found. `owner`
/// follows.
pub fn single_rows(mesh: &Mesh, groups: &mut [Group], owner: &mut [i64]) -> usize {
    let tol = mesh.exact();
    // a ring without a hole is a ball too, to the rounding of the corners when its middle is a point
    let round = |gi: usize, s: &Surface| match *s {
        Surface::Sphere { .. } => true,
        Surface::Torus { major, minor, .. } => major < minor || !runs_smoothly_into(gi, mesh, groups, owner, s),
        Surface::Plane { .. } | Surface::Cylinder { .. } | Surface::Cone { .. } => false,
    };
    let on_round: Vec<Option<Surface>> =
        groups.iter().enumerate().map(|(gi, g)| g.fit.map(|f| f.surface).filter(|s| !g.tris.is_empty() && round(gi, s))).collect();
    let mut done = vec![false; groups.len()];
    let mut sets: Vec<(Vec<usize>, Surface)> = Vec::new();
    for gi in 0..groups.len() {
        let Some(s) = on_round[gi].filter(|_| !done[gi]) else { continue };
        done[gi] = true;
        let mut set = vec![gi];
        let mut i = 0;
        while let Some(&g) = set.get(i) {
            i += 1;
            let family = (0..groups.len()).filter(|&h| groups[g].supergroup.is_some() && groups[h].supergroup == groups[g].supergroup);
            for h in next_to(mesh, owner, &groups[g].tris, g).into_iter().chain(family) {
                if !done[h] && on_round[h].is_some() && worst_distance(&groups[h].tris, mesh, &s, tol) <= tol {
                    done[h] = true;
                    set.push(h);
                }
            }
        }
        set.sort_unstable();
        sets.push((set, s));
    }
    let found = par_map(sets.len(), |i| {
        let (set, s) = &sets[i];
        let mut tris: Vec<usize> = set.iter().flat_map(|&g| groups[g].tris.iter().copied()).collect();
        tris.sort_unstable();
        one_row(&tris, mesh, s).filter(|_| mesh.parts(&tris).len() <= set.len()).map(|straight| (tris, straight))
    });
    let mut rows = 0;
    for ((set, _), row) in sets.iter().zip(found) {
        let Some((tris, s)) = row else { continue };
        for &h in set {
            groups[h].tris.clear();
            groups[h].supergroup = None;
        }
        // a slot across the row leaves it in parts, each a face
        for (part, &h) in mesh.parts(&tris).into_iter().zip(set) {
            for &t in &part {
                owner[t] = h as i64;
            }
            let (fit, max_deviation) = fit_on(&part, mesh, &s);
            let g = &mut groups[h];
            (g.tris, g.kind, g.fit, g.max_deviation) = (part, Some(s.kind()), Some(fit), max_deviation);
            g.typed_by = "one row of facets: straight, not a ball or ring";
        }
        rows += 1;
    }
    rows
}

/// `tris` in the parts that are joined other than across its sharpest edges.
fn parted_at_sharpest(tris: &[usize], mesh: &Mesh) -> Vec<Vec<usize>> {
    let mut left: BTreeSet<usize> = tris.iter().copied().collect();
    let sharpest = tris.iter().flat_map(|&t| &mesh.adjacency[t]).filter(|e| left.contains(&e.neighbor)).fold(0.0, |most, e| e.angle.max(most));
    let mut parts = Vec::new();
    while let Some(first) = left.pop_first() {
        let mut part = vec![first];
        let mut i = 0;
        while let Some(&t) = part.get(i) {
            i += 1;
            for e in &mesh.adjacency[t] {
                // the edges of one rim bend alike, to the rounding of their corners
                if e.angle < 0.9 * sharpest && left.remove(&e.neighbor) {
                    part.push(e.neighbor);
                }
            }
        }
        part.sort_unstable();
        parts.push(part);
    }
    parts
}

/// The line through the middle of one of the rims of `tris`, square to it. None where a rim meets itself, or runs round
/// nothing.
fn rim_line(tris: &[usize], mesh: &Mesh) -> Option<(V3, V3)> {
    let sides = || tris.iter().flat_map(|&t| [0, 1, 2].map(|k| (mesh.corner(t, k), mesh.corner(t, (k + 1) % 3))));
    let inside: BTreeSet<_> = sides().map(|(p, q)| (exact_key(q), exact_key(p))).collect();
    let mut from: BTreeMap<[u64; 3], (V3, V3)> = BTreeMap::new();
    for (p, q) in sides().filter(|&(p, q)| !inside.contains(&(exact_key(p), exact_key(q)))) {
        if from.insert(exact_key(p), (p, q)).is_some() {
            return None;
        }
    }
    let (_, (start, mut next)) = from.pop_first()?;
    let mut rim = vec![start];
    while exact_key(next) != exact_key(start) {
        rim.push(next);
        next = from.remove(&exact_key(next))?.1;
    }
    let middle = scale(rim.iter().fold([0.0; 3], |sum, &p| add(sum, p)), 1.0 / rim.len() as f64);
    let on = rim.iter().skip(1).chain([&start]);
    let square = rim.iter().zip(on).fold([0.0; 3], |sum, (&p, &q)| add(sum, cross(sub(p, middle), sub(q, middle))));
    let length = norm(square);
    (length > 0.0).then(|| (middle, scale(square, 1.0 / length)))
}

/// A band of facets between two circles round one axis, and the cylinder or cone it lies along.
type Band = (Vec<usize>, Surface);

/// Two rows of facets on one sphere or torus, and the cylinder or cone each lies along (rows_on_round).
struct Rows {
    bands: [Band; 2],
    /// The two circles each row is between.
    circles: [[(f64, f64); 2]; 2],
    /// Half the turn of each row round the arc, the longer first.
    turns: [f64; 2],
    /// The radius of that arc: the sphere's, or the torus's tube.
    radius: f64,
    /// The arc is a torus's, and the torus is no sphere within the tolerance.
    ring: bool,
    /// Half the coarsest step round the axis.
    step: f64,
    /// The row past one of the two turns as far as it does about one centre: those two are a round in equal rows, and
    /// the other is what it runs into.
    goes_on: bool,
}

impl Rows {
    /// The two rows turn so unequally that no mesher dividing the arc evenly made them.
    fn uneven(&self, tol: f64) -> bool {
        let [long, short] = self.turns;
        long > UNEVEN * short || (self.ring && long > UNEVEN_RING * short && chord(long, self.radius) - chord(short, self.radius) > 2.0 * tol)
    }

    /// The longer row may be a whole row of an evenly stepping mesh, and the other the rest of one, cut short by a
    /// plane. A whole row turns no more than STEPS_ROUND steps round. On a torus the mesh round the axis says more:
    /// a mesher steps by an angle, and makes the row one step, or by the height of its chords, and makes it the
    /// turn that stands as far off its chord as the step round does off its own. A row shorter than both is no
    /// whole row, nor is one longer than a step and than STEPS_ROUND times that turn. Lengths are compared to
    /// twice the tolerance, each end of a chord being held to its circle within it.
    fn cut_short(&self, tol: f64) -> bool {
        let [long, _] = self.turns;
        if long > STEPS_ROUND * self.step {
            return false;
        }
        if !self.ring {
            return true;
        }
        let (least, most) = self.circles.iter().flatten().fold((f64::INFINITY, 0.0_f64), |(least, most), &(_, r)| (least.min(r), most.max(r)));
        let alike = |at: f64| turn_rising_alike(self.step, at, self.radius);
        let shortest = self.step.min(alike(least));
        let longest = self.step.max(STEPS_ROUND * alike(most)).min(std::f64::consts::FRAC_PI_2);
        let length = chord(long, self.radius);
        length >= chord(shortest, self.radius) - 2.0 * tol && length <= chord(longest, self.radius) + 2.0 * tol
    }

    /// Each row turns about as far round the arc as the mesh's steps do round the axis, as a mesher that keeps one angle
    /// has them.
    fn as_the_steps(&self) -> bool {
        self.turns.iter().all(|turn| turn.max(self.step) <= AS_FAR * turn.min(self.step))
    }

    /// On a sphere, the longer row turns just as far as the mesh's steps do round the axis: a ball meshed by one angle
    /// both ways, whose other row a plane cuts short.
    fn a_step_and_a_rest(&self) -> bool {
        let long = self.turns[0];
        !self.ring && long.max(self.step) <= UNEVEN_RING * long.min(self.step)
    }

    /// They are not the arc through their three circles, but two bands, or a round and what it runs into (goes_on).
    fn off_round(&self, tol: f64) -> bool {
        self.uneven(tol) && !self.cut_short(tol)
    }
}

/// `tris`, on the sphere or torus `round`, as two rows of facets round one axis, each between two circles, lying along
/// a cylinder or cone, while the arc of `round` stands off the longer by more than the tolerance. Any three circles
/// round one axis lie on a torus as exactly as on the cones between them.
fn rows_on_round(tris: &[usize], mesh: &Mesh, round: &Surface) -> Option<Rows> {
    let tol = mesh.exact();
    let radius = tube_radius(round)?;
    let ring = match *round {
        Surface::Torus { axis, center, major, .. } if major.abs() > tol => Some((center, axis)),
        _ => None,
    };
    let far = middle_off(tris, mesh, round);
    if !(far > tol && radius > 0.0) {
        return None;
    }
    // on a mesh with few steps round, the steps bend more than the rim between the rows, so the sharpest edges are not
    // the rim's: there the circles round the torus's axis tell the rows, and on a sphere those round its rim's
    let at_sharpest = <[Vec<usize>; 2]>::try_from(parted_at_sharpest(tris, mesh)).ok();
    let by_circles = ring
        .or_else(|| at_sharpest.is_none().then(|| rim_line(tris, mesh)).flatten())
        .and_then(|(center, axis)| bands::two_rows(facets(tris, mesh), center, axis, tol))
        .map(|rows| rows.map(|row| row.into_iter().filter_map(|i| tris.get(i).copied()).collect::<Vec<usize>>()));
    [at_sharpest, by_circles].into_iter().flatten().find_map(|[a, b]| {
        let along = |part: &[usize]| {
            [Kind::Cylinder, Kind::Cone].into_iter().find_map(|k| {
                let s = fit_region_as(k, part, mesh)?.surface;
                holds(part, mesh, &s, tol).then_some(s)
            })
        };
        let (on_a, on_b) = (along(&a)?, along(&b)?);
        let (origin, axis) = line_round(&on_a)?;
        let circles = |part: &[usize]| two_circles(facets(part, mesh).flatten(), origin, axis, tol);
        let (circles_a, circles_b) = (circles(&a)?, circles(&b)?);
        // how far round the arc each row turns (half of it), from its chord
        let (turn_a, turn_b) = (half_turn(circles_a, radius), half_turn(circles_b, radius));
        let turns = [turn_a.max(turn_b), turn_a.min(turn_b)];
        // a coarse step round the axis puts the middles of its sides as far inside a cone as inside the round, so the
        // arc's own height tells; on a sphere, so do two bands that both lie much nearer than it
        let nearer = || ring.is_none() && [(&a, &on_a), (&b, &on_b)].into_iter().all(|(part, s)| 2.0 * middle_off(part, mesh, s) < far);
        if !(rise(turns[0], radius) > tol) && !nearer() {
            return None;
        }
        let step = half_step(facets(tris, mesh), origin, axis, tol)?;
        let own: BTreeSet<usize> = tris.iter().copied().collect();
        let goes_on = [(&a, circles_a), (&b, circles_b)].into_iter().any(|(part, circles)| {
            let past = part.iter().flat_map(|&t| &mesh.adjacency[t]).filter(|e| !own.contains(&e.neighbor));
            bands::turns_on_alike(circles, past.map(|e| [0, 1, 2].map(|k| mesh.corner(e.neighbor, k))), origin, axis, tol)
        });
        Some(Rows { bands: [(a, on_a), (b, on_b)], circles: [circles_a, circles_b], turns, radius, ring: ring.is_some(), step, goes_on })
    })
}

/// The radius of a sphere, or of a torus's tube; None for the other surfaces.
fn tube_radius(s: &Surface) -> Option<f64> {
    match *s {
        Surface::Sphere { radius, .. } => Some(radius),
        Surface::Torus { minor, .. } => Some(minor),
        Surface::Plane { .. } | Surface::Cylinder { .. } | Surface::Cone { .. } => None,
    }
}

/// A group whose surface can't be told: its facets are left as they are, each a flat face, which the conversion says.
pub fn leave_as_facets(g: &mut Group) {
    (g.kind, g.fit, g.max_deviation, g.freeform, g.typed_by) = (None, None, f64::NAN, None, UNDECIDED);
}

/// Whether group `gi`, on the sphere or torus `round`, may as well be two bands, though nothing says that they are
/// (Rows::off_round): any three circles round one axis are on some torus, so two rows that turn alike may be two equally
/// long bands, and now and then the three are on a sphere too, within the tolerance. They are taken for a round without
/// a word where they turn as far as the mesh's steps round the axis do (Rows::as_the_steps), or where a face beside them
/// runs on smoothly from it (runs_smoothly_into), as a shaft does from the round at its end. A sphere with a row up to
/// its pole is left out, bands meeting there square to the axis only by chance, and so are one whose longer row is a
/// step of the mesh (Rows::a_step_and_a_rest) and a round that goes on.
fn may_be_bands(gi: usize, mesh: &Mesh, groups: &[Group], owner: &[i64], round: &Surface) -> bool {
    let tris = &groups[gi].tris;
    let Some(at) = tris.first().map(|&t| mesh.centroids[t]) else { return false };
    rows_on_round(tris, mesh, round).is_some_and(|rows| {
        let told = rows.uneven(mesh.exact()) || implausible(round, at, mesh.diagonal);
        let to_pole = !rows.ring && rows.circles.iter().flatten().any(|&(_, r)| r <= mesh.exact());
        !to_pole
            && !rows.goes_on
            && !rows.a_step_and_a_rest()
            && (told || !rows.as_the_steps() && !runs_smoothly_into(gi, mesh, groups, owner, round))
    })
}

/// Angles that differ by no more than this many times are one angle of a mesher's.
const AS_FAR: f64 = 1.1;

/// Two surfaces that bend less than this (degrees) where they meet run smoothly into each other.
const SMOOTH: f64 = 2.0;

/// Whether `round`, the surface of group `gi`, runs smoothly into that of a group beside it.
fn runs_smoothly_into(gi: usize, mesh: &Mesh, groups: &[Group], owner: &[i64], round: &Surface) -> bool {
    let least = SMOOTH.to_radians().det_cos();
    groups[gi].tris.iter().any(|&t| {
        mesh.adjacency[t].iter().any(|e| {
            let beside = usize::try_from(owner[e.neighbor]).ok().filter(|&h| h != gi).and_then(|h| groups.get(h));
            let Some(s) = beside.and_then(|g| g.fit).map(|f| f.surface) else { return false };
            let past = [0, 1, 2].map(|k| mesh.corner(e.neighbor, k));
            let shared: Vec<V3> = [0, 1, 2].map(|k| mesh.corner(t, k)).into_iter().filter(|p| past.contains(p)).collect();
            shared.len() == 2 && shared.iter().all(|&p| dot(round.normal(p), s.normal(p)).abs() >= least)
        })
    })
}

/// The mesh shows that two uneven bands are one round after all: their three circles are on one ball centred on
/// their axis, or on the round that goes on smoothly from the face beside them. Three circles are always on some
/// torus, but on one of those two only when they were made so. For that the corners are held to the finest
/// tolerance there is, not the one typed: within a coarse one, cones pass for either. Not when one of the bands is
/// straight along the axis: that is a pin with a tapered end, whose circles are on one ball at many whole sizes,
/// while a row of a round is straight only when it lies evenly about the widest place.
fn made_round(mesh: &Mesh, groups: &[Group], owner: &[i64], [(a, on_a), (b, _)]: &[Band; 2]) -> bool {
    let fine = same_circle(mesh);
    let Some((origin, axis)) = line_round(on_a) else { return false };
    let circles = |part: &[usize]| two_circles(facets(part, mesh).flatten(), origin, axis, fine);
    let (Some(circles_a), Some(circles_b)) = (circles(a), circles(b)) else { return false };
    let [first, middle, last] = bands::in_a_row(circles_a, circles_b);
    if [first, last].iter().any(|end| (end.1 - middle.1).abs() <= fine) {
        return false;
    }
    if bands::off_ball([first, middle, last]).is_some_and(|off| off <= fine) {
        return true;
    }
    let own: BTreeSet<usize> = a.iter().chain(b).copied().collect();
    // a face folded back over the band does not go on into it
    let mut beside = own.iter().flat_map(|&t| &mesh.adjacency[t]).filter(|e| e.angle < 90.0 && !own.contains(&e.neighbor));
    beside.any(|e| {
        let group = owner.get(e.neighbor).and_then(|&o| usize::try_from(o).ok()).and_then(|o| groups.get(o));
        let Some(face) = group.and_then(|g| g.fit).map(|f| f.surface) else { return false };
        let facet = [0, 1, 2].map(|k| mesh.corner(e.neighbor, k));
        [[first, middle, last], [last, middle, first]].into_iter().any(|round| {
            bands::rim_normal(facet, round[0], |q| face.normal(q), origin, axis, fine)
                .and_then(|normal| bands::off_smooth_round(round, normal))
                .is_some_and(|off| off <= fine)
        })
    })
}

/// What part_uneven_bands makes of a sphere or torus.
enum Reading {
    /// The two bands it is.
    Bands([Band; 2]),
    /// The torus it was, which may as well be two bands.
    AlsoBands,
    /// The sphere or torus it was, as the mesh shows.
    Round,
    /// Neither: a round goes on past one of the bands.
    Undecided,
}

/// Every sphere or torus that is two bands of a cylinder or cone (rows_on_round) becomes those two faces: painting
/// takes two bands as one group where their rim bends less than it takes for a crease, and the arc through their
/// three circles can stand far out from both. Not when a round goes on past one of them (Rows::goes_on): then the
/// sphere or torus is the wrong one, two cones are too, and round_beside_bands could not read the round, so the
/// facets are left as they are. Nor where the mesh shows they are one round after all (made_round): it stands, with
/// nothing to say. Groups in a supergroup keep its surface. Returns how many groups were parted. Where the sphere or
/// torus holds the corners too, the two are typed ALSO_ROUND, and a torus left whole that may as well be two bands
/// ALSO_BANDS. `owner` follows.
pub fn part_uneven_bands(mesh: &Mesh, groups: &mut Vec<Group>, owner: &mut [i64]) -> usize {
    let found = par_map(groups.len(), |i| {
        let g = &groups[i];
        if g.supergroup.is_some() {
            return None;
        }
        let round = g.fit?.surface;
        match rows_on_round(&g.tris, mesh, &round).filter(|rows| rows.off_round(mesh.exact())) {
            Some(rows) if rows.goes_on => Some(Reading::Undecided),
            Some(rows) if made_round(mesh, groups, owner, &rows.bands) => Some(Reading::Round),
            Some(rows) => Some(Reading::Bands(rows.bands)),
            None => may_be_bands(i, mesh, groups, owner, &round).then_some(Reading::AlsoBands),
        }
    });
    let mut parted = 0;
    for (gi, reading) in found.into_iter().enumerate() {
        let bands = match reading {
            Some(Reading::Bands(bands)) => bands,
            Some(Reading::AlsoBands) => {
                groups[gi].typed_by = ALSO_BANDS;
                continue;
            }
            Some(Reading::Round) => {
                groups[gi].typed_by = MADE_ROUND;
                continue;
            }
            Some(Reading::Undecided) => {
                leave_as_facets(&mut groups[gi]);
                continue;
            }
            None => continue,
        };
        put_bands(mesh, groups, owner, gi, bands);
        parted += 1;
    }
    parted
}

/// The faces with every round that part_uneven_bands kept because the mesh shows it (made_round) as its two bands after
/// all, for a caller whose kernel does not build the round: a mesh that converted as cones still does, and the
/// conversion says so. None when it kept none.
pub fn without_made_rounds(mesh: &Mesh, groups: &[Group], owner: &[i64]) -> Option<(Vec<Group>, Vec<i64>)> {
    let made: Vec<usize> = (0..groups.len()).filter(|&i| groups[i].typed_by == MADE_ROUND).collect();
    if made.is_empty() {
        return None;
    }
    let (mut groups, mut owner) = (groups.to_vec(), owner.to_vec());
    for gi in made {
        let rows = groups[gi].fit.and_then(|f| rows_on_round(&groups[gi].tris, mesh, &f.surface));
        if let Some(rows) = rows {
            put_bands(mesh, &mut groups, &mut owner, gi, rows.bands);
        }
    }
    Some((groups, owner))
}

/// Group `gi`, on a sphere or torus, as its two bands: the first takes its place, the second is added. `owner` follows.
fn put_bands(mesh: &Mesh, groups: &mut Vec<Group>, owner: &mut [i64], gi: usize, bands: [Band; 2]) {
    let painted = groups[gi].painted;
    let round = groups[gi].fit.is_some_and(|f| worst_distance(&groups[gi].tris, mesh, &f.surface, mesh.exact()) <= mesh.exact());
    let typed_by = if round { ALSO_ROUND } else { "uneven bands: two cylinders or cones, not the arc through their three circles" };
    for (k, (tris, s)) in bands.into_iter().enumerate() {
        let id = if k == 0 { gi } else { groups.len() };
        put_face(mesh, groups, owner, id, (tris, s), painted, typed_by);
    }
}

/// `band` as group `id` (a group there is replaced, one past the last is added). `owner` follows.
fn put_face(mesh: &Mesh, groups: &mut Vec<Group>, owner: &mut [i64], id: usize, band: Band, painted: Option<Kind>, typed_by: &'static str) {
    let (tris, s) = band;
    let (fit, max_deviation) = fit_on(&tris, mesh, &s);
    for &t in &tris {
        owner[t] = id as i64;
    }
    let group = Group { id, tris, painted, kind: Some(s.kind()), fit: Some(fit), max_deviation, typed_by, supergroup: None, freeform: None };
    match groups.get_mut(id) {
        Some(g) => *g = group,
        None => groups.push(group),
    }
}

/// How far apart two circles of a mesh are two (model units): the mesh's own precision, not the tolerance, which a small
/// round's rows can be narrower than.
fn same_circle(mesh: &Mesh) -> f64 {
    super::deviation::PREFLIGHT_DEV * mesh.diagonal
}

/// The sphere or torus a group is on; None for one on another surface or none, or in a supergroup, which keeps its
/// surface.
fn ring(g: &Group) -> Option<Surface> {
    let s = g.fit?.surface;
    (g.supergroup.is_none() && !g.tris.is_empty() && matches!(s, Surface::Sphere { .. } | Surface::Torus { .. })).then_some(s)
}

/// At most this many of a sphere's parts are fitted to find the axis its rows are round.
const PARTS_TRIED: usize = 4;

/// The line `tris`, on the sphere or torus `round`, are rows of facets round: the torus's own, or that of a cylinder or
/// cone one of the rows lies along (a sphere has none, and one read from two faces may not hold its corners), or an
/// adjacent face's axis or plane normal through a sphere's centre when a coarse mesh's steps round bend more than its
/// seams.
fn stacked_round(mesh: &Mesh, groups: &[Group], owner: &[i64], gi: usize, round: &Surface) -> Option<(V3, V3)> {
    let tris = &groups[gi].tris;
    let rows = |&(origin, axis): &(V3, V3)| bands::stack(facets(tris, mesh), origin, axis, same_circle(mesh)).is_some();
    if let Some(line) = line_round(round).filter(rows) {
        return Some(line);
    }
    if let Some(line) = parted_at_sharpest(tris, mesh).iter().take(PARTS_TRIED).find_map(|part| {
        [Kind::Cylinder, Kind::Cone].into_iter().find_map(|k| {
            let s = fit_region_as(k, part, mesh)?.surface;
            line_round(&s).filter(|_| holds(part, mesh, &s, mesh.exact())).filter(rows)
        })
    }) {
        return Some(line);
    }
    let Surface::Sphere { center, .. } = *round else { return None };
    next_to(mesh, owner, tris, gi).into_iter().find_map(|h| {
        let s = groups.get(h)?.fit?.surface;
        let line = match s {
            Surface::Plane { normal, .. } => (center, normal),
            _ => line_round(&s)?,
        };
        rows(&line).then_some(line)
    })
}

/// What a sphere or torus is once the rows of facets beside it are read with its own.
enum Beside {
    /// The faces that the facets of these groups are, its own first.
    Faces(Vec<usize>, Vec<Band>),
    /// It is three rows or more turning unevenly on it, each a face, though it holds their corners too.
    Uneven(Vec<Band>),
    /// A round goes on past it, and no surfaces hold the rows.
    Undecided,
}

/// Group `gi`, on a sphere or torus, and the groups beside it that its rows (round `line`) go on in, as the faces they
/// are; None where its surface stands.
fn rounds_beside(mesh: &Mesh, groups: &[Group], owner: &[i64], gi: usize, line: (V3, V3)) -> Option<Beside> {
    let (origin, axis) = line;
    let (tol, same) = (mesh.exact(), same_circle(mesh));
    let g = &groups[gi];
    let round = ring(g)?;
    let radius = tube_radius(&round)?;
    let own = bands::stack(facets(&g.tris, mesh), origin, axis, same)?;
    let alone = bands::runs(&own.circles, same)?;
    let exact = worst_distance(&g.tris, mesh, &round, tol) <= tol;
    // one round by itself; with a flat end; holding a round and more
    let whole = alone.len() == 1;
    let closed = !whole && alone.iter().any(|r| r.kind == RunKind::End);
    let holds_round = !whole && alone.iter().any(|r| r.rows.len() > 1);
    let row_turn = |row: usize| own.circles.get(row).zip(own.circles.get(row + 1)).map_or(0.0, |(&a, &b)| half_turn([a, b], radius));
    // a straight band much longer than the round's own rows, standing more than the tolerance off
    // `round`, is a face of its own (e.g. a shaft's foot whose two end circles happen to lie on
    // the ball), never a cut-short end row of the round
    let round_turn = alone.iter().filter(|r| r.kind == RunKind::Round).flat_map(|r| r.rows.clone()).map(&row_turn).fold(0.0_f64, f64::max);
    let long_band = round_turn > 0.0
        && alone
            .iter()
            .filter(|r| r.kind == RunKind::Straight)
            .flat_map(|r| r.rows.clone())
            .map(&row_turn)
            .any(|t| t > UNEVEN * round_turn && rise(t, radius) > tol);
    // it holds its corners and is a mesher's rows on it, the last ones perhaps cut short: it stands
    if exact && !whole && !closed && holds_round && !long_band {
        return None;
    }
    let turns = || own.circles.windows(2).map(|w| half_turn([w[0], w[1]], radius));
    let long = turns().fold(0.0, f64::max);
    let fine = half_step(facets(&g.tris, mesh), origin, axis, tol).is_some_and(|step| long <= STEPS_ROUND * step);
    let settled = exact && whole;
    // a shaft with a row at each end alike has its four circles on one torus, as any two bands have their three
    let uneven = exact && !closed && !fine && alone.len() > 2 && long > UNEVEN * turns().fold(f64::INFINITY, f64::min);

    // the facets with those of group h, when a run of rows goes on from one into the other
    let with = |tris: &[usize], h: usize| -> Option<Vec<usize>> {
        let hg = &groups[h];
        if hg.supergroup.is_some() || hg.tris.is_empty() {
            return None;
        }
        let mut all = tris.to_vec();
        all.extend(&hg.tris);
        let stack = bands::stack(facets(&all, mesh), origin, axis, same)?;
        let runs = bands::runs(&stack.circles, same)?;
        let runs_of = |rows: &[usize]| -> BTreeSet<usize> { rows.iter().filter_map(|row| runs.iter().position(|r| r.rows.contains(row))).collect() };
        let (mine, theirs) = stack.row_of.split_at(tris.len());
        let (mine, theirs) = (runs_of(mine), runs_of(theirs));
        // one round takes no straight row in; it takes in whole groups only, or one that is itself a sphere or torus
        // read from several faces, which is then taken apart whole
        let goes_on = mine.intersection(&theirs).any(|&r| !settled || runs[r].kind == RunKind::Round);
        let whole_group = theirs.len() == 1 || ring(hg).is_some();
        // rows this fine are a mesher's on one round, not a shaft and the first row of another
        let cuts = settled && fine && mine.len() > 1;
        (goes_on && whole_group && !cuts).then_some(all)
    };
    let (mut members, mut tris) = (vec![gi], g.tris.clone());
    let mut refused: BTreeSet<usize> = BTreeSet::new();
    loop {
        let mut more = None;
        for h in next_to(mesh, owner, &tris, gi) {
            if members.contains(&h) || refused.contains(&h) {
                continue;
            }
            match with(&tris, h) {
                Some(all) => {
                    more = Some((h, all));
                    break;
                }
                None => {
                    refused.insert(h);
                }
            }
        }
        let Some((h, all)) = more else { break };
        members.push(h);
        tris = all;
    }
    // nothing beside it goes on: a flat end is still a face of its own, and so is what a round it does not hold runs into
    if members.len() == 1 && !closed && !uneven && !long_band && (exact || !holds_round) {
        return None;
    }

    let stack = bands::stack(facets(&tris, mesh), origin, axis, same)?;
    let runs = bands::runs(&stack.circles, same)?;
    let faces: Option<Vec<Band>> = runs
        .iter()
        .map(|run| {
            let mut of_run: Vec<usize> = tris.iter().zip(&stack.row_of).filter(|&(_, row)| run.rows.contains(row)).map(|(&t, _)| t).collect();
            of_run.sort_unstable();
            let at = mesh.centroids[*of_run.first()?];
            let circles = run.circles(&stack.circles);
            let surfaces = if run.kind == RunKind::Round {
                bands::round_surfaces(circles, origin, axis, tol)
            } else {
                [Some(bands::straight_surface([*circles.first()?, *circles.last()?], origin, axis, tol)), None]
            };
            let s = surfaces.into_iter().flatten().map(Surface::of).find(|s| {
                worst_distance(&of_run, mesh, s, tol) <= tol
                    && faces_along_coarse(&of_run, mesh, s)
                    && !(run.kind == RunKind::Round && implausible(s, at, mesh.diagonal))
            })?;
            Some((of_run, s))
        })
        .collect();
    match faces {
        Some(faces) if uneven && members.len() == 1 => Some(Beside::Uneven(faces)),
        Some(faces) => Some(Beside::Faces(members, faces)),
        None if members.len() > 1 && !settled => Some(Beside::Undecided),
        None => None,
    }
}

/// A ROUND AND WHAT IT RUNS INTO. The rim between a shaft and the first row of the round at its end bends half as much
/// as the round's own rows do, so painting takes the two as one group, and the sphere or torus through their three
/// circles holds every corner though it stands far out from the shaft; the round's last row and the flat end past it
/// are taken as one in the same way (three circles, one of them the end's centre). The row next to such a
/// group tells: rows that turn by equal angles about one centre (cad_geom::bands::runs) are one round. Every sphere or
/// torus whose sides stand off it is read again with the groups its rows go on in: each round becomes one group on the
/// sphere or torus through its circles, every other row its own cylinder, cone or plane, all holding their corners
/// within the tolerance. Whole groups join a round, or a sphere or torus that is itself taken apart; where the rows go
/// on but no surfaces hold them, the group's facets are left as they are. Three rows or more that turn unevenly on the
/// surface holding them (a shaft with one row at each end) are faces of their own as two are (part_uneven_bands), and
/// two of them are typed ALSO_ROUND. Groups in a supergroup keep its surface.
/// Groups given away are left empty, for the caller to drop. Returns how many groups were read again. `owner` follows.
pub fn round_beside_bands(mesh: &Mesh, groups: &mut Vec<Group>, owner: &mut [i64]) -> usize {
    let lines = par_map(groups.len(), |i| {
        let round = ring(&groups[i])?;
        (middle_off(&groups[i].tris, mesh, &round) > mesh.exact()).then(|| stacked_round(mesh, groups, owner, i, &round)).flatten()
    });
    let mut changed: BTreeSet<usize> = BTreeSet::new();
    let mut read = 0;
    for (gi, line) in lines.into_iter().enumerate() {
        let Some(line) = line else { continue };
        if changed.contains(&gi) {
            continue;
        }
        let (members, faces, uneven) = match rounds_beside(mesh, groups, owner, gi, line) {
            Some(Beside::Faces(members, faces)) => (members, faces, false),
            Some(Beside::Uneven(faces)) => (vec![gi], faces, true),
            Some(Beside::Undecided) => {
                leave_as_facets(&mut groups[gi]);
                read += 1;
                continue;
            }
            None => continue,
        };
        let painted = groups[gi].painted;
        for &h in &members {
            groups[h].tris.clear();
        }
        for (k, band) in faces.into_iter().enumerate() {
            let id = members.get(k).copied().unwrap_or(groups.len());
            let typed_by = match band.1 {
                // two of them, as part_uneven_bands types: the conversion counts pairs
                _ if uneven && k < 2 => ALSO_ROUND,
                Surface::Sphere { .. } | Surface::Torus { .. } => "round: its rows turn alike about one centre",
                _ => "beside a round: a face of its own",
            };
            put_face(mesh, groups, owner, id, band, painted, typed_by);
        }
        changed.extend(members);
        read += 1;
    }
    read
}

/// The line a flat face is square to at the middle of its corners, where they are all on one circle round it: the end
/// of a turned part, or of a boss on it.
fn round_end(g: &Group, mesh: &Mesh) -> Option<(V3, V3)> {
    let Surface::Plane { normal, .. } = g.fit?.surface else { return None };
    let same = same_circle(mesh);
    let mut seen = HashSet::new();
    let mut corners: Vec<V3> = facets(&g.tris, mesh).flatten().filter(|&p| seen.insert(exact_key(p))).collect();
    let middle_of = |of: &[V3]| scale(of.iter().fold([0.0; 3], |sum, &p| add(sum, p)), 1.0 / of.len() as f64);
    let middle = middle_of(&corners);
    // the centre it may be cut into triangles from is not on the circle
    corners.retain(|&p| norm(sub(p, middle)) > same);
    if corners.len() < ROUND_CORNERS {
        return None;
    }
    let middle = middle_of(&corners);
    let radius = norm(sub(corners[0], middle));
    corners.iter().all(|&p| (norm(sub(p, middle)) - radius).abs() <= same).then_some((middle, normal))
}

/// A flat face of fewer corners than this is no round end.
const ROUND_CORNERS: usize = 8;
/// Facets are square to an axis when their normals are nearer to it than this (a cosine): 0.08 degrees.
const SQUARE: f64 = 1.0 - 1e-6;

/// ONE ROW, ONE FACE. Where the steps round are coarse, a few facets of a cone lie on cones and cylinders about other
/// axes within the tolerance, and painting may leave one row of facets as several of them side by side, each bulging its
/// own way. The flat end of the part says which axis its rows are round: the facets from that end on, up to the next
/// face square to the axis, are rows between circles round it (cad_geom::bands::stack) or are left alone. A row that is
/// parted among groups, most of it on curved ones (a prism's flat sides are its faces), is read again whole, with the
/// other rows of those groups: rows that turn alike about one centre as a sphere or torus, the others as a cylinder,
/// cone or plane each, all holding their corners within the tolerance, or nothing changes. Groups given away are left
/// empty, and those read again leave their supergroup. Returns how many ends' rows were read again. `owner` follows.
pub fn parted_rows(mesh: &Mesh, groups: &mut Vec<Group>, owner: &mut [i64]) -> usize {
    let ends: Vec<(usize, (V3, V3))> = groups.iter().enumerate().filter_map(|(gi, g)| Some((gi, round_end(g, mesh)?))).collect();
    let round: BTreeSet<usize> = ends.iter().map(|&(gi, _)| gi).collect();
    let mut read = 0;
    for (end, line) in ends {
        let Some((members, faces)) = whole_rows(mesh, groups, owner, &round, end, line) else { continue };
        for &h in &members {
            groups[h].tris.clear();
            groups[h].supergroup = None;
        }
        for (k, band) in faces.into_iter().enumerate() {
            let id = members.get(k).copied().unwrap_or(groups.len());
            put_face(mesh, groups, owner, id, band, None, "rows round the part's axis, each whole");
        }
        read += 1;
    }
    read
}

/// The groups that rows from the flat face `end` on, round `line`, are parted among, and the faces those rows are. Rows
/// lead from one end to one other: facets that lead on to more of the round ends `round` (pins on a domed plate) are none,
/// and are followed no further, or every pin would be followed over the whole plate.
fn whole_rows(mesh: &Mesh, groups: &[Group], owner: &[i64], round: &BTreeSet<usize>, end: usize, line: (V3, V3)) -> Option<(Vec<usize>, Vec<Band>)> {
    let (origin, axis) = line;
    let (tol, same) = (mesh.exact(), same_circle(mesh));
    let square = |t: usize| dot(mesh.normals[t], axis).abs() >= SQUARE;
    let mut seen: HashSet<usize> = groups[end].tris.iter().copied().collect();
    let mut tris: Vec<usize> = Vec::new();
    let mut to_visit: VecDeque<usize> = groups[end].tris.iter().copied().collect();
    let mut other_end = None;
    while let Some(t) = to_visit.pop_front() {
        for e in &mesh.adjacency[t] {
            if square(e.neighbor) {
                let led_to = usize::try_from(owner[e.neighbor]).ok().filter(|h| *h != end && round.contains(h));
                if led_to.is_some_and(|h| *other_end.get_or_insert(h) != h) {
                    return None;
                }
            } else if seen.insert(e.neighbor) {
                tris.push(e.neighbor);
                to_visit.push_back(e.neighbor);
            }
        }
    }
    tris.sort_unstable();
    let stack = bands::stack(facets(&tris, mesh), origin, axis, same)?;
    let rows = stack.circles.len() - 1;
    let owners = |row: usize| -> BTreeSet<i64> { tris.iter().zip(&stack.row_of).filter(|&(_, &r)| r == row).map(|(&t, _)| owner[t]).collect() };
    let curved = |o: i64| usize::try_from(o).ok().and_then(|g| groups.get(g)?.kind).is_some_and(Kind::curved);
    let mostly_curved = |row: usize| {
        let of_row: Vec<bool> = tris.iter().zip(&stack.row_of).filter(|&(_, &r)| r == row).map(|(&t, _)| curved(owner[t])).collect();
        2 * of_row.iter().filter(|&&c| c).count() > of_row.len()
    };
    let owners_of: Vec<BTreeSet<i64>> = (0..rows).map(owners).collect();
    let mut again: Vec<bool> = (0..rows).map(|row| owners_of[row].len() > 1 && mostly_curved(row)).collect();
    if !again.contains(&true) {
        return None;
    }
    // whole groups only: the other rows of a group a parted row is in are read again too
    let mut members: BTreeSet<i64> = BTreeSet::new();
    loop {
        let before = members.len();
        for (row, of_row) in owners_of.iter().enumerate() {
            if again[row] || !of_row.is_disjoint(&members) {
                again[row] = true;
                members.extend(of_row);
            }
        }
        if members.len() == before {
            break;
        }
    }
    let members: Vec<usize> = members.into_iter().filter_map(|o| usize::try_from(o).ok()).collect();
    // a group that goes on past these rows (over a shoulder, onto another part) is none of theirs
    let within: BTreeSet<usize> = tris.iter().copied().collect();
    if members.iter().any(|&g| groups[g].tris.iter().any(|t| !within.contains(t))) {
        return None;
    }
    let mut faces = Vec::new();
    for run in bands::runs(&stack.circles, same)? {
        // a round that some of its rows were read as whole is read again whole or not at all
        if !run.rows.clone().any(|row| again[row]) {
            continue;
        }
        if !run.rows.clone().all(|row| again[row]) {
            return None;
        }
        let of_run: Vec<usize> = tris.iter().zip(&stack.row_of).filter(|&(_, row)| run.rows.contains(row)).map(|(&t, _)| t).collect();
        let circles = run.circles(&stack.circles);
        let surfaces = if run.kind == RunKind::Round {
            bands::round_surfaces(circles, origin, axis, tol)
        } else {
            [Some(bands::straight_surface([*circles.first()?, *circles.last()?], origin, axis, tol)), None]
        };
        let s = surfaces.into_iter().flatten().map(Surface::of).find(|s| worst_distance(&of_run, mesh, s, tol) <= tol)?;
        faces.push((of_run, s));
    }
    Some((members, faces))
}

/// The simplest analytic surface holding all of `tris` but a few facets exactly (fitted to all, then again without
/// the facets that stick out), and those facets: at most AT_MOST of them, and at least one.
fn all_but_a_few(tris: &[usize], mesh: &Mesh, tol: f64) -> Option<(Surface, Vec<usize>)> {
    let off = |s: &Surface| -> Vec<usize> { tris.iter().copied().filter(|&t| !holds(&[t], mesh, s, tol)).collect() };
    let most = (AT_MOST * tris.len() as f64) as usize;
    Kind::ALL.into_iter().find_map(|k| {
        let first = fit_region_as(k, tris, mesh)?.surface;
        let out = off(&first);
        if out.is_empty() || out.len() > most {
            return None;
        }
        let rest: Vec<usize> = tris.iter().copied().filter(|t| !out.contains(t)).collect();
        let s = fit_region_as(k, &rest, mesh)?.surface;
        let out = off(&s);
        (!out.is_empty() && out.len() <= most).then_some((s, out))
    })
}

/// A group without an exact surface that is one exact surface but for a few facets, which belong to a neighbouring
/// extrusion (gear50mm: a flank that took a strip of the root face past the end of the root's profile), gives them
/// to it: the neighbour, refitted with them, is still an extrusion holding every vertex exactly, and the group takes
/// its surface. Groups in a supergroup are left alone; ids do not change. Returns how many groups were refined.
pub fn give_to_extrusions(mesh: &Mesh, groups: &mut [Group], owner: &mut [i64], watch: &Watch) -> usize {
    use super::freeform::{FreeformKind, extrusion};
    let tol = mesh.exact();
    let mut refined = 0;
    for gi in 0..groups.len() {
        if watch.cancelled() {
            break;
        }
        let g = &groups[gi];
        if (has_surface(g) && g.max_deviation <= tol) || g.supergroup.is_some() || g.tris.len() < 4 {
            continue;
        }
        // only an extrusion next to it can take facets: without one, nothing to fit
        let next_to_one = g.tris.iter().any(|&t| {
            mesh.adjacency[t].iter().any(|e| {
                let h = owner[e.neighbor];
                h >= 0 && h as usize != gi && groups[h as usize].freeform.as_ref().is_some_and(|f| f.kind == FreeformKind::Extrusion)
            })
        });
        if !next_to_one {
            continue;
        }
        let Some((surface, out)) = all_but_a_few(&g.tris, mesh, tol) else {
            continue;
        };
        // neighbouring extrusions next to those facets
        let near =
            next_to(mesh, owner, &out, gi).into_iter().filter(|&h| groups[h].freeform.as_ref().is_some_and(|f| f.kind == FreeformKind::Extrusion));
        for h in near {
            let mut tris = groups[h].tris.clone();
            tris.extend(&out);
            tris.sort_unstable();
            let Some((f, worst)) = extrusion(&tris, mesh) else {
                continue;
            };
            if !(worst <= tol) {
                continue;
            }
            let rest: Vec<usize> = groups[gi].tris.iter().copied().filter(|t| !out.contains(t)).collect();
            let (fit, max_deviation) = fit_on(&rest, mesh, &surface);
            let g = &mut groups[gi];
            g.tris = rest;
            g.kind = Some(surface.kind());
            g.fit = Some(fit);
            g.max_deviation = max_deviation;
            g.freeform = None;
            g.typed_by = "refined: facets given to the extrusion they belong to";
            for &t in &out {
                owner[t] = h as i64;
            }
            let hg = &mut groups[h];
            hg.tris = tris;
            hg.freeform = Some(f);
            hg.max_deviation = worst;
            refined += 1;
            break;
        }
    }
    refined
}

/// A region is regrown into at most this many pieces, each at least PIECE_SHARE of its area and PIECE_MIN facets,
/// together at least REGROWN of it; anything else is a freeform face, left alone.
const MAX_PIECES: usize = 3;
const PIECE_SHARE: f64 = 0.03;
const PIECE_MIN: usize = 8;
const REGROWN: f64 = 0.95;
/// The patches (facets round a seed) a piece's candidate surfaces are fitted to.
const PATCHES: [usize; 3] = [4, 8, 16];
/// Refit-and-grow rounds of a piece.
const GROW_ROUNDS: usize = 4;
/// Seeds whose patches give no piece a region may have before it is left as it is.
const MISSES: usize = 2;
/// Directions round an axis closer than this (degrees) are one.
const ANGLE_STEP: f64 = 0.2;
/// A cylinder, cone or torus piece needs vertices in this many directions round its axis (determined).
const MIN_DIRECTIONS: usize = 6;
/// The directions a cylinder of a radius the part already has needs (determined): four lines, one more than a circle
/// needs, so the fit is checked.
const KNOWN_DIRECTIONS: usize = 4;

/// `n` facets of `free` round `seed`, grown smoothest edge first: the facet across the gentlest edge from the patch
/// joins next, so on a coarse cylinder the patch runs along its strips before it crosses into a chamfer.
fn patch(mesh: &Mesh, seed: usize, free: &[bool], n: usize) -> Vec<usize> {
    let mut out = vec![seed];
    while out.len() < n {
        let next = out
            .iter()
            .flat_map(|&t| mesh.adjacency[t].iter())
            .filter(|e| free[e.neighbor] && !out.contains(&e.neighbor))
            .min_by(|a, b| a.angle.total_cmp(&b.angle).then(a.neighbor.cmp(&b.neighbor)));
        match next {
            Some(e) => out.push(e.neighbor),
            None => break,
        }
    }
    out
}

/// How many distinct directions round the axis of `s` (cylinder, cone, torus) the vertices of `piece` lie in, to
/// ANGLE_STEP; None for a surface with no axis.
fn around_axis(mesh: &Mesh, piece: &[usize], s: &Surface) -> Option<usize> {
    let (axis, at) = match *s {
        Surface::Cylinder { axis, point, .. } => (axis, point),
        Surface::Cone { axis, apex, .. } => (axis, apex),
        Surface::Torus { axis, center, .. } => (axis, center),
        _ => return None,
    };
    let (u, v) = (perp(axis), cross(axis, perp(axis)));
    let mut ang: Vec<f64> = piece
        .iter()
        .flat_map(|&t| (0..3).map(move |k| mesh.corner(t, k)))
        .map(|q| {
            let d = sub(q, at);
            dot(d, v).det_atan2(dot(d, u))
        })
        .collect();
    ang.sort_by(f64::total_cmp);
    let step = ANGLE_STEP.to_radians();
    let mut n = 0;
    let mut last = f64::NEG_INFINITY;
    for &a in &ang {
        if a - last > step {
            n += 1;
        }
        last = a;
    }
    // round the circle: the first and last directions one where they meet across the atan2 seam at ±180°
    if n > 1 && ang[0] + std::f64::consts::TAU - last <= step {
        n -= 1;
    }
    Some(n)
}

/// A piece pins its surface down: a cylinder, cone or torus needs vertices in at least MIN_DIRECTIONS directions
/// round its axis. A gear's flank a few facets wide has three to five, and a circle through them fits exactly
/// whatever the flank's shape; a coarse hole has one per facet strip. A cylinder of a radius the part's own pinned
/// cylinders have (`radii`, known_radii) needs only KNOWN_DIRECTIONS: a short arc of a radius used elsewhere on the
/// part is that radius again, not a circle that happens to fit.
fn determined(mesh: &Mesh, piece: &[usize], s: &Surface, radii: &[f64], tol: f64) -> bool {
    around_axis(mesh, piece, s).is_none_or(|n| {
        n >= MIN_DIRECTIONS
            || (n >= KNOWN_DIRECTIONS && matches!(*s, Surface::Cylinder { radius, .. } if radii.iter().any(|r| (r - radius).abs() <= tol)))
    })
}

/// The radii of the exact cylinders the part has, each pinned down by its own facets (MIN_DIRECTIONS round its axis).
fn known_radii(mesh: &Mesh, groups: &[Group], tol: f64) -> Vec<f64> {
    groups
        .iter()
        .filter(|g| g.max_deviation <= tol)
        .filter_map(|g| match g.fit?.surface {
            s @ Surface::Cylinder { radius, .. } if around_axis(mesh, &g.tris, &s).is_some_and(|n| n >= MIN_DIRECTIONS) => Some(radius),
            _ => None,
        })
        .collect()
}

/// The facets of `free` joined to `seed` through facets `s` holds exactly.
fn held_piece(mesh: &Mesh, s: &Surface, seed: usize, free: &[bool], tol: f64) -> Vec<usize> {
    let mut piece = vec![seed];
    let mut seen = std::collections::HashSet::from([seed]);
    let mut i = 0;
    while i < piece.len() {
        for e in &mesh.adjacency[piece[i]] {
            let n = e.neighbor;
            if free[n] && seen.insert(n) && holds(&[n], mesh, s, tol) {
                piece.push(n);
            }
        }
        i += 1;
    }
    piece.sort_unstable();
    piece
}

/// Splits a region into a few exact pieces, or None. From the largest facet not yet placed, every type is fitted to
/// the patches round it; the fit holding the largest connected piece through the seed takes it, refitted to it and
/// grown again while that holds it and grows (GROW_ROUNDS). A seed whose best piece is too small (PIECE_SHARE, PIECE_MIN) is passed over, and more
/// than MISSES of them, or too many pieces, end the attempt, so a freeform face costs a few fits. Returns the
/// pieces and the facets left.
fn split_exact(
    mesh: &Mesh,
    region: &[usize],
    around: &[Surface],
    radii: &[f64],
    tol: f64,
    cover: f64,
    max_misses: usize,
    watch: &Watch,
) -> Option<(Vec<(Vec<usize>, Surface)>, Vec<usize>)> {
    let area = |p: &[usize]| p.iter().map(|&t| mesh.areas[t]).sum::<f64>();
    let total = area(region);
    let mut free = vec![false; mesh.count];
    for &t in region {
        free[t] = true;
    }
    let mut order = region.to_vec();
    order.sort_by(|&a, &b| mesh.areas[b].total_cmp(&mesh.areas[a]).then(a.cmp(&b)));
    let mut pieces: Vec<(Vec<usize>, Surface)> = Vec::new();
    let mut covered = 0.0;
    let mut misses = 0;
    for &seed in &order {
        if watch.cancelled() {
            return None;
        }
        if !free[seed] {
            continue;
        }
        // past REGROWN the region is settled: pieces still found are kept, the attempt no longer fails
        let settled = covered >= cover * total;
        if pieces.len() == MAX_PIECES {
            if settled {
                break;
            }
            return None;
        }
        let mut best: Option<(f64, Vec<usize>, Surface)> = None;
        // a neighbouring face's surface: a sliver of it painted with the region
        for s in around {
            if holds(&[seed], mesh, s, tol) {
                let piece = held_piece(mesh, s, seed, &free, tol);
                if !determined(mesh, &piece, s, radii, tol) {
                    continue;
                }
                let a = area(&piece);
                if best.as_ref().is_none_or(|(b, _, _)| a > b * (1.0 + 1e-9)) {
                    best = Some((a, piece, *s));
                }
            }
        }
        for n in PATCHES {
            let p = patch(mesh, seed, &free, n);
            if p.len() < n {
                continue;
            }
            // a torus only on the largest patch: fitted to a few facets it holds them whatever the face
            let kinds = if n == PATCHES[PATCHES.len() - 1] { &Kind::ALL[..] } else { &Kind::ALL[..4] };
            for &k in kinds {
                let Some(f) = fit_region_as(k, &p, mesh) else {
                    continue;
                };
                if !holds(&p, mesh, &f.surface, tol) {
                    continue;
                }
                let piece = held_piece(mesh, &f.surface, seed, &free, tol);
                if !determined(mesh, &piece, &f.surface, radii, tol) {
                    continue;
                }
                let a = area(&piece);
                if best.as_ref().is_none_or(|(b, _, _)| a > b * (1.0 + 1e-9)) {
                    best = Some((a, piece, f.surface));
                }
            }
        }
        let Some((a, piece, s)) = best.filter(|(a, p, _)| p.len() >= PIECE_MIN && (settled || *a >= PIECE_SHARE * total)) else {
            // the seed may sit where two faces meet: the next one, a few times
            misses += 1;
            if misses > max_misses {
                if settled {
                    break;
                }
                return None;
            }
            continue;
        };
        // refitted to the piece and grown again while it grows: a patch's fit reaches only so far
        let (mut a, mut piece, mut s) = (a, piece, s);
        for _ in 0..GROW_ROUNDS {
            let Some(r) = fit_region_as(s.kind(), &piece, mesh).map(|f| f.surface) else {
                break;
            };
            if !holds(&piece, mesh, &r, tol) {
                break;
            }
            let more = held_piece(mesh, &r, seed, &free, tol);
            s = r;
            if more.len() <= piece.len() {
                break;
            }
            a = area(&more);
            piece = more;
        }
        for &t in &piece {
            free[t] = false;
        }
        covered += a;
        pieces.push((piece, s));
    }
    if covered < cover * total {
        return None;
    }
    let left: Vec<usize> = region.iter().copied().filter(|&t| free[t]).collect();
    Some((pieces, left))
}

/// The groups with an exact analytic surface next to `tris` (of group `gi`).
fn exact_near(mesh: &Mesh, groups: &[Group], owner: &[i64], tris: &[usize], gi: usize) -> Vec<usize> {
    let tol = mesh.exact();
    let mut near = next_to(mesh, owner, tris, gi);
    near.retain(|&h| groups[h].fit.is_some() && groups[h].max_deviation <= tol);
    near
}

/// The groups owning a facet next to `tris`, but `gi`, in order.
pub(crate) fn next_to(mesh: &Mesh, owner: &[i64], tris: &[usize], gi: usize) -> Vec<usize> {
    let mut near: Vec<usize> = tris
        .iter()
        .flat_map(|&t| mesh.adjacency[t].iter().map(|e| owner[e.neighbor]))
        .filter(|&o| o >= 0 && o as usize != gi)
        .map(|o| o as usize)
        .collect();
    near.sort_unstable();
    near.dedup();
    near
}

/// Each facet of `part` (of group `gi`) on the surface of an exact analytic neighbour: the neighbour taking it, found
/// from the neighbours across the part (a facet next to a neighbour, or to a facet of the part already going to
/// it); None unless every facet has one. Where a ball joins two tubes, the facets round the corner lie one on each
/// of the three surfaces, and no one of them holds them all.
fn facet_by_facet(mesh: &Mesh, groups: &[Group], owner: &[i64], part: &[usize], gi: usize, tol: f64) -> Option<BTreeMap<usize, usize>> {
    let near = exact_near(mesh, groups, owner, part, gi);
    let mut taker: BTreeMap<usize, usize> = BTreeMap::new();
    loop {
        let before = taker.len();
        for &t in part {
            if taker.contains_key(&t) {
                continue;
            }
            let h = mesh.adjacency[t].iter().find_map(|e| {
                let n = e.neighbor;
                let h = match taker.get(&n) {
                    Some(&h) => h,
                    None if owner[n] >= 0 && near.contains(&(owner[n] as usize)) => owner[n] as usize,
                    None => return None,
                };
                groups[h].fit.is_some_and(|f| holds(&[t], mesh, &f.surface, tol)).then_some(h)
            });
            if let Some(h) = h {
                taker.insert(t, h);
            }
        }
        if taker.len() == part.len() {
            return Some(taker);
        }
        if taker.len() == before {
            return None;
        }
    }
}

/// Groups with no surface (no analytic fit, no fitted freeform surface) are painted again from their edges: each
/// facet on the surface of an exact analytic neighbour goes to it, growing inwards from the neighbours (a facet next
/// to a neighbour, or to a facet already going to it), and only the facets none takes stay with the group. A face
/// growth left with no surface is often its neighbours' facets and a little no surface holds. Groups in a
/// supergroup keep theirs; a group given away entirely is left empty, for the caller to drop. Returns how many
/// groups gave facets away.
pub fn repaint_patches(mesh: &Mesh, groups: &mut [Group], owner: &mut [i64], watch: &Watch) -> usize {
    let tol = mesh.exact();
    let mut repainted = 0;
    for gi in 0..groups.len() {
        if watch.cancelled() {
            break;
        }
        let g = &groups[gi];
        if g.fit.is_some() || g.freeform.as_ref().is_some_and(|f| f.surface.is_some()) || g.supergroup.is_some() || g.tris.is_empty() {
            continue;
        }
        let part = g.tris.clone();
        let near = exact_near(mesh, groups, owner, &part, gi);
        let mut taker: BTreeMap<usize, usize> = BTreeMap::new();
        loop {
            let before = taker.len();
            for &t in &part {
                if taker.contains_key(&t) {
                    continue;
                }
                let h = mesh.adjacency[t].iter().find_map(|e| {
                    let n = e.neighbor;
                    let h = match taker.get(&n) {
                        Some(&h) => h,
                        None if owner[n] >= 0 && near.contains(&(owner[n] as usize)) => owner[n] as usize,
                        None => return None,
                    };
                    groups[h].fit.is_some_and(|f| holds(&[t], mesh, &f.surface, tol)).then_some(h)
                });
                if let Some(h) = h {
                    taker.insert(t, h);
                }
            }
            if taker.len() == before {
                break;
            }
        }
        if taker.is_empty() {
            continue;
        }
        hand_over(mesh, groups, owner, &taker);
        groups[gi].tris.retain(|t| !taker.contains_key(t));
        // what stays may be one surface of its own, its neighbours' facets now gone: the simplest that holds it
        let rest = &groups[gi].tris;
        if let Some(&at) = rest.first() {
            let at = mesh.centroids[at];
            let fit = Kind::ALL.iter().find_map(|&k| {
                let f = fit_region_as(k, rest, mesh)?;
                (holds(rest, mesh, &f.surface, tol) && !implausible(&f.surface, at, mesh.diagonal) && determined(mesh, rest, &f.surface, &[], tol))
                    .then_some(f.surface)
            });
            if let Some(surface) = fit {
                let (fit, max_deviation) = fit_on(rest, mesh, &surface);
                let g = &mut groups[gi];
                (g.kind, g.fit, g.max_deviation, g.freeform) = (Some(surface.kind()), Some(fit), max_deviation, None);
                g.typed_by = "painted again: what its neighbours did not take is one surface";
            }
        }
        repainted += 1;
    }
    repainted
}

/// SURFACES NOT PINNED DOWN, GIVEN BACK. A curved group whose vertices lie in too few directions round its axis
/// (determined) is exact on a circle that only happens to fit them: across a coarse thin rib with a fillet on each
/// edge, a wide cylinder through the outer chords of both fillets and the strip of the top between them holds them
/// all exactly. When its exact neighbours' surfaces hold every one of its facets, growing in from them (a facet next
/// to a neighbour, or to a facet already going to it, its corners on the neighbour's surface and facing across it as
/// a coarse mesh's facets do), it is given to them whole; otherwise it keeps them all. Groups in a supergroup keep
/// theirs. Returns how many groups were given away (left empty, for the caller to drop).
pub fn give_back_undetermined(mesh: &Mesh, groups: &mut [Group], owner: &mut [i64], watch: &Watch) -> usize {
    use super::supergroup::faces_along_coarse;
    let tol = mesh.exact();
    let radii = known_radii(mesh, groups, tol);
    let mut given = 0;
    for gi in 0..groups.len() {
        if watch.cancelled() {
            break;
        }
        let g = &groups[gi];
        let Some(s) = g.fit.map(|f| f.surface) else { continue };
        if g.supergroup.is_some()
            || g.tris.is_empty()
            || !matches!(s, Surface::Cylinder { .. } | Surface::Cone { .. } | Surface::Torus { .. })
            || determined(mesh, &g.tris, &s, &radii, tol)
        {
            continue;
        }
        let part = g.tris.clone();
        let mut near = next_to(mesh, owner, &part, gi);
        near.retain(|&h| groups[h].fit.is_some() && groups[h].max_deviation <= tol && !groups[h].tris.is_empty());
        let mut taker: BTreeMap<usize, usize> = BTreeMap::new();
        loop {
            let before = taker.len();
            for &t in &part {
                if taker.contains_key(&t) {
                    continue;
                }
                let h = mesh.adjacency[t].iter().find_map(|e| {
                    let n = e.neighbor;
                    let h = match taker.get(&n) {
                        Some(&h) => h,
                        None if owner[n] >= 0 && near.contains(&(owner[n] as usize)) => owner[n] as usize,
                        None => return None,
                    };
                    groups[h]
                        .fit
                        .is_some_and(|f| worst_distance(&[t], mesh, &f.surface, tol) <= tol && faces_along_coarse(&[t], mesh, &f.surface))
                        .then_some(h)
                });
                if let Some(h) = h {
                    taker.insert(t, h);
                }
            }
            if taker.len() == before {
                break;
            }
        }
        if taker.len() < part.len() {
            continue;
        }
        hand_over(mesh, groups, owner, &taker);
        groups[gi].tris.clear();
        given += 1;
    }
    given
}

/// FILLETS. CAD meshes a small fillet with a few chords of its arc, and its vertices on a few lines along it pin no
/// cylinder down by themselves: three lines lie on some circle whatever their shape (determined). The faces it
/// joins do: the arc is tangent to both, so its axis runs along both planes, its centre lies on the line midway
/// between them, and only its radius is left, which every vertex of it gives. A group with no surface is split into
/// its flat strips (connected facets facing one way, each on its plane) and, between any two faces round or in it
/// (its strips, or exact planes beside it), the facets facing between them that reach both: when one radius puts
/// every vertex of those on the cylinder tangent to both faces, and some vertex lies off both faces (so they are no
/// single chamfer), they become that cylinder. The strips left become planes. Returns how many groups were split.
pub fn fillet_patches(mesh: &Mesh, groups: &mut Vec<Group>, owner: &mut [i64], watch: &Watch) -> usize {
    let tol = mesh.exact();
    let mut split = 0;
    for gi in 0..groups.len() {
        if watch.cancelled() {
            break;
        }
        let g = &groups[gi];
        if g.fit.is_some() || g.freeform.as_ref().is_some_and(|f| f.surface.is_some()) || g.supergroup.is_some() || g.tris.len() < 4 {
            continue;
        }
        let Some(pieces) = fillet_pieces(mesh, groups, owner, gi, tol) else {
            continue;
        };
        let painted = groups[gi].painted;
        for (k, (tris, s)) in pieces.into_iter().enumerate() {
            let (fit, max_deviation) = fit_on(&tris, mesh, &s);
            let typed_by = match s {
                Surface::Cylinder { .. } => "fillet: chords of an arc tangent to the faces it joins",
                _ => "fillet: a flat strip beside a fillet",
            };
            let id = if k == 0 { gi } else { groups.len() };
            for &t in &tris {
                owner[t] = id as i64;
            }
            let group = Group { id, tris, painted, kind: Some(s.kind()), fit: Some(fit), max_deviation, typed_by, supergroup: None, freeform: None };
            if k == 0 {
                groups[gi] = group;
            } else {
                groups.push(group);
            }
        }
        split += 1;
    }
    split
}

/// chord_fillets: a group of at most this many facets beside a strip may be an end of its fillet...
const CHORD_END: usize = 6;
/// ... and at most this many such groups, beside it or beside each other.
const CHORD_GROUPS: usize = 8;

/// A FILLET OF ONE CHORD. A mesher may cut a long small fillet with a single chord along its whole length, its arc
/// showing only at its ends, where a few facets (some cut across the chords) take a vertex in the middle of the arc:
/// painted, the chord is a flat strip (a plane group, perhaps in a supergroup with another chord it happens to be
/// coplanar with), and its ends are a few facets of their own, with no surface or a wrong one. The strip's two lines
/// alone are any chamfer's. The faces it joins pin the fillet down as for fillet_patches: an exact plane group facing
/// one way, between two exact planes beside it that it touches, becomes the cylinder tangent to both that holds every
/// vertex of it and of one of the small groups (at most CHORD_END facets, CHORD_GROUPS of them beside it or beside each
/// other) with some vertex off both planes, and takes the facets of those groups that lie on that cylinder facing as
/// it does, reached from the strip through each other. A group left with facets keeps its surface; groups that change
/// type leave their supergroups (`supergroup` None, for the caller); those emptied are left for the caller to drop.
/// Returns how many fillets were found.
pub fn chord_fillets(mesh: &Mesh, groups: &mut [Group], owner: &mut [i64], watch: &Watch) -> usize {
    let tol = mesh.exact();
    let same = (0.1f64).to_radians().det_cos();
    let facing = |f: &[usize]| f.iter().fold([0.0; 3], |a, &t| add(a, scale(mesh.normals[t], mesh.areas[t])));
    // an exact plane group's plane, its normal facing as its facets do
    let wall = |g: &Group| match g.fit.map(|f| f.surface) {
        Some(Surface::Plane { origin, normal }) if g.max_deviation <= tol => {
            Some((origin, if dot(normal, facing(&g.tris)) < 0.0 { scale(normal, -1.0) } else { normal }))
        }
        _ => None,
    };
    let mut found = 0;
    for si in 0..groups.len() {
        if watch.cancelled() {
            break;
        }
        let g = &groups[si];
        if g.tris.len() <= CHORD_END {
            continue;
        }
        let (Some((_, sn)), Some(&t0)) = (wall(g), g.tris.first()) else { continue };
        if g.tris.iter().any(|&t| !mesh.degenerate[t] && dot(mesh.normals[t], mesh.normals[t0]) < same) {
            continue;
        }
        // the small groups beside it, and those beside them
        let small = |h: usize| h != si && !groups[h].tris.is_empty() && groups[h].tris.len() <= CHORD_END;
        let mut ends: Vec<usize> = next_to(mesh, owner, &g.tris, si).into_iter().filter(|&h| small(h)).collect();
        if ends.is_empty() {
            continue;
        }
        let mut i = 0;
        while i < ends.len() && ends.len() <= CHORD_GROUPS {
            for h in next_to(mesh, owner, &groups[ends[i]].tris, ends[i]) {
                if small(h) && !ends.contains(&h) {
                    ends.push(h);
                }
            }
            i += 1;
        }
        if ends.len() > CHORD_GROUPS {
            continue;
        }
        // the faces it joins: exact planes beside it, the widest pair first
        let walls: Vec<(usize, V3, V3)> = next_to(mesh, owner, &g.tris, si)
            .into_iter()
            .filter(|h| !ends.contains(h))
            .filter_map(|h| wall(&groups[h]).map(|(o, n)| (h, o, n)))
            .collect();
        let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
        for a in 0..walls.len() {
            for b in a + 1..walls.len() {
                let angle = dot(walls[a].2, walls[b].2).clamp(-1.0, 1.0).det_acos();
                if angle > FILLET_ANGLE && angle < std::f64::consts::PI - FILLET_ANGLE {
                    pairs.push((angle, a, b));
                }
            }
        }
        pairs.sort_by(|x, y| y.0.total_cmp(&x.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2)));
        let mut fillet: Option<Surface> = None;
        for (angle, a, b) in pairs {
            let ((_, oa, na), (_, ob, nb)) = (walls[a], walls[b]);
            let axis = normalize(cross(na, nb));
            // the strip runs along the axis, facing between the two
            let (x, y) = (dot(na, sn).clamp(-1.0, 1.0).det_acos(), dot(sn, nb).clamp(-1.0, 1.0).det_acos());
            if dot(sn, axis).abs() > FILLET_TILT.det_sin()
                || !(x > FILLET_ANGLE / 2.0 && y > FILLET_ANGLE / 2.0 && x + y <= angle + FILLET_ANGLE / 2.0)
            {
                continue;
            }
            fillet = ends.iter().find_map(|&h| {
                let mut facets = groups[si].tris.clone();
                facets.extend(groups[h].tris.iter().copied());
                tangent_cylinder(mesh, &facets, (oa, na), (ob, nb), axis, tol)
            });
            if fillet.is_some() {
                break;
            }
        }
        let Some(s) = fillet else { continue };
        // the ends' facets on it facing as the strip does, reached from the strip through each other
        let mut taken: Vec<usize> = Vec::new();
        let mut stack = groups[si].tris.clone();
        let mut seen: BTreeMap<usize, ()> = stack.iter().map(|&t| (t, ())).collect();
        while let Some(t) = stack.pop() {
            for e in &mesh.adjacency[t] {
                let u = e.neighbor;
                let o = owner[u];
                if seen.contains_key(&u) || o < 0 || !ends.contains(&(o as usize)) {
                    continue;
                }
                seen.insert(u, ());
                if on_cylinder(mesh, &[t0, u], &s, tol) {
                    taken.push(u);
                    stack.push(u);
                }
            }
        }
        let mut tris = groups[si].tris.clone();
        tris.extend(taken.iter().copied());
        tris.sort_unstable();
        for &h in &ends {
            let rest: Vec<usize> = groups[h].tris.iter().copied().filter(|t| tris.binary_search(t).is_err()).collect();
            if rest.len() == groups[h].tris.len() {
                continue;
            }
            let g = &mut groups[h];
            if rest.is_empty() {
                g.supergroup = None;
            } else if let Some(f) = g.fit {
                (g.fit, g.max_deviation) = {
                    let (fit, dev) = fit_on(&rest, mesh, &f.surface);
                    (Some(fit), dev)
                };
            }
            g.tris = rest;
        }
        for &t in &tris {
            owner[t] = si as i64;
        }
        let (fit, max_deviation) = fit_on(&tris, mesh, &s);
        let g = &mut groups[si];
        (g.tris, g.kind, g.fit, g.max_deviation, g.freeform, g.supergroup) = (tris, Some(Kind::Cylinder), Some(fit), max_deviation, None, None);
        g.typed_by = "fillet: one chord along it, its arc showing at its ends";
        found += 1;
    }
    found
}

/// coaxial_cylinders: a group exact on a surface of its own (a flat face whose edges happen to lie on the circle)
/// may be a piece of a coarse cylinder only with at most this many facets...
const COAXIAL_FACETS: usize = 8;
/// ... whose vertices lie on at least this many lines round the axis (two are any flat chord's), apart by more
/// than COAXIAL_APART radians.
const COAXIAL_LINES: usize = 3;
const COAXIAL_APART: f64 = std::f64::consts::PI / 180.0;

/// A COARSE CYLINDER ON A KNOWN AXIS. A small hole meshed with a handful of uneven chords (some cut across them)
/// pins no cylinder down by itself, and is painted as a few planes or a wrong torus. A hole is often coaxial with a
/// cylinder that was found (a counterbore, a boss round it): that axis leaves only the radius, which every vertex
/// gives. Groups with no surface or only doubtful on theirs, and small exact ones (at most COAXIAL_FACETS facets),
/// whose every vertex lies at one distance from an exact cylinder's axis, joined to each other, become one cylinder on that axis when each facet faces across it, all one
/// way, none is a flat too coarse for a facet of it (supergroup::Chords), and their vertices lie on at least
/// COAXIAL_LINES lines round it. The first group takes the rest, left empty
/// for the caller to drop; groups that change type leave their supergroups (`supergroup` None). Returns how many
/// cylinders were found.
pub fn coaxial_cylinders(mesh: &Mesh, groups: &mut [Group], owner: &mut [i64], watch: &Watch) -> usize {
    let tol = mesh.exact();
    let chords = super::supergroup::Chords::of(mesh, groups);
    // the exact cylinders' axes, each once
    let mut axes: Vec<(V3, V3)> = Vec::new();
    for g in groups.iter() {
        let Some(Surface::Cylinder { axis, point, .. }) = g.fit.map(|f| f.surface) else { continue };
        if g.max_deviation > tol || g.tris.is_empty() {
            continue;
        }
        let same = |&(a, p): &(V3, V3)| {
            let d = sub(point, p);
            dot(a, axis).abs() >= 1.0 - 1e-9 && norm(sub(d, scale(a, dot(d, a)))) <= tol
        };
        if !axes.iter().any(same) {
            axes.push((axis, point));
        }
    }
    let corners = |tris: &[usize]| -> Vec<V3> { tris.iter().flat_map(|&t| (0..3).map(move |k| mesh.corner(t, k))).collect() };
    let mut found = 0;
    for (axis, point) in axes {
        if watch.cancelled() {
            break;
        }
        let across = |v: V3| {
            let d = sub(v, point);
            sub(d, scale(axis, dot(d, axis)))
        };
        // the small groups at one distance from the axis, with that distance
        // an exact cylinder on this axis is one of its own
        let on_axis = |g: &Group| {
            matches!(g.fit.map(|f| f.surface), Some(Surface::Cylinder { axis: a, point: p, .. })
                if g.max_deviation <= tol && dot(a, axis).abs() >= 1.0 - 1e-9 && norm(across(p)) <= tol)
        };
        let mut radius: BTreeMap<usize, f64> = BTreeMap::new();
        for (h, g) in groups.iter().enumerate() {
            // a group exact on a surface of its own is a piece only when small; one with none, or only doubtful on
            // its surface, has no face to lose
            let exact = g.fit.is_some() && g.max_deviation <= tol;
            if g.tris.is_empty() || (exact && g.tris.len() > COAXIAL_FACETS) || on_axis(g) {
                continue;
            }
            let (lo, hi) = corners(&g.tris).into_iter().map(|v| norm(across(v))).fold((f64::INFINITY, 0.0f64), |(lo, hi), r| (lo.min(r), hi.max(r)));
            if hi - lo <= tol && lo > tol {
                radius.insert(h, 0.5 * (lo + hi));
            }
        }
        // joined to each other at one distance: each set one cylinder, when its facets face across it
        let mut done: BTreeMap<usize, ()> = BTreeMap::new();
        let keys: Vec<usize> = radius.keys().copied().collect();
        for h0 in keys {
            if done.contains_key(&h0) {
                continue;
            }
            let r0 = radius[&h0];
            let mut set = vec![h0];
            done.insert(h0, ());
            let mut i = 0;
            while i < set.len() {
                for h in next_to(mesh, owner, &groups[set[i]].tris, set[i]) {
                    if !done.contains_key(&h) && radius.get(&h).is_some_and(|&r| (r - r0).abs() <= tol) {
                        done.insert(h, ());
                        set.push(h);
                    }
                }
                i += 1;
            }
            let mut tris: Vec<usize> = set.iter().flat_map(|&h| groups[h].tris.iter().copied()).collect();
            tris.sort_unstable();
            let verts = corners(&tris);
            let (lo, hi) = verts.iter().map(|&v| norm(across(v))).fold((f64::INFINITY, 0.0f64), |(lo, hi), r| (lo.min(r), hi.max(r)));
            let s = Surface::Cylinder { axis, point, radius: 0.5 * (lo + hi) };
            // the flats of a square or a nut round the axis are faces of their own
            let chords = chords.round(&s);
            if !on_cylinder(mesh, &tris, &s, tol) || set.iter().any(|&h| chords.too_coarse(&groups[h])) {
                continue;
            }
            let mut lines: Vec<V3> = Vec::new();
            for v in verts {
                let u = normalize(across(v));
                if !lines.iter().any(|&w| dot(u, w) >= COAXIAL_APART.det_cos()) {
                    lines.push(u);
                }
            }
            if lines.len() < COAXIAL_LINES {
                continue;
            }
            set.sort_unstable();
            let Some((&first, rest)) = set.split_first() else { continue };
            for &h in rest {
                groups[h].tris.clear();
                groups[h].supergroup = None;
            }
            for &t in &tris {
                owner[t] = first as i64;
            }
            let (fit, max_deviation) = fit_on(&tris, mesh, &s);
            let g = &mut groups[first];
            (g.tris, g.kind, g.fit, g.max_deviation, g.freeform, g.supergroup) = (tris, Some(Kind::Cylinder), Some(fit), max_deviation, None, None);
            g.typed_by = "a coarse cylinder on the axis of a cylinder found";
            found += 1;
        }
    }
    found
}

/// continue_fillets: rounds of continuing (each piece found is continued in the next).
const SPINE_ROUNDS: usize = 8;
/// continued_torus: the bends and the radii (from just over the tube's to SPINE_REACH x it) its search starts from.
const SPINE_BENDS: usize = 24;
const SPINE_RADII: usize = 24;
const SPINE_REACH: f64 = 1000.0;
/// A torus continued needs this many facets and rows of vertices round its spine (fewer fit any bend).
const SPINE_FACETS: usize = 3;
/// A torus continued takes its facets this far (x its tube radius) off the piece it goes on from, at least.
const SPINE_OFF: f64 = 0.5;
/// continue_from: rings of loose facets round an end the torus is fitted to, at most.
const SPINE_RINGS: usize = 6;
/// ... and its rows reach this far round the tube (radians): a fillet's span its arc, while the facets beside a wide
/// tube's rim, any narrow band, fit some gentle bend of it.
const SPINE_SPAN: f64 = std::f64::consts::PI / 6.0;
const SPINE_TYPED: &str = "fillet: continued along its spine from the piece beside it";

/// A FILLET CONTINUED ALONG ITS SPINE. A fillet keeps its radius along its path, and the line of its centres (its
/// spine) runs on smoothly from one piece to the next: a straight run is a cylinder, a bend a torus with that tube
/// radius. A mesher may cut a small fillet with two or three rows across it, too few for a torus to be fitted by
/// itself, and its bends are painted as patches, small planes and cones, while its straight runs are found. Where an
/// exact cylinder or torus (more than COAXIAL_FACETS facets) meets such small or surfaceless groups at an end (the
/// edges between them all at one point of its spine, within its radius), the torus going on from it passes through
/// that point along the spine's direction with the same tube radius: only which way it bends and how far are left,
/// found from those facets (their centres, one radius in from each, lie on its spine). When every vertex of the
/// facets at the end lies on that torus, facing as it does, the facets on it reached from there (and any group all of
/// whose facets lie on it: a ring meshed with one chord across, which a cone holds exactly) become that torus, a
/// new group; the groups that gave facets keep their surfaces (empty ones are left for the caller to drop; those that
/// change leave their supergroups). Facets of groups with no surface lying on the piece's own surface count as the
/// piece's, and join it when a torus goes on from it. Each torus found
/// is continued in turn. Where no torus goes on smoothly, one whose spine crosses the piece's at that point at an angle
/// (two fillets meeting at a kink) is tried. Returns how many were found.
pub fn continue_fillets(mesh: &Mesh, groups: &mut Vec<Group>, owner: &mut [i64], watch: &Watch) -> usize {
    let tol = mesh.exact();
    let mut found = 0;
    for _ in 0..SPINE_ROUNDS {
        let mut more = 0;
        let mut ki = 0;
        while ki < groups.len() {
            if watch.cancelled() {
                return found;
            }
            if continue_from(mesh, groups, owner, ki, tol, watch) {
                more += 1;
            } else {
                ki += 1;
            }
            if more > groups.len() {
                break;
            }
        }
        if more == 0 {
            break;
        }
        found += more;
    }
    found
}

/// The point of a fillet piece's spine nearest `v`, and the spine's direction there.
fn spine_at(s: &Surface, v: V3) -> Option<(V3, V3)> {
    match *s {
        Surface::Cylinder { axis, point, .. } => Some((add(point, scale(axis, dot(sub(v, point), axis))), axis)),
        Surface::Torus { axis, center, major, .. } => {
            let q = sub(v, center);
            let r = sub(q, scale(axis, dot(q, axis)));
            (norm(r) > 0.0).then(|| {
                let u = normalize(r);
                (add(center, scale(u, major)), normalize(cross(axis, u)))
            })
        }
        _ => None,
    }
}

/// Every vertex of facet `t` within `tol` of `s`, the facet facing as `s` does on the side `side` (±1).
fn on_facing(mesh: &Mesh, t: usize, s: &Surface, tol: f64, side: f64) -> bool {
    !mesh.degenerate[t]
        && (0..3).all(|k| s.distance(mesh.corner(t, k)).abs() <= tol)
        && side * dot(mesh.normals[t], s.normal(mesh.centroids[t])) >= std::f64::consts::FRAC_1_SQRT_2
}

/// The torus of tube radius `rho` whose spine passes through `j` along `t` nearest every vertex of `facets` (the
/// largest distance least), its centre `side` x the normal from each facet, with that distance; None if none.
fn continued_torus(mesh: &Mesh, facets: &[usize], j: V3, t: V3, rho: f64, side: f64) -> Option<(Surface, f64)> {
    let u = perp(t);
    let w = cross(t, u);
    let mut verts: Vec<V3> = facets.iter().flat_map(|&f| (0..3).map(move |k| mesh.corner(f, k))).collect();
    verts.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])).then(a[2].total_cmp(&b[2])));
    verts.dedup();
    let torus = |phi: f64, ln_r: f64| {
        let n = add(scale(u, phi.det_cos()), scale(w, phi.det_sin()));
        let major = ln_r.det_exp();
        Surface::Torus { axis: normalize(cross(t, n)), center: add(j, scale(n, major)), major, minor: rho }
    };
    let worst = |s: &Surface| verts.iter().map(|&v| s.distance(v).abs()).fold(0.0, f64::max);
    // where the facets' centres put the spine (`side` x the radius along each normal) says which way it bends;
    // a coarse grid of bends and radii round that, then the best refined
    let mut across = [0.0; 3];
    for &f in facets {
        let d = sub(add(mesh.centroids[f], scale(mesh.normals[f], side * rho)), j);
        across = add(across, sub(d, scale(t, dot(d, t))));
    }
    let phi0 = if norm(across) > 0.0 { dot(across, w).det_atan2(dot(across, u)) } else { 0.0 };
    let (mut phi, mut ln_r, mut best) = (phi0, (2.0 * rho).det_ln(), f64::INFINITY);
    for a in 0..SPINE_BENDS {
        let p = phi0 + std::f64::consts::TAU * a as f64 / SPINE_BENDS as f64;
        for r in 0..SPINE_RADII {
            let l = (1.05 * rho).det_ln() + (SPINE_REACH.det_ln() * r as f64 / (SPINE_RADII - 1) as f64);
            let c = worst(&torus(p, l));
            if c < best {
                (phi, ln_r, best) = (p, l, c);
            }
        }
    }
    let mut step = std::f64::consts::TAU / SPINE_BENDS as f64;
    let mut it = 0;
    while it < 400 && step > 1e-10 {
        it += 1;
        let mut improved = false;
        for (dp, dl) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
            let (p, l) = (phi + dp * step, ln_r + dl * step);
            let c = worst(&torus(p, l));
            if c < best {
                (phi, ln_r, best) = (p, l, c);
                improved = true;
            }
        }
        if !improved {
            step *= 0.5;
        }
    }
    (ln_r.det_exp() > rho).then(|| (torus(phi, ln_r), best))
}

/// The torus of tube radius `rho` whose spine crosses the piece's (through `j` along `t`) in any direction (a fillet
/// meeting the piece at a kink; where the two cross slides along the piece's spine, `j` being only near it) nearest
/// every vertex of `facets` (the largest distance least), with that distance: the circle through `j` nearest the
/// facets' centres (`side` x the radius along each normal) to start from, then refined; None if none.
fn kinked_torus(mesh: &Mesh, facets: &[usize], j: V3, t: V3, rho: f64, side: f64) -> Option<(Surface, f64)> {
    let pts: Vec<V3> = facets.iter().map(|&f| sub(add(mesh.centroids[f], scale(mesh.normals[f], side * rho)), j)).collect();
    if pts.len() < 3 {
        return None;
    }
    // the plane through j nearest them, and the circle in it through j nearest them: |p|^2 = 2 p.c
    let mut m = [0.0; 6];
    for p in &pts {
        m = [m[0] + p[0] * p[0], m[1] + p[0] * p[1], m[2] + p[0] * p[2], m[3] + p[1] * p[1], m[4] + p[1] * p[2], m[5] + p[2] * p[2]];
    }
    let (_, vectors) = eigen3(m);
    let a0 = normalize(vectors[0]);
    let (u0, w0) = (perp(a0), cross(a0, perp(a0)));
    let (mut sxx, mut sxy, mut syy, mut bx, mut by) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for p in &pts {
        let (x, y) = (dot(*p, u0), dot(*p, w0));
        let q = 0.5 * (x * x + y * y);
        (sxx, sxy, syy, bx, by) = (sxx + x * x, sxy + x * y, syy + y * y, bx + q * x, by + q * y);
    }
    let det = sxx * syy - sxy * sxy;
    if !(det.abs() > 0.0) {
        return None;
    }
    let (cx, cy) = ((bx * syy - by * sxy) / det, (by * sxx - bx * sxy) / det);
    let c0 = add(scale(u0, cx), scale(w0, cy));
    if !(norm(c0) > rho) {
        return None;
    }
    let mut verts: Vec<V3> = facets.iter().flat_map(|&f| (0..3).map(move |k| mesh.corner(f, k))).collect();
    verts.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])).then(a[2].total_cmp(&b[2])));
    verts.dedup();
    // the axis tilted by (p, q) off a0, the centre at angle r round it from c0's direction, the radius e^l, the
    // crossing o x the tube's radius along the piece's spine from j
    let torus = |x: [f64; 5]| {
        let j = add(j, scale(t, x[4] * rho));
        let axis = normalize(add(a0, add(scale(u0, x[0]), scale(w0, x[1]))));
        let d0 = normalize(sub(c0, scale(axis, dot(c0, axis))));
        let n = add(scale(d0, x[2].det_cos()), scale(cross(axis, d0), x[2].det_sin()));
        let major = x[3].det_exp();
        Surface::Torus { axis, center: add(j, scale(n, major)), major, minor: rho }
    };
    let worst = |s: &Surface| verts.iter().map(|&v| s.distance(v).abs()).fold(0.0, f64::max);
    let mut x = [0.0, 0.0, 0.0, norm(c0).det_ln(), 0.0];
    let mut best = worst(&torus(x));
    let mut step = 0.1;
    let mut it = 0;
    while it < 800 && step > 1e-10 {
        it += 1;
        let mut improved = false;
        for k in 0..5 {
            for sign in [1.0, -1.0] {
                let mut y = x;
                y[k] += sign * step;
                let c = worst(&torus(y));
                if c < best {
                    (x, best) = (y, c);
                    improved = true;
                }
            }
        }
        if !improved {
            step *= 0.5;
        }
    }
    // least squares from there: the search on the largest distance stalls with five unknowns this coupled
    let resid = |y: &[f64], out: &mut [f64]| {
        let s = torus([y[0], y[1], y[2], y[3], y[4]]);
        for (o, &v) in out.iter_mut().zip(&verts) {
            *o = s.distance(v);
        }
    };
    if let Some((y, _)) = super::fit::levenberg_marquardt(&x, verts.len(), &resid, &[1e-7; 5], 200)
        && let [a, b, c, d, e] = y[..]
    {
        let c = worst(&torus([a, b, c, d, e]));
        if c < best {
            (x, best) = ([a, b, y[2], d, e], c);
        }
    }
    (x[3].det_exp() > rho).then(|| (torus(x), best))
}

/// continue_fillets from group `ki`, at the first of its ends where a torus goes on; whether one did.
fn continue_from(mesh: &Mesh, groups: &mut Vec<Group>, owner: &mut [i64], ki: usize, tol: f64, watch: &Watch) -> bool {
    let k = &groups[ki];
    let Some(piece) = k.fit.map(|f| f.surface) else { return false };
    let rho = match piece {
        Surface::Cylinder { radius, .. } => radius,
        Surface::Torus { minor, .. } => minor,
        _ => return false,
    };
    if k.max_deviation > tol || k.tris.len() <= COAXIAL_FACETS || !(rho > tol) {
        return false;
    }
    // the side of the facets the spine is on
    let side_sum: f64 =
        k.tris.iter().filter_map(|&f| spine_at(&piece, mesh.centroids[f]).map(|(p, _)| dot(mesh.normals[f], sub(p, mesh.centroids[f])))).sum();
    let side = if side_sum >= 0.0 { 1.0 } else { -1.0 };
    // the groups it may take facets from: small ones, and those with no surface or only doubtful on theirs (never a
    // freeform face with a surface of its own)
    let loose = |groups: &[Group], h: usize| {
        let g = &groups[h];
        let freeform = g.freeform.as_ref().is_some_and(|f| f.surface.is_some());
        h != ki
            && !g.tris.is_empty()
            && g.typed_by != SPINE_TYPED
            && !freeform
            && (g.fit.is_none() || g.max_deviation > tol || g.tris.len() <= COAXIAL_FACETS)
    };
    // the facets of those with no surface lying on the piece's own surface count as the piece's (they join it when a
    // torus goes on from it)
    let piece_side = |t: usize| side * dot(mesh.normals[t], piece.normal(mesh.centroids[t])) <= 0.0;
    let mut joined: Vec<usize> = Vec::new();
    let mut stack = groups[ki].tris.clone();
    while let Some(t) = stack.pop() {
        for e in &mesh.adjacency[t] {
            let u = e.neighbor;
            let o = owner[u];
            if o < 0 || o as usize == ki || !loose(groups, o as usize) || groups[o as usize].fit.is_some() || joined.contains(&u) {
                continue;
            }
            let on = (0..3).all(|c| piece.distance(mesh.corner(u, c)).abs() <= tol)
                && dot(mesh.normals[u], piece.normal(mesh.centroids[u])).abs() >= std::f64::consts::FRAC_1_SQRT_2;
            if on && piece_side(u) == piece_side(t) {
                joined.push(u);
                stack.push(u);
            }
        }
    }
    joined.sort_unstable();
    let in_piece = |f: usize| owner[f] == ki as i64 || joined.binary_search(&f).is_ok();
    // its ends: the loose facets beside it, in pieces sharing edges
    let beside: Vec<usize> = groups[ki]
        .tris
        .iter()
        .chain(joined.iter())
        .flat_map(|&t| mesh.adjacency[t].iter().map(|e| e.neighbor))
        .filter(|&u| !in_piece(u) && owner[u] >= 0 && loose(groups, owner[u] as usize))
        .collect::<std::collections::BTreeSet<usize>>()
        .into_iter()
        .collect();
    let mut seen: BTreeMap<usize, ()> = BTreeMap::new();
    for &c0 in &beside {
        if watch.cancelled() {
            return false;
        }
        if seen.contains_key(&c0) {
            continue;
        }
        let mut end = vec![c0];
        seen.insert(c0, ());
        let mut i = 0;
        while i < end.len() {
            for e in &mesh.adjacency[end[i]] {
                if beside.binary_search(&e.neighbor).is_ok() && !seen.contains_key(&e.neighbor) {
                    seen.insert(e.neighbor, ());
                    end.push(e.neighbor);
                }
            }
            i += 1;
        }
        // where they meet the piece: one point of its spine
        let mut at: Vec<(V3, V3)> = Vec::new();
        for &f in &end {
            for e in &mesh.adjacency[f] {
                if !in_piece(e.neighbor) {
                    continue;
                }
                for a in 0..3 {
                    let v = mesh.corner(f, a);
                    if (0..3).any(|b| mesh.corner(e.neighbor, b) == v)
                        && let Some(p) = spine_at(&piece, v)
                    {
                        at.push(p);
                    }
                }
            }
        }
        let Some(&(_, t0)) = at.first() else { continue };
        let j = scale(at.iter().fold([0.0; 3], |s, (p, _)| add(s, *p)), 1.0 / at.len() as f64);
        if at.iter().any(|(p, _)| norm(sub(*p, j)) > rho) {
            continue;
        }
        let t = normalize(at.iter().fold([0.0; 3], |s, (_, d)| add(s, if dot(*d, t0) < 0.0 { scale(*d, -1.0) } else { *d })));
        // the torus going on: fitted to the loose facets within SPINE_RINGS rings of the end, the facet furthest from
        // the best fit dropped while none holds them (a smooth continuation first, else one at a kink)
        let mut near = end.clone();
        let mut from = 0;
        for _ in 0..SPINE_RINGS {
            let till = near.len();
            for i in from..till {
                for e in &mesh.adjacency[near[i]] {
                    let o = owner[e.neighbor];
                    if o >= 0 && !in_piece(e.neighbor) && loose(groups, o as usize) && !near.contains(&e.neighbor) {
                        near.push(e.neighbor);
                    }
                }
            }
            from = till;
        }
        let mut got = None;
        while near.len() >= SPINE_FACETS && !watch.cancelled() {
            let smooth = continued_torus(mesh, &near, j, t, rho, side);
            let fit = match smooth {
                Some((s, w)) if w <= tol => Some((s, w)),
                _ => {
                    let kinked = kinked_torus(mesh, &near, j, t, rho, side);
                    match (smooth, kinked) {
                        (Some(a), Some(b)) => Some(if b.1 < a.1 { b } else { a }),
                        (a, b) => a.or(b),
                    }
                }
            };
            let Some((s, w)) = fit else { break };
            if w <= tol {
                got = Some(s);
                break;
            }
            let far = |f: usize| (0..3).map(|c| s.distance(mesh.corner(f, c)).abs()).fold(0.0, f64::max);
            let Some(k) = (0..near.len()).max_by(|&a, &b| far(near[a]).total_cmp(&far(near[b]))) else { break };
            near.remove(k);
        }
        let Some(torus) = got else {
            continue;
        };
        let facing = if dot(mesh.normals[c0], torus.normal(mesh.centroids[c0])) >= 0.0 { 1.0 } else { -1.0 };
        if !end.iter().all(|&f| on_facing(mesh, f, &torus, tol, facing)) {
            continue;
        }
        // the facets on it reached from the end, and whole groups lying on it
        let mut region: Vec<usize> = end.clone();
        let mut whole: BTreeMap<usize, bool> = BTreeMap::new();
        let mut i = 0;
        while i < region.len() {
            for e in &mesh.adjacency[region[i]] {
                let u = e.neighbor;
                let o = owner[u];
                if o < 0 || in_piece(u) || region.contains(&u) {
                    continue;
                }
                let h = o as usize;
                if loose(groups, h) {
                    if on_facing(mesh, u, &torus, tol, facing) {
                        region.push(u);
                    }
                } else if !matches!(groups[h].fit.map(|f| f.surface), Some(Surface::Cylinder { .. } | Surface::Torus { .. }))
                    && *whole.entry(h).or_insert_with(|| groups[h].tris.iter().all(|&f| on_facing(mesh, f, &torus, tol, facing)))
                {
                    let add: Vec<usize> = groups[h].tris.iter().copied().filter(|f| !region.contains(f)).collect();
                    region.extend(add);
                }
            }
            i += 1;
        }
        // a bend leaving the piece's surface (by SPINE_OFF x its radius: a narrow band beside a wide tube's rim stays near
        // it, fitting some gentle bend of it), on enough facets and rows across the tube to pin the bend down
        let off = region.iter().flat_map(|&f| (0..3).map(move |c| mesh.corner(f, c))).map(|v| piece.distance(v).abs()).fold(0.0, f64::max);
        if region.len() < SPINE_FACETS || off < SPINE_OFF * rho {
            continue;
        }
        let mut rows: Vec<V3> = Vec::new();
        for &f in &region {
            for c in 0..3 {
                let v = mesh.corner(f, c);
                if let Some((p, _)) = spine_at(&torus, v) {
                    let r = normalize(sub(v, p));
                    if !rows.iter().any(|&q| dot(q, r) >= COAXIAL_APART.det_cos()) {
                        rows.push(r);
                    }
                }
            }
        }
        let span = rows.iter().flat_map(|&a| rows.iter().map(move |&b| dot(a, b).clamp(-1.0, 1.0).det_acos())).fold(0.0, f64::max);
        if rows.len() < SPINE_FACETS || span < SPINE_SPAN {
            continue;
        }
        region.sort_unstable();
        let painted = groups[owner[c0] as usize].painted;
        if !joined.is_empty() {
            give(mesh, groups, owner, &joined, ki);
            for &f in &joined {
                owner[f] = ki as i64;
            }
            let mut tris = groups[ki].tris.clone();
            tris.extend(joined.iter().copied());
            tris.sort_unstable();
            let (fit, max_deviation) = fit_on(&tris, mesh, &piece);
            let g = &mut groups[ki];
            (g.tris, g.fit, g.max_deviation, g.supergroup) = (tris, Some(fit), max_deviation, None);
        }
        let id = groups.len();
        give(mesh, groups, owner, &region, id);
        let (fit, max_deviation) = fit_on(&region, mesh, &torus);
        for &f in &region {
            owner[f] = id as i64;
        }
        groups.push(Group {
            id,
            tris: region,
            painted,
            kind: Some(Kind::Torus),
            fit: Some(fit),
            max_deviation,
            typed_by: SPINE_TYPED,
            supergroup: None,
            freeform: None,
        });
        return true;
    }
    false
}

/// Facets `taken` (sorted) leave the groups holding them for group `to`: a group left with facets keeps its surface,
/// refitted to them; one left empty, or changed, leaves its supergroup.
fn give(mesh: &Mesh, groups: &mut [Group], owner: &[i64], taken: &[usize], to: usize) {
    let mut from: Vec<usize> = taken.iter().filter_map(|&f| usize::try_from(owner[f]).ok()).filter(|&h| h != to).collect();
    from.sort_unstable();
    from.dedup();
    for h in from {
        let Some(g) = groups.get_mut(h) else { continue };
        g.tris.retain(|f| !taken.contains(f));
        g.supergroup = None;
        if !g.tris.is_empty()
            && let Some(f) = g.fit
        {
            let (fit, dev) = fit_on(&g.tris, mesh, &f.surface);
            (g.fit, g.max_deviation) = (Some(fit), dev);
        }
    }
}

/// A ROUND THAT GOES ON STRAIGHT. A fillet that runs round a corner and along a straight edge is a torus that goes on
/// as a cylinder: where they meet, the cylinder's axis is the tangent of the torus's centre circle and its radius the
/// torus's tube radius. A ball end that goes on as a rod is a sphere that goes on as a cylinder: its axis runs through
/// the sphere's centre, along the planes of the rod's facets and across the circle where they meet, and its radius is
/// the sphere's. Either pins the cylinder down entirely, so a small round whose straight run was meshed with a few
/// chords, each painted as a plane, is found from the exact torus or sphere beside it: the plane groups next to one
/// whose every vertex lies on the cylinder going on from it (and whose facets face across it) are joined, with those
/// beside them on the same cylinder, into one group on it. Planes in a supergroup keep theirs. Returns how many
/// groups were joined into others (left empty, for the caller to drop).
pub fn round_continuations(mesh: &Mesh, groups: &mut [Group], owner: &mut [i64], watch: &Watch) -> usize {
    let tol = mesh.exact();
    let free_plane =
        |g: &Group| g.supergroup.is_none() && g.max_deviation <= tol && g.fit.is_some_and(|f| matches!(f.surface, Surface::Plane { .. }));
    // each plane beside a torus or sphere that lies on the cylinder going on from it
    let mut on: BTreeMap<usize, Surface> = BTreeMap::new();
    for ti in 0..groups.len() {
        if watch.cancelled() {
            break;
        }
        let t = &groups[ti];
        let Some(round) = t.fit.map(|f| f.surface).filter(|s| matches!(s, Surface::Torus { .. } | Surface::Sphere { .. })) else { continue };
        if t.max_deviation > tol || t.tris.is_empty() {
            continue;
        }
        for h in next_to(mesh, owner, &t.tris, ti) {
            if on.contains_key(&h) || !free_plane(&groups[h]) {
                continue;
            }
            let Some(Surface::Plane { normal, .. }) = groups[h].fit.map(|f| f.surface) else { continue };
            // a facet of the plane against the round, and the cylinders going on from it at its vertices
            let Some(&f) = groups[h].tris.iter().find(|&&f| mesh.adjacency[f].iter().any(|e| owner[e.neighbor] == ti as i64)) else { continue };
            let candidates = (0..3).filter_map(|k| {
                let p = &mesh.positions[9 * f + 3 * k..9 * f + 3 * k + 3];
                let v = [p[0], p[1], p[2]];
                match round {
                    Surface::Torus { axis, center, major, minor } => {
                        let d = sub(v, center);
                        let radial = sub(d, scale(axis, dot(d, axis)));
                        (norm(radial) > 0.0).then(|| {
                            let rn = normalize(radial);
                            Surface::Cylinder { axis: normalize(cross(axis, rn)), point: add(center, scale(rn, major)), radius: minor }
                        })
                    }
                    Surface::Sphere { center, radius } => {
                        let along = cross(normal, sub(v, center));
                        (norm(along) > 0.0).then(|| Surface::Cylinder { axis: normalize(along), point: center, radius })
                    }
                    _ => None,
                }
            });
            for s in candidates {
                if on_cylinder(mesh, &groups[h].tris, &s, tol) {
                    on.insert(h, s);
                    break;
                }
            }
        }
    }
    // joined: the planes found, each with those beside it on the same cylinder
    let mut joined = 0;
    let mut done: BTreeMap<usize, ()> = BTreeMap::new();
    let found: Vec<(usize, Surface)> = on.into_iter().collect();
    for (h0, s) in found {
        if done.contains_key(&h0) {
            continue;
        }
        let mut set = vec![h0];
        done.insert(h0, ());
        let mut i = 0;
        while i < set.len() {
            for h in next_to(mesh, owner, &groups[set[i]].tris, set[i]) {
                if !done.contains_key(&h) && free_plane(&groups[h]) && on_cylinder(mesh, &groups[h].tris, &s, tol) {
                    done.insert(h, ());
                    set.push(h);
                }
            }
            i += 1;
        }
        let mut tris: Vec<usize> = set.iter().flat_map(|&h| groups[h].tris.iter().copied()).collect();
        tris.sort_unstable();
        let (fit, max_deviation) = fit_on(&tris, mesh, &s);
        for &h in &set[1..] {
            groups[h].tris.clear();
            joined += 1;
        }
        for &t in &tris {
            owner[t] = h0 as i64;
        }
        let g = &mut groups[h0];
        (g.tris, g.kind, g.fit, g.max_deviation, g.freeform) = (tris, Some(Kind::Cylinder), Some(fit), max_deviation, None);
        g.typed_by = "a round going on straight: the cylinder the torus or sphere beside it pins down";
    }
    joined
}

/// Every vertex of `tris` within `tol` of cylinder `s`, and every facet facing across it (its normal within 45
/// degrees of the radial direction, all one way).
fn on_cylinder(mesh: &Mesh, tris: &[usize], s: &Surface, tol: f64) -> bool {
    let Surface::Cylinder { axis, point, .. } = *s else { return false };
    if worst_distance(tris, mesh, s, tol) > tol {
        return false;
    }
    let facing: Vec<f64> = tris
        .iter()
        .filter(|&&t| !mesh.degenerate[t])
        .map(|&t| {
            let d = sub(mesh.centroids[t], point);
            let radial = sub(d, scale(axis, dot(d, axis)));
            if norm(radial) > 0.0 { dot(normalize(radial), mesh.normals[t]) } else { 0.0 }
        })
        .collect();
    let half = std::f64::consts::FRAC_1_SQRT_2;
    !facing.is_empty() && (facing.iter().all(|&c| c >= half) || facing.iter().all(|&c| c <= -half))
}

/// fillet_pieces: at most this many strips (a group of more is no handful of flats and chords), faces this nearly
/// parallel are no fillet's (radians), and the largest tilt off the axis of a fillet's facet (meshers cut across
/// the chords now and then).
const FILLET_STRIPS: usize = 64;
const FILLET_ANGLE: f64 = std::f64::consts::PI / 180.0;
const FILLET_TILT: f64 = std::f64::consts::PI / 12.0;

/// A face a fillet may join: a strip of the group, or an exact plane beside it; its plane faces as its facets do.
#[derive(Clone, Copy, PartialEq)]
enum Wall {
    Strip(usize),
    Beside(usize),
}

/// fillet_patches' split of group `gi`: its fillets, each a cylinder, and its other strips, each a plane, covering
/// the group; None unless at least one fillet is found.
fn fillet_pieces(mesh: &Mesh, groups: &[Group], owner: &[i64], gi: usize, tol: f64) -> Option<Vec<(Vec<usize>, Surface)>> {
    let tris = &groups[gi].tris;
    let mut strip_of: BTreeMap<usize, usize> = BTreeMap::new();
    let mut strips: Vec<Vec<usize>> = Vec::new();
    let same = (0.1f64).to_radians().det_cos();
    for &t in tris {
        if strip_of.contains_key(&t) || mesh.degenerate[t] {
            continue;
        }
        let id = strips.len();
        let mut strip = vec![t];
        strip_of.insert(t, id);
        let mut i = 0;
        while i < strip.len() {
            for e in &mesh.adjacency[strip[i]] {
                let n = e.neighbor;
                if owner[n] == gi as i64 && !mesh.degenerate[n] && !strip_of.contains_key(&n) && dot(mesh.normals[n], mesh.normals[t]) >= same {
                    strip_of.insert(n, id);
                    strip.push(n);
                }
            }
            i += 1;
        }
        strips.push(strip);
        if strips.len() > FILLET_STRIPS {
            return None;
        }
    }
    if strips.len() < 2 {
        return None;
    }
    let facing = |f: &[usize]| f.iter().fold([0.0; 3], |a, &t| add(a, scale(mesh.normals[t], mesh.areas[t])));
    let oriented = |s: Surface, f: &[usize]| match s {
        Surface::Plane { origin, normal } => Some((origin, if dot(normal, facing(f)) < 0.0 { scale(normal, -1.0) } else { normal })),
        _ => None,
    };
    // each strip on its plane
    let mut planes: Vec<(V3, V3)> = Vec::new();
    for strip in &strips {
        let s = fit_region_as(Kind::Plane, strip, mesh)?.surface;
        if worst_distance(strip, mesh, &s, tol) > tol {
            return None;
        }
        planes.push(oriented(s, strip)?);
    }
    // a degenerate facet goes with a strip next to it whose plane holds it
    for &t in tris {
        if strip_of.contains_key(&t) {
            continue;
        }
        let k = mesh.adjacency[t].iter().find_map(|e| {
            let k = *strip_of.get(&e.neighbor)?;
            let (origin, normal) = planes[k];
            (worst_distance(&[t], mesh, &Surface::Plane { origin, normal }, tol) <= tol).then_some(k)
        })?;
        strip_of.insert(t, k);
        strips[k].push(t);
    }
    // the faces: the strips and the exact planes beside the group
    let mut walls: Vec<(Wall, V3, V3)> = (0..strips.len()).map(|k| (Wall::Strip(k), planes[k].0, planes[k].1)).collect();
    for h in next_to(mesh, owner, tris, gi) {
        let g = &groups[h];
        if g.max_deviation <= tol
            && let Some(f) = g.fit
            && let Some((origin, normal)) = oriented(f.surface, &g.tris)
        {
            walls.push((Wall::Beside(h), origin, normal));
        }
    }
    let touches = |t: usize, w: Wall| {
        mesh.adjacency[t].iter().any(|e| match w {
            Wall::Strip(k) => strip_of.get(&e.neighbor) == Some(&k),
            Wall::Beside(h) => owner[e.neighbor] == h as i64,
        })
    };
    // the pairs of faces, the widest angle first
    let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
    for a in 0..walls.len() {
        for b in a + 1..walls.len() {
            let angle = dot(walls[a].2, walls[b].2).clamp(-1.0, 1.0).det_acos();
            if angle > FILLET_ANGLE && angle < std::f64::consts::PI - FILLET_ANGLE {
                pairs.push((angle, a, b));
            }
        }
    }
    pairs.sort_by(|x, y| y.0.total_cmp(&x.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2)));
    let mut taken = vec![false; strips.len()];
    let mut fillets: Vec<(Vec<usize>, Surface)> = Vec::new();
    for (angle, a, b) in pairs {
        let ((wa, oa, na), (wb, ob, nb)) = (walls[a], walls[b]);
        if [wa, wb].iter().any(|w| matches!(w, Wall::Strip(k) if taken[*k])) {
            continue;
        }
        let axis = normalize(cross(na, nb));
        // the strips facing between the two faces, about the axis
        let between = |n: V3| {
            let p = sub(n, scale(axis, dot(n, axis)));
            let l = norm(p);
            if l <= 0.0 || dot(n, axis).abs() > FILLET_TILT.det_sin() {
                return false;
            }
            let p = scale(p, 1.0 / l);
            let (x, y) = (dot(na, p).clamp(-1.0, 1.0).det_acos(), dot(p, nb).clamp(-1.0, 1.0).det_acos());
            x > FILLET_ANGLE / 2.0 && y > FILLET_ANGLE / 2.0 && x + y <= angle + FILLET_ANGLE / 2.0
        };
        let cand: Vec<usize> = (0..strips.len())
            .filter(|&k| !taken[k] && wa != Wall::Strip(k) && wb != Wall::Strip(k) && strips[k].iter().all(|&t| between(mesh.normals[t])))
            .collect();
        // connected sets of them reaching both faces
        let mut seen: BTreeMap<usize, ()> = BTreeMap::new();
        for &k0 in &cand {
            if seen.contains_key(&k0) {
                continue;
            }
            let mut set = vec![k0];
            seen.insert(k0, ());
            let mut i = 0;
            while i < set.len() {
                for &t in &strips[set[i]] {
                    for e in &mesh.adjacency[t] {
                        if let Some(&k) = strip_of.get(&e.neighbor)
                            && !seen.contains_key(&k)
                            && cand.contains(&k)
                        {
                            seen.insert(k, ());
                            set.push(k);
                        }
                    }
                }
                i += 1;
            }
            let facets: Vec<usize> = set.iter().flat_map(|&k| strips[k].iter().copied()).collect();
            if !(facets.iter().any(|&t| touches(t, wa)) && facets.iter().any(|&t| touches(t, wb))) {
                continue;
            }
            let Some(s) = tangent_cylinder(mesh, &facets, (oa, na), (ob, nb), axis, tol) else {
                continue;
            };
            for &k in &set {
                taken[k] = true;
            }
            let mut facets = facets;
            facets.sort_unstable();
            fillets.push((facets, s));
        }
    }
    if fillets.is_empty() {
        return None;
    }
    let mut pieces = fillets;
    for (k, strip) in strips.iter().enumerate() {
        if !taken[k] {
            let mut f = strip.clone();
            f.sort_unstable();
            let (origin, normal) = planes[k];
            pieces.push((f, Surface::Plane { origin, normal }));
        }
    }
    Some(pieces)
}

/// The cylinder along `axis` tangent to planes `a` and `b` (origin, normal) that every vertex of `facets` lies on
/// within `tol`, with some vertex off both planes; None if there is none. Its centre is r along w from the planes'
/// line, w the direction as far from each (±1) as each other; each vertex, d off that line across the axis, gives
/// the radii r with |d - r w| = r: (|w|^2 - 1) r^2 - 2 (d.w) r + |d|^2 = 0.
fn tangent_cylinder(mesh: &Mesh, facets: &[usize], a: (V3, V3), b: (V3, V3), axis: V3, tol: f64) -> Option<Surface> {
    let ((oa, na), (ob, nb)) = (a, b);
    let c = dot(na, nb);
    let (da, db) = (dot(na, oa), dot(nb, ob));
    let den = dot(na, cross(nb, axis));
    if den.abs() < 1e-12 {
        return None;
    }
    let p0 = scale(add(scale(cross(nb, axis), da), scale(cross(axis, na), db)), 1.0 / den);
    let mut verts: Vec<V3> = facets
        .iter()
        .flat_map(|&t| {
            (0..3).map(move |k| {
                let p = &mesh.positions[9 * t + 3 * k..9 * t + 3 * k + 3];
                [p[0], p[1], p[2]]
            })
        })
        .collect();
    verts.sort_by(|x, y| x[0].total_cmp(&y[0]).then(x[1].total_cmp(&y[1])).then(x[2].total_cmp(&y[2])));
    verts.dedup();
    let across = |v: V3| {
        let d = sub(v, p0);
        sub(d, scale(axis, dot(d, axis)))
    };
    // some vertex off both faces: no single chamfer
    if !verts.iter().any(|&v| dot(sub(v, oa), na).abs() > tol && dot(sub(v, ob), nb).abs() > tol) {
        return None;
    }
    let qa = (1.0 - c) / (1.0 + c);
    let step = (verts.len() / 32).max(1);
    let mut best: Option<(f64, Surface)> = None;
    for sign in [-1.0, 1.0] {
        let w = scale(add(na, nb), sign / (1.0 + c));
        for &v in verts.iter().step_by(step) {
            let d = across(v);
            let (bw, dd) = (dot(d, w), dot(d, d));
            let disc = bw * bw - qa * dd;
            if disc < 0.0 {
                continue;
            }
            for r in [(bw - disc.sqrt()) / qa, (bw + disc.sqrt()) / qa] {
                if !(r.is_finite() && r > tol) {
                    continue;
                }
                let s = Surface::Cylinder { axis, point: add(p0, scale(w, r)), radius: r };
                let worst = verts.iter().map(|&v| (norm(sub(across(v), scale(w, r))) - r).abs()).fold(0.0, f64::max);
                if worst <= tol && best.as_ref().is_none_or(|(b, _)| worst < *b) {
                    best = Some((worst, s));
                }
            }
        }
    }
    best.map(|(_, s)| s)
}

/// A group splits into at most this many groups (pieces and parts not joining a neighbour).
const SPLIT_GROUPS: usize = 3;
/// Seeds whose patches give no piece a split of a patch may have (split_patches) before it stops looking.
const SPLIT_MISSES: usize = 8;

/// Splits a freeform group with no surface (no B-spline form holds it), or an analytic group only doubtful on its
/// surface, into exact analytic pieces and a freeform rest: a gear tooth's flank painted with the cylinder at its
/// root is a patch; apart they are a cylinder and a ruled flank, as on the other teeth. Every facet is tried as a
/// seed (split_exact, no share of the area required, up to SPLIT_MISSES seeds without a piece). Each connected part of the rest goes to the first that holds
/// it: an exact analytic neighbour, as it is; a neighbouring ruled or extruded group, refitted with it; a piece,
/// refitted with it; smaller than a piece, the simplest analytic type (bevelgear: the small face between a root
/// and a flank, a 2 or 3 facet cone on the other teeth); a freeform face of its own (for a facet or two, any
/// extrusion: the last resort). Nothing holding a part, the group stays as it was. A piece on an exact neighbour's
/// surface joins that neighbour; the others are new groups, after the rest (ids stay as they are), at most
/// SPLIT_GROUPS of them with the group itself. Returns how many
/// groups were split. A group all of whose pieces joined neighbours is left empty, for the caller to drop.
pub fn split_patches(mesh: &Mesh, groups: &mut Vec<Group>, owner: &mut [i64], watch: &Watch) -> usize {
    use super::freeform::{Freeform, FreeformKind, describe};
    let tol = mesh.exact();
    let simple = |f: &Freeform, worst: f64| f.kind != FreeformKind::Patch && f.surface.is_some() && worst <= tol;
    // freeform groups with no surface, and analytic groups only doubtful on theirs
    let patches: Vec<usize> = (0..groups.len())
        .filter(|&g| {
            let g = &groups[g];
            let patch = g.freeform.as_ref().is_some_and(|f| f.surface.is_none());
            let doubtful = g.fit.is_some() && !(g.max_deviation <= tol);
            (patch || doubtful) && g.supergroup.is_none() && g.tris.len() >= 2 * PIECE_MIN
        })
        .collect();
    // each group's split, from its facets and its exact neighbours' surfaces: found in parallel, found again for a
    // group whose neighbours an earlier split changed
    let inputs = |groups: &[Group], owner: &[i64], gi: usize| {
        let around: Vec<Surface> =
            exact_near(mesh, groups, owner, &groups[gi].tris, gi).iter().filter_map(|&h| groups[h].fit.map(|f| f.surface)).collect();
        (groups[gi].tris.clone(), around)
    };
    let radii = known_radii(mesh, groups, tol);
    let mut found = par_map(patches.len(), |i| {
        let (tris, around) = inputs(groups, owner, patches[i]);
        let f = split_exact(mesh, &tris, &around, &radii, tol, 0.0, SPLIT_MISSES, watch);
        (tris, around, f)
    });
    let mut split = 0;
    for (i, &gi) in patches.iter().enumerate() {
        if watch.cancelled() {
            break;
        }
        let (tris, around) = inputs(groups, owner, gi);
        let f = if (&tris, &around) == (&found[i].0, &found[i].1) {
            found[i].2.take()
        } else {
            split_exact(mesh, &tris, &around, &radii, tol, 0.0, SPLIT_MISSES, watch)
        };
        let Some((mut pieces, rest)) = f else {
            continue;
        };
        if pieces.is_empty() {
            continue;
        }
        // where each part of the rest goes: a neighbouring freeform group (refitted), a group of its own, a piece
        let mut joins: BTreeMap<usize, (Vec<usize>, Freeform, f64)> = BTreeMap::new();
        let mut own: Vec<(Vec<usize>, Freeform, f64)> = Vec::new();
        let mut ok = true;
        let mut give: BTreeMap<usize, usize> = BTreeMap::new();
        for part in mesh.parts(&rest) {
            // an exact analytic neighbour's surface holding it
            let on =
                exact_near(mesh, groups, owner, &part, gi).into_iter().find(|&h| groups[h].fit.is_some_and(|f| holds(&part, mesh, &f.surface, tol)));
            if let Some(h) = on {
                give.extend(part.iter().map(|&t| (t, h)));
                continue;
            }
            let mut next = next_to(mesh, owner, &part, gi);
            next.retain(|&h| groups[h].supergroup.is_none() && groups[h].freeform.as_ref().is_some_and(|f| simple(f, groups[h].max_deviation)));
            let joined = next.iter().find_map(|&h| {
                let mut tris = joins.get(&h).map_or_else(|| groups[h].tris.clone(), |j| j.0.clone());
                tris.extend(&part);
                tris.sort_unstable();
                let (f, worst) = describe(&tris, mesh);
                simple(&f, worst).then_some((h, (tris, f, worst)))
            });
            if let Some((h, j)) = joined {
                joins.insert(h, j);
                continue;
            }
            // a piece's surface, refitted with it, holding both
            let refit = pieces.iter().enumerate().find_map(|(k, p)| {
                let mut tris = p.0.clone();
                tris.extend(&part);
                let f = fit_region_as(p.1.kind(), &tris, mesh)?;
                holds(&tris, mesh, &f.surface, tol).then_some((k, tris, f.surface))
            });
            if let Some((k, tris, s)) = refit {
                pieces[k] = (tris, s);
                continue;
            }
            // each facet on an exact analytic neighbour's surface, though no one of them holds it all
            if let Some(each) = facet_by_facet(mesh, groups, owner, &part, gi, tol) {
                give.extend(each);
                continue;
            }
            // a face of its own: smaller than a piece, the simplest analytic type holding it; else freeform (a
            // facet or two fits any extrusion: only the last resort for a small part)
            if part.len() < PIECE_MIN
                && let Some(s) = holding(&part, mesh, tol, &Kind::ALL)
            {
                pieces.push((part, s));
                continue;
            }
            let (f, worst) = describe(&part, mesh);
            if simple(&f, worst) {
                own.push((part, f, worst));
                continue;
            }
            ok = false;
            break;
        }
        if !ok {
            continue;
        }
        // a few faces, or it stays as it was: a doubtful helicoid (wormgear) cut into many small pieces only makes
        // the outlines longer
        let held: Vec<bool> = pieces
            .iter()
            .map(|(tris, _)| {
                exact_near(mesh, groups, owner, tris, gi).iter().any(|&h| groups[h].fit.is_some_and(|f| holds(tris, mesh, &f.surface, tol)))
            })
            .collect();
        let alone = held.iter().filter(|h| !**h).count();
        // with no part of its own the group keeps its first piece, held by a neighbour or not: a group too
        let kept_held = own.is_empty() && held.first() == Some(&true);
        if alone + own.len() + usize::from(kept_held) > SPLIT_GROUPS {
            continue;
        }
        let painted = groups[gi].painted;
        hand_over(mesh, groups, owner, &give);
        for (h, (tris, f, worst)) in joins {
            for &t in &tris {
                owner[t] = h as i64;
            }
            let hg = &mut groups[h];
            hg.tris = tris;
            hg.max_deviation = worst;
            hg.typed_by = super::freeform::typed_by(f.kind);
            hg.freeform = Some(f);
        }
        // the group keeps its largest part (or, with none, its largest piece)
        own.sort_by_key(|p| std::cmp::Reverse(p.0.len()));
        let mut kept = false;
        for (tris, f, worst) in own {
            let typed_by = super::freeform::typed_by(f.kind);
            if !kept {
                let g = &mut groups[gi];
                g.tris = tris;
                g.max_deviation = worst;
                g.typed_by = typed_by;
                g.freeform = Some(f);
                g.kind = None;
                g.fit = None;
                kept = true;
                continue;
            }
            let id = groups.len();
            for &t in &tris {
                owner[t] = id as i64;
            }
            groups.push(Group { id, tris, painted, kind: None, fit: None, max_deviation: worst, typed_by, supergroup: None, freeform: Some(f) });
        }
        if !kept {
            groups[gi].tris.clear();
        }
        for (mut tris, s) in pieces {
            tris.sort_unstable();
            // on an exact neighbour's surface: that neighbour's, though it leaves the group empty (paint.rs drops it:
            // 00004361_022's patch, all of it on its cylinder, was a cone of its own)
            let near = exact_near(mesh, groups, owner, &tris, gi);
            let on = near.iter().find(|&&h| groups[h].fit.is_some_and(|f| holds(&tris, mesh, &f.surface, tol)));
            if let Some(&h) = on {
                let give: BTreeMap<usize, usize> = tris.iter().map(|&t| (t, h)).collect();
                hand_over(mesh, groups, owner, &give);
                continue;
            }
            let (fit, max_deviation) = fit_on(&tris, mesh, &s);
            let (kind, typed_by) = (Some(s.kind()), "split: an exact piece of a freeform patch");
            if groups[gi].tris.is_empty() {
                // the group itself becomes its first piece
                for &t in &tris {
                    owner[t] = gi as i64;
                }
                let g = &mut groups[gi];
                (g.tris, g.kind, g.fit, g.max_deviation, g.typed_by, g.freeform) = (tris, kind, Some(fit), max_deviation, typed_by, None);
                continue;
            }
            let id = groups.len();
            for &t in &tris {
                owner[t] = id as i64;
            }
            groups.push(Group { id, tris, painted, kind, fit: Some(fit), max_deviation, typed_by, supergroup: None, freeform: None });
        }
        split += 1;
    }
    split
}

/// Regrows the regions without a surface (connected facets of groups with no fit) as a few exact faces: a freeform
/// group is often simple faces painting merged (a hole's cylinder and the cones of its chamfers, coarsely
/// tessellated: no two neighbouring facets fit a plane, so growth found no surface). A region is replaced only when
/// split_exact finds it to be at most MAX_PIECES large exact pieces; the rest stays as it was. Returns the groups
/// (renumbered) and how many regions were regrown. `owner` follows.
pub fn regrow_freeform(mesh: &Mesh, groups: Vec<Group>, owner: &mut [i64], watch: &Watch) -> (Vec<Group>, usize) {
    let tol = mesh.exact();
    let no_fit: Vec<bool> = groups.iter().map(|g| g.fit.is_none()).collect();
    let free_tri = |t: usize| owner[t] >= 0 && no_fit[owner[t] as usize];
    let radii = known_radii(mesh, &groups, tol);
    // connected regions of facets without a surface
    let free: Vec<usize> = (0..mesh.count).filter(|&t| free_tri(t)).collect();
    let regions = mesh.parts(&free);
    let found = par_map(regions.len(), |i| {
        let region = &regions[i];
        // the exact surfaces of the groups round it
        let around: Vec<Surface> = next_to(mesh, owner, region, usize::MAX)
            .into_iter()
            .filter(|&h| !no_fit[h] && groups[h].max_deviation <= tol)
            .filter_map(|h| groups[h].fit.map(|f| f.surface))
            .collect();
        split_exact(mesh, region, &around, &radii, tol, REGROWN, MISSES, watch)
    });
    let regrown = found.iter().filter(|f| f.is_some()).count();
    if regrown == 0 {
        return (groups, 0);
    }
    // the regrown regions' facets leave their groups
    let mut out: Vec<Group> = groups;
    let mut new_groups: Vec<Group> = Vec::new();
    for (i, f) in found.into_iter().enumerate() {
        let Some((pieces, left)) = f else { continue };
        let painted = out[owner[regions[i][0]] as usize].painted;
        for t in &regions[i] {
            owner[*t] = -2;
        }
        for (tris, s) in pieces {
            let (fit, max_deviation) = fit_on(&tris, mesh, &s);
            new_groups.push(Group {
                id: 0,
                tris,
                painted,
                kind: Some(s.kind()),
                fit: Some(fit),
                max_deviation,
                typed_by: "regrown: an exact piece of a freeform region",
                supergroup: None,
                freeform: None,
            });
        }
        if !left.is_empty() {
            let mut tris = left;
            tris.sort_unstable();
            new_groups.push(Group {
                id: 0,
                tris,
                painted,
                kind: None,
                fit: None,
                max_deviation: f64::NAN,
                typed_by: "freeform (no surface fits it exactly)",
                supergroup: None,
                freeform: None,
            });
        }
    }
    for g in out.iter_mut() {
        g.tris.retain(|&t| owner[t] != -2);
    }
    out.extend(new_groups);
    renumber(&mut out, owner);
    (out, regrown)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;

    /// Two rows of facets, 72 round, between circles on the torus of radii 0.4 and 11.8 about z, at these angles
    /// round its tube.
    fn two_rows(angles: [f64; 3]) -> Mesh {
        rows_on(0.4, 11.8, 72, angles)
    }

    /// The same on the torus of radii `major` and `minor` (a sphere when `major` is 0), `n` round.
    fn rows_on(major: f64, minor: f64, n: u32, angles: [f64; 3]) -> Mesh {
        let at = |phi: f64, j: u32| {
            let (s, c) = phi.to_radians().det_sin_cos();
            let (sa, ca) = (std::f64::consts::TAU * f64::from(j % n) / f64::from(n)).det_sin_cos();
            let r = major + minor * c;
            [r * ca, r * sa, minor * s]
        };
        let mut p = Vec::new();
        for j in 0..n {
            for w in angles.windows(2) {
                let q = [at(w[0], j), at(w[0], j + 1), at(w[1], j + 1), at(w[1], j)];
                for t in [[q[0], q[1], q[2]], [q[0], q[2], q[3]]] {
                    p.extend(t.into_iter().flatten());
                }
            }
        }
        let mut mesh = Mesh::new(p).unwrap();
        mesh.set_tolerance(0.05).unwrap();
        mesh
    }

    /// #38379: rows that turn 19 and 40 degrees are two cones; two that turn 30 each stay the torus they are on.
    #[test]
    fn unevenly_turning_bands_are_cones_not_a_torus() {
        let torus = Surface::Torus { axis: [0.0, 0.0, 1.0], center: [0.0; 3], major: 0.4, minor: 11.8 };
        let uneven = two_rows([-56.0, -37.0, 3.0]);
        let all: Vec<usize> = (0..uneven.count).collect();
        let bands = uneven_bands(&all, &uneven, &torus).unwrap();
        assert!(bands.iter().all(|(tris, s)| tris.len() == 144 && s.kind() == Kind::Cone), "{bands:?}");
        let even = two_rows([-56.0, -26.0, 4.0]);
        assert!(uneven_bands(&all, &even, &torus).is_none());
    }

    /// Facets 72 round about z between circles of these radii and heights, each row after the first as part of one
    /// group on `round` and the first as a group on `face`.
    fn beside_a_face(circles: [(f64, f64); 4], face: Surface, round: Surface) -> (Mesh, Vec<Group>, Vec<i64>) {
        let at = |(r, z): (f64, f64), j: u32| {
            let (sin, cos) = (std::f64::consts::TAU * f64::from(j % 72) / 72.0).det_sin_cos();
            [r * cos, r * sin, z]
        };
        let mut p = Vec::new();
        for w in circles.windows(2) {
            for j in 0..72 {
                let q = [at(w[0], j), at(w[0], j + 1), at(w[1], j + 1), at(w[1], j)];
                for t in [[q[0], q[1], q[2]], [q[0], q[2], q[3]]] {
                    p.extend(t.into_iter().flatten());
                }
            }
        }
        let mut mesh = Mesh::new(p).unwrap();
        mesh.set_tolerance(0.05).unwrap();
        // two facets a step, 72 steps a row
        let owner: Vec<i64> = (0..mesh.count).map(|t| i64::from(t >= 144)).collect();
        let groups = [((0..144).collect::<Vec<usize>>(), face), ((144..mesh.count).collect(), round)].into_iter().enumerate();
        let groups = groups
            .map(|(id, (tris, s))| {
                let (fit, max_deviation) = fit_on(&tris, &mesh, &s);
                Group { id, tris, painted: None, kind: Some(s.kind()), fit: Some(fit), max_deviation, typed_by: "", supergroup: None, freeform: None }
            })
            .collect();
        (mesh, groups, owner)
    }

    /// #38776: an edge rounded by 10 mm between radius 15 and 22.66, meshed in rows that turn 34° and 16°. Beside a
    /// flat face it goes on smoothly from it and stays the torus; beside a cone climbing 1 in 10 to the same circle
    /// the same rows go on smoothly from nothing, and are two cones.
    #[test]
    fn uneven_rows_going_on_from_a_flat_face_stay_the_round() {
        let torus = Surface::Torus { axis: [0.0, 0.0, 1.0], center: [0.0, 0.0, 20.0], major: 15.0, minor: 10.0 };
        let on = |angle: f64| {
            let (sin, cos) = angle.to_radians().det_sin_cos();
            (15.0 + 10.0 * sin, 20.0 + 10.0 * cos)
        };
        let flat = Surface::Plane { origin: [0.0, 0.0, 30.0], normal: [0.0, 0.0, 1.0] };
        let climbing = Surface::Cone { axis: [0.0, 0.0, 1.0], apex: [0.0, 0.0, 28.5], half_angle: 10.0_f64.det_atan2(1.0) };
        for (height, face, parted) in [(30.0, flat, 0), (29.0, climbing, 1)] {
            let (mesh, mut groups, mut owner) = beside_a_face([(5.0, height), on(0.0), on(34.0), on(50.0)], face, torus);
            assert_eq!(part_uneven_bands(&mesh, &mut groups, &mut owner), parted, "from height {height}");
            assert_eq!(groups.len(), 2 + parted);
            let kind = if parted == 0 { Kind::Torus } else { Kind::Cone };
            assert!(groups[1..].iter().all(|g| g.kind == Some(kind)), "from height {height}");
            // a kernel that refuses the round is offered its two cones, which the conversion then tells of
            let cones = without_made_rounds(&mesh, &groups, &owner);
            assert_eq!(cones.is_some(), parted == 0, "from height {height}");
            if let Some((cones, owner)) = cones {
                assert_eq!(cones.len(), 3);
                assert!(cones[1..].iter().all(|g| g.kind == Some(Kind::Cone) && g.typed_by == ALSO_ROUND));
                assert!(cones.iter().all(|g| g.tris.iter().all(|&t| owner[t] == g.id as i64)));
            }
        }
    }

    /// #38776: rows of a ball that turn 30° and 20° are on one ball centred on their axis, and stay it with nothing
    /// beside them; with the middle circle 0.03 mm lower, still within the tolerance of the ball, they are cones.
    #[test]
    fn uneven_rows_of_a_ball_stay_the_ball() {
        let ball = Surface::Sphere { center: [0.0; 3], radius: 20.0 };
        for (lower, stays) in [(0.0, true), (0.03, false)] {
            let on = |angle: f64, lower: f64| {
                let (sin, cos) = angle.to_radians().det_sin_cos();
                (20.0 * cos, 20.0 * sin - lower)
            };
            let (out, rim) = on(10.0, 0.0);
            let flat = Surface::Plane { origin: [0.0, 0.0, rim], normal: [0.0, 0.0, 1.0] };
            let (mesh, groups, owner) = beside_a_face([(5.0, rim), (out, rim), on(40.0, lower), on(60.0, 0.0)], flat, ball);
            let bands = uneven_bands(&groups[1].tris, &mesh, &ball).unwrap();
            assert_eq!(made_round(&mesh, &groups, &owner, &bands), stays, "{lower} lower");
        }
    }

    /// #38776: a pin of radius 15, 10 mm straight and then 4 mm tapering to radius 13. Its circles are on the ball of
    /// radius √250 about height 5 (5² + 15² = 9² + 13²), and it is still a cylinder and a cone.
    #[test]
    fn a_pin_with_a_tapered_end_is_no_ball() {
        let ball = Surface::Sphere { center: [0.0, 0.0, 5.0], radius: 250.0_f64.sqrt() };
        let flat = Surface::Plane { origin: [0.0; 3], normal: [0.0, 0.0, -1.0] };
        let (mesh, mut groups, mut owner) = beside_a_face([(5.0, 0.0), (15.0, 0.0), (15.0, 10.0), (13.0, 14.0)], flat, ball);
        assert_eq!(part_uneven_bands(&mesh, &mut groups, &mut owner), 1);
        let kinds: Vec<Option<Kind>> = groups[1..].iter().map(|g| g.kind).collect();
        assert_eq!(kinds, [Some(Kind::Cylinder), Some(Kind::Cone)]);
    }

    /// A sphere and a torus, 24 round (15° a step), cut short: rows of 15° and 5.4° are uneven, but the longer is
    /// no more than a step round, so each stays what it was.
    #[test]
    fn a_short_last_row_keeps_the_sphere_or_torus() {
        let angles = [45.0, 60.0, 65.4];
        let axis = [0.0, 0.0, 1.0];
        let sphere = Surface::Sphere { center: [0.0; 3], radius: 14.71 };
        let torus = Surface::Torus { axis, center: [0.0; 3], major: 0.4, minor: 14.71 };
        for (major, round) in [(0.0, sphere), (0.4, torus)] {
            let mesh = rows_on(major, 14.71, 24, angles);
            let all: Vec<usize> = (0..mesh.count).collect();
            assert!(uneven_bands(&all, &mesh, &round).is_none(), "{round:?}");
        }
    }

    /// `rings` (height, radius) joined by rows of facets, 64 round z, then a fan to the last one's centre when `closed`.
    fn turned_64(rings: &[(f64, f64)], closed: bool) -> Mesh {
        let n = 64u32;
        let at = |(z, r): (f64, f64), j: u32| {
            let (s, c) = (std::f64::consts::TAU * f64::from(j % n) / f64::from(n)).det_sin_cos();
            [r * c, r * s, z]
        };
        let mut p: Vec<f64> = Vec::new();
        for w in rings.windows(2) {
            for j in 0..n {
                let q = [at(w[0], j), at(w[0], j + 1), at(w[1], j + 1), at(w[1], j)];
                p.extend([q[0], q[1], q[2], q[0], q[2], q[3]].into_iter().flatten());
            }
        }
        if let Some(&end) = rings.last().filter(|_| closed) {
            for j in 0..n {
                p.extend([at(end, j), at(end, j + 1), [0.0, 0.0, end.0]].into_iter().flatten());
            }
        }
        let mut mesh = Mesh::new(p).unwrap();
        mesh.set_tolerance(0.05).unwrap();
        mesh
    }

    /// The two bands part_uneven_bands makes of `tris` on `round`.
    fn uneven_bands(tris: &[usize], mesh: &Mesh, round: &Surface) -> Option<[Band; 2]> {
        rows_on_round(tris, mesh, round).filter(|rows| rows.off_round(mesh.exact()) && !rows.goes_on).map(|rows| rows.bands)
    }

    /// Rows of facets round z, `n` round, between circles given as (height, radius).
    fn turned(circles: &[(f64, f64)], n: u32) -> Mesh {
        let at = |(h, r): (f64, f64), j: u32| {
            let (s, c) = (std::f64::consts::TAU * f64::from(j % n) / f64::from(n)).det_sin_cos();
            [r * c, r * s, h]
        };
        let mut p = Vec::new();
        for j in 0..n {
            for w in circles.windows(2) {
                let q = [at(w[0], j), at(w[0], j + 1), at(w[1], j + 1), at(w[1], j)];
                for t in [[q[0], q[1], q[2]], [q[0], q[2], q[3]]] {
                    p.extend(t.into_iter().flatten());
                }
            }
        }
        let mut mesh = Mesh::new(p).unwrap();
        mesh.set_tolerance(0.05).unwrap();
        mesh
    }

    /// `parts` of a mesh as groups on their surfaces, with each facet's group.
    fn painted_on(mesh: &Mesh, parts: Vec<(std::ops::Range<usize>, Surface)>) -> (Vec<Group>, Vec<i64>) {
        let (mut groups, mut owner) = (Vec::new(), vec![-1i64; mesh.count]);
        for (id, (tris, s)) in parts.into_iter().enumerate() {
            put_face(mesh, &mut groups, &mut owner, id, (tris.collect(), s), Some(s.kind()), "test");
        }
        (groups, owner)
    }

    /// The torus round z through three circles (height, radius).
    fn torus_through(rings: &[(f64, f64)]) -> Surface {
        let [_, torus] = bands::round_surfaces(rings, [0.0; 3], [0.0, 0.0, 1.0], 0.05);
        Surface::of(torus.unwrap())
    }

    /// Every facet is owned by the one group that lists it.
    fn owned(groups: &[Group], owner: &[i64]) -> bool {
        let listed: usize = groups.iter().map(|g| g.tris.len()).sum();
        listed == owner.len() && groups.iter().enumerate().all(|(id, g)| g.tris.iter().all(|&t| owner[t] == id as i64))
    }

    /// #38777: a shaft of radius 20 with a round of 7 in two rows of 45°, 64 round (128 facets a row), and its flat
    /// end (64). The shaft and the first row are painted as the torus through their three circles, the second row and
    /// the end as the one through theirs. The two rows of the round become one group on the torus of radii 13 and 7 at
    /// height 10, the shaft a cylinder of 20 and the end a plane; no group is left empty.
    #[test]
    fn the_rows_of_a_round_leave_the_shaft_and_the_end_they_were_read_with() {
        let c = 7.0 * std::f64::consts::FRAC_1_SQRT_2;
        let rings = [(0.0, 20.0), (10.0, 20.0), (10.0 + c, 13.0 + c), (17.0, 13.0)];
        let mesh = turned_64(&rings, true);
        let end = torus_through(&[rings[2], rings[3], (17.0, 0.0)]);
        let (mut groups, mut owner) = painted_on(&mesh, vec![(0..256, torus_through(&rings[..3])), (256..448, end)]);
        assert!(groups.iter().all(|g| g.max_deviation < 1e-9), "both hold their corners");
        assert_eq!(round_beside_bands(&mesh, &mut groups, &mut owner), 1);
        assert!(owned(&groups, &owner));
        assert!(groups.iter().all(|g| !g.tris.is_empty() && g.max_deviation < 1e-9));
        let of = |t: usize| &groups[owner[t] as usize];
        let (shaft, round, flat) = (of(0), of(128), of(384));
        assert_eq!((groups.len(), shaft.tris.len(), round.tris.len(), flat.tris.len()), (3, 128, 256, 64));
        assert_eq!((shaft.kind, flat.kind), (Some(Kind::Cylinder), Some(Kind::Plane)));
        let Some(Surface::Torus { center, major, minor, .. }) = round.fit.map(|f| f.surface) else { panic!("{:?}", round.kind) };
        assert!((major - 13.0).abs() < 1e-6 && (minor - 7.0).abs() < 1e-6 && (center[2] - 10.0).abs() < 1e-6);
        // two equal rows and a cylinder: nothing is left for the uneven bands
        assert_eq!(part_uneven_bands(&mesh, &mut groups, &mut owner), 0);
        assert!(groups.iter().all(|g| g.fit.is_some()));
    }

    /// The same shaft with the row past its first one in a group with a row that leans on past it: that group is
    /// no sphere or torus, so its row is not taken from it, and what the shaft is can't be told. Its facets are left.
    #[test]
    fn a_round_that_goes_on_in_a_group_of_more_is_left_as_facets() {
        let c = 7.0 * std::f64::consts::FRAC_1_SQRT_2;
        let rings = [(0.0, 20.0), (10.0, 20.0), (10.0 + c, 13.0 + c), (17.0, 13.0), (30.0, 9.0)];
        let mesh = turned_64(&rings, false);
        let past = Surface::Cone { axis: [0.0, 0.0, -1.0], apex: [0.0, 0.0, 40.0], half_angle: 0.5 };
        let (mut groups, mut owner) = painted_on(&mesh, vec![(0..256, torus_through(&rings[..3])), (256..512, past)]);
        assert_eq!(round_beside_bands(&mesh, &mut groups, &mut owner), 0);
        part_uneven_bands(&mesh, &mut groups, &mut owner);
        assert_eq!((groups.len(), groups[0].tris.len(), groups[1].tris.len()), (2, 256, 256));
        assert!(groups[0].fit.is_none() && groups[0].kind.is_none());
        assert_eq!(groups[1].kind, Some(Kind::Cone));
        assert!(owned(&groups, &owner));
    }

    /// A shaft of radius 20 and length 20 with one row of 45°, 7 by 7, at each end. The four circles are on the torus of
    /// radii 3 and √(17² + 10²) = 19.72 at height 17, on which the rows turn 29°, 61° and 29°: they are a cylinder
    /// between two cones, said once to be on one torus too.
    #[test]
    fn a_shaft_with_one_row_at_each_end_is_no_torus() {
        let rings = [(0.0, 13.0), (7.0, 20.0), (27.0, 20.0), (34.0, 13.0)];
        let mesh = turned_64(&rings, false);
        let (mut groups, mut owner) = painted_on(&mesh, vec![(0..384, torus_through(&rings[..3]))]);
        assert!(groups[0].max_deviation < 1e-9, "the torus holds the corners");
        assert_eq!(round_beside_bands(&mesh, &mut groups, &mut owner), 1);
        assert!(owned(&groups, &owner));
        let kinds: Vec<_> = [0, 128, 256].map(|t: usize| groups[owner[t] as usize].kind).to_vec();
        assert_eq!(kinds, [Some(Kind::Cone), Some(Kind::Cylinder), Some(Kind::Cone)]);
        assert!(groups.iter().all(|g| g.tris.len() == 128 && g.max_deviation < 1e-9));
        assert_eq!(groups.iter().filter(|g| g.typed_by == ALSO_ROUND).count(), 2);
    }

    /// All of `mesh` as one group, on `round` or, without it, on no surface.
    fn one_group(mesh: &Mesh, round: Option<Surface>) -> Vec<Group> {
        let tris: Vec<usize> = (0..mesh.count).collect();
        let (fit, max_deviation) = round.map(|s| fit_on(&tris, mesh, &s)).map_or((None, f64::NAN), |(fit, off)| (Some(fit), off));
        let kind = round.map(|s| s.kind());
        vec![Group { id: 0, tris, painted: kind, kind, fit, max_deviation, typed_by: "", supergroup: None, freeform: None }]
    }

    /// The lower two bands of two stacks of three cones, each on the torus through their three circles: its tube's
    /// centre is as far from (0, 4.192), (6.3562, 5.399), and (11.726, 7.1988), heights and radii, as from
    /// (0, 8.8231), (3.5838, 9.4453), and (5.9055, 8.8848) in the second.
    ///
    /// In the first, 72 round (5° a step), the rows turn 8.30° and 7.26° on a tube of 44.7: 1.14 times as far, but
    /// chords of 6.47 and 5.66 mm, and no mesher's whole row is 8.30°: one step is 5°, and the turn standing as far
    /// off its chord as a step round the widest circle does is 2.0°. In the second, 12 round, they turn 28.3° and
    /// 18.5°, and a whole row would turn a step of 30°; its steps bend more than its rim, 23.4°.
    #[test]
    fn two_bands_on_a_torus_are_parted_on_fine_and_coarse_meshes() {
        let fine = [(0.0, 4.192), (6.3562, 5.399), (11.726, 7.1988)];
        let coarse = [(0.0, 8.8231), (3.5838, 9.4453), (5.9055, 8.8848)];
        let through = |circles: [(f64, f64); 3]| {
            // the centre of the circle through the three in the meridian half-plane
            let [(ax, ay), (bx, by), (cx, cy)] = circles;
            let square = |x: f64, y: f64| x * x + y * y;
            let (a, b, c) = (square(ax, ay), square(bx, by), square(cx, cy));
            let twice = 2.0 * (ax * (by - cy) + bx * (cy - ay) + cx * (ay - by));
            let h = (a * (by - cy) + b * (cy - ay) + c * (ay - by)) / twice;
            let major = (a * (cx - bx) + b * (ax - cx) + c * (bx - ax)) / twice;
            Surface::Torus { axis: [0.0, 0.0, 1.0], center: [0.0, 0.0, h], major, minor: square(ax - h, ay - major).sqrt() }
        };
        for (circles, n) in [(fine, 72), (coarse, 12)] {
            for upside_down in [false, true] {
                let circles = if upside_down { [2, 1, 0].map(|k: usize| (circles[2].0 - circles[k].0, circles[k].1)) } else { circles };
                let mesh = turned(&circles, n);
                let mut groups = one_group(&mesh, Some(through(circles)));
                assert!(groups[0].max_deviation < 1e-9, "{n} round: {}", groups[0].max_deviation);
                let mut owner = vec![0i64; mesh.count];
                assert_eq!(part_uneven_bands(&mesh, &mut groups, &mut owner), 1, "{n} round, upside down {upside_down}");
                assert_eq!(groups.len(), 2);
                for (id, g) in groups.iter().enumerate() {
                    assert_eq!((g.id, g.kind, g.tris.len(), g.typed_by), (id, Some(Kind::Cone), mesh.count / 2, ALSO_ROUND));
                    assert!(g.max_deviation < 1e-6 && g.freeform.is_none());
                    assert!(g.tris.iter().all(|&t| owner[t] == id as i64));
                }
            }
        }
    }

    /// One band between (0, 9.3788) and (3.528, 7.9709), heights and radii, 12 round, on the sphere through its circles:
    /// the centre at height (7.9709² - 9.3788² + 3.528²) / (2 · 3.528) = -1.6978 and the radius 9.5312. The middles of
    /// its sides are up to 0.297 from the cone and 0.463 from the sphere, not twice as far, but the arc stands
    /// 9.5312 (1 - cos 11.50°) = 0.191 off its chord. It is the cone, and marked. 72 round, the cone lies much nearer
    /// and nothing is marked.
    #[test]
    fn a_band_of_few_steps_on_a_sphere_is_its_cone() {
        let circles = [(0.0, 9.3788), (3.528, 7.9709)];
        let h: f64 = (7.9709 * 7.9709 - 9.3788 * 9.3788 + 3.528 * 3.528) / (2.0 * 3.528);
        let sphere = Surface::Sphere { center: [0.0, 0.0, h], radius: (h * h + 9.3788 * 9.3788).sqrt() };
        for (n, marked) in [(12, true), (72, false)] {
            let mesh = turned(&circles, n);
            let mut groups = one_group(&mesh, Some(sphere));
            assert!(groups[0].max_deviation < 1e-9, "{n} round: {}", groups[0].max_deviation);
            assert_eq!(ruled_bands(&mesh, &mut groups), 1, "{n} round");
            assert_eq!((groups[0].kind, groups[0].typed_by == ALSO_ONE_ROUND), (Some(Kind::Cone), marked), "{n} round");
            assert!(groups[0].max_deviation < 1e-6);
        }
    }

    /// A row of 20° of a ball of radius 14.71, 12 round, whose next row is painted apart: that row leads on along the
    /// ball, so the first stays the sphere. Without the next row it fits a cone as well, and is that cone, marked.
    #[test]
    fn a_row_that_leads_on_along_its_ball_stays_the_sphere() {
        let sphere = Surface::Sphere { center: [0.0; 3], radius: 14.71 };
        let ball = rows_on(0.0, 14.71, 12, [10.0, 30.0, 50.0]);
        let mut groups = one_group(&ball, Some(sphere));
        // each step round is two facets of the first row, then two of the second
        groups[0].tris.retain(|t| t % 4 < 2);
        assert_eq!(ruled_bands(&ball, &mut groups), 0);
        assert_eq!((groups[0].kind, groups[0].typed_by), (Some(Kind::Sphere), ""));
        let circle = |deg: f64| {
            let (s, c) = deg.to_radians().det_sin_cos();
            (14.71 * s, 14.71 * c)
        };
        let alone = turned(&[circle(10.0), circle(30.0)], 12);
        let mut groups = one_group(&alone, Some(sphere));
        assert_eq!(ruled_bands(&alone, &mut groups), 1);
        assert_eq!((groups[0].kind, groups[0].typed_by), (Some(Kind::Cone), ALSO_ONE_ROUND));
    }

    /// Half an ellipse of half axes 10 and 6 turned about its long axis, 72 round, in rows of 15° of its parameter:
    /// rows round an axis too, each on its own cone, but more than two, and their circles on no one torus.
    #[test]
    fn a_turned_ellipse_stays_one_face() {
        let circles: Vec<(f64, f64)> = (1..12)
            .map(|k| {
                let (s, c) = (f64::from(k) * 15.0).to_radians().det_sin_cos();
                (-10.0 * c, 6.0 * s)
            })
            .collect();
        let mesh = turned(&circles, 72);
        let mut groups = one_group(&mesh, None);
        let mut owner = vec![0i64; mesh.count];
        assert_eq!(part_uneven_bands(&mesh, &mut groups, &mut owner), 0);
        assert!(groups.len() == 1 && groups[0].fit.is_none() && groups[0].tris.len() == mesh.count);
        assert!(owner.iter().all(|&o| o == 0));
        // nor on a torus near it: the arc that touches the ellipse at its widest
        let near = Surface::Torus { axis: [0.0, 0.0, 1.0], center: [0.0; 3], major: 6.0 - 100.0 / 6.0, minor: 100.0 / 6.0 };
        assert!(uneven_bands(&groups[0].tris, &mesh, &near).is_none());
        assert!(!may_be_bands(0, &mesh, &groups, &owner, &near));
    }

    /// Rows of 15° and 5.4° on a torus, 24 round (15° a step), are a ring cut short or two cones. The torus stays, and
    /// stands `14.71 (1 - cos 7.5°)`, 0.126 mm, off the slant sides of the longer row, so it is marked for the
    /// conversion to say. Two equal rows are the ring, with nothing to say, where they turn as far as the steps round do.
    /// Equal rows of 25° may as well be two equally long cones, so they are marked too.
    #[test]
    fn a_ring_that_may_be_two_bands_is_marked() {
        let ring = Surface::Torus { axis: [0.0, 0.0, 1.0], center: [0.0; 3], major: 10.0, minor: 14.71 };
        for (angles, typed_by) in [([45.0, 60.0, 65.4], ALSO_BANDS), ([45.0, 60.0, 75.0], ""), ([45.0, 70.0, 95.0], ALSO_BANDS)] {
            let mesh = rows_on(10.0, 14.71, 24, angles);
            let mut groups = one_group(&mesh, Some(ring));
            let mut owner = vec![0i64; mesh.count];
            assert_eq!(part_uneven_bands(&mesh, &mut groups, &mut owner), 0);
            assert_eq!((groups.len(), groups[0].kind, groups[0].typed_by), (1, Some(Kind::Torus), typed_by), "{angles:?}");
            assert!(middle_off(&groups[0].tris, &mesh, &ring) > 0.12);
        }
    }

    /// A row between the circles of radius 4.8388 and 6.9685, 6.8818 apart, is on the ring of radius 10.613 round a tube
    /// of radius 6.105 as well, and bulges in by 1.18 mm there: it is the cone. Two rows of a ring stay the ring, and so
    /// does one row that a shaft runs into smoothly.
    #[test]
    fn one_row_of_a_ring_with_a_hole_is_its_cone() {
        let (major, minor) = (10.612949, 6.105338);
        let ring = Surface::Torus { axis: [0.0, 0.0, 1.0], center: [0.0; 3], major, minor };
        let height = |r: f64| (minor * minor - (major - r) * (major - r)).sqrt();
        let (low, middle, high) = ((-height(4.8388), 4.8388), (height(6.9685), 6.9685), (height(8.5), 8.5));
        assert!((middle.0 - low.0 - 6.8818).abs() < 1e-3, "{}", middle.0 - low.0);
        let read = |mesh: &Mesh, groups: &mut Vec<Group>, owner: &mut Vec<i64>| {
            single_rows(mesh, groups, owner);
            groups[0].kind
        };
        let row = turned(&[low, middle], 48);
        let mut groups = one_group(&row, Some(ring));
        assert_eq!(read(&row, &mut groups, &mut vec![0i64; row.count]), Some(Kind::Cone));
        let two = turned(&[low, middle, high], 48);
        let mut groups = one_group(&two, Some(ring));
        assert_eq!(read(&two, &mut groups, &mut vec![0i64; two.count]), Some(Kind::Torus));
        // the ring's inside, straight up at its waist, and a shaft on from there; a step round is two facets of each
        let shaft = turned(&[(-5.0, major - minor), (0.0, major - minor), middle], 48);
        let mut groups = one_group(&shaft, Some(ring));
        let (on_shaft, on_ring): (Vec<usize>, Vec<usize>) = (0..shaft.count).partition(|t| t % 4 < 2);
        let mut owner = vec![0i64; shaft.count];
        let cylinder = Surface::Cylinder { axis: [0.0, 0.0, 1.0], point: [0.0; 3], radius: major - minor };
        put_face(&shaft, &mut groups, &mut owner, 0, (on_ring, ring), None, "");
        put_face(&shaft, &mut groups, &mut owner, 1, (on_shaft, cylinder), None, "");
        assert_eq!(read(&shaft, &mut groups, &mut owner), Some(Kind::Torus));
    }

    /// Two rows of 25° on a ball, 24 round (15° a step), may as well be two equally long cones, so the ball is marked for
    /// the conversion to say. One in rows of 30°, 12 round, has nothing to say, nor has one whose second row ends at its
    /// pole, nor one in a row of 15° and the 5.4° left of the next, 24 round. Where the
    /// steps round bend more than the rim between the rows, as 12 round, the rows are told by the ball's rims.
    #[test]
    fn a_ball_that_may_be_two_bands_is_marked() {
        let told = |mesh: &Mesh, ball: Surface| {
            let mut groups = one_group(mesh, Some(ball));
            assert_eq!(part_uneven_bands(mesh, &mut groups, &mut vec![0i64; mesh.count]), 0);
            assert_eq!((groups.len(), groups[0].kind), (1, Some(Kind::Sphere)));
            groups[0].typed_by == ALSO_BANDS
        };
        let ball = Surface::Sphere { center: [0.0; 3], radius: 14.71 };
        assert!(told(&rows_on(0.0, 14.71, 24, [10.0, 35.0, 60.0]), ball));
        assert!(!told(&rows_on(0.0, 14.71, 12, [0.0, 30.0, 60.0]), ball));
        assert!(!told(&rows_on(0.0, 14.71, 24, [40.0, 65.0, 90.0]), ball));
        assert!(!told(&rows_on(0.0, 14.71, 24, [45.0, 60.0, 65.4]), ball));
        assert!(told(&rows_on(0.0, 14.71, 12, [11.5, 28.6, 64.0]), ball));
    }

    /// A row between circles of radius 4.7586 and 3.3832, one on from there and the flat end past it, 64 round (128 facets
    /// a row): the first row painted as two cones side by side is one cone, and the second is left as it is. A row
    /// painted as flat faces is a prism's, and stays so.
    #[test]
    fn a_row_parted_among_cones_is_one() {
        let mesh = turned_64(&[(0.0, 4.7586), (4.5257, 3.3832), (11.664, 2.9059)], true);
        let cone = |from: (f64, f64), to: (f64, f64)| Surface::of(bands::straight_surface([from, to], [0.0; 3], [0.0, 0.0, 1.0], 1e-6));
        let second = cone((4.5257, 3.3832), (11.664, 2.9059));
        let end = Surface::Plane { origin: [0.0, 0.0, 11.664], normal: [0.0, 0.0, 1.0] };
        let flat = fit_region_as(Kind::Plane, &[0, 1], &mesh).unwrap().surface;
        for (side, kind, read) in [(second, Kind::Cone, 1), (flat, Kind::Plane, 0)] {
            let (mut groups, mut owner) = painted_on(&mesh, vec![(0..60, side), (60..128, side), (128..256, second), (256..320, end)]);
            assert_eq!(parted_rows(&mesh, &mut groups, &mut owner), read);
            assert_eq!(groups[0].kind, Some(kind));
            assert_eq!(groups.iter().map(|g| g.tris.len()).collect::<Vec<_>>(), if read == 1 { [128, 0, 128, 64] } else { [60, 68, 128, 64] });
            assert!(owned(&groups, &owner));
            assert_eq!(groups[2].typed_by, "test");
            assert!(read == 0 || worst_distance(&groups[0].tris, &mesh, &groups[0].fit.unwrap().surface, 1.0) < 1e-6);
        }
    }

    /// Facets that lead from one round end to one other are a turned part's rows, and those that lead to two others are
    /// not: here the other end is one group, then two that both count as round ends.
    #[test]
    fn rows_that_lead_to_two_other_ends_are_left() {
        let mesh = turned_64(&[(0.0, 1.0), (0.0, 4.7586), (4.5257, 3.3832), (11.664, 2.9059)], true);
        let cone = |from: (f64, f64), to: (f64, f64)| Surface::of(bands::straight_surface([from, to], [0.0; 3], [0.0, 0.0, 1.0], 1e-6));
        let (first, second) = (cone((0.0, 4.7586), (4.5257, 3.3832)), cone((4.5257, 3.3832), (11.664, 2.9059)));
        let flat = |z: f64| Surface::Plane { origin: [0.0, 0.0, z], normal: [0.0, 0.0, 1.0] };
        let sides = [(128..188, first), (188..256, first), (256..384, second), (384..448, flat(11.664))];
        for (other_end, read) in [(vec![(0..128, flat(0.0))], true), (vec![(0..64, flat(0.0)), (64..128, flat(0.0))], false)] {
            let (others, end) = (other_end.len(), other_end.len() + 3);
            let (groups, owner) = painted_on(&mesh, other_end.into_iter().chain(sides.clone()).collect());
            let line = round_end(&groups[end], &mesh).unwrap();
            let round: BTreeSet<usize> = (0..others).chain([end]).collect();
            assert_eq!(whole_rows(&mesh, &groups, &owner, &round, end, line).is_some(), read);
        }
    }

    /// Directions are counted round the circle: two 0.1° apart across ±180° are one, however the axis' frame
    /// falls.
    #[test]
    fn directions_across_the_seam_are_one() {
        let s = Surface::Cylinder { axis: [0.0, 0.0, 1.0], point: [0.0; 3], radius: 1.0 };
        // the frame's zero direction, to place the angles in it
        let (u, v) = (perp([0.0, 0.0, 1.0]), cross([0.0, 0.0, 1.0], perp([0.0, 0.0, 1.0])));
        let at = |deg: f64, z: f64| {
            let a = deg.to_radians();
            add(add(scale(u, a.det_cos()), scale(v, a.det_sin())), [0.0, 0.0, z])
        };
        let degs = [-179.95, 179.95, -90.0, 0.0, 90.0, 135.0];
        let mut p = Vec::new();
        for &d in &degs {
            for q in [at(d, 0.0), at(d + 0.01, 1.0), at(d, 1.0)] {
                p.extend(q);
            }
        }
        let mesh = Mesh::new(p).unwrap();
        let piece: Vec<usize> = (0..mesh.count).collect();
        assert_eq!(around_axis(&mesh, &piece, &s), Some(5));
    }

    /// A quarter of a rod of radius 1 along x, its ball end a quarter of a sphere, the rod meshed with two chords
    /// (vertices at 0, 45 and 90 degrees round it) painted as two planes: they become one cylinder, the one the
    /// sphere pins down. A plane beside the rod that is no chord of it stays a plane.
    #[test]
    fn a_rod_going_on_from_its_ball_end() {
        let ring = |a: f64| (a.to_radians().det_cos(), a.to_radians().det_sin());
        let mut p: Vec<f64> = Vec::new();
        let mut quad = |q: [V3; 4]| {
            for t in [[q[0], q[1], q[2]], [q[0], q[2], q[3]]] {
                for v in t {
                    p.extend(v);
                }
            }
        };
        let angles = [0.0, 45.0, 90.0];
        // the sphere: x from 0 down to -1 in 8 rings
        let at = |phi: f64, a: f64| {
            let (c, s) = ring(a);
            let r = phi.to_radians().det_cos();
            [-phi.to_radians().det_sin(), r * c, r * s]
        };
        for i in 0..8 {
            let (p0, p1) = (90.0 * i as f64 / 8.0, 90.0 * (i + 1) as f64 / 8.0);
            for w in angles.windows(2) {
                quad([at(p1, w[0]), at(p0, w[0]), at(p0, w[1]), at(p1, w[1])]);
            }
        }
        // the rod's two chords, x from 0 to 5
        for w in angles.windows(2) {
            let ((c0, s0), (c1, s1)) = (ring(w[0]), ring(w[1]));
            quad([[0.0, c0, s0], [5.0, c0, s0], [5.0, c1, s1], [0.0, c1, s1]]);
        }
        // a flat wall beside the first chord, at y = 1, going on from it out to z = -1
        quad([[0.0, 1.0, -1.0], [5.0, 1.0, -1.0], [5.0, 1.0, 0.0], [0.0, 1.0, 0.0]]);
        let mesh = Mesh::new(p).unwrap();
        let sphere: Vec<usize> = (0..32).collect();
        let pieces: [(Vec<usize>, Surface); 4] = [
            (sphere, Surface::Sphere { center: [0.0; 3], radius: 1.0 }),
            (vec![32, 33], fit_region_as(Kind::Plane, &[32, 33], &mesh).unwrap().surface),
            (vec![34, 35], fit_region_as(Kind::Plane, &[34, 35], &mesh).unwrap().surface),
            (vec![36, 37], fit_region_as(Kind::Plane, &[36, 37], &mesh).unwrap().surface),
        ];
        let mut owner = vec![-1i64; mesh.count];
        let mut groups: Vec<Group> = Vec::new();
        for (id, (tris, s)) in pieces.into_iter().enumerate() {
            let (fit, max_deviation) = fit_on(&tris, &mesh, &s);
            for &t in &tris {
                owner[t] = id as i64;
            }
            groups.push(Group {
                id,
                tris,
                painted: Some(s.kind()),
                kind: Some(s.kind()),
                fit: Some(fit),
                max_deviation,
                typed_by: "",
                supergroup: None,
                freeform: None,
            });
        }
        assert_eq!(round_continuations(&mesh, &mut groups, &mut owner, &Watch::none()), 1);
        let Some(Surface::Cylinder { axis, radius, .. }) = groups[1].fit.map(|f| f.surface) else { panic!("{:?}", groups[1].kind) };
        assert_eq!(groups[1].tris, vec![32, 33, 34, 35]);
        assert!(groups[2].tris.is_empty());
        assert!(dot(axis, [1.0, 0.0, 0.0]).abs() > 1.0 - 1e-9 && (radius - 1.0).abs() < 1e-9);
        assert_eq!(groups[3].kind, Some(Kind::Plane));
    }
}
