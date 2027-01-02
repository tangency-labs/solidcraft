//! Not upstream: what the queries of a face with a detailed outline read of every one of its
//! vertices and edges, kept while the outline stays as it is.
//!
//! A boolean that cuts a face of thousands of edges meets it with thousands of faces of the
//! other body, and each of those pairs asks of it again whether its coordinates are within
//! bounds ([`super::p3::check_face_coordinates`]), which loops a point lies in
//! ([`super::p2::point_classify`]) and on which side of a plane its edges are
//! (`boolean::topology_intersector::coincident_strip`). Each answer walked the whole outline.
//! (Which of its vertices and edges a curve comes near is kept by the pair's own
//! [`super::p2::FaceBoundaryIndex`].)
//!
//! An outline is kept while [`FaceTopologyStamps::matches_boundary`] holds: any mutable
//! access of the loops' uses, the edges or the vertices drops it. A write to the face's own
//! record does not, because a classification clears and restores the owner of the face's
//! surface each time: nothing here is read from the surface, and the face use the loops hang
//! on is compared. It is made at the second question under the same stamps, so a body
//! written to between any two questions costs no more than before.
//!
//! Gated on [`Kernel::memoize_curve_caches`]; it never changes a result, only speed.

use std::any::Any;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, OnceLock};

use super::p2::{face_vertices, FaceClassifyIndex, FaceVertexIndex};
use crate::topology::{edge, Brep, EdgeId, FaceId, FaceTopologyStamps, FaceuseId, VertexId};
use crate::Kernel;

/// The fewest edges of a face whose outline is kept: a shorter one is walked as fast.
const LEAST_EDGES: usize = 32;
/// The most B-reps outlines are kept of; the oldest goes first.
const MOST_BREPS: usize = 8;
/// The most faces noted of one B-rep; cleared on overflow so memory stays bounded.
const MOST_FACES: usize = 1 << 15;

/// The outline of one face.
pub(crate) struct FaceOutline {
    face: FaceId,
    vertices: FaceVertexIndex,
    /// The face's edges, in its order.
    edges: Vec<EdgeId>,
    /// Where in `edges` the edges that start or end at each vertex are ([`Self::edges_at`]).
    by_end: OnceLock<Option<HashMap<VertexId, Vec<usize>>>>,
    /// Whether every vertex and edge box was read and is within the coordinate bound
    /// ([`super::p3::check_face_coordinates`]).
    within_bound: bool,
    /// The indices for point classifications by all loops and by the outer loop alone.
    by_loops: [OnceLock<Option<FaceClassifyIndex>>; 2],
}

impl FaceOutline {
    /// The outline of face `f` with edges `edges`; `None` when its vertices cannot be read
    /// (each query then walks the face itself, and fails as it would).
    fn new(k: &Kernel, b: &Brep, f: FaceId, edges: Vec<EdgeId>) -> Option<Self> {
        let vertices = face_vertices(b, f, false, None).ok()?;
        Some(Self {
            face: f,
            within_bound: super::p3::outline_within_coordinate_bound(k, b, &vertices, &edges)
                == Some(true),
            vertices: FaceVertexIndex::new(b, f)?,
            edges,
            by_end: OnceLock::new(),
            by_loops: [OnceLock::new(), OnceLock::new()],
        })
    }

    /// Whether every vertex and edge box is within the coordinate bound; `false` too where one
    /// could not be read or its box was cancelled, so a caller then looks at them itself.
    pub(crate) fn within_bound(&self) -> bool {
        self.within_bound
    }

    /// The face's edges, in its order.
    pub(crate) fn edges(&self) -> &[EdgeId] {
        &self.edges
    }

    /// The edges of the face that are `own` or start or end at one of `vertices`, in its order,
    /// told from a table made at the first question; `b` is the B-rep the outline was asked of.
    /// `None` when the ends of an edge cannot be read.
    pub(crate) fn edges_at(
        &self,
        b: &Brep,
        own: EdgeId,
        vertices: &[VertexId],
    ) -> Option<Vec<EdgeId>> {
        let by_end = self.by_end.get_or_init(|| {
            let mut by_end: HashMap<VertexId, Vec<usize>> = HashMap::new();
            for (at, &e) in self.edges.iter().enumerate() {
                let (start, end) = edge::start_end_vertices(b, e).ok()?;
                for v in start.into_iter().chain(end) {
                    by_end.entry(v).or_default().push(at);
                }
            }
            Some(by_end)
        });
        let by_end = by_end.as_ref()?;
        let mut at: Vec<usize> = vertices
            .iter()
            .filter_map(|v| by_end.get(v))
            .flatten()
            .copied()
            .collect();
        // (an edge of the face has its ends among its own; one that has not is looked for)
        if !at.iter().any(|&i| self.edges.get(i) == Some(&own)) {
            at.extend(self.edges.iter().position(|&e| e == own));
        }
        at.sort_unstable();
        at.dedup();
        Some(
            at.iter()
                .filter_map(|&i| self.edges.get(i))
                .copied()
                .collect(),
        )
    }

    /// The search over the face's vertices.
    pub(crate) fn vertex_index(&self) -> &FaceVertexIndex {
        &self.vertices
    }

    /// The index of the face for point classifications by all its loops, or by its outer
    /// loop alone, made at the first question; `b` is the B-rep the outline was asked of.
    pub(crate) fn by_loops(
        &self,
        k: &Kernel,
        b: &Brep,
        outer_only: bool,
    ) -> Option<&FaceClassifyIndex> {
        let [all, outer] = &self.by_loops;
        if outer_only { outer } else { all }
            .get_or_init(|| FaceClassifyIndex::new(k, b, self.face, outer_only))
            .as_ref()
    }
}

enum Kept {
    /// Asked for once.
    Seen,
    /// A face with too few edges, or one that cannot be read.
    Plain,
    Outline(Arc<FaceOutline>),
}

struct OfBrep {
    stamps: FaceTopologyStamps,
    faces: HashMap<FaceId, (Option<FaceuseId>, Kept)>,
}

/// The outlines kept, by B-rep (see the module docs).
#[derive(Default)]
pub(crate) struct FaceOutlineMemo {
    breps: VecDeque<OfBrep>,
}

impl FaceOutlineMemo {
    /// The memo in the kernel's `slot`, whose type the kernel's layer cannot name; made empty
    /// where the kernel holds none yet.
    fn of(slot: &mut Option<Box<dyn Any + Send>>) -> Option<&mut Self> {
        slot.get_or_insert_with(|| Box::new(Self::default()))
            .downcast_mut()
    }

    /// The faces noted of `b` as it is: none after a write to its boundary.
    fn faces(&mut self, b: &Brep) -> Option<&mut HashMap<FaceId, (Option<FaceuseId>, Kept)>> {
        let at = self.breps.iter().position(|kept| kept.stamps.is_of(b));
        if at.is_none() {
            if self.breps.len() >= MOST_BREPS {
                self.breps.pop_front();
            }
            self.breps.push_back(OfBrep {
                stamps: b.face_topology_stamps(),
                faces: HashMap::new(),
            });
        }
        let kept = match at {
            Some(at) => self.breps.get_mut(at)?,
            None => self.breps.back_mut()?,
        };
        if !kept.stamps.matches_boundary(b) {
            kept.faces.clear();
            kept.stamps = b.face_topology_stamps();
        } else if kept.faces.len() > MOST_FACES {
            kept.faces.clear();
        }
        Some(&mut kept.faces)
    }
}

/// The outline of face `f` of `b` as it is, when it is worth keeping and was asked for
/// before under the same stamps; `None` leaves the query to walk the face itself.
pub(crate) fn outline(k: &Kernel, b: &Brep, f: FaceId) -> Option<Arc<FaceOutline>> {
    if !k.memoize_curve_caches || b.edges().len() < LEAST_EDGES {
        return None;
    }
    let faceuse = b.face(f).ok()?.faceuse;
    {
        let mut slot = k.caches.face_outline_memo.try_borrow_mut().ok()?;
        let faces = FaceOutlineMemo::of(&mut slot)?.faces(b)?;
        match faces.get(&f) {
            Some((fu, kept)) if *fu == faceuse => match kept {
                Kept::Outline(outline) => return Some(Arc::clone(outline)),
                Kept::Plain => return None,
                Kept::Seen => {}
            },
            _ => {
                faces.insert(f, (faceuse, Kept::Seen));
                return None;
            }
        }
    }
    let outline = crate::topology::topology_traverser::face_edges(b, f)
        .ok()
        .filter(|edges| edges.len() >= LEAST_EDGES)
        .and_then(|edges| FaceOutline::new(k, b, f, edges))
        .map(Arc::new);
    let mut slot = k.caches.face_outline_memo.try_borrow_mut().ok()?;
    let kept = outline.clone().map_or(Kept::Plain, Kept::Outline);
    FaceOutlineMemo::of(&mut slot)?
        .faces(b)?
        .insert(f, (faceuse, kept));
    outline
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::{face_vertices, outline};
    use crate::curve::curve::Curve;
    use crate::intersect::point_class::PointClassification;
    use crate::kernel::Kernel;
    use crate::math::{det, Point2, Point3, Vec3};
    use crate::primitive::api_curves::create_line_segment;
    use crate::primitive::api_trim_ops::create_planar_faces;
    use crate::query::face::p2::{point_classify, PointClassifyOptions};
    use crate::topology::edgeuse::p1::uv_trim_curve;
    use crate::topology::edgeuse::p3::get_or_create_uv_trim_curve;
    use crate::topology::face::p3::{face_intersect_breps, FaceBreps, FaceIntersectOptions};
    use crate::topology::{Brep, FaceId};
    use crate::EntityRef;

    fn planar_face(corners: &[Point3]) -> (Brep, FaceId) {
        let next = corners.iter().cycle().skip(1);
        let curves: Vec<Curve> = corners
            .iter()
            .zip(next)
            .map(|(&a, &b)| Curve::from(create_line_segment(a, b).unwrap()))
            .collect();
        let k = &mut Kernel::default();
        let mut b = create_planar_faces(k, &curves).unwrap();
        let f = b.faces().ids().next().unwrap();
        // (a face with a trim missing has no index of its loops)
        for eu in b.edgeuses().ids().collect::<Vec<_>>() {
            get_or_create_uv_trim_curve(k, &mut b, eu, false, false, true).unwrap();
        }
        (b, f)
    }

    /// The corners of an outline of `n` edges in the plane z = 0, in and out in turn, its teeth
    /// flatter from 96 edges on, so that a line across it meets a few of them whatever `n` is.
    fn teeth(n: u32) -> Vec<Point3> {
        let depth = f64::min(3.0, 288.0 / f64::from(n));
        (0..n)
            .map(|i| {
                let t = core::f64::consts::TAU * f64::from(i) / f64::from(n) + 0.01;
                let r = if i % 2 == 0 { 30.0 } else { 30.0 - depth };
                Vec3::new(r * det::cos(t), r * det::sin(t), 0.0)
            })
            .collect()
    }

    /// An outline is made at the second question, kept through a write to the face's own
    /// record, and not given after a write to an edge or a vertex. A short outline is not
    /// kept, nor any with the memos off.
    #[test]
    fn an_outline_is_kept_until_an_edge_or_a_vertex_is_written() {
        let k = Kernel::default();
        let (mut b, f) = planar_face(&teeth(64));
        assert!(outline(&k, &b, f).is_none(), "asked for once");
        let made = outline(&k, &b, f).unwrap();
        assert_eq!(made.edges().len(), 64);
        assert!(made.within_bound());
        let _ = b.face_mut(f).unwrap();
        let kept = outline(&k, &b, f).unwrap();
        assert!(std::sync::Arc::ptr_eq(&made, &kept));

        let edge = made.edges()[3];
        b.edge_mut(edge).unwrap().tolerance = 0.5;
        assert!(outline(&k, &b, f).is_none(), "an edge was written");
        assert!(outline(&k, &b, f).is_some());

        let vertex = face_vertices(&b, f, false, None).unwrap()[5];
        b.vertex_mut(vertex).unwrap().point = Point3::new(1e200, 0.0, 0.0);
        assert!(outline(&k, &b, f).is_none(), "a vertex was written");
        assert!(outline(&k, &b, f).is_none_or(|o| !o.within_bound()));

        let (short, g) = planar_face(&teeth(16));
        for _ in 0..3 {
            assert!(outline(&k, &short, g).is_none());
        }
        let k = Kernel {
            memoize_curve_caches: false,
            ..Kernel::default()
        };
        let (off, h) = planar_face(&teeth(64));
        for _ in 0..3 {
            assert!(outline(&k, &off, h).is_none());
        }
    }

    /// An outline made while an edge's box was cancelled does not vouch for the coordinates: the
    /// next check, not cancelled, still refuses the edge that is too large (#35333).
    #[test]
    fn an_outline_made_under_a_cancelled_token_does_not_hide_an_edge_that_is_too_large() {
        use crate::curve::crv_on_surf::CrvOnSurf;
        use crate::kernel::CancelToken;
        use crate::query::face::p3::check_face_coordinates;

        let mut k = Kernel::default();
        let (mut b, f) = planar_face(&teeth(64));
        // a line on the face's plane, whose box takes a solve, which asks for cancellation
        let line = create_line_segment(Point3::new(0.1, 0.1, 0.0), Point3::new(1.0, 1.2e154, 0.0));
        let plane = b.face(f).unwrap().surface.as_ref().unwrap();
        let plane = plane.clone_for_evaluation().unwrap();
        let far = CrvOnSurf::new(&k, Curve::from(line.unwrap()), plane, None, 3).unwrap();
        let far = Curve::from(far);
        let e = b.edges().ids().next().unwrap();
        let edge = b.edge_mut(e).unwrap();
        edge.interval = far.natural_interval();
        edge.curve = Some(far);

        let stopped = CancelToken::new();
        stopped.cancel();
        k.cancel = Some(stopped);
        for _ in 0..3 {
            // (a cancelled box is passed over: the query that follows is cancelled itself)
            check_face_coordinates(&k, &b, f, "test").unwrap();
        }

        k.cancel = Some(CancelToken::new());
        for _ in 0..2 {
            let refused = check_face_coordinates(&k, &b, f, "test");
            assert!(format!("{refused:?}").contains("1e150"), "{refused:?}");
        }
        assert!(!outline(&k, &b, f).unwrap().within_bound());
    }

    /// A point of a face with a kept outline is classified as with every edge looked at, and
    /// looks at a few of them only, however many the face has.
    #[test]
    fn a_point_asks_the_edges_of_a_kept_outline_near_it_only() {
        for n in [64, 1024] {
            let (mut b, f) = planar_face(&teeth(n));
            // points on the corners and edges, and a grid over the face and its surroundings
            let domain = b.face(f).unwrap().uv_domain;
            let mut points = Vec::new();
            for eu in b.edgeuses().ids().step_by(n as usize / 16) {
                let edge = b.edge(b.edgeuse(eu).unwrap().edge.unwrap()).unwrap();
                let trim = uv_trim_curve(&b, eu).unwrap().0.unwrap();
                for t in [0.0, 0.3] {
                    let t = edge.interval.min() + t * (edge.interval.max() - edge.interval.min());
                    let on = trim.evaluate_point(&Kernel::default(), t).unwrap();
                    points.push(Point2::new(on.x, on.y));
                }
            }
            for i in 0..=12_u32 {
                for j in 0..=12_u32 {
                    let part = |i: u32| (f64::from(i) + 0.01) / 12.5;
                    let size = domain.max() - domain.min();
                    points.push(domain.min() + Point2::new(size.x * part(i), size.y * part(j)));
                }
            }
            let mut classify = |k: &Kernel, uv: Point2| {
                k.work_counters.reset();
                let mut pc = PointClassification::<EntityRef>::new(1e-6);
                let opts = PointClassifyOptions::default();
                let r = point_classify(k, &mut b, f, uv, &mut pc, opts);
                let looked_at = k.work_counters.loop_walk_candidates();
                (format!("{r:?} {pc:?}"), looked_at)
            };
            let kept = Kernel::default();
            let whole = Kernel {
                memoize_curve_caches: false,
                ..Kernel::default()
            };
            // (the first question only notes the face)
            classify(&kept, points[0]);
            let mut most = 0;
            let mut classes = std::collections::BTreeSet::new();
            for &uv in &points {
                let (near, looked_at) = classify(&kept, uv);
                assert_eq!(near, classify(&whole, uv).0, "{n} edges at {uv:?}");
                assert!(looked_at <= 64, "{n} edges at {uv:?}: {looked_at}");
                most = most.max(looked_at);
                for class in ["Unknown", "Vertex", "Edge", "Face"] {
                    if near.contains(&format!("point_class: {class}")) {
                        classes.insert(class);
                    }
                }
            }
            assert_eq!(classes.len(), 4, "{n} edges: {classes:?}");
            assert!(most > 0, "{n} edges: the walk is counted");
        }
    }

    /// A long outline met by one face after another gives the curves and classes it gives
    /// with every vertex and edge looked at: by faces across it, through one of its corners
    /// exactly, within a tolerance of one and just past it, and along one of its edges.
    #[test]
    fn faces_meet_a_kept_outline_as_they_meet_the_whole_one() {
        let corners = teeth(96);
        let mut lines = Vec::new();
        for i in 0..12_usize {
            let (p, q, far) = (corners[i], corners[i + 1], corners[i + 47]);
            let n = Vec3::new(p.y - far.y, far.x - p.x, 0.0);
            let n = n * (1.0 / n.length());
            for off in [0.0, 4e-6, -4e-6, 1e-4, 0.4] {
                lines.push((p + n * off, far + n * off));
            }
            lines.push((p, q));
            // (along an axis the box of the cut is as thin as the cut)
            for off in [0.0, 4e-6, -4e-6, 1e-4] {
                let y = p.y + off;
                lines.push((Point3::new(-32.0, y, 0.0), Point3::new(32.0, y, 0.0)));
            }
        }
        let meet = |memoize: bool| {
            let k = Kernel {
                memoize_curve_caches: memoize,
                ..Kernel::default()
            };
            let (mut b, f) = planar_face(&corners);
            let mut out = Vec::new();
            for &(p, q) in &lines {
                let run = (q - p) * (10.0 / (q - p).length());
                let (from, to) = (p - run, q + run);
                let up = Vec3::new(0.0, 0.0, 5.0);
                let (mut wall, g) = planar_face(&[from - up, to - up, to + up, from + up]);
                let options = FaceIntersectOptions {
                    want_this_classes: true,
                    want_other_classes: true,
                    want_points: true,
                    ..FaceIntersectOptions::default()
                };
                let met = face_intersect_breps(
                    &k,
                    FaceBreps::Two(&mut b, &mut wall),
                    f,
                    g,
                    1e-5,
                    20.0,
                    &options,
                )
                .unwrap();
                out.push(format!("{met:?}"));
            }
            (out, outline(&k, &b, f).is_some())
        };
        let ((kept, used), (whole, none)) = (meet(true), meet(false));
        assert!(
            used && !none,
            "the outline was kept and the reference made none"
        );
        for (line, (a, b)) in lines.iter().zip(kept.iter().zip(&whole)) {
            assert_eq!(a, b, "at {line:?}");
        }
        assert!(kept.iter().any(|m| m.contains("Vertex")));
        assert!(kept.iter().any(|m| m.contains("Edge")));
    }
}
