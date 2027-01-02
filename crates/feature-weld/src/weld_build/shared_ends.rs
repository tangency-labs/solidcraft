//! Beads that go on into one another by a whole end each: round a tube's foot, where the root runs on smoothly from one
//! edge to the next, the two beads end on one and the same flat section. Those ends are taken off and the rest is sewn,
//! as [`super::foot`] closes its pieces; the kernel's union, slow where many strips run on smoothly into as many others
//! (25.6 s for the six beads round a 38 mm tube), is left for beads that really cross or meet by a part of an end.

use std::collections::BTreeMap;

use cad_geom::about_line::lean;
use solidcraft_geom::{Aabb3, PlaneGeom as _, Vec3Geom as _};
use solidcraft_kernel::api::{Plane, Vec3};
use solidcraft_kernel::{Body, FaceSurface, face_surface, map_on_threads, profiles};

use super::curved::keeps;
use super::{TOUCH, boxes_beyond};

/// A flat face of a bead: the way out of it, and the ends and the middle of each of its edges.
struct Flat {
    face: usize,
    out: Vec3,
    points: Vec<Vec3>,
}

fn flats(body: &Body) -> Vec<Flat> {
    let top = body.topology();
    let read = |face: usize| -> Option<Flat> {
        let Some(FaceSurface::Plane { normal, .. }) = face_surface(body, face) else { return None };
        let mut points = Vec::new();
        for (e, _) in top.face_edge_loops(face)?.into_iter().flatten() {
            let curve = body.edge_curve(e as usize)?;
            let [a, b] = curve.interval();
            for t in [a, 0.5 * (a + b), b] {
                points.push(curve.point(t)?);
            }
        }
        Some(Flat { face, out: normal.vec(), points })
    };
    (0..body.face_count()).filter_map(read).collect()
}

/// Whether two flat faces are one and the same, seen from both its sides. (The sewing proves it: it closes only then.)
fn same(a: &Flat, b: &Flat, tol: f64) -> bool {
    let on = |p: &Vec3, other: &Flat| other.points.iter().any(|q| (*p - *q).len() <= tol);
    a.points.len() == b.points.len() && lean(a.out, b.out) < 0.0 && a.points.iter().all(|p| on(p, b)) && b.points.iter().all(|q| on(q, a))
}

/// An end two beads share: which beads, the place of it among the flat faces of each, and its plane, out of the first and
/// out of the second.
struct Shared {
    beads: [usize; 2],
    flats: [usize; 2],
    planes: [Plane; 2],
}

/// Each of `count` things with the least one it is linked to by `links`, over others too.
fn linked(count: usize, links: impl Iterator<Item = [usize; 2]>) -> Vec<usize> {
    let mut of: Vec<usize> = (0..count).collect();
    for link in links {
        let [a, b] = link.map(|k| of[k]);
        of.iter_mut().filter(|k| **k == a.max(b)).for_each(|k| *k = a.min(b));
    }
    of
}

/// `pieces`, beads whose boxes meet, as whole bodies by the ends they share. Two beads that share an end are told to have
/// nothing else in common where each lies on its own side of it, or the one does and the faces the other has near it do
/// too (a bead most of the way round a branch goes past the plane of its own end, far from it: W209), any two
/// others where such an end lies between them and one of them is clear of it; those not told so are united by the kernel
/// first. `None` where no bead shares an end with one it is told apart from, and where what is sewn does not close: the
/// pieces are then united as they are.
pub(super) fn joined(pieces: &[Body]) -> Option<Vec<Body>> {
    let tol = profiles::zone_tolerance().ok()?;
    let ends: Vec<Vec<Flat>> = pieces.iter().map(flats).collect();
    let pairs = (0..pieces.len()).flat_map(|j| (0..j).map(move |i| [i, j]));
    let close: Vec<[usize; 2]> = pairs.filter(|&[i, j]| !boxes_beyond(&pieces[i], &pieces[j], TOUCH)).collect();
    let mut shared: Vec<Shared> = Vec::new();
    for &[i, j] in &close {
        for (k, end) in ends[i].iter().enumerate() {
            let Some(other) = ends[j].iter().position(|other| same(end, other, tol)) else { continue };
            let at = *end.points.first()?;
            let planes = [Plane::from_normal(at, end.out)?, Plane::from_normal(at, -end.out)?];
            shared.push(Shared { beads: [i, j], flats: [k, other], planes });
        }
    }
    if shared.is_empty() {
        return None;
    }
    let behind = |bead: usize, plane: &Plane, by: f64| solidcraft_kernel::reaches_past_plane(&pieces[bead], plane, by).is_ok_and(|past| !past);
    // (another flat face of both there may be an end they meet by a part of)
    let bare = |bead: usize, plane: &Plane| {
        let taken = |k: usize| shared.iter().any(|s| (0..2).any(|side| (s.beads[side], s.flats[side]) == (bead, k)));
        !ends[bead].iter().enumerate().any(|(k, flat)| !taken(k) && flat.points.iter().all(|p| plane.height(*p).abs() <= TOUCH))
    };
    // (no face of `bead` comes into `other`, which lies on the far side of `plane`: each is clear of its box or on its own
    // side; and at their end `other` lies outside it)
    let clear = |bead: usize, plane: &Plane, other: usize| {
        let (Some(boxes), Ok(own)) = (pieces[bead].face_boxes(), pieces[other].exact_bounds()) else { return false };
        let room = Vec3::new(tol, tol, tol);
        let off = |b: &Aabb3| Aabb3 { min: b.min.max(own.min) - room, max: b.max.min(own.max) + room }.is_empty();
        let far: Vec<usize> = (0..boxes.len()).filter(|&f| off(&boxes[f])).collect();
        !far.is_empty()
            && solidcraft_kernel::remove_faces(&pieces[bead], &far)
                .and_then(|near| solidcraft_kernel::reaches_past_plane(&near, plane, tol))
                .is_ok_and(|past| !past)
    };
    let apart = |&[i, j]: &[usize; 2]| {
        let mut own = shared.iter().filter(|s| s.beads == [i, j]).peekable();
        if own.peek().is_some() {
            return own.any(|s| {
                let [out_of_i, out_of_j] = &s.planes;
                let sides = || match (behind(i, out_of_i, tol), behind(j, out_of_j, tol)) {
                    (true, true) => true,
                    (true, false) => clear(j, out_of_j, i),
                    (false, true) => clear(i, out_of_i, j),
                    (false, false) => false,
                };
                (bare(i, out_of_i) || bare(j, out_of_i)) && sides()
            });
        }
        let between = |a: &Plane, b: &Plane| (behind(i, a, -TOUCH) && behind(j, b, tol)) || (behind(j, b, -TOUCH) && behind(i, a, tol));
        shared.iter().any(|s| between(&s.planes[0], &s.planes[1]) || between(&s.planes[1], &s.planes[0]))
    };
    let told = map_on_threads(&close, usize::MAX, apart);
    let group = linked(pieces.len(), close.iter().zip(&told).filter(|(_, told)| **told != Some(true)).map(|(pair, _)| *pair));
    shared.retain(|s| group[s.beads[0]] != group[s.beads[1]]);
    if shared.is_empty() {
        return None;
    }
    // the beads that cross, as one body each
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (bead, &of) in group.iter().enumerate() {
        groups.entry(of).or_default().push(bead);
    }
    let groups: Vec<(usize, Vec<usize>)> = groups.into_iter().collect();
    // each with the ends it shares with the others taken off
    let opened = map_on_threads(&groups, usize::MAX, |(of, beads)| -> Option<Body> {
        let mine = shared.iter().flat_map(|s| (0..2).map(move |side| (s.beads[side], s.flats[side]))).filter(|(bead, _)| group[*bead] == *of);
        let (body, open): (Body, Vec<usize>) = if let [bead] = beads[..] {
            (pieces[bead].clone(), mine.map(|(_, k)| ends[bead][k].face).collect())
        } else {
            let mut lumps = solidcraft_kernel::union_all(&beads.iter().map(|&k| &pieces[k]).collect::<Vec<_>>()).ok()?.lumps().ok()?;
            if lumps.len() != 1 || !beads.iter().all(|&k| keeps(&lumps, &pieces[k])) {
                return None;
            }
            let body = lumps.pop()?;
            let left = flats(&body);
            // (looking the same way: the end itself, not the one across from it)
            let still = |(bead, k): (usize, usize)| {
                let end = &ends[bead][k];
                let turned = Flat { face: end.face, out: -end.out, points: end.points.clone() };
                left.iter().find(|flat| same(&turned, flat, tol)).map(|flat| flat.face)
            };
            let open = mine.map(still).collect::<Option<_>>()?;
            (body, open)
        };
        if open.is_empty() { Some(body) } else { solidcraft_kernel::remove_faces(&body, &open).ok() }
    });
    let opened: Vec<Body> = opened.into_iter().map(Option::flatten).collect::<Option<_>>()?;
    let place = |bead: usize| groups.iter().position(|(of, _)| *of == group[bead]);
    let links: Vec<[usize; 2]> = shared.iter().map(|s| Some([place(s.beads[0])?, place(s.beads[1])?])).collect::<Option<_>>()?;
    let mut whole: BTreeMap<usize, Vec<&Body>> = BTreeMap::new();
    for (skin, of) in opened.iter().zip(linked(opened.len(), links.into_iter())) {
        whole.entry(of).or_default().push(skin);
    }
    let sewn = whole.into_values().map(|skins| {
        if let [alone] = skins[..] {
            return Some(alone.clone());
        }
        let bead = solidcraft_kernel::stitch(&skins, 0.0).ok()?;
        (bead.open_edge_count().ok()? == 0 && bead.lumps().ok()?.len() == 1).then_some(bead)
    });
    sewn.collect()
}
