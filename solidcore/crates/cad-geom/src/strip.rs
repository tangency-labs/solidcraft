//! Where a point of a swept body's display mesh lies along and across the face it is on, for a
//! texture that follows the sweep ([`strips`]).
//!
//! A swept body is strips between its ends: each face has two long sides that run along the sweep,
//! and ends that cross it or come to a tip. Which is which is read from the mesh's edge polylines:
//! a face that closes on itself runs along its two loops, the face longest for its width along its
//! long sides, and from there every face follows from the one it shares an edge with, round mitres
//! and bends and onto a rounded or ramped end. A flat end square to the sweep is laid out from
//! the edge it shares with the sweep's face, so what runs along that face goes on down it. Faces
//! side by side that run smoothly into each other (a crown and its blended toes) count as one face
//! across, and so do the pieces a face is built of along the sweep: the texture runs through them.
//!
//! A body with no strip at all (a dome) is laid out flat from its curved faces, and the bodies of a
//! sweep made in pieces, whose path the caller knows, are placed along that path ([`along`]).
//! Sweeps laid side by side as one layer have one way along and one width ([`rows`]).
//!
//! Presentation only: nothing is decided about a model from it.

use crate::det::DetMath;
use crate::vec_geom::Vec3Geom;
use cad_mesh::Mesh;
use cad_values::Vec3;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

/// Two edges end at one point within this, in millimetres (a display mesh's own edges share
/// their vertices).
const SAME_POINT: f64 = 1.0e-2;
/// The cosine of the turn from which a face's boundary has a corner: about 35 degrees.
const CORNER: f64 = 0.82;
/// The cosine between a flat face's normal and the sweep from which the face closes the sweep's
/// end.
const END_CAP: f64 = 0.9;
/// How flat a face is to be such an end: its normals' sum over its area.
const FLAT: f64 = 0.999;
/// The cosine between two faces' normals on the edge they share from which they run smoothly into
/// each other: about 18 degrees.
const SMOOTH: f64 = 0.95;
/// How far a sweep's end stands out past the sides of the edge it goes on from, over half that edge,
/// up to which it keeps that face's width and is cut off there ([`ends`]).
const STANDS_OUT: f64 = 0.1;
/// Most edges of a face looked at, and most for which an end may be several edges.
const MOST_EDGES: usize = 64;
const MOST_FOR_SPLIT_ENDS: usize = 14;
/// How long a face's second loop is over its first from which the face closes on itself between the
/// two, and the second is no hole in it.
const RING: f64 = 0.1;
/// How much farther a dome spreads one way than across it, over both together, from which it has a
/// long way: about 5 percent longer than wide.
const LONGER: f64 = 0.05;
/// Segments of a side looked at together.
const BLOCK: usize = 16;
/// What each corner inside a long side or an end takes off how well the face's sides fit.
const CORNER_COST: f64 = 0.8;
/// The cosine between two faces' normals from which the edge they share is as sharp as a toe: about
/// 107 degrees. A sweep's end turns less.
const AS_A_TOE: f64 = -0.3;
/// How much wider a face is over its surface than straight across from which it curls round under
/// itself; one half round is 1.6 times as wide.
const CURLED: f64 = 2.0;
/// How far inside a triangle its corner is read that lies at a corner of a side ([`Strip::within`]).
const INSIDE: f64 = 0.01;
/// How well a face's sides must fit for a run to start from it, over how well the best does.
const LONG_ENOUGH: f64 = 0.3;
/// How long an edge's ends are apart over its length from which it is straight, and the cosine from
/// which two such run the same way ([`rows`]).
const STRAIGHT: f64 = 0.9999;
/// The cosine between a row's normal and its layer's from which they lie on one face ([`rows`]):
/// about 45 degrees, more than the half of a row at the layer's rim leans.
const ONE_LAYER: f64 = 0.7;
/// Two lengths or widths alike within this share are taken as one ([`most`]).
const ALIKE: f64 = 1.0e-3;

/// The strips of a mesh.
#[derive(Clone, Debug, Default)]
pub struct Strips {
    /// Per triangle, its corners' places on its face: along the sweep in millimetres (one count
    /// through all faces of a run, not negative) and across it, -1 at one side and 1 at the
    /// other, smoothly joined faces side by side counting as one. `None` on a face that is no
    /// strip.
    pub corners: Vec<Option<[[f32; 2]; 3]>>,
    /// The width of each face that is a strip, by its label, in millimetres: of all the faces
    /// side by side with it that it joins smoothly.
    pub widths: BTreeMap<u32, f64>,
    /// How long the whole body is along its places, in millimetres, for one laid out flat
    /// ([`dome`]): its places count from 0 to this.
    pub length: Option<f64>,
}

/// The most points of a face [`strips_without`] asks about.
const LOOKS: usize = 16;

/// The strips of `mesh` as if its curved faces that `out` picks were not there: they get no places,
/// and the faces beside them are laid out by themselves, never on from one of those. `out` is asked
/// with points spread over a face, the middles of up to [`LOOKS`] of its triangles.
#[must_use]
pub fn strips_without(mesh: &Mesh, out: impl Fn(&[Vec3]) -> bool) -> Strips {
    let mut faces: BTreeMap<u32, Vec<&[u32; 3]>> = BTreeMap::new();
    for (t, f) in mesh.triangles.iter().zip(&mesh.tri_face) {
        faces.entry(*f).or_default().push(t);
    }
    faces.retain(|f, triangles| {
        if normal(mesh, *f).is_some_and(|(_, flat)| flat) {
            return false;
        }
        let step = triangles.len().div_ceil(LOOKS).max(1);
        let points: Vec<Vec3> = triangles
            .iter()
            .step_by(step)
            .filter_map(|t| mesh.tri(t))
            .map(|[a, b, c]| (a + b + c) * (1.0 / 3.0))
            .collect();
        out(&points)
    });
    if faces.is_empty() {
        return strips(mesh);
    }
    without(mesh, &faces.into_keys().collect())
}

/// The strips of `mesh` as if its faces `out` were not there.
fn without(mesh: &Mesh, out: &BTreeSet<u32>) -> Strips {
    let kept = |f: &u32| !out.contains(f);
    let mut left = Mesh {
        positions: mesh.positions.clone(),
        normals: mesh.normals.clone(),
        ..Mesh::default()
    };
    for (t, f) in mesh.triangles.iter().zip(&mesh.tri_face) {
        if kept(f) {
            left.triangles.push(*t);
            left.tri_face.push(*f);
        }
    }
    for (e, (points, all)) in mesh.edges.iter().zip(&mesh.edge_faces).enumerate() {
        let beside: Vec<u32> = all.iter().copied().filter(kept).collect();
        if !beside.is_empty() {
            // (an edge to a face taken out is a side of the one left, though the mesh hides it as
            // a seam: a ring that lost its sides so was laid out as a dome)
            let whole = beside.len() == all.len();
            left.edges.push(points.clone());
            left.edge_faces.push(beside);
            left.seams.push(whole && mesh.seams.get(e) == Some(&true));
        }
    }
    let mut found = strips(&left);
    let mut placed = std::mem::take(&mut found.corners).into_iter();
    let places = mesh.tri_face.iter();
    found.corners = places
        .map(|f| {
            if kept(f) {
                placed.next().flatten()
            } else {
                None
            }
        })
        .collect();
    found
}

/// The strips of a layer of straight sweeps laid side by side: all count along one way from one
/// start, and are as wide as the widest of them shows, those cut off at the layer's rim or at a
/// hole too. The way is that of the straight edges between its curved faces, by their length; the
/// faces along those are the rows, and the others (the walls round the layer) are laid out by
/// themselves. A smooth layer, with no such rows, is laid out flat ([`flat_layer`]). `None` for
/// one that is neither, or whose rows lie on faces that lean apart.
#[must_use]
pub fn rows(mesh: &Mesh) -> Option<Strips> {
    let mut faces: BTreeMap<u32, (Vec3, f64)> = BTreeMap::new();
    for (t, f) in mesh.triangles.iter().zip(&mesh.tri_face) {
        let [a, b, c] = mesh.tri(t)?;
        let twice = (b - a).cross(c - a);
        let (sum, area) = faces.entry(*f).or_insert((Vec3::ZERO, 0.0));
        *sum += twice;
        *area += twice.len();
    }
    let curved = |f: &u32| {
        faces
            .get(f)
            .is_some_and(|(sum, area)| sum.len() <= FLAT * area)
    };
    let mut ways: Vec<(f64, Vec3, BTreeSet<u32>)> = Vec::new();
    for (points, beside) in mesh.edges.iter().zip(&mesh.edge_faces) {
        let (&[f, g], Some(a), Some(b)) = (beside.as_slice(), points.first(), points.last()) else {
            continue;
        };
        let (l, Some(dir)) = (a.dist(*b), (*b - *a).normalized()) else {
            continue;
        };
        if f == g || !curved(&f) || !curved(&g) || l < STRAIGHT * length(points) {
            continue;
        }
        if let Some((run, _, on)) = ways
            .iter_mut()
            .find(|(_, way, _)| way.dot(dir).abs() > STRAIGHT)
        {
            *run += l;
            on.extend([f, g]);
        } else {
            ways.push((l, dir, BTreeSet::from([f, g])));
        }
    }
    let longest = most(ways.into_iter().map(|(run, dir, on)| (run, (dir, on))));
    let Some((_, (dir, on))) = longest else {
        return flat_layer(mesh, &faces);
    };
    let normals = || on.iter().filter_map(|f| faces.get(f)?.0.normalized());
    let up = normals().fold(Vec3::ZERO, |sum, n| sum + n).normalized()?;
    if normals().any(|n| n.dot(up) < ONE_LAYER) {
        return None;
    }
    let side = up.cross(dir).normalized()?;
    let mut reach: BTreeMap<u32, [f64; 2]> = BTreeMap::new();
    let mut start = f64::INFINITY;
    for (t, f) in mesh.triangles.iter().zip(&mesh.tri_face) {
        if on.contains(f) {
            let [low, high] = reach
                .entry(*f)
                .or_insert([f64::INFINITY, f64::NEG_INFINITY]);
            for p in mesh.tri(t)? {
                *low = low.min(p.dot(side));
                *high = high.max(p.dot(side));
                start = start.min(p.dot(dir));
            }
        }
    }
    let wide = |[low, high]: [f64; 2]| (high - low, f64::midpoint(low, high));
    let (width, middle) = most(reach.values().map(|r| wide(*r)))?;
    if width <= SAME_POINT {
        return None;
    }
    let mut found = without(mesh, &on);
    let tris = mesh.triangles.iter().zip(&mesh.tri_face);
    for (slot, (t, f)) in found.corners.iter_mut().zip(tris) {
        let Some(r) = reach.get(f) else { continue };
        let own = middle + ((wide(*r).1 - middle) / width).round() * width;
        let place = |p: Vec3| {
            let across = (2.0 * (p.dot(side) - own) / width).clamp(-1.0, 1.0);
            [(p.dot(dir) - start) as f32, across as f32]
        };
        *slot = mesh.tri(t).map(|t| t.map(place));
    }
    found.widths.extend(on.into_iter().map(|f| (f, width)));
    found.length = None;
    Some(found)
}

/// A layer whose largest face is flat, seen square to that face: all of it along its longest
/// straight edge, and across that as wide as it is. `faces`: the sum of each one's normals, twice
/// its area long where it is flat, and that. `None` where the largest is not flat.
fn flat_layer(mesh: &Mesh, faces: &BTreeMap<u32, (Vec3, f64)>) -> Option<Strips> {
    let (area, sum) = most(faces.values().map(|(sum, area)| (*area, *sum)))?;
    let up = sum.normalized().filter(|_| sum.len() > FLAT * area)?;
    let edges = mesh.edges.iter().filter_map(|points| {
        let (a, b) = (points.first()?, points.last()?);
        let (l, dir) = (a.dist(*b), (*b - *a).normalized()?);
        (l >= STRAIGHT * length(points) && dir.dot(up).abs() < 0.01).then_some((l, dir))
    });
    let seed = if up.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    // (a round layer has none: any way does)
    let dir = most(edges).map_or(seed, |(_, dir)| dir);
    let side = up.cross(dir).normalized()?;
    let dir = side.cross(up);
    let extent = |axis: Vec3| {
        let at = mesh.triangles.iter().filter_map(|t| mesh.tri(t));
        let ends = (f64::INFINITY, f64::NEG_INFINITY);
        at.flatten()
            .map(|p| p.dot(axis))
            .fold(ends, |(lo, hi), x| (lo.min(x), hi.max(x)))
    };
    let ((start, _), (low, high)) = (extent(dir), extent(side));
    let width = high - low;
    if !width.is_finite() || width <= SAME_POINT {
        return None;
    }
    let place = |p: Vec3| {
        let across = 2.0 * (p.dot(side) - low) / width - 1.0;
        [(p.dot(dir) - start) as f32, across as f32]
    };
    let tris = mesh.triangles.iter();
    Some(Strips {
        corners: tris.map(|t| Some(mesh.tri(t)?.map(place))).collect(),
        widths: faces.keys().map(|f| (*f, width)).collect(),
        length: None,
    })
}

/// The strips of `mesh`.
///
/// shortcut: a face of more than [`MOST_EDGES`] edges is left out; search its ends by their
/// neighbours alone if such faces need a texture.
#[must_use]
pub fn strips(mesh: &Mesh) -> Strips {
    if let Some((whole, patch_of)) = patches(mesh)
        && let Some(mut out) = laid_out(&whole, true)
    {
        out.widths = patch_of
            .iter()
            .filter_map(|(f, patch)| Some((*f, *out.widths.get(patch)?)))
            .collect();
        return out;
    }
    laid_out(mesh, false).unwrap_or_else(|| dome(mesh))
}

/// `mesh` with the faces that run smoothly into each other as one, and the face each of its faces
/// is part of there; `None` where no two do. A side cut up by the pieces beside it is one edge
/// again as far as it has no corner and the same two faces beside it.
fn patches(mesh: &Mesh) -> Option<(Mesh, BTreeMap<u32, u32>)> {
    let mut own: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
    for (t, f) in mesh.triangles.iter().zip(&mesh.tri_face) {
        own.entry(*f).or_default().extend(t.iter().copied());
    }
    let mut patch_of: BTreeMap<u32, u32> = own.keys().map(|f| (*f, *f)).collect();
    let mut joined = false;
    for (points, faces) in mesh.edges.iter().zip(&mesh.edge_faces) {
        let (&[f, g], Some(at)) = (faces.as_slice(), points.get(points.len() / 2)) else {
            continue;
        };
        let (Some(p), Some(q)) = (patch_of.get(&f).copied(), patch_of.get(&g).copied()) else {
            continue;
        };
        if p == q || !one_normal(mesh, *at, own.get(&f)?, own.get(&g)?) {
            continue;
        }
        for patch in patch_of.values_mut().filter(|patch| **patch == p.max(q)) {
            *patch = p.min(q);
        }
        joined = true;
    }
    if !joined {
        return None;
    }
    let of = |f: &u32| patch_of.get(f).copied().unwrap_or(*f);
    let mut sides: Vec<(Vec<Vec3>, Vec<u32>)> = Vec::new();
    for (e, (points, faces)) in mesh.edges.iter().zip(&mesh.edge_faces).enumerate() {
        let mut beside: Vec<u32> = faces.iter().map(of).collect();
        beside.sort_unstable();
        let inside = matches!(beside.as_slice(), [p, q] if p == q)
            || (beside.len() == 1 && mesh.seams.get(e) == Some(&true));
        if !inside && points.len() > 1 && length(points) > 0.0 {
            sides.push((points.clone(), beside));
        }
    }
    let (edges, edge_faces) = whole_sides(&sides).into_iter().unzip();
    let whole = Mesh {
        positions: mesh.positions.clone(),
        normals: mesh.normals.clone(),
        triangles: mesh.triangles.clone(),
        tri_face: mesh.tri_face.iter().map(of).collect(),
        edges,
        edge_faces,
        ..Mesh::default()
    };
    Some((whole, patch_of))
}

/// `sides` with those that go on from each other as one: between the same faces, no corner where
/// they meet and no other side there.
fn whole_sides(sides: &[(Vec<Vec3>, Vec<u32>)]) -> Vec<(Vec<Vec3>, Vec<u32>)> {
    let key = |p: &Vec3| [p.x, p.y, p.z].map(|x| (x / SAME_POINT).round() as i64);
    let mut ends: BTreeMap<[i64; 3], Vec<usize>> = BTreeMap::new();
    for (i, (points, _)) in sides.iter().enumerate() {
        for p in [points.first(), points.last()].into_iter().flatten() {
            ends.entry(key(p)).or_default().push(i);
        }
    }
    let mut used = BTreeSet::new();
    let mut out = Vec::new();
    for (i, (points, faces)) in sides.iter().enumerate() {
        if !used.insert(i) {
            continue;
        }
        let mut whole = points.clone();
        // on from its last point, then, turned round, from its first
        for _ in 0..2 {
            while let Some(last) = whole.last().copied() {
                let Some(&[a, b]) = ends.get(&key(&last)).map(Vec::as_slice) else {
                    break;
                };
                let next = [a, b].into_iter().find(|k| !used.contains(k));
                let Some((k, (on, beside))) = next.and_then(|k| Some((k, sides.get(k)?))) else {
                    break;
                };
                let mut on = on.clone();
                if on.first().is_none_or(|p| key(p) != key(&last)) {
                    on.reverse();
                }
                let side = |points: &[Vec3]| Side {
                    edges: Vec::new(),
                    points: points.to_vec(),
                };
                if beside != faces || turns(&side(&whole), &side(&on)) {
                    break;
                }
                used.insert(k);
                whole.extend(on.into_iter().skip(1));
            }
            whole.reverse();
        }
        out.push((whole, faces.clone()));
    }
    out
}

/// The strips of `mesh`, each face by itself; `None` where it has none, and for faces made one
/// (`whole`) where one curls round under itself ([`CURLED`]): a pass's face and the round of the
/// pass below it, whose sides lie close together. That was drawn as a far narrower face.
fn laid_out(mesh: &Mesh, whole: bool) -> Option<Strips> {
    let faces = outlines(mesh);
    let found = follow(mesh, &faces);
    if found.is_empty() {
        return None;
    }
    if whole {
        let mut areas: BTreeMap<u32, f64> = BTreeMap::new();
        for (t, f) in mesh.triangles.iter().zip(&mesh.tri_face) {
            let Some([a, b, c]) = mesh.tri(t) else {
                continue;
            };
            *areas.entry(*f).or_default() += (b - a).cross(c - a).len() / 2.0;
        }
        let curls = |(f, (strip, _)): (&u32, &(Strip, Cut))| {
            let area = areas.get(f).copied().unwrap_or(0.0);
            area > CURLED * strip.width * strip.round()
        };
        if found.iter().any(curls) {
            return None;
        }
    }
    let spans = side_by_side(mesh, &found);
    let mut out = Strips {
        corners: Vec::with_capacity(mesh.triangles.len()),
        widths: one_width(&found, &spans),
        length: None,
    };
    // a vertex of several triangles of a face is placed once
    let mut raws: HashMap<(u32, u32), [f64; 2]> = HashMap::new();
    let mut placed: Vec<Option<[[f64; 2]; 3]>> = mesh
        .triangles
        .iter()
        .zip(&mesh.tri_face)
        .map(|(t, f)| {
            let ((strip, _), span) = (found.get(f)?, spans.get(f)?);
            let [a, b, c] = mesh.tri(t)?;
            let mut raw = |v: u32, p: Vec3| *raws.entry((v, *f)).or_insert_with(|| strip.raw(p));
            let read = [raw(t[0], a), raw(t[1], b), raw(t[2], c)];
            let at = strip.corners(strip.within([a, b, c], read));
            Some(at.map(|[s, x]| [s, span.a + (span.b - span.a) * f64::midpoint(x, 1.0)]))
        })
        .collect();
    ends(mesh, &mut placed, &mut out.widths);
    let all = placed.iter().flatten().flatten().map(|c| c[0]);
    let least = all.fold(f64::INFINITY, f64::min);
    // faces alike but for rounding have one width: a texture repeats by it, and would step where
    // they meet
    let mut kept: Vec<f64> = Vec::new();
    for width in out.widths.values_mut() {
        let near = |k: &&f64| (*width - **k).abs() <= ALIKE * **k;
        if let Some(same) = kept.iter().find(near).copied() {
            *width = same;
        } else {
            kept.push(*width);
        }
    }
    out.corners.extend(
        placed
            .into_iter()
            .map(|t| t.map(|t| t.map(|[s, x]| [(s - least) as f32, x as f32]))),
    );
    Some(out)
}

/// Place the flat faces left over, a sweep's square ends: each goes on from the edge it shares with
/// a face already placed, down from it and across as that face is. It is as wide as that face too,
/// so that what repeats by the width meets at the edge: the round root of a deep fillet stands out
/// a little past its toes, and is cut off there. One that stands out farther ([`STANDS_OUT`]) is as
/// wide as all of it needs: cut off, what runs over its triangles would bend.
fn ends(mesh: &Mesh, placed: &mut [Option<[[f64; 2]; 3]>], widths: &mut BTreeMap<u32, f64>) {
    let left: BTreeSet<u32> = mesh
        .tri_face
        .iter()
        .copied()
        .filter(|f| !widths.contains_key(f))
        .collect();
    let mut more = Vec::new();
    for face in left.into_iter().take(MOST_EDGES) {
        if !normal(mesh, face).is_some_and(|(_, flat)| flat) {
            continue;
        }
        let own = || {
            mesh.triangles
                .iter()
                .zip(&mesh.tri_face)
                .filter(move |(_, f)| **f == face)
        };
        let (mut middle, mut area) = (Vec3::ZERO, 0.0);
        for [a, b, c] in own().filter_map(|(t, _)| mesh.tri(t)) {
            let twice = (b - a).cross(c - a).len();
            middle += (a + b + c) * (twice / 3.0);
            area += twice;
        }
        if area <= 0.0 {
            continue;
        }
        let middle = middle * (1.0 / area);
        // the edge the face lies most evenly under: a crown's, not a flank's; of several the longest
        let mut best: Option<(f64, [Vec3; 2], u32)> = None;
        for (points, faces) in mesh.edges.iter().zip(&mesh.edge_faces) {
            let (Some(a), Some(b)) = (points.first(), points.last()) else {
                continue;
            };
            let other = faces
                .iter()
                .copied()
                .find(|g| *g != face && widths.contains_key(g));
            let (Some(g), l) = (other.filter(|_| faces.contains(&face)), a.dist(*b)) else {
                continue;
            };
            if l <= SAME_POINT {
                continue;
            }
            let off = ((middle - a.lerp(*b, 0.5)).dot(*b - *a) / (l * l)).abs();
            let better = best
                .as_ref()
                .is_none_or(|(o, [p, q], _)| off < o - 0.02 || (off < o + 0.02 && l > p.dist(*q)));
            if better {
                best = Some((off, [*a, *b], g));
            }
        }
        let Some((_, [a, b], beside)) = best else {
            continue;
        };
        // where that face has the edge's two ends
        let at = |p: Vec3| {
            let of = mesh.triangles.iter().zip(&mesh.tri_face).zip(placed.iter());
            of.filter(|((_, f), _)| **f == beside)
                .filter_map(|((t, _), at)| Some((mesh.tri(t)?, (*at)?)))
                .flat_map(|(tri, at)| {
                    let ([p0, p1, p2], [a0, a1, a2]) = (tri, at);
                    [(p0.dist(p), a0), (p1.dist(p), a1), (p2.dist(p), a2)]
                })
                .min_by(|x, y| x.0.total_cmp(&y.0))
                .map(|(_, at)| at)
        };
        let (Some(from), Some(to), Some(dir)) = (at(a), at(b), (b - a).normalized()) else {
            continue;
        };
        let l = a.dist(b);
        let off = |p: Vec3| p - (a + dir * (p - a).dot(dir));
        let Some(way) = off(middle).normalized() else {
            continue;
        };
        let place = |p: Vec3| {
            let t = (p - a).dot(dir);
            let down = off(p).dot(way);
            let on = |f: f64, e: f64| f + (e - f) * t / l;
            let ([f0, f1], [e0, e1]) = (from, to);
            [on(f0, e0) + down, on(f1, e1)]
        };
        let tris = mesh.triangles.iter().zip(&mesh.tri_face).enumerate();
        let mut laid: Vec<(usize, [[f64; 2]; 3])> = tris
            .filter(|(_, (_, f))| **f == face)
            .filter_map(|(i, (t, _))| Some((i, mesh.tri(t)?.map(place))))
            .collect();
        let far = laid.iter().flat_map(|(_, at)| at).map(|c| c[1].abs());
        let far = far.fold(1.0, f64::max);
        let far = if far <= 1.0 + STANDS_OUT { 1.0 } else { far };
        for c in laid.iter_mut().flat_map(|(_, at)| at) {
            c[1] = (c[1] / far).clamp(-1.0, 1.0);
        }
        more.extend(laid);
        if let Some(width) = widths.get(&beside).copied() {
            widths.insert(face, width * far);
        }
    }
    for (i, at) in more {
        if let Some(slot) = placed.get_mut(i) {
            *slot = Some(at);
        }
    }
}

/// A sweep's path, for [`along`].
#[derive(Clone, Debug, PartialEq)]
pub struct Course {
    /// Its points in order.
    pub path: Vec<Vec3>,
    /// Off the surface the sweep lies on.
    pub up: Vec3,
    /// Half the sweep's width, in millimetres.
    pub half: f64,
}

/// The places of `mesh`'s corners along `course`, for a body that is a piece of a sweep: every
/// piece counts on from the same start and is as wide, so a texture runs through them all and on
/// past the path's ends. Each face has the sweep's width; what is wider stays at its sides.
#[must_use]
pub fn along(mesh: &Mesh, course: &Course) -> Strips {
    let Course { path, up, half } = course;
    let usable = path
        .windows(2)
        .any(|w| matches!(w, [a, b] if a.dist(*b) > 0.0));
    if !usable || half.is_nan() || *half <= 0.0 {
        return Strips::default();
    }
    // room for what lies before the path's start
    let before = 4.0 * half;
    let place = |p: Vec3| {
        let (at, foot, dir) = foot(path, p, false);
        let side = dir.cross(*up).normalized().unwrap_or(Vec3::ZERO);
        [
            (at + before).max(0.0) as f32,
            ((p - foot).dot(side) / half).clamp(-1.0, 1.0) as f32,
        ]
    };
    Strips {
        corners: mesh
            .triangles
            .iter()
            .map(|t| Some(mesh.tri(t)?.map(place)))
            .collect(),
        widths: mesh.tri_face.iter().map(|f| (*f, 2.0 * half)).collect(),
        length: None,
    }
}

/// The places on a body that is one dome, a tack: its curved faces as one, seen from over their
/// middle, along their longest extent and across it, whatever strips its faces could make.
#[must_use]
pub fn dome(mesh: &Mesh) -> Strips {
    patch(mesh).unwrap_or_default()
}

/// The curved faces of a body without strips (a tack's dome) as one, seen from over their middle:
/// along their longest extent and across it. `None` for a body of flat faces.
fn patch(mesh: &Mesh) -> Option<Strips> {
    let curved: BTreeSet<u32> = mesh
        .tri_face
        .iter()
        .copied()
        .collect::<BTreeSet<u32>>()
        .into_iter()
        .filter(|f| normal(mesh, *f).is_some_and(|(_, flat)| !flat))
        .collect();
    let tris: Vec<Option<[Vec3; 3]>> = mesh
        .triangles
        .iter()
        .zip(&mesh.tri_face)
        .map(|(t, f)| {
            if curved.contains(f) {
                mesh.tri(t)
            } else {
                None
            }
        })
        .collect();
    let mut up = Vec3::ZERO;
    for [a, b, c] in tris.iter().flatten() {
        up += (*b - *a).cross(*c - *a);
    }
    let up = up.normalized()?;
    let seed = if up.x.abs() < 0.9 {
        Vec3::new(1.0, 0.0, 0.0)
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };
    let u = seed.cross(up).normalized()?;
    let v = up.cross(u);
    // the second moments of the area seen from over it, for the direction it spreads most in (of
    // the area, not the corners: how the faces are cut into triangles must not turn it)
    let (mut area, mut first, mut second) = (0.0, [0.0; 2], [0.0; 3]);
    for t in tris.iter().flatten() {
        let seen = (t[1] - t[0]).cross(t[2] - t[0]).dot(up).abs();
        let [a, b, c] = t.map(|p| [p.dot(u), p.dot(v)]);
        let sum = [a[0] + b[0] + c[0], a[1] + b[1] + c[1]];
        let ([a0, a1], [b0, b1], [c0, c1], [s0, s1]) = (a, b, c, sum);
        let moment = |x: [f64; 4], y: [f64; 4]| {
            seen * (x[0] * y[0] + x[1] * y[1] + x[2] * y[2] + x[3] * y[3]) / 12.0
        };
        let (xs, ys) = ([a0, b0, c0, s0], [a1, b1, c1, s1]);
        area += seen;
        first = [
            first[0] + seen * sum[0] / 3.0,
            first[1] + seen * sum[1] / 3.0,
        ];
        second = [
            second[0] + moment(xs, xs),
            second[1] + moment(ys, ys),
            second[2] + moment(xs, ys),
        ];
    }
    let [f0, f1] = first;
    let about = |total: f64, x: f64, y: f64| total - x * y / area;
    let (along_u, along_v) = (about(second[0], f0, f0), about(second[1], f1, f1));
    let (twist, more) = (2.0 * about(second[2], f0, f1), along_u - along_v);
    // One about as long as wide has no long way: the triangles it is cut into, others at every
    // zoom, would choose one. And of a long way's two directions always the same is taken: the
    // angle jumps from a quarter turn to one back for a dome that lies along `v`, as one along X.
    let round = twist.det_hypot(more) <= LONGER * (along_u + along_v);
    let turn = if round {
        0.0
    } else {
        0.5 * twist.det_atan2(more)
    };
    let dir = u * turn.det_cos() + v * turn.det_sin();
    let ahead = std::f64::consts::FRAC_PI_8;
    let dir = if dir.dot(u * ahead.det_cos() + v * ahead.det_sin()) < 0.0 {
        dir * -1.0
    } else {
        dir
    };
    let side = dir.cross(up);
    let extent = |axis: Vec3| {
        let at = tris.iter().flatten().flatten().map(|p| p.dot(axis));
        at.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| {
            (lo.min(x), hi.max(x))
        })
    };
    let ((start, end), (low, high)) = (extent(dir), extent(side));
    let half = (high - low) / 2.0;
    if half.is_nan() || half <= 0.0 {
        return None;
    }
    let place = |p: Vec3| {
        [
            (p.dot(dir) - start) as f32,
            ((p.dot(side) - low) / half - 1.0) as f32,
        ]
    };
    Some(Strips {
        corners: tris.iter().map(|t| t.map(|t| t.map(place))).collect(),
        widths: curved.iter().map(|f| (*f, 2.0 * half)).collect(),
        length: Some(end - start),
    })
}

/// A boundary side of a face: its edges and their points, in order.
#[derive(Clone, Debug, Default)]
struct Side {
    edges: Vec<usize>,
    points: Vec<Vec3>,
}

impl Side {
    fn length(&self) -> f64 {
        length(&self.points)
    }
    fn reversed(&self) -> Vec<Vec3> {
        self.points.iter().rev().copied().collect()
    }
}

/// A face's boundary.
enum Outline {
    /// Two loops: the face closes on itself.
    Ring([Side; 2]),
    /// One loop, its edges in order (and any holes in it, left out).
    Loop(Vec<Side>),
}

/// Which edges of a loop do what for its strip.
#[derive(Clone, Debug, Default)]
struct Cut {
    /// Along the sweep, on the strip's first and second side.
    a: Vec<usize>,
    b: Vec<usize>,
    start: Vec<usize>,
    end: Vec<usize>,
    /// The two long sides meet at the end.
    tip: bool,
}

/// What an edge is to the sweep.
#[derive(Clone, Copy)]
enum Edge {
    /// Runs along it: the places of its first and last point.
    Along([f64; 2]),
    /// Crosses it: its place, which way places grow beyond the face it was read from, and the
    /// sweep's direction out of that face there.
    Across(f64, f64, Vec3),
}

/// A face that is a strip: its two sides along the sweep, both running the same way.
struct Strip {
    a: Rail,
    b: Rail,
    /// The line midway between them, which the length along the face is read on; none where the
    /// sides meet at a tip, whose nearest points say nothing: there the sides' lengths tell it.
    centre: Option<Rail>,
    closed: bool,
    /// Length along `b` to length along `a`: `a = scale * b + shift`.
    scale: f64,
    shift: f64,
    /// Length along `a` to length along the middle of the face.
    middle: f64,
    /// Length along the middle to the place along the sweep.
    from: f64,
    per: f64,
    width: f64,
    /// Where a side turns a corner ([`Strip::within`]).
    kinks: Vec<Vec3>,
}

fn length(points: &[Vec3]) -> f64 {
    points
        .windows(2)
        .map(|w| if let [p, q] = w { p.dist(*q) } else { 0.0 })
        .sum()
}

/// The one of `found` with the largest number, of those alike the first: a mesh is cut finer or
/// coarser at every zoom, and the rounding of its lengths must not turn a texture round.
fn most<T>(found: impl Iterator<Item = (f64, T)>) -> Option<(f64, T)> {
    found.fold(None, |best: Option<(f64, T)>, next| match best {
        Some(best) if next.0 <= best.0 + ALIKE * best.0.abs() => Some(best),
        _ => Some(next),
    })
}

/// The point `at` along `points`, by length.
fn point_at(points: &[Vec3], at: f64) -> Option<Vec3> {
    let mut left = at;
    for w in points.windows(2) {
        let [p, q] = w else { continue };
        let l = p.dist(*q);
        if left <= l && l > 0.0 {
            return Some(p.lerp(*q, left / l));
        }
        left -= l;
    }
    points.last().copied()
}

/// The length along `points` of its nearest point to `p`, and how far that is. An open polyline
/// goes on straight past its ends, so a mitred end reads on.
fn nearest(points: &[Vec3], p: Vec3, closed: bool) -> (f64, f64) {
    let (at, foot, _) = foot(points, p, closed);
    (at, p.dist(foot))
}

/// The length along `points` of its nearest point to `p`, that point, and which way `points` runs
/// there ([`nearest`]).
fn foot(points: &[Vec3], p: Vec3, closed: bool) -> (f64, Vec3, Vec3) {
    let (mut best, mut least, mut run) = ((0.0, p, Vec3::ZERO), f64::INFINITY, 0.0);
    let last = points.len().saturating_sub(2);
    for (i, w) in points.windows(2).enumerate() {
        let [a, b] = w else { continue };
        let (ab, l) = (*b - *a, a.dist(*b));
        if l <= 0.0 {
            continue;
        }
        let mut t = (p - *a).dot(ab) / (l * l);
        if closed || i != 0 {
            t = t.max(0.0);
        }
        if closed || i != last {
            t = t.min(1.0);
        }
        let on = *a + ab * t;
        let d = p.dist(on);
        if d < least {
            least = d;
            best = (run + t * l, on, ab * (1.0 / l));
        }
        run += l;
    }
    best
}

/// A polyline many points are placed along: its segments in blocks, those too far off left out.
struct Rail {
    points: Vec<Vec3>,
    /// The length to the start of each block, its middle and how far it reaches from there.
    blocks: Vec<(f64, Vec3, f64)>,
    length: f64,
}

impl Rail {
    fn new(points: Vec<Vec3>) -> Rail {
        let mut run = 0.0;
        let blocks = (0..points.len().saturating_sub(1))
            .step_by(BLOCK)
            .map(|i| {
                let own = points.get(i..(i + BLOCK + 1).min(points.len()));
                let own = own.unwrap_or_default();
                let sum = own.iter().fold(Vec3::ZERO, |sum, p| sum + *p);
                let middle = sum * (1.0 / own.len().max(1) as f64);
                let reach = own.iter().map(|p| p.dist(middle)).fold(0.0, f64::max);
                let from = run;
                run += length(own);
                (from, middle, reach)
            })
            .collect();
        Rail {
            points,
            blocks,
            length: run,
        }
    }

    /// The length along it of its nearest point to `p`, and that point; with `past`, it goes on
    /// straight past an end that is its nearest point (never where another stretch of it is nearer:
    /// a line round a flange went on from its end over its own far side).
    fn foot(&self, p: Vec3, past: bool) -> (f64, Vec3) {
        let (mut best, mut least) = ((0.0, p), f64::INFINITY);
        let last = self.points.len().saturating_sub(2);
        for (n, (from, middle, reach)) in self.blocks.iter().enumerate() {
            if p.dist(*middle) - reach >= least {
                continue;
            }
            let mut run = *from;
            let own = self.points.windows(2).enumerate().skip(n * BLOCK);
            for (i, w) in own.take(BLOCK) {
                let [a, b] = w else { continue };
                let (ab, l) = (*b - *a, a.dist(*b));
                if l <= 0.0 {
                    continue;
                }
                let t = (p - *a).dot(ab) / (l * l);
                let on = t.clamp(0.0, 1.0);
                let d = p.dist(*a + ab * on);
                if d < least {
                    least = d;
                    let beyond = past && ((i == 0 && t < 0.0) || (i == last && t > 1.0));
                    let t = if beyond { t } else { on };
                    best = (run + t * l, *a + ab * t);
                }
                run += l;
            }
        }
        best
    }

    /// The length along it of its nearest point to `p`, and how far that is.
    fn nearest(&self, p: Vec3, past: bool) -> (f64, f64) {
        let (at, foot) = self.foot(p, past);
        (at, p.dist(foot))
    }

    /// Its points, each with the length to it.
    fn stations(&self) -> impl Iterator<Item = (f64, Vec3)> + '_ {
        let mut run = 0.0;
        let mut last = self.points.first().copied();
        self.points.iter().map(move |p| {
            run += last.replace(*p).map_or(0.0, |q| q.dist(*p));
            (run, *p)
        })
    }
}

/// The line midway between two sides that run the same way: through the middle between each point
/// of either and the other's nearest. A side that turns a corner while the other goes round it stays
/// at that corner so long.
fn midway(a: &Rail, b: &Rail, closed: bool) -> Option<Rail> {
    let start = b.foot(*a.points.first()?, false).0;
    // round a loop the second side is counted from beside the first's start
    let on_b = |at_a: f64, at_b: f64| {
        if closed {
            let on = at_b - start;
            on - b.length * (on / b.length - at_a / a.length).round()
        } else {
            at_b
        }
    };
    let from_a = a.stations().map(|(s, p)| {
        let (t, q) = b.foot(p, false);
        (s, on_b(s, t), p.lerp(q, 0.5))
    });
    let from_b = b.stations().map(|(t, q)| {
        let (s, p) = a.foot(q, false);
        (s, on_b(s, t), p.lerp(q, 0.5))
    });
    let mut pairs: Vec<(f64, f64, Vec3)> = from_a.chain(from_b).collect();
    if closed {
        pairs.retain(|(s, t, _)| (0.0..a.length + b.length - SAME_POINT).contains(&(s + t)));
    }
    pairs.sort_by(|x, y| (x.0 + x.1).total_cmp(&(y.0 + y.1)));
    let (mut at, mut points) = ((f64::NEG_INFINITY, f64::NEG_INFINITY), Vec::new());
    for (s, t, middle) in pairs {
        // (a nearest point that jumped ahead or back is left out)
        if s >= at.0 - SAME_POINT && t >= at.1 - SAME_POINT {
            at = (s, t);
            // (no point twice: the line runs on past its ends as its first and last pieces do)
            if points
                .last()
                .is_none_or(|p: &Vec3| p.dist(middle) > SAME_POINT)
            {
                points.push(middle);
            }
        }
    }
    if closed {
        points.push(*points.first()?);
    }
    let line = Rail::new(points);
    // (sides that do not run beside each other have no such line)
    (line.length > 0.25 * (a.length + b.length)).then_some(line)
}

impl Strip {
    /// The strip between `a` and `b`, which run the same way, round a loop (`closed`) or to one
    /// end (`tip`); `None` where one has no length.
    fn new(a: Vec<Vec3>, b: Vec<Vec3>, closed: bool, tip: bool) -> Option<Strip> {
        let (a, b) = (Rail::new(a), Rail::new(b));
        let (la, lb) = (a.length, b.length);
        if !(la > 0.0 && lb > 0.0 && la.is_finite() && lb.is_finite()) {
            return None;
        }
        let across = |f: f64| Some(b.nearest(point_at(&a.points, la * f)?, !closed));
        let (near, far, mid) = (across(0.25)?, across(0.75)?, across(0.5)?);
        let scale = la * 0.5 / (far.0 - near.0);
        let (scale, shift) = if closed {
            (la / lb, la * 0.25 - la / lb * near.0)
        } else if !tip && (0.1..=10.0).contains(&scale) {
            (scale, la * 0.25 - scale * near.0)
        } else {
            // sides that meet at a tip, whose nearest points may all be that tip: matched by how
            // far along each is
            (la / lb, 0.0)
        };
        let kinks = [&a, &b].into_iter().flat_map(|r| kinks(&r.points, closed));
        Some(Strip {
            kinks: kinks.collect(),
            shift,
            middle: f64::midpoint(1.0, 1.0 / scale),
            centre: if tip { None } else { midway(&a, &b, closed) },
            a,
            b,
            closed,
            scale,
            from: 0.0,
            per: 1.0,
            width: mid.1,
        })
    }

    /// How far round a closed strip is, along its middle.
    fn round(&self) -> f64 {
        match &self.centre {
            Some(centre) => centre.length,
            None => self.a.length * self.middle,
        }
    }

    /// The length along the middle of the face to `p`, and its place across.
    fn raw(&self, p: Vec3) -> [f64; 2] {
        let (a, da) = self.a.nearest(p, !self.closed);
        let (b, db) = self.b.nearest(p, !self.closed);
        let across = if da + db > 1.0e-9 {
            (da - db) / (da + db)
        } else {
            0.0
        };
        if let Some(centre) = &self.centre {
            return [centre.nearest(p, !self.closed).0, across];
        }
        let mut b = self.scale * b + self.shift;
        if self.closed {
            b -= ((b - a) / self.a.length).round() * self.a.length;
        }
        let w = f64::midpoint(across, 1.0);
        [(a * (1.0 - w) + b * w) * self.middle, across]
    }

    /// The raw places of the corners of triangle `tri` ([`Strip::raw`]), one at a corner of a side
    /// read from just within the triangle: all of the bend of the middle line beside it is as near,
    /// and what it was read at leant the ripples of every triangle there.
    fn within(&self, tri: [Vec3; 3], mut raw: [[f64; 2]; 3]) -> [[f64; 2]; 3] {
        let [a, b, c] = tri;
        for (p, r) in tri.iter().zip(&mut raw) {
            if self.kinks.iter().any(|k| k.dist(*p) <= SAME_POINT) {
                let middle = (a + b + c) * (1.0 / 3.0);
                let t = (INSIDE / p.dist(middle).max(INSIDE)).min(0.5);
                r[0] = self.raw(p.lerp(middle, t))[0];
            }
        }
        raw
    }

    fn place(&self, p: Vec3) -> f64 {
        self.from + self.per * self.raw(p)[0]
    }

    /// The places of a triangle's corners ([`Strip::raw`]); one across the join of a closed strip
    /// counts on past the end.
    fn corners(&self, mut raw: [[f64; 2]; 3]) -> [[f64; 2]; 3] {
        if self.closed {
            let round = self.round();
            let far = raw.iter().map(|r| r[0]).fold(f64::NEG_INFINITY, f64::max);
            for r in &mut raw {
                if far - r[0] > round * 0.5 {
                    r[0] += round;
                }
            }
        }
        let mut at = raw.map(|[s, x]| [self.from + self.per * s, x]);
        if self.closed {
            // within the first time round, wherever this face's own loops start
            let round = self.round() * self.per.abs();
            let least = at.iter().map(|c| c[0]).fold(f64::INFINITY, f64::min);
            let times = (least / round + 1.0e-6).floor();
            at = at.map(|[s, x]| [s - times * round, x]);
        }
        at
    }

    /// The lengths along a closed strip to the start of `edge` and to its end, from each point of
    /// it the near way to the next: once round for an edge that closes.
    fn span(&self, edge: &[Vec3]) -> Option<[f64; 2]> {
        let start = self.raw(*edge.first()?)[0];
        let mut end = start;
        for w in edge.windows(2) {
            let [p, q] = w else { continue };
            for to in [p.lerp(*q, 0.5), *q] {
                let on = self.raw(to)[0] - end;
                end += on - (on / self.round()).round() * self.round();
            }
        }
        Some([start, end])
    }

    /// The sweep's direction where the two sides meet at the strip's end.
    fn to_tip(&self) -> Option<Vec3> {
        let whole = |points: &[Vec3]| Some(*points.last()? - *points.first()?);
        (whole(&self.a.points)? + whole(&self.b.points)?).normalized()
    }

    /// The sweep's direction at the strip's end (`last`) or start, out of the face.
    fn outward(&self, last: bool) -> Option<Vec3> {
        let out = |points: &[Vec3]| {
            let mut ends = points.iter().copied();
            if last {
                let q = ends.next_back()?;
                (q - ends.next_back()?).normalized()
            } else {
                let p = ends.next()?;
                (p - ends.next()?).normalized()
            }
        };
        (out(&self.a.points)? + out(&self.b.points)?).normalized()
    }
}

/// The boundary of each face of `mesh`, where it can be a strip's.
fn outlines(mesh: &Mesh) -> BTreeMap<u32, Outline> {
    let mut by_face: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for (e, faces) in mesh.edge_faces.iter().enumerate() {
        // a seam, where a face meets itself, is no side of it
        let itself = match faces.as_slice() {
            [f, g] => f == g,
            [_] => mesh.seams.get(e).copied().unwrap_or(false),
            _ => true,
        };
        if itself {
            continue;
        }
        for f in faces {
            by_face.entry(*f).or_default().push(e);
        }
    }
    by_face
        .into_iter()
        .filter_map(|(f, edges)| Some((f, outline(mesh, edges)?)))
        .collect()
}

fn outline(mesh: &Mesh, edges: Vec<usize>) -> Option<Outline> {
    let mut loops = loops(mesh, edges)?;
    let long = |pieces: &[Side]| pieces.iter().map(Side::length).sum::<f64>();
    let mut longest = || {
        let (_, i) = most(loops.iter().enumerate().map(|(i, l)| (long(l), i)))?;
        Some(loops.remove(i))
    };
    let (a, b) = (longest()?, longest());
    // (a toe round a square post turns its corners, the other goes round them)
    if let Some(b) = &b
        && ((loops.is_empty() && corners(&a) == corners(b)) || long(b) >= RING * long(&a))
    {
        let whole = |pieces: &[Side]| Side {
            edges: pieces.iter().flat_map(|s| s.edges.clone()).collect(),
            points: joined(pieces),
        };
        return Some(Outline::Ring([whole(&a), whole(b)]));
    }
    Some(Outline::Loop(a))
}

/// How many corners a loop has.
fn corners(pieces: &[Side]) -> usize {
    let next = pieces.iter().cycle().skip(1);
    pieces.iter().zip(next).filter(|(a, b)| turns(a, b)).count()
}

/// Whether the boundary turns a corner from `a` onto `b`.
fn turns(a: &Side, b: &Side) -> bool {
    let leaving = || {
        let mut p = a.points.iter().rev();
        let (last, before) = (*p.next()?, *p.next()?);
        (last - before).normalized()
    };
    let entering = || {
        let mut p = b.points.iter();
        let (first, next) = (*p.next()?, *p.next()?);
        (next - first).normalized()
    };
    matches!((leaving(), entering()), (Some(out), Some(into)) if out.dot(into) < CORNER)
}

/// The points where a side turns a corner.
fn kinks(points: &[Vec3], closed: bool) -> Vec<Vec3> {
    let turns = |p: Vec3, q: Vec3, r: Vec3| {
        let ways = ((q - p).normalized(), (r - q).normalized());
        matches!(ways, (Some(out), Some(into)) if out.dot(into) < CORNER)
    };
    let inner = points.windows(3).filter_map(|w| match w {
        [p, q, r] if turns(*p, *q, *r) => Some(*q),
        _ => None,
    });
    let mut out: Vec<Vec3> = inner.collect();
    if closed
        && let ([first, second, ..], [.., before, _]) = (points, points)
        && turns(*before, *first, *second)
    {
        out.push(*first);
    }
    out
}

/// The points of `pieces` end to end, each shared end once.
fn joined<'a>(pieces: impl IntoIterator<Item = &'a Side>) -> Vec<Vec3> {
    let mut points: Vec<Vec3> = Vec::new();
    for piece in pieces {
        let skip = usize::from(!points.is_empty());
        points.extend(piece.points.iter().skip(skip));
    }
    points
}

/// `edges` chained into closed loops, each edge turned to run on from the one before; `None`
/// where they do not close.
fn loops(mesh: &Mesh, edges: Vec<usize>) -> Option<Vec<Vec<Side>>> {
    let (closed, open): (Vec<Side>, Vec<Side>) = edges
        .into_iter()
        .filter_map(|e| {
            let points = mesh.edges.get(e)?.clone();
            (points.len() > 1 && length(&points) > 0.0).then(|| Side {
                edges: vec![e],
                points,
            })
        })
        .partition(|s| {
            matches!((s.points.first(), s.points.last()), (Some(p), Some(q)) if p.dist(*q) <= SAME_POINT)
        });
    let mut loops: Vec<Vec<Side>> = closed.into_iter().map(|s| vec![s]).collect();
    let mut left = VecDeque::from(open);
    while let Some(first) = left.pop_front() {
        let start = *first.points.first()?;
        let mut end = *first.points.last()?;
        let mut pieces = vec![first];
        while end.dist(start) > SAME_POINT {
            let near = |p: Option<&Vec3>| p.map_or(f64::INFINITY, |p| p.dist(end));
            let at = left.iter().position(|s| {
                near(s.points.first()) <= SAME_POINT || near(s.points.last()) <= SAME_POINT
            })?;
            let mut next = left.remove(at)?;
            if near(next.points.first()) > SAME_POINT {
                next.points.reverse();
            }
            end = *next.points.last()?;
            pieces.push(next);
        }
        loops.push(pieces);
    }
    Some(loops)
}

type Known = BTreeMap<usize, Edge>;
/// A face as a strip, with what its edges are for it.
type Placed = Option<(Strip, Cut)>;

/// The body's faces as strips, each following from a face it shares an edge with.
fn follow(mesh: &Mesh, faces: &BTreeMap<u32, Outline>) -> BTreeMap<u32, (Strip, Cut)> {
    let mut edges = Known::new();
    let mut found: BTreeMap<u32, (Strip, Cut)> = BTreeMap::new();
    let mut open: Vec<u32> = faces.keys().copied().collect();
    // what was known when the faces beside it were last looked for: they go in layers, so that the
    // walls round a filled slot are all placed before the face on top of them
    let mut layer = Known::new();
    while !open.is_empty() {
        // first the faces beside a strip, then the next one along, then the start of another run
        let each = || open.iter().enumerate();
        let on = |known: &Known| {
            each().find_map(|(i, f)| Some((i, Some(beside(mesh, faces.get(f)?, known)?))))
        };
        let mut next = on(&layer);
        if next.is_none() {
            layer.clone_from(&edges);
            next = on(&layer);
        }
        let step = next
            .or_else(|| {
                // the widest, so that places round a bend are counted on the crown, not on a leg
                let width = |p: &Placed| p.as_ref().map_or(-1.0, |(s, _)| s.width);
                most(each().filter_map(|(i, f)| {
                    let placed = beyond(mesh, *f, faces.get(f)?, &edges)?;
                    Some((width(&placed), (i, placed)))
                }))
                .map(|(_, next)| next)
            })
            .or_else(|| seed(&open, faces, &edges))
            .or_else(|| lid(&open, faces, &edges));
        let Some((i, placed)) = step else { break };
        let face = open.swap_remove(i);
        if let Some((strip, cut)) = placed {
            mark(mesh, &cut, &strip, &mut edges);
            found.insert(face, (strip, cut));
        }
    }
    found
}

fn ring_strip([a, b]: &[Side; 2]) -> Option<(Strip, Cut)> {
    // the second loop turned to go round the way the first does
    let (la, lb) = (length(&a.points), length(&b.points));
    let at = |f: f64| Some(nearest(&b.points, point_at(&a.points, la * f)?, true).0 / lb);
    let step = at(0.4)? - at(0.3)?;
    let second = if step - step.round() < 0.0 {
        b.reversed()
    } else {
        b.points.clone()
    };
    let cut = Cut {
        a: a.edges.clone(),
        b: b.edges.clone(),
        ..Cut::default()
    };
    Some((Strip::new(a.points.clone(), second, true, false)?, cut))
}

/// The sides of `pieces` from `from` on, `count` of them, round the loop.
fn round(pieces: &[Side], from: usize, count: usize) -> impl Iterator<Item = &Side> + Clone {
    pieces.iter().cycle().skip(from).take(count)
}

fn edges_of<'a>(pieces: impl Iterator<Item = &'a Side>) -> Vec<usize> {
    pieces.flat_map(|s| s.edges.clone()).collect()
}

/// A way to take a loop as a strip: its start's first edge and how many there are, then the
/// edges of one long side, of the end (none: a tip) and of the other long side.
#[derive(Clone, Copy)]
struct Way {
    from: usize,
    start: usize,
    a: usize,
    end: usize,
    b: usize,
}

impl Way {
    fn at(&self) -> [usize; 3] {
        let a = self.from + self.start;
        [a, a + self.a, a + self.a + self.end]
    }

    /// Whether no edge known to run along the sweep is in an end, and none known to cross it in
    /// a long side (`any`: that alone does not matter).
    fn fits(&self, known: &[Option<bool>], any: bool) -> bool {
        let all = |from: usize, count: usize, not: bool| {
            let mut kinds = known.iter().cycle().skip(from).take(count);
            kinds.all(|k| *k != Some(not))
        };
        let [a, end, b] = self.at();
        all(self.from, self.start, true)
            && all(end, self.end, true)
            && (any || (all(a, self.a, false) && all(b, self.b, false)))
    }

    /// The two long sides, both from the start on.
    fn sides(&self, pieces: &[Side]) -> [Vec<Vec3>; 2] {
        let [a, _, b] = self.at();
        let mut back = joined(round(pieces, b, self.b));
        back.reverse();
        [joined(round(pieces, a, self.a)), back]
    }

    fn cut(&self, pieces: &[Side]) -> Cut {
        let [a, end, b] = self.at();
        Cut {
            a: edges_of(round(pieces, a, self.a)),
            b: edges_of(round(pieces, b, self.b)),
            start: edges_of(round(pieces, self.from, self.start)),
            end: edges_of(round(pieces, end, self.end)),
            tip: self.end == 0,
        }
    }

    /// How well the long sides fit: long for how far apart they are, as long as each other, with
    /// few corners in them.
    fn fit(&self, pieces: &[Side]) -> Option<f64> {
        let [a, b] = self.sides(pieces);
        let (la, lb) = (length(&a), length(&b));
        let apart = point_at(&a, la * 0.5)?.dist(point_at(&b, lb * 0.5)?);
        // sides that meet are half as far apart in the middle
        let apart = if self.end == 0 { 2.0 * apart } else { apart };
        let [at, _, bt] = self.at();
        let turned = |from: usize, count: usize| {
            let side = round(pieces, from, count);
            side.clone()
                .zip(side.skip(1))
                .filter(|(p, q)| turns(p, q))
                .count()
        };
        // (an end that turns a corner is one too: a leg of an L is no end of the other)
        let ends = turned(self.from, self.start) + turned(at + self.a, self.end);
        let corners = turned(at, self.a) + turned(bt, self.b) + ends;
        let cost = (0..corners).fold(1.0, |c, _| c * CORNER_COST);
        (la > 0.0 && lb > 0.0)
            .then(|| la.min(lb) * la.min(lb) / (la.max(lb) * apart.max(1.0e-9)) * cost)
    }
}

/// The ways to take a loop of `n` edges as a strip; with `tips`, those whose long sides meet at
/// the end too.
fn ways(n: usize, tips: bool) -> impl Iterator<Item = Way> {
    let most = if n <= MOST_FOR_SPLIT_ENDS { 3 } else { 1 };
    let n = if n <= MOST_EDGES { n } else { 0 };
    (0..n).flat_map(move |from| {
        (1..=most).flat_map(move |start| {
            (usize::from(!tips)..=most).flat_map(move |end| {
                let left = n.saturating_sub(start + end);
                (1..left).map(move |a| Way {
                    from,
                    start,
                    a,
                    end,
                    b: left - a,
                })
            })
        })
    })
}

/// What is known of each side of a loop: `Some(true)` runs along the sweep, `Some(false)` crosses
/// it.
fn kinds(pieces: &[Side], edges: &Known) -> Vec<Option<bool>> {
    let kind = |e: &usize| edges.get(e).map(|k| matches!(k, Edge::Along(_)));
    pieces
        .iter()
        .map(|s| s.edges.iter().find_map(kind))
        .collect()
}

fn best(
    pieces: &[Side],
    ways: impl Iterator<Item = Way>,
    fit: impl Fn(&Way) -> Option<f64>,
) -> Option<(f64, Strip, Cut)> {
    let (fit, way) = most(ways.filter_map(|w| Some((fit(&w)?, w))))?;
    let [a, b] = way.sides(pieces);
    let across = a.first()?.dist(*b.first()?);
    let mut strip = Strip::new(a, b, false, way.end == 0)?;
    if way.end == 0 {
        strip.width = across;
    }
    Some((fit, strip, way.cut(pieces)))
}

/// The strip of a face with an edge that runs along a strip already found, its places matched to
/// that edge's. `None`: no such edge, or none it can follow.
fn beside(mesh: &Mesh, outline: &Outline, edges: &Known) -> Option<(Strip, Cut)> {
    // the longest: a short one's places say little of how fast they grow
    let along = |pieces: &[Side]| {
        let known = pieces.iter().flat_map(|s| &s.edges).filter_map(|e| {
            let points = mesh.edges.get(*e)?;
            match edges.get(e) {
                Some(Edge::Along([p, q])) if (q - p).abs() > 1.0e-9 => {
                    Some((length(points), (*e, [*p, *q])))
                }
                _ => None,
            }
        });
        most(known).map(|(_, at)| at)
    };
    match outline {
        Outline::Ring(sides) => {
            let (edge, [from, to]) = along(sides)?;
            let (mut strip, cut) = ring_strip(sides)?;
            let [start, end] = strip.span(mesh.edges.get(edge)?)?;
            if (end - start).abs() > 1.0e-9 {
                strip.per = pace((to - from) / (end - start));
                strip.from = from - strip.per * start;
            }
            Some((strip, cut))
        }
        Outline::Loop(pieces) => {
            let at = along(pieces)?;
            let known = kinds(pieces, edges);
            let (_, strip, cut) = best(pieces, ways(pieces.len(), false), |w| {
                w.fits(&known, false).then(|| w.fit(pieces)).flatten()
            })?;
            Some((fitted(strip, mesh, at), cut))
        }
    }
}

/// How fast places grow along a face beside another: as on the edge they share, round a bend faster
/// or slower than its own length; never by more than twice, which no bend asks for but an edge read
/// at a corner did (nine times, and the ripples were as fine as hairs).
fn pace(r: f64) -> f64 {
    if (0.5..=2.0).contains(&r.abs()) {
        r
    } else {
        r.signum()
    }
}

/// `strip` with its places those of the known edge `at`.
fn fitted(mut strip: Strip, mesh: &Mesh, (edge, [from, to]): (usize, [f64; 2])) -> Strip {
    let ends = mesh
        .edges
        .get(edge)
        .and_then(|e| Some((*e.first()?, *e.last()?)));
    let Some((p, q)) = ends else {
        return strip;
    };
    let (rp, rq) = (strip.raw(p)[0], strip.raw(q)[0]);
    if (rq - rp).abs() > 1.0e-9 {
        strip.per = pace((to - from) / (rq - rp));
        strip.from = from - strip.per * rp;
    }
    strip
}

/// The strip of a face that goes on from a strip already found across an edge they share: round
/// a mitre or a bend, or onto a rounded or ramped end, which comes to a tip. `Some(None)`: the
/// face closes the sweep's end, or is no strip.
fn beyond(mesh: &Mesh, face: u32, outline: &Outline, edges: &Known) -> Option<Placed> {
    let Outline::Loop(pieces) = outline else {
        return None;
    };
    let crossing = |e: &usize| match edges.get(e) {
        Some(Edge::Across(at, way, out)) => Some((*at, *way, *out)),
        _ => None,
    };
    let (_, _, out) = pieces.iter().flat_map(|s| &s.edges).find_map(crossing)?;
    let caps = normal(mesh, face).is_none_or(|(n, flat)| flat && n.dot(out).abs() > END_CAP);
    if caps {
        return Some(None);
    }
    let known = kinds(pieces, edges);
    let placed = if let [one, other] = pieces.as_slice() {
        // a bow on the edge it goes on from: the tip is in the middle of the bow
        let (edge, bow) = if known.first() == Some(&Some(false)) {
            (one, other)
        } else {
            (other, one)
        };
        bowed(edge, bow)
    } else {
        // a tip only where the face has no far end: a short leg past a mitre has one
        let fitting = |tips: bool| {
            best(pieces, ways(pieces.len(), tips), |w| {
                w.fits(&known, false).then(|| w.fit(pieces)).flatten()
            })
        };
        fitting(false)
            .or_else(|| fitting(true))
            .or_else(|| {
                // a rounded end all of whose neighbours were found first: it runs the way that takes
                // it farthest out
                best(pieces, ways(pieces.len(), true), |w| {
                    if !w.fits(&known, true) {
                        return None;
                    }
                    let [a, b] = w.sides(pieces);
                    let start = a.first()?.lerp(*b.first()?, 0.5);
                    Some((a.last()?.lerp(*b.last()?, 0.5) - start).dot(out))
                })
            })
            .map(|(_, strip, cut)| (strip, cut))
    };
    // places count on from the shared edge, which is the strip's start or its end
    Some(placed.and_then(|(mut strip, cut)| {
        let shared = |group: &[usize]| group.iter().find_map(|e| Some((*e, crossing(e)?)));
        let ((edge, (at, way, _)), first) = match shared(&cut.start) {
            Some(found) => (found, true),
            None => (shared(&cut.end)?, false),
        };
        let points = mesh.edges.get(edge)?;
        let here = strip.raw(point_at(points, length(points) * 0.5)?)[0];
        strip.per = if first { way } else { -way };
        strip.from = at - strip.per * here;
        Some((strip, cut))
    }))
}

/// The strip from the edge `edge` to the middle of `bow`, the only other edge of its face.
fn bowed(edge: &Side, bow: &Side) -> Option<(Strip, Cut)> {
    let half = length(&bow.points) * 0.5;
    let tip = point_at(&bow.points, half)?;
    let upto = |points: Vec<Vec3>| {
        let mut run = 0.0;
        let mut last = points.first().copied();
        let mut out: Vec<Vec3> = points
            .into_iter()
            .take_while(|p| {
                run += last.replace(*p).map_or(0.0, |q| q.dist(*p));
                run < half
            })
            .collect();
        out.push(tip);
        out
    };
    let (a, b) = (upto(bow.points.clone()), upto(bow.reversed()));
    let width = a.first()?.dist(*b.first()?);
    let mut strip = Strip::new(a, b, false, true)?;
    strip.width = width;
    let cut = Cut {
        start: edge.edges.clone(),
        end: bow.edges.clone(),
        tip: true,
        ..Cut::default()
    };
    Some((strip, cut))
}

/// The face a run starts from: one that closes on itself, else one long for its width, else one
/// between two edges that meet; of those the widest, whose length along the run is then the one
/// counted. Only faces no strip has reached.
fn seed(open: &[u32], faces: &BTreeMap<u32, Outline>, edges: &Known) -> Option<(usize, Placed)> {
    let fresh = |sides: &[Side]| {
        !sides
            .iter()
            .flat_map(|s| &s.edges)
            .any(|e| edges.contains_key(e))
    };
    let start = |outline: &Outline| match outline {
        Outline::Ring(sides) if fresh(sides) => {
            let (strip, cut) = ring_strip(sides)?;
            Some((2, 0.0, strip, cut))
        }
        Outline::Loop(pieces) if fresh(pieces) => {
            if let [a, b] = pieces.as_slice() {
                let cut = Cut {
                    a: a.edges.clone(),
                    b: b.edges.clone(),
                    ..Cut::default()
                };
                return Some((
                    0,
                    0.0,
                    Strip::new(a.points.clone(), b.reversed(), false, false)?,
                    cut,
                ));
            }
            let (fit, strip, cut) = best(pieces, ways(pieces.len(), false), |w| w.fit(pieces))?;
            Some((1, fit, strip, cut))
        }
        _ => None,
    };
    let found: Vec<_> = open
        .iter()
        .enumerate()
        .filter_map(|(i, f)| Some((i, start(faces.get(f)?)?)))
        .collect();
    let first = found.iter().map(|(_, f)| f.0).max()?;
    let fit = found
        .iter()
        .filter(|(_, f)| f.0 == first)
        .fold(0.0, |fit: f64, (_, f)| fit.max(f.1));
    let long = found
        .into_iter()
        .filter(|(_, f)| f.0 == first && f.1 >= LONG_ENOUGH * fit);
    most(long.map(|(i, (_, _, strip, cut))| (strip.width, (i, Some((strip, cut))))))
        .map(|(_, start)| start)
}

/// The face that closes the top of walls that run round (a filled slot's): every side of it runs
/// along them, so it is no end of theirs, and is laid out by itself, along its own long sides.
fn lid(open: &[u32], faces: &BTreeMap<u32, Outline>, edges: &Known) -> Option<(usize, Placed)> {
    open.iter().enumerate().find_map(|(i, f)| {
        let Outline::Loop(pieces) = faces.get(f)? else {
            return None;
        };
        if kinds(pieces, edges).iter().any(|k| *k != Some(true)) {
            return None;
        }
        let (_, strip, cut) = best(pieces, ways(pieces.len(), false), |w| w.fit(pieces))?;
        Some((i, Some((strip, cut))))
    })
}

/// Say what the edges of a face found to be `strip` are to the sweep.
fn mark(mesh: &Mesh, cut: &Cut, strip: &Strip, edges: &mut Known) {
    for e in cut.a.iter().chain(&cut.b) {
        let ends = mesh
            .edges
            .get(*e)
            .and_then(|p| Some((*p.first()?, *p.last()?)));
        let Some((p, q)) = ends else { continue };
        let at = if strip.closed {
            let points = mesh.edges.get(*e).map_or(&[][..], Vec::as_slice);
            let Some(ends) = strip.span(points) else {
                continue;
            };
            ends.map(|s| strip.from + strip.per * s)
        } else {
            [strip.place(p), strip.place(q)]
        };
        edges.entry(*e).or_insert(Edge::Along(at));
    }
    for (group, last) in [(&cut.start, false), (&cut.end, true)] {
        let out = if last && cut.tip {
            strip.to_tip()
        } else {
            strip.outward(last)
        };
        let way = if last { strip.per } else { -strip.per };
        for e in group {
            // (the sweep does not go on over a toe: the wall under a bead, taken the wrong way,
            // would turn the bead's own face)
            let Some(points) = mesh.edges.get(*e).filter(|_| !as_a_toe(mesh, *e)) else {
                continue;
            };
            let middle = point_at(points, length(points) * 0.5);
            if let (Some(p), Some(out)) = (middle, out) {
                edges
                    .entry(*e)
                    .or_insert_with(|| Edge::Across(strip.place(p), way.signum(), out));
            }
        }
    }
}

/// Where a strip lies across the faces it joins smoothly side by side: the places of its two
/// sides, -1 to 1 over all of them, and their width together.
struct Span {
    a: f64,
    b: f64,
    width: f64,
    /// The first of those faces.
    first: u32,
}

/// The width of each strip: one for all that follow each other end to end, the mean by their
/// length, so that a texture sized by it does not change from piece to piece of a bead.
fn one_width(
    found: &BTreeMap<u32, (Strip, Cut)>,
    spans: &BTreeMap<u32, Span>,
) -> BTreeMap<u32, f64> {
    let mut run: BTreeMap<u32, u32> = spans.iter().map(|(f, s)| (*f, s.first)).collect();
    let mut met: BTreeMap<usize, u32> = BTreeMap::new();
    for (f, (_, cut)) in found {
        for e in cut.start.iter().chain(&cut.end) {
            let Some(g) = met.insert(*e, *f) else {
                continue;
            };
            if let (Some(p), Some(q)) = (run.get(f).copied(), run.get(&g).copied()) {
                for r in run.values_mut().filter(|r| **r == p.max(q)) {
                    *r = p.min(q);
                }
            }
        }
    }
    let mut sums: BTreeMap<u32, [f64; 2]> = BTreeMap::new();
    for (f, r) in &run {
        if let (Some((strip, _)), Some(span)) = (found.get(f), spans.get(f)) {
            let [sum, long] = sums.entry(*r).or_default();
            *sum += span.width * strip.round();
            *long += strip.round();
        }
    }
    let mean = |r: &u32| sums.get(r).map(|[sum, long]| sum / long);
    run.iter()
        .filter_map(|(f, r)| Some((*f, mean(r)?)))
        .collect()
}

/// Each strip's span ([`Span`]). Faces that run smoothly into each other all the way round have
/// no outer sides, and those that curl round under themselves ([`CURLED`]) none to see: each keeps
/// its own.
fn side_by_side(mesh: &Mesh, found: &BTreeMap<u32, (Strip, Cut)>) -> BTreeMap<u32, Span> {
    // per edge along the sweep, the strips it is a side of: `false` their first, `true` their second
    let mut beside: BTreeMap<usize, Vec<(u32, bool)>> = BTreeMap::new();
    for (f, (_, cut)) in found {
        for (edges, second) in [(&cut.a, false), (&cut.b, true)] {
            for e in edges {
                beside.entry(*e).or_default().push((*f, second));
            }
        }
    }
    let mut joins: BTreeMap<u32, Vec<(bool, u32, bool)>> = BTreeMap::new();
    for (e, sides) in &beside {
        if let [(f, p), (g, q)] = sides.as_slice()
            && f != g
            && runs_smoothly(mesh, *e, *f, *g)
        {
            joins.entry(*f).or_default().push((*p, *g, *q));
            joins.entry(*g).or_default().push((*q, *f, *p));
        }
    }
    let width = |f: u32| found.get(&f).map_or(0.0, |(s, _)| s.width);
    let mut out: BTreeMap<u32, Span> = BTreeMap::new();
    for first in found.keys() {
        if out.contains_key(first) {
            continue;
        }
        // the sides' places in millimetres, from the first face on
        let mut at: BTreeMap<u32, [f64; 2]> = BTreeMap::from([(*first, [0.0, width(*first)])]);
        let mut next = vec![*first];
        let mut round = false;
        while let Some(f) = next.pop() {
            let Some(&[a, b]) = at.get(&f) else { continue };
            for (second, g, other) in joins.get(&f).into_iter().flatten() {
                let (here, way) = if *second { (b, b - a) } else { (a, a - b) };
                let there = here + way.signum() * width(*g);
                let sides = if *other { [there, here] } else { [here, there] };
                if let Some(was) = at.get(g) {
                    round |= (was[0] - sides[0]).abs() > 0.5 * width(*g);
                } else {
                    at.insert(*g, sides);
                    next.push(*g);
                }
            }
        }
        let low = at.values().flatten().copied().fold(f64::INFINITY, f64::min);
        let high = at
            .values()
            .flatten()
            .copied()
            .fold(f64::NEG_INFINITY, f64::max);
        let rail = |x: f64| {
            let ([a, _], (strip, _)) = at
                .iter()
                .find_map(|(f, at)| Some((at, found.get(f).filter(|_| at.contains(&x))?)))?;
            Some(if *a == x { &strip.a } else { &strip.b })
        };
        if at.len() > 1
            && let (Some(a), Some(b)) = (rail(low), rail(high))
            && let Some(p) = point_at(&a.points, a.length * 0.5)
        {
            round |= CURLED * b.nearest(p, false).1 < high - low;
        }
        for (f, [a, b]) in at {
            let place = |x: f64| 2.0 * (x - low) / (high - low).max(1.0e-9) - 1.0;
            let span = if round {
                Span {
                    a: -1.0,
                    b: 1.0,
                    width: width(f),
                    first: f,
                }
            } else {
                Span {
                    a: place(a),
                    b: place(b),
                    width: high - low,
                    first: *first,
                }
            };
            out.insert(f, span);
        }
    }
    out
}

/// Whether faces `f` and `g` have one normal on edge `e`, which they share.
fn runs_smoothly(mesh: &Mesh, e: usize, f: u32, g: u32) -> bool {
    let Some(p) = mesh.edges.get(e).and_then(|p| p.get(p.len() / 2)) else {
        return false;
    };
    let own = |face: u32| -> BTreeSet<u32> {
        let all = mesh.triangles.iter().zip(&mesh.tri_face);
        all.filter(|(_, of)| **of == face)
            .flat_map(|(t, _)| *t)
            .collect()
    };
    one_normal(mesh, *p, &own(f), &own(g))
}

/// Whether two faces, given by their vertices, have one normal at `p`, which is on both.
fn one_normal(mesh: &Mesh, p: Vec3, f: &BTreeSet<u32>, g: &BTreeSet<u32>) -> bool {
    let normal = |own: &BTreeSet<u32>| normal_at(mesh, p, own.iter().copied());
    matches!((normal(f), normal(g)), (Some(m), Some(n)) if m.dot(n) > SMOOTH)
}

/// The normal at the one of the vertices `own` nearest to `p`.
fn normal_at(mesh: &Mesh, p: Vec3, own: impl Iterator<Item = u32>) -> Option<Vec3> {
    let (_, v) = own
        .filter_map(|v| Some((mesh.positions.get(v as usize)?.dist(p), v)))
        .min_by(|a, b| a.0.total_cmp(&b.0))?;
    mesh.normals.get(v as usize)?.normalized()
}

/// Whether the two faces that share edge `e` meet on it as sharply as at a toe ([`AS_A_TOE`]).
fn as_a_toe(mesh: &Mesh, e: usize) -> bool {
    let (Some(&[f, g]), Some(points)) =
        (mesh.edge_faces.get(e).map(Vec::as_slice), mesh.edges.get(e))
    else {
        return false;
    };
    let normal = |face: u32| {
        let own = mesh.triangles.iter().zip(&mesh.tri_face);
        let own = own.filter(|(_, of)| **of == face).flat_map(|(t, _)| *t);
        normal_at(mesh, *points.get(points.len() / 2)?, own)
    };
    matches!((normal(f), normal(g)), (Some(m), Some(n)) if m.dot(n) < AS_A_TOE)
}

/// The mean normal of face `face`, and whether the face is flat.
fn normal(mesh: &Mesh, face: u32) -> Option<(Vec3, bool)> {
    let (mut sum, mut area) = (Vec3::ZERO, 0.0);
    for (t, _) in mesh
        .triangles
        .iter()
        .zip(&mesh.tri_face)
        .filter(|(_, f)| **f == face)
    {
        let [a, b, c] = mesh.tri(t)?;
        let twice = (b - a).cross(c - a);
        sum += twice;
        area += twice.len();
    }
    Some((sum.normalized()?, sum.len() > FLAT * area))
}

#[cfg(test)]
#[path = "strip_tests.rs"]
mod tests;
