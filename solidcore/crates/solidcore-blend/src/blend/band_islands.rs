//! Not upstream: the holes and bosses standing inside a round's band (one size along its edge), for the
//! round's caller to watch (solidcraft#33635-#33637, #33618): an island is a connected set of
//! faces whose whole boundary lies on a face the round rolls on (a hole's or pocket's walls
//! and floor, a boss's sides and top) with its rim reaching into the band, the strip of the
//! face between the edge and the round's rail ([`islands_in_band`]).

use std::collections::BTreeSet;

use crate::blend::carried_face::SMOOTH;
use crate::blend::chamfer_side::{outward, wedge_at_middle};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::curve::curve::CurveKind;
use crate::error::{EntityRef, Result};
use crate::geom::tol::{brep_zone_tol_3d, SmallTopoType};
use crate::intersect::point_class::PointClassType;
use crate::kernel::Kernel;
use crate::mass::integrator::properties::region_material;
use crate::math::{Point3, Vec3};
use crate::query::api_queries::{
    edge_closest_point, face_get_boundary_loops, face_internal_point, face_normal_at_edge,
    face_normal_at_point,
};
use crate::query::brep::BrepClassifier;
use crate::surface::procedural_blend::chamfer::{ChamferDefinition, ChamferSize};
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
    r * crate::math::det::tan(wedge / 2.0)
}

/// The radius of the circular round of edge `e` of `b` whose chord is `chord` wide, at the edge's
/// middle: its rails lie `r tan(wedge / 2)` from the edge, `2 r sin(wedge / 2)` apart. Not finite
/// where the faces are tangent along the edge.
pub fn chord_radius(k: &Kernel, b: &mut Brep, e: EdgeId, chord: f64) -> Result<f64> {
    Ok(radius_of_chord(chord, wedge_at_middle(k, b, e)?))
}

/// [`chord_radius`] between faces whose outward normals are `wedge` apart.
fn radius_of_chord(chord: f64, wedge: f64) -> f64 {
    chord / (2.0 * crate::math::det::sin(wedge / 2.0))
}

/// The size of a blend along an edge, for the width of its band on each of the edge's faces.
#[derive(Clone, Copy, Debug)]
pub enum BandSize {
    /// A round of this radius: as wide on both faces.
    Radius(f64),
    /// A chamfer, or a round between two setbacks, of these sizes, the first along this face.
    Setbacks(ChamferSize, FaceId),
}

impl From<f64> for BandSize {
    fn from(radius: f64) -> Self {
        Self::Radius(radius)
    }
}

impl BandSize {
    /// The band's width on `face` of an edge whose faces' outward normals are `wedge` apart.
    /// Not finite where the sizes make no blend there.
    fn width(self, face: FaceId, wedge: f64) -> f64 {
        match self {
            Self::Radius(r) => band_width(r, wedge),
            // the setbacks are measured in the angle between the faces themselves
            Self::Setbacks(size, first) => ChamferDefinition::new(size, crate::math::PI - wedge)
                .map_or(f64::NAN, |chamfer| {
                    let [on_first, on_other] = chamfer.setbacks();
                    if face == first {
                        on_first
                    } else {
                        on_other
                    }
                }),
        }
    }
}

/// The islands of `b` whose rim reaches into the band of the blend of each picked edge `e`, by
/// its size there (each found once).
///
/// An island is found from each face across an edge of a face the round rolls on, and its rim
/// is its whole boundary, wherever that lies in the face's loops: a hole drilled across the
/// seam of a cylinder's side has its rim in the loop with the seam, not a loop of its own.
pub fn islands_in_band<S: Copy + Into<BandSize>>(
    k: &Kernel,
    b: &mut Brep,
    picked: &[(EdgeId, S)],
) -> Result<Vec<BandIsland>> {
    let supports: BTreeSet<FaceId> = picked
        .iter()
        .map(|&(e, _)| edge::faces(b, e, None))
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect();
    let mut found: Vec<BandIsland> = Vec::new();
    for &(e, size) in picked {
        let size: BandSize = size.into();
        let wedge = wedge_at_middle(k, b, e)?;
        let faces = edge::faces(b, e, None)?;
        let widths: Vec<(FaceId, f64)> = faces
            .into_iter()
            .map(|face| (face, size.width(face, wedge) * BAND_MARGIN))
            .collect();
        if !widths.iter().all(|&(_, w)| w.is_finite() && w > 0.0) {
            continue;
        }
        let widest = widths.iter().fold(0.0_f64, |most, &(_, w)| most.max(w));
        // (where it cannot be read the island is still watched, the blend not tried again)
        let fills = fills(k, b, e)?;
        for (face, width) in widths {
            let mut tried: BTreeSet<FaceId> = BTreeSet::new();
            for g in crate::topology::face::p4::edges(b, face, None, false, None)? {
                for start in edge::faces(b, g, None)? {
                    if start == face
                        || supports.contains(&start)
                        || tried.contains(&start)
                        || found.iter().any(|i| i.faces.contains(&start))
                    {
                        continue;
                    }
                    let Some((faces, rim)) = island(b, &BTreeSet::from([face]), start, &supports)?
                    else {
                        tried.insert(start);
                        continue;
                    };
                    tried.extend(faces.iter().copied());
                    if !rim_in_band(k, b, &rim, e, (width, widest))? {
                        continue;
                    }
                    if let Some(island) = probe(k, b, faces, &rim)? {
                        // (where it cannot be read, no tube is taken to stand there)
                        let below = match below(k, b, &island, &rim, e, face) {
                            Ok(below) => below,
                            Err(e) if e.is_cancelled() => return Err(e),
                            Err(_) => Vec::new(),
                        };
                        let mouth = if below.is_empty() {
                            Vec::new()
                        } else {
                            match before_the_mouth(k, b, &rim, face) {
                                Ok(mouth) => mouth,
                                Err(e) if e.is_cancelled() => return Err(e),
                                Err(_) => Vec::new(),
                            }
                        };
                        found.push(BandIsland {
                            below,
                            mouth,
                            fills,
                            ..island
                        });
                    }
                }
            }
        }
    }
    Ok(found)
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
    let known =
        |out: &[BandIsland], f: &FaceId| found.iter().chain(out).any(|i| i.faces.contains(f));
    let mut supports: BTreeSet<FaceId> = BTreeSet::new();
    for &(e, _) in picked {
        supports.extend(edge::faces(b, e, None)?);
    }
    let mut out: Vec<BandIsland> = Vec::new();
    for &(e, r) in picked {
        let width = band_width(r, wedge_at_middle(k, b, e)?) * BAND_MARGIN;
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
                        if !rim_in_band(k, b, &rim, e, (width, width))? {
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

/// How far from the edge, in band widths, every point of an island's rim lies: the islands
/// this module takes are the small holes and bosses beside a round, not the rest of the part
/// past a rim the round runs out over.
const NEAR_BANDS: f64 = 4.0;

/// Whether the edges `rim` reach into the band of width `width` along `e` (a point of them
/// nearer `e` than `width`) and lie beside it (every point nearer than [`NEAR_BANDS`] times
/// `widest`, the wider of the blend's two bands).
fn rim_in_band(
    k: &Kernel,
    b: &Brep,
    rim: &[EdgeId],
    e: EdgeId,
    (width, widest): (f64, f64),
) -> Result<bool> {
    let mut reaches = false;
    for &r in rim {
        let Some(curve) = b.edge(r)?.curve.as_ref() else {
            return Ok(false);
        };
        let span = edge::interval(b, r)?;
        for i in 0..=RIM_SAMPLES {
            #[allow(clippy::cast_precision_loss)]
            let t = span.evaluate(i as f64 / RIM_SAMPLES as f64);
            let p = curve.evaluate_point(k, t)?;
            let d = edge_closest_point(k, b, e, p)?.closest.distance;
            if d >= NEAR_BANDS * widest {
                return Ok(false);
            }
            reaches |= d < width;
        }
    }
    Ok(reaches)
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
    /// None where the far face has a hole in it, a tube's end: whether a round should cover the near
    /// side of a tube is not settled, so a round reads it by its first probe alone.
    pub around: Vec<Point3>,
    /// Those of [`BandIsland::around`] that are not on the rim, a tube's too: what a chamfer reads.
    pub within: Vec<Point3>,
    /// Points a little above the highest of its faces that stand out of the face its rim is on,
    /// at its middle and along its edges: over a boss's top, or the end of a tube with a bore.
    /// None for a plain hole.
    pub over: Vec<Point3>,
    /// For each face lower than that one that looks the same way, a point a little above it and
    /// the point over it at the height of [`BandIsland::over`]: in the void of a pocket in a
    /// boss's top, and over its mouth.
    pub pockets: Vec<(Point3, Point3)>,
    /// For a hole in a flat-bottomed cut, points round its walls, in their material, taken along
    /// the cut to the other face of the blend's edge: a little above that face, and those above
    /// it on the way back to the hole's mouth. All of the first in material mean that the cut
    /// comes out of a tube standing there, and this hole is where it nicked the face above.
    pub below: Vec<RunOn>,
    /// Where [`BandIsland::below`] holds points, more of them round the hole's rim, just clear of the
    /// face it is on: a blend that covers none of them leaves the hole's mouth as it is.
    pub mouth: Vec<Point3>,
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

/// One line of a hole's wall run on out of its mouth, along the cut, to the other face of the blend's
/// edge ([`BandIsland::below`]).
pub struct RunOn {
    /// In the wall's material, a little short of that face.
    pub foot: Point3,
    /// There too, near the mouth and half-way.
    pub up: [Point3; 2],
    /// The same three on the hole's side of the wall: open wherever the hole comes out of the blend
    /// along its own axis. `None` on a wall that faces away from the rim's middle: a boss's side.
    pub inside: Option<[Point3; 3]>,
    /// The same three on the wall's own line, the last just short of that face: a blend that holds
    /// them on every line holds the hole's whole run.
    pub rim: Option<[Point3; 3]>,
    /// Beside [`Self::inside`], just behind that face: material there means that the hole ends on the
    /// face, void that it runs on through it.
    pub past: Option<Point3>,
    /// The direction of the line, out of the hole.
    pub out: Vec3,
    /// Whether that face leans to the cut. The hole can then come out of the blend on one side of it
    /// or meet the face first, all round.
    pub leans: bool,
}

/// How far from its far face an island's probe lies: a twentieth of the far face's depth
/// below (a hole) or height above (a boss) the face its rim is on, along the far face's normal.
const PROBE_STEP: f64 = 0.05;

/// How far from its far face's rim, as a share of the way to that face's interior point, each
/// probe of [`BandIsland::around`] that is not on the rim lies.
const AROUND_STEP: f64 = 0.05;

/// The most points of the rim [`BandIsland::around`] is read from, each giving two probes.
const MOST_AROUND: usize = 16;

/// The points of [`BandIsland::around`], in pairs: read along the edges of the far face `far`, each
/// as it is, and moved [`AROUND_STEP`] of the way to the face's interior point `inner` and then
/// `step`, the main probe's own step. One nearer the face the island stands on than half the far
/// face's depth (`middle` and `up`, a point and the normal of that face) is left out: a cone's or a
/// dome's far face runs down to it.
fn around(
    k: &Kernel,
    b: &Brep,
    far: FaceId,
    (inner, step): (Point3, Vec3),
    (middle, up): (Point3, Vec3),
) -> Result<Vec<(Point3, Point3)>> {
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
                points.push((p, p + (inner - p) * AROUND_STEP + step));
            }
        }
    }
    Ok(points)
}

/// [`BandIsland::over`] and [`BandIsland::pockets`] of the island of `faces` whose highest face is
/// `top`, its height, a point of it and the face; `middle` and `up` a point and the normal of the
/// face the island stands on. What cannot be read is left out.
///
/// # Errors
/// A cancellation.
#[allow(clippy::type_complexity)]
fn above(
    k: &Kernel,
    b: &mut Brep,
    faces: &BTreeSet<FaceId>,
    (height, inner, top): (f64, Point3, FaceId),
    (middle, up): (Point3, Vec3),
    zone: f64,
) -> Result<(Vec<Point3>, Vec<(Point3, Point3)>)> {
    let step = up * probe_step(height, zone);
    let mut over = vec![inner + step];
    match around(k, b, top, (inner, step), (middle, up)) {
        Ok(points) => over.extend(points.into_iter().map(|(_, inside)| inside)),
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => {}
    }
    let mut pockets = Vec::new();
    for &f in faces {
        if f == top {
            continue;
        }
        let Ok(p) = face_internal_point(k, b, f) else {
            continue;
        };
        let below = height - (p - middle).dot(up);
        let Some(fu) = crate::topology::face::p2::outer_faceuse(b, f)? else {
            continue;
        };
        let Ok(Some(normal)) = face_normal_at_point(k, b, f, p, b.tolerance(), fu) else {
            continue;
        };
        if below > 2.0 * zone && normal.value.dot(up) > LOOKS_UP && walled_in(k, b, f, up, zone)? {
            pockets.push((p + up * probe_step(below, zone), p + up * below + step));
        }
    }
    Ok((over, pockets))
}

/// [`BandIsland::below`] of `island`, its `rim` on `face`, beside the blended edge `e`: none where
/// the edge's other face is no plane the island's cut runs to.
///
/// # Errors
/// A failed read, and a cancellation.
fn below(
    k: &Kernel,
    b: &mut Brep,
    island: &BandIsland,
    rim: &[EdgeId],
    e: EdgeId,
    face: FaceId,
) -> Result<Vec<RunOn>> {
    let zone = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
    let Some(other) = edge::faces(b, e, None)?.into_iter().find(|f| *f != face) else {
        return Ok(Vec::new());
    };
    let Some(normal) = super::carried_face::plane_normal(k, b, other, b.tolerance())? else {
        return Ok(Vec::new());
    };
    let Some(curve) = b.edge(e)?.curve.as_ref() else {
        return Ok(Vec::new());
    };
    let on_other = curve.evaluate_point(k, edge::interval(b, e)?.evaluate(0.5))?;
    let Some(out) = drilled_along(k, b, island, rim, (face, normal))? else {
        return Ok(Vec::new());
    };
    let fall = out.dot(normal);
    if fall.abs() < RUNS_TO {
        return Ok(Vec::new());
    }
    let mut points = Vec::new();
    for &r in rim {
        let Some(wall) = edge::faces(b, r, None)?
            .into_iter()
            .find(|f| island.faces.contains(f))
        else {
            continue;
        };
        let Some(fu) = crate::topology::face::p2::outer_faceuse(b, wall)? else {
            continue;
        };
        let span = edge::interval(b, r)?;
        let straight = b
            .edge(r)?
            .curve
            .as_ref()
            .is_some_and(|c| matches!(c.kind(), CurveKind::Line(_)));
        let samples = if straight {
            BELOW_SAMPLES
        } else {
            BELOW_BENT_SAMPLES
        };
        for i in 0..=samples {
            let Some(curve) = b.edge(r)?.curve.as_ref() else {
                break;
            };
            #[allow(clippy::cast_precision_loss)]
            let p = curve.evaluate_point(k, span.evaluate(i as f64 / samples as f64))?;
            let Some(void) = face_normal_at_point(k, b, wall, p, b.tolerance(), fu)? else {
                continue;
            };
            // (a wall of the cut, not its flat end)
            if void.value.dot(out).abs() > ALONG_WALL {
                continue;
            }
            let aside = ((p - island.at).length() * AROUND_STEP).max(2.0 * zone);
            let within = void.value * (2.0 * aside);
            let faces_in = (island.at - p).dot(void.value) > 0.0;
            let p = p - void.value * aside;
            let far = (on_other - p).dot(normal) / fall;
            if far <= 8.0 * zone {
                continue;
            }
            let at = |share: f64| p + out * (far * share);
            let short = (far * FOOT_STEP).max(4.0 * zone);
            let foot = p + out * (far - short);
            let up = [at(PROBE_STEP), at(0.5)];
            let leans = fall.abs() < SQUARE_TO;
            // (a face that leans is nearer the hole's mouth, or further from it, on the hole's side)
            let nearer = if leans {
                within.dot(normal) / fall
            } else {
                0.0
            };
            let run = far - nearer;
            let (rim, rim_run) = (p + within * 0.5, far - nearer * 0.5);
            if faces_in && run <= 8.0 * zone {
                continue;
            }
            let on = |along: f64| p + within + out * along;
            // (a share of the hole's own run: that can be far shorter than the wall's)
            let short = (run * FOOT_STEP).max(4.0 * zone);
            points.push(RunOn {
                foot,
                up,
                inside: faces_in.then(|| {
                    if leans {
                        [on(run * PROBE_STEP), on(run * 0.5), on(run - short)]
                    } else {
                        [up[0] + within, up[1] + within, foot + within]
                    }
                }),
                rim: faces_in.then(|| {
                    let near = (rim_run * FOOT_STEP).max(4.0 * zone);
                    [rim_run * PROBE_STEP, rim_run * 0.5, rim_run - near]
                        .map(|along| rim + out * along)
                }),
                past: faces_in.then(|| on(run + short)),
                out,
                leans,
            });
        }
    }
    Ok(points)
}

/// [`BandIsland::mouth`] of an island whose `rim` is on `face`.
///
/// # Errors
/// A failed read, and a cancellation.
fn before_the_mouth(k: &Kernel, b: &mut Brep, rim: &[EdgeId], face: FaceId) -> Result<Vec<Point3>> {
    let clear = 4.0 * brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
    let Some(fu) = crate::topology::face::p2::outer_faceuse(b, face)? else {
        return Ok(Vec::new());
    };
    let mut points = Vec::new();
    for &r in rim {
        let span = edge::interval(b, r)?;
        for i in 0..MOUTH_SAMPLES {
            let Some(curve) = b.edge(r)?.curve.as_ref() else {
                break;
            };
            #[allow(clippy::cast_precision_loss)]
            let p = curve.evaluate_point(k, span.evaluate(i as f64 / MOUTH_SAMPLES as f64))?;
            if let Some(out) = face_normal_at_point(k, b, face, p, b.tolerance(), fu)? {
                points.push(p + out.value * clear);
            }
        }
    }
    Ok(points)
}

/// The direction out of the flat-bottomed cut `island` is, along its walls: the normal of the flat
/// face of it that most of the walls at its `rim` run along, toward the rim and out of `face`, which
/// the rim is on. Of two such faces the one that faces more along `toward_other`, the normal of the other
/// face of the blend's edge. `None` where it has no flat face, or no wall runs so.
///
/// # Errors
/// A failed read, and a cancellation.
fn drilled_along(
    k: &Kernel,
    b: &mut Brep,
    island: &BandIsland,
    rim: &[EdgeId],
    (face, toward_other): (FaceId, Vec3),
) -> Result<Option<Vec3>> {
    let mut walls = Vec::new();
    let mut leaves = None;
    let on = crate::topology::face::p2::outer_faceuse(b, face)?;
    for &r in rim {
        let Some(wall) = edge::faces(b, r, None)?
            .into_iter()
            .find(|f| island.faces.contains(f))
        else {
            continue;
        };
        let Some(fu) = crate::topology::face::p2::outer_faceuse(b, wall)? else {
            continue;
        };
        let Some(curve) = b.edge(r)?.curve.as_ref() else {
            continue;
        };
        let p = curve.evaluate_point(k, edge::interval(b, r)?.evaluate(0.5))?;
        if let Some(normal) = face_normal_at_point(k, b, wall, p, b.tolerance(), fu)? {
            walls.push(normal.value);
        }
        if let (None, Some(on)) = (leaves, on) {
            leaves = face_normal_at_point(k, b, face, p, b.tolerance(), on)?.map(|n| n.value);
        }
    }
    let mut best: Option<(usize, f64, Vec3)> = None;
    for &f in &island.faces {
        let Some(normal) = super::carried_face::plane_normal(k, b, f, b.tolerance())? else {
            continue;
        };
        let along = walls
            .iter()
            .filter(|w| w.dot(normal).abs() <= ALONG_WALL)
            .count();
        // (a square nick is open on two sides, and as many walls run along either: the one toward the
        // other face is the run's)
        let fall = normal.dot(toward_other).abs();
        if along == 0
            || best.is_some_and(|(most, by, _)| along < most || (along == most && fall <= by))
        {
            continue;
        }
        let toward = (island.at - face_internal_point(k, b, f)?).dot(normal);
        if toward != 0.0 {
            let out = normal * toward.signum();
            // (a ledge the cut starts at, above the lower side of its mouth, faces its other end)
            let inward = leaves.is_some_and(|leaves| out.dot(leaves) < 0.0);
            best = Some((along, fall, if inward { -out } else { out }));
        }
    }
    Ok(best.map(|(_, _, out)| out))
}

/// How far from square a cut's wall may be to its flat end, as the cosine of the angle between
/// their normals.
const ALONG_WALL: f64 = 1e-6;

/// The least part of a cut's direction along the normal of a face for the cut to run to it: a wall
/// that leans by a degree closes the column of a hole at its foot within a chamfer.
const RUNS_TO: f64 = 1e-3;

/// The least part of a cut's direction along the normal of a face that is square to the cut.
const SQUARE_TO: f64 = 1.0 - 1e-9;

/// How many steps along each edge of a hole's rim [`below`] reads.
const BELOW_SAMPLES: usize = 4;

/// How many it reads along one that isn't straight: between two of them a round hole reaches past both
/// by less than a fiftieth of its radius.
const BELOW_BENT_SAMPLES: usize = 16;

/// How many points along each edge of a hole's rim [`before_the_mouth`] reads: on a round hole the
/// blend covers less than a two-hundredth of its radius before it reaches one.
const MOUTH_SAMPLES: usize = 32;

/// How far above the other face [`BandIsland::below`]'s first points lie, as a share of the way
/// from it to the hole.
const FOOT_STEP: f64 = 1e-3;

/// Whether walls rise from every edge of `f`, as from a pocket's floor: not from the side of a boss
/// sunk in a leaning wall, which may look the same way, and not from a shallow cone's at a boss's
/// foot: the face past its lower edge looks along `up` too and lies no higher than the edge (by
/// twice `zone`), so it is no wall. An edge that cannot be read counts as none.
///
/// # Errors
/// A failed read of the topology, and a cancellation.
fn walled_in(k: &Kernel, b: &mut Brep, f: FaceId, up: Vec3, zone: f64) -> Result<bool> {
    let mut walls = false;
    for e in crate::topology::face::p4::edges(b, f, None, false, None)? {
        let beside = edge::faces(b, e, None)?;
        // (a seam)
        if beside.iter().all(|&g| g == f) {
            continue;
        }
        match is_concave_edge(k, b, e) {
            Ok(true) => walls = true,
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(false) | Err(_) => return Ok(false),
        }
        for g in beside.into_iter().filter(|&g| g != f) {
            if lies_flat(k, b, g, e, up, zone)? {
                return Ok(false);
            }
        }
    }
    Ok(walls)
}

/// Whether face `g` beside edge `e` looks along `up` ([`LOOKS_UP`]) and lies no higher than the
/// edge by twice `zone`: the flat a boss stands on, not a wall, nor the other half of a pocket's
/// floor that rises on both sides of the edge. `false` where it cannot be read.
fn lies_flat(k: &Kernel, b: &mut Brep, g: FaceId, e: EdgeId, up: Vec3, zone: f64) -> Result<bool> {
    let Some(curve) = b.edge(e)?.curve.as_ref() else {
        return Ok(false);
    };
    let at = curve.evaluate_point(k, edge::interval(b, e)?.evaluate(0.5))?;
    let Ok(p) = face_internal_point(k, b, g) else {
        return Ok(false);
    };
    let Some(fu) = crate::topology::face::p2::outer_faceuse(b, g)? else {
        return Ok(false);
    };
    let Ok(Some(normal)) = face_normal_at_point(k, b, g, p, b.tolerance(), fu) else {
        return Ok(false);
    };
    Ok(normal.value.dot(up) > LOOKS_UP && (p - at).dot(up) <= 2.0 * zone)
}

/// How nearly along the normal of the face an island stands on a face of it looks to be a
/// pocket's floor: the cosine of the angle between the two.
const LOOKS_UP: f64 = 0.9;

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
    let mut sum = Vec3::new(0.0, 0.0, 0.0);
    let mut n = 0.0;
    for &r in rim {
        let Some(curve) = b.edge(r)?.curve.as_ref() else {
            return Ok(None);
        };
        let span = edge::interval(b, r)?;
        for i in 0..RIM_SAMPLES {
            #[allow(clippy::cast_precision_loss)]
            let t = span.evaluate(i as f64 / RIM_SAMPLES as f64);
            sum += curve.evaluate_point(k, t)?;
            n += 1.0;
        }
    }
    if n == 0.0 {
        return Ok(None);
    }
    let middle = sum * (1.0 / n);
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
    let mut top: Option<(f64, Point3, FaceId)> = None;
    for &f in &faces {
        let Ok(p) = face_internal_point(k, b, f) else {
            continue;
        };
        let height = (p - middle).dot(up);
        if height > 0.0 && top.is_none_or(|(best, _, _)| height > best) {
            top = Some((height, p, f));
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
    let top = top.filter(|&(height, _, _)| height > 2.0 * zone);
    let (over, pockets) = match top {
        Some(top) => above(k, b, &faces, top, (middle, up), zone)?,
        None => (Vec::new(), Vec::new()),
    };
    let (bores, brim) = match top.map(|(height, _, f)| bored(k, b, (&faces, f), (height, up), zone))
    {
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
    let within = around.iter().map(|&(_, inside)| inside).collect();
    let tube = face_get_boundary_loops(b, f).map_or(true, |loops| loops.edge_counts.len() != 1);
    let around = if tube {
        Vec::new()
    } else {
        around
            .into_iter()
            .flat_map(|(on, inside)| [on, inside])
            .collect()
    };
    Ok(Some(BandIsland {
        faces,
        at: middle,
        probe: p + off,
        around,
        within,
        over,
        pockets,
        below: Vec::new(),
        mouth: Vec::new(),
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
    use super::{band_width, left_open, probe_step, radius_of_chord};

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
}
