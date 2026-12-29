//! The router's exact queries of a body ([`Query`]), on its scx body: where its edges run, where a
//! point lies on its faces and which way they face, how far a point is from an edge, which faces a
//! ray meets, and its outline (`scx_bodyq`, `scx_tess`, `scx_hlr`). Faces and edges are named by
//! their index in the body's id order ([`crate::scx::Ids`]).

use scx_brep::{Brep, EdgeId, EdgeShape, Entity, EntityKind, FaceId};
use scx_num::budget::Budget;
use scx_num::units::Length;
use scx_num::vector2d::Point2;
use scx_num::vector3d::{Point3, Vec3 as XVec3};
use solidcraft_geom::prelude::*;
use solidcraft_values::Vec3;

pub use solidcraft_kernel_api::query::{AxialExtent, OutlineStretch, QueryRefused, SurfacePoint};

use crate::scx::Ids;

/// The work one query may do (scx's budget units).
const WORK: u64 = 1 << 28;

/// The foot of `p` on face `id` of `b` when `p` lies on the face within `accept` mm, inside its
/// loops or on one of its edges (`scx_bodyq::point_on_face`); `None` for no foot, a refused
/// read or an `accept` that is not positive (coincidence alone is `face_contains`).
fn on_face_within(b: &Brep, id: FaceId, p: Vec3, accept: f64, stop: &scx_num::budget::Stop) -> Option<Point3> {
    if !(accept.is_finite() && accept > 0.0) {
        return None;
    }
    scx_bodyq::point_on_face(b, id, p3(p), Length::from_mm(accept), &mut budget(), stop).ok().flatten()
}

fn budget() -> Budget {
    Budget::new(WORK)
}

fn p3(p: Vec3) -> Point3 {
    Point3::new(p.x, p.y, p.z)
}

fn v3(p: Point3) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

fn d3(v: XVec3) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}

/// A body's ids, borrowed from the body or made for a bare scx body.
#[derive(Debug)]
enum HeldIds<'a> {
    Body(&'a Ids),
    Own(Ids),
}

/// A body ready for exact queries: its scx body and the ids its indices name.
pub struct Query<'a> {
    body: Option<&'a Brep>,
    ids: HeldIds<'a>,
    stop: crate::scx::CallStop,
}

impl std::fmt::Debug for Query<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Query").field("ids", &self.ids).finish_non_exhaustive()
    }
}

impl crate::flat_subdivide::Faces for Query<'_> {
    fn flat(&self, f: u32) -> bool {
        matches!(self.mesh_surface(f), Some((_, scx_surface::Surface::Plane(_))))
    }

    /// Two points of a cylinder or a cone are on one ruling where the middle between them is on the
    /// surface too, within the body's resolution.
    fn straight(&self, f: u32, a: Vec3, b: Vec3) -> bool {
        use scx_surface::Surface;
        let Some((body, surface)) = self.mesh_surface(f) else { return false };
        let middle = p3(a.lerp(b, 0.5));
        let off = match surface {
            Surface::Plane(_) => return true,
            Surface::Cylinder(c) => c.closest(middle).distance(),
            Surface::Cone(c) => c.closest(middle).distance(),
            _ => return false,
        };
        off <= body.resolution().zone().mm()
    }
}

impl<'a> Query<'a> {
    /// An scx body made ready, its faces and edges indexed in id order.
    #[must_use]
    pub fn new(body: &'a Brep) -> Query<'a> {
        Query { body: Some(body), ids: HeldIds::Own(Ids::of(body)), stop: crate::scx::call_stop() }
    }

    /// `body` made ready. A body with no scx form (a mesh body) answers no query.
    #[must_use]
    pub fn of(body: &'a crate::Body) -> Query<'a> {
        match (body.scx(), body.ids()) {
            (Ok(b), Some(ids)) => Query { body: Some(b), ids: HeldIds::Body(ids), stop: crate::scx::call_stop() },
            _ => Query { body: None, ids: HeldIds::Own(Ids::default()), stop: crate::scx::call_stop() },
        }
    }

    /// The scx body it reads, if any.
    #[must_use]
    pub fn brep(&self) -> Option<&'a Brep> {
        self.body
    }

    /// The ids its indices name, for a [`crate::view::View`] of the same body.
    pub(crate) fn view_ids(&self) -> &Ids {
        self.ids()
    }

    fn ids(&self) -> &Ids {
        match &self.ids {
            HeldIds::Body(ids) => ids,
            HeldIds::Own(ids) => ids,
        }
    }

    fn edge(&self, e: usize) -> Option<(&'a Brep, EdgeId)> {
        Some((self.body?, *self.ids().edges.get(e)?))
    }

    fn face(&self, f: usize) -> Option<(&'a Brep, FaceId)> {
        Some((self.body?, *self.ids().faces.get(f)?))
    }

    /// Edge `e`'s point and derivative at `t` on its parameter.
    #[must_use]
    pub fn edge_at(&self, e: usize, t: f64) -> Option<(Vec3, Vec3)> {
        let (b, id) = self.edge(e)?;
        let at = scx_bodyq::edge_at(b, id, t).ok()?;
        Some((v3(at.point), d3(at.tangent)))
    }

    /// Edge `e`'s interval on its parameter, from its start vertex to its end vertex.
    #[must_use]
    pub fn edge_interval(&self, e: usize) -> Option<[f64; 2]> {
        let (b, id) = self.edge(e)?;
        match b.edge(id)?.shape() {
            EdgeShape::Curve { interval, .. } => Some([interval.min(), interval.max()]),
            _ => None,
        }
    }

    /// The faces edge `e` bounds, once for each time a loop uses it.
    #[must_use]
    pub fn edge_faces(&self, e: usize) -> Vec<usize> {
        let Some((b, id)) = self.edge(e) else { return Vec::new() };
        let Some(edge) = b.edge(id) else { return Vec::new() };
        edge.fins().filter_map(|fin| self.ids().face_index(fin.face)).collect()
    }

    /// Whether edge `e` is a straight line, as scx holds its curve.
    #[must_use]
    pub fn edge_is_line(&self, e: usize) -> bool {
        self.edge(e)
            .and_then(|(b, id)| b.edge(id))
            .is_some_and(|edge| matches!(edge.shape(), EdgeShape::Curve { curve: scx_curve::Curve::Line(_), .. }))
    }

    /// Points of edge `e` from its start to its end, each with its parameter, as many as keep the
    /// curve within `sag` mm of the chords between them (scx-tess's edge samples).
    #[must_use]
    pub fn edge_points(&self, e: usize, sag: f64) -> Option<Vec<(f64, Vec3)>> {
        self.edge_points_by(e, sag, None)
    }

    /// [`Query::edge_points`] of every edge of the body, in its edge order: one
    /// [`scx_tess::EdgeSampler`] for them all, which builds each NURBS face's grid once rather
    /// than again for every edge of it, and gives the same samples.
    #[must_use]
    pub fn all_edge_points(&self, sag: f64) -> Vec<Option<Vec<(f64, Vec3)>>> {
        let sampler = self.body.and_then(|b| {
            scx_tess::TessSpec::new(Length::from_mm(sag), b.resolution()).ok().and_then(|spec| scx_tess::EdgeSampler::new(b, &spec).ok())
        });
        (0..self.ids().edges.len()).map(|e| self.edge_points_by(e, sag, sampler.as_ref())).collect()
    }

    /// [`Query::edge_points`], sampled by `sampler` when given: one of the body at this `sag`.
    fn edge_points_by(&self, e: usize, sag: f64, sampler: Option<&scx_tess::EdgeSampler<'_>>) -> Option<Vec<(f64, Vec3)>> {
        let (b, id) = self.edge(e)?;
        let edge = b.edge(id)?;
        let EdgeShape::Curve { interval, .. } = edge.shape() else { return None };
        let samples = match sampler {
            Some(sampler) => sampler.sample(id, &mut budget(), &self.stop).ok()?,
            None => {
                let spec = scx_tess::TessSpec::new(Length::from_mm(sag), b.resolution()).ok()?;
                scx_tess::sample_edge(edge, &spec, &mut budget(), &self.stop).ok()?
            }
        };
        let end = |t: f64| scx_bodyq::edge_at(b, id, t).ok().map(|at| (t, v3(at.point)));
        let mut out = vec![end(interval.min())?];
        out.extend(samples.params().iter().zip(samples.points()).map(|(&t, &p)| (t, v3(p))));
        out.push(end(interval.max())?);
        Some(out)
    }

    /// The stretches of the body's edges on its outline seen along `view` (a unit vector toward the
    /// viewer), edge by edge (scx-hlr's outline). `size` is not needed: scx's tolerances are the
    /// body's own.
    ///
    /// # Errors
    /// scx's refusal, or an edge whose place on the outline scx leaves undecided.
    pub fn outline_stretches(&self, view: Vec3, _size: f64) -> Result<Vec<OutlineStretch>, QueryRefused> {
        let b = self.body.ok_or_else(|| QueryRefused("a body with no exact form".into()))?;
        let d = XVec3::new(-view.x, -view.y, -view.z);
        let up = if view.z.abs() < 0.9 { XVec3::new(0.0, 0.0, 1.0) } else { XVec3::new(0.0, 1.0, 0.0) };
        let v = scx_hlr::View::new(d, up).map_err(|e| QueryRefused(format!("{e:?}")))?;
        let outline = crate::scx::with_cx(|cx| scx_hlr::outline(b, &v, cx)).map_err(|e| QueryRefused(format!("{e:?}")))?;
        if let Some(u) = outline.undecided.first() {
            return Err(QueryRefused(format!("the outline of an edge is not decided ({u:?})")));
        }
        outline
            .stretches
            .iter()
            .map(|s| {
                let edge = self.ids().edge_index(s.edge).ok_or_else(|| QueryRefused("an outline edge the body does not have".into()))?;
                Ok(OutlineStretch { edge, range: [s.range.min(), s.range.max()], ends: [v3(s.ends[0]), v3(s.ends[1])], whole: s.whole })
            })
            .collect()
    }

    /// How far `p` is from edge `e`. `sag` is not needed: scx's distance is exact.
    #[must_use]
    pub fn edge_distance(&self, e: usize, p: Vec3, _sag: f64) -> Option<f64> {
        let (b, id) = self.edge(e)?;
        scx_bodyq::edge_distance(b, id, p3(p), &mut budget(), &self.stop).ok().map(|d| d.mm())
    }

    /// As [`Query::edge_distance`], for a caller that holds the edge's own [`Query::edge_points`]
    /// (main's #29013). scx's distance is exact and asked of the edge itself, so the points are
    /// unused and the answer is the same.
    #[must_use]
    pub fn edge_distance_from(&self, e: usize, _points: &[(f64, Vec3)], p: Vec3, sag: f64) -> Option<f64> {
        self.edge_distance(e, p, sag)
    }

    /// Parameter spans `[t_lo, t_hi]` along edges whose two faces meet convexly by more than
    /// `min_angle_rad` radians: each edge scx proves convex all along, or within that angle of
    /// tangent, and convex past it somewhere (`scx_bodyq::convex_along` with the angle as its
    /// smooth angle, clamped into scx's range), as its whole interval. `accept` is not needed:
    /// scx's reading is a proof. An edge scx cannot decide is left out.
    #[must_use]
    pub fn sharp_convex_edges(&self, min_angle_rad: f64, accept: f64) -> Vec<(usize, [f64; 2])> {
        let _ = accept;
        let Some(b) = self.body else { return Vec::new() };
        let smooth = min_angle_rad.clamp(1e-9, std::f64::consts::FRAC_PI_2 - 1e-9);
        if !smooth.is_finite() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (e, &id) in self.ids().edges.iter().enumerate() {
            if crate::watch::cancelled() {
                break;
            }
            let Some(edge) = b.edge(id) else { continue };
            let EdgeShape::Curve { interval, .. } = edge.shape() else { continue };
            if matches!(scx_bodyq::convex_along(b, id, smooth, &mut budget(), &self.stop), Ok(scx_bodyq::ConvexAlong::Convex)) {
                out.push((e, [interval.min(), interval.max()]));
            }
        }
        out
    }

    /// Whether edge `e` meets its two faces outward (`Some(true)`, convex) or inward
    /// (`Some(false)`, concave) by more than `min_angle_rad` radians, all along it where it is not
    /// within that angle of tangent (`scx_bodyq::convex_along`, a proof). `None` when the edge is
    /// tangent, changes side along itself, has not two faces, or scx cannot decide it. `accept` is
    /// not needed.
    #[must_use]
    pub fn sharp_edge_side(&self, e: usize, min_angle_rad: f64, accept: f64) -> Option<bool> {
        let _ = accept;
        let b = self.body?;
        let id = *self.ids().edges.get(e)?;
        if !min_angle_rad.is_finite() {
            return None;
        }
        let smooth = min_angle_rad.clamp(1e-9, std::f64::consts::FRAC_PI_2 - 1e-9);
        match scx_bodyq::convex_along(b, id, smooth, &mut budget(), &self.stop) {
            Ok(scx_bodyq::ConvexAlong::Convex) => Some(true),
            Ok(scx_bodyq::ConvexAlong::Concave) => Some(false),
            _ => None,
        }
    }

    /// Whether `p` lies within `margin` mm of any edge span `(edge, [t_lo, t_hi])` in `edges`:
    /// a span that is the whole edge by scx's exact distance, a part of one by 64 points along
    /// it.
    #[must_use]
    pub fn point_near_edges(&self, edges: &[(usize, [f64; 2])], p: Vec3, margin: f64) -> bool {
        const STEPS: usize = 64;
        if !(margin.is_finite() && p.is_finite()) {
            return false;
        }
        edges.iter().any(|&(e, [lo, hi])| {
            let Some([a, b]) = self.edge_interval(e) else { return false };
            if lo <= a && hi >= b {
                return self.edge_distance(e, p, 0.0).is_some_and(|d| d <= margin);
            }
            let points: Vec<Vec3> = (0..=STEPS).filter_map(|k| self.edge_at(e, lo + (hi - lo) * k as f64 / STEPS as f64).map(|(q, _)| q)).collect();
            points.windows(2).any(|w| match w {
                [q, r] => {
                    let d = *r - *q;
                    let len2 = d.dot(d);
                    let t = if len2 > 0.0 { ((p - *q).dot(d) / len2).clamp(0.0, 1.0) } else { 0.0 };
                    p.dist(*q + d * t) <= margin
                }
                _ => false,
            })
        })
    }

    /// The display mesh `source` of this body with the long sides of its flat faces' triangles,
    /// and the long rulings of its cylinders and cones, halved until none is longer than
    /// `max_edge` (five times at most), and a point inside every such face that has none, for an
    /// analysis to sample. The points of `source` come first, in their order; there are no more
    /// than `max_verts` in all. Each new point lies on its face's exact surface, as scx has it.
    /// `None` where nothing is split.
    #[must_use]
    pub fn subdivide_flat_edges(&self, source: &solidcraft_geom::Mesh, max_edge: f64, max_verts: usize) -> Option<solidcraft_geom::Mesh> {
        self.body?;
        crate::flat_subdivide::subdivide(source, self, max_edge, max_verts)
    }

    /// The exact surface of a mesh's face `f`.
    fn mesh_surface(&self, f: u32) -> Option<(&'a Brep, &'a scx_surface::Surface)> {
        let (b, id) = self.face(f as usize)?;
        Some((b, b.face(id)?.surface()))
    }

    /// The body's tolerance (mm): scx's resolution zone; the default zone for a body with no scx
    /// form.
    #[must_use]
    pub fn tolerance(&self) -> f64 {
        self.body.map_or(scx_num::units::Resolution::DEFAULT, Brep::resolution).zone().mm()
    }

    /// How many faces the body has.
    #[must_use]
    pub fn face_count(&self) -> usize {
        self.ids().faces.len()
    }

    /// The exact point on face `f`'s surface at its parameters `uv`; `None` past the body's faces
    /// or where the point is not finite.
    #[must_use]
    pub fn face_point(&self, f: usize, uv: [f64; 2]) -> Option<Vec3> {
        let (b, id) = self.face(f)?;
        let p = b.face(id)?.surface().point(Point2::new(uv[0], uv[1]));
        (p.x.is_finite() && p.y.is_finite() && p.z.is_finite()).then(|| v3(p))
    }

    /// Whether cylinder face `f`'s parameters put the angle round its axis in `v` and its axial
    /// coordinate in `u`: never for scx's cylinder (the angle is `u`). `None` when `f` is out of
    /// range or not a cylinder.
    #[must_use]
    pub fn cylinder_angle_in_v(&self, f: usize) -> Option<bool> {
        let (b, id) = self.face(f)?;
        matches!(b.face(id)?.surface(), scx_surface::Surface::Cylinder(_)).then_some(false)
    }

    /// The axial extent of cylinder face `f` along its axis from its frame's origin: the face's
    /// certified range along the axis (`scx_bodyq::face_range_along`), within `tolerance` when
    /// that range is no wider than the face's box says plus `tolerance`. `None` when `f` is out of
    /// range, not a cylinder, `tolerance` is not finite and positive, or the face has no axial
    /// height.
    #[must_use]
    pub fn cylinder_axial_extent(&self, f: usize, tolerance: f64) -> Option<AxialExtent> {
        if !(tolerance.is_finite() && tolerance > 0.0) {
            return None;
        }
        let (b, id) = self.face(f)?;
        let face = b.face(id)?;
        let scx_surface::Surface::Cylinder(c) = face.surface() else { return None };
        let frame = c.frame();
        let axis = *frame.z();
        let origin = frame.origin();
        let at = axis.x * origin.x + axis.y * origin.y + axis.z * origin.z;
        let range = scx_bodyq::face_range_along(face, axis).ok()?;
        let [lo, hi] = [range.lo - at, range.hi - at];
        if !(lo.is_finite() && hi.is_finite() && lo < hi) {
            return None;
        }
        let within_tolerance = face.bounding_box().is_some_and(|bx| {
            let seen = scx_bodyq::box_along(bx, axis);
            seen.lo - range.lo <= tolerance && range.hi - seen.hi <= tolerance
        });
        Some(AxialExtent { range: [lo, hi], within_tolerance })
    }

    /// The parameters on face `f` of `p`, a point within `accept` mm of its surface.
    #[must_use]
    pub fn face_uv(&self, f: usize, p: Vec3, accept: f64) -> Option<[f64; 2]> {
        let (b, id) = self.face(f)?;
        let foot = scx_bodyq::face_uv(b, id, p3(p), &mut budget(), &self.stop).ok()?;
        (foot.gap.mm() <= accept).then_some([foot.uv.x, foot.uv.y])
    }

    /// The box face `f` reaches in the parameters of [`Self::face_point`], `[[u0, u1], [v0, v1]]`:
    /// scx's `uv_extent`, each side a point of the face's loops to 1e-12. Not [`FaceSurface::domain`],
    /// which only holds the face and can be many times wider (PF2716): points sampled from it can
    /// all miss the face. Where scx cannot prove that the loops bound the face from outside, it is
    /// that wider box, so ask [`Self::face_contains`] of a sampled point. `None` past the body's
    /// faces or where scx finds no box.
    #[must_use]
    pub fn face_domain(&self, f: usize) -> Option<[[f64; 2]; 2]> {
        let (b, id) = self.face(f)?;
        let d = b.face(id)?.uv_extent()?;
        Some([[d.x_min(), d.x_max()], [d.y_min(), d.y_max()]])
    }

    /// Face `f`'s unit normal at its parameters `uv`, out of the material.
    #[must_use]
    pub fn face_normal(&self, f: usize, uv: [f64; 2]) -> Option<Vec3> {
        let (b, id) = self.face(f)?;
        let uv = Point2::new(uv[0], uv[1]);
        let n = match scx_bodyq::outward_normal(b, id, uv) {
            // A sheet's face has air on both sides: its normal is its surface's own, its front
            // (as scx_bodyq::face_normal_at reads a sheet). A face solid on both sides has none.
            Err(scx_bodyq::BodyqError::Refused(scx_bodyq::BodyqRefusal::NoMaterialSide { .. })) => {
                let face = b.face(id)?;
                let solid = |side| face.shell(side).region().is_solid();
                if solid(scx_brep::FaceSide::Front) || solid(scx_brep::FaceSide::Back) {
                    return None;
                }
                face.surface().normal(uv, [scx_nurbs::Approach::Above; 2])?.as_vec()
            }
            out => out.ok()??,
        };
        let len = n.length();
        (len.is_finite() && len > 0.0).then(|| d3(n / len))
    }

    /// Whether `p` lies on face `f`: on it as scx reads it (within coincidence), or within
    /// `accept` mm of its surface inside its loops or on one of its edges
    /// (`scx_bodyq::point_on_face`, the pin's `point_on_face`: a foot a rounding error outside
    /// a seam's boundary is on the face by that edge, sc-911 G35a [130]).
    #[must_use]
    pub fn face_contains(&self, f: usize, p: Vec3, accept: f64) -> bool {
        let Some((b, id)) = self.face(f) else { return false };
        if scx_bodyq::face_contains(b, id, p3(p), &mut budget(), &self.stop).unwrap_or(false) {
            return true;
        }
        on_face_within(b, id, p, accept, &self.stop).is_some()
    }

    /// The faces `p` lies on, nearest first, each with how far `p` is from it.
    #[must_use]
    pub fn faces_at(&self, p: Vec3, accept: f64) -> Vec<(f64, usize)> {
        let Some(b) = self.body else { return Vec::new() };
        let mut out: Vec<(f64, usize)> = scx_bodyq::faces_at(b, p3(p), &mut budget(), &self.stop)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(d, f)| Some((d.mm(), self.ids().face_index(f)?)))
            .collect();
        // A face within `accept` that scx's coincidence leaves out.
        for (i, _) in self.ids().faces.iter().enumerate() {
            if out.iter().any(|&(_, f)| f == i) {
                continue;
            }
            let Some((b, id)) = self.face(i) else { continue };
            // On the face (scx's point_on_face), at the gap scx measures to its foot.
            if on_face_within(b, id, p, accept, &self.stop).is_some()
                && let Ok(foot) = scx_bodyq::face_uv(b, id, p3(p), &mut budget(), &self.stop)
            {
                out.push((foot.gap.mm(), i));
            }
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        out
    }

    /// The faces that face against the curves `samples` lie on, ascending: each sample a point on a
    /// curve and its direction there, a face through it meant to face along that direction crossed
    /// with `normal`. `accept` is not needed: scx reads the samples within coincidence.
    #[must_use]
    pub fn faces_against(&self, normal: Vec3, samples: &[(Vec3, Vec3)], _accept: f64) -> Vec<usize> {
        let Some(b) = self.body else { return Vec::new() };
        let samples: Vec<(Point3, XVec3)> = samples.iter().map(|&(p, d)| (p3(p), XVec3::new(d.x, d.y, d.z))).collect();
        let n = XVec3::new(normal.x, normal.y, normal.z);
        let mut out: Vec<usize> = scx_bodyq::faces_against(b, n, &samples, &mut budget(), &self.stop)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|f| self.ids().face_index(f))
            .collect();
        out.sort_unstable();
        out
    }

    /// Where the ray from `o` along `d` meets the faces ahead of `o`, further than `accept` (a
    /// meeting nearer than that is the face the ray starts on) and no further than `reach`
    /// (`f64::INFINITY` for the whole ray): each meeting's distance, face and point, nearest first.
    /// A `reach` no further than `accept` holds no meeting. scx meets every kind of face exactly
    /// (a certified pick), so a face is left untested only where scx cannot decide the ray there.
    ///
    /// # Errors
    /// The index of a face scx could not decide the ray against (`RayUndecided`).
    pub fn ray(&self, o: Vec3, d: Vec3, accept: f64, reach: f64) -> Result<Vec<(f64, usize, Vec3)>, usize> {
        match self.ray_known(o, d, accept, reach) {
            (_, Some(face)) => Err(face),
            (hits, None) => Ok(hits),
        }
    }

    /// As [`Query::ray`]: the meetings, and the face scx could not decide the ray against
    /// (`BodyqUnsupported::RayUndecided`), untested, with no meetings claimed.
    #[must_use]
    pub fn ray_known(&self, o: Vec3, d: Vec3, accept: f64, reach: f64) -> (Vec<(f64, usize, Vec3)>, Option<usize>) {
        let Some(b) = self.body else { return (Vec::new(), None) };
        let dir = XVec3::new(d.x, d.y, d.z);
        let len = dir.length();
        // No distance lies past `accept` and within `reach` (a NaN bound holds none either).
        if !(len.is_finite() && len > 0.0) || reach.is_nan() || accept.is_nan() || reach <= accept {
            return (Vec::new(), None);
        }
        let aperture = Length::from_mm(accept.max(b.resolution().zone().mm()));
        let picked = match scx_bodyq::pick(b, p3(o), dir / len, EntityKind::Face, aperture, &mut budget(), &self.stop) {
            Ok(picked) => picked,
            // A face the certified pick could not decide is untested (sc-911 G9), not "nothing
            // in reach".
            Err(scx_bodyq::BodyqError::Unsupported(scx_bodyq::BodyqUnsupported::RayUndecided { at: Entity::Face(f) })) => {
                return (Vec::new(), self.ids().face_index(f));
            }
            Err(_) => return (Vec::new(), None),
        };
        let mut hits: Vec<(f64, usize, Vec3)> = picked
            .into_iter()
            .filter(|p| p.distance <= aperture.mm() && p.depth > accept && p.depth <= reach)
            .filter_map(|p| match p.entity {
                Entity::Face(f) => Some((p.depth, self.ids().face_index(f)?, v3(p.at))),
                _ => None,
            })
            .collect();
        hits.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        (hits, None)
    }

    /// The ray along a wall segment, answered as far as it can be (main's `ray_known_in_segment`,
    /// #33954, certified enclosures where the kernel has them): scx's pick already certifies
    /// every face kind or leaves it untested, so this is [`Query::ray_known`].
    #[must_use]
    pub fn ray_known_in_segment(&self, o: Vec3, d: Vec3, accept: f64, reach: f64) -> (Vec<(f64, usize, Vec3)>, Option<usize>) {
        self.ray_known(o, d, accept, reach)
    }

    /// The nearest point found on the body's analytic faces (plane, cylinder, cone, sphere,
    /// torus) strictly inside the ball about `center` of `radius` mm, as `(distance, face,
    /// point)`, and the faces left untested: every other face whose box comes within the ball,
    /// and an analytic one scx could not read. Each analytic face's point is scx's nearest point
    /// of it (`scx_bodyq::closest_to_point`): its surface's foot inside it, else its boundary's
    /// nearest point, an upper bound either way. `accept` is not needed: scx's distances are
    /// exact. A body with no scx form, or a ball that is no number, has none and leaves nothing
    /// untested.
    #[must_use]
    pub fn closest_in_ball_known(&self, center: Vec3, radius: f64, accept: f64) -> (Option<(f64, usize, Vec3)>, Vec<usize>) {
        let _ = accept;
        let Some(b) = self.body else { return (None, Vec::new()) };
        if !(center.is_finite() && radius.is_finite() && radius > 0.0) {
            return (None, Vec::new());
        }
        let c = p3(center);
        let mut best: Option<(f64, usize, Vec3)> = None;
        let mut untested = Vec::new();
        for (i, &id) in self.ids().faces.iter().enumerate() {
            let Some(face) = b.face(id) else { continue };
            // A face whose box stays out of the ball has no point in it.
            if let Some(bx) = face.bounding_box() {
                let gap = |lo: f64, hi: f64, x: f64| (lo - x).max(x - hi).max(0.0);
                let (dx, dy, dz) = (gap(bx.x_min(), bx.x_max(), c.x), gap(bx.y_min(), bx.y_max(), c.y), gap(bx.z_min(), bx.z_max(), c.z));
                if dx * dx + dy * dy + dz * dz >= radius * radius {
                    continue;
                }
            }
            let analytic = matches!(
                face.surface(),
                scx_surface::Surface::Plane(_)
                    | scx_surface::Surface::Cylinder(_)
                    | scx_surface::Surface::Cone(_)
                    | scx_surface::Surface::Sphere(_)
                    | scx_surface::Surface::Torus(_)
            );
            if !analytic {
                untested.push(i);
                continue;
            }
            match scx_bodyq::closest_to_point(b, &[id], &[], c, &mut budget(), &self.stop) {
                Ok(Some(near)) => {
                    let d = near.distance.mm();
                    if d < radius && best.is_none_or(|(x, ..)| d < x) {
                        best = Some((d, i, v3(near.point)));
                    }
                }
                Ok(None) => {}
                Err(_) => untested.push(i),
            }
        }
        (best, untested)
    }
}

/// A body face's exact surface: the point of it nearest a given point (scx-bodyq's).
#[derive(Debug)]
pub struct FaceSurface<'a> {
    form: scx_bodyq::FaceSurface<'a>,
}

impl<'a> FaceSurface<'a> {
    /// Face `face` (its index in id order) of `body`'s surface.
    ///
    /// # Errors
    /// scx's refusal: a face the body does not have, a face whose uv region cannot be boxed.
    pub fn of(body: &'a Brep, face: usize) -> Result<FaceSurface<'a>, QueryRefused> {
        let id = body.faces().nth(face).map(|f| f.id()).ok_or_else(|| QueryRefused(format!("no face {face}")))?;
        scx_bodyq::face_surface(body, id).map(|form| FaceSurface { form }).map_err(|e| QueryRefused(format!("{e:?}")))
    }

    /// The face's parameter box, `[[u0, u1], [v0, v1]]`, in its own (u, v).
    #[must_use]
    pub fn domain(&self) -> [[f64; 2]; 2] {
        let d = self.form.domain();
        [[d.min().x, d.max().x], [d.min().y, d.max().y]]
    }

    /// The point of the face's surface nearest `p`, from the guess `guess` (the face's (u, v)),
    /// within the face's parameter box.
    ///
    /// # Errors
    /// scx's refusal: a point not finite, an inversion it does not take, its budget spent.
    pub fn closest_point(&self, p: [f64; 3], guess: [f64; 2]) -> Result<SurfacePoint, QueryRefused> {
        let stop = crate::scx::call_stop();
        let c = self
            .form
            .closest_point(Point3::new(p[0], p[1], p[2]), Some(Point2::new(guess[0], guess[1])), &mut budget(), &stop)
            .map_err(|e| QueryRefused(format!("{e:?}")))?;
        Ok(SurfacePoint { uv: [c.uv.x, c.uv.y], point: [c.point.x, c.point.y, c.point.z], distance: c.distance.mm() })
    }
}

/// The points of face `face`'s surface nearest each of `points` (each searched from the middle of
/// the face's parameter box), `None` for one scx's search does not answer.
///
/// # Errors
/// [`QueryRefused`] for a mesh body, a face past the body's faces, or a face whose surface scx
/// cannot box.
pub fn face_surface_points(body: &crate::Body, face: usize, points: &[[f64; 3]]) -> Result<Vec<Option<[f64; 3]>>, QueryRefused> {
    let brep = body.scx().map_err(|e| QueryRefused(format!("face surface points: {e}")))?;
    let surface = FaceSurface::of(brep, face)?;
    let [[u0, u1], [v0, v1]] = surface.domain();
    let mid = [0.5 * (u0 + u1), 0.5 * (v0 + v1)];
    Ok(points.iter().map(|&p| surface.closest_point(p, mid).ok().map(|c| c.point)).collect())
}

impl crate::Body {
    /// The points of face `face`'s exact surface nearest each of `points` ([`face_surface_points`]).
    ///
    /// # Errors
    /// [`crate::KernelError::Invalid`] for a face past the body's; scx's refusal of the face's
    /// surface; a mesh body.
    pub fn face_surface_points(&self, face: usize, points: &[[f64; 3]]) -> crate::Result<Vec<Option<[f64; 3]>>> {
        if face >= self.face_count() {
            return Err(crate::KernelError::Invalid(format!("face surface points: face {face} is past the body's faces")));
        }
        face_surface_points(self, face, points).map_err(|e| crate::KernelError::Failed(e.0))
    }
}

/// Whether face `face` (its index in id order) of `body` has a parameter form that turns its
/// normal against the face's own.
///
/// # Errors
///
/// Always, not ported: scx holds no parameter form apart from a face's surface, so the
/// question has no scx answer; a caller asking it wants what the form turns, which scx would
/// give as the face's sense on its surface.
pub fn face_form_turns(_body: &Brep, _face: usize) -> Result<Option<bool>, QueryRefused> {
    Err(QueryRefused(
        super::unported(crate::scx::gaps::Gap::Helper, "face_form_turns: scx holds no parameter form apart from a face's surface").to_string(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_answers_its_queries() {
        let b = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 3.0, 4.0)).unwrap();
        let q = Query::of(&b);
        assert!(!q.faces_at(Vec3::new(1.0, 1.0, 4.0), 1e-6).is_empty());
        let hits = q.ray(Vec3::new(1.0, 1.0, 10.0), Vec3::new(0.0, 0.0, -1.0), 1e-6, f64::INFINITY).unwrap();
        assert_eq!(hits.len(), 2, "{hits:?}");
        assert!((hits[0].0 - 6.0).abs() < 1e-9);
        for e in 0..12 {
            assert!(q.edge_is_line(e));
            assert_eq!(q.edge_faces(e).len(), 2);
        }
    }

    /// Every edge sampled by one sampler is sampled as it alone is, on a loft whose wall is NURBS.
    #[test]
    fn all_edge_points_are_each_edges_own() {
        let at = |z: f64| solidcraft_values::Plane { origin: Vec3::new(0.0, 0.0, z), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 1.0, 0.0) };
        let square = solidcraft_values::Loop2::polygon(
            &[[-12.0, -12.0], [12.0, -12.0], [12.0, 12.0], [-12.0, 12.0]].map(|[x, y]| solidcraft_values::Vec2::new(x, y)),
        );
        let b =
            crate::loft(&[(at(0.0), solidcraft_values::Loop2::circle(solidcraft_values::Vec2::new(0.0, 0.0), 10.0)), (at(30.0), square)]).unwrap();
        let q = Query::of(&b);
        assert!(b.scx().unwrap().faces().any(|f| matches!(f.surface(), scx_surface::Surface::Nurbs(_))));
        for sag in [0.05, 0.5] {
            let all = q.all_edge_points(sag);
            assert_eq!(all.len(), b.ids().unwrap().edges.len());
            assert!(all.iter().any(Option::is_some));
            for (e, pts) in all.iter().enumerate() {
                assert_eq!(*pts, q.edge_points(e, sag), "edge {e} at sag {sag}");
            }
        }
    }
}
