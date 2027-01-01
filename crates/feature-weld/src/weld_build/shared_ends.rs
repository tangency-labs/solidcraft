//! Beads that go on into one another by a whole end each: round a tube's foot, where the root runs on smoothly from one
//! edge to the next, the two beads end on one and the same flat section. Those ends are taken off and the rest is sewn,
//! as [`super::foot`] closes its pieces; the kernel's union, slow where many strips run on smoothly into as many others
//! (25.6 s for the six beads round a 38 mm tube), is left for beads that really cross or meet by a part of an end.

use std::collections::BTreeMap;

use cad_geom::about_line::lean;
use solidcraft_geom::{PlaneGeom as _, Vec3Geom as _};
use solidcraft_kernel::api::{Plane, Vec3};
use solidcraft_kernel::{Body, FaceSurface, face_surface, map_on_threads, profiles};

use super::curved::keeps;
use super::{TOUCH, arr, boxes_beyond, to_segment};

/// A flat face of a bead: the way out of it, the ends and the middle of each of its edges, and its straight edges.
struct Flat {
    face: usize,
    out: Vec3,
    points: Vec<Vec3>,
    straight: Vec<[Vec3; 2]>,
}

fn flats(body: &Body, tol: f64) -> Vec<Flat> {
    let off = |p: Vec3, line: &[Vec3; 2]| to_segment(arr(p), line.map(arr));
    let top = body.topology();
    let read = |face: usize| -> Option<Flat> {
        let Some(FaceSurface::Plane { normal, .. }) = face_surface(body, face) else { return None };
        let (mut points, mut straight) = (Vec::new(), Vec::new());
        for (e, _) in top.face_edge_loops(face)?.into_iter().flatten() {
            let curve = body.edge_curve(e as usize)?;
            let [a, b] = curve.interval();
            let [from, quarter, middle, last, to] = [0.0, 0.25, 0.5, 0.75, 1.0].map(|t| curve.point(a + (b - a) * t));
            let line = [from?, to?];
            points.extend([line[0], middle?, line[1]]);
            if [quarter?, middle?, last?].iter().all(|p| off(*p, &line) <= tol) {
                straight.push(line);
            }
        }
        Some(Flat { face, out: normal.vec(), points, straight })
    };
    (0..body.face_count()).filter_map(read).collect()
}

/// Whether two flat faces are one and the same, seen from both its sides. (The sewing proves it: it closes only then.) A corner of
/// one may lie on a straight edge of the other: a bead that stands proud on a rounded edge is laid in several strips from toe to
/// toe, the one beside it on the flat in one, and the end they share has as many corners as strips on the one side only.
fn same(a: &Flat, b: &Flat, tol: f64) -> bool {
    let on = |p: &Vec3, other: &Flat| {
        other.points.iter().any(|q| (*p - *q).len() <= tol) || other.straight.iter().any(|line| to_segment(arr(*p), line.map(arr)) <= tol)
    };
    lean(a.out, b.out) < 0.0 && a.points.iter().all(|p| on(p, b)) && b.points.iter().all(|q| on(q, a))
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
/// nothing else in common where each lies on its own side of it, any two others where such an end lies between them and
/// one of them is clear of it; those not told so are united by the kernel first. `None` where no bead shares an end with
/// one it is told apart from, and where what is sewn does not close: the pieces are then united as they are.
pub(super) fn joined(pieces: &[Body]) -> Option<Vec<Body>> {
    let tol = profiles::zone_tolerance().ok()?;
    let ends: Vec<Vec<Flat>> = pieces.iter().map(|piece| flats(piece, tol)).collect();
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
    let apart = |&[i, j]: &[usize; 2]| {
        let mut own = shared.iter().filter(|s| s.beads == [i, j]).peekable();
        if own.peek().is_some() {
            return own.any(|s| (bare(i, &s.planes[0]) || bare(j, &s.planes[0])) && behind(i, &s.planes[0], tol) && behind(j, &s.planes[1], tol));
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
            let left = flats(&body, tol);
            // (looking the same way: the end itself, not the one across from it)
            let still = |(bead, k): (usize, usize)| {
                let end = &ends[bead][k];
                let turned = Flat { face: end.face, out: -end.out, points: end.points.clone(), straight: end.straight.clone() };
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
