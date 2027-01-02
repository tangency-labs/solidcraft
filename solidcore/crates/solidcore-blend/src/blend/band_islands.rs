//! Not upstream: the holes and bosses standing inside a round's band (one size along its edge), for the
//! round's caller to watch (solidcraft#33635-#33637, #33618): an island is a connected set of
//! faces whose whole boundary lies on a face the round rolls on (a hole's or pocket's walls
//! and floor, a boss's sides and top) with its rim reaching into the band, the strip of the
//! face between the edge and the round's rail ([`islands_in_band`]).

use std::collections::BTreeSet;

use crate::blend::carried_face::SMOOTH;
use crate::blend::chamfer_side::{outward, wedge_at_middle};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::error::{EntityRef, Result};
use crate::geom::tol::{brep_zone_tol_3d, SmallTopoType};
use crate::intersect::point_class::PointClassType;
use crate::kernel::Kernel;
use crate::mass::integrator::properties::region_material;
use crate::math::{det, Point3, Vec3};
use crate::query::api_queries::{
    edge_closest_point, face_get_boundary_loops, face_internal_point, face_normal_at_edge,
    face_normal_at_point,
};
use crate::query::brep::BrepClassifier;
use crate::surface::procedural_blend::chamfer::ChamferSize;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::{edge, loopuse, Brep, EdgeId, FaceId};

/// How much wider than the band at the edge's middle a feature's rim may lie and still be
/// watched: the band's width is read at one place, and a feature watched where the round
/// misses it is only classified twice.
const BAND_MARGIN: f64 = 1.1;

/// Points read along each edge of a feature's rim, its ends included.
const RIM_SAMPLES: usize = 8;

/// The width of a constant round of radius `r` on each face of an edge whose faces' outward
/// normals are `wedge` apart: `r tan(wedge / 2)` (the round's rail is that far from the edge
/// on each face, for planes).
fn band_width(r: f64, wedge: f64) -> f64 {
    r * det::tan(wedge / 2.0)
}

/// The widest setback along either face of an edge whose outward normals are `wedge` apart,
/// for a chamfer of `size`.
fn chamfer_width(size: ChamferSize, wedge: f64) -> f64 {
    match size {
        ChamferSize::Distances([a, c]) => a.max(c),
        ChamferSize::DistanceAngle { distance, angle } => {
            let other = if angle > 0.0 && angle < wedge {
                let denom = det::sin(wedge - angle);
                if denom > 0.0 {
                    distance * det::sin(angle) / denom
                } else {
                    0.0
                }
            } else {
                0.0
            };
            distance.max(other)
        }
        ChamferSize::Chord(chord) => band_width(radius_of_chord(chord, wedge), wedge),
    }
}

/// The widest setback along either face of edge `e` for a chamfer of `size`, read at the edge's
/// middle: the larger of the two distances, or for a distance-and-angle chamfer the larger of the
/// given distance and the other face's setback `d sin(angle) / sin(wedge - angle)`.
pub fn chamfer_band_width(k: &Kernel, b: &mut Brep, e: EdgeId, size: ChamferSize) -> Result<f64> {
    Ok(match size {
        ChamferSize::Distances([a, c]) => a.max(c),
        ChamferSize::DistanceAngle { .. } | ChamferSize::Chord(_) => {
            chamfer_width(size, wedge_at_middle(k, b, e)?)
        }
    })
}

/// The radius of the circular round of edge `e` of `b` whose chord is `chord` wide, at the edge's
/// middle: its rails lie `r tan(wedge / 2)` from the edge, `2 r sin(wedge / 2)` apart. Not finite
/// where the faces are tangent along the edge.
pub fn chord_radius(k: &Kernel, b: &mut Brep, e: EdgeId, chord: f64) -> Result<f64> {
    Ok(radius_of_chord(chord, wedge_at_middle(k, b, e)?))
}

/// [`chord_radius`] between faces whose outward normals are `wedge` apart.
fn radius_of_chord(chord: f64, wedge: f64) -> f64 {
    chord / (2.0 * det::sin(wedge / 2.0))
}

/// The islands of `b` whose rim reaches into the band of the round of radius `r` on each
/// picked edge `e` (each found once).
///
/// An island is found from each face across an edge of a face the round rolls on, and its rim
/// is its whole boundary, wherever that lies in the face's loops: a hole drilled across the
/// seam of a cylinder's side has its rim in the loop with the seam, not a loop of its own, and
/// one drilled across a smooth seam where a flat face meets a round has its rim across both
/// faces of that smooth ground (solidcraft#43659).
pub fn islands_in_band(
    k: &Kernel,
    b: &mut Brep,
    picked: &[(EdgeId, f64)],
) -> Result<Vec<BandIsland>> {
    let mut widths = Vec::new();
    for &(e, r) in picked {
        let wedge = wedge_at_middle(k, b, e)?;
        widths.push((e, band_width(r, wedge)));
    }
    islands_in_widths(k, b, &widths)
}

/// [`islands_in_band`] with each edge's face band width given directly (before [`BAND_MARGIN`]):
/// a round's `r tan(wedge / 2)`, or a chamfer's setback width ([`chamfer_band_width`]).
pub fn islands_in_widths(
    k: &Kernel,
    b: &mut Brep,
    picked: &[(EdgeId, f64)],
) -> Result<Vec<BandIsland>> {
    let picked_edges: BTreeSet<EdgeId> = picked.iter().map(|&(e, _)| e).collect();
    let supports: BTreeSet<FaceId> = picked
        .iter()
        .map(|&(e, _)| edge::faces(b, e, None))
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect();
    let mut picked_info: Vec<(EdgeId, f64, Vec<FaceId>)> = Vec::new();
    for &(e, raw_width) in picked {
        let width = raw_width * BAND_MARGIN;
        if !(width.is_finite() && width > 0.0) {
            continue;
        }
        picked_info.push((e, width, edge::faces(b, e, None)?));
    }
    let mut found: Vec<BandIsland> = Vec::new();
    for &(e, width, ref edge_faces) in &picked_info {
        for &face in edge_faces {
            let opposite = edge_faces.iter().copied().find(|&f| f != face);
            let ground = smooth_ground(k, b, face, opposite, &picked_edges, &supports)?;
            let mut band_edges: Vec<(EdgeId, f64)> = Vec::new();
            for &(pe, pw, ref pfaces) in &picked_info {
                if pfaces.iter().any(|f| ground.contains(f)) {
                    if let Some(entry) = band_edges.iter_mut().find(|(be, _)| *be == pe) {
                        entry.1 = entry.1.max(pw);
                    } else {
                        band_edges.push((pe, pw));
                    }
                }
            }
            if band_edges.is_empty() {
                band_edges.push((e, width));
            }
            let mut tried: BTreeSet<FaceId> = BTreeSet::new();
            for g in crate::topology::face::p4::edges(b, face, None, false, None)? {
                for start in edge::faces(b, g, None)? {
                    if ground.contains(&start)
                        || supports.contains(&start)
                        || tried.contains(&start)
                        || found.iter().any(|i| i.faces.contains(&start))
                    {
                        continue;
                    }
                    let Some((faces, rim)) = island(b, &ground, start, &supports)? else {
                        tried.insert(start);
                        continue;
                    };
                    tried.extend(faces.iter().copied());
                    let reached = rim_in_band(k, b, &rim, &band_edges)?;
                    if reached.is_empty() {
                        continue;
                    }
                    if let Some(mut island) = probe(k, b, faces, &rim)? {
                        for reached in reached {
                            island.fills |= fills(k, b, reached)?;
                        }
                        found.push(island);
                    }
                }
            }
        }
    }
    Ok(found)
}

/// Whether `a` and `other` share at least one edge of `b`.
fn faces_share_edge(b: &Brep, a: FaceId, other: FaceId) -> Result<bool> {
    for e in crate::topology::face::p4::edges(b, a, None, false, None)? {
        if edge::faces(b, e, None)?.contains(&other) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Smooth (tangent) faces continuing `face` along the same side of the blended edges: reachable
/// from `face` across smooth non-picked edges ([`edge::NotBlendable::Smooth`]) while staying on
/// faces in `supports` or bordering `opposite` (the other face of the picked edge), never
/// crossing into `opposite` (solidcraft#43659).
fn smooth_ground(
    k: &Kernel,
    b: &mut Brep,
    face: FaceId,
    opposite: Option<FaceId>,
    picked_edges: &BTreeSet<EdgeId>,
    supports: &BTreeSet<FaceId>,
) -> Result<BTreeSet<FaceId>> {
    let mut ground = BTreeSet::new();
    ground.insert(face);
    let mut visit = vec![face];
    while let Some(f) = visit.pop() {
        for g in crate::topology::face::p4::edges(b, f, None, false, None)? {
            if picked_edges.contains(&g) {
                continue;
            }
            let across = edge::faces(b, g, None)?;
            if across.len() != 2 {
                continue;
            }
            let Some(&next) = across.iter().find(|&&h| h != f) else {
                continue;
            };
            if Some(next) == opposite || ground.contains(&next) {
                continue;
            }
            let eligible = if supports.contains(&next) {
                true
            } else if let Some(opp) = opposite {
                faces_share_edge(b, next, opp)?
            } else {
                false
            };
            if !eligible {
                continue;
            }
            let smooth = match edge::blend_edgeuse_or_why(k, b, g) {
                Ok(Err(edge::NotBlendable::Smooth)) => true,
                Err(err) if err.is_cancelled() => return Err(err),
                Ok(_) | Err(_) => false,
            };
            if smooth {
                ground.insert(next);
                visit.push(next);
            }
        }
    }
    Ok(ground)
}

/// Whether the edge `e` is concave, so that its round adds material. One that cannot be read is
/// taken as not concave.
fn fills(k: &Kernel, b: &mut Brep, e: EdgeId) -> Result<bool> {
    match is_concave_edge(k, b, e) {
        Err(e) if !e.is_cancelled() => Ok(false),
        read => read,
    }
}

/// The islands of `b` that [`islands_in_band`] (whose answer is `found`) doesn't see: those whose
/// rim lies, in whole or in part, on a face that a face beside a picked edge runs on into smoothly
/// within the round's band. The round rolls on over such a face and can cover a hole in it: the
/// one in the round of a low step's top edge, under the round at the step's foot
/// (solidcraft#38739).
///
/// # Errors
/// Those of [`islands_in_band`].
pub fn islands_rolled_onto(
    k: &mut Kernel,
    b: &mut Brep,
    picked: &[(EdgeId, f64)],
    found: &[BandIsland],
) -> Result<Vec<BandIsland>> {
    let mut widths = Vec::new();
    for &(e, r) in picked {
        let wedge = wedge_at_middle(k, b, e)?;
        widths.push((e, band_width(r, wedge)));
    }
    islands_rolled_onto_widths(k, b, &widths, found)
}

/// [`islands_rolled_onto`] with each edge's face band width given directly (before [`BAND_MARGIN`]).
///
/// # Errors
/// Those of [`islands_in_widths`].
pub fn islands_rolled_onto_widths(
    k: &mut Kernel,
    b: &mut Brep,
    picked: &[(EdgeId, f64)],
    found: &[BandIsland],
) -> Result<Vec<BandIsland>> {
    let known =
        |out: &[BandIsland], f: &FaceId| found.iter().chain(out).any(|i| i.faces.contains(f));
    let mut supports: BTreeSet<FaceId> = BTreeSet::new();
    for &(e, _) in picked {
        supports.extend(edge::faces(b, e, None)?);
    }
    let mut out: Vec<BandIsland> = Vec::new();
    for &(e, raw_width) in picked {
        let width = raw_width * BAND_MARGIN;
        if !(width.is_finite() && width > 0.0) {
            continue;
        }
        for face in edge::faces(b, e, None)? {
            // the face and those it runs on into smoothly, as far as the band reaches
            let mut on = BTreeSet::from([face]);
            let mut visit = vec![face];
            while let Some(f) = visit.pop() {
                for g in crate::topology::face::p4::edges(b, f, None, false, None)? {
                    let next = edge::faces(b, g, None)?.into_iter().find(|n| *n != f);
                    let Some(next) = next else { continue };
                    if on.contains(&next)
                        || supports.contains(&next)
                        || known(&out, &next)
                        || on.len() >= MOST_ISLAND_FACES
                        || nearest(k, b, g, e)?.is_none_or(|d| d >= width)
                        || !smooth_across(k, b, g)?
                    {
                        continue;
                    }
                    on.insert(next);
                    visit.push(next);
                }
            }
            on.remove(&face);
            let rolled_onto: Vec<FaceId> = on.iter().copied().collect();
            on.insert(face);
            let mut tried: BTreeSet<FaceId> = BTreeSet::new();
            for f in rolled_onto {
                for g in crate::topology::face::p4::edges(b, f, None, false, None)? {
                    for start in edge::faces(b, g, None)? {
                        if on.contains(&start)
                            || supports.contains(&start)
                            || tried.contains(&start)
                            || known(&out, &start)
                        {
                            continue;
                        }
                        let Some((faces, rim)) = island(b, &on, start, &supports)? else {
                            tried.insert(start);
                            continue;
                        };
                        tried.extend(faces.iter().copied());
                        if rim_in_band(k, b, &rim, &[(e, width)])?.is_empty() {
                            continue;
                        }
                        if let Some(mut island) = probe(k, b, faces, &rim)? {
                            island.fills = fills(k, b, e)?;
                            out.push(island);
                        }
                    }
                }
            }
        }
    }
    Ok(out)
}

/// How near the edge `g` comes to the edge `e`, at points along it. `None` without a curve.
fn nearest(k: &Kernel, b: &Brep, g: EdgeId, e: EdgeId) -> Result<Option<f64>> {
    let Some(curve) = b.edge(g)?.curve.as_ref() else {
        return Ok(None);
    };
    let span = edge::interval(b, g)?;
    let mut near = f64::INFINITY;
    for i in 0..=RIM_SAMPLES {
        #[allow(clippy::cast_precision_loss)]
        let p = curve.evaluate_point(k, span.evaluate(i as f64 / RIM_SAMPLES as f64))?;
        near = near.min(edge_closest_point(k, b, e, p)?.closest.distance);
    }
    Ok(Some(near))
}

/// Whether the two faces of the edge `g` run on into each other smoothly at its middle. `false`
/// where a normal can't be read there.
fn smooth_across(k: &Kernel, b: &mut Brep, g: EdgeId) -> Result<bool> {
    let middle = edge::interval(b, g)?.evaluate(0.5);
    let mut normals = Vec::new();
    for u in edge::edgeuses(b, g, None, None)? {
        let Ok((_, n)) = outward(k, b, u, middle) else {
            return Ok(false);
        };
        normals.push(n);
    }
    Ok(match normals.split_first() {
        Some((first, rest)) => rest.iter().all(|n| n.dot(*first) >= 1.0 - SMOOTH),
        None => false,
    })
}

/// Whether [`islands_rolled_onto`] may find something at the edge `e`: a face beside it meets one,
/// not both flat, that holds more than a plain face's boundary ([`holds_more`]). Read without a
/// copy or the kernel, so that a plain blend stays as fast as it was.
///
/// # Errors
/// Those of the reads.
pub fn may_roll_onto_islands(b: &Brep, e: EdgeId) -> Result<bool> {
    let flat = |f: FaceId| -> Result<bool> {
        let surface = b.face(f)?.surface.as_ref();
        Ok(matches!(
            surface.map(Surface::kind),
            Some(SurfaceKind::Plane(_))
        ))
    };
    for face in edge::faces(b, e, None)? {
        for g in crate::topology::face::p4::edges(b, face, None, false, None)? {
            for next in edge::faces(b, g, None)? {
                if next != face
                    && !(flat(face)? && flat(next)?)
                    && holds_more(&face_get_boundary_loops(b, next)?)
                {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// The holes of `b` that open on more than one of the faces the rounds roll on (a bore right through
/// a rib with both sides rounded), with a mouth in the band of the round of radius `r` on a picked
/// edge `e`. None is an island ([`islands_in_band`]), whose boundary is on one face. Where the
/// rounds cover every mouth, the faces they take run down one and out of the next, and the hole goes
/// with them.
///
/// # Errors
/// A failed read, and a cancellation.
pub fn passages_in_band(
    k: &mut Kernel,
    b: &mut Brep,
    picked: &[(EdgeId, f64)],
) -> Result<Vec<BandIsland>> {
    let mut beside = Vec::new();
    for &(e, _) in picked {
        beside.push(edge::faces(b, e, None)?);
    }
    let supports: BTreeSet<FaceId> = beside.iter().flatten().copied().collect();
    let mut tried: BTreeSet<FaceId> = BTreeSet::new();
    let mut found = Vec::new();
    for (&(e, r), sides) in picked.iter().zip(&beside) {
        let width = band_width(r, wedge_at_middle(k, b, e)?) * BAND_MARGIN;
        if !(width.is_finite() && width > 0.0) {
            continue;
        }
        for &face in sides {
            for mouth in inner_loops(b, face)? {
                let Some(&first) = mouth.first() else {
                    continue;
                };
                let across = edge::faces(b, first, None)?;
                let Some(wall) = across.into_iter().find(|f| *f != face) else {
                    continue;
                };
                if tried.contains(&wall) || rim_in_band(k, b, &mouth, &[(e, width)])?.is_empty() {
                    continue;
                }
                let Some(faces) = passage(k, b, wall, &supports)? else {
                    tried.insert(wall);
                    continue;
                };
                tried.extend(faces.iter().copied());
                found.extend(in_void(k, b, (faces, wall), &mouth)?);
            }
        }
    }
    Ok(found)
}

/// The edges of each inner loop of `face`.
fn inner_loops(b: &Brep, face: FaceId) -> Result<Vec<Vec<EdgeId>>> {
    let mut inner = Vec::new();
    for l in crate::topology::face::p2::loops(b, face, false, None)? {
        if !loopuse::is_outer_loop(b, l)? {
            inner.push(loopuse::loop_edges(b, l)?.into_iter().flatten().collect());
        }
    }
    Ok(inner)
}

/// The faces of the hole reached from its `wall` without crossing `supports`, where it opens on two or
/// more of them and nowhere else, each mouth an inner loop with convex edges alone. `None` otherwise,
/// and for more than [`MOST_ISLAND_FACES`].
fn passage(
    k: &Kernel,
    b: &mut Brep,
    wall: FaceId,
    supports: &BTreeSet<FaceId>,
) -> Result<Option<BTreeSet<FaceId>>> {
    let (mut faces, mut opens_on) = (BTreeSet::new(), BTreeSet::new());
    let mut rim = BTreeSet::new();
    let mut visit = vec![wall];
    while let Some(f) = visit.pop() {
        if supports.contains(&f) || !faces.insert(f) {
            continue;
        }
        if faces.len() > MOST_ISLAND_FACES {
            return Ok(None);
        }
        for e in crate::topology::face::p4::edges(b, f, None, false, None)? {
            for g in edge::faces(b, e, None)? {
                if supports.contains(&g) {
                    opens_on.insert(g);
                    rim.insert(e);
                } else {
                    visit.push(g);
                }
            }
        }
    }
    if opens_on.len() < 2 {
        return Ok(None);
    }
    let mut mouths = BTreeSet::new();
    for &f in &opens_on {
        mouths.extend(inner_loops(b, f)?.into_iter().flatten());
    }
    for &e in &rim {
        if !mouths.contains(&e) || is_concave_edge(k, b, e)? {
            return Ok(None);
        }
    }
    Ok(Some(faces))
}

/// The hole of `faces` as an island whose probe lies a little off its `wall`, nearer than the hole is
/// wide at `mouth`: `None` where that is not in its void.
fn in_void(
    k: &Kernel,
    b: &mut Brep,
    (faces, wall): (BTreeSet<FaceId>, FaceId),
    mouth: &[EdgeId],
) -> Result<Option<BandIsland>> {
    let Some((points, middle)) = rim_points(k, b, mouth)? else {
        return Ok(None);
    };
    let near = points
        .iter()
        .map(|&p| (p - middle).length())
        .fold(f64::INFINITY, f64::min);
    let Some(fu) = crate::topology::face::p2::outer_faceuse(b, wall)? else {
        return Ok(None);
    };
    let p = match face_internal_point(k, b, wall) {
        Ok(p) => p,
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    let normal = match face_normal_at_point(k, b, wall, p, b.tolerance(), fu) {
        Ok(Some(normal)) => normal,
        Err(e) if e.is_cancelled() => return Err(e),
        Ok(None) | Err(_) => return Ok(None),
    };
    let zone = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
    let off = normal.value * probe_step(near, zone);
    if in_material(k, b, &[p + off])?.first() != Some(&Some(false)) {
        return Ok(None);
    }
    Ok(Some(BandIsland {
        faces,
        at: middle,
        probe: p + off,
        around: Vec::new(),
        bores: Vec::new(),
        brim: Vec::new(),
        fills: false,
        far: wall,
        off,
    }))
}

/// How far from the edge, in band widths, every point of an island's rim lies: the islands
/// this module takes are the small holes and bosses beside a round, not the rest of the part
/// past a rim the round runs out over.
const NEAR_BANDS: f64 = 4.0;

/// The edges in `band_edges` (each paired with its own band width) whose band reaches `rim`
/// (a point of `rim` nearer that edge than its width), when every point of `rim` lies beside some
/// band edge (nearer than [`NEAR_BANDS`] of its width); empty otherwise.
fn rim_in_band(
    k: &Kernel,
    b: &Brep,
    rim: &[EdgeId],
    band_edges: &[(EdgeId, f64)],
) -> Result<Vec<EdgeId>> {
    let mut reached = Vec::new();
    for &r in rim {
        let Some(curve) = b.edge(r)?.curve.as_ref() else {
            return Ok(Vec::new());
        };
        let span = edge::interval(b, r)?;
        for i in 0..=RIM_SAMPLES {
            #[allow(clippy::cast_precision_loss)]
            let t = span.evaluate(i as f64 / RIM_SAMPLES as f64);
            let p = curve.evaluate_point(k, t)?;
            let mut near = false;
            for &(be, bw) in band_edges {
                let dist = edge_closest_point(k, b, be, p)?.closest.distance;
                if dist < NEAR_BANDS * bw {
                    near = true;
                }
                if dist < bw && !reached.contains(&be) {
                    reached.push(be);
                }
            }
            if !near {
                return Ok(Vec::new());
            }
        }
    }
    Ok(reached)
}

/// Whether a face with boundary `loops` may hold an island's rim: more than one loop, or a
/// loop of more than four edges (a rim can join the loop of a seam it crosses).
pub fn holds_more(loops: &crate::query::api_queries::BoundaryLoops) -> bool {
    loops.edge_counts.len() > 1 || loops.edge_counts.iter().any(|&n| n > 4)
}

/// The most faces an island may have: the holes, pockets and bosses this module watches are
/// small, and a search that finds more is past one.
const MOST_ISLAND_FACES: usize = 64;

/// The island reached from `start` without crossing the faces `on`, and its rim: its faces, when its
/// whole boundary lies on them (each edge between it and another face is one of theirs), it
/// holds no face a picked edge bounds and it has at most [`MOST_ISLAND_FACES`]; `None`
/// otherwise.
pub(crate) fn island(
    b: &Brep,
    on: &BTreeSet<FaceId>,
    start: FaceId,
    supports: &BTreeSet<FaceId>,
) -> Result<Option<(BTreeSet<FaceId>, Vec<EdgeId>)>> {
    let mut faces = BTreeSet::new();
    let mut visit = vec![start];
    while let Some(f) = visit.pop() {
        if on.contains(&f) {
            continue;
        }
        if supports.contains(&f) || faces.len() >= MOST_ISLAND_FACES {
            return Ok(None);
        }
        if !faces.insert(f) {
            continue;
        }
        for e in crate::topology::face::p4::edges(b, f, None, false, None)? {
            visit.extend(
                edge::faces(b, e, None)?
                    .into_iter()
                    .filter(|g| !faces.contains(g)),
            );
        }
    }
    let mut rim = Vec::new();
    for &f in &faces {
        for e in crate::topology::face::p4::edges(b, f, None, false, None)? {
            let across = edge::faces(b, e, None)?;
            if across.iter().all(|g| faces.contains(g)) {
                continue;
            }
            // its boundary is on those faces alone
            if across.iter().any(|g| !on.contains(g) && !faces.contains(g)) {
                return Ok(None);
            }
            if !rim.contains(&e) {
                rim.push(e);
            }
        }
    }
    if rim.is_empty() {
        return Ok(None);
    }
    Ok(Some((faces, rim)))
}

/// An island inside a round's band: its faces, the middle of its rim, and a point a little
/// inside it (in a hole's void, in a boss's material) by its far face, where no round on the
/// face its rim is on reaches.
pub struct BandIsland {
    /// Its faces.
    pub faces: BTreeSet<FaceId>,
    /// The middle of its rim.
    pub at: Point3,
    /// A point a little inside it by its far face.
    pub probe: Point3,
    /// More of them, by the far face's own rim: a round can cover the middle of a short boss's
    /// top and not its far side (solidcraft#36825). With them, the points of that rim they were
    /// read from, which lie on the boundary: a round can lose a sliver thinner than the step in.
    pub around: Vec<Point3>,
    /// By the edges of each hole in a boss's top, a point a little inside it and one straight over
    /// that, above the top, and points a little inside it by its floor: a round over the boss leaves
    /// all of them clear.
    pub bores: Vec<Point3>,
    /// For a boss with such a hole, by the edges of its top, a little above it: a point beside the
    /// boss and one over it. A round that is over the first is over the second too.
    pub brim: Vec<[Point3; 2]>,
    /// Whether the band is a concave edge's, whose round adds material.
    pub fills: bool,
    /// Its far face, which the probe was stepped off.
    far: FaceId,
    /// The step from the far face to the probe.
    off: Vec3,
}

/// How far from its far face an island's probe lies: a twentieth of the far face's depth
/// below (a hole) or height above (a boss) the face its rim is on, along the far face's normal.
const PROBE_STEP: f64 = 0.05;

/// How far from its far face's rim, as a share of the way to that face's interior point, each
/// probe of [`BandIsland::around`] that is not on the rim lies.
const AROUND_STEP: f64 = 0.05;

/// The most points of the rim [`BandIsland::around`] is read from, each giving two probes.
const MOST_AROUND: usize = 16;

/// The points of [`BandIsland::around`]: read along the edges of the far face `far`, each as it
/// is, and moved [`AROUND_STEP`] of the way to the face's interior point `inner` and then `step`,
/// the main probe's own step. One nearer the face the island stands on than half the far face's depth
/// (`middle` and `up`, a point and the normal of that face) is left out: a cone's or a dome's far
/// face runs down to it. None for a far face with a hole in it, a tube's end: whether a round
/// should cover the near side of a tube is not settled, so it is read by its first probe alone.
fn around(
    k: &Kernel,
    b: &Brep,
    far: FaceId,
    (inner, step): (Point3, Vec3),
    (middle, up): (Point3, Vec3),
) -> Result<Vec<Point3>> {
    if face_get_boundary_loops(b, far)?.edge_counts.len() != 1 {
        return Ok(Vec::new());
    }
    let depth = |p: Point3| (p - middle).dot(up).abs();
    let edges = crate::topology::face::p4::edges(b, far, None, false, None)?;
    let each = (MOST_AROUND / edges.len().max(1)).clamp(1, RIM_SAMPLES);
    let mut points = Vec::new();
    for e in edges.into_iter().take(MOST_AROUND) {
        let Some(curve) = b.edge(e)?.curve.as_ref() else {
            continue;
        };
        let span = edge::interval(b, e)?;
        for i in 0..each {
            #[allow(clippy::cast_precision_loss)]
            let p = curve.evaluate_point(k, span.evaluate(i as f64 / each as f64))?;
            if depth(p) >= 0.5 * depth(inner) {
                points.push(p);
                points.push(p + (inner - p) * AROUND_STEP + step);
            }
        }
    }
    Ok(points)
}

/// Points read along each edge of a boss's top for [`BandIsland::brim`] and [`BandIsland::bores`].
const BRIM_SAMPLES: u32 = 8;

/// The least sine of the angle between the normals of a boss's top and of a wall beside it at which
/// [`bored`] reads that wall: one flatter does not tell which way is out.
const LEVEL: f64 = 0.1;

/// [`BandIsland::bores`] and [`BandIsland::brim`] of a boss `height` high whose highest face is
/// `top`, one of its `faces`, `up` the normal of the face it stands on: none where its top does not
/// look that way, or has no hole in it.
///
/// # Errors
/// A failed read, and a cancellation.
#[allow(clippy::type_complexity)]
fn bored(
    k: &Kernel,
    b: &mut Brep,
    (faces, top): (&BTreeSet<FaceId>, FaceId),
    (height, up): (f64, Vec3),
    zone: f64,
) -> Result<(Vec<Point3>, Vec<[Point3; 2]>)> {
    let (mut bores, mut brim) = (Vec::new(), Vec::new());
    let step = up * probe_step(height, zone);
    for l in crate::topology::face::p2::loops(b, top, false, None)? {
        let outer = loopuse::is_outer_loop(b, l)?;
        let edges: Vec<EdgeId> = loopuse::loop_edges(b, l)?.into_iter().flatten().collect();
        let mut at = Vec::new();
        let mut walls = BTreeSet::new();
        for &e in &edges {
            // (a smaller boss on the top, or a rib)
            if is_concave_edge(k, b, e)? {
                continue;
            }
            let Some(wall) = edge::faces(b, e, None)?.into_iter().find(|f| *f != top) else {
                continue;
            };
            walls.insert(wall);
            at.extend(beside_wall(k, b, wall, e, up)?);
        }
        #[allow(clippy::cast_precision_loss)]
        let share = 1.0 / at.len().max(1) as f64;
        let middle = at.iter().fold(Vec3::ZERO, |sum, &(p, _)| sum + p * share);
        let aside = |p: Point3, out: Vec3| {
            let off = p - middle;
            out * ((off - up * off.dot(up)).length() * AROUND_STEP).max(2.0 * zone)
        };
        for (p, out) in at {
            let aside = aside(p, out);
            if outer {
                brim.push([p + aside + step, p - aside + step]);
            } else {
                bores.extend([p + aside - step, p + aside + step]);
            }
        }
        if outer {
            continue;
        }
        // where only a little of the mouth is under the round, the round can run on down into the
        // hole at its own height, lower than the points by the mouth: it is seen by the floor. A
        // hole that also comes out through the boss's side has the outside in reach, which the
        // round may fill: it is left to the points by its mouth
        let mut floor = Vec::new();
        let mut shut = true;
        let mut wait: Vec<FaceId> = walls.iter().copied().collect();
        while let Some(wall) = wait.pop() {
            for e in crate::topology::face::p4::edges(b, wall, None, false, None)? {
                let beside = edge::faces(b, e, None)?;
                if beside.contains(&top) {
                    continue;
                }
                shut &= beside.iter().all(|f| faces.contains(f));
                for (p, out) in beside_wall(k, b, wall, e, up)? {
                    floor.push(p + aside(p, out) + step);
                }
                wait.extend(
                    beside
                        .into_iter()
                        .filter(|&f| walls.insert(f) && faces.contains(&f)),
                );
            }
        }
        if shut {
            bores.append(&mut floor);
        }
    }
    if bores.is_empty() {
        brim.clear();
    }
    Ok((bores, brim))
}

/// Points read along edge `e` of the face `wall`, each with the way out from that wall there, level
/// with a face whose normal is `up`. None where the wall is too flat to tell it ([`LEVEL`]).
fn beside_wall(
    k: &Kernel,
    b: &mut Brep,
    wall: FaceId,
    e: EdgeId,
    up: Vec3,
) -> Result<Vec<(Point3, Vec3)>> {
    let mut at = Vec::new();
    let Some(fu) = crate::topology::face::p2::outer_faceuse(b, wall)? else {
        return Ok(at);
    };
    let span = edge::interval(b, e)?;
    for i in 0..BRIM_SAMPLES {
        let t = span.evaluate((f64::from(i) + 0.5) / f64::from(BRIM_SAMPLES));
        let Some(curve) = b.edge(e)?.curve.as_ref() else {
            break;
        };
        let p = curve.evaluate_point(k, t)?;
        let Some(normal) = face_normal_at_point(k, b, wall, p, b.tolerance(), fu)? else {
            continue;
        };
        let n = normal.value;
        let level = (n - up * n.dot(up)).length_and_unit();
        if let Some((_, out)) = level.filter(|&(sine, _)| sine > LEVEL) {
            at.push((p, out));
        }
    }
    Ok(at)
}

/// The length of the step for an island `depth` deep or high: [`PROBE_STEP`] of it, but where
/// that is within twice `zone`, in which a point reads as on the far face, twice `zone` and at
/// most half the way to the rim's face.
fn probe_step(depth: f64, zone: f64) -> f64 {
    (depth * PROBE_STEP).max((2.0 * zone).min(0.5 * depth))
}

/// Points along each edge of `rim`, and their middle. `None` where an edge has no curve, and for no
/// edges.
fn rim_points(k: &Kernel, b: &Brep, rim: &[EdgeId]) -> Result<Option<(Vec<Point3>, Point3)>> {
    let mut points = Vec::new();
    for &r in rim {
        let Some(curve) = b.edge(r)?.curve.as_ref() else {
            return Ok(None);
        };
        let span = edge::interval(b, r)?;
        for i in 0..RIM_SAMPLES {
            #[allow(clippy::cast_precision_loss)]
            let t = span.evaluate(i as f64 / RIM_SAMPLES as f64);
            points.push(curve.evaluate_point(k, t)?);
        }
    }
    if points.is_empty() {
        return Ok(None);
    }
    let sum = points.iter().fold(Vec3::ZERO, |sum, &p| sum + p);
    #[allow(clippy::cast_precision_loss)]
    let middle = sum * (1.0 / points.len() as f64);
    Ok(Some((points, middle)))
}

/// The middle of `rim` and the island's probes. The far face is the island's face whose
/// interior point ([`face_internal_point`], a point of the face) lies deepest below, or
/// highest above, the face the rim is on, along that face's normal at the rim: a hole's
/// floor, a boss's top, not a groove's outer wall (which is farther from the rim's middle, on
/// the axis of a pillar a groove rings, but no deeper). From that point the probe steps along
/// the far face's own normal to the side the rim is on, a [`PROBE_STEP`] of the depth: into a
/// hole's void, into a boss's material, never toward the rim's middle. `None` when the island
/// has no face to read it from, or the faces have no normal there.
fn probe(
    k: &Kernel,
    b: &mut Brep,
    faces: BTreeSet<FaceId>,
    rim: &[EdgeId],
) -> Result<Option<BandIsland>> {
    let Some((_, middle)) = rim_points(k, b, rim)? else {
        return Ok(None);
    };
    // the face the rim is on (the one beside the rim's first edge that is not the island's),
    // and its normal there: the depth is measured along it
    let Some(&first) = rim.first() else {
        return Ok(None);
    };
    let Some(support) = edge::faces(b, first, None)?
        .into_iter()
        .find(|f| !faces.contains(f))
    else {
        return Ok(None);
    };
    let Some(sfu) = crate::topology::face::p2::outer_faceuse(b, support)? else {
        return Ok(None);
    };
    let Ok(frame) = face_normal_at_edge(k, b, first, support, sfu) else {
        return Ok(None);
    };
    let up = frame.normal.value;
    let mut far: Option<(f64, Point3, FaceId)> = None;
    let mut top: Option<(f64, FaceId)> = None;
    for &f in &faces {
        let Ok(p) = face_internal_point(k, b, f) else {
            continue;
        };
        let height = (p - middle).dot(up);
        if height > 0.0 && top.is_none_or(|(best, _)| height > best) {
            top = Some((height, f));
        }
        let d = height.abs();
        if far.is_none_or(|(best, _, _)| d > best) {
            far = Some((d, p, f));
        }
    }
    let Some((_, p, f)) = far else {
        return Ok(None);
    };
    let Some(fu) = crate::topology::face::p2::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let Ok(Some(normal)) = face_normal_at_point(k, b, f, p, b.tolerance(), fu) else {
        return Ok(None);
    };
    // the rim's height over the far face, along the far face's normal: the step is toward
    // the rim, a share of the depth along the support's normal
    let toward = (middle - p).dot(normal.value);
    let depth = (middle - p).dot(up).abs();
    if !toward.is_finite() || toward == 0.0 || !depth.is_finite() || depth == 0.0 {
        return Ok(None);
    }
    let zone = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
    let off = normal.value * (toward.signum() * probe_step(depth, zone));
    let top = top.filter(|&(height, _)| height > 2.0 * zone);
    let (bores, brim) = match top.map(|(height, f)| bored(k, b, (&faces, f), (height, up), zone)) {
        Some(Ok(found)) => found,
        Some(Err(e)) if e.is_cancelled() => return Err(e),
        Some(Err(_)) | None => (Vec::new(), Vec::new()),
    };
    // (where they cannot be read the island is still watched by its first probe)
    let around = match around(k, b, f, (p, off), (middle, up)) {
        Ok(around) => around,
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => Vec::new(),
    };
    Ok(Some(BandIsland {
        faces,
        at: middle,
        probe: p + off,
        around,
        bores,
        brim,
        fills: false,
        far: f,
        off,
    }))
}

/// An island a round is to keep ([`watch_islands`]).
pub struct WatchedIsland {
    /// A boss (its probe in material), else a hole or pocket (its probe in its void).
    pub boss: bool,
    /// The middle of its rim.
    pub at: Point3,
    /// Points in it, each in material (a boss) or void (a hole) before the round: by its far face,
    /// or for a hole in a boss's top those of [`BandIsland::bores`].
    probes: Vec<Point3>,
    /// For a hole in a boss's top, the pairs of [`BandIsland::brim`], all in void before the round.
    brim: Vec<[Point3; 2]>,
}

impl WatchedIsland {
    /// What it is, for a message.
    #[must_use]
    pub const fn what(&self) -> &'static str {
        if self.boss {
            "boss"
        } else {
            "hole"
        }
    }
}

/// How far in from its far face's edges, toward the island's probe, the probes along them lie:
/// a share of the way.
const EDGE_PROBE_IN: f64 = 0.05;

/// The islands of [`islands_in_band`] a caller that rounds `b` in place watches with
/// [`lost_island`]: each with its probe and, so that a boss the round covers in part is seen
/// too, points by its far face's edges. A round takes nothing of a boss and fills nothing of a
/// hole below its rim, so every one of them stays as it is. An island whose probe reads neither
/// in material nor in void is left out.
///
/// The holes in the top of a boss that stands in a round's fill are watched beside the boss, as a
/// hole of their own (solidcraft#40857): a round that covers a low boss leaves its material as it
/// is, and can still fill them.
///
/// # Errors
/// Those of [`islands_in_band`] and of the classifications.
pub fn watch_islands(
    k: &mut Kernel,
    b: &mut Brep,
    picked: &[(EdgeId, f64)],
) -> Result<Vec<WatchedIsland>> {
    let mut sites = Vec::new();
    for island in islands_in_band(k, b, picked)? {
        let mut points = vec![island.probe];
        for e in crate::topology::face::p4::edges(b, island.far, None, false, None)? {
            let Some(curve) = b.edge(e)?.curve.as_ref() else {
                continue;
            };
            let span = edge::interval(b, e)?;
            for i in 0..RIM_SAMPLES {
                #[allow(clippy::cast_precision_loss)]
                let t = span.evaluate(i as f64 / RIM_SAMPLES as f64);
                let p = curve.evaluate_point(k, t)? + island.off;
                points.push(p + (island.probe - p) * EDGE_PROBE_IN);
            }
        }
        let (bores, brim) = if island.fills {
            (island.bores, island.brim)
        } else {
            (Vec::new(), Vec::new())
        };
        sites.push((island.at, points, bores, brim));
    }
    if sites.is_empty() {
        return Ok(Vec::new());
    }
    let all: Vec<Point3> = sites
        .iter()
        .flat_map(|(_, points, bores, brim)| {
            points.iter().chain(bores).chain(brim.iter().flatten())
        })
        .copied()
        .collect();
    let mut read = in_material(k, b, &all)?.into_iter();
    let mut watched = Vec::new();
    for (at, points, bores, brim) in sites {
        let sides: Vec<Option<bool>> = read.by_ref().take(points.len()).collect();
        let probes: Vec<Point3> = bores
            .into_iter()
            .zip(read.by_ref())
            .filter(|&(_, side)| side == Some(false))
            .map(|(p, _)| p)
            .collect();
        let mut open = Vec::new();
        for pair in brim {
            if [read.next(), read.next()] == [Some(Some(false)); 2] {
                open.push(pair);
            }
        }
        if !probes.is_empty() {
            watched.push(WatchedIsland {
                boss: false,
                at,
                probes,
                brim: open,
            });
        }
        let Some(&Some(boss)) = sides.first() else {
            continue;
        };
        let probes = points
            .into_iter()
            .zip(sides)
            .filter(|(_, side)| *side == Some(boss))
            .map(|(p, _)| p)
            .collect();
        watched.push(WatchedIsland {
            boss,
            at,
            probes,
            brim: Vec::new(),
        });
    }
    Ok(watched)
}

/// The first of `watched` that `b`, rounded since [`watch_islands`], has lost: a probe of it
/// reads on the other side, or it is a hole in a boss's top and the round is left open over the
/// whole boss ([`left_open`]). A probe on the boundary, or that cannot be read, loses nothing.
///
/// # Errors
/// A cancellation of the classifications.
pub fn lost_island<'w>(
    k: &Kernel,
    b: &Brep,
    watched: &'w [WatchedIsland],
) -> Result<Option<&'w WatchedIsland>> {
    for island in watched {
        let now = in_material(k, b, &island.probes)?;
        if now.into_iter().flatten().any(|m| m != island.boss) || open_over(k, b, &island.brim)? {
            return Ok(Some(island));
        }
    }
    Ok(None)
}

/// [`left_open`] of a boss's `brim`, read on `b`.
fn open_over(k: &Kernel, b: &Brep, brim: &[[Point3; 2]]) -> Result<bool> {
    let points: Vec<Point3> = brim.iter().flatten().copied().collect();
    let mut read = in_material(k, b, &points)?.into_iter();
    let sides: Vec<[Option<bool>; 2]> = brim
        .iter()
        .map(|_| [read.next().flatten(), read.next().flatten()])
        .collect();
    Ok(left_open(&sides))
}

/// Whether a round covers most of the points beside a boss but, over most of those, not the boss's
/// own top: it is left open over the whole boss. One that covers a boss in part differs only where
/// it meets the top's edge. `brim` is, for each pair of [`BandIsland::brim`], whether the point
/// beside the boss and the one over it lie in the rounded body's material, `None` where that
/// cannot be told.
#[must_use]
pub fn left_open(brim: &[[Option<bool>; 2]]) -> bool {
    let covered = brim.iter().filter(|pair| pair[0] == Some(true)).count();
    let open = brim
        .iter()
        .filter(|&&pair| pair == [Some(true), Some(false)])
        .count();
    covered * 2 > brim.len() && open * 2 > covered
}

/// Whether each of `points` lies in `b`'s material, `None` on its boundary or where that cannot
/// be read.
pub(crate) fn in_material(k: &Kernel, b: &Brep, points: &[Point3]) -> Result<Vec<Option<bool>>> {
    let tol = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
    let mut classifier = BrepClassifier::of_brep(b);
    points
        .iter()
        .map(|&p| match classifier.point_3d_classify(k, p, tol, true) {
            Ok(c) => Ok(match (c.point_class(), c.object()) {
                (PointClassType::Region, Some(EntityRef::Region(r))) => {
                    region_material(classifier.brep(), r).ok()
                }
                _ => None,
            }),
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(_) => Ok(None),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::surface::procedural_blend::chamfer::ChamferSize;

    use super::{band_width, chamfer_width, left_open, probe_step, radius_of_chord};

    /// Most points beside the boss covered, and most of those with none over the boss.
    #[test]
    fn a_round_is_left_open_over_a_boss_only_where_most_of_its_brim_says_so() {
        let (open, shut) = ([Some(true), Some(false)], [Some(true); 2]);
        let (clear, unread) = ([Some(false); 2], [None, Some(false)]);
        assert!(left_open(&[open, open, shut, unread]));
        assert!(!left_open(&[open, open, clear, unread]), "half covered");
        assert!(!left_open(&[open, shut]), "half open");
        assert!(!left_open(&[]));
    }

    /// A twentieth of the depth, clear of the far face's zone where that is too little, and
    /// never past the middle.
    #[test]
    fn a_shallow_islands_probe_stands_clear_of_its_far_face() {
        let zone = 0.01;
        for (depth, step) in [(4.0, 0.2), (0.2, 0.02), (0.1, 0.02), (0.03, 0.015)] {
            assert!((probe_step(depth, zone) - step).abs() < 1e-12, "{depth}");
        }
    }

    #[test]
    fn a_square_edges_band_is_its_radius_wide() {
        let w = band_width(3.0, std::f64::consts::FRAC_PI_2);
        assert!((w - 3.0).abs() < 1e-12, "{w}");
    }

    /// A chord across rails `d` from an edge, whose faces meet at `pi - wedge` inside the part, is
    /// `2 d cos(wedge / 2)` wide (the triangle's base): its round's band is `d` wide.
    #[test]
    fn a_chords_round_has_its_rails_at_the_chords_ends() {
        for degrees in [30.0_f64, 60.0, 90.0, 120.0, 150.0] {
            let wedge = degrees.to_radians();
            let d = 3.0;
            let chord = 2.0 * d * crate::math::det::cos(wedge / 2.0);
            let w = band_width(radius_of_chord(chord, wedge), wedge);
            assert!((w - d).abs() < 1e-12, "{degrees}: {w}");
        }
    }

    /// Distance-angle chamfer band width is the larger of the two face setbacks: equal at half
    /// the normal angle (`angle = wedge / 2`, an isosceles triangle), and `d tan(angle)` at 90°.
    #[test]
    fn a_distance_angle_chamfer_band_width_matches_the_larger_setback() {
        for degrees in [30.0_f64, 60.0, 90.0, 120.0, 150.0] {
            let wedge = degrees.to_radians();
            let half = chamfer_width(
                ChamferSize::DistanceAngle {
                    distance: 8.0,
                    angle: 0.5 * wedge,
                },
                wedge,
            );
            assert!((half - 8.0).abs() < 1e-12, "{degrees}: {half}");
        }
        let right = chamfer_width(
            ChamferSize::DistanceAngle {
                distance: 8.0,
                angle: crate::math::det::atan2(10.0, 8.0),
            },
            std::f64::consts::FRAC_PI_2,
        );
        assert!((right - 10.0).abs() < 1e-12, "{right}");
    }
}
