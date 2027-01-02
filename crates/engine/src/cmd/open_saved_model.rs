//! Opening a design whose saved model another build computed (another version, or the same
//! version on another operating system): the open evaluates the design again, and here the
//! rebuild is compared with the model the file kept, body by body. A body that came out
//! differently is kept as it was saved, the model the user saw when saving: a Remove feature takes
//! the rebuilt body away and a base feature brings the saved B-rep back, as Remove History does,
//! in one undo step, so Undo shows the rebuilt body. The open says which body differed and how.
//! A body a link's Import feature made is shown as rebuilt instead: it is the linked file's, and a
//! saved copy in front of it would stop its component following the file through Update Links.
//! A body the saved model has without a step that failed then and builds now is shown as rebuilt
//! too ([`NowBuilt`], #37848), with the saved body one Undo away.
//! A step that failed when saved can now build, or one that built can make more bodies. Where
//! its work shows on a linked body, everything it changed is shown as rebuilt with it. Otherwise
//! a Combine could leave its tool beside its cut, or a new split piece could disappear.
//! A design whose rebuild matches is left exactly as it opened.
//! A model saved by a build that keeps something of the design in the file without reading it (a
//! Thicken's varying thickness, a Rib's draft) is no result of the design's steps: no body of it is
//! kept, and each body that came out differently or that it does not have is said, shown as rebuilt.
//! A body an older version kept as saved, because it could not read the feature that makes it, is
//! there twice once that feature builds again: one of the two is left out
//! ([`super::kept_body::settle_built_again`]), as part of the open, so Undo never brings it back.
//! A body the rebuild has and the saved model has not is left out by a Remove feature where the step
//! that makes it built when the design was saved too, and said: the design opens as saved. One of a
//! step refused then, of an import or of a link is shown, and said. One that a body kept as it was
//! saved already contains goes with the rebuilt one. A piece a later step splits off a kept body is
//! shown, and said, where no kept body has any of its material, as it is beside a body that came out
//! the same; where one has part of it, it is left out with that body, and said ([`Held`], #44181).
//! A sketch whose curves the rebuild put somewhere else, or no longer solves, is shown as rebuilt, and said
//! ([`sketches_differing`]): there is no saved copy of a sketch to keep, and a body made from it is kept as above.
//! A step that built when the design was saved and fails now is named. The bodies it works on that
//! the saved model no longer has, such as the tool of a Combine, were used up by it: a Remove
//! feature takes them away again (in the same undo step), when every body that shows the step's
//! own work is as it was saved.
//!
//! The comparison is on the exact geometry, within the bodies' own tolerances: topology counts and
//! every vertex's place first, then every edge and face. A vertex that only splits one curve in two
//! (two edges end there, both between the same two faces) is no difference in shape: one kernel may
//! cut a curve short a little way off a face it touches, where another ends it on that face, so the
//! counts are compared without such vertices and the geometry decides. A vertex may also have slid a
//! little along the faces that meet at it. One held the same way in the
//! same place is the same. Any other must be one of the other body's held the same way nearby, or
//! lie on one nearby: its points (along the edge, spread over the face) on that member by the
//! kernel's exact queries (on its surface and inside its loops). A point no nearby member holds is
//! put to the exact closest-point solve against all of them. An edge between two pieces of one smooth
//! surface may have slid a little along it. Both ways round, so a face or edge
//! held another way (a plane by another of its points) still matches while a moved hole, a mirrored
//! feature or a body turned in place does not. Members are found near a point through a grid of
//! their sample points, so the comparison stays near linear in the number of faces. Then a spline face
//! along a flat one is looked at in every piece of it: a narrow bump can lie between those points. So is one that
//! lies in a flat face's plane, by its area: it can be folded over itself there. So is a spline edge: it can part
//! from the other body's between those points. Last,
//! the faces that are not the same surface in the same place, nor the very same face in another place in
//! the order, must have the same area together, and a solid
//! the same volume: a face folded over itself inside its own outline covers the same points. The volume is
//! compared too where a face points the other way: a cavity turned inside out lies where it did. Rounding that
//! differs between builds and operating systems stays far inside the tolerances. A body can state a tolerance
//! far looser than its edges need, though, and a face could then change by all of it unseen (#38810): where the
//! edges are found to lie together and on their faces, the faces are compared once more, to [`SNUG`]. Where
//! they are not, and a face is another surface, the volumes are compared.
//!
//! Where the face, edge or vertex counts differ, a solid may still be the same shape with its
//! surface divided into other faces ([`divided_otherwise`]); it is then shown as rebuilt, unless
//! a feature fails in the rebuild, a face's appearance would be lost with it, or a face that a joint,
//! a joint origin, a colour, the print face or a configured face names is not the same there.

use cad_geom::det::DetMath;
use cad_geom::facing::normals_agree;
use cad_geom::narrow_bump::{Along, FlatSide};
use solidcraft_doc::config::Column;
use solidcraft_doc::display_quality::DisplayQuality;
use solidcraft_doc::naming::{edge_names, face_names, strip_edge_piece, strip_piece};
use solidcraft_doc::{BodyName, Document, FeatureKind, ModelBody, ModelState, SavedModel};
use solidcraft_geom::{Vec2Geom as _, Vec3Geom as _};

use super::remove_history::{Frozen, FrozenPayload, freeze_as_saved, moved};
use crate::{Session, Snapshot};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Condvar, Mutex};

/// The undo step's label: Undo gives the rebuilt bodies back.
const LABEL: &str = "Keep Saved Model";
/// The undo step's label where a failed step builds now: Undo gives the saved bodies back.
const NOW_BUILT_LABEL: &str = "Use Rebuilt Body";
/// The least distance two vertices may be apart and still be one (mm), whatever their tolerances.
const BASE_TOL: f64 = 1e-6;
/// How far (mm) the edge between two pieces of one smooth surface may have slid along them and still
/// be the same edge ([`slid`]).
const SLIDE: f64 = 1e-3;
/// How far (mm) a corner may have slid along the faces that meet at it and still be the same corner
/// ([`on_faces_at`]): where faces cross almost flat, two builds place the end of the crossing this
/// far apart, each within the tolerance of all of them. The last stretch of a spline edge into such a
/// corner parts as far ([`parted_edge`]).
const CORNER_SLIDE: f64 = 2e-3;
/// The angle in degrees between the normals of two faces that meet as pieces of one smooth surface,
/// at most.
const SMOOTH: f64 = 1.0;

/// How far apart (mm) the faces of two bodies may lie whose edges lie together, however loose the
/// tolerances the bodies state: what Compare Bodies takes as agreeing unless told otherwise.
const SNUG: f64 = 0.01;
/// How near each other, and to their faces, edges lie together for that (mm): well under [`SNUG`],
/// so what the edges are off by is never taken for a changed face.
const EDGES_MEET: f64 = SNUG / 10.0;

/// What a body whose flat side came back curved between the points looked at is said to differ by.
const FOLLOWS_ITS_CURVE: &str = "a flat side now follows the curve it was drawn with";
/// How the difference starts that [`changed_size`] finds in the area, the one in the volume and the
/// one in the centre of mass.
const CHANGED_AREA: &str = "its changed faces have an area of ";
const CHANGED_PLACE: &str = "one of its faces has other edges, a face of ";
const CHANGED_VOLUME: &str = "volume ";
const CHANGED_CENTRE: &str = "its centre of mass is at ";
/// How the difference starts of a body whose saved shape cannot be measured, where the rebuilt one
/// has a volume ([`changed_size`]). The saved one is not kept ([`keep_bodies`]).
const GAINED_VOLUME: &str = "it had no volume that could be measured, ";
/// How the difference starts of a body the rebuild makes in several pieces ([`in_pieces`]).
const IN_PIECES: &str = "1 body saved, ";
/// How many rim points of a face its inside points are spread towards.
const MAX_SPREAD: usize = 4;
/// How many nearby members a point is put to the exact solve against, one at a time, before all.
const NEAREST: usize = 4;
/// How many rings of grid cells around a point are searched for nearby members.
const MAX_RINGS: i64 = 2;

/// How the rebuilt body `rebuilt` differs from `saved`, in plain words; `None` when it is the
/// same shape within tolerance.
pub(crate) fn difference(saved: &ModelBody, rebuilt: Option<&ModelBody>) -> Option<String> {
    let Some(rebuilt) = rebuilt else { return Some("it is no longer built".into()) };
    let (a, b) = (&saved.body, &rebuilt.body);
    if a.is_mesh() || b.is_mesh() {
        return mesh_difference(saved, rebuilt);
    }
    let counts = |x: &solidcraft_kernel::Body| (x.face_count(), x.edge_count(), x.vertex_count(), x.shell_count());
    let (ca, cb) = (counts(a), counts(b));
    let split = if ca == cb { (Vec::new(), Vec::new()) } else { (split_vertices(a), split_vertices(b)) };
    // Each vertex that only splits a curve adds one edge and one vertex, and nothing else.
    let net = |c: (usize, usize, usize, usize), s: usize| (c.0, c.1.saturating_sub(s), c.2.saturating_sub(s), c.3);
    if net(ca, split.0.len()) != net(cb, split.1.len()) {
        let mut parts = Vec::new();
        for (what, x, y) in [("faces", ca.0, cb.0), ("edges", ca.1, cb.1), ("vertices", ca.2, cb.2), ("shells", ca.3, cb.3)] {
            if x != y {
                parts.push(format!("{x} {what} saved, {y} rebuilt"));
            }
        }
        if saved.is_closed() && rebuilt.is_closed() && ca.3 == cb.3 && divided_otherwise(a, b).is_ok() {
            return None;
        }
        return Some(with_volume(parts.join(", "), saved, rebuilt));
    }
    let mut slides = false;
    if let Some(moved) = moved_vertex(a, b, [&split.0, &split.1], &mut slides) {
        return Some(with_volume(moved, saved, rebuilt));
    }
    // Then every edge and face: one held the same way in the same place is the same; any other
    // must lie on the other body's edges or faces, both ways round, within tolerance.
    let tol = body_tolerance(a).max(body_tolerance(b));
    let said = |what: String| with_volume(what, saved, rebuilt);
    if let Some(what) = moved_edge(a, b, tol, &mut slides) {
        return Some(said(what));
    }
    let changed = changed_face(a, b, tol).or_else(|| parted_edge(a, b, tol, &mut slides)).map(said).or_else(|| changed_size(a, b, tol));
    // A loose tolerance can hide a changed face. It is stated for the edges and corners, so where
    // those lie together it is no reason for the faces between them to differ. Where they don't, and
    // for what a face differs by within [`SNUG`], the volume tells.
    let hidden = || {
        let told = || changed_volume(a, b).ok().flatten();
        if edges_meet(a, b) {
            return changed_face(a, b, SNUG).map(said).or_else(|| changed_size(a, b, SNUG)).or_else(told);
        }
        let replaced = other_surfaces(a, b, SNUG, SNUG).iter().any(|faces| !faces.is_empty());
        if replaced { told() } else { None }
    };
    let moved = || changed_volume(a, b).unwrap_or_else(|_| Some("an edge between its faces moved".into()));
    changed.or_else(|| if tol > SNUG { hidden() } else { None }).or_else(|| if slides { moved() } else { None })
}

/// The volume that differs between bodies `a` and `b`, one of whose edges only [`slid`] or whose
/// tolerances hide where they part, said in plain words: by more than [`BASE_TOL`] over the whole
/// boundary, with a thousandth of a millionth for the rounding. An error where a body cannot be
/// measured.
fn changed_volume(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body) -> solidcraft_kernel::Result<Option<String>> {
    let (ma, mb) = (solidcraft_kernel::measure_mass(a)?, solidcraft_kernel::measure_mass(b)?);
    let volume_tol = BASE_TOL * ma.area.max(mb.area) + 1e-9 * ma.volume.abs().max(mb.volume.abs());
    let differs = (ma.volume - mb.volume).abs() > volume_tol;
    Ok(differs.then(|| format!("{CHANGED_VOLUME}{:.3} mm³ saved, {:.3} mm³ rebuilt", ma.volume, mb.volume)))
}

/// Whether solids `a` and `b` are one shape whose surface is only divided into other faces.
///
/// The volume, area and centre must agree first, which costs little and ends most comparisons.
/// Then every face of the body with more faces must lie on one face of the other (the points of
/// its edges and points inside it, on that face's surface and inside its loops), and the faces
/// lying on each face must have its whole area together, and the edges between the faces on two
/// faces the length of the edges between those two ([`edge_lengths`]). So the one boundary lies in the other
/// and leaves none of it over, and they bound the same volume. A face no point inside can be
/// found for, or that no face of the other holds, leaves the bodies different. The error says
/// what told them apart.
///
/// An exact query of a face reads its whole outline, so asking one for every point of a face with
/// many edges takes time as the square of them. A point at a point of an edge of the other body
/// is on the faces beside that edge already (found nearby, as [`Target`] finds them), and is not
/// asked about them: what is left are the points inside the faces and on the edges the division
/// made or cut.
pub(crate) fn divided_otherwise(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body) -> std::result::Result<(), String> {
    let (Ok(ma), Ok(mb)) = (solidcraft_kernel::measure_mass(a), solidcraft_kernel::measure_mass(b)) else {
        return Err("a body can't be measured".to_owned());
    };
    let close = |x: f64, y: f64| (x - y).abs() <= 1e-6 * x.abs().max(y.abs()).max(1.0);
    // A saved body's vertex tolerance can be hundredths of a millimetre, and a body moved that far
    // is not the same one: no more than a micrometre is allowed for it here.
    let tol = body_tolerance(a).max(body_tolerance(b)).min(1e-3);
    let size = ma.bbox.min.dist(ma.bbox.max).max(1.0);
    if !(close(ma.volume, mb.volume) && close(ma.area, mb.area) && ma.centroid.dist(mb.centroid) <= tol + 1e-6 * size) {
        return Err(format!(
            "volume {} and {}, area {} and {}, centre {:?} and {:?}",
            ma.volume, mb.volume, ma.area, mb.area, ma.centroid, mb.centroid
        ));
    }
    let (fine, coarse) = if b.face_count() > a.face_count() { (b, a) } else { (a, b) };
    let edges = face_edges(fine);
    let fine_query = solidcraft_kernel::query::Query::of(fine);
    let rims = Target::edges(coarse);
    let boxes = coarse.face_boxes().filter(|boxes| boxes.len() == coarse.face_count());
    let reach = tol + BASE_TOL;
    let near = |m: usize, p: [f64; 3]| {
        boxes.as_ref().and_then(|boxes| boxes.get(m)).is_none_or(|b| {
            let (lo, hi) = ([b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z]);
            (0..3).all(|k| !(p[k] < lo[k] - reach || p[k] > hi[k] + reach))
        })
    };
    let holds = |m: usize, p: &[f64; 3]| {
        near(m, *p) && {
            #[cfg(test)]
            PROBES.with(|n| n.set(n.get() + 1));
            rims.query.face_contains(m, solidcraft_kernel::api::record::Vec3::new(p[0], p[1], p[2]), reach)
        }
    };
    // The faces of `coarse` beside its edges that have a point at `p`.
    let beside = |p: &[f64; 3]| -> Vec<usize> {
        let at_p = |e: &usize| rims.samples.get(*e).is_some_and(|theirs| theirs.iter().any(|q| dist(*p, *q) <= reach));
        rims.near(*p).into_iter().filter(at_p).flat_map(|e| rims.query.edge_faces(e)).collect()
    };
    let mut covered = vec![0.0_f64; coarse.face_count()];
    let mut lies_on = Vec::with_capacity(fine.face_count());
    for i in 0..fine.face_count() {
        // The inside points first: they are on one face only, where a rim point is on two.
        // Asked of one query kept for the body: `point_lies_on_face` copies the whole body each time.
        let on_it = |p: &[f64; 3]| fine_query.face_contains(i, solidcraft_kernel::api::record::Vec3::new(p[0], p[1], p[2]), tol);
        let mut points: Vec<[f64; 3]> = on_surface(fine, i, &edges, true).into_iter().filter(on_it).collect();
        if points.is_empty() {
            // the points spread over a thin or bent face (an L, say) can all miss it
            let Ok(p) = fine.point_inside_face(i) else {
                return Err(format!("no point found inside face {i}"));
            };
            points.push([p.x, p.y, p.z]);
        }
        let inside = points.len();
        points.extend(edges.get(i).into_iter().flatten().flat_map(|e| edge_points(fine, *e)));
        let known: Vec<Vec<usize>> = points.iter().map(beside).collect();
        // A side of a notch thinner than the tolerance is within it of both faces at a corner: it
        // counts as the one it was cut along, which faces as it does (within 8 degrees, at a point
        // inside it). A normal the kernel does not give tells nothing.
        let faces_as = |m: usize| {
            points.first().is_none_or(|p| {
                let p = solidcraft_kernel::api::record::Vec3::new(p[0], p[1], p[2]);
                let normal = |q: &solidcraft_kernel::query::Query, f: usize| q.face_uv(f, p, reach).and_then(|uv| q.face_normal(f, uv));
                normal(&fine_query, i).zip(normal(&rims.query, m)).is_none_or(|(a, b)| normals_agree(a, b, 0.99))
            })
        };
        let holds_all = |m: &usize| points.iter().zip(&known).all(|(p, on)| on.contains(m) || holds(*m, p)) && faces_as(*m);
        let Some(on) = (0..coarse.face_count()).find(holds_all) else {
            return Err(format!("no one face holds face {i}: {} points, {inside} of them inside it", points.len()));
        };
        let (Ok(Some(area)), Some(sum)) = (fine.face_area(i), covered.get_mut(on)) else {
            return Err(format!("face {i} has no area"));
        };
        *sum += area;
        lies_on.push(on);
    }
    let (of_fine, of_coarse) = (edge_lengths(fine, &fine_query, |f| lies_on.get(f).copied()), edge_lengths(coarse, &rims.query, Some));
    let (Some(of_fine), Some(of_coarse)) = (of_fine, of_coarse) else { return Err("an edge can't be measured".to_owned()) };
    for pair in of_fine.keys().chain(of_coarse.keys()) {
        let [x, y] = [&of_fine, &of_coarse].map(|of| of.get(pair).copied().unwrap_or(0.0));
        if (x - y).abs() > 0.01 * x.max(y) + 10.0 * reach {
            return Err(format!("the edges between faces {pair:?} are {x} mm long and {y} mm"));
        }
    }
    let whole = |m: usize, sum: f64| matches!(coarse.face_area(m), Ok(Some(area)) if (area - sum).abs() <= 1e-5 * area.abs());
    match covered.iter().enumerate().find(|(m, sum)| !whole(*m, **sum)) {
        Some((m, sum)) => Err(format!("the faces on face {m} have an area of {sum}, the face {:?}", coarse.face_area(m).ok().flatten())),
        None => Ok(()),
    }
}

/// How long the edges of `body` between each two of its faces are together (mm), with `on` naming
/// the face each face counts as; an edge between faces that count as one only divides it and is left
/// out. A notch or a chamfer thinner than the tolerance lies on the faces it was cut from and leaves
/// their areas as they were, but it has two or three edges where they had one. `None` when an edge
/// cannot be measured.
fn edge_lengths(
    body: &solidcraft_kernel::Body,
    query: &solidcraft_kernel::query::Query,
    on: impl Fn(usize) -> Option<usize>,
) -> Option<BTreeMap<[usize; 2], f64>> {
    let topology = body.topology();
    let mut lengths = BTreeMap::new();
    for e in 0..body.edge_count() {
        let Some([f, g]) = topology.edge_face_pair(e) else { continue };
        let (f, g) = (on(usize::try_from(f).ok()?)?, on(usize::try_from(g).ok()?)?);
        if f != g {
            let points = query.edge_points(e, 1e-2)?;
            let length: f64 = points.iter().zip(points.iter().skip(1)).map(|((_, p), (_, q))| dist([p.x, p.y, p.z], [q.x, q.y, q.z])).sum();
            *lengths.entry([f.min(g), f.max(g)]).or_insert(0.0) += length;
        }
    }
    Some(lengths)
}

/// The faces of `a`, and those of `b`, that are not the other's surface within `tol` (a spline's
/// within `spline_tol`) in the same place in the order.
fn other_surfaces(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body, tol: f64, spline_tol: f64) -> [Vec<usize>; 2] {
    let stated = body_tolerance(a);
    let same = |i: usize| {
        let surface_tol = stated.min(if analytic(a, i) { tol } else { spline_tol });
        a.face_exact(i).zip(b.face_exact(i)).is_some_and(|(x, y)| solidcraft_kernel::same_exact_surface(&x, &y, surface_tol))
    };
    [a, b].map(|x| (0..x.face_count()).filter(|i| !same(*i)).collect())
}

/// The spline faces that `a` and `b` have in the same place in the order, but for `others`, whose
/// trims lie elsewhere on the surface in one than in the other: their box in its parameters has a
/// side that is off by more than a thousandth of its width. None where a kernel gives no record.
fn trimmed_otherwise(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body, others: &[usize]) -> Vec<usize> {
    let splines = || (0..a.face_count().min(b.face_count())).filter(|i| others.binary_search(i).is_err() && !analytic(a, *i));
    if splines().next().is_none() {
        return Vec::new();
    }
    let (Ok(record_a), Ok(record_b)) = (a.try_record(), b.try_record()) else { return Vec::new() };
    let apart = |i: &usize| {
        let Some((x, y)) = trim_box(record_a, *i).zip(trim_box(record_b, *i)) else { return false };
        x.iter().zip(&y).any(|(p, q)| {
            let most = 1e-3 * (p[1] - p[0]).max(q[1] - q[0]);
            (p[0] - q[0]).abs() > most || (p[1] - q[1]).abs() > most
        })
    };
    splines().filter(apart).collect()
}

/// The faces `of_a` of `a` and `of_b` of `b` without those splines that are in both, each paired with
/// one of the other's: the same surface with the same trims, to the last digit ([`same_face`]). A
/// file read in another order has them all in other places, and measuring a spline's area is by far
/// the slowest thing asked of it (#45661).
fn without_same_faces((a, of_a): (&solidcraft_kernel::Body, &[usize]), (b, of_b): (&solidcraft_kernel::Body, &[usize])) -> [Vec<usize>; 2] {
    use solidcraft_kernel::api::record::brep::{Face, Surface};
    // Where a spline's net starts and ends, to find those that may be the same.
    let ends = |face: &Face| -> Option<[u64; 6]> {
        let ([x, y, z], [u, v, w]) = match face.nurbs.as_deref().unwrap_or(&face.surface) {
            Surface::Spline { points, .. } => (*points.first()?.first()?, *points.last()?.last()?),
            Surface::RationalSpline { homogeneous, .. } => {
                let ([x, y, z, _], [u, v, w, _]) = (*homogeneous.first()?.first()?, *homogeneous.last()?.last()?);
                ([x, y, z], [u, v, w])
            }
            _ => return None,
        };
        Some([x, y, z, u, v, w].map(f64::to_bits))
    };
    let all = || [of_a.to_vec(), of_b.to_vec()];
    if of_a.iter().all(|i| analytic(a, *i)) {
        return all();
    }
    let (Ok(record_a), Ok(record_b)) = (a.try_record(), b.try_record()) else { return all() };
    let mut there: BTreeMap<[u64; 6], Vec<usize>> = BTreeMap::new();
    for &m in of_b {
        if let Some(at) = record_b.faces.get(m).and_then(ends) {
            there.entry(at).or_default().push(m);
        }
    }
    let mut paired = BTreeSet::new();
    let left_a = of_a.iter().copied().filter(|i| {
        let Some((face, alike)) = record_a.faces.get(*i).and_then(|face| Some((face, there.get_mut(&ends(face)?)?))) else { return true };
        let same = alike.iter().position(|m| record_b.faces.get(*m).is_some_and(|other| same_face(face, other)));
        same.is_none_or(|at| !paired.insert(alike.swap_remove(at)))
    });
    let left_a = left_a.collect();
    [left_a, of_b.iter().copied().filter(|m| !paired.contains(m)).collect()]
}

/// Whether two faces are the same to the last digit: one surface, and loops that run the same way
/// along the same curves in its parameters. Which edges those are is each body's own numbering, and
/// is not looked at. `false` for a face with a loop that is one vertex.
fn same_face(x: &solidcraft_kernel::api::record::brep::Face, y: &solidcraft_kernel::api::record::brep::Face) -> bool {
    use solidcraft_kernel::api::record::brep::Loop;
    let same_loop = |(p, q): (&Loop, &Loop)| match (p, q) {
        (Loop::Edges { edges: p }, Loop::Edges { edges: q }) => {
            p.len() == q.len() && p.iter().zip(q).all(|(p, q)| p.forward == q.forward && p.pcurve == q.pcurve)
        }
        _ => false,
    };
    x.surface == y.surface && x.nurbs == y.nurbs && x.loops.len() == y.loops.len() && x.loops.iter().zip(&y.loops).all(same_loop)
}

/// The box that the control points of face `face`'s trims fill in the parameters of its surface,
/// `[[u0, u1], [v0, v1]]`; `None` without a trim.
fn trim_box(record: &solidcraft_kernel::api::record::brep::Brep, face: usize) -> Option<[[f64; 2]; 2]> {
    use solidcraft_kernel::api::record::brep::{Curve2, Loop};
    let mut out = [[f64::INFINITY, f64::NEG_INFINITY]; 2];
    let mut add = |p: [f64; 2]| {
        for (side, x) in out.iter_mut().zip(p) {
            *side = [side[0].min(x), side[1].max(x)];
        }
    };
    for r#loop in &record.faces.get(face)?.loops {
        let Loop::Edges { edges } = r#loop else { continue };
        for used in edges {
            match &*used.pcurve {
                Curve2::Spline { points, .. } => points.iter().for_each(|p| add(*p)),
                Curve2::RationalSpline { homogeneous, .. } => homogeneous.iter().for_each(|[u, v, w]| add([u / w, v / w])),
            }
        }
    }
    out.iter().all(|[lo, hi]| lo <= hi).then_some(out)
}

/// Whether the edges of `a` and `b` lie within [`EDGES_MEET`] of each other, and those of the faces
/// that are not the same surface in both within it of those faces' surfaces, whatever tolerance
/// the bodies state: a STEP file's edge can lie as far off its face as it states, and where such a
/// face ends is then open to that much. A body where that is not so, or cannot be told, is left to
/// its stated tolerance and its volume. `false` too where those faces are all planes, cylinders,
/// cones, spheres and tori, which their edges hold in place.
fn edges_meet(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body) -> bool {
    let [of_a, of_b] = other_surfaces(a, b, SNUG, SNUG);
    if of_a.iter().all(|i| analytic(a, *i)) && of_b.iter().all(|i| analytic(b, *i)) {
        return false;
    }
    // (one that only slid along its two faces is within [`SLIDE`], no more than that)
    if moved_edge(a, b, EDGES_MEET, &mut false).is_some() {
        return false;
    }
    [(a, of_a), (b, of_b)].into_iter().all(|(body, faces)| {
        let (query, edges) = (solidcraft_kernel::query::Query::of(body), face_edges(body));
        faces.into_iter().all(|f| {
            let mut points = edges.get(f).into_iter().flatten().flat_map(|e| edge_points(body, *e));
            points.all(|p| query.face_contains(f, solidcraft_kernel::api::record::Vec3::new(p[0], p[1], p[2]), EDGES_MEET))
        })
    })
}

/// The area, volume or centre of mass that differs between bodies `a` and `b` whose corners, edges and faces lie in
/// the same places, said in plain words. Only the faces that are not the same surface in the same
/// place in the order (a spline to the last digit), nor the same face in another place
/// ([`without_same_faces`]), have their area measured, and none where all of
/// those are planes, cylinders, cones, spheres and tori, which cannot fold between the same edges.
/// The volume is measured then too only where a face points the other way ([`points_another_way`]).
/// A saved solid that cannot be measured, one that faces inward, differs from a rebuilt one with a
/// volume (#3058). Any other body that cannot be measured is not said to differ.
///
/// What may differ follows from the faces lying within `tol` of each other. Moving a face's rim by
/// `tol` changes its area by up to `tol` times the rim's length. Moving the face itself changes it
/// by `tol` times the turn of its surface: for a round along an edge that is at most a half turn, π
/// times its length, less than π times its rim. A face that turns more, and the rounding of the
/// integral, have the hundred-thousandth [`same_area`] allows. Moving the whole boundary by `tol`
/// changes the volume by up to `tol` times its area, with a millionth for the rounding, as in
/// [`with_volume`].
///
/// A crowned patch on three equal sides, turned by a third of a turn, has the same area and volume,
/// and where its crown is steep the points looked at on it all land on its rim, which did not move
/// (#37866). Its centre of mass is elsewhere. That centre moves by at most the moment of what may
/// differ over the whole: for a solid the volume that may differ, for a sheet the area, each times
/// the body's reach (no point of it is farther from its centre than its box's diagonal). A sheet's
/// centre also moves with its faces, by up to `tol`.
fn changed_size(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body, tol: f64) -> Option<String> {
    // A spline within the tolerance of the other and not the same to the last digit was read
    // another way: a ring whose ends were a hair apart was covered in part between the same edges.
    let [mut of_a, mut of_b] = other_surfaces(a, b, tol, 0.0);
    // One on the very same spline can cover more of it between the same edges: a scale made part of
    // a ball a spline whose trims lay a whole turn too far apart (#42759).
    let trimmed = trimmed_otherwise(a, b, &of_a);
    for faces in [&mut of_a, &mut of_b] {
        faces.extend(&trimmed);
        faces.sort_unstable();
    }
    // One that only has another place in the order has the same area: it is not measured.
    let [left_a, left_b] = without_same_faces((a, &of_a), (b, &of_b));
    // The area that may differ; `None` where no face can fold, and only a turned one is looked for.
    let area_tol = if left_a.iter().all(|i| analytic(a, *i)) && left_b.iter().all(|i| analytic(b, *i)) {
        if !points_another_way(a, b, &of_a, tol) {
            return None;
        }
        None
    } else {
        let area = |x: &solidcraft_kernel::Body, faces: &[usize]| faces.iter().map(|i| x.face_area(*i).ok().flatten()).sum::<Option<f64>>();
        let (area_a, area_b) = (area(a, &left_a)?, area(b, &left_b)?);
        // An edge's length by its points at a quarter, half and three quarters of it.
        let length = |e: &usize| edge_points(a, *e).windows(2).map(|w| if let [p, q] = w { 2.0 * dist(*p, *q) } else { 0.0 }).sum::<f64>();
        let edges = face_edges(a);
        let around: f64 = left_a.iter().filter_map(|i| edges.get(*i)).flatten().map(length).sum();
        let area_tol = tol * (1.0 + std::f64::consts::PI) * around + 1e-5 * area_a.max(area_b);
        // Two faces can change by opposite amounts, and with the faces in another order, one of two on
        // the same surface can stand in the other's place and is not among these. Each is then
        // held to the one in its own place, with room for an edge that slid where the sums agree.
        let apart = (area_a - area_b).abs() > area_tol;
        let within = if apart { tol } else { tol.max(SLIDE) };
        let in_order = !apart && of_a == of_b && of_a.iter().all(|i| area_apart((a, *i, edges.get(*i)), (b, *i), within).is_none());
        if !in_order {
            match areas_in_place(a, b, within) {
                InPlace::Same => {}
                _ if apart => return Some(format!("{CHANGED_AREA}{area_a:.3} mm² saved, {area_b:.3} mm² rebuilt")),
                InPlace::Apart(x, y) => return Some(format!("{CHANGED_AREA}{x:.3} mm² saved, {y:.3} mm² rebuilt")),
                InPlace::Alone(x) => return Some(format!("{CHANGED_PLACE}{x:.3} mm²")),
                InPlace::Unmeasured => {}
            }
        }
        Some(area_tol)
    };
    #[cfg(test)]
    MEASURED.with(|n| n.set(n.get() + 1));
    let mb = solidcraft_kernel::measure_mass(b).ok()?;
    let ma = match solidcraft_kernel::measure_mass(a) {
        Ok(ma) => ma,
        // (stopped work says nothing of the body)
        Err(solidcraft_kernel::KernelError::Stopped(_)) => return None,
        Err(_) => return (mb.volume > 0.0).then(|| format!("{GAINED_VOLUME}{:.3} mm³ rebuilt", mb.volume)),
    };
    let volume_tol = tol * ma.area.max(mb.area) + 1e-6 * ma.volume.abs().max(mb.volume.abs()).max(1.0);
    if (ma.volume - mb.volume).abs() > volume_tol {
        return Some(format!("{CHANGED_VOLUME}{:.3} mm³ saved, {:.3} mm³ rebuilt", ma.volume, mb.volume));
    }
    let area_tol = area_tol?;
    let reach = ma.bbox.min.dist(ma.bbox.max).max(mb.bbox.min.dist(mb.bbox.max));
    let least = |x: f64, y: f64| x.abs().min(y.abs());
    // (a sheet has no volume, and its centre is its area's)
    let centre_tol = match least(ma.volume, mb.volume) {
        volume if volume > 0.0 => volume_tol / volume * reach,
        _ => tol + area_tol / least(ma.area, mb.area) * reach,
    };
    let at = |p: solidcraft_kernel::api::record::Vec3| format!("({:.3}, {:.3}, {:.3})", p.x, p.y, p.z);
    (ma.centroid.dist(mb.centroid) > centre_tol + BASE_TOL).then(|| format!("{CHANGED_CENTRE}{} saved, {} rebuilt", at(ma.centroid), at(mb.centroid)))
}

/// The areas of face `i` of `a`, with the edges `rim`, and of face `m` of `b`, where they differ by
/// more than rims `within` of each other can make them (see [`changed_size`]).
fn area_apart(
    (a, i, rim): (&solidcraft_kernel::Body, usize, Option<&Vec<usize>>),
    (b, m): (&solidcraft_kernel::Body, usize),
    within: f64,
) -> Option<(f64, f64)> {
    let (x, y) = (a.face_area(i).ok()??, b.face_area(m).ok()??);
    let length = |e: &usize| edge_points(a, *e).windows(2).map(|w| if let [p, q] = w { 2.0 * dist(*p, *q) } else { 0.0 }).sum::<f64>();
    let around: f64 = rim.into_iter().flatten().map(length).sum();
    ((x - y).abs() > within * (1.0 + std::f64::consts::PI) * around + 1e-5 * x.max(y)).then_some((x, y))
}

/// What [`areas_in_place`] finds.
enum InPlace {
    /// Each face has one of its area in its place.
    Same,
    /// These areas of two faces in one place differ.
    Apart(f64, f64),
    /// A face of this area, of either body, has none in its place in the other.
    Alone(f64),
    /// A face whose area cannot be measured.
    Unmeasured,
}

/// How the faces of `a` compare in area with those of `b` in their places. A face's place is its
/// rim: every point looked at on the edges of either lies on an edge of the other. Where several
/// faces have one rim, as the two parts of a ball do, one of its area is taken first, then the one in
/// the same place in the order, then one on the same surface, then the nearest in area; each is taken
/// once. A plane, cylinder, cone, sphere or torus with none in its place is passed over, as it cannot
/// fold.
fn areas_in_place(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body, within: f64) -> InPlace {
    let (edges_a, edges_b) = (face_edges(a), face_edges(b));
    let (on_a, on_b) = (Target::faces(a, &edges_a), Target::faces(b, &edges_b));
    let near = within.max(SLIDE) + BASE_TOL;
    let v = |p: [f64; 3]| solidcraft_kernel::api::record::Vec3::new(p[0], p[1], p[2]);
    let lies_on = |from: &Target, i: usize, on: &Target, rim: &[usize]| {
        // (the last sample is their centre)
        let points = from.samples.get(i).and_then(|marks| marks.split_last()).map_or(&[][..], |(_, points)| points);
        points.iter().all(|p| rim.iter().any(|e| on.query.edge_distance(*e, v(*p), near).is_some_and(|d| d <= near)))
    };
    let mut taken = BTreeSet::new();
    let mut found = InPlace::Same;
    for (i, rim) in edges_a.iter().enumerate() {
        let mut beside: BTreeSet<usize> = [i].into();
        match on_a.samples.get(i).and_then(|marks| marks.last()) {
            Some(centre) => beside.extend(on_b.near(*centre)),
            None => beside.extend((0..b.face_count()).filter(|m| edges_b.get(*m).is_some_and(Vec::is_empty))),
        }
        let Some(area) = a.face_area(i).ok().flatten() else { return InPlace::Unmeasured };
        let one = beside
            .into_iter()
            .filter(|m| !taken.contains(m))
            .filter(|m| {
                edges_b
                    .get(*m)
                    .is_some_and(|other| rim.is_empty() == other.is_empty() && lies_on(&on_a, i, &on_b, other) && lies_on(&on_b, *m, &on_a, rim))
            })
            .min_by(|m, n| {
                let rank = |m: usize| {
                    let same = a.face_exact(i).zip(b.face_exact(m)).is_some_and(|(x, y)| solidcraft_kernel::same_exact_surface(&x, &y, within));
                    let off = b.face_area(m).ok().flatten().map_or(f64::INFINITY, |other| (other - area).abs());
                    (area_apart((a, i, Some(rim)), (b, m), within).is_some(), m != i, !same, off)
                };
                let (x, y) = (rank(*m), rank(*n));
                (x.0, x.1, x.2).cmp(&(y.0, y.1, y.2)).then(x.3.total_cmp(&y.3))
            });
        let Some(m) = one else {
            if analytic(a, i) {
                continue;
            }
            return InPlace::Alone(area);
        };
        taken.insert(m);
        if matches!(found, InPlace::Same)
            && let Some((x, y)) = area_apart((a, i, Some(rim)), (b, m), within)
        {
            found = InPlace::Apart(x, y);
        }
    }
    match (0..b.face_count()).find(|m| !taken.contains(m) && !analytic(b, *m)) {
        Some(m) => b.face_area(m).ok().flatten().map_or(InPlace::Unmeasured, InPlace::Alone),
        None => found,
    }
}

/// For each face of `body`, whether the first shell that holds it uses it forward; `None` for a face
/// in no shell.
fn forward_uses(body: &solidcraft_kernel::Body) -> Vec<Option<bool>> {
    let mut out = vec![None; body.face_count()];
    for shell in body.topology().shells() {
        let solidcraft_kernel::api::topology::TopoShell::Faces { faces, .. } = shell else { continue };
        for (face, forward) in faces {
            if let Some(slot) = usize::try_from(face).ok().and_then(|f| out.get_mut(f)) {
                slot.get_or_insert(forward);
            }
        }
    }
    out
}

/// Whether a face of `a` may point the other way than the face of `b` it lies on. `others` are the
/// faces that are not the same surface in the same place in the order ([`other_surfaces`]). Any
/// other face is held to the one in its place. One of `others` does where, at a point inside it, no
/// nearby face of `b` that holds the point has a normal on the same side. One with no such point, or
/// on no nearby face, may too: measuring the volume then settles it.
fn points_another_way(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body, others: &[usize], tol: f64) -> bool {
    let (forward_a, forward_b) = (forward_uses(a), forward_uses(b));
    let turned = (0..a.face_count()).filter(|i| others.binary_search(i).is_err()).any(|i| {
        let same_form = a.face_exact(i).zip(b.face_exact(i)).is_some_and(|(x, y)| x.form == y.form);
        // A shell's use of a face is about its form, which may run against its surface.
        if same_form { forward_a.get(i) != forward_b.get(i) } else { a.face_sense(i).zip(b.face_sense(i)).is_some_and(|(p, q)| p != q) }
    });
    if turned || others.is_empty() {
        return turned;
    }
    let (edges_a, edges_b) = (face_edges(a), face_edges(b));
    let (query, on_b) = (solidcraft_kernel::query::Query::of(a), Target::faces(b, &edges_b));
    let v = |p: [f64; 3]| solidcraft_kernel::api::record::Vec3::new(p[0], p[1], p[2]);
    // By the queries made ready once: `Body::face_normal_at` reads the whole body for each point.
    let normal = |q: &solidcraft_kernel::query::Query, face: usize, p: [f64; 3]| q.face_normal(face, q.face_uv(face, v(p), tol + BASE_TOL)?);
    // Whether face `i` points the same way as a face of `b` at `p`; `None` where that can't be read.
    let same_way = |i: usize, near: &[usize], p: [f64; 3]| {
        let n = normal(&query, i, p)?;
        let there = near.iter().filter(|m| on_b.query.face_contains(**m, v(p), tol + BASE_TOL)).filter_map(|m| normal(&on_b.query, *m, p));
        // (the nearest first, and no further than the first that does)
        let mut same = there.map(|m| solidcraft_kernel::directions_aligned(n.into(), m.into(), 0.0, false));
        same.next().map(|first| first || same.any(|other| other))
    };
    others.iter().any(|&i| {
        let marks: Vec<[f64; 3]> = edges_a.get(i).into_iter().flatten().flat_map(|e| edge_points(a, *e)).collect();
        let near = centre_of(&marks).map(|c| on_b.near(c)).unwrap_or_default();
        // One at a time: the first point inside the face mostly settles it.
        let points = surface_guesses(a, i, &edges_a, false).into_iter().flat_map(|guess| put_on_surface(a, i, &[guess]));
        let mut inside = points.filter(|p| query.face_contains(i, v(*p), tol));
        inside.find_map(|p| same_way(i, &near, p)) != Some(true)
    })
}

/// The vertices of `body` that only split one curve in two: two edges end there, each once, and
/// both lie between the same two faces. Where one kernel ends a curve on a face it touches at a
/// point (a slot's side tangent to a bore where the bore leaves another face), another may cut it
/// a few hundredths of a micrometre short and join the rest on as a second edge; the shape is the
/// same either way.
fn split_vertices(body: &solidcraft_kernel::Body) -> Vec<usize> {
    let topology = body.topology();
    let mut ends: Vec<Vec<usize>> = vec![Vec::new(); body.vertex_count()];
    for e in 0..body.edge_count() {
        let Some(vertices) = topology.edge_vertices(e) else { continue };
        for v in vertices {
            if let Some(list) = usize::try_from(v).ok().and_then(|v| ends.get_mut(v)) {
                list.push(e);
            }
        }
    }
    let faces = |e: usize| topology.edge_face_pair(e).map(|[f, g]| [f.min(g), f.max(g)]);
    ends.iter()
        .enumerate()
        .filter_map(|(v, edges)| match edges.as_slice() {
            [e, f] if e != f && faces(*e).is_some() && faces(*e) == faces(*f) => Some(v),
            _ => None,
        })
        .collect()
}

/// Points of edge `edge` of `body`, exactly: at a quarter, half and three quarters of it.
fn edge_points(body: &solidcraft_kernel::Body, edge: usize) -> Vec<[f64; 3]> {
    let Some(curve) = body.edge_curve(edge) else { return Vec::new() };
    let [t0, t1] = curve.interval();
    [0.25, 0.5, 0.75].into_iter().filter_map(|f| curve.point(t0 + f * (t1 - t0))).filter(|p| p.is_finite()).map(|p| [p.x, p.y, p.z]).collect()
}

/// What a point is measured against: the faces (as trimmed) or the edges (over their intervals)
/// of one body, with each member's sample points in a grid. A point is put to the exact solve
/// against the members with samples nearest it first, one at a time, and against all of them
/// only when none of those holds it: a body that matches costs a few solves a point, however
/// many members it has, and the answer is always the exact solve's.
struct Target<'a> {
    body: &'a solidcraft_kernel::Body,
    /// The body made ready for exact queries, once.
    query: solidcraft_kernel::query::Query<'a>,
    faces: bool,
    members: usize,
    cell: f64,
    grid: std::collections::HashMap<[i64; 3], Vec<(usize, [f64; 3])>>,
    /// Each member's sample points (for a face, its edges' points and their centre, last).
    samples: Vec<Vec<[f64; 3]>>,
}

impl<'a> Target<'a> {
    fn faces(body: &'a solidcraft_kernel::Body, edges_of: &[Vec<usize>]) -> Target<'a> {
        let samples = (0..body.face_count())
            .map(|f| {
                let mut marks: Vec<[f64; 3]> = edges_of.get(f).into_iter().flatten().flat_map(|e| edge_points(body, *e)).collect();
                if let Some(centre) = centre_of(&marks) {
                    marks.push(centre);
                }
                (f, marks)
            })
            .collect();
        Target::with(body, true, body.face_count(), samples)
    }

    fn edges(body: &'a solidcraft_kernel::Body) -> Target<'a> {
        let samples = (0..body.edge_count()).map(|e| (e, edge_points(body, e))).collect();
        Target::with(body, false, body.edge_count(), samples)
    }

    fn with(body: &'a solidcraft_kernel::Body, faces: bool, members: usize, samples: Vec<(usize, Vec<[f64; 3]>)>) -> Target<'a> {
        let mut kept = vec![Vec::new(); members];
        for (m, ps) in &samples {
            if let Some(slot) = kept.get_mut(*m) {
                slot.clone_from(ps);
            }
        }
        let points: Vec<(usize, [f64; 3])> = samples.into_iter().flat_map(|(m, ps)| ps.into_iter().map(move |p| (m, p))).collect();
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for (_, p) in &points {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        // About one sample a cell over the samples' box.
        let extent = (0..3).map(|k| hi[k] - lo[k]).filter(|d| d.is_finite()).fold(0.0_f64, f64::max);
        let cell = (extent / (points.len().max(1) as f64).det_cbrt()).max(1e-3);
        let mut grid: std::collections::HashMap<[i64; 3], Vec<(usize, [f64; 3])>> = std::collections::HashMap::new();
        for (m, p) in points {
            grid.entry(key(p, cell)).or_default().push((m, p));
        }
        Target { body, query: solidcraft_kernel::query::Query::of(body), faces, members, cell, grid, samples: kept }
    }

    /// The members with samples nearest `p`, nearest first: those in the cells around it, a
    /// ring at a time, until [`NEAREST`] are found or [`MAX_RINGS`] rings are searched.
    fn near(&self, p: [f64; 3]) -> Vec<usize> {
        let c = key(p, self.cell);
        let mut found: Vec<(f64, usize)> = Vec::new();
        for ring in 0..=MAX_RINGS {
            for dx in -ring..=ring {
                for dy in -ring..=ring {
                    for dz in -ring..=ring {
                        if dx.abs().max(dy.abs()).max(dz.abs()) != ring {
                            continue;
                        }
                        for (m, q) in self.grid.get(&[c[0] + dx, c[1] + dy, c[2] + dz]).into_iter().flatten() {
                            found.push((dist(p, *q), *m));
                        }
                    }
                }
            }
            let mut members: Vec<usize> = found.iter().map(|(_, m)| *m).collect();
            members.sort_unstable();
            members.dedup();
            if members.len() >= NEAREST {
                break;
            }
        }
        found.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut out = Vec::new();
        for (_, m) in found {
            if !out.contains(&m) {
                out.push(m);
                if out.len() >= NEAREST {
                    break;
                }
            }
        }
        out
    }

    /// Whether `p` lies within `tol` of the body's faces or edges, by the kernel's exact
    /// closest-point solve. A solve that finds nothing or fails cannot tell, and is taken as lying
    /// on it: only a measured distance says a shape changed.
    fn holds(&self, p: [f64; 3], tol: f64) -> bool {
        #[cfg(test)]
        PROBES.with(|n| n.set(n.get() + 1));
        let solve = |members: &[usize]| -> Option<bool> {
            #[cfg(test)]
            SOLVES.with(|n| n.set(n.get() + 1));
            let found = if self.faces { self.body.closest_to_point(members, &[], p) } else { self.body.closest_to_point(&[], members, p) };
            match found {
                Ok(Some(c)) => Some(!(c.distance > tol + BASE_TOL)),
                _ => None,
            }
        };
        for m in self.near(p) {
            if solve(&[m]) != Some(false) {
                return true;
            }
        }
        let all: Vec<usize> = (0..self.members).collect();
        solve(&all) != Some(false)
    }
}

fn key(p: [f64; 3], cell: f64) -> [i64; 3] {
    let k = |x: f64| (x / cell).floor().clamp(-1e15, 1e15) as i64;
    [k(p[0]), k(p[1]), k(p[2])]
}

#[cfg(test)]
thread_local! {
    /// How many exact closest-point solves the comparison asked for (tests count them).
    pub(crate) static SOLVES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many points the comparison put to them, and how often it asked whether a face holds
    /// a point of a body divided into other faces.
    pub(crate) static PROBES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many pairs of bodies had their volumes measured with every corner, edge and face in place.
    static MEASURED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many points were put on the surface of a face ([`put_on_surface`]).
    static PUT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many points of a face's rim were measured against another face's ([`folded`]).
    static RIM_POINTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many features the last rebuild taken on this thread evaluated here (tests read it).
    static TAKING: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Whether edge `edge` of `from`, whose point `p` is off all the edges of the other body (`to`), only
/// slid along the smooth surface it divides. Where two pieces of a chamfer meet almost flat, their
/// tolerance leaves room for where they meet, and two builds can put the edge between them in places
/// a little apart on the same two faces. So: an edge of the other body within [`SLIDE`], between two
/// faces that meet there at no more than a degree ([`SMOOTH`]), with `p` still on the surfaces of
/// both within `tol`, and the two faces together as large as the two of `from`. A hole's edge moved
/// along the face it opens in is off the hole's wall, and meets it at an angle.
fn slid(from: &Target, edge: usize, to: &Target, p: [f64; 3], tol: f64) -> bool {
    let pair = |faces: Vec<usize>| if let [f, g] = faces[..] { (f != g).then_some([f, g]) } else { None };
    let area = |body: &solidcraft_kernel::Body, faces: [usize; 2]| faces.iter().map(|f| body.face_area(*f).ok().flatten()).sum::<Option<f64>>();
    let v = |p: [f64; 3]| solidcraft_kernel::api::record::Vec3::new(p[0], p[1], p[2]);
    let holds = |f: usize| {
        solidcraft_kernel::query::face_surface_points(to.body, f, &[p])
            .is_ok_and(|on| on.first().copied().flatten().is_some_and(|q| dist(p, q) <= tol + BASE_TOL))
    };
    let Some(mine) = pair(from.query.edge_faces(edge)) else { return false };
    to.near(p).into_iter().any(|m| {
        let Ok(Some(c)) = to.body.closest_to_point(&[], &[m], p) else { return false };
        let Some([f, g]) = pair(to.query.edge_faces(m)).filter(|_| c.distance <= SLIDE) else { return false };
        let normal = |f: usize| to.query.face_uv(f, v(c.to), tol + BASE_TOL).and_then(|uv| to.query.face_normal(f, uv));
        holds(f)
            && holds(g)
            && normal(f).zip(normal(g)).is_some_and(|(x, y)| solidcraft_kernel::angle_between_deg(x.into(), y.into()) <= SMOOTH)
            && area(from.body, mine).zip(area(to.body, [f, g])).is_some_and(|(x, y)| (x - y).abs() <= 1e-5 * x.max(y))
    })
}

/// An edge of either body held otherwise than the other's in its place, with a point off all the
/// other's edges, said in plain words: a straight edge that became an arc between the same
/// corners, a hole edge moved along its face.
///
/// An edge that only [`slid`] is not one of them; `slides` is set where there was one.
fn moved_edge(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body, tol: f64, slides: &mut bool) -> Option<String> {
    let same_place = |i: usize| {
        let (pa, pb) = (edge_points(a, i), edge_points(b, i));
        !pa.is_empty() && pa.len() == pb.len() && pa.iter().zip(&pb).all(|(p, q)| dist(*p, *q) <= tol + BASE_TOL)
    };
    let mut targets: Option<(Target, Target)> = None;
    // Every edge of either body: where a vertex splits a curve in one of them only, they have not
    // the same number.
    for i in 0..a.edge_count().max(b.edge_count()) {
        if same_place(i) {
            continue;
        }
        let (on_a, on_b) = targets.get_or_insert_with(|| (Target::edges(a), Target::edges(b)));
        for (from, to) in [(&*on_a, &*on_b), (&*on_b, &*on_a)] {
            let points = edge_points(from.body, i);
            // The same edge in another place in the order: a nearby edge with the same points.
            let elsewhere = points.get(1).is_some_and(|mid| {
                to.near(*mid).into_iter().any(|m| {
                    to.samples.get(m).is_some_and(|theirs| {
                        theirs.len() == points.len() && points.iter().all(|p| theirs.iter().any(|q| dist(*p, *q) <= tol + BASE_TOL))
                    })
                })
            });
            if elsewhere {
                continue;
            }
            let moved = points.into_iter().find(|p| {
                let off = !to.holds(*p, tol);
                let slides_here = off && slid(from, i, to, *p, tol);
                *slides |= slides_here;
                off && !slides_here
            });
            if let Some(p) = moved {
                return Some(format!("its edge through ({:.3}, {:.3}, {:.3}) moved or changed shape", p[0], p[1], p[2]));
            }
        }
    }
    None
}

/// A spline edge of either body that parts from the other's between the points [`moved_edge`] looks
/// at: the edge of a Blend Surface beside a jog, 0.33 off with those three points on the straight
/// rest of it (#35201). It is looked at in every piece between its knots
/// ([`Along::places`]), and may be off by what the two edges' own tolerances allow. One off by more,
/// but no more than [`CORNER_SLIDE`], counts as slid (`slides`): the volume tells whether the body
/// changed.
fn parted_edge(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body, tol: f64, slides: &mut bool) -> Option<String> {
    let allowed = |body: &solidcraft_kernel::Body, e: usize| body.edge_tolerance(e).filter(|t| t.is_finite()).unwrap_or(0.0);
    let (on_a, on_b) = (std::cell::OnceCell::new(), std::cell::OnceCell::new());
    for ((from, on_from), (other, on_other)) in [((a, &on_a), (b, &on_b)), ((b, &on_b), (a, &on_a))] {
        for i in 0..from.edge_count() {
            let near = tol.max(allowed(from, i));
            let points = points_off(from, i, other, near.max(allowed(other, i)));
            let Some(first) = points.first() else { continue };
            let to = on_other.get_or_init(|| Target::edges(other));
            // The same curve in another place in the order.
            let mine = from.edge_exact(i);
            if to.near(edge_points(from, i).get(1).copied().unwrap_or(*first)).into_iter().any(|m| other.edge_exact(m) == mine) {
                continue;
            }
            let parted = points.into_iter().find(|p| {
                let near = to.near(*p).first().map_or(near, |m| near.max(allowed(other, *m)));
                let off = !to.holds(*p, near);
                let slides_here = off && (to.holds(*p, near.max(CORNER_SLIDE)) || slid(on_from.get_or_init(|| Target::edges(from)), i, to, *p, near));
                *slides |= slides_here;
                off && !slides_here
            });
            if let Some(p) = parted {
                return Some(format!("its edge through ({:.3}, {:.3}, {:.3}) moved or changed shape", p[0], p[1], p[2]));
            }
        }
    }
    None
}

/// The points of spline edge `edge` of `from`, in every piece between its knots, that lie more than
/// `tol` off the same edge of `other` as far along it. None for an edge of another kind.
fn points_off(from: &solidcraft_kernel::Body, edge: usize, other: &solidcraft_kernel::Body, tol: f64) -> Vec<[f64; 3]> {
    use solidcraft_kernel::api::record::brep::Curve;
    let Some((curve, exact)) = from.edge_curve(edge).zip(from.edge_exact(edge)) else { return Vec::new() };
    let (knots, poles) = match exact.parameters() {
        Curve::Spline { knots, points } => (knots, points.len()),
        Curve::RationalSpline { knots, homogeneous } => (knots, homogeneous.len()),
        _ => return Vec::new(),
    };
    if other.edge_exact(edge).as_ref() == Some(&exact) {
        return Vec::new();
    }
    let [t0, t1] = exact.interval;
    let theirs = other.edge_curve(edge);
    let beside = |t: f64| {
        let theirs = theirs.as_ref()?;
        let [s0, s1] = theirs.interval();
        theirs.point(s0 + (t - t0) / (t1 - t0) * (s1 - s0))
    };
    let along = Along { knots, domain: exact.interval, degree: knots.len().saturating_sub(poles + 1) };
    along
        .places()
        .filter_map(|t| curve.point(t).filter(|p| p.is_finite() && !beside(t).is_some_and(|q| p.dist(q) <= tol + BASE_TOL)))
        .map(|p| [p.x, p.y, p.z])
        .collect()
}

/// Points inside face `face` of `body`, exactly: up to 13 points spread between its centre and
/// its edges' points (a quarter, half and three quarters along each), put on its surface and
/// kept when they lie on the face itself; its edges' points when none does. `query` is `body` made
/// ready for exact queries.
fn face_points(
    body: &solidcraft_kernel::Body,
    query: &solidcraft_kernel::query::Query,
    face: usize,
    edges_of: &[Vec<usize>],
    tol: f64,
) -> Vec<[f64; 3]> {
    let inside = inside_points(body, query, face, edges_of, tol);
    if inside.is_empty() { edges_of.get(face).into_iter().flatten().flat_map(|e| edge_points(body, *e)).collect() } else { inside }
}

/// [`face_points`], none when none of the points spread over the face lies on it.
///
/// Asked of `query`: `Body::point_lies_on_face` copies the whole body for each point (#41830).
fn inside_points(
    body: &solidcraft_kernel::Body,
    query: &solidcraft_kernel::query::Query,
    face: usize,
    edges_of: &[Vec<usize>],
    tol: f64,
) -> Vec<[f64; 3]> {
    on_surface(body, face, edges_of, true).into_iter().filter(|p| query.face_contains(face, (*p).into(), tol)).collect()
}

/// Points spread over face `face`'s surface, exactly: its [`surface_guesses`], each put on the
/// face's surface (not checked against its trim).
fn on_surface(body: &solidcraft_kernel::Body, face: usize, edges_of: &[Vec<usize>], dense: bool) -> Vec<[f64; 3]> {
    put_on_surface(body, face, &surface_guesses(body, face, edges_of, dense))
}

/// The points of face `face`'s surface nearest `guesses`, in order, without those that have none.
fn put_on_surface(body: &solidcraft_kernel::Body, face: usize, guesses: &[[f64; 3]]) -> Vec<[f64; 3]> {
    #[cfg(test)]
    PUT.with(|n| n.set(n.get() + guesses.len()));
    let Ok(on) = solidcraft_kernel::query::face_surface_points(body, face, guesses) else { return Vec::new() };
    on.into_iter().flatten().collect()
}

/// Points spread between face `face`'s edges, near its surface: the centre of its edges' points and
/// points on the way from it to edge points spread around the face (`dense`: a third and two thirds of
/// the way, and points between edge points across it, up to 1 + 2 x 4 + 4; else half way, up to
/// 1 + 4). None for a face with no edge points.
fn surface_guesses(body: &solidcraft_kernel::Body, face: usize, edges_of: &[Vec<usize>], dense: bool) -> Vec<[f64; 3]> {
    let rim: Vec<[f64; 3]> = edges_of.get(face).into_iter().flatten().flat_map(|e| edge_points(body, *e)).collect();
    if rim.is_empty() {
        return Vec::new();
    }
    let n = rim.len();
    let k = n as f64;
    let sum = rim.iter().fold([0.0; 3], |s, p| [s[0] + p[0], s[1] + p[1], s[2] + p[2]]);
    let centre = [sum[0] / k, sum[1] / k, sum[2] / k];
    let between = |p: [f64; 3], q: [f64; 3], t: f64| [p[0] + t * (q[0] - p[0]), p[1] + t * (q[1] - p[1]), p[2] + t * (q[2] - p[2])];
    let mut guesses = vec![centre];
    let spread: Vec<usize> = (0..n.min(MAX_SPREAD)).map(|i| i * n / n.min(MAX_SPREAD)).collect();
    for &i in &spread {
        if !dense {
            if let Some(p) = rim.get(i) {
                guesses.push(between(centre, *p, 0.5));
            }
            continue;
        }
        if let Some(p) = rim.get(i) {
            guesses.push(between(centre, *p, 1.0 / 3.0));
            guesses.push(between(centre, *p, 2.0 / 3.0));
        }
        if let (Some(p), Some(q)) = (rim.get(i), rim.get((i + n / 2) % n)) {
            guesses.push(between(*p, *q, 0.5));
        }
    }
    guesses
}

/// Whether face `face` of `body` is a plane, cylinder, cone, sphere or torus: one that agrees with
/// another of its kind at points spread over it is the same surface, and cannot bulge between them.
fn analytic(body: &solidcraft_kernel::Body, face: usize) -> bool {
    // A lemon (a turned barrel's side, #34092) is held as a spline and is checked as one.
    matches!(solidcraft_kernel::face_surface_kind(body, face), solidcraft_kernel::FaceSurfaceKind::Analytic(s) if !s.is_lemon())
}

/// Whether face `i` of `a` and face `m` of `b` have the same area by the kernel's exact boundary
/// integral (kept once measured), to a hundred-thousandth: what catches a face that bulges
/// another way between the points sampled on it. A face that cannot be measured is not the same.
fn same_area(a: &solidcraft_kernel::Body, i: usize, b: &solidcraft_kernel::Body, m: usize) -> bool {
    match (a.face_area(i), b.face_area(m)) {
        (Ok(Some(x)), Ok(Some(y))) => (x - y).abs() <= 1e-5 * x.abs().max(y.abs()).max(1e-9),
        _ => false,
    }
}

/// The mean of `points`; `None` for none.
fn centre_of(points: &[[f64; 3]]) -> Option<[f64; 3]> {
    if points.is_empty() {
        return None;
    }
    let k = points.len() as f64;
    let sum = points.iter().fold([0.0; 3], |s, p| [s[0] + p[0], s[1] + p[1], s[2] + p[2]]);
    Some([sum[0] / k, sum[1] / k, sum[2] / k])
}

/// For each face of `body`, its edges.
fn face_edges(body: &solidcraft_kernel::Body) -> Vec<Vec<usize>> {
    let query = solidcraft_kernel::query::Query::of(body);
    let mut out = vec![Vec::new(); body.face_count()];
    for e in 0..body.edge_count() {
        for f in query.edge_faces(e) {
            if let Some(list) = out.get_mut(f)
                && !list.contains(&e)
            {
                list.push(e);
            }
        }
    }
    out
}

fn dist(p: [f64; 3], q: [f64; 3]) -> f64 {
    ((p[0] - q[0]).det_powi(2) + (p[1] - q[1]).det_powi(2) + (p[2] - q[2]).det_powi(2)).sqrt()
}

/// The largest of `body`'s vertex tolerances, and never under [`BASE_TOL`].
fn body_tolerance(body: &solidcraft_kernel::Body) -> f64 {
    (0..body.vertex_count()).filter_map(|i| body.vertex_tolerance(i)).filter(|t| t.is_finite()).fold(BASE_TOL, f64::max)
}

/// `what` and, when the volumes differ, both of them.
fn with_volume(what: String, saved: &ModelBody, rebuilt: &ModelBody) -> String {
    match (volume(saved), volume(rebuilt)) {
        (Some(x), Some(y)) if (x - y).abs() > 1e-6 * x.abs().max(y.abs()).max(1.0) => format!("{what}; volume {x:.3} mm³ saved, {y:.3} mm³ rebuilt"),
        _ => what,
    }
}

/// How the bodies `pieces` the rebuild makes of the one body `saved` differ from it, in plain words:
/// how many there are, and what they come to together. One of them alone, the one with the saved
/// body's name, would read as if the rest of the body were gone.
fn in_pieces(saved: &ModelBody, pieces: &[&ModelBody]) -> String {
    let mut said = format!("{IN_PIECES}{} rebuilt", pieces.len());
    if !saved.body.is_mesh() && !pieces.iter().any(|piece| piece.body.is_mesh()) {
        let counts = |b: &ModelBody| [b.body.face_count(), b.body.edge_count(), b.body.vertex_count()];
        let was = counts(saved);
        let is = pieces.iter().map(|piece| counts(piece)).fold([0; 3], |sum, more| std::array::from_fn(|i| sum[i] + more[i]));
        for (what, (x, y)) in ["faces", "edges", "vertices"].into_iter().zip(was.into_iter().zip(is)) {
            if x != y {
                said.push_str(&format!(", {x} {what} saved, {y} rebuilt"));
            }
        }
    }
    // Also where they are the same: that nothing is missing is what a body in pieces leaves open.
    if let (Some(x), Some(y)) = (volume(saved), pieces.iter().map(|piece| volume(piece)).sum::<Option<f64>>()) {
        said.push_str(&format!("; volume {x:.3} mm³ saved, {y:.3} mm³ rebuilt"));
    }
    said
}

fn volume(b: &ModelBody) -> Option<f64> {
    solidcraft_kernel::measure(&b.body).ok().map(|m| m.volume)
}

fn mesh_difference(saved: &ModelBody, rebuilt: &ModelBody) -> Option<String> {
    let (Ok(a), Ok(b)) = (solidcraft_kernel::measure(&saved.body), solidcraft_kernel::measure(&rebuilt.body)) else {
        return Some("it could not be measured".into());
    };
    let scale = a.bbox.min.dist(a.bbox.max).max(1.0);
    let tol = BASE_TOL.max(1e-9 * scale);
    let same = (a.faces, a.edges, a.vertices) == (b.faces, b.edges, b.vertices)
        && (a.volume - b.volume).abs() <= 1e-9 * a.volume.abs().max(b.volume.abs()).max(1.0)
        && a.bbox.min.dist(b.bbox.min) <= tol
        && a.bbox.max.dist(b.bbox.max) <= tol;
    (!same).then(|| format!("{} triangles saved, {} rebuilt; volume {:.3} mm³ saved, {:.3} mm³ rebuilt", a.faces, b.faces, a.volume, b.volume))
}

/// A vertex of either body with none of the other's within their tolerances, said in plain words.
/// The vertices in `skip` (of `a`, then of `b`) only split a curve, and are left out: the edges
/// either side of one are compared as edges.
fn moved_vertex(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body, skip: [&[usize]; 2], slides: &mut bool) -> Option<String> {
    let points = |x: &solidcraft_kernel::Body, skip: &[usize]| -> Option<Vec<([f64; 3], f64, usize)>> {
        (0..x.vertex_count())
            .filter(|i| !skip.contains(i))
            .map(|i| {
                let p = x.vertex_point(i)?;
                let tol = x.vertex_tolerance(i).filter(|t| t.is_finite() && *t >= 0.0).unwrap_or(0.0);
                Some(([p.x, p.y, p.z], tol, i))
            })
            .collect()
    };
    let (Some(pa), Some(pb)) = (points(a, skip[0]), points(b, skip[1])) else { return Some("its vertices could not be read".into()) };
    let mut unmatched = |from: &[([f64; 3], f64, usize)], to: &[([f64; 3], f64, usize)], body: &solidcraft_kernel::Body| -> Option<[f64; 3]> {
        // Sorted along x, so each vertex looks only at those within reach of it along x.
        let mut sorted: Vec<&([f64; 3], f64, usize)> = to.iter().collect();
        sorted.sort_by(|p, q| p.0[0].total_cmp(&q.0[0]));
        let reach = to.iter().map(|p| p.1).fold(BASE_TOL, f64::max);
        // The body made ready for exact queries, once, and only where a corner moved.
        let query = std::cell::OnceCell::new();
        from.iter().find_map(|(p, tp, _)| {
            let start = sorted.partition_point(|q| q.0[0] < p[0] - reach - tp - BASE_TOL);
            let found = sorted.iter().skip(start).take_while(|q| q.0[0] <= p[0] + reach + tp + BASE_TOL).any(|(q, tq, _)| {
                let d = ((p[0] - q[0]).det_powi(2) + (p[1] - q[1]).det_powi(2) + (p[2] - q[2]).det_powi(2)).sqrt();
                d <= BASE_TOL.max(*tp).max(*tq) + BASE_TOL
            });
            if found {
                return None;
            }
            let near = sorted.iter().filter(|(q, _, _)| dist(*p, *q) <= CORNER_SLIDE);
            let slid = near.clone().any(|(_, tq, v)| {
                on_faces_at(body, query.get_or_init(|| solidcraft_kernel::query::Query::of(body)), *v, *p, BASE_TOL.max(*tp).max(*tq) + BASE_TOL)
            });
            *slides |= slid;
            (!slid).then_some(*p)
        })
    };
    let at = |p: [f64; 3]| format!("({:.3}, {:.3}, {:.3})", p[0], p[1], p[2]);
    if let Some(p) = unmatched(&pa, &pb, b) {
        return Some(format!("its corner at {} moved or is gone", at(p)));
    }
    unmatched(&pb, &pa, a).map(|p| format!("it has a new corner at {}", at(p)))
}

/// Whether `p` lies within `tol` of the surface of every face that meets at vertex `vertex` of
/// `body`. A corner that moved with one of its faces does not: it is off that face as it was.
fn on_faces_at(body: &solidcraft_kernel::Body, query: &solidcraft_kernel::query::Query, vertex: usize, p: [f64; 3], tol: f64) -> bool {
    let topology = body.topology();
    let at = |e: &usize| topology.edge_vertices(*e).is_some_and(|ends| ends.into_iter().any(|v| usize::try_from(v) == Ok(vertex)));
    let faces: BTreeSet<usize> = (0..body.edge_count()).filter(at).flat_map(|e| query.edge_faces(e)).collect();
    !faces.is_empty()
        && faces.into_iter().all(|f| {
            let on = query.face_uv(f, solidcraft_kernel::api::record::Vec3::new(p[0], p[1], p[2]), tol).and_then(|uv| query.face_point(f, uv));
            on.is_some_and(|q| dist(p, [q.x, q.y, q.z]) <= tol)
        })
}

/// A face of either body held otherwise than the other's in its place, with a point inside it
/// off all the other's faces, said in plain words: a face moved or bulging another way.
fn changed_face(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body, tol: f64) -> Option<String> {
    let surface_tol = body_tolerance(a).min(tol);
    let mut targets: Option<(Vec<Vec<usize>>, Vec<Vec<usize>>)> = None;
    let mut on: Option<(Target, Target)> = None;
    for i in 0..a.face_count() {
        let same_place = a.face_exact(i).zip(b.face_exact(i)).is_some_and(|(x, y)| solidcraft_kernel::same_exact_surface(&x, &y, surface_tol));
        if same_place {
            continue;
        }
        let (edges_a, edges_b) = targets.get_or_insert_with(|| (face_edges(a), face_edges(b)));
        let (on_a, on_b) = on.get_or_insert_with(|| (Target::faces(a, edges_a), Target::faces(b, edges_b)));
        for (from, from_edges, from_on, to) in [(a, &*edges_a, &*on_a, &*on_b), (b, &*edges_b, &*on_b, &*on_a)] {
            // The same face in another place in the order, or held another way: a nearby face that
            // holds this face's points spread over it, on its surface and inside its loops, by the
            // kernel's exact query (its edges are already known to be the other body's).
            let mine = from.face_exact(i);
            let v = |p: [f64; 3]| solidcraft_kernel::api::record::Vec3::new(p[0], p[1], p[2]);
            let mark = from_on.samples.get(i).and_then(|ps| ps.last().copied());
            let elsewhere = mark.is_some_and(|mark| {
                let near = to.near(mark);
                let same_surface = |m: &usize| {
                    mine.as_ref().zip(to.body.face_exact(*m)).is_some_and(|(x, y)| solidcraft_kernel::same_exact_surface(x, &y, surface_tol))
                };
                // Reading the surfaces costs next to nothing beside spreading points over a face, so
                // that is left for a face none of the nearby ones has the surface of.
                near.iter().any(same_surface) || {
                    let spread: Vec<[f64; 3]> =
                        on_surface(from, i, from_edges, false).into_iter().filter(|p| from_on.query.face_contains(i, v(*p), tol)).collect();
                    !spread.is_empty()
                        && near.into_iter().any(|m| {
                            spread.iter().all(|p| to.query.face_contains(m, v(*p), tol + BASE_TOL))
                                && (analytic(from, i) || same_area(from, i, to.body, m))
                        })
                }
            });
            if elsewhere {
                continue;
            }
            if let Some(p) = face_points(from, &from_on.query, i, from_edges, tol).into_iter().find(|p| !to.holds(*p, tol)) {
                return Some(format!("its face through ({:.3}, {:.3}, {:.3}) moved or changed shape", p[0], p[1], p[2]));
            }
        }
    }
    // A face held another way can still bulge between the points looked at (#36318: a narrow bump
    // in a wall): a flat one is measured by itself, whatever its share of the volume.
    let ((on_a, on_b), (edges_a, edges_b)) = (on.as_ref()?, targets.as_ref()?);
    if bulged(on_a, (on_b, edges_b), tol) {
        return Some(FOLLOWS_ITS_CURVE.to_string());
    }
    folded(on_a, on_b, (edges_a, edges_b), tol)
        .or_else(|| folded(on_b, on_a, (edges_b, edges_a), tol).map(|(rebuilt, saved)| (saved, rebuilt)))
        .map(|(saved, rebuilt)| format!("{CHANGED_AREA}{saved:.3} mm² saved, {rebuilt:.3} mm² rebuilt"))
}

/// The areas of a spline face of `a` and the flat face of `b` it lies in, where they differ: the
/// spline lies folded over itself in that plane, between the same edges, so every point of either
/// is on the other. A Boundary Surface on a loop with an inward corner did in 0.70.0 (#38273).
///
/// [`changed_size`] allows an area what the bodies' tolerances do, and a folded face has wide ones:
/// its corners are held to 0.4 mm. But two faces in one plane differ in area only by what lies
/// between their rims, so how far the rims really are apart is measured here instead.
fn folded(a: &Target, b: &Target, (edges_a, edges_b): (&[Vec<usize>], &[Vec<usize>]), tol: f64) -> Option<(f64, f64)> {
    let near = tol + BASE_TOL;
    let v = |p: [f64; 3]| solidcraft_kernel::api::record::Vec3::new(p[0], p[1], p[2]);
    (0..a.members).filter(|i| !analytic(a.body, *i)).find_map(|i| {
        let marks = a.samples.get(i).filter(|marks| !marks.is_empty())?;
        let m = b.near(*marks.last()?).into_iter().find(|m| flat_side(b.body, *m).is_some_and(|flat| flat.holds(marks, near)))?;
        // The one face in the other's place: their rims are one, and this one's points are in that
        // one. (Whether a folded face holds a point beside its fold can't be asked.)
        let rims = [edges_a.get(i)?, edges_b.get(m)?];
        let rim_a: Vec<Vec<[f64; 3]>> = rims[0].iter().map(|e| edge_points(a.body, *e)).collect();
        // How far a point is from the other's rim. A rim with no edge that is read cannot tell, and gives the tolerance.
        let off = |on: &Target, rim: &[usize], p: &[f64; 3]| {
            #[cfg(test)]
            RIM_POINTS.with(|n| n.set(n.get() + 1));
            rim.iter().filter_map(|e| on.query.edge_distance(*e, v(*p), SNUG)).min_by(f64::total_cmp).unwrap_or(tol)
        };
        // The flat face's rim first, read and measured no further than the first point that is off:
        // the flat side round many small faces has the edges of them all, and is none of them (#41830).
        let of_b = rims[1].iter().flat_map(|e| edge_points(b.body, *e)).map(|p| off(a, rims[0], &p));
        let of_a = rim_a.iter().flatten().map(|p| off(b, rims[1], p));
        let apart = of_b.chain(of_a).try_fold(BASE_TOL, |most, d| (d <= near).then_some(most.max(d)))?;
        let (area_a, area_b) = (a.body.face_area(i).ok()??, b.body.face_area(m).ok()??);
        let rounding = 1e-5 * area_a.max(area_b);
        if (area_a - area_b).abs() <= rounding
            || !face_points(a.body, &a.query, i, edges_a, tol).iter().all(|p| b.query.face_contains(m, v(*p), near))
        {
            return None;
        }
        // An edge's length by its points at a quarter, half and three quarters of it.
        let around: f64 = rim_a.iter().flat_map(|e| e.windows(2)).map(|w| if let [p, q] = w { 2.0 * dist(*p, *q) } else { 0.0 }).sum();
        ((area_a - area_b).abs() > apart * around + rounding).then_some((area_a, area_b))
    })
}

/// The plane of face `f` of `body`, where it is flat.
fn flat_side(body: &solidcraft_kernel::Body, f: usize) -> Option<FlatSide> {
    match solidcraft_kernel::face_surface_kind(body, f) {
        solidcraft_kernel::FaceSurfaceKind::Analytic(solidcraft_kernel::FaceSurface::Plane { normal, point }) => {
            Some(FlatSide { normal: normal.vec().into(), point: point.into() })
        }
        _ => None,
    }
}

/// Whether a spline face of `b` (its faces' edges `edges_b`) was one of `a`'s flat faces and leaves
/// its plane by more than `tol` between the points looked at ([`FlatSide::left_by`]). The flat face
/// it was holds its edges and every point spread over it: a plate round a dome, or under it, holds
/// the edges only. A bump counts wherever it goes, past the flat face's outline too. A face whose
/// net is not read, or with none of those points on it, cannot tell.
fn bulged(a: &Target, (b, edges_b): (&Target, &[Vec<usize>]), tol: f64) -> bool {
    let near = tol + BASE_TOL;
    // (a loose tolerance would take a low dome's points for the plate's)
    let close = tol.min(SNUG);
    (0..b.members).filter(|f| !analytic(b.body, *f)).any(|f| {
        let Some(marks) = b.samples.get(f).filter(|marks| !marks.is_empty()) else { return false };
        // The flat faces every edge point of the spline is on the plane of, and of them the one it was.
        let beside = marks.last().map(|mark| a.near(*mark)).unwrap_or_default().into_iter().chain([f]);
        let flat: Vec<(usize, FlatSide)> = beside.filter_map(|m| Some((m, flat_side(a.body, m).filter(|was| was.holds(marks, near))?))).collect();
        if flat.is_empty() {
            return false;
        }
        let inside = inside_points(b.body, &b.query, f, edges_b, close);
        let covers = |m: usize| !inside.is_empty() && inside.iter().all(|p| a.query.face_contains(m, (*p).into(), close + BASE_TOL));
        let Some((_, was)) = flat.into_iter().find(|(m, _)| covers(*m)) else { return false };
        let Ok(net) = solidcraft_kernel::nets::face_net(b.body, f, solidcraft_kernel::nets::MAX_NET_POINTS) else { return false };
        let along = [0, 1].map(|k| Along { knots: &net.knots[k], domain: net.domain[k], degree: net.degree[k] });
        // (only what lies inside the face's loops is the face)
        was.left_by(along, near, |uv| b.query.face_point(f, uv).map(Into::into), |p| b.query.face_contains(f, p.into(), near))
    })
}

/// For each face of `a`, the face of `b` it has become: the one that holds the most of the points
/// spread over it, on its surface and inside its loops. A face whose outline changed (a longer
/// plate, a wider mouth of a bore) still finds it. `None` where no face of `b` holds any, or two
/// hold as many: a face that moved off its surface is not guessed at. `None` too for a face not
/// `wanted` (by its place): spreading points over a face reads the whole body.
pub(super) fn same_faces(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body, wanted: &[bool]) -> Vec<Option<usize>> {
    if a.is_mesh() || b.is_mesh() {
        return vec![None; a.face_count()];
    }
    let tol = body_tolerance(a).max(body_tolerance(b));
    let edges = face_edges(a);
    let (own, query) = (solidcraft_kernel::query::Query::of(a), solidcraft_kernel::query::Query::of(b));
    // Only a face whose box holds a point is asked about it: the exact query is the slow part.
    let boxes = b.face_boxes().filter(|boxes| boxes.len() == b.face_count());
    let reach = tol + BASE_TOL;
    let near = |m: usize, p: [f64; 3]| {
        boxes.as_ref().and_then(|boxes| boxes.get(m)).is_none_or(|b| {
            let (lo, hi) = ([b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z]);
            (0..3).all(|k| !(p[k] < lo[k] - reach || p[k] > hi[k] + reach))
        })
    };
    let v = |p: &[f64; 3]| solidcraft_kernel::api::record::Vec3::new(p[0], p[1], p[2]);
    (0..a.face_count())
        .map(|i| {
            if wanted.get(i) != Some(&true) {
                return None;
            }
            let points = face_points(a, &own, i, &edges, tol);
            let held = |m: usize| points.iter().filter(|p| near(m, **p) && query.face_contains(m, v(p), reach)).count();
            let mut best = (0, None);
            for m in 0..b.face_count() {
                match held(m) {
                    0 => {}
                    n if n > best.0 => best = (n, Some(m)),
                    n if n == best.0 => best.1 = None,
                    _ => {}
                }
            }
            best.1
        })
        .collect()
}

/// What a rebuild of a design edited meanwhile says at once, before the design is rebuilt as it is
/// now: the steps to check and the sketches it has somewhere else (the edit may already have solved
/// them again, so the next rebuild can find nothing moved). Then what that next one says (`later`),
/// a line both have once.
fn said_before(to_check: Vec<String>, sketches: Vec<String>, later: Vec<String>) -> Vec<String> {
    let mut said: Vec<String> = to_check.into_iter().chain(sketches).collect();
    for line in later {
        if !said.contains(&line) {
            said.push(line);
        }
    }
    said
}

/// Whether `a` lies wholly in `b`: every point spread over its faces is in `b` or on its boundary.
pub(super) fn lies_in(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body) -> bool {
    if a.is_mesh() || b.is_mesh() {
        return false;
    }
    let (tol, edges, query) = (body_tolerance(a), face_edges(a), solidcraft_kernel::query::Query::of(a));
    let points: Vec<_> = (0..a.face_count())
        .flat_map(|i| face_points(a, &query, i, &edges, tol))
        .map(|p| solidcraft_kernel::api::record::Vec3::new(p[0], p[1], p[2]))
        .collect();
    !points.is_empty() && b.classify_points(&points).is_ok_and(|at| at.iter().all(|c| !matches!(c, solidcraft_kernel::PointClass::Outside)))
}

/// The strings anywhere in `value`.
fn strings<'a>(value: &'a serde_json::Value, out: &mut BTreeSet<&'a str>) {
    match value {
        serde_json::Value::String(text) => {
            out.insert(text);
        }
        serde_json::Value::Array(items) => items.iter().for_each(|item| strings(item, out)),
        serde_json::Value::Object(map) => map.values().for_each(|item| strings(item, out)),
        serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => {}
    }
}

/// Whether every area or length of `was` is also one of `is`, each used once. A
/// hundred-thousandth apart is the same, as in [`same_area`]: the exact integral of one face held
/// two ways agrees far closer, and a neighbour merged into a face adds far more to it.
fn sizes_among(was: &[Option<f64>], is: &[Option<f64>]) -> bool {
    let mut left = is.to_vec();
    was.iter().all(|x| {
        let same = |y: &Option<f64>| x.zip(*y).is_some_and(|(x, y)| (x - y).abs() <= 1e-5 * x.abs().max(y.abs()).max(1e-9));
        left.iter().position(same).map(|at| left.swap_remove(at)).is_some()
    })
}

/// Whether each face of `saved` that a joint, a joint origin, a colour, the print face or a
/// configured face of `doc` names is in `rebuilt` under that name with the same area, and each
/// painted face with its area. A face merged into a neighbour would take these with it: a joint
/// to the middle of the larger face, a colour over all of it. So is each edge a joint or joint
/// origin names (the edge it sits on, its corner's other edge, the one its x runs along), with the
/// same length: an edge cut in two has other names than the whole one, and a joint left with a
/// name no edge has loses its frame. What the features pick is not asked about: a feature that
/// loses its face fails.
fn keeps_named_faces(doc: &Document, saved: &ModelBody, rebuilt: &ModelBody) -> bool {
    if saved.body.is_mesh() || rebuilt.body.is_mesh() {
        return true;
    }
    let painted = |body: &ModelBody| -> Vec<Option<f64>> {
        doc.authored_face_colors(body).iter().map(|(face, _)| body.body.face_area(*face).ok().flatten()).collect()
    };
    if !sizes_among(&painted(saved), &painted(rebuilt)) {
        return false;
    }
    let body = saved.definition_name();
    let joints = serde_json::to_value((&doc.assembly.joints, &doc.assembly.origins));
    let Ok(joints) = joints else { return false };
    let mut wanted = BTreeSet::new();
    strings(&joints, &mut wanted);
    wanted.extend(doc.appearances.faces.iter().filter(|face| face.body == body).filter_map(|face| face.name.as_deref()));
    wanted.extend(doc.print_faces.get(body).map(|target| target.name.as_str()));
    wanted.extend(doc.configs.columns.iter().filter_map(|column| match column {
        Column::FaceAppearance(target) if target.body == body => Some(target.name.as_str()),
        _ => None,
    }));
    // The areas of the face called `name`, or else of the pieces it was cut into.
    let areas = |of: &ModelBody, names: &[String], name: &str| -> Vec<Option<f64>> {
        let mut faces: Vec<usize> = (0..names.len()).filter(|i| names.get(*i).is_some_and(|n| n == name)).collect();
        if faces.is_empty() {
            faces = (0..names.len()).filter(|i| names.get(*i).is_some_and(|n| strip_piece(n) == name)).collect();
        }
        faces.into_iter().map(|i| of.body.face_area(i).ok().flatten()).collect()
    };
    if wanted.is_empty() {
        return true;
    }
    // The lengths of the edges called `name`, or else of the pieces it was cut into.
    let lengths = |of: &ModelBody, names: &(Vec<String>, Vec<String>), name: &str| -> Vec<Option<f64>> {
        let (whole, stems) = names;
        let mut edges: Vec<usize> = (0..whole.len()).filter(|i| whole.get(*i).is_some_and(|n| n == name)).collect();
        if edges.is_empty() {
            edges = (0..stems.len()).filter(|i| stems.get(*i).is_some_and(|n| n == name)).collect();
        }
        let length = |i: usize| {
            let edge = of.body.edge_exact(i)?;
            let curve = edge.form.unwrap_or(edge.curve);
            solidcraft_kernel::curves::arc_length(&curve, Some(edge.interval)).ok()
        };
        edges.into_iter().map(length).collect()
    };
    let edges_of = |of: &ModelBody| {
        let whole = edge_names(of);
        let stems: Vec<String> = whole.iter().map(|n| strip_edge_piece(n)).collect();
        (whole, stems)
    };
    let (was, is) = (face_names(saved), face_names(rebuilt));
    let (edges_was, edges_is) = (edges_of(saved), edges_of(rebuilt));
    wanted.into_iter().all(|name| {
        let (mut old, mut new) = (areas(saved, &was, name), areas(rebuilt, &is, name));
        // No face of the saved body has the name: it may be an edge's.
        if old.is_empty() && new.is_empty() {
            (old, new) = (lengths(saved, &edges_was, name), lengths(rebuilt, &edges_is, name));
        }
        old.len() == new.len() && sizes_among(&old, &new)
    })
}

/// The bodies a design's saved model has, each with how the rebuild in `rebuilt` differs from it
/// (those that differ only, in the saved model's order); and, where a step's saved bodies come out
/// the same and it only makes more ([`more_bodies`]), those new pieces, which are left out with
/// nothing put in place of the saved body (#37589). A link's are shown and said ([`shown_new`]). The
/// bodies `spent`, which a step that fails now had used up, are no new pieces ([`all_used_up`]).
///
/// A body of the same shape divided into other faces is one of those that differ where showing it as
/// rebuilt would lose something: a feature of `doc` fails in the rebuild `model`, whose state is
/// `rebuilt` (a Split Face that no longer divides leaves the shape as it was), a face's appearance
/// finds no face on it, or a face that something else in the design names is not the same there
/// ([`keeps_named_faces`]).
///
/// A body the rebuild makes in several pieces is compared with all of them ([`in_pieces`]).
fn differing<'a, 'b>(
    saved: &'a ModelState,
    (model, rebuilt): (&solidcraft_doc::Model, &'b ModelState),
    doc: &Document,
    spent: &BTreeSet<String>,
) -> Differing<'a, 'b> {
    let failed = model.results.iter().any(|r| r.error.is_some());
    let lost = |body: &ModelBody, now: &ModelBody| {
        let counts = |x: &solidcraft_kernel::Body| (x.face_count(), x.edge_count(), x.vertex_count());
        let ((was, ..), (is, ..)) = (counts(&body.body), counts(&now.body));
        let fails = was != is && (failed || doc.painted_faces_found(now) < doc.painted_faces_found(body));
        (fails || (counts(&body.body) != counts(&now.body) && !keeps_named_faces(doc, body, now))).then(|| format!("{was} faces saved, {is} rebuilt"))
    };
    let mut changes = Vec::new();
    let mut more_of = Vec::new();
    // A piece that goes with a body kept as saved is taken away with it.
    let mut gone = BTreeSet::new();
    for body in &saved.bodies {
        let now = rebuilt.body(&body.name);
        if let Some(why) = difference(body, now).or_else(|| now.and_then(|now| lost(body, now))) {
            let with = with_pieces(saved, rebuilt, &body.name, spent);
            // Another body of a step that made several is no piece of this one.
            let alone = saved.bodies.iter().filter(|b| b.feature == body.feature).count() == 1;
            let of_it = |b: &&ModelBody| b.name == body.name || alone || split_off(rebuilt, b, &body.name) || lies_in(&b.body, &body.body);
            let pieces: Vec<&ModelBody> = rebuilt.bodies.iter().filter(|b| with.contains(&b.name)).filter(of_it).collect();
            // A piece of another body that took this one's name is no piece of it.
            let namesake = now.is_some_and(|now| now.feature != body.feature && !split_off(rebuilt, now, &body.name));
            let why = if now.is_some() && !namesake && pieces.len() > 1 { in_pieces(body, &pieces) } else { why };
            changes.push((body, Some(why), now.is_some()));
            gone.extend(with);
            continue;
        }
        if linked_component(doc, body).is_none() && !more_bodies(saved, rebuilt, body, spent).is_empty() {
            more_of.push(body.name.as_str());
        }
    }
    let new: BTreeSet<String> = more_of.into_iter().flat_map(|name| with_pieces(saved, rebuilt, name, spent)).collect();
    let extra = rebuilt
        .bodies
        .iter()
        .filter(|b| saved.body(&b.name).is_none() && new.contains(&b.name) && !gone.contains(&b.name) && !spent.contains(&b.name))
        .collect();
    (changes, extra)
}

/// What [`differing`] finds, with the bodies [`unsaved_bodies`] finds among the second. A body whose
/// material a saved body that differs holds ([`made_of_saved`], [`lies_in`], [`stands_for`]) is not among them: it goes with that
/// one, taken away where that is kept as saved and shown where that is shown as rebuilt.
fn differing_and_unsaved<'a, 'b>(
    saved: &'a ModelState,
    (model, rebuilt): (&solidcraft_doc::Model, &'b ModelState),
    doc: &Document,
    built: &BTreeSet<u64>,
    spent: &BTreeSet<String>,
) -> Differing<'a, 'b> {
    let (changes, mut unsaved) = differing(saved, (model, rebuilt), doc, spent);
    unsaved.extend(unsaved_bodies(saved, rebuilt, doc, built, spent));
    if !changes.is_empty() && !unsaved.is_empty() {
        let differ: Vec<&ModelBody> = changes.iter().map(|(body, _, _)| *body).collect();
        let of_saved = made_of_saved(doc, built, saved, rebuilt, &differ);
        let stood_for: BTreeSet<String> = changes.iter().flat_map(|(body, _, _)| stands_for(model, saved, rebuilt, &body.name, spent)).collect();
        let held = |b: &ModelBody, by: &ModelBody| of_saved.get(&b.name).is_some_and(|holder| *holder == by.name) || lies_in(&b.body, &by.body);
        unsaved.retain(|b| !stood_for.contains(&b.name) && !changes.iter().any(|(body, _, _)| held(b, body)));
    }
    (changes, unsaved)
}

/// What [`differing`] finds: the saved bodies that differ (each with how, and whether it is still
/// built), and the new pieces beside saved bodies that did not.
type Differing<'a, 'b> = (Vec<(&'a ModelBody, Option<String>, bool)>, Vec<&'b ModelBody>);

/// The bodies of the design `doc`, built as `model`, that have another shape than `saved` has them
/// with ([`shapes_other_than`]). `None` where the saved model can't be compared.
pub(super) fn other_shapes(saved: &SavedModel, model: &solidcraft_doc::Model, doc: &Document) -> Option<Vec<solidcraft_doc::kernel_stamp::Finding>> {
    let reads = !saved.is_unchecked()
        && saved.supports_wall_directions(doc)
        && saved.supports_rib_draft(doc)
        && saved.supports_rib_new_body(doc)
        && saved.reads_own_distances(doc);
    let state = reads.then(|| saved.final_state().ok()).flatten()?;
    Some(shapes_other_than((&state, &saved.built_features()), model, doc))
}

/// The bodies of the design `doc`, built as `model`, that have another shape than in the state `was`,
/// in which the features `built` built, that it no longer makes or that it makes besides: each with the
/// feature that makes it and how it differs.
pub(super) fn shapes_other_than(
    (was, built): (&ModelState, &BTreeSet<u64>),
    model: &solidcraft_doc::Model,
    doc: &Document,
) -> Vec<solidcraft_doc::kernel_stamp::Finding> {
    let now = model.state();
    let spent = all_used_up(doc, refused_ids(&model.results, built), was, &now);
    let (changes, unsaved) = differing_and_unsaved(was, (model, &now), doc, built, &spent);
    let finding = |body: &ModelBody, why: String| solidcraft_doc::kernel_stamp::Finding { feature: body.feature, name: body.name.clone(), why };
    let changed = changes.into_iter().map(|(body, why, _)| finding(body, why.unwrap_or_default()));
    changed.chain(unsaved.into_iter().map(|body| finding(body, "solidcore does not make it".to_owned()))).collect()
}

/// The bodies the rebuild makes that the saved model lacks, by the step that made `body`: a step
/// that now builds one piece more leaves the saved bodies as they were (#37589). They are listed
/// for the step's first saved body only, without those `spent`.
fn more_bodies(saved: &ModelState, rebuilt: &ModelState, body: &ModelBody, spent: &BTreeSet<String>) -> Vec<String> {
    if saved.bodies.iter().find(|b| b.feature == body.feature).is_none_or(|first| first.name != body.name) {
        return Vec::new();
    }
    rebuilt
        .bodies
        .iter()
        .filter(|b| b.feature == body.feature && saved.body(&b.name).is_none() && !spent.contains(&b.name))
        .map(|b| b.name.clone())
        .collect()
}

/// The bodies the rebuild makes of steps the saved model has no body of: a later step took away
/// what such a step made then, by name, and the piece it makes besides now is left (#37589). Only
/// steps that `built` in the saved model count. An import's or a link's bodies are named by their
/// file, and a piece split off a saved body, or off one that [`more_bodies`] lists, goes with it.
/// Those `spent` are taken away for the step that had used them up.
fn unsaved_bodies<'a>(
    saved: &ModelState,
    rebuilt: &'a ModelState,
    doc: &Document,
    built: &BTreeSet<u64>,
    spent: &BTreeSet<String>,
) -> Vec<&'a ModelBody> {
    rebuilt
        .bodies
        .iter()
        .filter(|b| built.contains(&b.feature) && !spent.contains(&b.name) && new_throughout(saved, rebuilt, b) && linked_component(doc, b).is_none())
        .filter(|b| !doc.feature(b.feature).is_some_and(|f| matches!(f.kind, FeatureKind::Import { .. })))
        .collect()
}

/// Whether `body` of the rebuild, and each body it was split off, is one `saved` lacks, of a step
/// it has no body of.
fn new_throughout<'a>(saved: &ModelState, rebuilt: &'a ModelState, body: &'a ModelBody) -> bool {
    let mut at = body;
    for _ in 0..=rebuilt.bodies.len() {
        if saved.body(&at.name).is_some() || saved.bodies.iter().any(|s| s.feature == at.feature) {
            return false;
        }
        let Some(whole) = at.split_from.as_deref() else { return true };
        match rebuilt.body(whole) {
            Some(b) => at = b,
            None => return saved.body(whole).is_none(),
        }
    }
    false
}

/// What came out differently in the press-in hardware the sheets of a design's saved model keep
/// (`saved`), against the rebuild (`rebuilt`): a stud's or standoff's length (#30852). Its body is
/// the same shape, so nothing is kept as saved: the hardware is shown as rebuilt. The sheets of
/// the bodies in `skip` (kept as saved) are left out. One line for each sheet and feature.
fn hardware_differing(saved: &ModelState, rebuilt: &ModelState, doc: &Document, skip: &[&str]) -> Vec<String> {
    let length = |l: Option<f64>| l.map_or_else(|| "none".to_string(), |l| format!("{l:.3} mm"));
    let mut said = Vec::new();
    for sheet in saved.surface_sheets.iter().filter(|sheet| !skip.contains(&sheet.body.as_str())) {
        let Some(now) = rebuilt.surface_sheets.iter().find(|s| s.body == sheet.body) else { continue };
        for (i, mark) in sheet.hardware.iter().enumerate() {
            // The same mark rebuilt: its feature's mark in the same order (the hardware list keeps the
            // order the feature made them in).
            let nth = sheet.hardware.iter().take(i).filter(|h| h.feature == mark.feature).count();
            let Some(again) = now.hardware.iter().filter(|h| h.feature == mark.feature).nth(nth) else { continue };
            let differs = match (mark.length, again.length) {
                (Some(a), Some(b)) => (a - b).abs() > 1e-9 * a.abs().max(b.abs()).max(1.0),
                (a, b) => a.is_some() != b.is_some(),
            };
            if !differs {
                continue;
            }
            let feature = doc.feature(mark.feature).map_or_else(|| format!("F{}", mark.feature), |f| f.name.clone());
            let line = format!(
                "{}'s press-in hardware ({feature}) came out differently when this version of SolidCraft rebuilt the design (length {} saved, {} rebuilt): it is shown as rebuilt",
                sheet.body,
                length(mark.length),
                length(again.length)
            );
            if !said.contains(&line) {
                said.push(line);
            }
        }
    }
    said
}

/// How far (mm) a point or a radius of a saved sketch must be from where the rebuild has it to be
/// said: far above what two solves of the same sketch differ by, far below what can be seen.
const SKETCH_MOVED: f64 = 1e-6;

/// The sketches of a design's saved model (`saved`) that the rebuild (`rebuilt`) has somewhere else on
/// their plane, or no longer solves. A sketch is shown as rebuilt, also where the body made from it is
/// kept as saved. One line for each, with the farthest any of its points or radii moved; those the
/// rebuild has under another id, such as a projection's, are not compared.
fn sketches_differing(saved: &ModelState, rebuilt: &ModelState, doc: &Document) -> Vec<String> {
    let differs = |sketch: &Arc<solidcraft_doc::SolvedSketch>| {
        let now = rebuilt.sketches.iter().find(|s| s.feature == sketch.feature).filter(|now| !Arc::ptr_eq(sketch, now))?;
        let what = match (sketch_moved(&sketch.sketch, &now.sketch), sketch.report.ok() && !now.report.ok()) {
            (None, false) => return None,
            (Some(moved), false) => moved,
            (None, true) => "its constraints are no longer solved".to_string(),
            (Some(moved), true) => format!("{moved}, and its constraints are no longer solved"),
        };
        Some(sketch_as_rebuilt(doc.feature(sketch.feature).map_or(&sketch.name, |f| &f.name), &what))
    };
    saved.sketches.iter().filter_map(differs).collect()
}

/// [`sketches_differing`] for a design opened from a file without a saved model to compare with, such
/// as one with no body: its sketches as the file has them stored, which is as they were last solved.
/// Only for one an older build saved ([`Document::tangents_estimated`]), and only of the sketches with
/// such a tangent: any other can be stored as it was before something it is linked to moved. The file
/// doesn't say whether a sketch was solved, so one that isn't now is said to be so, not to have changed.
pub(super) fn stored_sketches_differing(s: &Session) -> Vec<String> {
    if !s.doc.tangents_estimated {
        return Vec::new();
    }
    let state = s.model.state();
    let differs = |f: &solidcraft_doc::Feature| {
        let FeatureKind::Sketch { sketch, .. } = &f.kind else { return None };
        let now = state.sketch(f.id).filter(|_| solidcraft_sketch::tangent_read_from_gap(sketch))?;
        match (sketch_moved(sketch, &now.sketch), now.report.ok()) {
            (None, true) => None,
            (Some(moved), true) => Some(sketch_as_rebuilt(&f.name, &moved)),
            (Some(moved), false) => Some(sketch_as_rebuilt(&f.name, &format!("{moved}, and its constraints are not solved"))),
            (None, false) => Some(format!("{}: its constraints are not solved in this version of SolidCraft", f.name)),
        }
    };
    s.doc.features.iter().filter_map(differs).collect()
}

/// What to say of the steps of a design just opened whose picked areas may be others than they were
/// ([`Document::unsure_picks`]). Where the rebuild is compared with `saved`, the file's model, that says
/// what came out differently, and only the steps that aren't built are named: they are in neither, and
/// the design saved again says nothing more of them. A model too old to be read is compared with
/// nothing. One message for the design, with every such step.
pub(super) fn picks_to_check(s: &Session, saved: Option<&SavedModel>) -> Option<String> {
    if s.doc.unsure_picks.is_empty() {
        return None;
    }
    let compared = saved.is_some_and(|saved| is_compared(&s.doc, saved));
    let built = |at: usize, f: &solidcraft_doc::Feature| !f.suppressed && s.doc.marker.is_none_or(|marker| at < marker);
    let steps = s.doc.features.iter().enumerate().filter(|(at, f)| s.doc.unsure_picks.contains(&f.id) && !(compared && built(*at, f)));
    let steps: Vec<&str> = steps.map(|(_, f)| f.name.as_str()).collect();
    (!steps.is_empty()).then(|| solidcraft_doc::old_profile_places::PicksToCheck { steps, more: 0 }.message())
}

/// Whether [`keep_saved_model`] and [`Session::rebuilt_differently`] compare the bodies of `doc`'s rebuild
/// with those of `saved`.
fn is_compared(doc: &Document, saved: &SavedModel) -> bool {
    !saved.is_unchecked()
        && saved.supports_wall_directions(doc)
        && saved.supports_rib_draft(doc)
        && saved.supports_rib_new_body(doc)
        && saved.reads_own_distances(doc)
        && saved.final_state().is_ok()
}

/// The line for the sketch `name` the rebuild has otherwise than it was saved: `what`.
fn sketch_as_rebuilt(name: &str, what: &str) -> String {
    format!("{name} came out differently when this version of SolidCraft rebuilt the design ({what}): it is shown as rebuilt")
}

/// How far any point or radius of the sketch `saved` is from where `now` has it, in words; `None`
/// within [`SKETCH_MOVED`].
fn sketch_moved(saved: &solidcraft_sketch::Sketch, now: &solidcraft_sketch::Sketch) -> Option<String> {
    let points: BTreeMap<&str, _> = now.points.iter().map(|p| (p.id.as_str(), p.pos)).collect();
    let radii: BTreeMap<&str, f64> = now.curves.iter().filter_map(|c| Some((c.id.as_str(), own_radius(c)?))).collect();
    let moved = (saved.points.iter().filter_map(|p| Some(p.pos.dist(*points.get(p.id.as_str())?))))
        .chain(saved.curves.iter().filter_map(|c| Some((own_radius(c)? - radii.get(c.id.as_str())?).abs())))
        .fold(0.0, f64::max);
    // A move too small for three decimals as a power of ten.
    let shown = if moved < 0.0005 { format!("{moved:.0e}") } else { format!("{moved:.3}") };
    (moved > SKETCH_MOVED).then(|| format!("moved by up to {shown} mm"))
}

/// The radius a sketch curve keeps itself, not in its points: a circle's, or an ellipse's minor one.
fn own_radius(curve: &solidcraft_sketch::Curve) -> Option<f64> {
    match curve.kind {
        solidcraft_sketch::CurveKind::Circle { r, .. } | solidcraft_sketch::CurveKind::Ellipse { r, .. } => Some(r),
        _ => None,
    }
}

impl Session {
    /// Leave one of the two where `saved`, the model an older version saved in this design's file,
    /// kept a body whose feature it could not read and this build makes again
    /// ([`super::kept_body::settle_built_again`]), for a caller that goes on with the rebuild (the
    /// command line's `--in`). To be asked before [`Session::rebuilt_differently`]. Returns what to
    /// say.
    pub fn leave_out_doubled(&mut self, saved: &SavedModel) -> Vec<String> {
        super::kept_body::settle_built_again(self, saved, &self.doc.clone())
    }

    /// What came out differently in this design as this build rebuilt it, against `saved`, the
    /// model another build saved in its file, for a caller that goes on with the rebuild (the
    /// command line's `--in`), where `doc.open` keeps the saved bodies ([`keep_saved_model`]). To
    /// be asked before anything changes the design. One line for each body, with its volumes also
    /// when they are the same, one for each body the saved model does not have ([`new_bodies`]), one
    /// for each sheet's press-in hardware and one for each sketch; none when everything
    /// matches, or when `saved` was saved while its checks ran ([`SavedModel::is_unchecked`]),
    /// which no rebuild is compared with.
    pub fn rebuilt_differently(&self, saved: &SavedModel) -> Vec<String> {
        if saved.is_unchecked() {
            return Vec::new();
        }
        let built = saved.built_features();
        let Ok(saved) = saved.final_state() else { return Vec::new() };
        let rebuilt = self.model.state();
        let Otherwise { changed, hardware, new } = rebuilt_otherwise(self, &saved, &built);
        let line = |(name, why, still_built): &(String, String, bool)| {
            let used = if *still_built { "the rebuilt body is used" } else { "the design is used without it" };
            format!("{name} came out differently when this version of SolidCraft rebuilt the design ({why}): {used}")
        };
        let new = new.into_iter().map(|name| {
            if let Some(was) = displaced_name(&name, &saved, &rebuilt) {
                return format!("{name} was saved as {was}. Another body now has that name");
            }
            let size = said_size(&name, &rebuilt);
            format!("{name}{size} was not in the design when it was saved: this version of SolidCraft builds it from the same steps. It is used")
        });
        changed.iter().map(line).chain(new).chain(hardware).chain(sketches_differing(&saved, &rebuilt, &self.doc)).collect()
    }
}

/// How the rebuild of a design differs from its saved model ([`rebuilt_otherwise`]), where nothing
/// is kept as saved.
struct Otherwise {
    /// Each saved body that came out differently ([`differing`]): its name, how it differs with its
    /// volumes (also where they are the same), and whether it is still built.
    changed: Vec<(String, String, bool)>,
    /// What came out differently in the press-in hardware of the other bodies ([`hardware_differing`]).
    hardware: Vec<String>,
    /// The bodies the saved model does not have ([`new_bodies`]).
    new: Vec<String>,
}

/// How the rebuild of the design `s` differs from `saved`, the final state of the model another
/// build saved for it, which had built the steps `built`.
fn rebuilt_otherwise(s: &Session, saved: &ModelState, built: &BTreeSet<u64>) -> Otherwise {
    let refused = refused_ids(&s.model.results, built);
    let rebuilt = s.model.state();
    let spent = all_used_up(&s.doc, refused.iter().copied(), saved, &rebuilt);
    let (changes, _) = differing(saved, (&s.model, &rebuilt), &s.doc, &spent);
    let bodies: Vec<&str> = changes.iter().map(|(body, _, _)| body.name.as_str()).collect();
    let hardware = hardware_differing(saved, &rebuilt, &s.doc, &bodies);
    let changed = changes
        .iter()
        .map(|(body, why, _)| {
            let why = why.as_deref().unwrap_or_default();
            let now = rebuilt.body(&body.name);
            let volumes = match (volume(body), now.and_then(volume)) {
                // `why` has them where they differ, and always for a mesh.
                _ if why.contains(" mm³ rebuilt") || why.starts_with(IN_PIECES) => String::new(),
                (Some(x), Some(y)) => format!("; volume {x:.3} mm³ saved, {y:.3} mm³ rebuilt"),
                (Some(x), None) => format!("; volume {x:.3} mm³ saved"),
                (None, _) => String::new(),
            };
            (body.name.clone(), format!("{why}{volumes}"), now.is_some())
        })
        .collect();
    Otherwise { changed, hardware, new: new_bodies(&s.doc, &refused, saved, &rebuilt) }
}

/// What the open of the design `s` says where `saved` is the model of a build that reads the design
/// otherwise ([`keep_saved`]). It is no result of the design's steps, so none of its bodies is
/// kept as saved. Each step that built then and fails now is said, each body that came out
/// differently, shown as rebuilt, the press-in hardware of the others, and each body the saved model
/// does not have ([`shown_new`]).
fn said_as_rebuilt(s: &Session, saved: &SavedModel) -> Vec<String> {
    let Ok(state) = saved.final_state() else { return Vec::new() };
    let built = saved.built_features();
    let Otherwise { changed, hardware, new } = rebuilt_otherwise(s, &state, &built);
    let changed = changed.iter().map(|(name, why, still_built)| {
        let shown = if *still_built { "it is shown as rebuilt" } else { "the design is used without it" };
        format!("{name} came out differently when this version of SolidCraft rebuilt the design ({why}): {shown}")
    });
    let refused = refused_steps(&s.model.results, &built);
    let new = shown_new(&new, &state, &s.model.state(), s, str::to_string);
    refused.iter().map(no_longer_builds).chain(changed).chain(hardware).chain(new).collect()
}

/// Whether `kept` leaves out the state of an Import feature of `doc`, which adopting it would
/// evaluate again.
fn evaluates_an_import_again(doc: &Document, kept: &SavedModel) -> bool {
    let Some(records) = kept.records.get("features").and_then(serde_json::Value::as_array) else {
        return true;
    };
    doc.features.iter().zip(records).any(|(f, r)| matches!(f.kind, FeatureKind::Import { .. }) && r.get("state").is_none())
}

/// The name of the linked component whose link's Import feature made `body` (it builds every body
/// of the linked file, those of its own components too), if a link made it.
fn linked_component(doc: &Document, body: &ModelBody) -> Option<String> {
    let (comp, _) = doc.links.iter().find(|(_, link)| link.feature == body.feature)?;
    Some(doc.components.iter().find(|c| c.id == *comp).map_or_else(|| format!("C{comp}"), |c| c.name.clone()))
}

/// Keep the saved model `saved` of the design `s` just opened and rebuilt, where a body of the
/// rebuild differs from it (see the module notes). Returns what the open says about it: nothing
/// when every body and sketch matches.
pub(crate) fn keep_saved_model(s: &mut Session, saved: &SavedModel) -> Vec<String> {
    let sketches = saved.final_state().map(|state| sketches_differing(&state, &s.model.state(), &s.doc)).unwrap_or_default();
    let kept = keep_saved(s, saved);
    if let Some(as_saved) = kept.as_saved {
        push_as_saved(s, as_saved);
    }
    kept.said.into_iter().chain(sketches).collect()
}

/// [`keep_saved_model`], with the undo step to the saved bodies not taken yet.
fn keep_saved(s: &mut Session, saved: &SavedModel) -> Keeping {
    if !saved.supports_wall_directions(&s.doc) {
        let said = vec!["The saved model predates custom Rib and Web directions. The design was rebuilt from its timeline.".into()];
        return Keeping { said, ..Keeping::default() };
    }
    if !saved.supports_rib_draft(&s.doc) || !saved.supports_rib_new_body(&s.doc) || !saved.reads_own_distances(&s.doc) {
        return Keeping { said: said_as_rebuilt(s, saved), ..Keeping::default() };
    }
    let Ok(saved_state) = saved.final_state() else { return Keeping::default() };
    let settled = super::kept_body::settle_built_again(s, saved, &s.doc.clone());
    let steps = s.undo.len();
    restore_shifted_body_names(s, saved, &saved_state);
    let now_built = NowBuilt::find(s, saved, &saved_state);
    let (built, rebuilt) = (saved.built_features(), s.model.state());
    let mut new = new_bodies(&s.doc, &refused_ids(&s.model.results, &built), &saved_state, &rebuilt);
    new.retain(|name| !now_built.made.contains(name));
    let mut kept = keep_but_now_built(s, now_built, |s, left| {
        let opened = s.doc.clone();
        let (mut said, bases, left) = keep_bodies(s, (saved, &opened), &saved_state, &built, None, left);
        said.extend(shown_new(&new, &saved_state, &rebuilt, s, str::to_string));
        Keeping { said, bodies: bases.into_keys().collect(), left, ..Keeping::default() }
    });
    // One undo step for all of it (after `settle_built_again`, which is part of the open).
    if s.undo.len() > steps {
        s.undo.truncate(steps + 1);
    }
    kept.said.splice(0..0, settled);
    kept
}

/// The steps that failed when the design was saved and build now, and the bodies the saved model
/// has without them. Empty while any step fails: then every body that differs is kept as saved.
#[derive(Clone, Default)]
struct NowBuilt {
    steps: Vec<String>,
    bodies: BTreeSet<String>,
    /// The bodies only those steps make, where the open names those steps: it says nothing more of
    /// them ([`shown_new`]).
    made: BTreeSet<String>,
}

/// The steps of `saved` that had an error when it was saved.
fn failed_steps(saved: &SavedModel) -> impl Iterator<Item = u64> + '_ {
    let is = |f: &serde_json::Value, key: &str| f.get(key).and_then(serde_json::Value::as_bool) == Some(true);
    let steps = saved.records.get("features").and_then(serde_json::Value::as_array).into_iter().flatten();
    steps.filter(move |f| is(f, "errored") && !is(f, "skipped")).filter_map(|f| f.get("id").and_then(serde_json::Value::as_u64))
}

impl NowBuilt {
    /// Those of the design `s` just rebuilt, whose saved model is `saved` (its last state
    /// `saved_state`). A body lacks a step when the rebuild without the step gives another body
    /// than the rebuild with it: a body that differs for another reason alone is not one of them.
    fn find(s: &Session, saved: &SavedModel, saved_state: &ModelState) -> NowBuilt {
        if s.model.results.iter().any(|r| r.error.is_some()) {
            return NowBuilt::default();
        }
        // A step whose work reaches a body a link made is left to [`building_now`]: that body follows
        // its file and is never kept as saved, and what else the step did is shown with it (#41275).
        let rebuilt = s.model.state();
        let linked =
            |name: &String| [saved_state, &rebuilt].iter().any(|state| state.body(name).is_some_and(|body| linked_component(&s.doc, body).is_some()));
        let failed: BTreeSet<u64> = failed_steps(saved)
            .filter(|id| s.model.result(*id).is_some_and(|r| !r.skipped) && s.doc.feature(*id).is_some_and(|f| !f.suppressed))
            .filter(|id| !reached(&s.doc, &s.model, *id).iter().any(linked))
            // A step that works on a body the saved model lacks, a piece an earlier step makes in this
            // build only, is left as on `main`: that piece's own body is kept as saved, or follows its link.
            .filter(|id| !works_on_unsaved(&s.doc, &s.model, *id, &saved_before(saved, *id, saved_state)))
            .collect();
        if failed.is_empty() {
            return NowBuilt::default();
        }
        // No step fails now, so none has used a body up.
        let differing: Vec<String> =
            differing(saved_state, (&s.model, &rebuilt), &s.doc, &BTreeSet::new()).0.into_iter().map(|(body, _, _)| body.name.clone()).collect();
        if differing.is_empty() {
            return NowBuilt::default();
        }
        let mut doc = (*s.doc).clone();
        for id in &failed {
            if let Some(f) = doc.feature_mut(*id) {
                f.suppressed = true;
            }
        }
        let mut without = Session::with_model(s.doc.clone(), s.visibility.clone(), s.model.clone());
        without.set_doc(doc);
        without.refresh();
        let (without, with) = (without.model.state(), s.model.state());
        let lacks = |name: &String| match (without.body(name), with.body(name)) {
            (Some(before), after) => difference(before, after).is_some(),
            (None, after) => after.is_some(),
        };
        let steps = s.doc.features.iter().filter(|f| failed.contains(&f.id)).map(|f| f.name.clone()).collect();
        let bodies: BTreeSet<String> = differing.into_iter().filter(lacks).collect();
        // Only where the open names those steps, which it does for a body that lacks them: a body they
        // only add is otherwise said to be new, as any other.
        let made = if bodies.is_empty() {
            BTreeSet::new()
        } else {
            with.bodies.iter().filter(|body| without.body(&body.name).is_none()).map(|body| body.name.clone()).collect()
        };
        NowBuilt { steps, bodies, made }
    }

    /// What is said of `left`, the bodies shown as rebuilt; Undo gives `back` as they were saved.
    fn said(&self, left: &[LeftRebuilt], back: &BTreeSet<String>) -> String {
        let shown: Vec<String> = left
            .iter()
            .map(|left| match &left.why {
                Some(why) => format!("{} is shown as rebuilt ({why})", left.body),
                None => format!("{} is no longer a body of its own", left.body),
            })
            .collect();
        let lost: Vec<String> = left.iter().filter(|left| !back.contains(&left.body)).map(|left| left.body.clone()).collect();
        let undo = match (left, lost.as_slice()) {
            ([_], []) => "Undo shows it as it was saved".to_string(),
            (_, []) => "Undo shows them as they were saved".to_string(),
            (_, lost) => format!("the saved shape of {} could not be kept for Undo", listed(lost)),
        };
        format!(
            "{} failed when this design was saved and can be built in this version of SolidCraft, so {}; {undo}",
            listed(&self.steps),
            listed(&shown)
        )
    }
}

/// The last state `saved` keeps from before its step `feature`: `last`, its final state, where it
/// keeps none of them (a thinned file).
fn saved_before(saved: &SavedModel, feature: u64, last: &ModelState) -> Arc<ModelState> {
    let records = saved.records.get("features").and_then(serde_json::Value::as_array);
    let at = records.and_then(|steps| steps.iter().position(|f| f.get("id").and_then(serde_json::Value::as_u64) == Some(feature)));
    let states = saved.states_after().unwrap_or_default();
    at.and_then(|at| states.get(..at)?.iter().rev().find_map(Clone::clone)).unwrap_or_else(|| Arc::new(last.clone()))
}

/// Whether the step `feature` of `doc` changes or uses up, in the rebuild `model`, a body that the
/// saved state `saved` from before it does not have, as a Combine with a split piece only this
/// build makes.
fn works_on_unsaved(doc: &Document, model: &solidcraft_doc::Model, feature: u64, saved: &ModelState) -> bool {
    let (Some(f), Some(step)) = (doc.feature(feature), model.result(feature)) else { return false };
    let before = model.state_before(feature);
    let changed = changed_between(&before, &step.state);
    works_on(&f.kind, &before).into_iter().chain(changed).any(|name| before.body(&name).is_some() && saved.body(&name).is_none())
}

/// `a`, `a and b`, `a, b and c`.
fn listed(names: &[String]) -> String {
    match names {
        [most @ .., last] if !most.is_empty() => format!("{} and {last}", most.join(", ")),
        names => names.concat(),
    }
}

/// A body shown as rebuilt because a step it lacked builds now, and how it differs from the
/// saved one; `None` when the step used it up.
#[derive(Clone)]
struct LeftRebuilt {
    body: String,
    why: Option<String>,
}

/// What keeping the bodies of a saved model did.
#[derive(Default)]
struct Keeping {
    /// What to say.
    said: Vec<String>,
    /// The bodies kept as saved.
    bodies: BTreeSet<String>,
    /// The bodies shown as rebuilt because a step they lacked builds now.
    left: Vec<LeftRebuilt>,
    /// For a design edited meanwhile: the rebuilt bodies from before the edit, by base feature.
    first: BTreeMap<u64, ModelBody>,
    /// The bodies the design was saved without a step of that builds now.
    now_built: NowBuilt,
    /// The design with those kept as saved as well, for Undo to give.
    as_saved: Option<Document>,
    /// For a design edited meanwhile: the edited design before any body is kept ([`KeptDesign::before`]).
    before: Option<Arc<Document>>,
}

/// Keep the saved bodies of `s` with `keep`, all but those of `now_built`, which are shown as
/// rebuilt. The design `keep` makes with those kept as well is what Undo gives back.
fn keep_but_now_built(s: &mut Session, now_built: NowBuilt, keep: impl Fn(&mut Session, &NowBuilt) -> Keeping) -> Keeping {
    let every = (!now_built.bodies.is_empty()).then(|| {
        let mut on = Session::with_model(s.doc.clone(), s.visibility.clone(), s.model.clone());
        let kept = keep(&mut on, &NowBuilt::default());
        (kept.bodies, on.doc)
    });
    let mut kept = keep(s, &now_built);
    if let Some((bodies, doc)) = every.filter(|_| !kept.left.is_empty()) {
        kept.said.push(now_built.said(&kept.left, &bodies));
        kept.as_saved = kept.left.iter().any(|left| bodies.contains(&left.body)).then(|| (*doc).clone());
    }
    kept.now_built = now_built;
    kept
}

/// Make `as_saved`, the design with its saved bodies, what Undo gives.
fn push_as_saved(s: &mut Session, mut as_saved: Document) {
    as_saved.name.clone_from(&s.doc.name);
    let mut step = Snapshot::of(s, NOW_BUILT_LABEL);
    step.doc = Arc::new(as_saved);
    s.undo.push(step);
    s.trim_undo_history();
}

/// A free name for a newly built body that had taken `stolen`, a saved body's name.
fn allocate_fresh_body_name(stolen: &str, taken: impl Fn(&str) -> bool) -> String {
    if solidcraft_doc::is_counted_body_name(stolen) {
        return (1..100_002usize).map(|i| format!("Body{i}")).find(|c| !taken(c)).unwrap_or_else(|| "Body1".into());
    }
    let base = solidcraft_doc::disambiguated_body_name_base(stolen).unwrap_or(stolen);
    solidcraft_doc::copy_name(base, taken)
}

/// Give rebuilt bodies that came out the same shape and place as saved ones, under other names
/// (for instance because a step now makes an extra body, #40742), their saved names back on the
/// feature that makes them so they stay parametric instead of being frozen as fixed copies.
/// Any newly built body that had taken a saved body's name is moved to a fresh free name, so
/// [`keep_bodies`] leaves it out while Undo restores the raw rebuild.
fn restore_shifted_body_names(s: &mut Session, saved: &SavedModel, saved_state: &ModelState) {
    let built = saved.built_features();
    let rebuilt = s.model.state();
    let spent = all_used_up(&s.doc, refused_ids(&s.model.results, &built), saved_state, &rebuilt);
    if differing(saved_state, (&s.model, &rebuilt), &s.doc, &spent).0.is_empty() {
        return;
    }
    let states = saved.states_after().ok().unwrap_or_default();
    let mut saved_after: BTreeMap<u64, Arc<ModelState>> = BTreeMap::new();
    if let Some(records) = saved.records.get("features").and_then(serde_json::Value::as_array) {
        for (record, state) in records.iter().zip(states) {
            if let (Some(id), Some(state)) = (record.get("id").and_then(serde_json::Value::as_u64), state) {
                saved_after.insert(id, state);
            }
        }
    }
    let mut all_saved_names: BTreeSet<String> = saved_state.bodies.iter().map(|b| b.name.clone()).collect();
    for state in saved_after.values() {
        all_saved_names.extend(state.bodies.iter().map(|b| b.name.clone()));
    }
    let mut used_names: BTreeSet<String> = all_saved_names.clone();
    used_names.extend(saved_state.reserved_body_names.iter().cloned());

    let clean = !s.document_differs();
    let working_before_all = super::working_features(s);
    let mut before_snap: Option<Snapshot> = None;
    let mut any_changed = false;
    let feature_ids: Vec<u64> = s.doc.features.iter().map(|f| f.id).collect();

    for f_id in feature_ids {
        if !built.contains(&f_id) {
            continue;
        }
        let Some(f) = s.doc.feature(f_id) else { continue };
        if matches!(f.kind, FeatureKind::Import { .. } | FeatureKind::FrameMember { .. } | FeatureKind::Split { .. }) {
            continue;
        }
        let Some(r) = s.model.result(f_id).filter(|r| r.error.is_none() && !r.skipped && !r.stale && !r.is_unkept()) else {
            continue;
        };
        let state_after = r.state.clone();
        let layout = state_after.pattern_body_layout(f_id).cloned();
        let left_out = state_after.pattern_left_out(f_id).to_vec();
        let now_made: Vec<&ModelBody> = state_after.bodies.iter().filter(|b| b.feature == f_id && !b.kept_removed).collect();
        if now_made.is_empty()
            || now_made.iter().any(|b| b.split_from.is_some() || linked_component(&s.doc, b).is_some())
            || f.pieces_touch(now_made.len(), layout.as_ref())
        {
            continue;
        }
        let was_state = saved_after.get(&f_id).map_or(saved_state, Arc::as_ref);
        let was_made: Vec<&ModelBody> = was_state.bodies.iter().filter(|b| b.feature == f_id && !b.kept_removed && b.split_from.is_none()).collect();
        // Only restore shifted names when this step built at least as many bodies as saved (an
        // extra body moved names on, or pieces changed order). When a step builds fewer bodies,
        // the missing saved bodies must stay paired with a rebuilt one for `timeline.use_rebuilt`.
        if was_made.is_empty() || now_made.len() < was_made.len() {
            continue;
        }

        // Pass 1: exact name and geometry match.
        let mut matched_was: Vec<Option<usize>> = vec![None; now_made.len()];
        let mut was_used = vec![false; was_made.len()];
        for (slot, nb) in matched_was.iter_mut().zip(&now_made) {
            if let Some(wi) = was_made.iter().zip(&was_used).position(|(wb, &used)| !used && wb.name == nb.name && difference(wb, Some(nb)).is_none())
            {
                *slot = Some(wi);
                if let Some(flag) = was_used.get_mut(wi) {
                    *flag = true;
                }
            }
        }
        // Pass 2: same geometry under another name (shifted or reordered).
        let mut shifted_any = false;
        for (slot, nb) in matched_was.iter_mut().zip(&now_made) {
            if slot.is_some() {
                continue;
            }
            if let Some(wi) = was_made.iter().zip(&was_used).position(|(wb, &used)| !used && difference(wb, Some(nb)).is_none()) {
                *slot = Some(wi);
                if let Some(flag) = was_used.get_mut(wi) {
                    *flag = true;
                }
                shifted_any = true;
            }
        }
        // Saved bodies of this feature that did not match (for instance, one whose shape changed).
        let unmatched_was_names: BTreeSet<&str> =
            was_made.iter().zip(&was_used).filter(|&(_, &used)| !used).map(|(wb, _)| wb.name.as_str()).collect();
        // A newly made body of this feature may have taken the saved name of a later feature's body
        // (for instance Extrude taking the name of a mirrored, patterned or moved copy).
        let stole_later = matched_was
            .iter()
            .zip(&now_made)
            .any(|(matched, nb)| matched.is_none() && !unmatched_was_names.contains(nb.name.as_str()) && all_saved_names.contains(&nb.name));
        if !shifted_any && !stole_later {
            continue;
        }

        // Pass 3: build the desired name for every output slot of this feature.
        let mut desired: Vec<String> = vec![String::new(); now_made.len()];
        let mut chosen: BTreeSet<String> = BTreeSet::new();
        for (slot, matched) in desired.iter_mut().zip(&matched_was) {
            if let Some(wi) = *matched
                && let Some(wb) = was_made.get(wi)
            {
                *slot = wb.name.clone();
                chosen.insert(wb.name.clone());
            }
        }
        let before_state = s.model.state_before(f_id);
        // Reserve non-conflicting unmatched outputs before allocating fresh names for displaced
        // ones, so a displaced body never steals a sibling output's free name.
        for ((slot, matched), nb) in desired.iter_mut().zip(&matched_was).zip(&now_made) {
            if matched.is_some() {
                continue;
            }
            let keep_own = (unmatched_was_names.contains(nb.name.as_str()) || !all_saved_names.contains(&nb.name))
                && !chosen.contains(&nb.name)
                && before_state.body(&nb.name).is_none();
            if keep_own {
                chosen.insert(nb.name.clone());
                *slot = nb.name.clone();
            }
        }
        let mut feature_displaced: Vec<String> = Vec::new();
        for ((slot, matched), nb) in desired.iter_mut().zip(&matched_was).zip(&now_made) {
            if matched.is_some() || !slot.is_empty() {
                continue;
            }
            let taken = |c: &str| used_names.contains(c) || chosen.contains(c) || before_state.body(c).is_some();
            let fresh = allocate_fresh_body_name(&nb.name, taken);
            feature_displaced.push(fresh.clone());
            chosen.insert(fresh.clone());
            *slot = fresh;
        }
        if now_made.iter().zip(&desired).all(|(nb, want)| nb.name == *want) {
            continue;
        }

        let prev_doc = s.doc.clone();
        let mut doc: Document = (*s.doc).clone();
        let Some(f_mut) = doc.feature_mut(f_id) else { continue };
        let old_requested = f_mut.requested_body_names.clone();
        f_mut.pin_body_names(&desired, &left_out, layout.as_ref());
        if !old_requested.is_empty() {
            let slots = f_mut
                .pattern_pins(&desired, &left_out, layout.as_ref())
                .map_or_else(|| f_mut.body_name_slots_left_out(desired.len(), &left_out), |(_, slots)| slots);
            let old_req_set: BTreeSet<&str> = old_requested.iter().map(String::as_str).filter(|n| !n.is_empty()).collect();
            for (((slot, name), matched), nb) in slots.iter().zip(&desired).zip(&matched_was).zip(&now_made) {
                if matched.is_some() {
                    if old_req_set.contains(name.as_str()) {
                        f_mut.set_requested_body_name(*slot, name);
                    } else if nb.name != *name {
                        f_mut.set_requested_body_name(*slot, "");
                    }
                } else if feature_displaced.iter().any(|d| d == name) {
                    f_mut.set_requested_body_name(*slot, "");
                }
            }
        }

        before_snap.get_or_insert_with(|| Snapshot::of(s, LABEL));
        s.set_doc(doc);
        s.refresh();

        let ok = s.model.result(f_id).filter(|r| r.error.is_none() && !r.skipped).is_some_and(|r| {
            matched_was.iter().zip(&desired).all(|(matched, want)| match *matched {
                Some(wi) => was_made.get(wi).is_some_and(|wb| difference(wb, r.state.body(want)).is_none()),
                None => true,
            })
        });
        if ok {
            any_changed = true;
            used_names.extend(feature_displaced);
        } else {
            s.set_doc((*prev_doc).clone());
            s.refresh();
        }
    }

    let Some(before) = before_snap.filter(|_| any_changed) else {
        return;
    };
    if !super::newly_failing_features(s, &working_before_all).is_empty() {
        s.set_doc((*before.doc).clone());
        s.refresh();
        return;
    }
    if s.read_only && clean {
        s.saved = s.doc.clone();
        s.forget_dirty_answer();
    }
    s.undo.push(before);
    s.trim_undo_history();
}

/// The bodies of `rebuilt`, the rebuild of `doc`, that the saved model `saved` does not have. One that
/// a step of `refused` had used up is not one of them: it is there because that step fails now, and
/// that is said ([`keep_bodies`]).
fn new_bodies(doc: &Document, refused: &BTreeSet<u64>, saved: &ModelState, rebuilt: &ModelState) -> Vec<String> {
    let used = all_used_up(doc, refused.iter().copied(), saved, rebuilt);
    rebuilt.bodies.iter().map(|body| &body.name).filter(|name| saved.body(name).is_none() && !used.contains(*name)).cloned().collect()
}

/// The volume of the body `name` of `rebuilt` as it is put behind its name, where it has one.
fn said_size(name: &str, rebuilt: &ModelState) -> String {
    match rebuilt.body(name).and_then(volume).filter(|v| *v > 0.0) {
        Some(v) if v < 0.001 => " (less than 0.001 mm³)".into(),
        Some(v) => format!(" ({v:.3} mm³)"),
        None => String::new(),
    }
}

/// A step with just one output still makes the saved body when an earlier step has
/// taken its name. The fallback BodyN is new, the body isn't (#41946).
fn displaced_name<'a>(name: &str, saved: &'a ModelState, rebuilt: &ModelState) -> Option<&'a str> {
    let maker = rebuilt.body(name)?.feature;
    let mut was = saved.bodies.iter().filter(|b| b.feature == maker);
    let old = was.next()?;
    if was.next().is_some() || rebuilt.bodies.iter().any(|b| b.feature == maker && b.name != name) {
        return None;
    }
    (rebuilt.body(&old.name)?.feature != maker).then_some(&old.name)
}

/// What is said of each of the bodies `new` of `rebuilt` ([`new_bodies`]) that the design `s` still
/// shows, under the name `now_called` gives: a piece of a body kept as it was saved is gone with it.
fn shown_new(new: &[String], saved: &ModelState, rebuilt: &ModelState, s: &Session, now_called: impl Fn(&str) -> String) -> Vec<String> {
    let now = s.model.state();
    new.iter()
        .filter(|name| now.body(&now_called(name)).is_some())
        .map(|name| {
            if let Some(was) = displaced_name(name, saved, rebuilt) {
                return format!("{} was saved as {was}. Another body now has that name", now_called(name));
            }
            format!(
                "{}{} was not in the design when it was saved: this version of SolidCraft builds it from the same steps. It is shown; if it should not be there, remove it",
                now_called(name),
                said_size(name, rebuilt)
            )
        })
        .collect()
}

/// A step that built when the design was saved and fails now.
struct Refused {
    feature: u64,
    name: String,
    error: String,
}

/// The steps of the rebuild `results` that fail, of those the saved model built (`built`).
fn refused_steps(results: &[solidcraft_doc::FeatureResult], built: &BTreeSet<u64>) -> Vec<Refused> {
    results
        .iter()
        .filter(|r| !r.skipped && built.contains(&r.id))
        .filter_map(|r| Some(Refused { feature: r.id, name: r.name.clone(), error: r.error.clone()? }))
        .collect()
}

/// The features of those steps.
fn refused_ids(results: &[solidcraft_doc::FeatureResult], built: &BTreeSet<u64>) -> BTreeSet<u64> {
    refused_steps(results, built).iter().map(|step| step.feature).collect()
}

/// A step whose new work is shown with a linked body.
struct BuildsNow {
    name: String,
    /// The additional bodies, empty for a step that failed when saved.
    extra: Vec<String>,
    /// The bodies it changed, made or used up, and those that show its work since ([`reached`]).
    bodies: BTreeSet<String>,
    /// Bodies kept for later work, and whether that work is known from saved states.
    stay: BTreeMap<String, bool>,
}

/// What a step that the saved model built worked on then, where the rebuild has not that work.
struct WorkedOn {
    /// Its place in the timeline.
    at: usize,
    /// The bodies, as they are called now.
    bodies: BTreeSet<String>,
    /// With a missing state we only know what the step could have worked on.
    known: bool,
}

/// `f` and the steps it repeats: a Pattern or Mirror changes the bodies those work on.
fn with_sources<'a>(doc: &'a Document, f: &'a solidcraft_doc::Feature) -> Vec<&'a solidcraft_doc::Feature> {
    let mut steps = vec![f];
    let mut at = 0;
    while let Some(step) = steps.get(at).copied() {
        if let FeatureKind::Pattern { features, .. } | FeatureKind::Mirror { features, .. } = &step.kind {
            for source in features.iter().filter_map(|id| doc.feature(id.0)) {
                if !steps.iter().any(|s| s.id == source.id) {
                    steps.push(source);
                }
            }
        }
        at += 1;
    }
    steps
}

/// The steps of `opened` that `built` records, with the bodies each worked on whose work is missing in
/// `model`, the rebuild. Of a step that fails now those are the bodies it takes by name and those it
/// changed, made or used up. Of one that still builds they are those it changed, made or used up then
/// and not now: a Cut with no target picked goes on without a body that is no longer there.
/// `now_called` is the name a body has now.
fn worked_on(
    opened: &Document,
    saved: &SavedModel,
    built: &BTreeSet<u64>,
    after: &[Option<Arc<ModelState>>],
    following: &BTreeMap<u64, (usize, &ModelState)>,
    model: &solidcraft_doc::Model,
    now_called: &dyn Fn(&str) -> String,
) -> Vec<WorkedOn> {
    // The writer omits feature_bodies on states where the makers alone suffice.
    // Look across the file before falling back to pre-0.68 behaviour.
    let records_changes = saved
        .records
        .get("states")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|states| states.iter().any(|state| state.get("feature_bodies").is_some()));
    let mut before = Some(Arc::new(ModelState::default()));
    let mut found = Vec::new();
    for (at, f) in opened.features.iter().enumerate().filter(|(_, f)| built.contains(&f.id)) {
        let now = after.get(at).cloned().flatten();
        let states = std::mem::replace(&mut before, now.clone()).zip(now);
        let Some(result) = model.result(f.id) else { continue };
        let known = states.is_some();
        let names = if let Some((before, after)) = states {
            let mut changed = changed_between(&before, &after);
            if result.error.is_some() {
                changed.extend(works_on(&f.kind, &before));
            }
            changed
        } else {
            // Include explicit inputs too: the step may have used one up.
            let mut possible: BTreeSet<_> = f.kind.input_bodies().into_iter().collect();
            possible.extend(f.participants.iter().cloned());
            if let Some(&(_, state)) = following.get(&f.id) {
                // Without either record an unscoped boolean may have changed
                // any saved body, even one the rebuild has already used up.
                if !records_changes {
                    for step in with_sources(opened, f) {
                        possible.extend(step.kind.input_bodies());
                        possible.extend(step.participants.iter().cloned());
                        if step.has_implicit_boolean_targets() || step.has_unscoped_modifier_targets() {
                            possible.extend(state.bodies.iter().map(|b| b.name.clone()));
                        }
                    }
                }
                let modified = state.feature_body_names(f.id).into_iter().filter(|name| state.body(name).is_some_and(|b| b.feature != f.id));
                possible.extend(modified.map(str::to_string));
                for id in f.feature_body_ids() {
                    possible.extend(state.feature_body_names(id.0).into_iter().map(str::to_string));
                }
            }
            possible
        };
        let mut bodies: BTreeSet<_> = names.iter().map(|name| now_called(name)).collect();
        if result.error.is_none() {
            let changes = changed_between(&model.state_before(f.id), &result.state);
            bodies.retain(|name| !changes.contains(name));
        }
        found.push(WorkedOn { at, bodies, known });
    }
    found
}

/// The bodies that are only in one of the two states or have another shape in the other.
fn changed_between(before: &ModelState, after: &ModelState) -> BTreeSet<String> {
    let changed = before.bodies.iter().filter(|b| after.body(&b.name).is_none_or(|now| !now.body.same_shape(&b.body)));
    changed.chain(after.bodies.iter().filter(|b| before.body(&b.name).is_none())).map(|b| b.name.clone()).collect()
}

/// The steps of `doc`, whose rebuild is `model`, that build now or make more bodies than in `saved`,
/// and whose work one of the bodies `shown`, shown as rebuilt, has in it. What else such a step
/// reached is shown as rebuilt too, so a further step that reached that is one of them.
///
/// Not so a body that a later step had worked on when the design was saved, where the rebuild has not
/// that work ([`worked_on`]): the body stays as saved. One of a link (`linked`) can't stay, and
/// one the step itself changes is where the body it used up went.
fn building_now(
    doc: &Document,
    opened: &Document,
    model: &solidcraft_doc::Model,
    (saved, final_state): (&SavedModel, &ModelState),
    shown: &BTreeSet<String>,
    linked: &dyn Fn(&str) -> bool,
) -> Vec<BuildsNow> {
    if doc.links.is_empty() {
        return Vec::new();
    }
    let built = saved.built_features();
    let after = saved.states_after().unwrap_or_default();
    let renames = opened.body_renames_to(doc);
    let now_called = |name: &str| renames.get(name).cloned().unwrap_or_else(|| name.to_string());
    // The first saved state at or after each step. A thinned file may have only the
    // final one (#3220). A later box can have a piece's name but never its maker.
    let states: BTreeMap<_, _> = opened.features.iter().zip(&after).filter_map(|(f, state)| Some((f.id, state.as_deref()?))).collect();
    let mut next = (model.results.len(), final_state);
    let mut following = BTreeMap::new();
    for (at, r) in model.results.iter().enumerate().rev() {
        if let Some(&state) = states.get(&r.id) {
            next = (at + 1, state);
        }
        following.insert(r.id, next);
    }
    let additional = |at: usize, r: &solidcraft_doc::FeatureResult| {
        let &(end, then) = following.get(&r.id)?;
        let made = |b: &&ModelBody| b.feature == r.id;
        let was = then.bodies.iter().filter(made);
        let now = r.state.bodies.iter().filter(made);
        let count = now.clone().count();
        if count <= was.clone().count() {
            return None;
        }
        let mut names: BTreeSet<_> = was.map(|b| now_called(&b.name)).collect();
        if end > at + 1 {
            // A Join may already have used the piece up by then. Count it among the
            // saved outputs only if that step also built when saved (#41946).
            let later = model.results.get(at + 1..end)?;
            for b in now.clone() {
                // A step may fail now, or leave part of a piece it used up when
                // saved. If a box reused the name, only steps before that box
                // could have worked on the piece. Use timeline order, not ids.
                let owner = then.body(&b.name).map(|body| body.feature);
                let took = |s: &solidcraft_doc::FeatureResult| {
                    built.contains(&s.id)
                        && owner != Some(r.id)
                        && (opened.feature(s.id).is_some_and(|f| works_on(&f.kind, &model.state_before(s.id)).contains(&b.name))
                            || (s.error.is_none() && changed_between(&model.state_before(s.id), &s.state).contains(&b.name)))
                };
                let consumed = later
                    .iter()
                    .take_while(|s| Some(s.id) != owner)
                    .filter(|s| !s.skipped)
                    .find(|s| took(s) || (s.error.is_none() && s.state.body(&b.name).is_none_or(|v| v.feature != r.id)));
                if consumed.is_some_and(|s| built.contains(&s.id)) {
                    names.insert(b.name.clone());
                }
            }
        }
        (count > names.len()).then(|| now.filter(|b| !names.contains(&b.name)).map(|b| b.name.clone()).collect())
    };
    let steps: Vec<_> = model
        .results
        .iter()
        .enumerate()
        .filter(|(_, r)| !r.skipped && r.error.is_none())
        .filter_map(|(at, r)| {
            let extra = if built.contains(&r.id) { additional(at, r)? } else { Vec::new() };
            // One edited since the design opened builds for the edit.
            let f = opened.feature(r.id)?;
            (doc.feature(r.id) == Some(f)).then(|| (r, extra, reached(doc, model, r.id)))
        })
        .filter(|(_, _, bodies)| !bodies.is_empty())
        .collect();
    if steps.is_empty() || (shown.is_empty() && steps.iter().all(|(_, extra, _)| extra.is_empty())) {
        return Vec::new();
    }
    let worked = worked_on(opened, saved, &built, &after, &following, model, &now_called);
    let now = model.state();
    let stay_as_saved = |step: u64, bodies: &BTreeSet<String>| -> BTreeMap<String, bool> {
        let Some(place) = opened.features.iter().position(|f| f.id == step) else { return BTreeMap::new() };
        let own = model.result(step).map(|r| changed_between(&model.state_before(step), &r.state)).unwrap_or_default();
        let stays = |name: &String| {
            if linked(name) || (now.body(name).is_some() && own.contains(name)) {
                return None;
            }
            let known = worked.iter().filter(|w| w.at > place && w.bodies.contains(name)).map(|w| w.known).max()?;
            Some((name.clone(), known))
        };
        bodies.iter().filter_map(stays).collect()
    };
    let mut others: Vec<BuildsNow> =
        steps.into_iter().map(|(r, extra, bodies)| BuildsNow { name: r.name.clone(), extra, stay: stay_as_saved(r.id, &bodies), bodies }).collect();
    for step in &mut others {
        step.bodies.retain(|name| !step.stay.contains_key(name));
    }
    let mut shown = shown.clone();
    let mut found = Vec::new();
    // The piece that kept the link's name can match exactly even when the other
    // side of the split gained a piece. It then isn't among the differences.
    let more_of_link = |step: &BuildsNow| !step.extra.is_empty() && step.bodies.iter().any(|name| linked(name));
    while let Some(at) = others.iter().position(|step| !step.bodies.is_disjoint(&shown) || more_of_link(step)) {
        let step = others.remove(at);
        shown.extend(step.bodies.iter().cloned());
        found.push(step);
    }
    found
}

/// The bodies the step `feature` of `doc` changed, made or used up in the rebuild `model`, and those
/// that have its work in them since: what a later Combine works on with one of them, and what a
/// later step makes of one or uses up with it. A body such a step only changes beside it, as a Move
/// of several does, has none of it.
fn reached(doc: &Document, model: &solidcraft_doc::Model, feature: u64) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for step in model.results.iter().skip_while(|r| r.id != feature).filter(|r| !r.skipped && r.error.is_none()) {
        let (before, after) = (model.state_before(step.id), &step.state);
        if step.id == feature {
            found.extend(changed_between(&before, after));
            continue;
        }
        let Some(f) = doc.feature(step.id) else { continue };
        if !works_on(&f.kind, &before).iter().any(|name| found.contains(name)) {
            continue;
        }
        let both = |name: &String| before.body(name).is_some() && after.body(name).is_some();
        let combine = matches!(f.kind, FeatureKind::Combine { .. });
        found.extend(changed_between(&before, after).into_iter().filter(|name| combine || !both(name)));
    }
    found
}

/// The bodies a step of kind `kind` works on in `state`, by name or by the features that made them.
pub(super) fn works_on(kind: &FeatureKind, state: &ModelState) -> Vec<String> {
    let mut names = kind.input_bodies();
    if let FeatureKind::Combine { tool_features: by, .. }
    | FeatureKind::BoundaryFill { tool_features: by, .. }
    | FeatureKind::Stitch { body_features: by, .. } = kind
    {
        names.extend(by.iter().flat_map(|id| state.feature_body_names(id.0)).map(str::to_string));
    }
    names
}

/// What is said of the step `step`, which builds now: `linked` are the bodies of linked components
/// it reached, each with its component, `gone` the saved bodies the rebuild has no more because of
/// it, and `as_rebuilt` the others shown as rebuilt with it; `kept` are those that stay as saved.
fn builds_now(step: &BuildsNow, linked: &[(String, String)], gone: &[String], as_rebuilt: &[String], kept: &[String]) -> String {
    let mut said = if step.extra.is_empty() {
        format!("{} failed when this design was saved and builds in this version of SolidCraft", step.name)
    } else {
        format!("{} makes more bodies than when this design was saved, including {}", step.name, step.extra.join(", "))
    };
    if let Some((body, component)) = linked.iter().find(|(body, _)| step.bodies.contains(body)) {
        said += &format!(". Its work shows on {body}, which follows the file of the linked component {component}");
        if kept.is_empty() && step.extra.is_empty() {
            said += ", so all of what it does is shown";
        }
    }
    if !gone.is_empty() {
        said += &format!(". Used up by it now, and not kept as saved: {}", gone.join(", "));
    }
    if !as_rebuilt.is_empty() {
        said += &format!(". Shown as rebuilt with it, not kept as saved: {}", as_rebuilt.join(", "));
    }
    if !kept.is_empty() {
        if kept.iter().any(|name| step.stay.get(name) == Some(&false)) {
            said += &format!(". Kept as saved because the file lacks the intermediate states needed to check later work on {}", kept.join(", "));
        } else {
            said += &format!(". Not shown as rebuilt with it, because later steps had worked on it when the design was saved: {}", kept.join(", "));
        }
        if !step.extra.is_empty() {
            said += &format!(". The saved shape omits the work done with {}. Undo Keep Saved Model to see the rebuild", step.extra.join(", "));
        }
    }
    said
}

/// What is said of a step that built when the design was saved and fails now.
fn no_longer_builds(step: &Refused) -> String {
    format!("{} built when this design was saved and no longer builds in this version of SolidCraft: {}", step.name, step.error)
}

/// The bodies of `rebuilt` that the saved model `saved` shows the step `feature` used up: those
/// it works on, by name or by the features that made them, that the saved model does not have,
/// and the pieces split from them since.
fn used_up(doc: &Document, feature: u64, saved: &ModelState, rebuilt: &ModelState) -> BTreeSet<String> {
    let Some(f) = doc.feature(feature) else { return BTreeSet::new() };
    let mut used: BTreeSet<String> =
        works_on(&f.kind, rebuilt).into_iter().filter(|name| saved.body(name).is_none() && rebuilt.body(name).is_some()).collect();
    add_split_pieces(&mut used, saved, rebuilt);
    used
}

/// The bodies of `rebuilt` that any of the failing `steps` had used up ([`used_up`]).
fn all_used_up(doc: &Document, steps: impl IntoIterator<Item = u64>, saved: &ModelState, rebuilt: &ModelState) -> BTreeSet<String> {
    steps.into_iter().flat_map(|step| used_up(doc, step, saved, rebuilt)).collect()
}

/// Add to `removed` the pieces the rebuild separated from them: those of `rebuilt` split from one
/// of them, or from such a piece, that the saved model does not have.
fn add_split_pieces(removed: &mut BTreeSet<String>, saved: &ModelState, rebuilt: &ModelState) {
    for _ in 0..rebuilt.bodies.len() {
        let mut changed = false;
        for piece in &rebuilt.bodies {
            if saved.body(&piece.name).is_none() && piece.split_from.as_ref().is_some_and(|parent| removed.contains(parent)) {
                changed |= removed.insert(piece.name.clone());
            }
        }
        if !changed {
            break;
        }
    }
}

/// How the notice of a kept body calls it: by its name, with the Midsurface that made it in the
/// saved model where one did (#39192).
fn said_of(doc: &Document, saved: &ModelState, name: &str) -> String {
    let maker = saved.body(name).and_then(|body| doc.feature(body.feature));
    match maker.filter(|f| matches!(f.kind, FeatureKind::SurfaceMidsurface { .. })) {
        Some(f) => format!("{name}, the midsurface of {},", f.name),
        None => name.to_string(),
    }
}

/// `name`, or a copy of it when a feature of `doc` has it.
fn free_name(doc: &Document, name: String) -> String {
    let taken = |n: &str| doc.features.iter().any(|f| f.name == n);
    if taken(&name) { solidcraft_doc::copy_name(&name, taken) } else { name }
}

/// An edit made while the design was rebuilt beside the window: what that rebuild, of the design
/// as it opened, found different.
struct Early {
    saved: Arc<SavedModel>,
    opened: Arc<Document>,
    /// The model as rebuilt before the edit: every step, and what it ends with.
    model: solidcraft_doc::Model,
    rebuilt: Arc<ModelState>,
    /// The bodies of it that came out differently: name and how.
    bodies: Vec<(String, String)>,
    /// Those the design was saved without a step of that builds now.
    now_built: NowBuilt,
    /// The steps the saved model built that failed in it ([`refused_steps`]).
    refused: BTreeSet<u64>,
    /// The bodies of it the saved model does not have ([`new_bodies`]).
    new: Vec<String>,
}

/// What [`keep_bodies`] keeps of a design edited since it opened.
struct BeforeEdit<'a> {
    /// The bodies a rebuild before the edit found different (with how), as they are called now.
    bodies: &'a [(String, String)],
    /// The bodies a failing step had used up that are not taken away ([`keep_edited`]).
    stay: BTreeSet<String>,
    /// The bodies that came out differently and that the edit changed: shown as the edit leaves them.
    changed: BTreeSet<String>,
}

/// What is said of the body `body`, which came out differently (`why`) and is shown as rebuilt
/// because the design was edited before that was known.
fn edited_before_known(body: &str, why: &str) -> String {
    format!(
        "{body} came out differently when this version of SolidCraft rebuilt the design ({why}). The design was edited before that was known, so {body} is shown as rebuilt; to see it as it was saved, open the file again before saving over it"
    )
}

/// The body `name`, the bodies its step makes besides ([`more_bodies`]), and the bodies of `rebuilt`
/// that `saved` has in it and not on their own: the pieces separated from it, and a body a join made
/// part of it when the design was saved and no longer does (#34448), which lies wholly in the saved
/// `name`, with its pieces. The bodies in `spent`, which a failing step had used up, are for that
/// step to take away ([`keep_bodies`]).
fn with_pieces(saved: &ModelState, rebuilt: &ModelState, name: &str, spent: &BTreeSet<String>) -> BTreeSet<String> {
    let mut names = BTreeSet::from([name.to_string()]);
    names.extend(saved.body(name).into_iter().flat_map(|body| more_bodies(saved, rebuilt, body, spent)));
    add_split_pieces(&mut names, saved, rebuilt);
    if let Some(whole) = saved.body(name) {
        for body in &rebuilt.bodies {
            let new = saved.body(&body.name).is_none() && !spent.contains(&body.name) && !names.contains(&body.name);
            if new && lies_in(&body.body, &whole.body) {
                names.insert(body.name.clone());
            }
        }
        add_split_pieces(&mut names, saved, rebuilt);
    }
    names
}

/// The bodies of `rebuilt` that `saved` does not have and whose material a saved body holds, each
/// with that body: kept as it was saved, it takes them away with it. `built` are the steps of `doc`
/// the saved model built. They are:
/// - the pieces a Split Body refused when the design was saved, or giving more pieces now, makes of a
///   saved body, or of one joined into a saved body since. The pieces of a body that a kept one only
///   cuts are that body's;
/// - what a later step separates or copies from such a piece: that step had no body to work on;
/// - a copy a step built then too, called otherwise now because a piece has its name;
/// - a body a step built then too makes now and that lies in one of the bodies `differing` from their
///   rebuild, or would had it been moved with it ([`moved_with`]): that step parts the body now.
///   Where it lies says whose it is, since the pieces of one body are named after another where it
///   was parted before, and after none by a join (#38620).
fn made_of_saved(
    doc: &Document,
    built: &BTreeSet<u64>,
    saved: &ModelState,
    rebuilt: &ModelState,
    differing: &[&ModelBody],
) -> BTreeMap<String, String> {
    let mut held: BTreeMap<&str, &str> = saved.bodies.iter().map(|body| (body.name.as_str(), body.name.as_str())).collect();
    for step in doc.features.iter().rev().filter(|step| built.contains(&step.id)) {
        if let FeatureKind::Combine { target, tools, .. } = &step.kind
            && let Some(holder) = held.get(target.0.as_str()).copied()
        {
            for tool in tools {
                held.entry(&tool.0).or_insert(holder);
            }
        }
    }
    let new: Vec<&ModelBody> = rebuilt.bodies.iter().filter(|body| saved.body(&body.name).is_none()).collect();
    // A piece that took the name of another body of the saved model, which is kept.
    let is_a_piece = |name: &str| match (saved.body(name), rebuilt.body(name)) {
        (Some(then), Some(now)) => then.feature != now.feature && !built.contains(&now.feature),
        _ => false,
    };
    let mut found: BTreeMap<String, String> = BTreeMap::new();
    loop {
        let from = |name: &str| found.get(name).cloned().or_else(|| saved.body(name).map(|body| body.name.clone()));
        let holder = |body: &ModelBody| -> Option<String> {
            if let Some(parent) = &body.split_from {
                return from(parent).or_else(|| held.get(parent.as_str()).map(|name| (*name).to_string()));
            }
            let step = doc.feature(body.feature)?;
            match &step.kind {
                FeatureKind::Split { body: whole, .. } => {
                    from(&whole.0).or_else(|| held.get(whole.0.as_str()).filter(|_| !built.contains(&step.id)).map(|name| (*name).to_string()))
                }
                _ if built.contains(&step.id) => {
                    let of_step = |b: &&ModelBody| b.feature == step.id && b.split_from.is_none();
                    let at = new.iter().copied().filter(of_step).position(|b| b.name == body.name)?;
                    let renamed = |b: &&ModelBody| rebuilt.body(&b.name).is_some_and(|now| now.feature != step.id);
                    saved.bodies.iter().filter(of_step).filter(renamed).nth(at).map(|b| b.name.clone())
                }
                kind => kind.input_bodies().iter().find_map(|name| found.get(name).cloned().or_else(|| is_a_piece(name).then(|| name.clone()))),
            }
        };
        let more: Vec<_> =
            new.iter().filter(|body| !found.contains_key(&body.name)).filter_map(|body| Some((body.name.clone(), holder(body)?))).collect();
        if more.is_empty() {
            break;
        }
        found.extend(more);
    }
    for body in new.iter().filter(|body| built.contains(&body.feature)) {
        let holds = |whole: &&&ModelBody| {
            let Some(there) = moved_with(body, rebuilt.body(&whole.name).unwrap_or(whole)) else { return false };
            lies_in(&there, &whole.body) && solidcraft_kernel::interiors_disjoint(&there, &whole.body) != Some(true)
        };
        // The one it was found to be of, where that holds it too.
        let mut held_by = differing.iter().filter(holds);
        let Some(first) = held_by.next() else { continue };
        if !found.get(&body.name).is_some_and(|name| first.name == *name || held_by.any(|whole| whole.name == *name)) {
            found.insert(body.name.clone(), first.name.clone());
        }
    }
    found
}

/// `piece` where it would be had each Move made of `whole` since moved it too: a Move names the
/// bodies it moves, and the one that moved the saved whole leaves a piece the rebuild parts from it
/// where it was. `None` where it can't be moved.
fn moved_with(piece: &ModelBody, whole: &ModelBody) -> Option<solidcraft_kernel::Body> {
    let (from, to) = (piece.support_frame(), whole.support_frame());
    if from == to {
        return Some(piece.body.clone());
    }
    let since = solidcraft_doc::mat_mul(&to, &solidcraft_doc::mat_inverse(&from)?);
    solidcraft_kernel::transform_matrix(&piece.body, since).ok()
}

/// How much of a rebuilt body's material a saved one has.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Held {
    /// None: they are apart, or only touch.
    Nothing,
    /// Some of it, or it could not be worked out.
    Part,
    Whole,
}

/// How much of `piece`, a body of the rebuild `rebuilt` of `doc`, the saved body `saved` has: where
/// the piece is in the assembly or, for one split off that body, where it would be had each Move of
/// the body moved it too (a Move names the bodies it moves, as [`moved_with`] says).
fn held_by(doc: &Document, piece: &ModelBody, saved: &ModelBody, rebuilt: &ModelState) -> Held {
    let Some(places) = places_of(doc, piece, saved, rebuilt) else { return Held::Part };
    let solid = [piece, saved].iter().all(|body| !body.sheet && !body.body.is_mesh() && !body.body.is_surface());
    places.iter().map(|there| share_held(there, &saved.body, solid)).max().unwrap_or(Held::Part)
}

/// The places [`held_by`] looks at, in the frame of `saved`: by its component's first placement,
/// where that has several. `None` where one can't be worked out.
fn places_of(doc: &Document, piece: &ModelBody, saved: &ModelBody, rebuilt: &ModelState) -> Option<Vec<solidcraft_kernel::Body>> {
    use solidcraft_doc::{is_identity, mat_inverse, mat_mul};
    let frame = |body: &ModelBody| doc.body_frame_at(body, &[]).ok();
    let (from, to_saved) = (frame(piece)?, mat_inverse(&frame(saved)?)?);
    let mut across = vec![mat_mul(&to_saved, &from)];
    if split_off(rebuilt, piece, &saved.name) {
        let whole = rebuilt.body(&saved.name).unwrap_or(saved);
        // In the assembly, so an offset saved for the body, which its piece has in its geometry, is no Move.
        let (at, is) = (mat_mul(&from, &piece.support_frame()), mat_mul(&frame(whole)?, &whole.support_frame()));
        let since = mat_mul(&is, &mat_inverse(&at)?);
        if !is_identity(&since) {
            across.push(mat_mul(&to_saved, &mat_mul(&since, &from)));
        }
    }
    let place =
        |m: &solidcraft_doc::Mat| if is_identity(m) { Some(piece.body.clone()) } else { solidcraft_kernel::transform_matrix(&piece.body, *m).ok() };
    across.iter().map(place).collect()
}

/// Whether `piece` of `rebuilt` was split off the body `whole`, or off a piece of it.
fn split_off(rebuilt: &ModelState, piece: &ModelBody, whole: &str) -> bool {
    let mut from = piece.split_from.as_deref();
    for _ in 0..rebuilt.bodies.len() {
        match from {
            Some(name) if name == whole => return true,
            Some(name) => from = rebuilt.body(name).and_then(|body| body.split_from.as_deref()),
            None => return false,
        }
    }
    false
}

/// How much of `piece` the body `by` has, by the volume two solids share, measured as Interference
/// does. Touching is none: a piece can fill a hole of `by` to its walls. Faces two builds place a
/// tolerance apart change a volume by up to that over the piece's area, as [`changed_size`] allows.
fn share_held(piece: &solidcraft_kernel::Body, by: &solidcraft_kernel::Body, solid: bool) -> Held {
    if !solid {
        return if lies_in(piece, by) { Held::Whole } else { Held::Part };
    }
    if let (Ok(a), Ok(b)) = (piece.exact_bounds(), by.exact_bounds())
        && a.intersection(&b).is_empty()
    {
        return Held::Nothing;
    }
    let shared = super::sweep_clearance::shared_volume(piece, by, super::sweep_clearance::shared_volume_floor(piece, by));
    let (Ok(shared), Ok(all)) = (shared, solidcraft_kernel::measure_mass(piece)) else { return Held::Part };
    let tol = body_tolerance(piece).max(body_tolerance(by)).min(SNUG) * all.area + 1e-6 * all.volume;
    // One as thin as the tolerance could be either.
    if all.volume <= 2.0 * tol {
        Held::Part
    } else if shared <= tol {
        Held::Nothing
    } else if shared >= all.volume - tol {
        Held::Whole
    } else {
        Held::Part
    }
}

/// Those of the bodies `removed` with a kept body that stay in the design: the pieces a later step
/// splits off, of whose material the kept bodies have nothing (`held`). A piece of a body that is
/// left out for being new goes with it: one more of a saved body's own step, or a copy.
fn pieces_beside(saved: &ModelState, rebuilt: &ModelState, removed: &BTreeSet<String>, held: impl Fn(&ModelBody) -> Held) -> BTreeSet<String> {
    let new = || removed.iter().filter(|name| saved.body(name).is_none()).filter_map(|name| rebuilt.body(name));
    if new().all(|body| body.split_from.is_none()) {
        return BTreeSet::new();
    }
    let left_out = |body: &&ModelBody| one_more_of_its_step(saved, body) || body.split_from.is_none() && held(body) == Held::Nothing;
    let mut go: BTreeSet<String> = new().filter(left_out).map(|body| body.name.clone()).collect();
    add_split_pieces(&mut go, saved, rebuilt);
    new().filter(|body| body.split_from.is_some() && !go.contains(&body.name) && held(body) == Held::Nothing).map(|body| body.name.clone()).collect()
}

/// Whether the step that made the rebuilt body `body` made one of the bodies of `saved` too.
fn one_more_of_its_step(saved: &ModelState, body: &ModelBody) -> bool {
    saved.bodies.iter().any(|b| b.feature == body.feature)
}

/// [`keep_saved_model`] for the design `s`, edited since it opened. Of the bodies that came out
/// differently from the design as it opened, one the edit changed or took away is shown as the
/// edit leaves it, which is said: the saved shape is older than the edit. The others are kept as
/// they were saved, where they would have been kept had the rebuild ended before the edit, after
/// the features the design opened with and before those added since. A feature added since that
/// fails on a saved shape is an edit of it too: then none is kept. Only a step that failed before
/// the edit too is one this version refuses ([`keep_bodies`]). The bodies of `now_built` are left
/// as rebuilt. Returns what to say, the rebuilt bodies from before the edit, by the base feature
/// each kept body got, and the edited design before any body is kept ([`KeptDesign::before`]).
fn keep_edited(s: &mut Session, early: &Early, now_built: &NowBuilt) -> Keeping {
    let Ok(original) = early.saved.final_state() else { return Keeping { before: Some(s.doc.clone()), ..Keeping::default() } };
    let doubled = super::kept_body::settle_built_again(s, &early.saved, &early.opened);
    // With a body there twice, what later features make had other names than in the saved model: one
    // that made as many bodies there made none that is new.
    let made = |state: &ModelState, id: u64| state.bodies.iter().filter(|b| b.feature == id).count();
    let is_new =
        |name: &&String| doubled.is_empty() || early.rebuilt.body(name).is_none_or(|b| made(&early.rebuilt, b.feature) > made(&original, b.feature));
    // A body only a step that builds now makes is said with that step ([`NowBuilt::said`]).
    let new: Vec<String> = early.new.iter().filter(is_new).filter(|name| !early.now_built.made.contains(*name)).cloned().collect();
    // A body renamed since is kept under its new name.
    let renames = early.opened.body_renames_to(&s.doc);
    let now_called = |name: &str| renames.get(name).cloned().unwrap_or_else(|| name.to_string());
    let mut saved = (*original).clone();
    for body in &mut saved.bodies {
        body.name = now_called(&body.name);
    }
    let (edited, worked) = (s.doc.clone(), super::working_features(s));
    let shown = early.opened.marker.unwrap_or(usize::MAX);
    let opened_with: BTreeSet<u64> = early.opened.features.iter().take(shown).map(|f| f.id).collect();
    let at = edited.features.iter().rposition(|f| opened_with.contains(&f.id)).map_or(0, |i| i + 1);
    let mut doc = (*edited).clone();
    doc.marker = (at < doc.features.len()).then_some(at);
    s.set_doc(doc);
    s.refresh();
    // What the features the design opened with build now, against what they built before.
    let now = s.model.state();
    let refused = refused_steps(&s.model.results, &early.refused);
    let spent_before = all_used_up(&early.opened, early.refused.iter().copied(), &original, &early.rebuilt);
    let spent = all_used_up(&s.doc, refused.iter().map(|step| step.feature), &saved, &now);
    // An edit of a body that a refused step used up is no edit of the saved body, which may only
    // have a face of it. Once the edit took that step away, its bodies are there on their own: that
    // is an edit of the saved body, which still shows what the step did.
    let edit_changed = |name: &str| {
        let was = stands_for(&early.model, &original, &early.rebuilt, name, &spent_before);
        let is = stands_for(&s.model, &saved, &now, &now_called(name), &spent);
        let new_piece = is.iter().any(|n| !was.iter().any(|w| now_called(w) == *n));
        new_piece
            || was.iter().any(|w| match (early.rebuilt.body(w), now.body(&now_called(w))) {
                (Some(before), after) => difference(before, after).is_some(),
                (None, after) => after.is_some(),
            })
    };
    let looked_at = early.bodies.iter().filter(|(name, _)| original.body(name).is_some() || is_new(&name));
    let (changed, unchanged): (Vec<_>, Vec<_>) = looked_at.partition(|(name, _)| edit_changed(name));
    let as_edited = |of: &[&(String, String)]| -> Vec<String> {
        // One the saved model does not have is said as new ([`shown_new`]).
        let of = of.iter().filter(|(name, _)| original.body(name).is_some());
        of.filter(|(name, _)| now.body(&now_called(name)).is_some()).map(|(name, why)| edited_before_known(&now_called(name), why)).collect()
    };
    let bodies: Vec<(String, String)> = unchanged.iter().map(|(name, why)| (now_called(name), why.clone())).collect();
    // A body a refused step had used up stays when the edit changed it, or when one that came out
    // differently is shown as edited: then not every such body is as it was saved.
    let left_alone = |name: &String| early.rebuilt.bodies.iter().any(|b| now_called(&b.name) == *name && !edit_changed(&b.name));
    let stay: BTreeSet<String> = spent.iter().filter(|name| !changed.is_empty() || !left_alone(name)).cloned().collect();
    // The hardware of a body the edit changed differs from the saved one by the edit.
    saved.surface_sheets.retain(|sheet| !changed.iter().any(|(name, _)| now_called(name) == sheet.body));
    let marked = s.doc.clone();
    let left = NowBuilt {
        steps: now_built.steps.clone(),
        bodies: now_built.bodies.iter().map(|name| now_called(name)).collect(),
        made: now_built.made.iter().map(|name| now_called(name)).collect(),
    };
    let (mut said, bases, left) = keep_bodies(
        s,
        (&early.saved, &early.opened),
        &saved,
        &early.refused,
        Some(&BeforeEdit { bodies: &bodies, stay, changed: changed.iter().map(|(name, _)| now_called(name)).collect() }),
        &left,
    );
    let taken = *s.doc != *marked;
    let mut doc = if taken { (*s.doc).clone() } else { (*edited).clone() };
    let added = doc.features.len().saturating_sub(edited.features.len());
    doc.marker = edited.marker.map(|m| if m < at { m } else { m + added });
    s.set_doc(doc);
    s.refresh();
    if taken && !super::newly_failing_features(s, &worked).is_empty() {
        s.set_doc((*edited).clone());
        s.refresh();
        let shown = as_edited(&early.bodies.iter().collect::<Vec<_>>());
        let new = shown_new(&new, &original, &early.rebuilt, s, now_called);
        let said = doubled.into_iter().chain(refused.iter().map(no_longer_builds)).chain(shown).chain(new).collect();
        return Keeping { said, before: Some(edited), ..Keeping::default() };
    }
    said.extend(as_edited(&changed));
    said.extend(doubled);
    said.extend(shown_new(&new, &original, &early.rebuilt, s, now_called));
    let first = bodies.iter().filter_map(|(name, _)| Some((*bases.get(name)?, early_body(early, &renames, name)?.clone()))).collect();
    Keeping { said, first, bodies: bases.into_keys().collect(), left, before: Some(edited), ..Keeping::default() }
}

/// The body called `name` now, as rebuilt before the edit.
fn early_body<'a>(early: &'a Early, renames: &BTreeMap<String, String>, name: &str) -> Option<&'a ModelBody> {
    early.bodies.iter().find(|(old, _)| renames.get(old).unwrap_or(old) == name).and_then(|(old, _)| early.rebuilt.body(old))
}

/// What [`keep_bodies`] returns.
type KeptBodies = (Vec<String>, BTreeMap<String, u64>, Vec<LeftRebuilt>);

/// Keep the bodies of `saved_state` that the rebuild `s` has differ from: those it finds itself, or
/// `edited`, the ones (with how they differ) a rebuild before the design was edited found. A body
/// the rebuild has only because a step of `built` fails now is taken away again ([`used_up`]),
/// unless `edited` says it stays. The other bodies the saved model lacks (those [`differing`] and
/// [`unsaved_bodies`] find, or those listed in `edited`) are taken away too, and said. Returns what to say,
/// the base feature of each body kept, and the bodies left as rebuilt with how they differ. Those of
/// `now_built` are left as rebuilt.
///
/// `model` is the saved model, `opened` the design it is of, as it opened. `built` are the steps it has built that count as
/// refused by this version when they fail: each is said, once, and suppressed where the bodies that show what it did are kept.
fn keep_bodies(
    s: &mut Session,
    (model, opened): (&SavedModel, &Document),
    saved_state: &ModelState,
    built: &BTreeSet<u64>,
    edited: Option<&BeforeEdit<'_>>,
    now_built: &NowBuilt,
) -> KeptBodies {
    let rebuilt = s.model.state();
    let refused = refused_steps(&s.model.results, built);
    let spent = all_used_up(&s.doc, refused.iter().map(|step| step.feature), saved_state, &rebuilt);
    let (mut changes, unsaved): (Vec<_>, Vec<&ModelBody>) = match edited {
        None => differing_and_unsaved(saved_state, (&s.model, &rebuilt), &s.doc, built, &spent),
        Some(edited) => (
            edited.bodies.iter().filter_map(|(name, why)| Some((saved_state.body(name)?, Some(why.clone()), rebuilt.body(name).is_some()))).collect(),
            edited
                .bodies
                .iter()
                .filter(|(name, _)| saved_state.body(name).is_none() && !spent.contains(name))
                .filter_map(|(name, _)| rebuilt.body(name))
                .collect(),
        ),
    };
    // The features the saved model has built and the rebuild has not. A body whose face changed
    // shape under one is said to differ by that, not by the feature's absence. That feature and
    // those that fail after it are `lost` with it (feature, the bodies that show what it did):
    // they are suppressed where those bodies are kept as saved.
    let failing = if changes.is_empty() { Vec::new() } else { model.no_longer_building(opened, &s.model) };
    // One edited since the design opened, or that failed only then, fails for the edit, not for this version.
    let failing: Vec<_> = failing.into_iter().filter(|(id, _)| built.contains(id) && opened.feature(*id) == s.doc.feature(*id)).collect();
    let mut lost: Vec<(u64, Vec<String>)> = Vec::new();
    for (id, before) in &failing {
        let Some(before) = before else { continue };
        let now = s.model.state_before(*id);
        let mut bodies = Vec::new();
        // A body joined to another later is not in the final model by its name.
        let mut joined = false;
        for then in &before.bodies {
            let Some(under) = difference(then, now.body(&then.name)) else { continue };
            let reshaped =
                [FOLLOWS_ITS_CURVE, CHANGED_AREA, CHANGED_PLACE, CHANGED_VOLUME, CHANGED_CENTRE].iter().any(|what| under.starts_with(what));
            if !reshaped && lost.is_empty() {
                continue;
            }
            let Some((_, why, _)) = changes.iter_mut().find(|(body, _, _)| body.name == then.name) else {
                joined = true;
                continue;
            };
            if reshaped && !lost.iter().any(|(_, earlier)| earlier.contains(&then.name)) {
                // One in several pieces now is said to be so: `under` is of one of them.
                if !why.as_deref().is_some_and(|why| why.starts_with(IN_PIECES)) {
                    *why = Some(under);
                }
            }
            bodies.push(then.name.clone());
        }
        if joined || bodies.is_empty() && !lost.is_empty() {
            bodies = changes.iter().map(|(body, _, _)| body.name.clone()).collect();
        }
        if !bodies.is_empty() {
            lost.push((*id, bodies));
        }
    }
    // The press-in hardware of the sheets whose bodies match: said, and shown as rebuilt.
    let differing_bodies: Vec<&str> = changes.iter().map(|(body, _, _)| body.name.as_str()).collect();
    let mut warnings = hardware_differing(saved_state, &rebuilt, &s.doc, &differing_bodies);
    // A body the design was saved without a step of, which builds now, is shown as rebuilt, and so is
    // what only such a step makes.
    let (left, mut changes): (Vec<_>, Vec<_>) = changes.into_iter().partition(|(body, _, _)| now_built.bodies.contains(&body.name));
    let left: Vec<LeftRebuilt> =
        left.into_iter().map(|(body, why, built)| LeftRebuilt { body: body.name.clone(), why: why.filter(|_| built) }).collect();
    let mut unsaved: Vec<&ModelBody> = unsaved.into_iter().filter(|b| !now_built.made.contains(&b.name)).collect();
    let said_from = warnings.len();
    warnings.extend(refused.iter().map(no_longer_builds));
    // Each body a step that fails now had used up, under the last such step that works on it: an
    // earlier one built while the body was still there.
    let mut used: Vec<(&Refused, Vec<String>)> = Vec::new();
    for step in refused.iter().rev() {
        let mut bodies = used_up(&s.doc, step.feature, saved_state, &rebuilt);
        bodies.retain(|body| !used.iter().any(|(_, taken)| taken.contains(body)) && !edited.is_some_and(|edited| edited.stay.contains(body)));
        if !bodies.is_empty() {
            used.push((step, bodies.into_iter().collect()));
        }
    }
    // Those bodies, and the ones that stay: none goes with a kept body that holds it or has a face of it.
    let mut apart = spent.clone();
    apart.extend(edited.iter().flat_map(|edited| edited.stay.iter().cloned()));
    if changes.is_empty() && used.is_empty() && unsaved.is_empty() {
        return (warnings, BTreeMap::new(), left);
    }
    let clean = !s.document_differs();
    let before = Snapshot::of(s, LABEL);
    let not_kept = |name: &str, why: &str, how: &str| {
        format!(
            "{name} came out differently when this version of SolidCraft rebuilt the design ({why}), and its saved shape could not be kept ({how}): it is shown as rebuilt"
        )
    };
    // Each body as saved, frozen once. A body a link made is its linked file's: a saved copy in
    // front of it would hide what Update Links brings from the file, so it is shown as rebuilt.
    let link_of = |name: &str| {
        let of = |state: &ModelState| state.body(name).and_then(|body| linked_component(&before.doc, body));
        of(saved_state).or_else(|| of(&rebuilt))
    };
    // What a step builds for the first time is shown whole or not at all: where it shows on a body
    // of a link, what else the step reached is shown as rebuilt too (#41275).
    let edited_too = edited.into_iter().flat_map(|edited| edited.changed.iter().map(String::as_str));
    let linked: Vec<(String, String)> =
        changes.iter().map(|(body, _, _)| body.name.as_str()).chain(edited_too).filter_map(|name| Some((name.to_string(), link_of(name)?))).collect();
    let shown_linked = linked.iter().map(|(name, _)| name.clone()).collect();
    let now_built = building_now(&before.doc, opened, &s.model, (model, saved_state), &shown_linked, &|name| link_of(name).is_some());
    // A new piece can also be listed beside an unchanged sibling, or inside an unrelated
    // saved body. Neither is a reason to remove a piece we are showing as rebuilt.
    let shown = |name: &str| now_built.iter().any(|step| step.bodies.contains(name));
    unsaved.retain(|b| !shown(&b.name));
    // A new piece can take a local body's name. Later steps by name then
    // work on the piece instead. Match the saved body to its own maker's
    // output so Keep replaces only that output, under its free name (#41946).
    let mut aligned = std::borrow::Cow::Borrowed(saved_state);
    let mut aligned_names: BTreeMap<String, String> = BTreeMap::new();
    for name in now_built.iter().flat_map(|step| &step.extra) {
        let Some((body, ..)) = changes.iter().find(|(b, ..)| b.name == *name) else { continue };
        let Some(other) = rebuilt.bodies.iter().find(|b| b.feature == body.feature) else { continue };
        if linked_component(&before.doc, body).is_none()
            && saved_state.body(&other.name).is_none()
            && displaced_name(&other.name, saved_state, &rebuilt) == Some(name.as_str())
            && let Some(saved) = aligned.to_mut().bodies.iter_mut().find(|b| b.name == *name)
        {
            aligned_names.insert(name.clone(), other.name.clone());
            saved.name.clone_from(&other.name);
        }
    }
    if let std::borrow::Cow::Owned(state) = &aligned {
        changes.retain(|(body, ..)| state.body(&body.name).is_some());
        for body in state.bodies.iter().filter(|b| saved_state.body(&b.name).is_none()) {
            if let Some(why) = difference(body, rebuilt.body(&body.name)) {
                changes.push((body, Some(why), true));
            }
        }
    }
    let saved_state = aligned.as_ref();
    let differing_names: Vec<String> = changes.iter().map(|(body, _, _)| body.name.clone()).collect();
    // Each with the first step that reached it: the saved bodies gone, those shown as rebuilt, and those that stay.
    let mut with_step: Vec<[Vec<String>; 3]> = now_built.iter().map(|_| Default::default()).collect();
    let mut candidates: Vec<(&ModelBody, String, bool, Frozen, std::collections::BTreeSet<String>)> = Vec::new();
    for (body, why, still_built) in changes {
        let why = why.unwrap_or_default();
        let component = link_of(&body.name);
        let step = now_built.iter().position(|step| step.bodies.contains(&body.name));
        if let Some([gone, as_rebuilt, _]) = step.and_then(|at| with_step.get_mut(at)).filter(|_| component.is_none() || !still_built) {
            if still_built {
                as_rebuilt.push(format!("{} ({why})", body.name));
            } else {
                gone.push(body.name.clone());
            }
            continue;
        }
        if step.is_none()
            && let Some([.., kept]) = now_built.iter().position(|step| step.stay.contains_key(&body.name)).and_then(|at| with_step.get_mut(at))
        {
            kept.push(body.name.clone());
        }
        if let Some(component) = component {
            warnings.push(format!(
                "{} came out differently when this version of SolidCraft rebuilt the design ({why}): it is shown as rebuilt, \
                 not kept as saved, so the linked component {component} still follows its file",
                body.name
            ));
            continue;
        }
        // A saved shape without a volume is no use to later steps, which the kernel refuses on it.
        if why.starts_with(GAINED_VOLUME) {
            warnings.push(format!(
                "{} came out differently when this version of SolidCraft rebuilt the design ({why}): it is shown as rebuilt",
                body.name
            ));
            continue;
        }
        // Its faces have other numbers than the design now uses: a joint on it would go to another face.
        if before.doc.faces_renumbered {
            warnings.push(not_kept(&body.name, &why, "faces something else in the design is on have new names"));
            continue;
        }
        match freeze_as_saved(s, body) {
            Ok(frozen) => candidates.push((body, why, still_built, frozen, stands_for(&s.model, saved_state, &rebuilt, &body.name, &apart))),
            Err(e) => warnings.push(not_kept(&body.name, &why, &e.to_string())),
        }
    }
    warnings.extend(now_built.iter().zip(&with_step).map(|(step, [gone, as_rebuilt, kept])| builds_now(step, &linked, gone, as_rebuilt, kept)));
    if candidates.is_empty() && unsaved.is_empty() && used.is_empty() {
        return (warnings, BTreeMap::new(), left);
    }
    // Rebuilt bodies that are a saved one under another name, by the saved one: where the rebuild
    // finds a body more, those after it are named one on, and the last has no saved body of its name
    // to be replaced by. Kept as well as the saved one, it would be in the design twice (#39055).
    let mut renamed: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for extra in rebuilt.bodies.iter().filter(|b| saved_state.body(&b.name).is_none() && linked_component(&before.doc, b).is_none()) {
        if let Some((body, ..)) = candidates.iter().find(|(body, ..)| difference(body, Some(extra)).is_none()) {
            renamed.entry(body.name.as_str()).or_default().push(extra.name.clone());
        }
    }
    // A step edited since the design opened makes what the edit asks for, not what was saved.
    let steps: BTreeSet<u64> = model.built_features().into_iter().filter(|id| opened.feature(*id) == before.doc.feature(*id)).collect();
    let to_keep: Vec<&ModelBody> = candidates.iter().map(|(body, ..)| *body).collect();
    let mut of_saved = made_of_saved(&before.doc, &steps, saved_state, &rebuilt, &to_keep);
    of_saved.retain(|name, _| !used.iter().any(|(_, bodies)| bodies.contains(name)));
    // How much of each piece each saved body has, asked once: a retry below asks the same again.
    let verdicts = std::cell::RefCell::new(BTreeMap::<(String, String), Held>::new());
    let held_of = |piece: &ModelBody, by: &ModelBody| {
        *verdicts.borrow_mut().entry((piece.name.clone(), by.name.clone())).or_insert_with(|| held_by(&before.doc, piece, by, &rebuilt))
    };
    // Put them in the design as it opened; one whose saved shape does not come back keeps its
    // rebuild, and the rest are put in again from the design as it opened, so nothing of it
    // stays (its features, its face references).
    let (kept, new_left_out) = if candidates.is_empty() && unsaved.is_empty() {
        (Vec::new(), None)
    } else {
        loop {
            let mut doc: Document = (*before.doc).clone();
            let mut kept: Vec<Kept> = Vec::new();
            let mut failed: Vec<usize> = Vec::new();
            // The new bodies taken away so far: one that two saved bodies contain, or
            // that is another piece of the step of the first and the second under another name, goes once.
            let mut gone = std::collections::BTreeSet::new();
            for (i, (body, why, still_built, frozen, stood_for)) in candidates.iter().enumerate() {
                // Replacing the saved whole must also remove pieces that exist only
                // because this rebuild separated it. Bodies already saved separately stay, and a piece
                // that lies in another saved body goes with that one.
                let here = |name: &&String| of_saved.get(*name).is_none_or(|holder| *holder == body.name);
                let stood_for: BTreeSet<String> = stood_for.iter().filter(here).cloned().collect();
                let mut own = BTreeSet::from([body.name.clone()]);
                add_split_pieces(&mut own, saved_state, &rebuilt);
                own.extend(renamed.get(body.name.as_str()).into_iter().flatten().cloned());
                let mut removed = stood_for.clone();
                removed.extend(renamed.get(body.name.as_str()).into_iter().flatten().cloned());
                let made = of_saved.iter().filter(|(name, holder)| **holder == body.name && !apart.contains(*name));
                removed.extend(made.map(|(name, _)| name.clone()));
                // A piece whose material none of the kept bodies has is in the design nowhere else.
                let held = |piece: &ModelBody| candidates.iter().map(|(by, ..)| held_of(piece, by)).max().unwrap_or(Held::Nothing);
                let beside = pieces_beside(saved_state, &rebuilt, &removed, held);
                removed.retain(|name| !gone.contains(name) && !shown(name) && !beside.contains(name));
                // Of a body that is not built any more, only others it contains are left to take away.
                let others = !*still_built && stood_for.iter().any(|name| !own.contains(name) && !beside.contains(name));
                // The new ones the kept bodies have not all of: that they are left out is said.
                let is_renamed = |name: &String| renamed.values().flatten().any(|other| other == name);
                let left_out: Vec<String> = removed
                    .iter()
                    .filter(|name| saved_state.body(name).is_none() && !is_renamed(name))
                    .filter_map(|name| rebuilt.body(name))
                    .filter(|new| new.split_from.is_some() || one_more_of_its_step(saved_state, new) && !of_saved.contains_key(&new.name))
                    .filter(|new| held(new) != Held::Whole)
                    .map(|new| new.name.clone())
                    .collect();
                if !*still_built {
                    removed.remove(&body.name);
                }
                let removed: Vec<BodyName> = removed.into_iter().map(BodyName).collect();
                match keep_body(&mut doc, &before.doc, body, (&removed, others), frozen) {
                    Ok(k) => {
                        kept.push(Kept { index: i, why: why.clone(), left_out, ..k });
                        gone.extend(removed.into_iter().map(|b| b.0));
                    }
                    Err(e) => {
                        warnings.push(not_kept(&body.name, why, &e.to_string()));
                        failed.push(i);
                    }
                }
            }
            let new_left_out = match leave_out(&mut doc, &unsaved) {
                Ok(name) => name,
                // They stay, which is said ([`shown_new`]).
                Err(e) => {
                    log::warn!("bodies the saved model does not have could not be left out: {e}");
                    None
                }
            };
            if kept.is_empty() && new_left_out.is_none() {
                s.set_doc((*before.doc).clone());
                s.refresh();
                break (Vec::new(), None);
            }
            for (id, bodies) in &lost {
                if bodies.iter().all(|body| kept.iter().any(|k| k.body == *body))
                    && let Some(f) = doc.feature_mut(*id)
                {
                    f.suppressed = true;
                }
            }
            s.set_doc(doc);
            s.refresh();
            let now = s.model.state();
            for k in &kept {
                if saved_state.body(&k.body).is_none_or(|body| difference(body, now.body(&k.body)).is_some()) {
                    warnings.push(not_kept(&k.body, &k.why, "it did not come back the same"));
                    failed.push(k.index);
                }
            }
            if failed.is_empty() {
                break (kept, new_left_out);
            }
            let mut index = 0;
            candidates.retain(|_| {
                index += 1;
                !failed.contains(&(index - 1))
            });
        }
    };
    // What names the kept bodies' faces (a print face, a face's appearance, a configured face, a
    // joint) moves to the base features' faces, certified on the faces as they are now.
    if !kept.is_empty() {
        let now = s.model.state();
        let mut doc: Document = (*s.doc).clone();
        for k in &kept {
            let renamed: std::collections::BTreeMap<String, String> =
                k.map.iter().filter_map(|(old, new)| Some((old.clone(), new.clone()?))).collect();
            if edited.is_some() {
                let _ = doc.rebind_frozen_faces(&before.doc, &k.body, k.base_id, &renamed, saved_state, &now);
            }
            for note in doc.rebind_frozen_faces(&before.doc, &k.body, k.base_id, &renamed, &rebuilt, &now) {
                warnings.push(format!("{}: {note}", k.body));
            }
            if edited.is_some() {
                // The features added since are on the body as they left it, or as it was saved.
                if let Err(e) = super::remove_history::move_faces(&mut doc, k.base_id, &k.body, &k.map) {
                    warnings.push(format!("{}: what is on it could not move to its saved faces: {e}", k.body));
                }
                continue;
            }
            let none = std::collections::BTreeMap::new();
            let none_bodies = std::collections::BTreeMap::new();
            let rename = |text: &str| -> Option<String> {
                if k.map.is_empty() || !text.contains(':') || text.len() > 64 * 1024 {
                    return None;
                }
                let baseline = solidcraft_doc::remap_topology(text, &none, &none_bodies);
                let mapped = solidcraft_doc::remap_topology_faces(text, &none, &none_bodies, &k.map).ok()?;
                (mapped != baseline).then_some(mapped)
            };
            for joint in &mut doc.assembly.joints {
                if let Err(e) = moved(joint, &rename) {
                    warnings.push(format!("{}: a joint on it could not move to its saved faces: {e}", k.body));
                }
            }
            for origin in &mut doc.assembly.origins {
                if let Err(e) = moved(origin, &rename) {
                    warnings.push(format!("{}: a joint origin on it could not move to its saved faces: {e}", k.body));
                }
            }
            for face in doc.appearances.faces.iter_mut().filter(|face| face.body == k.body) {
                if let Some(new) = face.name.as_deref().and_then(rename) {
                    face.name = Some(new);
                }
            }
        }
        s.set_doc(doc);
        s.refresh();
        let now = s.model.state();
        for k in &kept {
            if let (Some(was), Some(body)) = (saved_state.body(&k.body), now.body(&k.body))
                && let Some(lost) = super::remove_history::lost_looks((&before.doc, was), (&s.doc, body))
            {
                warnings.push(format!("{}: {lost}", k.body));
            }
        }
    }
    // The bodies a failing step had used up, taken away only when every body that shows that
    // step's own work is as it was saved: else the design would have neither the saved bodies nor
    // the rebuilt ones. An unrelated linked body shown as rebuilt leaves this step's own bodies
    // alone (#41547).
    let not_kept: BTreeSet<String> =
        differing_names.into_iter().filter(|name| !kept.iter().any(|k| k.body == *name)).chain(left.iter().map(|l| l.body.clone())).collect();
    let mut left_out = false;
    for (step, bodies) in &used {
        if !step_work_kept(&before.doc, &steps, (saved_state, &aligned_names), step.feature, bodies, &not_kept) {
            continue;
        }
        // A piece a kept body's own Remove feature took with it is gone already.
        let state = s.model.state();
        let bodies: Vec<String> = bodies.iter().filter(|body| state.body(body).is_some()).cloned().collect();
        if bodies.is_empty() {
            continue;
        }
        let mut doc: Document = (*s.doc).clone();
        let name = free_name(&doc, format!("Remove {}", bodies.join(", ")));
        let component = doc.feature(step.feature).map(|f| f.component);
        match doc.add_remove_for_open(bodies.iter().cloned().map(BodyName).collect(), &name) {
            Ok(id) => {
                if let (Some(f), Some(component)) = (doc.feature_mut(id), component) {
                    f.component = component;
                }
                s.set_doc(doc);
                s.refresh();
                left_out = true;
                let now = s.model.state();
                for body in &bodies {
                    warnings.push(if now.body(body).is_none() {
                        format!("{body} is left out: {} had used it up when the design was saved; Undo shows it", step.name)
                    } else {
                        format!("{body}, which {} had used up when the design was saved, could not be left out", step.name)
                    });
                }
            }
            Err(e) => warnings.push(format!("{}, which {} had used up, could not be left out: {e}", bodies.join(", "), step.name)),
        }
    }
    if kept.is_empty() && new_left_out.is_none() && !left_out {
        return (warnings, BTreeMap::new(), left);
    }
    if s.read_only && clean {
        s.saved = s.doc.clone();
        s.forget_dirty_answer();
    }
    let before_doc = before.doc.clone();
    s.undo.push(before);
    s.trim_undo_history();
    let bases = kept.iter().map(|k| (k.body.clone(), k.base_id)).collect();
    if let Some(remove) = new_left_out {
        warnings.extend(unsaved.iter().map(|b| {
            format!(
                "This version also builds {}{}, which the saved design didn't have. The design opens as saved; to bring it in, use Undo or delete the feature {remove}",
                b.name,
                before_doc.feature(b.feature).map_or_else(String::new, |f| format!(" (from {})", f.name))
            )
        }));
    }
    // A new body that went with a body kept as saved is said, where that one has not all of it.
    let with_kept: Vec<String> = kept
        .iter()
        .flat_map(|k| k.left_out.iter().map(move |name| (name, k)))
        .filter_map(|(name, k)| Some((rebuilt.body(name)?, k)))
        .map(|(new, k)| {
            format!(
                "This version also builds {}{}, which the saved design didn't have. It is left out with {}, which is kept as it was saved; Undo shows it",
                new.name,
                before_doc.feature(new.feature).map_or_else(String::new, |f| format!(" (from {})", f.name)),
                k.body
            )
        })
        .collect();
    for k in kept {
        warnings.push(format!(
            "{} came out differently when this version of SolidCraft rebuilt the design ({}). The body as it was saved is kept, as the base feature {}, so edits of earlier features will not change it; Undo shows the rebuilt one instead, and so does Use Rebuilt Body",
            said_of(opened, saved_state, &k.body),
            k.why,
            k.base
        ));
    }
    warnings.extend(with_kept);
    // A step whose work a kept body still has says that instead, unless what it used up says more.
    for (step, said) in refused.iter().zip(warnings.iter_mut().skip(said_from)) {
        let suppressed = s.doc.feature(step.feature).is_some_and(|f| f.suppressed);
        let used_one = used.iter().any(|(by, _)| by.feature == step.feature);
        if suppressed || !used_one && failing.iter().any(|(id, _)| *id == step.feature) {
            let how = if suppressed { ", so it is suppressed in the timeline" } else { "" };
            *said = format!(
                "{} can't be rebuilt in this version ({}){how}. A body kept as it was saved still has it; Use Rebuilt Body would show the part without {}",
                step.name, step.error, step.name
            );
        }
    }
    (warnings, bases, left)
}

/// Whether every body in `saved` that shows the work of the failing step `step` is as it was
/// saved (none of them is in `not_kept`).
///
/// The step's own work shows on the bodies it made, on its surviving input bodies (or its target
/// for a Combine), and on any body a later built step merged or split them into. When another body
/// in the design could not be kept (such as a linked component's body, which always follows its
/// file), a step whose own bodies were kept still leaves out the bodies it had used up (#41547);
/// a step whose own body was not kept leaves its used-up bodies in place so nothing is lost.
fn step_work_kept(
    doc: &Document,
    built: &BTreeSet<u64>,
    (saved, aligned): (&ModelState, &BTreeMap<String, String>),
    step: u64,
    used: &[String],
    not_kept: &BTreeSet<String>,
) -> bool {
    if not_kept.is_empty() {
        return true;
    }
    let Some(f) = doc.feature(step) else { return false };
    if matches!(f.kind, FeatureKind::Remove { .. }) {
        return true;
    }
    // Map each body name to the body or bodies in `saved` that hold it: itself, any pieces split
    // from it, and any body a later built step merged it into (walked in reverse history order).
    let mut holders: BTreeMap<String, BTreeSet<String>> = saved.bodies.iter().map(|b| (b.name.clone(), BTreeSet::from([b.name.clone()]))).collect();
    for (old, new) in aligned {
        holders.entry(old.clone()).or_default().insert(new.clone());
    }
    for b in &saved.bodies {
        if let Some(parent) = &b.split_from {
            holders.entry(parent.clone()).or_default().insert(b.name.clone());
        }
    }
    for feat in doc.features.iter().rev().filter(|feat| built.contains(&feat.id)) {
        if feat.id == step {
            break;
        }
        let mut out: BTreeSet<String> = saved.bodies.iter().filter(|b| b.feature == feat.id).map(|b| b.name.clone()).collect();
        for name in &feat.body_names {
            if let Some(h) = holders.get(name) {
                out.extend(h.iter().cloned());
            }
        }
        let (seed, feed, by): (Vec<String>, Vec<String>, &[solidcraft_doc::FeatureId]) = match &feat.kind {
            FeatureKind::Combine { target, tools, tool_features, .. } => {
                (vec![target.0.clone()], tools.iter().map(|t| t.0.clone()).collect(), tool_features)
            }
            kind => {
                let inputs = kind.input_bodies();
                let by = match kind {
                    FeatureKind::BoundaryFill { tool_features: by, .. } | FeatureKind::Stitch { body_features: by, .. } => by.as_slice(),
                    _ => &[],
                };
                (inputs.clone(), inputs, by)
            }
        };
        for name in &seed {
            if let Some(h) = holders.get(name) {
                out.extend(h.iter().cloned());
            }
        }
        if !out.is_empty() {
            for name in &feed {
                holders.entry(name.clone()).or_default().extend(out.iter().cloned());
            }
            for id in by {
                if let Some(src) = doc.feature(id.0) {
                    for name in &src.body_names {
                        holders.entry(name.clone()).or_default().extend(out.iter().cloned());
                    }
                }
            }
        }
    }
    let mut shown_in: BTreeSet<String> = saved.bodies.iter().filter(|b| b.feature == step).map(|b| b.name.clone()).collect();
    for name in &f.body_names {
        if let Some(h) = holders.get(name) {
            shown_in.extend(h.iter().cloned());
        }
    }
    match &f.kind {
        FeatureKind::Combine { target, .. } => {
            if let Some(h) = holders.get(&target.0) {
                shown_in.extend(h.iter().cloned());
            }
        }
        kind => {
            for name in kind.input_bodies() {
                if !used.contains(&name)
                    && let Some(h) = holders.get(&name)
                {
                    shown_in.extend(h.iter().cloned());
                }
            }
        }
    }
    !shown_in.is_empty() && shown_in.iter().all(|name| !not_kept.contains(name))
}

/// A body kept as it was saved: its place among the candidates, its name, how its rebuild
/// differed, the base feature (name and id), and its face names, each to the base feature's face
/// it became.
#[derive(Default)]
struct Kept {
    index: usize,
    body: String,
    why: String,
    base: String,
    base_id: u64,
    map: std::collections::BTreeMap<String, Option<String>>,
    /// The new bodies left out with it that the saved bodies have not all of.
    left_out: Vec<String>,
}

/// Take the bodies the saved model lacks away with a Remove feature where the history marker is,
/// and return its name; `None` when there are none.
fn leave_out(doc: &mut Document, unsaved: &[&ModelBody]) -> crate::Result<Option<String>> {
    let Some(first) = unsaved.first() else { return Ok(None) };
    let name = free_name(doc, format!("Remove {}", first.name));
    let bodies = unsaved.iter().map(|b| BodyName(b.name.clone())).collect();
    let id = doc.add_remove_for_open(bodies, &name)?;
    if let Some(f) = doc.feature_mut(id) {
        f.component = first.component;
    }
    Ok(Some(name))
}

/// The bodies of `rebuilt` that the body `name` of `saved` stands for: itself with its pieces
/// ([`with_pieces`]), and those it already contains with theirs (#35653). A Join merged them then
/// and leaves them apart now: shown beside it, their material would be there twice. Those of
/// `apart` do not count as contained: a step that fails now had used them up, and a Cut leaves
/// a face of its tool on the body too.
fn stands_for(model: &solidcraft_doc::Model, saved: &ModelState, rebuilt: &ModelState, name: &str, apart: &BTreeSet<String>) -> BTreeSet<String> {
    let mut names = with_pieces(saved, rebuilt, name, apart);
    let Some(body) = saved.body(name) else { return names };
    let again = rebuilt.body(name);
    for new in rebuilt.bodies.iter().filter(|b| saved.body(&b.name).is_none()) {
        if contains(model, body, again, new) {
            names.extend(with_pieces(saved, rebuilt, &new.name, apart).into_iter().filter(|name| !apart.contains(name)));
        }
    }
    names
}

/// Whether the saved body `saved` already contains the rebuilt body `new`: it has a face that `new`
/// had when its feature made it, and that the rebuild of `saved` (`again`) has not. A face `new` got
/// later does not count: a tool joined to `saved` then may be on `new` now.
fn contains(model: &solidcraft_doc::Model, saved: &ModelBody, again: Option<&ModelBody>, new: &ModelBody) -> bool {
    let faces = |body: &ModelBody| -> std::collections::BTreeSet<String> {
        let names = face_names(body);
        names.iter().filter(|n| !n.is_empty()).map(|n| strip_piece(n).to_string()).collect()
    };
    let Some(made) = model.result(new.feature).and_then(|r| r.state.body(&new.name)).map(faces) else { return false };
    let (had, has) = (faces(saved), again.map(faces).unwrap_or_default());
    made.iter().any(|n| had.contains(n) && !has.contains(n))
}

/// What the Remove feature in front of a saved body is called, before that body's name, when it
/// takes away only other bodies the saved one contains: the body itself is not built (#35653).
pub(super) const REMOVE_OTHERS: &str = "Remove Bodies in ";

/// Put the saved `body` (`frozen`) in `doc` where the history marker is, as adding a feature
/// does: a Remove feature for the rebuilt body and the new bodies that go with it, and a base
/// feature with its B-rep. A body that had no material of its own took its copy seed's in
/// `opened` (the design as it opened); the base feature makes it no copy any more, so that
/// material becomes its own. With `others`, the rebuilt body is not among the `removed`, and the
/// Remove feature is called so ([`REMOVE_OTHERS`]). All or nothing: on an error `doc` is as it was.
fn keep_body(
    doc: &mut Document,
    opened: &Document,
    body: &ModelBody,
    (removed, others): (&[BodyName], bool),
    frozen: &Frozen,
) -> crate::Result<Kept> {
    let (step, records) = match &frozen.payload {
        FrozenPayload::Records(r) => (std::sync::Arc::from(""), Some(r.clone())),
        FrozenPayload::Step(st) => (st.clone(), None),
    };
    let mut next = doc.clone();
    let mut added = Vec::new();
    if !removed.is_empty() {
        let name = free_name(&next, format!("{}{}", if others { REMOVE_OTHERS } else { "Remove " }, body.name));
        added.push(next.add_remove_for_open(removed.to_vec(), &name)?);
    }
    let base_name = free_name(&next, format!("{} Saved Model", body.name));
    let base = next.add_feature(
        FeatureKind::Import { file: body.name.clone(), step, components: Vec::new(), skip: Vec::new(), records, body_index: None },
        Some(&base_name),
    )?;
    added.push(base);
    for id in &added {
        if let Some(f) = next.feature_mut(*id) {
            f.component = frozen.component;
            if *id == base {
                f.body_names = vec![body.name.clone()];
            }
        }
    }
    // The saved body's face names, each to the base feature's face it became (a name two faces
    // share is left alone).
    let mut map: std::collections::BTreeMap<String, Option<String>> = std::collections::BTreeMap::new();
    for (k, old) in frozen.names.iter().enumerate() {
        if old.is_empty() {
            continue;
        }
        let new = frozen.faces.get(k).copied().flatten().map(|i| format!("F{base}:face:{i}"));
        map.entry(old.clone()).and_modify(|previous| *previous = None).or_insert(new);
    }
    map.retain(|_, new| new.is_some());
    if !opened.materials.contains_key(&body.name)
        && let Some(material) = opened.resolved_body_material(&body.name)
    {
        next.materials.insert(body.name.clone(), material.to_string());
        if opened.material_from_file(&body.name) {
            next.file_materials.insert(body.name.clone(), material.to_string());
        }
    }
    *doc = next;
    Ok(Kept { body: body.name.clone(), base: base_name, base_id: base, map, ..Kept::default() })
}

/// The rebuild of a design that opened as another build's saved model ([`Session::recheck`]):
/// the design is the user's to look at and edit at once, while this build evaluates it on a
/// thread of its own and compares it there, body by body, with what the design shows (the exact
/// comparison takes seconds on a large design). When it ends the window takes it
/// ([`Session::settle_recheck`]): the design's model becomes this build's, and a body that came
/// out differently is kept as it was saved, as an open that rebuilt first keeps it
/// ([`keep_saved_model`]), saying which. Shared with the session's copies, so a save on a copy
/// waits for it and saves this build's model.
pub struct Recheck {
    /// The design the rebuild evaluates.
    doc: Arc<Document>,
    progress: Arc<solidcraft_doc::progress::Progress>,
    /// The rebuild once it ended (`Some(None)` when it was cut short), with the bodies of it that
    /// differ from what the design showed (name, feature, how), and its end's signal.
    done: Arc<(Mutex<Option<Option<Rebuilt>>>, Condvar)>,
    /// What a window draws the rebuild from, made on the rebuild's thread before the window takes it.
    display: Arc<RebuiltDisplay>,
    /// Called once, on the rebuild's thread, when it ends: the window asks for a frame.
    on_end: Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>>,
    /// The other build's model the design opened with, which this rebuild is compared with.
    saved: Option<Arc<SavedModel>>,
    /// The model that says how the design's pieces were named ([`super::piece_names`]): `saved`, or
    /// one that no body is kept from, as a model saved while its checks ran is.
    names: Option<Arc<SavedModel>>,
    /// Set when the design was edited before the rebuild of it as it opened had ended.
    early: Option<Arc<Early>>,
    /// Bodies the rebuild of the design as it opened found different from what it showed, and how,
    /// when the design was edited before that rebuild ended: said once the edited design's ends.
    told: Vec<(String, String)>,
    /// Lowest feature id the rebuild's thread may allocate for synthetic settlement features
    /// (such as `Remove`), matching [`Session::issued_ids`] when the rebuild started (#28014).
    id_floor: u64,
    /// The folders it reads files within, as captured where it was made.
    within: Option<solidcraft_io::vfs::PathScope>,
    /// The rebuild until it starts ([`Session::begin_recheck`]): the window starts it once it
    /// is idle, so it never competes with what the user does first.
    waiting: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

/// The display meshes and plans of a rebuild's bodies. Its bodies are new ones, with none made,
/// and a window that took them so made every body's on its own thread, in one frame.
#[derive(Default)]
struct RebuiltDisplay {
    /// The display quality the window draws at; `None` while no window asked, and none is made.
    quality: Mutex<Option<DisplayQuality>>,
    /// They are made, or none will be: the window may take the rebuild.
    made: std::sync::atomic::AtomicBool,
}

impl RebuiltDisplay {
    /// Make what a window draws `state` from, if one asked, until `go_on` says no.
    fn make(&self, state: &ModelState, go_on: impl Fn() -> bool + Sync) {
        let quality = self.quality.lock().ok().and_then(|q| *q);
        if let Some(quality) = quality {
            state.warm_display_at(quality, go_on);
        }
    }

    fn end(&self) {
        self.made.store(true, std::sync::atomic::Ordering::Release);
    }

    fn ended(&self) -> bool {
        self.made.load(std::sync::atomic::Ordering::Acquire)
    }
}

/// Whether the design `now` is another one than `rebuilt` for the rebuild: anything but its name
/// (which a save gives it) differs.
fn edited(rebuilt: &Document, now: &Document) -> bool {
    if rebuilt.name == now.name {
        return rebuilt != now;
    }
    let mut renamed = rebuilt.clone();
    renamed.name.clone_from(&now.name);
    renamed != *now
}

/// A rebuild and the bodies of it that differ from what the design showed: name, the feature
/// that made it, and how. Against a saved model, the design with the bodies that differ kept as
/// saved ([`keep_saved_model`]), worked out on the rebuild's thread: the design, its model and
/// what to say.
#[derive(Clone)]
struct Rebuilt {
    model: solidcraft_doc::Model,
    /// The design as rebuilt, when its imports' stored body names were brought in line with this
    /// version's reader of their files first ([`super::realign_imports`], #13382): what an open
    /// that rebuilt first would have opened.
    realigned: Option<Arc<Document>>,
    differs: Vec<(String, u64, String)>,
    /// The steps the saved model built that fail in the rebuild ([`refused_steps`]).
    refused: BTreeSet<u64>,
    /// The bodies of it the saved model does not have ([`new_bodies`]).
    new: Vec<String>,
    /// What came out differently in the sheets' press-in hardware, when no body is kept as saved
    /// ([`hardware_differing`]; [`keep_saved_model`] says it otherwise).
    hardware: Vec<String>,
    /// The sketches that came out differently ([`sketches_differing`]).
    sketches: Vec<String>,
    /// The later steps to check of a join whose pieces the saved model doesn't say the names of
    /// ([`super::piece_names`]).
    to_check: Vec<String>,
    kept: Option<KeptDesign>,
    /// What the refresh that takes it evaluates again ([`taken_ahead`]).
    ahead: Option<solidcraft_doc::Model>,
}

/// The refresh the window takes `model` with ([`Session::take_model`]), run first on the rebuild's
/// thread: the model it leaves, whose results the window's own then takes instead of evaluating.
/// The rebuild only evaluates the design; the refresh also puts the parts where the rebuilt
/// geometry has their joints, patterns and mirrors, and a feature that reads where a part is
/// placed is built again there, with those after it (#37961). `None` where it keeps every result.
fn taken_ahead(doc: Arc<Document>, model: &solidcraft_doc::Model) -> Option<solidcraft_doc::Model> {
    let mut on = Session::with_model(doc, solidcraft_doc::Visibility::default(), model.clone());
    on.refresh();
    let same =
        on.model.results.len() == model.results.len() && on.model.results.iter().zip(&model.results).all(|(a, b)| Arc::ptr_eq(&a.state, &b.state));
    (!same).then_some(on.model)
}

/// Whether `after` contains any feature id not already present in `before`.
fn has_new_ids(before: &Document, after: &Document) -> bool {
    after.features.iter().any(|f| before.feature(f.id).is_none())
}

/// A design with its bodies kept as saved.
#[derive(Clone)]
struct KeptDesign {
    doc: Document,
    /// The design without the bodies that were only there twice
    /// ([`super::kept_body::settle_built_again`]) and before any is kept as saved: what Undo gives.
    before: Arc<Document>,
    /// Undo and redo steps checked during the rebuild: `Some(settled)` when settlement changed the
    /// step, or `None` when it had no doubled body to settle (so takeover skips re-evaluating it).
    steps: Vec<(Arc<Document>, Option<Arc<Document>>)>,
    model: solidcraft_doc::Model,
    /// What to say.
    said: Vec<String>,
    /// For a design edited meanwhile: the rebuilt bodies from before the edit, by base feature.
    first: BTreeMap<u64, ModelBody>,
    /// The bodies the design was saved without a step of that builds now, shown as rebuilt.
    now_built: NowBuilt,
    /// The design with those kept as saved, for Undo to give.
    as_saved: Option<Document>,
}

/// Leave out any body `step` still holds twice from an older version
/// ([`super::kept_body::settle_built_again`]), reusing results from `model` evaluated under
/// `validation`. Any synthetic feature (such as `Remove`) allocates at or above `*next_id` so it
/// never reuses an id issued to a later edit (#28014). Returns `Some` only when `step` changes.
fn settle_step_doc(
    step: &Arc<Document>,
    model: &solidcraft_doc::Model,
    saved: &SavedModel,
    opened: &Document,
    validation: solidcraft_kernel::Validation,
    next_id: &mut u64,
) -> Option<Arc<Document>> {
    if !super::kept_body::kept_as_saved(step).iter().any(|k| super::kept_body::rebuilt_not_removed(step, k)) {
        return None;
    }
    let mut doc = (**step).clone();
    let floor = (*next_id).max(doc.next_id);
    doc.next_id = floor;
    let marker = doc.marker.take();
    let mut eval = model.clone();
    eval.set_validation(validation);
    eval.evaluate(&doc);
    let mut on = Session::with_model(Arc::new(doc), solidcraft_doc::Visibility::default(), eval);
    let before = on.doc.clone();
    super::kept_body::settle_built_again(&mut on, saved, opened);
    if *on.doc == *before {
        return None;
    }
    let mut settled = (*on.doc).clone();
    if has_new_ids(step, &settled) {
        *next_id = (*next_id).max(settled.next_id);
    } else {
        settled.next_id = step.next_id;
    }
    if let Some(m) = marker {
        let visible: BTreeSet<u64> = step.features.iter().take(m).map(|f| f.id).collect();
        let at = settled.features.iter().rposition(|f| visible.contains(&f.id)).map_or(0, |i| i + 1);
        settled.marker = (at < settled.features.len()).then_some(at);
    }
    settled.name.clone_from(&step.name);
    Some(Arc::new(settled))
}

impl Drop for Recheck {
    /// A rebuild nobody takes any more stops at its next feature.
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

impl Recheck {
    /// A rebuild of `doc` under `validation`, compared with `shown`, what the design shows: for a
    /// design whose model is `saved` (another build's), or `None` for one edited since it opened
    /// or a model this machine kept. It starts when [`Session::begin_recheck`] says (a save that
    /// waits for it starts it too).
    pub(crate) fn start(
        doc: Arc<Document>,
        saved: Option<SavedModel>,
        shown: Arc<ModelState>,
        validation: solidcraft_kernel::Validation,
    ) -> Option<Arc<Recheck>> {
        let saved = saved.map(Arc::new);
        let id_floor = doc.next_id;
        Recheck::start_after(doc, saved.clone(), saved, None, Vec::new(), id_floor, shown, validation)
    }

    /// [`Recheck::start`] with no model to keep a body from: `names` only says how the design's
    /// pieces were named.
    pub(crate) fn start_named(
        doc: Arc<Document>,
        names: Option<Arc<SavedModel>>,
        shown: Arc<ModelState>,
        validation: solidcraft_kernel::Validation,
    ) -> Option<Arc<Recheck>> {
        let id_floor = doc.next_id;
        Recheck::start_after(doc, None, names, None, Vec::new(), id_floor, shown, validation)
    }

    /// The model that says how the design's pieces were named, for a rebuild started in this one's place.
    pub(crate) fn names(&self) -> Option<Arc<SavedModel>> {
        self.names.clone()
    }

    /// The saved model and opened design this rebuild compares against, when it can settle doubled
    /// bodies.
    fn saved_and_opened(&self) -> Option<(&SavedModel, &Document)> {
        match (&self.early, &self.saved) {
            (Some(early), _) => Some((&early.saved, &early.opened)),
            (None, Some(saved)) => Some((saved, &self.doc)),
            (None, None) => None,
        }
    }

    /// [`Recheck::start`], for a design edited (`early`) before its first rebuild ended: with no
    /// `saved`, since that is of the design as it opened. `steps` are undo/redo steps taken between
    /// edits that may still hold doubled bodies to settle on the rebuild's thread, with any
    /// synthetic features allocated at or above `id_floor`.
    fn start_after(
        doc: Arc<Document>,
        saved: Option<Arc<SavedModel>>,
        names: Option<Arc<SavedModel>>,
        early: Option<Arc<Early>>,
        steps: Vec<Arc<Document>>,
        id_floor: u64,
        shown: Arc<ModelState>,
        validation: solidcraft_kernel::Validation,
    ) -> Option<Arc<Recheck>> {
        let progress = Arc::new(solidcraft_doc::progress::Progress::default());
        let done: Arc<(Mutex<Option<Option<Rebuilt>>>, Condvar)> = Default::default();
        let on_end: Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>> = Default::default();
        let display: Arc<RebuiltDisplay> = Arc::default();
        let (watched, design, ended, slot, against) = (progress.clone(), doc.clone(), on_end.clone(), done.clone(), saved.clone());
        let named = names.clone();
        let edited = early.clone();
        let drawn = display.clone();
        let runs_on = design.runs_on.clone();
        let rebuild = move || {
            // Evaluated as an open that rebuilds first evaluates it ([`Session::opened_validating`]),
            // which first brings the stored body names of its imports in line with this version's
            // reader of their files (#13382). That build's results are kept up to the first
            // feature this build may make otherwise (its kernel families' numbers differ,
            // `SavedModel::up_to_first_changed`): only that feature and those after it are
            // evaluated. Else the design is evaluated whole.
            // An import evaluated again would take its stored body names by this reader's
            // numbering without the realign (#13382): a design whose kept model leaves one out is
            // evaluated whole, which realigns it first.
            let kept = against.as_ref().and_then(|saved| saved.up_to_first_changed(&design)).filter(|kept| !evaluates_an_import_again(&design, kept));
            let opened =
                solidcraft_doc::progress::watch(watched.clone(), || Session::opened_validating((*design).clone(), kept.as_ref(), validation));
            let mut opened = opened;
            // An import's parts are checked, and healed where the check fails them, after it is read. The
            // window takes what is healed as soon as the check ends, so the comparison is made with it: made
            // before, a shape could change later without a word (#12457).
            let healed =
                solidcraft_doc::progress::watch(watched.clone(), || super::file::settle_opened_imports(&mut opened, &solidcraft_kernel::Stop::new()));
            // The pieces a join split a body into, named as the saved design has them.
            let to_check = solidcraft_doc::progress::watch(watched.clone(), || super::piece_names::settle(&mut opened, named.as_deref()));
            let realigned = (*opened.doc != *design).then(|| opened.doc.clone());
            let design = opened.doc;
            let model = opened.model;
            // A cancelled rebuild may have been cut short: it is never taken.
            let rebuilt = (healed && !watched.is_cancelled()).then(|| {
                let state = model.state();
                let built = against.as_ref().map(|saved| saved.built_features()).unwrap_or_default();
                let refused = refused_ids(&model.results, &built);
                // Adopting a thinned file can already have rebuilt its missing steps in
                // the window. Compare with the file, even if the window now matches (#41946).
                let saved_state = against.as_ref().and_then(|saved| saved.final_state().ok());
                let original = saved_state.as_deref().unwrap_or(&shown);
                let spent = all_used_up(&design, refused.iter().copied(), original, &state);
                let (changes, unsaved) = differing_and_unsaved(original, (&model, &state), &design, &built, &spent);
                let mut differs: Vec<(String, u64, String)> =
                    changes.into_iter().map(|(body, why, _)| (body.name.clone(), body.feature, why.unwrap_or_default())).collect();
                differs.extend(unsaved.into_iter().map(|b| (b.name.clone(), b.feature, "the saved model does not have it".to_string())));
                // The bodies that differ are kept as saved here, not on the window's thread: the
                // comparison, freezing each body and evaluating the features that keep it take
                // seconds on a large design.
                let new = saved_state.as_ref().map(|saved| new_bodies(&design, &refused, saved, &state)).unwrap_or_default();
                let doubled = || against.as_ref().is_some_and(|saved| !super::kept_body::built_again(&design, &model, saved).is_empty());
                let keep = edited.is_some() || (against.is_some() && !(differs.is_empty() && refused.is_empty() && new.is_empty())) || doubled();
                let kept = keep.then(|| {
                    let mut start_doc = (*design).clone();
                    start_doc.next_id = start_doc.next_id.max(id_floor);
                    let mut on = Session::with_model(Arc::new(start_doc), solidcraft_doc::Visibility::default(), model.clone());
                    let Keeping { said, first, now_built, mut as_saved, before, .. } =
                        solidcraft_doc::progress::watch(watched.clone(), || match (&edited, &against) {
                            (Some(early), _) => keep_but_now_built(&mut on, early.now_built.clone(), |s, left| keep_edited(s, early, left)),
                            (None, Some(saved)) => keep_saved(&mut on, saved),
                            (None, None) => Keeping::default(),
                        });
                    let mut before = before.unwrap_or_else(|| on.undo.first().map_or_else(|| on.doc.clone(), |step| step.doc.clone()));
                    let mut settled_doc = (*on.doc).clone();
                    if !has_new_ids(&design, &settled_doc) {
                        settled_doc.next_id = design.next_id;
                    }
                    if !has_new_ids(&design, &before) && before.next_id != design.next_id {
                        let mut restored = (*before).clone();
                        restored.next_id = design.next_id;
                        before = Arc::new(restored);
                    }
                    if let Some(as_saved) = as_saved.as_mut().filter(|as_saved| !has_new_ids(&design, as_saved)) {
                        as_saved.next_id = design.next_id;
                    }
                    let kept_next = as_saved.as_ref().map_or(0, |as_saved| as_saved.next_id);
                    let mut next_id = id_floor.max(settled_doc.next_id).max(before.next_id).max(kept_next);
                    let step_basis = match (&edited, &against) {
                        (Some(early), _) => Some((early.saved.as_ref(), early.opened.as_ref())),
                        (None, Some(saved)) => Some((saved.as_ref(), design.as_ref())),
                        (None, None) => None,
                    };
                    let settled = solidcraft_doc::progress::watch(watched.clone(), || match step_basis {
                        Some((saved, opened)) => steps
                            .iter()
                            .take_while(|_| !watched.is_cancelled())
                            .map(|step| (step.clone(), settle_step_doc(step, &model, saved, opened, validation, &mut next_id)))
                            .collect(),
                        None => Vec::new(),
                    });
                    KeptDesign { doc: settled_doc, before, steps: settled, model: on.model, said, first, now_built, as_saved }
                });
                let hardware = if kept.is_some() { Vec::new() } else { hardware_differing(&shown, &model.state(), &design, &[]) };
                let sketches = sketches_differing(&shown, &model.state(), &design);
                let (taken, of) = kept.as_ref().map_or_else(|| (design.clone(), &model), |kept| (Arc::new(kept.doc.clone()), &kept.model));
                let ahead = solidcraft_doc::progress::watch(watched.clone(), || taken_ahead(taken, of));
                Rebuilt { model, realigned, differs, refused, new, hardware, sketches, to_check, kept, ahead }
            });
            let rebuilt = rebuilt.filter(|_| !watched.is_cancelled());
            let state = rebuilt.as_ref().map(|r| r.kept.as_ref().map_or(&r.model, |kept| &kept.model).state());
            if let Ok(mut done) = slot.0.lock() {
                *done = Some(rebuilt);
            }
            slot.1.notify_all();
            // After the rebuild is handed out: a save waiting for it draws nothing.
            if let Some(state) = state {
                drawn.make(&state, || !watched.is_cancelled());
            }
            drawn.end();
            if let Some(wake) = ended.lock().ok().and_then(|f| f.clone()) {
                wake();
            }
        };
        // Captured here, not where the rebuild starts: the window starts it later, from its own frame.
        let rebuild = solidcraft_doc::worker_scope::carrying(move || runs_on.run(rebuild));
        let failed = (done.clone(), display.clone());
        let spawn = move || {
            if let Err(e) = solidcraft_kernel::kernel_thread("open-rebuild").spawn(rebuild) {
                log::info!("the design is not rebuilt beside the window: {e}");
                // Nothing to wait for: the design keeps the model it shows.
                if let Ok(mut done) = failed.0.0.lock() {
                    *done = Some(None);
                }
                failed.0.1.notify_all();
                failed.1.end();
            }
        };
        let waiting: Box<dyn FnOnce() + Send> = Box::new(spawn);
        Some(Arc::new(Recheck {
            doc,
            saved,
            names,
            early,
            progress,
            done,
            display,
            on_end,
            told: Vec::new(),
            id_floor,
            within: solidcraft_io::vfs::current_scope(),
            waiting: Mutex::new(Some(waiting)),
        }))
    }

    /// This rebuild, not started yet, with what one before it found (see [`Recheck::told`]).
    fn telling(self: Arc<Self>, told: Vec<(String, String)>) -> Arc<Self> {
        match Arc::try_unwrap(self) {
            Ok(mut recheck) => {
                recheck.told = told;
                Arc::new(recheck)
            }
            Err(shared) => shared,
        }
    }

    /// Start the rebuild, once.
    fn begin(&self) {
        if let Some(spawn) = self.waiting.lock().ok().and_then(|mut w| w.take()) {
            spawn();
        }
    }

    /// Whether the rebuild has started.
    fn begun(&self) -> bool {
        self.waiting.lock().map(|w| w.is_none()).unwrap_or(true)
    }

    /// Wait until the rebuild has ended, or until `cancelled` says so, looked at now and then:
    /// whether it has ended.
    fn ended_unless(&self, cancelled: impl Fn() -> bool) -> bool {
        const LOOK: std::time::Duration = std::time::Duration::from_millis(50);
        let (slot, ended) = &*self.done;
        let Ok(mut done) = slot.lock() else { return false };
        while done.is_none() {
            if cancelled() {
                return false;
            }
            let Ok((again, _)) = ended.wait_timeout(done, LOOK) else { return false };
            done = again;
        }
        true
    }

    /// The rebuild: `None` while it runs or its display is made (with `wait`, waiting for the
    /// rebuild alone to end first), `Some(None)` when it was cut short.
    fn rebuilt(&self, wait: bool) -> Option<Option<Rebuilt>> {
        if !wait && !self.display.ended() {
            return None;
        }
        let (slot, ended) = &*self.done;
        let mut done = slot.lock().ok()?;
        while wait && done.is_none() {
            done = ended.wait(done).ok()?;
        }
        done.as_ref().map(Clone::clone)
    }
}

impl Session {
    /// Whether this design opened as another build's saved model and is being rebuilt beside
    /// the window ([`Session::settle_recheck`]).
    pub fn rechecking(&self) -> bool {
        self.recheck.is_some()
    }

    /// Start the rebuild beside the window ([`Session::settle_recheck`]), if it has not started:
    /// for the window once it is idle.
    pub fn begin_recheck(&self) {
        if let Some(recheck) = &self.recheck {
            recheck.begin();
        }
    }

    /// Have the rebuild make what a window drawing at `quality` draws its bodies from, on its own
    /// threads, before [`Session::settle_recheck`] gives it to the window (one that waits for the
    /// rebuild, a save's, does not wait for this). Asked before the rebuild starts, and again
    /// while it runs when the quality may have changed.
    pub fn draw_recheck_at(&self, quality: DisplayQuality) {
        if let Some(recheck) = &self.recheck
            && let Ok(mut asked) = recheck.display.quality.lock()
        {
            *asked = Some(quality);
        }
    }

    /// Whether a rebuild is waiting for the window to be idle before it starts.
    pub fn recheck_waiting(&self) -> bool {
        self.recheck.as_ref().is_some_and(|r| !r.begun())
    }

    /// Call `wake` when the rebuild ends, so the window takes it. Set before
    /// [`Session::settle_recheck`] looks: a rebuild that ends between the two still wakes it.
    pub fn on_recheck_end(&self, wake: Arc<dyn Fn() + Send + Sync>) {
        let Some(recheck) = &self.recheck else { return };
        if let Ok(mut slot) = recheck.on_end.lock() {
            *slot = Some(wake);
        }
    }

    /// Make `realigned`, the design with its imports' body names as this version's reader numbers
    /// them, the design: nothing unsaved when the design had nothing unsaved, as when an open
    /// realigns them before it evaluates ([`Session::opened`]). Edits made since are kept as
    /// they were (the rebuild is of the design as it is now).
    fn take_realigned(&mut self, realigned: Arc<Document>) {
        let clean = !self.document_differs();
        self.take_piece_names(&realigned);
        // The undo and redo steps taken before now hold the imports as they were read: each one
        // that still holds an import exactly so takes it realigned, so taking the step never
        // brings the old body numbering back (nor makes a design with nothing unsaved unsaved).
        let moved: Vec<(&solidcraft_doc::Feature, &solidcraft_doc::Feature)> = realigned
            .features
            .iter()
            .filter(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Import { .. }))
            .filter_map(|new| self.doc.feature(new.id).filter(|old| *old != new).map(|old| (old, new)))
            .collect();
        let moved_none = moved.is_empty();
        if !moved_none {
            for step in self.undo.iter_mut().chain(&mut self.redo) {
                if !step.doc.features.iter().any(|f| moved.iter().any(|(old, _)| f == *old)) {
                    continue;
                }
                let mut doc = (*step.doc).clone();
                for feature in &mut doc.features {
                    if let Some((_, new)) = moved.iter().find(|(old, _)| feature == *old) {
                        feature.clone_from(new);
                    }
                }
                step.doc = Arc::new(doc);
                // Its results were the import's as it was read.
                step.evaluated = None;
            }
        }
        let mut doc = Arc::unwrap_or_clone(realigned);
        // Named after the file a save gave it meanwhile, as the design is now.
        doc.name.clone_from(&self.doc.name);
        self.set_doc(doc);
        // A step that now holds the design as it is shares it, as a step taken of it does:
        // taking it then changes only what it changed (a Show or Hide evaluates nothing).
        if !moved_none {
            for step in self.undo.iter_mut().chain(&mut self.redo) {
                if !Arc::ptr_eq(&step.doc, &self.doc) && *step.doc == *self.doc {
                    step.doc = self.doc.clone();
                }
            }
        }
        self.commit_design_token();
        if clean {
            self.saved = self.doc.clone();
        }
    }

    /// The faces of rounds have their names of today ([`super::round_names`]), in the undo and redo steps
    /// too: after an edit the saved bodies no longer say which faces they were.
    fn rounds_named(&mut self) {
        for step in self.undo.iter_mut().chain(&mut self.redo).filter(|step| step.doc.rounds_named_before) {
            Arc::make_mut(&mut step.doc).rounds_named_before = false;
        }
        if self.doc.rounds_named_before {
            let saved = Arc::ptr_eq(&self.saved, &self.doc);
            self.doc_mut().rounds_named_before = false;
            if saved {
                self.saved = self.doc.clone();
            }
        }
    }

    /// The names of the pieces joins split bodies into are settled ([`super::piece_names`]), in the undo
    /// and redo steps too, so what to check is said once.
    fn pieces_named(&mut self) {
        let active_unstitch = |doc: &Document| doc.has_active_unsettled_unstitch();
        for step in self
            .undo
            .iter_mut()
            .chain(&mut self.redo)
            .filter(|step| step.doc.pieces_named_before || step.doc.rounds_named_before || active_unstitch(&step.doc))
        {
            let doc = Arc::make_mut(&mut step.doc);
            (doc.pieces_named_before, doc.rounds_named_before) = (false, false);
            super::piece_names::clear_active_unsettled_unstitches(doc);
        }
        let clear_u = active_unstitch(&self.doc);
        if !self.doc.pieces_named_before && !self.doc.rounds_named_before && !clear_u {
            return;
        }
        let saved = Arc::ptr_eq(&self.saved, &self.doc);
        let doc = self.doc_mut();
        (doc.pieces_named_before, doc.rounds_named_before) = (false, false);
        if clear_u {
            super::piece_names::clear_active_unsettled_unstitches(doc);
        }
        if saved {
            self.saved = self.doc.clone();
        }
    }

    /// Take the names of the pieces joins split bodies into, stored in `from`, this design as the
    /// rebuild beside the window has it ([`super::piece_names`]), into the design and its undo and
    /// redo steps, so no step brings the other names back.
    fn take_piece_names(&mut self, from: &Document) {
        for step in self.undo.iter_mut().chain(&mut self.redo) {
            let mut doc = (*step.doc).clone();
            if super::piece_names::take(&mut doc, from) {
                step.doc = Arc::new(doc);
                step.evaluated = None;
            }
        }
        let mut doc = (*self.doc).clone();
        if super::piece_names::take(&mut doc, from) {
            self.set_doc(doc);
            self.commit_design_token();
        }
    }

    /// For a job beside the window whose step was refused on a design that still shows another
    /// build's saved model: wait for the rebuild ([`Session::settle_recheck`]) and take it here,
    /// so the step can be tried on the bodies this build makes. The saved ones can hold a step
    /// back that this build's do not (#33240), and the window takes no rebuild while a feature
    /// editor is open. A design edited since is rebuilt here as it is now.
    ///
    /// Only when the rebuild shows the bodies the design shows: what came out differently is for
    /// the window to say and to keep. False when nothing was taken; the design is then as it was.
    /// Never on the window's own thread, which must not wait: only on a copy whose work is watched
    /// ([`solidcraft_doc::progress::watch`]), and it ends when that is cancelled.
    pub(crate) fn take_matching_rebuild(&mut self) -> bool {
        if !self.is_copy
            || solidcraft_doc::progress::current().is_none()
            || self.live_links.is_some()
            || self.active_sketch.is_some()
            || self.provisional
        {
            return false;
        }
        let Some(shared) = self.recheck.clone() else { return false };
        let recheck = if edited(&shared.doc, &self.doc) {
            let again = self.rebuilding_within(|| Recheck::start_named(self.doc.clone(), shared.names(), self.model.state(), self.validation()));
            let Some(again) = again else {
                return false;
            };
            again
        } else {
            shared
        };
        recheck.begin();
        let stop = self.stop.clone();
        if !recheck.ended_unless(|| solidcraft_doc::progress::cancelled() || stop.is_stopped()) {
            return false;
        }
        let same =
            recheck.rebuilt(true).flatten().is_some_and(|r| r.kept.is_none() && r.differs.is_empty() && r.refused.is_empty() && r.new.is_empty());
        if !same {
            return false;
        }
        self.recheck = Some(recheck);
        self.settle_recheck(true);
        !self.rechecking()
    }

    /// Take the rebuild of a design that opened as another build's saved model, once it has
    /// ended (with `wait`, waiting for it): the design's model becomes this build's, and what
    /// came out differently is said, per body and the feature that made it. Against the saved
    /// model, a body that differs is kept as it was saved, as an open that rebuilt first keeps it
    /// ([`keep_saved_model`]). A design edited meanwhile is rebuilt again as it is now, beside
    /// the window, and compared with what it shows then. Nothing during a live edit or an open
    /// sketch, which a refresh would end (a later call does it). Returns what to say: empty when
    /// nothing differed or nothing was taken. Taking a rebuild that matches costs the window
    /// only a refresh that reuses every result, and the bodies' display is made already when the
    /// window asked for it ([`Session::draw_recheck_at`]).
    pub fn settle_recheck(&mut self, wait: bool) -> Vec<String> {
        // What the rebuild settles is no change of the user's: rows checked before stay checked.
        self.keeping_row_checks(false, |s| Ok(s.take_recheck(wait))).unwrap_or_default()
    }

    /// Take the rebuilds `done` took, a copy of this session ([`Session::scratch`]) a save ran on,
    /// so that none of them runs here again and the next save has none to wait for (#45861). Each
    /// is taken as [`Session::settle_recheck`] takes it, and only for the design it is of: one
    /// edited since is rebuilt as it is now, as always. What they say, the save has said. Nothing
    /// during a live edit or an open sketch, as there, and nothing where neither had one. It is this
    /// session's design, so its own folders count here, not those of whoever saved.
    pub fn take_rebuilds_of(&mut self, done: &Session) {
        if self.recheck.is_none() || done.rebuilds_taken.is_empty() {
            return;
        }
        let mut took = false;
        self.rebuilds_taken.clone_from(&done.rebuilds_taken);
        while let Some(recheck) = self.recheck.clone().filter(|recheck| self.took_in_a_copy(recheck)) {
            solidcraft_io::vfs::scoped(self.changed_within.clone(), || self.settle_recheck(false));
            if self.recheck.as_ref().is_some_and(|left| Arc::ptr_eq(left, &recheck)) {
                break;
            }
            took = true;
        }
        self.rebuilds_taken = Vec::new();
        // The names the save pinned in the copy, which the file has.
        if took && !self.rechecking() {
            self.pin_body_names();
            self.pin_dropped_link_names();
        }
    }

    /// Whether a copy of this session took `recheck` ([`Session::take_rebuilds_of`]): it has ended.
    fn took_in_a_copy(&self, recheck: &Arc<Recheck>) -> bool {
        !self.is_copy && self.rebuilds_taken.iter().any(|taken| Arc::ptr_eq(taken, recheck))
    }

    /// Have `next`, a rebuild of the design as it is now, which has not started, run beside the
    /// window; or, in its place, the one a copy took of the same design ([`Session::take_rebuilds_of`])
    /// within the same folders.
    fn rebuild_again(&mut self, next: Option<Arc<Recheck>>) {
        let same = |taken: &Recheck| !edited(&taken.doc, &self.doc) && next.as_ref().is_none_or(|next| next.within == taken.within);
        let taken = self.rebuilds_taken.iter().rev().find(|taken| !self.is_copy && same(taken)).cloned();
        self.recheck = taken.or(next);
    }

    fn take_recheck(&mut self, wait: bool) -> Vec<String> {
        let Some(recheck) = self.recheck.take() else { return Vec::new() };
        if self.live_links.is_some() || self.active_sketch.is_some() || self.provisional {
            self.recheck = Some(recheck);
            return Vec::new();
        }
        if wait {
            recheck.begin();
        }
        let Rebuilt { model: rebuilt, realigned, differs, refused, new, hardware, sketches, to_check, kept, ahead } =
            match recheck.rebuilt(wait || self.took_in_a_copy(&recheck)) {
                None => {
                    self.recheck = Some(recheck);
                    return Vec::new();
                }
                Some(None) => return Vec::new(),
                Some(Some(rebuilt)) => rebuilt,
            };
        if self.is_copy {
            self.rebuilds_taken.push(recheck.clone());
        }
        let ids_fresh = self.issued_ids <= recheck.id_floor;
        // Any change to the design meanwhile (a feature, a parameter, the timeline marker, a link)
        // can change what it builds, and the design the bodies were kept in is the one rebuilt.
        if !Arc::ptr_eq(&recheck.doc, &self.doc) && edited(&recheck.doc, &self.doc) {
            if let Some(realigned) = &realigned {
                self.take_piece_names(realigned);
            }
            // Undoing the edit gives the design as it opened, each body there once, and any step
            // between edits made during the rebuild does too. The steps have the names of today
            // by now, so each design is looked for with them.
            if let Some(kept) = &kept {
                if kept.before != recheck.doc && (ids_fresh || !has_new_ids(&recheck.doc, &kept.before)) {
                    let mut opened = (*recheck.doc).clone();
                    if let Some(realigned) = &realigned {
                        super::piece_names::take(&mut opened, realigned);
                    }
                    self.issued_ids = self.issued_ids.max(kept.before.next_id);
                    self.settle_steps(&opened, &kept.before);
                }
                self.apply_settled_steps(&kept.steps, realigned.as_deref(), false, ids_fresh);
            }
            self.rounds_named();
            // The next rebuild settles the names of the pieces the edit made, of a join it switched
            // on; those stored now are not looked at again.
            // Edited meanwhile: what was worked out is of the design before the edit, and is not
            // taken. It is rebuilt again as it is now; of the bodies that came out differently,
            // those the edit leaves as they were are still kept as saved ([`keep_edited`]).
            let early = recheck.early.clone().or_else(|| {
                let (saved, state) = (
                    recheck.saved.clone().filter(|_| !(differs.is_empty() && refused.is_empty() && new.is_empty()) || kept.is_some())?,
                    rebuilt.state(),
                );
                let bodies = differs.iter().map(|(name, _, why)| (name.clone(), why.clone())).collect();
                let now_built = kept.as_ref().map(|kept| kept.now_built.clone()).unwrap_or_default();
                Some(Arc::new(Early { saved, opened: recheck.doc.clone(), model: rebuilt.clone(), rebuilt: state, bodies, now_built, refused, new }))
            });
            if early.is_some() {
                let steps = self.unsettled_steps();
                let id_floor = self.issued_ids.max(self.doc.next_id);
                let next = self.rebuilding_within(|| {
                    Recheck::start_after(self.doc.clone(), None, None, early, steps, id_floor, self.model.state(), self.validation())
                });
                self.rebuild_again(next);
                let later = if wait { self.settle_recheck(true) } else { Vec::new() };
                return said_before(to_check, sketches, later);
            }
            // With no saved model to keep one from, what came out differently is said.
            let mut told = recheck.told.clone();
            for (body, _, why) in differs {
                if !told.iter().any(|(b, _)| *b == body) {
                    told.push((body, why));
                }
            }
            let next = self.rebuilding_within(|| Recheck::start(self.doc.clone(), None, self.model.state(), self.validation()));
            self.rebuild_again(next.map(|again| again.telling(told)));
            let later = if wait { self.settle_recheck(true) } else { Vec::new() };
            return said_before(to_check, sketches, later);
        }
        // If edits were made and undone back to `recheck.doc` while this rebuild ran, any
        // synthetic features allocated on the worker thread could reuse those undone edits' ids
        // (#28014): restart once above the current `issued_ids`.
        let new_ids = |k: &KeptDesign| [&k.doc, &*k.before].into_iter().chain(&k.as_saved).any(|doc| has_new_ids(&recheck.doc, doc));
        if !ids_fresh && kept.as_ref().is_some_and(new_ids) {
            let steps = self.unsettled_steps();
            let id_floor = self.issued_ids.max(self.doc.next_id);
            self.recheck = self.rebuilding_within(|| {
                Recheck::start_after(
                    self.doc.clone(),
                    recheck.saved.clone(),
                    recheck.names.clone(),
                    recheck.early.clone(),
                    steps,
                    id_floor,
                    self.model.state(),
                    self.validation(),
                )
            });
            let later = if wait { self.settle_recheck(true) } else { Vec::new() };
            return to_check.into_iter().chain(later).collect();
        }
        self.pieces_named();
        log::info!("the design rebuilt beside the window is taken ({} bodies)", rebuilt.state().bodies.len());
        if let Some(realigned) = realigned {
            // Its imports' body names as this version's reader numbers them: the design as an
            // open that rebuilt first opens it, so nothing unsaved is made of it.
            self.take_realigned(realigned);
        }
        // The undo and redo steps taken until now keep the other build's results
        // ([`crate::Snapshot::evaluated`]) under this build's fingerprints: taking one would bring
        // that build's bodies back as this build's model. They are evaluated again instead.
        self.forget_step_evaluations();
        let clean = !self.document_differs();
        if let Some(KeptDesign { mut doc, before, steps, model, said, first, as_saved, .. }) = kept {
            let kept_next = as_saved.as_ref().map_or(0, |as_saved| as_saved.next_id);
            self.issued_ids = self.issued_ids.max(before.next_id).max(doc.next_id).max(kept_next);
            self.take_settled(before);
            let checked = self.apply_settled_steps(&steps, None, true, ids_fresh);
            if let Some((saved, opened)) = recheck.saved_and_opened() {
                self.settle_remaining_steps(saved, opened, &rebuilt, &checked);
            }
            // Named after the file a save gave it meanwhile, as the design is now.
            doc.name.clone_from(&self.doc.name);
            // The bodies that differ, kept as saved on the rebuild's thread: one undo step that
            // gives the rebuilt bodies back, and a design that is another one for plugins.
            let changed = doc != *self.doc;
            let before = Snapshot::of(self, LABEL);
            if changed {
                self.set_doc(doc);
                self.commit_design_token();
            }
            self.take_model(model, ahead.as_ref());
            self.kept_watch.unedited(first);
            if self.read_only && clean {
                self.saved = self.doc.clone();
                self.forget_dirty_answer();
            }
            if changed {
                self.undo.push(before);
                self.trim_undo_history();
            }
            if let Some(as_saved) = as_saved {
                push_as_saved(self, as_saved);
            }
            return said.into_iter().chain(sketches).chain(to_check).collect();
        }
        // The rebuild's results become the model's (on the design as it is now: nothing is
        // evaluated here).
        self.take_model(rebuilt, ahead.as_ref());
        if self.read_only && clean {
            self.saved = self.doc.clone();
            self.forget_dirty_answer();
        }
        // Edited before the first rebuild ended: the saved shape is gone from the window, so the
        // file is the one place that has it.
        let state = self.model.state();
        let told: Vec<String> =
            recheck.told.iter().filter(|(body, _)| state.body(body).is_some()).map(|(body, why)| edited_before_known(body, why)).collect();
        let told_of = |body: &str| recheck.told.iter().any(|(b, _)| b == body) && state.body(body).is_some();
        differs
            .into_iter()
            .filter(|(body, _, _)| !told_of(body))
            .map(|(body, feature, why)| {
                let feature = self.doc.feature(feature).map_or_else(|| format!("F{feature}"), |f| f.name.clone());
                format!("{body} ({feature}) came out differently when this version of SolidCraft rebuilt the design ({why}): it is shown as rebuilt")
            })
            .chain(told)
            .chain(hardware)
            .chain(sketches)
            .chain(to_check)
            .collect()
    }

    /// Make `settled`, the design as it opened without the bodies that were only there twice, the
    /// design, in the undo and redo steps too that hold it as it opened (a Hide): it is part of
    /// opening the design, so no step brings them back. The model is the caller's to take.
    fn take_settled(&mut self, settled: Arc<Document>) {
        let mut settled = Arc::unwrap_or_clone(settled);
        // Named after the file a save gave it meanwhile, as the design is now.
        settled.name.clone_from(&self.doc.name);
        if settled == *self.doc {
            return;
        }
        let opened = self.doc.clone();
        self.set_doc(settled);
        self.commit_design_token();
        self.settle_steps(&opened, &self.doc.clone());
    }

    /// Have the undo and redo steps that hold the design `opened` hold `settled`, the same without
    /// the bodies that were only there twice ([`Session::take_settled`]).
    fn settle_steps(&mut self, opened: &Document, settled: &Arc<Document>) {
        for step in self.undo.iter_mut().chain(&mut self.redo).filter(|step| !edited(opened, &step.doc)) {
            if step.doc.name == settled.name {
                step.doc = settled.clone();
            } else {
                let mut doc = (**settled).clone();
                doc.name.clone_from(&step.doc.name);
                step.doc = Arc::new(doc);
            }
            step.evaluated = None;
        }
    }

    /// Undo and redo steps that still hold an un-removed kept body and differ from the design as
    /// it is now, deduplicated so each distinct step is settled once on the rebuild's thread.
    fn unsettled_steps(&self) -> Vec<Arc<Document>> {
        let mut out: Vec<Arc<Document>> = Vec::new();
        for step in self.undo.iter().chain(&self.redo) {
            if !edited(&self.doc, &step.doc)
                || !super::kept_body::kept_as_saved(&step.doc).iter().any(|k| super::kept_body::rebuilt_not_removed(&step.doc, k))
                || out.iter().any(|seen| !edited(seen, &step.doc))
            {
                continue;
            }
            out.push(step.doc.clone());
        }
        out
    }

    /// Apply steps settled on the rebuild's thread to every matching undo and redo step, returning
    /// the original step documents that were handled (whether changed or confirmed unchanged).
    /// Steps that allocated synthetic feature ids while the session issued newer ids are skipped so
    /// a later pass re-settles them above [`Session::issued_ids`]. When `realigned` is given, steps
    /// in `self.undo` and `self.redo` already carry its piece and round names; when `clear_named`
    /// is set, [`Session::pieces_named`] has already cleared their pending-name flags.
    fn apply_settled_steps(
        &mut self,
        steps: &[(Arc<Document>, Option<Arc<Document>>)],
        realigned: Option<&Document>,
        clear_named: bool,
        ids_fresh: bool,
    ) -> Vec<Arc<Document>> {
        let align = |doc: &Arc<Document>| {
            let clear_u = doc.has_active_unsettled_unstitch();
            let needs_clear = clear_named && (doc.pieces_named_before || doc.rounds_named_before || clear_u);
            if realigned.is_none() && !needs_clear {
                return doc.clone();
            }
            let mut copy = (**doc).clone();
            if let Some(realigned) = realigned {
                super::piece_names::take(&mut copy, realigned);
            }
            if needs_clear {
                (copy.pieces_named_before, copy.rounds_named_before) = (false, false);
                if clear_u {
                    super::piece_names::clear_active_unsettled_unstitches(&mut copy);
                }
            }
            Arc::new(copy)
        };
        let mut checked = Vec::with_capacity(steps.len());
        for (was, settled) in steps {
            let key = align(was);
            if let Some(settled) = settled {
                if !ids_fresh && has_new_ids(was, settled) {
                    continue;
                }
                let settled = align(settled);
                self.issued_ids = self.issued_ids.max(settled.next_id);
                self.settle_steps(&key, &settled);
            }
            checked.push(key);
        }
        checked
    }

    /// Settle any remaining undo or redo step that still holds a doubled body (for instance, an
    /// edit made and undone before the first rebuild ended, now sitting in the redo stack),
    /// skipping step documents already checked on the rebuild's thread.
    fn settle_remaining_steps(&mut self, saved: &SavedModel, opened: &Document, model: &solidcraft_doc::Model, checked: &[Arc<Document>]) {
        let validation = self.validation();
        let pending = self.unsettled_steps();
        let mut next_id = self.issued_ids.max(self.doc.next_id);
        for step in &pending {
            if checked.iter().any(|done| !edited(done, step)) {
                continue;
            }
            if let Some(settled) = settle_step_doc(step, model, saved, opened, validation, &mut next_id) {
                self.issued_ids = self.issued_ids.max(settled.next_id);
                self.settle_steps(step, &settled);
            }
        }
        self.issued_ids = self.issued_ids.max(next_id);
    }

    /// Make `model`, a rebuild's, the design's model, evaluated for the design as it is now by
    /// the refresh alone, waiting for the checks of any feature it builds as the rebuild did. An
    /// evaluation of its own before the refresh made two passes over the timeline on the
    /// window's thread when the rebuild kept no placement-only proof (a construction axis, say).
    /// What the refresh would evaluate, the rebuild's thread has (`ahead`, [`taken_ahead`]).
    fn take_model(&mut self, mut model: solidcraft_doc::Model, ahead: Option<&solidcraft_doc::Model>) {
        model.set_validation(self.validation());
        // A live preview that takes the rebuild (#33240) goes on as a preview.
        model.set_preview_as(&self.model);
        self.model = model;
        #[cfg(test)]
        let before = self.model.recomputed;
        let offered = self.model.primed_count();
        if let Some(ahead) = ahead {
            self.model.prime_also(ahead);
        }
        let background = std::mem::replace(&mut self.background_checks, false);
        self.refresh();
        self.note_body_origins();
        self.note_copied_bodies();
        let clean = !self.document_differs();
        super::old_sections::keep_faces(&mut self.doc, &mut self.model);
        if clean {
            self.saved = self.doc.clone();
            self.forget_dirty_answer();
        }
        self.background_checks = background;
        self.model.unprime_after(offered);
        #[cfg(test)]
        TAKING.with(|n| n.set(self.model.recomputed - before));
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{PROBES, PUT, RIM_POINTS, SOLVES, TAKING, difference};
    use crate::Session;
    use std::sync::Arc;

    /// The rebuild beside the window of a design with an imported STEP file brings the import's
    /// stored body names in line with this version's reader first (#13382), as an open that
    /// rebuilds first does, and the design takes them with nothing unsaved. Here the reader that
    /// inserted the file left its first body out, so every stored name and tree index after it
    /// is one lower; the design shows this version's bodies meanwhile.
    #[test]
    fn the_rebuild_beside_the_window_realigns_an_import_with_nothing_unsaved() {
        use solidcraft_doc::FeatureKind;
        use solidcraft_doc::kernel::StepNode;
        let dir = tempfile::tempdir().unwrap();
        let step = dir.path().join("parts.step");
        let mut src = Session::default();
        for (k, (name, size)) in [("Small", [10, 10, 10]), ("Long", [40, 6, 6]), ("Tall", [8, 8, 30])].into_iter().enumerate() {
            let made = src.execute("component.create", &json!({"name": name})).unwrap();
            src.execute("solid.box", &json!({"length": size[0], "width": size[1], "height": size[2], "body_name": name})).unwrap();
            src.execute("component.activate", &json!({"component": 0})).unwrap();
            if k > 0 {
                src.execute("occurrence.move", &json!({"occurrence": made["occurrence"], "translate": [100 * k, 0, 0], "space": "world"})).unwrap();
            }
        }
        src.execute("file.export", &json!({"path": step})).unwrap();
        let mut s = Session::default();
        s.execute("file.insert_step", &json!({"path": step})).unwrap();
        let mut older = (*s.doc).clone();
        let f = older.features.iter_mut().find(|f| matches!(f.kind, FeatureKind::Import { .. })).unwrap();
        f.body_names.remove(0);
        fn renumber(nodes: &mut [StepNode]) {
            for n in nodes {
                n.bodies = n.bodies.iter().filter(|b| **b != 0).map(|b| b - 1).collect();
                renumber(&mut n.children);
            }
        }
        if let FeatureKind::Import { components, .. } = &mut f.kind {
            renumber(components);
        }
        let first = Session::opened(older.clone(), None);
        let mut shown = Session::with_model(Arc::new(older), solidcraft_doc::Visibility::default(), s.model.clone());
        shown.mark_saved();
        // Steps taken before the rebuild lands (a Show or Hide) hold the import as it was read.
        shown.undo.push(crate::Snapshot::of(&shown, "Hide"));
        shown.redo.push(crate::Snapshot::of(&shown, "Show"));
        shown.recheck = super::Recheck::start(shown.doc.clone(), None, shown.model.state(), shown.validation());
        let said = shown.settle_recheck(true);
        assert!(said.is_empty(), "each body kept its name: {said:?}");
        assert!(!shown.rechecking() && !shown.is_dirty(), "realigned as an open realigns it: nothing unsaved");
        assert_eq!(shown.doc.features, first.doc.features, "the design an open that rebuilt first gives");
        for step in shown.undo.iter().chain(&shown.redo) {
            assert_eq!(step.doc.features, first.doc.features, "{}: the step takes the import realigned", step.label);
            assert!(step.evaluated.is_none());
        }
        shown.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(shown.doc.features, first.doc.features, "undo keeps the realigned import");
        assert!(!shown.is_dirty(), "nothing unsaved");
        let volumes = |s: &Session| -> Vec<(String, f64)> {
            s.model.state().bodies.iter().map(|b| (b.name.clone(), solidcraft_kernel::measure(&b.body).unwrap().volume)).collect()
        };
        assert_eq!(volumes(&shown), volumes(&first));
    }

    /// A design saved before sketches were numbered (its sketch's tag names no sketch solve)
    /// opens showing its saved model at once, and the rebuild beside the window solves the sketch
    /// again, so a solve an older solver left does not outlive the fix. The extrusion comes out
    /// the same, so only the sketch is said to have moved and the model becomes this build's.
    #[test]
    fn the_rebuild_beside_the_window_solves_again_a_sketch_saved_before_sketches_were_numbered() {
        use cad_values::Vec2;
        use solidcraft_doc::{Document, FeatureKind, Operation, PlaneRef, ProfileSel, SketchId};
        let mut doc = Document::new("old sketch");
        let mut sk = solidcraft_sketch::Sketch::new();
        let p = [Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)].map(|q| sk.add_point(q, None).unwrap());
        for k in 0..4 {
            sk.add_line_pts(p[k], p[(k + 1) % 4], None).unwrap();
        }
        let sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
        doc.add_feature(
            FeatureKind::Extrude {
                thin: None,
                sketch: SketchId(sketch),
                profiles: ProfileSel::All,
                extent: serde_json::from_value(json!({"distance": "10"})).unwrap(),
                operation: Operation::NewBody,
                targets: Vec::new(),
                target_features: Vec::new(),
            },
            None,
        )
        .unwrap();
        let opened = Session::opened(doc, None);
        let first_x = |s: &Session| s.model.state().sketch(sketch).expect("solved").sketch.points[0].pos.x;
        let here = first_x(&opened);
        let mut saved = opened.model.saved(&opened.doc).expect("saved model");
        // As an older build saved it: no sketch number, and its solver left the first point elsewhere.
        for s in saved.records["sketches"].as_array_mut().unwrap().iter_mut().filter(|s| s["feature"] == json!(sketch)) {
            let mut sk: solidcraft_sketch::Sketch = serde_json::from_value(s["sketch"].clone()).unwrap();
            sk.points[0].pos.x += 1.0;
            s["sketch"] = serde_json::to_value(&sk).unwrap();
        }
        for f in saved.records["features"].as_array_mut().unwrap() {
            f["results"] = json!({});
        }
        let validation = opened.validation();
        let Ok(mut shown) = Session::opened_from_another_build((*opened.doc).clone(), &saved, validation) else {
            panic!("an older tag is no reason to refuse the saved model");
        };
        assert!((first_x(&shown) - (here + 1.0)).abs() < 1e-9, "shown as saved at once");
        shown.recheck = super::Recheck::start(shown.doc.clone(), Some(saved), shown.model.state(), validation);
        let said = shown.settle_recheck(true);
        // The extrusion is the same; the sketch moved, which is said (#39671).
        assert!(matches!(said.as_slice(), [line] if line.starts_with("Sketch1 came out") && line.contains("moved by up to 1.000 mm")), "{said:?}");
        assert!((first_x(&shown) - here).abs() < 1e-9, "solved again by this build");
    }

    /// #37961: taking the rebuild evaluates nothing on the window's thread where a sketch no
    /// longer builds: the features after it are taken as rebuilt, and so are they at the next
    /// refresh, though the cache has no room for them (a design of many bodies).
    #[test]
    fn taking_the_rebuild_of_a_design_with_a_failed_sketch_evaluates_nothing() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let drawn = s
            .execute(
                "sketch.draw.dimensioned",
                &json!({"command": "sketch.rectangle.center", "params": {"center": [0, 0], "corner": [20, 10]}, "dimensions": {"width": 40, "height": 20}}),
            )
            .unwrap();
        let width = drawn["dimensions"]["width"]["param"].as_str().unwrap().to_string();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.extrude", &json!({"distance": 5})).unwrap();
        s.execute("solid.box", &json!({"body_name": "Block", "corner": [100, 0, 0], "length": 10, "width": 20, "height": 30})).unwrap();
        s.execute("solid.fillet", &json!({"edges": [[110, 10, 30]], "radius": 2})).unwrap();
        // A width the sketch cannot take: `parameters.change` refuses it, so it is set in the design.
        let mut doc = (*s.doc).clone();
        doc.change_param(&width, "-10", None, None).unwrap();
        s.set_doc(doc);
        s.refresh();
        let failed = |s: &Session| s.model.results.iter().filter(|r| r.error.is_some()).count();
        assert_eq!(failed(&s), 2, "the sketch and its extrusion");
        let mut shown = Session::with_model(s.doc.clone(), solidcraft_doc::Visibility::default(), s.model.clone());
        shown.recheck = super::Recheck::start(shown.doc.clone(), None, shown.model.state(), shown.validation());
        assert!(shown.settle_recheck(true).is_empty(), "the same bodies");
        assert_eq!(TAKING.with(std::cell::Cell::get), 0, "every result is reused");
        assert_eq!(failed(&shown), 2);
        *shown.model.cache.lock().unwrap() = solidcraft_doc::EvalCache::with_budget(1);
        let before = shown.model.recomputed;
        shown.refresh();
        assert_eq!((shown.model.recomputed - before, shown.model.last_restored), (0, 0), "nor at the next refresh");
    }

    /// #37961: a part whose joint puts it elsewhere on the rebuilt geometry than where the file
    /// has it (an older version left it there) is moved as the rebuild is taken. The feature that
    /// reads where it is placed is built there on the rebuild's thread, not on the window's.
    #[test]
    fn taking_a_rebuild_whose_joints_move_a_part_evaluates_nothing() {
        let mut s = Session::default();
        for (name, x) in [("A", 0), ("B", 20)] {
            s.execute("component.create", &json!({"name": name, "grounded": name == "A"})).unwrap();
            s.execute("solid.box", &json!({"body_name": name, "corner": [x, 0, 0], "length": 10, "width": 10, "height": 10})).unwrap();
            s.execute("component.activate", &json!({"component": "root"})).unwrap();
        }
        s.execute(
            "joint.create",
            &json!({"type": "rigid", "a": {"occurrence": "A", "face": [5, 5, 10]}, "b": {"occurrence": "B", "face": [25, 5, 0]}}),
        )
        .unwrap();
        s.execute("solid.combine", &json!({"target": "A", "tools": ["B"], "operation": "join", "keep_tools": true})).unwrap();
        let sizes = |s: &Session| -> Vec<(String, f64, [f64; 3])> {
            s.model
                .state()
                .bodies
                .iter()
                .map(|b| solidcraft_kernel::measure(&b.body).map(|m| (b.name.clone(), m.volume, [m.bbox.max.x, m.bbox.max.y, m.bbox.max.z])).unwrap())
                .collect()
        };
        let want = sizes(&s);
        let mut doc = (*s.doc).clone();
        doc.occurrences.iter_mut().find(|o| o.name.starts_with('B')).unwrap().transform[3][0] += 5.0;
        // The model of the design as the file has it, evaluated and not refreshed: as an open shows it.
        let mut shown = Session::opened(doc, None);
        shown.mark_saved();
        assert_ne!(format!("{:?}", sizes(&shown)), format!("{want:?}"), "the combine reads where B is");
        shown.recheck = super::Recheck::start(shown.doc.clone(), None, shown.model.state(), shown.validation());
        shown.settle_recheck(true);
        assert_eq!(TAKING.with(std::cell::Cell::get), 0, "built on the rebuild's thread");
        assert_eq!(shown.model.primed_count(), 0, "nothing is offered any more");
        for (now, was) in sizes(&shown).iter().zip(&want) {
            assert_eq!(now.0, was.0);
            assert!((now.1 - was.1).abs() < 1e-6 && now.2.iter().zip(&was.2).all(|(a, b)| (a - b).abs() < 1e-6), "{now:?} {was:?}");
        }
    }

    /// A Combine that built when the design was saved and fails now, where the saved body has the
    /// shape of the Combine's target, so no body comes out differently: the tool is left out all
    /// the same, the step is named, and Undo gives the tool back.
    #[test]
    fn a_failing_combine_leaves_its_tool_out_where_nothing_else_differs() {
        // The 20 mm box holds the 10 mm one, so what they share is the 10 mm box, 1000 mm³.
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name": "A", "length": 10, "width": 10, "height": 10})).unwrap();
        s.execute("solid.box", &json!({"body_name": "B", "length": 20, "width": 20, "height": 20})).unwrap();
        s.execute("solid.combine", &json!({"target": "A", "tools": ["B"], "operation": "intersect"})).unwrap();
        let model = s.model.saved(&s.doc).unwrap();
        let saved = s.model.state();
        let built: std::collections::BTreeSet<u64> = s.model.results.iter().map(|r| r.id).collect();
        // The Combine refused: here, for the target listed as its own tool too.
        let mut doc = (*s.doc).clone();
        let combine = doc.features.last().unwrap().id;
        if let Some(solidcraft_doc::FeatureKind::Combine { tools, .. }) = doc.feature_mut(combine).map(|f| &mut f.kind) {
            tools.push(solidcraft_doc::BodyName("A".into()));
        }
        s.set_doc(doc);
        s.refresh();
        let names = |s: &Session| s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&s), ["A", "B"]);

        let opened = s.doc.clone();
        let (said, bases, _) = super::keep_bodies(&mut s, (&model, &opened), &saved, &built, None, &super::NowBuilt::default());
        let said = said.join(" ");
        assert!(bases.is_empty(), "no body is brought back: {said}");
        assert!(said.contains("Combine1 built when this design was saved") && said.contains("B is left out"), "{said}");
        assert_eq!(names(&s), ["A"]);
        let volume = solidcraft_kernel::measure(&s.model.state().body("A").unwrap().body).unwrap().volume;
        assert!((volume - 1000.0).abs() < 1e-6, "{volume}");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(names(&s), ["A", "B"]);
    }

    /// A 10 mm box `A` inserted from a STEP file, a 4 mm box `B` that shares 2 mm of its corner, and
    /// what `then` adds. With `broken`, the link is broken.
    fn linked_with(broken: bool, then: &dyn Fn(&mut Session, &str)) -> (Session, String) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("part.step");
        let mut part = Session::default();
        part.execute("solid.box", &json!({"body_name": "A", "length": 10, "width": 10, "height": 10, "corner": [0, 0, 0]})).unwrap();
        part.execute("file.export_step", &json!({"path": path})).unwrap();
        let mut s = Session::default();
        s.execute("file.insert_step", &json!({"path": path})).unwrap();
        if broken {
            let component = *s.doc.links.keys().next().unwrap();
            s.execute("component.break_link", &json!({"component": component})).unwrap();
        }
        let a = s.model.state().bodies[0].name.clone();
        assert_eq!(super::linked_component(&s.doc, s.model.state().body(&a).unwrap()).is_none(), broken);
        s.execute("solid.box", &json!({"body_name": "B", "length": 4, "width": 4, "height": 4, "corner": [8, 8, 8], "operation": "new"})).unwrap();
        then(&mut s, &a);
        (s, a)
    }

    /// The model of `s` as a version saved it that refused the Combines `refused`: here, for a target
    /// listed as its own tool too.
    fn saved_refusing(s: &Session, refused: &[&str]) -> solidcraft_doc::SavedModel {
        let mut then = Session::default();
        let mut doc = (*s.doc).clone();
        for f in doc.features.iter_mut().filter(|f| refused.contains(&f.name.as_str())) {
            if let solidcraft_doc::FeatureKind::Combine { target, tools, .. } = &mut f.kind {
                tools.push(target.clone());
            }
        }
        then.set_doc(doc);
        then.refresh();
        for name in refused {
            assert!(then.model.results.iter().any(|r| r.name == *name && r.error.is_some()), "{name} is refused");
        }
        then.model.saved(&then.doc).unwrap()
    }

    fn sizes(s: &Session) -> Vec<(String, f64)> {
        let size = |b: &solidcraft_doc::ModelBody| (solidcraft_kernel::measure(&b.body).unwrap().volume * 1000.0).round() / 1000.0;
        let mut all: Vec<_> = s.model.state().bodies.iter().map(|b| (b.name.clone(), size(b))).collect();
        all.sort_by(|a, b| a.0.cmp(&b.0));
        all
    }

    fn combine(s: &mut Session, name: &str, target: &str, tool: &str, operation: &str, keep_tools: bool) {
        s.execute("solid.combine", &json!({"name": name, "target": target, "tools": [tool], "operation": operation, "keep_tools": keep_tools}))
            .unwrap();
    }

    fn of(sizes: &[(&str, f64)]) -> Vec<(String, f64)> {
        sizes.iter().map(|(name, size)| ((*name).to_string(), *size)).collect()
    }

    /// #41275: a Combine on a linked body, refused when the design was saved, builds now. The body
    /// follows its file, so the Combine shows, and its tool is used up. With the link broken it is
    /// shown as rebuilt as any step that builds now is (#37848), and Undo shows both bodies as saved.
    #[test]
    fn a_combine_that_builds_now_on_a_linked_body_uses_its_tool_up() {
        for (operation, size) in [("cut", 992.0), ("intersect", 8.0), ("join", 1056.0)] {
            let (mut s, a) = linked_with(false, &|s, a| combine(s, "C1", a, "B", operation, false));
            let model = saved_refusing(&s, &["C1"]);
            let steps = s.undo.len();
            let said = super::keep_saved_model(&mut s, &model).join(" ");
            assert_eq!(sizes(&s), of(&[(&a, size)]), "{operation}: {said}");
            assert!(said.contains("C1 failed when this design was saved and builds in this version"), "{operation}: {said}");
            assert!(said.contains("not kept as saved: B") && !said.contains("B Saved Model"), "{operation}: {said}");
            assert_eq!(s.undo.len(), steps, "{operation}: nothing was put in the design");

            let (mut s, a) = linked_with(true, &|s, a| combine(s, "C1", a, "B", operation, false));
            let model = saved_refusing(&s, &["C1"]);
            let said = super::keep_saved_model(&mut s, &model).join(" ");
            assert_eq!(sizes(&s), of(&[(&a, size)]), "{operation}, link broken: {said}");
            assert!(
                said.contains("C1 failed when this design was saved and can be built") && said.contains("Undo shows"),
                "{operation}, link broken: {said}"
            );
            s.execute("edit.undo", &json!({})).unwrap();
            assert_eq!(sizes(&s), of(&[(&a, 1000.0), ("B", 64.0)]), "{operation}, link broken, after Undo");
        }
    }

    /// #41275: the linked body is the tool. It is used up, so the block it is cut from is shown cut, not
    /// kept whole without it.
    #[test]
    fn a_combine_that_builds_now_with_a_linked_tool_shows_on_its_target() {
        let (mut s, a) = linked_with(false, &|s, a| combine(s, "C1", "B", a, "cut", false));
        let model = saved_refusing(&s, &["C1"]);
        let said = super::keep_saved_model(&mut s, &model).join(" ");
        assert_eq!(sizes(&s), of(&[("B", 56.0)]), "{said}");
        assert!(said.contains(&format!("not kept as saved: {a}")) && said.contains("Shown as rebuilt with it, not kept as saved: B ("), "{said}");
        assert!(!said.contains(&format!("{a} came out differently")), "{said}");
    }

    /// #41275: where the Combine built before too, and where another body came out differently beside
    /// it, all is as without it: that body is kept as saved.
    #[test]
    fn a_body_no_step_that_builds_now_reached_is_kept_as_saved() {
        let design = |side: f64| {
            linked_with(false, &|s, a| {
                combine(s, "C1", a, "B", "cut", false);
                s.execute("solid.box", &json!({"body_name": "E", "length": side, "width": 1, "height": 1, "corner": [50, 0, 0], "operation": "new"}))
                    .unwrap();
            })
        };
        for refused in [&["C1"][..], &[]] {
            let mut model = saved_refusing(&design(3.0).0, refused);
            let (mut s, a) = design(5.0);
            // The design's own hash is not looked at here: only the bodies differ.
            let said = super::keep_saved_model(&mut s, &model).join(" ");
            assert_eq!(sizes(&s), of(&[(&a, 992.0), ("E", 3.0)]), "{refused:?}: {said}");
            assert_eq!(said.contains("C1 failed"), !refused.is_empty(), "{said}");
            s.execute("edit.undo", &json!({})).unwrap();
            assert_eq!(sizes(&s), of(&[(&a, 992.0), ("E", 5.0)]), "{refused:?}, after Undo");
            model = saved_refusing(&s, refused);
            assert_eq!(super::keep_saved_model(&mut s, &model).is_empty(), refused.is_empty());
        }
    }

    /// #41275: one body is the tool of two Combines. Each shows its work whole: the one on the linked
    /// body as rebuilt, and the one on another body as rebuilt too, with Undo giving its bodies as saved
    /// (#37848).
    #[test]
    fn a_tool_of_two_combines_is_never_there_beside_its_work() {
        let design = |keep: bool| {
            linked_with(false, &|s, a| {
                s.execute("solid.box", &json!({"body_name": "D", "length": 5, "width": 5, "height": 5, "corner": [11, 11, 11], "operation": "new"}))
                    .unwrap();
                combine(s, "C1", a, "B", "cut", true);
                combine(s, "C2", "D", "B", "cut", false);
                let mut doc = (*s.doc).clone();
                for f in doc.features.iter_mut().filter(|f| f.name == "C1") {
                    if let solidcraft_doc::FeatureKind::Combine { keep_tools, .. } = &mut f.kind {
                        *keep_tools = keep;
                    }
                }
                s.set_doc(doc);
                s.refresh();
            })
        };
        // C1 keeps B for C2. Refused both: C2 changes no linked body, so Undo gives its bodies as saved.
        let (mut s, a) = design(true);
        let model = saved_refusing(&s, &["C1", "C2"]);
        let said = super::keep_saved_model(&mut s, &model).join(" ");
        assert_eq!(sizes(&s), of(&[(&a, 992.0), ("D", 124.0)]), "{said}");
        assert!(said.contains("C2 failed when this design was saved and can be built"), "{said}");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(sizes(&s), of(&[(&a, 992.0), ("B", 64.0), ("D", 125.0)]), "after Undo");
        // C1 takes B, so C2, which had it when the design was saved, fails now. Its work is kept.
        let (mut s, a) = design(false);
        let model = saved_refusing(&s, &["C1"]);
        let said = super::keep_saved_model(&mut s, &model).join(" ");
        assert_eq!(sizes(&s), of(&[(&a, 992.0), ("D", 124.0)]), "{said}");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(sizes(&s), of(&[(&a, 992.0), ("D", 125.0)]), "after Undo");
    }

    /// #41275: the Combine works on D, which a later Join makes part of the linked body: the tool is
    /// used up all the same. A body the linked one then cuts is shown as rebuilt with it.
    #[test]
    fn a_combine_that_builds_now_is_followed_into_the_linked_body() {
        let (mut s, a) = linked_with(false, &|s, a| {
            s.execute("solid.box", &json!({"body_name": "D", "length": 5, "width": 5, "height": 5, "corner": [10, 5, 5], "operation": "new"}))
                .unwrap();
            s.execute("solid.box", &json!({"body_name": "E", "length": 5, "width": 2, "height": 2, "corner": [12, 8, 8], "operation": "new"}))
                .unwrap();
            combine(s, "C1", "D", "B", "cut", false);
            combine(s, "C2", a, "D", "join", false);
            combine(s, "C3", "E", a, "cut", true);
        });
        // D reaches to x = 15 and lies in y and z from 5 to 10; B takes 2 x 2 x 2 of it from its corner.
        let model = saved_refusing(&s, &["C1"]);
        let was = model.final_state().unwrap();
        assert!(was.body("B").is_some() && was.body("D").is_none());
        let now = sizes(&s);
        assert_eq!(now.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), [a.as_str(), "E"], "{now:?}");
        let said = super::keep_saved_model(&mut s, &model).join(" ");
        assert_eq!(sizes(&s), of(&[(&a, 1117.0), ("E", 8.0)]), "{said}");
    }

    /// #41275, review: the tool was worked on after the Combine that failed, so it holds work the
    /// rebuild has not: it stays as saved, as D does above, and Undo shows the design rebuilt. It is used
    /// up where the later step was suppressed or worked on another body. A fillet of radius 1 on its
    /// edge of 4 takes 4 (1 - pi / 4) = 0.858 of the 64, a shell of 1 open at the top 2 x 2 x 3 = 12.
    /// A box with no target picked still builds without the tool, on the other bodies it meets or alone.
    /// Of 1 x 1 x 9 from (11, 11, 11) it adds 8, as 1 of it is in the tool; of 40 on each side from there
    /// it shares 1 with the tool and 1 with E.
    #[test]
    fn a_tool_later_steps_worked_on_stays_when_its_combine_builds_now() {
        type Then<'a> = &'a dyn Fn(&mut Session, &str);
        let boxed = |s: &mut Session, name: &str, side: f64, at: f64| {
            s.execute(
                "solid.box",
                &json!({"body_name": name, "length": side, "width": side, "height": side, "corner": [at, at, at], "operation": "new"}),
            )
            .unwrap();
        };
        let run = |s: &mut Session, command: &str, params: serde_json::Value| {
            s.execute(command, &params).unwrap();
        };
        let untargeted = |s: &mut Session, operation: &str, [x, y, z]: [f64; 3]| {
            boxed(s, "E", 5.0, 50.0);
            run(s, "solid.box", json!({"corner": [11, 11, 11], "length": x, "width": y, "height": z, "operation": operation}));
        };
        let moved = json!({"bodies": ["B"], "translate": [200, 0, 0], "name": "M"});
        let cases: [(&str, Then, &[(&str, f64)]); 12] = [
            ("moved away", &|s, _| run(s, "solid.move", json!({"bodies": ["B"], "translate": [200, 0, 0]})), &[("B", 64.0)]),
            ("scaled", &|s, _| run(s, "solid.scale", json!({"bodies": ["B"], "factor": "2"})), &[("B", 512.0)]),
            // D shares 2 x 2 x 2 with B
            (
                "D joined to it",
                &|s, _| {
                    boxed(s, "D", 5.0, 10.0);
                    combine(s, "C2", "B", "D", "join", false);
                },
                &[("B", 181.0)],
            ),
            (
                "it cuts D and is kept",
                &|s, _| {
                    boxed(s, "D", 5.0, 10.0);
                    combine(s, "C2", "D", "B", "cut", true);
                },
                &[("B", 64.0), ("D", 117.0)],
            ),
            ("shelled", &|s, _| run(s, "solid.shell", json!({"body": "B", "faces": [[10, 10, 12]], "thickness": 1})), &[("B", 52.0)]),
            ("an edge rounded", &|s, _| run(s, "solid.fillet", json!({"edges": [[12, 12, 10]], "radius": 1})), &[("B", 63.142)]),
            (
                "moved, suppressed",
                &|s, _| {
                    run(s, "solid.move", moved.clone());
                    run(s, "timeline.suppress", json!({"feature": "M", "suppressed": true}));
                },
                &[],
            ),
            ("a box joined to it, no target", &|s, _| untargeted(s, "join", [1.0, 1.0, 9.0]), &[("B", 72.0), ("E", 125.0)]),
            ("a box cut from it and E, no target", &|s, _| untargeted(s, "cut", [40.0; 3]), &[("B", 63.0), ("E", 124.0)]),
            ("a box joined to it and E, no target", &|s, _| untargeted(s, "join", [40.0; 3]), &[("B", 64187.0)]),
            ("another body", &|s, _| boxed(s, "E", 1.0, 50.0), &[("E", 1.0)]),
            ("the linked body moved", &|s, a| run(s, "solid.move", json!({"bodies": [a], "translate": [0, 200, 0]})), &[]),
        ];
        for (operation, size) in [("cut", 992.0), ("join", 1056.0)] {
            for (what, then, rest) in &cases {
                // The steps after it are made with C1 refused, as they were then.
                let (mut s, a) = linked_with(false, &|s, a| {
                    combine(s, "C1", a, "B", operation, false);
                    let listed = |s: &mut Session, on: bool| {
                        let mut doc = (*s.doc).clone();
                        for f in doc.features.iter_mut().filter(|f| f.name == "C1") {
                            if let solidcraft_doc::FeatureKind::Combine { target, tools, .. } = &mut f.kind {
                                tools.truncate(1);
                                tools.extend(on.then(|| target.clone()));
                            }
                        }
                        s.set_doc(doc);
                        s.refresh();
                    };
                    listed(s, true);
                    then(s, a);
                    listed(s, false);
                });
                let model = saved_refusing(&s, &["C1"]);
                let steps = s.undo.len();
                let rebuilt = sizes(&s);
                let said = super::keep_saved_model(&mut s, &model).join(" ");
                let shown = sizes(&s);
                for body in of(&[(&a, size)]).into_iter().chain(of(rest)) {
                    assert!(shown.contains(&body), "{operation}, {what}: {body:?} of {shown:?}: {said}");
                }
                assert_eq!(shown.len(), 1 + rest.len(), "{operation}, {what}: {shown:?}: {said}");
                assert!(said.contains("C1 failed when this design was saved"), "{operation}, {what}: {said}");
                let stays = rest.iter().any(|(name, _)| *name == "B");
                assert_eq!(shown.iter().any(|(name, _)| name == "B"), stays, "{operation}, {what}: {shown:?}: {said}");
                assert_eq!(said.contains("later steps had worked on it when the design was saved: B"), stays, "{operation}, {what}: {said}");
                assert_eq!(said.contains("not kept as saved: B"), !stays, "{operation}, {what}: {said}");
                assert_eq!(s.undo.len(), steps + usize::from(stays), "{operation}, {what}");
                if stays {
                    s.execute("edit.undo", &json!({})).unwrap();
                    assert_eq!(sizes(&s), rebuilt, "{operation}, {what}, after Undo");
                }
            }
        }
    }

    /// #41275, with the linked body edited while the design was rebuilt beside the window: the tool is
    /// not brought back beside the edited body either.
    #[test]
    fn a_combine_that_builds_now_uses_its_tool_up_under_an_early_edit() {
        let (mut s, a) = linked_with(false, &|s, a| combine(s, "C1", a, "B", "cut", false));
        let model = saved_refusing(&s, &["C1"]);
        let original = model.final_state().unwrap();
        let rebuilt = s.model.state();
        let (changes, _) = super::differing(&original, (&s.model, &rebuilt), &s.doc, &std::collections::BTreeSet::new());
        let bodies = changes.into_iter().map(|(b, why, _)| (b.name.clone(), why.unwrap_or_default())).collect();
        let early = super::Early {
            now_built: super::NowBuilt::default(),
            saved: Arc::new(model),
            opened: s.doc.clone(),
            model: s.model.clone(),
            rebuilt: s.model.state(),
            bodies,
            refused: std::collections::BTreeSet::new(),
            new: Vec::new(),
        };
        for edits_a in [true, false] {
            let corner = if edits_a { [0, 0, 0] } else { [50, 0, 0] };
            s.execute("solid.box", &json!({"body_name": "Z", "length": 1, "width": 1, "height": 1, "corner": corner, "operation": "new"})).unwrap();
            if edits_a {
                combine(&mut s, "Notch", &a, "Z", "cut", false);
            }
            let said = super::keep_edited(&mut s, &early, &super::NowBuilt::default()).said.join(" ");
            let expected = if edits_a { of(&[(&a, 991.0)]) } else { of(&[(&a, 992.0), ("Z", 1.0)]) };
            assert_eq!(sizes(&s), expected, "{said}");
            assert!(said.contains("not kept as saved: B"), "{said}");
            for _ in 0..if edits_a { 2 } else { 1 } {
                s.execute("edit.undo", &json!({})).unwrap();
            }
        }
    }

    /// The saved Intersect used B up without changing A: a 10 mm cube inside a 20 mm cube
    /// still has volume 10 x 10 x 10 = 1000 mm³. Its refused rebuild adds only a Remove for B,
    /// with no saved base body. Repairing the Intersect uses B up again, leaving that Remove idle.
    #[test]
    fn a_remove_of_a_refused_steps_tool_allows_the_step_to_build_again() {
        use super::super::open_kept_tests::{check_missing_remove_after_reopen, opened_both_ways, with_stale_model};

        let dir = tempfile::tempdir().unwrap();
        let mut original = Session::default();
        for (name, size) in [("A", 10), ("B", 20)] {
            original.execute("solid.box", &json!({"body_name": name, "length": size, "width": size, "height": size})).unwrap();
        }
        original.execute("solid.combine", &json!({"target": "A", "tools": ["B"], "operation": "intersect"})).unwrap();
        let saved = original.model.saved(&original.doc).unwrap();
        let combine = original.doc.features.last().unwrap().id;
        let valid = original.doc.feature(combine).unwrap().kind.clone();
        let mut doc = (*original.doc).clone();
        if let solidcraft_doc::FeatureKind::Combine { tools, .. } = &mut doc.feature_mut(combine).unwrap().kind {
            tools.push(solidcraft_doc::BodyName("A".into()));
        }
        let path = with_stale_model(dir.path(), "refused-intersect.sc", &doc, &saved);
        for (mut s, said) in opened_both_ways(&path) {
            assert!(s.kept_as_saved().is_empty(), "A is unchanged: {said}");
            let remove = s.doc.features.iter().find(|f| f.name == "Remove B").unwrap().id;
            assert!(s.doc.feature(remove).unwrap().added_by_open.is_some(), "{said}");
            assert!(s.model.result(remove).unwrap().error.is_none(), "{said}");
            assert_eq!(s.model.state().bodies.len(), 1, "{said}");
            let volume = solidcraft_kernel::measure(&s.model.state().body("A").unwrap().body).unwrap().volume;
            assert!((volume - 1000.0).abs() < 1e-6, "{volume}: {said}");
            s.doc_mut().feature_mut(combine).unwrap().kind = valid.clone();
            s.refresh();
            assert!(s.model.result(combine).unwrap().error.is_none());
            check_missing_remove_after_reopen(&mut s, remove, "A", 1000.0, dir.path());
        }
        crate::wait_for_kept_designs();
    }

    /// A design whose rebuild has a body more than its saved model: here a Combine that kept its tool
    /// only in the rebuild.
    fn gained() -> (Session, solidcraft_doc::SavedModel, Arc<solidcraft_doc::ModelState>) {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name": "A", "length": 10, "width": 10, "height": 10})).unwrap();
        s.execute("solid.box", &json!({"body_name": "B", "length": 20, "width": 20, "height": 20})).unwrap();
        s.execute("solid.combine", &json!({"target": "A", "tools": ["B"], "operation": "intersect"})).unwrap();
        let model = s.model.saved(&s.doc).unwrap();
        let saved = s.model.state();
        let mut doc = (*s.doc).clone();
        let combine = doc.features.last().unwrap().id;
        if let Some(solidcraft_doc::FeatureKind::Combine { keep_tools, .. }) = doc.feature_mut(combine).map(|f| &mut f.kind) {
            *keep_tools = true;
        }
        s.set_doc(doc);
        (s, model, saved)
    }

    /// #38508, #37589: a body the design was not saved with, of a step that built then too, is said and
    /// left out, whether the design was rebuilt before it opened or beside the window: the design opens
    /// as saved. Undo brings the body in, and so does deleting the feature that is named.
    #[test]
    fn a_body_the_design_was_not_saved_with_is_said() {
        let want = "This version also builds B (from Box2), which the saved design didn't have. The design opens as saved; to bring it in, use Undo or delete the feature Remove B";
        let names = |s: &Session| s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
        let both_ways_bring_it_in = |s: &mut Session, features: usize| {
            assert_eq!((names(s), s.doc.features.len()), (vec!["A".to_string()], features + 1));
            s.execute("timeline.delete", &json!({"feature": "Remove B"})).unwrap();
            assert_eq!((names(s), s.doc.features.len()), (vec!["A".to_string(), "B".to_string()], features));
            s.execute("edit.undo", &json!({})).unwrap();
            assert_eq!(names(s), ["A"]);
            s.execute("edit.undo", &json!({})).unwrap();
            assert_eq!((names(s), s.doc.features.len()), (vec!["A".to_string(), "B".to_string()], features));
        };
        let (mut s, model, _) = gained();
        s.refresh();
        let features = s.doc.features.len();
        // A caller that goes on with the rebuild keeps the body, which is named.
        let used = "B (8000.000 mm³) was not in the design when it was saved: this version of SolidCraft builds it from the same steps. It is used";
        assert_eq!(s.rebuilt_differently(&model), [used]);
        assert_eq!(super::keep_saved_model(&mut s, &model), [want]);
        both_ways_bring_it_in(&mut s, features);

        let (mut s, model, shown) = gained();
        let steps = s.undo.len();
        s.recheck = super::Recheck::start(s.doc.clone(), Some(model), shown, s.validation());
        assert_eq!(s.settle_recheck(true), [want]);
        assert_eq!(s.undo.len(), steps + 1, "one undo step");
        both_ways_bring_it_in(&mut s, features);
    }

    /// The old saved Intersect used B up; this rebuild keeps B, so the open adds a Remove for it.
    /// Restoring the Intersect's choice uses B up again. A is the 10 mm cube inside B's 20 mm
    /// cube, unchanged at 10 x 10 x 10 = 1000 mm³ throughout, including a save and another open.
    #[test]
    fn a_remove_of_an_unsaved_body_allows_that_body_to_be_used_up() {
        use super::super::open_kept_tests::{check_missing_remove_after_reopen, opened_both_ways, with_stale_model};

        let dir = tempfile::tempdir().unwrap();
        let (original, saved, _) = gained();
        let combine = original.doc.features.last().unwrap().id;
        let path = with_stale_model(dir.path(), "extra-tool.sc", &original.doc, &saved);
        for (mut s, said) in opened_both_ways(&path) {
            let remove = s.doc.features.iter().find(|f| f.name == "Remove B").unwrap().id;
            assert!(s.doc.feature(remove).unwrap().added_by_open.is_some(), "{said}");
            assert!(s.model.result(remove).unwrap().error.is_none(), "{said}");
            assert_eq!(s.model.state().bodies.len(), 1, "{said}");
            let volume = solidcraft_kernel::measure(&s.model.state().body("A").unwrap().body).unwrap().volume;
            assert!((volume - 1000.0).abs() < 1e-6, "{volume}: {said}");
            if let solidcraft_doc::FeatureKind::Combine { keep_tools, .. } = &mut s.doc_mut().feature_mut(combine).unwrap().kind {
                *keep_tools = false;
            }
            s.refresh();
            assert!(s.model.result(combine).unwrap().error.is_none());
            check_missing_remove_after_reopen(&mut s, remove, "A", 1000.0, dir.path());
        }
        crate::wait_for_kept_designs();
    }

    /// The body of a step refused when the design was saved, which builds now, is said and shown: the
    /// saved model kept nothing for that step, and its owner wanted the body. Nothing to undo.
    #[test]
    fn a_body_of_a_step_refused_when_saved_is_said_and_shown() {
        let want = "B (8000.000 mm³) was not in the design when it was saved: this version of SolidCraft builds it from the same steps. It is shown; if it should not be there, remove it";
        let names = |s: &Session| s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
        let builds_now = || {
            let mut s = Session::default();
            s.execute("solid.box", &json!({"body_name": "A", "length": 10, "width": 10, "height": 10})).unwrap();
            s.execute(
                "solid.box",
                &json!({"body_name": "B", "corner": [50, 0, 0], "length": 20, "width": 20, "height": 20, "operation": "new_body"}),
            )
            .unwrap();
            let good = s.doc.clone();
            // The second box refused: here, for a length no parameter gives.
            let mut doc = (*good).clone();
            let last = doc.features.last().unwrap().id;
            if let Some(solidcraft_doc::FeatureKind::Box { length, .. }) = doc.feature_mut(last).map(|f| &mut f.kind) {
                *length = solidcraft_doc::Expr::new("no_such_parameter");
            }
            s.set_doc(doc);
            s.refresh();
            assert_eq!(names(&s), ["A"]);
            let (model, saved) = (s.model.saved(&s.doc).unwrap(), s.model.state());
            assert!(!model.built_features().contains(&last), "refused when saved");
            s.set_doc((*good).clone());
            (s, model, saved)
        };
        let (mut s, model, _) = builds_now();
        s.refresh();
        let (features, steps) = (s.doc.features.len(), s.undo.len());
        assert_eq!(super::keep_saved_model(&mut s, &model), [want]);
        assert_eq!((names(&s), s.doc.features.len(), s.undo.len()), (vec!["A".to_string(), "B".to_string()], features, steps));

        let (mut s, model, shown) = builds_now();
        let steps = s.undo.len();
        s.recheck = super::Recheck::start(s.doc.clone(), Some(model), shown, s.validation());
        assert_eq!(s.settle_recheck(true), [want]);
        assert_eq!((names(&s), s.doc.features.len(), s.undo.len()), (vec!["A".to_string(), "B".to_string()], features, steps));
    }

    /// The design with a body more, edited before its rebuild beside the window ended: the body is said
    /// once and left out, a body the edit made is not, and nothing is said where the edit took the new
    /// body away. One the edit changed is shown.
    #[test]
    fn a_new_body_is_said_after_an_early_edit_and_not_one_the_edit_made() {
        let left_out = "This version also builds B (from Box2), which the saved design didn't have.";
        let shown_anyway = "B (8000.000 mm³) was not in the design when it was saved";
        for (id, params, says, bodies) in [
            ("solid.box", json!({"body_name": "C", "length": 3, "width": 3, "height": 3, "corner": [50, 0, 0]}), Some(left_out), vec!["A", "C"]),
            ("solid.remove", json!({"bodies": ["B"]}), None, vec!["A"]),
            ("timeline.edit", json!({"feature": "Box2", "set": {"length": "30"}}), Some(shown_anyway), vec!["A", "B"]),
        ] {
            let (mut s, model, shown) = gained();
            s.recheck = super::Recheck::start(s.doc.clone(), Some(model), shown, s.validation());
            s.refresh();
            s.execute(id, &params).unwrap();
            let said = s.settle_recheck(true);
            assert_eq!(said.len(), usize::from(says.is_some()), "{id}: {said:?}");
            assert!(said.iter().zip(says).all(|(line, says)| line.starts_with(says)), "{id}: {said:?}");
            assert_eq!(s.model.state().bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), bodies, "{id}");
        }
    }

    /// Two refused steps that both work on B: B is joined with C, then A intersected with B. B is
    /// used up by the second, C by the first, and each is named for its own.
    #[test]
    fn a_body_two_refused_steps_work_on_is_named_for_the_one_that_used_it_up() {
        let mut s = Session::default();
        for (name, size) in [("A", 10), ("B", 20), ("C", 5)] {
            s.execute("solid.box", &json!({"body_name": name, "length": size, "width": size, "height": size})).unwrap();
        }
        s.execute("solid.combine", &json!({"target": "B", "tools": ["C"], "operation": "join"})).unwrap();
        s.execute("solid.combine", &json!({"target": "A", "tools": ["B"], "operation": "intersect"})).unwrap();
        let model = s.model.saved(&s.doc).unwrap();
        let saved = s.model.state();
        let built: std::collections::BTreeSet<u64> = s.model.results.iter().map(|r| r.id).collect();
        // Both Combines refused: each target listed as its own tool too.
        let mut doc = (*s.doc).clone();
        for feature in doc.features.iter().map(|f| f.id).collect::<Vec<_>>() {
            if let Some(solidcraft_doc::FeatureKind::Combine { target, tools, .. }) = doc.feature_mut(feature).map(|f| &mut f.kind) {
                tools.push(target.clone());
            }
        }
        s.set_doc(doc);
        s.refresh();

        let opened = s.doc.clone();
        let (said, _, _) = super::keep_bodies(&mut s, (&model, &opened), &saved, &built, None, &super::NowBuilt::default());
        let said = said.join(" ");
        assert!(said.contains("B is left out: Combine2 had used it up"), "{said}");
        assert!(said.contains("C is left out: Combine1 had used it up"), "{said}");
        assert_eq!(s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>(), ["A"]);
    }

    /// A join that built when the design was saved and fails now: the saved A holds its tool B, a
    /// 5 mm box against the 10 mm one, and is kept. B is still left out by the join that had used it
    /// up, which is said, and not taken away unsaid as a body the saved A has in it (#34448).
    #[test]
    fn a_tool_a_kept_body_holds_is_still_left_out_by_its_refused_join() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name": "A", "length": 10, "width": 10, "height": 10})).unwrap();
        s.execute("solid.box", &json!({"body_name": "B", "corner": [10, 0, 0], "length": 5, "width": 5, "height": 5})).unwrap();
        s.execute("solid.combine", &json!({"target": "A", "tools": ["B"], "operation": "join"})).unwrap();
        let model = s.model.saved(&s.doc).unwrap();
        let saved = s.model.state();
        let built: std::collections::BTreeSet<u64> = s.model.results.iter().map(|r| r.id).collect();
        // The Combine refused: here, for the target listed as its own tool too.
        let mut doc = (*s.doc).clone();
        let combine = doc.features.last().unwrap().id;
        if let Some(solidcraft_doc::FeatureKind::Combine { tools, .. }) = doc.feature_mut(combine).map(|f| &mut f.kind) {
            tools.push(solidcraft_doc::BodyName("A".into()));
        }
        s.set_doc(doc);
        s.refresh();
        let volumes = |s: &Session| -> Vec<(String, f64)> {
            s.model.state().bodies.iter().map(|b| (b.name.clone(), solidcraft_kernel::measure(&b.body).unwrap().volume.round())).collect()
        };
        assert_eq!(volumes(&s), [("A".to_string(), 1000.0), ("B".to_string(), 125.0)]);

        let opened = s.doc.clone();
        let (said, bases, _) = super::keep_bodies(&mut s, (&model, &opened), &saved, &built, None, &super::NowBuilt::default());
        let said = said.join(" ");
        assert_eq!(bases.len(), 1, "A is kept as saved: {said}");
        assert!(said.contains("B is left out: Combine1 had used it up"), "{said}");
        assert_eq!(volumes(&s), [("A".to_string(), 1125.0)]);
    }

    /// A join that built when the design was saved and fails now, its tool B wholly inside A: A is as
    /// it was saved, and B is loose for the join's failure alone. B is not said to
    /// be a new body.
    #[test]
    fn a_tool_left_loose_by_a_refused_join_is_no_piece_of_the_target() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name": "A", "length": 10, "width": 10, "height": 10})).unwrap();
        s.execute("solid.box", &json!({"body_name": "B", "corner": [2, 2, 2], "length": 5, "width": 5, "height": 5})).unwrap();
        s.execute("solid.combine", &json!({"target": "A", "tools": ["B"], "operation": "join"})).unwrap();
        let model = s.model.saved(&s.doc).unwrap();
        let saved = s.model.state();
        assert_eq!(shown(&s), ["A"]);
        let built: std::collections::BTreeSet<u64> = s.model.results.iter().map(|r| r.id).collect();
        // The Combine refused: here, for the target listed as its own tool too.
        let mut doc = (*s.doc).clone();
        let combine = doc.features.last().unwrap().id;
        if let Some(solidcraft_doc::FeatureKind::Combine { tools, .. }) = doc.feature_mut(combine).map(|f| &mut f.kind) {
            tools.push(solidcraft_doc::BodyName("A".into()));
        }
        s.set_doc(doc);
        s.refresh();
        assert_eq!(shown(&s), ["A", "B"]);

        let rebuilt = s.model.state();
        let spent = super::all_used_up(&s.doc, [combine], &saved, &rebuilt);
        let (differs, new) = super::differing(&saved, (&s.model, &rebuilt), &s.doc, &spent);
        let differs: Vec<_> = differs.into_iter().map(|(body, why, _)| (body.name.clone(), why)).collect();
        let new: Vec<_> = new.into_iter().map(|body| body.name.clone()).collect();
        assert!(differs.is_empty() && new.is_empty(), "{differs:?}, {new:?}");
        let opened = s.doc.clone();
        let said = super::keep_bodies(&mut s, (&model, &opened), &saved, &built, None, &super::NowBuilt::default()).0.join(" ");
        assert!(!said.contains("A came out differently") && !said.contains("This version also builds"), "{said}");
    }

    /// A 10 mm three-sided prism, equal sides bowed out by `bow`, its top a crowned patch whose edges were picked from the
    /// one at `first` on, stitched to it when `stitch`.
    fn capped(first: usize, bow: f64, crown: f64, stitch: bool) -> Session {
        let mut s = Session::default();
        let top = 5.0 * 3.0_f64.sqrt();
        let corners = [[0.0, 0.0], [10.0, 0.0], [5.0, top]];
        s.execute("sketch.create", &json!({"plane": "XY", "name": "S"})).unwrap();
        let mut mids = Vec::new();
        for k in 0..3 {
            let (a, b): ([f64; 2], [f64; 2]) = (corners[k], corners[(k + 1) % 3]);
            let out = [(b[1] - a[1]) / 10.0 * bow, (a[0] - b[0]) / 10.0 * bow];
            let mid = [(a[0] + b[0]) / 2.0 + out[0], (a[1] + b[1]) / 2.0 + out[1]];
            if bow > 0.0 {
                s.execute("sketch.arc.three_point", &json!({"start": a, "end": b, "through": mid})).unwrap();
            } else {
                s.execute("sketch.line", &json!({"points": [a, b]})).unwrap();
            }
            mids.push([mid[0], mid[1], 2.0]);
        }
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.extrude", &json!({"sketch": "S", "distance": 2, "body_name": "A"})).unwrap();
        s.execute("face.delete", &json!({"faces": [[5.0, top / 3.0, 2.0]], "heal": false})).unwrap();
        mids.rotate_left(first);
        s.execute("surface.patch", &json!({"body": "A", "edges": mids, "body_name": "P", "continuity": "g1", "crown": crown})).unwrap();
        if stitch {
            s.execute("surface.stitch", &json!({"bodies": ["A", "P"], "body_name": "J"})).unwrap();
        }
        s
    }

    /// A 10 mm box A intersected with a box B, `side` mm wide, which holds it: what is left is A. With
    /// `broken` the Combine is refused: here, for its target listed as its own tool too.
    fn combined(side: f64, broken: bool) -> Session {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name": "A", "length": 10, "width": 10, "height": 10})).unwrap();
        s.execute("solid.box", &json!({"body_name": "B", "length": side, "width": side, "height": side})).unwrap();
        s.execute("solid.combine", &json!({"target": "A", "tools": ["B"], "operation": "intersect"})).unwrap();
        if broken {
            let mut doc = (*s.doc).clone();
            let combine = doc.features.last().unwrap().id;
            if let Some(solidcraft_doc::FeatureKind::Combine { tools, .. }) = doc.feature_mut(combine).map(|f| &mut f.kind) {
                tools.push(solidcraft_doc::BodyName("A".into()));
            }
            s.set_doc(doc);
            s.refresh();
        }
        s
    }

    /// The patch's edges picked from another one on: the same corners, edges, area and volume, with the
    /// crown turned by a third of a turn. That is another shape, alone and stitched to its prism, and
    /// where the crown is steep only the centre of mass tells.
    #[test]
    fn a_crowned_patch_turned_by_a_third_of_a_turn_is_another_shape() {
        for (bow, crown) in [(0.0, 0.25), (1.0, 0.2)] {
            for (stitch, name) in [(false, "P"), (true, "J")] {
                let [as_picked, again, second, third] = [0, 0, 1, 2].map(|first| capped(first, bow, crown, stitch));
                let differs = |to: &Session| difference(as_picked.model.state().body(name).unwrap(), to.model.state().body(name));
                assert_eq!(differs(&again), None, "sides bowed by {bow}, {name}");
                for turned in [&second, &third] {
                    let said = differs(turned).unwrap_or_default();
                    assert!(said.starts_with(super::CHANGED_CENTRE), "sides bowed by {bow}, {name}: {said}");
                }
            }
        }
    }

    /// `opened` as the rebuild beside the window found it, saved when the Combine still built (B 20 mm
    /// wide): its Combine had failed there too with `refused`.
    fn rebuilt_beside(opened: &Session, refused: bool) -> super::Early {
        let good = combined(20.0, false);
        let saved = std::sync::Arc::new(good.model.saved(&good.doc).unwrap());
        let combine = opened.doc.features.last().unwrap().id;
        super::Early {
            saved,
            opened: opened.doc.clone(),
            model: opened.model.clone(),
            rebuilt: opened.model.state(),
            bodies: Vec::new(),
            now_built: super::NowBuilt::default(),
            refused: refused.then_some(combine).into_iter().collect(),
            new: Vec::new(),
        }
    }

    fn shown(s: &Session) -> Vec<String> {
        s.model.state().bodies.iter().map(|b| b.name.clone()).collect()
    }

    /// The Combine is refused by this version, and a box is added during the rebuild: the tool B is left
    /// out all the same, and the added box stays.
    #[test]
    fn an_edit_elsewhere_still_leaves_a_refused_combines_tool_out() {
        let early = rebuilt_beside(&combined(20.0, true), true);
        let mut s = combined(20.0, true);
        s.execute("solid.box", &json!({"body_name": "C", "length": 1, "width": 1, "height": 1, "corner": [50, 0, 0], "operation": "new"})).unwrap();
        let said = super::keep_edited(&mut s, &early, &super::NowBuilt::default()).said.join(" ");
        assert_eq!(shown(&s), ["A", "C"], "{said}");
        assert!(said.contains("B is left out"), "{said}");
    }

    /// The Combine is refused by this version, and B is made wider during the rebuild: the edited B stays.
    /// The Combine is still named.
    #[test]
    fn a_refused_combines_tool_edited_meanwhile_stays() {
        let early = rebuilt_beside(&combined(20.0, true), true);
        let mut s = combined(21.0, true);
        let said = super::keep_edited(&mut s, &early, &super::NowBuilt::default()).said.join(" ");
        assert_eq!(shown(&s), ["A", "B"], "{said}");
        assert!(said.contains("no longer builds") && !said.contains("left out"), "{said}");
    }

    /// The Combine built in this version too, until the edit made during the rebuild broke it: nothing is
    /// taken away, and nothing is said of this version.
    #[test]
    fn a_combine_only_the_edit_broke_is_not_called_refused() {
        let early = rebuilt_beside(&combined(20.0, false), false);
        let mut s = combined(20.0, true);
        let said = super::keep_edited(&mut s, &early, &super::NowBuilt::default()).said.join(" ");
        assert_eq!(shown(&s), ["A", "B"], "{said}");
        assert!(said.is_empty(), "{said}");
    }

    /// The Combine is refused by this version, and B's edge is rounded during the rebuild: without B that
    /// round would fail, so B stays.
    #[test]
    fn a_refused_combines_tool_rounded_meanwhile_stays() {
        let early = rebuilt_beside(&combined(20.0, true), true);
        let mut s = combined(20.0, true);
        s.execute("solid.fillet", &json!({"edges": [[20, 20, 10]], "radius": 2})).unwrap();
        let said = super::keep_edited(&mut s, &early, &super::NowBuilt::default()).said.join(" ");
        assert_eq!(shown(&s), ["A", "B"], "{said}");
        assert!(s.model.results.last().unwrap().error.is_none() && !said.contains("left out"), "{said}");
    }

    /// A plate with `n` x `n` holes cut by a pattern, from one corner or from the other: the same
    /// shape with its faces numbered in another order.
    fn plate(n: usize, reversed: bool) -> Session {
        let mut s = Session::default();
        let size = 10.0 * n as f64 + 10.0;
        s.execute("solid.box", &json!({"body_name": "Plate", "length": size, "width": size, "height": 5})).unwrap();
        let (seed, dir) = if reversed { (size - 10.0, -1.0) } else { (10.0, 1.0) };
        s.execute("solid.cylinder", &json!({"radius": 2, "height": 20, "base": [seed, seed, -5], "operation": "cut", "name": "Hole"})).unwrap();
        s.execute(
            "solid.pattern.rectangular",
            &json!({"features": ["Hole"], "dir1": [dir, 0, 0], "count1": n, "spacing1": 10, "dir2": [0, dir, 0], "count2": n, "spacing2": 10}),
        )
        .unwrap();
        s
    }

    /// The same plate with its faces in another order compares as the same, with a bounded
    /// number of exact solves a point (the nearest members first), not one against every face.
    #[test]
    fn reordered_faces_compare_equal_in_a_few_solves_a_point() {
        let (a, b) = (plate(12, false), plate(12, true));
        let (sa, sb) = (a.model.state(), b.model.state());
        let (pa, pb) = (sa.body("Plate").unwrap(), sb.body("Plate").unwrap());
        assert!(pa.body.face_count() > 100, "{}", pa.body.face_count());
        SOLVES.with(|n| n.set(0));
        PROBES.with(|n| n.set(0));
        assert_eq!(difference(pa, Some(pb)), None);
        let (solves, probes) = (SOLVES.with(std::cell::Cell::get), PROBES.with(std::cell::Cell::get));
        let moved = (0..pa.body.face_count())
            .filter(|i| !pa.body.face_exact(*i).zip(pb.body.face_exact(*i)).is_some_and(|(x, y)| solidcraft_kernel::same_exact_surface(&x, &y, 1e-6)))
            .count();
        assert!(moved > 100, "the faces come back in another order: {moved}");
        assert!(solves <= 2 * probes, "{solves} solves for {probes} points");
    }

    /// A hole a hundredth of a millimetre wider, further along or deeper is said among faces that
    /// come back in another order, whichever body was saved.
    #[test]
    fn a_small_change_among_reordered_faces_is_said() {
        let with_hole = |reversed: bool, [radius, x, depth]: [f64; 3]| {
            let mut s = plate(4, reversed);
            let hole = json!({"radius": radius, "height": 10, "base": [x, 15, 5.0 - depth], "operation": "cut", "name": "Blind"});
            s.execute("solid.cylinder", &hole).unwrap();
            s.model.state()
        };
        let was = with_hole(false, [1.0, 15.0, 2.0]);
        let compared = |sizes: [f64; 3]| {
            let now = with_hole(true, sizes);
            let (was, now) = (was.body("Plate").unwrap(), now.body("Plate").unwrap());
            [difference(was, Some(now)), difference(now, Some(was))]
        };
        assert_eq!(compared([1.0, 15.0, 2.0]), [None, None]);
        for sizes in [[1.01, 15.0, 2.0], [1.0, 15.01, 2.0], [1.0, 15.0, 2.01]] {
            let said = compared(sizes);
            assert!(said.iter().all(Option::is_some), "{sizes:?}: {said:?}");
        }
    }

    /// A sheet 10 tall over a spline of 101 control points 1 apart along a shallow arc, the one at
    /// x = 37 raised by `raised`.
    fn arc_sheet(raised: f64) -> Session {
        let mut s = Session::default();
        let points: Vec<[f64; 2]> =
            (0..=100).map(f64::from).map(|x| [x, x * (100.0 - x) / 250.0 + if (x - 37.0).abs() < 0.5 { raised } else { 0.0 }]).collect();
        s.execute("sketch.create", &json!({"plane": "xy"})).unwrap();
        let drawn = s.execute("sketch.spline.control_point", &json!({"points": points})).unwrap();
        s.execute("surface.extrude", &json!({"curves": drawn["curves"], "distance": 10, "body_name": "Sheet"})).unwrap();
        s
    }

    /// The raised point moves the spline within 2 of it, two thirds as far: a quarter, half and
    /// three quarters along, the edge is where it was, and the sheet's area changes by under a
    /// hundred-thousandth.
    #[test]
    fn a_spline_edge_that_parts_between_the_points_looked_at_has_changed() {
        let sheet = |s: &Session| s.model.state().body("Sheet").unwrap().clone();
        let saved = sheet(&arc_sheet(0.0));
        assert_eq!(difference(&saved, Some(&sheet(&arc_sheet(0.0)))), None);
        assert_eq!(difference(&saved, Some(&sheet(&arc_sheet(1e-7)))), None, "within tolerance");
        let rebuilt = sheet(&arc_sheet(0.02));
        let tol = super::body_tolerance(&saved.body).max(super::body_tolerance(&rebuilt.body));
        assert_eq!(super::moved_edge(&saved.body, &rebuilt.body, tol, &mut false), None);
        for (a, b) in [(&saved, &rebuilt), (&rebuilt, &saved)] {
            let said = difference(a, Some(b)).unwrap_or_default();
            assert!(said.starts_with("its edge through (3") && said.contains("moved or changed shape"), "{said}");
        }
    }

    /// The control point raised by 0.0025 moves the edge by 0.0017, which is as far as two builds place
    /// a corner apart: the edge alone is no change. The volume of a solid under it is, by 0.0025 mm²
    /// times 10 mm. Raised by 0.006 the edge moves by 0.004, and is said itself.
    #[test]
    fn an_edge_that_parts_no_further_than_a_corner_slides_is_told_by_the_volume() {
        let body = |raised: f64, solid: bool| {
            let mut s = Session::default();
            let points: Vec<[f64; 2]> =
                (0..=100).map(f64::from).map(|x| [x, x * (100.0 - x) / 250.0 + if (x - 37.0).abs() < 0.5 { raised } else { 0.0 }]).collect();
            s.execute("sketch.create", &json!({"plane": "xy", "name": "Side"})).unwrap();
            let drawn = s.execute("sketch.spline.control_point", &json!({"points": points})).unwrap();
            if solid {
                s.execute("sketch.line", &json!({"points": [[100, 0], [0, 0]]})).unwrap();
                s.execute("solid.extrude", &json!({"sketch": "Side", "distance": 10, "body_name": "Body"})).unwrap();
            } else {
                s.execute("surface.extrude", &json!({"curves": drawn["curves"], "distance": 10, "body_name": "Body"})).unwrap();
            }
            s.model.state().body("Body").unwrap().clone()
        };
        assert_eq!(difference(&body(0.0, false), Some(&body(0.0025, false))), None);
        assert_eq!(difference(&body(0.0, true), Some(&body(0.0, true))), None);
        let said = difference(&body(0.0, true), Some(&body(0.0025, true))).unwrap_or_default();
        assert!(said.starts_with(super::CHANGED_VOLUME), "{said}");
        for solid in [false, true] {
            let said = difference(&body(0.0, solid), Some(&body(0.006, solid))).unwrap_or_default();
            assert!(said.starts_with("its edge through (3"), "{said}");
        }
    }

    /// A plate with `n` x `n` square posts, and, with `cut`, its top face divided between two
    /// rows of them.
    fn posts(n: usize, cut: bool) -> Session {
        let mut s = Session::default();
        let size = 10.0 * n as f64 + 10.0;
        s.execute("solid.box", &json!({"body_name": "Plate", "length": size, "width": size, "height": 5, "corner": [0, 0, 0]})).unwrap();
        s.execute("solid.box", &json!({"length": 4, "width": 4, "height": 3, "corner": [8, 8, 5], "operation": "join", "name": "Post"})).unwrap();
        s.execute(
            "solid.pattern.rectangular",
            &json!({"features": ["Post"], "dir1": [1, 0, 0], "count1": n, "spacing1": 10, "dir2": [0, 1, 0], "count2": n, "spacing2": 10}),
        )
        .unwrap();
        if cut {
            let x = 10.0 * (n / 2) as f64 + 5.0;
            s.execute("solid.split_face", &json!({"faces": [[2, 2, 5]], "body": "Plate", "plane": {"origin": [x, 0, 0], "normal": [1, 0, 0]}}))
                .unwrap();
        }
        s
    }

    /// A face with many edges divided in two: only the points inside faces and on the edges the
    /// cut made or cut through are put to the exact query, which reads a whole outline each time.
    ///
    /// 8 x 8 posts: 6 faces of the plate and 5 a post, 326, and 327 cut. At most 13 points are
    /// spread inside a face, and the cut adds under 100 queries. There are 12 edges of the plate
    /// and 12 a post, and the cut leaves 783: each bounds two faces and has three points, 4698,
    /// more than the 13 x 327 + 100 = 4351 allowed, so asking for every edge's points fails.
    #[test]
    fn a_divided_face_with_many_edges_asks_about_few_points() {
        let (whole, cut) = (posts(8, false), posts(8, true));
        let (sa, sb) = (whole.model.state(), cut.model.state());
        let (a, b) = (sa.body("Plate").unwrap(), sb.body("Plate").unwrap());
        assert_eq!((a.body.face_count(), b.body.face_count()), (326, 327));
        for (saved, rebuilt) in [(a, b), (b, a)] {
            PROBES.with(|n| n.set(0));
            assert_eq!(difference(saved, Some(rebuilt)), None);
            let queries = PROBES.with(std::cell::Cell::get);
            assert!((327..=13 * 327 + 100).contains(&queries), "{queries} exact queries");
        }
    }

    /// `body` with the faces round its cavity (its second shell) pointing the other way, as 0.69.0
    /// read a cavity a STEP file writes inside out: it adds the cavity to the volume.
    #[cfg(feature = "solidcore")]
    fn cavity_turned(body: &solidcraft_kernel::Body) -> solidcraft_kernel::Body {
        let mut record = body.record().clone();
        let [_, solidcraft_kernel::api::record::brep::Shell::Faces { faces, .. }] = record.shells.as_mut_slice() else {
            panic!("one outer shell and one cavity")
        };
        for face in faces {
            face.forward = !face.forward;
        }
        solidcraft_kernel::Body::from_record(record.canonical().unwrap().brep).unwrap()
    }

    /// A 20 mm cube hollowed to a 1 mm wall with nothing open: its cavity is an 18 mm cube.
    #[cfg(feature = "solidcore")]
    fn hollow_cube() -> Session {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name": "Cube", "length": 20, "width": 20, "height": 20})).unwrap();
        s.execute("solid.shell", &json!({"faces": [], "thickness": 1})).unwrap();
        s
    }

    /// #33240: the saved model of an older build holds a step before the edited one in a shape
    /// that refuses the edit, here a cube only 8 mm high where the design has 20. OK in a feature
    /// editor opened before the rebuild beside the window ended waits for that rebuild and
    /// tries the edit on it.
    #[cfg(feature = "solidcore")]
    #[test]
    fn an_edit_refused_on_the_saved_bodies_is_tried_on_the_rebuilt_ones() {
        let mut old = hollow_cube();
        let mut low = Session::default();
        low.execute("solid.box", &json!({"body_name": "Cube", "length": 20, "width": 20, "height": 8})).unwrap();
        old.model.results[0].state = low.model.results[0].state.clone();
        let mut saved = old.model.saved(&old.doc).expect("saved model");
        // As an older build saved it: this build takes none of its features' results.
        for f in saved.records["features"].as_array_mut().unwrap() {
            f.as_object_mut().unwrap().remove("results");
        }
        let validation = old.validation();
        let Ok(mut shown) = Session::opened_from_another_build((*old.doc).clone(), &saved, validation) else { panic!("the saved model shows") };
        shown.recheck = super::Recheck::start(shown.doc.clone(), Some(saved), shown.model.state(), validation);
        let shell = shown.doc.features.last().unwrap().name.clone();
        let edit = |t: f64| {
            let params = json!({"feature": shell, "command": "solid.shell", "params": {"faces": [], "thickness": t}});
            [("timeline.redefine".to_string(), params)]
        };
        let volume = |s: &Session| solidcraft_kernel::measure(&s.model.state().body("Cube").unwrap().body).unwrap().volume;
        let ok = |s: &Session, t: f64| {
            let progress = Arc::new(solidcraft_doc::progress::Progress::default());
            solidcraft_doc::progress::watch(progress, || s.scratch().compute_commands(&edit(t), None))
        };
        // Walls of 5 mm leave no room in 8 mm. Work nobody watches does not wait.
        assert!(shown.scratch().compute_commands(&edit(5.0), None).is_err(), "refused on the saved cube");
        assert!(shown.recheck_waiting(), "and the rebuild was not started for it");
        // Walls of 12 mm leave none in 20 mm either: refused, and the design is as it was.
        let before = shown.doc.clone();
        assert!(ok(&shown, 12.0).is_err());
        assert!(Arc::ptr_eq(&before, &shown.doc) && shown.rechecking());
        let prepared = ok(&shown, 5.0).expect("built on this build's cube");
        shown.accept_commands(prepared).unwrap();
        assert!((volume(&shown) - (8000.0 - 1000.0)).abs() < 1e-6, "{}", volume(&shown));
        let said = shown.settle_recheck(true);
        assert!(said.is_empty(), "nothing came out differently: {said:?}");
        assert!((volume(&shown) - 7000.0).abs() < 1e-6, "{}", volume(&shown));
        shown.execute("edit.undo", &json!({})).unwrap();
        assert!((volume(&shown) - (8000.0 - 5832.0)).abs() < 1e-6, "{}", volume(&shown));
    }

    /// #37070: a cavity that was filled and is now hollow has every face where it was, pointing
    /// the other way. The saved volume is `20³ + 18³`, the rebuilt one `20³ - 18³`.
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_cavity_turned_inside_out_is_said_with_both_volumes() {
        let s = hollow_cube();
        let state = s.model.state();
        let rebuilt = state.body("Cube").unwrap();
        let mut saved = rebuilt.clone();
        saved.body = cavity_turned(&rebuilt.body);
        let said = |a, b| difference(a, Some(b));
        assert_eq!(said(&saved, rebuilt).as_deref(), Some("volume 13832.000 mm³ saved, 2168.000 mm³ rebuilt"));
        assert_eq!(said(rebuilt, &saved).as_deref(), Some("volume 2168.000 mm³ saved, 13832.000 mm³ rebuilt"));
        super::MEASURED.with(|n| n.set(0));
        assert_eq!((said(rebuilt, rebuilt), said(&saved, &saved)), (None, None));
        assert_eq!(super::MEASURED.with(std::cell::Cell::get), 0, "a body that did not change is not measured");
    }

    /// #42759: half a ball of radius 15 on a block's side, scaled 1.05 times along Y, as 0.75.0
    /// saved it and as it is built now: the same surfaces between the same edges, but the saved
    /// round's trims lay a whole turn too far apart, and the part was 1.098 times too large. The
    /// round is measured and said to differ. The body itself, spline and all, is not measured.
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_spline_face_trimmed_elsewhere_on_its_surface_is_said() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/half-ball-scaled-unevenly-0.75.0.sc");
        let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        opened.execute("doc.open", &json!({"path": path})).unwrap();
        let mut built = Session::default();
        for (command, params) in [
            ("solid.box", json!({"body_name": "P", "length": 100, "width": 70, "height": 40, "corner": [0, 0, 0]})),
            ("solid.sphere", json!({"center": [100, 35, 20], "radius": 15, "operation": "join", "targets": ["P"]})),
            ("solid.scale", json!({"bodies": ["P"], "factor": 1, "factors": [1, 1.05, 1]})),
        ] {
            built.execute(command, &params).unwrap();
        }
        let (saved, rebuilt) = (opened.model.state(), built.model.state());
        let (saved, rebuilt) = (saved.body("P").unwrap(), rebuilt.body("P").unwrap());
        assert!((0..saved.body.face_count()).all(|i| {
            saved.body.face_exact(i).zip(rebuilt.body.face_exact(i)).is_some_and(|(x, y)| solidcraft_kernel::same_exact_surface(&x, &y, 1e-6))
        }));
        let said = difference(saved, Some(rebuilt));
        assert_eq!(said.as_deref(), Some("its changed faces have an area of 7180.710 mm² saved, 1461.070 mm² rebuilt"));
        super::MEASURED.with(|n| n.set(0));
        assert_eq!(difference(rebuilt, Some(rebuilt)), None);
        assert_eq!(super::MEASURED.with(std::cell::Cell::get), 0, "a body that did not change is not measured");
    }

    /// Two equal half balls on opposite sides of a block, scaled 1.05 times along Y, so both are splines
    /// of one area. In one body the first ball's trims are too wide, by 100 mm² of its area, in the
    /// other the second's: one round grows by what the other shrinks, and the sums are the same.
    /// It is said all the same. A round with none in its place is said to be alone.
    #[cfg(feature = "solidcore")]
    #[test]
    fn two_faces_that_change_by_opposite_areas_are_said() {
        use solidcraft_kernel::api::record::brep::{Curve2, Loop};
        let balls = |second: f64| {
            let mut s = Session::default();
            for (command, params) in [
                ("solid.box", json!({"body_name": "P", "length": 100, "width": 70, "height": 40, "corner": [0, 0, 0]})),
                ("solid.sphere", json!({"center": [50, 0, 20], "radius": 15, "operation": "join", "targets": ["P"]})),
                ("solid.sphere", json!({"center": [50, 70, 20], "radius": second, "operation": "join", "targets": ["P"]})),
                ("solid.scale", json!({"bodies": ["P"], "factor": 1, "factors": [1, 1.05, 1]})),
            ] {
                s.execute(command, &params).unwrap();
            }
            s.model.state().body("P").unwrap().clone()
        };
        let good = &balls(15.0);
        let area = |b: &solidcraft_doc::ModelBody, i: usize| b.body.face_area(i).unwrap().unwrap();
        // (the flat sides are splines too, of other areas: a stretched half ball has 1461.070 mm²)
        let rounds: Vec<usize> = (0..good.body.face_count()).filter(|i| (area(good, *i) - 1461.070).abs() < 0.01).collect();
        assert_eq!(rounds.len(), 2);
        let widened = |face: usize, by: f64| {
            let mut record = good.body.record().clone();
            for r#loop in &mut record.faces[face].loops {
                let Loop::Edges { edges } = r#loop else { panic!("a round without edges") };
                for used in edges {
                    let mut trim = (*used.pcurve).clone();
                    match &mut trim {
                        Curve2::Spline { points, .. } => points.iter_mut().for_each(|p| p[0] *= by),
                        Curve2::RationalSpline { homogeneous, .. } => homogeneous.iter_mut().for_each(|p| p[0] *= by),
                    }
                    used.pcurve = trim.into();
                }
            }
            let mut out = good.clone();
            out.body = solidcraft_kernel::Body::from_record(record).unwrap();
            out
        };
        // The area grows with the width, so halving finds the width that adds 100 mm².
        let grown = |face: usize| {
            let (mut low, mut high) = (1.0, 1.1);
            for _ in 0..40 {
                let by = (low + high) / 2.0;
                if area(&widened(face, by), face) < area(good, face) + 100.0 { low = by } else { high = by }
            }
            widened(face, high)
        };
        let (first, second) = (grown(rounds[0]), grown(rounds[1]));
        let [one, two] = [&first, &second].map(|b| [area(b, rounds[0]), area(b, rounds[1])]);
        assert!((one[0] - two[0]).abs() > 1.0 && (one[0] + one[1] - two[0] - two[1]).abs() < 1e-6, "{one:?} {two:?}");
        let said = difference(&first, Some(&second)).unwrap_or_default();
        assert!(said.starts_with(super::CHANGED_AREA), "{said}");
        assert_eq!(difference(&first, Some(&first)), None);
        // A round with another rim has none in its place: that is a change too.
        let other = balls(14.0);
        assert!(matches!(super::areas_in_place(&good.body, &good.body, 1e-6), super::InPlace::Same));
        assert!(matches!(super::areas_in_place(&good.body, &other.body, 1e-6), super::InPlace::Alone(_)));
    }

    /// What two balls of radius 15 and 20, 18 apart, have in common, scaled 1.05 times along Y: two
    /// splines of different areas with one rim. The same body with the two in the other order has each
    /// in its place and is not said to differ.
    #[cfg(feature = "solidcore")]
    #[test]
    fn two_faces_with_one_rim_in_the_other_order_are_the_same() {
        let mut s = Session::default();
        for (command, params) in [
            ("solid.sphere", json!({"center": [0, 0, 0], "radius": 15, "body_name": "P"})),
            ("solid.sphere", json!({"center": [0, 0, 18], "radius": 20, "operation": "intersect", "targets": ["P"]})),
            ("solid.scale", json!({"bodies": ["P"], "factor": 1, "factors": [1, 1.05, 1]})),
        ] {
            s.execute(command, &params).unwrap();
        }
        let saved = &s.model.state().body("P").unwrap().clone();
        assert!(saved.body.face_count() == 2 && !super::analytic(&saved.body, 0) && !super::analytic(&saved.body, 1));
        let [x, y] = [0, 1].map(|i| saved.body.face_area(i).unwrap().unwrap());
        assert!((x - y).abs() > 100.0, "{x} {y}");
        let mut record = saved.body.record().clone();
        // (the faces are numbered as the shell lists them)
        let [solidcraft_kernel::api::record::brep::Shell::Faces { faces, .. }] = record.shells.as_mut_slice() else { panic!("one shell") };
        faces.reverse();
        let mut rebuilt = saved.clone();
        rebuilt.body = solidcraft_kernel::Body::from_record(record.canonical().unwrap().brep).unwrap();
        assert!((rebuilt.body.face_area(0).unwrap().unwrap() - y).abs() < 1e-6 * y, "the faces in the other order");
        assert_eq!(difference(saved, Some(&rebuilt)), None);
        assert_eq!(difference(&rebuilt, Some(saved)), None);
    }

    /// #37070 where the faces come back in another order too, so their normals tell the cavity
    /// turned: a 30 x 30 x 5 mm plate with four holes of radius 2, hollowed to a 1 mm wall. It
    /// holds `4500 - 80 pi` round a cavity of `28 * 28 * 3 - 4 * 9 pi * 3`.
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_cavity_turned_inside_out_is_said_with_its_faces_in_another_order() {
        let hollow = |reversed: bool| {
            let mut s = plate(2, reversed);
            s.execute("solid.shell", &json!({"faces": [], "thickness": 1})).unwrap();
            s
        };
        let (s, t) = (hollow(false), hollow(true));
        let (one, other) = (s.model.state(), t.model.state());
        let (one, other) = (one.body("Plate").unwrap(), other.body("Plate").unwrap());
        let moved = (0..one.body.face_count())
            .filter(|i| {
                !one.body.face_exact(*i).zip(other.body.face_exact(*i)).is_some_and(|(x, y)| solidcraft_kernel::same_exact_surface(&x, &y, 1e-6))
            })
            .count();
        assert!(moved > 0, "the faces come back in another order");
        super::MEASURED.with(|n| n.set(0));
        assert_eq!(difference(one, Some(other)), None);
        assert_eq!(super::MEASURED.with(std::cell::Cell::get), 0, "faces in another order that point the same way are not measured");
        let mut saved = one.clone();
        saved.body = cavity_turned(&one.body);
        let (outer, cavity) = (4500.0 - 80.0 * std::f64::consts::PI, 2352.0 - 108.0 * std::f64::consts::PI);
        let want = format!("volume {:.3} mm³ saved, {:.3} mm³ rebuilt", outer + cavity, outer - cavity);
        assert_eq!(difference(&saved, Some(other)), Some(want));
    }

    /// `body` with the faces of its shells `turned` pointing the other way.
    #[cfg(feature = "solidcore")]
    fn shells_turned(body: &solidcraft_kernel::Body, turned: &[usize]) -> solidcraft_kernel::Body {
        let mut record = body.record().clone();
        for shell in turned {
            let solidcraft_kernel::api::record::brep::Shell::Faces { faces, .. } = &mut record.shells[*shell] else { panic!("a shell of faces") };
            faces.iter_mut().for_each(|face| face.forward = !face.forward);
        }
        solidcraft_kernel::Body::from_record(record.canonical().unwrap().brep).unwrap()
    }

    /// #3058: a saved solid that faces inward has no volume to measure. Where the rebuilt one has
    /// one, the open says so with it and shows the rebuilt body, with no undo step. Where neither
    /// can be measured (`-20³ + 18³` and `-20³ - 18³`), nothing is said, though faces of the two
    /// point different ways, so both were looked at.
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_saved_body_without_a_volume_is_said_only_where_the_rebuilt_one_has_one() {
        let hollow = hollow_cube();
        let with = |body: &solidcraft_kernel::Body| {
            let mut s = hollow_cube();
            Arc::make_mut(&mut s.model.results.last_mut().unwrap().state).bodies[0].body = body.clone();
            s
        };
        let cube = hollow.model.state().body("Cube").unwrap().body.clone();
        let (inward, both) = (shells_turned(&cube, &[0]), shells_turned(&cube, &[0, 1]));
        for body in [&inward, &both] {
            assert!(solidcraft_kernel::measure_mass(body).is_err(), "no volume to measure");
        }
        let opened = |was: &solidcraft_kernel::Body, now: &solidcraft_kernel::Body| {
            let old = with(was);
            let saved = old.model.saved(&old.doc).expect("saved model");
            let mut s = with(now);
            super::MEASURED.with(|n| n.set(0));
            let steps = s.undo.len();
            let said = super::keep_saved_model(&mut s, &saved);
            assert!(super::MEASURED.with(std::cell::Cell::get) > 0, "the two are measured");
            assert_eq!(s.undo.len(), steps, "nothing is kept as saved");
            said
        };
        let said = opened(&inward, &cube);
        let [line] = said.as_slice() else { panic!("one line: {said:?}") };
        assert_eq!(
            line,
            "Cube came out differently when this version of SolidCraft rebuilt the design (it had no volume that could be measured, 2168.000 mm³ rebuilt): it is shown as rebuilt"
        );
        assert_eq!(opened(&both, &inward), Vec::<String>::new(), "neither can be measured");
        assert_eq!(opened(&inward, &both), Vec::<String>::new(), "neither can be measured");
    }

    /// Opening a design whose saved model has the cavity filled says so. The saved body can't be
    /// kept: a base feature reads its cavity hollow, which the same comparison notices, so the
    /// design shows the rebuilt one.
    #[cfg(feature = "solidcore")]
    #[test]
    fn opening_a_design_saved_with_its_cavity_filled_says_it_came_out_differently() {
        let mut old = hollow_cube();
        let state = Arc::make_mut(&mut old.model.results.last_mut().unwrap().state);
        state.bodies[0].body = cavity_turned(&state.bodies[0].body);
        let mut saved = old.model.saved(&old.doc).expect("saved model");
        // As an older build saved it: this build takes none of its features' results.
        for f in saved.records["features"].as_array_mut().unwrap() {
            f.as_object_mut().unwrap().remove("results");
        }
        let validation = old.validation();
        let Ok(mut shown) = Session::opened_from_another_build((*old.doc).clone(), &saved, validation) else { panic!("the saved model shows") };
        let volume = |s: &Session| solidcraft_kernel::measure(&s.model.state().body("Cube").unwrap().body).unwrap().volume;
        let (filled, hollow) = (8000.0 + 5832.0, 8000.0 - 5832.0);
        assert!((volume(&shown) - filled).abs() < 1e-6, "shown as saved: {}", volume(&shown));
        shown.recheck = super::Recheck::start(shown.doc.clone(), Some(saved), shown.model.state(), validation);
        let said = shown.settle_recheck(true);
        let [line] = said.as_slice() else { panic!("one line: {said:?}") };
        assert!(line.starts_with("Cube came out differently") && line.contains("volume 13832.000 mm³ saved, 2168.000 mm³ rebuilt"), "{line}");
        assert!(line.ends_with("(it did not come back the same): it is shown as rebuilt"), "{line}");
        assert!((volume(&shown) - hollow).abs() < 1e-6, "shown as rebuilt: {}", volume(&shown));
    }

    /// The prism of #38276, 8707 mm³ (that issue's test works it out), with a chamfer on an upright edge of
    /// its wavy wall. It builds on the part as its check healed it, and is refused on the part as it is read:
    /// the second session has the design like that, with the check still running.
    #[cfg(feature = "solidcore")]
    fn chamfered_part_its_check_heals() -> (Session, Session) {
        let step = include_str!("../../../../tests/step-regressions/wavy_wall_breaks_close_together.step");
        let mut doc = solidcraft_doc::Document::new("Holder");
        doc.add_feature(solidcraft_io::step_import_feature(step.as_bytes(), "part.step").unwrap().kind, None).unwrap();
        let mut healed = Session::opened(doc, None);
        healed.model.running_import_checks().for_each(|(_, checks)| {
            checks.wait();
        });
        healed.settle_import_checks();
        let part = healed.model.state().bodies[0].name.clone();
        healed.execute("solid.chamfer", &json!({"body": part, "edges": [[40, 20, 5]], "distance": 2})).unwrap();
        assert!(prism_volume(&healed) < 8700.0, "{}", prism_volume(&healed));
        let held = solidcraft_kernel::ImportChecks::hold_open_for_tests();
        solidcraft_kernel::forget_recent_step_imports();
        let as_read = Session::opened((*healed.doc).clone(), None);
        assert!(as_read.model.checking_imports(), "its check still runs");
        assert!(as_read.model.results.iter().any(|r| r.error.is_some()), "refused on the part as it is read");
        assert!((prism_volume(&as_read) - 8707.0).abs() < 0.55, "{}", prism_volume(&as_read));
        drop(held);
        (healed, as_read)
    }

    #[cfg(feature = "solidcore")]
    fn prism_volume(s: &Session) -> f64 {
        let state = s.model.state();
        let [body] = state.bodies.as_slice() else { panic!("one body") };
        solidcraft_kernel::measure_mass(&body.body).unwrap().volume
    }

    /// `old` as a window shows it that another build saved, its rebuild not started. The part's file is
    /// read again for it.
    #[cfg(feature = "solidcore")]
    fn shown_from_another_build(old: &Session) -> Session {
        let mut saved = old.model.saved(&old.doc).expect("saved model");
        // As an older build saved it: this build takes none of its features' results.
        for f in saved.records["features"].as_array_mut().unwrap() {
            f.as_object_mut().unwrap().remove("results");
        }
        let validation = old.validation();
        let Ok(mut shown) = Session::opened_from_another_build((*old.doc).clone(), &saved, validation) else { panic!("the saved model shows") };
        shown.recheck = super::Recheck::start(shown.doc.clone(), Some(saved), shown.model.state(), validation);
        solidcraft_kernel::forget_recent_step_imports();
        shown
    }

    /// Wait for the checks of the parts `s` read and take what they healed, as the window does once they
    /// end.
    #[cfg(feature = "solidcore")]
    fn end_import_checks(s: &mut Session) {
        s.model.running_import_checks().for_each(|(_, checks)| {
            checks.wait();
        });
        s.settle_import_checks();
    }

    /// #12457: a design saved with a part as its file has it, where this build heals that part. What comes
    /// out differently is said when the rebuild ends, and the check's end changes no shape after that.
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_part_healed_after_it_is_read_is_healed_before_the_rebuild_is_compared() {
        let (mut old, as_read) = chamfered_part_its_check_heals();
        let healed = prism_volume(&old);
        for (r, read) in old.model.results.iter_mut().zip(&as_read.model.results) {
            r.state = read.state.clone();
            r.error.clone_from(&read.error);
        }
        let mut shown = shown_from_another_build(&old);
        let said = shown.settle_recheck(true);
        let volume = prism_volume(&shown);
        assert!(!said.is_empty(), "the chamfer is not what was saved: {volume}");
        assert!(!shown.model.has_pending_import_checks(), "nothing is left to heal");
        assert!((volume - healed).abs() < 1e-6, "{volume}, with the part healed {healed}");
        end_import_checks(&mut shown);
        assert!((prism_volume(&shown) - volume).abs() < 1e-6, "{volume} became {} after {said:?}", prism_volume(&shown));
    }

    /// The same design saved with the part healed: nothing differs, so nothing is said.
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_part_that_heals_to_what_was_saved_is_not_said_to_differ() {
        let (old, _) = chamfered_part_its_check_heals();
        let mut shown = shown_from_another_build(&old);
        let said = shown.settle_recheck(true);
        assert!(said.is_empty(), "{said:?}");
        assert!(!shown.model.has_pending_import_checks(), "nothing is left to heal");
        end_import_checks(&mut shown);
        assert!((prism_volume(&shown) - prism_volume(&old)).abs() < 1e-6, "{}", prism_volume(&shown));
    }

    /// The rebuild waits for the check of a part, and one nobody takes any more ends without it.
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_rebuild_given_up_while_a_part_is_checked_ends_at_once() {
        use std::time::Duration;
        let (old, _) = chamfered_part_its_check_heals();
        let mut shown = shown_from_another_build(&old);
        let (ended, wait) = std::sync::mpsc::channel();
        shown.on_recheck_end(Arc::new(move || {
            let _ = ended.send(());
        }));
        let held = solidcraft_kernel::ImportChecks::hold_open_for_tests();
        shown.begin_recheck();
        assert!(wait.recv_timeout(Duration::from_secs(5)).is_err(), "it waits for the check");
        shown.recheck = None;
        assert!(wait.recv_timeout(Duration::from_secs(60)).is_ok(), "it ended with the check still running");
        drop(held);
    }

    /// The circles and picks of #42190, also turned over about X when `turned`. Recreate the
    /// old saved wall with the public bridge primitives: independently started rims, 33 stations,
    /// G1 at both ends, and the least radial deviation on the old 7 x 7 grid of the 25 crowns.
    /// This is test data construction, never another implementation used to rebuild a design.
    #[cfg(feature = "solidcore")]
    fn saved_round_match(turned: bool) -> Session {
        use cad_geom::det::DetMath;
        use cad_values::Vec3;
        use solidcraft_geom::Vec3Geom as _;
        use solidcraft_kernel::{Continuity, bridge, chain, frames, sample_grid};

        let sign = if turned { -1.0 } else { 1.0 };
        let (x, y) = (-0.34202014332566855, -0.9396926207859084);
        let mut s = Session::default();
        for (name, origin, x_dir, y_dir, distance, body) in [
            ("w", [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, sign, 0.0], 43.52, "W"),
            ("t", [0.0, 0.0, sign * 51.96], [x, sign * y, 0.0], [-y, sign * x, 0.0], 6.0, "Tg"),
        ] {
            s.execute("sketch.create", &json!({"name": name, "plane": {"origin": origin, "x_dir": x_dir, "y_dir": y_dir}})).unwrap();
            s.execute("sketch.circle.center", &json!({"center": [0, 0], "radius": 17.59})).unwrap();
            s.execute("sketch.finish", &json!({})).unwrap();
            s.execute("surface.extrude", &json!({"sketch": name, "curves": ["c1"], "distance": distance, "body_name": body})).unwrap();
        }
        let state = s.model.state();
        let (wall, target) = (&state.body("W").unwrap().body, &state.body("Tg").unwrap().body);
        let pick = Vec3::new(12.51810503379402, sign * 12.35739237715226, sign * 51.96);
        let near = chain(target, &[pick]).unwrap();
        let far = chain(wall, &[Vec3::new(pick.x, pick.y, 0.0)]).unwrap();
        let mid_near = Vec3::new(-17.59 * x, -sign * 17.59 * y, sign * 51.96);
        let leave = (Vec3::new(-17.59, 0.0, 0.0) - mid_near).normalized().unwrap();
        let mut a = frames(target, 0, &near, leave, 33).unwrap();
        let b = frames(wall, 0, &far, leave * -1.0, 33).unwrap();
        let direct: f64 = a.iter().zip(&b).map(|(a, b)| a.p.dist(b.p)).sum();
        let reversed: f64 = a.iter().zip(b.iter().rev()).map(|(a, b)| a.p.dist(b.p)).sum();
        if reversed < direct {
            a.reverse();
        }
        let mut best: Option<(f64, solidcraft_kernel::Body)> = None;
        for ca in [-0.5, 0.0, 0.5, 1.0, 2.0] {
            for cb in [-0.5, 0.0, 0.5, 1.0, 2.0] {
                let made = bridge(&a, &b, [Continuity::G1; 2], [ca, cb]).unwrap();
                // The original support is the infinite cylinder x² + y² = 17.59², so its
                // exact point distance is |hypot(x,y) - 17.59|. No trimmed-face query is needed.
                let stray: f64 = sample_grid(&made, 7, 7).unwrap().into_iter().flatten().map(|p| (p.x.det_hypot(p.y) - 17.59).det_powi(2)).sum();
                if best.as_ref().is_none_or(|(d, _)| stray < *d) {
                    best = Some((stray, made));
                }
            }
        }
        let mut legacy = best.unwrap().1;
        let normal = {
            let query = solidcraft_kernel::query::Query::of(&legacy);
            let uv = query.face_uv(0, mid_near, f64::INFINITY).unwrap();
            query.face_normal(0, uv).unwrap()
        };
        if normal.dot(Vec3::new(mid_near.x, mid_near.y, 0.0)) < 0.0 {
            legacy = solidcraft_kernel::reverse_faces(&legacy, &[mid_near]).unwrap();
        }
        s.execute(
            "surface.match",
            &json!({"body": "W", "faces": [[pick.x, pick.y, sign * 21.76]], "target": "Tg", "edges": [[pick.x, pick.y, pick.z]], "order": "g1"}),
        )
        .unwrap();
        let state = Arc::make_mut(&mut s.model.results.last_mut().unwrap().state);
        state.bodies.iter_mut().find(|b| b.name == "W").unwrap().body = legacy;
        s
    }

    /// Stamp a test container as another evaluation's so `doc.open` compares its saved model.
    #[cfg(feature = "solidcore")]
    fn earlier_match_build(bytes: &[u8]) -> Vec<u8> {
        use std::io::{Read as _, Write as _};

        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut out = std::io::Cursor::new(Vec::new());
        let mut zip = zip::ZipWriter::new(&mut out);
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).unwrap();
            let name = entry.name().unwrap().to_string();
            let mut data = Vec::new();
            entry.read_to_end(&mut data).unwrap();
            if name == "cache/model.json" {
                let mut manifest: serde_json::Value = serde_json::from_slice(&data).unwrap();
                manifest["evaluation"] = json!(format!("{}/x86_64-windows", "0".repeat(64)));
                data = serde_json::to_vec(&manifest).unwrap();
            }
            zip.start_file(name, zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();
            zip.write_all(&data).unwrap();
        }
        zip.finish().unwrap();
        out.into_inner()
    }

    /// Opening a closed Surface Match wall saved before its rims were paired keeps its saved
    /// spline as a base feature (#42190), also in another orientation. Rebuilding rightly gives
    /// the cylinder R = 17.59, z in [0, 51.96], area 2πRH = 1827.9528π, about 5742.68 mm².
    /// The saved spline is twisted: that cylinder formula must not be used as its expected area.
    #[cfg(feature = "solidcore")]
    #[test]
    fn opening_a_saved_closed_match_keeps_the_saved_wall() {
        for turned in [false, true] {
            let old = saved_round_match(turned);
            let before = old.model.state();
            let saved_wall = before.body("W").unwrap();
            let saved_area = solidcraft_kernel::measure_mass(&saved_wall.body).unwrap().area;
            // The saved wall must be a twisted one, far from the cylinder a rebuild gives. That it
            // is kept is checked on the exact B-rep below.
            assert!((saved_area - 1827.9528 * std::f64::consts::PI).abs() > 100.0, "twisted wall: {saved_area}");
            let mut saved = old.model.saved(&old.doc).unwrap();
            for f in saved.records["features"].as_array_mut().unwrap() {
                f.as_object_mut().unwrap().remove("results");
            }
            let bytes =
                solidcraft_io::write_design_container_with_cache(&old.doc, solidcraft_io::DesignCompression::Fast, None, Some(&saved)).unwrap();
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("wall.sc");
            std::fs::write(&path, earlier_match_build(&bytes)).unwrap();
            let mut shown = Session::default();
            let reply = shown.execute("doc.open", &json!({"path": path})).unwrap();
            let said = format!("{reply} {}", shown.settle_recheck(true).join(" "));
            assert!(said.contains("W came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
            assert!(!said.contains("could not be kept"), "{said}");
            let now = shown.model.state();
            let kept = now.body("W").unwrap();
            assert_eq!(difference(saved_wall, Some(kept)), None);
            let base = shown.doc.feature(kept.feature).unwrap();
            assert!(matches!(base.kind, solidcraft_doc::FeatureKind::Import { records: Some(_), .. }), "saved as native records");
            assert!((solidcraft_kernel::measure_mass(&kept.body).unwrap().area - saved_area).abs() < 1e-6);
            shown.execute("edit.undo", &json!({})).unwrap();
            let rebuilt = shown.model.state();
            let rebuilt_area = solidcraft_kernel::measure_mass(&rebuilt.body("W").unwrap().body).unwrap().area;
            assert!((rebuilt_area - 1827.9528 * std::f64::consts::PI).abs() < 0.01, "rebuilt cylinder: {rebuilt_area}");
            shown.execute("edit.redo", &json!({})).unwrap();
            assert_eq!(difference(saved_wall, shown.model.state().body("W")), None);
            // Save the base and reopen cold: retention must not depend on an in-memory import.
            let again = dir.path().join("kept.sc");
            shown.execute("file.save_as", &json!({"path": again})).unwrap();
            solidcraft_kernel::forget_recent_step_imports();
            let mut cold = Session::default();
            cold.execute("doc.open", &json!({"path": again})).unwrap();
            assert!(cold.settle_recheck(true).is_empty());
            assert_eq!(difference(saved_wall, cold.model.state().body("W")), None);
        }
    }

    /// A neighbouring surface that already freezes correctly must still be kept: a 20 x 10 mm
    /// flat patch saved before its sketch was changed to a 30 x 10 patch. Areas are 200 and 300.
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_saved_flat_patch_still_keeps_its_shape() {
        let patch = |width: f64| {
            let mut s = Session::default();
            s.execute("sketch.create", &json!({"plane": "XY", "name": "S"})).unwrap();
            s.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [width, 10]})).unwrap();
            s.execute("sketch.finish", &json!({})).unwrap();
            s.execute("surface.patch", &json!({"sketch": "S", "body_name": "A"})).unwrap();
            s
        };
        let old = patch(20.0);
        let saved = old.model.saved(&old.doc).unwrap();
        let mut rebuilt = patch(30.0);
        let said = super::keep_saved_model(&mut rebuilt, &saved).join(" ");
        assert!(said.contains("Undo shows the rebuilt one") && !said.contains("could not be kept"), "{said}");
        assert!((solidcraft_kernel::measure_mass(&rebuilt.model.state().body("A").unwrap().body).unwrap().area - 200.0).abs() < 1e-6);
        rebuilt.execute("edit.undo", &json!({})).unwrap();
        assert!((solidcraft_kernel::measure_mass(&rebuilt.model.state().body("A").unwrap().body).unwrap().area - 300.0).abs() < 1e-6);
    }

    /// A dome stitched to a flat plate that runs on under it, the plate's face first or the dome's,
    /// is the same shape: the plate holds the dome's edges, but was never the dome's face.
    #[test]
    fn a_plate_under_a_dome_is_not_taken_for_the_flat_side_it_was() {
        let states = [["Plate", "Dome"], ["Dome", "Plate"]].map(|bodies| {
            let mut s = Session::default();
            let loops = [
                ("S", [[0.0, 0.0], [29.18519, 50.48365], [12.39874, 31.77571], [0.30116, 20.51877]]),
                ("O", [[-10.0, -10.0], [45.0, -10.0], [45.0, 60.0], [-10.0, 60.0]]),
            ];
            for (name, corners) in loops {
                s.execute("sketch.create", &json!({"plane": "XY", "name": name})).unwrap();
                for k in 0..4 {
                    s.execute("sketch.line", &json!({"points": [corners[k], corners[(k + 1) % 4]]})).unwrap();
                }
                s.execute("sketch.finish", &json!({})).unwrap();
            }
            s.execute("surface.patch", &json!({"sketch": "O", "body_name": "Plate"})).unwrap();
            let curves = ["l1", "l2", "l3", "l4"];
            s.execute("surface.boundary", &json!({"sketch": "S", "curves": curves, "crown": 0.02, "body_name": "Dome"})).unwrap();
            s.execute("surface.stitch", &json!({"bodies": bodies})).unwrap();
            s.model.state()
        });
        let [plate_first, dome_first] = states.each_ref().map(|state| {
            assert_eq!(state.bodies.len(), 1);
            &state.bodies[0]
        });
        assert!(super::analytic(&plate_first.body, 0) && !super::analytic(&dome_first.body, 0), "the faces in another order");
        assert_eq!(difference(plate_first, Some(dome_first)), None);
        assert_eq!(difference(dome_first, Some(plate_first)), None);
    }

    /// A loose tolerance hides no change of a face whose edges lie where they were (#38810), and
    /// makes none up. The saved body of `boundary-crown-in-plate-faces-reordered-loose.sc`, a dome
    /// (crown 0.01) in a plate, states 0.678 mm. That is what a build before #38273 stated for it;
    /// the dome is this build's, which gives the same shape a tight tolerance, and its two faces in
    /// another order, which is no difference. A dome is `crown` times the loop's size high, so with
    /// a crown of 0.008 it is a fifth lower, 0.12 mm of 0.60: far less than the 0.678 mm, and with
    /// too little area to tell.
    #[test]
    fn a_loose_tolerance_hides_no_changed_face_and_makes_none_up() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/boundary-crown-in-plate-faces-reordered-loose.sc");
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        s.execute("doc.open", &json!({"path": path})).unwrap();
        let saved = s.model.state();
        let said = s.settle_recheck(true);
        assert!(said.is_empty(), "{said:?}");
        let rebuilt = s.model.state();
        let mut doc = (*s.doc).clone();
        for feature in doc.features.iter().map(|f| f.id).collect::<Vec<_>>() {
            if let Some(solidcraft_doc::FeatureKind::SurfaceBoundary { crown, .. }) = doc.feature_mut(feature).map(|f| &mut f.kind) {
                *crown = 0.008;
            }
        }
        s.set_doc(doc);
        s.refresh();
        let lowered = s.model.state();

        let [was, turned, lower] = [&saved, &rebuilt, &lowered].map(|state| state.body("B").unwrap());
        let loose = super::body_tolerance(&was.body);
        assert!(loose > 0.5, "a loose tolerance: {loose}");
        assert!(super::analytic(&was.body, 0) && !super::analytic(&turned.body, 0), "the faces in another order");
        let height = |b: &solidcraft_doc::ModelBody| solidcraft_kernel::measure(&b.body).unwrap().bbox.max.z;
        let lost = height(was) - height(lower);
        assert!((lost - 0.12).abs() < 0.01, "lower by {lost}");
        for (x, y) in [(was, turned), (turned, was), (was, lower), (lower, was)] {
            assert!(super::edges_meet(&x.body, &y.body), "the finer comparison is asked");
        }
        assert_eq!(difference(was, Some(turned)), None, "the same shape");
        assert_eq!(difference(turned, Some(was)), None, "the same shape");
        for (x, y) in [(was, lower), (lower, was)] {
            let why = difference(x, Some(y)).expect("a dome of another height");
            assert!(why.starts_with("its face through"), "{why}");
        }
    }

    /// A plate 0.05 mm thicker than it was, less than the 0.1 mm its corners state, is said by its
    /// volume. The same plate is not, nor is one whose faces come back in another order. So is a
    /// blend between two cylinders whose face is a little fuller, by less than 0.01 mm, between the
    /// edges it had.
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_loose_tolerance_hides_no_changed_volume_and_makes_none_up() {
        let block = |height: f64| {
            let mut s = Session::default();
            s.execute("solid.box", &json!({"body_name": "Plate", "length": 20, "width": 10, "height": height})).unwrap();
            s
        };
        let body_of = |s: &Session| s.model.state().bodies[0].clone();
        let loosened = |mut body: solidcraft_doc::ModelBody| {
            let mut record = body.body.record().clone();
            record.tolerance = 0.1;
            record.edges.iter_mut().for_each(|e| e.tolerance = 0.1);
            record.vertices.iter_mut().for_each(|v| v.tolerance = 0.1);
            body.body = solidcraft_kernel::Body::from_record(record).unwrap();
            body
        };
        let (saved, thicker) = (loosened(body_of(&block(5.0))), body_of(&block(5.05)));
        assert_eq!(super::body_tolerance(&saved.body), 0.1);
        assert_eq!(difference(&saved, Some(&thicker)).as_deref(), Some("volume 1000.000 mm³ saved, 1010.000 mm³ rebuilt"));
        assert_eq!(difference(&thicker, Some(&saved)).as_deref(), Some("volume 1010.000 mm³ saved, 1000.000 mm³ rebuilt"));
        assert_eq!(difference(&saved, Some(&body_of(&block(5.0)))), None);
        let (holes, reordered) = (loosened(body_of(&plate(2, false))), body_of(&plate(2, true)));
        assert!(!super::other_surfaces(&holes.body, &reordered.body, super::SNUG, super::SNUG)[0].is_empty(), "the faces in another order");
        assert_eq!(difference(&holes, Some(&reordered)), None);
        let mut s = Session::default();
        for (name, radius, z) in [("Low", 10, 0), ("High", 6, 20)] {
            let cylinder = json!({"body_name": name, "radius": radius, "height": 10, "base": [0, 0, z], "operation": "new"});
            s.execute("solid.cylinder", &cylinder).unwrap();
        }
        let (from, to) = (json!({"body": "Low", "edges": [[10, 0, 10]]}), json!({"body": "High", "edges": [[6, 0, 20]]}));
        s.execute("surface.blend", &json!({"from": from, "to": to, "stitch": true})).unwrap();
        let (joined, mut fuller) = (body_of(&s), body_of(&s));
        let mut record = fuller.body.record().clone();
        let mut nets = record.faces.iter_mut().filter_map(|f| match &mut f.surface {
            solidcraft_kernel::api::record::brep::Surface::Spline { points, .. } => Some(points),
            _ => None,
        });
        let net = nets.next().expect("the blend's face");
        let (i, j) = (net.len() / 2, net[0].len() / 2);
        net[i][j][2] += 0.02;
        fuller.body = solidcraft_kernel::Body::from_record(record).unwrap();
        let loose = loosened(joined.clone());
        assert!(super::edges_meet(&loose.body, &fuller.body), "the finer comparison is asked");
        let why = difference(&loose, Some(&fuller)).expect("a fuller blend");
        assert!(why.starts_with(super::CHANGED_VOLUME), "{why}");
        assert_eq!(difference(&loose, Some(&joined)), None);
    }

    /// #41830: a plate with 64 pads, each one spline face domed a little, all their edges in the
    /// plate's flat top, saved with the pads in the opposite order. The top is beside every pad and
    /// is none of them: a point or two of its rim says so. Every point of it, the edges of all the
    /// pads, was measured against each pad, which took half a minute here and over ten on an
    /// imported part.
    #[test]
    fn domed_pads_in_a_flat_side_are_told_from_it_by_a_few_points() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/plate-64-domed-pads-reordered-0.71.0.sc");
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        s.execute("doc.open", &json!({"path": path})).unwrap();
        let saved = s.model.state();
        let said = s.settle_recheck(true);
        assert!(said.is_empty(), "{said:?}");
        let rebuilt = s.model.state();
        let [was, now] = [&saved, &rebuilt].map(|state| state.body("Plate").unwrap());
        let pads = |b: &solidcraft_kernel::Body| (0..b.face_count()).filter(|i| !super::analytic(b, *i)).count();
        assert_eq!((pads(&was.body), pads(&now.body)), (64, 64));
        let [moved, _] = super::other_surfaces(&was.body, &now.body, super::SNUG, super::SNUG);
        assert!(moved.len() >= 60, "the pads come back in another order: {}", moved.len());
        for (x, y) in [(was, now), (now, was)] {
            RIM_POINTS.with(|n| n.set(0));
            super::MEASURED.with(|n| n.set(0));
            assert_eq!(difference(x, Some(y)), None);
            assert_eq!(super::MEASURED.with(std::cell::Cell::get), 0, "pads that only come back in another order are not measured");
            // Each body's 64 pads, beside the other's top: 260 edges, three points each.
            let asked = RIM_POINTS.with(std::cell::Cell::get);
            assert!((128..=3 * 128).contains(&asked), "{asked} rim points measured");
        }
    }

    /// Those 64 pads are found in their other places by their surfaces, with no point put on them for
    /// that, and a point each says that they face the same way (#45661). Ten points a pad, then five,
    /// went into it. Up to 13 a pad are still asked whether it left the flat top.
    #[test]
    fn reordered_pads_are_found_by_their_surfaces_and_face_as_they_did_by_a_point_each() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/plate-64-domed-pads-reordered-0.71.0.sc");
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        s.execute("doc.open", &json!({"path": path})).unwrap();
        let saved = s.model.state();
        s.settle_recheck(true);
        let rebuilt = s.model.state();
        let [was, now] = [&saved, &rebuilt].map(|state| &state.body("Plate").unwrap().body);
        let tol = super::body_tolerance(was).max(super::body_tolerance(now));
        PUT.with(|n| n.set(0));
        assert_eq!(super::changed_face(was, now, tol), None);
        let put = PUT.with(std::cell::Cell::get);
        assert!(put <= 14 * 64, "{put} points to find the pads");
        let [moved, _] = super::other_surfaces(was, now, tol, 0.0);
        PUT.with(|n| n.set(0));
        assert!(!super::points_another_way(was, now, &moved, tol));
        let put = PUT.with(std::cell::Cell::get);
        assert!((moved.len()..=2 * moved.len()).contains(&put), "{put} points for {} faces", moved.len());
    }

    /// One of those 64 pads a hundredth of a millimetre higher in its middle is told from the pads
    /// that only come back in another order, whichever body was saved: it alone is measured.
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_pad_raised_a_little_among_reordered_pads_is_said() {
        use solidcraft_kernel::api::record::brep::Surface;
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/plate-64-domed-pads-reordered-0.71.0.sc");
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        s.execute("doc.open", &json!({"path": path})).unwrap();
        let saved = s.model.state();
        s.settle_recheck(true);
        let rebuilt = s.model.state();
        let [was, now] = [&saved, &rebuilt].map(|state| state.body("Plate").unwrap());
        let mut record = now.body.record().clone();
        let net = record.faces.iter_mut().find_map(|face| if let Surface::Spline { points, .. } = &mut face.surface { Some(points) } else { None });
        let net = net.expect("a pad");
        let middle = net.len() / 2;
        net[middle][middle][2] += 0.01;
        let mut raised = now.clone();
        raised.body = solidcraft_kernel::Body::from_record(record.canonical().unwrap().brep).unwrap();
        let splines = |b: &solidcraft_kernel::Body| (0..b.face_count()).filter(|i| !super::analytic(b, *i)).collect::<Vec<_>>();
        for (x, y, left) in [(was, now, 0), (now, was, 0), (was, &raised, 1), (&raised, was, 1)] {
            let of = super::without_same_faces((&x.body, &splines(&x.body)), (&y.body, &splines(&y.body)));
            assert_eq!(of.map(|faces| faces.len()), [left, left]);
            assert_eq!(difference(x, Some(y)).is_some(), left > 0);
        }
    }

    /// #39455: a STEP model of two boxes, 10 x 10 x 5 and 10 x 10 x 7, 3 apart. With the first one's
    /// faces turned round it reads as 700 - 500 mm³, every face, edge and corner where it was.
    #[test]
    fn a_shell_turned_inside_out_is_said_by_the_volume() {
        let whole = include_str!("../tests/fixtures/step-two-boxes-one-model.step");
        let first = whole.find("=CLOSED_SHELL").expect("a shell");
        let turned: String = whole
            .split_inclusive('\n')
            .scan(0, |at, line| {
                let face = *at < first && (line.contains("=ADVANCED_FACE") || line.contains("=FACE_OUTER_BOUND"));
                *at += line.len();
                Some(if face { line.replace(",.T.)", ",.F.)") } else { line.to_string() })
            })
            .collect();
        let dir = tempfile::tempdir().unwrap();
        let read = |text: &str| {
            let path = dir.path().join("boxes.step");
            std::fs::write(&path, text).unwrap();
            let mut s = Session::default();
            s.execute("file.insert_step", &json!({"path": path})).unwrap();
            s.model.state()
        };
        let (whole, again, turned) = (read(whole), read(whole), read(&turned));
        let [whole, again, turned] = [&whole, &again, &turned].map(|state| &state.bodies[0]);
        assert_eq!(whole.body.shell_count(), 2);
        assert_eq!(difference(whole, Some(again)), None);
        assert_eq!(difference(turned, Some(whole)).as_deref(), Some("volume 200.000 mm³ saved, 1200.000 mm³ rebuilt"));
        assert_eq!(difference(whole, Some(turned)).as_deref(), Some("volume 1200.000 mm³ saved, 200.000 mm³ rebuilt"));
    }

    /// A block 8 x 4 x 10 whose top side is a straight line, or a control point spline along it whose
    /// point 198 of 201 is raised 0.3 and pulled 0.3 past the side's end: the bump runs on over the
    /// flat side's outline, and the flat side is still what it was.
    #[test]
    fn a_bump_past_the_flat_sides_outline_is_still_found() {
        let block = |command: &str, top: serde_json::Value| {
            let mut s = Session::default();
            s.execute("sketch.create", &json!({"plane": "XY", "name": "S"})).unwrap();
            for points in [[[8, 0], [8, -4]], [[8, -4], [0, -4]], [[0, -4], [0, 0]]] {
                s.execute("sketch.line", &json!({"points": points})).unwrap();
            }
            s.execute(command, &json!({"points": top})).unwrap();
            s.execute("sketch.finish", &json!({})).unwrap();
            s.execute("solid.extrude", &json!({"sketch": "S", "distance": 10, "body_name": "Block"})).unwrap();
            s.model.state()
        };
        let mut points: Vec<[f64; 2]> = (0..=200).map(|i| [0.04 * f64::from(i), 0.0]).collect();
        points[198] = [8.3, 0.3];
        let (flat, bumped) = (block("sketch.line", json!([[0, 0], [8, 0]])), block("sketch.spline.control_point", json!(points)));
        let why = difference(flat.body("Block").unwrap(), bumped.body("Block")).expect("a bump");
        assert!(why.starts_with(super::FOLLOWS_ITS_CURVE), "{why}");
    }

    /// Manual timing up to about 2000 reordered faces (44 x 44 holes): `cargo test --profile ci -p solidcraft-engine
    /// --lib reordered_faces_timing -- --ignored --nocapture`.
    #[test]
    #[ignore = "manual timing of the comparison on a large reordered body"]
    fn reordered_faces_timing() {
        let sizes: Vec<usize> = std::env::var("PLATE_SIZES")
            .ok()
            .map(|v| v.split(',').filter_map(|n| n.trim().parse().ok()).collect())
            .unwrap_or_else(|| vec![8, 16, 32, 44]);
        for n in sizes {
            let built = std::time::Instant::now();
            let (a, b) = (plate(n, false), plate(n, true));
            let build_ms = built.elapsed().as_secs_f64() * 1000.0;
            let (sa, sb) = (a.model.state(), b.model.state());
            let (pa, pb) = (sa.body("Plate").unwrap(), sb.body("Plate").unwrap());
            let (x, y) = (&pa.body, &pb.body);
            let tol = super::body_tolerance(x).max(super::body_tolerance(y));
            let step = |f: &dyn Fn()| {
                let t = std::time::Instant::now();
                f();
                t.elapsed().as_secs_f64() * 1000.0
            };
            let vertices = step(&|| {
                let _ = super::moved_vertex(x, y, [&[], &[]], &mut false);
            });
            let edges = step(&|| {
                let _ = super::moved_edge(x, y, tol, &mut false);
            });
            let faces = step(&|| {
                let _ = super::changed_face(x, y, tol);
            });
            SOLVES.with(|c| c.set(0));
            PROBES.with(|c| c.set(0));
            let t = std::time::Instant::now();
            let same = difference(pa, Some(pb));
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            println!("  vertices_ms={vertices:.1} edges_ms={edges:.1} faces_ms={faces:.1}");
            println!(
                "faces={} compare_ms={ms:.1} build_ms={build_ms:.0} probes={} solves={} same={}",
                pa.body.face_count(),
                PROBES.with(std::cell::Cell::get),
                SOLVES.with(std::cell::Cell::get),
                same.is_none()
            );
        }
    }
}
