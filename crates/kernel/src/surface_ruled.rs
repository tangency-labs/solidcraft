//! Ruled surfaces (Surface › Ruled): a strip hanging off a chain of a body's edges, a given
//! width out from them, as a new surface body. Each edge carries one strip, ruled by straight
//! lines from the edge in a direction set by the face beside it: along its normal, continuing
//! it, at an angle from a reference direction (a draft), or along a fixed vector.
//!
//! scx builds the strips, their corners and the stitched sheet ([`scx_surfacing::ruled`]); this
//! module reads the picks and settings and names each face by the edges it stands on.

use scx_brep::{EdgeId, Entity, FaceId, Origin};
use scx_num::vector3d::{Point3, Vec3 as XVec};
use scx_surfacing::ruled::{Corners, Piece, RuledStrip, Rulings, StripError, StripRefusal};
use solidcraft_kernel_api::HeldHistory;
use solidcraft_kernel_api::history::{Change, FaceOrigin, FaceProv};
use solidcraft_values::Vec3;

use crate::body::Body;
use crate::scx::ScxBody;
use crate::scx::gaps::{Gap, unported};
use crate::{KernelError, Result};

/// The direction a ruled strip leaves its edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RuledMode {
    /// Along the normal of the face beside the edge.
    Normal,
    /// Continuing the face beside the edge, square to the edge.
    Tangent,
    /// `angle` (radians) from `reference` (default: the face's normal), turned away from the
    /// face about the edge: 0 is the reference, 90° square to it.
    Angle { angle: f64, reference: Option<Vec3> },
    /// Along a fixed vector.
    Direction(Vec3),
}

/// How strips meet at a sharp corner of the chain.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RuledCorners {
    /// Extended (or cut back) until they meet.
    #[default]
    Mitre,
    /// Joined by a sector turning one ruling into the other (inside corners are cut back).
    Round,
}

/// A ruled surface's settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ruled {
    /// How far the strip reaches along its rulings (mm, positive).
    pub distance: f64,
    pub mode: RuledMode,
    /// The strip on the other side: every ruling reversed.
    pub flip: bool,
    pub corners: RuledCorners,
    /// A point on the face the directions are taken from, for the edges it borders; elsewhere
    /// the face beside the most picked edges (the first in face order on a tie).
    pub face: Option<Vec3>,
}

/// A ruled surface hanging off the chain of `body`'s edges picked by the points `at` (open or
/// closed), as one surface body. The history is over `[body]`: each strip is made in place of
/// the edge it stands on, a corner face in place of the two edges meeting there. A strip whose
/// rulings turn freely along its edge gets scx's fitted far curve.
pub fn ruled_surface(body: &Body, at: &[Vec3], r: &Ruled) -> Result<Body> {
    ruled_surface_with(body, at, r, &[])
}

/// The interior control points of each strip's far curve, in chain order: `None` for a strip that
/// is exact (its far edge is its edge's image), else the fitted curve's: the handles a caller
/// may move and give back to [`ruled_surface_with`].
pub fn ruled_far_handles(body: &Body, at: &[Vec3], r: &Ruled) -> Result<Vec<Option<Vec<Vec3>>>> {
    let (edges, strip) = setup(body, at, r, &[])?;
    let brep = body.scx()?;
    let handles = crate::scx::with_cx(|cx| scx_surfacing::ruled::far_handles(brep, &edges, &strip, cx)).map_err(refusal)?;
    Ok(handles.into_iter().map(|h| h.map(|pts| pts.into_iter().map(|p| Vec3::new(p.x, p.y, p.z)).collect())).collect())
}

/// [`ruled_surface`] with the interior control points of free strips' far curves given (in chain
/// order, as [`ruled_far_handles`] lists them; `None` or missing: the fitted curve). A handle
/// list of the wrong length, or one for an exact strip, is refused.
pub fn ruled_surface_with(body: &Body, at: &[Vec3], r: &Ruled, handles: &[Option<Vec<Vec3>>]) -> Result<Body> {
    let (edges, strip) = setup(body, at, r, handles)?;
    let brep = body.scx()?;
    let made = crate::scx::with_cx(|cx| scx_surfacing::ruled::ruled_strip(brep, &edges, &strip, cx)).map_err(refusal)?;
    held(body, made)
}

/// [`ruled_surface`] whose free strips' far curves pass within `tol` of their rulings' ends
/// ([`scx_surfacing::ruled::ruled_strip_close`]): the law extension's strip (Surface › Extend).
pub(crate) fn ruled_surface_close(body: &Body, at: &[Vec3], r: &Ruled, tol: f64) -> Result<Body> {
    let (edges, strip) = setup(body, at, r, &[])?;
    let brep = body.scx()?;
    let made = crate::scx::with_cx(|cx| scx_surfacing::ruled::ruled_strip_close(brep, &edges, &strip, tol, cx)).map_err(refusal)?;
    held(body, made)
}

/// The edge of `body` each of `at` picks for a Ruled Surface, by its index, with whether the chain
/// scx makes the strips along runs forward along it. A strip's normal is that way crossed with its
/// rulings, so this is what the side it faces hangs on. The way is asked of scx, on the same list
/// [`setup`] gives it: a closed chain starts with the last edge listed, forward along it, so it can
/// run the other way round than [`crate::surfaces::picked_rim_chain`]'s.
pub fn ruled_chain_ways(body: &Body, at: &[Vec3]) -> Result<Vec<(usize, bool)>> {
    body.require_brep("ruled surface")?;
    let (chain, _, picked) = crate::surfaces::rim_chain_of_picks(body, at)?;
    let edges = chain.iter().map(|&(e, _)| body.edge_id(e)).collect::<Result<Vec<_>>>()?;
    let (ways, _) = scx_surfacing::ruled::chain(body.scx()?, &edges).map_err(refusal)?;
    picked
        .into_iter()
        .map(|e| {
            let id = body.edge_id(e)?;
            let way = ways.iter().find(|(of, _)| *of == id);
            way.map(|&(_, forward)| (e, forward)).ok_or_else(|| KernelError::Invalid("an edge reference".into()))
        })
        .collect()
}

/// The picked edges and scx's settings for `r`.
fn setup(body: &Body, at: &[Vec3], r: &Ruled, handles: &[Option<Vec<Vec3>>]) -> Result<(Vec<EdgeId>, RuledStrip)> {
    body.require_brep("ruled surface")?;
    let (chain, _) = crate::surfaces::picked_rim_chain(body, at)?;
    let edges = chain.iter().map(|&(e, _)| body.edge_id(e)).collect::<Result<Vec<_>>>()?;
    let xv = |v: Vec3| XVec::new(v.x, v.y, v.z);
    let rulings = match r.mode {
        RuledMode::Normal => Rulings::Normal,
        RuledMode::Tangent => Rulings::Tangent,
        RuledMode::Angle { angle, reference } => Rulings::Angle { angle, reference: reference.map(xv) },
        RuledMode::Direction(d) => Rulings::Direction(xv(d)),
    };
    if let RuledMode::Direction(d) = r.mode {
        // Only a fixed vector gives a curved edge rulings that all run one way and may lie in its plane.
        let tol = 1e-6 * (1.0 + body.size() + r.distance.abs());
        for &(e, _) in &chain {
            if turns_back(body, e, d, tol)? {
                return Err(KernelError::Invalid(
                    "the strip would fold back over itself, however narrow: its edge turns round beside the direction the strip runs in. Use another direction".into(),
                ));
            }
        }
    }
    let mut strip = RuledStrip::new(r.distance, rulings);
    strip.flip = r.flip;
    strip.corners = match r.corners {
        RuledCorners::Mitre => Corners::Mitre,
        RuledCorners::Round => Corners::Round,
    };
    strip.face = match r.face {
        Some(p) => Some(picked_face(body, p)?),
        None => None,
    };
    strip.handles = handles.iter().map(|h| h.as_ref().map(|pts| pts.iter().map(|p| Point3::new(p.x, p.y, p.z)).collect())).collect();
    Ok((edges, strip))
}

/// Whether the flat strip on edge `e` with all its rulings along `direction` lies on itself because
/// its edge turns back by more than `tol` (main's #41874, scx PF10915). The rulings sweep the strip's
/// plane sideways as the edge runs, one way until the edge runs along them; past that they come
/// back over the part already swept, whatever the strip's width. `false` too where the edge and
/// `direction` lie in no one plane within `tol` (such a strip bends with its edge, as a wall does),
/// and for a direction that is none, which scx refuses itself.
///
/// The edge is read in pieces over each of which its sideways speed is proved to keep one sign
/// (`scx_curve::Curve::enclose_derivs_over`), so that its ends say how far it runs, or to move it
/// no more than a small part of `tol`: that much of a turn goes unread.
fn turns_back(body: &Body, e: usize, direction: Vec3, tol: f64) -> Result<bool> {
    use scx_num::interval::Ivl;
    use solidcraft_geom::prelude::*;
    /// Most halvings of the edge's interval: past them a piece is as good as its two ends.
    const HALVINGS: u32 = 48;
    /// The part of the tolerance a piece may move sideways unread.
    const UNREAD: f64 = 1.0 / 64.0;
    if !(tol.is_finite() && direction.is_finite() && direction.len() > 0.0) {
        return Ok(false);
    }
    let along = direction / direction.len();
    let (curve, [t0, t1]) = crate::bridge::edge_curve(body, e)?;
    let unread = |why: &dyn std::fmt::Display| KernelError::Failed(format!("ruled surface: a strip's edge can't be read: {why}"));
    let over = scx_num::extent1d::Extent1d::new(t0, t1).ok_or_else(|| unread(&"its interval"))?;
    // An edge within the tolerance of a line has no plane, and doesn't turn back.
    let Some(plane) = scx_curve::plane_of::plane_of(&[(&curve, over)], tol).map_err(|e| unread(&e))? else { return Ok(false) };
    let n = plane.normal.as_vec();
    let normal = Vec3::new(n.x, n.y, n.z);
    let reach = {
        let b = curve.enclose_over(t0, t1);
        Vec3::new(b.x.hi - b.x.lo, b.y.hi - b.y.lo, b.z.hi - b.z.lo).len()
    };
    if !(normal.dot(along).abs() * reach <= tol) {
        return Ok(false);
    }
    let side = normal.cross(along);
    let start = crate::bridge::curve_point(&curve, t0).ok_or_else(|| unread(&"its start"))?;
    // The farthest the edge has come each way, and whether it has come back from there.
    let (mut low, mut high) = (0.0_f64, 0.0_f64);
    let (mut rises, mut falls) = (false, false);
    let mut left = vec![(t0, t1, 0)];
    while let Some((a, b, depth)) = left.pop() {
        let v = curve.enclose_derivs_over::<1>(Ivl::new(a, b)).d[0];
        let speed = v.x * Ivl::from(side.x) + v.y * Ivl::from(side.y) + v.z * Ivl::from(side.z);
        let one_way = speed.lo >= 0.0 || speed.hi <= 0.0;
        let still = (b - a) * speed.lo.abs().max(speed.hi.abs()) <= UNREAD * tol;
        if depth < HALVINGS && !one_way && !still {
            let mid = f64::midpoint(a, b);
            left.extend([(mid, b, depth + 1), (a, mid, depth + 1)]);
            continue;
        }
        let end = (crate::bridge::curve_point(&curve, b).ok_or_else(|| unread(&"a point of it"))? - start).dot(side);
        (low, high) = (low.min(end), high.max(end));
        rises |= end - low > tol;
        falls |= high - end > tol;
        if rises && falls {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The face of `body` nearest `p`.
fn picked_face(body: &Body, p: Vec3) -> Result<FaceId> {
    body.face_id(crate::surfaces::nearest_face(body, p)?)
}

/// scx's refusal in SolidCraft's words.
fn refusal(e: StripError) -> KernelError {
    match e {
        // The law extension shortens a strip whose corners cut one away, as a folding one.
        StripError::Refused(r @ StripRefusal::CutAway { .. }) => {
            KernelError::Invalid(format!("ruled surface: the corners cut a strip away entirely: try a shorter distance ({r})"))
        }
        // The law extension shortens these two as well ([`crate::surface_extend`]'s `strip_folds`).
        // PF11819: scx doesn't say yet where the edge bends tightest nor how wide a strip fits there.
        StripError::Refused(StripRefusal::Folds { .. }) => KernelError::Invalid(
            "ruled surface: the strip would fold over itself (its rulings cross before they end): use a shorter distance or a smaller angle".into(),
        ),
        StripError::Refused(StripRefusal::CrossesItself { at, .. }) => {
            let p = Vec3::new(at.x, at.y, at.z);
            let (words, site) = crate::failure::location::place(
                format!(
                    "ruled surface: the strip would run into itself at ({:.3}, {:.3}, {:.3}): use a shorter distance or another direction",
                    p.x, p.y, p.z
                ),
                crate::failure::location::Site::point(p),
            );
            KernelError::Invalid(words).at(site)
        }
        StripError::Refused(StripRefusal::FarStrays { tol, .. }) => KernelError::Invalid(format!(
            "ruled surface: the strip's far edge can't be made to follow its rulings within {tol} mm: use a shorter distance or a smaller angle"
        )),
        StripError::Refused(r) => KernelError::Invalid(format!("ruled surface: {r}")),
        StripError::Unsupported(u) => KernelError::from(unported(Gap::ScxRefuses, format!("ruled surface: {u}"))),
        other => KernelError::Failed(other.to_string()),
    }
}

/// The sheet scx made, its faces named by the chain edges of `body` each piece stands on.
fn held(body: &Body, made: scx_surfacing::ruled::Ruled) -> Result<Body> {
    let ids = body.ids().ok_or_else(|| KernelError::Failed("ruled surface: the body has no ids".into()))?;
    crate::scx::warned::say_all("ruled surface", None, &made.done.report.warnings);
    let edge = |e: EdgeId| ids.edge_index(e).map(|edge| FaceOrigin::Edge { operand: 0, edge });
    let piece_origins = |i: usize| -> Vec<FaceOrigin> {
        match made.pieces.get(i) {
            Some(Piece::Strip(e)) => edge(*e).into_iter().collect(),
            Some(Piece::Corner(es)) => es.iter().flatten().filter_map(|e| edge(*e)).collect(),
            _ => Vec::new(),
        }
    };
    let sheet = ScxBody::hold(made.done.body);
    let faces = sheet
        .ids()
        .faces
        .iter()
        .enumerate()
        .map(|(i, &f)| {
            // The stitch's operand 0 is the edited body: a face of it keeps its id and names
            // no origin, so a face with none is piece 0's.
            let pieces: Vec<usize> = match made.done.changes.faces.origins(f) {
                None => vec![0],
                Some(list) => list
                    .iter()
                    .filter_map(|o| match *o {
                        Origin::Operand(op, Entity::Face(_)) => Some(op.index()),
                        Origin::Face(_) => Some(0),
                        _ => None,
                    })
                    .collect(),
            };
            let mut origins: Vec<FaceOrigin> = pieces.into_iter().flat_map(piece_origins).collect();
            origins.sort_unstable();
            origins.dedup();
            (i as u64, FaceProv { origins, change: Change::Generated })
        })
        .collect();
    let edges = (0..sheet.ids().edges.len()).map(|j| (j as u64, Vec::new())).collect();
    let history = HeldHistory { operands: 1, faces, edges };
    let brep = sheet.brep().clone();
    Ok(Body::of_scx(ScxBody::hold_with(brep, Some(history))))
}

#[cfg(test)]
mod tests {
    use solidcraft_math::det::DetMath as _;
    use std::f64::consts::{FRAC_1_SQRT_2, PI};

    use solidcraft_values::{Loop2, Plane, Region2, Vec2};

    use super::*;
    use crate::{FaceSurface, box_solid, cylinder, face_surface, measure};
    use solidcraft_geom::prelude::*;

    fn rel(a: f64, b: f64) -> f64 {
        (a - b).abs() / b.abs().max(1e-9)
    }
    fn ruled(mode: RuledMode, distance: f64, face: Vec3) -> Ruled {
        Ruled { distance, mode, flip: false, corners: RuledCorners::Mitre, face: Some(face) }
    }
    fn area(b: &Body) -> f64 {
        measure(b).unwrap().area
    }
    /// How many edges of `b` two faces share.
    fn shared(b: &Body) -> usize {
        b.scx().unwrap().edges().filter(|e| e.fins().len() == 2).count()
    }
    /// The edges of `s` whose middles lie on an edge of `b`.
    fn on_edges_of(s: &Body, b: &Body) -> usize {
        s.scx()
            .unwrap()
            .edges()
            .filter_map(|e| match e.shape() {
                scx_brep::EdgeShape::Curve { curve, interval } => Some(curve.point(0.5 * (interval.min() + interval.max()))),
                _ => None,
            })
            .filter(|p| b.nearest_edge(Vec3::new(p.x, p.y, p.z), 1e-6).unwrap().is_some_and(|(_, d)| d < 1e-6))
            .count()
    }
    /// A straight edge (a box's top front edge, 10 long) with a strip 4 wide in every mode: a
    /// 10 × 4 plane each time, leaving the edge the way the mode says.
    #[test]
    fn a_straight_edge_in_every_mode() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let (edge, top, front) = ([Vec3::new(5.0, 0.0, 10.0)], Vec3::new(5.0, 5.0, 10.0), Vec3::new(5.0, 0.0, 5.0));
        let (s30, c30) = (30f64.to_radians().det_sin(), 30f64.to_radians().det_cos());
        let (s10, c10) = (10f64.to_radians().det_sin(), 10f64.to_radians().det_cos());
        let cases: [(Ruled, Vec3, Vec3); 7] = [
            // Up the top's normal.
            (ruled(RuledMode::Normal, 4.0, top), Vec3::new(0.0, 0.0, 10.0), Vec3::new(10.0, 0.0, 14.0)),
            // Out across the top's edge, continuing it.
            (ruled(RuledMode::Tangent, 4.0, top), Vec3::new(0.0, -4.0, 10.0), Vec3::new(10.0, 0.0, 10.0)),
            // 30° from the top's normal, leaning away from it.
            (
                ruled(RuledMode::Angle { angle: 30f64.to_radians(), reference: None }, 4.0, top),
                Vec3::new(0.0, -4.0 * s30, 10.0),
                Vec3::new(10.0, 0.0, 10.0 + 4.0 * c30),
            ),
            // A 10° draft from the pull direction (+Z) off the front face's top edge: out from
            // the part.
            (
                ruled(RuledMode::Angle { angle: 10f64.to_radians(), reference: Some(Vec3::Z) }, 4.0, front),
                Vec3::new(0.0, -4.0 * s10, 10.0),
                Vec3::new(10.0, 0.0, 10.0 + 4.0 * c10),
            ),
            // Along a fixed vector (not a unit one).
            (
                ruled(RuledMode::Direction(Vec3::new(0.0, -3.0, 3.0)), 4.0, top),
                Vec3::new(0.0, -4.0 * FRAC_1_SQRT_2, 10.0),
                Vec3::new(10.0, 0.0, 10.0 + 4.0 * FRAC_1_SQRT_2),
            ),
            // The front face's normal (-Y), and flipped: down the top's normal.
            (ruled(RuledMode::Normal, 4.0, front), Vec3::new(0.0, -4.0, 10.0), Vec3::new(10.0, 0.0, 10.0)),
            (Ruled { flip: true, ..ruled(RuledMode::Normal, 4.0, top) }, Vec3::new(0.0, 0.0, 6.0), Vec3::new(10.0, 0.0, 10.0)),
        ];
        for (r, lo, hi) in cases {
            let s = ruled_surface(&b, &edge, &r).unwrap();
            let m = measure(&s).unwrap();
            assert!(s.is_surface() && s.face_count() == 1, "{r:?}");
            assert!(rel(m.area, 40.0) < 1e-9, "{r:?}: {}", m.area);
            assert!(m.bbox.min.dist(lo) < 1e-9 && m.bbox.max.dist(hi) < 1e-9, "{r:?}: {:?}", m.bbox);
            assert!(matches!(face_surface(&s, 0), Some(FaceSurface::Plane { .. })), "{r:?}");
        }
    }

    /// A circle (a cylinder's top rim, radius 10, picked all round) with a strip 4 wide in every
    /// mode, from the top face: a cylinder 2π·10·4 up its normal, a ring π(14² − 10²) across
    /// it, a cone π·4·(2·10 + 4 sin 30°) at 30°, and the cylinder again along +Z. From the side
    /// face instead, its normal makes the ring and its tangent the cylinder.
    #[test]
    fn a_circle_in_every_mode() {
        let c = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
        let rim = [Vec3::new(10.0, 0.0, 20.0), Vec3::new(0.0, 10.0, 20.0), Vec3::new(-10.0, 0.0, 20.0), Vec3::new(0.0, -10.0, 20.0)];
        let (top, side) = (Vec3::new(0.0, 0.0, 20.0), Vec3::new(10.0, 0.0, 10.0));
        let cylinder_area = 2.0 * PI * 10.0 * 4.0;
        let ring = PI * (14.0 * 14.0 - 100.0);
        let cases = [
            (ruled(RuledMode::Normal, 4.0, top), cylinder_area, "cylinder"),
            (ruled(RuledMode::Tangent, 4.0, top), ring, "plane"),
            (ruled(RuledMode::Angle { angle: 30f64.to_radians(), reference: None }, 4.0, top), PI * 4.0 * 22.0, "cone"),
            (ruled(RuledMode::Direction(Vec3::new(0.0, 0.0, 2.0)), 4.0, top), cylinder_area, "cylinder"),
            (ruled(RuledMode::Normal, 4.0, side), ring, "plane"),
            (ruled(RuledMode::Tangent, 4.0, side), cylinder_area, "cylinder"),
        ];
        for (r, want, kind) in cases {
            let s = ruled_surface(&c, &rim, &r).unwrap();
            assert!(rel(area(&s), want) < 2e-3, "{r:?}: {} vs {want}", area(&s)); // (measured on meshes)
            for i in 0..s.face_count() {
                let got = face_surface(&s, i);
                let ok = match kind {
                    "cylinder" => matches!(got, Some(FaceSurface::Cylinder { radius, .. }) if (radius - 10.0).abs() < 1e-6),
                    "cone" => matches!(got, Some(FaceSurface::Cone { half_angle, .. }) if (half_angle - 30f64.to_radians()).abs() < 1e-6),
                    _ => matches!(got, Some(FaceSurface::Plane { .. })),
                };
                assert!(ok, "{r:?}: {got:?}");
            }
            // The strips of the rim's arcs share their side edges: the strip closes round.
            assert_eq!(shared(&s), s.face_count(), "{r:?}");
        }
    }

    /// A closed chain round a box top (10 × 10), 2 wide: corners join with no gap or overlap.
    /// Up the normal the strips share their corner edges (area 4·10·2). Across the top, mitred
    /// they make a 14 × 14 frame less the top; rounded, 4·10·2 plus a quarter disc at each
    /// corner. At 45° mitred, four trapezoids 2·(10 + √2); rounded, quarter cones π·√2·2.
    /// Stitching the result sews nothing more: every join is already shared.
    #[test]
    fn a_closed_chain_round_a_box_top() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let rim = [Vec3::new(5.0, 0.0, 10.0), Vec3::new(10.0, 5.0, 10.0), Vec3::new(5.0, 10.0, 10.0), Vec3::new(0.0, 5.0, 10.0)];
        let top = Vec3::new(5.0, 5.0, 10.0);
        let round = |m: RuledMode| Ruled { corners: RuledCorners::Round, ..ruled(m, 2.0, top) };
        let angle = RuledMode::Angle { angle: PI / 4.0, reference: None };
        let h = 2.0 * FRAC_1_SQRT_2;
        let cases = [
            (ruled(RuledMode::Normal, 2.0, top), 80.0, 4, 4),
            (ruled(RuledMode::Tangent, 2.0, top), 14.0 * 14.0 - 100.0, 4, 4),
            // Each round corner is one face, a revolve of a quarter turn
            (round(RuledMode::Tangent), 80.0 + PI * 4.0, 8, 8),
            (ruled(angle, 2.0, top), 80.0 + 4.0 * 2.0 * h, 4, 4),
            (round(angle), 80.0 + PI * h * 2.0, 8, 8),
        ];
        for (r, want, faces, joins) in cases {
            let s = ruled_surface(&b, &rim, &r).unwrap();
            assert!(rel(area(&s), want) < 2e-3, "{r:?}: {} vs {want}", area(&s)); // (measured on meshes)
            assert_eq!((s.face_count(), shared(&s)), (faces, joins), "{r:?}");
            // The strips stand on the box's own edges.
            assert_eq!(on_edges_of(&s, &b), 4);
            // Stitching sews nothing more: every join is already shared.
            let sewn = crate::stitch(&[&s], 0.0).unwrap();
            assert_eq!((sewn.face_count(), shared(&sewn), sewn.edge_count()), (faces, joins, s.edge_count()), "{r:?}");
        }
    }

    /// An inside corner (an L-shaped prism's top: 20 × 10 and 10 × 10) is cut back, mitred or
    /// rounded: across the top 2 wide, the mitred frame is 24 × 24 less a 10 × 10 notch less
    /// the L (476 − 300); rounded, the five outside corners are quarter discs and the inside
    /// one stays mitred (80·2 − 2² + 5·π·2²/4).
    #[test]
    fn an_inside_corner_is_cut_back() {
        let outer = Loop2::polygon(&[
            Vec2::ZERO,
            Vec2::new(20.0, 0.0),
            Vec2::new(20.0, 10.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(10.0, 20.0),
            Vec2::new(0.0, 20.0),
        ]);
        let ell = crate::extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], 0.0, 10.0).unwrap().pop().unwrap();
        let rim: Vec<Vec3> =
            [(10.0, 0.0), (20.0, 5.0), (15.0, 10.0), (10.0, 15.0), (5.0, 20.0), (0.0, 10.0)].iter().map(|(x, y)| Vec3::new(*x, *y, 10.0)).collect();
        let top = Vec3::new(5.0, 5.0, 10.0);
        let mitre = ruled_surface(&ell, &rim, &ruled(RuledMode::Tangent, 2.0, top)).unwrap();
        assert!(rel(area(&mitre), 176.0) < 1e-9, "{}", area(&mitre));
        let round = ruled_surface(&ell, &rim, &Ruled { corners: RuledCorners::Round, ..ruled(RuledMode::Tangent, 2.0, top) }).unwrap();
        let want = 156.0 + 5.0 * PI;
        assert!(rel(area(&round), want) < 2e-3, "{} vs {want}", area(&round)); // (measured on meshes)
    }

    /// A curved edge a cut left (a box side cut by a cylinder of radius 40: an arc of it on the
    /// side face, 2·40·asin(14/40) long), with strips 3 wide out of that face and continuing
    /// the cut: 3 times its length each.
    #[test]
    fn an_edge_a_cut_left() {
        let b = box_solid(Vec3::new(-14.0, -14.0, 0.0), Vec3::new(14.0, 14.0, 20.0)).unwrap();
        let tool = cylinder(Vec3::new(0.0, -60.0, 50.0), Vec3::Y, 40.0, 120.0).unwrap();
        let cup = crate::boolean(&b, &tool, crate::BoolOp::Cut).unwrap().unwrap();
        let z = 50.0 - (1600.0f64 - 0.0).sqrt();
        let (rim, side, cut) = ([Vec3::new(0.0, -14.0, z)], Vec3::new(0.0, -14.0, 5.0), Vec3::new(0.0, 0.0, z));
        let want = 3.0 * 80.0 * (14.0f64 / 40.0).det_asin();
        for r in [ruled(RuledMode::Normal, 3.0, side), ruled(RuledMode::Tangent, 3.0, cut)] {
            let s = ruled_surface(&cup, &rim, &r).unwrap();
            assert!(rel(area(&s), want) < 2e-3, "{r:?}: {} vs {want}", area(&s)); // (measured on meshes)
            let bb = measure(&s).unwrap().bbox;
            assert!((bb.min.y + 17.0).abs() < 1e-6 && (bb.max.y + 14.0).abs() < 1e-6, "{r:?}: {bb:?}");
        }
    }

    /// Off a doubly curved face (a saddle patch over a cup's rim) its normal turns along a
    /// straight edge: the strip is ruled to a far curve of its own, whose interior control points
    /// are its handles. Lifting every handle 1 mm in z lifts the strip's far edge in the middle;
    /// a handle list of the wrong length is refused.
    #[test]
    fn a_strip_off_a_curved_face_is_ruled_to_its_far_curve() {
        let b = box_solid(Vec3::new(-14.0, -14.0, 0.0), Vec3::new(14.0, 14.0, 20.0)).unwrap();
        let tool = cylinder(Vec3::new(0.0, -60.0, 50.0), Vec3::Y, 40.0, 120.0).unwrap();
        let cup = crate::boolean(&b, &tool, crate::BoolOp::Cut).unwrap().unwrap();
        let z = |x: f64| 50.0 - (1600.0 - x * x).sqrt();
        let rim = [Vec3::new(14.0, 0.0, z(14.0)), Vec3::new(0.0, 14.0, z(0.0)), Vec3::new(-14.0, 0.0, z(-14.0)), Vec3::new(0.0, -14.0, z(0.0))];
        // The cup with its top patched (the patch returns the body with the hole closed).
        let cover = crate::patch_edges(&cup, &rim).unwrap();
        let edge = [Vec3::new(14.0, 0.0, z(14.0))];
        let r = ruled(RuledMode::Normal, 3.0, Vec3::new(0.0, 0.0, 12.0));
        let s = ruled_surface(&cover, &edge, &r).unwrap();
        assert!(s.is_surface() && s.face_count() == 1);
        let handles = ruled_far_handles(&cover, &edge, &r).unwrap();
        let [Some(h)] = handles.as_slice() else { panic!("one free strip: {handles:?}") };
        assert!(!h.is_empty(), "the far curve has interior control points to move");
        let lifted: Vec<Vec3> = h.iter().map(|p| *p + Vec3::new(0.0, 0.0, 1.0)).collect();
        let moved = ruled_surface_with(&cover, &edge, &r, &[Some(lifted)]).unwrap();
        assert!(moved.is_surface() && moved.face_count() == 1);
        let (top, top_moved) = (measure(&s).unwrap().bbox.max.z, measure(&moved).unwrap().bbox.max.z);
        assert!(top_moved > top + 0.1, "the far edge rose from {top} to {top_moved}");
        assert!(ruled_surface_with(&cover, &edge, &r, &[Some(h[1..].to_vec())]).is_err(), "a handle short");
    }

    /// A skin lofted through three sections, one face, whose normal turns along its edge through
    /// the sections' last stations: a strip off that edge, along the skin's normal or continuing
    /// it, is one face ruled to a far curve of its own, and its handles given back are taken.
    /// Two skins: quarter circles of radii 120, 142 and 115 at x = 0, 300 and 600; and arcs of
    /// ellipses (half axes 120 × 100, 142 × 130, 115 × 90, to the angle 1.2).
    #[test]
    fn a_strip_off_a_lofted_skin_takes_its_handles() {
        let at = |x: f64, [ry, rz]: [f64; 2], a: f64| Vec3::new(x, ry * a.det_sin(), rz * a.det_cos());
        let skins = [([[120.0; 2], [142.0; 2], [115.0; 2]], std::f64::consts::FRAC_PI_2), ([[120.0, 100.0], [142.0, 130.0], [115.0, 90.0]], 1.2)];
        for (radii, reach) in skins {
            let sections: Vec<Vec<crate::Frame>> = radii
                .iter()
                .zip([0.0, 300.0, 600.0])
                .map(|(r, x)| {
                    (0..9)
                        .map(|k| crate::Frame { p: at(x, *r, reach * f64::from(k) / 8.0), leave: Vec3::X, bend: Vec3::ZERO, bend_change: Vec3::ZERO })
                        .collect()
                })
                .collect();
            let skin = crate::loft_blend(&sections, [crate::bridge::Continuity::G0; 2], [0.0; 2], 9).unwrap();
            assert!(skin.is_surface() && skin.face_count() == 1);
            let (middle, on_skin) = (at(300.0, radii[1], reach), at(300.0, radii[1], reach / 2.0));
            let edge = [middle];
            for mode in [RuledMode::Normal, RuledMode::Tangent] {
                let r = ruled(mode, 20.0, on_skin);
                let s = ruled_surface(&skin, &edge, &r).unwrap();
                assert!(s.is_surface() && s.face_count() == 1, "{mode:?} to {reach}");
                let handles = ruled_far_handles(&skin, &edge, &r).unwrap();
                let [Some(h)] = handles.as_slice() else { panic!("{mode:?} to {reach}: one free strip: {handles:?}") };
                let again = ruled_surface_with(&skin, &edge, &r, &[Some(h.clone())]).unwrap();
                assert!(
                    rel(measure(&again).unwrap().area, measure(&s).unwrap().area) < 1e-9,
                    "{mode:?} to {reach}: its own handles are the default strip"
                );
            }
        }
    }

    /// Each strip is made in place of the edge it stands on; a corner face in place of the two
    /// edges meeting at it.
    #[test]
    fn strips_come_from_their_edges() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let rim = [Vec3::new(5.0, 0.0, 10.0), Vec3::new(10.0, 5.0, 10.0)];
        let r = Ruled { corners: RuledCorners::Round, ..ruled(RuledMode::Tangent, 2.0, Vec3::new(5.0, 5.0, 10.0)) };
        let s = ruled_surface(&b, &rim, &r).unwrap();
        let h = s.history().unwrap();
        let edges = |k: usize| h.faces.get(k).unwrap().origins.iter().filter(|o| matches!(o, FaceOrigin::Edge { operand: 0, .. })).count();
        let counts: Vec<usize> = (0..s.face_count()).map(edges).collect();
        assert_eq!(counts.iter().filter(|n| **n == 1).count(), 2, "{counts:?}");
        assert!(counts.iter().all(|n| *n == 1 || *n == 2), "{counts:?}");
    }

    /// #41874: a strip 5 wide along x off an arc of radius 10 that starts at 0 degrees. To 90 it covers
    /// 5 times the arc's rise; past that the arc comes down again and the strip lies on itself, which
    /// a flat face can't be: at any width and either way along x it is refused, with the reason. One
    /// that leaves the arc's plane does not fold.
    #[test]
    fn a_flat_strip_whose_edge_turns_back_is_refused() {
        let wall = |start: f64, end: f64| {
            let (start, end) = (start.to_radians(), end.to_radians());
            let arc = solidcraft_values::Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start, sweep: end - start };
            let sheet = crate::extrude_sheet(&Plane::XY, &[vec![arc]], 0.0, 10.0).unwrap();
            let middle = (start + end) / 2.0;
            (sheet, [Vec3::new(10.0 * middle.det_cos(), 10.0 * middle.det_sin(), 10.0)])
        };
        let strip = |(start, end): (f64, f64), direction: Vec3, d: f64| {
            let (sheet, at) = wall(start, end);
            ruled_surface(
                &sheet,
                &at,
                &Ruled { distance: d, mode: RuledMode::Direction(direction), flip: false, corners: RuledCorners::Mitre, face: None },
            )
        };
        for (end, rise) in [(60.0, 75f64.sqrt()), (85.0, 9.961946980917455), (89.9, 9.999984769132877)] {
            let built = strip((0.0, end), Vec3::X, 5.0).unwrap();
            assert!((area(&built) - 5.0 * rise).abs() < 1e-6, "{end}: {}", area(&built));
        }
        for (range, direction, d) in [
            ((0.0, 95.0), Vec3::X, 5.0),
            ((0.0, 120.0), Vec3::X, 5.0),
            ((0.0, 120.0), Vec3::X, 1.0),
            ((0.0, 120.0), Vec3::X, 25.0),
            ((0.0, 120.0), Vec3::X * -1.0, 5.0),
            ((0.0, 170.0), Vec3::X, 5.0),
            ((0.0, 180.0), Vec3::X, 5.0),
            ((60.0, 300.0), Vec3::X, 5.0),
        ] {
            let e = strip(range, direction, d).expect_err("folds").to_string();
            assert!(e.contains("fold back over itself"), "{range:?} {direction:?} {d}: {e}");
        }
        for direction in [Vec3::Z, Vec3::new(1.0, 0.0, 0.5)] {
            assert!(strip((0.0, 120.0), direction, 5.0).is_ok(), "{direction:?}");
        }
        assert!((area(&strip((0.0, 120.0), Vec3::Z, 5.0).unwrap()) - 5.0 * 10.0 * 120f64.to_radians()).abs() < 1e-6);
    }

    /// A flat strip into a bulb with a narrow mouth, off the top of a wall along the cubic Bezier
    /// (-2, 0), (-12, 20), (12, 20), (2, 0). At the mouth's ends the edge runs along (-10, 20) and
    /// (-10, -20), so a strip d wide comes in there by d · 20 / √500 from each side of the mouth, 4
    /// wide: past d = √5 its two ends lie on each other. It folds only past the edge's least radius,
    /// 21² / 120 = 3.675 at the top. So 2.2 wide it covers d · length - d² / 2 · turn, and wider
    /// it is refused, saying where it meets itself.
    #[test]
    fn a_flat_strip_that_runs_into_itself_is_refused_with_the_place() {
        let v = Vec2::new;
        let mut p = [v(2.0, 0.0); 10];
        p[..3].copy_from_slice(&[v(-2.0, 0.0), v(-12.0, 20.0), v(12.0, 20.0)]);
        let sheet = crate::extrude_sheet(&Plane::XY, &[vec![solidcraft_values::Seg2::Bezier { n: 3, p }]], 0.0, 10.0).unwrap();
        let top = [Vec3::new(0.0, 15.0, 10.0)];
        let strip = |flip: bool, d: f64| {
            let r = Ruled { distance: d, mode: RuledMode::Normal, flip, corners: RuledCorners::Mitre, face: None };
            ruled_surface(&sheet, &top, &r)
        };
        // x' = 3 (-10 (1-t)² + 48 t (1-t) - 10 t²), y' = 60 (1 - 2t).
        let steps = 4096;
        let length = (0..steps)
            .map(|k| {
                let t = (f64::from(k) + 0.5) / f64::from(steps);
                let s = 1.0 - t;
                let (x, y) = (3.0 * (-10.0 * s * s + 48.0 * t * s - 10.0 * t * t), 60.0 * (s - t));
                (x * x + y * y).sqrt()
            })
            .sum::<f64>()
            / f64::from(steps);
        let turn = PI + 2.0 * 0.5f64.det_atan();
        let (into, out) = if area(&strip(false, 1.0).unwrap()) < length { (false, true) } else { (true, false) };
        for (flip, d, sign) in [(into, 1.0, -1.0), (into, 2.2, -1.0), (out, 2.2, 1.0), (out, 3.0, 1.0)] {
            let (got, want) = (area(&strip(flip, d).unwrap()), d * length + sign * d * d / 2.0 * turn);
            assert!((got - want).abs() < 1e-3, "{d}: {got} for {want}");
        }
        for d in [2.3, 3.0] {
            let e = strip(into, d).expect_err("it runs into itself");
            assert!(e.to_string().contains("run into itself"), "{d}: {e}");
            let [x, y, z] = e.location().and_then(|l| l.point).expect("the place");
            assert!((z - 10.0).abs() < 1e-6 && y < 15.0 && x.abs() < 9.0, "{d}: ({x}, {y}, {z})");
        }
        let e = strip(into, 4.0).expect_err("it folds").to_string();
        assert!(e.contains("fold over itself") || e.contains("run into itself"), "{e}");
    }

    /// The limit of a strip that folds, from both sides (decision 228, #40871). The parabola
    /// y = 8 - 0.08 (x - 10)² bends tightest at its top, to a radius of 1 / 0.16 = 6.25: on its inside a
    /// strip up to that wide builds, as in main, and a wider one is refused; on its outside every width
    /// builds. A strip d wide covers d · length -+ d² / 2 · turn: with s = 1.6 the slope at the ends, the
    /// length is (s √(1 + s²) + asinh s) / 0.16 and the turn 2 atan s.
    #[test]
    fn a_strip_folds_from_its_edge_s_least_radius_on() {
        let conic = solidcraft_values::Seg2::Conic { a: Vec2::new(0.0, 0.0), apex: Vec2::new(10.0, 16.0), b: Vec2::new(20.0, 0.0), w: 1.0 };
        let wall = crate::extrude_sheet(&Plane::XY, &[vec![conic]], 0.0, 20.0).unwrap();
        let top = [Vec3::new(10.0, 8.0, 20.0)];
        let strip = |flip: bool, d: f64| {
            ruled_surface(&wall, &top, &Ruled { distance: d, mode: RuledMode::Normal, flip, corners: RuledCorners::Mitre, face: None })
        };
        let s = 1.6_f64;
        let root = (1.0 + s * s).sqrt();
        let (length, turn) = ((s * root + (s + root).det_ln()) / 0.16, 2.0 * s.det_atan());
        let (into, out) = if area(&strip(false, 1.0).unwrap()) < length { (false, true) } else { (true, false) };
        for (flip, d, sign) in
            [(into, 1.0, -1.0), (into, 6.0, -1.0), (into, 6.24, -1.0), (out, 1.0, 1.0), (out, 6.24, 1.0), (out, 6.26, 1.0), (out, 14.0, 1.0)]
        {
            let built = strip(flip, d).unwrap_or_else(|e| panic!("{d} {sign}: {e}"));
            let want = d * length + sign * d * d / 2.0 * turn;
            assert!((area(&built) - want).abs() < 1e-3, "{d}: {} for {want}", area(&built));
        }
        for d in [6.26, 8.0, 14.0] {
            let e = strip(into, d).expect_err("it folds").to_string();
            assert!(e.contains("fold over itself") || e.contains("run into itself"), "{d}: {e}");
        }
    }

    /// Hostile settings are refused, never a panic: a zero, negative or non-finite distance, a
    /// non-finite angle, no direction, a direction along the edge, edges that branch.
    #[test]
    fn hostile_settings_are_refused() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let edge = [Vec3::new(5.0, 0.0, 10.0)];
        let top = Vec3::new(5.0, 5.0, 10.0);
        for d in [0.0, -1.0, f64::NAN, f64::INFINITY, 1e300] {
            assert!(ruled_surface(&b, &edge, &ruled(RuledMode::Normal, d, top)).is_err(), "{d}");
        }
        for m in [
            RuledMode::Angle { angle: f64::NAN, reference: None },
            RuledMode::Angle { angle: 0.5, reference: Some(Vec3::ZERO) },
            RuledMode::Angle { angle: 0.5, reference: Some(Vec3::X) },
            RuledMode::Direction(Vec3::ZERO),
            RuledMode::Direction(Vec3::X),
            RuledMode::Direction(Vec3::new(f64::NAN, 0.0, 1.0)),
        ] {
            assert!(ruled_surface(&b, &edge, &ruled(m, 2.0, top)).is_err(), "{m:?}");
        }
        // Three edges meeting at a corner branch.
        let corner = [Vec3::new(5.0, 0.0, 10.0), Vec3::new(0.0, 5.0, 10.0), Vec3::new(0.0, 0.0, 5.0)];
        assert!(ruled_surface(&b, &corner, &ruled(RuledMode::Normal, 2.0, top)).is_err());
        assert!(ruled_surface(&b, &[], &ruled(RuledMode::Normal, 2.0, top)).is_err());
        assert!(ruled_surface(&b, &[Vec3::new(500.0, 0.0, 0.0)], &ruled(RuledMode::Normal, 2.0, top)).is_err());
    }
}
