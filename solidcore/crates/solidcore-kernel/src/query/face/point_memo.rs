//! Not upstream (tangency-labs/solidcraft#35333): the box searches of the faces a kernel
//! classifies points on, kept from one point to the next.
//!
//! A point classification asks every inner loop of its face whether the point can lie in it or
//! on it. A plate with 1,000 holes that gets 1,000 more is asked for every rim of the new holes,
//! so the time grew with the square. [`FacePointCache`] finds the loops and vertices near a
//! point by a box search, and most callers have no place of their own to keep one.
//!
//! An entry answers only while no loop, edge, vertex or trim of its B-rep was written since it
//! was made ([`FaceTopologyStamps::matches_boundary_of`]), and it finds every loop the direct scan
//! would walk, in the same order. So it never changes a result, only speed. Gated on
//! [`Kernel::memoize_curve_caches`].

use std::collections::VecDeque;
use std::ops::ControlFlow;
use std::sync::Arc;

use super::p2::FacePointCache;
use crate::error::Result;
use crate::topology::{Brep, FaceId, FaceTopologyStamps, FaceuseId};
use crate::Kernel;

/// Fewest loops a face has for its box searches to be kept: a direct scan of fewer is as fast.
const FEWEST_LOOPS: usize = 16;

/// Most faces kept at once (a plate's two sides and what lies beside them); the oldest goes.
const MOST_FACES: usize = 8;

/// The faces whose box searches are kept.
#[derive(Default)]
pub(crate) struct FacePointMemo {
    kept: VecDeque<KeptFace>,
    /// Points on a face with many loops that kept searches answered for, and that the caller
    /// scanned the face for: counts for tests and tracing.
    searched: u64,
    scanned: u64,
}

struct KeptFace {
    face: FaceId,
    faceuse: Option<FaceuseId>,
    /// The B-rep as the face was first asked for: only equal stamps are the same B-rep.
    stamps: FaceTopologyStamps,
    searches: Searches,
    /// Whether the coordinates of its vertices and edges passed [`check_face_coordinates`].
    coordinates_checked: bool,
}

/// Building the searches costs about as much as one direct scan, so they are made when a face is
/// asked for a second time on the same B-rep.
enum Searches {
    AskedOnce,
    Built(Arc<FacePointCache>),
    /// They cannot be made for this face: it is scanned directly.
    Unavailable,
}

impl std::fmt::Debug for FacePointMemo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "FacePointMemo({} faces, {} points searched, {} scanned)",
            self.kept.len(),
            self.searched,
            self.scanned
        )
    }
}

impl FacePointMemo {
    fn position(&self, b: &Brep, face: FaceId) -> Option<usize> {
        self.kept.iter().position(|kept| {
            kept.face == face && kept.stamps.matches_boundary_of(b, face, kept.faceuse)
        })
    }

    fn of(&mut self, b: &Brep, face: FaceId) -> Option<&mut KeptFace> {
        let at = self.position(b, face)?;
        self.kept.get_mut(at)
    }

    fn keep(&mut self, b: &Brep, face: FaceId, searches: Searches) {
        // (an entry of an earlier state of this B-rep never answers again)
        self.kept
            .retain(|kept| !kept.stamps.is_of(b) || kept.stamps.matches_boundary(b));
        if self.kept.len() >= MOST_FACES {
            self.kept.pop_front();
        }
        self.kept.push_back(KeptFace {
            face,
            faceuse: b.face(face).ok().and_then(|f| f.faceuse),
            stamps: b.face_topology_stamps(),
            searches,
            coordinates_checked: false,
        });
    }
}

/// `f` on the kernel's [`FacePointMemo`], made empty where the kernel holds none yet. The memo is
/// borrowed while `f` runs, so `f` computes nothing on the kernel.
fn with_memo<R>(k: &Kernel, f: impl FnOnce(&mut FacePointMemo) -> R) -> R {
    let mut slot = k.caches.face_point_memo.borrow_mut();
    if !slot.as_ref().is_some_and(|m| m.is::<FacePointMemo>()) {
        *slot = Some(Box::new(FacePointMemo::default()));
    }
    let mut fresh = FacePointMemo::default();
    let memo = slot
        .as_mut()
        .and_then(|m| m.downcast_mut::<FacePointMemo>())
        .unwrap_or(&mut fresh);
    f(memo)
}

/// The box searches of `face` as `b` is now, or `None` where the caller scans the face directly:
/// it has few loops, this is the first point asked on it, or they cannot be made.
pub(crate) fn searches(k: &Kernel, b: &Brep, face: FaceId) -> Option<Arc<FacePointCache>> {
    if !k.memoize_curve_caches {
        return None;
    }
    let loops = b.faceuse(b.face(face).ok()?.faceuse?).ok()?.loopuses.len();
    if loops < FEWEST_LOOPS {
        return None;
    }
    let found = kept_or_built(k, b, face);
    with_memo(k, |memo| {
        let count = if found.is_some() {
            &mut memo.searched
        } else {
            &mut memo.scanned
        };
        *count = count.saturating_add(1);
    });
    found
}

fn kept_or_built(k: &Kernel, b: &Brep, face: FaceId) -> Option<Arc<FacePointCache>> {
    let kept = with_memo(k, |memo| {
        let Some(at) = memo.position(b, face) else {
            memo.keep(b, face, Searches::AskedOnce);
            return ControlFlow::Break(None);
        };
        match memo.kept.get(at).map(|kept| &kept.searches) {
            Some(Searches::Built(built)) => ControlFlow::Break(Some(Arc::clone(built))),
            Some(Searches::AskedOnce) => ControlFlow::Continue(()),
            Some(Searches::Unavailable) | None => ControlFlow::Break(None),
        }
    });
    if let ControlFlow::Break(answer) = kept {
        return answer;
    }
    // (the memo is not borrowed while they are made)
    let built = FacePointCache::of_loops_and_vertices(k, b, face).map(Arc::new);
    with_memo(k, |memo| {
        if let Some(at) = memo.position(b, face) {
            if let Some(kept) = memo.kept.get_mut(at) {
                kept.searches = built
                    .as_ref()
                    .map_or(Searches::Unavailable, |c| Searches::Built(Arc::clone(c)));
            }
        }
    });
    built
}

/// [`super::p3::check_face_coordinates`], which walks the vertices and edges of `face` only once
/// while a kept entry of it answers; its surface is checked every time. A walk that could not
/// box every edge (one failed, or was cancelled) proves nothing and is done again.
///
/// # Errors
///
/// Those of [`super::p3::check_face_coordinates`].
pub(super) fn check_face_coordinates(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    operation: &'static str,
) -> Result<()> {
    if !k.memoize_curve_caches {
        return super::p3::check_face_coordinates(k, b, face, operation);
    }
    let checked = with_memo(k, |memo| {
        memo.of(b, face)
            .is_some_and(|kept| kept.coordinates_checked)
    });
    if !checked && super::p3::check_boundary_coordinates(k, b, face, operation)? {
        with_memo(k, |memo| {
            if let Some(kept) = memo.of(b, face) {
                kept.coordinates_checked = true;
            }
        });
    }
    super::p3::check_surface_coordinates(k, b, face, operation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boolean::api_brep::{boolean_difference, combine_disjoint_breps};
    use crate::curve::curve::Curve;
    use crate::error::EntityRef;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::intersect::point_class::PointClassification;
    use crate::math::{det, Point2, Point3, Vec3};
    use crate::primitive::api_curves::create_line_segment;
    use crate::primitive::api_primitives::{create_box, create_cylinder, create_cylinder_on};
    use crate::primitive::api_trim_ops::create_planar_faces;
    use crate::query::face::p2::{point_classify, PointClassifyOptions};
    use crate::topology::edgeuse::p1 as eu1;
    use crate::topology::loopuse;

    /// The points asked on faces with many loops: answered by kept searches, and scanned for.
    fn counts(k: &Kernel) -> (u64, u64) {
        with_memo(k, |memo| (memo.searched, memo.scanned))
    }

    /// The class, object and gap of the point `uv` of `f`, by the loops alone: the surface's own
    /// trimmed cache is dropped first, since it would answer most points.
    fn class_at(k: &Kernel, b: &mut Brep, f: FaceId, uv: Point2, tol: f64) -> String {
        if let Some(surface) = b.face(f).unwrap().surface.as_ref() {
            let _ = surface.take_trim_cache();
        }
        let mut pc = PointClassification::<EntityRef>::new(tol);
        let status = point_classify(k, b, f, uv, &mut pc, PointClassifyOptions::default());
        format!("{status:?} {pc:?}")
    }

    /// Every loop of `f` sampled on, inside and outside its boundary, from a hundredth of the
    /// tolerance to a hundred times it: with the kept searches each point gets the class the
    /// scan of all loops gives it.
    fn assert_same_classes(b: &mut Brep, f: FaceId) {
        let kept = Kernel::default();
        let scan = Kernel {
            memoize_curve_caches: false,
            ..Kernel::default()
        };
        crate::topology::face::p3::create_uv_trim_curves(&kept, b, f, false, None).unwrap();
        let up = crate::topology::face::p2::upward_faceuse(b, f)
            .unwrap()
            .unwrap();
        let mut points = Vec::new();
        for lu in b.faceuse(up).unwrap().loopuses.clone() {
            for eu in loopuse::edgeuses(b, lu, None, None).unwrap() {
                let trim = eu1::uv_trim_curve(b, eu).unwrap().0.unwrap();
                let span = trim.natural_interval();
                for at in [0.0, 1e-7, 0.31, 0.5, 1.0] {
                    let t = span.min() + at * (span.max() - span.min());
                    let p = trim.evaluate_point(&kept, t).unwrap();
                    points.push(Point2::new(p.x, p.y));
                }
            }
        }
        let tol = 1e-5;
        let mut classes = std::collections::BTreeSet::new();
        for p in points {
            for step in [0.0, 0.01, 0.5, 0.99, 1.01, 2.0, 100.0] {
                for (x, y) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0), (0.7, 0.7)] {
                    let uv = Point2::new(p.x + step * tol * x, p.y + step * tol * y);
                    let found = class_at(&kept, b, f, uv, tol);
                    assert_eq!(found, class_at(&scan, b, f, uv, tol), "at {uv:?}");
                    classes.insert(found);
                }
            }
        }
        with_memo(&kept, |memo| {
            assert!(
                memo.scanned <= 2 && memo.searched > memo.scanned,
                "{memo:?}"
            );
        });
        assert!(classes.len() > 10, "the points lie on many things");
    }

    fn busiest_face(b: &Brep) -> FaceId {
        *b.face_list()
            .iter()
            .max_by_key(|&&f| {
                let fu = b.face(f).unwrap().faceuse.unwrap();
                b.faceuse(fu).unwrap().loopuses.len()
            })
            .unwrap()
    }

    fn pins(k: &mut Kernel, columns: std::ops::Range<u32>, rows: u32) -> Brep {
        let mut pins = Vec::new();
        for i in columns {
            for j in 0..rows {
                let at = Point3::new(1.0 + 2.0 * f64::from(i), 1.0 + 2.0 * f64::from(j), 0.0);
                pins.push(create_cylinder(k, at, 0.5, 1.0).unwrap());
            }
        }
        combine_disjoint_breps(k, pins).unwrap()
    }

    /// tangency-labs/solidcraft#35333: holes added to a plate that already has 32 look at the
    /// holes near them. Every point was asked of every hole already there.
    #[test]
    fn holes_added_to_a_holed_plate_look_only_at_the_holes_near_them() {
        let mut k = Kernel::default();
        let plate = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 16.0, 16.0, 1.0).unwrap();
        let first = pins(&mut k, 0..4, 8);
        let holed = boolean_difference(&mut k, plate, first).unwrap();
        let second = pins(&mut k, 4..8, 8);
        *k.caches.face_point_memo.borrow_mut() = None;
        let mut cut = boolean_difference(&mut k, holed, second).unwrap();
        assert_eq!(cut.face_list().len(), 6 + 64);
        with_memo(&k, |memo| {
            // the imprint asks once for each of the 64 new rims just after the one before it
            // changed the plate; every other point finds the searches kept
            assert!(memo.scanned <= 64 + 8, "{memo:?}");
            // (how many points get here is not for this test: where the merge keeps the surfaces'
            // trim caches, those answer most of them before)
            assert!(memo.searched > memo.scanned, "{memo:?}");
        });
        let f = busiest_face(&cut);
        assert_same_classes(&mut cut, f);
    }

    #[test]
    fn points_near_rims_across_a_seam_keep_their_class() {
        let mut k = Kernel::default();
        let wall = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 12.0).unwrap();
        let mut drills = Vec::new();
        for row in 0..2 {
            for i in 0..12 {
                let turn = f64::from(i) * std::f64::consts::TAU / 12.0;
                let out = Vec3::new(det::cos(turn), det::sin(turn), 0.0);
                let from = Point3::new(8.0 * out.x, 8.0 * out.y, 3.0 + 6.0 * f64::from(row));
                // (its first two axes: any upright pair square to `out`)
                let across = Vec3::new(-out.y, out.x, 0.0);
                let frame = Axis2Placement::new(from, across, Vec3::Z);
                drills.push(create_cylinder_on(&mut k, &frame, 1.0, 4.0).unwrap());
            }
        }
        let drills = combine_disjoint_breps(&mut k, drills).unwrap();
        let mut drilled = boolean_difference(&mut k, wall, drills).unwrap();
        let f = busiest_face(&drilled);
        assert_same_classes(&mut drilled, f);
    }

    #[test]
    fn points_near_nested_outlines_keep_their_class() {
        let mut k = Kernel::default();
        let mut sides = Vec::new();
        let mut square = |x: f64, y: f64, w: f64| {
            let corners = [(x, y), (x + w, y), (x + w, y + w), (x, y + w), (x, y)];
            for s in corners.windows(2) {
                let ends = [s[0], s[1]].map(|(x, y)| Point3::new(x, y, 0.0));
                sides.push(Curve::from(create_line_segment(ends[0], ends[1]).unwrap()));
            }
        };
        square(0.0, 0.0, 100.0);
        for i in 0..20 {
            let (x, y) = (5.0 + 18.0 * f64::from(i % 5), 5.0 + 18.0 * f64::from(i / 5));
            // three outlines, one in the other, the inner two a hair apart
            square(x, y, 12.0);
            square(x + 2.0, y + 2.0, 6.0);
            square(x + 2.0001, y + 2.0001, 5.9998);
        }
        let mut b = create_planar_faces(&mut k, &sides).unwrap();
        let f = busiest_face(&b);
        assert_same_classes(&mut b, f);
    }

    /// A plate with a face of 16 holes, its trims made, and that face.
    fn holed(k: &mut Kernel) -> (Brep, FaceId) {
        let plate = create_box(k, Point3::new(0.0, 0.0, 0.0), 8.0, 8.0, 1.0).unwrap();
        let tool = pins(k, 0..4, 4);
        let mut b = boolean_difference(k, plate, tool).unwrap();
        let f = busiest_face(&b);
        crate::topology::face::p3::create_uv_trim_curves(k, &mut b, f, false, None).unwrap();
        (b, f)
    }

    fn scanning() -> Kernel {
        Kernel {
            memoize_curve_caches: false,
            ..Kernel::default()
        }
    }

    /// A loop without its loop use is an error for every point, also far from the loop, and
    /// also once the searches are kept.
    #[test]
    fn a_loop_without_a_use_is_refused_for_every_point() {
        let mut k = Kernel::default();
        let (mut b, f) = holed(&mut k);
        let loops = crate::topology::face::p2::loops(&b, f, false, None).unwrap();
        let middle = b.face(f).unwrap().uv_domain.evaluate(0.5, 0.5);
        let k = Kernel::default();
        for _ in 0..3 {
            let class = class_at(&k, &mut b, f, middle, 1e-5);
            assert!(class.starts_with("Ok"), "{class}");
        }
        assert_eq!(counts(&k), (2, 1));
        b.loop_mut(*loops.last().unwrap()).unwrap().loopuse = None;
        let scanned = class_at(&scanning(), &mut b, f, middle, 1e-5);
        assert!(scanned.starts_with("Err"), "{scanned}");
        for _ in 0..3 {
            assert_eq!(class_at(&k, &mut b, f, middle, 1e-5), scanned);
        }
        assert_eq!(counts(&k), (4, 2));
    }

    /// A write to a loop, and a refresh of the cached topology, make the searches again, and
    /// then they are kept as before.
    #[test]
    fn searches_are_made_again_after_a_refresh_and_then_kept() {
        let mut k = Kernel::default();
        let (mut b, f) = holed(&mut k);
        let k = Kernel::default();
        let known = |b: &Brep| with_memo(&k, |memo| memo.of(b, f).is_some());
        for round in 1..4 {
            for _ in 0..5 {
                searches(&k, &b, f);
            }
            assert_eq!(counts(&k), (4 * round, round));
            assert!(known(&b));
            if round == 1 {
                let l = b.face(f).unwrap().loops[1];
                let _ = b.loop_mut(l).unwrap();
            } else {
                b.refresh_cached_topology();
            }
            assert!(!known(&b));
        }
    }

    /// The coordinates are only taken as checked where every edge was boxed, and with the memos
    /// off they are checked every time.
    #[test]
    fn coordinates_count_as_checked_only_after_a_whole_walk() {
        let mut k = Kernel::default();
        let (mut b, f) = holed(&mut k);
        let k = Kernel::default();
        let checked = |k: &Kernel, b: &Brep| {
            searches(k, b, f);
            check_face_coordinates(k, b, f, "test").unwrap();
            with_memo(k, |memo| memo.of(b, f).unwrap().coordinates_checked)
        };
        assert!(checked(&k, &b));

        // an edge that cannot be boxed: a curve without a definition
        let e = crate::topology::face::p4::edges(&b, f, None, false, None).unwrap()[0];
        let empty = Curve::from(crate::nurbs::b_spline_curve::p1::BSplineCurve::default());
        let curve = b.edge_mut(e).unwrap().curve.replace(empty);
        assert!(!checked(&k, &b));
        assert!(!checked(&k, &b));
        b.edge_mut(e).unwrap().curve = curve;
        assert!(checked(&k, &b));

        // a vertex out of bounds, said to be checked
        let v = crate::topology::edge::start_vertex(&b, e).unwrap().unwrap();
        b.vertex_mut(v).unwrap().point.x = 1e200;
        searches(&k, &b, f);
        assert!(check_face_coordinates(&k, &b, f, "test").is_err());
        with_memo(&k, |memo| {
            memo.of(&b, f).unwrap().coordinates_checked = true;
        });
        assert!(check_face_coordinates(&k, &b, f, "test").is_ok());
        let k = Kernel {
            memoize_curve_caches: false,
            ..k
        };
        assert!(check_face_coordinates(&k, &b, f, "test").is_err());
    }

    /// A check that was cancelled while it boxed an edge leaves nothing behind: the next one on
    /// the same body, not cancelled, still refuses the edge that is too large.
    #[test]
    fn a_cancelled_check_does_not_hide_an_edge_that_is_too_large() {
        use crate::curve::crv_on_surf::CrvOnSurf;
        use crate::kernel::CancelToken;
        use crate::primitive::api_curves::create_line_segment;

        let mut k = Kernel::default();
        let (mut b, f) = holed(&mut k);
        // a line on the face's plane, whose box takes a solve, which asks for cancellation; it
        // ends 2e150 away (the plane's own parameters are finer than the model's lengths)
        let line = create_line_segment(Point3::new(0.1, 0.1, 0.0), Point3::new(1.0, 1.2e154, 0.0));
        let plane = b.face(f).unwrap().surface.as_ref().unwrap();
        let plane = plane.clone_for_evaluation().unwrap();
        let far = CrvOnSurf::new(&k, Curve::from(line.unwrap()), plane, None, 3).unwrap();
        let e = crate::topology::face::p4::edges(&b, f, None, false, None).unwrap()[0];
        let edge = b.edge_mut(e).unwrap();
        let far = Curve::from(far);
        edge.interval = far.natural_interval();
        edge.curve = Some(far);

        let mut k = Kernel::default();
        for _ in 0..3 {
            searches(&k, &b, f);
        }
        let stopped = CancelToken::new();
        stopped.cancel();
        k.cancel = Some(stopped);
        let boxed = super::super::p3::check_boundary_coordinates(&k, &b, f, "test");
        assert!(matches!(boxed, Ok(false)), "{boxed:?}");
        check_face_coordinates(&k, &b, f, "test").unwrap();
        with_memo(&k, |memo| {
            assert!(!memo.of(&b, f).unwrap().coordinates_checked);
        });

        k.cancel = Some(CancelToken::new());
        for _ in 0..2 {
            let refused = check_face_coordinates(&k, &b, f, "test").unwrap_err();
            assert!(format!("{refused:?}").contains("1e150"), "{refused:?}");
        }
    }
}
