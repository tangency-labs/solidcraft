//! Shells, face offsets, thickening and sheet offsets against closed forms (the cases of
//! SolidCraft's `core/offset_tests.rs`, on record face indices through the body's `Order`).

use std::f64::consts::PI;

use solidcore::geom::extent3d::Extent3d;
use solidcore::geom::vector3d::Point3;
use solidcore::kernel::Kernel;
use solidcore::query::api_queries::{edge_closest_point, face_bounding_box};

use super::{local_events, Decided, EventKind, LocalEvents, Unclassified};
use super::{
    offset_faces, offset_faces_with, offset_sheet, offset_sheet_with, offset_solid, shell,
    shell_with, thicken, thicken_closed, transform_face, transform_face_with, Motion,
};
use crate::blend::{blend, Blend, Corners};
use crate::session::{self, run};
use crate::{make_box, make_cylinder, make_sphere, Body, Contract, Error, Order};
use solidcore::math::det;

fn all_fixes() {
    session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
}

/// The 30 x 20 x 10 block at the origin.
fn block() -> Body {
    make_box([0.0; 3], [30.0, 20.0, 10.0]).unwrap()
}

const ABC: f64 = 6000.0;

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1.0)
}

fn volume(b: &Body) -> f64 {
    b.volume(1e-8).unwrap()
}

/// The record order of `b`: record face `i` is the kernel face `order.faces[i]`.
fn order(b: &Body) -> Order {
    b.to_record().unwrap().1
}

/// The record index (through `order`) of the face of `b` whose tight box `pick` accepts.
fn face(b: &Body, order: &Order, pick: impl Fn(&Extent3d) -> bool) -> usize {
    let k = Kernel::default();
    let brep = b.lock();
    order
        .faces
        .iter()
        .position(|&f| pick(&face_bounding_box(&k, &brep, f, true).unwrap()))
        .unwrap()
}

/// solidcraft#34784: a box of 60 x 40 x 20 with a pocket of 30 x 20 x 10 and curvature rounds of
/// size 2 on the three edges at one bottom corner of the pocket, set back 3 and filled, whose fill
/// cannot be extended by 2. An outer wall is moved or drafted: no face at the corner moves, so the fill
/// stays as it is and the move adds or takes off its slab, or its wedge, exactly. Every such move was refused, since the
/// corner's faces were extended all the same.
#[test]
fn a_wall_moves_away_from_a_curvature_corner_that_cannot_be_extended() {
    all_fixes();
    let rounded = || {
        let b = make_box([0.0; 3], [60.0, 40.0, 20.0]).unwrap();
        let pocket = make_box([15.0, 10.0, 10.0], [30.0, 20.0, 15.0]).unwrap();
        let b = crate::boolean::boolean(b, pocket, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let edges = [[30.0, 30.0, 10.0], [45.0, 20.0, 10.0], [45.0, 30.0, 15.0]];
        let edges = edges.map(|p| edge_at(&b, p));
        let corner = Point3::new(45.0, 30.0, 10.0);
        let vertex = {
            let b = b.lock();
            let at = |&v: &_| {
                let p = b.vertex(v).unwrap().point;
                [p.x - corner.x, p.y - corner.y, p.z - corner.z]
                    .iter()
                    .all(|d| d.abs() < 1e-9)
            };
            b.vertex_list().iter().position(at).unwrap()
        };
        let setback = crate::SetBack {
            vertex,
            distance: 3.0,
        };
        let sizes = [2.0; 3];
        blend(
            &b,
            Blend::Curvature,
            &edges,
            &sizes,
            &[setback],
            Corners::Filled,
        )
        .unwrap();
        b
    };
    let wall = |b: &Body, o: &Order| face(b, o, |e| e.max().x < 1e-9);
    let whole = volume(&rounded());
    let holds = |b: &Body, want: f64, what: &str| {
        assert!(
            (volume(b) - want).abs() < 1e-5,
            "{what}: {} not {want}",
            volume(b)
        );
        let report = b.check(crate::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{what}: {}", report.text);
    };
    for by in [2.0, 0.1, -2.0, 10.0] {
        let b = rounded();
        let o = order(&b);
        offset_faces(&b, &o, &[wall(&b, &o)], by).unwrap_or_else(|e| panic!("{by}: {e}"));
        holds(&b, whole + by * 800.0, "offset");
    }
    let b = rounded();
    let o = order(&b);
    let up = [0.0, 0.0, 1.0];
    super::draft(
        &b,
        &o,
        &[wall(&b, &o)],
        [0.0; 3],
        up,
        up,
        0.099_668_652_491_162_04,
    )
    .unwrap();
    // the wall leans in 1 in 10 from the bottom up: a wedge 2 wide at the top
    holds(&b, whole - 0.5 * 20.0 * 2.0 * 40.0, "draft");
}

/// #36844: a ring (radius 10 to 20, 5 high, its walls one full turn each) with a bore of radius 1 through
/// one side of it at mid height, shelled 1 with its bottom or its outer wall open. The bore's
/// wall grows to radius 2 and runs out through the cavity's roof (and floor) by half: the outline
/// of the inside walls crosses there, away from their seams. The volume is the ring's less the
/// cavity's, more the tube round the bore inside the cavity, less the bore; the ring made of two
/// halves has built this before.
#[test]
fn a_bored_ring_shells_where_its_bore_runs_out_through_the_cavitys_roof() {
    all_fixes();
    let sides = |both: bool| {
        let ring = make_cylinder([0.0; 3], 20.0, 5.0).unwrap();
        let middle = make_cylinder([0.0, 0.0, -1.0], 10.0, 7.0).unwrap();
        let mut ring = crate::boolean::boolean(ring, middle, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let from = if both { -30.0 } else { 0.0 };
        let bore = make_cylinder([0.0, 0.0, 2.5 + from], 1.0, 30.0 - from).unwrap();
        let along_y = crate::affine::rotation([0.0, 0.0, 2.5], [1.0, 0.0, 0.0], -PI / 2.0).unwrap();
        bore.transform(&along_y).unwrap();
        ring = crate::boolean::boolean(ring, bore, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        ring
    };
    for (both, bottom, want) in [
        (false, true, 1_758.538_541_355),
        (true, true, 1_820.617_049_771),
        (false, false, 2_148.464_015_563),
        (true, false, 2_214.052_101_795),
    ] {
        let b = sides(both);
        let o = order(&b);
        let open = face(&b, &o, |bx| {
            let (lo, hi) = (bx.min(), bx.max());
            let flat = hi.z.abs() < 1e-6;
            hi.x > 19.9 && lo.z.abs() < 1e-6 && (flat == bottom) && (bottom || hi.z > 4.9)
        });
        shell(&b, &o, &[open], -1.0).unwrap_or_else(|e| panic!("{both} {bottom}: {e}"));
        assert!(b.is_manifold_solid().unwrap(), "{both} {bottom}");
        assert!(
            rel(volume(&b), want) < 1e-9,
            "{both} {bottom}: {} not {want}",
            volume(&b)
        );
        let report = b.check(crate::CheckLevel::All).unwrap();
        assert_eq!(report.failures, 0, "{both} {bottom}: {}", report.text);
    }
}

/// #22792's 10 s part: a ball r 20 cut flat at z = 12 (the flat r 16), a notch r 2 from z = 0
/// up through the flat's rim, its axis 3 along the rim from the sphere's seam on either side
/// (10.742 degrees), shelled 1.6 inward with the flat open. The notch wall's offset loses its
/// seam (the line on its side away from the ball's axis), which meets the face's boundary at
/// one end only, and the boundary is rebuilt only where a seam meets one closed rim at two
/// ends: refused, naming the face, the seam and how it meets the boundary (it read "periodic
/// rim needs exactly two boundary ends", which named none of them). The retry with the seams
/// turned clear gets further, to a gap in the loops of another face's offset, and the kernel's
/// words for the refusal now end with the retry's (they were dropped).
#[test]
#[allow(clippy::disallowed_methods)] // the notch's placement, not ops geometry
fn a_cut_sphere_notched_beside_its_seam_names_how_the_seam_meets_its_boundary() {
    all_fixes();
    for deg in [10.742_f64, -10.742] {
        let sphere = make_sphere([0.0; 3], 20.0).unwrap();
        let cut = crate::boolean::boolean(
            sphere,
            make_box([-30.0, -30.0, 12.0], [60.0, 60.0, 20.0]).unwrap(),
            crate::BooleanOp::Subtract,
        )
        .unwrap()
        .unwrap();
        let (s, c) = deg.to_radians().sin_cos();
        let b = crate::boolean::boolean(
            cut,
            make_cylinder([16.0 * c, 16.0 * s, 0.0], 2.0, 12.0).unwrap(),
            crate::BooleanOp::Subtract,
        )
        .unwrap()
        .unwrap();
        let o = order(&b);
        let flat = face(&b, &o, |bx| {
            (bx.min().z - 12.0).abs() < 1e-9 && (bx.max().z - 12.0).abs() < 1e-9
        });
        let before = volume(&b);
        let e = shell(&b, &o, &[flat], -1.6).unwrap_err().to_string();
        assert!(
            e.contains("loses its surface's seam") && e.contains("at 1 end on 1 rim:"),
            "{deg}: {e}"
        );
        // the kernel's own words for the refusal (ops types it): the first attempt's, then
        // the retry's
        let words = session::with_body("SmApiShellBrepFull", &b, |k, brep| {
            let open = super::faces_of(brep, &o, &[flat]).unwrap();
            Ok(super::shell_brep_full(k, brep, -1.6, &open)
                .err()
                .map(|e| e.to_string()))
        })
        .unwrap()
        .unwrap_or_else(|| panic!("{deg}: the kernel's shell built"));
        let (first, retry) = words
            .split_once("; with the seams turned clear: ")
            .unwrap_or_else(|| panic!("{deg}: no retry in {words}"));
        assert!(first.contains("at 1 end on 1 rim:"), "{deg}: {words}");
        assert!(
            retry.contains("leaves a gap in its loops") && retry.contains("the gap stays open"),
            "{deg}: {words}"
        );
        assert!(rel(volume(&b), before) < 1e-12, "{deg}");
    }
}

/// #22792's split sphere: a ball r 1200 cut to `-240 <= z <= 720`, with a notch r 115 from
/// `z = -240` up through the top, its axis 960 from the ball's (at (953.12, 114.73)), so the
/// notch crosses the sphere's seam (`y = 0`) and has its own seam on its outer side.
/// `notch` gives the notch's base and height. `kept_above` cuts the ball at `z = -240` the way
/// the app's Split Body does, keeping its intersection with a box above that plane, rather
/// than subtracting a box below it.
#[allow(clippy::disallowed_methods)] // the notch's placement, not ops geometry
fn split_sphere(notch: (f64, f64), kept_above: bool) -> Body {
    let (base, height) = notch;
    let ball = make_sphere([0.0; 3], 1200.0).unwrap();
    let top = make_box([-1300.0, -1300.0, 720.0], [2600.0, 2600.0, 600.0]).unwrap();
    let cut = crate::boolean::boolean(ball, top, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let cut = if kept_above {
        let above = make_box([-1300.0, -1300.0, -240.0], [2600.0, 2600.0, 1600.0]).unwrap();
        crate::boolean::boolean(cut, above, crate::BooleanOp::Intersect)
    } else {
        let below = make_box([-1300.0, -1300.0, -1300.0], [2600.0, 2600.0, 1060.0]).unwrap();
        crate::boolean::boolean(cut, below, crate::BooleanOp::Subtract)
    }
    .unwrap()
    .unwrap();
    let notch = make_cylinder(
        [953.120_200_226_940_8, 114.725_254_060_978_67, base],
        115.0,
        height,
    )
    .unwrap();
    crate::boolean::boolean(cut, notch, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// #22792: the split sphere shelled 120 inward, closed. In the cavity both seams lie in the
/// notch's slot (the offset notch, r 235, cuts the offset sphere band at every height), so the
/// offsets of the sphere and the notch lose their seams, and the edge they share breaks into
/// two branches, each from a top corner's image down to a root on the cavity's floor:
/// (890.99, -111.91, 600) to (1069.584, -89.385, -120) and (838.99, 320.15, 600) to
/// (1017.823, 340.643, -120), both roots on the floor's rim (r 1073.31) and the notch's floor
/// circle (r 235). It was refused (the offset "loses its surface's seam, which meets the
/// face's boundary at 1 end on 1 rim").
///
/// Hand values, by the area of each height's section (a disc less its lens with the notch's
/// disc, integrated over `z`): the body 3899274073.70668, the cavity (r 1080, `-120 <= z <=
/// 600`, the notch r 235) 2327296568.12595, so the shell 1571977505.58073713. Counts: the body's
/// four faces and the cavity's four; ten edges outside (two top arcs, the notch's top arc, the
/// two floor circles, the three sphere-notch edges, the two seams) and seven in the cavity (no
/// seams; the sphere-notch edge as two branches, the floor circles as one arc each); seven
/// vertices outside and five in the cavity.
#[test]
fn a_split_sphere_notched_across_its_seam_shells_closed() {
    all_fixes();
    let b = split_sphere((-240.0, 960.0), false);
    assert!(rel(volume(&b), 3_899_274_073.706_684) < 1e-9);
    let o = order(&b);
    shell(&b, &o, &[], -120.0).unwrap();
    assert!(
        rel(volume(&b), 1_571_977_505.580_737_1) < 1e-9,
        "{}",
        volume(&b)
    );
    assert!(b.is_manifold_solid().unwrap());
    assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0);
    assert_eq!(b.solid_count().unwrap(), 1);
    assert_eq!(b.counts().unwrap(), [8, 17, 12]);
}

/// #22792's split sphere cut the way the app's Split Body cuts it: the part above `z = -240`
/// is kept as its intersection with a box. The rim where the ball meets that plane comes out
/// as two arcs, from the seam's foot (1175.76, 0, -240) to a joint and back: here the joint is
/// at (0, 1175.76, -240), a quarter turn from the seam (in the app's body, cut by other boxes,
/// it is opposite the seam). A closed chain of two edges, where the subtraction above leaves
/// one closed edge.
/// The shell was refused ("the offset of face 0 loses its surface's seam, which meets the
/// face's boundary at 1 end on 2 rims"). The body and the shell are those of
/// [`a_split_sphere_notched_across_its_seam_shells_closed`], with the hand values there. The
/// joint stays a vertex on both floor rims, the body's and the cavity's: one edge and one
/// vertex more on each side, so the counts are [4, 11, 8] and [8, 19, 14].
#[test]
fn a_split_sphere_notched_across_its_seam_shells_closed_with_its_rim_in_two_arcs() {
    all_fixes();
    let b = split_sphere((-240.0, 960.0), true);
    assert_eq!(b.counts().unwrap(), [4, 11, 8]);
    assert!(rel(volume(&b), 3_899_274_073.706_684) < 1e-9);
    let o = order(&b);
    shell(&b, &o, &[], -120.0).unwrap();
    assert!(
        rel(volume(&b), 1_571_977_505.580_737_1) < 1e-9,
        "{}",
        volume(&b)
    );
    assert!(b.is_manifold_solid().unwrap());
    assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0);
    assert_eq!(b.solid_count().unwrap(), 1);
    assert_eq!(b.counts().unwrap(), [8, 19, 14]);
}

/// The edges of [`split_sphere`]'s body cut as Split Body cuts it that run along its floor rim:
/// open edges with both ends on the circle of radius 1175.76 at `z = -240`.
fn floor_rim(brep: &solidcore::Brep) -> Vec<solidcore::EdgeId> {
    use solidcore::topology::vertex;
    // the rim's radius squared, 1200^2 - 240^2; within 1e-2 mm^2 is within about 4e-6 mm
    let radius_squared = 1_382_400.0;
    brep.edge_list()
        .iter()
        .copied()
        .filter(|&e| {
            let v = brep.edge(e).unwrap().vertices;
            v[0] != v[1]
                && v.iter().all(|&x| {
                    let p = vertex::point(brep, x).unwrap();
                    (p.z + 240.0).abs() < 1e-6
                        && (p.x * p.x + p.y * p.y - radius_squared).abs() < 1e-2
                })
        })
        .collect()
}

/// Splits the floor rim of [`split_sphere`]'s body cut as Split Body cuts it where the
/// direction `toward` (in the `xy` plane, from the axis; the seam's foot is at `+x`) meets it,
/// wherever along the chain that lies: the point of the rim edges, sampled 4000 times each,
/// farthest along that direction.
fn split_floor_rim_at(b: &Body, toward: [f64; 2]) {
    use solidcore::geom::object::ObjectRef;
    use solidcore::topology::brep::{p3, p9};
    use solidcore::topology::{edge, vertex};
    use solidcore::EntityRef;
    let [c, s] = toward;
    session::with_body("MakeVertexSplitEdge", b, |k, brep| {
        let mut best = None;
        for e in floor_rim(brep) {
            let interval = brep.edge(e)?.interval;
            let curve = edge::evaluation_curve(brep, e)?.unwrap();
            for i in 0..=4000_u32 {
                let t = interval.min() + (interval.max() - interval.min()) * f64::from(i) / 4000.0;
                let p = curve.evaluate_point(k, t)?;
                let along = p.x * c + p.y * s;
                if best.is_none_or(|(most, _, _)| along > most) {
                    best = Some((along, e, t));
                }
            }
        }
        let (_, e, t) = best.unwrap();
        let editing = brep.editing_enabled();
        brep.set_editing_enabled(true);
        let out = p3::with_kernel_callbacks(k, brep, |k, b, env| {
            let serial = b.notify_serial().expect("serial");
            p9::make_vertex_split_edge(k, b, e, t, env, &|edge, kind| ObjectRef {
                key: p3::topology_ref(serial, EntityRef::Edge(edge)).key,
                type_code: kind,
            })
        })?;
        brep.set_editing_enabled(editing);
        assert!(out.split, "{toward:?}");
        // the new vertex lies within about a tenth of a degree of the direction asked for
        // (cos(0.1 degree)^2 is 0.999997)
        let near = brep.vertex_list().iter().any(|&v| {
            let p = vertex::point(brep, v).unwrap();
            let along = p.x * c + p.y * s;
            (p.z + 240.0).abs() < 1e-6
                && along > 0.0
                && along * along > 0.999_996 * 1_382_400.0 * (c * c + s * s)
        });
        assert!(near, "{toward:?}");
        Ok(())
    })
    .unwrap();
}

/// Splits the first `arcs` of the two floor-rim arcs of [`split_sphere`]'s body cut as Split
/// Body cuts it (the edges with both ends on the rim, radius 1175.76 at `z = -240`) at the
/// middle of their parameter intervals, so the rim becomes a closed chain of `2 + arcs` edges.
fn split_floor_rim(b: &Body, arcs: usize) {
    use solidcore::geom::object::ObjectRef;
    use solidcore::topology::brep::{p3, p9};
    use solidcore::EntityRef;
    session::with_body("MakeVertexSplitEdge", b, |k, brep| {
        let rim = floor_rim(brep);
        assert_eq!(rim.len(), 2);
        let editing = brep.editing_enabled();
        brep.set_editing_enabled(true);
        let mut at = Vec::new();
        for &e in rim.iter().take(arcs) {
            let interval = brep.edge(e)?.interval;
            let middle = 0.5 * (interval.min() + interval.max());
            let out = p3::with_kernel_callbacks(k, brep, |k, b, env| {
                let serial = b.notify_serial().expect("serial");
                p9::make_vertex_split_edge(k, b, e, middle, env, &|edge, kind| ObjectRef {
                    key: p3::topology_ref(serial, EntityRef::Edge(edge)).key,
                    type_code: kind,
                })
            })?;
            assert!(out.split);
            at.push(middle);
        }
        brep.set_editing_enabled(editing);
        Ok(at)
    })
    .unwrap();
}

/// The split sphere of
/// [`a_split_sphere_notched_across_its_seam_shells_closed_with_its_rim_in_two_arcs`] with one
/// or both floor-rim arcs split at the middle of their parameter intervals (the quarter arc
/// from the seam's foot to the joint, then the three-quarter arc back): a rim of three or four
/// edges. The extra vertices change no geometry, so the volumes are the same hand values;
/// each lies on the kept arc of the cavity's rim, far from the notch, so each split adds one
/// edge and one vertex to the body and one more of each to the cavity.
#[test]
fn a_split_sphere_notched_across_its_seam_shells_closed_with_its_rim_in_three_or_four_arcs() {
    all_fixes();
    for arcs in 1..=2 {
        let b = split_sphere((-240.0, 960.0), true);
        split_floor_rim(&b, arcs);
        assert_eq!(b.counts().unwrap(), [4, 11 + arcs, 8 + arcs], "{arcs}");
        assert!(rel(volume(&b), 3_899_274_073.706_684) < 1e-9, "{arcs}");
        let o = order(&b);
        shell(&b, &o, &[], -120.0).unwrap();
        assert!(
            rel(volume(&b), 1_571_977_505.580_737_1) < 1e-9,
            "{arcs}: {}",
            volume(&b)
        );
        assert!(b.is_manifold_solid().unwrap(), "{arcs}");
        assert_eq!(
            b.check(crate::CheckLevel::All).unwrap().failures,
            0,
            "{arcs}"
        );
        assert_eq!(b.solid_count().unwrap(), 1, "{arcs}");
        assert_eq!(
            b.counts().unwrap(),
            [8, 19 + 2 * arcs, 14 + 2 * arcs],
            "{arcs}"
        );
    }
}

/// The split sphere of
/// [`a_split_sphere_notched_across_its_seam_shells_closed_with_its_rim_in_two_arcs`] with a
/// vertex on its floor rim about 2 degrees to either side of the seam's foot (at `+x`; the
/// directions (1, 0.035) and (1, -0.035) are 2.004 degrees from it). The roots lie
/// at about -4.8 and 18.5 degrees, so the vertex is inside the piece of the rim the cut leaves
/// out, and the chain's edge between it and the foot lies wholly on that side: the cut keeps
/// nothing of it. The volumes are the hand values again. The body gains an edge and a vertex
/// ([4, 12, 9]); the cavity's rim does not, so the shell has the two-arc counts plus the body's
/// one ([8, 20, 15]), and no vertex of the cavity's floor (`z = -120`, radius squared
/// 1080^2 - 120^2) lies within a degree of the split.
#[test]
fn a_split_sphere_notched_across_its_seam_shells_closed_with_a_rim_edge_wholly_cut_away() {
    use solidcore::topology::vertex;
    all_fixes();
    for toward in [[1.0, 0.035], [1.0, -0.035]] {
        let side = toward[1];
        let b = split_sphere((-240.0, 960.0), true);
        split_floor_rim_at(&b, toward);
        assert_eq!(b.counts().unwrap(), [4, 12, 9], "{side}");
        assert!(rel(volume(&b), 3_899_274_073.706_684) < 1e-9, "{side}");
        let o = order(&b);
        shell(&b, &o, &[], -120.0).unwrap();
        assert!(
            rel(volume(&b), 1_571_977_505.580_737_1) < 1e-9,
            "{side}: {}",
            volume(&b)
        );
        assert!(b.is_manifold_solid().unwrap(), "{side}");
        assert_eq!(
            b.check(crate::CheckLevel::All).unwrap().failures,
            0,
            "{side}"
        );
        assert_eq!(b.solid_count().unwrap(), 1, "{side}");
        assert_eq!(b.counts().unwrap(), [8, 20, 15], "{side}");
        let [c, s] = toward;
        let kept = session::with_body("VertexList", &b, |_, brep| {
            Ok(brep
                .vertex_list()
                .iter()
                .filter(|&&v| {
                    let p = vertex::point(brep, v).unwrap();
                    let along = p.x * c + p.y * s;
                    // cos(1 degree)^2 is 0.999695
                    (p.z + 120.0).abs() < 1e-6
                        && along > 0.0
                        && along * along > 0.999_695 * 1_152_000.0 * (c * c + s * s)
                })
                .count())
        })
        .unwrap();
        assert_eq!(kept, 0, "{side}");
    }
}

/// The same with the notch blind, from `z = 0`: the notch's seam now runs up from its own
/// floor to the edge it shares with the sphere, and the two seams again lie in the offset
/// notch's slot, so the same edge breaks and the same rims are cut. The offsets meet at sharp
/// corners: the notch's wall offset (r 235) meets the cavity's floor (`z = -120`), where the
/// notch floor's offset lies in the floor's plane. So the cavity is the through notch's, and
/// the shell is this body (by the same sections: the ball `-240 <= z <= 720` less the notch's
/// lens for `z >= 0`) 3909245488.78918 less 2327296568.12595: 1581948920.66323. Counts: the
/// body's five faces (sphere, top, floor, the notch's wall and floor) and the cavity's four;
/// ten edges outside (two top arcs, the notch's top arc, three sphere-notch edges, two seams,
/// the floor circle and the notch's floor circle) and the cavity's seven; seven vertices
/// outside and five in the cavity.
#[test]
fn a_split_sphere_with_a_blind_notch_across_its_seam_shells_closed() {
    all_fixes();
    let b = split_sphere((0.0, 720.0), false);
    assert!(rel(volume(&b), 3_909_245_488.789_178) < 1e-9);
    let o = order(&b);
    shell(&b, &o, &[], -120.0).unwrap();
    assert!(
        rel(volume(&b), 1_581_948_920.663_231) < 1e-9,
        "{}",
        volume(&b)
    );
    assert!(b.is_manifold_solid().unwrap());
    assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0);
    assert_eq!(b.solid_count().unwrap(), 1);
    assert_eq!(b.counts().unwrap(), [9, 17, 12]);
}

/// The two original pre-shell operands of #29686. The section calculation in the
/// corpus entries gives the same answer in either chart; at 1.6 mm its cavity
/// section has `A_t` = 1626.76694379 and `I_t` = 19.64600227 mm². Volume alone does
/// not prove that the wall or floor of the blind bore survived.
#[test]
fn a_blind_bore_breaking_out_of_a_periodic_spline_shells_in_either_chart() {
    use crate::measure::PointClass::{Inside, OnBoundary, Outside};
    use crate::test_corpus::{operand, rig_fixes, valid};
    use solidcore_record::brep::Surface;

    rig_fixes();
    for (place, id) in [("at", "b7"), ("off", "b17")] {
        let case = format!("shell/29686-shell-bore-{place}-spline-seam");
        for (t, want) in [(0.4, 3072.997354), (1.6, 11501.435214)] {
            let (body, order) = operand(&case, id);
            let before = body.to_record().unwrap().0;
            let outer = &before
                .faces
                .iter()
                .find(|f| matches!(f.surface, Surface::Spline { .. }))
                .unwrap()
                .surface;
            shell(&body, &order, &[], -t).unwrap_or_else(|e| panic!("{place}, t={t}: {e}"));
            body.check_solid().unwrap();
            valid(&case, &body);
            assert_eq!(body.solid_count().unwrap(), 1);
            let after = body.to_record().unwrap().0;
            assert_eq!(after.shells.len(), 2);
            assert!(
                after.faces.iter().any(|f| &f.surface == outer),
                "outer chart changed"
            );
            let vol = volume(&body);
            let budget = before.tolerance * 12.5 * (2.0 * PI) * (1.9 + 1.9 + t);
            assert!(
                (vol - want).abs() <= budget,
                "{place}, t={t}: {vol} vs {want}"
            );

            let samples = [
                ([28.1, 0., 12.6], Outside),
                ([28.1, 0., 12.5], OnBoundary),
                ([28.1, 0., 12.5 - t / 2.], Inside),
                ([28.1, 0., 12.5 - t], OnBoundary),
                ([28.1, 0., 12.5 - t - 0.2], Outside),
                ([28.1 - 1.9, 0., 18.], OnBoundary),
                ([28.1 - 1.9 - t / 2., 0., 18.], Inside),
                ([28.1 - 1.9 - t, 0., 18.], OnBoundary),
                ([28.1 - 1.9 - t - 0.2, 0., 18.], Outside),
                // At the old chart cut the opening is above the floor only.
                ([30., 0., 18.], OnBoundary),
                ([30. - t / 2., 0., 18.], Outside),
                ([30. - t / 2., 0., 6.], Inside),
            ];
            let classes = body.classify_points(&samples.map(|s| s.0)).unwrap();
            for ((p, want), got) in samples.into_iter().zip(classes) {
                assert_eq!(got.unwrap(), want, "{place}, t={t}: {p:?}");
            }
        }
    }
}

/// The block's top, `z = 10`, by its record index.
fn top(b: &Body, order: &Order) -> usize {
    face(b, order, |bx| {
        (bx.min().z - 10.0).abs() < 1e-9 && (bx.max().z - 10.0).abs() < 1e-9
    })
}

#[test]
fn a_block_shells_to_its_closed_forms() {
    all_fixes();
    // inward 2, open at the top: abc - (a - 4)(b - 4)(c - 2)
    let b = block();
    let o = order(&b);
    shell(&b, &o, &[top(&b, &o)], -2.0).unwrap();
    assert!(rel(volume(&b), ABC - 26.0 * 16.0 * 8.0) < 1e-9);
    // closed: (a - 4)(b - 4)(c - 4) hollow
    let b = block();
    shell(&b, &order(&b), &[], -2.0).unwrap();
    assert!(rel(volume(&b), ABC - 26.0 * 16.0 * 6.0) < 1e-9);
    // outward 1, the convex edges extended: (a + 2t)(b + 2t)(c + t) - abc
    let b = block();
    let o = order(&b);
    shell(&b, &o, &[top(&b, &o)], 1.0).unwrap();
    assert!(rel(volume(&b), 32.0 * 22.0 * 11.0 - ABC) < 1e-9);
}

/// solidcraft#18284: a 100 x 100 x 50 block at (-50, -50, 0) with two bosses r 10, h 20 on
/// top at (20, -9) and (20, 9), whose sides cross, shelled closed by `t`. The bosses' insets,
/// of radius 10 - t on the same axes 18 apart, cross while 2 (10 - t) > 18, below
/// t = (10 + 10 - 18) / 2 = 1. Below it the shell builds: every face moved in by t, the
/// cavity the block's (100 - 2t)^2 (50 - 2t) and, above it, the two inset discs' union U(10 - t)
/// run 20 up into the bosses. The solid is the body, 100 * 100 * 50 + 20 U(10), less the
/// cavity, with U(p) = 2 pi p^2 - (2 p^2 acos(9 / p) - 18 sqrt(p^2 - 81)) the area of two discs
/// of radius p 18 apart (the lens between them counted once; U(9) = 2 pi 81, the discs
/// touching). U(10) = 616.5733493424383, so the body is 512331.4669868487. At t = 0.5:
/// U(9.5) = 562.9804629672441 and 99^2 * 49 = 480249, so 20822.85772750386; at t = 0.999:
/// U(9.001) = 509.05075571547144 and 98.002^2 * 48.002, so 41120.426896531324. From t = 1 (the
/// insets touch along a line) the edge where the sides cross has no offset and the shell is
/// refused, saying the wall must be thinner than 1, at 1 and at every wall past it (it said
/// the result was no manifold solid, or that a gap could not be bridged). The issue's hollow
/// at 5, two separate columns under the bosses, 185189.874333259, needs the void split under
/// the bosses' shared top, which the offset does not make.
///
/// A refusal for another cause under that wall keeps its own words: the same bosses on a
/// block 1.5 thick, shelled by 0.75, whose top and bottom insets meet on one plane (#18239's
/// refusal, the largest wall 0.75), while the bosses' insets of 9.25 still cross.
#[test]
fn crossing_bosses_shell_below_where_their_insets_part_and_name_that_wall_past_it() {
    all_fixes();
    let on = |height: f64| {
        let block = make_box([-50.0, -50.0, 0.0], [100.0, 100.0, height]).unwrap();
        let boss = |y: f64| make_cylinder([20.0, y, height], 10.0, 20.0).unwrap();
        let b = crate::boolean::boolean(block, boss(-9.0), crate::BooleanOp::Union)
            .unwrap()
            .unwrap();
        crate::boolean::boolean(b, boss(9.0), crate::BooleanOp::Union)
            .unwrap()
            .unwrap()
    };
    let thin = on(1.5);
    let e = shell(&thin, &order(&thin), &[], -0.75).unwrap_err();
    assert!(
        matches!(
            &e,
            Error::OffsetRefused {
                why: crate::OffsetRefusal::WallsMeetAcross { largest, .. },
                ..
            } if *largest == 0.75
        ),
        "{e:?}"
    );
    assert!(!e.to_string().contains("bosses"), "{e}");
    let body = || on(50.0);
    // the hand values above (ops computes no geometry, so they are written out, not worked here)
    for (t, hollow) in [(0.5, 20822.85772750386), (0.999, 41120.426896531324)] {
        let b = body();
        shell(&b, &order(&b), &[], -t).unwrap_or_else(|e| panic!("{t}: {e}"));
        assert!(
            rel(volume(&b), hollow) < 1e-9,
            "{t}: {} against {hollow}",
            volume(&b)
        );
    }
    for t in [1.0, 2.0, 4.0, 5.0, 9.0] {
        let b = body();
        let e = shell(&b, &order(&b), &[], -t).unwrap_err();
        assert!(
            matches!(
                &e,
                Error::OffsetRefused {
                    why: crate::OffsetRefusal::BossInsetsPart { below, .. },
                    ..
                } if (*below - 1.0).abs() < 1e-9
            ),
            "{t}: {e:?}"
        );
        let words = e.to_string();
        assert!(
            words.ends_with("a wall must be thinner than 1"),
            "{t}: {words}"
        );
        assert!(!words.contains("largest wall that fits"), "{t}: {words}");
    }
    // The touch is read within the body's tolerance, 1e-5 (`ZONE_TOL_3D`): the insets, 20 - 2t
    // across their axes 18 apart, cross by no more than it from t = 1 - 1e-5 / 2 = 0.999995.
    // At 0.999996 they cross by 8e-6, so that wall is refused as parting them; at 0.999994 by
    // 1.2e-5, so whatever the shell gives there, it is not that refusal.
    let parted = |e: &Error| {
        matches!(
            e,
            Error::OffsetRefused {
                why: crate::OffsetRefusal::BossInsetsPart { .. },
                ..
            }
        )
    };
    let b = body();
    let e = shell(&b, &order(&b), &[], -0.999996).unwrap_err();
    assert!(parted(&e), "{e:?}");
    let b = body();
    if let Err(e) = shell(&b, &order(&b), &[], -0.999994) {
        assert!(!parted(&e), "{e:?}");
    }
}

/// A shell keeps its rounds by their definitions. The shell's working copy is the body
/// itself, definitions included, so a round's offset is the round of the moved radius on the
/// offset supports (`Surface::create_offset_surface`, solidcore #2487), not a generic offset of
/// its net. A cylinder r 20, z -20..20 with its bottom rim rounded r 10.3, shelled 2 in and
/// open at the top: both round faces stay blends, the outer one r 10.3 and the cavity's r 8.3.
#[test]
fn a_shell_keeps_its_rounds_as_blends_of_the_moved_radius() {
    all_fixes();
    let body = make_cylinder([0.0, 0.0, -20.0], 20.0, 40.0).unwrap();
    // the bottom rim, away from the cylinder's seam at x = 20, y = 0
    let rim = edge_at(&body, [0.0, 20.0, -20.0]);
    blend(&body, Blend::Round, &[rim], &[10.3], &[], Corners::Filled).unwrap();
    let o = order(&body);
    let open = face(&body, &o, |bx| {
        (bx.min().z - 20.0).abs() < 1e-9 && (bx.max().z - 20.0).abs() < 1e-9
    });
    shell(&body, &o, &[open], -2.0).unwrap();
    let (record, _) = body.to_record().unwrap();
    let kinds: Vec<&str> = record
        .faces
        .iter()
        .map(|f| match &f.surface {
            solidcore_record::brep::Surface::Plane { .. } => "plane",
            solidcore_record::brep::Surface::Cylinder { .. } => "cylinder",
            solidcore_record::brep::Surface::Torus { .. } => "torus",
            solidcore_record::brep::Surface::Spline { .. } => "spline",
            solidcore_record::brep::Surface::RationalSpline { .. } => "rational_spline",
            solidcore_record::brep::Surface::Blend { .. } => "blend",
            _ => "other",
        })
        .collect();
    let mut radii = Vec::new();
    for f in &record.faces {
        let solidcore_record::brep::Surface::Blend { definition } = &f.surface else {
            continue;
        };
        radii.push(match definition.as_ref() {
            solidcore_record::brep::blend::BlendDefinition::Procedural(d) => match &d.radius {
                solidcore_record::brep::blend::RadiusRecord::Constant { offsets } => {
                    offsets[0].abs()
                }
                solidcore_record::brep::blend::RadiusRecord::Law(_)
                | solidcore_record::brep::blend::RadiusRecord::Edge
                | solidcore_record::brep::blend::RadiusRecord::EqualSetback => continue,
            },
            solidcore_record::brep::blend::BlendDefinition::ExactRound(d) => d.radius,
            // an offset sheet is no round: it has no radius
            solidcore_record::brep::blend::BlendDefinition::Offset(_)
            | solidcore_record::brep::blend::BlendDefinition::BlendOffset(_) => continue,
        });
    }
    radii.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(
        radii.len(),
        2,
        "round faces kept as blends, radii {radii:?}; face kinds {kinds:?}"
    );
    assert!(
        (radii[0] - 8.3).abs() < 1e-9,
        "cavity round radius {} for 8.3",
        radii[0]
    );
    assert!(
        (radii[1] - 10.3).abs() < 1e-9,
        "outer round radius {} for 10.3",
        radii[1]
    );
}

/// A cylinder r `r` from `z = bottom` to 40, cut by the plane through `(0, 0, 25 - drop)`
/// tilted 20° about the x axis (its normal `(0, -sin 20°, cos 20°)`, `drop` along it), its
/// slanted rim rounded `round`. The round between the plane and the cylinder at a slant
/// is of an exact class whose net is a rational B-spline (its spine an ellipse).
#[allow(clippy::disallowed_methods)] // the fixture's placement, not ops geometry
fn slanted_rim_cylinder(r: f64, bottom: f64, drop: f64, round: f64) -> Body {
    let tilt = 20f64.to_radians();
    let cylinder = make_cylinder([0.0, 0.0, bottom], r, 40.0 - bottom).unwrap();
    let cap = make_box([-60.0, -60.0, 25.0 - drop], [120.0, 120.0, 60.0 + drop]).unwrap();
    cap.transform(&crate::affine::rotation([0.0, 0.0, 25.0], [1.0, 0.0, 0.0], tilt).unwrap())
        .unwrap();
    let body = crate::boolean::boolean(cylinder, cap, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    // the rim where it crosses y = 0 on the tilted plane, at x = -r: away from the
    // cylinder's seam at x = r
    let rim = edge_at(&body, [-r, 0.0, 25.0 - drop / det::cos(tilt)]);
    blend(&body, Blend::Round, &[rim], &[round], &[], Corners::Filled).unwrap();
    body
}

/// The radii of the faces of `b` that are rounds of an exact class, in rising order.
fn exact_round_radii(b: &Body) -> Vec<f64> {
    let (record, _) = b.to_record().unwrap();
    let mut radii: Vec<f64> = record
        .faces
        .iter()
        .filter_map(|f| match &f.surface {
            solidcore_record::brep::Surface::Blend { definition } => match definition.as_ref() {
                solidcore_record::brep::blend::BlendDefinition::ExactRound(d) => Some(d.radius),
                _ => None,
            },
            _ => None,
        })
        .collect();
    radii.sort_by(f64::total_cmp);
    radii
}

/// A shell offsets a round of an exact class whose net is a B-spline (solidcore#3424: a
/// round on a slanted rim refused every wall since the shell kept the rounds' definitions).
/// That round's own offset is the round of the moved radius about the same centre line, a
/// net of the round's own spans that keeps its definition (tangency-labs/solidcraft#25065:
/// it was the offset surface of the round's net, kept without a definition, which the shell
/// then fitted with a net of as many spans as its tolerance asked for).
/// The body is convex, so a closed shell of wall 1 leaves the cavity of its points at least
/// 1 inside: the same construction on the faces moved in by 1, the cylinder r 9 from z = 1,
/// the plane moved 1 along its normal and the rim's round 2 - 1. The shell's volume is the
/// body's less that cavity's, each volume within its relative accuracy 1e-8, and the walls
/// placed within the body's tolerance over both boundaries, each of less area than the
/// uncut cylinder's side and two of its slanted ends, 2 pi 10 40 + 2 pi 10² / cos 20°. Its
/// rounds of an exact class are the rim's, r 2, and one of the cavity for each of them,
/// r 2 - 1 (each radius to 1e-12, the rounding a round's radius is recorded with).
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_round_on_a_slanted_rim_shells_to_its_round_of_the_moved_radius() {
    all_fixes();
    let body = slanted_rim_cylinder(10.0, 0.0, 0.0, 2.0);
    let cavity = slanted_rim_cylinder(9.0, 1.0, 1.0, 1.0);
    let (outer, inner) = (volume(&body), volume(&cavity));
    let rim = exact_round_radii(&body);
    assert!(
        !rim.is_empty() && rim.iter().all(|r| (r - 2.0).abs() < 1e-12),
        "the rim's rounds before the shell: {rim:?}"
    );
    shell(&body, &order(&body), &[], -1.0).unwrap();
    let rounds = exact_round_radii(&body);
    let (cavity, kept): (Vec<f64>, Vec<f64>) = rounds.iter().partition(|r| **r < 1.5);
    assert_eq!(
        (cavity.len(), kept.len()),
        (rim.len(), rim.len()),
        "a cavity round for each of the rim's: {rounds:?}"
    );
    assert!(
        cavity.iter().all(|r| (r - 1.0).abs() < 1e-12)
            && kept.iter().all(|r| (r - 2.0).abs() < 1e-12),
        "the cavity's rounds r 2 - 1 and the rim's r 2: {rounds:?}"
    );
    assert!(body.is_manifold_solid().unwrap());
    body.check_solid().unwrap();
    let report = body.check(crate::CheckLevel::All).unwrap();
    assert_eq!(report.failures, 0, "{}", report.text);
    let measured = volume(&body);
    let area = 2.0 * PI * 10.0 * 40.0 + 2.0 * PI * 100.0 / det::cos(20f64.to_radians());
    let bound = 1e-8 * (outer + inner + measured) + body.tolerance().unwrap() * 2.0 * area;
    assert!(
        (measured - (outer - inner)).abs() <= bound,
        "{measured} vs {} within {bound}",
        outer - inner
    );
}

/// A box `2 hx` by `2 hy` about the z axis from `z = bottom` to 800, its four upright edges
/// rounded `corner`, cut by the plane through `(0, 0, 500 - drop)` tilted 20° about the x
/// axis (its normal `(0, -sin 20°, cos 20°)`, `drop` along it) and its whole rim rounded
/// `round`: a tangent chain of eight rounds, four between the tilted plane and a side
/// (cylinders) and four between it and an upright round (of an exact class whose net is a
/// rational B-spline), each ending where the next begins.
#[allow(clippy::disallowed_methods)] // the fixture's placement, not ops geometry
fn slanted_box_with_a_rounded_rim(
    [hx, hy]: [f64; 2],
    corner: f64,
    bottom: f64,
    drop: f64,
    round: f64,
) -> Body {
    let tilt = 20f64.to_radians();
    let body = make_box([-hx, -hy, bottom], [2.0 * hx, 2.0 * hy, 800.0 - bottom]).unwrap();
    let uprights: Vec<usize> = [[hx, hy], [-hx, hy], [-hx, -hy], [hx, -hy]]
        .iter()
        .map(|c| edge_at(&body, [c[0], c[1], 400.0]))
        .collect();
    blend(
        &body,
        Blend::Round,
        &uprights,
        &[corner],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let cap = make_box(
        [-1200.0, -1200.0, 500.0 - drop],
        [2400.0, 2400.0, 1200.0 + drop],
    )
    .unwrap();
    cap.transform(&crate::affine::rotation([0.0, 0.0, 500.0], [1.0, 0.0, 0.0], tilt).unwrap())
        .unwrap();
    let body = crate::boolean::boolean(body, cap, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    // the rim's edges at their middles: the tilted plane is z = 500 - drop / cos 20° + y tan 20°,
    // and an upright round's middle is corner (1 - 1 / sqrt 2) in from the box's corner
    let z = |y: f64| 500.0 - drop / det::cos(tilt) + y * det::tan(tilt);
    let d = corner * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
    let (cx, cy) = (hx - d, hy - d);
    let rim: Vec<usize> = [
        [0.0, hy],
        [0.0, -hy],
        [hx, 0.0],
        [-hx, 0.0],
        [cx, cy],
        [-cx, cy],
        [-cx, -cy],
        [cx, -cy],
    ]
    .iter()
    .map(|p| edge_at(&body, [p[0], p[1], z(p[1])]))
    .collect();
    blend(&body, Blend::Round, &rim, &[round], &[], Corners::Filled).unwrap();
    body
}

/// tangency-labs/solidcraft#25065: a shell proves the trims along the ends of its cavity's
/// rounds in the pieces of any other trim. The shell extends each cavity round's net past
/// its ends before it cuts the cavity's faces by each other, so the edge where a round of a
/// tangent chain ends on the next lies on a join of its net (a knot of full multiplicity,
/// the net smooth across it), and the edge's trim crosses the join by rounding in every
/// piece of the bound that lets a Boolean keep it. Such a piece was bounded to the first
/// order only, 175,729 pieces in this shell; on the join's one side continued it is
/// bounded to the second order as a piece beside the join, 22,418 pieces
/// (`solidcore::kernel::WorkCounters::trim_bisection_pieces`; the limit below is twice
/// that, for another platform's rounding).
///
/// The body is convex, so as for
/// [`a_round_on_a_slanted_rim_shells_to_its_round_of_the_moved_radius`] a closed shell of
/// wall 2 leaves the cavity of the same construction on the faces moved in by 2 (the box
/// 596 by 396 from z = 2, its upright rounds 100 - 2, the tilted plane moved 2 along its
/// normal and the rim's round 40 - 2), and the shell's volume is the body's less that
/// cavity's, each within its relative accuracy 1e-8 and the walls placed within the body's
/// tolerance over both boundaries (each of less area than the uncut box's sides and bottom
/// and its slanted top, 2 (600 + 400) 800 + 600 x 400 + 600 x 400 / cos 20°).
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_chain_of_rounds_shells_with_the_trims_along_their_ends_proved_as_any_other() {
    all_fixes();
    let body = slanted_box_with_a_rounded_rim([300.0, 200.0], 100.0, 0.0, 0.0, 40.0);
    let cavity = slanted_box_with_a_rounded_rim([298.0, 198.0], 98.0, 2.0, 2.0, 38.0);
    let (outer, inner) = (volume(&body), volume(&cavity));
    let o = order(&body);
    let (shelled, pieces) = session::counted(
        solidcore::kernel::WorkCounters::trim_bisection_pieces,
        || shell(&body, &o, &[], -2.0),
    );
    shelled.unwrap();
    assert!(body.is_manifold_solid().unwrap());
    body.check_solid().unwrap();
    let report = body.check(crate::CheckLevel::All).unwrap();
    assert_eq!(report.failures, 0, "{}", report.text);
    let measured = volume(&body);
    let area = 2.0 * 1000.0 * 800.0 + 240_000.0 + 240_000.0 / det::cos(20f64.to_radians());
    let bound = 1e-8 * (outer + inner + measured) + body.tolerance().unwrap() * 2.0 * area;
    assert!(
        (measured - (outer - inner)).abs() <= bound,
        "{measured} vs {} within {bound}",
        outer - inner
    );
    assert!(
        pieces <= 45_000,
        "{pieces} pieces to bound the shell's trims"
    );
}

#[test]
fn a_cylinder_shells_open_at_its_top() {
    all_fixes();
    // r 5, h 10, t 1: pi r^2 h - pi (r - t)^2 (h - t)
    let c = make_cylinder([0.0; 3], 5.0, 10.0).unwrap();
    let o = order(&c);
    let at = face(&c, &o, |bx| {
        (bx.min().z - 10.0).abs() < 1e-9 && (bx.max().z - 10.0).abs() < 1e-9
    });
    shell(&c, &o, &[at], -1.0).unwrap();
    assert!(rel(volume(&c), PI * 25.0 * 10.0 - PI * 16.0 * 9.0) < 1e-9);
}

/// A capsule end: a cylinder r 5 from `base` up 10 along z, capped by the half ball r 5
/// about the cylinder's top centre, which runs smoothly into the side along the circle there.
fn capsule(base: [f64; 3]) -> Body {
    let side = make_cylinder(base, 5.0, 10.0).unwrap();
    let ball = make_sphere([base[0], base[1], base[2] + 10.0], 5.0).unwrap();
    crate::boolean::boolean(side, ball, crate::BooleanOp::Union)
        .unwrap()
        .unwrap()
}

/// The capsule shelled `t` inward, open at its dome (#13704). The side's offset, the cylinder
/// r 5 - t, runs on past the circle where the dome begins until it meets the dome's sphere,
/// h = sqrt(25 - (5 - t)^2) above that circle; the cavity is that cylinder from the moved
/// bottom, t above the base, up to there, and the cap of the ball above it, of height 5 - h.
/// The rim is the zone of the sphere between the two circles. It was cut flat at the circle
/// where the dome begins (V = 250 pi - pi (5 - t)^2 (10 - t)): the tangent edge between the
/// side and the open dome was bridged from the edge to its offset, though the offset
/// continued reaches the dome.
///
/// V = 1000 pi / 3 - pi (5 - t)^2 (10 - t + h) - pi (5 - h)^2 (15 - (5 - h)) / 3;
/// A = 125 pi outside + 10 pi h on the zone + 2 pi (5 - t) (10 - t + h) + pi (5 - t)^2 inside.
/// For t = 1: h = 3, V = 124 pi, A = 267 pi. For t = 2: h = 4, V = 662 pi / 3, A = 246 pi.
/// The same at t = 4.5, h = sqrt(24.75), and 2000 from the origin.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_capsule_shelled_open_at_its_dome_keeps_the_dome_up_to_the_inner_wall() {
    all_fixes();
    // the last base is far from the origin: the decision scales with the body, not its place
    for (base, t, h) in [
        ([0.0; 3], 1.0, 3.0),
        ([0.0; 3], 2.0, 4.0),
        // a wall most of the radius: the inner wall r 0.5 meets the dome near its top
        ([0.0; 3], 4.5, 24.75_f64.sqrt()),
        ([2.0e3, -1.0e3, 3.0e3], 1.0, 3.0),
    ] {
        let (r, cap): (f64, f64) = (5.0 - t, 5.0 - h);
        let v =
            1000.0 * PI / 3.0 - PI * r * r * (10.0 - t + h) - PI * cap * cap * (15.0 - cap) / 3.0;
        let a = 125.0 * PI + 10.0 * PI * h + 2.0 * PI * r * (10.0 - t + h) + PI * r * r;
        let b = capsule(base);
        assert!(rel(volume(&b), 1000.0 * PI / 3.0) < 1e-9, "{}", volume(&b));
        let o = order(&b);
        let top = base[2] + 15.0;
        let dome = face(&b, &o, |bx| (bx.max().z - top).abs() < 1e-6);
        if let Err(e) = shell(&b, &o, &[dome], -t) {
            panic!("{base:?} {t}: {e:?}");
        }
        assert!(b.is_manifold_solid().unwrap(), "{base:?} {t}");
        assert_eq!(
            b.check(crate::CheckLevel::All).unwrap().failures,
            0,
            "{base:?} {t}"
        );
        // away from the origin the coordinates' rounding is 1e-12 of the body's size
        let bound = if base[0] == 0.0 { 1e-9 } else { 1e-8 };
        assert!(
            rel(volume(&b), v) < bound,
            "{base:?} {t}: {} {v}",
            volume(&b)
        );
        let area = b.area(1e-8).unwrap();
        assert!(rel(area, a) < bound, "{base:?} {t}: {area} {a}");
        let (record, o) = b.to_record().unwrap();
        let spheres: Vec<usize> = (0..record.faces.len())
            .filter(|&i| {
                matches!(
                    record.faces[i].surface,
                    solidcore_record::brep::Surface::Sphere { .. }
                )
            })
            .collect();
        assert_eq!(spheres.len(), 1, "{base:?} {t}: the dome's zone");
        let k = Kernel::default();
        let zone = face_bounding_box(&k, &b.lock(), o.faces[spheres[0]], true).unwrap();
        let (low, high) = (base[2] + 10.0, base[2] + 10.0 + h);
        assert!(
            (zone.min().z - low).abs() < 1e-6 && (zone.max().z - high).abs() < 1e-6,
            "{base:?} {t}: the zone runs from {} to {}",
            zone.min().z,
            zone.max().z
        );
    }
}

/// A pin of radius 5 and height 10 standing on `base`, with a ball end of radius 5 at 10 above
/// it, halved along the plane y = base y (that side's far half kept); `turned`, the ball turned
/// a quarter of a right angle about the x axis first, so neither of its poles is on the cut or
/// on the circle where it meets the pin.
#[allow(clippy::disallowed_methods)] // the test's own input, not ops geometry
fn halved_ball_pin(turned: bool, base: [f64; 3]) -> Body {
    let [x, y, z] = base;
    let ball = make_sphere([0.0; 3], 5.0).unwrap();
    let (s, c) = if turned {
        det::sin_cos(PI / 4.0)
    } else {
        (0.0, 1.0)
    };
    ball.transform(&[
        [1.0, 0.0, 0.0, 0.0],
        [0.0, c, s, 0.0],
        [0.0, -s, c, 0.0],
        [x, y, z + 10.0, 1.0],
    ])
    .unwrap();
    let pin = crate::boolean::boolean(
        make_cylinder(base, 5.0, 10.0).unwrap(),
        ball,
        crate::BooleanOp::Union,
    )
    .unwrap()
    .unwrap();
    let half = make_box([x - 6.0, y - 6.0, z - 1.0], [12.0, 6.0, 17.0]).unwrap();
    crate::boolean::boolean(pin, half, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// The halved pins of [`a_ball_ended_pins_dome_moves_out_and_its_flat_face_drafts`]: at the
/// origin, poles on the cut or turned off it, and 2000 from the origin.
const PINS: [(bool, [f64; 3]); 3] = [
    (false, [0.0; 3]),
    (true, [0.0; 3]),
    (false, [2.0e3, -1.0e3, 3.0e3]),
];

/// How closely the volume and area integrators meet a halved pin's closed forms: its own area
/// is 100 pi + 100, met to 1e-9 with the poles on the cut, but only to 1e-7 on the turned
/// ball's sphere (it measures it 6e-8 short); away from the origin the coordinates' rounding is
/// 1e-12 of the body's size, and the bound 1e-8, as for the capsule above.
fn pin_bounds(turned: bool, base: [f64; 3]) -> (f64, f64) {
    let volume = if base == [0.0; 3] { 1e-9 } else { 1e-8 };
    let area = if turned { 1e-7 } else { volume };
    (volume, area)
}

/// The halved pin `b` checked against its closed forms before a move; its counts.
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn check_pin(b: &Body, turned: bool, base: [f64; 3]) -> [usize; 3] {
    let (bound, area_bound) = pin_bounds(turned, base);
    let v = 500.0 * PI / 3.0;
    assert!(
        rel(volume(b), v) < bound,
        "{base:?} {turned}: {}",
        volume(b)
    );
    let (area, input) = (b.area(1e-8).unwrap(), 100.0 * PI + 100.0);
    assert!(
        rel(area, input) < area_bound,
        "{base:?} {turned}: {area} {input}"
    );
    b.counts().unwrap()
}

/// `b` after a move: a valid solid with the counts `counts`, the volume `v` and the area `a`.
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn check_moved_pin(b: &Body, counts: [usize; 3], (v, a): (f64, f64), turned: bool, base: [f64; 3]) {
    let (bound, area_bound) = pin_bounds(turned, base);
    assert!(b.is_manifold_solid().unwrap(), "{base:?} {turned}");
    assert_eq!(
        b.check(crate::CheckLevel::All).unwrap().failures,
        0,
        "{base:?} {turned}"
    );
    assert_eq!(
        b.counts().unwrap(),
        counts,
        "{base:?} {turned}: the faces, edges and vertices"
    );
    assert!(
        rel(volume(b), v) < bound,
        "{base:?} {turned}: {} {v}",
        volume(b)
    );
    let area = b.area(1e-8).unwrap();
    assert!(rel(area, a) < area_bound, "{base:?} {turned}: {area} {a}");
}

/// solidcore#3480: a ball-ended pin halved along its axis, its dome moved out 0.5 and its flat
/// face drafted 3 degrees, poles on the cut or not, near the origin or far from it. Both were
/// refused with an uncertified reach: the ball meets the pin in a tangent circle, which
/// Krawczyk's operator cannot prove.
///
/// The dome moved out is the sphere of radius R = 5.5 about the ball's centre; the pin's side,
/// kept, runs on along its rulings up to where it meets it, h = sqrt(R^2 - 25) = sqrt(5.25)
/// above the old circle (the cut on the sphere's side: the other circle, h below, would leave
/// the side short and the ball wider than the pin under it), and the cap above, of height
/// c = R - h, is the dome. Halved:
/// V = (25 pi (10 + h) + pi c^2 (3 R - c) / 3) / 2;
/// A = 5 pi (10 + h) on the side + pi R c on the cap + 25 pi / 2 on the bottom + the flat face,
/// the rectangle 10 (10 + h) and the circle's segment above, R^2 acos(h / R) - 5 h.
/// The move keeps every face, edge and vertex.
///
/// The flat face drafted 3 degrees about the neutral plane through the base, along +z, leans
/// into the body: the plane y - y0 = (z - z0) tan 3. The body is the halved pin less the wedge
/// between the cut and that plane, the same as the pin cut by a box turned 3 degrees about the
/// x axis (both volumes integrated to 1e-8), with the same faces, edges and vertices but for the
/// ball's seam where a pole was on the cut.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_ball_ended_pins_dome_moves_out_and_its_flat_face_drafts() {
    all_fixes();
    for (turned, base) in PINS {
        let b = halved_ball_pin(turned, base);
        let counts = check_pin(&b, turned, base);
        let o = order(&b);
        // the dome's top is 15 high, as the flat face's is, but it runs out to 5 across the cut
        let dome = face(&b, &o, |bx| {
            (bx.max().z - base[2] - 15.0).abs() < 1e-6 && bx.max().y - base[1] > 1.0
        });
        if let Err(e) = offset_faces(&b, &o, &[dome], 0.5) {
            panic!("{base:?} {turned}: offset {e:?}");
        }
        let (r, h) = (5.5_f64, 5.25_f64.sqrt());
        let c = r - h;
        let v = (25.0 * PI * (10.0 + h) + PI * c * c * (3.0 * r - c) / 3.0) / 2.0;
        let a = 5.0 * PI * (10.0 + h)
            + PI * r * c
            + 12.5 * PI
            + 10.0 * (10.0 + h)
            + r * r * det::acos(h / r)
            - 5.0 * h;
        check_moved_pin(&b, counts, (v, a), turned, base);

        let b = halved_ball_pin(turned, base);
        let o = order(&b);
        let flat = face(&b, &o, |bx| {
            (bx.min().y - base[1]).abs() < 1e-9 && (bx.max().y - base[1]).abs() < 1e-9
        });
        let angle = 3.0_f64.to_radians();
        let up = [0.0, 0.0, 1.0];
        if let Err(e) = super::draft(&b, &o, &[flat], base, up, up, angle) {
            panic!("{base:?} {turned}: draft {e:?}");
        }
        assert!(b.is_manifold_solid().unwrap(), "{base:?} {turned}");
        assert_eq!(
            b.check(crate::CheckLevel::All).unwrap().failures,
            0,
            "{base:?} {turned}"
        );
        // with a pole on the cut the drafted face leaves it, and the ball is placed again with
        // its poles off the rim (solidcore#3478): its seam runs from a pole now inside the
        // face to the rim, one edge more and the rim edge split, two vertices more
        let [f, e, v] = counts;
        let drafted = if turned { counts } else { [f, e + 2, v + 2] };
        assert_eq!(
            b.counts().unwrap(),
            drafted,
            "{base:?} {turned}: the faces, edges and vertices"
        );
        // the half space below the drafted plane: a box below y' = 0 in the frame turned 3
        // degrees about x through the base
        let wedge = make_box([-10.0, -10.0, -5.0], [20.0, 10.0, 30.0]).unwrap();
        let (s, c) = det::sin_cos(angle);
        let [x, y, z] = base;
        wedge
            .transform(&[
                [1.0, 0.0, 0.0, 0.0],
                [0.0, c, -s, 0.0],
                [0.0, s, c, 0.0],
                [x, y, z, 1.0],
            ])
            .unwrap();
        let expected = crate::boolean::boolean(
            halved_ball_pin(turned, base),
            wedge,
            crate::BooleanOp::Subtract,
        )
        .unwrap()
        .unwrap();
        let v = volume(&expected);
        assert!(
            rel(volume(&b), v) < 1e-8,
            "{base:?} {turned}: {} {v}",
            volume(&b)
        );
    }
}

/// solidcore#3480, the other way round: the halved pin's side moved in 0.5, the ball kept. The
/// side, of radius 4.5 now, meets the ball on two circles k = sqrt(25 - 4.5^2) = sqrt(4.75)
/// either side of the old one; the cut is on the ball's side again, the side running on along
/// its rulings up to 10 + k, the ball's cap above it, of height c = 5 - k. Halved:
/// V = (20.25 pi (10 + k) + pi c^2 (15 - c) / 3) / 2;
/// A = 4.5 pi (10 + k) on the side + 5 pi c on the cap + 20.25 pi / 2 on the bottom + the
/// flat face, the rectangle 9 (10 + k) and the circle's segment above, 25 acos(k / 5) - 4.5 k.
/// The move keeps every face, edge and vertex.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_ball_ended_pins_side_moves_in_and_its_ball_follows() {
    all_fixes();
    for (turned, base) in PINS {
        let b = halved_ball_pin(turned, base);
        let counts = check_pin(&b, turned, base);
        let o = order(&b);
        // the side runs from the base up to 10, out to 5 across the cut
        let side = face(&b, &o, |bx| {
            (bx.max().z - base[2] - 10.0).abs() < 1e-6
                && (bx.min().z - base[2]).abs() < 1e-6
                && bx.max().y - base[1] > 1.0
        });
        if let Err(e) = offset_faces(&b, &o, &[side], -0.5) {
            panic!("{base:?} {turned}: offset {e:?}");
        }
        let k = 4.75_f64.sqrt();
        let c = 5.0 - k;
        let v = (20.25 * PI * (10.0 + k) + PI * c * c * (15.0 - c) / 3.0) / 2.0;
        let a = 4.5 * PI * (10.0 + k)
            + 5.0 * PI * c
            + 10.125 * PI
            + 9.0 * (10.0 + k)
            + 25.0 * det::acos(k / 5.0)
            - 4.5 * k;
        check_moved_pin(&b, counts, (v, a), turned, base);
    }
}

fn drilled_half_torus(center: f64) -> Body {
    let torus = crate::make_torus([0.0; 3], 30.0, 8.0).unwrap();
    let upper = make_box([-40.0, -40.0, 0.0], [80.0, 80.0, 16.0]).unwrap();
    let half = crate::boolean::boolean(torus, upper, crate::BooleanOp::Intersect)
        .unwrap()
        .unwrap();
    let drill = make_cylinder([center, 0.0, 0.0], 0.95, 4.0).unwrap();
    crate::boolean::boolean(half, drill, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// Stress corpus S1983: the blind hole leaves 0.00002 mm at the outer rim of a
/// half torus. Opening the annular bottom must produce a closed hollow body.
#[test]
fn a_half_torus_with_a_blind_hole_shells_open_at_its_bottom() {
    crate::test_corpus::rig_fixes();
    let body = drilled_half_torus(37.049_98);
    let input_report = body.copy().unwrap().check(crate::CheckLevel::All).unwrap();
    assert!(input_report.is_valid(), "{}", input_report.text);
    let o = order(&body);
    let bottom = face(&body, &o, |bx| {
        bx.min().z.abs() < 1e-9 && bx.max().z.abs() < 1e-9
    });
    shell(&body, &o, &[bottom], -0.8).unwrap();
    let report = body.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    // Half-torus wall volume minus the original drill/torus overlap, plus the
    // expanded drill/cavity overlap; the polar integral is derived in the finding.
    let actual = volume(&body);
    assert!(
        rel(actual, 3_607.142_961_425_14) < 1e-9,
        "shell volume {actual:.17}"
    );
}

/// `f` integrated over `[a, b]` by 5-point Gauss-Legendre on 400 pieces, after
/// `x = a + (b - a) (3 u^2 - 2 u^3)`, which makes an integrand vanishing as a power 3/2 at
/// either end (a lens opening from, or closing to, a point) smooth in `u`.
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn integral(a: f64, b: f64, f: impl Fn(f64) -> f64) -> f64 {
    let inner = (5.0 - 2.0 * (10.0_f64 / 7.0).sqrt()).sqrt() / 3.0;
    let outer = (5.0 + 2.0 * (10.0_f64 / 7.0).sqrt()).sqrt() / 3.0;
    let w_inner = (322.0 + 13.0 * 70.0_f64.sqrt()) / 900.0;
    let w_outer = (322.0 - 13.0 * 70.0_f64.sqrt()) / 900.0;
    let nodes = [
        (0.0, 128.0 / 225.0),
        (inner, w_inner),
        (-inner, w_inner),
        (outer, w_outer),
        (-outer, w_outer),
    ];
    let pieces = 400;
    let h = 1.0 / f64::from(pieces);
    let mut sum = 0.0;
    for i in 0..pieces {
        let mid = (f64::from(i) + 0.5) * h;
        for (x, w) in nodes {
            let u = mid + 0.5 * h * x;
            let at = a + (b - a) * u * u * (3.0 - 2.0 * u);
            sum += 0.5 * h * w * f(at) * (b - a) * 6.0 * u * (1.0 - u);
        }
    }
    sum
}

/// The area of the disc of radius `r` beyond a chord `d` from its centre (none when `d >= r`).
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn disc_segment(r: f64, d: f64) -> f64 {
    if d >= r {
        return 0.0;
    }
    r * r * det::acos(d / r) - d * (r * r - d * d).sqrt()
}

/// The area of the rectangle `|x| <= a`, `|y| <= b` inside the disc of radius `r` about its
/// centre: the disc less its segments beyond the four sides, each corner's part beyond two
/// sides taken twice and given back, `F(x) = (x sqrt(r^2 - x^2) + r^2 asin(x / r)) / 2` the
/// area under the circle from 0 to x.
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn rectangle_in_disc(r: f64, a: f64, b: f64) -> f64 {
    let under = |x: f64| 0.5 * (x * (r * r - x * x).sqrt() + r * r * det::asin(x / r));
    let corner = if r * r > a * a + b * b {
        let reach = (r * r - b * b).sqrt();
        under(reach) - under(a) - b * (reach - a)
    } else {
        0.0
    };
    PI * r * r - 2.0 * disc_segment(r, a) - 2.0 * disc_segment(r, b) + 4.0 * corner
}

/// A 40 x 38 x 100 block (|x| <= 20, |y| <= 19, 0 <= z <= 100) cut by the ball of r 55 about
/// (0, 0, 50), which takes its eight vertical corners at the bottom and the top, with the
/// sixteen edges where the sphere meets the sides rounded r 1, shelled 1 in and open at the
/// top. Each round collapses onto its spine (an inset by its radius), and the faces beside it
/// meet across it. At each corner the two rounds meet each other along a mitre, and the block
/// not being square, a round there also touches the side beyond its own on a sliver: a round of
/// five edges, whose rails are its two edges tangent to the sphere and its side (not opposite
/// in a loop of four, as a lone round's are).
///
/// Every rounded edge is convex and the wall is the rounds' radius, so the cavity is the inset
/// of the sharp body: the points with |x| < 19, |y| < 18 and z > 1 inside the ball of r 54,
/// up to the open top. The shell takes that much away: the integral over z in (1, 100) of the
/// area of the 38 x 36 rectangle inside the circle of radius sqrt(54^2 - (z - 50)^2)
/// (`rectangle_in_disc`), split where the circle passes the rectangle's corners.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle and edge picks, not ops geometry
fn an_inset_by_the_rounds_radius_mates_across_rounds_that_meet_at_a_corner() {
    crate::test_corpus::rig_fixes();
    let block = make_box([-20.0, -19.0, 0.0], [40.0, 38.0, 100.0]).unwrap();
    let ball = make_sphere([0.0, 0.0, 50.0], 55.0).unwrap();
    let body = crate::boolean::boolean(block, ball, crate::BooleanOp::Intersect)
        .unwrap()
        .unwrap();
    // a point of each sphere-to-side edge, on x = +-20 or y = +-19, at the bottom and the top
    let mut edges = Vec::new();
    for (sx, sy) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
        for [x, y] in [[20.0 * sx, 17.0 * sy], [18.0 * sx, 19.0 * sy]] {
            let h = (55.0_f64 * 55.0 - x * x - y * y).sqrt();
            edges.push(edge_at(&body, [x, y, 50.0 - h]));
            edges.push(edge_at(&body, [x, y, 50.0 + h]));
        }
    }
    blend(
        &body,
        Blend::Round,
        &edges,
        &[1.0; 16],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let before = volume(&body);
    let o = order(&body);
    let open = face(&body, &o, |bx| {
        (bx.min().z - 100.0).abs() < 1e-9 && (bx.max().z - 100.0).abs() < 1e-9
    });
    shell(&body, &o, &[open], -1.0).unwrap();
    let report = body.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let section = |z: f64| {
        rectangle_in_disc(
            (54.0_f64 * 54.0 - (z - 50.0) * (z - 50.0)).sqrt(),
            19.0,
            18.0,
        )
    };
    // the circle passes the rectangle's corners, sqrt(19^2 + 18^2) out, at z = 50 -+ sqrt(54^2 - 685)
    let corners = (54.0_f64 * 54.0 - 685.0).sqrt();
    let cavity = integral(1.0, 50.0 - corners, section)
        + integral(50.0 - corners, 50.0 + corners, section)
        + integral(50.0 + corners, 100.0, section);
    let removed = before - volume(&body);
    assert!(
        rel(removed, cavity) < 1e-9,
        "the shell took {removed:.17} away, the cavity is {cavity:.17}"
    );
}

/// The area two discs of radii `big` and `r`, centres `d` apart, share.
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn discs_overlap(big: f64, r: f64, d: f64) -> f64 {
    if d >= big + r {
        return 0.0;
    }
    if d <= (big - r).abs() {
        return PI * det::powi(big.min(r), 2);
    }
    let a = r * r * det::acos((d * d + r * r - big * big) / (2.0 * d * r));
    let b = big * big * det::acos((d * d + big * big - r * r) / (2.0 * d * big));
    let c = 0.5 * ((-d + r + big) * (d + r - big) * (d - r + big) * (d + r + big)).sqrt();
    a + b - c
}

/// A frustum about +Z, r 100 at z = 0 to r 100 - 200 tan 18° at z = 200 (its side 18° off the
/// axis), with a hole of r 5 from z = 150 up through the top, its axis 32 out at 85° from +X:
/// it reaches r 37, past the rim's 35.02, so it breaks out through the side near the top. The
/// hole's wall is one periodic face whose seam, at +X from its axis, is 85° round from the
/// hole's outermost line. Shelled 2 in, open at the bottom.
///
/// The edge where the side meets the hole's wall is a U from the top down to z ~ 194 and back.
/// Its offset, where the side's offset meets the wall's (r 7), runs from the top's offset
/// (z = 198) at 83° either way round the hole from its outermost line, down to z ~ 181; on the
/// extended surfaces it goes on up past the top's offset and crosses the wall's seam at 85°,
/// z ~ 198.7. The seam cuts the intersection there into the whole U and a short piece beyond the
/// seam, above the top's offset, whose middle lies nearer the edge's middle than the U's. No
/// neighbour's offset cuts that piece: its ends are the edge's vertices dropped onto it. Taken
/// for the edge, it left the loops of the side's and the wall's offsets open (`LoopGapUncertified`).
///
/// Every edge but the open bottom's moves with its faces, so the cavity is bounded by the
/// faces' offsets alone: inside the side's offset, r 100 - z tan 18° - 2 / cos 18°, from the
/// bottom up to z = 198, less, from z = 148, the r 7 disc 32 off the axis. The shell takes
/// away the integral over z of that section's area.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle and face picks, not ops geometry
fn a_cones_side_broken_through_by_a_hole_past_its_seam_shells_to_its_closed_form() {
    crate::test_corpus::rig_fixes();
    let t18 = det::tan(18.0_f64.to_radians());
    let top = 100.0 - 200.0 * t18;
    let (c, s) = (
        det::cos(85.0_f64.to_radians()),
        det::sin(85.0_f64.to_radians()),
    );
    let cone = crate::make_cone([0.0; 3], 100.0, top, 200.0).unwrap();
    let hole = make_cylinder([32.0 * c, 32.0 * s, 150.0], 5.0, 51.0).unwrap();
    let body = crate::boolean::boolean(cone, hole, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let before = volume(&body);
    let o = order(&body);
    let bottom = face(&body, &o, |bx| {
        bx.min().z.abs() < 1e-9 && bx.max().z.abs() < 1e-9
    });
    shell(&body, &o, &[bottom], -2.0).unwrap();
    let report = body.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let inside = |z: f64| 100.0 - z * t18 - 2.0 / det::cos(18.0_f64.to_radians());
    // the r 7 disc leaves the side's offset where 32 + 7 = inside(z), z ~ 181.3: split there
    let out = (100.0 - 2.0 / det::cos(18.0_f64.to_radians()) - 39.0) / t18;
    let section = |z: f64| PI * det::powi(inside(z), 2);
    let notch = |z: f64| discs_overlap(inside(z), 7.0, 32.0);
    let cavity =
        integral(0.0, 198.0, section) - integral(148.0, out, notch) - integral(out, 198.0, notch);
    let removed = before - volume(&body);
    assert!(
        rel(removed, cavity) < 1e-9,
        "the shell took {removed:.17} away, the cavity is {cavity:.17}"
    );
}

/// solidcraft#32230: a block a 60 x 40 x 25 (times `s`) with a hole r 5 down through it, its
/// axis g short of 11 s from the face x = 0, shelled 3 s inward with its top open. The wall round
/// the hole reaches r 8 s, g past the side's offset x = 3 s: the floor's offset has two loops,
/// the sides' and the tube's, which cross at two points 2 sqrt(16 u - u²) s apart (u = g / s) at
/// the angle θ = atan(sqrt(16 u - u²) / (8 - u)). The issue's crossings at these two
/// scales were refused as walls that touch. A rigid move preserves the angle and volume.
///
/// The cavity is the box [3, 57] x [3, 37] x [3, 25] less the tube's disc, of which the segment
/// past x = 3 is in the cavity's side wall anyway: the disc's part in the cavity is
/// 64 π - (64 θ - (8 - u) sqrt(16 u - u²)), all times s². The solid has the block's bottom and
/// four sides, its top ring (round the cavity's rim and the hole's circle), the hole, the
/// cavity's floor, its sides x = 57, y = 3 and y = 37, its side x = 3 in two pieces either side
/// of the tube and the tube; the hole and the tube have three faces in all with their seam at
/// +X: 15 faces, 36 edges, 24 vertices (V - E + F - (L - F) = 0 with the two faces of more
/// than one loop, genus 1), as at an overlap of 0.0004, crossed at 0.57°, which builds.
///
/// solidcraft#32231: at `s` = 0.01 the two crossings are 0.0036 (g 2e-5) to 0.018 (g 5e-4) apart,
/// nearer than the boolean looks for a point's vertex (0.01, 0.02 here), and it made them one.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_holes_wall_crossing_the_side_wall_at_a_shallow_angle_shells_to_its_closed_form() {
    all_fixes();
    // The issue's rigid move, in Body::transform's row-vector convention.
    let turn = [
        [0.6, 0.8, 0.0, 0.0],
        [-0.224, 0.168, 0.96, 0.0],
        [0.768, -0.576, 0.28, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let far = crate::affine::translation([100_000.0, -200_000.0, 50_000.0]).unwrap();
    let mut turned_far = turn;
    turned_far[3] = far[3];
    let poses = [
        ("origin", None),
        ("turned", Some(turn)),
        ("far", Some(far)),
        ("turned+far", Some(turned_far)),
    ];

    for (s, g) in [
        (0.01, 2e-5),
        (0.01, 3e-5),
        (0.01, 1e-4),
        (0.01, 5e-4),
        (1.0, 2e-5),
        (1.0, 1e-4),
        (1000.0, 2e-5),
        (1000.0, 1e-4),
        (1000.0, 0.01),
    ] {
        let u = g / s;
        let h = det::sqrt(16.0 * u - u * u);
        let theta = det::atan2(h, 8.0 - u);
        let disc = 64.0 * PI - (64.0 * theta - (8.0 - u) * h);
        let solid = 60.0 * 40.0 * 25.0 - 25.0 * PI * 25.0 - 22.0 * (54.0 * 34.0 - disc);
        let expected = solid * s * s * s;
        for (pose, matrix) in poses {
            // At scale 1000, turning the input without translation still gives Argument
            // from shell at overlaps 2e-5, 1e-4 and 0.01 (solidcraft#32230).
            if s == 1000.0 && pose == "turned" {
                continue;
            }
            let case = format!("scale {s}, overlap {g}, {pose}");
            let block = make_box([0.0; 3], [60.0 * s, 40.0 * s, 25.0 * s]).unwrap();
            let hole = make_cylinder([11.0 * s - g, 20.0 * s, 0.0], 5.0 * s, 25.0 * s).unwrap();
            let body = crate::boolean::boolean(block, hole, crate::BooleanOp::Subtract)
                .unwrap()
                .unwrap();
            let mut opening = [52.5 * s, 20.0 * s, 25.0 * s];
            if let Some(matrix) = matrix {
                body.transform(&matrix)
                    .unwrap_or_else(|e| panic!("{case}: {e}"));
                opening = crate::affine::apply_point(&matrix, opening);
            }
            let o = order(&body);
            let top = body
                .face_at(&o, opening, 1e-6 * s)
                .unwrap()
                .unwrap_or_else(|| panic!("{case}: top face missing"));
            shell(&body, &o, &[top], -3.0 * s).unwrap_or_else(|e| panic!("{case}: {e:?}"));
            assert_eq!(body.counts().unwrap(), [15, 36, 24], "{case}");
            assert!(body.is_manifold_solid().unwrap(), "{case}");
            let report = body.check(crate::CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{case}: {}", report.text);
            let v = volume(&body);
            let error = rel(v, expected);
            println!(
                "{case}: volume {v:.17e}, expected {expected:.17e}, relative error {error:.3e}"
            );
            assert!(
                error < 1e-11,
                "{case}: {v:.17} vs {expected:.17}, {error:e} apart"
            );
        }
    }
}

/// solidcraft#31827: a pointed cone 100 high or higher could not be shelled (99.9 built). The
/// cavity of a cone of radius R and height h shelled by t is the cone's own shape, its side
/// t √(R² + h²) / R lower along the axis and its bottom, where that is closed, t higher: its
/// height is H = h - t √(R² + h²) / R, less t with the bottom closed, and its volume
/// π R² h / 3 · (H / h)³. Walls 2 and 10, where a cavity is left.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_tall_pointed_cone_shells_to_its_closed_form() {
    all_fixes();
    for (r, h) in [
        (50.0, 99.0),
        (50.0, 100.0),
        (50.0, 110.0),
        (50.0, 150.0),
        (50.0, 1000.0),
        (20.0, 110.0),
        (5.0, 300.0),
        (100.0, 100.0),
    ] {
        let whole = PI * r * r * h / 3.0;
        for t in [2.0, 10.0] {
            let lower = t * (r * r + h * h).sqrt() / r;
            if h - lower - t <= 0.0 {
                continue;
            }
            for closed in [true, false] {
                let height = h - lower - if closed { t } else { 0.0 };
                let want = whole * (1.0 - (height / h).powi(3));
                let b = crate::make_cone([0.0; 3], r, 0.0, h).unwrap();
                let bottom = through(&b, &order(&b), [0.0; 3]);
                let open = if closed { vec![] } else { vec![bottom] };
                shells_to(&b, &open, t, want, &format!("{r} x {h}, closed {closed}"));
            }
        }
    }
}

/// solidcraft#31827: the same cone, 50 x 110, standing on a 400 x 400 x 160 block, shelled
/// closed. The cavity is the block inset by t on every side and, from its top at z = 160 - t
/// up, the cone's inset: at the cone's slope, with its apex t √(R² + h²) / R below the cone's.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_block_with_a_tall_pointed_cone_on_it_shells_to_its_closed_form() {
    all_fixes();
    let (r, h) = (50.0_f64, 110.0_f64);
    let cone = |height: f64| PI * (r / h).powi(2) * height.powi(3) / 3.0;
    for t in [2.0, 10.0] {
        let block = make_box([-200.0, -200.0, 0.0], [400.0, 400.0, 160.0]).unwrap();
        let tip = crate::make_cone([0.0, 0.0, 160.0], r, 0.0, h).unwrap();
        let b = crate::boolean::boolean(block, tip, crate::BooleanOp::Union)
            .unwrap()
            .unwrap();
        let height = h + t - t * (r * r + h * h).sqrt() / r;
        let cavity = (400.0 - 2.0 * t).powi(2) * (160.0 - 2.0 * t) + cone(height);
        let want = 400.0 * 400.0 * 160.0 + cone(h) - cavity;
        shells_to(&b, &[], t, want, "cone on a block");
    }
}

/// solidcraft#32439: a 40 x 40 x 20 plate with a small cone boss on it, 3 high, shelled 3 with
/// the plate's top open. The boss is as high as the wall is thick, so its top's inset lies on
/// the open top's plane and the boss stays solid: the cavity is the plate's alone,
/// 34 x 34 x 17. The inset and the open face's copy both close the cavity there, but they read
/// as opposite sheets and their common ring was cancelled, so only the tip of the cone's inset
/// above the plane was removed. Whether the two normals are exactly opposite is rounding, so
/// the plate was hollowed or not by where the boss's seam lies: with the profile in the xz
/// plane it was, in the yz plane it was not for five of these seven sizes.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_plate_with_a_cone_boss_as_high_as_the_wall_is_hollowed() {
    use crate::sweep::{revolve, Curve};
    all_fixes();
    let (wall, h) = (3.0_f64, 3.0_f64);
    for (x, y) in [(1.0, 0.0), (0.0, 1.0)] {
        for foot in [3.2_f64, 3.3, 3.4, 3.5, 3.6, 3.7, 3.8] {
            let top = foot - 1.0;
            let at = |r: f64, z: f64| [r * x, r * y, z];
            let corners = [
                at(0.0, 20.0),
                at(foot, 20.0),
                at(top, 20.0 + h),
                at(0.0, 20.0 + h),
            ];
            let profile: Vec<Curve> = corners
                .iter()
                .zip(corners.iter().cycle().skip(1))
                .map(|(&start, &end)| Curve::Line { start, end })
                .collect();
            let boss = revolve(&profile, [0.0; 3], [0.0, 0.0, 1.0], 2.0 * PI, true).unwrap();
            let plate = make_box([-20.0, -20.0, 0.0], [40.0, 40.0, 20.0]).unwrap();
            let b = crate::boolean::boolean(plate, boss, crate::BooleanOp::Union)
                .unwrap()
                .unwrap();
            let open = face(&b, &order(&b), |x| {
                (x.min.z - 20.0).abs() < 1e-6 && (x.max.z - 20.0).abs() < 1e-6
            });
            let cone = PI * h / 3.0 * (foot * foot + foot * top + top * top);
            let want = 40.0 * 40.0 * 20.0 + cone - 34.0 * 34.0 * 17.0;
            let what = format!("boss {foot} at the foot, its seam along ({x}, {y})");
            shells_to(&b, &[open], wall, want, &what);
        }
    }
}

/// solidcraft#37004: a 60 x 60 x 12 plate with a hole of radius 8 and a rectangular one, x 7.1 to
/// 14.1 and y `from` to 13.1, that runs into it and leaves less than 1.7 of its side x = 7.1
/// below it, shelled 3.6 with the top open. Moved in, that side is empty: its ends have
/// changed places, and the wall round the hole was cut 5.2 before it meets the wall beside it, 0.23
/// thick there. The cavity is 8.4 high on the 52.8 square less the disc of radius 11.6 and
/// the rectangle grown by 3.6, their common part (x past 3.8 from the disc's axis, y past `b`)
/// given back.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_short_side_between_a_corner_and_a_hole_leaves_the_whole_wall() {
    all_fixes();
    let (t, r) = (3.6_f64, 8.0_f64);
    let big = r + t;
    let under = |x: f64| 0.5 * (x * (big * big - x * x).sqrt() + big * big * det::asin(x / big));
    for from in [-1.0_f64, -0.5, 0.0, 0.3, 0.6] {
        let cut = |b: Body, tool: Body| {
            crate::boolean::boolean(b, tool, crate::BooleanOp::Subtract)
                .unwrap()
                .unwrap()
        };
        let plate = make_box([-30.0, -30.0, 0.0], [60.0, 60.0, 12.0]).unwrap();
        let hole = make_cylinder([-0.3, 3.7, -1.0], r, 14.0).unwrap();
        let slot = make_box([7.1, from, -1.0], [7.0, 13.1 - from, 14.0]).unwrap();
        let b = cut(cut(plate, hole), slot);
        let before = volume(&b);
        let open = face(&b, &order(&b), |x| {
            (x.min.z - 12.0).abs() < 1e-6 && (x.max.z - 12.0).abs() < 1e-6
        });
        let below = 3.7 - from + t;
        let reach = (big * big - below * below).sqrt();
        let common = under(reach) - under(3.8) + below * (reach - 3.8) + disc_segment(big, reach);
        let holes = PI * big * big + 14.2 * (13.1 - from + 2.0 * t) - common;
        let want = before - 8.4 * (52.8 * 52.8 - holes);
        shells_to(&b, &[open], t, want, &format!("the slot from {from}"));
    }
}

/// Where the hole's wall, moved in, comes back out past the slot's next side, the outline is not
/// made right with the short side left out, and the shell is refused. The hole's seam is on the
/// part of its wall that is left, so that the wall is two faces, and with the part mirrored it is
/// off it: the first was built with 3.42 mm³ too little wall beside the hole.
#[test]
fn a_hole_that_comes_back_out_is_refused_with_its_wall_in_two_faces_too() {
    all_fixes();
    for (hole_x, slot_x) in [(-5.674, -13.117919), (5.674, 13.117919 - 5.317919)] {
        let cut = |b: Body, tool: Body| {
            crate::boolean::boolean(b, tool, crate::BooleanOp::Subtract)
                .unwrap()
                .unwrap()
        };
        let plate = make_box([-30.0, -30.0, 0.0], [60.0, 60.0, 12.0]).unwrap();
        let hole = make_cylinder([hole_x, -0.307, -1.0], 7.673, 14.0).unwrap();
        let slot = make_box([slot_x, 3.130504, -1.0], [5.317919, 4.069496, 14.0]).unwrap();
        let b = cut(cut(plate, hole), slot);
        let o = order(&b);
        let open = face(&b, &o, |x| {
            (x.min.z - 12.0).abs() < 1e-6 && (x.max.z - 12.0).abs() < 1e-6
        });
        let made = shell(&b, &o, &[open], -4.2).map(|()| volume(&b));
        assert!(made.is_err(), "hole at {hole_x}: {made:?}");
    }
}

/// solidcraft#31827: the pointed cone grown by t, its rim kept sharp, ends at its apex on the
/// sphere of radius t about it. From 100 high the body was built without that rounding and
/// too small by its volume (6.95 on the 50 x 110 cone). Closed form: the sharp cone with its
/// side and its bottom moved out, less its tip past the circle where the sphere touches it
/// (radius t cos a, height t cos² a / sin a, a the half angle at the apex), and the sphere's
/// cap of height t (1 - sin a) on that circle.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_tall_pointed_cone_grown_is_rounded_about_its_apex() {
    all_fixes();
    let t = 2.0_f64;
    for (r, h) in [
        (50.0_f64, 99.0_f64),
        (50.0, 110.0),
        (5.0, 300.0),
        (50.0, 500.0),
        (50.0, 1000.0),
    ] {
        let side = (r * r + h * h).sqrt();
        let (sin, cos) = (r / side, h / side);
        let sharp = PI * r * r * h / 3.0 * ((h + t + t / sin) / h).powi(3);
        let tip = PI * (t * cos).powi(2) * (t * cos * cos / sin) / 3.0;
        let cap = t * (1.0 - sin);
        let want = sharp - tip + PI * cap * cap * (3.0 * t - cap) / 3.0;
        let b = crate::make_cone([0.0; 3], r, 0.0, h).unwrap();
        offset_solid(&b, t, false).unwrap_or_else(|e| panic!("{r} x {h}: {e}"));
        let v = volume(&b);
        assert!(rel(v, want) < 1e-9, "{r} x {h}: {v} {want}");
        let failures = b.check(crate::CheckLevel::All).unwrap().failures;
        assert_eq!(failures, 0, "{r} x {h}");
    }
}

/// A Ø20 x 50 cylinder about +Z with a Ø2.4 x 10 notch cut into its top rim, the notch's axis
/// on the rim `at` degrees round from +X (#18285), each cylinder's seam turned `seam` radians
/// about its axis (SolidCraft's cylinders have it at 0.6131).
#[allow(clippy::disallowed_methods)] // the seams' turn and the notch's place, not ops geometry
fn notched_cylinder(at: f64, seam: f64) -> Body {
    let (s, c) = det::sin_cos(seam);
    let turned = |x: f64, y: f64, z: f64| {
        [
            [c, s, 0.0, 0.0],
            [-s, c, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [x, y, z, 1.0],
        ]
    };
    let (sa, ca) = det::sin_cos(at.to_radians());
    let base = make_cylinder([0.0; 3], 10.0, 50.0).unwrap();
    base.transform(&turned(0.0, 0.0, 0.0)).unwrap();
    let notch = make_cylinder([0.0; 3], 1.2, 10.0).unwrap();
    notch
        .transform(&turned(10.0 * ca, 10.0 * sa, 40.0))
        .unwrap();
    crate::boolean::boolean(base, notch, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// The notched cylinder shelled 1 in, open at its top, is the same part wherever the notch
/// is round the axis (stress corpus S0440, #18285). Before, two seam events refused it:
/// - The outer side's seam 6.9° to 11.9° round from the notch's middle (the notch's corner on
///   the rim, 2 asin 0.06, and on the offset rim, acos(176.16 / 180)): the seam's top end moves
///   off the rim onto the notch's offset floor, and the rim's piece between the seam and the
///   notch closes to nothing (`LoopGapUncertified`; the notch at 25° and 45° with the seam at
///   35.13°, at 10° and 350° with it at 0°).
/// - The notch wall's seam 93.4° to 122.8° round from the notch's outward line (the wall's end
///   on the rim, acos -0.06, and its offset's, acos(-23.84 / 44)): the wall is split at the seam
///   into two faces, and the sliver's offset is empty (`EdgeVanishes`; the notch at 135°, 150°
///   and 280° with the seam at 35.13°, at 120° and 240° with it at 0°).
///
/// The shell is the body less the cavity: the r 9 cylinder from z = 1 up to the top less the
/// notch grown by 1 (r 2.2, from z = 39 up), each section's lens two discs' overlap, so
/// π·100·50 − 10·L(10, 1.2) − [π·81·49 − 11·L(9, 2.2)] = 3251.0557752506 at every angle.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle and face picks, not ops geometry
fn a_cylinder_notched_on_its_rim_shells_alike_at_every_angle_round_its_axis() {
    crate::test_corpus::rig_fixes();
    let want = PI * 100.0 * 50.0
        - 10.0 * discs_overlap(10.0, 1.2, 10.0)
        - (PI * 81.0 * 49.0 - 11.0 * discs_overlap(9.0, 2.2, 10.0));
    assert!(
        rel(want, 3_251.055_775_250_6) < 1e-12,
        "the closed form {want}"
    );
    for (seam, at) in [
        (0.6131, 0.0),
        (0.6131, 25.0),
        (0.6131, 45.0),
        (0.6131, 90.0),
        (0.6131, 135.0),
        (0.6131, 150.0),
        (0.6131, 280.0),
        (0.0, 10.0),
        (0.0, 120.0),
        (0.0, 240.0),
        (0.0, 350.0),
    ] {
        let body = notched_cylinder(at, seam);
        let o = order(&body);
        let top = face(&body, &o, |bx| {
            (bx.min().z - 50.0).abs() < 1e-9 && (bx.max().z - 50.0).abs() < 1e-9
        });
        shell(&body, &o, &[top], -1.0)
            .unwrap_or_else(|e| panic!("seam {seam}, notch at {at}: {e:?}"));
        let report = body.check(crate::CheckLevel::All).unwrap();
        assert!(
            report.is_valid(),
            "seam {seam}, notch at {at}: {}",
            report.text
        );
        assert!(
            body.is_manifold_solid().unwrap(),
            "seam {seam}, notch at {at}"
        );
        let got = volume(&body);
        assert!(
            rel(got, want) < 1e-9,
            "seam {seam}, notch at {at}: {got:.13} want {want:.13}"
        );
    }
}

/// `body` through its record, each cylinder face as a file's reader gives it: its NURBS form only
/// the quarters of the turn that the face covers, and the frame its angles are measured from
/// turned to the first of them; a piece in all four quarters keeps its form, its seam turned into
/// the gap the piece leaves. The same faces on the same surfaces (#27815).
#[allow(clippy::disallowed_methods)] // the record's quarters, not ops geometry
fn read_back_by_quarters(body: &Body) -> Body {
    use solidcore::surface::surface::SurfaceKind;
    use solidcore::topology::brep::seam_turn::{turn_seam, turned_by};
    use solidcore_record::brep::Surface;
    let (mut record, _) = body.to_record().unwrap();
    let (mut pieces, mut whole) = (0, Vec::new());
    for (i, face) in record.faces.iter_mut().enumerate() {
        let u = face.domain[0];
        let Surface::Cylinder { frame, .. } = &mut face.surface else {
            continue;
        };
        let Some(Surface::RationalSpline {
            u_knots,
            homogeneous,
            ..
        }) = &mut face.nurbs
        else {
            panic!("a cylinder without its NURBS form");
        };
        // degree 2, each quarter's knot doubled: quarter `q` from knot `2 q + 2` to `2 q + 4`
        assert_eq!((u_knots.len(), homogeneous.len()), (12, 9));
        let near = 1e-6 * u_knots[11];
        let first = (0..4).rfind(|q| u_knots[2 * q + 2] <= u[0] + near).unwrap();
        let last = (1..5).find(|q| u_knots[2 * q + 2] >= u[1] - near).unwrap();
        let (from, to) = (u_knots[2 * first + 2], u_knots[2 * last + 2]);
        let mut knots = vec![from];
        knots.extend_from_slice(&u_knots[2 * first + 1..=2 * last + 2]);
        knots.push(to);
        *u_knots = knots;
        *homogeneous = homogeneous[2 * first..=2 * last].to_vec();
        for _ in 0..first {
            let x = frame.x_axis;
            frame.x_axis = frame.y_axis;
            frame.y_axis = x.map(|c| -c);
        }
        pieces += 1;
        if last - first == 4 {
            // the piece ends on the seam or starts there: 5 degrees into its gap
            whole.push((i, if u[1] >= to - near { 5.0_f64 } else { -5.0 }));
        }
    }
    assert_eq!(
        (pieces, whole.len() < 2),
        (2, true),
        "the wall in two pieces"
    );
    let (body, order) = Body::from_record(&record, true).unwrap();
    session::with_body("turn_seam", &body, |k, b| {
        for &(i, by) in &whole {
            let surface = b.face(order.faces[i])?.surface.clone().unwrap();
            let SurfaceKind::Cone(wall) = surface.kind() else {
                panic!("a cylinder face on no cylinder");
            };
            let turned = turned_by(k, &surface, wall.rev().position(), by.to_radians())?;
            turn_seam(k, b, order.faces[i], turned)?;
        }
        Ok(true)
    })
    .unwrap();
    body
}

/// The area of the disc of radius `r` on the near side of a line `h` from its centre.
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn disc_below(r: f64, h: f64) -> f64 {
    if h >= r {
        return PI * r * r;
    }
    PI * r * r - (r * r * det::acos(h / r) - h * (r * r - h * h).sqrt())
}

/// A cylinder wall its seam splits in two, a short face beside a flat and the rest, shells the
/// same as modelled and read back with each face on the quarters it covers (#27815). The wall
/// moves the corner of arc and flat along the arc; once it passed the split (a D plate R 25 cut
/// at y = 15, its split at 35.13 degrees, from 1.45 in; a round groove r 5 along a block's top)
/// the short face had nothing left, and read back the shell was refused (`EdgeVanishes`).
///
/// The shell is the body less the cavity: the D of radius 25 - t cut at 15 - t from z = t up;
/// the block inset by t less the groove grown by t.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracles and the grooves' places, not ops geometry
fn a_cylinder_wall_split_beside_a_flat_shells_alike_modelled_and_read_back() {
    crate::test_corpus::rig_fixes();
    let d_plate = || {
        let cut = make_box([-30.0, 15.0, -5.0], [60.0, 20.0, 20.0]).unwrap();
        crate::boolean::boolean(
            turned_cylinder([0.0; 3], 25.0, 10.0),
            cut,
            crate::BooleanOp::Subtract,
        )
        .unwrap()
        .unwrap()
    };
    for wall in [1.0, 1.45, 2.0, 3.0] {
        let want =
            disc_below(25.0, 15.0) * 10.0 - disc_below(25.0 - wall, 15.0 - wall) * (10.0 - wall);
        for (body, what) in [
            (d_plate(), "D plate"),
            (read_back_by_quarters(&d_plate()), "D plate read back"),
        ] {
            let open = [top(&body, &order(&body))];
            shells_to(&body, &open, wall, want, what);
        }
    }
    let (s, c) = det::sin_cos(0.6131_f64);
    for arc in [252.0_f64, 272.0, 300.0, 340.0] {
        let depth = 5.0 * det::cos((180.0 - arc / 2.0).to_radians());
        let grooved = || {
            let groove = make_cylinder([0.0; 3], 5.0, 60.0).unwrap();
            groove
                .transform(&[
                    [c, 0.0, s, 0.0],
                    [s, 0.0, -c, 0.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, -30.0, 20.0 - depth, 1.0],
                ])
                .unwrap();
            let block = make_box([-25.0, -25.0, 0.0], [50.0, 50.0, 20.0]).unwrap();
            crate::boolean::boolean(block, groove, crate::BooleanOp::Subtract)
                .unwrap()
                .unwrap()
        };
        for wall in [0.5, 1.0, 2.0] {
            let want = (1000.0 - disc_below(5.0, depth)) * 50.0
                - ((50.0 - 2.0 * wall) * (20.0 - 2.0 * wall)
                    - disc_below(5.0 + wall, depth - wall))
                    * (50.0 - 2.0 * wall);
            let what = format!("groove of {arc} degrees");
            shells_to(&grooved(), &[], wall, want, &what);
            let what = format!("{what} read back");
            shells_to(&read_back_by_quarters(&grooved()), &[], wall, want, &what);
        }
    }
}

/// The volume a radial disc of radius `r`, its centre `off` from the axis's plane, takes out of
/// the cylinder of radius `big` about +Z when it runs out from `x0` along +X: the integral over
/// the disc of `sqrt(big² − y²) − x0`, with `y = off + r sin t` (the disc's width `2 r cos t`).
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn radial_disc_to_wall(big: f64, r: f64, off: f64, x0: f64) -> f64 {
    integral(-PI / 2.0, PI / 2.0, |t| {
        let (s, c) = det::sin_cos(t);
        let y = off + r * s;
        2.0 * r * r * c * c * ((big * big - y * y).sqrt() - x0)
    })
}

/// A cylinder r 10, h 20 about +Z (its seam the line at +X) with a blind radial hole r 2 from
/// the wall in to x = 6 at z = 10, the hole's axis `off` beside the seam's plane (at
/// `2 + 1e-5` its wall passes 1e-5 from the seam line); with `quarter`, the hole a quarter turn
/// round the axis (tangency-labs/solidcore#3475).
#[allow(clippy::disallowed_methods)] // the hole's place, not ops geometry
fn radial_hole_off_seam(off: f64, quarter: bool) -> Body {
    let body = make_cylinder([0.0; 3], 10.0, 20.0).unwrap();
    let hole = make_cylinder([0.0; 3], 2.0, 8.0).unwrap();
    // its axis along +X from x = 6, or along +Y from y = 6 a quarter turn on
    let along = if quarter {
        [
            [0.0, 0.0, -1.0, 0.0],
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [-off, 6.0, 10.0, 1.0],
        ]
    } else {
        [
            [0.0, 0.0, -1.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [6.0, off, 10.0, 1.0],
        ]
    };
    hole.transform(&along).unwrap();
    crate::boolean::boolean(body, hole, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// The cylinder with a radial hole a hair off its seam, shelled 1 in and open at its top, is the
/// same part as the hole a quarter turn round the axis (tangency-labs/solidcore#3475). Before,
/// with the hole's wall 1e-5 off the seam line, the boolean put the hole's mouth through a
/// vertex on the seam line and the shell's result failed the check
/// (`NotSolidBecause(PointersInvalid)`). The hole 1e-5 across the seam line and 1e-3 off it
/// are checked beside it.
///
/// Every face but the open top moves in by 1 and the shell's convex edges are extended, so the
/// cavity is the r 9 cylinder from z = 1 to the top less the hole grown to r 3 from its floor
/// moved out to x = 5: π·81·19 − ∫ over the r 3 disc of (√(81 − y²) − 5). The body before is
/// π·100·20 − ∫ over the r 2 disc of (√(100 − y²) − 6).
///
/// The shell adds the same faces, edges and vertices to the body as to its quarter-turn twin
/// where the outside is turned back to its seam. The hole across the seam line keeps the
/// mouth split there, as the body has it; that face is not turned (its hole crosses the
/// seam), so its offset has its loops: the inner side's seam crosses the grown mouth as the
/// outside's crosses the mouth, and the shell adds the twin's faces, edges and vertices plus
/// the [0, 3, 2] that crossing adds to the body (#29698: before, a curve of that offset face
/// had its far end, 3.6 away, pulled onto a gap at its other end, and the shell came out
/// with only the twin's). Where the hole touches the seam, the turn back
/// fails the loop check and the outside keeps the turned seam, its mouth one inner loop as on
/// the twin: that shell has the twin's faces, edges and vertices.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle and face picks, not ops geometry
fn a_cylinder_with_a_radial_hole_a_hair_off_its_seam_shells_to_its_closed_form() {
    crate::test_corpus::rig_fixes();
    for (off, touching) in [(2.0 + 1e-5, true), (2.0 - 1e-5, false), (2.0 + 1e-3, false)] {
        let before = PI * 100.0 * 20.0 - radial_disc_to_wall(10.0, 2.0, off, 6.0);
        let cavity = PI * 81.0 * 19.0 - radial_disc_to_wall(9.0, 3.0, off, 5.0);
        let want = before - cavity;
        let mut counts: Vec<([usize; 3], [usize; 3])> = Vec::new();
        for quarter in [false, true] {
            let at = format!("off {off}, quarter {quarter}");
            let body = radial_hole_off_seam(off, quarter);
            let got = volume(&body);
            assert!(
                rel(got, before) < 1e-9,
                "{at}: the body {got:.13} want {before:.13}"
            );
            let o = order(&body);
            let top = face(&body, &o, |bx| {
                (bx.min().z - 20.0).abs() < 1e-9 && (bx.max().z - 20.0).abs() < 1e-9
            });
            let input = body.counts().unwrap();
            shell(&body, &o, &[top], -1.0).unwrap_or_else(|e| panic!("{at}: {e:?}"));
            let report = body.check(crate::CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{at}: {}", report.text);
            assert!(body.is_manifold_solid().unwrap(), "{at}");
            let got = volume(&body);
            assert!(rel(got, want) < 1e-9, "{at}: {got:.13} want {want:.13}");
            counts.push((input, body.counts().unwrap()));
        }
        let [(input, shelled), (twin_input, twin)] = counts.as_slice() else {
            panic!("off {off}: two shells");
        };
        if touching {
            assert_eq!(
                shelled, twin,
                "off {off}: the shell's faces, edges and vertices"
            );
        } else {
            let added =
                |a: &[usize; 3], b: &[usize; 3]| [0, 1, 2].map(|i| a[i] as i64 - b[i] as i64);
            // what the seam across the mouth adds to the body (none 1e-3 off the seam line),
            // which the offset of the outside keeps on the inside
            let across = added(input, twin_input);
            let twin_added = added(twin, twin_input);
            assert_eq!(
                added(shelled, input),
                [0, 1, 2].map(|i| twin_added[i] + across[i]),
                "off {off}: the faces, edges and vertices the shell adds"
            );
        }
    }
}

/// A frustum r 25 at z = 0 to r 10 at z = 50 about +Z (stress corpus S0440, #18285) with a
/// Ø2.4 x 10 notch cut into its top rim, the notch's axis on the rim `at` degrees round from +X,
/// the frustum's and the notch's seams turned `seam` radians about their axes.
#[allow(clippy::disallowed_methods)] // the seams' turn and the notch's place, not ops geometry
fn notched_frustum(at: f64, seam: f64) -> Body {
    let (s, c) = det::sin_cos(seam);
    let turned = |x: f64, y: f64, z: f64| {
        [
            [c, s, 0.0, 0.0],
            [-s, c, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [x, y, z, 1.0],
        ]
    };
    let (sa, ca) = det::sin_cos(at.to_radians());
    let base = crate::make_cone([0.0; 3], 25.0, 10.0, 50.0).unwrap();
    base.transform(&turned(0.0, 0.0, 0.0)).unwrap();
    let notch = make_cylinder([0.0; 3], 1.2, 10.0).unwrap();
    notch
        .transform(&turned(10.0 * ca, 10.0 * sa, 40.0))
        .unwrap();
    crate::boolean::boolean(base, notch, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// The notched frustum shelled 1 in, open at its top, is the same part wherever the notch is
/// round the axis (stress corpus S0440, #18285). The notch's floor (z = 40) lies inside the
/// frustum, which the notch breaks through from z = 46 up; the notch's wall is a band whose
/// top loop is an arc of the top rim and the dip the frustum's side cuts, 187° of the wall
/// round from its outward line. Offset 1 in, that dip comes down to z = 39.19, just above the
/// offset floor (z = 39). Before, three seam events refused it (each a band of angles between
/// the notch's outward line and a seam, with the frustum's and the notch's seams turned
/// together; at 80° to 125° and 160° to 270° from SolidCraft's seam at 35.13° it built):
/// - The notch wall's seam within 40° of the wall's outward line: the seam's end, a vertex of
///   the dip, comes 0.19 to 1.6 above the offset floor, and the merge of the offset faces left
///   the floor out (`Unsound`, not a manifold solid), or kept it and left the inner side's
///   trims open (`FaceTrimsUnavailable`, the issue's "trims of face 4"). Turned clear of the
///   dip, its end then on the rim's arc, the merge closes the cavity.
/// - The notch wall's seam 93.4° to 124° from its outward line (on the top rim, past the
///   dip's end, acos -0.06, and short of its offset's, acos -0.559): the seam's end moves off
///   the rim onto the offset dip (`LoopGapUncertified`). The dip, round more than half the
///   wall, kept the seam from turning (its angles were not enclosed).
/// - The frustum's seam on the notch, its end on the frustum's dip (`LoopGapUncertified`,
///   `EdgeVanishes`).
///
/// The shell is the body less the cavity: the frustum less the notch, less the frustum moved
/// in by 1 (its side by √1.09 across, from z = 1 up) less the notch grown by 1 (r 2.2, from
/// z = 39 up), each section where a notch meets the side the overlap of two discs, so
/// 16250π − [1.44π·6 + ∫ L(25 − 0.3z, 1.2, 10) dz over 46..50] − [inner frustum − (4.84π·(z₀ −
/// 39) + ∫ L(25 − √1.09 − 0.3z, 2.2, 10) dz over z₀..50)] = 7414.4917825932 at every angle,
/// z₀ = (25 − √1.09 − 12.2) / 0.3 where the grown notch reaches the moved side.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle and face picks, not ops geometry
fn a_frustum_notched_on_its_rim_shells_alike_at_every_angle_round_its_axis() {
    crate::test_corpus::rig_fixes();
    let across = 1.09_f64.sqrt();
    let side = |z: f64| 25.0 - 0.3 * z;
    let inner = |z: f64| side(z) - across;
    let frustum = PI * 50.0 / 3.0 * (25.0 * 25.0 + 25.0 * 10.0 + 10.0 * 10.0);
    let notch = PI * 1.44 * 6.0 + integral(46.0, 50.0, |z| discs_overlap(side(z), 1.2, 10.0));
    let (r1, r50) = (inner(1.0), inner(50.0));
    let moved = PI * 49.0 / 3.0 * (r1 * r1 + r1 * r50 + r50 * r50);
    let z0 = (25.0 - across - 12.2) / 0.3;
    let grown =
        PI * 4.84 * (z0 - 39.0) + integral(z0, 50.0, |z| discs_overlap(inner(z), 2.2, 10.0));
    let want = frustum - notch - (moved - grown);
    assert!(
        rel(want, 7_414.491_782_593_225) < 1e-12,
        "the closed form {want}"
    );
    for (seam, at) in [
        (0.6131, 2.0),
        (0.6131, 5.0),
        (0.6131, 10.0),
        (0.6131, 20.0),
        (0.6131, 30.0),
        (0.6131, 35.0),
        (0.6131, 45.0),
        (0.6131, 60.0),
        (0.6131, 80.0),
        (0.6131, 90.0),
        (0.6131, 135.0),
        (0.6131, 180.0),
        (0.6131, 270.0),
        (0.6131, 290.0),
        (0.6131, 355.0),
        (0.0, 10.0),
        (0.0, 30.0),
        (0.0, 110.0),
        (0.0, 250.0),
        (0.0, 335.0),
    ] {
        let body = notched_frustum(at, seam);
        let o = order(&body);
        let top = face(&body, &o, |bx| {
            (bx.min().z - 50.0).abs() < 1e-9 && (bx.max().z - 50.0).abs() < 1e-9
        });
        shell(&body, &o, &[top], -1.0)
            .unwrap_or_else(|e| panic!("seam {seam}, notch at {at}: {e:?}"));
        let report = body.check(crate::CheckLevel::All).unwrap();
        assert!(
            report.is_valid(),
            "seam {seam}, notch at {at}: {}",
            report.text
        );
        assert!(
            body.is_manifold_solid().unwrap(),
            "seam {seam}, notch at {at}"
        );
        let got = volume(&body);
        assert!(
            rel(got, want) < 1e-9,
            "seam {seam}, notch at {at}: {got:.13} want {want:.13}"
        );
    }
}

/// solidcraft#26777 (stress corpus S9972): the frustum r 25 at z = 0 to r 10 at z = 50 (its
/// seam on +X, as SolidCraft's) joined to a boss r 1.2 x 2.4 standing on its top at x = `at`
/// (its seam turned as SolidCraft's are), its side 0.00001 inside the top rim, on it or
/// 0.00001 past it, shelled 1 in with the top open. The boss touches the rim at one point,
/// which splits the rim into two pieces, both on the rim's circle. Since #24728 such pieces
/// counted as no feature at all, so the seam was turned clear of nothing and the shell was
/// refused as no manifold solid; the point where they meet is now a window the seam keeps
/// clear of, as a feature's vertex is (0.53.0 built these).
///
/// Closed form: the frustum, 16250π, less its cavity, the frustum moved in by 1 (its side by
/// √1.09 across) from z = 1 up to the open top, plus the boss less its bore, π 1.2² 2.4 −
/// π 0.2² 1.4 (1 mm walls and top), wherever the boss stands on the top: 7359.762977507.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle and face picks, not ops geometry
fn a_frustum_with_a_boss_touching_its_top_rim_shells_open_at_the_top() {
    crate::test_corpus::rig_fixes();
    let inner = |z: f64| 25.0 - 0.3 * z - 1.09_f64.sqrt();
    let (r1, r50) = (inner(1.0), inner(50.0));
    let cavity = PI * 49.0 / 3.0 * (r1 * r1 + r1 * r50 + r50 * r50);
    let boss = PI * 1.44 * 2.4 - PI * 0.04 * 1.4;
    let want = PI * 16250.0 - cavity + boss;
    assert!(
        rel(want, 7_359.762_977_507) < 1e-12,
        "the closed form {want}"
    );
    for at in [8.7, 8.79999, 8.8, 8.80001] {
        let frustum = crate::make_cone([0.0; 3], 25.0, 10.0, 50.0).unwrap();
        let body = crate::boolean::boolean(
            frustum,
            turned_cylinder([at, 0.0, 50.0], 1.2, 2.4),
            crate::BooleanOp::Union,
        )
        .unwrap()
        .unwrap();
        let o = order(&body);
        let top = face(&body, &o, |bx| {
            (bx.min().z - 50.0).abs() < 1e-5 && (bx.max().z - 50.0).abs() < 1e-5 && bx.min().x < 0.0
        });
        shells_to(&body, &[top], 1.0, want, &format!("boss at x = {at}"));
    }
}

/// A frustum on the z axis, r 10 at z = 0 to r 4 at z = 20 (its side falls 0.3 per mm), with
/// everything at y > 6.8 cut away from below up to z = 10: a slot whose wall, the plane
/// y = 6.8, runs along the frustum's side. The slot's ceiling, z = 10, is a lens of two edges
/// between the wall's line and the side's circle (r 7 there): 0.2 across at x = 0, its two
/// vertices the only places the side, the wall and the ceiling meet. The side meets the wall
/// along a hyperbola.
fn slotted_frustum() -> Body {
    let frustum = crate::make_cone([0.0; 3], 10.0, 4.0, 20.0).unwrap();
    let slot = make_box([-20.0, 6.8, -1.0], [40.0, 20.0, 11.0]).unwrap();
    crate::boolean::boolean(frustum, slot, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// acid-1's notch ceiling where it breaks out through the torus, on a frustum: the slotted
/// frustum shelled closed. The void is the core: the frustum with its side moved in t along
/// its normal (its radius at z is 10 - 0.3 z - t sqrt(1.09)) between z = t and 20 - t, less the
/// slot grown by t (its wall at y = 6.8 - t, its ceiling at 10 + t). At t = 1 the side and the
/// wall no longer meet on the ceiling's plane, z = 11 (the side is there at 10 - 3.3 - 1.044 =
/// 5.656, the wall at 5.8): the lens's offset is empty (the offset eliminates it), and the
/// wall meets the side directly up to z* = (10 - 1.044 - 5.8) / 0.3 = 10.52, where they part.
/// At t = 0.1 the lens's offset is still there (the wall at 6.7 against the side at 6.866 on
/// z = 10.1). The shell is the body less the core, each a frustum less its slot: at each
/// height z the slot takes the disc's segment beyond the wall (`disc_segment`), up to the
/// ceiling or to where the side and the wall part, whichever comes first.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_lens_whose_offset_is_empty_leaves_the_shell() {
    crate::test_corpus::rig_fixes();
    // the frustum moved in by `t` less its slot moved out by `t`
    let core = |t: f64| {
        let radius = |z: f64| 10.0 - 0.3 * z - t * 1.09_f64.sqrt();
        let (bottom, top) = (radius(t), radius(20.0 - t));
        let wall = 6.8 - t;
        let parts = (10.0 - t * 1.09_f64.sqrt() - wall) / 0.3;
        PI / 3.0 * (20.0 - 2.0 * t) * (bottom * bottom + bottom * top + top * top)
            - integral(t, (10.0 + t).min(parts), |z| disc_segment(radius(z), wall))
    };
    let body_volume = core(0.0);
    for t in [1.0, 0.1] {
        let body = slotted_frustum();
        assert!(
            rel(volume(&body), body_volume) < 1e-9,
            "body {}",
            volume(&body)
        );
        shell(&body, &order(&body), &[], -t).unwrap_or_else(|e| panic!("t {t}: {e:?}"));
        let report = body.check(crate::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "t {t}: {}", report.text);
        let want = body_volume - core(t);
        let actual = volume(&body);
        assert!(
            rel(actual, want) < 1e-9,
            "t {t}: shell volume {actual:.17}, want {want:.17}"
        );
    }
}

/// The record indices of `b`'s faces on a torus of tube radius `minor`.
fn ring_faces(b: &Body, minor: f64) -> Vec<usize> {
    let (record, _) = b.to_record().unwrap();
    let on = |s: &solidcore_record::brep::Surface| {
        matches!(
            s,
            solidcore_record::brep::Surface::Torus { minor_radius, .. }
                if (minor_radius - minor).abs() < 1e-9
        )
    };
    let found: Vec<usize> = (0..record.faces.len())
        .filter(|&i| on(&record.faces[i].surface))
        .collect();
    assert!(!found.is_empty(), "no torus face of tube radius {minor}");
    found
}

/// A ring R 10 about z through the origin joined to `core`, its tube of radius `minor`.
fn ringed(core: Body, minor: f64) -> Body {
    let ring = crate::make_torus([0.0; 3], 10.0, minor).unwrap();
    crate::boolean::boolean(core, ring, crate::BooleanOp::Union)
        .unwrap()
        .unwrap()
}

/// Offset Face on a ring that stands out of a pin, a ball and a cone (its tube cut by each at
/// an angle, not tangent): the ring's faces moved by `d` build the part made again with the
/// tube `d` wider, valid and at that part's volume. Each read "how far its neighbours extend
/// to meet it has no certified bound": a torus's move had no bound, nor its meeting with
/// anything but a plane.
#[test]
fn a_ring_on_a_pin_a_ball_and_a_cone_offsets_to_the_part_made_with_its_new_tube() {
    type Core = fn() -> Body;
    all_fixes();
    let cores: [(&str, Core); 3] = [
        ("pin", || {
            make_cylinder([0.0, 0.0, -10.0], 10.0, 20.0).unwrap()
        }),
        ("ball", || make_sphere([0.0; 3], 10.0).unwrap()),
        ("cone", || {
            crate::make_cone([0.0, 0.0, -10.0], 15.0, 5.0, 20.0).unwrap()
        }),
    ];
    for (name, core) in cores {
        for d in [0.5, -0.5, 1.0] {
            let body = ringed(core(), 3.0);
            let o = order(&body);
            offset_faces(&body, &o, &ring_faces(&body, 3.0), d)
                .unwrap_or_else(|e| panic!("{name}, d {d}: {e:?}"));
            let report = body.check(crate::CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{name}, d {d}: {}", report.text);
            let want = volume(&ringed(core(), 3.0 + d));
            let actual = volume(&body);
            assert!(
                rel(actual, want) < 1e-8,
                "{name}, d {d}: {actual:.12} against {want:.12}"
            );
        }
    }
}

/// (solidcraft#32412) A ring groove `(8, 2)` in a block, its centre circle `2.2/√2` below
/// the top and its tube 0.3 from a side wall that is not its neighbour. Grown by 0.5 the
/// tube would pass through the wall between the wall's edges, which no edge's bound sees:
/// the new torus is not proved clear of the wall, so the move stays refused and the body is
/// as it was. Grown by 0.2 it stays 0.1 inside the wall and builds the groove of tube radius
/// 2.2. The top then cuts that tube's section at 45° from its centre: three quarters of the
/// disc and the triangle under the chord, `r² (3π/4 + 1/2)`, about the axis at the centre
/// circle's radius (Pappus; the section is symmetric about it).
#[test]
fn a_ring_groove_grows_beside_a_wall_and_stays_refused_where_it_would_break_through() {
    use std::f64::consts::FRAC_1_SQRT_2;
    all_fixes();
    let block = make_box([-22.5, -14.0, 0.0], [45.0, 28.0, 22.0]).unwrap();
    let groove = crate::make_torus([0.0, 3.7, 22.0 - 2.2 * FRAC_1_SQRT_2], 8.0, 2.0).unwrap();
    let body = crate::boolean::boolean(block, groove, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let o = order(&body);
    let before = volume(&body);
    match offset_faces(&body, &o, &ring_faces(&body, 2.0), -0.5) {
        Err(Error::OffsetRefused {
            why: crate::OffsetRefusal::ReachUncertified,
            ..
        }) => {}
        other => panic!("{other:?}"),
    }
    assert!(rel(volume(&body), before) < 1e-12);
    offset_faces(&body, &o, &ring_faces(&body, 2.0), -0.2).unwrap();
    let report = body.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let section = 2.2 * 2.2 * (0.75 * PI + 0.5);
    let expected = 45.0 * 28.0 * 22.0 - 2.0 * PI * 8.0 * section;
    assert!(rel(volume(&body), expected) < 1e-9, "{}", volume(&body));
}

/// A half ball on a block's top with no ring beside it moves as it did before a ring's faces
/// moved, also with a ring elsewhere on the block: to the half ball of its new radius.
#[test]
fn a_half_ball_with_no_ring_beside_it_moves_to_its_new_radius() {
    all_fixes();
    for groove in [false, true] {
        let mut body = make_box([-20.0, -20.0, -10.0], [80.0, 40.0, 10.0]).unwrap();
        let ball = make_sphere([0.0; 3], 6.0).unwrap();
        body = crate::boolean::boolean(body, ball, crate::BooleanOp::Union)
            .unwrap()
            .unwrap();
        if groove {
            let ring = crate::make_torus([40.0, 0.0, 0.0], 8.0, 2.0).unwrap();
            body = crate::boolean::boolean(body, ring, crate::BooleanOp::Subtract)
                .unwrap()
                .unwrap();
        }
        let (record, _) = body.to_record().unwrap();
        let caps: Vec<usize> = (0..record.faces.len())
            .filter(|&i| {
                matches!(
                    record.faces[i].surface,
                    solidcore_record::brep::Surface::Sphere { .. }
                )
            })
            .collect();
        let before = volume(&body);
        let o = order(&body);
        offset_faces(&body, &o, &caps, 0.5).unwrap();
        let grown = 2.0 / 3.0 * PI * (6.5 * 6.5 * 6.5 - 216.0);
        assert!(
            rel(volume(&body) - before, grown) < 1e-8,
            "groove {groove}: {} for {grown}",
            volume(&body) - before
        );
    }
}

/// (solidcraft#32412) A ball on a block's top beside a ring groove about a hole. Its foot
/// ends inside the groove; grown by 0.5 it would pass the groove's outer rim onto the part
/// of the top it did not touch, a face that is not its neighbour, with new edges no bound
/// sees. The ball is not proved clear of that face, so the move stays refused and the body
/// is as it was.
#[test]
fn a_ball_beside_a_ring_groove_stays_refused_where_it_would_grow_onto_a_face_it_did_not_touch() {
    all_fixes();
    let cut = |a: Body, b: Body| {
        crate::boolean::boolean(a, b, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap()
    };
    let block = make_box([-20.0, -12.0, 0.0], [40.0, 24.0, 24.0]).unwrap();
    let grooved = cut(
        block,
        crate::make_torus([3.0, -1.0, 23.0], 6.5, 2.5).unwrap(),
    );
    let drilled = cut(
        grooved,
        make_cylinder([3.0, -1.0, -1.0], 3.0, 40.0).unwrap(),
    );
    let ball = make_sphere([-2.0, -4.0, 26.0], 3.5).unwrap();
    let body = crate::boolean::boolean(drilled, ball, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    let o = order(&body);
    let before = volume(&body);
    let top = through(&body, &o, [-2.0, -4.0, 29.5]);
    match offset_faces(&body, &o, &[top], 0.5) {
        Err(Error::OffsetRefused {
            why: crate::OffsetRefusal::ReachUncertified,
            ..
        }) => {}
        other => panic!("{other:?}"),
    }
    assert!(rel(volume(&body), before) < 1e-12);
}

/// A ring groove whose tube touches the top face along a circle (a cove at a hole's mouth:
/// the tube's top circle lies on the top). Grown, the tube crosses the top on both sides of
/// that circle, and which side the faces keep is not proved: the move stays refused and the
/// body is as it was, where a ring that meets its neighbours at an angle now moves.
#[test]
fn a_ring_that_touches_a_flat_face_stays_refused_when_it_moves() {
    all_fixes();
    let cut = |a: Body, b: Body| {
        crate::boolean::boolean(a, b, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap()
    };
    let block = make_box([-17.5, -19.0, 0.0], [35.0, 38.0, 14.0]).unwrap();
    let drilled = cut(block, make_cylinder([-2.0, 7.0, 2.0], 4.5, 40.0).unwrap());
    let body = cut(
        drilled,
        crate::make_torus([-2.0, 7.0, 13.0], 4.5, 1.0).unwrap(),
    );
    let o = order(&body);
    let before = volume(&body);
    for d in [-0.5, 0.3] {
        match offset_faces(&body, &o, &ring_faces(&body, 1.0), d) {
            Err(Error::OffsetRefused {
                why: crate::OffsetRefusal::ReachUncertified,
                ..
            }) => {}
            other => panic!("d {d}: {other:?}"),
        }
        assert!(rel(volume(&body), before) < 1e-12, "d {d}");
    }
}

/// A pipe elbow: the quarter of the ring R 30, r 8 over x >= 0 and y >= 0, its two end faces
/// in the planes x = 0 and y = 0 through the ring's axis.
fn elbow() -> Body {
    let ring = crate::make_torus([0.0; 3], 30.0, 8.0).unwrap();
    let quarter = make_box([0.0, 0.0, -10.0], [40.0, 40.0, 20.0]).unwrap();
    crate::boolean::boolean(ring, quarter, crate::BooleanOp::Intersect)
        .unwrap()
        .unwrap()
}

/// An elbow's end face moves along the pipe and turns about the bend. The end's plane holds
/// the ring's axis, so it runs across the tube's meridians, where the plane's trace on the
/// torus was not predicted: each read "how far its neighbours extend to meet it has no
/// certified bound". Moved `d` out it is the ring's part over x >= -d, y >= 0; turned `a`
/// about the ring's axis it is the bend of a quarter turn and `a`, `pi R r^2 (pi/2 + a)`
/// (Pappus). The end in y = 0 lies on the torus's own seam, the circle the surface starts
/// and ends at: moved outward its offset's loops did not close there until the seam is
/// moved off it.
#[test]
fn an_elbows_end_face_moves_along_the_pipe_and_turns_about_the_bend() {
    all_fixes();
    // the end in the plane x = 0, or in y = 0 (on the seam)
    let end = |b: &Body, o: &Order, on_seam: bool| {
        face(b, o, |bx| {
            let (lo, hi) = if on_seam {
                (bx.min().y, bx.max().y)
            } else {
                (bx.min().x, bx.max().x)
            };
            lo.abs() < 1e-9 && hi.abs() < 1e-9
        })
    };
    for (on_seam, d) in [false, true]
        .into_iter()
        .flat_map(|s| [1.0, 4.0, -1.0, -4.0].map(|d| (s, d)))
    {
        let body = elbow();
        let o = order(&body);
        offset_faces(&body, &o, &[end(&body, &o, on_seam)], d)
            .unwrap_or_else(|e| panic!("on the seam {on_seam}, d {d}: {e:?}"));
        let report = body.check(crate::CheckLevel::All).unwrap();
        assert!(
            report.is_valid(),
            "on the seam {on_seam}, d {d}: {}",
            report.text
        );
        let ring = crate::make_torus([0.0; 3], 30.0, 8.0).unwrap();
        let (x, y) = if on_seam { (0.0, d) } else { (d, 0.0) };
        let kept = make_box([-x, -y, -10.0], [40.0 + x, 40.0 + y, 20.0]).unwrap();
        let want = crate::boolean::boolean(ring, kept, crate::BooleanOp::Intersect)
            .unwrap()
            .unwrap();
        let (actual, want) = (volume(&body), volume(&want));
        assert!(
            rel(actual, want) < 1e-8,
            "on the seam {on_seam}, d {d}: {actual:.12} against {want:.12}"
        );
    }
    for (on_seam, a) in [false, true]
        .into_iter()
        .flat_map(|s| [0.2_f64, 0.5, -0.2, -0.5].map(|a| (s, a)))
    {
        let body = elbow();
        let o = order(&body);
        let turned = transform_face(
            &body,
            &o,
            end(&body, &o, on_seam),
            [0.0; 3],
            [0.0; 3],
            [0.0, 0.0, 1.0],
            if on_seam { -a } else { a },
        )
        .unwrap_or_else(|e| panic!("on the seam {on_seam}, a {a}: {e:?}"));
        assert!(turned, "on the seam {on_seam}, a {a}");
        let report = body.check(crate::CheckLevel::All).unwrap();
        assert!(
            report.is_valid(),
            "on the seam {on_seam}, a {a}: {}",
            report.text
        );
        let want = PI * 30.0 * 64.0 * (PI / 2.0 + a);
        let actual = volume(&body);
        assert!(
            rel(actual, want) < 1e-8,
            "on the seam {on_seam}, a {a}: {actual:.12} against {want:.12}"
        );
    }
}

/// A ring R 30 about z through the origin, its tube of radius `minor`, through the edge of
/// the block x <= `side`, z <= `top`: the tube stands out of the top and of the side, and the
/// top, the side and the ring meet at four corners on the block's edge. With the top at the
/// ring's middle (`top` 0), its outer rim lies along the tube's own seam.
fn ring_through_an_edge(minor: f64, side: f64, top: f64) -> Body {
    let block = make_box([-50.0, -50.0, -20.0], [50.0 + side, 100.0, 20.0 + top]).unwrap();
    ringed_at(block, [0.0; 3], minor)
}

/// `core` with a ring R 30 about z through `centre` joined to it, its tube of radius `minor`.
fn ringed_at(core: Body, centre: [f64; 3], minor: f64) -> Body {
    let ring = crate::make_torus(centre, 30.0, minor).unwrap();
    crate::boolean::boolean(core, ring, crate::BooleanOp::Union)
        .unwrap()
        .unwrap()
}

/// Offset Face on a ring at corners with flat faces. Through a block's edge, the ring meets
/// two planes at each corner: moved by `d` it is the part made with the tube `8 + d`. Two
/// rings that cross in a plate's top
/// meet it at corners of a plane and two tori: either ring moved builds the part made with
/// its new tube. Each read "no certified bound": a torus at a corner had one only with one
/// plane and one quadric.
#[test]
fn a_ring_offsets_with_its_corners_on_two_planes_and_on_a_plane_and_a_ring() {
    all_fixes();
    for (side, top, d) in [(3.0, 2.0), (0.0, 0.0), (3.0, 0.0)]
        .into_iter()
        .flat_map(|(side, top)| [0.5, -0.5, 2.0].map(|d| (side, top, d)))
    {
        let body = ring_through_an_edge(8.0, side, top);
        let o = order(&body);
        offset_faces(&body, &o, &ring_faces(&body, 8.0), d)
            .unwrap_or_else(|e| panic!("edge {side} {top}, d {d}: {e:?}"));
        let report = body.check(crate::CheckLevel::All).unwrap();
        assert!(
            report.is_valid(),
            "edge {side} {top}, d {d}: {}",
            report.text
        );
        let want = volume(&ring_through_an_edge(8.0 + d, side, top));
        let actual = volume(&body);
        assert!(
            rel(actual, want) < 1e-8,
            "edge {side} {top}, d {d}: {actual:.12} against {want:.12}"
        );
    }
    // tubes 8 and 6, the second ring 20 along x and 1 up: both stand out of the top z = 0
    let crossed = |first: f64, second: f64| {
        let plate = make_box([-60.0, -50.0, -12.0], [140.0, 100.0, 12.0]).unwrap();
        ringed_at(ringed_at(plate, [0.0; 3], first), [20.0, 0.0, 1.0], second)
    };
    for (first, second, d) in [(8.0, 6.0, 0.5), (8.0, 6.0, -0.5), (6.0, 8.0, 0.5)] {
        let body = crossed(first, second);
        let o = order(&body);
        offset_faces(&body, &o, &ring_faces(&body, 8.0), d)
            .unwrap_or_else(|e| panic!("rings {first} {second}, d {d}: {e:?}"));
        let report = body.check(crate::CheckLevel::All).unwrap();
        assert!(
            report.is_valid(),
            "rings {first} {second}, d {d}: {}",
            report.text
        );
        let grown = |minor: f64| {
            if (minor - 8.0).abs() < 1e-9 {
                minor + d
            } else {
                minor
            }
        };
        let want = volume(&crossed(grown(first), grown(second)));
        let actual = volume(&body);
        assert!(
            rel(actual, want) < 1e-8,
            "rings {first} {second}, d {d}: {actual:.12} against {want:.12}"
        );
    }
}

/// The record indices of `b`'s faces on a sphere of radius `radius`.
fn ball_faces(b: &Body, radius: f64) -> Vec<usize> {
    let (record, _) = b.to_record().unwrap();
    let found: Vec<usize> = (0..record.faces.len())
        .filter(|&i| {
            matches!(
                record.faces[i].surface,
                solidcore_record::brep::Surface::Sphere { radius: r, .. } if (r - radius).abs() < 1e-9
            )
        })
        .collect();
    assert!(!found.is_empty(), "no sphere face of radius {radius}");
    found
}

/// Offset Face at corners of three curved faces. Three balls that overlap meet at two
/// corners of three spheres; a pin, a ball and a ring that overlap meet at corners of a
/// cylinder, a sphere and a torus. A ball or the ring moved by `d` builds the part made
/// again at its new radius. Each read "no certified bound": three curved surfaces at a
/// vertex had one only where two of them were parallel.
#[test]
fn a_corner_of_three_curved_faces_offsets_to_the_part_made_at_its_new_radius() {
    all_fixes();
    let join = |a: Body, b: Body| {
        crate::boolean::boolean(a, b, crate::BooleanOp::Union)
            .unwrap()
            .unwrap()
    };
    let balls = |first: f64| {
        let a = make_sphere([0.0; 3], first).unwrap();
        let b = make_sphere([12.0, 0.0, 0.0], 9.0).unwrap();
        let c = make_sphere([6.0, 10.0, 0.0], 8.0).unwrap();
        join(join(a, b), c)
    };
    let mixed = |ball: f64, tube: f64| {
        let pin = make_cylinder([-3.0, 0.0, 0.0], 5.0, 20.0).unwrap();
        let ball = make_sphere([3.0, 0.5, 10.5], ball).unwrap();
        let ring = crate::make_torus([0.0, 4.0, 10.5], 4.5, tube).unwrap();
        join(join(pin, ball), ring)
    };
    for d in [0.5, -0.5] {
        let body = balls(10.0);
        let o = order(&body);
        offset_faces(&body, &o, &ball_faces(&body, 10.0), d)
            .unwrap_or_else(|e| panic!("balls, d {d}: {e:?}"));
        let report = body.check(crate::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "balls, d {d}: {}", report.text);
        let (actual, want) = (volume(&body), volume(&balls(10.0 + d)));
        assert!(
            rel(actual, want) < 1e-8,
            "balls, d {d}: {actual:.12} against {want:.12}"
        );

        let body = mixed(6.0, 1.8);
        let o = order(&body);
        offset_faces(&body, &o, &ring_faces(&body, 1.8), d)
            .unwrap_or_else(|e| panic!("ring of three, d {d}: {e:?}"));
        let report = body.check(crate::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "ring of three, d {d}: {}", report.text);
        let (actual, want) = (volume(&body), volume(&mixed(6.0, 1.8 + d)));
        assert!(
            rel(actual, want) < 1e-8,
            "ring of three, d {d}: {actual:.12} against {want:.12}"
        );

        let body = mixed(6.0, 1.8);
        let o = order(&body);
        offset_faces(&body, &o, &ball_faces(&body, 6.0), d)
            .unwrap_or_else(|e| panic!("ball of three, d {d}: {e:?}"));
        let report = body.check(crate::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "ball of three, d {d}: {}", report.text);
        let (actual, want) = (volume(&body), volume(&mixed(6.0 + d, 1.8)));
        assert!(
            rel(actual, want) < 1e-8,
            "ball of three, d {d}: {actual:.12} against {want:.12}"
        );
    }
}

/// A pin goes through a ball that covers more than half of its side round, so that the
/// pin's seam lies 5 degrees inside the gap the ball leaves. Moved in by 0.25 or more, the
/// pin's side meets the ball across that seam. Alone, the pin and the ball lost the solid
/// ("not a manifold solid"); with a ring on the pin the offset returned a body 543 mm3 too
/// large as built. Both build the part made again at the new radius.
#[test]
fn a_pin_whose_seam_a_ball_moves_across_offsets_to_the_part_made_at_its_new_radius() {
    all_fixes();
    let part = |radius: f64, ring: bool| {
        let pin = make_cylinder([0.0; 3], radius, 44.0).unwrap();
        // the seam 145 degrees round from +X to +Z, the axis along +Y
        for (axis, angle) in [([0.0, 0.0, 1.0], 215.0_f64), ([1.0, 0.0, 0.0], -90.0)] {
            let turn = crate::affine::rotation([0.0; 3], axis, angle * PI / 180.0).unwrap();
            pin.transform(&turn).unwrap();
        }
        let mut tools = vec![make_sphere([3.56, 24.14, 1.84], 7.14).unwrap()];
        if ring {
            tools.push(crate::make_torus([-1.42, 30.3, -3.36], 8.26, 2.5).unwrap());
        }
        tools.into_iter().fold(pin, |a, b| {
            crate::boolean::boolean(a, b, crate::BooleanOp::Union)
                .unwrap()
                .unwrap()
        })
    };
    for (ring, d) in [
        (false, -0.2),
        (false, -0.25),
        (false, -0.5),
        (true, -0.2),
        (true, -0.25),
        (true, -0.29),
    ] {
        let body = part(4.57, ring);
        let (record, o) = body.to_record().unwrap();
        let side: Vec<usize> = (0..record.faces.len())
            .filter(|&i| {
                matches!(
                    record.faces[i].surface,
                    solidcore_record::brep::Surface::Cylinder { .. }
                )
            })
            .collect();
        offset_faces(&body, &o, &side, d).unwrap_or_else(|e| panic!("ring {ring}, d {d}: {e:?}"));
        let report = body.check(crate::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "ring {ring}, d {d}: {}", report.text);
        let (actual, want) = (volume(&body), volume(&part(4.57 + d, ring)));
        assert!(
            rel(actual, want) < 1e-8,
            "ring {ring}, d {d}: {actual:.12} against {want:.12}"
        );
    }
}

/// A pin through a ball and a ring that leave a narrow face of the ball between the pin and
/// the ring. Moved out by 0.15 or more, the pin's side meets the ring across that face: the
/// face's loop crosses itself twice, and the face comes apart into two. The offset returned it
/// in one piece, wound the wrong way round between the crossings, and a body too large
/// (3731.0904 mm3 for 3731.0327 at 0.38). It is built right or refused, and the body kept.
#[test]
fn a_pin_that_parts_a_ball_face_is_built_right_or_refused() {
    all_fixes();
    let part = |radius: f64| {
        let pin = make_cylinder([0.0; 3], radius, 44.0).unwrap();
        pin.transform(&crate::affine::rotation([0.0; 3], [0.0, 1.0, 0.0], PI / 2.0).unwrap())
            .unwrap();
        let ball = make_sphere([22.71, 2.26, -4.59], 6.63).unwrap();
        let ring = crate::make_torus([21.97, 0.37, -6.14], 5.32, 2.54).unwrap();
        [ball, ring].into_iter().fold(pin, |a, b| {
            crate::boolean::boolean(a, b, crate::BooleanOp::Union)
                .unwrap()
                .unwrap()
        })
    };
    for d in [0.1, 0.15, 0.2, 0.38, 0.42] {
        let body = part(3.94);
        let (record, o) = body.to_record().unwrap();
        let side: Vec<usize> = (0..record.faces.len())
            .filter(|&i| {
                matches!(
                    record.faces[i].surface,
                    solidcore_record::brep::Surface::Cylinder { .. }
                )
            })
            .collect();
        let before = volume(&body);
        match offset_faces(&body, &o, &side, d) {
            Ok(()) => {
                let report = body.check(crate::CheckLevel::All).unwrap();
                assert!(report.is_valid(), "d {d}: {}", report.text);
                let (actual, want) = (volume(&body), volume(&part(3.94 + d)));
                assert!(
                    rel(actual, want) < 1e-9,
                    "d {d}: {actual:.12} against {want:.12}"
                );
            }
            Err(e) => {
                assert!(d > 0.1, "d {d}: {e:?}");
                assert!(matches!(e, Error::OffsetRefused { .. }), "d {d}: {e:?}");
                assert!(rel(volume(&body), before) < 1e-12, "d {d}: changed");
            }
        }
    }
}

/// The same incidence graph before the seam disappears: the outer rim is
/// 37.99 and the grown drill reaches 37.96, so their meridian still survives.
#[test]
fn a_half_torus_keeps_a_periodic_seam_when_its_offsets_still_meet() {
    crate::test_corpus::rig_fixes();
    let body = drilled_half_torus(37.0);
    let o = order(&body);
    let bottom = face(&body, &o, |bx| {
        bx.min().z.abs() < 1e-9 && bx.max().z.abs() < 1e-9
    });
    shell(&body, &o, &[bottom], -0.01).unwrap();
    let report = body.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    // The same polar integral as S1983, with a=37 and wall=0.01;
    // its hand derivation and converged values are in the construction finding.
    let actual = volume(&body);
    assert!(
        rel(actual, 47.498_020_998_403_7) < 1e-9,
        "shell volume {actual:.17}"
    );
    let (record, _) = body.to_record().unwrap();
    let cavity_faces: Vec<_> = record
        .faces
        .iter()
        .enumerate()
        .filter_map(|(i, f)| {
            matches!(
                f.surface,
                solidcore_record::brep::Surface::Torus { minor_radius, .. } if minor_radius < 8.0
            )
            .then_some(i)
        })
        .collect();
    assert_eq!(cavity_faces.len(), 1, "one inset torus face");
    let cavity = cavity_faces[0];
    let query = crate::query::Query::new(&record);
    // The short seam has two distinct ends beyond the drill centre, x = 37.
    // The other meridian ends on the cap at x < 37; the outer rim is closed.
    let seam_edges: Vec<_> = record
        .edges
        .iter()
        .enumerate()
        .filter(|(i, e)| {
            query.edge_faces(*i).contains(&cavity)
                && e.vertices[0] != e.vertices[1]
                && e.vertices
                    .iter()
                    .all(|&v| record.vertices[v as usize].point[0] > 37.0)
        })
        .map(|(i, _)| i)
        .collect();
    assert_eq!(seam_edges.len(), 1, "one retained outer-rim seam");
    assert_eq!(query.edge_faces(seam_edges[0]), [cavity, cavity]);
}

/// A cylinder r 12.7 to z = 7.9375 whose cap is split by the plane y = 0 and whose rim's two
/// arcs are chamfered 1.5875, with a cylinder r 11.1125 standing 11.1125 on what is left of
/// the cap and its top rim rounded r 11: a dome on a chamfered base (T-1504's power dome).
/// The dome's seam runs from a vertex of the chamfer's arcs to the round's rim, which is
/// tangent to the dome's side.
#[allow(clippy::disallowed_methods)] // the fixture's placement, not ops geometry
fn dome_on_a_chamfered_base() -> Body {
    let (r, h, c, dome) = (12.7, 7.9375, 1.5875, 11.1125);
    let base = make_cylinder([0.0; 3], r, h).unwrap();
    let base = split_by_plane(
        &base,
        [1.0, 1.0, h],
        ([0.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
    );
    let arcs = [edge_at(&base, [0.0, r, h]), edge_at(&base, [0.0, -r, h])];
    blend(&base, Blend::Chamfer, &arcs, &[c, c], &[], Corners::Filled).unwrap();
    let side = make_cylinder([0.0, 0.0, h], dome, dome).unwrap();
    let body = crate::boolean::boolean(base, side, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    let rim = edge_at(&body, [0.0, dome, h + dome]);
    blend(&body, Blend::Round, &[rim], &[11.0], &[], Corners::Filled).unwrap();
    body
}

/// T-1504 (solidcore#3424): the dome on a chamfered base shells open at its bottom. Since the
/// periodic-seam construction (#18885) it was refused, "the body built is not a manifold
/// solid": at the dome's seam, the support beyond it is the round's offset, whose extension
/// past its tangent rim is the dome's own offset cylinder. It contains the whole intersection
/// of the chamfer's offset with that cylinder, so it bounds none of it, and the seam's
/// ordinary trim applies, as where there is no support at all.
///
/// Every face moves in t = 1.5875 and the moved faces meet where they cross, so the cavity is
/// the solid of revolution of the moved profile: the cylinder r 11.1125 up to the chamfer's
/// line r + z = 19.05 moved in, r + z = 19.05 - t sqrt 2, which it meets at z1 = 5.69244; the
/// frustum along that line to r 9.525 at z2 = 7.27994; the cylinder r 9.525 to the round's
/// centre z = 8.05; the round r 11 - t about the circle r 0.1125 there, to z = 17.4625. The
/// body is the same construction unmoved: cylinder r 12.7 to 6.35, frustum to r 11.1125 at
/// 7.9375, cylinder to 8.05, round r 11. A cylinder is pi R² L, a frustum pi L (R1² + R1 R2 +
/// R2²) / 3, and a round r a about the circle r b over a quarter turn
/// pi (a b² + pi a² b / 2 + 2 a³ / 3).
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_dome_on_a_chamfered_base_shells_open_at_its_bottom() {
    all_fixes();
    let cylinder = |r: f64, l: f64| PI * r * r * l;
    let frustum = |r1: f64, r2: f64, l: f64| PI * l * (r1 * r1 + r1 * r2 + r2 * r2) / 3.0;
    let round = |a: f64, b: f64| PI * (a * b * b + PI * a * a * b / 2.0 + 2.0 * a * a * a / 3.0);
    let (r, h, c, dome, t) = (12.7, 7.9375, 1.5875, 11.1125, 1.5875);
    let (centre, b) = (h + dome - 11.0, dome - 11.0);
    let outer =
        cylinder(r, h - c) + frustum(r, dome, c) + cylinder(dome, centre - h) + round(11.0, b);
    let line = r + h - c - t * 2f64.sqrt();
    let (z1, z2) = (line - (r - t), line - (dome - t));
    let cavity = cylinder(r - t, z1)
        + frustum(r - t, dome - t, z2 - z1)
        + cylinder(dome - t, centre - z2)
        + round(11.0 - t, b);
    let body = dome_on_a_chamfered_base();
    assert!(
        rel(volume(&body), outer) < 1e-9,
        "{} vs {outer}",
        volume(&body)
    );
    let o = order(&body);
    let bottom = face(&body, &o, |bx| {
        bx.min().z.abs() < 1e-9 && bx.max().z.abs() < 1e-9
    });
    shell(&body, &o, &[bottom], -t).unwrap();
    assert!(body.is_manifold_solid().unwrap());
    body.check_solid().unwrap();
    let report = body.check(crate::CheckLevel::All).unwrap();
    assert_eq!(report.failures, 0, "{}", report.text);
    let measured = volume(&body);
    assert!(
        rel(measured, outer - cavity) < 1e-9,
        "{measured} vs {}",
        outer - cavity
    );
}

/// A 30 x 30 x 20 block with a conical recess from its bottom (radius 7.2 at z = 0, falling
/// 0.4 per mm), in which a 12 x 12 post stands from z = 1 up: the post's sides poke into the
/// recess between z = 1 and z = 3, each through a lens whose hyperbola has its apex on the
/// cone's seam.
fn block_with_a_post_in_a_conical_recess() -> Body {
    let block = make_box([-15.0, -15.0, 0.0], [30.0, 30.0, 20.0]).unwrap();
    let cone = crate::make_cone([0.0; 3], 7.2, 3.2, 10.0).unwrap();
    let post = make_box([-6.0, -6.0, 1.0], [12.0, 12.0, 20.0]).unwrap();
    let recess = crate::boolean::boolean(cone, post, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    crate::boolean::boolean(block, recess, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// #19714: shelled open at the post's bottom, the cone's seam still ends on each lens's
/// hyperbola. The piece of the hyperbola beyond the open face, down to the recess's rim, is
/// not the edge's image, so the seam is kept and the body is hollow.
///
/// The hollow is the body less its core. With no change of topology the core is the same
/// solid with every face's surface moved t into the material and the open face left in
/// place: the block inset by t, less the cone r(z) = 7.2 + t sqrt(1.16) - 0.4 z outside the
/// post of half side 6 - t from z = 1. Its volume is a frustum plus the integral, from z = 1
/// to where r(z) = 6 - t, of the disc's area outside the square,
/// 4 (r^2 acos(s / r) - s sqrt(r^2 - s^2)); the values are in the finding
/// `offset.offset_geometry_creation--periodic-end-leaves-far-support-19714.md`.
#[test]
fn a_post_in_a_conical_recess_shells_open_at_its_bottom() {
    crate::test_corpus::rig_fixes();
    let whole = 17_835.098_082_931_83;
    for (t, hollow) in [(0.4, 1_631.138_823_196_25), (0.2, 822.872_121_654_74)] {
        let body = block_with_a_post_in_a_conical_recess();
        assert!(rel(volume(&body), whole) < 1e-9, "body {}", volume(&body));
        let o = order(&body);
        let bottom = face(&body, &o, |bx| {
            (bx.min().z - 1.0).abs() < 1e-9 && (bx.max().z - 1.0).abs() < 1e-9
        });
        shell(&body, &o, &[bottom], -t).unwrap_or_else(|e| panic!("t {t}: {e:?}"));
        let report = body.check(crate::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "t {t}: {}", report.text);
        let actual = volume(&body);
        assert!(
            rel(actual, hollow) < 1e-9,
            "t {t}: shell volume {actual:.17}"
        );
    }
}

/// The Dutchman stress corpus's Shell family (S0003, S0012, S0061): a feature no wider than
/// twice the wall holds no cavity. A cylinder r 1.5, h 4 with a
/// pin r 0.15, 1.2 high on its top, and a 30 x 20 x 10 block with a 2 x 2 x 3 boss on its
/// top, each shelled closed with a wall wider than half the feature (0.18; 1.2). The pin's
/// side's offset collapses and the boss's walls meet across it, which refused the shell; the
/// hollow is the body's without the feature, the feature left solid on it.
///
/// Closed forms: pi 1.5^2 4 + pi 0.15^2 1.2 - pi (1.5 - 0.18)^2 (4 - 0.36), and
/// 6000 + 12 - (30 - 2.4)(20 - 2.4)(10 - 2.4).
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_feature_narrower_than_twice_the_wall_stays_solid() {
    all_fixes();
    let base = make_cylinder([0.0; 3], 1.5, 4.0).unwrap();
    let pin = make_cylinder([0.0, 0.0, 4.0], 0.15, 1.2).unwrap();
    let b = crate::boolean::boolean(base, pin, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    shell(&b, &order(&b), &[], -0.18).unwrap();
    let want = PI * 2.25 * 4.0 + PI * 0.0225 * 1.2 - PI * det::powi(1.32_f64, 2) * 3.64;
    assert!(rel(volume(&b), want) < 1e-9, "{} {want}", volume(&b));
    assert!(b.is_manifold_solid().unwrap());
    assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0);

    let boss = make_box([14.0, 9.0, 10.0], [2.0, 2.0, 3.0]).unwrap();
    let b = crate::boolean::boolean(block(), boss, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    shell(&b, &order(&b), &[], -1.2).unwrap();
    let want = ABC + 12.0 - 27.6 * 17.6 * 7.6;
    assert!(rel(volume(&b), want) < 1e-9, "{} {want}", volume(&b));
    assert!(b.is_manifold_solid().unwrap());
    assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0);
}

/// Three pins r 0.5, 2 high, on the top of the 30 x 20 x 10 block, shelled closed with a wall
/// of their radius (solidcore#3353, acid-8 stage 5's seven bosses): each pin's side collapses
/// onto its axis, so all three come off together, what is left is shelled once (two shells in
/// all, counted) and the pins are joined back on, solid.
///
/// Closed form: 6000 + 3 pi 0.5^2 2 - (30 - 1)(20 - 1)(10 - 1).
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn pins_as_thin_as_the_wall_come_off_together_and_stay_solid() {
    all_fixes();
    let mut b = block();
    for x in [8.0, 15.0, 22.0] {
        let pin = make_cylinder([x, 10.0, 10.0], 0.5, 2.0).unwrap();
        b = crate::boolean::boolean(b, pin, crate::BooleanOp::Union)
            .unwrap()
            .unwrap();
    }
    let (r, shells) = session::counted(solidcore::kernel::WorkCounters::shells, || {
        shell(&b, &order(&b), &[], -0.5)
    });
    r.unwrap();
    // the first shell, refused for the pins, and one of the block with all three off (one
    // at a time it was one more for each pin)
    assert_eq!(shells, 2);
    let want = ABC + 3.0 * PI * 0.25 * 2.0 - 29.0 * 19.0 * 9.0;
    assert!(rel(volume(&b), want) < 1e-9, "{} {want}", volume(&b));
    assert!(b.is_manifold_solid().unwrap());
    assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0);
}

/// The stress corpus's cut spheres and tori with a thin feature (S6226, S2226): a pin r 2,
/// 10 high, on the cut ball's cap, shelled closed with a 3 wall. The cap is the cutting box's
/// bottom, so its surface normal points into the ball, and only its other face use faces out
/// of the material. Read from the side along the normal, every edge of the cap read the
/// wrong way round: the pin's foot convex and the rim concave. So the walks from the ball and
/// from the cap both took the pin in, no feature was found, and the pin's collapse refused the
/// shell.
///
/// The hollow is the cut ball's: the ball r 47 below z = 27, V = pi (R + h)² (2R - h) / 3 for
/// R 50, h 30 less R 47, h 27, with the pin, pi 2² 10, solid on it.
#[test]
fn a_thin_pin_on_a_cut_balls_cap_stays_solid() {
    all_fixes();
    let pin = make_cylinder([0.0, 0.0, 30.0], 2.0, 10.0).unwrap();
    let b = crate::boolean::boolean(cut_ball(), pin, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    shell(&b, &order(&b), &[], -3.0).unwrap();
    let want = PI * 6400.0 * 70.0 / 3.0 + PI * 4.0 * 10.0 - PI * 5476.0 * 67.0 / 3.0;
    assert!(rel(volume(&b), want) < 1e-9, "{} {want}", volume(&b));
    assert!(b.is_manifold_solid().unwrap());
    assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0);
}

/// solidcraft#19692 (stress corpus S7991): a ball r 1200 cut flat at z = 720, its rim the
/// circle r 960 there, less a blind hole r 115, 960 deep from z = -240, whose axis stands at
/// x = 844.9999: its side runs 1e-4 inside the rim. Shelled closed with walls of 120, the
/// hole's offset, r 235, stands 1e-4 inside the ball's, r 1080, where that sphere's seam
/// meridian (+X) runs, and crosses it there at 4.3e-4 rad, at z = +-sqrt(1080^2 - 1079.9999^2)
/// = +-0.46476. The merge of the walls traced the seam against the hole's offset and found
/// only the crossing below the equator, so the curve's two pieces either side of the seam
/// never met above it, and the walls did not close ("a wall of 120 mm does not fit").
///
/// Closed form: the cut ball, (4/3) pi 1200^3 - pi 480^2 (3 1200 - 480) / 3, less the hole,
/// pi 115^2 960, less the void: the integral over z in [-1080, 600] of the section's area,
/// the disc r sqrt(1080^2 - z^2) less, from z = -360, the hole's offset disc r 235 at 844.9999
/// (the circles' arcs by Green's theorem, exact per section, integrated at 30 digits between
/// the section's kinks, z = -891.235, -360 and +-0.46476): 1989793649.4459616.
#[test]
#[allow(clippy::disallowed_methods)] // the hole's seam turn places the test body, not ops geometry
fn a_cut_ball_with_a_hole_just_inside_its_rim_shells_closed_to_its_closed_form() {
    all_fixes();
    let ball = make_sphere([0.0; 3], 1200.0).unwrap();
    let above = make_box([-1201.0, -1201.0, 720.0], [2402.0, 2402.0, 1200.0]).unwrap();
    let cut = crate::boolean::boolean(ball, above, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let hole = make_cylinder([0.0; 3], 115.0, 960.0).unwrap();
    // the cylinder's seam turned 0.6131 rad about its axis, as SolidCraft's are
    let (s, k) = det::sin_cos(0.6131_f64);
    hole.transform(&[
        [k, s, 0.0, 0.0],
        [-s, k, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [844.9999, 0.0, -240.0, 1.0],
    ])
    .unwrap();
    let b = crate::boolean::boolean(cut, hole, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    shells_to(&b, &[], 120.0, 1_989_793_649.445_961_6, "cut ball and hole");
}

/// A dome: a ball r 4 centred on the top of a 60 x 40 x 25 block, half of it standing as one
/// spherical face, shelled closed (#22788). Under half the radius the dome's inset, the ball
/// r 4 - w, crosses the top's, the plane w below it, and the void takes the part of that ball
/// above the plane: V = block + dome - (60 - 2w)(40 - 2w)(25 - 2w) - (4/3) pi (4 - w)^3 +
/// pi h^2 (3 (4 - w) - h) / 3, h = (4 - w) - w the cap below the plane. From the radius on the
/// inset has no surface at all: the dome holds no cavity and stays solid, and the void is the
/// block's (that shell was refused as a collapse, the dome being a single face no feature
/// walk took). The same on a cylinder r 10, 20 high, with a ball r 2 on its top, at 2.5.
///
/// Closed forms: 60000 + (2/3) pi 4^3 less the void; pi 10^2 20 + (2/3) pi 2^3 - pi 7.5^2 15.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_dome_inset_by_its_radius_or_more_stays_solid() {
    all_fixes();
    let dome = 2.0 / 3.0 * PI * 64.0;
    let made = |w: f64| {
        let blk = make_box([-30.0, -20.0, 0.0], [60.0, 40.0, 25.0]).unwrap();
        let ball = make_sphere([0.0, 0.0, 25.0], 4.0).unwrap();
        let b = crate::boolean::boolean(blk, ball, crate::BooleanOp::Union)
            .unwrap()
            .unwrap();
        shell(&b, &order(&b), &[], -w).unwrap();
        assert!(b.is_manifold_solid().unwrap(), "{w}");
        assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0, "{w}");
        volume(&b)
    };
    let void = |w: f64| (60.0 - 2.0 * w) * (40.0 - 2.0 * w) * (25.0 - 2.0 * w);
    // under half the radius, as before: the inset ball less its cap below the void's ceiling
    let (w, r) = (1.9, 2.1);
    let h = r - w;
    let want = 60000.0 + dome - void(w) - 4.0 / 3.0 * PI * det::powi(r, 3)
        + PI * h * h * (3.0 * r - h) / 3.0;
    let got = made(w);
    assert!(rel(got, want) < 1e-9, "{w}: {got} {want}");
    for w in [4.0, 5.0] {
        let want = 60000.0 + dome - void(w);
        let got = made(w);
        assert!(rel(got, want) < 1e-9, "{w}: {got} {want}");
    }

    let base = make_cylinder([0.0; 3], 10.0, 20.0).unwrap();
    let ball = make_sphere([0.0, 0.0, 20.0], 2.0).unwrap();
    let b = crate::boolean::boolean(base, ball, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    shell(&b, &order(&b), &[], -2.5).unwrap();
    let want = PI * 100.0 * 20.0 + 2.0 / 3.0 * PI * 8.0 - PI * 56.25 * 15.0;
    assert!(rel(volume(&b), want) < 1e-9, "{} {want}", volume(&b));
    assert!(b.is_manifold_solid().unwrap());
    assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0);
}

/// The dome of [`a_dome_inset_by_its_radius_or_more_stays_solid`] (a ball r 4 centred on the
/// top of a 60 x 40 x 25 block) shelled closed from half its radius up to it (#22788, ruled B):
/// the dome's inset ball, r 4 - w about (0, 0, 25), misses the top's inset, the plane w below
/// it, and stays as a void of its own; the dome is solid over the block's void. V = block +
/// dome - (60 - 2w)(40 - 2w)(25 - 2w) - (4/3) pi (4 - w)^3: 20867.476001874 at 2.4 (the
/// issue's 20867.476003 rounded the ball first), 25245.852496348 at 3, 31223.589097763 at 3.9.
/// At exactly half the radius the ball's bottom, z = 23, touches the void's ceiling at one
/// point, where the two voids would meet: refused by name, the part left as it was.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_dome_inset_by_half_its_radius_or_more_keeps_its_ball_as_a_void_of_its_own() {
    all_fixes();
    let dome = 2.0 / 3.0 * PI * 64.0;
    let part = || {
        let blk = make_box([-30.0, -20.0, 0.0], [60.0, 40.0, 25.0]).unwrap();
        let ball = make_sphere([0.0, 0.0, 25.0], 4.0).unwrap();
        crate::boolean::boolean(blk, ball, crate::BooleanOp::Union)
            .unwrap()
            .unwrap()
    };
    for w in [2.4, 3.0, 3.9] {
        let b = part();
        shell(&b, &order(&b), &[], -w).unwrap();
        let void = (60.0 - 2.0 * w) * (40.0 - 2.0 * w) * (25.0 - 2.0 * w);
        let want = 60000.0 + dome - void - 4.0 / 3.0 * PI * det::powi(4.0 - w, 3);
        let got = volume(&b);
        assert!(rel(got, want) < 1e-9, "{w}: {got} {want}");
        assert!(b.is_manifold_solid().unwrap(), "{w}");
        assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0, "{w}");
    }
    let b = part();
    let before = volume(&b);
    let e = shell(&b, &order(&b), &[], -2.0).unwrap_err();
    assert!(
        e.to_string()
            .contains("would touch the main cavity at one point"),
        "{e}"
    );
    assert!(rel(volume(&b), before) < 1e-12);
}

/// solidcraft#31454: a ball r 5 on a side of a 60 x 40 x 30 block, joined or cut, its centre on
/// the side or up to 4 inside it, shelled inward closed and open at the top. The ball's poles lie
/// along z: on the rim where it meets the side, or beside it. Each was refused with the centre on
/// the side ("a gap in its offset's loops cannot be bridged within tolerance"), and joined with
/// it inside ("the body built is not a manifold solid"), though the same ball on the top, its
/// rim round its axis, builds.
///
/// Closed form, the centre `s` out from the side (into the block for a negative `s`), wall w.
/// Joined, the part is the block and the ball's cap past the side, h = r + s high, and the
/// cavity the block's, (60 - 2w)(40 - 2w)(30 - 2w) or (30 - w) high when open, and the ball
/// r - w past the plane w inside the side: h = (r - w) + s + w = r + s too. Cut, the part is the
/// block less the cap h = r - s deep, and the cavity the block's less the ball r + w past that
/// plane, h = (r + w) - s - w = r - s. A cap is pi h^2 (3 r - h) / 3.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_ball_on_the_side_of_a_block_shells_to_its_closed_form() {
    use crate::BooleanOp::{Subtract, Union};
    all_fixes();
    let r = 5.0;
    let cap = |r: f64, h: f64| PI * h * h * (3.0 * r - h) / 3.0;
    // the side the ball stands on, by the ball's centre `s` out from it
    let on_y = |s: f64| [5.0, -20.0 - s, 15.0];
    let on_x = |s: f64| [30.0 + s, 0.0, 15.0];
    let shelled = |op: crate::BooleanOp, at: [f64; 3], s: f64, w: f64, open: bool| {
        let blk = make_box([-30.0, -20.0, 0.0], [60.0, 40.0, 30.0]).unwrap();
        let ball = make_sphere(at, r).unwrap();
        let b = crate::boolean::boolean(blk, ball, op).unwrap().unwrap();
        let o = order(&b);
        let top = face(&b, &o, |bx| (bx.min().z - 30.0).abs() < 1e-9);
        let floors = if open { 1.0 } else { 2.0 };
        let room = (60.0 - 2.0 * w) * (40.0 - 2.0 * w) * (30.0 - floors * w);
        let want = match op {
            Union => 72000.0 + cap(r, r + s) - room - cap(r - w, r + s),
            _ => 72000.0 - cap(r, r - s) - room + cap(r + w, r - s),
        };
        let opened: &[usize] = if open { &[top] } else { &[] };
        let what = format!("{op:?} at {at:?}, open {open}");
        shells_to(&b, opened, w, want, &what);
        // the trims made again from its record, as the app's check reads it
        let (read, _) = Body::from_record(&b.to_record().unwrap().0, true).unwrap();
        let check = read.check(crate::CheckLevel::All).unwrap();
        assert_eq!(check.failures, 0, "{what}, wall {w}: {}", check.text);
    };
    for op in [Union, Subtract] {
        for w in [0.2, 1.0, 2.0] {
            shelled(op, on_y(0.0), 0.0, w, false);
            shelled(op, on_x(0.0), 0.0, w, false);
        }
        shelled(op, on_y(0.0), 0.0, 1.0, true);
        shelled(op, on_x(0.0), 0.0, 1.0, true);
        for s in [-4.0, -0.1] {
            shelled(op, on_y(s), s, 1.0, false);
        }
    }
}

/// The ball of [`a_ball_on_the_side_of_a_block_shells_to_its_closed_form`] with its centre less
/// than the wall inside the side, walls 1 and 2, closed and open at the top: its rim, one closed
/// edge that meets no other, lies on one side of the ball's poles and the rim's offset on the
/// other. Kept whole as the rim of a cut ball is (#32528), the offset ran the wrong way round the
/// face: joined, "its pointer check fails", and cut, "the body built is not a manifold solid",
/// which had built before. Volumes as there.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_shell_moves_a_balls_rim_past_its_poles() {
    use crate::BooleanOp::{Subtract, Union};
    all_fixes();
    let r = 5.0;
    let cap = |r: f64, h: f64| PI * h * h * (3.0 * r - h) / 3.0;
    for op in [Union, Subtract] {
        for (s, w, open) in [
            (-0.5, 1.0, false),
            (-0.5, 2.0, true),
            (-0.01, 1.0, true),
            (-0.01, 2.0, false),
        ] {
            let blk = make_box([-30.0, -20.0, 0.0], [60.0, 40.0, 30.0]).unwrap();
            let ball = make_sphere([5.0, -20.0 - s, 15.0], r).unwrap();
            let b = crate::boolean::boolean(blk, ball, op).unwrap().unwrap();
            let top = face(&b, &order(&b), |bx| (bx.min().z - 30.0).abs() < 1e-9);
            let floors = if open { 1.0 } else { 2.0 };
            let room = (60.0 - 2.0 * w) * (40.0 - 2.0 * w) * (30.0 - floors * w);
            let want = match op {
                Union => 72000.0 + cap(r, r + s) - room - cap(r - w, r + s),
                _ => 72000.0 - cap(r, r - s) - room + cap(r + w, r - s),
            };
            let opened: &[usize] = if open { &[top] } else { &[] };
            shells_to(&b, opened, w, want, &format!("{op:?} at {s}, open {open}"));
        }
    }
}

/// A ball r 5 centred on a corner of the block of
/// [`a_ball_on_the_side_of_a_block_shells_to_its_closed_form`], joined: placed about its rims'
/// axis it closes with a vertex 1 mm off its faces. The shell is refused as it was, naming the
/// gap, and gives no such body.
#[test]
fn a_ball_on_the_corner_of_a_block_is_refused_naming_its_gap() {
    all_fixes();
    let blk = make_box([-30.0, -20.0, 0.0], [60.0, 40.0, 30.0]).unwrap();
    let ball = make_sphere([30.0, -20.0, 30.0], 5.0).unwrap();
    let b = crate::boolean::boolean(blk, ball, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    let e = shell_with(&b, &order(&b), &[], -1.0, Contract::Closed).unwrap_err();
    assert!(e.to_string().contains("a gap in its offset's loops"), "{e}");
}

/// The half space `n . (p - at) >= 0` as a box, `n` being `(1, 0, -lean)` turned by `turn`
/// radians about z, `at` the point `d` from the z axis along the turned x axis at z = 10: what is
/// cut away for a flat whose distance from the axis grows by `lean` per unit of height.
#[allow(clippy::disallowed_methods)] // the test's own input, not ops geometry
fn beyond_flat(turn: f64, d: f64, lean: f64) -> Body {
    let (s, c) = det::sin_cos(turn);
    let l = (1.0 + lean * lean).sqrt();
    let cut = make_box([0.0, -40.0, -60.0], [80.0, 80.0, 120.0]).unwrap();
    cut.transform(&[
        [c / l, s / l, -lean / l, 0.0],
        [-s, c, 0.0, 0.0],
        [lean * c / l, lean * s / l, 1.0 / l, 0.0],
        [d * c, d * s, 10.0, 1.0],
    ])
    .unwrap();
    cut
}

/// `a` less `b`.
fn less(a: Body, b: Body) -> Body {
    crate::boolean::boolean(a, b, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// What a wall `t` leaves of the capsule with an upright flat `d` from its axis, open at the
/// dome: the part `x < d` less its cavity, `x < d - t` within the radius q = 5 - t from z = t up
/// to the dome. Integrated over x: at x the part's section is `2 Y 10 + pi (25 - x^2) / 2` with
/// Y^2 = 25 - x^2, and the cavity's, with Y^2 = q^2 - x^2 and h^2 = 25 - q^2,
/// `2 Y (10 - t) + Y h + (25 - x^2) asin(Y / sqrt(25 - x^2))`. Simpson's rule after x = r sin u,
/// which leaves no square root's end.
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn flat_capsule_left(d: f64, t: f64) -> f64 {
    let integral = |r: f64, to: f64, section: &dyn Fn(f64) -> f64| {
        let (a, b) = (-PI / 2.0, (to / r).clamp(-1.0, 1.0).asin());
        let n = 4000;
        let step = (b - a) / f64::from(n);
        let sum: f64 = (0..=n)
            .map(|i| {
                let u = a + step * f64::from(i);
                let weight = match i {
                    0 => 1.0,
                    i if i == n => 1.0,
                    i if i % 2 == 1 => 4.0,
                    _ => 2.0,
                };
                weight * section(r * u.sin()) * r * u.cos()
            })
            .sum();
        sum * step / 3.0
    };
    let half = |r: f64, x: f64| (r * r - x * x).max(0.0).sqrt();
    let q = 5.0 - t;
    let h = half(5.0, q);
    integral(5.0, d, &|x| 20.0 * half(5.0, x) + PI * (25.0 - x * x) / 2.0)
        - integral(q, d - t, &|x| {
            let y = half(q, x);
            2.0 * y * (10.0 - t) + y * h + (25.0 - x * x) * (y / half(5.0, x)).min(1.0).asin()
        })
}

/// The capsule with a flat down its side, through the dome, shelled inward and open at the dome
/// (#34220). The flat's arc runs up from the ends of the edge where the dome begins, and its top,
/// where the dome's seam splits it, lies sqrt(25 - d^2) above that edge: nearer than the inner
/// wall's meeting with the dome, sqrt(h^2 + t^2) away, from d = sqrt(15) on for t = 1. The rim was
/// cut off flat there, but for a strip along the flat (344.67 for d = 4 and t = 1). The flat's own
/// inset cuts the meeting off, so the dome holds it.
///
/// The flat faces along x, and to other sides: so the seams of the dome and of the side fall on
/// the edge where the dome begins, on the flat, or, opposite the flat, split the side in two.
/// The volume is [`flat_capsule_left`]'s.
#[test]
fn a_capsule_with_a_flat_side_keeps_the_dome_up_to_the_inner_wall() {
    all_fixes();
    assert!(rel(flat_capsule_left(5.0, 1.0), 124.0 * PI) < 1e-9);
    for (turn, d, t) in [
        (0.0, 4.8, 1.0),
        (0.0, 4.0, 1.0),
        (0.0, 4.0, 2.0),
        (0.0, 2.0, 2.0),
        // the top of the flat's arc clear of the meeting: right before
        (0.0, 3.0, 1.0),
        (0.86, 4.0, 1.0),
        (1.5, 3.0, 2.0),
        (PI, 4.0, 1.0),
        (PI, 3.0, 2.0),
        (4.0, 2.5, 1.0),
    ] {
        let b = less(capsule([0.0; 3]), beyond_flat(turn, d, 0.0));
        let o = order(&b);
        let dome = on_the_dome(&b, &o);
        if let Err(e) = shell(&b, &o, &dome, -t) {
            panic!("turned {turn}, flat at {d}, wall {t}: {e:?}");
        }
        assert!(b.is_manifold_solid().unwrap(), "{turn} {d} {t}");
        assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0);
        let want = flat_capsule_left(d, t);
        assert!(
            rel(volume(&b), want) < 1e-9,
            "turned {turn}, flat at {d}, wall {t}: {} {want}",
            volume(&b)
        );
    }
}

/// The record indices (through `o`) of the faces of `b` on a sphere.
fn on_the_dome(b: &Body, o: &Order) -> Vec<usize> {
    let record = b.lock();
    (0..o.faces.len())
        .filter(|&i| {
            let surface = record.face(o.faces[i]).unwrap().surface.as_ref();
            matches!(
                surface.unwrap().kind(),
                solidcore::surface::surface::SurfaceKind::Sphere(_)
            )
        })
        .collect()
}

/// The capsule cut by a leaning plane, shelled `t` inward and open at its dome (#34220), where
/// the plane's inset cuts the inner wall's meeting with the dome: the cavity is the capsule
/// within the radius 5 - t above z = t, less what lies beyond the plane moved `t` inward, here
/// made by booleans without an offset.
///
/// At a lean of 0.3 the meeting is cut beyond the ends of the edge where the dome begins, on the
/// rest of its circle; at -0.6 so far in that a piece of that edge, which a seam splits, has no
/// part of it left.
#[test]
#[allow(clippy::disallowed_methods)] // the test's own oracle, not ops geometry
fn a_capsule_cut_by_a_leaning_plane_keeps_the_dome_up_to_the_inner_wall() {
    all_fixes();
    for (d, lean, t) in [(4.0, 0.3, 1.0), (3.5, 0.3, 2.0), (4.5, -0.6, 2.0)] {
        let b = less(capsule([0.0; 3]), beyond_flat(0.0, d, lean));
        let bore = make_cylinder([0.0, 0.0, t], 5.0 - t, 20.0).unwrap();
        let cavity = crate::boolean::boolean(capsule([0.0; 3]), bore, crate::BooleanOp::Intersect)
            .unwrap()
            .unwrap();
        let moved = d - t * (1.0 + lean * lean).sqrt();
        let want = volume(&b) - volume(&less(cavity, beyond_flat(0.0, moved, lean)));
        let o = order(&b);
        let dome = on_the_dome(&b, &o);
        if let Err(e) = shell(&b, &o, &dome, -t) {
            panic!("plane at {d} leaning {lean}, wall {t}: {e:?}");
        }
        assert!(b.is_manifold_solid().unwrap(), "{d} {lean} {t}");
        assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0);
        assert!(
            rel(volume(&b), want) < 1e-9,
            "plane at {d} leaning {lean}, wall {t}: {} {want}",
            volume(&b)
        );
    }
}

/// Cut capsules whose dome does not hold the inner wall's meeting with it as the cut leaves it
/// (#34220): they keep the bridged rim, and are not refused. A plane leaning in so far that its
/// inset cuts the whole meeting off; one that only nicks the dome's foot, whose inset cuts none of
/// it; and a flat nearer the axis than the wall is thick, whose inset has passed the dome's pole.
///
/// Bridged, the side ends square where the dome begins: its cavity, within the radius 5 - t, runs
/// from z = t to 10, and the whole dome above is taken off, each up to the plane moved `t` inward.
/// With the rim kept up to the inner wall more is left, the part of the dome outside that radius.
#[test]
#[allow(clippy::disallowed_methods)] // the test's own oracle, not ops geometry
fn a_cut_capsule_that_does_not_hold_the_inner_walls_meeting_is_still_bridged() {
    all_fixes();
    for (turn, d, lean, t) in [
        (0.0, 4.0, -2.0, 1.0),
        (0.0, 4.5, 0.3, 1.0),
        (0.3, 0.5, 0.0, 1.0),
        (0.3, 1.0, 0.0, 2.0),
    ] {
        let b = less(capsule([0.0; 3]), beyond_flat(turn, d, lean));
        let moved = d - t * (1.0 + lean * lean).sqrt();
        let inside = |part: Body| volume(&less(part, beyond_flat(turn, moved, lean)));
        let below = make_cylinder([0.0, 0.0, t], 5.0 - t, 10.0 - t).unwrap();
        let side = make_box([-6.0, -6.0, -1.0], [12.0, 12.0, 11.0]).unwrap();
        let dome = less(capsule([0.0; 3]), side);
        let want = volume(&b) - inside(below) - inside(dome);
        let o = order(&b);
        let open = on_the_dome(&b, &o);
        if let Err(e) = shell(&b, &o, &open, -t) {
            panic!("turned {turn}, at {d} leaning {lean}, wall {t}: {e:?}");
        }
        assert!(b.is_manifold_solid().unwrap(), "{turn} {d} {lean} {t}");
        assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0);
        assert!(
            rel(volume(&b), want) < 1e-9,
            "turned {turn}, at {d} leaning {lean}, wall {t}: {} {want}",
            volume(&b)
        );
    }
}

/// `body` with every face that reaches past z = 10 and lies on no plane split by the plane
/// through `origin` along `u` and `v`, where that plane meets it.
fn dome_split(body: Body, plane: ([f64; 3], [f64; 3], [f64; 3])) -> Body {
    let (origin, u_axis, v_axis) = plane;
    let mut b = body;
    let mut i = 0;
    loop {
        let o = order(&b);
        let Some(&f) = past_the_side(&b, &o).get(i) else {
            return b;
        };
        let tool = crate::split::Tool {
            surface: solidcore_record::brep::Surface::Plane {
                origin,
                u_axis,
                v_axis,
            },
            domain: [[-200.0, 200.0], [-200.0, 200.0]],
        };
        // a face the plane does not cross comes back as none, and is passed by
        match crate::split::split_faces(&b, &o, &[f], &[tool]) {
            Ok(Some((split, _))) if split.counts().unwrap()[0] > b.counts().unwrap()[0] => {
                b = split;
                i = 0;
            }
            _ => i += 1,
        }
    }
}

/// The record indices (through `o`) of the faces of the capsule `b` on its dome's sphere.
fn past_the_side(b: &Body, o: &Order) -> Vec<usize> {
    let k = Kernel::default();
    (0..o.faces.len())
        .filter(|&i| {
            face_bounding_box(&k, &b.lock(), o.faces[i], true)
                .unwrap()
                .min()
                .z
                > 10.0 - 1e-6
        })
        .collect()
}

/// The capsule shelled inward and open at its whole dome, the dome split into several faces
/// (#33991). Splitting a face moves no point of the body, so every one is the capsule with its
/// dome in one face (`a_capsule_shelled_open_at_its_dome_keeps_the_dome_up_to_the_inner_wall`):
/// the side's offset r 5 - t meets the dome's sphere h = sqrt(25 - (5 - t)^2) above the edge,
///
/// V = 1000 pi / 3 - pi (5 - t)^2 (10 - t + h) - pi (5 - h)^2 (15 - (5 - h)) / 3,
///
/// 124 pi for t = 1, h = 3. The rim was cut off flat at z = 10, without an error (106 pi for
/// t = 1), where a split ran nearer the edge than the crossing is, sqrt(h^2 + t^2) in a
/// straight line: so also at z = 13.1, just past the crossing at z = 13. The halves were refused
/// ("a gap in its offset's loops").
///
/// The result keeps the split: the zone left of the dome is cut where the dome was.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_capsule_open_at_a_split_dome_keeps_the_dome_up_to_the_inner_wall() {
    all_fixes();
    let flat = |z: f64| ([0.0, 0.0, z], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let lean = |z: f64| ([0.0, 0.0, z], [1.0, 0.0, 0.3], [0.0, 1.0, 0.0]);
    let upright = |x: f64| ([x, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    // the splits, and the faces the dome is then, and those left of it, for a wall of 1
    for (what, splits, pieces, left) in [
        ("below the crossing", vec![flat(12.0)], 2, 2),
        ("at the crossing", vec![flat(13.0)], 2, 1),
        ("just past the crossing", vec![flat(13.1)], 2, 1),
        ("past the crossing", vec![flat(14.0)], 2, 1),
        ("twice", vec![flat(11.0), flat(12.5)], 3, 3),
        (
            "on both sides of the crossing",
            vec![flat(14.0), flat(12.0)],
            3,
            2,
        ),
        ("by a leaning plane", vec![lean(12.5)], 2, 2),
        ("into halves", vec![upright(0.3)], 2, 2),
        (
            "into halves, then across",
            vec![upright(0.3), flat(12.0)],
            4,
            4,
        ),
    ] {
        for (t, h) in [(1.0, 3.0), (2.0, 4.0)] {
            let mut b = capsule([0.0; 3]);
            for plane in &splits {
                b = dome_split(b, *plane);
            }
            assert!(b.is_manifold_solid().unwrap(), "{what}");
            let o = order(&b);
            let dome = past_the_side(&b, &o);
            // a sphere's seam can split a half once more
            assert!(dome.len() >= pieces, "{what}: {} faces", dome.len());
            let (r, cap): (f64, f64) = (5.0 - t, 5.0 - h);
            let v = 1000.0 * PI / 3.0
                - PI * r * r * (10.0 - t + h)
                - PI * cap * cap * (15.0 - cap) / 3.0;
            if let Err(e) = shell(&b, &o, &dome, -t) {
                panic!("{what}, wall {t}: {e:?}");
            }
            assert!(b.is_manifold_solid().unwrap(), "{what}, wall {t}");
            assert_eq!(
                b.check(crate::CheckLevel::All).unwrap().failures,
                0,
                "{what}, wall {t}"
            );
            assert!(
                rel(volume(&b), v) < 1e-9,
                "{what}, wall {t}: {} {v}",
                volume(&b)
            );
            if t == 1.0 {
                let kept = past_the_side(&b, &order(&b)).len();
                assert!(kept >= left, "{what}: {kept} faces left of the dome");
            }
        }
    }
}

/// A 30 x 16 x 14 block with one long top edge rounded 5, the round split lengthwise into two
/// faces and only those open (#33991). The two walls' insets meet each other before either
/// reaches the round, so each wall ends square where the round begins: the cavity is the box
/// inside the walls and, along it, what of the round's quarter circle lies outside that box,
///
/// (30 - 2t) ((16 - 2t)(14 - 2t) + 25 pi / 4 - (5 - t)^2).
///
/// The pieces joined into one face are refused, as the whole round is, and the shell is made
/// with them apart.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_block_open_at_a_split_round_shells_with_its_walls_cut_square() {
    all_fixes();
    let quarter = 25.0 * PI / 4.0;
    let middle = 9.0 + 5.0 * 0.5f64.sqrt();
    for (split, walls) in [(middle, vec![1.5, 2.0, 3.0, 4.0]), (11.0, vec![3.0, 4.0])] {
        for t in walls {
            let b = make_box([-15.0, -8.0, 0.0], [30.0, 16.0, 14.0]).unwrap();
            let edge = edge_at(&b, [0.0, -8.0, 14.0]);
            blend(&b, Blend::Round, &[edge], &[5.0], &[], Corners::Filled).unwrap();
            let round = |b: &Body, o: &Order| -> Vec<usize> {
                let k = Kernel::default();
                (0..o.faces.len())
                    .filter(|&i| {
                        let at = face_bounding_box(&k, &b.lock(), o.faces[i], true).unwrap();
                        at.min().z > 9.0 - 1e-6 && at.max().y < -3.0 + 1e-6
                    })
                    .collect()
            };
            let tool = crate::split::Tool {
                surface: solidcore_record::brep::Surface::Plane {
                    origin: [0.0, 0.0, split],
                    u_axis: [1.0, 0.0, 0.0],
                    v_axis: [0.0, 1.0, 0.0],
                },
                domain: [[-50.0, 50.0], [-50.0, 50.0]],
            };
            let o = order(&b);
            let whole = round(&b, &o);
            assert_eq!(whole.len(), 1);
            let (b, _) = crate::split::split_faces(&b, &o, &whole, &[tool])
                .unwrap()
                .unwrap();
            let o = order(&b);
            let open = round(&b, &o);
            assert_eq!(open.len(), 2, "split at {split}");
            if let Err(e) = shell(&b, &o, &open, -t) {
                panic!("split at {split}, wall {t}: {e:?}");
            }
            assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0);
            let inside = (16.0 - 2.0 * t) * (14.0 - 2.0 * t) + quarter - (5.0 - t) * (5.0 - t);
            let v = 30.0 * (16.0 * 14.0 - 25.0 + quarter) - (30.0 - 2.0 * t) * inside;
            assert!(
                rel(volume(&b), v) < 1e-9,
                "split at {split}, wall {t}: {} {v}",
                volume(&b)
            );
        }
    }
}

/// The capsule with its ball turned 70 degrees first, so that the sphere's pole lies 1.7 from
/// the edge where the dome begins and its seam runs across the dome, the dome split across and
/// upright (#33991): the same solid as the capsule, so 124 pi for a wall of 1. The joined
/// sphere is placed about the side's axis, or the offset's rim passes over the pole.
#[test]
#[allow(clippy::disallowed_methods)] // the test's own input, not ops geometry
fn a_split_dome_with_a_pole_beside_its_rim_shells_like_the_whole_one() {
    all_fixes();
    let (s, c) = det::sin_cos(70.0 * PI / 180.0);
    let ball = make_sphere([0.0; 3], 5.0).unwrap();
    ball.transform(&[
        [1.0, 0.0, 0.0, 0.0],
        [0.0, c, s, 0.0],
        [0.0, -s, c, 0.0],
        [0.0, 0.0, 10.0, 1.0],
    ])
    .unwrap();
    let side = make_cylinder([0.0; 3], 5.0, 10.0).unwrap();
    let pin = crate::boolean::boolean(side, ball, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    let b = dome_split(pin, ([0.0, 0.0, 12.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]));
    let b = dome_split(b, ([0.7, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]));
    let o = order(&b);
    let dome = past_the_side(&b, &o);
    assert!(dome.len() >= 4, "{} faces", dome.len());
    shell(&b, &o, &dome, -1.0).unwrap();
    assert!(b.is_manifold_solid().unwrap());
    assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0);
    assert!(rel(volume(&b), 124.0 * PI) < 1e-9, "{}", volume(&b));
}

/// A cylinder of radius 4 and height 10 closed by a dome, the dome split upright through the axis
/// and shelled 2 inward, open at the whole dome (#36820). The ball's own seam runs across one of
/// the halves, and the pieces were joined on the ball of the piece picked first only: picked in
/// the other order, the rim was cut off flat at z = 10, 402.12 (128 pi). Whichever piece comes
/// first, the side's offset r 2 meets the dome's sphere h = sqrt(16 - 4) above the edge:
///
/// V = 160 pi + 128 pi / 3 - 4 pi (8 + h) - pi (4 - h)^2 (12 - (4 - h)) / 3 = pi (128 + 16 sqrt 3),
///
/// 489.186.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_dome_split_through_its_axis_shells_the_same_in_any_pick_order() {
    all_fixes();
    let v = PI * (128.0 + 16.0 * 3.0f64.sqrt());
    for degrees in [30.0, 45.0] {
        let (s, c) = det::sin_cos(degrees * PI / 180.0);
        let split = || {
            let ball = make_sphere([0.0, 0.0, 10.0], 4.0).unwrap();
            let side = make_cylinder([0.0; 3], 4.0, 10.0).unwrap();
            let pin = crate::boolean::boolean(side, ball, crate::BooleanOp::Union)
                .unwrap()
                .unwrap();
            dome_split(pin, ([0.0; 3], [-s, c, 0.0], [0.0, 0.0, 1.0]))
        };
        let count = {
            let b = split();
            past_the_side(&b, &order(&b)).len()
        };
        assert!(count >= 2, "{degrees}: {count} faces");
        for first in 0..count {
            let b = split();
            let o = order(&b);
            let mut dome = past_the_side(&b, &o);
            dome.rotate_left(first);
            if let Err(e) = shell(&b, &o, &dome, -2.0) {
                panic!("{degrees}, piece {first} first: {e:?}");
            }
            assert!(b.is_manifold_solid().unwrap(), "{degrees}, {first}");
            assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0);
            assert!(
                rel(volume(&b), v) < 1e-9,
                "{degrees}, piece {first} first: {} {v}",
                volume(&b)
            );
        }
    }
}

/// The capsule's dome split at z = 11 and cut off flat at z = 12, shelled 1 inward and open at
/// both bands and the flat (#33991). The side's offset meets the dome's sphere at z = 13, above
/// the flat: the bands joined do not reach the crossing either, so they stay two faces and the
/// rim is bridged at z = 10, as without the split. V = 250 pi - pi 16 9 = 106 pi.
#[test]
fn a_split_dome_cut_off_below_the_crossing_is_bridged_as_a_whole_one() {
    all_fixes();
    for split in [false, true] {
        let top = make_box([-6.0, -6.0, 12.0], [12.0, 12.0, 4.0]).unwrap();
        let mut b = crate::boolean::boolean(capsule([0.0; 3]), top, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        if split {
            b = split_at_height(&b, [4.8, 0.0, 11.4], 11.0);
        }
        let o = order(&b);
        let open = past_the_side(&b, &o);
        assert_eq!(open.len(), if split { 3 } else { 2 });
        shell(&b, &o, &open, -1.0).unwrap();
        assert!(b.is_manifold_solid().unwrap(), "split {split}");
        assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0);
        assert!(
            rel(volume(&b), 106.0 * PI) < 1e-9,
            "split {split}: {}",
            volume(&b)
        );
    }
}

/// A slot's end: the block x 0..20, y -5..5, z 0..10 with the half cylinder r 5 about the
/// line x = 20, y = 0 on its end, its flat sides running smoothly into the round end;
/// shelled 1 inward and open at the round end (#13704). The sides' offsets, the planes
/// y = -4 and y = 4, run on past the lines where the round begins until they meet the
/// round's cylinder, 3 further on; the round keeps the two strips between. The cavity's
/// section across z is the rectangle x 1..20, y -4..4 and the part of the disc r 5 about
/// (20, 0) with x > 20 and |y| < 4, of area 12 + 25 asin(4 / 5), over z 1..9. It was cut
/// flat where the round begins (the cavity's section ending at x = 20).
///
/// V = 10 (200 + 25 pi / 2) - 8 (152 + 12 + 25 asin(4 / 5)).
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_slot_shelled_open_at_its_round_end_keeps_the_round_up_to_its_inner_walls() {
    all_fixes();
    let block = make_box([0.0, -5.0, 0.0], [20.0, 10.0, 10.0]).unwrap();
    let end = make_cylinder([20.0, 0.0, 0.0], 5.0, 10.0).unwrap();
    let b = crate::boolean::boolean(block, end, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    let solid = 10.0 * (200.0 + 12.5 * PI);
    assert!(rel(volume(&b), solid) < 1e-9, "{} {solid}", volume(&b));
    // the round end is two faces, either side of the cylinder's seam at y = 0
    let o = order(&b);
    let k = Kernel::default();
    let round: Vec<usize> = (0..o.faces.len())
        .filter(|&i| {
            let bx = face_bounding_box(&k, &b.lock(), o.faces[i], true).unwrap();
            (bx.max().x - 25.0).abs() < 1e-6 && bx.min().x > 19.9
        })
        .collect();
    assert_eq!(round.len(), 2);
    shell(&b, &o, &round, -1.0).unwrap();
    assert!(b.is_manifold_solid().unwrap());
    assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0);
    let want = solid - 8.0 * (164.0 + 25.0 * 0.8_f64.asin());
    assert!(rel(volume(&b), want) < 1e-9, "{} {want}", volume(&b));
}

/// The slot's end of [`a_slot_shelled_open_at_its_round_end_keeps_the_round_up_to_its_inner_walls`]
/// with each half of its round split by the plane x = 22, short of the inner walls' crossing
/// at x = 23, and open at all four (#33991): the same solid, so the same volume. It was cut flat
/// where the round begins.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_slot_shelled_open_at_a_split_round_end_keeps_the_round_up_to_its_inner_walls() {
    all_fixes();
    let block = make_box([0.0, -5.0, 0.0], [20.0, 10.0, 10.0]).unwrap();
    let end = make_cylinder([20.0, 0.0, 0.0], 5.0, 10.0).unwrap();
    let mut b = crate::boolean::boolean(block, end, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    let solid = volume(&b);
    for y in [-3.0, 3.0] {
        let across = ([22.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        b = split_by_plane(&b, [24.0, y, 5.0], across);
    }
    let o = order(&b);
    let k = Kernel::default();
    let round: Vec<usize> = (0..o.faces.len())
        .filter(|&i| {
            let bx = face_bounding_box(&k, &b.lock(), o.faces[i], true).unwrap();
            bx.min().x > 19.9
        })
        .collect();
    assert_eq!(round.len(), 4);
    shell(&b, &o, &round, -1.0).unwrap();
    assert!(b.is_manifold_solid().unwrap());
    assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0);
    let want = solid - 8.0 * (164.0 + 25.0 * 0.8_f64.asin());
    assert!(rel(volume(&b), want) < 1e-9, "{} {want}", volume(&b));
}

/// A 20 x 10 x 10 block whose top edge along y at x = 20 is rounded r 3, shelled 1 inward and
/// open at its top (#13704): the round runs smoothly into the open top, and its offset, the
/// round r 2 about the same axis, turns away from the top's plane and never reaches it. The
/// step between the top's edge and the round's offset is bridged by a wall, as before: the
/// cavity's section across y is the rectangle x 1..19, z 1..7, the rectangle x 1..17,
/// z 7..10 and the quarter disc r 2 about (17, 7), over y 1..9.
///
/// V = 10 (200 - 9 + 9 pi / 4) - 8 (108 + 48 + pi).
#[test]
fn a_box_with_a_rounded_top_edge_open_at_its_top_keeps_its_bridged_rim() {
    all_fixes();
    let b = make_box([0.0; 3], [20.0, 10.0, 10.0]).unwrap();
    let rim = edge_at(&b, [20.0, 5.0, 10.0]);
    blend(&b, Blend::Round, &[rim], &[3.0], &[], Corners::Filled).unwrap();
    let solid = 10.0 * (200.0 - 9.0 + 9.0 * PI / 4.0);
    assert!(rel(volume(&b), solid) < 1e-9, "{}", volume(&b));
    let o = order(&b);
    let top = face(&b, &o, |bx| {
        (bx.min().z - 10.0).abs() < 1e-9 && (bx.max().z - 10.0).abs() < 1e-9
    });
    shell(&b, &o, &[top], -1.0).unwrap();
    assert!(b.is_manifold_solid().unwrap());
    assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0);
    let want = solid - 8.0 * (156.0 + PI);
    assert!(rel(volume(&b), want) < 1e-9, "{} {want}", volume(&b));
}

/// The capsule with its bottom rim rounded r 2, shelled 1 inward and open at both its dome
/// and its bottom (#13704): two open faces, each with a wall running smoothly into it. The
/// side's offset reaches the dome (the cylinder r 4 meets the sphere 3 above the dome's
/// base), so the side ends on the dome; the round's offset, the round r 1 about the same
/// circle, turns away from the bottom's plane, so the step there is bridged, as before. The
/// cavity, about the axis: the cylinder r 3 from z 0 to 2, the quarter round r 1 about the
/// circle r 3 at z 2 (a quarter disc of area pi / 4 whose centroid is 3 + 4 / (3 pi) from
/// the axis), the cylinder r 4 from z 2 to 13, and the cap of the ball above z 13, of
/// height 2.
///
/// Solid: 1000 pi / 3 less the rim the round takes off, 2 pi (16 - 8 / 3 - 3 pi) (the square
/// 2 x 2 at r 3..5 less the quarter disc r 2, by their centroids' circles).
/// Cavity: 18 pi + 2 pi (3 + 4 / (3 pi)) pi / 4 + 176 pi + 52 pi / 3.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_capsule_open_at_its_dome_and_at_its_rounded_bottom_bridges_only_the_bottom() {
    all_fixes();
    let b = capsule([0.0; 3]);
    let rim = edge_at(&b, [0.0, 5.0, 0.0]);
    blend(&b, Blend::Round, &[rim], &[2.0], &[], Corners::Filled).unwrap();
    let solid = 1000.0 * PI / 3.0 - 2.0 * PI * (16.0 - 8.0 / 3.0 - 3.0 * PI);
    assert!(rel(volume(&b), solid) < 1e-9, "{} {solid}", volume(&b));
    let o = order(&b);
    let dome = face(&b, &o, |bx| (bx.max().z - 15.0).abs() < 1e-6);
    let bottom = face(&b, &o, |bx| {
        bx.min().z.abs() < 1e-9 && bx.max().z.abs() < 1e-9
    });
    shell(&b, &o, &[dome, bottom], -1.0).unwrap();
    assert!(b.is_manifold_solid().unwrap());
    assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0);
    let cavity =
        18.0 * PI + 2.0 * PI * (3.0 + 4.0 / (3.0 * PI)) * PI / 4.0 + 176.0 * PI + 52.0 * PI / 3.0;
    let want = solid - cavity;
    assert!(rel(volume(&b), want) < 1e-9, "{} {want}", volume(&b));
}

/// A neck lofted (degree 1) from a 4 x 4 square to a circle r 2, 16 above it, each square side
/// ruled to a quarter of the circle, standing on the top of a cylinder r 20, 60 high (its seam
/// turned 0.6131 rad, as SolidCraft's are) and of a 60 x 40 x 25 block, shelled closed with a
/// 2.4 wall (#22790). The neck lies between the planes x = -2 and x = 2, 4 apart, so it holds
/// no cavity and stays solid. On the block the neck is 5 of 11 faces and came off as a
/// feature; on the cylinder it is 5 of 8, more than half, so it was never tried and the
/// shell was refused for its folding offset.
///
/// The neck: a section at height t is (1 - t) L + t A, so its area is (1 - t)^2 16 +
/// t^2 4 pi + t (1 - t) times the loop integral of L x A'. Over one side, L = (2, 4s - 2) and A
/// the rational quarter circle (weight cos 45 degrees on its middle point), that integral is
/// 4 times the integral of A's x, (sqrt2 + 1) pi / 2 - 2. So the neck is 64 pi (2 + sqrt2) / 3.
/// The voids: pi 17.6^2 55.2 and 55.2 x 35.2 x 20.2.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle and the seam's turn, not ops geometry
fn a_thin_lofted_neck_stays_solid_on_a_cylinder_as_on_a_block() {
    all_fixes();
    let corner = |i: usize, z: f64| {
        let [x, y] = [[2.0, -2.0], [2.0, 2.0], [-2.0, 2.0], [-2.0, -2.0]][i % 4];
        [x, y, z]
    };
    let neck = |z: f64| {
        let square = (0..4)
            .map(|i| crate::sweep::Curve::Line {
                start: corner(i, z),
                end: corner(i + 1, z),
            })
            .collect::<Vec<_>>();
        let circle = (0..4u8)
            .map(|i| crate::sweep::Curve::Arc {
                center: [0.0, 0.0, z + 16.0],
                axis: [0.0, 0.0, 1.0],
                reference: [1.0, 0.0, 0.0],
                radius: 2.0,
                start: f64::from(i) * PI / 2.0 - PI / 4.0,
                end: f64::from(i + 1) * PI / 2.0 - PI / 4.0,
            })
            .collect::<Vec<_>>();
        crate::sweep::loft(&[square, circle], 1, true).unwrap()
    };
    let neck_volume = 64.0 * PI * (2.0 + 2f64.sqrt()) / 3.0;
    assert!(rel(volume(&neck(60.0)), neck_volume) < 1e-9);
    let (s, c) = det::sin_cos(0.6131_f64);
    let cylinder = make_cylinder([0.0; 3], 20.0, 60.0).unwrap();
    cylinder
        .transform(&[
            [c, s, 0.0, 0.0],
            [-s, c, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
        .unwrap();
    let block = make_box([-30.0, -20.0, 0.0], [60.0, 40.0, 25.0]).unwrap();
    for (base, z, whole, void) in [
        (
            cylinder,
            60.0,
            PI * 400.0 * 60.0,
            PI * det::powi(17.6_f64, 2) * 55.2,
        ),
        (block, 25.0, 60_000.0, 55.2 * 35.2 * 20.2),
    ] {
        let b = crate::boolean::boolean(base, neck(z), crate::BooleanOp::Union)
            .unwrap()
            .unwrap();
        assert!(rel(volume(&b), whole + neck_volume) < 1e-9, "{z}");
        shell(&b, &order(&b), &[], -2.4).unwrap_or_else(|e| panic!("{z}: {e:?}"));
        let want = whole + neck_volume - void;
        assert!(rel(volume(&b), want) < 1e-9, "{z}: {} {want}", volume(&b));
        assert!(b.is_manifold_solid().unwrap(), "{z}");
        assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0, "{z}");
    }
}

/// The neck of the test above flaring out again, past its circle r 2 at 10 high, to a 12 x 12
/// square 16 high, on the same cylinder (#22790). Its 9 faces are more than half the body's
/// 12, and no two planes square to the cylinder's top and 4.8 apart hold it, so it is no
/// feature the wall fills: the shell is refused for the neck's folding offset, as before, and
/// the body is left as it was.
#[test]
fn a_lofted_neck_flaring_wider_than_twice_the_wall_on_a_cylinder_is_refused() {
    all_fixes();
    let square = |h: f64, z: f64| {
        let p = [[h, -h, z], [h, h, z], [-h, h, z], [-h, -h, z]];
        (0..4)
            .map(|i| crate::sweep::Curve::Line {
                start: p[i],
                end: p[(i + 1) % 4],
            })
            .collect::<Vec<_>>()
    };
    let circle = (0..4u8)
        .map(|i| crate::sweep::Curve::Arc {
            center: [0.0, 0.0, 70.0],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: 2.0,
            start: f64::from(i) * PI / 2.0 - PI / 4.0,
            end: f64::from(i + 1) * PI / 2.0 - PI / 4.0,
        })
        .collect::<Vec<_>>();
    let neck =
        crate::sweep::loft(&[square(2.0, 60.0), circle, square(6.0, 76.0)], 1, true).unwrap();
    let base = make_cylinder([0.0; 3], 20.0, 60.0).unwrap();
    let b = crate::boolean::boolean(base, neck, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    let before = volume(&b);
    match shell(&b, &order(&b), &[], -2.4) {
        Err(Error::WallFolds { .. }) => {}
        other => panic!("{other:?}"),
    }
    assert!(rel(volume(&b), before) < 1e-12);
}

/// A 1200 x 2400 cylinder (r 600) with a 140 x 140 boss (r 70) on its top whose side touches
/// the top's rim from inside (its axis 530 from the cylinder's: 530 + 70 = 600), shelled
/// closed with a 72 wall (stress corpus S6050, S0837). The boss's side offset by 72 passes its
/// radius, 70, and collapses: the shell is refused for it, naming that radius. The retry
/// with the boss taken off caps its footprint, a circle split where it touches the rim and at
/// the boss's seam. The footprint's two arcs run between the cap and the top, on one plane,
/// and at both vertices their offsets take the vertex's image as an end. Their extended UV
/// curves, each wound round the circle many times, coincide: their thousands of crossings
/// within the tolerance had some five thousand stretches certified for moving to a curve end
/// (over 90 s). Since #22785 the cap's rim on the top's plane is taken out, so the base is a
/// plain cylinder that shells, and the boss (narrower than twice the wall) is joined back on
/// solid: π·600²·2400 + π·70²·140 − π·528²·2256.
#[test]
#[allow(clippy::disallowed_methods)] // the seams' turn places the test body, not ops geometry
fn a_thin_boss_touching_its_faces_rim_stays_solid_without_winding_its_footprint() {
    all_fixes();
    // each circle's seam turned 0.6131 rad about its axis, as SolidCraft's cylinders have it
    let (s, c) = det::sin_cos(0.6131_f64);
    let turned = |x: f64, z: f64| {
        [
            [c, s, 0.0, 0.0],
            [-s, c, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [x, 0.0, z, 1.0],
        ]
    };
    let base = make_cylinder([0.0; 3], 600.0, 2400.0).unwrap();
    base.transform(&turned(0.0, 0.0)).unwrap();
    let boss = make_cylinder([0.0; 3], 70.0, 140.0).unwrap();
    boss.transform(&turned(530.0, 2400.0)).unwrap();
    let b = crate::boolean::boolean(base, boss, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    let o = order(&b);
    let (r, certified) = session::counted(
        solidcore::kernel::WorkCounters::contact_stretch_certifications,
        || shell(&b, &o, &[], -72.0),
    );
    r.unwrap();
    let want =
        PI * 360_000.0 * 2400.0 + PI * 4900.0 * 140.0 - PI * det::powi(528.0_f64, 2) * 2256.0;
    assert!(rel(volume(&b), want) < 1e-9, "{} {want}", volume(&b));
    assert!(b.is_manifold_solid().unwrap());
    assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0);
    // the shells' own intersections certify under a hundred stretches; the footprint's wound
    // extensions certified thousands
    assert!(certified < 1_000, "{certified} stretches certified");
}

/// A basin: a 100 x 60 x 30 slab less a ruled pocket (60 x 46 at the top, 4 from the front, 40 x
/// 20 at its floor 20 down), shelled open at its bottom, each wall moved in by t with sharp
/// edges. The cavity is the slab shrunk by t (open at z = 0) less the pocket grown by t, each
/// sloped side moved out along its normal; the volume, slab - pocket - cavity, is a cubic in z
/// integrated by hand. From t ~ 2.70 the front side's offset passes the front wall's below the
/// 4 mm rim, and the rim stays solid: the cavity's front stops at y = t (from
/// z = (28 - (1 + sqrt 1.64) t) / 0.8 up).
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_basin_shells_past_its_rim_to_its_closed_form() {
    session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
    let rect = |x0: f64, y0: f64, x1: f64, y1: f64, z: f64| {
        let p = [[x0, y0, z], [x1, y0, z], [x1, y1, z], [x0, y1, z]];
        (0..4)
            .map(|i| crate::sweep::Curve::Line {
                start: p[i],
                end: p[(i + 1) % 4],
            })
            .collect::<Vec<_>>()
    };
    let pocket = crate::sweep::loft(
        &[
            rect(20.0, 4.0, 80.0, 50.0, 30.0),
            rect(30.0, 20.0, 70.0, 40.0, 10.0),
        ],
        1,
        true,
    )
    .unwrap();
    let slab = make_box([0.0; 3], [100.0, 60.0, 30.0]).unwrap();
    let basin = crate::boolean::boolean(slab, pocket, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    // The pocket grown by t at height z: x from 35 - z/2 - t sqrt5/2 to 65 + z/2 + t sqrt5/2, y
    // from 28 - 0.8 z - t sqrt1.64 (or y = t, where that is less) to 35 + z/2 + t sqrt5/2, for
    // z = 10 - t ... 30 - t; its sides stay inside the shrunk slab in x and at the back for t <= 6.
    let (r5, r164) = (5f64.sqrt(), 1.64f64.sqrt());
    let integral = |c: [f64; 3], lo: f64, hi: f64| {
        c[0] * (hi - lo)
            + c[1] * (hi * hi - lo * lo) / 2.0
            + c[2] * (det::powi(hi, 3) - det::powi(lo, 3)) / 3.0
    };
    // (w0 + z)(h0 + h1 z) as coefficients in z.
    let product = |w0: f64, h0: f64, h1: f64| [w0 * h0, w0 * h1 + h0, h1];
    let grown = |t: f64| {
        let (lo, hi, w0) = (10.0 - t, 30.0 - t, 30.0 + r5 * t);
        let full = product(w0, 7.0 + t * (r5 / 2.0 + r164), 1.3);
        let z0 = ((28.0 - r164 * t - t) / 0.8).clamp(lo, hi);
        integral(full, lo, z0) + integral(product(w0, 35.0 + (r5 / 2.0 - 1.0) * t, 0.5), z0, hi)
    };
    let closed = |t: f64| {
        100.0 * 60.0 * 30.0 - grown(0.0) - (100.0 - 2.0 * t) * (60.0 - 2.0 * t) * (30.0 - t)
            + grown(t)
    };
    assert!(rel(volume(&basin), 180_000.0 - grown(0.0)) < 1e-9);
    for (t, want) in [
        (1.0, 17_105.624_041_5),
        (4.0, 63_560.249_228_4),
        (6.0, 90_113.920_210_1),
    ] {
        assert!(rel(closed(t), want) < 1e-12, "the closed form at {t}");
        let b = basin.copy().unwrap();
        let o = order(&b);
        let bottom = face(&b, &o, |bx| {
            bx.min().z.abs() < 1e-9 && bx.max().z.abs() < 1e-9
        });
        shell(&b, &o, &[bottom], -t).unwrap_or_else(|e| panic!("t {t}: {e:?}"));
        assert!(
            rel(volume(&b), want) < 1e-6,
            "t {t}: {} vs {want}",
            volume(&b)
        );
        let report = b.check(crate::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "t {t}: {}", report.text);
    }
}

/// A frustum (r 27.5 at its foot, drafted out 1 degree, 30 high) standing on a slab 30 deep
/// whose plan is a half disc of the same radius and a 55 x 69.94 rectangle off its diameter
/// (#17469). At each end of the diameter the rectangle's side runs tangent into the half
/// disc's wall and the frustum's foot meets the ledge: four faces at one vertex. Shelled in
/// by t, open at the top and at the rectangle's far end, the side's and the ledge's offsets
/// meet at z = -t, the wall's and the frustum's at z1 = t (1 / cos a - 1) / tan a above it,
/// and the vertex's offset is the triangle between them in the plane through the axis; the
/// shell is closed. Its volume is the body less the cavity: the stadium shrunk by t from
/// z = t - 30 up to -t, then the half disc of radius 27.5 - t and the frustum's offset half
/// (radius 27.5 + z tan a - t / cos a) up to z1, then the frustum's offset up to the top.
#[test]
fn a_frustum_on_a_ledge_tangent_into_its_wall_shells_closed() {
    all_fixes();
    // ops computes no trigonometry, so the draft's numbers are written out.
    // tan(1 degree).
    let tan = 0.017_455_064_928_217_585;
    // cos(1 degree).
    let cos = 0.999_847_695_156_391_3;
    let (r, h, len) = (27.5, 30.0, 69.94);
    let body = crate::boolean::union_all(vec![
        crate::make_cone([0.0; 3], r, r + h * tan, h).unwrap(),
        make_cylinder([0.0, 0.0, -h], r, h).unwrap(),
        make_box([-r, 0.0, -h], [2.0 * r, len, h]).unwrap(),
    ])
    .unwrap();
    // the frustum's top radius
    let top = r + h * tan;
    let frustum = PI * h / 3.0 * (r * r + r * top + top * top);
    let whole = frustum + (PI * r * r / 2.0 + 2.0 * r * len) * h;
    assert!(rel(volume(&body), whole) < 1e-9);
    for t in [0.5, 1.0, 2.0] {
        let wall = r - t;
        let inner = |z: f64| r + z * tan - t / cos;
        // the integral of inner(z)^2 from z0 to z1
        let cube = |z: f64| inner(z) * inner(z) * inner(z);
        let squared = |z0: f64, z1: f64| (cube(z1) - cube(z0)) / (3.0 * tan);
        let z1 = t * (1.0 / cos - 1.0) / tan;
        let cavity = (PI * wall * wall / 2.0 + 2.0 * wall * len) * (h - 2.0 * t)
            + PI * wall * wall / 2.0 * (z1 + t)
            + PI / 2.0 * squared(-t, z1)
            + PI * squared(z1, h);
        let b = body.copy().unwrap();
        let o = order(&b);
        let end = face(&b, &o, |bx| {
            (bx.min().y - len).abs() < 1e-9 && (bx.max().y - len).abs() < 1e-9
        });
        let lid = face(&b, &o, |bx| {
            (bx.min().z - h).abs() < 1e-9 && (bx.max().z - h).abs() < 1e-9
        });
        shell(&b, &o, &[end, lid], -t).unwrap_or_else(|e| panic!("t {t}: {e:?}"));
        assert!(
            rel(volume(&b), whole - cavity) < 1e-9,
            "t {t}: {} vs {}",
            volume(&b),
            whole - cavity
        );
        let report = b.check(crate::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "t {t}: {}", report.text);
    }
}

#[test]
fn a_wall_with_no_room_is_refused_before_the_kernel() {
    all_fixes();
    // a wall of 15 inside a block 20 wide leaves no cavity: a point had to be shown more than
    // 15 and half the resolution (5 tolerances) in, and the body reaches 10 at most (at the
    // middle of the open top)
    let b = block();
    let o = order(&b);
    match shell(&b, &o, &[top(&b, &o)], -15.0) {
        Err(Error::WallLeavesNoRoom {
            wall,
            needs,
            deepest,
            unproved: false,
        }) => {
            assert_eq!(wall, 15.0);
            assert_eq!(needs, 15.0 + 5.0 * b.tolerance().unwrap());
            assert!(deepest.is_some_and(|d| d > 0.0 && d <= 10.0), "{deepest:?}");
        }
        other => panic!("{other:?}"),
    }
    // the top moved in 10, as deep as the block: nothing behind it
    let b = block();
    let o = order(&b);
    assert_eq!(
        offset_faces(&b, &o, &[top(&b, &o)], -10.0),
        Err(Error::NoRoom)
    );
}

/// A plate is narrower across its thickness than the requested end-face move. Its width limits
/// a ball around the end of the inward step, but the end can move along the plate's length.
#[test]
fn a_thin_plate_end_moves_inward_along_its_length() {
    all_fixes();
    let b = make_box([0.0; 3], [30.0, 0.008, 20.0]).unwrap();
    let o = order(&b);
    let end = through(&b, &o, [30.0, 0.004, 10.0]);
    offset_faces(&b, &o, &[end], -0.02).unwrap();

    let (record, o) = b.to_record().unwrap();
    assert_eq!(record.shells.len(), 1);
    assert_eq!(b.counts().unwrap(), [6, 12, 8]);
    assert!(b.is_manifold_solid().unwrap());
    assert!(rel(volume(&b), 29.98 * 0.008 * 20.0) < 1e-9);
    assert_offset_plane(&b, &o, &record, [29.98, 0.004, 10.0], [1.0, 0.0, 0.0]);
}

/// An off-axis cut leaves two ends on a thin annulus. On one end, a straight
/// inward ray can enter the bore before it reaches the requested depth.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_planar_cut_moves_inward_along_a_thin_ring() {
    all_fixes();
    let (outer, inner, height, cut) = (25.0, 23.0, 15.0, 15.0);
    let ring = crate::boolean::boolean(
        make_cylinder([0.0; 3], outer, height).unwrap(),
        make_cylinder([0.0; 3], inner, height).unwrap(),
        crate::BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let tool = crate::split::Tool {
        surface: solidcore_record::brep::Surface::Plane {
            origin: [cut, 0.0, 0.0],
            u_axis: [0.0, 1.0, 0.0],
            v_axis: [0.0, 0.0, 1.0],
        },
        domain: [[-outer, outer], [-height, 2.0 * height]],
    };
    let mid = |x: f64| 0.5 * (f64::sqrt(outer * outer - x * x) + f64::sqrt(inner * inner - x * x));
    let ring_segment = |x| disc_segment(outer, x) - disc_segment(inner, x);
    let outward = [1.0, 0.0, 0.0];
    for (distance, moved) in [(3.5, 11.5), (4.0, 11.0), (6.0, 9.0), (10.0, 5.0)] {
        let (body, _) = crate::split::split_body(&ring, &tool).unwrap().unwrap();
        let o = order(&body);
        let end = through(&body, &o, [cut, mid(cut), height / 2.0]);
        offset_faces(&body, &o, &[end], -distance).unwrap();

        let (record, o) = body.to_record().unwrap();
        assert_eq!(record.shells.len(), 1);
        assert_eq!(body.counts().unwrap(), [6, 12, 8]);
        body.check_solid().unwrap();
        assert_offset_plane(
            &body,
            &o,
            &record,
            [moved, mid(moved), height / 2.0],
            outward,
        );
        assert_offset_plane(&body, &o, &record, [cut, -mid(cut), height / 2.0], outward);
        // The two cuts each remove half of an annular circular segment.
        let expected = height
            * (PI * (outer * outer - inner * inner)
                - 0.5 * (ring_segment(cut) + ring_segment(moved)));
        assert!(rel(volume(&body), expected) < 1e-9);
    }
}

#[test]
fn a_planar_face_moves_past_the_middle_of_a_block() {
    all_fixes();
    let b = block();
    // The bottom becomes the nearest boundary before the top reaches z = 2.
    moved_to(
        &b,
        &[[15.0, 10.0, 10.0]],
        -8.0,
        30.0 * 20.0 * 2.0,
        [6, 12, 8],
    );
    let (record, o) = b.to_record().unwrap();
    assert_eq!(record.shells.len(), 1);
    assert_offset_plane(&b, &o, &record, [15.0, 10.0, 2.0], [0.0, 0.0, 1.0]);
}

/// A split can leave a planar cap's UV domain much larger than its trim. Load the cap with
/// wider plane parameters around its unchanged 30 by 20 mm rectangle.
#[test]
fn a_planar_cap_with_a_large_uv_domain_moves_inward() {
    all_fixes();
    let input = block();
    let (mut record, o) = input.to_record().unwrap();
    for interval in &mut record.faces[top(&input, &o)].domain {
        interval[1] += 10_000.0;
    }
    let (b, o) = Body::from_record(&record, true).unwrap();
    let lid = through(&b, &o, [15.0, 10.0, 10.0]);
    offset_faces_with(&b, &o, &[lid], -0.02, Contract::Closed).unwrap();

    let (record, o) = b.to_record().unwrap();
    assert_eq!(record.shells.len(), 1);
    assert_eq!(b.counts().unwrap(), [6, 12, 8]);
    assert!(b.is_manifold_solid().unwrap());
    assert!(rel(volume(&b), 30.0 * 20.0 * 9.98) < 1e-9);
    assert_offset_plane(&b, &o, &record, [15.0, 10.0, 9.98], [0.0, 0.0, 1.0]);
}

/// The arms of this L-shaped cap are narrower than the first grid cell centre is from the
/// side on every grid over its 100 mm square. Lines across that square still meet each arm.
#[test]
fn a_planar_cap_with_narrow_arms_moves_inward() {
    all_fixes();
    let block = make_box([0.0; 3], [100.0, 100.0, 10.0]).unwrap();
    let corner = make_box([1.0, 1.0, -1.0], [100.0, 100.0, 12.0]).unwrap();
    let b = crate::boolean::boolean(block, corner, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let o = order(&b);
    let lid = through(&b, &o, [0.5, 50.0, 10.0]);
    offset_faces(&b, &o, &[lid], -0.02).unwrap();

    let (record, o) = b.to_record().unwrap();
    assert_eq!(record.shells.len(), 1);
    assert_eq!(b.counts().unwrap(), [8, 18, 12]);
    assert!(b.is_manifold_solid().unwrap());
    assert!(rel(volume(&b), (100.0 * 100.0 - 99.0 * 99.0) * 9.98) < 1e-9);
    assert_offset_plane(&b, &o, &record, [0.5, 50.0, 9.98], [0.0, 0.0, 1.0]);
}

/// A diametral cut crosses a rounded B-spline shoulder between its two tangent rails.
#[test]
fn a_planar_cut_across_a_rounded_cylinder_moves_inward() {
    use crate::sweep::{revolve, Curve};
    use solidcore::surface::surface::SurfaceKind;
    use solidcore::topology::face::p2::surface;

    all_fixes();
    let (height, inset) = (20.0, 0.02);
    let radial = |r: f64, z| {
        let s = r * std::f64::consts::FRAC_1_SQRT_2;
        [s, s, z]
    };
    let line = |[a, z]: [f64; 2], [b, w]: [f64; 2]| Curve::Line {
        start: radial(a, z),
        end: radial(b, w),
    };
    let control = |r, z| {
        let [x, y, z] = radial(r, z);
        [x, y, z, 1.0]
    };
    let profile = [
        line([0.0, 0.0], [10.0, 0.0]),
        line([10.0, 0.0], [10.0, 18.0]),
        // The meridian r = 10 - 2t², z = 18 + 4t - 2t² meets the cylinder and top
        // tangentially. Its revolution is a spline shoulder, with circular rails.
        Curve::Nurbs {
            degree: 2,
            points: vec![control(10.0, 18.0), control(10.0, 20.0), control(8.0, 20.0)],
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        },
        line([8.0, 20.0], [0.0, 20.0]),
        line([0.0, 20.0], [0.0, 0.0]),
    ];
    // Both radial caps of the open revolution are on the side the cutter removes.
    let cylinder = revolve(&profile, [0.0; 3], [0.0, 0.0, 1.0], 1.5 * PI, true).unwrap();
    let tool = make_box([0.0, -20.0, -1.0], [20.0, 40.0, 22.0]).unwrap();
    let body = crate::boolean::boolean(cylinder, tool, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    // At t = 1/2 the meridian is at (r, z) = (9.5, 19.5).
    let rim_point = [-9.5, 0.0, 19.5];
    let rim_has_kind = |body: &Body, order: &Order, check: fn(&SurfaceKind) -> bool| {
        let rim = order.faces[through(body, order, rim_point)];
        surface(&body.lock(), rim)
            .unwrap()
            .is_some_and(|s| check(s.kind()))
    };
    let o = order(&body);
    assert!(rim_has_kind(&body, &o, |kind| matches!(
        kind,
        SurfaceKind::SurfOfRevolution(_)
    )));
    let cut = through(&body, &o, [0.0, 0.0, height / 2.0]);
    offset_faces(&body, &o, &[cut], -inset).unwrap();

    let (record, o) = body.to_record().unwrap();
    assert_eq!(record.shells.len(), 1);
    assert_eq!(body.counts().unwrap(), [5, 9, 6]);
    assert!(body.is_manifold_solid().unwrap());
    body.check_solid().unwrap();
    assert!(rim_has_kind(&body, &o, |kind| matches!(
        kind,
        SurfaceKind::BSpline(_)
    )));
    assert_offset_plane(
        &body,
        &o,
        &record,
        [-inset, 0.0, height / 2.0],
        [1.0, 0.0, 0.0],
    );

    // Over the shoulder, integrating r² z' and r z' from t=0 to t=1 gives 936/5
    // and 58/3. Below it r=10 over 18 mm. At each height the half-disk has area
    // pi*r²/2 and the diametral cut has width 2*r.
    let half_volume = PI / 2.0 * (1800.0 + 936.0 / 5.0);
    let cut_area = 2.0 * (180.0 + 58.0 / 3.0);
    // The removed strip is narrower than the midplane rectangle by at most
    // 2*x*x/rho at depth x, since rho - sqrt(rho^2 - x^2) = x^2/(rho + sqrt(...)).
    let expected = half_volume - cut_area * inset;
    let strip_bound = 2.0 * height * inset * inset * inset / (3.0 * 8.0);
    let measured = volume(&body);
    let volume_error = 1e-8 * half_volume;
    assert!(
        (expected - volume_error..=expected + strip_bound + volume_error).contains(&measured),
        "{measured} vs {expected} + [0, {strip_bound}]"
    );
}

/// The reach of the cut on a kernel fillet whose exact round definition is still attached.
#[test]
fn a_planar_cut_across_an_exact_round_has_certified_reach() {
    use solidcore::offset::offset_executive::reach::{local_extension_reach, EdgeBounds};
    use solidcore::surface::{plane::Plane, surface::Surface};
    use solidcore::topology::{edgeuse::p1::faceuse_region, face::p2::faceuses};
    use solidcore::Vec3;

    all_fixes();
    let (height, inset) = (20.0, 0.02);
    let cylinder = make_cylinder([0.0; 3], 10.0, height).unwrap();
    let rim = edge_at(&cylinder, [0.0, 10.0, height]);
    blend(
        &cylinder,
        Blend::Round,
        &[rim],
        &[2.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let tool = make_box([0.0, -20.0, -1.0], [20.0, 40.0, 22.0]).unwrap();
    let body = crate::boolean::boolean(cylinder, tool, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    assert_eq!(exact_round_radii(&body), [2.0]);
    let o = order(&body);
    let cut = o.faces[through(&body, &o, [0.0, 0.0, height / 2.0])];
    let b = body.lock();
    let (primary, mate) = faceuses(&b, cut).unwrap();
    let primary = primary.unwrap();
    let outside = if faceuse_region(&b, primary).unwrap() == b.infinite_region() {
        primary
    } else {
        mate.unwrap()
    };
    let plane = Surface::from(Plane::from_normal(Point3::new(-inset, 0.0, 0.0), Vec3::X));
    let reach = run("ExactRoundReach", |k| {
        local_extension_reach(
            k,
            &b,
            outside,
            &[(cut, &plane)],
            &[],
            1e-3,
            &mut EdgeBounds::default(),
        )
    })
    .unwrap()
    .unwrap();
    assert!(reach.apart.is_empty(), "{reach:?}");
    assert_eq!(reach.crossing.len(), 2, "{reach:?}");
    assert!(reach.reach.is_finite() && reach.reach >= inset, "{reach:?}");
    assert!(
        (inset..=inset + b.tolerance()).contains(&reach.shift),
        "{reach:?}"
    );
}

fn assert_offset_plane(
    b: &Body,
    o: &Order,
    record: &solidcore_record::brep::Brep,
    point: [f64; 3],
    outward: [f64; 3],
) {
    let f = through(b, o, point);
    assert!(matches!(
        record.faces[f].surface,
        solidcore_record::brep::Surface::Plane { .. }
    ));
    let normal = b.face_plane_normal(o, f).unwrap().unwrap();
    for (got, want) in normal.value.into_iter().zip(outward) {
        assert!((got - want).abs() <= 1e-9 + normal.bound, "{normal:?}");
    }
}

/// `b` shelled closed by `wall`, checked: one valid body of two shells, the inner one round a
/// void region, of `whole - cavity` (to 1e-9 of the whole and 1e-3 of the cavity, so a cavity
/// left out fails; but never below 1e-12 of the whole, the volume's own rounding, where the
/// cavity is too small for its volume to tell: the void shell shows it).
fn shelled_closed(b: &Body, wall: f64, whole: f64, cavity: f64, label: &str) {
    let o = order(b);
    shell(b, &o, &[], -wall).unwrap_or_else(|e| panic!("{label}: wall {wall}: {e:?}"));
    let v = volume(b);
    let want = whole - cavity;
    assert!(
        (v - want).abs() <= (1e-9 * whole).min(1e-3 * cavity).max(1e-12 * whole),
        "{label}: wall {wall}: V {v} vs {want}"
    );
    let (rec, _) = b.to_record().unwrap();
    assert_eq!(rec.shells.len(), 2, "{label}: wall {wall}");
    assert_eq!(
        rec.regions.len(),
        3,
        "{label}: wall {wall}: {:?}",
        rec.regions
    );
    assert!(
        !rec.regions[1].void && rec.regions[2].void,
        "{label}: wall {wall}: {:?}",
        rec.regions
    );
    let report = b.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{label}: wall {wall}: {}", report.text);
}

/// solidcraft#27213: a block shelled closed with a wall just short of half its height keeps a
/// sealed cavity down to the kernel's resolution, whatever the block's size; the room test
/// asked for a thousandth of the wall beyond it, so a 60 x 40 x 25 block refused a wall of 12.49
/// (a cavity 35.02 x 15.02 x 0.02) and the block 100 times larger one of 1249 (a cavity 2
/// thick). Closed forms: the block less (a - 2t)(b - 2t)(c - 2t). At the limit itself, walls
/// 1e-3, 20 tolerances and 4 tolerances short of 12.5 leave cavities 2e-3, 4e-4 and 8e-5
/// thick, each built as a void shell of its own. The wall of half the height, 12.5, closes the
/// cavity. A wall a quarter tolerance short of it leaves a cavity half a tolerance thick.
/// Both are refused, naming the wall, the depth a point had to be shown at (the wall and half
/// the body's tolerance) and the deepest point found, and the block left as it
/// was.
#[test]
fn a_block_shelled_closed_keeps_a_cavity_down_to_the_kernels_tolerance() {
    all_fixes();
    let tol = make_box([0.0; 3], [1.0; 3]).unwrap().tolerance().unwrap();
    let cavity = |[a, b, c]: [f64; 3], t: f64| (a - 2.0 * t) * (b - 2.0 * t) * (c - 2.0 * t);
    let at_the_limit = [12.49, 12.5 - 1e-3, 12.5 - 20.0 * tol, 12.5 - 4.0 * tol];
    for (size, walls) in [
        ([60.0, 40.0, 25.0], &[12.45, 12.48][..]),
        ([60.0, 40.0, 25.0], &at_the_limit[..]),
        ([6000.0, 4000.0, 2500.0], &[1245.0, 1249.0][..]),
        ([0.6, 0.4, 0.25], &[0.124][..]),
    ] {
        let whole = size[0] * size[1] * size[2];
        for &t in walls {
            let b = make_box([0.0; 3], size).unwrap();
            shelled_closed(&b, t, whole, cavity(size, t), &format!("block {size:?}"));
        }
    }
    // the issue's figures: 59989.479992 and 59989479992 for the walls it found refused
    assert!((60000.0 - cavity([60.0, 40.0, 25.0], 12.49) - 59989.479992).abs() < 1e-9);
    assert_eq!(
        6e10 - cavity([6000.0, 4000.0, 2500.0], 1249.0),
        59_989_479_992.0
    );
    for t in [12.5, 12.5 - 0.25 * tol] {
        let b = make_box([0.0; 3], [60.0, 40.0, 25.0]).unwrap();
        let o = order(&b);
        match shell(&b, &o, &[], -t) {
            Err(Error::WallLeavesNoRoom {
                wall,
                needs,
                deepest,
                unproved: false,
            }) => {
                assert_eq!((wall, needs), (t, t + 0.5 * tol));
                // the middle plane, 12.5 in, found to within a micrometre, never past it
                assert!(
                    deepest.is_some_and(|d| d <= 12.5 + 1e-12 && d > 12.5 - 1e-3),
                    "{t}: {deepest:?}"
                );
            }
            other => panic!("{t}: {other:?}"),
        }
        assert!(rel(volume(&b), 60000.0) < 1e-12, "{t}");
        b.check_solid().unwrap();
    }
}

#[test]
fn a_closed_shell_keeps_a_cavity_two_zone_tolerances_thick() {
    all_fixes();
    let wall = 12.49999;
    // The sealed inset has the same six faces as the box, with each dimension reduced by 2t.
    let cavity = 35.00002 * 15.00002 * 0.00002;
    for (angle, label) in [(0.0, "axis-aligned"), (0.37, "rotated")] {
        let b = make_box([0.0; 3], [60.0, 40.0, 25.0]).unwrap();
        let turn = crate::affine::rotation([0.0; 3], [1.0, 2.0, 3.0], angle).unwrap();
        if angle != 0.0 {
            b.transform(&turn).unwrap();
        }
        let position_bound = 0.25 * b.tolerance().unwrap();
        shelled_closed(&b, wall, 60_000.0, cavity, label);
        let (record, _) = b.to_record().unwrap();
        assert_eq!(record.faces.len(), 12, "{label}");
        assert_eq!(record.edges.len(), 24, "{label}");
        assert_eq!(record.vertices.len(), 16, "{label}");
        assert!(record
            .faces
            .iter()
            .all(|face| matches!(face.surface, solidcore_record::brep::Surface::Plane { .. })));
        // The inset corners must lie one wall thickness from each of their three outer planes.
        // A quarter tolerance keeps the position tests of the two thin ends disjoint.
        for x in [wall, 60.0 - wall] {
            for y in [wall, 40.0 - wall] {
                for z in [wall, 25.0 - wall] {
                    let corner = crate::affine::apply_point(&turn, [x, y, z]);
                    assert!(
                        record.vertices.iter().any(|vertex| {
                            vertex
                                .point
                                .into_iter()
                                .zip(corner)
                                .all(|(actual, want)| (actual - want).abs() <= position_bound)
                        }),
                        "{label}: no inset vertex at {corner:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_closed_shell_keeps_a_thin_cavity_across_scales_and_away_from_origin() {
    all_fixes();
    let half_gap = 0.00001;
    for (corner, [a, b, c], label) in [
        ([0.0; 3], [0.6, 0.4, 0.25], "small block"),
        ([0.0; 3], [60_000.0, 40_000.0, 25_000.0], "large block"),
        (
            [100_000.0, -200_000.0, 50_000.0],
            [60.0, 40.0, 25.0],
            "far block",
        ),
        // solidcraft#32125, from the #32672 review: the small block placed away from the origin
        (
            [100.0, -70.0, 30.0],
            [0.6, 0.4, 0.25],
            "small block away from the origin",
        ),
    ] {
        let body = make_box(corner, [a, b, c]).unwrap();
        let position_bound = 0.25 * body.tolerance().unwrap();
        let wall = c / 2.0 - half_gap;
        let cavity = (a - 2.0 * wall) * (b - 2.0 * wall) * (2.0 * half_gap);
        shelled_closed(&body, wall, a * b * c, cavity, label);
        let (record, _) = body.to_record().unwrap();
        assert_eq!(record.faces.len(), 12, "{label}");
        assert_eq!(record.edges.len(), 24, "{label}");
        assert_eq!(record.vertices.len(), 16, "{label}");
        assert!(
            record
                .faces
                .iter()
                .all(|face| matches!(face.surface, solidcore_record::brep::Surface::Plane { .. })),
            "{label}"
        );
        for x in [wall, a - wall] {
            for y in [wall, b - wall] {
                for z in [wall, c - wall] {
                    let expected = [corner[0] + x, corner[1] + y, corner[2] + z];
                    assert!(
                        record.vertices.iter().any(|vertex| {
                            vertex
                                .point
                                .into_iter()
                                .zip(expected)
                                .all(|(actual, want)| (actual - want).abs() <= position_bound)
                        }),
                        "{label}: no inset vertex at {expected:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_closed_cylinder_shell_keeps_a_cavity_two_tolerances_high() {
    use solidcore_record::brep::{Curve, Surface};

    all_fixes();
    let radius = 30.0;
    let height = 25.0;
    let wall = 12.49999;
    let inner_radius = radius - wall;
    let outer_volume = PI * radius * radius * height;
    let cavity_volume = PI * inner_radius * inner_radius * 0.00002;
    for (base, label) in [
        ([100.0, -70.0, 30.0], "cylinder away from the origin"),
        ([0.0; 3], "cylinder at the origin"),
    ] {
        let body = seamed_cylinder(base, radius, height);
        let bound = 0.1 * body.tolerance().unwrap();
        shelled_closed(&body, wall, outer_volume, cavity_volume, label);
        let (record, _) = body.to_record().unwrap();
        assert_eq!(record.faces.len(), 6, "{label}");
        assert_eq!(record.edges.len(), 6, "{label}");
        assert_eq!(record.vertices.len(), 4, "{label}");

        for (want_radius, ends) in [
            (radius, [0.0, height]),
            (inner_radius, [wall, height - wall]),
        ] {
            assert!(
                record.faces.iter().any(|face| {
                    matches!(face.surface, Surface::Cylinder { radius, .. }
                        if (radius - want_radius).abs() <= bound)
                }),
                "{label}: no cylindrical face at radius {want_radius}"
            );
            for z in ends {
                let center = [base[0], base[1], base[2] + z];
                assert!(
                    record.edges.iter().any(|edge| {
                        matches!(&edge.curve, Curve::Circle { frame, radius }
                            if (radius - want_radius).abs() <= bound
                                && frame.origin.into_iter().zip(center)
                                    .all(|(got, want)| (got - want).abs() <= bound))
                    }),
                    "{label}: no cap rim at {center:?} with radius {want_radius}"
                );
            }
        }
    }
}

/// solidcraft#27213: balls shelled closed keep a ball of a hundredth of a millimetre or less
/// inside, whatever their size (refused before at radius 10, wall 9.97, and radius 1000, wall
/// 999), down to the limit: a ball of radius 2e-4 and 6e-5 (12 tolerances across) inside one of
/// 10. Closed form: 4/3 pi (R^3 - (R - t)^3).
#[test]
fn a_ball_shelled_closed_keeps_a_cavity_down_to_the_kernels_tolerance() {
    all_fixes();
    let ball = |r: f64| 4.0 / 3.0 * PI * r * r * r;
    for (radius, walls) in [
        (10.0, &[9.96, 9.97, 10.0 - 2e-4, 10.0 - 6e-5][..]),
        (1000.0, &[995.0, 999.0][..]),
        (0.1, &[0.099][..]),
    ] {
        for &t in walls {
            let b = make_sphere([0.0; 3], radius).unwrap();
            shelled_closed(
                &b,
                t,
                ball(radius),
                ball(radius - t),
                &format!("ball r {radius}"),
            );
        }
    }
}

/// The rim of a block shelled open at its top, a ring face 1.5 wide, moved down 0.2 (#6575):
/// the wall below it is 8.5 deep, so the move leaves material, and the room test must find it.
#[test]
fn a_thin_rim_moves_in() {
    all_fixes();
    let b = block();
    let o = order(&b);
    shell(&b, &o, &[top(&b, &o)], -1.5).unwrap();
    let shelled = volume(&b);
    let o = order(&b);
    offset_faces(&b, &o, &[top(&b, &o)], -0.2)
        .unwrap_or_else(|e| panic!("rim moved in 0.2: {e:?}"));
    let rim = 30.0 * 20.0 - 27.0 * 17.0;
    assert!(
        rel(volume(&b), shelled - 0.2 * rim) < 1e-9,
        "{} vs {}",
        volume(&b),
        shelled - 0.2 * rim
    );
}

/// The wall of a hole through the block moved 0.0175 into the material, as a modelled thread
/// sizes its hole (#27064). The block comes from a cut, which keeps no proof, so the call
/// proves it once (`Expect::of_held`); the room test behind the wall takes that proof and does
/// not prove the block again. Counted on the kernel: the volume's sign is decided four times,
/// for the block's proof, the ring the wall moves by (its four faces proved outward before the
/// Boolean, #27064), the local operation's final gate and the result's proof.
#[test]
fn a_hole_wall_moved_in_proves_the_block_once() {
    use solidcore::kernel::WorkCounters;
    all_fixes();
    let hole = make_cylinder([15.0, 10.0, -1.0], 2.5, 12.0).unwrap();
    let b = crate::boolean::boolean(block(), hole, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let o = order(&b);
    let wall = through(&b, &o, [12.5, 10.0, 5.0]);
    // moving the hole's wall changes its radius only: the same faces, edges and vertices
    let before = b.counts().unwrap();
    let (moved, decided) = session::counted(WorkCounters::volume_sign_decisions, || {
        offset_faces(&b, &o, &[wall], -0.0175)
    });
    moved.unwrap_or_else(|e| panic!("hole wall moved in: {e:?}"));
    assert_eq!(decided, 4, "volume signs decided");
    // the same move on a second block made alike commits the ring the fourth decision proves
    // outward (one counter is read at a time)
    let again = crate::boolean::boolean(
        block(),
        make_cylinder([15.0, 10.0, -1.0], 2.5, 12.0).unwrap(),
        crate::BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let (moved, rings) = session::counted(WorkCounters::cylinder_rings, || {
        offset_faces(&again, &o, &[wall], -0.0175)
    });
    moved.unwrap_or_else(|e| panic!("second hole wall moved in: {e:?}"));
    assert_eq!(rings, 1, "rings committed");
    // the hole's radius grows from 2.5 to 2.5175 through the block's 10, the wall within
    // the body's tolerance of its cylinder
    let expected = ABC - PI * 2.5175 * 2.5175 * 10.0;
    let slack = b.tolerance().unwrap() * 2.0 * PI * 2.5175 * 10.0;
    let measured = volume(&b);
    assert!(
        (measured - expected).abs() <= slack + 1e-9 * expected,
        "{measured} vs {expected} within {slack}"
    );
    assert_eq!(b.counts().unwrap(), before);
    assert!(b.is_manifold_solid().unwrap());
    b.check_solid().unwrap();
    let report = b.check(crate::CheckLevel::All).unwrap();
    assert_eq!(report.failures, 0, "{}", report.text);
}

/// The whole cylinder wall through `at` of `b` moved `d` along its outward normal (#27064): a
/// sound, closed solid of `expected` volume (within the wall's tolerance band) with the faces,
/// edges and vertices it had, and the rings the move committed (`WorkCounters::cylinder_rings`,
/// counted only once the ring's result passed the final gate): 1 for a wall between two planes
/// square to its axis, 0 where it moved the general way.
fn wall_moved(b: &Body, at: [f64; 3], d: f64, expected: f64, wall_area: f64) -> u64 {
    use solidcore::kernel::WorkCounters;
    let o = order(b);
    let wall = through(b, &o, at);
    let before = b.counts().unwrap();
    let (moved, rings) = session::counted(WorkCounters::cylinder_rings, || {
        offset_faces(b, &o, &[wall], d)
    });
    moved.unwrap_or_else(|e| panic!("wall through {at:?} moved {d}: {e:?}"));
    let slack = b.tolerance().unwrap() * wall_area;
    let measured = volume(b);
    assert!(
        (measured - expected).abs() <= slack + 1e-9 * expected,
        "{measured} vs {expected} within {slack}"
    );
    assert_eq!(b.counts().unwrap(), before, "faces, edges and vertices");
    assert!(b.is_manifold_solid().unwrap());
    b.check_solid().unwrap();
    let report = b.check(crate::CheckLevel::All).unwrap();
    assert_eq!(report.failures, 0, "{}", report.text);
    rings
}

/// A through hole made smaller, as a modelled thread sizes its hole to the minor diameter
/// (#27064: M6, radius 2.5 to 2.458734): the wall moves into the hole, so the ring between the
/// two radii is added by one union. The volume is the block's less the smaller hole, and the
/// count fails where the general move (no Boolean) runs instead.
#[test]
fn a_through_hole_made_smaller_is_filled_by_one_ring() {
    all_fixes();
    let hole = make_cylinder([15.0, 10.0, -1.0], 2.5, 12.0).unwrap();
    let b = crate::boolean::boolean(block(), hole, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let d = 2.5 - 2.458734;
    let r = 2.458734_f64;
    let rings = wall_moved(
        &b,
        [12.5, 10.0, 5.0],
        d,
        ABC - PI * r * r * 10.0,
        2.0 * PI * 2.5 * 10.0,
    );
    assert_eq!(rings, 1, "the ring's union");
}

/// The same hole made larger: the wall moves into the material, so the ring is cut out by one
/// difference, and the hole's radius is 3.
#[test]
fn a_through_hole_made_larger_is_cut_by_one_ring() {
    all_fixes();
    let hole = make_cylinder([15.0, 10.0, -1.0], 2.5, 12.0).unwrap();
    let b = crate::boolean::boolean(block(), hole, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let rings = wall_moved(
        &b,
        [12.5, 10.0, 5.0],
        -0.5,
        ABC - PI * 9.0 * 10.0,
        2.0 * PI * 3.0 * 10.0,
    );
    assert_eq!(rings, 1, "the ring's difference");
}

/// Two through holes of radius 3, 10 apart in a 40 x 30 x 8 plate, both walls moved 3 into the
/// plate at once: radius 6, so the holes overlap and merge into one opening. The general move
/// left the two walls crossing uncut and refused ("the results are not merged"); the two rings
/// cut together give the plate less the union of the two discs. With `a = acos(5/6)` the discs
/// overlap in `72 a - 10 sqrt 11`, so the union is `U = 72 (pi - a) + 10 sqrt 11` and the
/// opening's outline `24 (pi - a)` long: `V = 8 (1200 - U)`, `A = 2 (1200 - U) + 1120 +
/// 8 * 24 (pi - a)`. Moved 1 instead (radius 4, rings 2 apart), the rings stay apart and the
/// walls move the general way, as before: two holes of radius 4. Moved back in (radius 2) the
/// rings never meet either.
#[test]
#[allow(clippy::disallowed_methods)] // the closed form's angle and root, not ops geometry
fn two_holes_grown_until_they_merge_are_cut_by_their_rings_together() {
    use solidcore::kernel::WorkCounters;
    all_fixes();
    let plate = || {
        let mut b = make_box([0.0; 3], [40.0, 30.0, 8.0]).unwrap();
        for x in [15.0, 25.0] {
            let hole = make_cylinder([x, 15.0, -1.0], 3.0, 10.0).unwrap();
            b = crate::boolean::boolean(b, hole, crate::BooleanOp::Subtract)
                .unwrap()
                .unwrap();
        }
        b
    };
    let walls = |b: &Body, o: &Order| {
        [
            through(b, o, [15.0, 18.0, 4.0]),
            through(b, o, [25.0, 18.0, 4.0]),
        ]
    };

    // the general move alone is refused here (its walls cross uncut), so what follows is the
    // rings' retry, made from the body as it was before that move
    let b = plate();
    let o = order(&b);
    let picked: Vec<_> = walls(&b, &o).iter().map(|&i| o.faces[i]).collect();
    let general = session::with_body("probe", &b, |k, kb| {
        let mut exec = solidcore::offset::offset_faces::OffsetFacesExecutive::new();
        Ok(exec.offset_faces(k, kb, &picked, -3.0).is_err())
    })
    .unwrap();
    assert!(general, "the general move of the two walls is refused");
    let b = plate();
    let o = order(&b);
    let (moved, rings) = session::counted(WorkCounters::cylinder_rings, || {
        offset_faces(&b, &o, &walls(&b, &o), -3.0)
    });
    moved.unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(rings, 2, "both rings cut");
    let a = det::acos(5.0 / 6.0);
    let union = 72.0 * (PI - a) + 10.0 * 11f64.sqrt();
    let want_v = 8.0 * (1200.0 - union);
    let want_a = 2.0 * (1200.0 - union) + 1120.0 + 8.0 * 24.0 * (PI - a);
    assert!(
        rel(volume(&b), want_v) < 1e-9,
        "V {} vs {want_v}",
        volume(&b)
    );
    let area = b.area(1e-10).unwrap();
    assert!(rel(area, want_a) < 1e-9, "A {area} vs {want_a}");
    assert_eq!(b.solid_count().unwrap(), 1);
    let report = b.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);

    for (d, r) in [(-1.0, 4.0), (1.0, 2.0)] {
        let b = plate();
        let o = order(&b);
        let (moved, rings) = session::counted(WorkCounters::cylinder_rings, || {
            offset_faces(&b, &o, &walls(&b, &o), d)
        });
        moved.unwrap_or_else(|e| panic!("{d}: {e:?}"));
        assert_eq!(rings, 0, "{d}: rings apart, the general move");
        let want = 8.0 * (1200.0 - 2.0 * PI * r * r);
        assert!(
            rel(volume(&b), want) < 1e-9,
            "{d}: V {} vs {want}",
            volume(&b)
        );
    }
}

/// A bore of radius 8 through a 40 x 40 x 7 plate, and a boss of radius 8 and height 7 on it,
/// with holes of radius 1.75 centred on the rim, so the wall is left in arcs. All arcs moved
/// together by less than 1.75 still cross the holes. Moved further they pass them: the holes
/// stand whole in the plate, or are gone where the bore swallows them. The general move keeps
/// every edge and was refused there. The volume follows from the area two circles share. A move
/// of 1.75, where the wall only touches the holes, gives that volume or leaves the body as it was.
/// The wall's seam stands at angle 0: with the first hole at 0.3 it splits an arc into two faces,
/// with the first hole at 0 that hole takes it and every arc is one face.
#[test]
#[allow(clippy::disallowed_methods)] // the closed form's angles, not ops geometry
fn a_wall_cut_by_holes_on_its_rim_moves_past_them() {
    all_fixes();
    let (big, small) = (8.0_f64, 1.75_f64);
    // what a circle of radius `r` shares with a hole's, its centre 8 away
    let shared = |r: f64| {
        if r >= big + small {
            return PI * small * small;
        }
        if r <= big - small {
            return 0.0;
        }
        let a = det::acos((big * big + r * r - small * small) / (2.0 * big * r));
        let c = det::acos((big * big + small * small - r * r) / (2.0 * big * small));
        r * r * (a - 0.5 * det::sin(2.0 * a)) + small * small * (c - 0.5 * det::sin(2.0 * c))
    };
    let spot = |r: f64, turn: f64| {
        let (sin, cos) = det::sin_cos(turn);
        [r * cos, r * sin]
    };
    // half the angle a hole takes from the wall, and a little more: a point just beside it
    let beside = 2.0 * det::asin(0.5 * small / big) + 0.02;
    for (boss, holes, first) in [false, true]
        .into_iter()
        .flat_map(|boss| [1_u32, 2, 4].map(|holes| (boss, holes)))
        .flat_map(|(boss, holes)| [0.3, 0.0].map(|first| (boss, holes, first)))
    {
        let n = f64::from(holes);
        let step = 2.0 * PI / n;
        let (lump, op) = if boss {
            (0.0, crate::BooleanOp::Union)
        } else {
            (-1.0, crate::BooleanOp::Subtract)
        };
        let plate = if boss {
            make_box([-20.0, -20.0, -5.0], [40.0, 40.0, 5.0]).unwrap()
        } else {
            make_box([-20.0, -20.0, 0.0], [40.0, 40.0, 7.0]).unwrap()
        };
        let round = make_cylinder([0.0, 0.0, lump], big, 7.0 - 2.0 * lump).unwrap();
        let mut part = crate::boolean::boolean(plate, round, op).unwrap().unwrap();
        for i in 0..holes {
            let [x, y] = spot(big, first + f64::from(i) * step);
            let hole = make_cylinder([x, y, lump], small, 9.0).unwrap();
            part = crate::boolean::boolean(part, hole, crate::BooleanOp::Subtract)
                .unwrap()
                .unwrap();
        }
        let volume_at = |r: f64| {
            if boss {
                8000.0 + 7.0 * (PI * r * r - n * shared(r))
            } else {
                7.0 * (1600.0 - PI * r * r - n * (PI * small * small - shared(r)))
            }
        };
        let what = format!("boss {boss}, {holes} holes from {first}");
        let start = volume(&part);
        assert!(
            rel(start, volume_at(big)) < 1e-9,
            "{what}: starts at {start}"
        );
        // every face of the wall: a point at each end of each arc
        let o = order(&part);
        let mut wall: Vec<usize> = (0..holes)
            .flat_map(|i| {
                let hole = first + f64::from(i) * step;
                [hole + beside, hole + step - beside]
            })
            .map(|turn| {
                let [x, y] = spot(big, turn);
                through(&part, &o, [x, y, 3.5])
            })
            .collect();
        wall.sort_unstable();
        wall.dedup();
        let split = usize::from(first > 0.0);
        assert_eq!(
            wall.len(),
            holes as usize + split,
            "{what}: the wall's faces"
        );
        for d in [0.5, 1.76, 2.5, 5.0, -0.5, -1.76, -2.5, 1.75, -1.75] {
            let what = format!("{what}, moved {d}");
            let b = part.copy().unwrap();
            let o = order(&b);
            let moved = offset_faces(&b, &o, &wall, d);
            let r = if boss { big + d } else { big - d };
            let touching = (d.abs() - small).abs() < 1e-12;
            assert!(moved.is_ok() || touching, "{what}: {moved:?}");
            let want = volume_at(if moved.is_ok() { r } else { big });
            let got = volume(&b);
            assert!(rel(got, want) < 1e-9, "{what}: V {got} vs {want}");
            assert_eq!(b.solid_count().unwrap(), 1, "{what}");
            let report = b.check(crate::CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{what}: {}", report.text);
        }
    }
}

/// A plate of 40 x 40 x 7 with a bore of radius 8 and four holes of radius 1.75 on its rim, at 45
/// degrees and every 90 from there: the wall's seam stands at 0 degrees, in the middle of an arc,
/// so the wall is five faces.
fn plate_with_four_holes_on_its_bore() -> Body {
    let mut b = make_box([-20.0, -20.0, 0.0], [40.0, 40.0, 7.0]).unwrap();
    let at = 8.0 * core::f64::consts::FRAC_1_SQRT_2;
    let holes = [[at, at], [-at, at], [-at, -at], [at, -at]].map(|[x, y]| (x, y, 1.75));
    for (x, y, r) in [(0.0, 0.0, 8.0)].into_iter().chain(holes) {
        let hole = make_cylinder([x, y, -1.0], r, 9.0).unwrap();
        b = crate::boolean::boolean(b, hole, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
    }
    b
}

/// The five faces of the bore's wall in [`plate_with_four_holes_on_its_bore`]: the two halves of
/// the arc the seam splits, then the other three arcs.
fn wall_of_five_faces(b: &Body, o: &Order) -> [usize; 5] {
    let (x, y) = (8.0 * 0.96, 8.0 * 0.28); // 0.96^2 + 0.28^2 = 1, 16.3 degrees
    [[x, y], [x, -y], [0.0, 8.0], [-8.0, 0.0], [0.0, -8.0]].map(|[x, y]| through(b, o, [x, y, 3.5]))
}

/// The wall of [`plate_with_four_holes_on_its_bore`], all five faces picked, moved past the holes.
/// Moved in, the bore's radius falls to 6.24 or 5.5, under the 6.25 the holes reach in to: the
/// plate less the smaller bore and four whole holes, `7 (1600 - pi (r^2 + 12.25))`. Moved out, it
/// grows to 9.76 or 10.5, over the 9.75 they reach out to, and swallows them:
/// `7 (1600 - pi r^2)`.
#[test]
fn a_wall_cut_by_holes_and_split_by_its_seam_moves_past_the_holes() {
    all_fixes();
    let part = plate_with_four_holes_on_its_bore();
    let o = order(&part);
    let wall = wall_of_five_faces(&part, &o);
    let mut faces = wall.to_vec();
    faces.sort_unstable();
    faces.dedup();
    assert_eq!(faces.len(), 5, "the wall's faces: {wall:?}");
    for (d, r, holes) in [
        (1.76, 6.24_f64, 12.25),
        (2.5, 5.5, 12.25),
        (-1.76, 9.76, 0.0),
        (-2.5, 10.5, 0.0),
    ] {
        let b = part.copy().unwrap();
        offset_faces(&b, &order(&b), &faces, d).unwrap_or_else(|e| panic!("moved {d}: {e:?}"));
        let want = 7.0 * (1600.0 - PI * (r * r + holes));
        let got = volume(&b);
        assert!(rel(got, want) < 1e-9, "moved {d}: V {got} vs {want}");
        assert_eq!(b.solid_count().unwrap(), 1, "moved {d}");
        let report = b.check(crate::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "moved {d}: {}", report.text);
    }
}

/// The same wall with one half of the split arc not picked: moved past the holes the rest would
/// leave that half standing, so the move is refused and the body stays as it was.
#[test]
fn a_wall_cut_by_holes_does_not_move_without_half_of_the_arc_its_seam_splits() {
    all_fixes();
    let part = plate_with_four_holes_on_its_bore();
    let before = volume(&part);
    let counts = part.counts().unwrap();
    let wall = wall_of_five_faces(&part, &order(&part));
    for left_out in [0, 1] {
        for d in [2.5, -2.5] {
            let what = format!("half {left_out} not picked, moved {d}");
            let b = part.copy().unwrap();
            let picked: Vec<usize> = (0..wall.len())
                .filter(|&i| i != left_out)
                .map(|i| wall[i])
                .collect();
            let moved = offset_faces(&b, &order(&b), &picked, d);
            assert!(moved.is_err(), "{what}: {moved:?}");
            assert!(rel(volume(&b), before) < 1e-12, "{what}: the body stays");
            assert_eq!(b.counts().unwrap(), counts, "{what}: the body stays");
        }
    }
}

/// A bore of radius 8 cut by a hole of radius `8 sqrt 3` about (8, 0), which takes its
/// wall from -120 to 120 degrees, and by a hole of radius 1.75 on its rim at 160
/// degrees: two arcs of the wall are left. One arc picked alone and moved 2.5 in, past the small
/// hole, is refused and the body stays as it was: the middle of the way round from its one end to
/// its other lies in the large hole, though the second arc stands on it. With both picked the
/// move builds: the moved wall lies wholly in the large hole, so what is left is the plate less
/// the two holes, whose axes stand 15.76 apart, more than their radii together (15.61).
#[test]
#[allow(clippy::disallowed_methods)] // the closed form's angles, not ops geometry
fn one_of_two_arcs_beside_a_wide_hole_does_not_move_the_other() {
    all_fixes();
    let (wide, small) = (8.0 * 3.0_f64.sqrt(), 1.75_f64);
    let turn = |deg: f64, r: f64| {
        let (sin, cos) = det::sin_cos(deg * PI / 180.0);
        [r * cos, r * sin]
    };
    let [sx, sy] = turn(160.0, 8.0);
    let part = || {
        let mut b = make_box([-40.0, -40.0, 0.0], [80.0, 80.0, 7.0]).unwrap();
        for (x, y, r) in [(0.0, 0.0, 8.0), (8.0, 0.0, wide), (sx, sy, small)] {
            let hole = make_cylinder([x, y, -1.0], r, 9.0).unwrap();
            b = crate::boolean::boolean(b, hole, crate::BooleanOp::Subtract)
                .unwrap()
                .unwrap();
        }
        b
    };
    let arc = |b: &Body, o: &Order, deg: f64| {
        let [x, y] = turn(deg, 8.0);
        through(b, o, [x, y, 3.5])
    };
    let b = part();
    let o = order(&b);
    let before = volume(&b);
    let alone = offset_faces(&b, &o, &[arc(&b, &o, 134.0)], 2.5);
    assert!(alone.is_err(), "one arc alone: {alone:?}");
    assert!(rel(volume(&b), before) < 1e-12, "the body stays");

    let b = part();
    let o = order(&b);
    let both = [arc(&b, &o, 134.0), arc(&b, &o, 206.0)];
    offset_faces(&b, &o, &both, 2.5).unwrap_or_else(|e| panic!("both arcs: {e:?}"));
    let want = 7.0 * (6400.0 - PI * (wide * wide + small * small));
    let got = volume(&b);
    assert!(rel(got, want) < 1e-9, "V {got} vs {want}");
    let report = b.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
}

/// A blind hole, its floor a plane square to its axis: the ring runs from the floor to the top,
/// and the floor shrinks with the wall. A boss, its outward normal away from its axis, turned
/// from a block 20 high (so its top is the block's own plane): moved out it grows by a ring
/// added, moved in it shrinks by a ring cut out. The direction comes from the distance's sign and
/// the side the material is on, so all three meet their radii.
#[test]
fn a_blind_hole_and_a_boss_move_by_their_rings_either_way() {
    all_fixes();
    let hole = make_cylinder([15.0, 10.0, 4.0], 2.5, 7.0).unwrap();
    let blind = crate::boolean::boolean(block(), hole, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let r = 2.3_f64;
    let rings = wall_moved(
        &blind,
        [12.5, 10.0, 7.0],
        0.2,
        ABC - PI * r * r * 6.0,
        2.0 * PI * 2.5 * 6.0,
    );
    assert_eq!(rings, 1, "the blind hole's ring");
    for (d, r) in [(0.5, 3.5_f64), (-0.5, 2.5_f64)] {
        let b = turned_boss();
        let rings = wall_moved(
            &b,
            [18.0, 10.0, 15.0],
            d,
            ABC + PI * r * r * 10.0,
            2.0 * PI * 3.5 * 10.0,
        );
        assert_eq!(rings, 1, "the boss's ring, moved {d}");
    }
}

/// The block 40 x 40 x 20 with a closed cavity 30 x 30 x 10 from z = 5 (23000 of material), with
/// `tool` joined into the cavity.
fn in_a_cavity(tool: Body) -> Body {
    let hollow = crate::boolean::boolean(
        make_box([-20.0, -20.0, 0.0], [40.0, 40.0, 20.0]).unwrap(),
        make_box([-15.0, -15.0, 5.0], [30.0, 30.0, 10.0]).unwrap(),
        crate::BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    crate::boolean::boolean(hollow, tool, crate::BooleanOp::Union)
        .unwrap()
        .unwrap()
}

/// [`in_a_cavity`] with a pin of radius 4, 5 high, on the cavity's floor.
fn pin_in_a_cavity() -> Body {
    in_a_cavity(make_cylinder([0.0, 0.0, 4.0], 4.0, 6.0).unwrap())
}

/// The record index of the face of `b` whose tight box has the corners `lo` and `hi`.
fn face_in_box(b: &Body, order: &Order, lo: [f64; 3], hi: [f64; 3]) -> usize {
    face(b, order, |bx| {
        let (a, z) = (bx.min(), bx.max());
        [a.x - lo[0], a.y - lo[1], a.z - lo[2]]
            .into_iter()
            .chain([z.x - hi[0], z.y - hi[1], z.z - hi[2]])
            .all(|gap| gap.abs() < 1e-6)
    })
}

/// A pin, a block, a ball or a column standing in a closed cavity moves the way its distance
/// says (#32517): the block 40 x 40 x 20 with a closed cavity 30 x 30 x 10 (23000 of material),
/// and on the cavity's floor (z = 5) what stands there. Neither side of such a face is the
/// outside of the body, and the offset took the material's: +0.5 made the pin's radius 3.5.
/// The cavity's own floor and wall, with the pin beside them, move as they did.
#[test]
fn what_stands_in_a_closed_cavity_moves_its_own_way() {
    // what moves, the body, the moved face's box (its corners), the distance, the volume after
    type Row = (&'static str, fn() -> Body, [[f64; 3]; 2], f64, f64);
    all_fixes();
    let pin = pin_in_a_cavity;
    let block = || in_a_cavity(make_box([-4.0, -4.0, 4.0], [8.0, 8.0, 6.0]).unwrap());
    let ball = || in_a_cavity(make_sphere([0.0, 0.0, 5.0], 4.0).unwrap());
    let column = || in_a_cavity(make_cylinder([0.0, 0.0, 4.0], 4.0, 12.0).unwrap());
    let disk = |r: f64| PI * r * r;
    let half_ball = |r: f64| 2.0 / 3.0 * PI * r * r * r;
    let rows: [Row; 9] = [
        (
            "the pin's side out",
            pin,
            [[-4.0, -4.0, 5.0], [4.0, 4.0, 10.0]],
            0.5,
            23000.0 + disk(4.5) * 5.0,
        ),
        (
            "the pin's side in",
            pin,
            [[-4.0, -4.0, 5.0], [4.0, 4.0, 10.0]],
            -0.5,
            23000.0 + disk(3.5) * 5.0,
        ),
        (
            "the pin's top",
            pin,
            [[-4.0, -4.0, 10.0], [4.0, 4.0, 10.0]],
            0.5,
            23000.0 + disk(4.0) * 5.5,
        ),
        (
            "the block's side",
            block,
            [[4.0, -4.0, 5.0], [4.0, 4.0, 10.0]],
            0.5,
            23000.0 + 8.5 * 8.0 * 5.0,
        ),
        (
            "the block's top",
            block,
            [[-4.0, -4.0, 10.0], [4.0, 4.0, 10.0]],
            0.5,
            23000.0 + 8.0 * 8.0 * 5.5,
        ),
        (
            "the ball",
            ball,
            [[-4.0, -4.0, 5.0], [4.0, 4.0, 9.0]],
            0.5,
            23000.0 + half_ball(4.5),
        ),
        (
            "the column's side",
            column,
            [[-4.0, -4.0, 5.0], [4.0, 4.0, 15.0]],
            0.5,
            23000.0 + disk(4.5) * 10.0,
        ),
        (
            "the cavity's floor",
            pin,
            [[-15.0, -15.0, 5.0], [15.0, 15.0, 5.0]],
            0.5,
            23000.0 + 900.0 * 0.5 + disk(4.0) * 4.5,
        ),
        (
            "the cavity's wall",
            pin,
            [[15.0, -15.0, 5.0], [15.0, 15.0, 15.0]],
            0.5,
            23000.0 + 300.0 * 0.5 + disk(4.0) * 5.0,
        ),
    ];
    let mut wrong = Vec::new();
    for (what, body, [lo, hi], d, want) in rows {
        let b = body();
        let o = order(&b);
        let moved = face_in_box(&b, &o, lo, hi);
        offset_faces(&b, &o, &[moved], d).unwrap();
        assert!(
            b.check(crate::CheckLevel::All).unwrap().is_valid(),
            "{what}"
        );
        let got = volume(&b);
        // a volume that is not a number is wrong too
        let right = rel(got, want) <= 1e-9;
        if !right {
            wrong.push(format!("{what}: {got}, not {want}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Draft and the side a chamfer's first size goes on read the same outward side (#32517): in the
/// closed cavity the draft leaned out instead of in, and the pin's top counted as facing down.
#[test]
fn a_draft_and_a_chamfers_first_side_face_out_in_a_closed_cavity() {
    const Z: [f64; 3] = [0.0, 0.0, 1.0];
    all_fixes();
    // one side of the 8 x 8 x 5 block leaned in by a fifth about its foot loses 8 (5 * 1) / 2
    let b = in_a_cavity(make_box([-4.0, -4.0, 4.0], [8.0, 8.0, 6.0]).unwrap());
    let o = order(&b);
    let side = face_in_box(&b, &o, [4.0, -4.0, 5.0], [4.0, 4.0, 10.0]);
    let atan_fifth = 0.197_395_559_849_880_78;
    super::draft(&b, &o, &[side], [0.0, 0.0, 5.0], Z, Z, atan_fifth).unwrap();
    assert!(rel(volume(&b), 23300.0) < 1e-9, "{}", volume(&b));

    let b = pin_in_a_cavity();
    // off the side's seam, which ends on the rim at (4, 0)
    let rim = edge_at(&b, [0.0, 4.0, 10.0]);
    let mut up = crate::blend::edge_faces_along(&b, rim, Z)
        .unwrap()
        .map(|(_, up)| up);
    up.sort_by(f64::total_cmp);
    // the pin's side, level, and its top
    assert!(up[0].abs() < 1e-12 && (up[1] - 1.0).abs() < 1e-12, "{up:?}");
}

/// The 30 x 20 x 10 block with a boss of radius 3 and height 10 at (15, 10) on its top, turned
/// from a block 20 high: everything above z = 10 but the boss taken away, so the boss's top is
/// the high block's plane.
fn turned_boss() -> Body {
    let high = make_box([0.0; 3], [30.0, 20.0, 20.0]).unwrap();
    let above = make_box([-1.0, -1.0, 10.0], [32.0, 22.0, 11.0]).unwrap();
    let boss = make_cylinder([15.0, 10.0, 9.0], 3.0, 13.0).unwrap();
    let around = crate::boolean::boolean(above, boss, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    crate::boolean::boolean(high, around, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// Walls the ring is not proved for move the general way, with no ring, and come out as before:
/// a hole cut through the block's side (its wall half a turn), and a boss whose top is a
/// primitive cylinder's own cap (that cap's plane is stored rounded, z = 19.999999999999996 and
/// tilted by 1e-15, so it is not proved square to the axis through the rim).
#[test]
fn walls_the_ring_is_not_proved_for_move_the_general_way() {
    all_fixes();
    let hole = make_cylinder([30.0, 10.0, -1.0], 2.5, 12.0).unwrap();
    let b = crate::boolean::boolean(block(), hole, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let rings = wall_moved(
        &b,
        [27.5, 10.0, 5.0],
        -0.5,
        ABC - 0.5 * PI * 9.0 * 10.0,
        PI * 3.0 * 10.0,
    );
    assert_eq!(rings, 0, "no ring for the half hole");
    let boss = make_cylinder([15.0, 10.0, 10.0], 3.0, 10.0).unwrap();
    let b = crate::boolean::boolean(block(), boss, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    let rings = wall_moved(
        &b,
        [18.0, 10.0, 15.0],
        0.5,
        ABC + PI * 3.5 * 3.5 * 10.0,
        2.0 * PI * 3.5 * 10.0,
    );
    assert_eq!(rings, 0, "no ring for the boss under a rounded cap");
}

/// The intersections an offset works out ahead are those of the mates it makes (#27064): moving
/// the half hole's wall of [`walls_the_ring_is_not_proved_for_move_the_general_way`] (the
/// general way, which works mates out ahead) works out as many mates with three more holes
/// drilled far from it as without them. Their rims keep their geometry, so their mates intersect
/// nothing. Before, every mated pair of the body was worked out, so each hole added its rims'
/// mates (as each earlier thread of deveshrai's five M2 threads added about 38), all for nothing.
/// On one core nothing is worked out beside the offset, and both counts are 0.
#[test]
fn a_moved_wall_works_out_ahead_only_the_mates_it_makes() {
    use solidcore::kernel::WorkCounters;
    all_fixes();
    let half_hole = |b: Body| {
        let hole = make_cylinder([30.0, 10.0, -1.0], 2.5, 12.0).unwrap();
        crate::boolean::boolean(b, hole, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap()
    };
    let ahead = |b: &Body| {
        let o = order(b);
        let wall = through(b, &o, [27.5, 10.0, 5.0]);
        let (moved, n) = session::counted(WorkCounters::mates_worked_ahead, || {
            offset_faces(b, &o, &[wall], -0.5)
        });
        moved.unwrap_or_else(|e| panic!("half hole's wall moved: {e:?}"));
        n
    };
    let alone = half_hole(block());
    let mut drilled = block();
    for x in [4.0, 10.0, 16.0] {
        let hole = make_cylinder([x, 6.0, -1.0], 1.5, 12.0).unwrap();
        drilled = crate::boolean::boolean(drilled, hole, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
    }
    let drilled = half_hole(drilled);
    let (few, many) = (ahead(&alone), ahead(&drilled));
    // the same wall's move, the same volume either way
    let wall = 0.5 * PI * 9.0 * 10.0;
    assert!(rel(volume(&alone), ABC - wall) < 1e-6, "{}", volume(&alone));
    let holes = 3.0 * PI * 1.5 * 1.5 * 10.0;
    assert!(
        rel(volume(&drilled), ABC - wall - holes) < 1e-6,
        "{}",
        volume(&drilled)
    );
    assert_eq!(
        few, many,
        "mates worked out ahead without and with the far holes"
    );
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    assert!(
        cores < 2 || few >= 2,
        "the general move works its mates out ahead: {few}"
    );
}

/// The hole of the ring tests, M6's radius 2.5 through [`block`].
fn drilled_block() -> Body {
    let hole = make_cylinder([15.0, 10.0, -1.0], 2.5, 12.0).unwrap();
    crate::boolean::boolean(block(), hole, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// A hole moved by less than its body's tolerance (#27064, from the review of #28584): there is no
/// ring between two radii that close, so the wall moves the general way, and the move still
/// succeeds. The new support's side is chosen from the move, not by matching each side within
/// the tolerance: with a quarter of the tolerance both sides match, and the opposite side's
/// ring, once built, failed as `RadialRimsNotAnnulus`, which now ends the call.
#[test]
fn a_hole_moved_by_less_than_its_tolerance_moves_the_general_way() {
    all_fixes();
    let b = drilled_block();
    let d = b.tolerance().unwrap() / 4.0;
    let r = 2.5 - d;
    let rings = wall_moved(
        &b,
        [12.5, 10.0, 5.0],
        d,
        ABC - PI * r * r * 10.0,
        2.0 * PI * 2.5 * 10.0,
    );
    assert_eq!(rings, 0, "no ring within the tolerance");
}

/// A hole whose top rim is split into two arcs (from the review of #28584): a box resting on the
/// block from x = 15, the hole's axis, imprints the line x = 15 on the top face, which cuts it
/// in two and the hole's top rim with it, leaving the wall whole. Each arc may carry its own
/// marks, and the ring maps one old rim onto one new rim, so such a wall moves the general way,
/// which keeps each arc's marks on its own arc; the volume is the smaller hole's.
#[test]
fn a_hole_whose_rim_is_split_into_arcs_moves_the_general_way() {
    all_fixes();
    let lid = make_box([15.0, -5.0, 10.0], [30.0, 30.0, 5.0]).unwrap();
    let (b, cut) = crate::boolean::imprint_with(drilled_block(), lid, Contract::Proved).unwrap();
    assert!(cut, "the lid's edge splits the top face");
    let r = 2.458734_f64;
    let rings = wall_moved(
        &b,
        [12.5, 10.0, 5.0],
        2.5 - r,
        ABC - PI * r * r * 10.0,
        2.0 * PI * 2.5 * 10.0,
    );
    assert_eq!(rings, 0, "a rim in two arcs");
}

/// #27064's plate, 60 x 40 x 5, with its four holes of diameter 5, on one kernel: each hole cut
/// and then its wall moved 0.0175 into the material, as a modelled thread sizes its hole before
/// it cuts the groove. A face move copies every face of the body back from its working copy
/// (`move_faces` of the local operation), and the merge proves each trim it carries onto a copied
/// edge at equal parameters (`copy_uv_trim_curves_of_other_face`). The kernel keeps those bounds
/// by the pair's exact data, so a move bisects only the trims it meets for the first time: the
/// walls and rims of its own hole, and none of the holes before it, whose trims come back bit for
/// bit as the move before carried them. Each bound adds the residual of the trim's surface net
/// against its surface, and for a hole's cylinder that residual is a sweep of its own
/// (`cone_net_residual_within`) that ran for every trim the move carried, kept or not (#21609).
/// So the last hole's move encloses no more cylinder nets than the first's. No move bisects a
/// trim at equal parameters: each carried trim's composed bound settles it (#24801). The bounds kept change no result: with the kernel's memos
/// off, the plate's record is the same.
#[test]
fn hole_walls_moved_one_after_another_take_as_few_bounds_for_each_later_hole() {
    use solidcore::offset::offset_faces::OffsetFacesExecutive;
    let centres = [[15.0, 10.0], [45.0, 10.0], [15.0, 30.0], [45.0, 30.0]];
    // (the plate's record after every hole is cut and moved, and the bisections at equal
    // parameters and cylinder nets enclosed of each hole's move)
    let holes = |memoize: bool| {
        let mut k = Kernel {
            fixes: solidcore::kernel::UpstreamFixes::all(),
            memoize_curve_caches: memoize,
            ..Kernel::default()
        };
        let mut held = |b: Body| {
            let record = b.to_record().unwrap().0;
            solidcore_convert::brep::to_kernel(&mut k, &record, true)
                .unwrap()
                .0
        };
        let tools: Vec<_> = centres
            .iter()
            .map(|&[x, y]| held(make_cylinder([x, y, -1.0], 2.5, 7.0).unwrap()))
            .collect();
        let mut plate = held(make_box([0.0; 3], [60.0, 40.0, 5.0]).unwrap());
        let mut bisections = Vec::new();
        let mut residuals = Vec::new();
        for (tool, [x, y]) in tools.into_iter().zip(centres) {
            plate = solidcore::boolean::api_brep::boolean_difference(&mut k, plate, tool).unwrap();
            // (the hole's wall: the one face within the hole's square across)
            let walls: Vec<_> = plate
                .face_list()
                .iter()
                .copied()
                .filter(|&f| {
                    let e = face_bounding_box(&k, &plate, f, true).unwrap();
                    (e.min.x - (x - 2.5)).abs() < 1e-6
                        && (e.max.x - (x + 2.5)).abs() < 1e-6
                        && (e.min.y - (y - 2.5)).abs() < 1e-6
                        && (e.max.y - (y + 2.5)).abs() < 1e-6
                })
                .collect();
            assert_eq!(walls.len(), 1, "the wall of the hole at ({x}, {y})");
            k.work_counters.reset();
            let mut exec = OffsetFacesExecutive::new();
            exec.offset_faces(&mut k, &mut plate, &walls, -0.0175)
                .unwrap_or_else(|e| panic!("{e:?}: {}", exec.reason()));
            bisections.push(k.work_counters.same_parameter_bisections());
            residuals.push(k.work_counters.cone_net_residuals());
        }
        let (record, _) = solidcore_convert::brep::to_record(&mut k, &mut plate).unwrap();
        (record, bisections, residuals)
    };
    let (record, bisections, residuals) = holes(true);
    // (#24801: the trims a move carries and their edge curves are Bézier chains on different
    // breakpoints, which the composed bound settles at once, so no move bisects, the first
    // included)
    assert!(
        bisections.iter().all(|&n| n == 0),
        "bisections at equal parameters per move, hole by hole: {bisections:?}"
    );
    assert!(
        residuals.first().is_some_and(|&n| n > 0),
        "the first move encloses the cylinder nets of the trims it carries: {residuals:?}"
    );
    // (the first move encloses only its own hole's nets, as no hole is before it, so no later
    // move encloses more. Not "as many": a kept residual is read by every window with the same
    // sweep range, and a hole's two rims share one only where their rounded ranges are equal
    // bit for bit)
    assert!(
        residuals.iter().all(|&n| n <= residuals[0]),
        "cylinder nets enclosed per move, hole by hole: {residuals:?}"
    );
    let (unkept, _, _) = holes(false);
    assert!(record == unkept, "the plate with and without kept bounds");

    // one solid of the plate's volume less the four holes, each 2.5175 in radius through 5
    let (plate, _) = Body::from_record(&record, false).unwrap();
    let expected = 60.0 * 40.0 * 5.0 - 4.0 * PI * 2.5175 * 2.5175 * 5.0;
    let slack = plate.tolerance().unwrap() * 4.0 * 2.0 * PI * 2.5175 * 5.0;
    let measured = volume(&plate);
    assert!(
        (measured - expected).abs() <= slack + 1e-9 * expected,
        "{measured} vs {expected} within {slack}"
    );
    assert!(plate.is_manifold_solid().unwrap());
    let report = plate.check(crate::CheckLevel::All).unwrap();
    assert_eq!(report.failures, 0, "{}", report.text);
}

#[test]
fn the_top_moves_out() {
    all_fixes();
    let b = block();
    let o = order(&b);
    offset_faces(&b, &o, &[top(&b, &o)], 2.0).unwrap();
    assert!(rel(volume(&b), ABC + 2.0 * 600.0) < 1e-9);
}

/// #29698: a drum r 20 from z = 0 to 60 with a 4.8 mm cube on its top, turned 45 degrees
/// about z so one corner points out along x, that corner 1e-5 past the rim, on it or 1e-5
/// inside it (the boolean makes the corner and the rim one vertex). The top moves by each
/// of the issue's moves, 2.4, 0.1 and -1: the drum to z = 60 + d and the cube's part above
/// it, 4.8 - d high (its sides reach down to the new top when it moves in). The corner's
/// part outside the rim is a sliver of at most 2.4 * (1e-5)^2 mm^3, under the bound.
#[test]
#[allow(clippy::disallowed_methods)] // the turn places the test body, not ops geometry
fn the_top_moves_out_beside_a_square_pads_corner_at_the_rim() {
    all_fixes();
    let (s, c) = det::sin_cos(PI / 4.0);
    for (past, d) in [1e-5, 0.0, -1e-5]
        .into_iter()
        .flat_map(|past| [2.4, 0.1, -1.0].map(|d| (past, d)))
    {
        // the cube's centre, 2.4 * sqrt(2) inside its corner
        let x = 20.0 + past - 2.4 * 2.0_f64.sqrt();
        let b = turned_cylinder([0.0; 3], 20.0, 60.0);
        let pad = make_box([x - 2.4, -2.4, 60.0], [4.8, 4.8, 4.8]).unwrap();
        pad.transform(&[
            [c, s, 0.0, 0.0],
            [-s, c, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [x - c * x, -s * x, 0.0, 1.0],
        ])
        .unwrap();
        let b = crate::boolean::boolean(b, pad, crate::BooleanOp::Union)
            .unwrap()
            .unwrap();
        let o = order(&b);
        let top = face(&b, &o, |bx| {
            (bx.min().z - 60.0).abs() < 1e-9 && (bx.max().z - 60.0).abs() < 1e-9 && bx.min().x < 0.0
        });
        offset_faces(&b, &o, &[top], d).unwrap_or_else(|e| panic!("{past}, {d}: {e}"));
        assert!(b.is_manifold_solid().unwrap(), "{past}, {d}");
        let want = PI * 400.0 * (60.0 + d) + 4.8 * 4.8 * (4.8 - d);
        assert!(
            rel(volume(&b), want) < 1e-9,
            "{past}, {d}: {} vs {want}",
            volume(&b)
        );
    }
}

/// A 60 x 20 plate 5 thick (x from -30 to 30, y from -20 to 0) with a bump on its side
/// y = 0: the cubic Bezier arc on (-10, 0), (-a, 20), (a, 20), (10, 0), which leaves the
/// side square to it at both ends for `a` = 10 and leaning out over it for `a` = 20. The
/// bump's wall is one face, an extrusion of the arc.
fn plate_with_a_bezier_bump(a: f64) -> Body {
    let line = |a: [f64; 2], b: [f64; 2]| crate::sweep::Curve::Line {
        start: [a[0], a[1], 0.0],
        end: [b[0], b[1], 0.0],
    };
    let profile = [
        line([10.0, 0.0], [30.0, 0.0]),
        line([30.0, 0.0], [30.0, -20.0]),
        line([30.0, -20.0], [-30.0, -20.0]),
        line([-30.0, -20.0], [-30.0, 0.0]),
        line([-30.0, 0.0], [-10.0, 0.0]),
        crate::sweep::Curve::Nurbs {
            degree: 3,
            points: vec![
                [-10.0, 0.0, 0.0, 1.0],
                [-a, 20.0, 0.0, 1.0],
                [a, 20.0, 0.0, 1.0],
                [10.0, 0.0, 0.0, 1.0],
            ],
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        },
    ];
    crate::sweep::extrude(
        &profile,
        [0.0, 0.0, 1.0],
        5.0,
        0.0,
        crate::sweep::DraftCorner::default(),
        true,
    )
    .unwrap()
}

/// The bump's wall of `b` ([`plate_with_a_bezier_bump`]) moved `d`: a sound solid of volume
/// `expected` to within the body's tolerance over the moved wall's `area`, with the plate's
/// 8 faces, 18 edges and 12 vertices, a face of it through `on`.
fn bump_moved(b: &Body, d: f64, expected: f64, area: f64, on: [f64; 3]) {
    let o = order(b);
    let wall = through(b, &o, [0.0, 15.0, 2.5]);
    offset_faces(b, &o, &[wall], d).unwrap_or_else(|e| panic!("moved {d}: {e:?}"));
    let slack = b.tolerance().unwrap() * area;
    let measured = volume(b);
    assert!(
        (measured - expected).abs() <= slack + 1e-9 * expected,
        "moved {d}: {measured} vs {expected} within {slack}"
    );
    assert_eq!(b.counts().unwrap(), [8, 18, 12], "moved {d}");
    assert!(b.is_manifold_solid().unwrap());
    b.check_solid().unwrap();
    let report = b.check(crate::CheckLevel::All).unwrap();
    assert_eq!(report.failures, 0, "moved {d}: {}", report.text);
    let o = order(b);
    let nearest = (0..o.faces.len())
        .filter_map(|i| b.face_distances(&o, i, &[on]).unwrap()[0])
        .fold(f64::INFINITY, f64::min);
    assert!(nearest <= b.tolerance().unwrap(), "moved {d}: {nearest}");
}

/// #9347: the bump's wall of [`plate_with_a_bezier_bump`] moved out 0.5, out 3 and in 2. Its
/// offset has no closed form (the parallel of a Bezier arc), so the moved face stands on the
/// certified net of that offset, and the result is proved a solid like any other (it was
/// refused: the volume's sign has no proof on a face left on the implicit offset surface).
///
/// The section is the plate, 1200, and the area under the arc, the integral of y x' with
/// y = 60 t (1 - t) and x' = 120 t (1 - t): 7200 / 30 = 240. The arc turns by pi (from +y to
/// -y) and is square to the side y = 0 at both ends, so its parallel at d ends on that side
/// too, and the strip between them has the area L d + pi d^2 / 2 (d < 0: taken away), L the
/// arc's length: B' = (120 t (1 - t), 60 (1 - 2 t)) and (1 - 2 t)^2 + 4 t^2 (1 - t)^2 =
/// (1 - 2 t + 2 t^2)^2, so |B'| = 60 (1 - 2 t + 2 t^2) and L = 60 (1 - 1 + 2 / 3) = 40. Moving
/// in, 2 stays below the arc's least radius of curvature, 7.5 at its middle (|B'| = 30,
/// |B''| = 120 across it). The net lies within the body's tolerance of the parallel, over a
/// wall of area (L + pi |d|) 5 at most. The wall keeps its neighbours: 8 faces, 18 edges, 12
/// vertices. Its middle moves from (0, 15) to (0, 15 + d).
#[test]
fn a_spline_wall_between_planes_moves_onto_its_parallel() {
    all_fixes();
    let (h, length) = (5.0, 40.0);
    for d in [0.5, 3.0, -2.0] {
        let b = plate_with_a_bezier_bump(10.0);
        assert!(rel(volume(&b), 1440.0 * h) < 1e-9, "{}", volume(&b));
        let expected = h * (1440.0 + length * d + 0.5 * PI * d * d);
        let area = (length + PI * d.abs()) * h;
        bump_moved(&b, d, expected, area, [0.0, 15.0 + d, 2.5]);
    }
}

/// #9347: the same with the arc on (-10, 0), (-20, 20), (20, 20), (10, 0), which leans out
/// over the side y = 0 at both ends (its end tangents (-+1, 2) / sqrt 5), as the reported
/// wall does: moved out 1 its parallel runs into the side before its end and is cut there;
/// moved in 1 it ends 1 / sqrt 5 above the side and the wall is continued along its end
/// tangent down to it (the kernel's extension of a surface is ruled). The moved face then
/// reaches past the surface it was moved onto, and was taken for a face that had not moved.
///
/// The section is the plate, 1200, and the area under the bump's boundary, the integral of
/// y dx along it (Green's theorem, the boundary run from left to right over the bump). On
/// the parallel O = B + d N, with B' = (-30 (1 - t)^2 + 240 t (1 - t) - 30 t^2,
/// 60 (1 - 2 t)), B'' = (300 (1 - 2 t), -120), N the unit normal B' turned a quarter turn
/// counter-clockwise, and O' = B' (1 - d k), k = (B' x B'') / |B'|^3 (negative: the arc
/// turns clockwise). Moved out, the parallel is cut at the two parameters where its height
/// is 0, found by bisection (the height is negative at the ends, where N points down, and
/// positive at t = 0.1 and 0.9). Moved in, each straight
/// continuation runs from height y = |d| / sqrt 5 to the side with slope 2, half as far
/// along x as it falls, back under the arc: -y^2 / 4 each. At d = 0 the integral is
/// 60 (-30 / 20 + 240 / 30 - 30 / 20) = 300. The arc's least radius of curvature is about
/// 7.5 (near t = 0.2 and 0.8), far above the move. The wall's area is at most its length at
/// d = 0 (below the control polygon's 22.4 + 40 + 22.4) plus pi |d| per unit turned, times 5.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_spline_wall_leaning_over_its_neighbours_moves_onto_its_parallel() {
    all_fixes();
    let h = 5.0;
    let d1 = |t: f64| {
        let s = 1.0 - t;
        (
            -30.0 * s * s + 240.0 * t * s - 30.0 * t * t,
            60.0 * (1.0 - 2.0 * t),
        )
    };
    let arc_y = |t: f64| 60.0 * t * (1.0 - t);
    let parallel = |d: f64| {
        move |t: f64| {
            let (x1, y1) = d1(t);
            let (x2, y2) = (300.0 * (1.0 - 2.0 * t), -120.0);
            let speed = x1.hypot(y1);
            let k = (x1 * y2 - y1 * x2) / (speed * speed * speed);
            // (O_y, O_x')
            (arc_y(t) + d * x1 / speed, x1 * (1.0 - d * k))
        }
    };
    let under = |d: f64, from: f64, to: f64| {
        let o = parallel(d);
        integral(from, to, |t| {
            let (y, dx) = o(t);
            y * dx
        })
    };
    assert!(rel(under(0.0, 0.0, 1.0), 300.0) < 1e-12);
    for d in [1.0, -1.0] {
        let bump = if d > 0.0 {
            let o = parallel(d);
            let (mut below, mut above) = (0.0, 0.1);
            for _ in 0..60 {
                let mid = 0.5 * (below + above);
                if o(mid).0 < 0.0 {
                    below = mid;
                } else {
                    above = mid;
                }
            }
            // the arc is its own mirror image in x = 0: the other cut is at 1 - t
            under(d, above, 1.0 - above)
        } else {
            under(d, 0.0, 1.0) - 2.0 * (d * d / 5.0) / 4.0
        };
        let b = plate_with_a_bezier_bump(20.0);
        assert!(rel(volume(&b), 1500.0 * h) < 1e-9, "{}", volume(&b));
        let area = (85.0 + 2.0 * PI * d.abs()) * h;
        bump_moved(&b, d, h * (1200.0 + bump), area, [0.0, 15.0 + d, 2.5]);
    }
}

/// #18301 (stress corpus S0561): a frustum r 25 at z = 0 to r 10 at z = 50 (its side falls
/// 0.3 per mm), with a blind hole r 1.2 from z = 40 up through the top, its axis 6.5 out on
/// +X (it reaches r 7.7). The top moved up 8 meets the extended side at r 25 - 0.3 * 58 = 7.6,
/// inside the hole's reach: the extended hole wall leaves through the narrowing side from
/// z0 = (25 - 7.7) / 0.3 = 57.67 up, and the hole opens into the side there. The body is the
/// frustum r 25 to 7.6 over z 0 to 58 less the hole: the r 1.2 disc from z = 40 to z0, and above
/// z0 the part of it inside the side's circle (`discs_overlap`).
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle and face picks, not ops geometry
fn a_cones_top_moved_up_past_a_holes_reach_opens_the_hole_through_the_side() {
    all_fixes();
    let cone = crate::make_cone([0.0; 3], 25.0, 10.0, 50.0).unwrap();
    let hole = make_cylinder([6.5, 0.0, 40.0], 1.2, 10.0).unwrap();
    let b = crate::boolean::boolean(cone, hole, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let o = order(&b);
    let top = face(&b, &o, |bx| {
        (bx.min().z - 50.0).abs() < 1e-9 && (bx.max().z - 50.0).abs() < 1e-9
    });
    offset_faces(&b, &o, &[top], 8.0).unwrap();
    let side = |z: f64| 25.0 - 0.3 * z;
    let z0 = (25.0 - 7.7) / 0.3;
    let frustum = PI * 58.0 / 3.0 * (25.0 * 25.0 + 25.0 * 7.6 + 7.6 * 7.6);
    let hole =
        PI * 1.2 * 1.2 * (z0 - 40.0) + integral(z0, 58.0, |z| discs_overlap(side(z), 1.2, 6.5));
    let got = volume(&b);
    assert!(
        rel(got, frustum - hole) < 1e-9,
        "{got} vs {}",
        frustum - hole
    );
    // the hole's outermost line near the top is open to the outside; its axis is void, the
    // material beside it solid
    for (point, wanted) in [
        ([7.65, 0.0, 57.9], crate::PointClass::Outside),
        ([6.5, 0.0, 55.0], crate::PointClass::Outside),
        ([6.5, 0.0, 39.0], crate::PointClass::Inside),
        ([4.0, 0.0, 57.9], crate::PointClass::Inside),
    ] {
        assert_eq!(b.classify_point(point).unwrap(), wanted, "{point:?}");
    }
    assert!(b.is_manifold_solid().unwrap());
    b.check_solid().unwrap();
    let report = b.check(crate::CheckLevel::All).unwrap();
    assert_eq!(report.failures, 0, "{}", report.text);
    // the body records whole: no face, edge or vertex of it names one the cut deleted
    b.to_record().unwrap();
}

/// #18301 (stress corpus S0561): the same frustum with the hole's axis at x = 8.79999, so it
/// reaches r 9.99999 and its wall at the rim is 1e-5 thin, the body's tolerance. The boolean
/// joins the hole's rim to the outer rim at one vertex, (10, 0, 50), where the side and the
/// hole's wall meet along a curve tangent to the top. The local operation splits that vertex
/// into one per loop (`split_moved_face_pinches`), so the top's two loops, moved, cross where
/// the moved plane cuts the walls' meeting, and the hole opens through the side as above
/// (`cut_passing_walls`). Its rim crosses the outer rim at y = +-h, h = 4.5527e-3, at 0.25
/// degrees, below the angle tolerance, and the lens between the two rims there is 1e-5 wide
/// (7.6 against 7.59999), within the face's tolerance: each rim's stretch there is placed by
/// the side it leaves the crossing to.
///
/// The body is the frustum to 7.6 at z = 58 less the hole: the full disc from z = 40 to
/// z0 = (25 - 9.99999) / 0.3 = 50.0000333, then its overlap with the side's circle up to 58,
/// 52946.19784613412 (the issue's analytic value, which this quadrature reproduces). The
/// bound: the volume integration's 1e-9 relative, as above, plus the 1e-5 notch at the new
/// top, the most the result's tolerance can take or leave there: its area is at most the
/// chord 2h times the depth 1e-5, and a patch of area a at
/// most 58.5 from the origin (the body's farthest point) moves the divergence-theorem volume
/// by at most 58.5 a: 58.5 * 9.11e-3 * 1e-5 = 5.33e-6.
///
/// Moved down 8 instead, the top misses the walls' meeting: the two loops come apart, each
/// on its own vertex, and the hole is a blind hole 2 deep in the frustum to z = 42.
///
/// The same with the hole turned 30 degrees about the axis, so that neither wall's seam runs
/// through the touch: each crosses the walls' meeting inside the other wall.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle and face picks, not ops geometry
fn a_cones_top_moved_past_a_hole_touching_its_rim_splits_their_vertex() {
    all_fixes();
    let x = 8.79999;
    // the hole about the cone's axis by `turn`: at 0 both seams run through the touch, turned
    // they cross the walls' meeting inside the other wall
    let make = |turn: f64| {
        let cone = crate::make_cone([0.0; 3], 25.0, 10.0, 50.0).unwrap();
        let hole =
            make_cylinder([x * det::cos(turn), x * det::sin(turn), 40.0], 1.2, 10.0).unwrap();
        crate::boolean::boolean(cone, hole, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap()
    };
    let turned = |turn: f64, [px, py, pz]: [f64; 3]| {
        let (c, s) = (det::cos(turn), det::sin(turn));
        [c * px - s * py, s * px + c * py, pz]
    };
    let side = |z: f64| 25.0 - 0.3 * z;
    let frustum = |h: f64| PI * h / 3.0 * (25.0 * 25.0 + 25.0 * side(h) + side(h) * side(h));
    let top_of = |b: &Body, o: &Order| {
        face(b, o, |bx| {
            (bx.min().z - 50.0).abs() < 1e-4 && (bx.max().z - 50.0).abs() < 1e-4
        })
    };
    let z0 = (25.0 - (x + 1.2)) / 0.3;
    let hole =
        PI * 1.2 * 1.2 * (z0 - 40.0) + integral(z0, 58.0, |z| discs_overlap(side(z), 1.2, x));
    let want = frustum(58.0) - hole;
    assert!(rel(want, 52946.19784613412) < 1e-12, "{want}");
    // the rims cross at x = (7.6^2 - 1.2^2 + x^2) / 2x, y = +-h, before the turn
    let at = (7.6 * 7.6 - 1.2 * 1.2 + x * x) / (2.0 * x);
    let h = (7.6_f64 * 7.6 - at * at).sqrt();
    let notch = 58.5 * 2.0 * h * 1e-5;

    for turn in [0.0, PI / 6.0] {
        // up 8: the hole opens through the side
        let b = make(turn);
        if turn == 0.0 {
            assert_eq!(b.counts().unwrap(), [5, 6, 3], "the rims share one vertex");
        }
        let o = order(&b);
        offset_faces(&b, &o, &[top_of(&b, &o)], 8.0)
            .unwrap_or_else(|e| panic!("turn {turn}: {e:?}"));
        let got = volume(&b);
        assert!(
            (got - 52946.19784613412).abs() <= 1e-9 * 52946.19784613412 + notch,
            "turn {turn}: {got}"
        );
        if turn == 0.0 {
            // faces: bottom, side, top, hole wall, hole floor; edges: the bottom rim, the
            // side's seam up to z0, the top's rim, the hole's rim on the top between the
            // crossings, the walls' meeting either side of the seams, the hole's seam up to
            // z0, its floor's rim; vertices: the two seams' ends at z = 0 and z = 40, the
            // crossings, and z0 on both seams
            assert_eq!(b.counts().unwrap(), [5, 8, 5]);
        }
        for (point, wanted) in [
            ([7.62, 0.0, 57.9], crate::PointClass::Outside),
            ([x, 0.0, 55.0], crate::PointClass::Outside),
            ([x, 0.0, 39.0], crate::PointClass::Inside),
            ([4.0, 0.0, 57.9], crate::PointClass::Inside),
        ] {
            let point = turned(turn, point);
            assert_eq!(
                b.classify_point(point).unwrap(),
                wanted,
                "turn {turn}: {point:?}"
            );
        }
        assert!(b.is_manifold_solid().unwrap());
        b.check_solid().unwrap();
        let report = b.check(crate::CheckLevel::All).unwrap();
        assert_eq!(report.failures, 0, "turn {turn}: {}", report.text);
        // no edge the size of the tolerance: every two vertices lie farther apart than a
        // hundred times the largest tolerance (the nearest two are the crossings, 2h = 9.1e-3
        // apart), and the crossings are on the moved top's rim, where the walls' meeting ends
        let record = b.to_record().unwrap().0;
        let largest = record
            .vertices
            .iter()
            .map(|v| v.tolerance)
            .fold(0.0, f64::max);
        for (i, v) in record.vertices.iter().enumerate() {
            for w in record.vertices.iter().skip(i + 1) {
                let d = (0..3)
                    .map(|k| (v.point[k] - w.point[k]).powi(2))
                    .sum::<f64>()
                    .sqrt();
                assert!(
                    d > 100.0 * largest,
                    "turn {turn}: {:?} {:?}",
                    v.point,
                    w.point
                );
            }
        }
        // (the top's vertices on the hole's rim: turned, the side's seam meets the top too)
        let crossings: Vec<_> = record
            .vertices
            .iter()
            .map(|v| turned(-turn, v.point))
            .filter(|&[px, py, pz]| pz > 57.9 && ((px - x).hypot(py) - 1.2).abs() < 1e-4)
            .collect();
        assert_eq!(crossings.len(), 2, "turn {turn}");
        for [px, py, pz] in crossings {
            assert!(
                (pz - 58.0).abs() < 1e-9 && (px.hypot(py) - 7.6).abs() < 1e-5,
                "turn {turn}: {px} {py} {pz}"
            );
            // (along rims 0.25 degrees apart a point within 1e-8 of both lies up to 1e-8 /
            // sin of that, 2.3e-6, along them)
            assert!((py.abs() - h).abs() < 1e-5, "turn {turn}: {px} {py} {pz}");
        }

        // down 8: a blind hole 2 deep; faces as above, edges the two rims and seams, the
        // bottom and the floor, vertices one on each of the two rims, the bottom's and the
        // floor's
        let b = make(turn);
        let o = order(&b);
        offset_faces(&b, &o, &[top_of(&b, &o)], -8.0)
            .unwrap_or_else(|e| panic!("turn {turn}: {e:?}"));
        let want = frustum(42.0) - PI * 1.2 * 1.2 * 2.0;
        assert!(rel(volume(&b), want) < 1e-9, "turn {turn}: {}", volume(&b));
        if turn == 0.0 {
            assert_eq!(b.counts().unwrap(), [5, 6, 4]);
        }
        assert!(b.is_manifold_solid().unwrap());
        let report = b.check(crate::CheckLevel::All).unwrap();
        assert_eq!(report.failures, 0, "turn {turn}: {}", report.text);
    }
}

/// solidcraft#29697: a cylinder r 20, 60 tall, hollowed to a closed 2.4 wall, with a hole r 2.4
/// cut 20 deep from its top at x = 17.59999, which leaves 1e-5 of wall, the body's tolerance, so
/// the two rims share a vertex. The part was turned and turned back before the cut, as a
/// shelled part's side is stored in the app: its axis is a rounding off the hole's. The
/// raised top and the two walls share no point, and the top moves.
///
/// The body is the cylinder less the cavity r 17.6 from z = 2.4 to 57.6, less the hole: the
/// part of its disc outside the cavity's circle from z = 40 to 57.6 (`discs_overlap` is the
/// part inside), the whole disc above. The second sizes are a wall of 9e-6, joined at a vertex
/// too, and of 1.2e-5, where the rims stay apart. The same part not hollowed, its
/// hole on -X, was made with two vertices at one point where that corner was not proved ("Face
/// has Coincident Vertices").
#[test]
#[allow(clippy::disallowed_methods)] // closed form and face picks, not ops geometry
fn a_hollow_cylinders_top_moves_beside_a_hole_that_all_but_reaches_its_side() {
    all_fixes();
    let rotation = |angle| crate::affine::rotation([0.0; 3], [1.0, 0.0, 0.0], angle).unwrap();
    let make = |x: f64, hollow: bool| {
        let part = crate::sweep::extrude(
            &[crate::sweep::Curve::Arc {
                center: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                reference: [1.0, 0.0, 0.0],
                radius: 20.0,
                start: 0.6131,
                end: 0.6131 + 2.0 * PI,
            }],
            [0.0, 0.0, 1.0],
            60.0,
            0.0,
            crate::sweep::DraftCorner::default(),
            true,
        )
        .unwrap();
        if hollow {
            let o = order(&part);
            shell(&part, &o, &[], -2.4).unwrap();
        }
        part.transform(&rotation(0.3)).unwrap();
        part.transform(&rotation(-0.3)).unwrap();
        let hole = make_cylinder([x, 0.0, 40.0], 2.4, 20.0).unwrap();
        crate::boolean::boolean(part, hole, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap()
    };
    let volume_of = |x: f64, height: f64, hollow: bool| {
        let solid = PI * (400.0 * height - 2.4 * 2.4 * (height - 40.0));
        if hollow {
            solid - PI * 17.6 * 17.6 * 55.2 + discs_overlap(17.6, 2.4, x.abs()) * 17.6
        } else {
            solid
        }
    };
    // the issue's value, to fifty digits
    assert!(rel(volume_of(17.59999, 76.0, true), 41290.294093630344) < 1e-13);
    for (x, by, hollow) in [
        (17.59999, 16.0, true),
        (17.59999, 1.0, true),
        (17.59999, -1.0, true),
        (17.599991, 16.0, true),
        (17.599988, 16.0, true),
        (17.59999, 16.0, false),
        (-17.59999, 16.0, false),
    ] {
        let row = format!("{x} by {by}, hollow: {hollow}");
        let b = make(x, hollow);
        let o = order(&b);
        let top = face(&b, &o, |bx| bx.min().z > 59.9);
        offset_faces(&b, &o, &[top], by).unwrap_or_else(|e| panic!("{row}: {e}"));
        let (got, want) = (volume(&b), volume_of(x, 60.0 + by, hollow));
        assert!(rel(got, want) < 1e-9, "{row}: {got} vs {want}");
        assert_eq!(b.counts().unwrap()[0], if hollow { 8 } else { 5 }, "{row}");
        b.check_solid().unwrap();
        let report = b.check(crate::CheckLevel::All).unwrap();
        assert_eq!(report.failures, 0, "{row}: {}", report.text);
    }
}

// Definitions and certificates §5: at tens of mm, coordinates within this floor agree.
const PART_SCALE_FLOOR_MM: f64 = 1e-10;

/// The roof is z = 12 + y: a 45-degree turn around the line at y=0, z=10
/// followed by a 2 mm lift. The volume is base area times mean height.
#[test]
fn transform_face_tilt_meets_the_kept_sides() {
    use crate::history::{recorded_if_changed, Change, FaceOrigin, Made};
    all_fixes();
    let b = make_box([0.0; 3], [10.0; 3]).unwrap();
    let mut o = order(&b);
    // A recorder's input order need not match the kernel's output order.
    o.faces.rotate_left(1);
    let roof = top(&b, &o);
    let history = recorded_if_changed(&b, &o, Made::Local { moved: &[roof] }, || {
        transform_face(
            &b,
            &o,
            roof,
            [0.0, 0.0, 2.0],
            [0.0, 0.0, 10.0],
            [1.0, 0.0, 0.0],
            PI / 4.0,
        )
    })
    .unwrap()
    .expect("the roof changed");
    let new_roof = through(&b, &order(&b), [5.0, 5.0, 17.0]);
    assert_eq!(history.faces[new_roof].change, Change::Modified);
    assert_eq!(history.faces[new_roof].origins, [FaceOrigin::Face(roof)]);
    let record = b.to_record().unwrap().0;
    assert_eq!(b.counts().unwrap(), [6, 12, 8]);
    for x in [0.0, 10.0] {
        for y in [0.0, 10.0] {
            assert!(record.vertices.iter().any(|v| v.point == [x, y, 0.0]));
            assert!(
                record.vertices.iter().any(|v| {
                    (v.point[0] - x).abs() <= PART_SCALE_FLOOR_MM
                        && (v.point[1] - y).abs() <= PART_SCALE_FLOOR_MM
                        && (v.point[2] - (12.0 + y)).abs() <= PART_SCALE_FLOOR_MM
                }),
                "missing roof corner at ({x}, {y})"
            );
        }
    }
    b.check_solid().unwrap();
    assert!(b.is_manifold_solid().unwrap());
    assert!(rel(volume(&b), 1700.0) <= 1e-9);
}

/// A hole r=2 going through the block still removes 40π mm³ after its axis
/// moves 1 mm along x. The centres of the circular rims, not the volume, move.
#[test]
fn transform_face_translates_a_bore_without_resizing_it() {
    all_fixes();
    let drill = make_cylinder([10.0, 10.0, -1.0], 2.0, 12.0).unwrap();
    let b = crate::boolean::boolean(block(), drill, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let o = order(&b);
    let wall = through(&b, &o, [10.0, 12.0, 5.0]);
    assert!(transform_face(
        &b,
        &o,
        wall,
        [1.0, 0.0, 0.0],
        [0.0; 3],
        [0.0, 0.0, 1.0],
        0.0
    )
    .unwrap());
    let (record, _) = b.to_record().unwrap();
    assert_eq!(record.faces.len(), 7);
    let (frame, radius) = record
        .faces
        .iter()
        .find_map(|f| match &f.surface {
            solidcore_record::brep::Surface::Cylinder { frame, radius } => Some((frame, radius)),
            _ => None,
        })
        .expect("the bore must retain its cylindrical support");
    assert!((radius - 2.0).abs() <= PART_SCALE_FLOOR_MM);
    assert!((frame.origin[0] - 11.0).abs() <= PART_SCALE_FLOOR_MM);
    assert!((frame.origin[1] - 10.0).abs() <= PART_SCALE_FLOOR_MM);
    // Across either radius the rim must stay in its plane to the same linear floor.
    assert!(radius * frame.x_axis[2].abs() <= PART_SCALE_FLOOR_MM);
    assert!(radius * frame.y_axis[2].abs() <= PART_SCALE_FLOOR_MM);
    for x in [0.0, 30.0] {
        for y in [0.0, 20.0] {
            for z in [0.0, 10.0] {
                assert!(record.vertices.iter().any(|v| v.point == [x, y, z]));
            }
        }
    }
    b.check_solid().unwrap();
    assert!(rel(volume(&b), ABC - 40.0 * PI) <= 1e-9);
}

/// #32075 (cads-last-stand `edit.move_face`): a 60 x 40 x 25 block with a through bore r 5
/// about (30, 20), its wall moved along -x until it breaks `g` through the side x = 0: its axis
/// to x = d, d = 5 - g. The wall and the side meet along the two lines x = 0, y = 20 +- h,
/// h = sqrt(25 - d^2), from the top to the bottom, so the top's and the bottom's loops each
/// cross at the two lines' ends. The side is cut along the lines and its part between them
/// goes, and so does the wall's part past the side: the bore is an open slot. The body is the
/// block less 25 times the part of the disc r 5 about x = d inside x >= 0, the disc less its
/// segment past x = 0, 25 acos(d / 5) - d h.
///
/// The bored block is the box's 6 faces, 12 edges and 8 vertices and the wall, its two rims
/// and its seam with their two ends: [7, 15, 10]. On the top and on the bottom the side's
/// edge is split at the crossing nearer each end and the rim runs between the crossings
/// through the seam's end (two edges and two vertices more on each), and the two lines are
/// edges (two more): 21 edges, 14 vertices. The slot splits the side in two, and the wall,
/// cut along both lines away from its seam, keeps the pieces either side of the seam, which
/// joins them as an edge of two faces: two faces more, every face a disc, so that
/// V - E + F = 2 for the solid of genus 0 the slot leaves: [9, 21, 14].
///
/// Moved along +x through the side x = 60 instead (its axis to x = 60 - d), the wall's seam
/// (at the bore's +x side) is in the part that goes, with its two ends. The box's 12 edges, the
/// side's top and bottom edges each split in two by the slot (two more), the two rims between
/// the crossings and the two lines: 18 edges; the box's 8 vertices and the four crossings: 12;
/// the box's 6 faces, the side in two and the wall in one piece: 8, and 12 - 18 + 8 = 2:
/// [8, 18, 12]. The volume is the same; the points are the same mirrored in x = 30.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_bores_wall_moved_through_a_side_leaves_a_slot() {
    all_fixes();
    // at the origin, and turned 30 degrees about z and moved far off it (the corpus's poses)
    for (turn, far) in [(0.0, [0.0; 3]), (PI / 6.0, [1000.0, -700.0, 300.0])] {
        let (c, s) = (det::cos(turn), det::sin(turn));
        let turned = |[x, y, z]: [f64; 3]| [c * x - s * y, s * x + c * y, z];
        let placed = |p: [f64; 3]| {
            let [x, y, z] = turned(p);
            [x + far[0], y + far[1], z + far[2]]
        };
        for (g, dir) in [(2.0_f64, -1.0), (0.01, -1.0), (2.0, 1.0), (0.01, 1.0)] {
            let d = 5.0 - g;
            let h = (25.0 - d * d).sqrt();
            // x as it is along -x, mirrored in x = 30 along +x
            let mx = |x: f64| 30.0 + dir * (30.0 - x);
            let drill = make_cylinder([30.0, 20.0, 0.0], 5.0, 25.0).unwrap();
            let b = crate::boolean::boolean(
                make_box([0.0; 3], [60.0, 40.0, 25.0]).unwrap(),
                drill,
                crate::BooleanOp::Subtract,
            )
            .unwrap()
            .unwrap();
            assert_eq!(b.counts().unwrap(), [7, 15, 10]);
            b.transform(&[
                [c, s, 0.0, 0.0],
                [-s, c, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [far[0], far[1], far[2], 1.0],
            ])
            .unwrap();
            let o = order(&b);
            let wall = through(&b, &o, placed([35.0, 20.0, 12.5]));
            let delta = turned([mx(d) - 30.0, 0.0, 0.0]);
            transform_face(&b, &o, wall, delta, [0.0; 3], [0.0, 0.0, 1.0], 0.0)
                .unwrap_or_else(|e| panic!("turn {turn} g {g} dir {dir}: {e:?}"));
            let disc = 25.0 * PI - (25.0 * det::acos(d / 5.0) - d * h);
            let want = 60.0 * 40.0 * 25.0 - 25.0 * disc;
            let got = volume(&b);
            assert!(
                rel(got, want) < 1e-9,
                "turn {turn} g {g} dir {dir}: {got} vs {want}"
            );
            let counts = if dir < 0.0 { [9, 21, 14] } else { [8, 18, 12] };
            assert_eq!(b.counts().unwrap(), counts, "turn {turn} g {g} dir {dir}");
            for ([x, y, z], wanted) in [
                // in the slot, just inside the side, and on the bore's axis
                ([1e-3, 20.0, 12.5], crate::PointClass::Outside),
                ([d, 20.0, 12.5], crate::PointClass::Outside),
                // beside the slot, just inside the side, and past the bore
                ([1e-3, 20.0 + h + 0.5, 12.5], crate::PointClass::Inside),
                ([d + 6.0, 20.0, 12.5], crate::PointClass::Inside),
            ] {
                let point = placed([mx(x), y, z]);
                assert_eq!(
                    b.classify_point(point).unwrap(),
                    wanted,
                    "turn {turn} g {g} dir {dir}: {point:?}"
                );
            }
            assert!(b.is_manifold_solid().unwrap());
            b.check_solid().unwrap();
            let report = b.check(crate::CheckLevel::All).unwrap();
            assert_eq!(
                report.failures, 0,
                "turn {turn} g {g} dir {dir}: {}",
                report.text
            );
            b.to_record().unwrap();
        }
    }
}

/// #32076 (cads-last-stand `edit.move_face`): the block and bore of
/// [`a_bores_wall_moved_through_a_side_leaves_a_slot`] at scale 1000, a 60000 x 40000 x 25000
/// block with a through bore r 5000 about (30000, 20000), its wall moved `m` along -x and
/// staying inside the block (by 0.00002 at the largest move): its axis to x = 30000 - m. From
/// a move of 6000 on, past the radius, the old wall's middle lies across the new axis. Only
/// the bore's place changes, so the body is the block less the bore,
/// 6e13 - 25000 * pi * 5000^2, with the bored block's 7 faces, 15 edges and 10 vertices, and
/// the material is outside the bore's new place and inside its old one. The moved wall keeps
/// its seam, used on both ends of its period: the body passes the check.
#[test]
#[allow(clippy::disallowed_methods)] // placement and closed-form oracle, not ops geometry
fn a_large_bores_wall_moved_sideways_keeps_its_seam() {
    all_fixes();
    // at the origin, and turned 30 degrees about z and moved far off it (the corpus's poses)
    for (turn, far) in [(0.0, [0.0; 3]), (PI / 6.0, [1.0e6, -7.0e5, 3.0e5])] {
        let (c, s) = (det::cos(turn), det::sin(turn));
        let turned = |[x, y, z]: [f64; 3]| [c * x - s * y, s * x + c * y, z];
        let placed = |p: [f64; 3]| {
            let [x, y, z] = turned(p);
            [x + far[0], y + far[1], z + far[2]]
        };
        for m in [6000.0, 8000.0, 10000.0, 24999.99998] {
            let drill = make_cylinder([30000.0, 20000.0, 0.0], 5000.0, 25000.0).unwrap();
            let b = crate::boolean::boolean(
                make_box([0.0; 3], [60000.0, 40000.0, 25000.0]).unwrap(),
                drill,
                crate::BooleanOp::Subtract,
            )
            .unwrap()
            .unwrap();
            assert_eq!(b.counts().unwrap(), [7, 15, 10]);
            b.transform(&[
                [c, s, 0.0, 0.0],
                [-s, c, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [far[0], far[1], far[2], 1.0],
            ])
            .unwrap();
            let o = order(&b);
            let wall = through(&b, &o, placed([35000.0, 20000.0, 12500.0]));
            let delta = turned([-m, 0.0, 0.0]);
            transform_face(&b, &o, wall, delta, [0.0; 3], [0.0, 0.0, 1.0], 0.0)
                .unwrap_or_else(|e| panic!("turn {turn} m {m}: {e:?}"));
            let want = 60000.0 * 40000.0 * 25000.0 - 25000.0 * PI * 5000.0 * 5000.0;
            let got = volume(&b);
            assert!(rel(got, want) < 1e-9, "turn {turn} m {m}: {got} vs {want}");
            assert_eq!(b.counts().unwrap(), [7, 15, 10], "turn {turn} m {m}");
            let axis = 30000.0 - m;
            for ([x, y, z], wanted) in [
                // on the bore's new axis, and just inside its new wall
                ([axis, 20000.0, 12500.0], crate::PointClass::Outside),
                (
                    [axis + 4999.0, 20000.0, 12500.0],
                    crate::PointClass::Outside,
                ),
                // on its old axis, and just outside its new wall
                ([30000.0, 20000.0, 12500.0], crate::PointClass::Inside),
                ([axis + 5001.0, 20000.0, 12500.0], crate::PointClass::Inside),
            ] {
                let point = placed([x, y, z]);
                assert_eq!(
                    b.classify_point(point).unwrap(),
                    wanted,
                    "turn {turn} m {m}: {point:?}"
                );
            }
            assert!(b.is_manifold_solid().unwrap());
            b.check_solid().unwrap();
            let report = b.check(crate::CheckLevel::All).unwrap();
            assert_eq!(report.failures, 0, "turn {turn} m {m}: {}", report.text);
            // one shell, and the moved wall is still the one round face among the block's
            // planes, written as a cylinder or (at the largest move) a cone of a half angle
            // the volume above already holds under 3e-9
            let (record, _) = b.to_record().unwrap();
            assert_eq!(record.shells.len(), 1, "turn {turn} m {m}");
            let round = record
                .faces
                .iter()
                .filter(|f| match f.surface {
                    solidcore_record::brep::Surface::Cylinder { radius, .. } => {
                        (radius - 5000.0).abs() < 1e-6
                    }
                    solidcore_record::brep::Surface::Cone { half_angle, .. } => {
                        half_angle.abs() < 1e-9
                    }
                    _ => false,
                })
                .count();
            let planes = record
                .faces
                .iter()
                .filter(|f| matches!(f.surface, solidcore_record::brep::Surface::Plane { .. }))
                .count();
            assert_eq!([round, planes], [1, 6], "turn {turn} m {m}");
        }
    }
}

#[test]
#[allow(clippy::disallowed_methods)] // placement and closed-form oracle, not ops geometry
fn transform_face_retrims_two_tangent_step_rounds() {
    all_fixes();
    for d in [0.1, 0.5, 1.0, 2.0, 4.0] {
        let b = crate::boolean::boolean(
            make_box([0.0; 3], [30.0, 10.0, 10.0]).unwrap(),
            make_box([15.0, 10.0, 0.0], [15.0, 10.0, 10.0]).unwrap(),
            crate::BooleanOp::Union,
        )
        .unwrap()
        .unwrap();
        for point in [[15.0, 10.0, 5.0], [15.0, 20.0, 5.0]] {
            blend(
                &b,
                Blend::Round,
                &[edge_at(&b, point)],
                &[5.0],
                &[],
                Corners::Filled,
            )
            .unwrap();
        }
        let o = order(&b);
        let diagonal = 5.0 * det::sin(PI / 4.0);
        let convex = through(&b, &o, [20.0 - diagonal, 15.0 + diagonal, 5.0]);
        assert!(transform_face(
            &b,
            &o,
            convex,
            [-d, 0.0, 0.0],
            [0.0; 3],
            [0.0, 0.0, 1.0],
            0.0,
        )
        .unwrap());

        // The seven-sided profile keeps both arcs, with one shared ruling and two end caps.
        assert_eq!(b.counts().unwrap(), [9, 21, 14], "moved {d}");
        let (record, _) = b.to_record().unwrap();
        assert_eq!(record.shells.len(), 1);
        b.check_solid().unwrap();
        assert!(b.is_manifold_solid().unwrap());

        // The kept concave round stays on its R5 cylinder about (10,15), through its point at
        // -70 degrees; the moved convex one is on the R5 cylinder about (20 - d, 15), through
        // its point at 135 degrees. Both angles lie on the arcs for every d here.
        let o = order(&b);
        let on = |(cx, cy): (f64, f64), degrees: f64| {
            let a = degrees * PI / 180.0;
            [cx + 5.0 * det::cos(a), cy + 5.0 * det::sin(a), 5.0]
        };
        let kept = through(&b, &o, on((10.0, 15.0), -70.0));
        let moved = through(&b, &o, on((20.0 - d, 15.0), 135.0));
        assert_ne!(kept, moved, "moved {d}");

        // The R5 circles about (10,15) and (20-d,15) cross at x = 15 - d/2, y = 15 +- k, with
        // h = (10 - d) / 2 and k^2 = 25 - h^2. The cut is on the kept concave round,
        // y = 15 - k, and the moved round runs on past its old edge down to it. That edge is
        // the cylinders' marched meeting, within the B-rep tolerance of both. Their radii to
        // the crossing make the angle 2 beta with sin(beta) = h/5 and cos(beta) = k/5, so a
        // point within tol of both lines is within 5 tol / min(h, k) of their meeting; twice
        // that covers the circles' bend at this scale.
        let tol = b.tolerance().unwrap();
        let h = (10.0 - d) / 2.0;
        let k = det::sqrt(25.0 - h * h);
        let (x, y) = (15.0 - d / 2.0, 15.0 - k);
        let near = 2.0 * 5.0 * tol / h.min(k);
        for z in [0.0, 10.0] {
            assert!(
                record.vertices.iter().any(|v| {
                    let [vx, vy, vz] = v.point;
                    det::hypot(vx - x, vy - y) <= near && (vz - z).abs() <= tol
                }),
                "moved {d}: no vertex at ({x}, {y}, {z}): {:?}",
                record.vertices.iter().map(|v| v.point).collect::<Vec<_>>()
            );
        }

        // Green's theorem round the profile: the plane faces give 900 + 20d, the moved arc
        // from 90 to 180 + alpha degrees and the kept one from -alpha to -90, cos(alpha) =
        // h / 5, give 50 alpha + 30h - 150 + 5d - 2hk, so twice the area is
        // 750 + 25d + 50 alpha + 30h - 2hk. Each round lies within tol of its cylinder, and
        // the two have 50 pi of wall between them.
        let alpha = det::acos(h / 5.0);
        let v = 5.0 * (750.0 + 25.0 * d + 50.0 * alpha + 30.0 * h - 2.0 * h * k);
        let measured = volume(&b);
        assert!(
            (measured - v).abs() <= tol * 50.0 * PI,
            "moved {d}: volume {measured} against {v}"
        );
    }
}

#[test]
fn transform_face_on_an_invariant_plane_preserves_topology_and_origins() {
    use crate::history::{recorded, Change, FaceOrigin, Made};
    all_fixes();
    let b = block();
    let o = order(&b);
    let f = top(&b, &o);
    let before = b.to_smb(false).unwrap();
    for (slide, spin) in [
        ([0.0; 3], 0.0),
        ([2.0, -4.0, 0.0], 0.0),
        ([0.0; 3], PI / 4.0),
    ] {
        let h = recorded(&b, &o, Made::Plain, || {
            let changed =
                transform_face(&b, &o, f, slide, [4.0, 5.0, 10.0], [0.0, 0.0, 1.0], spin)?;
            assert!(!changed);
            Ok(())
        })
        .unwrap();
        assert_eq!(h.faces.len(), 6);
        for (i, f) in h.faces.iter().enumerate() {
            assert_eq!(f.change, Change::Kept);
            assert_eq!(f.origins, [FaceOrigin::Face(i)]);
        }
        assert_eq!(h.edges.len(), 12);
        for (i, origins) in h.edges.iter().enumerate() {
            assert_eq!(origins, &[i]);
        }
        assert_eq!(b.to_smb(false).unwrap(), before);
    }
}

#[test]
fn transform_face_slide_along_an_oblique_plane_is_exact() {
    use crate::sweep::{extrude, Curve, DraftCorner};
    all_fixes();
    let a = [1000.0, 0.0, 0.0];
    let b = [1010.0, 10.0, 0.0];
    let c = [1000.0, 10.0, 0.0];
    let profile = [(a, b), (b, c), (c, a)].map(|(start, end)| Curve::Line { start, end });
    let prism = extrude(
        &profile,
        [0.0, 0.0, 1.0],
        10.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let o = order(&prism);
    let diagonal = through(&prism, &o, [1005.0, 5.0, 5.0]);
    // The sweep reconstructs a segment endpoint from its direction and length.
    // Use the stored plane's tangent, not its nominal (1,1,0) direction.
    let slide = {
        let brep = prism.lock();
        let surface = solidcore::topology::face::p2::surface(&brep, o.faces[diagonal])
            .unwrap()
            .unwrap();
        let solidcore::surface::surface::SurfaceKind::Plane(plane) = surface.kind() else {
            panic!("the diagonal wall must be a plane");
        };
        let frame = plane.position();
        let u = frame.x_axis();
        assert!(u.x.abs() > 0.5 && (u.x - u.y).abs() < 1e-12 && u.z == 0.0);
        let d = u * 0.125; // exact binary scaling
        let origin = frame.origin();
        let rounded = (origin + d) - origin;
        assert_ne!(
            rounded.x * d.y,
            rounded.y * d.x,
            "rounding must break tangency"
        );
        d.to_array()
    };
    let before = prism.to_smb(false).unwrap();
    assert!(!transform_face(&prism, &o, diagonal, slide, a, [0.0, 0.0, 1.0], 0.0).unwrap());
    assert_eq!(prism.to_smb(false).unwrap(), before);
}

#[test]
fn transform_face_refuses_an_inverted_box_and_restores_its_input() {
    all_fixes();
    let b = block();
    let o = order(&b);
    let f = top(&b, &o);
    let before = b.to_smb(false).unwrap();
    let reason =
        transform_face(&b, &o, f, [0.0, 0.0, -11.0], [0.0; 3], [0.0, 0.0, 1.0], 0.0).unwrap_err();
    assert!(
        matches!(
            reason,
            Error::OffsetRefused { .. }
                | Error::NotSolidBecause(_)
                | Error::NoRoom
                | Error::WallsTouch
                | Error::Refused { .. }
        ),
        "inverting the top must give a geometric refusal, not {reason}"
    );
    assert_eq!(b.to_smb(false).unwrap(), before);
    b.check_solid().unwrap();
    assert!(rel(volume(&b), ABC) <= 1e-9);
}

/// solidcraft#36753: a block of 60 x 50 x 20 with a pocket, a bore through the pocket's floor and a
/// closed hollow (a ball) under it. The bore keeps the turned floor from closing, so the move
/// is refused as it is without the hollow; the block's open skin was dropped and the hollow,
/// filled, came back as the part. A separate piece (a cube beside the block, or one inside a box
/// hollow) was left the same way, and the move is refused with it too. With no bore and a move that stops short of the ball, the floor
/// goes down 1 at its middle line and the move builds: the block less the pocket, now
/// 15.64 + 1 deep on average, and the ball.
#[test]
fn transform_face_does_not_keep_a_hollow_as_the_part() {
    all_fixes();
    let cut = |a: Body, b: Body| {
        crate::boolean::boolean(a, b, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap()
    };
    let pocketed = || {
        let pocket = make_box([16.44, 10.52, 4.36], [13.86, 11.39, 20.0]).unwrap();
        cut(make_box([0.0; 3], [60.0, 50.0, 20.0]).unwrap(), pocket)
    };
    let hollowed = |b: Body| cut(b, make_sphere([24.49, 16.685, 2.18], 0.45).unwrap());
    let bored = |b: Body| {
        let bore = make_cylinder([0.0; 3], 0.91, 52.0).unwrap();
        let along_y = crate::affine::rotation([0.0; 3], [1.0, 0.0, 0.0], -PI / 2.0).unwrap();
        bore.transform(&along_y).unwrap();
        let to = crate::affine::translation([29.79, -1.0, 4.03]).unwrap();
        bore.transform(&to).unwrap();
        cut(b, bore)
    };
    let middle = [23.37, 16.215, 4.36];
    let turn = |b: &Body, by: f64, degrees: f64| {
        let o = order(b);
        let floor = through(b, &o, middle);
        transform_face(
            b,
            &o,
            floor,
            [0.0, 0.0, by],
            middle,
            [0.0, 1.0, 0.0],
            degrees * PI / 180.0,
        )
    };
    let joined = |b: Body, corner: [f64; 3]| {
        let cube = make_box(corner, [5.0; 3]).unwrap();
        crate::boolean::boolean(b, cube, crate::BooleanOp::Union)
            .unwrap()
            .unwrap()
    };
    let beside = |b: Body| joined(b, [80.0, 0.0, 0.0]);
    let boxed = |b: Body| {
        let hollow = make_box([40.0, 34.0, 4.0], [12.0; 3]).unwrap();
        joined(cut(b, hollow), [43.0, 37.0, 7.0])
    };
    for b in [
        bored(pocketed()),
        hollowed(bored(pocketed())),
        beside(bored(pocketed())),
        beside(hollowed(bored(pocketed()))),
        boxed(bored(pocketed())),
    ] {
        let (whole, counts) = (volume(&b), b.counts().unwrap());
        let moved = turn(&b, -5.95, 8.64);
        assert!(moved.is_err(), "{moved:?}: {}", volume(&b));
        assert_eq!(b.counts().unwrap(), counts);
        assert!(rel(volume(&b), whole) <= 1e-12);
        b.check_solid().unwrap();
    }
    let ball = 4.0 / 3.0 * PI * 0.45 * 0.45 * 0.45;
    let block = 60_000.0 - 13.86 * 11.39 * 16.64;
    for (b, want) in [
        (hollowed(pocketed()), block - ball),
        (beside(hollowed(pocketed())), block - ball + 125.0),
        (boxed(pocketed()), block - 1728.0 + 125.0),
    ] {
        assert!(turn(&b, -1.0, 3.0).unwrap());
        assert!(rel(volume(&b), want) <= 1e-9, "{} not {want}", volume(&b));
    }
}

/// solidcraft#37118: the block of [`transform_face_does_not_keep_a_hollow_as_the_part`] inside the
/// closed hollow of a box around it, both one body. The bore keeps the turned floor from closing,
/// so the move is refused as it is without the box; the block's open skin was dropped, and the
/// box, its hollow filled, came back as the part (1 056 000). The same with a hollow in the block
/// itself, and with the pair inside the hollow of a second box. With no bore the floor goes down 1
/// at its middle line and the move builds, and the box's own outer wall still moves.
#[test]
fn transform_face_does_not_lose_a_piece_inside_another_pieces_hollow() {
    all_fixes();
    let op = |a: Body, b: Body, op| crate::boolean::boolean(a, b, op).unwrap().unwrap();
    let cut = |a: Body, b: Body| op(a, b, crate::BooleanOp::Subtract);
    let block = |bored: bool, hollow: bool| {
        let pocket = make_box([16.44, 10.52, 4.36], [13.86, 11.39, 20.0]).unwrap();
        let mut b = cut(make_box([0.0; 3], [60.0, 50.0, 20.0]).unwrap(), pocket);
        if bored {
            let bore = make_cylinder([0.0; 3], 0.91, 52.0).unwrap();
            let along_y = crate::affine::rotation([0.0; 3], [1.0, 0.0, 0.0], -PI / 2.0).unwrap();
            bore.transform(&along_y).unwrap();
            let to = crate::affine::translation([29.79, -1.0, 4.03]).unwrap();
            bore.transform(&to).unwrap();
            b = cut(b, bore);
        }
        if hollow {
            b = cut(b, make_box([40.0, 34.0, 4.0], [12.0; 3]).unwrap());
        }
        b
    };
    let inside = |b: Body, corner: f64, size: [f64; 3]| {
        let outer = make_box([corner - 20.0; 3], size.map(|s| s + 40.0)).unwrap();
        let shell = cut(outer, make_box([corner; 3], size).unwrap());
        op(shell, b, crate::BooleanOp::Union)
    };
    let boxed = |b: Body| inside(b, -10.0, [80.0, 70.0, 40.0]);
    let twice = |b: Body| inside(boxed(b), -40.0, [140.0, 130.0, 100.0]);
    let middle = [23.37, 16.215, 4.36];
    let turn = |b: &Body, by: f64, degrees: f64| {
        let o = order(b);
        let floor = through(b, &o, middle);
        let (by, axis) = ([0.0, 0.0, by], [0.0, 1.0, 0.0]);
        transform_face(b, &o, floor, by, middle, axis, degrees * PI / 180.0)
    };
    for b in [
        boxed(block(true, false)),
        boxed(block(true, true)),
        twice(block(true, false)),
    ] {
        for (by, degrees) in [(-1.0, 3.0), (-5.95, 8.64)] {
            let (whole, counts) = (volume(&b), b.counts().unwrap());
            let moved = turn(&b, by, degrees);
            assert!(moved.is_err(), "{moved:?}: {}", volume(&b));
            assert_eq!(b.counts().unwrap(), counts);
            assert!(rel(volume(&b), whole) <= 1e-12);
            b.check_solid().unwrap();
        }
    }
    let shell = 120.0 * 110.0 * 80.0 - 80.0 * 70.0 * 40.0;
    let second = 180.0 * 170.0 * 140.0 - 140.0 * 130.0 * 100.0;
    let moved = 60_000.0 - 13.86 * 11.39 * 16.64;
    for (b, want) in [
        (boxed(block(false, false)), shell + moved),
        (boxed(block(false, true)), shell + moved - 1728.0),
        (twice(block(false, false)), second + shell + moved),
    ] {
        assert!(turn(&b, -1.0, 3.0).unwrap());
        assert!(rel(volume(&b), want) <= 1e-9, "{} not {want}", volume(&b));
    }
    // the outer box's top 1 up: the block inside it has the bore, and stays
    let b = boxed(block(true, false));
    let (whole, o) = (volume(&b), order(&b));
    let top = [30.0, 25.0, 50.0];
    let face = through(&b, &o, top);
    let up = [0.0, 0.0, 1.0];
    assert!(transform_face(&b, &o, face, up, top, [0.0, 1.0, 0.0], 0.0).unwrap());
    let want = whole + 120.0 * 110.0;
    assert!(rel(volume(&b), want) <= 1e-9, "{} not {want}", volume(&b));
}

#[test]
fn transform_face_checks_inputs_before_accepting_identity() {
    all_fixes();
    let b = block();
    let o = order(&b);
    let f = top(&b, &o);
    let z = [0.0, 0.0, 1.0];
    for (face, delta, origin, axis, angle) in [
        (o.faces.len(), [0.0; 3], [0.0; 3], z, 0.0),
        (f, [0.0; 3], [0.0; 3], [0.0; 3], 0.0),
        (f, [0.0; 3], [0.0; 3], [f64::NAN; 3], 0.0),
        (f, [0.0; 3], [f64::INFINITY; 3], z, 0.0),
        (f, [f64::NAN; 3], [0.0; 3], z, 0.0),
        (f, [0.0; 3], [0.0; 3], z, f64::NAN),
    ] {
        assert_eq!(
            transform_face(&b, &o, face, delta, origin, axis, angle),
            Err(Error::Argument)
        );
    }
    let sheet = plate();
    assert!(transform_face(&sheet, &order(&sheet), 0, [0.0; 3], [0.0; 3], z, 0.0).is_err());
}

/// An 82 x 47 x 20 box with a post r 10, 10 high, about each corner (#14370), the posts'
/// outer top edges rounded 6. The round is a quarter tube r 6 about the circle r 4 at z 4
/// round the post's axis, three quarters of a turn, ending at the box's two walls through the
/// axis.
fn posts_with_rounded_tops() -> Body {
    use std::f64::consts::FRAC_1_SQRT_2;
    let (a, c) = (41.0, 23.5);
    let mut b = make_box([-a, -c, 0.0], [2.0 * a, 2.0 * c, 20.0]).unwrap();
    for (sx, sy) in [(-1.0_f64, -1.0_f64), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        // the cylinder's seam (its +x side) turned to point into the box, so the union leaves
        // each post's side one face, as the reporter's extrusion makes it
        let post = make_cylinder([0.0; 3], 10.0, 10.0).unwrap();
        let (co, s) = (-sx * FRAC_1_SQRT_2, -sy * FRAC_1_SQRT_2);
        post.transform(&[
            [co, s, 0.0, 0.0],
            [-s, co, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [sx * a, sy * c, 0.0, 1.0],
        ])
        .unwrap();
        b = crate::boolean::boolean(b, post, crate::BooleanOp::Union)
            .unwrap()
            .unwrap();
    }
    // each post's top edge, through its point outward on the diagonal
    let h = 10.0 * FRAC_1_SQRT_2;
    let rims: Vec<usize> = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
        .iter()
        .map(|&(sx, sy)| edge_at(&b, [sx * (a + h), sy * (c + h), 10.0]))
        .collect();
    blend(&b, Blend::Round, &rims, &[6.0], &[], Corners::Filled).unwrap();
    b
}

/// The posts' body shelled t inward, open at the top (part of #14370, whose body also has
/// the box's corners above the posts chamfered).
/// The input has 18 faces (4 walls, the bottom, the top, and 4 each of posts, rounds and post
/// tops), 48 edges and 32 vertices. The shell keeps the 17 faces left with their 48 edges and
/// 32 vertices, adds their 17 offsets with the 40 edges and 24 vertices off the top, and the
/// top's ring with its inner 8 edges and 8 vertices: 35 faces, 96 edges, 64 vertices, one
/// shell. The round's offset is the tube r 6 - t about the same circle, so its edge along the
/// post top's offset is the circle r 4 at z = 10 - t; the walls move in by t, so that edge runs
/// on past the round's ends, three quarters of a turn, to the walls' offsets, at sqrt(16 - t^2)
/// from the axis along them, and through its point outward on the diagonal.
#[test]
fn a_box_whose_posts_have_rounded_tops_shells() {
    use solidcore::query::api_queries::{point_distance, vertex_distance, vertex_on_edge};
    use std::f64::consts::FRAC_1_SQRT_2;
    all_fixes();
    let (a, c) = (41.0, 23.5);
    // ops computes no square root, so sqrt(16 - t^2) is written out
    for (t, along) in [(0.5, 3.968_626_966_596_886), (1.0, 3.872_983_346_207_417)] {
        let b = posts_with_rounded_tops();
        assert_eq!(b.counts().unwrap(), [18, 48, 32]);
        let o = order(&b);
        let lid = through(&b, &o, [0.0, 0.0, 20.0]);
        shell(&b, &o, &[lid], -t).unwrap_or_else(|e| panic!("t {t}: {e:?}"));
        assert_eq!(b.counts().unwrap(), [35, 96, 64], "t {t}");
        let record = b.to_record().unwrap().0;
        assert_eq!(record.shells.len(), 1, "t {t}");
        assert!(b.is_manifold_solid().unwrap(), "t {t}");
        let report = b.check(crate::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "t {t}: {}", report.text);
        let k = Kernel::default();
        let brep = b.lock();
        for (sx, sy) in [(-1.0_f64, -1.0_f64), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            // each end of the round's edge along the post top's offset: the record's vertex
            // nearest the closed form, within its own tolerance of it, and the body's vertex
            // there
            let ends = [
                [sx * (a - t), sy * (c - along), 10.0 - t],
                [sx * (a - along), sy * (c - t), 10.0 - t],
            ]
            .map(|[x, y, z]| {
                let want = Point3::new(x, y, z);
                let (i, near) = (0..record.vertices.len())
                    .map(|i| {
                        let v = &record.vertices[i];
                        let p = Point3::new(v.point[0], v.point[1], v.point[2]);
                        (i, point_distance(p, want).unwrap().value)
                    })
                    .fold((0, f64::INFINITY), |m, x| if x.1 < m.1 { x } else { m });
                let tol = record.vertices[i].tolerance;
                assert!(
                    near <= tol,
                    "t {t}: no vertex at {want:?} ({near}, tolerance {tol})"
                );
                let id = *brep
                    .vertex_list()
                    .iter()
                    .min_by(|&&u, &&w| {
                        let d = |v| vertex_distance(&brep, v, want).unwrap().value;
                        d(u).total_cmp(&d(w))
                    })
                    .unwrap();
                (u32::try_from(i).unwrap(), id)
            });
            // the edge joining the two in the record runs through the arc's point outward on
            // the diagonal: the body's edge nearest that point ends at both, and the point is
            // within that edge's tolerance of it
            let joined = record
                .edges
                .iter()
                .find(|e| {
                    let [p, q] = e.vertices;
                    [p, q] == [ends[0].0, ends[1].0] || [q, p] == [ends[0].0, ends[1].0]
                })
                .unwrap_or_else(|| panic!("t {t}: no edge joins the round's ends"));
            let h = 4.0 * FRAC_1_SQRT_2;
            let mid = Point3::new(sx * (a + h), sy * (c + h), 10.0 - t);
            let (arc, on) = brep
                .edge_list()
                .iter()
                .filter_map(|&e| {
                    let p = edge_closest_point(&k, &brep, e, mid).ok()?;
                    Some((e, p.closest.distance))
                })
                .min_by(|x, y| x.1.total_cmp(&y.1))
                .unwrap();
            for (_, v) in ends {
                assert!(vertex_on_edge(&k, &brep, v, arc).unwrap(), "t {t}");
            }
            assert!(
                on <= joined.tolerance,
                "t {t}: no edge through {mid:?} ({on}, tolerance {})",
                joined.tolerance
            );
        }
    }
}

/// `body` with its face through `at` split by the plane `z = height`.
fn split_at_height(body: &Body, at: [f64; 3], height: f64) -> Body {
    let plane = ([0.0, 0.0, height], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    split_by_plane(body, at, plane)
}

/// `body` with its face through `at` split by the plane through `origin` along `u` and `v`.
fn split_by_plane(
    body: &Body,
    at: [f64; 3],
    (origin, u, v): ([f64; 3], [f64; 3], [f64; 3]),
) -> Body {
    let o = order(body);
    let tool = crate::split::Tool {
        surface: solidcore_record::brep::Surface::Plane {
            origin,
            u_axis: u,
            v_axis: v,
        },
        domain: [[-200.0, 200.0], [-200.0, 200.0]],
    };
    let (split, _) = crate::split::split_faces(body, &o, &[through(body, &o, at)], &[tool])
        .unwrap()
        .unwrap();
    split
}

/// The record index (through `o`) of the one face of `b` through `p`.
fn through(b: &Body, o: &Order, p: [f64; 3]) -> usize {
    let hits: Vec<usize> = (0..o.faces.len())
        .filter(|&i| b.face_distances(o, i, &[p]).unwrap()[0].is_some_and(|d| d < 1e-9))
        .collect();
    assert_eq!(hits.len(), 1, "faces through {p:?}: {hits:?}");
    hits[0]
}

/// The faces of `b` through `points` (each once) moved `d`: one closed, sound solid of `expected` volume,
/// with `counts` faces, edges and vertices.
fn moved_to(b: &Body, points: &[[f64; 3]], d: f64, expected: f64, counts: [usize; 3]) {
    let o = order(b);
    let mut faces: Vec<usize> = points.iter().map(|&p| through(b, &o, p)).collect();
    faces.sort_unstable();
    faces.dedup();
    offset_faces(b, &o, &faces, d).unwrap();
    let measured = volume(b);
    assert!(rel(measured, expected) < 1e-9, "{measured} vs {expected}");
    assert_eq!(b.counts().unwrap(), counts);
    assert!(b.is_manifold_solid().unwrap());
    b.check_solid().unwrap();
    let report = b.check(crate::CheckLevel::All).unwrap();
    assert_eq!(report.failures, 0, "{}", report.text);
}

/// The upper half of a cylinder's side (r 50, z 0 to 100, split at z = 50) moved out 4:
/// the cylinder r 54 beside the cylinder r 50 never meets it, and the annulus at z = 50
/// closes the step. V = 2500 pi 100 + (54² - 50²) pi 50 = 850743.291. The step is one face
/// with a seam of its own beside the sides' seams: 5 faces, 7 edges (a circle at z = 0 and
/// at z = 100, two at z = 50, three seams), 4 vertices.
#[test]
fn half_a_cylinders_side_moves_out_over_a_step() {
    all_fixes();
    let b = split_at_height(
        &make_cylinder([0.0; 3], 50.0, 100.0).unwrap(),
        [50.0, 0.0, 25.0],
        50.0,
    );
    let v = PI * 2500.0 * 100.0 + PI * (54.0 * 54.0 - 2500.0) * 50.0;
    moved_to(&b, &[[50.0, 0.0, 75.0]], 4.0, v, [5, 7, 4]);
}

/// [`half_a_cylinders_side_moves_out_over_a_step`] with only the upper band split along its
/// rulings by the plane x = 0 and the whole lower band moved out 4: where such a ruling
/// meets the circle at z = 50, the two kept upper pieces are one surface sharing a straight
/// edge, and the third surface at the vertex is the move's own cylinder (a quadric, not a
/// plane). Every two of the three coaxial cylinders are parallel, so they meet in no one
/// point and the annulus at z = 50 closes the step, as the hinge's knuckle (a barrel piece
/// beside the coaxial piece it was split from, plus a straight kept edge) needs.
/// V = 2500 pi 50 + 2916 pi 50 = 850743.291, with the split's 9 faces, 17 edges and 10
/// vertices (the same split body as `three_cylinder_faces_at_a_corner_move_out_over_a_step`,
/// the whole lower band moved instead of the three upper pieces).
#[test]
fn a_cylinders_whole_band_moves_out_beside_its_split_kept_halves() {
    all_fixes();
    let halves = split_at_height(
        &make_cylinder([0.0; 3], 50.0, 100.0).unwrap(),
        [50.0, 0.0, 25.0],
        50.0,
    );
    let b = split_by_plane(
        &halves,
        [-50.0, 0.0, 75.0],
        ([0.0; 3], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
    );
    let v = PI * 2500.0 * 50.0 + PI * 2916.0 * 50.0;
    moved_to(&b, &[[50.0, 0.0, 25.0]], 4.0, v, [9, 17, 10]);
}

/// Both halves of that side moved out 4 together: one cylinder r 54, V = 2916 pi 100, with
/// the split's 4 faces, 5 edges and 3 vertices.
#[test]
fn both_halves_of_a_cylinders_side_move_out_as_one() {
    all_fixes();
    let b = split_at_height(
        &make_cylinder([0.0; 3], 50.0, 100.0).unwrap(),
        [50.0, 0.0, 25.0],
        50.0,
    );
    let both = [[50.0, 0.0, 25.0], [50.0, 0.0, 75.0]];
    moved_to(&b, &both, 4.0, PI * 2916.0 * 100.0, [4, 5, 3]);
}

/// A block 400 x 300 x 150 with a pocket 340 x 240 open at its top and its floor at z = 30,
/// the floor edges through `edges` chamfered by their sizes (an equal-distance chamfer on
/// each, its faces at 45° between the floor and the wall).
fn chamfered_pocket(edges: &[([f64; 3], f64)]) -> Body {
    let pocket = make_box([30.0, 30.0, 30.0], [340.0, 240.0, 200.0]).unwrap();
    let b = crate::boolean::boolean(
        make_box([0.0; 3], [400.0, 300.0, 150.0]).unwrap(),
        pocket,
        crate::BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let picked: Vec<usize> = edges.iter().map(|&(p, _)| edge_at(&b, p)).collect();
    let sizes: Vec<f64> = edges.iter().map(|&(_, c)| c).collect();
    blend(&b, Blend::Chamfer, &picked, &sizes, &[], Corners::Filled).unwrap();
    b
}

/// The pocket's floor raised 20 to z = 50, past every chamfer on it: each chamfer lies
/// between the old floor and the new one, so the raise consumes it and the walls run down
/// to the raised floor, as on a pocket that had no chamfer. V = 400 300 150 - 340 240 100
/// = 9840000, with the plain pocket's 11 faces (the block's 6, the top holding the pocket's
/// rim as its inner loop, 4 walls, the floor), 24 edges (the block's 12, the rim's 4, the
/// pocket's 4 upright corners, the floor's 4) and 16 vertices.
const RAISED_POCKET: f64 = 400.0 * 300.0 * 150.0 - 340.0 * 240.0 * 100.0;

/// tangency-labs/solidcore#3451: the four floor edges chamfered 10 and the floor raised 20.
/// The chamfers close to nothing at a raise of 10, where their faces meet in a mitre at
/// each corner; the rest of the raise is the unchamfered pocket's.
#[test]
fn a_pocket_floor_raised_past_its_chamfers_consumes_them() {
    all_fixes();
    let b = chamfered_pocket(&[
        ([200.0, 30.0, 30.0], 10.0),
        ([200.0, 270.0, 30.0], 10.0),
        ([30.0, 150.0, 30.0], 10.0),
        ([370.0, 150.0, 30.0], 10.0),
    ]);
    moved_to(
        &b,
        &[[200.0, 150.0, 30.0]],
        20.0,
        RAISED_POCKET,
        [11, 24, 16],
    );
}

/// One floor edge chamfered 10, its chamfer ending on the two upright walls beside it, and
/// the floor raised 20: the chamfer is consumed and the pocket is the plain raised one.
#[test]
fn a_pocket_floor_raised_past_one_chamfered_edge_consumes_the_chamfer() {
    all_fixes();
    let b = chamfered_pocket(&[([200.0, 30.0, 30.0], 10.0)]);
    moved_to(
        &b,
        &[[200.0, 150.0, 30.0]],
        20.0,
        RAISED_POCKET,
        [11, 24, 16],
    );
}

/// Two opposite floor edges chamfered 5 and 10 and the floor raised 20: the chamfer of 5
/// closes first, the one of 10 later, and both are consumed.
#[test]
fn a_pocket_floor_raised_past_two_chamfers_of_different_sizes_consumes_both() {
    all_fixes();
    let b = chamfered_pocket(&[([200.0, 30.0, 30.0], 5.0), ([200.0, 270.0, 30.0], 10.0)]);
    moved_to(
        &b,
        &[[200.0, 150.0, 30.0]],
        20.0,
        RAISED_POCKET,
        [11, 24, 16],
    );
}

/// A block 30 x 20 x 20 with its four top edges chamfered 5 and its top lowered 10: the
/// chamfers lie between the top and z = 15, above the lowered top at z = 10, so the move
/// cuts them away and the block is the plain one 30 x 20 x 10, V = 6000, with 6 faces,
/// 12 edges and 8 vertices.
#[test]
fn a_block_top_lowered_past_its_chamfers_cuts_them_away() {
    all_fixes();
    let b = make_box([0.0; 3], [30.0, 20.0, 20.0]).unwrap();
    let rims = [
        [15.0, 0.0, 20.0],
        [15.0, 20.0, 20.0],
        [0.0, 10.0, 20.0],
        [30.0, 10.0, 20.0],
    ];
    let picked: Vec<usize> = rims.iter().map(|&p| edge_at(&b, p)).collect();
    blend(&b, Blend::Chamfer, &picked, &[5.0; 4], &[], Corners::Filled).unwrap();
    moved_to(&b, &[[15.0, 10.0, 20.0]], -10.0, 6000.0, [6, 12, 8]);
}

/// The block 30 x 20 x 20 with its half x < 15 cut down to z = 10, and the lower top raised
/// 15, past the upper top at z = 20. The step wall between them reaches the upper top's
/// plane, a face that stays: that is not a face closing on the way, and moving to it first
/// would merge the moved top with the upper top and carry both on. Raised, the lower half
/// stands 25 high beside the upper half's 20, V = 15 20 25 + 15 20 20 = 13500, with the
/// step's 8 faces, 18 edges and 12 vertices; refused, the call returns an error. Never
/// another body.
#[test]
fn a_step_raised_past_its_upper_top_never_carries_the_upper_top() {
    all_fixes();
    let b = crate::boolean::boolean(
        make_box([0.0; 3], [30.0, 20.0, 20.0]).unwrap(),
        make_box([-1.0, -1.0, 10.0], [16.0, 22.0, 20.0]).unwrap(),
        crate::BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let o = order(&b);
    let lower = through(&b, &o, [7.0, 10.0, 10.0]);
    if offset_faces(&b, &o, &[lower], 15.0).is_ok() {
        let measured = volume(&b);
        assert!(rel(measured, 13500.0) < 1e-9, "{measured} vs 13500");
        assert_eq!(b.counts().unwrap(), [8, 18, 12]);
    }
}

/// The chamfered pocket's floor raised 130, past its chamfers and past the block's top at
/// z = 150: once the chamfers are consumed the walls reach the top, a face that stays, so
/// the rest of the move is one step. Built, the pocket is filled and its floor stands 10
/// above the top: V = 400 300 150 + 340 240 10 = 18816000, with 11 faces (the block's 6, its
/// top holding the raised part's foot as its inner loop, the part's 4 walls and top), 24
/// edges and 16 vertices; refused, the call returns an error. Never another body.
#[test]
fn a_pocket_floor_raised_past_its_chamfers_and_its_rim_never_carries_the_top() {
    all_fixes();
    let b = chamfered_pocket(&[
        ([200.0, 30.0, 30.0], 10.0),
        ([200.0, 270.0, 30.0], 10.0),
        ([30.0, 150.0, 30.0], 10.0),
        ([370.0, 150.0, 30.0], 10.0),
    ]);
    let o = order(&b);
    let floor = through(&b, &o, [200.0, 150.0, 30.0]);
    if offset_faces(&b, &o, &[floor], 130.0).is_ok() {
        let measured = volume(&b);
        let v = 400.0 * 300.0 * 150.0 + 340.0 * 240.0 * 10.0;
        assert!(rel(measured, v) < 1e-9, "{measured} vs {v}");
        assert_eq!(b.counts().unwrap(), [11, 24, 16]);
    }
}

/// The chamfered pocket in a block whose strip x < 15 is cut down to z = 140, and the
/// pocket's floor and the strip's top raised 15 together. The chamfers close at a raise of
/// 10, where the strip's top reaches the upper top at z = 150, a face that stays: moved
/// there first, the strip's top would merge with the upper top and carry it on. Built,
/// the floor is at z = 45 and the strip stands 5 above the upper top, which stays at
/// z = 150: V = 385 300 150 + 15 300 155 - 340 240 105 = 9454500, with the step's 8 faces,
/// 18 edges and 12 vertices and the plain pocket's 5 faces, 12 edges and 8 vertices;
/// refused, the call returns an error. Never another body.
#[test]
fn a_pocket_floor_and_a_step_raised_together_never_carry_the_upper_top() {
    all_fixes();
    let stepped = crate::boolean::boolean(
        make_box([0.0; 3], [400.0, 300.0, 150.0]).unwrap(),
        make_box([-1.0, -1.0, 140.0], [16.0, 302.0, 20.0]).unwrap(),
        crate::BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let b = crate::boolean::boolean(
        stepped,
        make_box([30.0, 30.0, 30.0], [340.0, 240.0, 200.0]).unwrap(),
        crate::BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let floor_edges = [
        [200.0, 30.0, 30.0],
        [200.0, 270.0, 30.0],
        [30.0, 150.0, 30.0],
        [370.0, 150.0, 30.0],
    ];
    let picked: Vec<usize> = floor_edges.iter().map(|&p| edge_at(&b, p)).collect();
    blend(
        &b,
        Blend::Chamfer,
        &picked,
        &[10.0; 4],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let o = order(&b);
    let mut faces = vec![
        through(&b, &o, [200.0, 150.0, 30.0]),
        through(&b, &o, [7.0, 150.0, 140.0]),
    ];
    faces.sort_unstable();
    if offset_faces(&b, &o, &faces, 15.0).is_ok() {
        let measured = volume(&b);
        let v = 385.0 * 300.0 * 150.0 + 15.0 * 300.0 * 155.0 - 340.0 * 240.0 * 105.0;
        assert!(rel(measured, v) < 1e-9, "{measured} vs {v}");
        assert_eq!(b.counts().unwrap(), [13, 30, 20]);
    }
}

/// The four chamfers of 10 with the floor raised 6, short of where they close: each keeps
/// legs of t = 4 from z = 36 up to the wall at z = 40, mitred at the corners. A mitred ring
/// of one cross-section is its area times the path of the section's centroid, here t / 3
/// from the walls: (t² / 2)(2 (340 + 240) - 8 t / 3) = 9194.667 on the pocket of floor
/// z = 36, V = 400 300 150 - 340 240 114 + 9194.667 = 8706794.667. The chamfered pocket's
/// 15 faces, 32 edges and 20 vertices stay.
#[test]
fn a_pocket_floor_raised_short_of_its_chamfers_keeps_them_shorter() {
    all_fixes();
    let b = chamfered_pocket(&[
        ([200.0, 30.0, 30.0], 10.0),
        ([200.0, 270.0, 30.0], 10.0),
        ([30.0, 150.0, 30.0], 10.0),
        ([370.0, 150.0, 30.0], 10.0),
    ]);
    let t = 4.0;
    let ring = t * t / 2.0 * (2.0 * (340.0 + 240.0) - 8.0 * t / 3.0);
    let v = 400.0 * 300.0 * 150.0 - 340.0 * 240.0 * 114.0 + ring;
    moved_to(&b, &[[200.0, 150.0, 30.0]], 6.0, v, [15, 32, 20]);
}

/// A sphere r 50's cap above z = 20 moved out 4: the sphere r 54 beside the sphere r 50
/// never meets it, and the cone of normals through the cap's rim closes the step. The
/// added shell sector is (2 pi / 3)(54³ - 50³)(1 - 20 / 50), so
/// V = (4 pi / 3) 50³ + (2 pi / 3)(54³ - 50³) 0.6 = 564394.241. The split leaves the rim as
/// two edges, and each closes with a face of that cone: 4 faces, 8 edges (the rim's two on
/// each sphere, two lines between the cone's faces, a seam on each sphere), 6 vertices.
#[test]
fn a_spheres_cap_moves_out_over_a_step() {
    all_fixes();
    let b = split_at_height(
        &make_sphere([0.0; 3], 50.0).unwrap(),
        [0.0, 0.0, 50.0],
        20.0,
    );
    let v = 4.0 * PI / 3.0 * 125_000.0 + 2.0 * PI / 3.0 * (157_464.0 - 125_000.0) * 0.6;
    moved_to(&b, &[[0.0, 0.0, 50.0]], 4.0, v, [4, 8, 6]);
}

/// A sphere r 50 with its top cut off at z = 30: the flat cap, a disc of r 40, meets the
/// sphere at an angle along its rim, and the sphere's top is 20 above it.
fn cut_ball() -> Body {
    let ball = make_sphere([0.0; 3], 50.0).unwrap();
    let above = make_box([-60.0, -60.0, 30.0], [120.0, 120.0, 40.0]).unwrap();
    crate::boolean::boolean(ball, above, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// The cut ball's cap moved out 10, to z = 40, still meets the sphere: the ball below
/// z = 40, V = pi (R + h)² (2R - h) / 3 = pi 90² 60 / 3.
#[test]
fn a_cut_balls_cap_moves_out_within_the_sphere() {
    all_fixes();
    let b = cut_ball();
    let o = order(&b);
    offset_faces(&b, &o, &[through(&b, &o, [0.0, 0.0, 30.0])], 10.0).unwrap();
    let expected = PI * 8100.0 * 60.0 / 3.0;
    assert!(rel(volume(&b), expected) < 1e-9, "{}", volume(&b));
}

/// The cut ball's cap moved out 25, to z = 55, past the sphere's top at z = 50: the sphere
/// beside it can't be extended to meet it, so the move is refused before anything changes,
/// naming the cap and how far it could move, 20 (#18564). It was refused late, as a body
/// that is not a manifold solid (or, hollowed, as a move that moved no face).
#[test]
fn a_cut_balls_cap_moved_past_the_sphere_is_refused_with_the_room() {
    all_fixes();
    let b = cut_ball();
    let o = order(&b);
    let cap = through(&b, &o, [0.0, 0.0, 30.0]);
    let before = volume(&b);
    match offset_faces(&b, &o, &[cap], 25.0) {
        Err(Error::OffsetRefused {
            face,
            why: crate::OffsetRefusal::PastSide { largest },
        }) => {
            assert_eq!(face, Some(cap));
            assert!((largest - 20.0).abs() < 1e-9, "{largest}");
        }
        other => panic!("{other:?}"),
    }
    assert!(rel(volume(&b), before) < 1e-12);
}

/// A cone r 25 to 10 over 50 with a notch r 1.2 in its top rim, its axis 10 from the cone's, at
/// `at`. The top plane cuts both in circles, which part where 25 - 0.3 z = 10 - 1.2, at z = 54: the
/// top rises by less than 4, and a move of 4 or more is refused naming the 4 (solidcraft#29693).
/// Moved down into the same cone upside down, where the notch is at the wide end (r 25, the notch's
/// axis 25 out), the circles part where 10 + 0.3 z = 25 - 1.2, 4 below the top.
#[test]
fn a_cones_top_moved_past_its_rim_notch_is_refused_with_the_room() {
    all_fixes();
    for at in [[0.0, 0.0, 0.0], [300.0, -120.0, 45.0]] {
        for (base, top, way) in [(25.0, 10.0, 1.0), (10.0, 25.0, -1.0)] {
            let [x, y, z] = at;
            let cone = crate::make_cone(at, base, top, 50.0).unwrap();
            let notch = make_cylinder([x, y + top, z + 40.0], 1.2, 10.0).unwrap();
            let b = crate::boolean::boolean(cone, notch, crate::BooleanOp::Subtract)
                .unwrap()
                .unwrap();
            let o = order(&b);
            let face = through(&b, &o, [x, y, z + 50.0]);
            for d in [4.0, 4.001, 8.0] {
                match offset_faces(&b, &o, &[face], way * d) {
                    Err(Error::OffsetRefused {
                        face: named,
                        why: crate::OffsetRefusal::PastSide { largest },
                    }) => {
                        assert_eq!(named, Some(face));
                        assert!((largest - 4.0).abs() < 1e-9, "{largest}");
                    }
                    other => panic!("{at:?}, top {top}, {d}: {other:?}"),
                }
            }
        }
    }
}

/// A ball r 10 at the origin less x < 0: its flat face is the disc x = 0. `make_sphere` puts the
/// poles at +-z, so the flat face's rim is a great circle through both poles; `poles_on_rim`
/// false turns the sphere first so its poles are at +-x and the rim is its equator.
fn half_ball(poles_on_rim: bool) -> Body {
    let ball = make_sphere([0.0; 3], 10.0).unwrap();
    if !poles_on_rim {
        // z goes to x, x to -z: a rotation (determinant +1) about y
        ball.transform(&[
            [0.0, 0.0, -1.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
        .unwrap();
    }
    let left = make_box([-11.0, -11.0, -11.0], [11.0, 22.0, 22.0]).unwrap();
    crate::boolean::boolean(ball, left, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// The half ball's flat face moved out 0.5 is the ball cut at x = -0.5, whichever way its poles
/// lie: a cap of height h = 10.5, V = pi h² (3R - h) / 3 = pi 110.25 19.5 / 3. With the poles on
/// the rim the move was refused as an edge vanishing (tangency-labs/solidcore#3478), though the
/// rim only grows to the circle of radius sqrt(99.75).
#[test]
fn a_half_balls_flat_face_moves_out_with_its_poles_on_the_rim() {
    all_fixes();
    let expected = PI * 110.25 * 19.5 / 3.0;
    for poles_on_rim in [false, true] {
        let b = half_ball(poles_on_rim);
        let o = order(&b);
        let flat = through(&b, &o, [0.0, 1.0, 1.0]);
        let [faces, ..] = b.counts().unwrap();
        offset_faces(&b, &o, &[flat], 0.5)
            .unwrap_or_else(|e| panic!("poles on the rim {poles_on_rim}: {e:?}"));
        // the move keeps every face, and the result is one closed surface without a handle:
        // V - E + F = 2
        let [f, e, v] = b.counts().unwrap();
        assert_eq!(f, faces, "poles on the rim {poles_on_rim}");
        assert_eq!(v + f, e + 2, "poles on the rim {poles_on_rim}: {f} {e} {v}");
        // the flat face is the disc at x = -0.5
        let o = order(&b);
        face(&b, &o, |bx| {
            (bx.min().x + 0.5).abs() < 1e-9 && (bx.max().x + 0.5).abs() < 1e-9
        });
        let measured = volume(&b);
        assert!(
            rel(measured, expected) < 1e-9,
            "poles on the rim {poles_on_rim}: {measured} vs {expected}"
        );
        assert!(b.is_manifold_solid().unwrap());
        b.check_solid().unwrap();
        let report = b.check(crate::CheckLevel::All).unwrap();
        assert_eq!(report.failures, 0, "{}", report.text);
    }
}

/// The upper half of a frustum's side (r 50 at z = 0 to r 30 at z = 100, split at z = 50)
/// moved out 4: the cone 4 out beside the cone it came from never meets it, and the cone of
/// normals through the split circle closes the step. In a half-plane through the axis the
/// added region is A = (40, 50), B = A + 4 n, C = (30 + 4 √1.04, 100), D = (30, 100),
/// n = (1, 0.2) / √1.04 the side's normal, and V = 4900 pi 100 / 3 + 2 pi ∫∫ r dr dz over
/// it. Its faces, edges and vertices are the cylinder's.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn half_a_cones_side_moves_out_over_a_step() {
    all_fixes();
    let b = split_at_height(
        &crate::make_cone([0.0; 3], 50.0, 30.0, 100.0).unwrap(),
        [45.0, 0.0, 25.0],
        50.0,
    );
    let w = 1.04_f64.sqrt();
    let region = [
        (40.0, 50.0),
        (40.0 + 4.0 / w, 50.0 + 0.8 / w),
        (30.0 + 4.0 * w, 100.0),
        (30.0, 100.0),
    ];
    // ∫∫ r dr dz over the polygon, by Green's theorem
    let moment: f64 = (0..4)
        .map(|i| {
            let ((r0, z0), (r1, z1)) = (region[i], region[(i + 1) % 4]);
            (r0 + r1) * (r0 * z1 - r1 * z0) / 6.0
        })
        .sum();
    let v = PI * 4900.0 * 100.0 / 3.0 + 2.0 * PI * moment.abs();
    moved_to(&b, &[[35.0, 0.0, 75.0]], 4.0, v, [5, 7, 4]);
}

/// A cylinder's side (r 50, z 0 to 100) split along its rulings by the plane x = 0, with the
/// half at x > 0 moved out 4. At each end of a ruling a cap, the cylinder r 54 and the
/// cylinder r 50 meet in no one point; the caps run on to the moved half, and a strip of the
/// plane x = 0 closes each step. V = 2500 pi 100 + (pi / 2)(54² - 50²) 100. The side's seam
/// at x = 50 splits the moved half in two: 7 faces (two caps, the kept half, two moved
/// quarters, two strips), 15 edges (five on each cap, five up the side), 10 vertices.
#[test]
fn half_a_cylinders_side_split_along_its_rulings_moves_out_over_steps() {
    all_fixes();
    let b = split_by_plane(
        &make_cylinder([0.0; 3], 50.0, 100.0).unwrap(),
        [0.0, 50.0, 50.0],
        ([0.0; 3], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
    );
    let v = PI * 2500.0 * 100.0 + PI / 2.0 * (54.0 * 54.0 - 2500.0) * 100.0;
    // on either side of the side's seam, at x = 50
    let half = [[30.0, 40.0, 50.0], [30.0, -40.0, 50.0]];
    moved_to(&b, &half, 4.0, v, [7, 15, 10]);
}

/// The upper half of that cylinder's side (split at z = 50) moved in 4: the cylinder r 46
/// inside the cylinder r 50, the annulus at z = 50 facing up.
/// V = 2500 pi 100 - (50² - 46²) pi 50, with the outward move's 5 faces, 7 edges, 4 vertices.
#[test]
fn half_a_cylinders_side_moves_in_under_a_step() {
    all_fixes();
    let b = split_at_height(
        &make_cylinder([0.0; 3], 50.0, 100.0).unwrap(),
        [50.0, 0.0, 25.0],
        50.0,
    );
    let v = PI * 2500.0 * 100.0 - PI * (2500.0 - 46.0 * 46.0) * 50.0;
    moved_to(&b, &[[50.0, 0.0, 75.0]], -4.0, v, [5, 7, 4]);
}

/// A block 100 x 60 x 40 whose four top edges are rounded 28: the rounds' axes lie at
/// z = 12, the top is left 44 x 4, and two rounds meet along a quarter ellipse from a corner
/// of the top to a corner of the sides at z = 12.
fn block_with_four_top_rounds() -> Body {
    let b = make_box([-50.0, -30.0, 0.0], [100.0, 60.0, 40.0]).unwrap();
    let edges = [
        edge_at(&b, [-50.0, 0.0, 40.0]),
        edge_at(&b, [0.0, -30.0, 40.0]),
        edge_at(&b, [50.0, 0.0, 40.0]),
        edge_at(&b, [0.0, 30.0, 40.0]),
    ];
    blend(&b, Blend::Round, &edges, &[28.0; 4], &[], Corners::Filled).unwrap();
    b
}

/// The volume of [`block_with_four_top_rounds`] with the round along y = -30 of radius `r`
/// in place of 28, tangent to the top and to the side: at height z the body is the
/// rectangle |x| <= X, -Ym <= y <= Yp, with X = 50 and Yp = 30 up to z = 12 and
/// 22 + s, 2 + s above it (s = sqrt(28² - (z - 12)²), the three rounds of 28), and Ym = 30
/// up to z = 40 - r and 30 - r + sqrt(r² - (z - 40 + r)²) above it (the round of `r`). The
/// integral of 2 X (Yp + Ym) over the three stretches of z the two heights 12 and 40 - r cut.
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn four_rounds_volume(r: f64) -> f64 {
    let section = |z: f64| {
        let s = (784.0 - (z - 12.0) * (z - 12.0)).max(0.0).sqrt();
        let (x, yp) = if z <= 12.0 {
            (50.0, 30.0)
        } else {
            (22.0 + s, 2.0 + s)
        };
        let ym = if z <= 40.0 - r {
            30.0
        } else {
            30.0 - r + (r * r - (z - 40.0 + r) * (z - 40.0 + r)).max(0.0).sqrt()
        };
        2.0 * x * (yp + ym)
    };
    let (low, high) = (12.0_f64.min(40.0 - r), 12.0_f64.max(40.0 - r));
    integral(0.0, low, section) + integral(low, high, section) + integral(high, 40.0, section)
}

/// Offset Face on a round changes its radius and keeps it tangent (solidcraft#23043), the
/// face moving the way it is dragged: a round on a convex edge goes back at r - d. The round
/// along y = -30 of [`block_with_four_top_rounds`], radius 28, moved by -2 (into the body)
/// becomes the round of radius 30 between the same top and side, and by +2 (out of it) the
/// round of radius 26; its axis moves with the radius, and its middle (sqrt 2 - 1) d along
/// its outward normal, with the move. Volumes: [`four_rounds_volume`].
///
/// The body keeps its 10 faces. With radius 26 the round leaves the side at z = 14, above
/// the rounds beside it (z = 12), so on each end the side y = -30 meets the round beside
/// it along a short arc from z = 12 to z = 14: 2 edges and 2 vertices more than the 20 and
/// 12. With radius 30 it leaves the side at z = 10, below them, and it is the side x = +-50
/// that meets the moved round along a short arc: 2 and 2 more again.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle and face pick, not ops geometry
fn a_picked_round_changes_its_radius_with_the_move_and_stays_tangent() {
    all_fixes();
    let on_round = 28.0 * det::sin(PI / 4.0);
    let at = [0.0, -2.0 - on_round, 12.0 + on_round];
    let b = block_with_four_top_rounds();
    assert!(rel(volume(&b), four_rounds_volume(28.0)) < 1e-9);
    assert_eq!(b.counts().unwrap(), [10, 20, 12]);
    moved_to(&b, &[at], -2.0, four_rounds_volume(30.0), [10, 22, 14]);
    let b = block_with_four_top_rounds();
    moved_to(&b, &[at], 2.0, four_rounds_volume(26.0), [10, 22, 14]);
}

/// [`a_picked_round_changes_its_radius_with_the_move_and_stays_tangent`] on the body read back
/// from its record, as an application holds it (its straight edges lines by definition, its
/// tolerance the record's): the same two bodies.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle and face pick, not ops geometry
fn a_picked_round_on_a_body_read_from_its_record_changes_its_radius_the_same() {
    all_fixes();
    let on_round = 28.0 * det::sin(PI / 4.0);
    let at = [0.0, -2.0 - on_round, 12.0 + on_round];
    let (record, _) = block_with_four_top_rounds().to_record().unwrap();
    for (d, r) in [(-2.0, 30.0), (2.0, 26.0)] {
        let (b, _) = Body::from_record(&record, true).unwrap();
        moved_to(&b, &[at], d, four_rounds_volume(r), [10, 22, 14]);
    }
}

/// An L-shaped prism along x, 100 long: the block 100 x 60 x 40 less the corner y > 30,
/// z > 20, its concave edge (y = 30, z = 20) filleted 10. The fillet's axis is the line
/// y = 40, z = 30; it ends square on the two L-shaped ends. Counts: the prism's 8 faces,
/// 18 edges and 12 vertices, with the fillet face for the concave edge, its two rails and
/// an arc on each end in place of that edge, and each end's corner vertex two: 9, 21, 14.
fn l_prism_with_a_concave_fillet() -> Body {
    let block = make_box([0.0; 3], [100.0, 60.0, 40.0]).unwrap();
    let corner = make_box([-1.0, 30.0, 20.0], [102.0, 31.0, 21.0]).unwrap();
    let b = crate::boolean::boolean(block, corner, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let edge = edge_at(&b, [50.0, 30.0, 20.0]);
    blend(&b, Blend::Round, &[edge], &[10.0], &[], Corners::Filled).unwrap();
    b
}

/// The volume of [`l_prism_with_a_concave_fillet`] with length `length` and the fillet of
/// radius `r`: the L's section, 60 x 40 less 30 x 20, plus the fillet's, the r x r square in
/// the corner less its quarter disc.
fn l_prism_volume(length: f64, r: f64) -> f64 {
    length * (60.0 * 40.0 - 30.0 * 20.0 + (1.0 - PI / 4.0) * r * r)
}

/// A point in the middle of the fillet of [`l_prism_with_a_concave_fillet`], 10 from its
/// axis towards the concave edge.
#[allow(clippy::disallowed_methods)] // a face pick, not ops geometry
fn on_the_concave_fillet() -> [f64; 3] {
    let s = 10.0 * det::sin(PI / 4.0);
    [50.0, 40.0 - s, 30.0 - s]
}

/// A picked fillet in a concave edge changes its radius with the move too, `r + d`: its
/// outward normals point at its axis, and its middle moves (sqrt 2 - 1) d along them.
/// [`l_prism_with_a_concave_fillet`] (radius 10) by +2 (out of the body) becomes the fillet
/// of radius 12 between the same two faces, by -2 the fillet of radius 8; the body keeps its
/// 9 faces, 21 edges and 14 vertices. Volumes: [`l_prism_volume`].
#[test]
fn a_picked_concave_fillet_changes_its_radius_with_the_move_and_stays_tangent() {
    all_fixes();
    let b = l_prism_with_a_concave_fillet();
    assert!(rel(volume(&b), l_prism_volume(100.0, 10.0)) < 1e-9);
    assert_eq!(b.counts().unwrap(), [9, 21, 14]);
    for (d, r) in [(2.0, 12.0), (-2.0, 8.0)] {
        let b = l_prism_with_a_concave_fillet();
        moved_to(
            &b,
            &[on_the_concave_fillet()],
            d,
            l_prism_volume(100.0, r),
            [9, 21, 14],
        );
    }
}

/// A pick of a round and a plane: the plane moves and the round changes its radius. The
/// fillet of [`l_prism_with_a_concave_fillet`] and the end x = 100 it ends on, by +2: the
/// prism is 102 long and the fillet, which runs on along the moved end, has radius 12. The
/// same 9 faces, 21 edges and 14 vertices.
#[test]
fn a_picked_fillet_and_the_end_it_ends_on_move_together() {
    all_fixes();
    let b = l_prism_with_a_concave_fillet();
    let end = [100.0, 10.0, 10.0];
    moved_to(
        &b,
        &[on_the_concave_fillet(), end],
        2.0,
        l_prism_volume(102.0, 12.0),
        [9, 21, 14],
    );
}

/// A round picked with both faces it rolls on moves as a face, as an outside Shell moves
/// every wall: the three offsets are tangent again, the fillet's on its own axis. The fillet
/// of [`l_prism_with_a_concave_fillet`] (radius 10, axis y = 40, z = 30), the step z = 20 and
/// the wall y = 30, by +2: the step at z = 22, the wall at y = 32 and the fillet of radius
/// 10 - 2 = 8 about the same axis. The section is 60 x 40 less 28 x 18, plus the fillet's
/// (1 - pi/4) 8², along 100; the same 9 faces, 21 edges and 14 vertices.
#[test]
fn a_picked_fillet_moves_with_both_faces_it_rolls_on_about_its_own_axis() {
    all_fixes();
    let b = l_prism_with_a_concave_fillet();
    let (step, wall) = ([50.0, 50.0, 20.0], [50.0, 30.0, 35.0]);
    moved_to(
        &b,
        &[on_the_concave_fillet(), step, wall],
        2.0,
        100.0 * (60.0 * 40.0 - 28.0 * 18.0 + (1.0 - PI / 4.0) * 8.0 * 8.0),
        [9, 21, 14],
    );
}

/// A picked round whose new radius would be zero is refused as an offset that collapses,
/// naming the face, the distance and the radius it reaches: the fillet of
/// [`l_prism_with_a_concave_fillet`] (radius 10) by -10 (into the body) has the radius
/// 10 + (-10) = 0, and the body is left as it was.
#[test]
fn a_picked_fillet_moved_by_its_radius_is_refused() {
    all_fixes();
    let b = l_prism_with_a_concave_fillet();
    let o = order(&b);
    let f = through(&b, &o, on_the_concave_fillet());
    match offset_faces(&b, &o, &[f], -10.0) {
        Err(Error::OffsetRefused {
            face: Some(named),
            why: crate::OffsetRefusal::Collapses { distance, radius },
        }) => {
            assert_eq!(named, f);
            assert_eq!(distance, -10.0);
            assert!((radius - 10.0).abs() < 1e-9, "{radius}");
        }
        other => panic!("{other:?}"),
    }
    assert!(rel(volume(&b), l_prism_volume(100.0, 10.0)) < 1e-9);
    assert_eq!(b.counts().unwrap(), [9, 21, 14]);
}

/// [`l_prism_with_a_concave_fillet`] with its top edge at y = 0 (between the top z = 40 and
/// the side y = 0) rounded 4, and a pad 20 x 9, 5 high (x 40 to 60, y 1 to 10, z 40 to 45)
/// standing on the top across the round's contact line y = 4, its underside overhanging the
/// round from y = 1 to 4. Counts: the L-prism's 9, 21, 14 with the round (a face, two rails
/// and an arc on each end for the edge, each end's corner vertex two: 10, 24, 16); the pad
/// adds its top, its four walls and its underside, 6 faces, and 10 vertices (4 on its top, 2
/// at the underside's outer corners, 2 where its walls x = 40, 60 meet the top at y = 10 and
/// 2 where they cut the contact line), so 16 faces, 26 vertices and, by Euler's formula for
/// faces that are discs, 26 + 16 - 2 = 40 edges.
fn l_prism_with_a_pad_on_its_top_round() -> Body {
    let b = l_prism_with_a_concave_fillet();
    let edge = edge_at(&b, [50.0, 0.0, 40.0]);
    blend(&b, Blend::Round, &[edge], &[4.0], &[], Corners::Filled).unwrap();
    let pad = make_box([40.0, 1.0, 40.0], [20.0, 9.0, 5.0]).unwrap();
    crate::boolean::boolean(b, pad, crate::BooleanOp::Union)
        .unwrap()
        .unwrap()
}

/// A pick of a round beside a moved face that a pad stands on: the pad comes off before the
/// top's round follows the top and goes back on after, as without a picked round, and the
/// picked fillet changes its radius. [`l_prism_with_a_pad_on_its_top_round`], its top and
/// its fillet (radius 10) by +2: the top at z = 42 with the round of 4 along y = 0, the pad
/// standing on z = 42 with its top where it was, 3 high, and the fillet of radius 12. Its
/// section is 60 x 42 less 30 x 22, plus the fillet's (1 - pi/4) 12², less the round's
/// (1 - pi/4) 4², along 100; the pad adds 20 x 9 x 3. The same 16 faces, 40 edges and 26
/// vertices.
#[test]
fn a_picked_fillet_moves_with_a_top_a_pad_stands_on_over_its_round() {
    all_fixes();
    let top = [20.0, 20.0, 40.0];
    let before =
        100.0 * (60.0 * 40.0 - 30.0 * 20.0 + (1.0 - PI / 4.0) * (100.0 - 16.0)) + 20.0 * 9.0 * 5.0;
    let b = l_prism_with_a_pad_on_its_top_round();
    assert!(rel(volume(&b), before) < 1e-9, "{} vs {before}", volume(&b));
    assert_eq!(b.counts().unwrap(), [16, 40, 26]);
    let after =
        100.0 * (60.0 * 42.0 - 30.0 * 22.0 + (1.0 - PI / 4.0) * (144.0 - 16.0)) + 20.0 * 9.0 * 3.0;
    moved_to(
        &b,
        &[top, on_the_concave_fillet()],
        2.0,
        after,
        [16, 40, 26],
    );
}

/// A picked blend that is no clean round moves as a face, as it did before rounds were
/// recognised (solidcraft#23043): Offset Face refuses no face it moved before. The step
/// z = 20 of [`l_prism_with_a_concave_fillet`] split by the plane x = 50 leaves the fillet's
/// contact line on it in two pieces on two faces, so the fillet cannot be taken off and put
/// back. Picked alone and moved +2, its face goes onto its offset surface, the cylinder of
/// radius 8 about the same axis y = 40, z = 30, 2 short of the wall y = 30 and of the step,
/// and walls on the planes z = 30 (y 30 to 32) and y = 40 (z 20 to 22) close the gaps. In
/// the square y 30 to 40, z 20 to 30 the body then lacks the quarter disc of radius 8 about
/// the axis, where it lacked the one of 10: the section is the L's 1 800 plus 100 - 16 pi,
/// along 100. Counts: the split prism has 10 faces, 24 edges (the split's edge on the step
/// and the two edges it cuts in two) and 16 vertices; the wall's gap is closed by one face,
/// with an edge to the moved fillet and one on each end (2 vertices), and the step's by one
/// face for each piece of the contact line, each with an edge to the moved fillet and one on
/// its end of the prism, and an edge between the two at x = 50 (3 vertices): 13, 32, 21.
#[test]
fn a_picked_blend_that_cannot_be_put_back_moves_as_a_face() {
    all_fixes();
    let b = l_prism_with_a_concave_fillet();
    let plane = ([50.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    let b = split_by_plane(&b, [50.0, 50.0, 20.0], plane);
    assert!(rel(volume(&b), l_prism_volume(100.0, 10.0)) < 1e-9);
    assert_eq!(b.counts().unwrap(), [10, 24, 16]);
    let section = 60.0 * 40.0 - 30.0 * 20.0 + 100.0 - 16.0 * PI;
    moved_to(
        &b,
        &[on_the_concave_fillet()],
        2.0,
        100.0 * section,
        [13, 32, 21],
    );
}

/// A cylinder's side split along its rulings (a round stored as two halves, the half at
/// x > 0 in two by the seam) moved out 4 whole: one cylinder r 54, V = 2916 pi 100, with
/// the split's 5 faces, 9 edges (three arcs on each cap, three rulings), 6 vertices.
#[test]
fn a_cylinders_side_split_along_its_rulings_moves_out_as_one() {
    all_fixes();
    let b = split_by_plane(
        &make_cylinder([0.0; 3], 50.0, 100.0).unwrap(),
        [0.0, 50.0, 50.0],
        ([0.0; 3], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
    );
    let all = [[-50.0, 0.0, 50.0], [30.0, 40.0, 50.0], [30.0, -40.0, 50.0]];
    moved_to(&b, &all, 4.0, PI * 2916.0 * 100.0, [5, 9, 6]);
}

/// Pieces of split cylinders and cones given surfaces a few roundings off the kept piece's
/// axis or slope, or a real angle off it (#13722), and three cylinder faces at a corner.
mod near_parallel {
    use super::*;
    use crate::session::with_body;
    use solidcore::geom::axis2_placement::Axis2Placement;
    use solidcore::offset::draft::Draft;
    use solidcore::offset::offset_executive::p2::local_operation_simple;
    use solidcore::surface::implicit::AnalyticSupport;
    use solidcore::surface::surface::{Surface, SurfaceKind};
    use solidcore::{FaceId, Vec3};

    /// The faces of `b` through `points` (each once) given, by the kernel's local operation, the
    /// surface `given` makes for each: the body after it, or the kernel's refusal (the body then
    /// as it came in).
    fn given_surfaces(
        b: &Body,
        points: &[[f64; 3]],
        given: &dyn Fn(&mut Kernel, &solidcore::Brep, FaceId) -> Surface,
    ) -> solidcore::Result<()> {
        let o = order(b);
        let mut faces: Vec<FaceId> = points.iter().map(|&p| o.faces[through(b, &o, p)]).collect();
        faces.sort_unstable();
        faces.dedup();
        let mut refusal = None;
        with_body("LocalOperation", b, |k, brep| {
            let surfaces = faces.iter().map(|&f| given(k, brep, f)).collect();
            if let Err(e) = local_operation_simple(k, brep, &faces, surfaces) {
                refusal = Some(e);
            }
            Ok(refusal.is_none())
        })
        .unwrap();
        refusal.map_or(Ok(()), Err)
    }

    /// `b` one closed, sound solid of `expected` volume, with `counts` faces, edges and vertices.
    fn sound(b: &Body, expected: f64, counts: [usize; 3]) {
        let measured = volume(b);
        assert!(rel(measured, expected) < 1e-9, "{measured} vs {expected}");
        assert_eq!(b.counts().unwrap(), counts);
        assert!(b.is_manifold_solid().unwrap());
        b.check_solid().unwrap();
        let report = b.check(crate::CheckLevel::All).unwrap();
        assert_eq!(report.failures, 0, "{}", report.text);
    }

    /// A cylinder's or cone's axis, the radius at its origin and its semi-angle in degrees.
    #[allow(clippy::disallowed_methods)] // reads the premise back, not ops geometry
    fn support(s: &Surface) -> (Vec3, f64, f64) {
        let axis = |p: &Axis2Placement| p.x_axis().cross(p.y_axis());
        match AnalyticSupport::of(s) {
            Some(AnalyticSupport::Cylinder { placement, radius }) => {
                (axis(&placement), radius, 0.0)
            }
            Some(AnalyticSupport::Cone {
                placement,
                base_radius,
                semi_angle_deg,
            }) => (axis(&placement), base_radius, semi_angle_deg),
            other => panic!("not a cylinder or a cone: {other:?}"),
        }
    }

    /// The surface of face `f` of `b`, a cylinder or cone, moved out 4 along its normals (its
    /// offset, the parameters kept), then turned about the axis along (1, 2, 0) through (0, 0, z) by
    /// each (angle, z) of `turns` (radians) and drafted about its circle at z = 50 by each of `drafts` (radians),
    /// its NURBS form with it: turned and drafted there and back, an offset computed apart from
    /// the surface it moves off, its axis or slope a few roundings off.
    #[allow(clippy::disallowed_methods)] // the test input's turn, not ops geometry
    fn moved_out(
        k: &Kernel,
        b: &solidcore::Brep,
        f: FaceId,
        turns: &[(f64, f64)],
        drafts: &[f64],
    ) -> Surface {
        let own = b.face(f).unwrap().surface.as_ref().unwrap();
        let (axis, radius, semi) = support(own);
        let offset = |d: f64| own.create_offset_surface(k, d, 1e-9).unwrap().unwrap();
        let mut moved = offset(4.0);
        // out: the larger radius at the origin
        if support(&moved).1 < radius {
            moved = offset(-4.0);
        }
        for &(turn, z) in turns {
            let mut turned = Axis2Placement::IDENTITY;
            turned.rotate_about_axis_at_point(
                turn,
                Vec3::new(0.0, 0.0, z),
                Vec3::new(1.0, 2.0, 0.0),
            );
            moved.transform(k, &turned, None).unwrap();
        }
        for &angle in drafts {
            let draft = Draft::new(Vec3::new(0.0, 0.0, 50.0), Vec3::Z, Vec3::Z, angle).unwrap();
            let SurfaceKind::Cone(cone) = moved.kind() else {
                panic!("not a cone");
            };
            moved = Surface::from(cone.drafted_about_plane(k, true, &draft).unwrap().unwrap());
        }
        // the premise: the axis or the slope is not the kept surface's
        let (moved_axis, _, moved_semi) = support(&moved);
        assert!(
            moved_axis != axis || moved_semi.to_bits() != semi.to_bits(),
            "{moved_axis:?} {moved_semi}"
        );
        moved
    }

    /// SolidCraft's `cyl_half_band` (#13722): the upper half of a cylinder's side (r 50, z 0 to
    /// 100, split at z = 50) given its offset r 54 turned 3e-16 radians about an axis along
    /// (1, 2, 0) through (0, 0, 1e5), so its axis is a few roundings off its own (as SolidCraft's
    /// offset came out about `(2.3245e-16, 1.6354e-16, 1)`) and about 3e-11 off its line. The
    /// axes are not one vector, so the exact parallel test does not take them, but over the body
    /// the two cylinders stay within 1e-10 of coaxial, 4 apart: the annulus at z = 50 closes the
    /// step, as for the exact axis. V = 2500 pi 100 + (54² - 50²) pi 50 = 850743.291 (the turn
    /// moves the moved side by under 1e-10 over its area of 2 pi 54 50, so the volume by under
    /// 2e-6, a relative 3e-12), with the exact axis's 5 faces, 7 edges and 4 vertices.
    #[test]
    fn half_a_cylinders_side_moves_out_on_an_axis_a_few_roundings_off() {
        all_fixes();
        let b = split_at_height(
            &make_cylinder([0.0; 3], 50.0, 100.0).unwrap(),
            [50.0, 0.0, 25.0],
            50.0,
        );
        given_surfaces(&b, &[[50.0, 0.0, 75.0]], &|k, brep, f| {
            moved_out(k, brep, f, &[(3e-16, 1e5)], &[])
        })
        .unwrap();
        let v = PI * 2500.0 * 100.0 + PI * (54.0 * 54.0 - 2500.0) * 50.0;
        sound(&b, v, [5, 7, 4]);
    }

    /// The volume of the frustum r 50 at z = 0 to r 30 at z = 100 with the upper half of its side
    /// moved out 4 ([`half_a_cones_side_moves_out_over_a_step`]).
    #[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
    fn half_cone_moved_out_volume() -> f64 {
        let w = 1.04_f64.sqrt();
        let region = [
            (40.0, 50.0),
            (40.0 + 4.0 / w, 50.0 + 0.8 / w),
            (30.0 + 4.0 * w, 100.0),
            (30.0, 100.0),
        ];
        // ∫∫ r dr dz over the polygon, by Green's theorem
        let moment: f64 = (0..4)
            .map(|i| {
                let ((r0, z0), (r1, z1)) = (region[i], region[(i + 1) % 4]);
                (r0 + r1) * (r0 * z1 - r1 * z0) / 6.0
            })
            .sum();
        PI * 4900.0 * 100.0 / 3.0 + 2.0 * PI * moment.abs()
    }

    /// A cone isogrid's band (#13722): the upper half of a frustum's side (r 50 at z = 0 to r 30
    /// at z = 100, split at z = 50) given its offset 4 out drafted 0.01 radians about its circle
    /// at z = 50 and back, so its slope is a few roundings off the kept half's (as SolidCraft's
    /// offset came out,
    /// `tan_angle` −0.22499999999999998 against −0.22499999999999995). The slopes are not one
    /// number, so the exact parallel test does not take them, but
    /// over the body the cones stay within 1e-13 of parallel, 4 apart: the cone of normals
    /// through the split circle closes the step, as for the exact slope. V as
    /// [`half_a_cones_side_moves_out_over_a_step`] (the slope moves the moved side by at most
    /// 1e-16 x 100 over its area, so the volume by a relative 1e-15), with its faces, edges and
    /// vertices.
    #[test]
    fn half_a_cones_side_moves_out_on_a_slope_a_few_roundings_off() {
        all_fixes();
        let b = split_at_height(
            &crate::make_cone([0.0; 3], 50.0, 30.0, 100.0).unwrap(),
            [45.0, 0.0, 25.0],
            50.0,
        );
        given_surfaces(&b, &[[35.0, 0.0, 75.0]], &|k, brep, f| {
            moved_out(k, brep, f, &[], &[0.01, -0.01])
        })
        .unwrap();
        sound(&b, half_cone_moved_out_volume(), [5, 7, 4]);
    }

    /// A cylinder's side (r 50, z 0 to 100) split at z = 50 and its upper half split along its
    /// rulings by the plane x = 0, the upper pieces moved out 4: where a ruling meets the circle at
    /// z = 50, three cylinder faces meet at a vertex with no plane, two moved to the cylinder
    /// r 54 and the kept one r 50, every two of them one surface or apart: they meet in no one
    /// point, and the annulus at z = 50 closes the step, as for the upper half moved whole.
    /// V = 2500 pi 100 + (54² - 50²) pi 50 = 850743.291.
    #[test]
    fn three_cylinder_faces_at_a_corner_move_out_over_a_step() {
        all_fixes();
        let halves = split_at_height(
            &make_cylinder([0.0; 3], 50.0, 100.0).unwrap(),
            [50.0, 0.0, 25.0],
            50.0,
        );
        let b = split_by_plane(
            &halves,
            [-50.0, 0.0, 75.0],
            ([0.0; 3], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        );
        let upper = [[-50.0, 0.0, 75.0], [30.0, 40.0, 75.0], [30.0, -40.0, 75.0]];
        let v = PI * 2500.0 * 100.0 + PI * (54.0 * 54.0 - 2500.0) * 50.0;
        moved_to(&b, &upper, 4.0, v, [9, 17, 10]);
    }

    /// [`three_cylinder_faces_at_a_corner_move_out_over_a_step`] with each upper piece given its
    /// offset r 54 turned 3e-16 radians about the axis along (1, 2, 0) through (0, 0, 1e5), as
    /// [`half_a_cylinders_side_moves_out_on_an_axis_a_few_roundings_off`] turns the band: at the
    /// corners where a ruling meets the circle at z = 50, the kept lower band and the two moved
    /// pieces are three cylinders every two of which are parallel, a pair of them only within
    /// a ball (the turned axis is not the kept one's vector), so the corner's decision holds only
    /// where the face's extension lies inside that ball, which is checked. The cylinders stay
    /// within 1e-10 of coaxial over the body: V = 2500 pi 100 + (54² - 50²) pi 50 = 850743.291
    /// (the turn moves the moved sides by under 1e-10 over their area, a relative 3e-12), with
    /// the exact move's 9 faces, 17 edges and 10 vertices.
    #[test]
    fn three_cylinder_faces_at_a_corner_move_out_on_an_axis_a_few_roundings_off() {
        all_fixes();
        let halves = split_at_height(
            &make_cylinder([0.0; 3], 50.0, 100.0).unwrap(),
            [50.0, 0.0, 25.0],
            50.0,
        );
        let b = split_by_plane(
            &halves,
            [-50.0, 0.0, 75.0],
            ([0.0; 3], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        );
        let upper = [[-50.0, 0.0, 75.0], [30.0, 40.0, 75.0], [30.0, -40.0, 75.0]];
        given_surfaces(&b, &upper, &|k, brep, f| {
            moved_out(k, brep, f, &[(3e-16, 1e5)], &[])
        })
        .unwrap();
        let v = PI * 2500.0 * 100.0 + PI * (54.0 * 54.0 - 2500.0) * 50.0;
        sound(&b, v, [9, 17, 10]);
    }
}

#[test]
fn hostile_arguments_are_refused() {
    all_fixes();
    let b = block();
    let o = order(&b);
    for t in [0.0, f64::NAN, 2e6] {
        assert_eq!(shell(&b, &o, &[], t), Err(Error::Argument));
        assert_eq!(offset_faces(&b, &o, &[0], t), Err(Error::Argument));
        assert_eq!(thicken(&b, t, false), Err(Error::Argument));
        assert_eq!(offset_sheet(&b, t), Err(Error::Argument));
    }
    assert_eq!(
        shell(&b, &o, &[6], -1.0),
        Err(Error::Argument),
        "an index past the faces"
    );
    assert_eq!(
        shell(&b, &o, &[1, 1], -1.0),
        Err(Error::Argument),
        "an index twice"
    );
    assert_eq!(
        offset_faces(&b, &o, &[], 1.0),
        Err(Error::Argument),
        "no faces"
    );
    assert_eq!(
        thicken(&b, 2.0, false),
        Err(Error::Argument),
        "a solid is not thickened"
    );
    assert_eq!(
        volume(&b),
        volume(&block()),
        "refused before the kernel, the body is as it was"
    );
}

/// The 30 x 20 plate in z = 0 (the x axis swept along y).
fn plate() -> Body {
    run("plate", |k| {
        let line = solidcore::curve::line::Line::create_line_segment(
            3,
            solidcore::Vec3::ZERO,
            solidcore::Vec3::new(30.0, 0.0, 0.0),
            None,
        )?;
        let c = solidcore::curve::curve::Curve::from(line);
        solidcore::sweep::api_brep::create_linear_sweep(
            k,
            &[Some(&c)],
            solidcore::Vec3::new(0.0, 1.0, 0.0),
            20.0,
            false,
        )
    })
    .map(Body::new)
    .unwrap()
}

#[test]
fn a_plate_thickens_and_offsets() {
    all_fixes();
    let p = plate();
    thicken(&p, 2.0, false).unwrap();
    assert!(rel(volume(&p), 1200.0) < 1e-9);
    let p = plate();
    thicken(&p, 2.0, true).unwrap();
    assert!(rel(volume(&p), 1200.0) < 1e-9);
    assert_eq!(p.counts().unwrap()[0], 6);
}

/// The 30 x 20 x 10 block grown and shrunk by 1 as a solid. Sharp, its convex edges extended:
/// the block (a + 2d)(b + 2d)(c + 2d), six faces, twelve edges, eight vertices. Rounded, every
/// point within 1 of the block (Steiner's formula for a box): abc + 2(ab + bc + ca) d +
/// pi (a + b + c) d^2 + (4/3) pi d^3, its six faces moved out, a quarter cylinder along each of
/// the twelve edges and an eighth of the ball at each of the eight corners: 26 faces, 48 edges
/// (each moved face's 4 and each cylinder's 2 ends), 24 vertices (each corner's three). A sheet
/// and the capi's bad distances are arguments, refused with the body as it came in.
/// The perimeter of the ellipse of half-axes `a >= b`: `2 pi (a^2 - sum 2^(n-1) c_n^2) / M`
/// over the arithmetic-geometric mean's steps from `a`, `b`, `c_0^2 = a^2 - b^2`, `M` their
/// common limit (a circle: `2 pi a`).
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn ellipse_perimeter(a: f64, b: f64) -> f64 {
    let (mut x, mut y) = (a, b);
    let (mut sum, mut power) = (0.5 * (a * a - b * b), 1.0);
    for _ in 0..40 {
        let c = 0.5 * (x - y);
        (x, y) = (0.5 * (x + y), (x * y).sqrt());
        sum += power * c * c;
        power *= 2.0;
    }
    2.0 * PI * (a * a - sum) / x
}

/// The cylinder of height 10 on the ellipse of half-axes `a` and `b` in four exact rational
/// quarters, so its wall is four faces meeting along four smooth seams; turned by `turn`
/// about the z axis and moved by `shift`.
fn elliptic_cylinder(a: f64, b: f64, turn: f64, shift: [f64; 2]) -> Body {
    let ends = [[a, 0.0], [0.0, b], [-a, 0.0], [0.0, -b]];
    #[allow(clippy::disallowed_methods)] // a test fixture's placement, not ops geometry
    let placed = |x: f64, y: f64, w: f64| {
        [
            x * turn.cos() - y * turn.sin() + shift[0],
            x * turn.sin() + y * turn.cos() + shift[1],
            0.0,
            w,
        ]
    };
    let profile: Vec<_> = (0..4)
        .map(|i| {
            let (p, q) = (ends[i], ends[(i + 1) % 4]);
            crate::sweep::Curve::Nurbs {
                degree: 2,
                points: vec![
                    placed(p[0], p[1], 1.0),
                    placed(p[0] + q[0], p[1] + q[1], std::f64::consts::FRAC_1_SQRT_2),
                    placed(q[0], q[1], 1.0),
                ],
                knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            }
        })
        .collect();
    crate::sweep::extrude(
        &profile,
        [0.0, 0.0, 1.0],
        10.0,
        0.0,
        crate::sweep::DraftCorner::default(),
        true,
    )
    .unwrap()
}

/// solidcraft#26414: a quarter wall's offset and the round of the next quarter's rim meet
/// only at the end of the smooth seam between the quarters, where no corner face is built,
/// and that is proved (the rim lies behind every tangent plane of the wall,
/// `query::tangent_side`), so the merge does not intersect them: 16 pairs fewer (4 seams, 2
/// ends, 2 sides; they found no curve, at about 66 ms each on the ellipse), 34 to 18 for the
/// ellipse and 38 to 22 for the circle, and 24 to 8 for the ellipse turned and moved off the
/// axes, where the quarters are tangent only to rounding. The grown body is the cylinder's
/// parallel body, by Steiner's formula with area `A`, perimeter `P`, height `h`:
/// `h (A + P d + pi d^2) + 2 (A d + P pi d^2 / 4 + 2 pi d^3 / 3)`, met to the body's
/// tolerance over its area (the ellipse's offset walls are fitted to it).
#[test]
fn a_rounded_offset_of_an_elliptic_cylinder_skips_the_faces_meeting_at_its_seam_ends() {
    all_fixes();
    let (h, d) = (10.0, 1.0);
    for (a, b, turn, shift, pairs) in [
        (10.0, 2.0, 0.0, [0.0, 0.0], 18),
        (2.0, 2.0, 0.0, [0.0, 0.0], 22),
        (10.0, 2.0, 0.3, [30.0, -11.0], 8),
        (1000.0, 200.0, 0.7, [70.0, -25.9], 8),
    ] {
        let body = elliptic_cylinder(a, b, turn, shift);
        let (r, n) = session::counted(solidcore::kernel::WorkCounters::face_intersections, || {
            offset_solid(&body, d, true)
        });
        r.unwrap();
        assert_eq!(n, pairs, "{a} {b} {turn}");
        assert!(body.is_manifold_solid().unwrap());
        assert_eq!(body.check(crate::CheckLevel::All).unwrap().failures, 0);
        let (area, p) = (PI * a * b, ellipse_perimeter(a, b));
        let want = h * (area + p * d + PI * d * d)
            + 2.0 * (area * d + p * PI * d * d / 4.0 + 2.0 * PI * d * d * d / 3.0);
        let bound = body.tolerance().unwrap() * body.area(1e-8).unwrap();
        assert!(
            (volume(&body) - want).abs() < bound,
            "{a} {b} {turn}: {} {want} {bound}",
            volume(&body)
        );
    }
}

/// A block 16 x 12 x 10 with a keyhole cut in from its side: a straight neck wall at `y = w`,
/// and across a smooth seam at `(4, w)` one spline wall that runs round the bulb (about 3
/// across, concave) and back along `y = -w`, so the far part of the face across the seam
/// returns to within `2 w` of the neck wall.
fn keyhole_block(w: f64) -> Body {
    use crate::sweep::Curve;
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line {
        start: [a[0], a[1], 0.0],
        end: [b[0], b[1], 0.0],
    };
    let profile = [
        line([10.0, 6.0], [10.0, w]),
        line([10.0, w], [4.0, w]),
        Curve::Nurbs {
            degree: 3,
            points: vec![
                [4.0, w, 0.0, 1.0],
                [3.0, w, 0.0, 1.0],
                [2.5, 3.5, 0.0, 1.0],
                [-3.5, 3.5, 0.0, 1.0],
                [-3.5, -3.5, 0.0, 1.0],
                [2.5, -3.5, 0.0, 1.0],
                [3.0, -w, 0.0, 1.0],
                [6.0, -w, 0.0, 1.0],
                [8.0, -w, 0.0, 1.0],
                [10.0, -w, 0.0, 1.0],
            ],
            knots: vec![
                0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 7.0, 7.0, 7.0,
            ],
        },
        line([10.0, -w], [10.0, -6.0]),
        line([10.0, -6.0], [-6.0, -6.0]),
        line([-6.0, -6.0], [-6.0, 6.0]),
        line([-6.0, 6.0], [10.0, 6.0]),
    ];
    crate::sweep::extrude(
        &profile,
        [0.0, 0.0, 1.0],
        10.0,
        0.0,
        crate::sweep::DraftCorner::default(),
        true,
    )
    .unwrap()
}

/// solidcraft#26414: faces related at a smooth seam's end are not intersected anywhere, so a
/// face across the seam that returns near the first wall must not be related to it. It is
/// not: the spline wall's rim comes back in front of the neck wall's plane, and the neck
/// wall's rim is in front of the bulb's tangent planes, so nothing is proved and every pair
/// is intersected, 59 as on main. With the neck wider than twice the offset the offsets
/// stay apart and the grown block is a sound solid; with the neck narrower (1.5 against 2)
/// they overlap, and the result is a sound solid or a refusal that leaves the block as it
/// was.
#[test]
fn a_rounded_offset_with_a_wall_returning_near_its_smooth_seam_is_sound_or_refused() {
    all_fixes();
    for (w, d, apart) in [(1.5, 1.0, true), (0.75, 0.3, true), (0.75, 1.0, false)] {
        let body = keyhole_block(w);
        let before = volume(&body);
        let (r, n) = session::counted(solidcore::kernel::WorkCounters::face_intersections, || {
            offset_solid(&body, d, true)
        });
        match r {
            Ok(()) => {
                assert_eq!(n, 59, "{w} {d}");
                assert!(volume(&body) > before, "{w} {d}");
            }
            Err(e) => {
                assert!(!apart, "{w} {d}: {e:?}");
                assert!(matches!(e, Error::OffsetRefused { .. }), "{w} {d}: {e:?}");
                assert_eq!(volume(&body), before, "{w} {d}");
            }
        }
        assert!(body.is_manifold_solid().unwrap(), "{w} {d}");
        assert_eq!(
            body.check(crate::CheckLevel::All).unwrap().failures,
            0,
            "{w} {d}"
        );
    }
}

#[test]
fn a_block_offsets_as_a_solid_sharp_or_rounded() {
    all_fixes();
    let (a, b, c) = (30.0, 20.0, 10.0);
    for (d, round, v, n) in [
        (1.0, false, 32.0 * 22.0 * 12.0, [6, 12, 8]),
        (-1.0, false, 28.0 * 18.0 * 8.0, [6, 12, 8]),
        (
            1.0,
            true,
            ABC + 2.0 * (a * b + b * c + c * a) + PI * (a + b + c) + 4.0 / 3.0 * PI,
            [26, 48, 24],
        ),
    ] {
        let x = block();
        offset_solid(&x, d, round).unwrap();
        assert!(
            rel(volume(&x), v) < 1e-9,
            "d {d} round {round}: {} vs {v}",
            volume(&x)
        );
        assert_eq!(x.counts().unwrap(), n, "d {d} round {round}");
    }
    let x = block();
    for d in [0.0, f64::NAN, 2e6] {
        assert_eq!(offset_solid(&x, d, false), Err(Error::Argument), "{d}");
    }
    assert_eq!(
        volume(&x),
        ABC,
        "refused before the kernel, the body is as it was"
    );
    let p = plate();
    let before = p.to_smb(false).unwrap();
    assert_eq!(
        offset_solid(&p, 1.0, true),
        Err(Error::Argument),
        "a sheet is not a solid"
    );
    assert_eq!(p.to_smb(false).unwrap(), before);
}

/// The `l` x `h` plate in y = 0 (x across, z up) with its two corners on x = 0 rounded at
/// `r`: four lines and two quarter circles, each tangent to the lines beside it.
fn plate_with_round_corners(l: f64, h: f64, r: f64) -> Body {
    use crate::sweep::Curve;
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line {
        start: [a[0], 0.0, a[1]],
        end: [b[0], 0.0, b[1]],
    };
    // a quarter turn about +y from the direction `from` off the centre `c`
    let corner = |c: [f64; 2], from: [f64; 3]| Curve::Arc {
        center: [c[0], 0.0, c[1]],
        axis: [0.0, 1.0, 0.0],
        reference: from,
        radius: r,
        start: 0.0,
        end: PI / 2.0,
    };
    crate::sweep::planar_faces(&[
        line([l, 0.0], [r, 0.0]),
        corner([r, r], [0.0, 0.0, -1.0]),
        line([0.0, r], [0.0, h - r]),
        corner([r, h - r], [-1.0, 0.0, 0.0]),
        line([r, h], [l, h]),
        line([l, h], [l, 0.0]),
    ])
    .unwrap()
}

/// A flat sheet with two rounded corners thickens to the prism of its outline: its area,
/// `l h - 2 (1 - pi/4) r^2`, times the thickness, in eight faces (the sheet's two copies
/// and a wall for each of its six edges), eighteen edges and twelve vertices, from the
/// sheet's plane to the thickness off it, or half the thickness to either side.
///
/// Each quarter circle's offset is trimmed on its own curve continued ten lengths each
/// way, which runs round the circle five times, so each of its ends has a parameter on
/// every turn. An end taken on another turn gave the corner the other three quarters of
/// its circle, and the thicken failed (status 1001): which turn was taken changed with
/// the radius, the thickness and the side.
#[test]
fn a_plate_with_round_corners_thickens_to_its_prism() {
    all_fixes();
    let (l, h) = (30.0, 40.0);
    for r in [16.0, 17.0, 18.0] {
        let area = l * h - 2.0 * (1.0 - PI / 4.0) * r * r;
        for t in [2.0, 104.0] {
            for symmetric in [false, true] {
                let p = plate_with_round_corners(l, h, r);
                thicken(&p, t, symmetric)
                    .unwrap_or_else(|e| panic!("r {r}, by {t}, symmetric {symmetric}: {e:?}"));
                let got = volume(&p);
                assert!(
                    rel(got, area * t) < 1e-9,
                    "r {r}, by {t}, symmetric {symmetric}: {got} against {}",
                    area * t
                );
                assert_eq!(
                    p.counts().unwrap(),
                    [8, 18, 12],
                    "r {r}, by {t}, symmetric {symmetric}"
                );
                let (low, high) = p.bounds().unwrap();
                let reach = if symmetric { 0.5 * t } else { t };
                assert!(
                    (high[1] - low[1] - t).abs() < 1e-9
                        && (low[1].abs().max(high[1].abs()) - reach).abs() < 1e-9,
                    "r {r}, by {t}, symmetric {symmetric}: {low:?} {high:?}"
                );
            }
        }
    }
}

/// tangency-labs/solidcraft#32027: [`super::sheet_turns_sharply`] pairs an edge's uses as the
/// construction does (a manifold edge has four uses: two faces, two sides each). What is left of
/// the block: its top and a side meet at a right angle; the top alone, or the top and the bottom
/// (no shared edge), turn nowhere.
#[test]
fn a_sheet_turns_sharply_where_two_faces_meet_at_an_angle() {
    all_fixes();
    let b = block();
    let o = order(&b);
    let at = |pick: fn(&Extent3d) -> bool| face(&b, &o, pick);
    let top = top(&b, &o);
    let bottom = at(|bx| bx.max().z.abs() < 1e-9);
    let side = at(|bx| (bx.min().x - 30.0).abs() < 1e-9);
    let all: Vec<usize> = (0..o.faces.len()).collect();
    let keeping = |kept: &[usize]| {
        let drop: Vec<usize> = all.iter().copied().filter(|i| !kept.contains(i)).collect();
        crate::trim::remove_faces(&b, &o, &drop).unwrap()
    };
    assert!(super::sheet_turns_sharply(&keeping(&[top, side]), 1.0).unwrap());
    assert!(!super::sheet_turns_sharply(&keeping(&[top]), 1.0).unwrap());
    assert!(!super::sheet_turns_sharply(&keeping(&[top, bottom]), 1.0).unwrap());
    // The closed block turns at every edge.
    assert!(super::sheet_turns_sharply(&b, 1.0).unwrap());
    assert_eq!(super::sheet_turns_sharply(&b, 0.0), Err(Error::Argument));
}

#[test]
fn a_ball_offsets_as_a_sheet() {
    all_fixes();
    // r 10 moved out 2: the ball of radius 12
    let s = make_sphere([0.0; 3], 10.0).unwrap();
    offset_sheet(&s, 2.0).unwrap();
    assert!(rel(volume(&s), 4.0 / 3.0 * PI * 1728.0) < 1e-6);
    // moved in 10, to its centre: nothing is left
    let s = make_sphere([0.0; 3], 10.0).unwrap();
    assert_eq!(offset_sheet(&s, -10.0), Err(Error::Empty));
}

/// A Y of three walls meeting along one edge (a sheet, not manifold there): thickened, its
/// result is no closed manifold solid. Refused by the plain call's topology test as `NotSolid`,
/// the sheet as it came in.
#[test]
fn a_thickened_sheet_that_is_no_solid_is_refused() {
    all_fixes();
    let o = solidcore::Vec3::ZERO;
    let arms = [
        solidcore::Vec3::new(10.0, 0.0, 0.0),
        solidcore::Vec3::new(-5.0, 8.0, 0.0),
        solidcore::Vec3::new(-5.0, -8.0, 0.0),
    ];
    let y = run("y", |k| {
        let cs: Vec<solidcore::curve::curve::Curve> = arms
            .iter()
            .map(|&a| {
                solidcore::curve::line::Line::create_line_segment(3, o, a, None)
                    .map(solidcore::curve::curve::Curve::from)
            })
            .collect::<solidcore::Result<_>>()?;
        let refs: Vec<Option<&solidcore::curve::curve::Curve>> = cs.iter().map(Some).collect();
        solidcore::sweep::api_brep::create_linear_sweep(
            k,
            &refs,
            solidcore::Vec3::new(0.0, 0.0, 1.0),
            10.0,
            false,
        )
    })
    .map(Body::new)
    .unwrap();
    let before = y.to_smb(false).unwrap();
    assert_eq!(thicken(&y, 1.0, false), Err(Error::NotSolid));
    assert_eq!(y.to_smb(false).unwrap(), before);
}

/// A bent sheet, as sheet metal is bent: the profile in the xz plane down the line from
/// (2, 12) to (2, 2), round the quarter circle of radius 2 about (0, 2) to (0, 0) and along
/// the line to (-10, 0), swept 8 along +y. Three faces meeting tangentially: a floor, a bend (a
/// quarter of the cylinder of radius 2 about the line through (0, y, 2)) and a wall. The
/// bend's two arcs are open edges of the sheet.
fn bent_sheet() -> Body {
    use crate::sweep::{extrude, Curve, DraftCorner};
    extrude(
        &[
            Curve::Line {
                start: [2.0, 0.0, 12.0],
                end: [2.0, 0.0, 2.0],
            },
            // a quarter turn about +y from +x off the centre, down to the floor
            Curve::Arc {
                center: [0.0, 0.0, 2.0],
                axis: [0.0, 1.0, 0.0],
                reference: [1.0, 0.0, 0.0],
                radius: 2.0,
                start: 0.0,
                end: PI / 2.0,
            },
            Curve::Line {
                start: [0.0, 0.0, 0.0],
                end: [-10.0, 0.0, 0.0],
            },
        ],
        [0.0, 1.0, 0.0],
        8.0,
        0.0,
        DraftCorner::default(),
        false,
    )
    .unwrap()
}

/// [`bent_sheet`]'s floor, bend and wall made from the floor's free end on, the bend about -y
/// from straight below its axis: the faces' normals point into the bend, towards its axis.
fn bent_sheet_facing_its_axis() -> Body {
    use crate::sweep::{extrude, Curve, DraftCorner};
    extrude(
        &[
            Curve::Line {
                start: [-10.0, 0.0, 0.0],
                end: [0.0, 0.0, 0.0],
            },
            Curve::Arc {
                center: [0.0, 0.0, 2.0],
                axis: [0.0, -1.0, 0.0],
                reference: [0.0, 0.0, -1.0],
                radius: 2.0,
                start: 0.0,
                end: PI / 2.0,
            },
            Curve::Line {
                start: [2.0, 0.0, 2.0],
                end: [2.0, 0.0, 12.0],
            },
        ],
        [0.0, 1.0, 0.0],
        8.0,
        0.0,
        DraftCorner::default(),
        false,
    )
    .unwrap()
}

/// The sign of the thickness that thickens [`bent_sheet`] towards its bend's axis.
const BENT_INSIDE: f64 = -1.0;

/// #13704: [`bent_sheet`] thickened towards its bend's axis by the bend's radius R = 2 or
/// more. The bend's offset is then the cylinder's axis or the cylinder turned inside out,
/// no face of the solid: the floor's and the wall's offsets meet in a concave edge at
/// (2 - t, y, t), and the side walls at the bend's two arcs close on that edge's ends.
/// Those arcs were left open (refused, naming the radius); they now build.
///
/// The section in each plane y = const is every point p + s n for p on the profile, n its
/// normal into the bend and 0 <= s <= t: the floor's strip (10 long, t wide) and the
/// wall's (10 long, t wide), which overlap in the square of side t - R behind the bend
/// (x from 2 - t to 0, z from 2 to t), and the quarter disc of radius R about the bend's
/// axis, outside both strips. The inside-out part of the bend's offset lies in that
/// overlap. So the volume is 8 (2 l t - (t - R)^2 + pi R^2 / 4), l = 10, and the area is
/// the two sections and 8 times the section's perimeter: the profile (2 l + pi R / 2), the
/// floor's offset from x = -10 to 2 - t and the wall's from z = t to 12 (l + R - t each),
/// and the two ends (t each), 4 l + 2 R + pi R / 2 in all.
///
/// Thinner than the radius it builds as before, and away from the axis it builds at any
/// thickness: the section is the two 10 long strips `t` wide and the quarter ring between
/// the radii 2 and 2 -+ t, so the volume is 8 (20 t + pi (4 - (2 - t)^2) / 4) inside and
/// 8 (20 t + pi ((2 + t)^2 - 4) / 4) outside.
#[test]
fn a_bent_sheet_thickened_past_its_bend_builds_its_strips_meeting_behind_the_bend() {
    all_fixes();
    let (l, r, w) = (10.0, 2.0, 8.0);
    for t in [2.0, 2.5, 3.0] {
        let sheet = bent_sheet();
        thicken(&sheet, BENT_INSIDE * t, false).unwrap_or_else(|e| panic!("by {t}: {e:?}"));
        let section = 2.0 * l * t - (t - r) * (t - r) + PI * r * r / 4.0;
        let v = w * section;
        // the section's perimeter: the profile, the floor's top (from x = -10 to 2 - t),
        // the wall's inner side (from z = t to 12), and the two ends (t each)
        let perimeter = (2.0 * l + PI * r / 2.0) + (l + 2.0 - t) + (l + 2.0 - t) + 2.0 * t;
        let a = 2.0 * section + w * perimeter;
        assert!(
            rel(volume(&sheet), v) < 1e-9,
            "by {t}: volume {} against {v}",
            volume(&sheet)
        );
        let area = sheet.area(1e-8).unwrap();
        assert!(rel(area, a) < 1e-9, "by {t}: area {area} against {a}");
        let report = sheet.check(crate::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "by {t}: {}", report.text);
    }
    // the same sheet made the other way round, its normals into the bend: thickened along
    // them it is the same solid (the outward move does not mate across a collapsed face, so
    // the sheet is thickened turned over)
    for t in [2.0, 3.0] {
        let sheet = bent_sheet_facing_its_axis();
        thicken(&sheet, t, false).unwrap_or_else(|e| panic!("facing its axis, by {t}: {e:?}"));
        let v = w * (2.0 * l * t - (t - r) * (t - r) + PI * r * r / 4.0);
        assert!(
            rel(volume(&sheet), v) < 1e-9,
            "facing its axis, by {t}: {} against {v}",
            volume(&sheet)
        );
        let report = sheet.check(crate::CheckLevel::All).unwrap();
        assert!(
            report.is_valid(),
            "facing its axis, by {t}: {}",
            report.text
        );
    }
    for (t, v) in [
        (BENT_INSIDE, 8.0 * (20.0 + 0.75 * PI)),
        (BENT_INSIDE * 1.9, 8.0 * (38.0 + 0.25 * PI * (4.0 - 0.01))),
        (-BENT_INSIDE, 8.0 * (20.0 + 1.25 * PI)),
        (-3.0 * BENT_INSIDE, 8.0 * (60.0 + 0.25 * PI * 21.0)),
    ] {
        let sheet = bent_sheet();
        thicken(&sheet, t, false).unwrap_or_else(|e| panic!("by {t}: {e:?}"));
        assert!(
            rel(volume(&sheet), v) < 1e-9,
            "by {t}: {} against {v}",
            volume(&sheet)
        );
    }
}

/// The quarter circle of radius 5 about the origin from (5, 0, 0) up to (0, 0, 5), turned
/// once about z: the upper half of the sphere of radius 5, one face whose only edge, the
/// equator, is open.
fn half_sphere_sheet() -> Body {
    use crate::sweep::{revolve, Curve};
    revolve(
        &[Curve::Arc {
            center: [0.0; 3],
            axis: [0.0, -1.0, 0.0],
            reference: [1.0, 0.0, 0.0],
            radius: 5.0,
            start: 0.0,
            end: PI / 2.0,
        }],
        [0.0; 3],
        [0.0, 0.0, 1.0],
        2.0 * PI,
        false,
    )
    .unwrap()
}

/// The sign of the thickness that thickens [`half_sphere_sheet`] towards its centre.
const HALF_SPHERE_INSIDE: f64 = -1.0;

/// #13704: [`half_sphere_sheet`] thickened to its centre. The face's offset is the centre,
/// a point, so the equator's side wall is the disc it sweeps closing on the centre: the
/// half ball, 2 pi R^3 / 3, bounded by the half sphere (2 pi R^2) and the disc (pi R^2),
/// R = 5. It was refused, naming the radius. Past the centre the half sphere's offset is
/// the sphere turned inside out, part of the solid's boundary, which no disc closes: that
/// is still refused, naming the radius. Thickened 1 towards the centre it is the half
/// shell between the radii 4 and 5, 2 pi (125 - 64) / 3.
#[test]
fn a_hemisphere_thickened_to_its_centre_is_its_half_ball() {
    all_fixes();
    let r: f64 = 5.0;
    let sheet = half_sphere_sheet();
    thicken(&sheet, HALF_SPHERE_INSIDE * r, false).unwrap();
    let v = 2.0 * PI * r * r * r / 3.0;
    let a = 3.0 * PI * r * r;
    assert!(
        rel(volume(&sheet), v) < 1e-9,
        "volume {} against {v}",
        volume(&sheet)
    );
    let area = sheet.area(1e-8).unwrap();
    assert!(rel(area, a) < 1e-9, "area {area} against {a}");
    let report = sheet.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);

    let sheet = half_sphere_sheet();
    let before = sheet.to_smb(false).unwrap();
    match thicken(&sheet, HALF_SPHERE_INSIDE * 6.0, false) {
        Err(Error::OffsetRefused {
            face: Some(0),
            why: crate::OffsetRefusal::Collapses { distance, radius },
        }) => {
            assert_eq!(
                distance,
                HALF_SPHERE_INSIDE * 6.0,
                "the distance as asked for"
            );
            assert!((radius - 5.0).abs() < 1e-9, "{radius}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(sheet.to_smb(false).unwrap(), before);

    let sheet = half_sphere_sheet();
    thicken(&sheet, HALF_SPHERE_INSIDE, false).unwrap();
    let v = 2.0 * PI * (125.0 - 64.0) / 3.0;
    assert!(
        rel(volume(&sheet), v) < 1e-9,
        "{} against {v}",
        volume(&sheet)
    );
}

/// A cup with a hole in its floor: the profile in the xz plane along the line from (1, 0) to
/// (4, 0), round the quarter circle of radius 2 about (4, 2) to (6, 2) and up the line to
/// (6, 10), turned once about z. Its bend is a quarter of a torus's tube that closes on
/// itself round the axis, so it has no open edge: the sheet's open edges are the hole's rim,
/// on the floor, and the cup's rim, on the wall.
fn cup_sheet() -> Body {
    use crate::sweep::{revolve, Curve};
    revolve(
        &[
            Curve::Line {
                start: [1.0, 0.0, 0.0],
                end: [4.0, 0.0, 0.0],
            },
            Curve::Arc {
                center: [4.0, 0.0, 2.0],
                axis: [0.0, -1.0, 0.0],
                reference: [0.0, 0.0, -1.0],
                radius: 2.0,
                start: 0.0,
                end: PI / 2.0,
            },
            Curve::Line {
                start: [6.0, 0.0, 2.0],
                end: [6.0, 0.0, 10.0],
            },
        ],
        [0.0; 3],
        [0.0, 0.0, 1.0],
        2.0 * PI,
        false,
    )
    .unwrap()
}

/// The sign of the thickness that thickens [`cup_sheet`] into the cup.
const CUP_INSIDE: f64 = -1.0;

/// The refusal of a collapsed face with an open edge leaves a collapsed face without one
/// alone: [`cup_sheet`] thickened 3 into the cup, past its bend's radius 2, still builds, the
/// floor's and the wall's offsets meeting in a sharp edge where the bend was.
///
/// Its section in the (rho, z) half plane is the floor's strip, 1 <= rho <= 3 under z = 3,
/// and the block 3 <= rho <= 6 under z = 10 less the corner outside the bend: the square
/// 4 <= rho <= 6, z <= 2 less the quarter disc of radius 2 about (4, 2). Turned about z
/// (Pappus, the quarter disc's centroid 8 / (3 pi) from its centre): 24 pi + 270 pi -
/// (40 pi - 2 pi^2 (4 + 8 / (3 pi))) = 778 pi / 3 + 8 pi^2.
#[test]
fn a_cup_thickened_past_its_bend_still_builds() {
    all_fixes();
    let cup = cup_sheet();
    thicken(&cup, CUP_INSIDE * 3.0, false).unwrap();
    let v = 778.0 * PI / 3.0 + 8.0 * PI * PI;
    assert!(rel(volume(&cup), v) < 1e-9, "{} against {v}", volume(&cup));
}

/// #23139's sections, at y = 0, 66, 160 and 240: the 16 control points of a closed uniform
/// cubic spline round a superellipse of exponent 2.6 (half-widths 190, 200, 190 and 150,
/// heights 95, 100, 90 and 70 above z = 0 and 75, 105, 100 and 80 below), as the report's
/// script gives them to four decimals (x across, z up). Points 4 and 12 lie on x = 0 with
/// their neighbours mirrored across it.
const DOME_SECTIONS: [(f64, [[f64; 2]; 16]); 4] = [
    (
        0.0,
        [
            [190.0, 0.0],
            [178.7738, 45.3765],
            [145.5368, 72.7684],
            [90.753, 89.3869],
            [0.0, 95.0],
            [-90.753, 89.3869],
            [-145.5368, 72.7684],
            [-178.7738, 45.3765],
            [-190.0, 0.0],
            [-178.7738, -35.8236],
            [-145.5368, -57.4487],
            [-90.753, -70.5686],
            [0.0, -75.0],
            [90.753, -70.5686],
            [145.5368, -57.4487],
            [178.7738, -35.8236],
        ],
    ),
    (
        66.0,
        [
            [200.0, 0.0],
            [188.1829, 47.7647],
            [153.1966, 76.5983],
            [95.5295, 94.0915],
            [0.0, 100.0],
            [-95.5295, 94.0915],
            [-153.1966, 76.5983],
            [-188.1829, 47.7647],
            [-200.0, 0.0],
            [-188.1829, -50.153],
            [-153.1966, -80.4282],
            [-95.5295, -98.796],
            [0.0, -105.0],
            [95.5295, -98.796],
            [153.1966, -80.4282],
            [188.1829, -50.153],
        ],
    ),
    (
        160.0,
        [
            [190.0, 0.0],
            [178.7738, 42.9883],
            [145.5368, 68.9385],
            [90.753, 84.6823],
            [0.0, 90.0],
            [-90.753, 84.6823],
            [-145.5368, 68.9385],
            [-178.7738, 42.9883],
            [-190.0, 0.0],
            [-178.7738, -47.7647],
            [-145.5368, -76.5983],
            [-90.753, -94.0915],
            [0.0, -100.0],
            [90.753, -94.0915],
            [145.5368, -76.5983],
            [178.7738, -47.7647],
        ],
    ),
    (
        240.0,
        [
            [150.0, 0.0],
            [141.1372, 33.4353],
            [114.8975, 53.6188],
            [71.6471, 65.864],
            [0.0, 70.0],
            [-71.6471, 65.864],
            [-114.8975, 53.6188],
            [-141.1372, 33.4353],
            [-150.0, 0.0],
            [-141.1372, -38.2118],
            [-114.8975, -61.2787],
            [-71.6471, -75.2732],
            [0.0, -80.0],
            [71.6471, -75.2732],
            [114.8975, -61.2787],
            [141.1372, -38.2118],
        ],
    ),
];

/// #23139's dome: the cubic loft through the four [`DOME_SECTIONS`], each a
/// [`closed_spline_section`] (it starts at control point 2, and the spline's points at
/// control points 4 and 12, on x = 0, are joints of its Bézier pieces): one closed face with
/// its seam at x > 0.
fn dome() -> Body {
    let sections = DOME_SECTIONS.map(|(y, cvs)| closed_spline_section(&cvs, y));
    crate::sweep::loft_sheet(&sections, 3).unwrap().0
}

/// #23139: [`dome`] cut by the plane x = 0 before it is thickened 3.2 inwards. The plane
/// meets every section at a joint of its Bézier pieces, so the two cuts run along knot lines
/// of the loft's net, where its knots are triple (continuous by count only, smooth in fact),
/// and the cuts and the seam leave three faces. Each thickens to its own four-sided shell
/// piece: twelve faces, one closed solid that SMLib's full check takes, and the same solid
/// as the uncut dome's, whose one face thickens to four: the volumes agree within twice
/// their accuracy (1e-8 each). The trims along those knot lines cross them by rounding; the
/// offset's jump there, enclosed from its two sides apart, kept each trim's bound from
/// closing until it ran out of pieces (the report's 12 times slower thicken).
#[test]
fn a_closed_loft_cut_along_its_sections_joints_thickens_as_the_uncut_one() {
    all_fixes();
    let whole = dome();
    let o = order(&whole);
    let x0 = crate::split::Tool {
        surface: solidcore_record::brep::Surface::Plane {
            origin: [0.0, 0.0, 0.0],
            u_axis: [0.0, 1.0, 0.0],
            v_axis: [0.0, 0.0, 1.0],
        },
        domain: [[-10.0, 250.0], [-120.0, 120.0]],
    };
    let (cut, made) = crate::split::split_faces(&whole, &o, &[0], &[x0])
        .unwrap()
        .unwrap();
    assert_eq!(made, [2]);
    thicken(&whole, -3.2, false).unwrap();
    thicken(&cut, -3.2, false).unwrap();
    assert_eq!(whole.counts().unwrap()[0], 4);
    assert_eq!(cut.counts().unwrap()[0], 12);
    assert!(cut.is_manifold_solid().unwrap());
    let report = cut.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "the cut dome: {}", report.text);
    let (uncut, parts) = (volume(&whole), volume(&cut));
    assert!(rel(parts, uncut) < 2e-8, "{parts} vs {uncut}");
}

/// [`dome`] cut by the plane x = 0 into its three faces (the two cuts and the seam).
fn cut_dome(whole: &Body) -> Body {
    let o = order(whole);
    let x0 = crate::split::Tool {
        surface: solidcore_record::brep::Surface::Plane {
            origin: [0.0, 0.0, 0.0],
            u_axis: [0.0, 1.0, 0.0],
            v_axis: [0.0, 0.0, 1.0],
        },
        domain: [[-10.0, 250.0], [-120.0, 120.0]],
    };
    let (cut, made) = crate::split::split_faces(whole, &o, &[0], &[x0])
        .unwrap()
        .unwrap();
    assert_eq!(made, [2]);
    cut
}

/// The largest edge tolerance of `body`.
fn largest_edge_tolerance(body: &Body) -> f64 {
    let record = body.to_record().unwrap().0;
    record.edges.iter().map(|e| e.tolerance).fold(0.0, f64::max)
}

/// #23139: a sheet cut along a smooth line of its one surface thickens as exactly as the uncut
/// sheet. The cut adds edges but no error: both sides of a cut edge move by the one distance
/// along the one normal, so the cut's offset ends at the offset of its end vertex, also where
/// that vertex lies on the sheet's free edge. Before, the cuts ended where their two curves met
/// in the parameter plane, up to 2e-4 mm along from that point, and every edge there took a
/// tolerance of up to 4e-4 mm (the uncut dome's edges: 2e-5 mm), each raise proved by thousands
/// of bisection pieces.
#[test]
fn a_cut_loft_thickens_with_the_uncut_ones_edge_tolerances() {
    all_fixes();
    let whole = dome();
    let cut = cut_dome(&whole);
    thicken(&whole, -3.2, false).unwrap();
    thicken(&cut, -3.2, false).unwrap();
    assert!(cut.check(crate::CheckLevel::All).unwrap().is_valid());
    let (uncut, split) = (largest_edge_tolerance(&whole), largest_edge_tolerance(&cut));
    assert!(split <= uncut, "cut {split:e} mm, uncut {uncut:e} mm");
}

/// #33282: [`dome`] cut along its sides by the plane z = 10, a cut that follows no line of its
/// net and ends on the sheet's two free edges, both pieces kept, thickens as exactly as the
/// uncut dome, and its trims cost no more to prove than those of the cut along its joints
/// ([`cut_dome`]). Each cut edge's offset is lifted from its UV curve extended ten of its
/// lengths each way, and the fit of that lift tests no span shorter than a share of the whole
/// extended curve: spans across the edge's own ends, where the extension starts and where the
/// curve runs off the surface onto its extension, were accepted untested there, up to 1.2e-4
/// mm off. The cut edges' offsets then missed their vertices' offsets by 1.2e-5 mm, their
/// trims were proved by bisection to no bound, and the edges and vertices at the cut took up
/// to 5.9e-5 mm (the uncut dome's: 3.9e-5 mm). The lift is now broken at the edge's ends.
#[test]
fn a_loft_cut_along_its_sides_thickens_with_the_uncut_ones_edge_tolerances() {
    all_fixes();
    let whole = dome();
    let area = whole.area(1e-8).unwrap();
    let thickened = |body: &Body| {
        let body = body.copy().unwrap();
        let (done, pieces) = session::counted(
            solidcore::kernel::WorkCounters::trim_bisection_pieces,
            || thicken(&body, -3.2, false),
        );
        done.unwrap();
        (body, pieces)
    };
    let (uncut, _) = thickened(&whole);
    let uncut_tolerance = largest_edge_tolerance(&uncut);
    let (_, along_pieces) = thickened(&cut_dome(&whole));
    let plane = crate::split::Tool {
        surface: solidcore_record::brep::Surface::Plane {
            origin: [0.0, 0.0, 10.0],
            u_axis: [1.0, 0.0, 0.0],
            v_axis: [0.0, 1.0, 0.0],
        },
        domain: [[-300.0, 300.0], [-300.0, 300.0]],
    };
    let (sides, _) = crate::split::split_faces(&whole, &order(&whole), &[0], &[plane])
        .unwrap()
        .unwrap();
    assert!(sides.counts().unwrap()[0] > 1);
    let (cut, pieces) = thickened(&sides);
    assert!(cut.is_manifold_solid().unwrap());
    let report = cut.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    // (the cut's own edges keep the uncut dome's; a piece of a free edge at the cut ends
    // 5e-7 mm above it, 3.92e-5 mm)
    let split = largest_edge_tolerance(&cut);
    assert!(
        split <= 1.05 * uncut_tolerance,
        "cut {split:e} mm, uncut {uncut_tolerance:e} mm"
    );
    let (parts, uncut_volume) = (volume(&cut), volume(&uncut));
    let bound = split.max(uncut_tolerance) * area;
    assert!(
        (parts - uncut_volume).abs() <= bound,
        "{parts} vs {uncut_volume}, bound {bound}"
    );
    assert!(
        pieces <= 2 * along_pieces.max(1),
        "{pieces} pieces to prove the trims, {along_pieces} along the joints"
    );
}

/// #27907: [`dome`] cut by the plane x = 0 and then by the plane z = 10, thickened 1, 2, 3.2
/// and 5 inwards (the report's four-section sheet failed at 2, 3.2 and 5; this dome at 1).
/// The two planes do not meet on the dome (x = 0 crosses it at its top and bottom, z = 10 at
/// its two sides), so with the seam they leave five faces, and each thickens to its own
/// four-sided shell piece: twenty faces, one closed solid that SMLib's full check takes. It is
/// the uncut dome's wall: the cuts lie in the dome's one surface and move no point of it, so
/// the two solids differ only by where their edges lie within their tolerances, and their
/// volumes by no more than the largest edge tolerance times the wall's area. The side walls
/// of two neighbouring pieces are tangent along the ruling they share, which the merge finds
/// as a boundary of both; at one end of one such ruling the curvatures gave no direction, and
/// that refusal failed the thicken with a bare status.
#[test]
fn a_closed_loft_cut_by_two_planes_thickens_as_the_uncut_one() {
    all_fixes();
    let whole = dome();
    let once = cut_dome(&whole);
    let z10 = crate::split::Tool {
        surface: solidcore_record::brep::Surface::Plane {
            origin: [0.0, 0.0, 10.0],
            u_axis: [1.0, 0.0, 0.0],
            v_axis: [0.0, 1.0, 0.0],
        },
        domain: [[-300.0, 300.0], [-10.0, 250.0]],
    };
    let (cut, _) = crate::split::split_faces(&once, &order(&once), &[0, 1, 2], &[z10])
        .unwrap()
        .unwrap();
    assert_eq!(cut.counts().unwrap()[0], 5);
    let area = whole.area(1e-8).unwrap();
    for wall in [1.0, 2.0, 3.2, 5.0] {
        let (whole, cut) = (whole.copy().unwrap(), cut.copy().unwrap());
        thicken(&whole, -wall, false).unwrap();
        thicken(&cut, -wall, false).unwrap();
        assert_eq!(cut.counts().unwrap()[0], 20, "wall {wall}");
        assert!(cut.is_manifold_solid().unwrap(), "wall {wall}");
        let report = cut.check(crate::CheckLevel::All).unwrap();
        assert!(
            report.is_valid(),
            "the cut dome, wall {wall}: {}",
            report.text
        );
        let (uncut, parts) = (volume(&whole), volume(&cut));
        let tolerance = largest_edge_tolerance(&whole).max(largest_edge_tolerance(&cut));
        let bound = tolerance * area;
        assert!(
            (parts - uncut).abs() <= bound,
            "wall {wall}: {parts} vs {uncut}, bound {bound}"
        );
    }
}

/// #27907's own sheet, as SolidCraft hands it to the thicken: the loft through the report's
/// three sections (y = -2, 66 and 240, each a closed spline of 40 control points), cut by the
/// planes x = 0 and z = 10 into five faces. Thickened 3.2 inwards it is one closed solid of
/// twenty faces (sixteen in SolidCraft, which counts the seam's pieces together) that SMLib's
/// full check takes; it failed with the status 1001. Its volume is the uncut sheet's wall's,
/// 769465.5, as the report gives it from the sheet that is not cut (the cuts lie in the one
/// surface and move no point of it); 3 and 3.3 inwards built before and keep their volumes,
/// 722070.5 and 793128.3. Each within 0.05, half the last digit the report gives.
#[test]
fn the_reports_cut_cover_thickens_at_3_2_as_at_3_and_3_3() {
    all_fixes();
    let sheet = include_bytes!("../../tests/data/issue_27907_cut_cover_sheet_from_the_app.smb");
    for (wall, expected) in [(3.2, 769_465.5), (3.0, 722_070.5), (3.3, 793_128.3)] {
        let cover = Body::from_smb(sheet.to_vec(), false).unwrap();
        assert_eq!(cover.counts().unwrap()[0], 5);
        thicken(&cover, -wall, false).unwrap();
        assert_eq!(cover.counts().unwrap()[0], 20, "wall {wall}");
        assert!(cover.is_manifold_solid().unwrap(), "wall {wall}");
        let report = cover.check(crate::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "wall {wall}: {}", report.text);
        let v = volume(&cover);
        assert!(
            (v - expected).abs() < 0.05,
            "wall {wall}: {v} vs {expected}"
        );
    }
}

/// The offset statuses as the operations' errors: walls that touch, a wall that folds (with
/// the largest that works), a vertex moved past an edge's other end; others as the kernel's.
#[test]
#[allow(deprecated)] // a status not typed yet stays one
fn the_offset_refusals_are_typed() {
    use solidcore::error::offset::OffsetFailure;
    use solidcore::error::Failure;
    use solidcore::error::{SM_ERR_OFFSET_EDGE_VANISHES, SM_ERR_OFFSET_WALLS_TOUCH};
    use solidcore::{FaceId, SolidError};
    let none = |_: solidcore::EntityRef| -> Option<crate::RecordEntity> { None };
    let up = |code| SolidError::Upstream {
        operation: "test",
        code,
        entity: None,
    };
    assert_eq!(
        super::status(up(SM_ERR_OFFSET_WALLS_TOUCH), &none),
        Error::WallsTouch
    );
    assert_eq!(
        super::status(up(SM_ERR_OFFSET_EDGE_VANISHES), &none),
        Error::OffsetRefused {
            face: None,
            why: crate::OffsetRefusal::EdgeVanishes { closes: None },
        }
    );
    // the kernel's typed offset refusals (solidcore#2615)
    let refused = |o| Failure::new("test", o).into_error();
    assert_eq!(
        super::status(
            refused(OffsetFailure::Folds {
                face: FaceId::from_index(3),
                distance: -11.0,
                largest: 10.0,
                at: Some([1.0, 2.0, 3.0]),
            }),
            &none,
        ),
        Error::WallFolds {
            largest: Some(10.0),
            at: Some([1.0, 2.0, 3.0]),
        }
    );
    assert_eq!(
        super::status(
            refused(OffsetFailure::WallsTouch {
                face: None,
                contact: solidcore::error::offset::WallContact::Touch,
            }),
            &none,
        ),
        Error::WallsTouch
    );
    assert_eq!(
        super::status(
            refused(OffsetFailure::EdgeVanishes {
                edge: None,
                face: None,
            }),
            &none,
        ),
        Error::OffsetRefused {
            face: None,
            why: crate::OffsetRefusal::EdgeVanishes { closes: None },
        }
    );
    // an unresolved crossing says how it crosses (#14783), no longer a bare status
    assert_eq!(
        super::status(
            refused(OffsetFailure::LoopsCross {
                face: None,
                crossing: solidcore::error::offset::LoopCrossing::AtLoopVertex,
            }),
            &none,
        ),
        Error::OffsetRefused {
            face: None,
            why: crate::OffsetRefusal::LoopsCross {
                crossing: solidcore::error::offset::LoopCrossing::AtLoopVertex,
            },
        }
    );
    assert_eq!(super::status(up(1001), &none), Error::Status(1001));
    // a face's surface the offset cannot extend, by its refusal, with the longest extension
    // the kernel names (#18802), no longer a bare status
    let not_extended = |distance| SolidError::ExtendRefused {
        operation: "test",
        refusal: solidcore::surface::extend::ExtendRefusal::WeightVanishes,
        distance,
    };
    for largest in [None, Some(0.25)] {
        assert_eq!(
            super::status(not_extended(largest), &none),
            Error::OffsetRefused {
                face: None,
                why: crate::OffsetRefusal::NotExtended {
                    refusal: solidcore::surface::extend::ExtendRefusal::WeightVanishes,
                    largest,
                },
            }
        );
        // the refusal SolidCraft's fillets also read stays as it was
        assert_eq!(super::refusal(&not_extended(largest)), None);
    }
    assert_eq!(
        super::status(not_extended(Some(0.25)), &none).to_string(),
        "the offset is refused: a face's surface cannot be extended past its edges as far as \
         the faces beside it need to meet it: a weight of its B-spline would not stay \
         positive; an extension of 0.2500 works"
    );
}

/// Each of the kernel's other offset refusals as [`Error::OffsetRefused`] (#14783): its reason,
/// and its face by the index the call's lookup gives, `None` for a face it does not find or a
/// refusal that names none. Never the bare status they were before, and never the kernel's text
/// in place of a reason (#15035): a routine's own failure keeps its kind and the kernel's phrase.
#[test]
fn every_other_offset_refusal_says_why_and_where() {
    use crate::{OffsetRefusal as R, RecordEntity, Unsoundness};
    use solidcore::error::offset::{LoopCrossing, OffsetFailure as O, Unsoundness as K};
    use solidcore::error::ErrorKind;
    use solidcore::error::Failure;
    use solidcore::FaceId;
    let named = FaceId::from_index(3);
    let other = FaceId::from_index(4);
    // the call's lookup: face 3 is record face 7, face 4 is not the body's
    let index = |e: solidcore::EntityRef| {
        (e == solidcore::EntityRef::Face(named)).then_some(RecordEntity::Face(7))
    };
    let refused = |o: O| super::status(Failure::new("test", o).into_error(), &index);
    let cases = [
        // (the kernel's fold kind, but no fold: its own reason, not `WallFolds`)
        (
            O::NotCertified {
                face: named,
                distance: -2.0,
            },
            Some(7),
            R::NotCertified { distance: -2.0 },
        ),
        (
            O::Collapses {
                face: named,
                distance: -5.0,
                radius: 5.0,
            },
            Some(7),
            R::Collapses {
                distance: -5.0,
                radius: 5.0,
            },
        ),
        (
            O::WallsMeetAcross {
                face: named,
                distance: 1.0,
                largest: 1.0,
            },
            Some(7),
            R::WallsMeetAcross {
                distance: 1.0,
                largest: 1.0,
            },
        ),
        (
            O::LoopsCross {
                face: Some(named),
                crossing: LoopCrossing::SharesEdge,
            },
            Some(7),
            R::LoopsCross {
                crossing: LoopCrossing::SharesEdge,
            },
        ),
        (
            O::DistanceUnresolved {
                distance: 1e-9,
                resolution: 1e-6,
            },
            None,
            R::DistanceUnresolved {
                distance: 1e-9,
                resolution: 1e-6,
            },
        ),
        (
            O::ToleranceUnresolved { tolerance: 1e-13 },
            None,
            R::ToleranceUnresolved { tolerance: 1e-13 },
        ),
        (O::SeamOpened { face: named }, Some(7), R::SeamOpened),
        (O::ExactCurveUncut, None, R::ExactCurveUncut),
        (O::FacesApart { face: other }, None, R::FacesApart),
        (
            O::ReachUncertified { face: named },
            Some(7),
            R::ReachUncertified,
        ),
        (
            O::ReachUncertified { face: other },
            None,
            R::ReachUncertified,
        ),
        (
            O::LoopGapUncertified { face: Some(named) },
            Some(7),
            R::LoopGapUncertified,
        ),
        (
            O::LoopGapUncertified { face: None },
            None,
            R::LoopGapUncertified,
        ),
        // (#18252) a kept face beside a moved one that it meets nowhere near their edge's end
        (
            O::SideMissesFace {
                face: other,
                side: named,
                vertex: solidcore::VertexId::from_index(2),
                clear: 4.5,
            },
            None,
            R::SideMissesFace {
                side: Some(7),
                vertex: None,
                clear: 4.5,
            },
        ),
        // (#17882) the step between an open face and a round tangent to it
        (
            O::ShellTangentCurveUncertified,
            None,
            R::TangentGapUncertified,
        ),
        (
            O::Unsound {
                what: K::Check {
                    failures: 2,
                    first: Some((1, 4)),
                },
            },
            None,
            R::Unsound {
                what: Unsoundness::Check {
                    failures: 2,
                    first: Some((1, 4)),
                },
            },
        ),
        (
            O::Unsound {
                what: K::VolumeUndecided,
            },
            None,
            R::Unsound {
                what: Unsoundness::VolumeUndecided,
            },
        ),
        // a routine's own failure, so far only a phrase: its class, whether it is the kernel's
        // fault, and the kernel's words, as it said them when it arrived as text
        (
            O::Failed("the face has no surface"),
            None,
            R::Phrase {
                class: ErrorKind::Failed,
                defect: false,
                phrase: "the face has no surface".to_owned(),
            },
        ),
        (
            O::Missing("the face's surface"),
            None,
            R::Phrase {
                class: ErrorKind::Missing,
                defect: false,
                phrase: "the face's surface is missing".to_owned(),
            },
        ),
        (
            O::InvalidValue("the face has no outer face use"),
            None,
            R::Phrase {
                class: ErrorKind::InvalidInput,
                defect: false,
                phrase: "invalid input: the face has no outer face use".to_owned(),
            },
        ),
        (
            O::Inconsistent("an offset edge has no curve"),
            None,
            R::Phrase {
                class: ErrorKind::Failed,
                defect: true,
                phrase: "a consistency check failed: an offset edge has no curve".to_owned(),
            },
        ),
    ];
    for (o, face, why) in cases {
        let got = refused(o);
        assert_eq!(got, Error::OffsetRefused { face, why }, "{o:?}");
        assert!(!got.to_string().contains("status"), "{got}");
        // only a phrase arrives as one: every reason the kernel names is named here too
        let Error::OffsetRefused { why, .. } = &got else {
            panic!("not an offset refusal: {o:?}");
        };
        assert_eq!(matches!(why, R::Phrase { .. }), o.is_phrase(), "{o:?}");
    }
    // walls meeting across a square boss name the largest wall, not a radius of curvature
    let across = R::WallsMeetAcross {
        distance: 1.0,
        largest: 1.0,
    };
    assert_eq!(
        across.to_string(),
        "the wall reaches half the width between two opposite faces of a boss; the largest wall \
         that fits is 1"
    );
    // the wall it names is read to six decimals, not to the last digit of its arithmetic
    let across = R::WallsMeetAcross {
        distance: 3.0,
        largest: 2.1000000000000014,
    };
    assert!(
        across.to_string().ends_with("wall that fits is 2.1"),
        "{across}"
    );
    let collapses = R::Collapses {
        distance: -2.4000000000000004,
        radius: 2.1000000000000014,
    };
    assert_eq!(
        collapses.to_string(),
        "its offset by -2.4 collapses (a radius of curvature 2.1)"
    );
    // the face the kernel sets on a failure whose reason names none (a draft's face without a
    // surface) is the one said
    let what = "the face has no surface or no outer face use";
    let at = Failure::new("test", O::InvalidValue(what))
        .at(solidcore::EntityRef::Face(named))
        .into_error();
    assert_eq!(
        super::status(at, &index),
        Error::OffsetRefused {
            face: Some(7),
            why: R::Phrase {
                class: ErrorKind::InvalidInput,
                defect: false,
                phrase: format!("invalid input: {what}"),
            },
        }
    );
}

/// A reason ops does not name yet (one the kernel adds later) is said by its class and in the
/// kernel's words, never a bare status: [`super::unnamed`], the arm every unnamed reason takes,
/// keeps the kernel's class, whether it is a defect, and its own statement, and the error says
/// it.
#[test]
fn an_unnamed_offset_refusal_keeps_the_kernels_words() {
    use solidcore::error::offset::OffsetFailure;
    let o = OffsetFailure::ExactCurveUncut;
    let why = super::unnamed(&o);
    assert_eq!(
        why,
        crate::OffsetRefusal::Phrase {
            class: o.kind(),
            defect: o.is_defect(),
            phrase: o.to_string(),
        }
    );
    assert!(!o.to_string().is_empty());
    // one whose class has an error of its own (a new reason of the walls-touch, fold or
    // vanishing-edge kind) keeps taking it, as it did before it had a reason
    assert_eq!(
        super::by_kind(solidcore::error::ErrorKind::OffsetWallsTouch),
        Some(Error::WallsTouch)
    );
    assert_eq!(
        super::by_kind(solidcore::error::ErrorKind::OffsetFolds),
        Some(Error::WallFolds {
            largest: None,
            at: None
        })
    );
    assert_eq!(
        super::by_kind(solidcore::error::ErrorKind::OffsetEdgeVanishes),
        Some(Error::OffsetRefused {
            face: None,
            why: crate::OffsetRefusal::EdgeVanishes { closes: None },
        })
    );
    assert_eq!(super::by_kind(o.kind()), None);
    let e = Error::OffsetRefused { face: Some(2), why };
    assert_eq!(
        e.to_string(),
        format!("the offset is refused at face 2: {o}")
    );
}

/// `refusal` is what the offset operations give for a kernel error, with any face unnamed: the
/// same routing as `status`, which agrees with it on every kind of error (an offset refusal is
/// typed, in words from its fields; an error with no offset reason is the kernel's status).
#[test]
fn a_kernel_offset_refusal_is_typed_for_a_caller_without_an_order() {
    use solidcore::error::offset::{LoopCrossing, OffsetFailure, Unsoundness};
    use solidcore::error::Failure;
    let face = solidcore::FaceId::from_index(4);
    let failed = |o| Failure::new("offset::offset_executive::crossing_loops", o).into_error();
    let crossing = LoopCrossing::ThreeAtOnePoint;
    let e = super::refusal(&failed(OffsetFailure::LoopsCross {
        face: Some(face),
        crossing,
    }));
    assert_eq!(
        e,
        Some(Error::OffsetRefused {
            face: None,
            why: crate::OffsetRefusal::LoopsCross { crossing }
        })
    );
    assert_eq!(
        e.map(|e| e.to_string()).as_deref(),
        Some(
            "the offset is refused: its offset's loops cross in a way the offset cannot resolve: three loops cross at one point"
        )
    );
    let what = Unsoundness::NotManifoldSolid;
    assert_eq!(
        super::refusal(&failed(OffsetFailure::Unsound { what })).map(|e| e.to_string()),
        Some(format!("the offset is refused: {what}"))
    );
    assert_eq!(
        what.to_string(),
        "the body built is not a manifold solid, as its input was"
    );
    assert_eq!(
        super::refusal(&failed(OffsetFailure::Folds {
            face,
            distance: 2.0,
            largest: 1.0,
            at: None,
        })),
        Some(Error::WallFolds {
            largest: Some(1.0),
            at: None
        })
    );
    assert_eq!(super::refusal(&solidcore::SolidError::sm_err("x")), None);
    // `status` and `refusal` agree: `status` is the refusal, else the kernel's status
    let errors = [
        failed(OffsetFailure::Failed("x")),
        failed(OffsetFailure::InvalidValue("x")),
        failed(OffsetFailure::Folds {
            face,
            distance: 2.0,
            largest: 1.0,
            at: None,
        }),
        failed(OffsetFailure::NotCertified {
            face,
            distance: -1.0,
        }),
        failed(OffsetFailure::Collapses {
            face,
            distance: -2.0,
            radius: 1.5,
        }),
        failed(OffsetFailure::LoopsCross {
            face: Some(face),
            crossing,
        }),
        failed(OffsetFailure::SeamOpened { face }),
        failed(OffsetFailure::Unsound { what }),
        failed(OffsetFailure::ExactCurveUncut),
        solidcore::SolidError::sm_err("x"),
        solidcore::SolidError::Upstream {
            operation: "offset::x",
            code: solidcore::error::SM_ERR_OFFSET_WALLS_TOUCH,
            entity: None,
        },
    ];
    for e in errors {
        let expected = super::refusal(&e).unwrap_or_else(|| crate::error::status(e.clone()));
        assert_eq!(super::status(e.clone(), &|_| None), expected, "{e:?}");
    }
}

/// solidcraft#29646: a kernel error an offset types into a bare status inside its call (a shell
/// or a face move the kernel fails with no refusal of its own) leaves the kernel's own words for
/// the caller to take, as a call failing with the kernel's error does; the shell said only
/// "status 1001". A kernel error it types into a refusal of its own leaves none: the refusal
/// says why.
#[test]
fn an_offset_typing_a_kernel_error_into_a_bare_status_keeps_the_kernels_words() {
    all_fixes();
    let kernel = solidcore::SolidError::sm_err("offset::the_routine");
    let words = kernel.to_string();
    drop(session::take_failure_detail());
    let r: crate::Result<crate::Result<()>> =
        run("shell", move |_| Ok(Err(super::status(kernel, &|_| None))));
    let refused = r.unwrap().unwrap_err();
    assert!(refused.is_generic_kernel_failure(), "{refused:?}");
    assert_eq!(session::take_failure_detail(), Some(words));

    let typed = solidcore::error::Failure::new(
        "offset::the_routine",
        solidcore::error::offset::OffsetFailure::SeamOpened {
            face: solidcore::FaceId::from_index(0),
        },
    )
    .into_error();
    let r: crate::Result<crate::Result<()>> =
        run("shell", move |_| Ok(Err(super::status(typed, &|_| None))));
    assert!(!r.unwrap().unwrap_err().is_generic_kernel_failure());
    assert_eq!(session::take_failure_detail(), None);
}

/// A built body that fails what its input did not names the input's entity the kernel's check
/// names, by its index in the call's record order (#15035): an edge or vertex whose tolerance grew
/// past its certificate's bound comes from record edge, vertex or face `i`, with both numbers (of
/// an edge the order holds more than once, its first record edge). An entity the kernel names
/// none of, one the order does not hold, an edge or vertex of a caller without an order, or a
/// caller with no body at all leave it unnamed. The reasons that name no entity pass as the
/// kernel gives them.
#[test]
fn an_unsound_body_names_its_entity_by_record_index() {
    use crate::{OffsetRefusal as R, RecordEntity, Unsoundness};
    use solidcore::error::offset::{OffsetFailure as O, Unsoundness as K};
    use solidcore::error::{EntityRef, Failure};
    use solidcore::{EdgeId, FaceId, LoopId, VertexId};
    // record face 1 is kernel face 0, record edges 1 and 2 kernel edge 4, record vertex 2 kernel
    // vertex 3
    let order = Order {
        split_edges: 0,
        faces: vec![FaceId::from_index(2), FaceId::from_index(0)],
        edges: vec![
            EdgeId::from_index(9),
            EdgeId::from_index(4),
            EdgeId::from_index(4),
        ],
        vertices: vec![
            VertexId::from_index(1),
            VertexId::from_index(6),
            VertexId::from_index(3),
        ],
    };
    let failed = |what| Failure::new("test", O::Unsound { what }).into_error();
    let grown = |entity| K::ToleranceBeyondBound {
        entity,
        tolerance: 2e-4,
        bound: 1e-5,
    };
    let named = |face, entity| Error::OffsetRefused {
        face,
        why: R::Unsound {
            what: Unsoundness::ToleranceBeyondBound {
                entity,
                tolerance: 2e-4,
                bound: 1e-5,
            },
        },
    };
    let in_order = |what| super::status(failed(what), &super::in_order(&order));
    let edge = in_order(grown(Some(EntityRef::Edge(EdgeId::from_index(4)))));
    assert_eq!(edge, named(None, Some(RecordEntity::Edge(1))));
    assert_eq!(
        edge.to_string(),
        "the offset is refused: the tolerance at edge 1 of the input grew to 2e-4, past the 1e-5 \
         its certificate allows"
    );
    assert_eq!(
        in_order(grown(Some(EntityRef::Vertex(VertexId::from_index(3))))),
        named(None, Some(RecordEntity::Vertex(2)))
    );
    // a face is also the face the refusal is at
    assert_eq!(
        in_order(grown(Some(EntityRef::Face(FaceId::from_index(0))))),
        named(Some(1), Some(RecordEntity::Face(1)))
    );
    // none from the kernel, an edge the order does not hold, an entity no record index names
    for entity in [
        None,
        Some(EntityRef::Edge(EdgeId::from_index(7))),
        Some(EntityRef::Loop(LoopId::from_index(0))),
    ] {
        assert_eq!(in_order(grown(entity)), named(None, None), "{entity:?}");
    }
    let unnamed = named(None, None);
    assert_eq!(
        unnamed.to_string(),
        "the offset is refused: the tolerance of an edge or vertex grew to 2e-4, past the 1e-5 \
         its certificate allows"
    );
    // a caller with no body names none; one without an order names a face by its place among
    // the body's faces, and no edge or vertex
    assert_eq!(
        super::refusal(&failed(grown(Some(EntityRef::Edge(EdgeId::from_index(4)))))),
        Some(unnamed.clone())
    );
    let body = make_box([0.0; 3], [30.0, 20.0, 10.0]).unwrap();
    let b = body.lock();
    let (second, first_edge) = (b.face_list()[1], b.edge_list()[0]);
    let in_list = |what| super::status(failed(what), &super::in_list(&b));
    assert_eq!(
        in_list(grown(Some(EntityRef::Face(second)))),
        named(Some(1), Some(RecordEntity::Face(1)))
    );
    assert_eq!(in_list(grown(Some(EntityRef::Edge(first_edge)))), unnamed);
    // the reasons without an entity, each as the kernel says it
    let cases = [
        (
            K::Check {
                failures: 2,
                first: Some((1, 4)),
            },
            Unsoundness::Check {
                failures: 2,
                first: Some((1, 4)),
            },
        ),
        (K::GeometryUnchecked, Unsoundness::GeometryUnchecked),
        (
            K::LoopOrientationUndecided,
            Unsoundness::LoopOrientationUndecided,
        ),
        (K::LoopGapNotClosable, Unsoundness::LoopGapNotClosable),
        (K::NotManifoldSolid, Unsoundness::NotManifoldSolid),
        (K::VolumeNotPositive, Unsoundness::VolumeNotPositive),
        (K::VolumeUndecided, Unsoundness::VolumeUndecided),
    ];
    for (kernel, ops) in cases {
        let e = in_order(kernel);
        assert_eq!(
            e,
            Error::OffsetRefused {
                face: None,
                why: R::Unsound { what: ops },
            }
        );
        assert_eq!(e.to_string(), format!("the offset is refused: {kernel}"));
    }
}

/// A face whose surface the kernel's room test cannot measure (an offset surface): the room
/// test's answer maps to `Unsupported`, not to a room or `NoRoom`.
#[test]
fn an_unmeasurable_face_is_unsupported() {
    all_fixes();
    let r = run("unmeasurable", |k| {
        let mut b = solidcore::primitive::api_primitives::create_box(
            k,
            solidcore::Vec3::ZERO,
            20.0,
            20.0,
            20.0,
        )?;
        let f = b.face_list()[0];
        let base = b
            .face(f)?
            .surface
            .clone()
            .ok_or(solidcore::SolidError::sm_err("test"))?;
        let off = solidcore::surface::offset_surface::OffsetSurface::new(k, 0.0, base, true, 0)?;
        b.face_mut(f)?.surface = Some(solidcore::surface::surface::Surface::from(off));
        super::room(k, &mut b, &[], 2.0)
    })
    .unwrap();
    assert!(matches!(r, Err(Error::Unsupported(_))), "{r:?}");
}

/// A block with every face flipped is manifold but faces inward: an inward shell and faces
/// moved in are refused (the room test would read "inward" outward), the body as it came in.
#[test]
fn an_inside_out_body_is_refused() {
    all_fixes();
    let b = make_box([0.0; 3], [20.0, 20.0, 20.0]).unwrap();
    {
        let mut br = b.lock();
        for f in br.face_list().to_vec() {
            solidcore::topology::face::p1::flip_face_orientation(&mut br, f).unwrap();
        }
    }
    let o = order(&b);
    let before = b.to_smb(false).unwrap();
    assert_eq!(shell(&b, &o, &[], -15.0), Err(Error::Argument));
    // the proved contract named: still refused (the plain contract takes orientation as given)
    assert_eq!(
        shell_with(&b, &o, &[], -15.0, Contract::Proved),
        Err(Error::Argument)
    );
    assert_eq!(offset_faces(&b, &o, &[0], -2.0), Err(Error::Argument));
    assert_eq!(b.to_smb(false).unwrap(), before);
}

/// `closed` is the body `proved` is: the same record (geometry, topology, canonical order), and
/// then the same `.smb` bytes. The bytes are compared only after the record: a proof's first step
/// gives every use on a face its UV trim (`give_missing_trims`), so the body the proved contract
/// makes carries those trims and the body the plain contract makes does not yet. Making the record
/// gives a body the same trims (`Body::to_record`), and from then on the two are byte for byte the
/// same: the trims are the only difference, and they are made when the record is.
fn same_body(closed: &Body, proved: &Body) {
    assert_eq!(closed.to_record().unwrap().0, proved.to_record().unwrap().0);
    assert_eq!(closed.to_smb(false).unwrap(), proved.to_smb(false).unwrap());
}

/// Under the plain contract a face move takes its input as given and proves no result: for a
/// valid solid the body is the one the proved contract makes (moved in, so the room test runs,
/// and turned), and a closed sheet's offset is too ([`same_body`]).
#[test]
fn faces_moved_under_closed_give_the_proved_body() {
    all_fixes();
    let (proved, closed) = (block(), block());
    let o = order(&proved);
    let t = top(&proved, &o);
    offset_faces(&proved, &o, &[t], -2.0).unwrap();
    offset_faces_with(&closed, &o, &[t], -2.0, Contract::Closed).unwrap();
    same_body(&closed, &proved);
    closed.check_solid().unwrap();

    let (proved, closed) = (block(), block());
    let motion = Motion {
        translate: [0.0, 0.0, 1.0],
        origin: [15.0, 10.0, 10.0],
        axis: [1.0, 0.0, 0.0],
        angle: 0.1,
    };
    assert!(transform_face(
        &proved,
        &o,
        t,
        motion.translate,
        motion.origin,
        motion.axis,
        motion.angle
    )
    .unwrap());
    assert!(transform_face_with(&closed, &o, t, motion, Contract::Closed).unwrap());
    same_body(&closed, &proved);
    closed.check_solid().unwrap();
    // a closed sheet (the block's six faces) offset onto the offset solid
    let (proved, closed) = (block(), block());
    offset_sheet(&proved, 1.0).unwrap();
    offset_sheet_with(&closed, 1.0, Contract::Closed).unwrap();
    same_body(&closed, &proved);
}

/// A 90.5 x 52 x 50 box less a tunnel lofted (degree 2) from a circle r 16 about (4, -5) on its
/// floor, through a circle r 13.5 on the plane through its edges x = 69, z = 0 and
/// x = -21.5, z = 50, to a circle r 11.07 about y = -4.5, z = 34 on its side x = 69: the body
/// of #14062, the sections as SolidCraft traced them. The loft face's seam runs from the
/// floor circle's one vertex, (4, 11, 0), to the side circle's.
fn box_with_a_lofted_tunnel() -> Body {
    let circle =
        |center: [f64; 3], axis: [f64; 3], reference: [f64; 3], radius: f64, start: f64| {
            vec![crate::sweep::Curve::Arc {
                center,
                axis,
                reference,
                radius,
                start,
                end: start + 2.0 * PI,
            }]
        };
    let tunnel = crate::sweep::loft(
        &[
            circle(
                [4.0, -5.0, 0.0],
                [0.0, 0.0, -1.0],
                [1.0, 0.0, 0.0],
                16.0,
                -PI / 2.0,
            ),
            circle(
                [27.538758280222268, -5.747400290549194, 22.90676338109267],
                [-0.48358862132842667, 0.0, -0.8752954046044522],
                [0.0, 1.0, 0.0],
                13.503737308981044,
                -2.0 * PI,
            ),
            circle(
                [69.0, -4.5, 34.0],
                [-1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                11.067971810589327,
                -2.0 * PI,
            ),
        ],
        2,
        true,
    )
    .unwrap();
    let block = make_box([-21.5, -30.5, 0.0], [90.5, 52.0, 50.0]).unwrap();
    crate::boolean::boolean(block, tunnel, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// #14062: the box with a lofted tunnel shelled t inward, open at its side x = 69. The
/// tunnel's floor edge is closed, its one vertex where the loft's seam meets the floor, and
/// the offsets of the loft face and the floor meet on a closed curve whose seam is that
/// vertex's offset: the inner floor's hole edge. Shelled, the body is the outer box and
/// tunnel (6 planes, the side split into a frame and a ring round the tunnel, and the loft
/// face) and the inner box and tunnel (5 planes and the loft's offset): 14 faces; 12 + 12
/// box edges and 3 + 3 tunnel edges (two circles and a seam each): 30 edges; 8 + 8 corners
/// and 2 + 2 seam ends: 20 vertices; one shell. The hole edge lies on z = t and at t from
/// the loft face wherever the planes x = c cross it. SMLib's full check is
/// [`a_box_with_a_lofted_tunnel_shelled_passes_the_full_check`]'s.
#[test]
fn a_box_with_a_lofted_tunnel_shells_open_at_its_side() {
    use solidcore::query::api_queries::{edge_bounding_box, edge_plane_crossings, PlaneCrossing};
    use solidcore::{Point3, Vec3};
    all_fixes();
    for t in [0.5, 1.0, 2.0] {
        let b = box_with_a_lofted_tunnel();
        let o = order(&b);
        // the loft face, the one face not flat along an axis
        let loft = face(&b, &o, |bx| {
            let size = bx.max() - bx.min();
            size.x > 1.0 && size.y > 1.0 && size.z > 1.0
        });
        let input = b.copy().unwrap();
        let input_order = order(&input);
        shell(&b, &o, &[through(&b, &o, [69.0, -25.0, 10.0])], -t).unwrap();
        assert_eq!(b.counts().unwrap(), [14, 30, 20], "t {t}");
        assert_eq!(b.to_record().unwrap().0.shells.len(), 1, "t {t}");
        assert!(b.is_manifold_solid().unwrap());
        b.check_solid().unwrap();

        let k = Kernel::default();
        let brep = b.lock();
        let hole: Vec<_> = brep
            .edge_list()
            .iter()
            .copied()
            .filter(|&e| {
                let bx = edge_bounding_box(&k, &brep, e, true).unwrap();
                let size = bx.max() - bx.min();
                size.x > 1.0 && size.y > 1.0 && (bx.min().z - t).abs() < 1e-3 && size.z < 1e-3
            })
            .collect();
        assert_eq!(hole.len(), 1, "t {t}: inner floor hole edges {hole:?}");
        let tol = brep.edge(hole[0]).unwrap().tolerance + brep.tolerance();
        for c in [-8.0, 4.0, 16.0] {
            let crossings = edge_plane_crossings(
                &k,
                &brep,
                hole[0],
                Point3::new(c, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
            )
            .unwrap();
            assert_eq!(crossings.len(), 2, "t {t}, x = {c}: {crossings:?}");
            for crossing in crossings {
                let PlaneCrossing::Point(at) = crossing else {
                    panic!("t {t}, x = {c}: the edge runs along the plane");
                };
                let p = [at.point.x, at.point.y, at.point.z];
                assert!((p[2] - t).abs() <= tol, "t {t}: {p:?} off z = t");
                let d = input.face_distances(&input_order, loft, &[p]).unwrap()[0].unwrap();
                assert!(
                    (d - t).abs() <= tol,
                    "t {t}: {p:?} at {d} from the loft face"
                );
            }
        }
    }
}

/// #14062: the box with a lofted tunnel shelled t inward with its floor (z = 0) or its top
/// (z = 50) open instead of its side. The tunnel's floor edge mates as with the side open.
/// Floor open: the side keeps its offset ring round the tunnel, 14 faces as with the side
/// open; top open: the top has no hole to split it, 13 faces. Both 30 edges, 20 vertices,
/// one shell.
#[test]
fn a_box_with_a_lofted_tunnel_shells_open_at_its_floor_or_top() {
    all_fixes();
    for (open, faces) in [([60.0, -25.0, 0.0], 14), ([60.0, -25.0, 50.0], 13)] {
        for t in [1.0, 2.0] {
            let b = box_with_a_lofted_tunnel();
            let o = order(&b);
            shell(&b, &o, &[through(&b, &o, open)], -t).unwrap();
            assert_eq!(b.counts().unwrap(), [faces, 30, 20], "{open:?} t {t}");
            assert_eq!(b.to_record().unwrap().0.shells.len(), 1, "{open:?} t {t}");
            assert!(b.is_manifold_solid().unwrap(), "{open:?} t {t}");
            b.check_solid().unwrap();
        }
    }
}

/// #17608: the box with a lofted tunnel passes the full check when shelled with the floor,
/// top or side open. The offset loft's seam must end at the rim's vertex: a vertex more than
/// 1e-9 beside the net's seam fails test #36 ("Face Near missing Seam").
#[test]
fn a_box_with_a_lofted_tunnel_shelled_passes_the_full_check() {
    all_fixes();
    let floor = [60.0, -25.0, 0.0];
    let top = [60.0, -25.0, 50.0];
    let side = [69.0, -25.0, 10.0];
    let cases = [
        (floor, 1.0),
        (floor, 2.0),
        (top, 1.0),
        (top, 2.0),
        (side, 0.5),
        (side, 1.0),
        (side, 2.0),
    ];
    let mut failed = Vec::new();
    for (open, t) in cases {
        let b = box_with_a_lofted_tunnel();
        let o = order(&b);
        shell(&b, &o, &[through(&b, &o, open)], -t).unwrap();
        let report = b.check(crate::CheckLevel::All).unwrap();
        if report.failures != 0 {
            failed.push(format!("{open:?} t {t}: {}", report.text));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// #23056's sections: the 16 control points of a closed uniform cubic spline round an ellipse
/// 60 x 40 and one 50 x 32, as SolidCraft's sketch gave them (x across, z up).
const WIDE_ELLIPSE: [[f64; 2]; 16] = [
    [0.0, 40.0],
    [22.961, 36.9552],
    [42.4264, 28.2843],
    [55.4328, 15.3073],
    [60.0, 0.0],
    [55.4328, -15.3073],
    [42.4264, -28.2843],
    [22.961, -36.9552],
    [0.0, -40.0],
    [-22.961, -36.9552],
    [-42.4264, -28.2843],
    [-55.4328, -15.3073],
    [-60.0, 0.0],
    [-55.4328, 15.3073],
    [-42.4264, 28.2843],
    [-22.961, 36.9552],
];
const NARROW_ELLIPSE: [[f64; 2]; 16] = [
    [0.0, 32.0],
    [19.1342, 29.5641],
    [35.3553, 22.6274],
    [46.194, 12.2459],
    [50.0, 0.0],
    [46.194, -12.2459],
    [35.3553, -22.6274],
    [19.1342, -29.5641],
    [0.0, -32.0],
    [-19.1342, -29.5641],
    [-35.3553, -22.6274],
    [-46.194, -12.2459],
    [-50.0, 0.0],
    [-46.194, 12.2459],
    [-35.3553, 22.6274],
    [-19.1342, 29.5641],
];

/// The closed uniform cubic spline of the control points `cvs` on the plane y = `y`, as one
/// curve of its 16 Bézier pieces (`knots` 0..16, each inner one triple), the form SolidCraft
/// lofts. It starts at the spline's point at control point 2, (P1 + 4 P2 + P3) / 6, and runs
/// towards control point 1, as SolidCraft traced it: the loft's seam runs from there on the
/// first section to the same point on the second.
fn closed_spline_section(cvs: &[[f64; 2]; 16], y: f64) -> Vec<crate::sweep::Curve> {
    // the control points from 2 backwards: q(j) = P(2 - j), periodically
    let q = |j: usize| {
        let [x, z] = cvs[(18 - j % 16) % 16];
        [x, y, z]
    };
    let mix = |w: [f64; 3], p: [[f64; 3]; 3]| -> [f64; 4] {
        let s = w[0] + w[1] + w[2];
        let c = |i: usize| (w[0] * p[0][i] + w[1] * p[1][i] + w[2] * p[2][i]) / s;
        [c(0), c(1), c(2), 1.0]
    };
    let mut points = Vec::new();
    for j in 0..16 {
        // piece j between the knots of q(j) and q(j + 1): its first three Bézier points
        let (before, here, after) = (q(j + 15), q(j), q(j + 1));
        points.push(mix([1.0, 4.0, 1.0], [before, here, after]));
        points.push(mix([0.0, 2.0, 1.0], [before, here, after]));
        points.push(mix([0.0, 1.0, 2.0], [before, here, after]));
    }
    points.push(points[0]);
    let mut knots = vec![0.0; 4];
    for i in 1..16 {
        knots.extend([f64::from(i); 3]);
    }
    knots.extend([16.0; 4]);
    vec![crate::sweep::Curve::Nurbs {
        degree: 3,
        points,
        knots,
    }]
}

/// #23056: the ruled loft of [`WIDE_ELLIPSE`] at y = 0 and [`NARROW_ELLIPSE`] at y = 60, one
/// closed face whose seam runs from (41.35, 0, 27.57) to (34.46, 60, 22.05), thickened 3 to
/// its outside. The wall is the loft face, its offset and a ruled wall at each end, each closed
/// on itself with a seam of its own.
fn thickened_closed_loft() -> Body {
    let (wall, _) = crate::sweep::loft_sheet(
        &[
            closed_spline_section(&WIDE_ELLIPSE, 0.0),
            closed_spline_section(&NARROW_ELLIPSE, 60.0),
        ],
        1,
    )
    .unwrap();
    thicken(&wall, 3.0, false).unwrap();
    wall
}

/// #23056: a box x 15..45, y 30..70, z 0..60 cut from the top of [`thickened_closed_loft`]
/// crosses the seams of the loft face and of its offset at y = 30, and takes the seam of the
/// wall at y = 60 away. The notch adds the box's planes x = 15, x = 45 and y = 30 to the
/// wall's four faces (the box's other sides miss the wall: at z = 0 it lies beyond x = 50), and
/// the loft face and its offset still go all the way round below y = 30, each one face with
/// its seam: seven faces, one closed solid, which SMLib's full check takes. The part of the
/// wall inside the box, cut across the same seams, passes it too, and the two together are
/// the wall: their volumes add up to its volume, within twice the volumes' accuracy (1e-8
/// each). The offset face's seam was its lift from the exact offset, up to 8.5e-7 off the
/// certified net that replaced that offset, so the notch's corner on it lay that far beside
/// the net's seam, and test #36 ("Face Near missing Seam") failed.
#[test]
fn a_box_cut_across_the_seam_of_a_thickened_closed_loft_passes_the_full_check() {
    all_fixes();
    let wall = thickened_closed_loft();
    let report = wall.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "the wall: {}", report.text);
    let whole = volume(&wall);
    let notch = || make_box([15.0, 30.0, 0.0], [30.0, 40.0, 60.0]).unwrap();
    let inside =
        crate::boolean::boolean(wall.copy().unwrap(), notch(), crate::BooleanOp::Intersect)
            .unwrap()
            .unwrap();
    let cut = crate::boolean::boolean(wall, notch(), crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    assert!(cut.is_manifold_solid().unwrap());
    assert_eq!(cut.counts().unwrap()[0], 7);
    let report = cut.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "the notched wall: {}", report.text);
    let report = inside.check(crate::CheckLevel::All).unwrap();
    assert!(
        report.is_valid(),
        "the wall inside the box: {}",
        report.text
    );
    let parts = volume(&cut) + volume(&inside);
    assert!(rel(parts, whole) < 2e-8, "{parts} vs {whole}");
}

/// #23056: [`thickened_closed_loft`] split by the plane x = 38 or z = 25, each crossing the
/// seams of the loft face and of its offset (x 41.35 to 34.46, z 27.57 to 22.05 along the
/// loft's), gives two closed solids that SMLib's full check takes, and that together are the
/// wall: their volumes add up to its volume, within twice the volumes' accuracy (1e-8 each).
#[test]
fn splits_across_the_seam_of_a_thickened_closed_loft_pass_the_full_check() {
    use crate::split::{split_body, Tool};
    use solidcore_record::brep::Surface as RecordSurface;
    all_fixes();
    let x38 = Tool {
        surface: RecordSurface::Plane {
            origin: [38.0, 0.0, 0.0],
            u_axis: [0.0, 1.0, 0.0],
            v_axis: [0.0, 0.0, 1.0],
        },
        domain: [[-10.0, 70.0], [-60.0, 60.0]],
    };
    let z25 = Tool {
        surface: RecordSurface::Plane {
            origin: [0.0, 0.0, 25.0],
            u_axis: [1.0, 0.0, 0.0],
            v_axis: [0.0, 1.0, 0.0],
        },
        domain: [[-80.0, 80.0], [-10.0, 70.0]],
    };
    for (name, plane) in [("x = 38", x38), ("z = 25", z25)] {
        let wall = thickened_closed_loft();
        let whole = volume(&wall);
        let (a, b) = split_body(&wall, &plane).unwrap().unwrap();
        let halves = volume(&a) + volume(&b);
        assert!(rel(halves, whole) < 2e-8, "{name}: {halves} vs {whole}");
        for half in [a, b] {
            assert!(half.is_manifold_solid().unwrap(), "{name}");
            let report = half.check(crate::CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{name}: {}", report.text);
        }
    }
}

/// The rounded rectangle `x` in [x0, x1], `z` in [z0, z1] with corners of radius 8 on the plane
/// y = `y`, counter-clockwise about -y from its bottom side's start, as SolidCraft places a
/// sketch on x = (1, 0, 0), y = (0, 0, 1).
fn rounded_section(x0: f64, x1: f64, z0: f64, z1: f64, y: f64) -> Vec<crate::sweep::Curve> {
    use crate::sweep::Curve;
    let r = 8.0;
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line {
        start: [a[0], y, a[1]],
        end: [b[0], y, b[1]],
    };
    let arc = |c: [f64; 2], start: f64| Curve::Arc {
        center: [c[0], y, c[1]],
        axis: [0.0, -1.0, 0.0],
        reference: [1.0, 0.0, 0.0],
        radius: r,
        start,
        end: start + PI / 2.0,
    };
    vec![
        line([x0 + r, z0], [x1 - r, z0]),
        arc([x1 - r, z0 + r], -PI / 2.0),
        line([x1, z0 + r], [x1, z1 - r]),
        arc([x1 - r, z1 - r], 0.0),
        line([x1 - r, z1], [x0 + r, z1]),
        arc([x0 + r, z1 - r], PI / 2.0),
        line([x0, z1 - r], [x0, z0 + r]),
        arc([x0 + r, z0 + r], PI),
    ]
}

/// #21215's sections: the tube's, x in [0, 100], z in [0, 100], and the flare's far end,
/// x in [-28, 100], z in [0, 128], both with corners of radius 8.
const TUBE: [f64; 4] = [0.0, 100.0, 0.0, 100.0];
const FLARE: [f64; 4] = [-28.0, 100.0, 0.0, 128.0];

/// #21215's flare: the ruled loft from [`TUBE`]'s section at y = -80 to [`FLARE`]'s at y = -150.
fn flare() -> Body {
    let [a, b, c, d] = TUBE;
    let [e, f, g, h] = FLARE;
    crate::sweep::loft(
        &[
            rounded_section(a, b, c, d, -80.0),
            rounded_section(e, f, g, h, -150.0),
        ],
        1,
        true,
    )
    .unwrap()
}

/// #21215: [`TUBE`]'s section extruded from y = 0 to y = -80, joined to [`flare`]: one body,
/// the round corners of the tube and the flare meeting at the crease y = -80.
fn tube_joined_to_a_flare() -> Body {
    let [a, b, c, d] = TUBE;
    let tube = crate::sweep::extrude(
        &rounded_section(a, b, c, d, 0.0),
        [0.0, -1.0, 0.0],
        80.0,
        0.0,
        crate::sweep::DraftCorner::Curvature,
        true,
    )
    .unwrap();
    crate::boolean::boolean(tube, flare(), crate::BooleanOp::Union)
        .unwrap()
        .unwrap()
}

/// The volume of the part of the tube's erosion by `t` (its inset section, swept along y) past
/// y = -80 that lies outside the flare's erosion: per slice y, the inset section's area outside
/// the flare's erosion section, integrated by Simpson's rule from y = -80 to y = -80 - 0.4 t
/// (past every crease's wedge, t tan(lean / 2) deep: under 0.27 t for the steepest lean,
/// atan(0.4 sqrt 2), where the round between the two flared sides leans both ways). Both
/// are convex: a section of an erosion is the intersection of the half-planes the supporting
/// planes moved in by t cut from it, here those at the outward normals of 65 angles a quarter
/// turn (each straight side's among them). A ruling of the flare joins its sections' points of
/// one outward normal angle phi, and its supporting plane's normal is (cos phi, a, sin phi),
/// square to the ruling.
#[allow(clippy::disallowed_methods)] // the oracle's own arithmetic, not ops geometry
fn erosion_wedge(t: f64) -> f64 {
    const STEPS: usize = 64;
    const SLICES: usize = 64;
    // the point of section `s` (x0, x1, z0, z1) whose outward normal is at angle phi
    let support = |s: [f64; 4], phi: f64| -> [f64; 2] {
        let (sin, cos) = det::sin_cos(phi);
        let pick = |c: f64, lo: f64, hi: f64| {
            if c > 1e-12 {
                hi - 8.0
            } else if c < -1e-12 {
                lo + 8.0
            } else {
                (lo + hi) / 2.0
            }
        };
        [
            pick(cos, s[0], s[1]) + 8.0 * cos,
            pick(sin, s[2], s[3]) + 8.0 * sin,
        ]
    };
    let angles: Vec<f64> = (0..4)
        .flat_map(|q| (0..=STEPS).map(move |i| (q * STEPS + i) as f64 * PI / (2 * STEPS) as f64))
        .collect();
    // the half-planes a x + b z <= c
    let tube: Vec<[f64; 3]> = angles
        .iter()
        .map(|&phi| {
            let p = support(TUBE, phi);
            [
                det::cos(phi),
                det::sin(phi),
                det::cos(phi) * p[0] + det::sin(phi) * p[1] - t,
            ]
        })
        .collect();
    let flare_at = |y: f64| -> Vec<[f64; 3]> {
        angles
            .iter()
            .map(|&phi| {
                let (p, q) = (support(TUBE, phi), support(FLARE, phi));
                let (cos, sin) = (det::cos(phi), det::sin(phi));
                let a = (cos * (q[0] - p[0]) + sin * (q[1] - p[1])) / 70.0;
                let n = (1.0 + a * a).sqrt();
                let at = (cos * p[0] + a * -80.0 + sin * p[1]) / n - t - a / n * y;
                [cos / n, sin / n, at]
            })
            .collect()
    };
    let clip = |poly: Vec<[f64; 2]>, [a, b, c]: [f64; 3]| -> Vec<[f64; 2]> {
        let mut out = Vec::new();
        for (k, &p) in poly.iter().enumerate() {
            let q = poly[(k + 1) % poly.len()];
            let (fp, fq) = (a * p[0] + b * p[1] - c, a * q[0] + b * q[1] - c);
            if fp <= 0.0 {
                out.push(p);
            }
            if (fp < 0.0 && fq > 0.0) || (fq < 0.0 && fp > 0.0) {
                let u = fp / (fp - fq);
                out.push([p[0] + u * (q[0] - p[0]), p[1] + u * (q[1] - p[1])]);
            }
        }
        out
    };
    let shoelace = |poly: &[[f64; 2]]| -> f64 {
        (0..poly.len())
            .map(|k| {
                let (p, q) = (poly[k], poly[(k + 1) % poly.len()]);
                p[0] * q[1] - q[0] * p[1]
            })
            .sum::<f64>()
            / 2.0
    };
    let big = vec![[-1e3, -1e3], [1e3, -1e3], [1e3, 1e3], [-1e3, 1e3]];
    let inset = tube.iter().fold(big, |poly, &h| clip(poly, h));
    let outside = |y: f64| {
        let both = flare_at(y).into_iter().fold(inset.clone(), |poly, h| {
            if poly.is_empty() {
                poly
            } else {
                clip(poly, h)
            }
        });
        shoelace(&inset) - shoelace(&both)
    };
    let h = 0.4 * t / SLICES as f64;
    (0..=SLICES)
        .map(|k| {
            let weight = if k == 0 || k == SLICES {
                1.0
            } else if k % 2 == 1 {
                4.0
            } else {
                2.0
            };
            weight * outside(-80.0 - k as f64 * h)
        })
        .sum::<f64>()
        * h
        / 3.0
}

/// #21215: [`tube_joined_to_a_flare`] shelled t inward, open at both ends (y = 0 and
/// y = -150), is a valid solid. At the crease the flare's top and its side x = 0 lean out
/// atan 0.4 from the tube's, and the round between them runs along (-28, -70, 28): the
/// offsets of the tube's round and side and of the flare's round and side, each pair tangent,
/// cross the tube's side's offset at two points, the flare's round's offset meeting it along
/// a curve between them. Each wall is convex, so its inward offset is its erosion, and the
/// cavity at the crease, which is concave from outside, is the union of the two. The
/// material is then the tube's shell (open at y = 0, with a wall t thick at y = -80) and the
/// flare's (open at both ends), less that wall (t times the tube's inset section) and less
/// the part of the tube's erosion past y = -80 outside the flare's ([`erosion_wedge`]).
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_tube_joined_to_a_flared_loft_shells_open_at_both_ends() {
    all_fixes();
    let inset = |t: f64| det::powi(100.0 - 2.0 * t, 2) - (4.0 - PI) * det::powi(8.0 - t, 2);
    for t in [2.0, 6.0] {
        let b = tube_joined_to_a_flare();
        let o = order(&b);
        let ends = [
            through(&b, &o, [50.0, 0.0, 50.0]),
            through(&b, &o, [50.0, -150.0, 50.0]),
        ];
        shell(&b, &o, &ends, -t).unwrap_or_else(|e| panic!("t {t}: {e:?}"));
        let report = b.check(crate::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "t {t}: {}", report.text);

        let alone = flare();
        let fo = order(&alone);
        let flare_ends = [
            through(&alone, &fo, [50.0, -80.0, 50.0]),
            through(&alone, &fo, [50.0, -150.0, 50.0]),
        ];
        shell(&alone, &fo, &flare_ends, -t).unwrap();
        let tube = 80.0 * inset(0.0) - (80.0 - t) * inset(t);
        let want = tube + volume(&alone) - t * inset(t) - erosion_wedge(t);
        assert!(
            rel(volume(&b), want) < 1e-7,
            "t {t}: {} vs {want}",
            volume(&b)
        );
    }
}

/// Drafts against closed forms (SolidCraft's `draft_*` cases, on record face indices), the oblique
/// neutral plane's, and the refusals.
mod drafts {
    use super::{all_fixes, block, face, order, rel, top, volume, ABC};
    use crate::offset::{draft, draft_with, mark_moved, moved_faces};
    use crate::{make_box, make_cone, make_cylinder, Contract, Error, Order};
    use solidcore::geom::attribute::{ids, Attribute, Behavior};
    use solidcore::math::det;
    use solidcore::EntityRef;
    use std::f64::consts::PI;

    const Z: [f64; 3] = [0.0, 0.0, 1.0];

    // The closed forms' angles and tangents as numbers (ops computes no trigonometry, its
    // tests included): each the double nearest its expression.
    /// 5 degrees, radians.
    const FIVE: f64 = 0.087_266_462_599_716_47;
    /// tan 5 degrees.
    const TAN_FIVE: f64 = 0.087_488_663_525_924_01;
    /// 10 degrees, radians.
    const TEN: f64 = 0.174_532_925_199_432_95;
    /// tan 10 degrees.
    const TAN_TEN: f64 = 0.176_326_980_708_464_98;
    /// tan 0.1.
    const TAN_TENTH: f64 = 0.100_334_672_085_450_55;
    /// tan(phi), sin(phi) = sin(5 degrees) / 0.8: the turn about a hinge at sin(alpha) = 0.8
    /// to the pull that leaves a face at 5 degrees to it.
    const TAN_OBLIQUE: f64 = 0.109_597_020_255_368_76;
    /// tan(atan(-0.1) - 5 degrees).
    const TAN_CONE: f64 = -0.189_143_454_329_318_9;

    fn five() -> f64 {
        FIVE
    }

    /// The record index (through `o`) of the block's side flat at `x = at` (`axis` 0) or
    /// `y = at` (1).
    fn side(b: &crate::Body, o: &Order, axis: usize, at: f64) -> usize {
        face(b, o, |bx| {
            let c = |p: solidcore::Vec3| [p.x, p.y][axis];
            (c(bx.min()) - at).abs() < 1e-9 && (c(bx.max()) - at).abs() < 1e-9
        })
    }

    /// The record index (through `o`) of the face of `b` that is no plane: its tight box is
    /// not flat on any axis.
    fn curved(b: &crate::Body, o: &Order) -> usize {
        face(b, o, |bx| {
            let (lo, hi) = (bx.min(), bx.max());
            hi.x - lo.x > 1e-6 && hi.y - lo.y > 1e-6 && hi.z - lo.z > 1e-6
        })
    }

    /// The four sides drafted 5 degrees about the bottom, pulled up, leaning in: the section
    /// at height z is (a - 2 z s)(b - 2 z s), s = tan 5 degrees, so
    /// V = abh - (a + b) h^2 s + (4/3) h^3 s^2.
    #[test]
    fn the_sides_of_a_block() {
        all_fixes();
        let b = block();
        let o = order(&b);
        let sides = [
            side(&b, &o, 0, 0.0),
            side(&b, &o, 0, 30.0),
            side(&b, &o, 1, 0.0),
            side(&b, &o, 1, 20.0),
        ];
        draft(&b, &o, &sides, [0.0; 3], Z, Z, five()).unwrap();
        let (a, w, h, s) = (30.0, 20.0, 10.0, TAN_FIVE);
        let v = a * w * h - (a + w) * h * h * s + 4.0 / 3.0 * h * h * h * s * s;
        assert!(rel(volume(&b), v) < 1e-9, "{} {v}", volume(&b));
        assert_eq!(b.counts().unwrap()[0], 6);
    }

    /// #32349: a 60 x 40 x 25 block hollowed to walls 3 thick with its top open, then its four
    /// sides drafted about the bottom, leaning in by `s = (t - w) / c` per unit of height, so
    /// that at the top they reach `w` short of the inner walls: `w` 0, the walls end in knife
    /// edges at the top; -0.0001 and -0.01, just past them; -3 (scale 1), from half way down.
    /// The issue's rows: scales 0.01, 1 and 1000, at the origin and moved to (100000, -200000,
    /// 50000). The tops of the walls go, and the drafted sides cut the inner walls from the
    /// height `z* = t / s` up: the block drafted whole, less the cavity where it lies inside it.
    /// With the section `A(z) = (a - 2 s z)(b - 2 s z)` and `F(p, q)` its integral from `p` to
    /// `q`, `V = F(0, c) - (a - 2t)(b - 2t)(z* - t) - F(z*, c)`. The draft refused them all: the
    /// walls as meeting along a line, the top of the walls turned inside out, or the drafted
    /// face as cutting through the inner wall. Moved far, a coordinate rounds by about
    /// 1e5 x 2^-52 = 2.2e-11, which over the small block's 1.3 mm2 of faces is 3e-11 mm3, 2.4e-9
    /// of its volume: the bound is 1e-8 there and 1e-9 elsewhere.
    #[test]
    fn a_shelled_blocks_sides_drafted_past_its_walls_cut_them_down() {
        all_fixes();
        // (scale, w, atan s): each angle the double nearest atan((t - w) / c)
        let rows = [
            (0.01, 0.0, 0.119_428_926_018_338_45),
            (0.01, -0.0001, 0.119_823_229_106_589_41),
            (0.01, -0.01, 0.158_655_262_186_401_4),
            (1.0, 0.0, 0.119_428_926_018_338_45),
            (1.0, -0.0001, 0.119_432_869_234_138_18),
            (1.0, -0.01, 0.119_823_229_106_589_41),
            (1.0, -3.0, 0.235_544_980_720_863_33),
            (1000.0, 0.0, 0.119_428_926_018_338_45),
            (1000.0, -0.0001, 0.119_428_929_961_556_13),
            (1000.0, -0.01, 0.119_429_320_340_086_37),
        ];
        for (k, w, angle) in rows {
            for at in [[0.0; 3], [100_000.0, -200_000.0, 50_000.0]] {
                let (a, b, c, t) = (60.0 * k, 40.0 * k, 25.0 * k, 3.0 * k);
                let s = (t - w) / c;
                let section = |p: f64, q: f64| {
                    a * b * (q - p) - (a + b) * s * (q * q - p * p)
                        + 4.0 / 3.0 * s * s * (q * q * q - p * p * p)
                };
                let body = make_box(at, [a, b, c]).unwrap();
                let o = order(&body);
                let top = at[2] + c;
                let open = face(&body, &o, |bx| {
                    (bx.min().z - top).abs() < 1e-6 && (bx.max().z - top).abs() < 1e-6
                });
                crate::offset::shell(&body, &o, &[open], -t).unwrap();
                let o = order(&body);
                let sides = [
                    side(&body, &o, 0, at[0]),
                    side(&body, &o, 0, at[0] + a),
                    side(&body, &o, 1, at[1]),
                    side(&body, &o, 1, at[1] + b),
                ];
                let row = format!("scale {k}, w {w}, at {at:?}");
                draft(&body, &o, &sides, at, Z, Z, angle)
                    .unwrap_or_else(|e| panic!("{row}: {e:?}"));
                let report = body.check(crate::CheckLevel::All).unwrap();
                assert!(report.is_valid(), "{row}: {}", report.text);
                assert!(body.is_manifold_solid().unwrap(), "{row}");
                let z = (t / s).min(c);
                let want =
                    section(0.0, c) - (a - 2.0 * t) * (b - 2.0 * t) * (z - t) - section(z, c);
                let got = volume(&body);
                let bound = if at[0] == 0.0 { 1e-9 } else { 1e-8 };
                assert!(
                    (got - want).abs() <= bound * want,
                    "{row}: volume {got:.13}, want {want:.13}"
                );
            }
        }
    }

    /// #26520: an 80 x 50 x 8 block, with and without a boss r 9, 5 high, joined on its top,
    /// away from the walls; the front (y = 0) drafted 5 degrees about the bottom, leaning in:
    /// a wedge of a h^2 tan(5 degrees) / 2 comes off and the boss stays. The top is extended
    /// for the draft, a B-spline on the plane's own parameters, and keeps its UV trims: the
    /// boss's rim was fitted again on it, a circle's fit within its tolerance but not within
    /// half of it, and the trim's proved distance bisected to its limit (0.5 s, against 20 ms
    /// without the boss). The boss now adds no fitted trim's bisection to the draft: the draft
    /// beside it bisects no trim beyond those of the plain block's draft, whose proved bounds
    /// the kernel's certificates keep (check-once), so it bisects none at all.
    #[test]
    fn a_boss_on_the_top_adds_no_trim_bisection_to_a_walls_draft() {
        all_fixes();
        let drafted = |boss: bool| {
            let mut b = make_box([0.0; 3], [80.0, 50.0, 8.0]).unwrap();
            if boss {
                let post = make_cylinder([40.0, 25.0, 8.0], 9.0, 5.0).unwrap();
                b = crate::boolean::boolean(b, post, crate::BooleanOp::Union)
                    .unwrap()
                    .unwrap();
            }
            let o = order(&b);
            let front = side(&b, &o, 1, 0.0);
            let ((), bisected) = crate::session::counted(
                solidcore::kernel::WorkCounters::fitted_trim_bisections,
                || draft(&b, &o, &[front], [0.0; 3], Z, Z, five()).unwrap(),
            );
            (b, bisected)
        };
        let (plain, alone) = drafted(false);
        let (b, beside) = drafted(true);
        // (the plain draft's bisections are proofs kept in the certificate store: the boss's
        // draft reads those and bisects only trims the boss adds, of which there are none)
        assert_eq!(beside, 0, "the plain draft bisected {alone}");
        let wedge = 80.0 * 64.0 * TAN_FIVE / 2.0;
        let v = 80.0 * 50.0 * 8.0 - wedge;
        assert!(rel(volume(&plain), v) < 1e-9, "{} {v}", volume(&plain));
        let v = v + PI * 81.0 * 5.0;
        assert!(rel(volume(&b), v) < 1e-9, "{} {v}", volume(&b));
    }

    /// #27396: a 60000 x 40000 x 25000 block with a hole r 5000 through it, its axis 50000.01
    /// along x and 20000 along y from the block's corner; the wall x = 60000 drafted atan(0.2)
    /// about the bottom, leaning in going up, so its top edge (x = 55000) ends 0.01 inside the
    /// hole. With the block's corner at the origin and at (100000, -200000, 50000), the draft
    /// builds one valid solid. A wedge of h^2 tan / 2 = 6.25e7 per unit of depth (2.5e12 in
    /// all) comes off, and the sliver of it inside the hole (about 3e-3) is already gone. The
    /// wall's top edge is split by the hole: 7 faces, 18 edges and 12 vertices (15 and 10 had
    /// the wall missed the hole). 0.57.0 refused the draft at the far corner ("the offset is
    /// refused at face 0: its offset's loops cross"), after kept faces stopped being extended
    /// and searched for gaps (#27121); without #26670 the same construction is refused at both
    /// corners.
    #[test]
    fn a_wall_drafted_a_hair_into_a_hole_builds_near_and_far_from_the_origin() {
        all_fixes();
        // atan 0.2, radians (the double nearest it; its tangent rounds to 0.2)
        let atan_fifth = 0.197_395_559_849_880_78;
        let (l, w, h, r) = (60000.0, 40000.0, 25000.0, 5000.0);
        let tan = 0.2_f64;
        let wedge = h * h * tan / 2.0 * w;
        let want = l * w * h - PI * r * r * h - wedge;
        for c in [[0.0; 3], [100000.0, -200000.0, 50000.0]] {
            let block = make_box(c, [l, w, h]).unwrap();
            let hole = make_cylinder([c[0] + 50000.01, c[1] + 20000.0, c[2]], r, h).unwrap();
            let b = crate::boolean::boolean(block, hole, crate::BooleanOp::Subtract)
                .unwrap()
                .unwrap();
            let o = order(&b);
            let wall = side(&b, &o, 0, c[0] + l);
            draft(&b, &o, &[wall], c, Z, Z, atan_fifth).unwrap();
            let report = b.check(crate::CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{c:?}: {}", report.text);
            assert_eq!(b.counts().unwrap(), [7, 18, 12], "{c:?}");
            assert!(rel(volume(&b), want) < 1e-9, "{c:?}: {} {want}", volume(&b));
        }
    }

    /// #32075 (cads-last-stand `combo.draft_hole`): the block of #27396 with the hole's axis
    /// 50000 + e along x, e = 1e-4, so that the drafted wall's top edge ends e inside the hole.
    /// Its edge then crosses the hole's rim at about asin(sqrt(2 r e) / r), 0.01 degrees, where
    /// a crossing found in UV space lies far along the edge from where the two meet. The draft
    /// builds at the origin, far off it, and turned 30 degrees about z and far off it. The
    /// sliver of the wedge inside the hole, 1/0.2 times the integral of the circular segment's
    /// area over its depth, is (8/3) sqrt(2 r) e^(5/2) to first order, 3e-8, so the volume is
    /// the block's less the hole and the wedge to 1e-9 relative, which cannot see it; the
    /// wall's top edge meets the rim where the circle meets x = 55000, and the topology is
    /// #27396's.
    #[test]
    #[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
    fn a_wall_drafted_a_shallow_hair_into_a_hole_builds_in_every_pose() {
        all_fixes();
        let atan_fifth = 0.197_395_559_849_880_78;
        let (l, w, h, r, e) = (60000.0, 40000.0, 25000.0, 5000.0, 1e-4);
        let wedge = h * h * 0.2 / 2.0 * w;
        let want = l * w * h - PI * r * r * h - wedge;
        for (turn, far) in [
            (0.0, [0.0; 3]),
            (0.0, [100000.0, -200000.0, 50000.0]),
            (PI / 6.0, [100000.0, -200000.0, 50000.0]),
        ] {
            let (c, s) = (det::cos(turn), det::sin(turn));
            let placed =
                |[x, y, z]: [f64; 3]| [c * x - s * y + far[0], s * x + c * y + far[1], z + far[2]];
            let block = make_box([0.0; 3], [l, w, h]).unwrap();
            let hole = make_cylinder([50000.0 + e, 20000.0, 0.0], r, h).unwrap();
            let b = crate::boolean::boolean(block, hole, crate::BooleanOp::Subtract)
                .unwrap()
                .unwrap();
            b.transform(&[
                [c, s, 0.0, 0.0],
                [-s, c, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [far[0], far[1], far[2], 1.0],
            ])
            .unwrap();
            let o = order(&b);
            let wall = super::through(&b, &o, placed([l, 20000.0, 12500.0]));
            draft(&b, &o, &[wall], far, Z, Z, atan_fifth)
                .unwrap_or_else(|err| panic!("turn {turn} far {far:?} e {e}: {err:?}"));
            assert!(b.is_manifold_solid().unwrap());
            let report = b.check(crate::CheckLevel::All).unwrap();
            assert_eq!(
                report.failures, 0,
                "turn {turn} far {far:?} e {e}: {}",
                report.text
            );
            assert_eq!(
                b.counts().unwrap(),
                [7, 18, 12],
                "turn {turn} far {far:?} e {e}"
            );
            let got = volume(&b);
            assert!(
                rel(got, want) < 1e-9,
                "turn {turn} far {far:?} e {e}: {got} {want}"
            );
            // the volume cannot see the sliver: the top edge of the drafted wall, x = 55000,
            // meets the hole's rim at y = 20000 +- sqrt(2 r e - e^2), within the body's
            // tolerance 1e-5
            let half = (2.0 * r * e - e * e).sqrt();
            let (record, _) = b.to_record().unwrap();
            for y in [20000.0 - half, 20000.0 + half] {
                let p = placed([55000.0, y, h]);
                let gap = |q: [f64; 3]| {
                    ((q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2) + (q[2] - p[2]).powi(2)).sqrt()
                };
                assert!(
                    record.vertices.iter().any(|v| gap(v.point) < 1e-5),
                    "turn {turn} far {far:?}: no vertex at {p:?}"
                );
            }
        }
    }

    /// solidcraft#32232 (cads-last-stand `combo.draft_hole`, g = 0): the 60 x 40 x 25 block
    /// (times `s`) with a hole of radius 5 s down through it at x = 50 s, its side x = 60 s
    /// drafted about the bottom by atan 0.2, leaning in. At the top the side is at x = 55 s,
    /// where the hole's rim reaches: the side's top edge is tangent to the rim at
    /// T = (55, 20, 25) s. The side's plane, x = 60 s - 0.2 z, meets the hole's cylinder in an
    /// ellipse over 25 s <= z <= 75 s, whose lowest point is T: at and below the top the two
    /// walls meet in T only, and solid remains on both sides of it. The draft refused it, as
    /// walls that meet along a line (scales 0.01 and 1) or as an unmerged crossing (scale 1000).
    ///
    /// The body is the block less the wedge and the hole, which lies inside the drafted block:
    /// (60 x 40 x 25 - 25² x 0.2 / 2 x 40 - 25 π x 25) s³. Its topology is the input's (7 faces,
    /// 15 edges, 10 vertices; the hole's seam is turned 0.6131 rad from +x, where T is, as
    /// SolidCraft's cylinder has it, and the test checks that no vertex is at T) with one more
    /// vertex, at T, which splits the side's top edge and the rim: 7 faces, 17 edges, 11
    /// vertices. The top's region is simply connected (the rim touches its outer
    /// boundary), so its boundary is one loop through T twice, of seven edge uses: three whole
    /// edges, the two pieces of the side's top edge and the rim's two pieces between T and the
    /// seam; four of the seven have an end at T. With the bottom's two loops,
    /// V - E + F - (L - F) = 11 - 17 + 7 - 1 = 0, genus 1. The faces stay six planes and the
    /// hole's cylinder.
    ///
    /// A rigid move changes none of this. The hole's axis 0.00002 nearer the side or farther
    /// from it (scale 1) builds as before: the rim crosses the top edge twice (7, 18, 12, as
    /// solidcraft#27396's), or stays clear of it (the input's topology). The sliver of the
    /// wedge inside the hole is (8/3) sqrt(2 r) e^(5/2), 1.5e-11 at e = 0.00002, far below the
    /// volume's bound. Moved far, a coordinate rounds by about 2e5 x 2^-52 = 4.4e-11, which
    /// over the small block's 1 mm2 of faces is 8e-10 of its volume: the bound is 1e-8 there
    /// and 1e-9 elsewhere.
    #[test]
    #[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
    fn a_wall_drafted_until_it_touches_a_hole_at_one_point_of_the_top_builds_in_every_pose() {
        all_fixes();
        let atan_fifth = 0.197_395_559_849_880_78;
        // a rotation about a general axis, in Body::transform's row-vector convention
        let turn = [
            [0.6, 0.8, 0.0, 0.0],
            [-0.224, 0.168, 0.96, 0.0],
            [0.768, -0.576, 0.28, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let far = crate::affine::translation([100_000.0, -200_000.0, 50_000.0]).unwrap();
        let mut turned_far = turn;
        turned_far[3] = far[3];
        let poses = [
            ("origin", None),
            ("turned", Some(turn)),
            ("far", Some(far)),
            ("turned+far", Some(turned_far)),
        ];
        // the hole's tool, about the z axis, is turned by this before it is put in place
        let (seam_cos, seam_sin) = (det::cos(0.6131), det::sin(0.6131));
        let seam = [
            [seam_cos, seam_sin, 0.0, 0.0],
            [-seam_sin, seam_cos, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        // (scale, how far the rim reaches past the side's top edge, faces, edges, vertices)
        let rows = [
            (0.01, 0.0, [7, 17, 11]),
            (1.0, 0.0, [7, 17, 11]),
            (1000.0, 0.0, [7, 17, 11]),
            (1.0, 2e-5, [7, 18, 12]),
            (1.0, -2e-5, [7, 15, 10]),
        ];
        for (s, e, counts) in rows {
            let (l, w, h, r) = (60.0 * s, 40.0 * s, 25.0 * s, 5.0 * s);
            let want = l * w * h - h * h * 0.2 / 2.0 * w - PI * r * r * h;
            for (pose, matrix) in poses {
                let case = format!("scale {s}, past {e}, {pose}");
                let placed = |p: [f64; 3]| match &matrix {
                    Some(m) => crate::affine::apply_point(m, p),
                    None => p,
                };
                let origin = placed([0.0; 3]);
                let z = placed(Z);
                let pull = [z[0] - origin[0], z[1] - origin[1], z[2] - origin[2]];
                let block = make_box([0.0; 3], [l, w, h]).unwrap();
                let hole = make_cylinder([0.0; 3], r, h).unwrap();
                hole.transform(&seam).unwrap();
                let place = crate::affine::translation([50.0 * s + e, 20.0 * s, 0.0]).unwrap();
                hole.transform(&place).unwrap();
                let b = crate::boolean::boolean(block, hole, crate::BooleanOp::Subtract)
                    .unwrap()
                    .unwrap();
                if let Some(m) = &matrix {
                    b.transform(m).unwrap_or_else(|err| panic!("{case}: {err}"));
                }
                let touch = placed([55.0 * s, 20.0 * s, h]);
                let at_touch = |b: &crate::Body| {
                    let tol = b.tolerance().unwrap();
                    let (record, _) = b.to_record().unwrap();
                    record
                        .vertices
                        .iter()
                        .filter(|v| {
                            let d = [0, 1, 2].map(|i| v.point[i] - touch[i]);
                            (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() <= tol
                        })
                        .count()
                };
                // the input: its seam is away from the touch
                assert_eq!(b.counts().unwrap(), [7, 15, 10], "{case}: the input");
                assert_eq!(at_touch(&b), 0, "{case}: the input at {touch:?}");
                let o = order(&b);
                let wall = super::through(&b, &o, placed([l, 20.0 * s, h / 2.0]));
                draft(&b, &o, &[wall], origin, pull, pull, atan_fifth)
                    .unwrap_or_else(|err| panic!("{case}: {err:?}"));
                assert_eq!(b.counts().unwrap(), counts, "{case}");
                assert!(b.is_manifold_solid().unwrap(), "{case}");
                let report = b.check(crate::CheckLevel::All).unwrap();
                assert!(report.is_valid(), "{case}: {}", report.text);
                let (record, o) = b.to_record().unwrap();
                assert_eq!(record.shells.len(), 1, "{case}");
                let got = volume(&b);
                let error = rel(got, want);
                println!("{case}: volume {got:.17e}, expected {want:.17e}, relative {error:.3e}");
                let limit = if s < 1.0 && matrix.is_some() {
                    1e-8
                } else {
                    1e-9
                };
                assert!(error < limit, "{case}: {got:.17} vs {want:.17}");
                if e != 0.0 {
                    continue;
                }
                // one vertex at the touch, and the top one loop through it twice: of its seven
                // edges, two end there and two start there
                assert_eq!(at_touch(&b), 1, "{case}: vertices at {touch:?}");
                let tol = b.tolerance().unwrap();
                let near = |v: u32| {
                    let d = [0, 1, 2].map(|i| record.vertices[v as usize].point[i] - touch[i]);
                    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() <= tol
                };
                let top = super::through(&b, &o, placed([10.0 * s, 10.0 * s, h]));
                let ends: Vec<usize> = record.faces[top]
                    .loops
                    .iter()
                    .map(|bound| match bound {
                        solidcore_record::brep::Loop::Edges { edges } => edges
                            .iter()
                            .flat_map(|used| record.edges[used.edge as usize].vertices)
                            .filter(|&v| near(v))
                            .count(),
                        solidcore_record::brep::Loop::Vertex { .. } => 0,
                    })
                    .collect();
                assert_eq!(
                    ends,
                    [4],
                    "{case}: edge ends at the touch, by loop of the top"
                );
                let uses: Vec<usize> = record.faces[top]
                    .loops
                    .iter()
                    .map(|bound| match bound {
                        solidcore_record::brep::Loop::Edges { edges } => edges.len(),
                        solidcore_record::brep::Loop::Vertex { .. } => 0,
                    })
                    .collect();
                assert_eq!(uses, [7], "{case}: the top's loops");
                let kinds = |plane: bool| {
                    record
                        .faces
                        .iter()
                        .filter(|f| match f.surface {
                            solidcore_record::brep::Surface::Plane { .. }
                            | solidcore_record::brep::Surface::PlaneThrough { .. } => plane,
                            solidcore_record::brep::Surface::Cylinder { .. } => !plane,
                            _ => false,
                        })
                        .count()
                };
                assert_eq!(
                    [kinds(true), kinds(false)],
                    [6, 1],
                    "{case}: planes, cylinders"
                );
            }
        }
    }

    /// The front (y = 0) alone: a wedge of a h^2 tan(5 degrees) / 2 comes off; a negative angle
    /// puts it on; hinged at the top, leaning in going up, the face leans out below the hinge
    /// and the wedge goes on.
    #[test]
    fn one_side_in_out_and_hinged_at_the_top() {
        all_fixes();
        let wedge = 30.0 * 100.0 * TAN_FIVE / 2.0;
        for (origin, angle, v) in [
            ([0.0; 3], five(), ABC - wedge),
            ([0.0; 3], -five(), ABC + wedge),
            ([0.0, 0.0, 10.0], five(), ABC + wedge),
        ] {
            let b = block();
            let o = order(&b);
            draft(&b, &o, &[side(&b, &o, 1, 0.0)], origin, Z, Z, angle).unwrap();
            assert!(
                rel(volume(&b), v) < 1e-9,
                "{origin:?} {angle}: {}",
                volume(&b)
            );
        }
    }

    /// The rig's two drafts (booleans/cov-draft-two-adjacent-faces-meet-at-a-corner, and the
    /// draft step of fillets/4989-chamfer-top-edge-of-drafted-face): the 40 x 30 x 20 block's
    /// front, and its front and right, drafted 10 degrees about its base. The section at height
    /// z is (40 - z t)(30 - z t), t = tan 10 degrees, for both, (40)(30 - z t) for the front;
    /// six faces either way.
    #[test]
    fn the_rigs_drafts() {
        all_fixes();
        let (ten, t) = (TEN, TAN_TEN);
        let both = 24000.0 - 70.0 * t * 200.0 + t * t * 8000.0 / 3.0;
        let front = 24000.0 - 0.5 * 20.0 * (20.0 * t) * 40.0;
        for (right, v) in [(true, both), (false, front)] {
            let b = make_box([0.0; 3], [40.0, 30.0, 20.0]).unwrap();
            let o = order(&b);
            let mut faces = vec![side(&b, &o, 1, 0.0)];
            if right {
                faces.push(side(&b, &o, 0, 40.0));
            }
            draft(&b, &o, &faces, [0.0; 3], Z, Z, ten).unwrap();
            let got = volume(&b);
            println!("rig draft (right {right}): volume {got:.17e}, closed form {v:.17e}");
            assert!(rel(got, v) < 1e-12, "{got} {v}");
            assert_eq!(b.counts().unwrap()[0], 6);
        }
    }

    /// #32548: the four sides drafted until the top is a small square, its sides up to two
    /// tolerances long. Opposite corners of it have no edge between them, only two edges and a
    /// third corner: with a diagonal within the corners' tolerances added (a side up to
    /// 0.00001414) the stitch glued them, and a top from 0.00001 to 0.00001414 wide was refused.
    /// Now corners as far as the tolerance or farther from their neighbours stay. A top whose
    /// sides are all within the tolerance, to rounding (32 roundings of the largest coordinate,
    /// about 7e-14 at 20), is dropped before the stitch and the block ends in a point: read
    /// sharply, the sides of a top of 0.00001 fell on either side of it. A strip 10 long and
    /// 0.00001 wide ends in a ridge the same way (#33059).
    /// (The block, then per top its width, the angle atan((b - width) / 2c), and its faces.)
    #[test]
    fn four_sides_drafted_until_the_top_is_a_square_of_about_a_tolerance() {
        all_fixes();
        let blocks = [
            (
                [30.0, 30.0, 20.0],
                vec![
                    (5.0e-6, 0.643_501_028_793_279_6, 5),
                    (9.9e-6, 0.643_500_950_393_265_6, 5),
                    (10.0e-6, 0.643_500_948_793_265_1, 5),
                    (10.1e-6, 0.643_500_947_193_264_8, 6),
                    (12.0e-6, 0.643_500_916_793_256_7, 6),
                    (14.14e-6, 0.643_500_882_553_246, 6),
                    (14.15e-6, 0.643_500_882_393_246, 6),
                    (20.0e-6, 0.643_500_788_793_207_6, 6),
                ],
            ),
            (
                [10.0, 10.0, 10.0],
                vec![
                    (9.9e-6, 0.463_647_213_000_727_7, 5),
                    (10.0e-6, 0.463_647_209_000_726_15, 5),
                    (10.1e-6, 0.463_647_205_000_724_5, 6),
                    (12.0e-6, 0.463_647_129_000_690_9, 6),
                    (14.1e-6, 0.463_647_045_000_647_1, 6),
                ],
            ),
            (
                [40.0, 40.0, 25.0],
                vec![
                    (9.9e-6, 0.674_740_821_491_833_7, 5),
                    (10.0e-6, 0.674_740_820_272_321_2, 5),
                    (10.1e-6, 0.674_740_819_052_808_8, 6),
                    (12.0e-6, 0.674_740_795_882_072_1, 6),
                    (14.1e-6, 0.674_740_770_272_309_5, 6),
                ],
            ),
            (
                [0.3, 0.3, 0.2],
                vec![
                    (9.9e-6, 0.643_485_268_605_104_2, 5),
                    (10.0e-6, 0.643_485_108_601_283_4, 5),
                    (10.1e-6, 0.643_484_948_597_424_1, 6),
                    (12.0e-6, 0.643_481_908_516_802_6, 6),
                    (14.1e-6, 0.643_478_548_411_566_5, 6),
                ],
            ),
            (
                [30_000.0, 30_000.0, 20_000.0],
                vec![
                    (9.9e-6, 0.643_501_108_634_884_3, 5),
                    (10.0e-6, 0.643_501_108_633_284_4, 5),
                    (10.1e-6, 0.643_501_108_631_684_4, 6),
                    (12.0e-6, 0.643_501_108_601_284_4, 6),
                    (14.1e-6, 0.643_501_108_567_684_5, 6),
                ],
            ),
            (
                [30.0, 20.0, 20.0],
                vec![
                    (9.9e-6, 0.463_647_411_000_786_55, 5),
                    (10.0e-6, 0.463_647_409_000_786_16, 5),
                    (10.1e-6, 0.463_647_407_000_785_7, 6),
                    (12.0e-6, 0.463_647_369_000_777_24, 6),
                ],
            ),
            (
                [30.000_005, 30.0, 20.0],
                vec![
                    (7.0e-6, 0.643_500_996_793_275, 5),
                    (9.9e-6, 0.643_500_950_393_265_6, 5),
                    (10.0e-6, 0.643_500_948_793_265_1, 5),
                    (10.1e-6, 0.643_500_947_193_264_8, 6),
                    (12.0e-6, 0.643_500_916_793_256_7, 6),
                ],
            ),
        ];
        let mut failed = Vec::new();
        let rows = blocks
            .iter()
            .flat_map(|(size, tops)| tops.iter().map(move |t| (*size, *t)));
        for ([a, w, h], (top, angle, faces)) in rows {
            let s = (w - top) / (2.0 * h);
            let want = a * w * h - s * h * h * (a + w) + 4.0 / 3.0 * s * s * h * h * h;
            for c in [[0.0; 3], [1000.0, -2000.0, 500.0]] {
                let at = format!("{a} x {w} x {h}, top {top} at {c:?}");
                let b = match draft_to_a_top([a, w, h], c, angle) {
                    Ok(b) => b,
                    Err(e) => {
                        failed.push(format!("{at}: {e:?}"));
                        continue;
                    }
                };
                let report = b.check(crate::CheckLevel::All).unwrap();
                let (got, v) = (b.counts().unwrap()[0], volume(&b));
                let right = got == faces;
                if !(report.is_valid() && right && rel(v, want) < 1e-9) {
                    failed.push(format!("{at}: {got} faces, {v} for {want} {}", report.text));
                }
            }
        }
        assert!(failed.is_empty(), "{}", failed.join("\n"));
    }

    /// The block `size` at `c` with its four sides drafted by `angle` about its base.
    fn draft_to_a_top(size: [f64; 3], c: [f64; 3], angle: f64) -> Result<crate::Body, Error> {
        let [a, w, h] = size;
        let b = make_box(c, [a, w, h]).unwrap();
        let o = order(&b);
        let sides = [
            side(&b, &o, 0, c[0]),
            side(&b, &o, 0, c[0] + a),
            side(&b, &o, 1, c[1]),
            side(&b, &o, 1, c[1] + w),
        ];
        draft(&b, &o, &sides, c, Z, Z, angle).map(|()| b)
    }

    /// #33059: a top at most a tolerance wide and longer than that closes to a ridge along its
    /// middle line, wherever the block stands and however it is turned. Each end wall used to keep
    /// the corner of one side or the other, by the order its short edge closed: on a top with
    /// a diagonal under 0.00002 the two corners across it were glued, and the ridge, on one side,
    /// was off the other wall by more than its own length allows. A strip exactly a tolerance wide
    /// was kept or closed by the last digits of its coordinates, and refused at 22 of 54 places.
    /// (The block, then per top its width, the angle atan((b - width) / 2c), and its faces.)
    #[test]
    fn four_sides_drafted_until_the_top_is_a_strip_within_a_tolerance_wide_end_in_a_ridge() {
        all_fixes();
        let blocks = [
            (
                [30.000_005, 30.0, 20.0],
                vec![
                    (6.0e-6, 0.643_501_012_793_277_5, 5),
                    (7.0e-6, 0.643_500_996_793_275, 5),
                    (9.9e-6, 0.643_500_950_393_265_6, 5),
                    (10.0e-6, 0.643_500_948_793_265_1, 5),
                    (10.01e-6, 0.643_500_948_633_265_1, 6),
                ],
            ),
            (
                [30.000_002, 30.0, 20.0],
                vec![
                    (9.9e-6, 0.643_500_950_393_265_6, 5),
                    (10.0e-6, 0.643_500_948_793_265_1, 5),
                ],
            ),
            (
                [0.300_005, 0.3, 0.2],
                vec![
                    (9.9e-6, 0.643_485_268_605_104_2, 5),
                    (10.0e-6, 0.643_485_108_601_283_4, 5),
                ],
            ),
            (
                [30_000.000_005, 30_000.0, 20_000.0],
                vec![
                    (9.9e-6, 0.643_501_108_634_884_3, 5),
                    (10.0e-6, 0.643_501_108_633_284_4, 5),
                ],
            ),
            (
                [30.0, 20.0, 20.0],
                vec![
                    (10.0e-6, 0.463_647_409_000_786_16, 5),
                    (10.01e-6, 0.463_647_408_800_786_1, 6),
                ],
            ),
        ];
        let places = [
            [0.0; 3],
            [1000.0, -2000.0, 500.0],
            [0.14, 0.6, -0.87],
            [-97.09, 51.12, -50.09],
            [40.53, -0.7, -77.16],
        ];
        let mut failed = Vec::new();
        for (size, tops) in &blocks {
            let [a, w, h] = *size;
            for &(top, angle, faces) in tops {
                let s = (w - top) / (2.0 * h);
                let want = a * w * h - s * h * h * (a + w) + 4.0 / 3.0 * s * s * h * h * h;
                for (c, turned) in places.iter().flat_map(|&c| [(c, false), (c, true)]) {
                    let at = format!("{a} x {w} x {h}, top {top} at {c:?}, turned {turned}");
                    let b = match draft_to_a_turned_top(*size, c, angle, turned) {
                        Ok(b) => b,
                        Err(e) => {
                            failed.push(format!("{at}: {e:?}"));
                            continue;
                        }
                    };
                    let report = b.check(crate::CheckLevel::All).unwrap();
                    let (got, v) = (b.counts().unwrap()[0], volume(&b));
                    if !(report.is_valid() && got == faces && rel(v, want) < 1e-9) {
                        failed.push(format!("{at}: {got} faces, {v} for {want} {}", report.text));
                    }
                }
            }
        }
        assert!(failed.is_empty(), "{}", failed.join("\n"));
    }

    /// [`draft_to_a_top`], the block first turned (`turned`) about its corner `c` by the turn that
    /// takes z to (2, 1, 2) / 3, x to (1, 2, -2) / 3 and y to (-2, 2, 1) / 3.
    fn draft_to_a_turned_top(
        size: [f64; 3],
        c: [f64; 3],
        angle: f64,
        turned: bool,
    ) -> Result<crate::Body, Error> {
        if !turned {
            return draft_to_a_top(size, c, angle);
        }
        let [a, w, h] = size;
        let b = make_box([0.0; 3], [a, w, h]).unwrap();
        let o = order(&b);
        let sides = [
            side(&b, &o, 0, 0.0),
            side(&b, &o, 0, a),
            side(&b, &o, 1, 0.0),
            side(&b, &o, 1, w),
        ];
        let (one, two) = (1.0 / 3.0, 2.0 / 3.0);
        b.transform(&[
            [one, two, -two, 0.0],
            [-two, two, one, 0.0],
            [two, one, two, 0.0],
            [c[0], c[1], c[2], 1.0],
        ])
        .unwrap();
        let up = [two, one, two];
        draft(&b, &o, &sides, c, up, up, angle).map(|()| b)
    }

    /// A block's four sides drafted about its base until the top face is 0.00002 wide: twice the
    /// tolerance, so its corners across the sliver are two tolerances apart and stay four vertices,
    /// for the blocks 0.6 x 0.4 x 0.25, 60 x 40 x 25 and
    /// 60000 x 40000 x 25000 near the origin and far from it. The section at height z is
    /// (a - 2 s z)(b - 2 s z), s = (b - 0.00002) / 2c.
    #[test]
    fn four_sides_drafted_until_the_top_is_two_tolerances_wide() {
        all_fixes();
        // (a, b, c, s, atan s in radians: the double nearest it)
        for (a, w, h, s, angle) in [
            (
                0.6_f64,
                0.4_f64,
                0.25_f64,
                0.799_96_f64,
                0.674_716_551_503_738_5_f64,
            ),
            (60.0, 40.0, 25.0, 0.799_999_6, 0.674_740_698_321_066_1),
            (
                60000.0,
                40000.0,
                25000.0,
                0.799_999_999_6,
                0.674_740_941_979_650_2,
            ),
        ] {
            let want = a * w * h - s * h * h * (a + w) + 4.0 / 3.0 * s * s * h * h * h;
            for c in [[0.0; 3], [100000.0, -200000.0, 50000.0]] {
                let b = make_box(c, [a, w, h]).unwrap();
                let o = order(&b);
                let faces = [
                    side(&b, &o, 0, c[0]),
                    side(&b, &o, 0, c[0] + a),
                    side(&b, &o, 1, c[1]),
                    side(&b, &o, 1, c[1] + w),
                ];
                let at = format!("{a} x {w} x {h} at {c:?}");
                draft(&b, &o, &faces, c, Z, Z, angle).unwrap_or_else(|e| panic!("{at}: {e:?}"));
                let report = b.check(crate::CheckLevel::All).unwrap();
                assert!(report.is_valid(), "{at}: {}", report.text);
                assert_eq!(b.counts().unwrap()[0], 6, "{at}");
                assert!(rel(volume(&b), want) < 1e-9, "{at}: {} {want}", volume(&b));
                b.to_record()
                    .unwrap_or_else(|e| panic!("{at}: record: {e:?}"));
            }
        }
    }

    /// The neutral plane oblique to the pull, normal N = (0, 0.6, 0.8) through the origin: the
    /// side x = 30 turns about the line where it meets it (x = 30, 0.6 y + 0.8 z = 0), which is
    /// at sin(alpha) = 0.8 to the pull, by phi with sin(phi) = sin(5 degrees) / 0.8, so that it
    /// ends at exactly 5 degrees to the pull: the plane x = 30 - tan(phi) (0.6 y + 0.8 z), so
    /// what comes off is tan(phi) times the integral of 0.6 y + 0.8 z over the side,
    /// 1200 + 800.
    #[test]
    fn an_oblique_neutral_plane_hinges_on_its_trace() {
        all_fixes();
        let b = block();
        let o = order(&b);
        draft(
            &b,
            &o,
            &[side(&b, &o, 0, 30.0)],
            [0.0; 3],
            [0.0, 0.6, 0.8],
            Z,
            five(),
        )
        .unwrap();
        let v = ABC - 2000.0 * TAN_OBLIQUE;
        assert!(rel(volume(&b), v) < 1e-9, "{} {v}", volume(&b));
        // a draft steeper than the hinge allows (sin 10 degrees > 0.141) is a typed refusal
        let b = block();
        let o = order(&b);
        assert!(matches!(
            draft(
                &b,
                &o,
                &[side(&b, &o, 0, 30.0)],
                [0.0; 3],
                [0.0, 0.99, 0.141],
                Z,
                TEN
            ),
            Err(Error::Unsupported(_))
        ));
    }

    /// A cylinder along the pull, R 5, h 10, drafted 0.1 about its bottom, leaning in: the
    /// frustum of radii R and R - h tan 0.1.
    #[test]
    fn a_cylinder_drafts_to_a_frustum() {
        all_fixes();
        let c = make_cylinder([0.0; 3], 5.0, 10.0).unwrap();
        let o = order(&c);
        draft(&c, &o, &[curved(&c, &o)], [0.0; 3], Z, Z, 0.1).unwrap();
        let (big, h) = (5.0, 10.0);
        let small = big - h * TAN_TENTH;
        let v = PI * h * (big * big + big * small + small * small) / 3.0;
        assert!(rel(volume(&c), v) < 1e-9, "{} {v}", volume(&c));
    }

    /// 40 degrees, radians.
    const FORTY: f64 = 0.698_131_700_797_731_8;

    /// A closed outline in z = 0: the uniform periodic cubic B-spline on the control points
    /// (30, 0), (20, 15), (0, 20), (-20, 15), (-30, 0), (-20, -15), (0, -20), (20, -15), as one
    /// clamped cubic of its eight Bezier pieces (each piece's points the B-spline's 1-4-1 and
    /// 2-1 averages, every inner knot triple), so the outline is one curve, curvature
    /// continuous, and the prism has one side face.
    fn spline_outline() -> Vec<crate::sweep::Curve> {
        let p = [
            [30.0, 0.0],
            [20.0, 15.0],
            [0.0, 20.0],
            [-20.0, 15.0],
            [-30.0, 0.0],
            [-20.0, -15.0],
            [0.0, -20.0],
            [20.0, -15.0],
        ];
        let at = |i: usize| p[i % p.len()];
        let mut points = Vec::new();
        let mut knots = vec![0.0; 4];
        for i in 0..p.len() {
            let (a, b, c, d) = (at(i + p.len() - 1), at(i), at(i + 1), at(i + 2));
            let mix = |w: [f64; 4]| {
                let x = (w[0] * a[0] + w[1] * b[0] + w[2] * c[0] + w[3] * d[0]) / 6.0;
                let y = (w[0] * a[1] + w[1] * b[1] + w[2] * c[1] + w[3] * d[1]) / 6.0;
                [x, y, 0.0, 1.0]
            };
            if i == 0 {
                points.push(mix([1.0, 4.0, 1.0, 0.0]));
            }
            points.push(mix([0.0, 4.0, 2.0, 0.0]));
            points.push(mix([0.0, 2.0, 4.0, 0.0]));
            points.push(mix([0.0, 1.0, 4.0, 1.0]));
            let end = if i + 1 == p.len() { 4 } else { 3 };
            knots.extend(std::iter::repeat_n((i + 1) as f64, end));
        }
        vec![crate::sweep::Curve::Nurbs {
            degree: 3,
            points,
            knots,
        }]
    }

    /// #22809: the side of the outline above extruded 20 up, drafted 3 degrees about its
    /// bottom, leaning in (or out, at -3 degrees): the section at height z is the outline
    /// moved in by d = z tan 3 degrees (out, for d < 0). Moved by d along the inward normal N,
    /// a smooth closed curve C bounds A(d) = A0 - L d + pi d^2 (Green's theorem on C + d N,
    /// N' = -k T, the total turning 2 pi), and d stays below the outline's least radius of
    /// curvature, so the solid is V = A0 h -+ L t h^2 / 2 + pi t^2 h^3 / 3, A0 and L read off the
    /// undrafted prism (its volume A0 h, its area 2 A0 + L h). Still three faces, and the same
    /// through the body's record (the wall certified again as it is read).
    #[test]
    fn a_spline_sides_sections_move_in_by_their_height_times_the_draft() {
        all_fixes();
        let h = 20.0;
        for sense in [1.0, -1.0] {
            let b = crate::sweep::extrude(
                &spline_outline(),
                Z,
                h,
                0.0,
                crate::sweep::DraftCorner::default(),
                true,
            )
            .unwrap();
            let a0 = volume(&b) / h;
            let l = (b.area(1e-10).unwrap() - 2.0 * a0) / h;
            let o = order(&b);
            draft(&b, &o, &[curved(&b, &o)], [0.0; 3], Z, Z, sense * THREE).unwrap();
            let t = sense * TAN_THREE;
            let v = a0 * h - l * t * h * h / 2.0 + PI * t * t * h * h * h / 3.0;
            assert!(rel(volume(&b), v) < 1e-7, "{sense}: {} {v}", volume(&b));
            assert_eq!(b.counts().unwrap()[0], 3);
            let (record, _) = b.to_record().unwrap();
            let (back, _) = crate::Body::from_record(&record, false).unwrap();
            assert!(rel(volume(&back), v) < 1e-7, "{sense}: {}", volume(&back));
        }
    }

    /// The same side drafted 40 degrees in: 20 up, its sections move in by up to 16.8, past the
    /// outline's least radius of curvature, 11.25 at (+-80/3, 0) (at the knot of the control point b =
    /// (30, 0) between a, c = (20, -+15): the first derivative (c - a) / 2, the second a - 2b + c),
    /// so the wall folds there.
    /// Refused as such, the body left as it was.
    #[test]
    fn a_spline_side_drafted_past_its_tightest_curve_is_refused() {
        all_fixes();
        let b = crate::sweep::extrude(
            &spline_outline(),
            Z,
            20.0,
            0.0,
            crate::sweep::DraftCorner::default(),
            true,
        )
        .unwrap();
        let before = volume(&b);
        let o = order(&b);
        let e = draft(&b, &o, &[curved(&b, &o)], [0.0; 3], Z, Z, FORTY).unwrap_err();
        assert!(
            matches!(e, Error::Unsupported(why) if why.contains("fold")),
            "{e:?}"
        );
        assert_eq!(volume(&b), before);
    }

    /// Two adjacent extruded B-spline walls meeting at sharp vertical edges: drafting both walls
    /// at a valid angle builds a valid solid, while an invalid second face (or an over-steep fold
    /// angle) is refused during fast wall preparation before building certified offset nets.
    #[test]
    fn draft_prepares_all_spline_walls_before_building_certified_offsets() {
        use crate::cancel::{within, CancelToken};
        use crate::sweep::Curve;
        all_fixes();

        let upper = Curve::Nurbs {
            degree: 3,
            points: vec![
                [0.0, 0.0, 0.0, 1.0],
                [6.0, 8.0, 0.0, 1.0],
                [14.0, 8.0, 0.0, 1.0],
                [20.0, 0.0, 0.0, 1.0],
            ],
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        };
        let lower = Curve::Nurbs {
            degree: 3,
            points: vec![
                [20.0, 0.0, 0.0, 1.0],
                [14.0, -8.0, 0.0, 1.0],
                [6.0, -8.0, 0.0, 1.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        };
        let b = crate::sweep::extrude(
            &[upper, lower],
            Z,
            20.0,
            0.0,
            crate::sweep::DraftCorner::default(),
            true,
        )
        .unwrap();
        let o = order(&b);
        let (rec, _) = b.to_record().unwrap();
        let walls: Vec<usize> = (0..rec.faces.len())
            .filter(|&i| {
                !matches!(
                    rec.faces[i].surface,
                    solidcore_record::brep::Surface::Plane { .. }
                )
            })
            .collect();
        let cap = (0..rec.faces.len())
            .find(|&i| !walls.contains(&i))
            .expect("extrusion has a planar cap");
        assert_eq!(walls.len(), 2);

        let before = volume(&b);
        // Selecting a spline wall first and an unsupported perpendicular cap second must refuse
        // during fast face preparation without building the first wall's certified offset net.
        let probe = CancelToken::after_polls(u64::MAX);
        let err = within(&probe, || {
            draft(&b, &o, &[walls[0], cap], [0.0; 3], Z, Z, THREE)
        })
        .unwrap_err();
        assert!(
            matches!(err, Error::Unsupported(_)),
            "expected perpendicular cap refusal, got {err:?}"
        );
        assert_eq!(volume(&b), before);
        let polls = probe.polls().unwrap();
        assert!(
            polls < 40,
            "expected upfront refusal before certified_offset on earlier wall, spent {polls} polls"
        );

        // A folding angle on the two walls also refuses before building certified offset nets.
        let fold_probe = CancelToken::after_polls(u64::MAX);
        let fold_err =
            within(&fold_probe, || draft(&b, &o, &walls, [0.0; 3], Z, Z, FORTY)).unwrap_err();
        assert!(
            matches!(fold_err, Error::Unsupported(why) if why.contains("fold")),
            "{fold_err:?}"
        );
        assert!(
            fold_probe.polls().unwrap() < 40,
            "expected upfront fold refusal before certified_offset"
        );

        // Drafting both adjacent B-spline walls together at a valid angle still succeeds.
        draft(&b, &o, &walls, [0.0; 3], Z, Z, THREE).unwrap();
        b.check_solid().unwrap();
        assert!(volume(&b) < before);
    }

    /// Acid-6's needle: R = 0.5, h = 1000, neutral at z = -1600, theta = 0.02 degrees.
    /// r(z) = R - (z + 1600) tan(theta), so the frustum volume is
    /// `pi h (R^2 + R r_top + r_top^2) / 3` = 364.684642297274456 mm^3;
    /// `r_top` = 0.150934135423594902 mm.
    #[test]
    fn a_long_thin_cylinder_drafts_to_a_frustum() {
        all_fixes();
        let base = [0.0, 0.0, -1600.0];
        let c = make_cylinder(base, 0.5, 1000.0).unwrap();
        let o = order(&c);
        // 0.02 pi / 180 and tan(0.02 pi / 180), rounded to doubles.
        let angle = 0.000_349_065_850_398_865_93;
        let slope = 0.000_349_065_864_576_405_1;
        draft(&c, &o, &[curved(&c, &o)], base, Z, Z, angle).unwrap();
        let small = 0.5 - 1000.0 * slope;
        let want = PI * 1000.0 * (0.25 + 0.5 * small + small * small) / 3.0;
        let got = volume(&c);
        assert!(rel(got, want) < 1e-9, "{got} {want}");
        assert!(c.is_manifold_solid().unwrap());
        assert_eq!(c.check(crate::CheckLevel::All).unwrap().failures, 0);
        assert_eq!(c.counts().unwrap(), [3, 3, 2]);
        // At z = -601 the radius is about 0.1513; at -1599 it is about 0.4997.
        for (point, class) in [
            ([0.0, 0.0, -601.0], crate::PointClass::Inside),
            ([0.2, 0.0, -601.0], crate::PointClass::Outside),
            ([0.2, 0.0, -1599.0], crate::PointClass::Inside),
            ([0.0, 0.0, -1601.0], crate::PointClass::Outside),
            ([0.0, 0.0, -599.0], crate::PointClass::Outside),
        ] {
            assert_eq!(c.classify_point(point).unwrap(), class, "{point:?}");
        }
    }

    /// A cone r 10 at its base to 8 at its top, 20 tall, drafted 5 degrees about its base turns
    /// its generators 5 degrees more: r 10 + 20 tan(atan(-0.1) - 5 degrees) at the top.
    #[test]
    fn a_cone_about_the_pull_turns_its_generators() {
        all_fixes();
        let c = make_cone([0.0; 3], 10.0, 8.0, 20.0).unwrap();
        let o = order(&c);
        draft(&c, &o, &[curved(&c, &o)], [0.0; 3], Z, Z, five()).unwrap();
        let (big, h) = (10.0, 20.0);
        let small = big + h * TAN_CONE;
        let v = PI * h * (big * big + big * small + small * small) / 3.0;
        assert!(rel(volume(&c), v) < 1e-9, "{} {v}", volume(&c));
    }

    /// #22807: an R 10, height 100 cylinder drafted 6 degrees about XY closes at z ~ 95.14 < 100.
    /// The refusal is a typed geometric refusal (`OffsetRefusal::DraftConeCloses`), not
    /// `Error::Unsupported`, and leaves the body untouched.
    #[test]
    fn a_cylinder_drafted_until_it_closes_is_refused_with_the_reason() {
        // 6 degrees in radians (6 * pi / 180)
        const SIX: f64 = 0.104_719_755_119_659_78;
        all_fixes();
        let c = make_cylinder([0.0; 3], 10.0, 100.0).unwrap();
        let o = order(&c);
        let before = c.to_smb(false).unwrap();
        let err = draft(&c, &o, &[curved(&c, &o)], [0.0; 3], Z, Z, SIX).unwrap_err();
        assert_eq!(
            err,
            Error::OffsetRefused {
                face: None,
                why: crate::OffsetRefusal::DraftConeCloses,
            }
        );
        let text = err.to_string();
        assert!(
            text.contains("a drafted cone would close within the face"),
            "{text}"
        );
        assert!(!text.contains("not supported yet"), "{text}");
        assert_eq!(c.to_smb(false).unwrap(), before);
    }

    /// A cylinder along the pull z whose axis runs parallel to the neutral plane x = c is refused
    /// with what is wrong about it, whether the plane holds the axis (c = 0) or misses it (c = 10),
    /// in the words SolidCraft's draft has given (its `draft_a_cylinder_about_a_plane_*` cases),
    /// and the body is left as it came in.
    #[test]
    fn a_cylinder_whose_axis_runs_along_the_neutral_plane_is_refused_saying_so() {
        all_fixes();
        let c = make_cylinder([0.0; 3], 5.0, 10.0).unwrap();
        let o = order(&c);
        let before = c.to_smb(false).unwrap();
        for at in [0.0, 10.0] {
            assert_eq!(
                draft(
                    &c,
                    &o,
                    &[curved(&c, &o)],
                    [at, 0.0, 0.0],
                    [1.0, 0.0, 0.0],
                    Z,
                    0.1
                ),
                Err(Error::Unsupported(
                    "a drafted cone or cylinder's axis is parallel to the neutral plane"
                )),
                "x = {at}"
            );
        }
        assert_eq!(c.to_smb(false).unwrap(), before);
    }

    /// Refused before the kernel or by its draft, the body as it came in: no neutral normal, no
    /// angle, a right angle, an origin not finite or past 1e9, no faces, an index past the faces
    /// or twice, the pull in the neutral plane (Argument); the top across the pull (Unsupported).
    #[test]
    fn hostile_drafts_are_refused() {
        all_fixes();
        let b = block();
        let o = order(&b);
        let before = b.to_smb(false).unwrap();
        let t = top(&b, &o);
        let s = side(&b, &o, 1, 0.0);
        for (faces, at, n, p, angle) in [
            (vec![s], [0.0; 3], [0.0; 3], Z, 0.1),
            (vec![s], [0.0; 3], Z, [0.0; 3], 0.1),
            (vec![s], [0.0; 3], Z, Z, 0.0),
            (vec![s], [0.0; 3], Z, Z, f64::NAN),
            (vec![s], [0.0; 3], Z, Z, PI / 2.0),
            (vec![s], [0.0; 3], Z, Z, -1.569_796_326_794_896_6),
            (vec![s], [f64::NAN; 3], Z, Z, 0.1),
            (vec![s], [0.0, 2e9, 0.0], Z, Z, 0.1),
            (vec![], [0.0; 3], Z, Z, 0.1),
            (vec![6], [0.0; 3], Z, Z, 0.1),
            (vec![s, s], [0.0; 3], Z, Z, 0.1),
            (vec![s], [0.0; 3], [1.0, 0.0, 0.0], Z, 0.1),
        ] {
            assert_eq!(
                draft(&b, &o, &faces, at, n, p, angle),
                Err(Error::Argument),
                "{faces:?} {at:?} {n:?} {p:?} {angle}"
            );
        }
        assert!(matches!(
            draft(&b, &o, &[t], [0.0; 3], Z, Z, 0.1),
            Err(Error::Unsupported(_))
        ));
        assert_eq!(b.to_smb(false).unwrap(), before);
        // just under the largest angle passes the argument check
        let other = block();
        assert_ne!(
            draft(
                &other,
                &order(&other),
                &[s],
                [0.0; 3],
                Z,
                Z,
                1.569_796_326_794_896
            ),
            Err(Error::Argument)
        );
    }

    /// A body facing in is no solid to draft under the proved contract: refused, as it came in.
    #[test]
    fn an_inside_out_body_is_not_drafted() {
        all_fixes();
        let b = make_box([0.0; 3], [20.0, 20.0, 20.0]).unwrap();
        {
            let mut br = b.lock();
            for f in br.face_list().to_vec() {
                solidcore::topology::face::p1::flip_face_orientation(&mut br, f).unwrap();
            }
        }
        let o = order(&b);
        let before = b.to_smb(false).unwrap();
        assert_eq!(
            draft_with(&b, &o, &[0], [0.0; 3], Z, Z, 0.1, Contract::Proved),
            Err(Error::Argument)
        );
        assert_eq!(b.to_smb(false).unwrap(), before);
    }

    /// The moved marks live inside the call: a face marked reads as moved once and the mark is
    /// gone; an unmarked body reads as not moved (the draft's `NoEffect`); a drafted body keeps
    /// no draft mark, and a mark the body already carried (the kernel's `ids::MARK`) stays.
    #[test]
    fn the_moved_marks_live_inside_the_call() {
        all_fixes();
        let b = block();
        {
            let mut br = b.lock();
            assert!(!moved_faces(&mut br).unwrap(), "no face marked");
            let f = br.face_list()[0];
            mark_moved(&mut br, &[f]).unwrap();
            assert!(moved_faces(&mut br).unwrap(), "a face marked");
            assert!(!moved_faces(&mut br).unwrap(), "the mark removed");
        }
        let marks = |b: &crate::Body| -> Vec<Option<i64>> {
            let br = b.lock();
            br.face_list()
                .iter()
                .flat_map(|&f| {
                    br.entity_attributes(EntityRef::Face(f))
                        .into_iter()
                        .filter(|(_, a)| [ids::MARK, ids::DRAFT_MOVED].contains(&a.attribute_id()))
                        .map(|(_, a)| a.long_value())
                        .collect::<Vec<_>>()
                })
                .collect()
        };
        let o = order(&b);
        let s = side(&b, &o, 1, 0.0);
        {
            let mut br = b.lock();
            let f = o.faces[s];
            br.add_attribute(
                EntityRef::Face(f),
                Attribute::long(ids::MARK, 7, Behavior::Copy),
            )
            .unwrap();
        }
        draft(&b, &o, &[s], [0.0; 3], Z, Z, five()).unwrap();
        assert_eq!(marks(&b), vec![Some(7)]);
        let c = make_cylinder([0.0; 3], 5.0, 10.0).unwrap();
        let o = order(&c);
        draft(&c, &o, &[curved(&c, &o)], [0.0; 3], Z, Z, 0.1).unwrap();
        assert!(marks(&c).is_empty());
    }

    /// 3 degrees, radians.
    const THREE: f64 = 0.052_359_877_559_829_89;
    /// tan 3 degrees.
    const TAN_THREE: f64 = 0.052_407_779_283_041_21;

    /// #22801: leaving the old cylinder in place makes an inward draft build with a
    /// crease. The round must follow the wall, including when the wall moves away.
    /// For hinge height h, t = tan(theta), alpha = pi/2 + theta, the drafted box has
    /// volume 24000 - 30 t (200 - 20 h). The round removes a kite less a sector,
    /// 30 * 3^2 * (cot(alpha/2) - (pi-alpha)/2). Values below are nearest doubles
    /// of that closed form, independent of either modelling order.
    #[test]
    fn a_wall_under_a_top_round_drafts_without_leaving_a_crease() {
        all_fixes();
        for (angle, hinge, want) in [
            (THREE / 3.0, 0.0, 23_839.642_659_016_58),
            (THREE, 0.0, 23_634.321_811_935_468),
            (FIVE, 0.0, 23_427.935_133_526_1),
            (-THREE, 0.0, 24_249.052_129_460_277),
            (THREE, 20.0, 24_263.215_163_331_963),
        ] {
            let b = make_box([0.0; 3], [40.0, 30.0, 20.0]).unwrap();
            let rim = super::edge_at(&b, [0.0, 15.0, 20.0]);
            crate::blend::blend(
                &b,
                crate::blend::Blend::Round,
                &[rim],
                &[3.0],
                &[],
                crate::blend::Corners::Filled,
            )
            .unwrap();
            let o = order(&b);
            let wall = side(&b, &o, 0, 0.0);
            draft(&b, &o, &[wall], [0.0, 0.0, hinge], Z, Z, angle).unwrap();
            let got = volume(&b);
            assert!(rel(got, want) < 1e-9, "{angle} {hinge}: {got} != {want}");
            assert_eq!(b.counts().unwrap()[0], 7);
            let report = b.check(crate::CheckLevel::All).unwrap();
            assert_eq!(report.failures, 0, "{}", report.text);
        }
    }

    /// A body of revolution about z, R 20 at z = 0, H 60 tall, its side drafted about its
    /// circle on z = 0 to rho = R - t z and its top rim rounded r 2 after (#22803). With
    /// `q = sqrt(1 + t^2)`: the round's centre circle is at `z = H - r`,
    /// `rho_c = R - t (H - r) - r q`; it meets the side at `z_s = H - r + r t / q`, where the
    /// side's radius is `rho_s = R - t z_s`; the frustum below `z_s` is
    /// `pi z_s (R^2 + R rho_s + rho_s^2) / 3` and the cap above it pi times the integral of
    /// `(rho_c + sqrt(r^2 - u^2))^2` for u from `r t / q` to r. Each the
    /// double nearest its expression, for t = tan 3 degrees (leaning in), -tan 3 degrees
    /// (leaning out) and tan(atan(1/6) + 3 degrees) (the cone R 20 to 10 drafted 3 degrees
    /// more).
    const ROUNDED_RIM_IN: f64 = 64_086.644_031_166_45;
    const ROUNDED_RIM_OUT: f64 = 87_735.999_129_625_95;
    const ROUNDED_CONE_RIM: f64 = 36_435.608_305_851_325;

    /// The side of a cylinder R 20 x 60 (and of a cone R 20 to 10 x 60) whose top rim is
    /// rounded 2 drafted 3 degrees about its circle on z = 0 (#22803): the round can't be
    /// extended to meet the drafted side (leaning in, the cone at z = 58 is at rho 16.95,
    /// inside the round's torus, rho 18 to 20), so it follows the side as a face offset's
    /// blends do: taken off, the side drafted, the new rim rounded 2 again. The body is the
    /// one drafted first and rounded after ([`ROUNDED_RIM_IN`]): its volume to rounding, valid
    /// at every check level, four faces (bottom, side, round, top).
    #[test]
    fn a_side_whose_rim_is_rounded_drafts_and_the_round_follows() {
        all_fixes();
        for (cone, angle, want) in [
            (false, THREE, ROUNDED_RIM_IN),
            (false, -THREE, ROUNDED_RIM_OUT),
            (true, THREE, ROUNDED_CONE_RIM),
        ] {
            let b = if cone {
                make_cone([0.0; 3], 20.0, 10.0, 60.0).unwrap()
            } else {
                make_cylinder([0.0; 3], 20.0, 60.0).unwrap()
            };
            let top_radius = if cone { 10.0 } else { 20.0 };
            let rim = super::edge_at(&b, [0.0, -top_radius, 60.0]);
            crate::blend::blend(
                &b,
                crate::blend::Blend::Round,
                &[rim],
                &[2.0],
                &[],
                crate::blend::Corners::Filled,
            )
            .unwrap();
            let o = order(&b);
            let side = face(&b, &o, |bx| {
                bx.min().z.abs() < 1e-9 && bx.max().z < 60.0 - 1e-6 && bx.max().z > 50.0
            });
            draft(&b, &o, &[side], [0.0; 3], Z, Z, angle).unwrap();
            let got = volume(&b);
            assert!(rel(got, want) < 1e-9, "cone {cone} {angle}: {got} {want}");
            let report = b.check(crate::CheckLevel::All).unwrap();
            assert_eq!(report.failures, 0, "cone {cone} {angle}: {}", report.text);
            assert_eq!(b.counts().unwrap()[0], 4, "cone {cone} {angle}");
        }
    }

    /// 1.5 degrees, radians.
    const ONE_AND_A_HALF: f64 = 0.026_179_938_779_914_945;

    /// The half x >= 0 of a 40 x 30 profile centred on the origin, extruded from z = -10 to 10,
    /// its corner at (20, 15) rounded R 3 between the end x = 20 and the wall y = 15: drawn as
    /// the profile's arc (`drawn`), or sharp and rounded after by a fillet. One half of a block
    /// parted on the plane x = 0. All of it moved by `at` (the profile's plane through
    /// (at x, at y, 0), the extrusion about z = at z).
    fn corner_half(drawn: bool, at: [f64; 3]) -> crate::Body {
        use crate::prism::extrude_planar_regions;
        use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
        let v = |x: f64, y: f64| Vec2::new(x, y);
        let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
        let segs = if drawn {
            vec![
                line(v(0.0, -15.0), v(20.0, -15.0)),
                line(v(20.0, -15.0), v(20.0, 12.0)),
                Seg2::Arc {
                    center: v(17.0, 12.0),
                    radius: 3.0,
                    start: 0.0,
                    sweep: PI / 2.0,
                },
                line(v(17.0, 15.0), v(0.0, 15.0)),
                line(v(0.0, 15.0), v(0.0, -15.0)),
            ]
        } else {
            Loop2::polygon(&[v(0.0, -15.0), v(20.0, -15.0), v(20.0, 15.0), v(0.0, 15.0)]).segs
        };
        let region = Region2 {
            outer: Loop2 { segs },
            holes: vec![],
        };
        let plane = Plane {
            origin: Vec3::new(at[0], at[1], 0.0),
            ..Plane::XY
        };
        let b = extrude_planar_regions(&plane, &[region], at[2] - 10.0, at[2] + 10.0).unwrap();
        if !drawn {
            let corner = super::edge_at(&b, [at[0] + 20.0, at[1] + 15.0, at[2]]);
            crate::blend::blend(
                &b,
                crate::blend::Blend::Round,
                &[corner],
                &[3.0],
                &[],
                crate::blend::Corners::Filled,
            )
            .unwrap();
        }
        b
    }

    /// [`corner_half`]'s walls y = ±15 and z = ±10 drafted by `a` along +x about the plane
    /// x = n, leaning in going along x (Shrink: n = 0; Enlarge: n = 20), the round put back at
    /// R 3 against the drafted wall: `(a, n, volume)`, the doubles nearest the closed forms.
    ///
    /// With t = tan a and s(x) = (x - n) t, the sharp half's section at x is
    /// (30 - 2 s)(20 - 2 s), so it is 12000 - 100 S1 + 4 S2 with S1 = t ((20 - n)^2 - n^2) / 2
    /// and S2 = t^2 ((20 - n)^3 + n^3) / 3. The round runs along z between x = 20 and the wall
    /// y = 15 - s(x), 90 + a degrees apart inside, and takes off the kite r L (L = r cot(45 + a/2))
    /// less the sector r^2 (90 - a) / 2: A = 9 (cot(45 + a/2) - (90 - a) / 2) (the angle in
    /// radians), over the height 2 (10 - s(xbar)) at its centroid's xbar (the height is linear in x).
    /// The same corner made as a box with its edge filleted drafts to these to about 1e-15
    /// (the `drawn = false` cases of the test below).
    const CORNER_HALF_DRAFTED: [(f64, f64, f64); 4] = [
        (ONE_AND_A_HALF, 0.0, 11_449.103_931_279_513),
        (ONE_AND_A_HALF, 20.0, 12_494.637_980_342_884),
        (THREE, 0.0, 10_950.453_969_360_347),
        (THREE, 20.0, 13_043.185_234_292_092),
    ];

    /// A corner R 3 drawn as the profile's arc follows its drafted wall as the same corner made
    /// by a fillet does: [`corner_half`]'s four walls drafted along x, Shrink and Enlarge, 1.5
    /// and 3 degrees, each body the closed form ([`CORNER_HALF_DRAFTED`]), valid at every check
    /// level, seven faces; the same far from the origin (moved by (1e4, -2e4, 5e3), which moves
    /// no volume). The drawn wall's plane is made only as far as the arc (x = 17), so taking the
    /// round off grows the wall past its plane's extent, and the drafted plane, a copy of it
    /// turned about its hinge, stopped there too: the move was refused ("its offset's loops
    /// cross" at the wall; "not a manifold solid"). The fillet's wall keeps the plane the
    /// profile's sharp corner made.
    #[test]
    fn a_corner_drawn_in_the_profile_follows_its_drafted_wall_as_a_fillet_does() {
        all_fixes();
        let x = [1.0, 0.0, 0.0];
        for at in [[0.0; 3], [1e4, -2e4, 5e3]] {
            for (angle, n, want) in CORNER_HALF_DRAFTED {
                for drawn in [false, true] {
                    let b = corner_half(drawn, at);
                    let o = order(&b);
                    let walls = [
                        [10.0, 15.0, 0.0],
                        [10.0, -15.0, 0.0],
                        [10.0, 0.0, 10.0],
                        [10.0, 0.0, -10.0],
                    ]
                    .map(|p| super::through(&b, &o, [at[0] + p[0], at[1] + p[1], at[2] + p[2]]));
                    let what = format!("drawn {drawn}, {angle} about x = {n}, at {at:?}");
                    let neutral = [at[0] + n, at[1], at[2]];
                    draft(&b, &o, &walls, neutral, x, x, angle)
                        .unwrap_or_else(|e| panic!("{what}: {e:?}"));
                    let got = volume(&b);
                    assert!(rel(got, want) < 1e-9, "{what}: {got} {want}");
                    let report = b.check(crate::CheckLevel::All).unwrap();
                    assert_eq!(report.failures, 0, "{what}: {}", report.text);
                    assert_eq!(b.counts().unwrap()[0], 7, "{what}");
                }
            }
        }
    }

    /// An obround 18 between its round ends' axes, r 6, extruded from z = -4 to 4.
    fn obround() -> crate::Body {
        use crate::prism::extrude_planar_regions;
        use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
        let v = |x: f64, y: f64| Vec2::new(x, y);
        let end = |x: f64, start: f64| Seg2::Arc {
            center: v(x, 0.0),
            radius: 6.0,
            start,
            sweep: PI,
        };
        let segs = vec![
            Seg2::Line {
                a: v(-9.0, -6.0),
                b: v(9.0, -6.0),
            },
            end(9.0, -PI / 2.0),
            Seg2::Line {
                a: v(9.0, 6.0),
                b: v(-9.0, 6.0),
            },
            end(-9.0, PI / 2.0),
        ];
        let region = Region2 {
            outer: Loop2 { segs },
            holes: vec![],
        };
        extrude_planar_regions(&Plane::XY, &[region], -4.0, 4.0).unwrap()
    }

    /// [`obround`] with a rib 3 thick (z from -1.5 to 1.5) joined to its flat y = -6 over the
    /// flat's whole length, out to y = -30: the rib's ends x = -9 and x = 9 stand on the lines
    /// where the flat runs into the rounds, and the flat is two faces, one on each side of the
    /// rib. The body moved by `at`.
    fn obround_with_a_rib_over_its_flat(at: [f64; 3]) -> crate::Body {
        let rib = make_box([-9.0, -30.0, -1.5], [18.0, 25.0, 3.0]).unwrap();
        let b = crate::boolean::boolean(obround(), rib, crate::BooleanOp::Union)
            .unwrap()
            .unwrap();
        b.transform(&crate::affine::translation(at).unwrap())
            .unwrap();
        assert_eq!(b.counts().unwrap(), [12, 26, 16]);
        b
    }

    /// solidcraft#38166: the sides of [`obround_with_a_rib_over_its_flat`] drafted 1 degree
    /// along z about z = n, with a half of the ribbed flat not picked, which stays at y = -6.
    ///
    /// With t = tan 1 degree the round ends' radius at z is r = 6 - (z - n) t. Where every side
    /// follows, the section is pi r^2 + 36 r, and the rib adds 18 (30 - r) over its thickness.
    /// Beside the half that stays r is over 6, so the round and the flat cross: the flat runs on
    /// past its old edge to the round and cuts off what lies past y = -6, 18 (r - 6) and the
    /// two halves of the segment r^2 acos(6 / r) - 6 sqrt(r^2 - 36). Integrated over that half
    /// (dz = -dr / t) with S(r) = 9 (r - 6)^2 + r^3 acos(6 / r) / 3 - 4 r s + 72 ln(r + s),
    /// s = sqrt(r^2 - 36), it is (S(r at z = -4) - S(r at z = -1.5)) / t.
    ///
    /// Beside the rib the round keeps its foot on the rib's end, at y = -r. So each of the
    /// rib's two corners at the kept half, where four faces met in one point, opens into two:
    /// the flat, the round and the rib's side meet at y = -6, sqrt(r^2 - 36) past the rib's
    /// end, and the round, the rib's end and its side meet at y = -r. The arc between them, on
    /// the rib's side, is the edge added: one edge and one vertex more at each corner.
    ///
    /// Both halves picked (n = 0) is the draft that built before. The hinge at z = -1.4 puts
    /// the round's crossing of the rib's end (y = -6 at z = n) nearer the corner, 0.1, than its
    /// crossing of the rib's side, 0.145. The half on the other side of the rib is drafted the
    /// other way about z = -n, the same body mirrored. About z = 5 the rounds grow beside both
    /// halves, so neither has to be picked: all four corners open.
    #[test]
    #[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
    fn a_flat_split_by_a_rib_drafts_with_only_one_of_its_halves() {
        all_fixes();
        let t = (PI / 180.0).tan();
        let s_of = |r: f64| {
            let s = (r * r - 36.0).max(0.0).sqrt();
            9.0 * (r - 6.0).powi(2) + r.powi(3) * (6.0 / r).acos() / 3.0 - 4.0 * r * s
                + 72.0 * (r + s).ln()
        };
        // the hinge, whether the half below and the one above the rib is picked, and the
        // direction the sides lean
        let cases = [
            (0.0, [true, true], 1.0),
            (0.0, [false, true], 1.0),
            (-1.4, [false, true], 1.0),
            (2.0, [false, true], 1.0),
            (0.0, [true, false], -1.0),
            (1.4, [true, false], -1.0),
            (5.0, [false, false], 1.0),
        ];
        for at in [[0.0; 3], [1e3, -2e3, 5e2]] {
            for (n, picks, lean) in cases {
                let what =
                    format!("about z = {n}, halves {picks:?} picked, lean {lean}, at {at:?}");
                let r = |z: f64| 6.0 - lean * (z - n) * t;
                let squares = |a: f64, b: f64| (r(a).powi(3) - r(b).powi(3)) / (3.0 * lean * t);
                let firsts = |a: f64, b: f64| (r(a).powi(2) - r(b).powi(2)) / (2.0 * lean * t);
                let mut want = PI * squares(-4.0, 4.0)
                    + 36.0 * firsts(-4.0, 4.0)
                    + 18.0 * (90.0 - firsts(-1.5, 1.5));
                for (pick, z) in picks.into_iter().zip([[-4.0, -1.5], [1.5, 4.0]]) {
                    if !pick {
                        want -= (s_of(r(z[0])) - s_of(r(z[1]))) / (lean * t);
                    }
                }
                let b = obround_with_a_rib_over_its_flat(at);
                let o = order(&b);
                let mut points = vec![[15.0, 0.0, 0.0], [-15.0, 0.0, 0.0], [0.0, 6.0, 0.0]];
                for (pick, z) in picks.into_iter().zip([-3.0, 3.0]) {
                    if pick {
                        points.push([0.0, -6.0, z]);
                    }
                }
                let picked: Vec<usize> = points
                    .iter()
                    .map(|p| super::through(&b, &o, [at[0] + p[0], at[1] + p[1], at[2] + p[2]]))
                    .collect();
                let hinge = [at[0], at[1], at[2] + n];
                draft(&b, &o, &picked, hinge, Z, Z, lean * PI / 180.0)
                    .unwrap_or_else(|e| panic!("{what}: {e:?}"));
                let got = volume(&b);
                assert!(rel(got, want) < 1e-9, "{what}: {got} vs {want}");
                let opened = 2 * picks.iter().filter(|&&pick| !pick).count();
                assert_eq!(
                    b.counts().unwrap(),
                    [12, 26 + opened, 16 + opened],
                    "{what}"
                );
                assert!(b.is_manifold_solid().unwrap(), "{what}");
                let report = b.check(crate::CheckLevel::All).unwrap();
                assert_eq!(report.failures, 0, "{what}: {}", report.text);
            }
        }
        // the issue's figure
        let r = |z: f64| 6.0 - z * t;
        let figure = PI * (288.0 + 128.0 * t * t / 3.0) + 1728.0 + 1296.0
            - (s_of(r(-4.0)) - s_of(r(-1.5))) / t;
        assert!((figure - 3_926.534_477_772_3).abs() < 1e-8, "{figure}");
    }

    /// [`obround`] with a groove 3 wide and 3 deep cut into its flat where the rib of
    /// [`obround_with_a_rib_over_its_flat`] stands, one half of the flat not picked: past the
    /// groove's end the drafted round stands out beyond the kept half, and the groove's side,
    /// which faces the other way there, cannot cover the step. The corner of the rib is not
    /// this one's, so the draft is refused as before, and the body is left as it was.
    #[test]
    fn a_flat_split_by_a_groove_does_not_take_the_ribs_corner() {
        all_fixes();
        let tool = make_box([-9.0, -9.0, -1.5], [18.0, 6.0, 3.0]).unwrap();
        let b = crate::boolean::boolean(obround(), tool, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let counts = b.counts().unwrap();
        assert_eq!(counts, [12, 26, 16]);
        let before = volume(&b);
        let o = order(&b);
        let picked = [
            [15.0, 0.0, 0.0],
            [-15.0, 0.0, 0.0],
            [0.0, 6.0, 0.0],
            [0.0, -6.0, 3.0],
        ]
        .map(|p| super::through(&b, &o, p));
        let refused = draft(&b, &o, &picked, [0.0; 3], Z, Z, PI / 180.0).unwrap_err();
        assert!(
            format!("{refused:?}").contains("beside a tangent edge whose new faces now cross"),
            "{refused:?}"
        );
        assert_eq!(b.counts().unwrap(), counts);
        assert!(rel(volume(&b), before) < 1e-15);
    }

    /// solidcraft#33729 (found by SCX's truth catalogue, brett19): the block 20 x 20 x 10 with a
    /// boss r 4 standing on its side x = 20, along x out to x = 23 about (y, z) = (10, 5), the
    /// side drafted by a about z = 0. Drafted, the side is the plane x = 20 - z tan a (positive a
    /// leans it in), so the block is 4000 - 1000 tan a, and the boss runs from its end to the
    /// side's new plane: over its disc, 23 - (20 - z tan a), 16 pi (3 + 5 tan a) (the disc's
    /// centroid at z = 5). Every angle keeps the side's plane inside the block across the disc
    /// (z from 1 to 9). The boss lay wholly beyond the side's new plane, so it was taken for a
    /// feature the draft passes (a notch it cuts away) and dropped: the block alone came out.
    /// Leaning out by 10 degrees the side stays short of the boss's end everywhere on the disc:
    /// 4000 + 1000 tan a + 16 pi (3 - 5 tan a).
    #[test]
    #[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
    fn a_boss_on_a_drafted_side_stays_and_runs_on_to_the_side() {
        all_fixes();
        for degrees in [10.0f64, 20.0, 30.0, -10.0] {
            let block = make_box([0.0; 3], [20.0, 20.0, 10.0]).unwrap();
            let boss = make_cylinder([0.0; 3], 4.0, 3.0).unwrap();
            boss.transform(&crate::affine::rotation([0.0; 3], [0.0, 1.0, 0.0], PI / 2.0).unwrap())
                .unwrap();
            boss.transform(&crate::affine::translation([20.0, 10.0, 5.0]).unwrap())
                .unwrap();
            let b = crate::boolean::boolean(block, boss, crate::BooleanOp::Union)
                .unwrap()
                .unwrap();
            let o = order(&b);
            let side = face(&b, &o, |bx| {
                (bx.min().x - 20.0).abs() < 1e-9 && (bx.max().x - 20.0).abs() < 1e-9
            });
            let angle = degrees.to_radians();
            draft(&b, &o, &[side], [0.0; 3], Z, Z, angle)
                .unwrap_or_else(|e| panic!("{degrees}: {e:?}"));
            let t = angle.tan();
            let want = 4000.0 - 1000.0 * t + 16.0 * PI * (3.0 + 5.0 * t);
            let got = volume(&b);
            assert!(rel(got, want) < 1e-9, "{degrees}: {got} vs {want}");
            assert_eq!(b.counts().unwrap()[0], 8, "{degrees}: the boss is kept");
            let report = b.check(crate::CheckLevel::All).unwrap();
            assert_eq!(report.failures, 0, "{degrees}: {}", report.text);
        }
        // the issue's figure at 10 degrees
        let t = 10f64.to_radians().tan();
        assert!((4000.0 - 1000.0 * t + 16.0 * PI * (3.0 + 5.0 * t) - 4_018.785_27).abs() < 1e-6);
    }

    /// The block 60 x 40 x 25 (x -30 to 30, y -20 to 20), its four sides drafted 3 degrees
    /// about its bottom, leaning in, and its top edges rounded r 2 after (#24990). With
    /// t = tan 3 degrees: the drafted block is 60 40 25 - 100 t 25^2 + 4 t^2 25^3 / 3. Each
    /// top edge's round, between the top and a side 93 degrees apart inside, has tangent
    /// length L = r tan(45 - 1.5 degrees) and takes off the kite r L less the sector
    /// r^2 (87 degrees) / 2: A = 0.758985368, its centroid d = 0.398728596 in from the
    /// edge. The rounds meet mitred on the corners' diagonal planes, so the four take off A
    /// times the centroid's path, 4 (a + b) - 8 d with a = 30 - 25 t and b = 20 - 25 t
    /// (Pappus): 56781.734114172 - 141.420692781. The double nearest it.
    const ROUNDED_DRAFTED_BLOCK: f64 = 56_640.313_421_391_32;

    /// solidcraft#33728 (found by SCX's truth catalogue, brett19): the cylinder R 20 x 60
    /// rounded 2 at its top rim, and a boss r 2.4, 4.8 high, standing on z = 60 about (21, 0):
    /// over the round, which falls away below z = 60 past rho 18, so the union keeps it a lump of
    /// its own. The side drafted 3 degrees out about z = 0 carries the rim out to rho
    /// 20 + 60 tan 3, and the top flat out past rho 21: the boss now stands on it, one solid
    /// with the body. The boss lies above z = 60 and the body below, so the volumes add:
    /// [`ROUNDED_RIM_OUT`] and pi 2.4^2 4.8. The draft edited the body's lump alone and left
    /// the boss a second shell touching it (the right volume, two solids). Drafted 3 degrees in,
    /// the rim moves away from the boss, which stays a lump apart: [`ROUNDED_RIM_IN`] and the
    /// boss, two solids.
    #[test]
    fn a_side_drafted_out_under_a_boss_over_its_round_joins_the_boss() {
        all_fixes();
        let boss = PI * 2.4 * 2.4 * 4.8;
        for (angle, rim, solids) in [(-THREE, ROUNDED_RIM_OUT, 1), (THREE, ROUNDED_RIM_IN, 2)] {
            let b = make_cylinder([0.0; 3], 20.0, 60.0).unwrap();
            let edge = super::edge_at(&b, [0.0, 20.0, 60.0]);
            crate::blend::blend(
                &b,
                crate::blend::Blend::Round,
                &[edge],
                &[2.0],
                &[],
                crate::blend::Corners::Filled,
            )
            .unwrap();
            let pad = make_cylinder([21.0, 0.0, 60.0], 2.4, 4.8).unwrap();
            let b = crate::boolean::boolean(b, pad, crate::BooleanOp::Union)
                .unwrap()
                .unwrap();
            assert_eq!(b.solid_count().unwrap(), 2, "{angle}: two lumps before");
            let o = order(&b);
            let side = face(&b, &o, |bx| {
                bx.min().z.abs() < 1e-9 && bx.max().z < 60.0 - 1e-6 && bx.max().z > 50.0
            });
            draft(&b, &o, &[side], [0.0; 3], Z, Z, angle)
                .unwrap_or_else(|e| panic!("{angle}: {e:?}"));
            let got = volume(&b);
            assert!(
                rel(got, rim + boss) < 1e-9,
                "{angle}: {got} vs {}",
                rim + boss
            );
            assert_eq!(b.solid_count().unwrap(), solids, "{angle}");
            let report = b.check(crate::CheckLevel::All).unwrap();
            assert_eq!(report.failures, 0, "{angle}: {}", report.text);
        }
    }

    /// #24990: a boss r 2.4, 4.8 high, standing on a rounded top across the round's
    /// contact line (on the block 60 x 40 x 25, round r 2, its contact line at x 28: the boss
    /// at x 26, 27 or 27.6; on the cylinder r 20 x 60, contact circle at rho 18: at rho 17 or
    /// 17.6 on the x axis, and at rho 17 a quarter turn round), its underside on the top's
    /// plane overhanging the round, and the sides under the round drafted 3 degrees about the
    /// bottom. The round's contact line was in pieces (the top's, the boss underside's), so
    /// the draft refused it. The boss now comes off, the sides draft with the round following
    /// them, and the boss goes back on where it was: the body as drafted first, rounded after
    /// and the boss joined on, its underside still on the top's plane. The boss stands wholly
    /// above the top's plane and the body wholly below it, so the volumes add:
    /// [`ROUNDED_DRAFTED_BLOCK`] or [`ROUNDED_RIM_IN`], and pi 2.4^2 4.8. Valid at every
    /// check level.
    #[test]
    fn a_boss_on_a_rounded_top_edge_stays_on_the_top_while_the_sides_under_it_draft() {
        all_fixes();
        let boss = PI * 2.4 * 2.4 * 4.8;
        let block_sides = [[30.0, 0.0], [-30.0, 0.0], [0.0, 20.0], [0.0, -20.0]];
        for (cylinder, at) in [
            (false, [26.0, 0.0]),
            (false, [27.0, 0.0]),
            (false, [27.6, 0.0]),
            (true, [17.0, 0.0]),
            (true, [17.6, 0.0]),
            (true, [0.0, 17.0]),
        ] {
            let (b, top) = if cylinder {
                (make_cylinder([0.0; 3], 20.0, 60.0).unwrap(), 60.0)
            } else {
                (
                    make_box([-30.0, -20.0, 0.0], [60.0, 40.0, 25.0]).unwrap(),
                    25.0,
                )
            };
            let rims: Vec<usize> = if cylinder {
                vec![super::edge_at(&b, [0.0, -20.0, 60.0])]
            } else {
                block_sides
                    .iter()
                    .map(|&[x, y]| super::edge_at(&b, [x, y, 25.0]))
                    .collect()
            };
            crate::blend::blend(
                &b,
                crate::blend::Blend::Round,
                &rims,
                &[2.0],
                &[],
                crate::blend::Corners::Filled,
            )
            .unwrap();
            let post = make_cylinder([at[0], at[1], top], 2.4, 4.8).unwrap();
            let b = crate::boolean::boolean(b, post, crate::BooleanOp::Union)
                .unwrap()
                .unwrap();
            let o = order(&b);
            let sides: Vec<usize> = if cylinder {
                vec![face(&b, &o, |bx| {
                    bx.min().z.abs() < 1e-9 && bx.max().z < 60.0 - 1e-6 && bx.max().z > 50.0
                })]
            } else {
                block_sides
                    .iter()
                    .map(|&[x, y]| {
                        let (axis, at) = if x == 0.0 { (1, y) } else { (0, x) };
                        side(&b, &o, axis, at)
                    })
                    .collect()
            };
            draft(&b, &o, &sides, [0.0; 3], Z, Z, THREE).unwrap();
            let want = boss
                + if cylinder {
                    ROUNDED_RIM_IN
                } else {
                    ROUNDED_DRAFTED_BLOCK
                };
            let got = volume(&b);
            assert!(rel(got, want) < 1e-9, "{cylinder} {at:?}: {got} {want}");
            assert!(b.is_manifold_solid().unwrap(), "{cylinder} {at:?}");
            let report = b.check(crate::CheckLevel::All).unwrap();
            assert_eq!(report.failures, 0, "{cylinder} {at:?}: {}", report.text);
        }
    }

    /// Where SolidCraft's primitives start their circles, radians from +x (its `SEAM_ANGLE`):
    /// the seams of its cylinders' walls, and of a round on their rims, lie there.
    const APP_SEAM: f64 = 0.6131;

    /// The cylinder r `radius` about z from `base`, `height` high, as SolidCraft builds one: a
    /// circle starting at [`APP_SEAM`] extruded along z.
    fn app_cylinder(base: [f64; 3], radius: f64, height: f64) -> crate::Body {
        use crate::sweep::{extrude, Curve, DraftCorner};
        let circle = Curve::Arc {
            center: base,
            axis: Z,
            reference: [1.0, 0.0, 0.0],
            radius,
            start: APP_SEAM,
            end: APP_SEAM + 2.0 * PI,
        };
        extrude(&[circle], Z, height, 0.0, DraftCorner::default(), true).unwrap()
    }

    /// #25310: the parts of [`a_boss_on_a_rounded_top_edge_stays_on_the_top_while_the_sides_under_it_draft`]
    /// with the boss clear of the round before the draft and across it after: the drafted
    /// sides lean in under the top, so the round's contact line on the top moves in (on the
    /// block from x 28 to 30 - 25 t - 2 tan(43.5 degrees) = 26.79, on the cylinder from rho
    /// 18 to `rho_c` = 20 - 58 t - 2 sqrt(1 + t^2) = 14.96, t = tan 3 degrees). The boss on the
    /// block at x 25 spans x 22.6 to 27.4; on the cylinder at rho 15 it spans rho 12.6 to
    /// 17.4, at rho 14 rho 11.6 to 16.4. Each cylinder both as [`make_cylinder`] builds it and
    /// as SolidCraft does ([`app_cylinder`], its seams elsewhere round the axis). The body is
    /// the one drafted first, rounded after and the boss joined on, its underside on the
    /// top's plane: [`ROUNDED_DRAFTED_BLOCK`] or [`ROUNDED_RIM_IN`], and pi 2.4^2 4.8. Before,
    /// the round put back ran into the boss: refused ("no room", or a bare status), or built
    /// with the round stopping at the boss's wall, the material under the boss left on
    /// (SolidCraft's cylinder, boss at rho 15: 2.947 too much). The cylinder as
    /// [`make_cylinder`] builds it (its seams at +x) gives the same body too, as with a boss
    /// the round never reaches ([`a_boss_the_round_never_reaches_stays_on_the_top_as_before`]):
    /// it was refused while taking the round off failed at its seam's vertex on the top's rim,
    /// and the round's removal now goes across that vertex.
    #[test]
    fn a_boss_the_round_reaches_only_once_the_sides_lean_in_stays_on_the_top() {
        all_fixes();
        let boss = PI * 2.4 * 2.4 * 4.8;
        let block_sides = [[30.0, 0.0], [-30.0, 0.0], [0.0, 20.0], [0.0, -20.0]];
        let mut wrong = Vec::new();
        // (on the block, or the cylinder as make_cylinder or SolidCraft builds it; the boss)
        for (part, at) in [
            ("block", [25.0, 0.0]),
            ("cylinder", [15.0, 0.0]),
            ("cylinder", [14.0, 0.0]),
            ("app cylinder", [15.0, 0.0]),
            ("app cylinder", [14.0, 0.0]),
        ] {
            let cylinder = part != "block";
            let (b, post, want) = match part {
                "block" => (
                    make_box([-30.0, -20.0, 0.0], [60.0, 40.0, 25.0]).unwrap(),
                    make_cylinder([at[0], at[1], 25.0], 2.4, 4.8).unwrap(),
                    ROUNDED_DRAFTED_BLOCK + boss,
                ),
                "cylinder" => (
                    make_cylinder([0.0; 3], 20.0, 60.0).unwrap(),
                    make_cylinder([at[0], at[1], 60.0], 2.4, 4.8).unwrap(),
                    ROUNDED_RIM_IN + boss,
                ),
                _ => (
                    app_cylinder([0.0; 3], 20.0, 60.0),
                    app_cylinder([at[0], at[1], 60.0], 2.4, 4.8),
                    ROUNDED_RIM_IN + boss,
                ),
            };
            let rims: Vec<usize> = if cylinder {
                vec![super::edge_at(&b, [0.0, -20.0, 60.0])]
            } else {
                block_sides
                    .iter()
                    .map(|&[x, y]| super::edge_at(&b, [x, y, 25.0]))
                    .collect()
            };
            crate::blend::blend(
                &b,
                crate::blend::Blend::Round,
                &rims,
                &[2.0],
                &[],
                crate::blend::Corners::Filled,
            )
            .unwrap();
            let b = crate::boolean::boolean(b, post, crate::BooleanOp::Union)
                .unwrap()
                .unwrap();
            let o = order(&b);
            let sides: Vec<usize> = if cylinder {
                vec![face(&b, &o, |bx| {
                    bx.min().z.abs() < 1e-9 && bx.max().z < 60.0 - 1e-6 && bx.max().z > 50.0
                })]
            } else {
                block_sides
                    .iter()
                    .map(|&[x, y]| {
                        let (axis, at) = if x == 0.0 { (1, y) } else { (0, x) };
                        side(&b, &o, axis, at)
                    })
                    .collect()
            };
            // (an older failure's detail is not this call's)
            drop(crate::session::take_failure_detail());
            let r = draft(&b, &o, &sides, [0.0; 3], Z, Z, THREE);
            if let Err(e) = r {
                wrong.push(format!(
                    "{part} {at:?}: {e:?} ({:?})",
                    crate::session::take_failure_detail()
                ));
                continue;
            }
            let got = volume(&b);
            let report = b.check(crate::CheckLevel::All).unwrap();
            if rel(got, want) >= 1e-9 || report.failures != 0 {
                wrong.push(format!(
                    "{part} {at:?}: volume {got}, want {want}; {}",
                    report.text
                ));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// #25310's parts with the boss where the round never reaches it: on the block at the
    /// top's middle (x -2.4 to 2.4, the round's contact lines after the draft at x and y
    /// +-26.79, +-16.79), on the cylinder at rho 5 (rho 2.6 to 7.4, the contact circle after
    /// the draft at rho 14.96). The body is the one drafted first, rounded after and the boss
    /// joined on, as when the boss is reached: [`ROUNDED_DRAFTED_BLOCK`] or
    /// [`ROUNDED_RIM_IN`], and pi 2.4^2 4.8, valid at every check level, as before #25310:
    /// the draft leaves such a boss where it is and never takes it off. The cylinder as
    /// [`make_cylinder`] builds it (its seams at +x) gives the same body, valid at every check
    /// level: it was refused while taking the round off failed at the seam's vertex on the
    /// top's rim, and the round's removal now goes across that vertex.
    #[test]
    fn a_boss_the_round_never_reaches_stays_on_the_top_as_before() {
        all_fixes();
        let boss = PI * 2.4 * 2.4 * 4.8;
        let block_sides = [[30.0, 0.0], [-30.0, 0.0], [0.0, 20.0], [0.0, -20.0]];
        let mut wrong = Vec::new();
        for (part, at) in [
            ("block", [0.0, 0.0]),
            ("cylinder", [5.0, 0.0]),
            ("app cylinder", [5.0, 0.0]),
        ] {
            let cylinder = part != "block";
            let (b, post, want) = match part {
                "block" => (
                    make_box([-30.0, -20.0, 0.0], [60.0, 40.0, 25.0]).unwrap(),
                    make_cylinder([at[0], at[1], 25.0], 2.4, 4.8).unwrap(),
                    ROUNDED_DRAFTED_BLOCK + boss,
                ),
                "cylinder" => (
                    make_cylinder([0.0; 3], 20.0, 60.0).unwrap(),
                    make_cylinder([at[0], at[1], 60.0], 2.4, 4.8).unwrap(),
                    ROUNDED_RIM_IN + boss,
                ),
                _ => (
                    app_cylinder([0.0; 3], 20.0, 60.0),
                    app_cylinder([at[0], at[1], 60.0], 2.4, 4.8),
                    ROUNDED_RIM_IN + boss,
                ),
            };
            let rims: Vec<usize> = if cylinder {
                vec![super::edge_at(&b, [0.0, -20.0, 60.0])]
            } else {
                block_sides
                    .iter()
                    .map(|&[x, y]| super::edge_at(&b, [x, y, 25.0]))
                    .collect()
            };
            crate::blend::blend(
                &b,
                crate::blend::Blend::Round,
                &rims,
                &[2.0],
                &[],
                crate::blend::Corners::Filled,
            )
            .unwrap();
            let b = crate::boolean::boolean(b, post, crate::BooleanOp::Union)
                .unwrap()
                .unwrap();
            let o = order(&b);
            let sides: Vec<usize> = if cylinder {
                vec![face(&b, &o, |bx| {
                    bx.min().z.abs() < 1e-9 && bx.max().z < 60.0 - 1e-6 && bx.max().z > 50.0
                })]
            } else {
                block_sides
                    .iter()
                    .map(|&[x, y]| {
                        let (axis, at) = if x == 0.0 { (1, y) } else { (0, x) };
                        side(&b, &o, axis, at)
                    })
                    .collect()
            };
            let r = draft(&b, &o, &sides, [0.0; 3], Z, Z, THREE);
            if let Err(e) = r {
                wrong.push(format!("{part} {at:?}: {e:?}"));
                continue;
            }
            let got = volume(&b);
            let report = b.check(crate::CheckLevel::All).unwrap();
            if rel(got, want) >= 1e-9 || report.failures != 0 {
                wrong.push(format!(
                    "{part} {at:?}: volume {got}, want {want}; {}",
                    report.text
                ));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// #26100: a round boss hanging from a pocket's ceiling and merging into the pocket's
    /// concave cylindrical wall drafts 1.5° together with the pocket wall regardless of where
    /// the boss or pocket cylinder seams sit (all at exact centre distance 8: `(8, 0)` at 0°
    /// with neither seam on the wall, `(6.4, -4.8)` at -36.87° where the open boss seam crosses
    /// the cone-cone edge, and `(792/101, 160/101)` at +11.42° where the closed pocket seam
    /// ends on the boss notch). The drafted volume is the closed-form block frustum less the
    /// widening pocket frustum plus the intersection of the two circles
    /// `R(z) = 10 + z tan(1.5°)` and `r(z) = 3 - z tan(1.5°)` at centre distance 8 integrated
    /// over `z ∈ [5, 15]`:
    /// `31169.364669662580 - 4899.909825388188 + 223.831247871726 = 26493.286092146118`.
    #[test]
    fn boss_merging_into_curved_pocket_wall_drafts_at_every_seam_azimuth() {
        const WANT: f64 = 26_493.286_092_146_118;
        const ANGLE: f64 = 1.5 * PI / 180.0;
        all_fixes();
        for (label, bx, by) in [
            ("0 deg (neither seam on wall)", 8.0_f64, 0.0_f64),
            (
                "-36.87 deg (open boss seam crosses cone-cone edge)",
                6.4_f64,
                -4.8_f64,
            ),
            (
                "+11.42 deg (pocket seam ends on boss notch)",
                792.0 / 101.0,
                160.0 / 101.0,
            ),
        ] {
            let block = make_box([-20.0, -20.0, 0.0], [40.0, 40.0, 20.0]).unwrap();
            let pocket = make_cylinder([0.0, 0.0, 0.0], 10.0, 15.0).unwrap();
            let b = crate::boolean::boolean(block, pocket, crate::BooleanOp::Subtract)
                .unwrap()
                .unwrap();
            let boss = make_cylinder([bx, by, 5.0], 3.0, 10.0).unwrap();
            let b = crate::boolean::boolean(b, boss, crate::BooleanOp::Union)
                .unwrap()
                .unwrap();
            let o = order(&b);
            let mut sides = Vec::new();
            for &(axis, at) in &[(0, 20.0), (0, -20.0), (1, 20.0), (1, -20.0)] {
                sides.push(side(&b, &o, axis, at));
            }
            {
                let k = super::Kernel::default();
                let brep = b.lock();
                for (i, &f) in o.faces.iter().enumerate() {
                    let bb = super::face_bounding_box(&k, &brep, f, true).unwrap();
                    let is_pocket = (bb.max().z - 15.0).abs() < 1e-3
                        && bb.min().z.abs() < 1e-3
                        && (bb.max().y > 9.0 || bb.min().y < -9.0);
                    let is_boss = (bb.min().z - 5.0).abs() < 1e-3
                        && (bb.max().z - 15.0).abs() < 1e-3
                        && (bb.max().x - bb.min().x) < 7.0;
                    if is_pocket || is_boss {
                        sides.push(i);
                    }
                }
            }
            draft(&b, &o, &sides, [0.0; 3], Z, Z, ANGLE).unwrap();
            let got = volume(&b);
            assert!(rel(got, WANT) < 1e-9, "{label}: got {got}, want {WANT}");
            assert!(b.is_manifold_solid().unwrap(), "{label}");
            let report = b.check(crate::CheckLevel::All).unwrap();
            assert_eq!(report.failures, 0, "{label}: {}", report.text);
        }
    }

    /// (solidcore#3476, solidcore#3477) A cylinder r 10 × 20 with a blind radial hole r 2 whose
    /// mouth passes `1e-5` from the cylinder's `+x` seam builds both an outward offset (+0.5)
    /// and a 3° draft about `z = 0`, matching the rotationally identical body whose hole sits
    /// a quarter turn away from the seam (on `+y`) to within `1e-9` relative volume.
    #[test]
    fn hole_hair_off_seam_offset_and_draft_match_quarter_turn_away() {
        all_fixes();
        let make_part = |quarter_turn: bool| {
            let cyl = make_cylinder([0.0; 3], 10.0, 20.0).unwrap();
            let off = 2.0 + 1e-5;
            let hole = make_cylinder([0.0; 3], 2.0, 8.0).unwrap();
            let xf = if quarter_turn {
                // Hole along +y from (-off, 6, 10): z -> +y, y -> -z, x -> +x (det +1).
                [
                    [1.0, 0.0, 0.0, 0.0],
                    [0.0, 0.0, -1.0, 0.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [-off, 6.0, 10.0, 1.0],
                ]
            } else {
                // Hole along +x from (6, off, 10): z -> +x, x -> -z, y -> +y (det +1).
                [
                    [0.0, 0.0, -1.0, 0.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [1.0, 0.0, 0.0, 0.0],
                    [6.0, off, 10.0, 1.0],
                ]
            };
            hole.transform(&xf).unwrap();
            crate::boolean::boolean(cyl, hole, crate::BooleanOp::Subtract)
                .unwrap()
                .unwrap()
        };
        let pick_outer = |b: &crate::Body| -> usize {
            crate::pick::faces(b, &[[-10.0, 0.0, 10.0]], 1e-3)
                .unwrap()
                .unwrap()[0]
        };
        // Offset +0.5
        let hair_off = make_part(false);
        let ref_off = make_part(true);
        let f_hair = pick_outer(&hair_off);
        let f_ref = pick_outer(&ref_off);
        crate::offset_faces(&hair_off, &order(&hair_off), &[f_hair], 0.5).unwrap();
        crate::offset_faces(&ref_off, &order(&ref_off), &[f_ref], 0.5).unwrap();
        assert!(hair_off.is_manifold_solid().unwrap());
        assert_eq!(hair_off.check(crate::CheckLevel::All).unwrap().failures, 0);
        let (v_hair_off, v_ref_off) = (volume(&hair_off), volume(&ref_off));
        assert!(
            rel(v_hair_off, v_ref_off) < 1e-9,
            "offset: {v_hair_off} vs {v_ref_off}"
        );
        // Draft 3 deg
        let hair_dr = make_part(false);
        let ref_dr = make_part(true);
        let f_hair = pick_outer(&hair_dr);
        let f_ref = pick_outer(&ref_dr);
        let angle = 3.0 * PI / 180.0;
        draft(&hair_dr, &order(&hair_dr), &[f_hair], [0.0; 3], Z, Z, angle).unwrap();
        draft(&ref_dr, &order(&ref_dr), &[f_ref], [0.0; 3], Z, Z, angle).unwrap();
        assert!(hair_dr.is_manifold_solid().unwrap());
        assert_eq!(hair_dr.check(crate::CheckLevel::All).unwrap().failures, 0);
        let (v_hair_dr, v_ref_dr) = (volume(&hair_dr), volume(&ref_dr));
        assert!(
            rel(v_hair_dr, v_ref_dr) < 1e-9,
            "draft: {v_hair_dr} vs {v_ref_dr}"
        );
    }

    /// A boss r 10 about (20, 20), z 10 to 20, drawn as two faces: a circle extruded as two
    /// half arcs, so its wall is split along the rulings through (10, 20) and (30, 20) and its
    /// top has a vertex on each, where the two wall faces and the top meet.
    fn split_boss(on_block: bool) -> crate::Body {
        use crate::prism::extrude_planar_regions;
        use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
        let half = |start: f64| Seg2::Arc {
            center: Vec2::new(20.0, 20.0),
            radius: 10.0,
            start,
            sweep: PI,
        };
        let disc = Region2 {
            outer: Loop2 {
                segs: vec![half(0.0), half(PI)],
            },
            holes: vec![],
        };
        let boss = extrude_planar_regions(&Plane::XY, &[disc], 10.0, 20.0).unwrap();
        if !on_block {
            return boss;
        }
        let block = make_box([0.0; 3], [40.0, 40.0, 10.0]).unwrap();
        crate::boolean::boolean(block, boss, crate::BooleanOp::Union)
            .unwrap()
            .unwrap()
    }

    /// The top of a split boss (alone, and standing on a 40 x 40 x 10 block) drafted 3 degrees
    /// about the line x = 25 on it, pulled along x, leaning in going along x: the top turns
    /// to z = 20 - (x - 25) tan 3 degrees, 5 tan 3 degrees above z = 20 at the axis, so the boss
    /// gains pi r^2 5 tan 3 degrees; leaning out it loses as much. The top's vertices on the
    /// split rulings meet the turned top where the rulings cross it (#3005 refused them: two
    /// faces of one cylinder at a vertex where a plane moves). Valid at every check level.
    ///
    /// The split wall's halves are extended past their rulings, so the top's new edges are
    /// fitted, within the B-rep's tolerance (2e-5) of the ellipse: the volume is held to that
    /// tolerance over the top's area (under 315). The same boss drawn as one face with a seam
    /// keeps an exact ellipse and lands on the closed form to rounding.
    #[test]
    fn the_top_of_a_boss_split_along_its_rulings() {
        all_fixes();
        let x = [1.0, 0.0, 0.0];
        let band = 2e-5 * 315.0;
        for (split, on_block) in [(true, false), (true, true), (false, false)] {
            for (angle, sign) in [(THREE, 1.0), (-THREE, -1.0)] {
                let b = if split {
                    split_boss(on_block)
                } else {
                    make_cylinder([20.0, 20.0, 10.0], 10.0, 10.0).unwrap()
                };
                let before = volume(&b);
                let o = order(&b);
                let top = face(&b, &o, |bx| {
                    (bx.min().z - 20.0).abs() < 1e-9 && (bx.max().z - 20.0).abs() < 1e-9
                });
                draft(&b, &o, &[top], [25.0, 0.0, 0.0], x, x, angle).unwrap();
                let want = before + sign * PI * 10.0 * 10.0 * 5.0 * TAN_THREE;
                let got = volume(&b);
                if split {
                    assert!(
                        (got - want).abs() < band,
                        "{on_block} {angle}: {got} {want}"
                    );
                } else {
                    assert!(rel(got, want) < 1e-9, "seam {angle}: {got} {want}");
                }
                let report = b.check(crate::CheckLevel::All).unwrap();
                assert_eq!(
                    report.failures, 0,
                    "{split} {on_block} {angle}: {}",
                    report.text
                );
            }
        }
    }

    /// A cylinder of radius 10, height 20, split at z = 10 and drafted 3 degrees
    /// on each side away from that circle becomes two joined frusta. With
    /// r = 10 - 10 tan(3 degrees), each has volume pi*10*(100 + 10r + r²)/3.
    /// The coaxial positive-nappe surfaces meet only at their neutral circle.
    #[test]
    fn a_cylinder_parted_both_ways_is_closed_with_the_two_frusta_volume() {
        all_fixes();
        let c = make_cylinder([0.0; 3], 10.0, 20.0).unwrap();
        let o = order(&c);
        let parting = crate::split::Tool {
            surface: solidcore_record::brep::Surface::Plane {
                origin: [0.0, 0.0, 10.0],
                u_axis: [1.0, 0.0, 0.0],
                v_axis: [0.0, 1.0, 0.0],
            },
            domain: [[-20.0, 20.0], [-20.0, 20.0]],
        };
        let (parted, _) = crate::split::split_faces(&c, &o, &[curved(&c, &o)], &[parting])
            .unwrap()
            .unwrap();
        // the record index (through `o`) of the one face of `b` through `p`
        let through = |b: &crate::Body, o: &Order, p: [f64; 3]| {
            let hits: Vec<usize> = (0..o.faces.len())
                .filter(|&i| b.face_distances(o, i, &[p]).unwrap()[0].is_some_and(|d| d < 1e-9))
                .collect();
            assert_eq!(hits.len(), 1, "faces through {p:?}: {hits:?}");
            hits[0]
        };
        let small = 10.0 - 10.0 * TAN_THREE;
        let frustum = PI * 10.0 * (100.0 + 10.0 * small + small * small) / 3.0;
        for (step, (at, pull)) in [([10.0, 0.0, 15.0], Z), ([10.0, 0.0, 5.0], [0.0, 0.0, -1.0])]
            .into_iter()
            .enumerate()
        {
            let o = order(&parted);
            let half = through(&parted, &o, at);
            draft(&parted, &o, &[half], [0.0, 0.0, 10.0], Z, pull, THREE).unwrap();
            let expected = if step == 0 {
                1000.0 * PI + frustum
            } else {
                2.0 * frustum
            };
            let measured = volume(&parted);
            assert!(
                rel(measured, expected) < 1e-9,
                "step {step}: {measured} vs {expected}"
            );
            assert!(parted.is_manifold_solid().unwrap());
            parted.check_solid().unwrap();
            let report = parted.check(crate::CheckLevel::All).unwrap();
            assert_eq!(report.failures, 0, "step {step}: {}", report.text);
            println!(
                "parted cylinder step={step}: measured={measured:.12}, expected={expected:.12}"
            );
        }
    }

    /// #18374: a cylinder r 1.5, z 0 to 4, with a 0.36 cube joined on its top 0.12 in from the
    /// rim (x 1.02 to 1.38), its side drafted 3 degrees about its base. The side's cone is
    /// r 1.5 - 4 tan 3 degrees (about 1.29) at the top, so the cube now overhangs it; the cube
    /// stays as it was, its underside outside the cone uncovered. The frustum plus the cube,
    /// in nine faces: the cone, the base, the top, the cube's underside past the cone, and
    /// the cube's five.
    #[test]
    fn a_cylinder_with_a_boss_near_its_rim_drafts_under_the_boss() {
        all_fixes();
        let cylinder = make_cylinder([0.0; 3], 1.5, 4.0).unwrap();
        let cube = make_box([1.02, -0.18, 4.0], [0.36, 0.36, 0.36]).unwrap();
        let b = crate::boolean::boolean(cylinder, cube, crate::BooleanOp::Union)
            .unwrap()
            .unwrap();
        let o = order(&b);
        draft(&b, &o, &[curved(&b, &o)], [0.0; 3], Z, Z, THREE).unwrap();
        let (big, h) = (1.5, 4.0);
        let small = big - h * TAN_THREE;
        let v = PI * h * (big * big + big * small + small * small) / 3.0 + 0.36 * 0.36 * 0.36;
        let got = volume(&b);
        assert!(rel(got, v) < 1e-9, "{got} {v}");
        assert_eq!(b.counts().unwrap()[0], 9);
        assert!(b.is_manifold_solid().unwrap());
        b.check_solid().unwrap();
        let report = b.check(crate::CheckLevel::All).unwrap();
        assert_eq!(report.failures, 0, "{}", report.text);
    }

    /// #20767 (stress corpus S8188): a cone r 2 at z = 0 to r 1 at z = 3 shelled 0.12 in to a
    /// closed cavity, its side drafted 3 degrees about its base, leaning in going up. The side's
    /// wall is 0.12 / cos(atan(1/3)) = 0.04 sqrt(10) across, horizontally, so the cavity's rim at
    /// z = 2.88 has radius 2 - 0.04 sqrt(10) - 0.96. Drafted by theta the side is
    /// r = 2 - z tan(atan(1/3) + theta), which reaches the rim at
    /// theta = atan((2 - rim) / 2.88) - atan(1/3), 2.234 degrees: 3 degrees would carry the side
    /// through the cavity. Refused naming that angle, the body as it came in (the cone's
    /// 7 pi less the cavity, pi 0.92 (R^2 + R rim + rim^2), R = rim + 0.92 the radius at
    /// z = 0.12). With a 0.5 wall the rim is reached only at 10.118 degrees, and 3 degrees builds
    /// the drafted cone, top radius 2 - 3 tan(atan(1/3) + 3 degrees), less the cavity.
    #[test]
    fn a_shelled_cones_side_drafted_into_its_cavity_is_refused_naming_the_largest_angle() {
        // atan((2 - rim) / 2.88) - atan(1/3), rim = 2 - 0.04 sqrt(10) - 0.96
        const LARGEST: f64 = 0.038_994_633_885_685_75;
        // 7 pi less the cavity, rim and R = rim + 0.92 as above
        const SHELLED: f64 = 5.021_880_973_325_445;
        // the 0.5 wall's: the drafted cone less the cavity z 0.5 to 2.5,
        // rim 2 - sqrt(10) / 6 - 2.5 / 3
        const DRAFTED: f64 = 13.675_559_992_581_547;
        all_fixes();
        for (wall, drafts) in [(0.12, false), (0.5, true)] {
            let c = make_cone([0.0; 3], 2.0, 1.0, 3.0).unwrap();
            crate::offset::shell(&c, &order(&c), &[], -wall).unwrap();
            let o = order(&c);
            let side = face(&c, &o, |bx| bx.max().x > 1.99 && bx.max().z > 2.99);
            let got = draft(&c, &o, &[side], [0.0; 3], Z, Z, THREE);
            if drafts {
                assert_eq!(got, Ok(()));
                assert!(rel(volume(&c), DRAFTED) < 1e-9, "{}", volume(&c));
                assert!(c.is_manifold_solid().unwrap());
                continue;
            }
            match got {
                Err(Error::OffsetRefused {
                    face,
                    why: crate::OffsetRefusal::DraftClosesWall { largest },
                }) => {
                    assert_eq!(face, Some(side));
                    assert!((largest - LARGEST).abs() < 1e-12, "{largest}");
                }
                other => panic!("{other:?}"),
            }
            assert!(rel(volume(&c), SHELLED) < 1e-9, "{}", volume(&c));
            // the cavity's side drafted with it: the cavity's undrafted vertices no longer say
            // where the walls meet, so no bound is named (the local operation's check judges it)
            let cavity = face(&c, &o, |bx| {
                bx.min().z > 0.11 && bx.max().z - bx.min().z > 1.0
            });
            let k = solidcore::Kernel::default();
            let brep = c.lock();
            let check = |faces: &[usize]| {
                let faces: Vec<_> = faces.iter().map(|&i| o.faces[i]).collect();
                let up = solidcore::Vec3::new(0.0, 0.0, 1.0);
                let the_draft =
                    solidcore::offset::draft::Draft::new(solidcore::Vec3::ZERO, up, up, THREE)
                        .unwrap();
                solidcore::offset::draft::refuse_closing_wall(&k, &brep, &faces, &the_draft)
            };
            assert!(check(&[side]).is_err());
            assert!(check(&[side, cavity]).is_ok());
        }
    }

    /// #18252 (stress corpus S0034): a frustum r 25 at z = 0 to r 10 at z = 50 with a notch
    /// r 1.2 about (0, 10) from z = 40 up through its rim, its side drafted 3 degrees about
    /// z = 0, leaning in: r = 25 - k z, k = tan(atan(0.3) + 3 degrees). The notch spans radii 8.8
    /// to 11.2 from the axis, and the drafted side is inside 8.8 above z = 16.2 / k = 45.25: there
    /// the side and the notch's wall share no point. The right body keeps the notch only as a
    /// bite in the side between z = 40 and 45.25: the drafted frustum, 44654.4707451, less the
    /// notch's overlap with it, the lens where the notch's disc (r 1.2, 10 off the axis) meets
    /// the drafted section (R = 25 - k z) integrated from z = 40 to 45.25, 8.7978399 (30-digit
    /// quadrature): 44645.6729051. The notch's wall and floor lie inside the old cone, so the
    /// draft is the body inside the drafted cone (the kernel's radial sweep, as for a whole
    /// side). The same draft builds without the notch and with the notch inside the top
    /// (about (0, 5)).
    #[test]
    #[allow(clippy::disallowed_methods)] // closed-form oracle and face picks, not ops geometry
    fn a_cones_side_drafted_in_past_a_notch_in_its_rim_builds_to_its_closed_form() {
        // tan(atan(0.3) + 3 degrees)
        const K: f64 = 0.358_036_955_809_613_87;
        all_fixes();
        let top = 25.0 - 50.0 * K;
        let drafted = PI * 50.0 / 3.0 * (25.0 * 25.0 + 25.0 * top + top * top);
        for centre in [None, Some(5.0), Some(10.0)] {
            let mut b = make_cone([0.0; 3], 25.0, 10.0, 50.0).unwrap();
            if let Some(y) = centre {
                let notch = make_cylinder([0.0, y, 40.0], 1.2, 10.0).unwrap();
                b = crate::boolean::boolean(b, notch, crate::BooleanOp::Subtract)
                    .unwrap()
                    .unwrap();
            }
            let o = order(&b);
            let side = face(&b, &o, |bx| bx.max().x > 24.0 && bx.max().z > 49.0);
            let got = draft(&b, &o, &[side], [0.0; 3], Z, Z, THREE);
            match centre {
                // no notch: the drafted frustum
                None => {
                    assert_eq!(got, Ok(()));
                    assert!(rel(volume(&b), drafted) < 1e-9, "{}", volume(&b));
                }
                // the notch inside the top (radii 3.8 to 6.2, inside the drafted side's 7.1 at
                // the top): the drafted frustum less the notch's whole disc
                Some(5.0) => {
                    assert_eq!(got, Ok(()));
                    let want = drafted - PI * 1.2 * 1.2 * 10.0;
                    assert!(rel(volume(&b), want) < 1e-9, "{}", volume(&b));
                }
                // the notch through the rim: a bite in the drafted side up to z = 45.25
                _ => {
                    assert_eq!(got, Ok(()));
                    let want = 44_645.672_905_127_042;
                    assert!(rel(volume(&b), want) < 1e-9, "{}", volume(&b));
                }
            }
        }
    }

    /// #18252: the report's other two parts, a Ø20 x 50 cylinder and a 20 x 20 x 50 block about
    /// the Z axis, each with the notch r 1.2 about (0, 10) from z = 40 up through its rim (on
    /// the block, through its +Y top edge: half the disc), and the frustum above, drafted
    /// 3 degrees about z = 0 leaning out, the cylinder's and the frustum's side and the block's
    /// four sides (leaning in, the cylinder and the block build: the test below). Drafted by
    /// -3 degrees the cylinder is r = 10 + s z and the block's section (20 + 2 s z)^2,
    /// s = tan 3 degrees: both are 10 + 40 s = 12.096 from the axis at the notch's floor, past
    /// the notch's 11.2, so the notch is left whole inside the top, a pocket, and the right
    /// bodies are the drafted cylinder, pi (100 h + 10 s h^2 + s^2 h^3 / 3), the drafted block,
    /// a^2 h + 2 a s h^2 + (4/3) s^2 h^3, and the frustum leaning out (k = tan(atan(0.3) -
    /// 3 degrees), its top radius 25 - 50 k = 12.812, past 11.2 from z = 40 to 50), each less
    /// the notch's whole disc, pi 1.44 * 10: 20138.347563289, 25653.301548989 and
    /// 58045.321477400. The pocket is the notch's whole band between z = 40 and 50 with its seam,
    /// a disc for its floor, and a circle in the top: the block has its 6 faces, the band and
    /// the floor (8), its 12 edges, the two circles and the seam (15), and its 8 corners and the
    /// seam's ends (10); the cylinder and the frustum their bottom, side and top, the band and
    /// the floor (5), the bottom's and the top's circles and the side's seam, the band's two
    /// circles and its seam (6), and the two seams' ends (4). Each has one inner loop, the top's
    /// circle: V - E + F - 1 = 2.
    #[test]
    #[allow(clippy::disallowed_methods)] // closed-form oracle and face picks, not ops geometry
    fn a_cylinders_a_blocks_and_a_frustums_sides_drafted_out_past_a_notch_in_their_rims_close_it_into_a_pocket(
    ) {
        all_fixes();
        let notched = |base: crate::Body| {
            let notch = make_cylinder([0.0, 10.0, 40.0], 1.2, 10.0).unwrap();
            crate::boolean::boolean(base, notch, crate::BooleanOp::Subtract)
                .unwrap()
                .unwrap()
        };
        let (h, a, s) = (50.0, 20.0, TAN_THREE);
        let notch = PI * 1.44 * 10.0;
        let cylinder = PI * (100.0 * h + 10.0 * s * h * h + s * s * h * h * h / 3.0) - notch;
        assert!((cylinder - 20138.347563289).abs() < 1e-8, "{cylinder}");
        let block = a * a * h + 2.0 * a * s * h * h + 4.0 / 3.0 * s * s * h * h * h - notch;
        assert!((block - 25653.301548989).abs() < 1e-8, "{block}");
        let k = (0.3_f64.atan() - 3.0_f64.to_radians()).tan();
        let top = 25.0 - 50.0 * k;
        assert!((top - 12.812012571).abs() < 1e-8, "{top}");
        let frustum = PI * h / 3.0 * (25.0 * 25.0 + 25.0 * top + top * top) - notch;
        assert!((frustum - 58045.321477400).abs() < 1e-8, "{frustum}");
        for (part, want, counts) in [
            ("cylinder", cylinder, [5, 6, 4]),
            ("block", block, [8, 15, 10]),
            ("frustum", frustum, [5, 6, 4]),
        ] {
            let b = notched(match part {
                "cylinder" => make_cylinder([0.0; 3], 10.0, 50.0).unwrap(),
                "block" => make_box([-10.0, -10.0, 0.0], [20.0, 20.0, 50.0]).unwrap(),
                _ => make_cone([0.0; 3], 25.0, 10.0, 50.0).unwrap(),
            });
            let o = order(&b);
            let faces = if part == "block" {
                vec![
                    side(&b, &o, 0, -10.0),
                    side(&b, &o, 0, 10.0),
                    side(&b, &o, 1, -10.0),
                    side(&b, &o, 1, 10.0),
                ]
            } else {
                vec![face(&b, &o, |bx| bx.max().x > 9.9 && bx.max().z > 49.0)]
            };
            draft(&b, &o, &faces, [0.0; 3], Z, Z, -THREE).unwrap_or_else(|e| panic!("{part}: {e}"));
            assert!(b.is_manifold_solid().unwrap(), "{part}");
            assert_eq!(b.counts().unwrap(), counts, "{part}");
            let got = volume(&b);
            assert!(rel(got, want) < 1e-9, "{part}: {got} vs {want}");
        }
    }

    /// #18252: the report's cylinder and block, each with a notch r 1.2 about (0, 10) from
    /// z = 40 up through its rim (on the block, through its +Y top edge), their sides drafted
    /// 3 degrees about z = 0, leaning in, build. The cylinder r 10 drafts to r = 10 - s z and
    /// the 20 x 20 block, all four sides drafted, to (20 - 2 s z)^2, s = tan 3 degrees: both are
    /// 10 - 40 s = 7.904 from the axis at the notch's floor, inside the notch's 8.8, so the
    /// drafted side passes the notch whole (every point of its wall and floor is past the side's
    /// new surface), and the bodies are the drafted cylinder, pi (100 h - 10 s h^2 + s^2 h^3 / 3)
    /// = 11951.391778173, and the drafted block, a^2 h - 2 a s h^2 + (4/3) s^2 h^3 =
    /// 15216.984626593 (h = 50, a = 20). The notch comes off first and stays off; the frustum,
    /// whose side passes only the notch's top, is the test above. So does a ledge: a 30 x 20 x 10
    /// block less a 0.02 x 0.02 strip along the top of its x = 30 side, that side drafted the
    /// same way, comes in 9.98 s = 0.523 at the ledge, past it, and the body is the block with
    /// that side drafted to its top, 6000 - 20 s h^2 / 2 = 6000 - 1000 s = 5947.592220717
    /// (h = 10).
    #[test]
    #[allow(clippy::disallowed_methods)] // closed-form oracle and face picks, not ops geometry
    fn a_cylinder_and_a_block_drafted_in_past_a_notch_in_their_rims_build_to_their_closed_forms() {
        all_fixes();
        let notched = |base: crate::Body| {
            let notch = make_cylinder([0.0, 10.0, 40.0], 1.2, 10.0).unwrap();
            crate::boolean::boolean(base, notch, crate::BooleanOp::Subtract)
                .unwrap()
                .unwrap()
        };
        let (h, a, s) = (50.0, 20.0, TAN_THREE);
        let cylinder = PI * (100.0 * h - 10.0 * s * h * h + s * s * h * h * h / 3.0);
        assert!((cylinder - 11951.391778173).abs() < 1e-8, "{cylinder}");
        let block = a * a * h - 2.0 * a * s * h * h + 4.0 / 3.0 * s * s * h * h * h;
        assert!((block - 15216.984626593).abs() < 1e-8, "{block}");
        for (part, want) in [("cylinder", cylinder), ("block", block)] {
            let b = notched(match part {
                "cylinder" => make_cylinder([0.0; 3], 10.0, 50.0).unwrap(),
                _ => make_box([-10.0, -10.0, 0.0], [20.0, 20.0, 50.0]).unwrap(),
            });
            let o = order(&b);
            let faces = match part {
                "block" => vec![
                    side(&b, &o, 0, -10.0),
                    side(&b, &o, 0, 10.0),
                    side(&b, &o, 1, -10.0),
                    side(&b, &o, 1, 10.0),
                ],
                _ => vec![face(&b, &o, |bx| bx.max().x > 9.9 && bx.max().z > 49.0)],
            };
            draft(&b, &o, &faces, [0.0; 3], Z, Z, THREE).unwrap_or_else(|e| panic!("{part}: {e}"));
            assert!(b.is_manifold_solid().unwrap(), "{part}");
            let got = volume(&b);
            assert!(rel(got, want) < 1e-9, "{part}: {got} vs {want}");
        }
        let ledge = crate::boolean::boolean(
            make_box([0.0; 3], [30.0, 20.0, 10.0]).unwrap(),
            make_box([29.98, -1.0, 9.98], [1.0, 22.0, 1.0]).unwrap(),
            crate::BooleanOp::Subtract,
        )
        .unwrap()
        .unwrap();
        let o = order(&ledge);
        let x30 = side(&ledge, &o, 0, 30.0);
        draft(&ledge, &o, &[x30], [0.0; 3], Z, Z, THREE).unwrap();
        assert!(ledge.is_manifold_solid().unwrap());
        let want = 6000.0 - 1000.0 * s;
        assert!((want - 5947.592220717).abs() < 1e-8, "{want}");
        assert!(rel(volume(&ledge), want) < 1e-9, "{}", volume(&ledge));
    }

    /// The ledge of the test above drawn in the profile: the section 30 x 10 in x and z less the
    /// 0.02 x 0.02 corner at (30, 10), extruded 20 along y. The side x = 30 is then a face of
    /// the extrusion, its plane made only as far as the ledge (z = 9.98), where the cut ledge's
    /// side lies on the block's whole plane. Drafted 3 degrees about z = 0 leaning in, it comes
    /// in 9.98 s = 0.523 at the ledge, past it, so the ledge comes off whole first and the side
    /// grows over its place to the top: the body is the cut ledge's, the block with that side
    /// drafted to its top, 6000 - 1000 s = 5947.592220717 (s = tan 3 degrees).
    #[test]
    #[allow(clippy::disallowed_methods)] // closed-form oracle and face picks, not ops geometry
    fn a_side_drafted_past_a_ledge_drawn_in_its_profile_builds_as_past_a_cut_ledge() {
        use crate::prism::extrude_planar_regions;
        use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};
        all_fixes();
        let v = |x: f64, z: f64| Vec2::new(x, z);
        // sketch x = +X, sketch y = +Z: the normal X x Z is -Y, so -20 to 0 along it is y 0 to 20
        let xz = Plane {
            origin: Vec3::ZERO,
            x: Vec3::X,
            y: Vec3::Z,
        };
        let section = Region2 {
            outer: Loop2::polygon(&[
                v(0.0, 0.0),
                v(30.0, 0.0),
                v(30.0, 9.98),
                v(29.98, 9.98),
                v(29.98, 10.0),
                v(0.0, 10.0),
            ]),
            holes: vec![],
        };
        let ledge = extrude_planar_regions(&xz, &[section], -20.0, 0.0).unwrap();
        let drawn = volume(&ledge);
        assert!(rel(drawn, 6000.0 - 0.02 * 0.02 * 20.0) < 1e-12, "{drawn}");
        let o = order(&ledge);
        let x30 = super::through(&ledge, &o, [30.0, 10.0, 5.0]);
        draft(&ledge, &o, &[x30], [0.0; 3], Z, Z, THREE).unwrap_or_else(|e| panic!("{e:?}"));
        assert!(ledge.is_manifold_solid().unwrap());
        let want = 6000.0 - 1000.0 * TAN_THREE;
        assert!((want - 5947.592220717).abs() < 1e-8, "{want}");
        assert!(rel(volume(&ledge), want) < 1e-9, "{}", volume(&ledge));
        let report = ledge.check(crate::CheckLevel::All).unwrap();
        assert_eq!(report.failures, 0, "{}", report.text);
    }

    /// #18252 (stress corpus S3289's pins on a block): a 4 x 3 x 2 block, two pins r 0.145,
    /// 0.29 high, standing on its top at (1.76, -0.155) and (1.76, 0.155), 0.02 apart, each
    /// reaching x = 1.905, inside the rim at 2. The +X side (and then all four sides) drafted
    /// 3 degrees about z = 0, leaning in, comes in to x = 2 - 2 t = 1.8951844 at the top
    /// (t = tan 3 degrees), under both pins: each pin's foot now runs past the rim, and the
    /// part past it is the pin's underside, a new face facing down. The pins stand wholly
    /// above z = 2, so each adds pi 0.145^2 0.29 = 0.0191549 to the drafted block: the +X
    /// side alone 4 3 2 - 3 t 2^2 / 2 = 24 - 6 t, all four 24 - 7 t 2^2 + 4 t^2 2^3 / 3 =
    /// 22.5618790. Counts [faces, edges, vertices] = [12, 26, 16] either way: the block's 6,
    /// each pin's wall, top and underside; the 12 edges of the block, the drafted top edge in
    /// 5 (three pieces of rim, two chords under the pins), each pin's foot in 3 (the arc on
    /// the top, two arcs on its underside either side of its seam), its seam and its top
    /// circle; the block's 8 corners and the 4 points where the feet cross the rim. One pin
    /// built before; with two, each pin's underside was dropped beside the other pin's wall
    /// and the local operation's body was no manifold solid.
    #[test]
    #[allow(clippy::disallowed_methods)] // closed-form oracle and face picks, not ops geometry
    fn a_blocks_sides_drafted_in_under_two_pins_on_its_rim_build_to_their_closed_forms() {
        all_fixes();
        let pin = PI * 0.145 * 0.145 * 0.29;
        let t = TAN_THREE;
        let one_side = 24.0 - 6.0 * t + 2.0 * pin;
        assert!((one_side - 23.723_863_475_916).abs() < 1e-11, "{one_side}");
        let four = 24.0 - 28.0 * t + 32.0 / 3.0 * t * t + 2.0 * pin;
        assert!((four - 22.600_189_135_202).abs() < 1e-11, "{four}");
        for (all, want) in [(false, one_side), (true, four)] {
            let mut b = make_box([-2.0, -1.5, 0.0], [4.0, 3.0, 2.0]).unwrap();
            for y in [-0.155, 0.155] {
                let pin = make_cylinder([1.76, y, 2.0], 0.145, 0.29).unwrap();
                b = crate::boolean::boolean(b, pin, crate::BooleanOp::Union)
                    .unwrap()
                    .unwrap();
            }
            let o = order(&b);
            let faces = if all {
                vec![
                    side(&b, &o, 0, -2.0),
                    side(&b, &o, 0, 2.0),
                    side(&b, &o, 1, -1.5),
                    side(&b, &o, 1, 1.5),
                ]
            } else {
                vec![side(&b, &o, 0, 2.0)]
            };
            draft(&b, &o, &faces, [0.0; 3], Z, Z, THREE)
                .unwrap_or_else(|e| panic!("all {all}: {e}"));
            assert!(b.is_manifold_solid().unwrap(), "all {all}");
            let got = volume(&b);
            assert!(rel(got, want) < 1e-9, "all {all}: {got} vs {want}");
            assert_eq!(b.counts().unwrap(), [12, 26, 16], "all {all}");
            let report = b.check(crate::CheckLevel::All).unwrap();
            assert_eq!(report.failures, 0, "all {all}: {}", report.text);
        }
    }

    /// A finite radial removal leaves an overhang above the fixed top plane and
    /// removes a shallow blind hole wholly outside the new conical wall.
    #[test]
    fn a_drafted_cylinder_keeps_its_boss_and_loses_a_hole_beyond_the_new_wall() {
        all_fixes();
        let cylinder = make_cylinder([0.0; 3], 1.5, 4.0).unwrap();
        let boss = make_box([1.02, -0.36, 4.0], [0.36, 0.72, 0.36]).unwrap();
        let b = crate::boolean::boolean(cylinder, boss, crate::BooleanOp::Union)
            .unwrap()
            .unwrap();
        let hole = make_cylinder([-1.4, 0.0, 3.8], 0.05, 0.2).unwrap();
        let b = crate::boolean::boolean(b, hole, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let o = order(&b);
        let outer = face(&b, &o, |bx| {
            bx.min().x < 0.0 && bx.max().x > 0.0 && bx.max().z > bx.min().z
        });
        draft(&b, &o, &[outer], [0.0; 3], Z, Z, THREE).unwrap();
        // The hole's nearest radius is 1.35, beyond r(3.8) < 1.301. None
        // survives. Above z = 4 the entire boss stays, including its overhang.
        let small = 1.5 - 4.0 * TAN_THREE;
        let expected =
            PI * 4.0 * (1.5 * 1.5 + 1.5 * small + small * small) / 3.0 + 0.36 * 0.72 * 0.36;
        assert!(rel(volume(&b), expected) < 1e-9);
        assert_eq!(b.counts().unwrap()[0], 9);
        b.check_solid().unwrap();
        let report = b.check(crate::CheckLevel::All).unwrap();
        assert_eq!(report.failures, 0, "{}", report.text);
    }

    /// S1767 of the public stress corpus: two touching pads, the second 0.00002
    /// taller, stay above the cylinder's top while its side drafts under their feet.
    #[test]
    fn a_cylinder_with_touching_stepped_bosses_drafts_under_both() {
        all_fixes();
        let cylinder = make_cylinder([0.0; 3], 1.5, 4.0).unwrap();
        let first = make_box([1.02, -0.18, 4.0], [0.36, 0.36, 0.36]).unwrap();
        let second = make_box([1.02, 0.18, 4.0], [0.36, 0.36, 0.36002]).unwrap();
        let b = crate::boolean::boolean(cylinder, first, crate::BooleanOp::Union)
            .unwrap()
            .unwrap();
        let b = crate::boolean::boolean(b, second, crate::BooleanOp::Union)
            .unwrap()
            .unwrap();
        let o = order(&b);
        draft(&b, &o, &[curved(&b, &o)], [0.0; 3], Z, Z, THREE).unwrap();
        // The entire pads stay unchanged above z = 4. Their shared face has no volume.
        let small = 1.5 - 4.0 * TAN_THREE;
        let expected = PI * 4.0 * (1.5 * 1.5 + 1.5 * small + small * small) / 3.0
            + 0.36 * 0.36 * (0.36 + 0.36002);
        assert!(rel(volume(&b), expected) < 1e-9);
        assert!(b.is_manifold_solid().unwrap());
        b.check_solid().unwrap();
        let report = b.check(crate::CheckLevel::All).unwrap();
        assert_eq!(report.failures, 0, "{}", report.text);
    }

    /// S8075 of the public stress corpus: drafting the outer wall opens the three
    /// blind holes through the side. Their walls must be trimmed against the cone.
    #[test]
    fn a_cylinder_with_three_blind_holes_drafts_through_the_hole_walls() {
        all_fixes();
        let mut b = make_cylinder([0.0; 3], 600.0, 2400.0).unwrap();
        for y in [-180.0, 0.0, 180.0] {
            let hole = make_cylinder([-480.0, y, 1920.0], 60.0, 480.0).unwrap();
            b = crate::boolean::boolean(b, hole, crate::BooleanOp::Subtract)
                .unwrap()
                .unwrap();
        }
        let o = order(&b);
        let outer = face(&b, &o, |bx| {
            bx.min().x < 0.0 && bx.max().x > 0.0 && bx.max().z > bx.min().z
        });
        draft(&b, &o, &[outer], [0.0; 3], Z, Z, THREE).unwrap();
        // r(z) = 600 - z tan(3 degrees). Below the blind floors (-480, 0)
        // is material; above them each hole remains void on its inward side.
        // At z = 2000 the cone radius is between 495 and 496, so (500, 0)
        // is outside although it was inside the original cylinder.
        for (point, wanted) in [
            ([-480.0, 0.0, 1900.0], crate::PointClass::Inside),
            ([500.0, 0.0, 2000.0], crate::PointClass::Outside),
            ([-410.0, 0.0, 2300.0], crate::PointClass::Inside),
            ([-430.0, -180.0, 2300.0], crate::PointClass::Outside),
            ([-430.0, 0.0, 2300.0], crate::PointClass::Outside),
            ([-430.0, 180.0, 2300.0], crate::PointClass::Outside),
        ] {
            assert_eq!(b.classify_point(point).unwrap(), wanted, "{point:?}");
        }
        assert!(b.is_manifold_solid().unwrap());
        b.check_solid().unwrap();
        let report = b.check(crate::CheckLevel::All).unwrap();
        assert_eq!(report.failures, 0, "{}", report.text);
    }

    /// #1126's body: the prism of the trapezoid (-15, 0) (15, 0) (5, 10) (-5, 10), 20 tall,
    /// whose slanted sides x = +-(15 - y) converge on the line x = 0, y = 15.
    fn converging_prism() -> crate::Body {
        use crate::sweep::Curve;
        let p = [[-15.0, 0.0], [15.0, 0.0], [5.0, 10.0], [-5.0, 10.0]];
        let profile: Vec<Curve> = (0..4)
            .map(|i| Curve::Line {
                start: [p[i][0], p[i][1], 0.0],
                end: [p[(i + 1) % 4][0], p[(i + 1) % 4][1], 0.0],
            })
            .collect();
        crate::sweep::extrude(
            &profile,
            Z,
            20.0,
            0.0,
            crate::sweep::DraftCorner::Curvature,
            true,
        )
        .unwrap()
    }

    /// Points rounded to 1e-9 and sorted, to compare vertex sets.
    fn rounded(points: impl IntoIterator<Item = [f64; 3]>) -> Vec<[i64; 3]> {
        let mut out: Vec<[i64; 3]> = points
            .into_iter()
            .map(|q| q.map(|c| (c * 1e9).round() as i64))
            .collect();
        out.sort_unstable();
        out
    }

    /// The short wall y = 10 of [`converging_prism`] drafted by `angle` about the top
    /// (z = 20), pulled up, so that below the hinge it leans out, checked against the closed
    /// form `volume`, the face, edge and vertex `counts` and the vertices `points`, as a sound
    /// solid. The outcome, printed, and whether it is as derived.
    fn draft_the_short_wall(
        angle: f64,
        volume_cf: f64,
        counts: [usize; 3],
        points: &[[f64; 3]],
    ) -> bool {
        let b = converging_prism();
        let o = order(&b);
        let wall = face(&b, &o, |bx| {
            (bx.min().y - 10.0).abs() < 1e-9 && (bx.max().y - 10.0).abs() < 1e-9
        });
        let got = draft(&b, &o, &[wall], [0.0, 0.0, 20.0], Z, Z, angle).and_then(|()| {
            let report = b.check(crate::CheckLevel::All)?;
            Ok((
                volume(&b),
                b.counts()?,
                b.is_manifold_solid()?,
                report.failures,
            ))
        });
        println!("#1126 angle {angle}: {got:?} (closed form {volume_cf}, {counts:?})");
        let Ok((measured, c, manifold, failures)) = got else {
            return false;
        };
        let corners = {
            let brep = b.lock();
            rounded(brep.vertex_list().iter().map(|&v| {
                let q = brep.vertex(v).unwrap().point;
                [q.x, q.y, q.z]
            }))
        };
        rel(measured, volume_cf) < 1e-9
            && c == counts
            && manifold
            && failures == 0
            && corners == rounded(points.iter().copied())
    }

    /// The prism's top corners, which the draft keeps (its hinge is the top edge).
    const CONVERGING_TOP: [[f64; 3]; 4] = [
        [-15.0, 0.0, 20.0],
        [15.0, 0.0, 20.0],
        [5.0, 10.0, 20.0],
        [-5.0, 10.0, 20.0],
    ];

    /// At depth d = 20 - z the drafted wall stands at y = 10 + d t, t = tan(angle), and the
    /// section at height z is the trapezoid's slab 0 <= y <= Y = min(10 + d t, 15) between
    /// the sides, of area 30 Y - Y^2. For t = 1/8 the wall's foot, y = 12.5, stays short of
    /// the sides' meeting line: V = 8 [15 Y^2 - Y^3/3] from 10 to 12.5 = 12625/3, with the
    /// prism's 6 faces, 12 edges and 8 vertices, the foot's ends at x = +-2.5.
    #[test]
    fn a_short_wall_drafted_short_of_where_its_sides_converge() {
        // atan(1/8), the double nearest it
        const EIGHTH: f64 = 0.124_354_994_546_761_44;
        all_fixes();
        let mut points = CONVERGING_TOP.to_vec();
        points.extend([
            [-15.0, 0.0, 0.0],
            [15.0, 0.0, 0.0],
            [2.5, 12.5, 0.0],
            [-2.5, 12.5, 0.0],
        ]);
        assert!(draft_the_short_wall(
            EIGHTH,
            12625.0 / 3.0,
            [6, 12, 8],
            &points
        ));
    }

    /// #1126 at the critical angle atan(1/4), where the wall's foot reaches the line
    /// x = 0, y = 15 the sides meet on: the wall's bottom edge closes to the point
    /// (0, 15, 0), where four faces meet (the wall, the bottom and both sides), and no new
    /// edge. V = 4 [15 Y^2 - Y^3/3] from 10 to 15 = 13000/3; 6 faces, 11 edges, 7 vertices.
    #[test]
    fn a_short_wall_drafted_onto_where_its_sides_converge() {
        // atan(1/4), the double nearest it
        const QUARTER: f64 = 0.244_978_663_126_864_14;
        all_fixes();
        let mut points = CONVERGING_TOP.to_vec();
        points.extend([[-15.0, 0.0, 0.0], [15.0, 0.0, 0.0], [0.0, 15.0, 0.0]]);
        assert!(draft_the_short_wall(
            QUARTER,
            13000.0 / 3.0,
            [6, 11, 7],
            &points
        ));
    }

    /// #1126 past the critical angle, t = 1/2: the wall ends in a point on the line x = 0,
    /// y = 15 at z = 20 - 5/t = 10 (a triangle), and below that point the two sides meet
    /// along a new edge on the line, down to the bottom, whose outline becomes the triangle
    /// (-15, 0) (15, 0) (0, 15). V = 2 [15 Y^2 - Y^3/3] from 10 to 15, plus
    /// 10 (30 15 - 15^2) = 6500/3 + 2250 = 13250/3 (for any t >= 1/4,
    /// V = 4500 - 125 / (3 t)); 6 faces, 12 edges, 8 vertices.
    #[test]
    fn a_short_wall_drafted_past_where_its_sides_converge() {
        // atan(1/2), the double nearest it
        const HALF: f64 = 0.463_647_609_000_806_1;
        all_fixes();
        let mut points = CONVERGING_TOP.to_vec();
        points.extend([
            [-15.0, 0.0, 0.0],
            [15.0, 0.0, 0.0],
            [0.0, 15.0, 0.0],
            [0.0, 15.0, 10.0],
        ]);
        assert!(draft_the_short_wall(
            HALF,
            13250.0 / 3.0,
            [6, 12, 8],
            &points
        ));
    }

    /// #1126 further past the critical angle, t = 1: the wall ends in a point on the line
    /// x = 0, y = 15 at z = 20 - 5/t = 15, and the sides meet along a new edge from there
    /// down to the bottom, as at t = 1/2. V = 4500 - 125 / (3 t) = 13375/3; 6 faces,
    /// 12 edges, 8 vertices.
    #[test]
    fn a_short_wall_drafted_at_45_degrees_past_where_its_sides_converge() {
        all_fixes();
        let mut points = CONVERGING_TOP.to_vec();
        points.extend([
            [-15.0, 0.0, 0.0],
            [15.0, 0.0, 0.0],
            [0.0, 15.0, 0.0],
            [0.0, 15.0, 15.0],
        ]);
        assert!(draft_the_short_wall(
            std::f64::consts::FRAC_PI_4,
            13375.0 / 3.0,
            [6, 12, 8],
            &points
        ));
    }

    /// #1126's flip takes plane neighbours only: with the right side an arc about
    /// (0, -5, 0) through (15, 0) and (5, 10) instead of a line, drafting the short wall
    /// by atan(1/2) is refused, as before the flip, by a typed refusal (the arc's
    /// cylinder tops out at y = 5 sqrt(10) - 5, short of the wall's foot at y = 15, so
    /// the wall's loop gap on that side has no certified closure).
    #[test]
    fn a_short_wall_drafted_past_a_curved_side_is_refused() {
        use crate::sweep::Curve;
        const HALF: f64 = 0.463_647_609_000_806_1;
        all_fixes();
        let line = |a: [f64; 2], b: [f64; 2]| Curve::Line {
            start: [a[0], a[1], 0.0],
            end: [b[0], b[1], 0.0],
        };
        let profile = vec![
            line([-15.0, 0.0], [15.0, 0.0]),
            Curve::Arc {
                center: [0.0, -5.0, 0.0],
                axis: Z,
                reference: [1.0, 0.0, 0.0],
                // sqrt(250), atan(1/3), atan(3): the doubles nearest them
                radius: 15.811_388_300_841_896,
                start: 0.321_750_554_396_642_2,
                end: 1.249_045_772_398_254_4,
            },
            line([5.0, 10.0], [-5.0, 10.0]),
            line([-5.0, 10.0], [-15.0, 0.0]),
        ];
        let b = crate::sweep::extrude(
            &profile,
            Z,
            20.0,
            0.0,
            crate::sweep::DraftCorner::Curvature,
            true,
        )
        .unwrap();
        let o = order(&b);
        let wall = face(&b, &o, |bx| {
            (bx.min().y - 10.0).abs() < 1e-9 && (bx.max().y - 10.0).abs() < 1e-9
        });
        let got = draft(&b, &o, &[wall], [0.0, 0.0, 20.0], Z, Z, HALF);
        println!("#1126 curved side: {got:?}");
        assert!(
            matches!(
                got,
                Err(Error::OffsetRefused {
                    why: crate::OffsetRefusal::LoopGapUncertified,
                    ..
                })
            ),
            "{got:?}"
        );
    }

    /// solidcraft#25963's step, as a prism 8 deep along y of the profile in x and z: a tower
    /// -8 <= x <= 0 up to z = 39, a rib -22 <= x <= -8 up to z = 22 against it and a plate
    /// -30 <= x <= -8 up to z = 8 under the rib and past its end x = -22. The rib's top is
    /// drafted 45 degrees, pulled along -x, about its line on the plane x = `hinge`: at
    /// `hinge` = -8 the top drops by its 14 mm length onto the plate's top at the rib's end,
    /// and the end wall x = -22 (14 tall) closes to nothing. The rib above the plate is then
    /// the triangle under z = 22 + (x - hinge), of area 98 - 14 (hinge + 8) in x and z, so
    /// V = 8 (240 + 248 + 98 - 14 (hinge + 8)) = 4688 - 112 (hinge + 8). The prism's 10 faces,
    /// 24 edges and 16 vertices lose the end wall, its two edges across the prism and one of
    /// its edges along it (the rib's top now meets the plate's top there): 9, 21, 14.
    /// Returns the outcome as measured: volume, counts, manifold, check failures.
    fn draft_the_rib_top(hinge: f64) -> crate::Result<(f64, [usize; 3], bool, usize)> {
        use crate::sweep::Curve;
        let p = [
            [-30.0, 0.0],
            [0.0, 0.0],
            [0.0, 39.0],
            [-8.0, 39.0],
            [-8.0, 22.0],
            [-22.0, 22.0],
            [-22.0, 8.0],
            [-30.0, 8.0],
        ];
        let profile: Vec<Curve> = (0..p.len())
            .map(|i| {
                let (a, b) = (p[i], p[(i + 1) % p.len()]);
                Curve::Line {
                    start: [a[0], 0.0, a[1]],
                    end: [b[0], 0.0, b[1]],
                }
            })
            .collect();
        let b = crate::sweep::extrude(
            &profile,
            [0.0, 1.0, 0.0],
            8.0,
            0.0,
            crate::sweep::DraftCorner::Curvature,
            true,
        )?;
        let o = order(&b);
        let top = face(&b, &o, |bx| {
            (bx.min().z - 22.0).abs() < 1e-9
                && (bx.max().z - 22.0).abs() < 1e-9
                && bx.min().x < -21.0
        });
        let pull = [-1.0, 0.0, 0.0];
        draft(
            &b,
            &o,
            &[top],
            [hinge, 0.0, 22.0],
            pull,
            pull,
            std::f64::consts::FRAC_PI_4,
        )?;
        let report = b.check(crate::CheckLevel::All)?;
        Ok((
            volume(&b),
            b.counts()?,
            b.is_manifold_solid()?,
            report.failures,
        ))
    }

    /// solidcraft#25963 at its exact hinge, x = -8: the end wall closes to nothing and is
    /// taken out ([`draft_the_rib_top`]).
    #[test]
    fn a_rib_top_drafted_onto_the_plate_at_its_end_loses_its_end_wall() {
        all_fixes();
        let got = draft_the_rib_top(-8.0);
        println!("#25963 exact: {got:?}");
        let (v, counts, manifold, failures) = got.unwrap();
        assert!(rel(v, 4688.0) < 1e-9, "{v}");
        assert_eq!((counts, manifold, failures), ([9, 21, 14], true, 0));
    }

    /// solidcraft#25963 as reported: the design's hinge is 3.4e-10 inside the rib (the
    /// sketch solver's rounding), so the end wall closes to a strip 3.4e-10 tall, far inside
    /// the body's tolerance, where an edge cannot stand between its vertices. That strip
    /// closes to nothing as at the exact hinge, the volume 4688 + 112 * 3.4e-10.
    #[test]
    fn a_rib_top_drafted_to_within_tolerance_of_the_plate_loses_its_end_wall() {
        const DELTA: f64 = 3.4e-10;
        all_fixes();
        let got = draft_the_rib_top(-8.0 - DELTA);
        println!("#25963 hinge -8 - {DELTA}: {got:?}");
        let (v, counts, manifold, failures) = got.unwrap();
        assert!(rel(v, 4688.0 + 112.0 * DELTA) < 1e-9, "{v}");
        assert_eq!((counts, manifold, failures), ([9, 21, 14], true, 0));
    }

    /// solidcraft#25963 the other way: the hinge 3.4e-10 outside the rib, so the top drops
    /// 3.4e-10 past the plate's plane at the rib's end, far inside the body's tolerance. The
    /// end wall closes to nothing as at the exact hinge, the volume 4688 - 112 * 3.4e-10.
    #[test]
    fn a_rib_top_drafted_to_within_tolerance_past_the_plate_loses_its_end_wall() {
        const DELTA: f64 = 3.4e-10;
        all_fixes();
        let got = draft_the_rib_top(-8.0 + DELTA);
        println!("#25963 hinge -8 + {DELTA}: {got:?}");
        let (v, counts, manifold, failures) = got.unwrap();
        assert!(rel(v, 4688.0 - 112.0 * DELTA) < 1e-9, "{v}");
        assert_eq!((counts, manifold, failures), ([9, 21, 14], true, 0));
    }

    /// A frustum r 100 at z = 0 to r 40 at z = 200 (its side leaning atan 0.3, 16.70 degrees,
    /// inward) with six blind holes r 5, from z = 150 up through the top, their centres on the
    /// circle r 32 (each reaching out to r 37). Its side drafted to lean 18 degrees, about its
    /// base, is r(z) = 100 - z tan 18 degrees, which passes r 37 at z0 = 193.89 and is r 35.02
    /// at the top: every hole breaks out through the drafted side near the top, its wall and
    /// the cone's passing through each other between the two points where the hole's rim
    /// crosses the top's new rim. The body is the frustum less the holes: pi int r^2 less
    /// 6 int lens(r(z), 5, 32) over z 150 to 200, the lens the discs' closed-form overlap,
    /// 25 pi below z0. The lens integral above z0, after z = z0 + s^2 (which makes it
    /// analytic), by Gauss-Legendre: 20, 40 and 80 nodes agree to every digit printed,
    /// 3061182.2920648409. (At this size the drafted cone's stored top height, recovered from
    /// its net, is 200 plus a rounding, though its top row lies in the top's plane.)
    #[test]
    fn a_cones_side_drafted_through_blind_holes_near_its_top_breaks_them_out() {
        /// 18 degrees less atan 0.3, radians: the turn that leaves the side at 18 degrees.
        const TURN: f64 = 0.022_702_470_881_112_213;
        /// The drafted frustum less the six holes (the quadrature above).
        const DRAFTED: f64 = 3_061_182.292_064_841;
        /// sqrt 3, the double nearest it (ops computes no geometry, its tests included).
        const SQRT_3: f64 = 1.732_050_807_568_877_2;
        all_fixes();
        let mut b = make_cone([0.0; 3], 100.0, 40.0, 200.0).unwrap();
        let s = SQRT_3;
        for (x, y) in [
            (32.0, 0.0),
            (16.0, 16.0 * s),
            (-16.0, 16.0 * s),
            (-32.0, 0.0),
            (-16.0, -16.0 * s),
            (16.0, -16.0 * s),
        ] {
            let hole = make_cylinder([x, y, 150.0], 5.0, 51.0).unwrap();
            b = crate::boolean::boolean(b, hole, crate::BooleanOp::Subtract)
                .unwrap()
                .unwrap();
        }
        let o = order(&b);
        let side = face(&b, &o, |bx| {
            bx.min().x < 0.0 && bx.max().x > 0.0 && bx.max().z > bx.min().z
        });
        draft(&b, &o, &[side], [0.0; 3], Z, Z, TURN).unwrap();
        let got = volume(&b);
        assert!(rel(got, DRAFTED) < 1e-9, "{got} vs {DRAFTED}");
        // r(190) = 38.27 and the old side's r(190) = 43: (40 cos 30, 40 sin 30, 190), between
        // two holes, is cut away; r 30 there stays; the hole's centre line and its outer reach
        // past the new side near the top are void.
        for (point, wanted) in [
            ([20.0 * s, 20.0, 190.0], crate::PointClass::Outside),
            ([15.0 * s, 15.0, 195.0], crate::PointClass::Inside),
            ([32.0, 0.0, 170.0], crate::PointClass::Outside),
            ([36.0, 0.0, 199.5], crate::PointClass::Outside),
            ([30.0, 0.0, 100.0], crate::PointClass::Inside),
        ] {
            assert_eq!(b.classify_point(point).unwrap(), wanted, "{point:?}");
        }
        assert!(b.is_manifold_solid().unwrap());
        b.check_solid().unwrap();
        let report = b.check(crate::CheckLevel::All).unwrap();
        assert_eq!(report.failures, 0, "{}", report.text);
    }

    /// 3 degrees, radians.
    const THREE_DEGREES: f64 = 0.052_359_877_559_829_89;

    /// The half ball's flat face (the disc x = 0) drafted 3 degrees about its line at z = 0,
    /// pulled up: the new face is a plane through the ball's centre, so the result is half the
    /// ball again, V = 2 pi 1000 / 3, whichever way its poles lie. With the poles on the rim the
    /// draft was refused as not a manifold solid (tangency-labs/solidcore#3479).
    #[test]
    fn a_half_balls_flat_face_drafts_with_its_poles_on_the_rim() {
        all_fixes();
        let expected = 2.0 * PI * 1000.0 / 3.0;
        for poles_on_rim in [false, true] {
            let b = super::half_ball(poles_on_rim);
            let o = order(&b);
            let flat = super::through(&b, &o, [0.0, 1.0, 1.0]);
            let [faces, ..] = b.counts().unwrap();
            draft(&b, &o, &[flat], [0.0; 3], Z, Z, THREE_DEGREES)
                .unwrap_or_else(|e| panic!("poles on the rim {poles_on_rim}: {e:?}"));
            // the draft keeps every face, and the result is one closed surface without a
            // handle: V - E + F = 2
            let [f, e, v] = b.counts().unwrap();
            assert_eq!(f, faces, "poles on the rim {poles_on_rim}");
            assert_eq!(v + f, e + 2, "poles on the rim {poles_on_rim}: {f} {e} {v}");
            // leaning in as it rises (`the_sides_of_a_block`), the face is the plane
            // x = z tan 3 degrees: 0.47 at z = 9, -0.47 at z = -9; a draft the other way, or
            // none, puts these two points on the other side
            for (point, wanted) in [
                ([0.3, 0.0, 9.0], crate::PointClass::Outside),
                ([-0.3, 0.0, -9.0], crate::PointClass::Inside),
            ] {
                assert_eq!(
                    b.classify_point(point).unwrap(),
                    wanted,
                    "poles on the rim {poles_on_rim}: {point:?}"
                );
            }
            let measured = volume(&b);
            assert!(
                rel(measured, expected) < 1e-9,
                "poles on the rim {poles_on_rim}: {measured} vs {expected}"
            );
            assert!(b.is_manifold_solid().unwrap());
            b.check_solid().unwrap();
            let report = b.check(crate::CheckLevel::All).unwrap();
            assert_eq!(report.failures, 0, "{}", report.text);
        }
    }

    /// #36571: half an ellipsoid of revolution, a = 40 across and c = 48 up, turned from a
    /// quarter ellipse, under a round boss R = 10 from z = 38 to 58; the boss's wall drafted
    /// about z = 48, or offset. The boss's seam is turned away from the dome's.
    ///
    /// The wall becomes the cone (or cylinder) r(z) = r0 - (z - 48) t about the dome's axis
    /// (r0 = 10, t the draft's tangent; or r0 = 10 + d, t = 0). It crosses the dome, z =
    /// c sqrt(1 - r^2 / a^2), on a circle: (z / c)^2 + ((k - t z) / a)^2 = 1 with k = r0 +
    /// 48 t, so A z^2 - 2 B z + C = 0 with A = 1/c^2 + t^2/a^2, B = k t / a^2, C = k^2/a^2 - 1,
    /// and z* = (B + sqrt(B^2 - A C)) / A, r* = k - t z*. Below z* the solid is the dome,
    /// pi a^2 (z* - z*^3 / (3 c^2)); above it the frustum to z = 58, of height h = 58 - z* and
    /// radii r* and r1 = r0 - 10 t: pi h (r*^2 + r* r1 + r1^2) / 3.
    #[test]
    #[allow(clippy::disallowed_methods, clippy::float_cmp)] // the test's own oracle and cases
    fn a_boss_on_an_ellipsoid_dome_drafts_and_offsets() {
        use crate::sweep::{revolve, Curve};
        all_fixes();
        let (a, c) = (40.0_f64, 48.0_f64);
        let line = |start, end| Curve::Line { start, end };
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let quarter = Curve::Nurbs {
            degree: 2,
            points: vec![[a, 0.0, 0.0, 1.0], [a, 0.0, c, w], [0.0, 0.0, c, 1.0]],
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        };
        let profile = [
            quarter,
            line([0.0, 0.0, c], [0.0; 3]),
            line([0.0; 3], [a, 0.0, 0.0]),
        ];
        let tan_one = 0.017_455_064_928_217_585;
        // (the boss's turn, the draft's angle and tangent, or the offset)
        let drafts = [
            (PI / 4.0, FIVE, TAN_FIVE, 0.0),
            (PI, FIVE, TAN_FIVE, 0.0),
            (PI, -FIVE, -TAN_FIVE, 0.0),
            (PI / 4.0, PI / 180.0, tan_one, 0.0),
            (PI / 4.0, 0.0, 0.0, 1.0),
            (PI, 0.0, 0.0, -1.0),
        ];
        for (turn, angle, t, d) in drafts {
            let dome = revolve(&profile, [0.0; 3], Z, 2.0 * PI, true).unwrap();
            let boss = make_cylinder([0.0, 0.0, 38.0], 10.0, 20.0).unwrap();
            let turned = crate::affine::rotation([0.0; 3], Z, turn).unwrap();
            boss.transform(&turned).unwrap();
            let b = crate::boolean::boolean(dome, boss, crate::BooleanOp::Union)
                .unwrap()
                .unwrap();
            let o = order(&b);
            let wall = face(&b, &o, |bx| {
                bx.min().z > 40.0 && bx.max().z - bx.min().z > 1.0
            });
            let at = format!("turn {turn}, angle {angle}, offset {d}");
            let done = if d == 0.0 {
                draft(&b, &o, &[wall], [0.0, 0.0, 48.0], Z, Z, angle)
            } else {
                crate::offset::offset_faces(&b, &o, &[wall], d)
            };
            done.unwrap_or_else(|e| panic!("{at}: {e:?}"));
            let r0 = 10.0 + d;
            let k = r0 + 48.0 * t;
            let qa = 1.0 / (c * c) + t * t / (a * a);
            let qb = k * t / (a * a);
            let qc = k * k / (a * a) - 1.0;
            let z = (qb + (qb * qb - qa * qc).sqrt()) / qa;
            let (r, r1, h) = (k - t * z, r0 - 10.0 * t, 58.0 - z);
            let want = PI * a * a * (z - z * z * z / (3.0 * c * c))
                + PI * h * (r * r + r * r1 + r1 * r1) / 3.0;
            assert!(rel(volume(&b), want) < 1e-6, "{at}: {} {want}", volume(&b));
            assert!(b.is_manifold_solid().unwrap(), "{at}");
            assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0, "{at}");
        }
    }
}

/// Kernel diagnostics cross the application seam here; the app receives only ops
/// data and need not name the kernel's reason classes or construct kernel errors.
#[test]
fn offset_failures_keep_the_kernel_reason_and_class() {
    use crate::OffsetRefusal;
    use solidcore::error::offset::OffsetFailure;
    use solidcore::error::Failure;
    use solidcore::{EntityRef, FaceId};

    for why in [
        OffsetFailure::Failed("the offset edge has no intersection"),
        OffsetFailure::Missing("the face's surface"),
        OffsetFailure::InvalidValue("the offset distance is zero"),
        OffsetFailure::Inconsistent("the edge's mate is absent"),
    ] {
        let error = Failure::new("offset::offset_executive::crossing_loops", why)
            .at(EntityRef::Face(FaceId::from_index(2)))
            .into_error();
        let diagnostic = super::diagnostic(&error);
        assert_eq!(diagnostic.detail, error.to_string());
        assert_eq!(
            diagnostic.refusal,
            Some(Error::OffsetRefused {
                face: None,
                why: OffsetRefusal::Phrase {
                    class: why.kind(),
                    defect: why.is_defect(),
                    phrase: error.to_string()
                },
            })
        );
    }
}

#[test]
fn typed_offset_refusals_keep_their_nested_kernel_cause() {
    use crate::OffsetRefusal;
    use solidcore::error::intersect::IntersectFailure;
    use solidcore::error::offset::OffsetFailure;
    use solidcore::error::Failure;

    let cause = Failure::new(
        "intersect::clip",
        IntersectFailure::Failed("the exact trim does not cross the face boundary"),
    )
    .into_error();
    let error = Failure::new("offset::trim", OffsetFailure::ExactCurveUncut)
        .caused_by(cause)
        .into_error();
    let diagnostic = super::diagnostic(&error);
    assert_eq!(
        diagnostic.refusal,
        Some(Error::OffsetRefused {
            face: None,
            why: OffsetRefusal::ExactCurveUncut
        })
    );
    assert_eq!(diagnostic.detail, error.to_string());
    assert!(
        diagnostic
            .detail
            .contains("intersect::clip: the exact trim does not cross the face boundary"),
        "{}",
        diagnostic.detail
    );

    let error = Failure::new(
        "offset::face",
        OffsetFailure::Folds {
            face: solidcore::FaceId::from_index(2),
            distance: 2.0,
            largest: 1.0,
            at: None,
        },
    )
    .caused_by(error)
    .into_error();
    let diagnostic = super::diagnostic(&error);
    assert_eq!(
        diagnostic.refusal,
        Some(Error::WallFolds {
            largest: Some(1.0),
            at: None
        })
    );
    assert_eq!(diagnostic.detail, error.to_string());
}

/// Intersections and Booleans inside shelling also keep their named cause,
/// including the failure beneath an offset stage.
#[test]
fn offset_substages_keep_their_failure_reason() {
    use solidcore::error::intersect::IntersectFailure;
    use solidcore::error::offset::OffsetFailure;
    use solidcore::error::{Failure, Reason};

    let cause = Failure::new(
        "intersect::surface_surface",
        IntersectFailure::Failed("the two face trims do not cross"),
    )
    .into_error();
    let offset = Failure::new("offset::offset_executive", OffsetFailure::StageFailed)
        .caused_by(cause.clone())
        .into_error();
    let boolean = Failure::new(
        "boolean::merge::p3",
        Reason::Failed("a Boolean of the tree failed"),
    )
    .caused_by(cause.clone())
    .into_error();
    for error in [cause, offset, boolean] {
        let diagnostic = super::diagnostic(&error);
        assert_eq!(diagnostic.detail, error.to_string());
        assert!(
            diagnostic
                .detail
                .contains("the two face trims do not cross"),
            "{}",
            diagnostic.detail
        );
    }
}

/// The index of the edge of `body` through `p`, in its edge list.
fn edge_at(body: &Body, p: [f64; 3]) -> usize {
    let k = Kernel::default();
    let b = body.lock();
    let p = Point3::new(p[0], p[1], p[2]);
    b.edge_list()
        .iter()
        .position(|&e| edge_closest_point(&k, &b, e, p).is_ok_and(|c| c.closest.distance < 1e-9))
        .unwrap()
}

/// A shell over a 4 mm G2 corner names its largest wall, 0.9674 mm, rather than "not proved
/// regular" (#17246).
#[test]
fn shell_of_g2_corner_names_largest_wall() {
    all_fixes();
    let b = make_box([-7.5, -7.5, 0.0], [36.5, 38.5, 10.0]).unwrap();
    // the three edges meeting at the corner (29, 31, 10)
    let edges = [
        edge_at(&b, [10.75, 31.0, 10.0]),
        edge_at(&b, [29.0, 11.75, 10.0]),
        edge_at(&b, [29.0, 31.0, 5.0]),
    ];
    blend(&b, Blend::Curvature, &edges, &[4.0], &[], Corners::Filled).unwrap();
    let (_, order) = b.to_record().unwrap();
    let counts = b.counts().unwrap();
    let mut top: Option<(usize, f64)> = None;
    for i in 0..counts[0] {
        let c = b.face_centroid(&order, i, 1e-8).unwrap();
        if c.centroid[2] >= 9.999 && top.is_none_or(|(_, a)| c.area > a) {
            top = Some((i, c.area));
        }
    }
    let (top, _) = top.expect("a top face at z = 10");
    match shell(&b, &order, &[top], -1.0) {
        Err(Error::WallFolds {
            largest: Some(l), ..
        }) => {
            assert!(
                (l - 0.9674).abs() < 1e-3,
                "largest wall {l}, expected 0.9674"
            );
        }
        other => panic!("expected WallFolds naming the largest wall, got {other:?}"),
    }
}

/// The closed periodic cubic through `q` in z = 0, uniform in its parameter: its control
/// points P solve (P[i-1] + 4 P[i] + P[i+1]) / 6 = q[i] (Jacobi, the system diagonally
/// dominant), written as one clamped cubic of its Bezier pieces (each piece's points the
/// B-spline's 1-4-1 and 2-1 averages, every inner knot triple).
fn closed_spline_through(q: &[[f64; 2]]) -> Vec<crate::sweep::Curve> {
    let n = q.len();
    let mut p = q.to_vec();
    for _ in 0..200 {
        p = (0..n)
            .map(|i| {
                let (a, b) = (p[(i + n - 1) % n], p[(i + 1) % n]);
                let solve = |c: usize| (6.0 * q[i][c] - a[c] - b[c]) / 4.0;
                [solve(0), solve(1)]
            })
            .collect();
    }
    let at = |i: usize| p[i % n];
    let mut points = Vec::new();
    let mut knots = vec![0.0; 4];
    for i in 0..n {
        let (a, b, c, d) = (at(i + n - 1), at(i), at(i + 1), at(i + 2));
        let mix = |w: [f64; 4]| {
            let x = (w[0] * a[0] + w[1] * b[0] + w[2] * c[0] + w[3] * d[0]) / 6.0;
            let y = (w[0] * a[1] + w[1] * b[1] + w[2] * c[1] + w[3] * d[1]) / 6.0;
            [x, y, 0.0, 1.0]
        };
        if i == 0 {
            points.push(mix([1.0, 4.0, 1.0, 0.0]));
        }
        points.push(mix([0.0, 4.0, 2.0, 0.0]));
        points.push(mix([0.0, 2.0, 4.0, 0.0]));
        points.push(mix([0.0, 1.0, 4.0, 1.0]));
        let end = if i + 1 == n { 4 } else { 3 };
        knots.extend(std::iter::repeat_n((i + 1) as f64, end));
    }
    vec![crate::sweep::Curve::Nurbs {
        degree: 3,
        points,
        knots,
    }]
}

/// solidcraft#18802, stress-corpus S7550: a 25 mm extrusion of the closed spline through
/// (30, 0), (22.7, 15.1), (0, 18), (-22.7, 15.1), (-30, 0), (-19.7, -13.1), (0, -22),
/// (19.7, -13.1), a 3.8 x 3.8 mm notch 12.5 mm deep centred on the top rim at (0, 18), the
/// top face's outer loop rounded 2.2 mm, then a closed shell with 1.9 mm walls. The shell
/// builds a closed solid, or its refusal names the cause; it never ends in a bare status.
#[test]
fn a_closed_shell_of_a_rounded_notched_spline_prism_names_its_refusal() {
    all_fixes();
    let outline = closed_spline_through(&[
        [30.0, 0.0],
        [22.7, 15.1],
        [0.0, 18.0],
        [-22.7, 15.1],
        [-30.0, 0.0],
        [-19.7, -13.1],
        [0.0, -22.0],
        [19.7, -13.1],
    ]);
    let prism = crate::sweep::extrude(
        &outline,
        [0.0, 0.0, 1.0],
        25.0,
        0.0,
        crate::sweep::DraftCorner::default(),
        true,
    )
    .unwrap();
    let notch = make_box([-1.9, 16.1, 12.5], [3.8, 3.8, 12.5]).unwrap();
    let b = crate::boolean::boolean(prism, notch, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    // the top face's outer loop: the spline's rim and the notch's three top edges
    let rim = [
        edge_at(&b, [-30.0, 0.0, 25.0]),
        edge_at(&b, [1.9, 17.0, 25.0]),
        edge_at(&b, [-1.9, 17.0, 25.0]),
        edge_at(&b, [0.0, 16.1, 25.0]),
    ];
    blend(&b, Blend::Round, &rim, &[2.2; 4], &[], Corners::Filled).unwrap();
    let solid = volume(&b);
    let o = order(&b);
    match shell(&b, &o, &[], -1.9) {
        Ok(()) => {
            assert!(b.is_manifold_solid().unwrap());
            assert!(
                volume(&b) > 0.0 && volume(&b) < solid,
                "{} {solid}",
                volume(&b)
            );
        }
        // a refusal by name, not a bare status, a defect or a failed check
        Err(e) => assert!(
            matches!(
                e,
                Error::OffsetRefused { ref why, .. }
                    if !matches!(
                        why,
                        crate::OffsetRefusal::Phrase { defect: true, .. }
                            | crate::OffsetRefusal::Unsound { .. }
                    )
            ) || matches!(
                e,
                Error::WallFolds { .. }
                    | Error::WallsTouch
                    | Error::NoRoom
                    | Error::WallLeavesNoRoom { .. }
            ),
            "the refusal names no cause: {e:?}"
        ),
    }
}

/// A 40 x 30 x 16 block (z -3 to 13) with a countersunk hole from below about the line
/// x = y = 0 (#19904): a hole r 2 through it, a well r 4 from its underside up to z = 1.5,
/// and a cone from r `base` at z = 1.5 to r 2 at z = 3.5 between them. With `base` 3.99 a
/// flat ring 0.01 wide (0.25 mm²) is left at z = 1.5 between the cone and the well; with 4
/// the cone meets the well.
fn countersunk_block(base: f64) -> Body {
    let cut = |a: Body, tool: Body| {
        crate::boolean::boolean(a, tool, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap()
    };
    let b = make_box([-20.0, -15.0, -3.0], [40.0, 30.0, 16.0]).unwrap();
    let b = cut(b, make_cylinder([0.0, 0.0, -5.0], 2.0, 20.0).unwrap());
    let b = cut(b, make_cylinder([0.0, 0.0, -3.0], 4.0, 4.5).unwrap());
    cut(
        b,
        crate::make_cone([0.0, 0.0, 1.5], base, 2.0, 2.0).unwrap(),
    )
}

/// [`countersunk_block`] with the cone cut turned `turn` degrees about the hole's axis before
/// it is cut: the same body, the cone's seam at another angle than the cylinders'.
#[allow(clippy::disallowed_methods)] // the turn places the test body, not ops geometry
fn countersunk_block_turned(base: f64, turn: f64) -> Body {
    let cut = |a: Body, tool: Body| {
        crate::boolean::boolean(a, tool, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap()
    };
    let b = make_box([-20.0, -15.0, -3.0], [40.0, 30.0, 16.0]).unwrap();
    let b = cut(b, make_cylinder([0.0, 0.0, -5.0], 2.0, 20.0).unwrap());
    let b = cut(b, make_cylinder([0.0, 0.0, -3.0], 4.0, 4.5).unwrap());
    let cone = crate::make_cone([0.0, 0.0, 1.5], base, 2.0, 2.0).unwrap();
    let (s, c) = det::sin_cos(turn.to_radians());
    cone.transform(&[
        [c, s, 0.0, 0.0],
        [-s, c, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
    .unwrap();
    cut(b, cone)
}

/// The countersunk block's volume: the block less the hole, the well beside the hole and
/// the frustum beside the hole, `19200 - 16 pi 4 - 4.5 pi (16 - 4) - (2 pi (R² + 2R + 4) / 3 - 8 pi)`.
fn countersunk_volume(base: f64) -> f64 {
    19200.0 - 64.0 * PI - 54.0 * PI - (2.0 * PI * (base * base + 2.0 * base + 4.0) / 3.0 - 8.0 * PI)
}

/// The countersunk block's cone, by its point at z = 2.5 (off the seam at y = 0).
fn countersink_cone(b: &Body, o: &Order, base: f64) -> usize {
    through(b, o, [0.0, base - (base - 2.0) / 2.0, 2.5])
}

/// Without a ring the countersink's cone (45°) moved 2 into the material deepens the seat:
/// the cone moves 2 / sin 45° = 2√2 along its axis, the well's wall runs up to meet it and
/// the hole's wall is trimmed, so the annulus r 2 to 4 loses a slab 2√2 high,
/// V - 12 pi 2√2.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_countersinks_cone_moves_into_the_material_over_the_well() {
    all_fixes();
    let b = countersunk_block(4.0);
    let o = order(&b);
    let cone = countersink_cone(&b, &o, 4.0);
    assert!(rel(volume(&b), countersunk_volume(4.0)) < 1e-12);
    offset_faces(&b, &o, &[cone], -2.0).unwrap();
    let expected = countersunk_volume(4.0) - 12.0 * PI * 2.0 * 2.0_f64.sqrt();
    assert!(
        rel(volume(&b), expected) < 1e-9,
        "{} vs {expected}",
        volume(&b)
    );
    b.check_solid().unwrap();
}

/// Without a ring the countersink's cone (45°) moved δ off the material, toward the axis,
/// lowers the seat: in the meridian plane the cone `r + z = 5.5` becomes
/// `r + z = 5.5 - δ√2` and meets the hole r 2 at z = 3.5 - δ√2 and the well r 4 at
/// z = 1.5 - δ√2, both δ√2 lower, so the cone between them keeps its length 2√2 and closes at
/// no δ: the hole's wall runs down and the well's is trimmed until the cone reaches the
/// well's foot, z = -3, at δ = 4.5 / √2 = 3.18. The annulus r 2 to 4 gains a slab δ√2 high,
/// V + 12 pi δ√2. Past δ = 2 sin 45° = √2 the moved cone's apex, z = 5.5 - δ√2, is below
/// the hole's old edge at z = 3.5, and the meeting there was sought from the edge on the
/// cone's other nappe: +1.5 and +2 were refused for a reach with no certified bound (#20935).
/// Past δ = 2 / cos 45° = 2√2 the moved cone's apex is past the image the cone's own
/// parameters give the hole's circle, r = 2 - δ cos 45°: the face lost that edge and was
/// refused as unsound, though the well's wall is still a band 4.5 - δ√2 high, 0.26 at 3 and
/// 0.0027 at 3.18 (#21188).
/// Moved 3.5, past the foot, the well's wall between the cone and the block's underside
/// closes at 4.5 / √2 and is left out (#19904): the cone meets the underside z = -3 directly,
/// at r = R = 8.5 - δ√2 = 3.55, and the hole at z = 3.5 - δ√2, so it is a frustum from R down
/// to 2 over its height R - 2 (45°): `19200 - 64 pi - (pi (R - 2) / 3 (R² + 2R + 4) - 4 pi (R - 2))`,
/// one face (the well's) fewer.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_countersinks_cone_moves_off_the_material_past_its_apex_over_the_hole() {
    all_fixes();
    for delta in [1.0, 1.4, 1.5, 2.0] {
        let b = countersunk_block(4.0);
        let o = order(&b);
        let cone = countersink_cone(&b, &o, 4.0);
        offset_faces(&b, &o, &[cone], delta).unwrap();
        let expected = countersunk_volume(4.0) + 12.0 * PI * delta * 2.0_f64.sqrt();
        assert!(
            rel(volume(&b), expected) < 1e-9,
            "{delta}: {} vs {expected}",
            volume(&b)
        );
        b.check_solid().unwrap();
    }
    // past 2√2, up to just short of the foot at 4.5 / √2 = 3.182
    for delta in [2.9, 3.0, 3.1, 3.18] {
        let b = countersunk_block(4.0);
        let o = order(&b);
        let cone = countersink_cone(&b, &o, 4.0);
        offset_faces(&b, &o, &[cone], delta).unwrap();
        let expected = countersunk_volume(4.0) + 12.0 * PI * delta * 2.0_f64.sqrt();
        assert!(
            rel(volume(&b), expected) < 1e-9,
            "{delta}: {} vs {expected}",
            volume(&b)
        );
        b.check_solid().unwrap();
    }
    // past the well's foot the well's wall, between the cone and the block's underside,
    // closes at 4.5 / √2 and is left out: the cone breaks out through the underside
    let b = countersunk_block(4.0);
    let o = order(&b);
    let faces = o.faces.len();
    let cone = countersink_cone(&b, &o, 4.0);
    let delta = 3.5;
    offset_faces(&b, &o, &[cone], delta).unwrap();
    let r = 8.5 - delta * 2.0_f64.sqrt();
    let h = r - 2.0;
    let expected = 19200.0 - 64.0 * PI - (PI * h / 3.0 * (r * r + 2.0 * r + 4.0) - 4.0 * PI * h);
    assert!(
        rel(volume(&b), expected) < 1e-9,
        "{} vs {expected}",
        volume(&b)
    );
    b.check_solid().unwrap();
    assert_eq!(order(&b).faces.len(), faces - 1);
}

/// With the cone's base r 3.99 a ring 0.01 wide lies at z = 1.5 between the cone (semi-angle
/// θ, tan θ = 1.99 / 2) and the well r 4 (#19904). Moved off the material by δ the cone meets
/// the hole r 2 at z = 3.5 - δ / sin θ and the ring's plane at r = 3.99 - δ / cos θ: the cone
/// itself closes at δ = 2 sin θ = 1.99 cos θ, so +2 is refused naming the cone and 2 sin θ: past
/// it there is no face left to move. Moved +4 the same: the cone closes at the same 2 sin θ, at
/// r 2, though by the end of the move its crossing with the ring's plane,
/// r = 3.99 - 4 / cos θ = -1.65, has passed the axis.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_ringed_countersinks_cone_moved_past_its_own_closing_is_refused_naming_it() {
    all_fixes();
    let side = (1.99_f64 * 1.99 + 4.0).sqrt();
    let sin = 1.99 / side;
    for distance in [2.0, 4.0] {
        let b = countersunk_block(3.99);
        let o = order(&b);
        let cone = countersink_cone(&b, &o, 3.99);
        let before = volume(&b);
        assert!(rel(before, countersunk_volume(3.99)) < 1e-12);
        match offset_faces(&b, &o, &[cone], distance) {
            Err(Error::OffsetRefused {
                face: named,
                why: crate::OffsetRefusal::FaceCloses { largest: room },
            }) => {
                assert_eq!(named, Some(cone), "{distance}");
                assert!(
                    (room - 2.0 * sin).abs() < 1e-9,
                    "{distance}: {room} vs {}",
                    2.0 * sin
                );
            }
            other => panic!("{distance}: {other:?}"),
        }
        assert!(rel(volume(&b), before) < 1e-12);
    }
}

/// The ringed countersink's cone moved δ into the material past 0.01 cos θ, where the ring
/// between it and the well closes (#19904): the ring is left out and the cone meets the well's
/// wall directly, as a countersink without a ring does. The moved cone
/// `r = 3.99 + δ / cos θ - tan θ (z - 1.5)` meets the well r 4 at
/// `z_m = 1.5 + (δ / cos θ - 0.01) / tan θ` and the hole r 2 a height `2 / tan θ` above, so
/// the block loses the hole, the annulus r 2 to 4 up to `z_m` and the frustum r 4 to 2 above it
/// less its core: `19200 - 64 pi - 12 pi (z_m + 3) - (16 / 3) pi (2 / tan θ)`, one face (the
/// ring) fewer. Before, every move past 0.01 cos θ = 0.0071 was refused naming the ring.
/// The same with the cone cut turned 35° about the axis, so its seam meets the ring at
/// another angle than the well's seam does (as SolidCraft's own countersink cut leaves them):
/// the ring's two edges have their vertices at different angles, and the edge where the cone
/// meets the well runs between both seams.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_ring_beside_a_countersinks_cone_that_the_move_closes_is_left_out() {
    all_fixes();
    let side = (1.99_f64 * 1.99 + 4.0).sqrt();
    let (cos, tan) = (2.0 / side, 1.99 / 2.0);
    for (delta, turn) in [(0.5, 0.0), (1.0, 0.0), (2.0, 0.0), (2.0, 35.0), (1.0, 35.0)] {
        let b = countersunk_block_turned(3.99, turn);
        let o = order(&b);
        let faces = o.faces.len();
        let cone = countersink_cone(&b, &o, 3.99);
        offset_faces(&b, &o, &[cone], -delta).unwrap();
        let z_m = 1.5 + (delta / cos - 0.01) / tan;
        let expected = 19200.0 - 64.0 * PI - 12.0 * PI * (z_m + 3.0) - 16.0 / 3.0 * PI * 2.0 / tan;
        assert!(
            rel(volume(&b), expected) < 1e-9,
            "{delta}, {turn}°: {} vs {expected}",
            volume(&b)
        );
        b.check_solid().unwrap();
        assert_eq!(order(&b).faces.len(), faces - 1, "{delta}, {turn}°");
    }
}

/// The ringed countersink's cone moved 0.005 into the material, within the 0.01 cos θ the
/// ring allows, moves: the ring narrows to 0.01 - 0.005 / cos θ and the hole's wall is
/// trimmed. The slab between the cone's two places, δ / sin θ high over r 2 to 3.99, and the
/// ring's part under the new cone, from r 3.99 to ρ = 3.99 + δ / cos θ where the cone rises
/// (ρ - r) / tan θ over the ring's plane, go:
/// `2 pi (δ / sin θ (3.99² - 4) / 2 + (ρ (ρ² - 3.99²) / 2 - (ρ³ - 3.99³) / 3) / tan θ)`.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_ringed_countersinks_cone_moves_within_the_ring() {
    all_fixes();
    let side = (1.99_f64 * 1.99 + 4.0).sqrt();
    let (sin, cos, tan) = (1.99 / side, 2.0 / side, 1.99 / 2.0);
    let b = countersunk_block(3.99);
    let o = order(&b);
    let cone = countersink_cone(&b, &o, 3.99);
    let delta = 0.005;
    offset_faces(&b, &o, &[cone], -delta).unwrap();
    let (r, rho) = (3.99_f64, 3.99 + delta / cos);
    let removed = 2.0
        * PI
        * (delta / sin * (r * r - 4.0) / 2.0
            + (rho * (rho * rho - r * r) / 2.0 - (det::powi(rho, 3) - det::powi(r, 3)) / 3.0)
                / tan);
    let expected = countersunk_volume(3.99) - removed;
    assert!(
        rel(volume(&b), expected) < 1e-9,
        "{} vs {expected}",
        volume(&b)
    );
    b.check_solid().unwrap();
}

/// A `side` cube on `z`, turned 45 degrees about the vertical through `(cx, cy)`: a square pad
/// whose corners point along the axes.
#[allow(clippy::disallowed_methods)] // the turn places the test body, not ops geometry
fn turned_pad(cx: f64, cy: f64, z: f64, side: f64) -> Body {
    let half = side / 2.0;
    let pad = make_box([cx - half, cy - half, z], [side, side, side]).unwrap();
    let (s, c) = det::sin_cos(PI / 4.0);
    pad.transform(&[
        [c, s, 0.0, 0.0],
        [-s, c, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [cx - c * cx + s * cy, cy - s * cx - c * cy, 0.0, 1.0],
    ])
    .unwrap();
    pad
}

fn shells_to(b: &Body, open: &[usize], t: f64, want: f64, what: &str) {
    shell(b, &order(b), open, -t).unwrap_or_else(|e| panic!("{what}, wall {t}: {e}"));
    let v = volume(b);
    assert!(rel(v, want) < 1e-9, "{what}, wall {t}: {v} {want}");
    assert!(b.is_manifold_solid().unwrap(), "{what}, wall {t}");
    assert_eq!(
        b.check(crate::CheckLevel::All).unwrap().failures,
        0,
        "{what}, wall {t}"
    );
}

/// A cylinder of radius `r` and height `h` standing on `base` along z, its seam turned 0.6131 rad
/// about its axis as SolidCraft's are.
#[allow(clippy::disallowed_methods)] // the seam turn places the test body, not ops geometry
fn turned_cylinder(base: [f64; 3], r: f64, h: f64) -> Body {
    let c = make_cylinder([0.0; 3], r, h).unwrap();
    let (s, k) = det::sin_cos(0.6131_f64);
    c.transform(&[
        [k, s, 0.0, 0.0],
        [-s, k, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [base[0], base[1], base[2], 1.0],
    ])
    .unwrap();
    c
}

/// solidcraft#31742: the 60 x 40 x 25 block with its upright edges rounded off by a ball about
/// its centre, shelled inward open at its top. The ball's face at each upright edge is narrow
/// half way up, and past a small wall the insets of the two sides meet there before the ball's
/// inset does: its loop crosses itself, and the piece between the two crossings is none of the
/// cavity's. The insets of the sides pass through each other along that piece, but both were
/// carried on past it by a strip as wide as the wall, whose ends fell beside the corners they
/// meet in, and the merge was refused. The closed shell, which makes no strips, built.
///
/// The body is convex, so the cavity is the block and the ball each moved in by the wall, up to
/// the open top; the volumes are that difference by Simpson's rule over 200 000 slices. The body
/// goes through its record, as SolidCraft hands it over.
#[test]
fn a_block_rounded_by_a_ball_shells_open_at_its_top_past_the_wall_its_sides_meet_at() {
    all_fixes();
    let cases = [
        (35.95, 1.0, 7036.602915),
        (36.0, 0.5, 3588.964138),
        (36.0, 1.0, 7040.771951),
        (36.0, 2.0, 13536.816912),
    ];
    for (radius, wall, volume) in cases {
        let block = make_box([-30.0, -20.0, 0.0], [60.0, 40.0, 25.0]).unwrap();
        let ball = make_sphere([0.0, 0.0, 12.5], radius).unwrap();
        let body = crate::boolean::boolean(block, ball, crate::BooleanOp::Intersect)
            .unwrap()
            .unwrap();
        let body = Body::from_record(&body.to_record().unwrap().0, true)
            .unwrap()
            .0;
        let o = order(&body);
        let open = face(&body, &o, |bx| (bx.min().z - 25.0).abs() < 1e-9);
        let what = format!("ball {radius}, wall {wall}");
        shell_with(&body, &o, &[open], -wall, Contract::Closed)
            .unwrap_or_else(|e| panic!("{what}: {e}"));
        let check = body.check(crate::CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{what}: {check}");
        let got = body.volume(1e-9).unwrap();
        assert!(rel(got, volume) < 1e-8, "{what}: {got} for {volume}");
    }
}

/// solidcraft#17882: the box 0 <= x <= 10, |y| <= 6, 0 <= z <= 14, its top edge at y = 6 rounded
/// `r`, less the hole of radius 2.5 through it about x = 5, y = 0; with its top face (z = 14),
/// by its record index.
fn rounded_box_with_a_hole(r: f64) -> (Body, usize) {
    let b = make_box([0.0, -6.0, 0.0], [10.0, 12.0, 14.0]).unwrap();
    let edge = edge_at(&b, [5.0, 6.0, 14.0]);
    blend(&b, Blend::Round, &[edge], &[r], &[], Corners::Filled).unwrap();
    let hole = turned_cylinder([5.0, 0.0, -1.0], 2.5, 16.0);
    let b = crate::boolean::boolean(b, hole, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let o = order(&b);
    let top = face(&b, &o, |bx| {
        (bx.min().z - 14.0).abs() < 1e-9 && (bx.max().z - 14.0).abs() < 1e-9
    });
    (b, top)
}

/// solidcraft#17882: [`rounded_box_with_a_hole`] shelled 1 inward, open at its top, for a round
/// that keeps clear of the hole on the top face (r 3: its tangent edge y = 3 is past the hole's
/// y = 2.5), touches it at one point (r 3.5: y = 2.5) or is cut into by the hole (r 4: y = 2).
/// Each was refused before 0.52 (r 3.5 as "not a manifold solid", r 4 with status 1001); r 4 was
/// still refused on main at d05069300b, its step wall's end found 0.014 off the round's tangent
/// line (`OffsetRefusal::TangentGapUncertified`); it builds since #23976 (merge 1e85d38a58,
/// "Shell: a cylinder with a notch on its top edge hollows at every angle around its axis").
///
/// Closed form, wall 1:
/// - the part: 10 * 12 * 14 - 10 (1 - pi/4) r^2 less the hole, pi 2.5^2 14, where it is not in
///   the round's corner already: for r > 3.5 the hole runs into the corner, and the part of the
///   hole there, the integral over 6 - r <= y <= 2.5 of the hole's chord 2 sqrt(2.5^2 - y^2)
///   times the corner's height r - sqrt(r^2 - (y - 6 + r)^2), is given back;
/// - the cavity, in the section x = const between the walls (1 <= x <= 9): the rectangle
///   |y| <= 5, 1 <= z <= 14 (open at the top), less the round's corner: for y > 6 - r the cavity
///   stops at the inner round, the circle of radius r - 1 about (y, z) = (6 - r, 14 - r), and
///   the plane y = 6 - r rises from it (z = 13) to the open top. That corner is r (r - 1) less the
///   quarter disc pi (r - 1)^2 / 4, so the section is 10 * 13 - r (r - 1) + pi (r - 1)^2 / 4,
///   8 long in x;
/// - less the hole's wall, the tube of radius 3.5 from z = 1 to the top (it is clear of the walls
///   x = 1, 9 and y = -5, 5), 13 pi 3.5^2, where it is inside that section: past y = 6 - r the
///   tube also runs through the round's corner, which the section already left out, so that
///   part, the integral over 6 - r <= y <= 3.5 of the tube's chord 2 sqrt(3.5^2 - y^2) times
///   the corner's height r - sqrt((r - 1)^2 - (y - 6 + r)^2), is given back. (For r = 4 every
///   point of the cavity past y = 2 drops onto the round's face, not onto the part the hole
///   took: its foot is farther from the hole's axis than the point.)
///
/// SolidCraft 0.52.0's CLI and main's give 867.724484031 (r 3) and 866.317646007 (r 3.5);
/// solidcore-ops on main at f5ee5283c5 gives 863.932065608 (r 4).
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_box_rounded_to_its_hole_s_edge_shells_open_at_its_top_to_its_closed_form() {
    all_fixes();
    for r in [3.0, 3.5, 4.0] {
        let a = 6.0 - r;
        let hole_in_corner = if a < 2.5 {
            integral(a, 2.5, |y| {
                let chord = 2.0 * (2.5 * 2.5 - y * y).max(0.0).sqrt();
                let below = (r * r - (y - a) * (y - a)).max(0.0).sqrt();
                chord * (r - below)
            })
        } else {
            0.0
        };
        let part =
            1680.0 - 10.0 * (1.0 - PI / 4.0) * r * r - PI * 2.5 * 2.5 * 14.0 + hole_in_corner;
        let section = 130.0 - r * (r - 1.0) + PI * (r - 1.0) * (r - 1.0) / 4.0;
        let back = integral(a, 3.5, |y| {
            let chord = 2.0 * (3.5 * 3.5 - y * y).max(0.0).sqrt();
            let below = ((r - 1.0) * (r - 1.0) - (y - a) * (y - a)).max(0.0).sqrt();
            chord * (r - below)
        });
        let cavity = 8.0 * section - 13.0 * PI * 3.5 * 3.5 + back;
        let (b, top) = rounded_box_with_a_hole(r);
        assert!(rel(volume(&b), part) < 1e-9, "r {r}: part {}", volume(&b));
        shells_to(&b, &[top], 1.0, part - cavity, &format!("round r {r}"));
    }
}

/// #24625 (solidcraft#17882, seed 12's assembly): the box 11.2 <= x <= 35.1, |y| <= 7.15,
/// 0 <= z <= 11, its top edge at y = 7.15 rounded `big` (its tangent edge on the top at
/// y = 7.15 - big), joined to the boss of radius `r` about x = 16.5, y = 0 from z = 10.5 to 19.8,
/// shelled 1.1 inward open at the top. At R 3.3 the boss of r 3.7 is clear of the tangent edge,
/// r 3.85 touches it and r 4.3 (the seed) crosses it, its wall meeting the round along an edge;
/// R 3 with r 4 (clear) and r 4.5 (crossing), and R 2 with r 5.1 (clear), are the issue's other
/// sizes. Where the boss crosses, inset by 1.1 the boss's wall and the round's inset no longer
/// meet, so the edge between them has no offset: the step down from the top to the round's inset
/// runs on past it, and the top's edge with the boss closes on itself round the boss's inner
/// wall (`offset_executive/open_lens.rs`). The crossing sizes were refused ("an end of the step
/// between them falls off its edge"); the others built, and are the control.
///
/// Closed form:
/// - the part: the box, 23.9 * 14.3 * 11, less the round's corner, 23.9 (1 - pi/4) R^2, plus
///   the boss, pi r^2 9.3, less the boss inside the box, from z = 10.5 to 11 the boss's disc cut
///   at `y <= y_max(z)`, where the round is: `y_max = (7.15 - R) + sqrt(R^2 - (z - (11 - R))^2)`, by
///   quadrature (the disc's segment above y = c is r^2 acos(c/r) - c sqrt(r^2 - c^2)). Checked
///   against the built part.
/// - the main cavity: the box's inset section, 12.1 wide and 9.9 tall (z = 1.1 up to the open
///   top), less the corner the round's inset (radius R - 1.1 about the round's axis) leaves
///   under the top, (R - 1.1) R - pi/4 (R - 1.1)^2, along the inset length 21.7; the step at
///   the tangent edge runs straight up from the inset round to the top.
/// - the boss's cavity: the column of radius r - 1.1 from the open top to 1.1 under the boss's
///   top, pi (r - 1.1)^2 (18.7 - 11), open into the main cavity: it stays inside the tangent
///   edge and clear of the box's inset walls at every size here.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_boss_crossing_a_rounds_edge_on_the_open_face_shells_to_its_closed_form() {
    all_fixes();
    for (big, r) in [
        (3.3_f64, 3.7_f64),
        (3.3, 3.85),
        (3.3, 4.3),
        (3.0, 4.0),
        (3.0, 4.5),
        (2.0, 5.1),
    ] {
        let b = make_box([11.2, -7.15, 0.0], [23.9, 14.3, 11.0]).unwrap();
        let edge = edge_at(&b, [23.15, 7.15, 11.0]);
        blend(&b, Blend::Round, &[edge], &[big], &[], Corners::Filled).unwrap();
        let boss = turned_cylinder([16.5, 0.0, 10.5], r, 9.3);
        let b = crate::boolean::boolean(b, boss, crate::BooleanOp::Union)
            .unwrap()
            .unwrap();
        let segment = |c: f64| {
            if c >= r {
                0.0
            } else {
                r * r * (c / r).acos() - c * (r * r - c * c).sqrt()
            }
        };
        let inside = integral(10.5, 11.0, |z| {
            let dz = z - (11.0 - big);
            let y_max = if dz <= 0.0 {
                7.15
            } else {
                (7.15 - big) + (big * big - dz * dz).max(0.0).sqrt()
            };
            PI * r * r - segment(y_max)
        });
        let part =
            23.9 * 14.3 * 11.0 - 23.9 * (1.0 - PI / 4.0) * big * big + PI * r * r * 9.3 - inside;
        assert!(
            rel(volume(&b), part) < 1e-9,
            "R {big} r {r}: part {}",
            volume(&b)
        );
        let w = big - 1.1;
        let main = 21.7 * (12.1 * 9.9 - (w * big - PI / 4.0 * w * w));
        let column = PI * (r - 1.1) * (r - 1.1) * (18.7 - 11.0);
        let o = order(&b);
        let top = face(&b, &o, |bx| {
            (bx.min().z - 11.0).abs() < 1e-9 && (bx.max().z - 11.0).abs() < 1e-9
        });
        shell(&b, &o, &[top], -1.1).unwrap_or_else(|e| panic!("R {big} r {r}: {e:?}"));
        let report = b.check(crate::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "R {big} r {r}: {}", report.text);
        assert!(b.is_manifold_solid().unwrap(), "R {big} r {r}");
        let got = volume(&b);
        let want = part - main - column;
        assert!(rel(got, want) < 1e-9, "R {big} r {r}: {got} vs {want}");
    }
}

/// #25732: a 40 diameter, 60 tall cylinder, its top edge rounded 4 (the round's tangent edge on
/// the top is the circle of radius 16), with a 4.8 diameter, 4.8 tall boss standing on the top at
/// x = `x`, shelled 2 inward open at the top. The shell takes the cavity up to the top's plane
/// under a boss standing on it, so a boss clear of the round is left a lump of its own above the
/// opening. One whose side crosses the tangent circle (x + 2.4 > 16) overhangs the round: its
/// underside past the circle faces down over the round, which falls away, and meets it at a
/// cusp, so the lump would touch the walls only along that curve. That is refused by name,
/// before anything is offset (`offset_executive/overhang.rs`); it was refused as an end of the
/// tangent step off its edge. x = 17.5999 is stress corpus S9698's (its side 0.0001 inside the
/// original rim).
///
/// A boss over the circle by 0.00001, 0.0001 or 0.01 (x = 13.60001, 13.6001, 13.61) is the same
/// shape with an underside of no width: the round under it falls away from the top's plane by
/// at most 0.01^2 / 8, within the tolerance, so the union leaves no underside face (the part has
/// the touching boss's six faces) and the boss's foot rests on the round along an edge on the
/// top's plane. The lump would be held along that edge, so it is refused by name as well; it
/// was refused as a step along the tangent edge carried on past an edge, not built yet. The
/// boss touching the circle at one point (x = 13.6) rests on no such edge and builds.
///
/// The bosses on the opening build as before, to the same closed form at each x:
/// - the part: the cylinder, pi 400 60, less the round's corner swept about the axis,
///   2 pi (288 - 64 pi - 64/3) (the integral of r (4 - sqrt(16 - (r - 16)^2)) over 16..20), plus
///   the boss, pi 2.4^2 4.8;
/// - less the main cavity, the cylinder of radius 18 from z = 2 to the open top, pi 324 58, less
///   its inset round's corner, 2 pi (136 - 16 pi - 8/3);
/// - less the boss's cavity, the column of radius 0.4 from the open top to 2 under the boss's top,
///   pi 0.4^2 2.8.
///
/// So 16556.589842 at x = 13 (clear), 13.5999 and 13.59999 (0.0001 and 0.00001 inside the
/// circle) and 13.6 (touching it).
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_boss_standing_on_the_open_face_over_a_round_is_refused_by_name() {
    all_fixes();
    let part =
        PI * 400.0 * 60.0 - 2.0 * PI * (288.0 - 64.0 * PI - 64.0 / 3.0) + PI * 2.4 * 2.4 * 4.8;
    let main = PI * 324.0 * 58.0 - 2.0 * PI * (136.0 - 16.0 * PI - 8.0 / 3.0);
    let column = PI * 0.4 * 0.4 * 2.8;
    let shelled = part - main - column;
    for (x, builds) in [
        (13.0, true),
        (13.5999, true),
        (13.59999, true),
        (13.6, true),
        (13.60001, false),
        (13.6001, false),
        (13.61, false),
        (14.0, false),
        (15.0, false),
        (17.5999, false),
    ] {
        let b = turned_cylinder([0.0, 0.0, 0.0], 20.0, 60.0);
        let edge = edge_at(&b, [0.0, -20.0, 60.0]);
        blend(&b, Blend::Round, &[edge], &[4.0], &[], Corners::Filled).unwrap();
        let boss = turned_cylinder([x, 0.0, 60.0], 2.4, 4.8);
        let b = crate::boolean::boolean(b, boss, crate::BooleanOp::Union)
            .unwrap()
            .unwrap();
        let before = volume(&b);
        let o = order(&b);
        let top = face(&b, &o, |bx| {
            (bx.min().z - 60.0).abs() < 1e-9
                && (bx.max().z - 60.0).abs() < 1e-9
                && bx.min().x < -10.0
        });
        let r = shell(&b, &o, &[top], -2.0);
        if builds {
            r.unwrap_or_else(|e| panic!("boss at x = {x}: {e:?}"));
            let got = volume(&b);
            assert!(
                rel(got, shelled) < 1e-9,
                "boss at x = {x}: {got} vs {shelled}"
            );
        } else {
            let e = r.unwrap_err();
            let Error::OffsetRefused {
                why: crate::OffsetRefusal::FeatureOverhangsOpening { at },
                ..
            } = e
            else {
                panic!("boss at x = {x}: {e:?}");
            };
            // on the tangent circle, on the top's plane
            let radius = (at[0] * at[0] + at[1] * at[1]).sqrt();
            assert!(
                (radius - 16.0).abs() < 1e-6 && (at[2] - 60.0).abs() < 1e-6,
                "{at:?}"
            );
            assert!(e.to_string().contains("overhangs a round"), "{e}");
            // (one sentence, its source lines joined without their indent)
            assert!(!e.to_string().contains("  "), "{e}");
            assert!(
                rel(volume(&b), before) < 1e-12,
                "boss at x = {x}: the part is left as it was"
            );
        }
    }
}

/// solidcraft#26773 (stress corpus S7832): a 3 diameter, 4 tall cylinder, its top edge rounded
/// 0.3 (the round's tangent edge on the top is the circle of radius 1.2), less the notch
/// |x| <= 0.18, 1.32 <= y <= 1.68, z >= 2.5 down through the round at the rim, shelled 0.15
/// inward open at the top. The notch's inner wall (y = 1.32) is outside the tangent circle, so the
/// notch does not reach the top. Inset by 0.15 that wall (y = 1.17) runs on past the round's
/// inset into the step up to the open top (the cylinder of radius 1.2 from z = 3.85), so the
/// round's offset loop crosses itself at its edge with that step, an edge the step already
/// shares. It built up to 0.54.1, at 6.3501179371; #25013's handling of a loop that crosses
/// itself took it on and refused it ("the face shares an edge with another face").
///
/// Closed form, by z-slices: `strip(r, c, a)` is the area of the disc of radius r where y > c
/// and |x| < a (`x sqrt(r^2 - x^2) / 2 + r^2 asin(x / r) / 2` integrated in closed form).
/// - the part: the cylinder, pi 2.25 4, less the round's corner swept about the axis,
///   2 pi (0.3 (1.5^2 - 1.2^2) / 2 - 0.3^3 / 3 - 1.2 pi 0.3^2 / 4), less the notch, the slices
///   `strip(r_out(z), 1.32, 0.18)` over 2.5..4, `r_out` 1.5 up to z = 3.7 and on the round
///   1.2 + sqrt(0.09 - (z - 3.7)^2) above: 28.0117590067;
/// - less the hollow without the notch: the bore of radius 1.35 from z = 0.15 to 3.7, the inset
///   round's ring from 3.7 to 3.85, pi (1.44 0.15 + 0.6 pi 0.15^2 + 2 0.15^3 / 3), and the
///   opening of radius 1.2 from 3.85 to the top: 21.823188032;
/// - plus the notch's walls and floor thickened by 0.15 where they stand in that hollow (every
///   edge of the notch is concave, so the insets of its faces meet at sharp edges): the slices
///   `strip(r_in(z), 1.17, 0.33)` over 2.35..4, `r_in` the hollow's radius at z: 0.1631508869.
///
/// That is 6.3517218615 with the thickened inner wall carried up to the open top, the issue's
/// hand value. Ending it where it meets the round's inset at z = 3.85, the opening above
/// staying the whole circle of radius 1.2, as up to 0.54.1, leaves out the sliver
/// `strip(1.2, 1.17, 0.33)` 0.15 = 0.0016039180: 6.3501179435, where the wall beside the notch
/// is 0.12 thick, not 0.15 (solidcraft#33621, SCX's truth catalogue entry 20). The wall's inset
/// now runs on through the step to the opening (`open_step`), and the shell is held to the
/// hand value, within 1e-8 of the volume.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_notch_through_a_round_under_the_open_top_shells_to_its_closed_form() {
    all_fixes();
    let strip = |r: f64, c: f64, a: f64| {
        if c >= r {
            return 0.0;
        }
        let x = a.min((r * r - c * c).sqrt());
        let half = |x: f64| 0.5 * (x * (r * r - x * x).max(0.0).sqrt() + r * r * (x / r).asin());
        2.0 * (half(x) - c * x)
    };
    let corner =
        2.0 * PI * (0.3 * (1.5 * 1.5 - 1.2 * 1.2) / 2.0 - 0.027 / 3.0 - 1.2 * PI * 0.09 / 4.0);
    // the notch's side walls leave the round where r_out = |(0.18, 1.32)|, its inner wall where
    // r_out = 1.32
    let round_z = |r: f64| 3.7 + (0.09 - (r - 1.2) * (r - 1.2)).sqrt();
    let r_out = |z: f64| 1.2 + (0.09 - (z - 3.7) * (z - 3.7)).max(0.0).sqrt();
    let side = round_z((0.18_f64 * 0.18 + 1.32 * 1.32).sqrt());
    let notch = 1.2 * strip(1.5, 1.32, 0.18)
        + integral(3.7, side, |z| strip(r_out(z), 1.32, 0.18))
        + integral(side, round_z(1.32), |z| strip(r_out(z), 1.32, 0.18));
    let part = PI * 2.25 * 4.0 - corner - notch;
    let t: f64 = 0.15;
    let hollow = PI * 1.35 * 1.35 * 3.55
        + PI * (1.44 * t + 0.6 * PI * t * t + 2.0 * t * t * t / 3.0)
        + PI * 1.44 * t;
    // the ring's radius passes |(0.33, 1.17)| where the side walls' insets leave it
    let r_in = |z: f64| 1.2 + (t * t - (z - 3.7) * (z - 3.7)).max(0.0).sqrt();
    let ring_side = 3.7 + (t * t - ((0.33_f64 * 0.33 + 1.17 * 1.17).sqrt() - 1.2).powi(2)).sqrt();
    let sliver = strip(1.2, 1.17, 0.33) * t;
    let back = 1.35 * strip(1.35, 1.17, 0.33)
        + integral(3.7, ring_side, |z| strip(r_in(z), 1.17, 0.33))
        + integral(ring_side, 3.85, |z| strip(r_in(z), 1.17, 0.33))
        + sliver;
    let hand = part - hollow + back;
    assert!((part - 28.011_759_006_7).abs() < 1e-8, "{part}");
    assert!((hand - 6.351_721_861_5).abs() < 1e-8, "{hand}");
    assert!((sliver - 0.001_603_918_0).abs() < 1e-9, "{sliver}");

    let b = turned_cylinder([0.0, 0.0, 0.0], 1.5, 4.0);
    let edge = edge_at(&b, [0.0, -1.5, 4.0]);
    blend(&b, Blend::Round, &[edge], &[0.3], &[], Corners::Filled).unwrap();
    let cut = make_box([-0.18, 1.32, 2.5], [0.36, 0.36, 1.5]).unwrap();
    let b = crate::boolean::boolean(b, cut, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    assert!(rel(volume(&b), part) < 1e-9, "part {}", volume(&b));
    let o = order(&b);
    let top = face(&b, &o, |bx| {
        (bx.min().z - 4.0).abs() < 1e-9 && (bx.max().z - 4.0).abs() < 1e-9
    });
    shell(&b, &o, &[top], -t).unwrap_or_else(|e| panic!("{e:?}"));
    b.check_solid().unwrap();
    let report = b.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let got = volume(&b);
    assert!(
        (got - hand).abs() < 1e-8 * hand,
        "{got} against {hand} (without the sliver {})",
        hand - sliver
    );
}

/// solidcraft#33621: the cup of the test above, also drilled with a blind hole of radius
/// 0.02 through its rim round at (0, -1.45), far from the notch: the hole's wall makes a
/// loop of its own in the round's offset, which the step's cut (`open_step`) keeps in the
/// piece it lies in. The notch and the hole are apart, so their effects on the shell add:
/// shelled, the cup with both holds the cup with the notch, plus the cup with the hole, less
/// the plain cup, all shelled the same way (within 1e-9 of its volume). With the hole's loop
/// left out of the rebuilt round the two differ by 0.0043.
#[test]
fn a_hole_in_the_round_stays_when_the_step_is_cut() {
    all_fixes();
    let cup = |notch: bool, hole: bool| {
        let b = turned_cylinder([0.0, 0.0, 0.0], 1.5, 4.0);
        let edge = edge_at(&b, [0.0, -1.5, 4.0]);
        blend(&b, Blend::Round, &[edge], &[0.3], &[], Corners::Filled).unwrap();
        let mut b = b;
        if notch {
            let cut = make_box([-0.18, 1.32, 2.5], [0.36, 0.36, 1.5]).unwrap();
            b = crate::boolean::boolean(b, cut, crate::BooleanOp::Subtract)
                .unwrap()
                .unwrap();
        }
        if hole {
            let drill = make_cylinder([0.0, -1.45, 3.6], 0.02, 0.6).unwrap();
            b = crate::boolean::boolean(b, drill, crate::BooleanOp::Subtract)
                .unwrap()
                .unwrap();
        }
        let o = order(&b);
        let top = face(&b, &o, |bx| {
            (bx.min().z - 4.0).abs() < 1e-9 && (bx.max().z - 4.0).abs() < 1e-9
        });
        shell(&b, &o, &[top], -0.15).unwrap_or_else(|e| panic!("{notch} {hole}: {e:?}"));
        let report = b.check(crate::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{notch} {hole}: {}", report.text);
        volume(&b)
    };
    let (both, notch, hole, plain) = (
        cup(true, true),
        cup(true, false),
        cup(false, true),
        cup(false, false),
    );
    let want = notch + hole - plain;
    assert!(
        (both - want).abs() < 1e-9 * want,
        "{both} against {want} (notch {notch}, hole {hole}, plain {plain})"
    );
    // the hole's wall, thickened by the shell, adds material
    assert!(
        hole > plain + 1e-4,
        "the hole is in the shell: {hole} against {plain}"
    );
}

/// The area two discs cover together: radii `a` and `b`, their centres `d` apart, where they
/// overlap (the discs less their common lens, whose two parts are circular segments).
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn two_discs(a: f64, b: f64, d: f64) -> f64 {
    let from_a = (d * d + a * a - b * b) / (2.0 * d);
    PI * (a * a + b * b) - disc_segment(a, from_a) - disc_segment(b, d - from_a)
}

/// `plate` less an upright hole for each (centre, radius, floor), up through its top at z = 20.
fn drilled(plate: Body, holes: &[([f64; 2], f64, f64)]) -> Body {
    holes.iter().fold(plate, |b, &([x, y], r, floor)| {
        let hole = turned_cylinder([x, y, floor], r, 21.0 - floor);
        crate::boolean::boolean(b, hole, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap()
    })
}

/// solidcraft#32440: a plate 20 thick with a blind hole (floor at z = 5) that breaks into a
/// through hole, shelled inward open at the top. The wall t under the blind floor reaches
/// z = 5 - t, below the cavity's floor at z = t. So the notch in the through hole's inset
/// reaches below that inset's own foot and crosses it twice. The inset was not rebuilt, because
/// its seam was taken for an edge it shares with another face, and the cavity stayed open along
/// the foot: the part was refused, or the pockets beside both holes stayed solid without a
/// message.
///
/// The blind floor is nearer the cavity's floor than the wall, so the cavity is the same as with
/// two through holes: the plate inset by t less the two discs grown by t, 20 - t high.
/// - The issue's 60 x 32 plate: the insets of the holes divide the cavity into three pockets.
///   The discs are clipped by the sides y = -(16 - t) (both) and y = 16 - t (the large one),
///   and their lens lies between the sides. The volumes are the issue's, found by hand.
/// - A 70 x 70 plate that holds both discs, the holes 17 apart in three directions: the two
///   seams lie on the cavity, in the part of one inset the other hole's takes away, or in the
///   hole itself. Every direction was refused.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_plate_whose_blind_hole_breaks_into_a_through_hole_is_hollowed_whole() {
    all_fixes();
    let open_top = |b: &Body| {
        face(b, &order(b), |x| {
            (x.min.z - 20.0).abs() < 1e-6 && (x.max.z - 20.0).abs() < 1e-6
        })
    };
    for (t, small, large, by_hand) in [
        (3.5, 5.0, -1.0, 7662.70),
        (3.8, -1.0, 5.0, 6568.41),
        (4.0, 5.0, -1.0, 5898.82),
    ] {
        let half = 16.0 - t;
        let covered = two_discs(8.0 + t, 10.0 + t, 298.0_f64.sqrt())
            - disc_segment(8.0 + t, half - 3.0)
            - 2.0 * disc_segment(10.0 + t, half);
        let cavity = ((60.0 - 2.0 * t) * 2.0 * half - covered) * (20.0 - t);
        assert!((cavity - by_hand).abs() < 0.006, "wall {t}: {cavity}");
        let plate = make_box([-30.0, -16.0, 0.0], [60.0, 32.0, 20.0]).unwrap();
        let b = drilled(
            plate,
            &[([-12.0, -3.0], 8.0, small), ([5.0, 0.0], 10.0, large)],
        );
        let want = volume(&b) - cavity;
        let what = format!("60 x 32 plate, floors at {small} and {large}");
        shells_to(&b, &[open_top(&b)], t, want, &what);
    }
    let (t, cavity) = (4.0, (62.0 * 62.0 - two_discs(12.0, 14.0, 17.0)) * 16.0);
    for (way, small, large) in [
        ([1.0, 0.0], 5.0, -1.0),
        ([0.0, 1.0], 5.0, -1.0),
        ([-0.8, -0.6], -1.0, 5.0),
    ] {
        let plate = make_box([-35.0, -35.0, 0.0], [70.0, 70.0, 20.0]).unwrap();
        let beside = [17.0 * way[0], 17.0 * way[1]];
        let b = drilled(plate, &[(beside, 8.0, small), ([0.0, 0.0], 10.0, large)]);
        let want = volume(&b) - cavity;
        let what = format!("70 x 70 plate, small hole towards {way:?}, floors {small} and {large}");
        shells_to(&b, &[open_top(&b)], t, want, &what);
    }
}

/// solidcraft#32440: a 60 x 44 x 20 plate with a hole of radius 4.2 along x and an upright hole
/// of radius 3.9 that meets it, shelled 2 inward open at the bottom. The lying hole's inset just
/// dips below the open bottom, by `dip`, so the upright hole's inset crosses itself at its foot
/// and is rebuilt with its seam. Its rim at the closed top is one closed edge no crossing cuts.
///
/// The cavity is the plate's inset less the two holes grown by 2 (`hollowed` builds it by
/// booleans, with no offset). At a dip of 0.06 it is cut to that volume. At 0.09 the merge leaves
/// two edges in one place: the cavity is open there, and a part given back as it was would pass
/// for a shell. It is refused, as it was before such an inset was rebuilt; a later fix may build
/// it.
#[test]
#[allow(clippy::disallowed_methods)] // the seam turn places the test body, not ops geometry
fn a_lying_holes_inset_dipping_through_the_open_bottom_never_leaves_the_plate_solid() {
    all_fixes();
    let wall = 2.0;
    let cut = |grown: f64, dip: f64| {
        let plate = make_box(
            [-30.0 + grown, -22.0 + grown, 0.0],
            [60.0 - 2.0 * grown, 44.0 - 2.0 * grown, 20.0 - grown],
        )
        .unwrap();
        let lying = make_cylinder([0.0; 3], 4.2 + grown, 62.0).unwrap();
        let (s, k) = det::sin_cos(2.996_f64);
        lying
            .transform(&[
                [0.0, k, s, 0.0],
                [0.0, -s, k, 0.0],
                [1.0, 0.0, 0.0, 0.0],
                [-31.0, -0.86, 4.2 + wall - dip, 1.0],
            ])
            .unwrap();
        let b = crate::boolean::boolean(plate, lying, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        drilled(b, &[([1.43, -2.97], 3.9 + grown, -1.0)])
    };
    let open_bottom = |b: &Body| face(b, &order(b), |x| x.max.z.abs() < 1e-6);

    let part = cut(0.0, 0.06);
    let hollowed = volume(&part) - volume(&cut(wall, 0.06));
    shells_to(
        &part,
        &[open_bottom(&part)],
        wall,
        hollowed,
        "a dip of 0.06",
    );

    let part = cut(0.0, 0.09);
    let hollowed = volume(&part) - volume(&cut(wall, 0.09));
    if shell(&part, &order(&part), &[open_bottom(&part)], -wall).is_ok() {
        let v = volume(&part);
        assert!(rel(v, hollowed) < 1e-9, "a dip of 0.09: {v} {hollowed}");
    }
}

/// A piece of a section in the plane: a disc (its centre and radius) or a rectangle (its low
/// and high corners).
#[derive(Clone, Copy, Debug)]
enum Piece {
    Disc([f64; 2], f64),
    Rect([f64; 2], [f64; 2]),
}

impl Piece {
    /// The piece's chord on the line through `x` along y, from its low end to its high end.
    #[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
    fn chord(self, x: f64) -> Option<[f64; 2]> {
        match self {
            Piece::Disc([cx, cy], r) => {
                let h = r * r - (x - cx) * (x - cx);
                (h > 0.0).then(|| [cy - h.sqrt(), cy + h.sqrt()])
            }
            Piece::Rect(lo, hi) => (x > lo[0] && x < hi[0]).then_some([lo[1], hi[1]]),
        }
    }

    /// The least and greatest x of the piece.
    fn ends(self) -> [f64; 2] {
        match self {
            Piece::Disc([cx, _], r) => [cx - r, cx + r],
            Piece::Rect(lo, hi) => [lo[0], hi[0]],
        }
    }
}

/// The x of each point where the boundaries of `a` and `b` cross: two circles, or a circle and
/// a rectangle's side along x (a side along y is at one of the rectangle's ends).
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn crossings(a: Piece, b: Piece) -> Vec<f64> {
    match (a, b) {
        (Piece::Disc(c, r), Piece::Disc(e, s)) => {
            let (dx, dy) = (e[0] - c[0], e[1] - c[1]);
            let d = (dx * dx + dy * dy).sqrt();
            if d == 0.0 || d >= r + s || d <= (r - s).abs() {
                return Vec::new();
            }
            let along = (d * d + r * r - s * s) / (2.0 * d);
            let off = (r * r - along * along).sqrt();
            let x = c[0] + along * dx / d;
            vec![x - off * dy / d, x + off * dy / d]
        }
        (Piece::Disc(c, r), Piece::Rect(lo, hi)) | (Piece::Rect(lo, hi), Piece::Disc(c, r)) => {
            [lo[1], hi[1]]
                .into_iter()
                .filter_map(|y| {
                    let h = r * r - (y - c[1]) * (y - c[1]);
                    (h > 0.0).then(|| h.sqrt())
                })
                .flat_map(|h| [c[0] - h, c[0] + h])
                .collect()
        }
        (Piece::Rect(..), Piece::Rect(..)) => Vec::new(),
    }
}

/// The area of `outer` less the union of `holes`: the length of the section's chord along y,
/// integrated over x. The chord is its piece of `outer`'s chord less the union of the holes'
/// chords; between two x where pieces end or their boundaries cross it is a sum of square
/// roots of quadratics and constants, smooth, so [`integral`] takes each such stretch apart.
fn section_area(outer: Piece, holes: &[Piece]) -> f64 {
    let all: Vec<Piece> = std::iter::once(outer)
        .chain(holes.iter().copied())
        .collect();
    let [from, to] = outer.ends();
    let mut xs: Vec<f64> = vec![from, to];
    for (i, &a) in all.iter().enumerate() {
        xs.extend(a.ends());
        for &b in &all[i + 1..] {
            xs.extend(crossings(a, b));
        }
    }
    xs.retain(|&x| x >= from && x <= to);
    xs.sort_by(f64::total_cmp);
    xs.dedup();
    let length = |x: f64| {
        let Some([low, high]) = outer.chord(x) else {
            return 0.0;
        };
        let mut cut: Vec<[f64; 2]> = holes
            .iter()
            .filter_map(|h| h.chord(x))
            .map(|[l, h]| [l.max(low), h.min(high)])
            .filter(|[l, h]| h > l)
            .collect();
        cut.sort_by(|p, q| p[0].total_cmp(&q[0]));
        let (mut removed, mut reach) = (0.0, low);
        for [l, h] in cut {
            let l = l.max(reach);
            if h > l {
                removed += h - l;
                reach = h;
            }
        }
        high - low - removed
    };
    xs.windows(2).map(|w| integral(w[0], w[1], length)).sum()
}

/// solidcraft#34146's part with its second hole blind: a cylinder of radius 24, 20 high, less
/// the box 0 <= x <= 16, 2 <= y <= 13 and a hole of radius 5 about (-11, 7) through it, and a
/// hole of radius 6 about (18, 6) from a floor at z = 1.5 or 5 up through the top. That hole
/// breaks into the box and out of the side. The part is shelled `t` inward, open at the top.
/// The blind hole's inset crosses itself at its foot and is rebuilt with its seam. Then the
/// open face's copy came out with a wrong outline, as in #34146 with a through hole: the
/// pocket above the box and the first hole stayed solid without a message (10183.12 removed
/// at 3.5). The part is now refused there, since a point of that pocket that every correct
/// shell hollows is solid (`cavity::solid_where_hollow`); a later fix of #34146 may build it.
///
/// The blind floor's inset (z = floor - t) lies below the cavity's floor (z = t), so the
/// cavity is the one of a through hole: z from t up to the top, its section the disc of radius
/// 24 - t less the box grown by t and the holes' discs grown by t (`section_area`). The box
/// grows with sharp corners where its corners are in the material. Its corner (16, 2) lies in
/// the second hole, and the square the box grows into there lies inside that hole's disc grown
/// by t, so the box grows into the one rectangle. These volumes are the issue's, found by hand.
#[test]
fn a_round_part_with_a_blind_hole_beside_its_pocket_is_hollowed_whole_or_refused() {
    all_fixes();
    for (t, floor, by_hand) in [
        (3.2, 5.0, 12750.82),
        (3.5, 1.5, 11596.61),
        (3.5, 5.0, 11596.61),
        (4.5, 1.5, 8377.14),
    ] {
        let section = section_area(
            Piece::Disc([0.0, 0.0], 24.0 - t),
            &[
                Piece::Rect([-t, 2.0 - t], [16.0 + t, 13.0 + t]),
                Piece::Disc([-11.0, 7.0], 5.0 + t),
                Piece::Disc([18.0, 6.0], 6.0 + t),
            ],
        );
        let cavity = section * (20.0 - t);
        assert!((cavity - by_hand).abs() < 0.006, "wall {t}: {cavity}");
        let round = turned_cylinder([0.0; 3], 24.0, 20.0);
        let pocket = make_box([0.0, 2.0, -1.0], [16.0, 11.0, 22.0]).unwrap();
        let part = crate::boolean::boolean(round, pocket, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let b = drilled(
            part,
            &[([-11.0, 7.0], 5.0, -1.0), ([18.0, 6.0], 6.0, floor)],
        );
        let want = volume(&b) - cavity;
        let top = face(&b, &order(&b), |x| {
            (x.min.z - 20.0).abs() < 1e-6 && (x.max.z - 20.0).abs() < 1e-6
        });
        if shell(&b, &order(&b), &[top], -t).is_ok() {
            let v = volume(&b);
            assert!(rel(v, want) < 1e-9, "wall {t}, floor {floor}: {v} {want}");
            assert!(b.is_manifold_solid().unwrap(), "wall {t}, floor {floor}");
        }
    }
}

/// solidcraft#31610: the block |x| <= 30, |y| <= 20, 0 <= z <= 12, its upright edges rounded at
/// 8 and its bottom edge at `r`, with a step 15 wide and 8 deep cut into its front (y = -20)
/// down to z = `h` about each x of `steps`, shelled `t` inward, open at the top or closed. Where
/// t = h - r the ceiling under a step (z = h - t) is level with the top of the inset round
/// (z = r): the front wall's inset has no height left there, its outline runs back along its own
/// lower edge and falls into one piece on each side of the step. Those walls were refused as "not
/// a manifold solid", the walls just to either side built. Each body is shelled as it was made and
/// as read back from its record: read back, the closed shell's wall comes as a net on its plane.
///
/// Closed form, by z-slices: at z the part inset by t is the block's outline inset by s(z),
/// (60 - 2 s)(40 - 2 s) - (4 - pi)(8 - s)^2, with s = t from z = r up and
/// s = r - sqrt((r - t)^2 - (r - z)^2) on the round below, less 15 + 2 t by 8 + t - s(z) for each
/// step above z = h - t. The shell is that for t = 0 up to z = 12, less that for t up to the open
/// top or to z = 12 - t. On the round it is integrated over the angle a, z = r - (r - t) sin a.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_stepped_box_shells_where_the_ceiling_under_the_step_is_level_with_the_bottom_round() {
    all_fixes();
    let inset = |r: f64, h: f64, steps: f64, t: f64, top: f64| {
        let p = r - t;
        let outline = |s: f64| (60.0 - 2.0 * s) * (40.0 - 2.0 * s) - (4.0 - PI) * (8.0 - s).powi(2);
        let step = |s: f64| (15.0 + 2.0 * t) * (8.0 + t - s);
        let on_round = |from: f64, area: &dyn Fn(f64) -> f64| {
            let end = ((r - from) / p).clamp(0.0, 1.0).asin();
            integral(0.0, end, |a| area(r - p * a.cos()) * p * a.cos())
        };
        on_round(t, &outline) + outline(t) * (top - r)
            - steps * (on_round(h - t, &step) + step(t) * (top - r.max(h - t)))
    };
    let check = |r: f64, h: f64, steps: &[f64], t: f64, open: bool, reread: bool| {
        let what = format!("r {r}, h {h}, steps {steps:?}, t {t}, open {open}, reread {reread}");
        let b = make_box([-30.0, -20.0, 0.0], [60.0, 40.0, 12.0]).unwrap();
        let around = [(-1.0, -1.0), (-1.0, 1.0), (1.0, -1.0), (1.0, 1.0)];
        let upright = around.map(|(x, y)| edge_at(&b, [30.0 * x, 20.0 * y, 6.0]));
        blend(&b, Blend::Round, &upright, &[8.0], &[], Corners::Filled).unwrap();
        let d = 8.0 * 0.5_f64.sqrt();
        let mut rim: Vec<usize> = around
            .map(|(x, y)| edge_at(&b, [(22.0 + d) * x, (12.0 + d) * y, 0.0]))
            .to_vec();
        for p in [[0.0, -20.0], [0.0, 20.0], [-30.0, 0.0], [30.0, 0.0]] {
            rim.push(edge_at(&b, [p[0], p[1], 0.0]));
        }
        blend(&b, Blend::Round, &rim, &[r], &[], Corners::Filled).unwrap();
        let b = steps.iter().fold(b, |b, x| {
            let cut = make_box([x - 7.5, -24.0, h], [15.0, 12.0, 13.0 - h]).unwrap();
            crate::boolean::boolean(b, cut, crate::BooleanOp::Subtract)
                .unwrap()
                .unwrap()
        });
        let n = steps.iter().map(|_| 1.0).sum();
        let part = inset(r, h, n, 0.0, 12.0);
        assert!(rel(volume(&b), part) < 1e-9, "{what}: part {}", volume(&b));
        let b = if reread {
            Body::from_record(&b.to_record().unwrap().0, true)
                .unwrap()
                .0
        } else {
            b
        };
        let o = order(&b);
        let top = face(&b, &o, |bx| (bx.min().z - 12.0).abs() < 1e-9);
        let opened: &[usize] = if open { &[top] } else { &[] };
        shell(&b, &o, opened, -t).unwrap_or_else(|e| panic!("{what}: {e:?}"));
        b.check_solid().unwrap();
        let report = b.check(crate::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{what}: {}", report.text);
        let want = part - inset(r, h, n, t, if open { 12.0 } else { 12.0 - t });
        let got = volume(&b);
        assert!(rel(got, want) < 1e-8, "{what}: {got} vs {want}");
    };
    for open in [true, false] {
        for reread in [true, false] {
            for (r, h) in [(5.0, 6.0), (4.5, 6.0), (4.0, 6.0), (5.0, 7.0)] {
                for t in [h - r - 0.01, h - r, h - r + 0.005] {
                    check(r, h, &[0.0], t, open, reread);
                }
            }
            // two steps at one level pinch the wall twice: three pieces
            check(5.0, 6.0, &[-12.0, 11.0], 1.0, open, reread);
        }
    }
}

/// The box 0 <= x <= 20, 0 <= y <= 10, 0 <= z <= 10, its top split at x = 10 into two faces on
/// one plane, shelled 1 inward open at the left half. The right half is the open face's
/// neighbour on its plane, its normal the open face's, and its edge with the front face lies
/// on that plane: the overhang check's shape, but with no round and no feature standing on the
/// top, so it is not refused as an overhang (the right half has no vertex off the top's plane).
///
/// Closed form: the box, 20 10 10, less the cavity, the inset walls 1 <= x <= 19, 1 <= y <= 9
/// from z = 1, up to the opening at z = 10 under the left half (1 <= x <= 10), 9 8 9, and up to
/// the right half's inset at z = 9 under it (10 <= x <= 19), 9 8 8: 2000 - 648 - 576 = 776.
#[test]
fn a_box_whose_open_top_is_split_from_its_other_half_on_one_plane_is_no_overhang() {
    all_fixes();
    let whole = make_box([0.0, 0.0, 0.0], [20.0, 10.0, 10.0]).unwrap();
    let o = order(&whole);
    let top = face(&whole, &o, |bx| (bx.min().z - 10.0).abs() < 1e-9);
    let x10 = crate::split::Tool {
        surface: solidcore_record::brep::Surface::Plane {
            origin: [10.0, 0.0, 0.0],
            u_axis: [0.0, 1.0, 0.0],
            v_axis: [0.0, 0.0, 1.0],
        },
        domain: [[-5.0, 15.0], [-5.0, 15.0]],
    };
    let (b, made) = crate::split::split_faces(&whole, &o, &[top], &[x10])
        .unwrap()
        .unwrap();
    assert!(!made.is_empty(), "the top is split");
    let o = order(&b);
    let left = face(&b, &o, |bx| {
        (bx.min().z - 10.0).abs() < 1e-9 && (bx.max().x - 10.0).abs() < 1e-9
    });
    let r = shell(&b, &o, &[left], -1.0);
    if let Err(Error::OffsetRefused {
        why: crate::OffsetRefusal::FeatureOverhangsOpening { at },
        ..
    }) = &r
    {
        panic!("refused as an overhang at {at:?}");
    }
    r.unwrap_or_else(|e| panic!("{e:?}"));
    let got = volume(&b);
    assert!(rel(got, 776.0) < 1e-9, "{got} vs 776");
}

/// solidcraft#29345: a closed fit-point spline (~2.4 m across) extruded 1000 mm, its top rim
/// rounded by a closed-form plane-and-wall fillet of radius 90 or 120 mm, and hollowed by a
/// closed shell whose wall (77 or 85 mm) is near the fillet radius. On the closed-form fillet
/// net the plane row's first and last control points differed by 2 ulps (~4.5e-13 mm), so
/// `sheets::seam_meets` (which checked bit-equality `first == last`) left the offset seam
/// unclosed; the resulting ~1.8e-12 mm overshoot across the seam was then flagged by
/// `SmBSplineSurface::Test #5 Bad NonMonotonic CPts` as a 180-degree reversal.
#[test]
fn a_closed_shell_of_a_filleted_spline_extrusion_near_the_fillet_radius_builds() {
    all_fixes();
    let pts: [[f64; 4]; 25] = [
        [1200.0, 0.0, 0.0, 1.0],
        [1227.015841517122, 213.884740219935, 0.0, 1.0],
        [1090.4900939101392, 475.21786197926656, 0.0, 1.0],
        [909.0, 606.0, 0.0, 1.0],
        [661.6703136081389, 784.2262848921146, 0.0, 1.0],
        [330.8351568040695, 720.0, 0.0, 1.0],
        [0.0, 720.0, 0.0, 1.0],
        [-330.83515680406947, 720.0, 0.0, 1.0],
        [-661.6703136081389, 784.2262848921146, 0.0, 1.0],
        [-909.0, 606.0, 0.0, 1.0],
        [-1090.4900939101392, 475.21786197926656, 0.0, 1.0],
        [-1227.0158415171222, 213.88474021993497, 0.0, 1.0],
        [-1200.0, 0.0, 0.0, 1.0],
        [-1173.1737301009755, -212.38389945344682, 0.0, 1.0],
        [-985.0929787619214, -377.982976762981, 0.0, 1.0],
        [-789.0, -526.0, 0.0, 1.0],
        [-534.9645129556301, -717.7538140645332, 0.0, 1.0],
        [-267.48225647781504, -880.0, 0.0, 1.0],
        [0.0, -880.0, 0.0, 1.0],
        [267.48225647781504, -880.0, 0.0, 1.0],
        [534.9645129556301, -717.7538140645332, 0.0, 1.0],
        [789.0, -526.0, 0.0, 1.0],
        [985.0929787619214, -377.982976762981, 0.0, 1.0],
        [1173.1737301009755, -212.3838994534468, 0.0, 1.0],
        [1200.0, 0.0, 0.0, 1.0],
    ];
    let distinct = [
        0.0,
        1.0,
        2.3627723754130674,
        3.725544750826135,
        4.725544750826135,
        5.718527696851434,
        7.004922079317076,
        8.291316461782719,
        9.284299407808017,
    ];
    let mults = [4usize, 3, 3, 3, 3, 3, 3, 3, 4];
    let knots: Vec<f64> = distinct
        .iter()
        .zip(mults)
        .flat_map(|(&x, m)| std::iter::repeat_n(x, m))
        .collect();
    let profile = vec![crate::sweep::Curve::Nurbs {
        degree: 3,
        points: pts.to_vec(),
        knots,
    }];
    let b = crate::sweep::extrude(
        &profile,
        [0.0, 0.0, 1.0],
        1000.0,
        0.0,
        crate::sweep::DraftCorner::default(),
        true,
    )
    .unwrap();
    let edge = edge_at(&b, [0.0, -880.0, 1000.0]);
    blend(&b, Blend::Round, &[edge], &[90.0], &[], Corners::Filled).unwrap();
    let o = order(&b);
    shell(&b, &o, &[], -77.0).unwrap_or_else(|e| panic!("radius=90, wall=77: {e:?}"));
    b.check_solid().unwrap();
    let report = b.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "radius=90, wall=77: {}", report.text);
    let got = volume(&b);
    let want_vol = 853_398_249.80;
    assert!(
        rel(got, want_vol) < 1e-5,
        "radius=90, wall=77: got {got}, want {want_vol}"
    );
}

/// solidcraft#29336: a sphere of radius 500 cut flat 0.00025 below its pole (leaving a flat
/// disc of radius 0.5), with a cylindrical notch of radius 0.06 cut 0.5 down into the rim at
/// (0.4964018603218457, 0.0598759597332938), shelled inward open at the flat. At the rim the
/// sphere is within 0.06 degrees of tangent to the flat, and the notch's edge with the sphere
/// dips below the flat by only ~6.4e-5 (within edge tolerance). Previously `overhang_on_opening`
/// mistook the notch wall for a feature standing on the open face, even though the notch extends
/// below the open face (`edge_inward` opposes the flat's outward normal).
///
/// Closed form without the notch (upper/lower sanity bracket): a spherical shell of outer radius
/// R = 500 and inner radius R - t minus the flat opening of radius 0.5 and depth t gives
/// `4/3 pi (R^3 - (R - t)^3) - pi * 0.25 * t` (~157063.888 for t = 0.05, ~62829.327 for t = 0.02);
/// the thickened notch wall adds a small positive contribution (~0.012 for t = 0.05, ~0.002 for
/// t = 0.02).
#[test]
fn a_notch_on_the_rim_of_a_small_flat_on_a_sphere_shells_instead_of_refusing_as_overhang() {
    all_fixes();
    for (cx, cy, t) in [
        (0.496_401_860_321_845_7, 0.059_875_959_733_293_8, 0.05),
        (-0.496_401_860_321_845_7, 0.059_875_959_733_293_8, 0.05),
        (0.496_401_860_321_845_7, 0.059_875_959_733_293_8, 0.02),
    ] {
        let sphere = make_sphere([0.0; 3], 500.0).unwrap();
        let cap_cut = make_box([-501.0, -501.0, 499.999_75], [1002.0, 1002.0, 500.0]).unwrap();
        let b = crate::boolean::boolean(sphere, cap_cut, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let notch = turned_cylinder([cx, cy, 499.499_75], 0.06, 0.5);
        let b = crate::boolean::boolean(b, notch, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let o = order(&b);
        let flat = face(&b, &o, |bx| {
            (bx.min().z - 499.999_75).abs() < 1e-6 && (bx.max().z - 499.999_75).abs() < 1e-6
        });
        shell(&b, &o, &[flat], -t).unwrap_or_else(|e| panic!("({cx}, {cy}), t={t}: {e:?}"));
        b.check_solid().unwrap();
        let report = b.check(crate::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "({cx}, {cy}), t={t}: {}", report.text);
        let r_out: f64 = 500.0;
        let r_in = r_out - t;
        let base = 4.0 / 3.0 * PI * (r_out * r_out * r_out - r_in * r_in * r_in) - PI * 0.25 * t;
        let got = volume(&b);
        assert!(
            got > base && got < base + 0.05,
            "({cx}, {cy}), t={t}: got {got}, expected just above {base}"
        );
    }
}

/// solidcraft#17882 (seed 12's shape): the box 0 <= x <= 24, |y| <= 7, 0 <= z <= 11, its top edge
/// at y = 7 rounded 3, joined to the boss of radius 4 about x = 6, y = 0 from z = 10.5 to 19.5,
/// which touches the round's tangent edge y = 4 on the top at one point, shelled 1 inward open at
/// the top (z = 11). It was refused with status 1001 before 0.52.
///
/// Closed form: the part is the box 24 * 14 * 11 less the round, 24 (1 - pi/4) 3^2, plus the boss
/// above the top, pi 4^2 8.5 (below it the boss is inside the box). The cavity is the box's,
/// 22 long in x (1 <= x <= 23), its section |y| <= 6, 1 <= z <= 11 less the round's corner
/// (3 * 2 - pi 2^2 / 4, as above), and the boss's, the cylinder of radius 3 from the open top to
/// 1 under the boss's top, pi 3^2 7.5. SolidCraft 0.52.0's CLI and main's give 1287.730061686.
#[test]
fn a_boss_touching_a_rounds_edge_on_the_open_face_shells_to_its_closed_form() {
    all_fixes();
    let b = make_box([0.0, -7.0, 0.0], [24.0, 14.0, 11.0]).unwrap();
    let edge = edge_at(&b, [12.0, 7.0, 11.0]);
    blend(&b, Blend::Round, &[edge], &[3.0], &[], Corners::Filled).unwrap();
    let boss = turned_cylinder([6.0, 0.0, 10.5], 4.0, 9.0);
    let b = crate::boolean::boolean(b, boss, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    let part = 24.0 * 14.0 * 11.0 - 24.0 * (1.0 - PI / 4.0) * 9.0 + PI * 16.0 * 8.5;
    assert!(rel(volume(&b), part) < 1e-9, "part {}", volume(&b));
    let cavity = 22.0 * (12.0 * 10.0 - (6.0 - PI)) + PI * 9.0 * 7.5;
    let o = order(&b);
    let top = face(&b, &o, |bx| {
        (bx.min().z - 11.0).abs() < 1e-9 && (bx.max().z - 11.0).abs() < 1e-9
    });
    shells_to(&b, &[top], 1.0, part - cavity, "boss r 4 on round r 3");
}

/// solidcraft#22791 (stress corpus S4981, S6660, S2241, S1020, ...): a 4.8 pad on the top of a
/// 60 x 40 x 25 block, turned 45 degrees with its +X corner on the top's +X edge, or 0.00001
/// or 0.00002 inside it, or 0.00001 past it. The join merges the corner into the edge, which it
/// splits there, and the top's one loop runs along the edge to that vertex, round the pad's
/// footprint and on along the edge: it passes through the vertex twice. One offset vertex
/// cannot stand for it: the edge's two pieces' offsets meet at (30 - t, 0), the footprint's at
/// the corner of the pad's inset, (30 - sqrt 2 t, 0). The offset now builds from a working copy
/// where the loop is cut in two there and the vertex split in one per fan of faces.
///
/// Closed form, wall t: the block and pad, 60000 + 4.8^3, less the block's void,
/// (60 - 2t)(40 - 2t)(25 - 2t) (25 - t high, open at the bottom), less the pad's, a
/// (4.8 - 2t) square column 4.8 high from the block's void to t under the pad's top (its corner
/// nearest the edge, 30 - sqrt 2 t, inside the void's side, 30 - t). A wall of 3, more than half
/// the pad, leaves it solid (`thin_features`). The corner past the edge adds a sliver of
/// 4.8 x 1e-10, below the bound. For the issue's script (wall 1): 9380.960.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_pads_corner_on_its_faces_edge_shells_to_its_closed_form() {
    all_fixes();
    let h = 2.4 * 2f64.sqrt();
    let cases: [(f64, &[(f64, bool)]); 4] = [
        (
            0.0,
            &[(1.0, false), (1.92, false), (3.0, false), (1.0, true)],
        ),
        (1e-5, &[(1.0, false), (1.92, false), (1.0, true)]),
        (2e-5, &[(1.0, false), (3.0, false), (1.0, true)]),
        (-1e-5, &[(1.0, false), (1.92, false), (1.0, true)]),
    ];
    for (gap, walls) in cases {
        for &(t, open_bottom) in walls {
            let base = make_box([-30.0, -20.0, 0.0], [60.0, 40.0, 25.0]).unwrap();
            let pad = turned_pad(30.0 - h - gap, 0.0, 25.0, 4.8);
            let b = crate::boolean::boolean(base, pad, crate::BooleanOp::Union)
                .unwrap()
                .unwrap();
            assert!(b.outline_touch().unwrap().is_some(), "gap {gap}: no pinch");
            let o = order(&b);
            let open = if open_bottom {
                vec![face(&b, &o, |bx| {
                    bx.min().z.abs() < 1e-9 && bx.max().z.abs() < 1e-9
                })]
            } else {
                Vec::new()
            };
            let high = if open_bottom {
                25.0 - t
            } else {
                25.0 - 2.0 * t
            };
            let inner = (4.8_f64 - 2.0 * t).max(0.0);
            let want = 60000.0 + det::powi(4.8_f64, 3)
                - (60.0 - 2.0 * t) * (40.0 - 2.0 * t) * high
                - inner * inner * 4.8;
            shells_to(&b, &open, t, want, &format!("pad {gap} from the edge"));
        }
    }
}

/// A 3 x 4 peg (stress corpus S0085) with a 0.36 pad turned 45 degrees on its top, its +X corner
/// on the rim, or 0.00001 inside it, where the rim's circle has its one vertex (#18568's
/// case): the top's loop runs round the rim from that vertex and round the footprint from it
/// again. Shelled closed by 0.05: the peg pi 1.5^2 4 and the pad 0.36^3, less the void
/// pi 1.45^2 3.9 and the pad's 0.26 square column 0.36 high (its far corner at radius
/// 1.5 - 0.18 sqrt 2 + 0.13 sqrt 2 < 1.45).
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_pads_corner_on_a_cylinders_rim_shells_to_its_closed_form() {
    all_fixes();
    for gap in [0.0, 1e-5] {
        let base = make_cylinder([0.0; 3], 1.5, 4.0).unwrap();
        let pad = turned_pad(1.5 - 0.18 * 2f64.sqrt() - gap, 0.0, 4.0, 0.36);
        let b = crate::boolean::boolean(base, pad, crate::BooleanOp::Union)
            .unwrap()
            .unwrap();
        let t = 0.05;
        let want = PI * 2.25 * 4.0 + det::powi(0.36_f64, 3)
            - PI * det::powi(1.45_f64, 2) * 3.9
            - det::powi(0.26_f64, 2) * 0.36;
        shells_to(&b, &[], t, want, &format!("peg pad {gap} from the rim"));
    }
}

/// A 4.8 hole 10 deep in the 60 x 40 x 25 block's top, 0.00001 from its +X side (stress corpus
/// S1948, S9699): the join merges the hole's circle into the top's edge, so the top's loop
/// passes through that vertex twice. Shelled closed by 1: the block less the hole,
/// 60000 - pi 2.4^2 10, less the void, 58 x 38 x 23 less the hole grown by 1 (r 3.4, from
/// z = 14 to the void's top, 24) where it lies inside the void, x < 29: its disc less the
/// segment past a chord 1.4 + 0.00001 from its centre.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_hole_by_its_faces_edge_shells_to_its_closed_form() {
    all_fixes();
    let gap = 1e-5;
    let base = make_box([-30.0, -20.0, 0.0], [60.0, 40.0, 25.0]).unwrap();
    let hole = make_cylinder([27.6 - gap, 0.0, 15.0], 2.4, 10.0).unwrap();
    let b = crate::boolean::boolean(base, hole, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    assert!(b.outline_touch().unwrap().is_some());
    let cavity = 58.0 * 38.0 * 23.0 - (PI * 3.4 * 3.4 - disc_segment(3.4, 1.4 + gap)) * 10.0;
    let want = 60000.0 - PI * 2.4 * 2.4 * 10.0 - cavity;
    shells_to(&b, &[], 1.0, want, "hole 0.00001 from the edge");
}

/// The ball of radius 5 about the origin less the cylinder of radius 3 along z (a napkin ring),
/// grown by `distance` with rounded convex edges and merged, as SolidCraft #23493 calls it.
fn grown_napkin_ring(distance: f64) -> (Body, [usize; 3], crate::Result<()>) {
    use solidcore::offset::offset_executive::p2::{offset_brep_simple, OffsetOptions};
    let ball = make_sphere([0.0; 3], 5.0).unwrap();
    let hole = make_cylinder([0.0, 0.0, -6.0], 3.0, 12.0).unwrap();
    let ring = crate::boolean::boolean(ball, hole, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let counts = ring.counts().unwrap();
    let grown = session::with_body("SmApiOffsetBrepFull", &ring, |k, b| {
        let expect = crate::body::Expect::of(k, b)?;
        let options = OffsetOptions {
            distance,
            extend_convex_edges: false,
            merge_results: true,
        };
        match offset_brep_simple(k, b, options) {
            Ok(made) => Ok(crate::body::finish(k, made, expect)?.map(|r| *b = r)),
            Err(e) => Ok(Err(super::status(e, &super::in_list(b)))),
        }
    })
    .and_then(|r| r);
    (ring, counts, grown)
}

/// The largest tolerance of `b`'s faces, edges and vertices: how far each of its faces and
/// edges may lie from where its geometry puts it.
fn largest_tolerance(b: &Body) -> f64 {
    use solidcore::topology::{edge, face, vertex};
    let all = session::read_body("tolerances", b, |_, b| {
        let mut out = Vec::new();
        for &f in b.face_list() {
            out.push(face::p2::tolerance(b, f)?);
        }
        for &e in b.edge_list() {
            out.push(edge::tolerance(b, e)?);
        }
        for &v in b.vertex_list() {
            out.push(vertex::tolerance(b, v)?);
        }
        Ok(out)
    })
    .unwrap();
    all.into_iter().fold(b.tolerance().unwrap(), f64::max)
}

/// SolidCraft #23493 (B1): the napkin ring grown by 1. Its rims are the circles of radius 3 at
/// z = +-4, and the tube of radius 1 about each is part of a ring torus (1 < 3), which cannot
/// fold, so the offset builds. The ring is revolved about z, and a point's nearest point of it
/// lies in its own meridian half-plane, so the grown ring is the solid revolved from the
/// meridian section S = {r >= 3, r^2 + z^2 <= 25} grown by the disc of radius 1: S, the band
/// 2 <= r <= 3 along the hole, the band 5 <= rho <= 6 along the ball (rho^2 = r^2 + z^2,
/// |z| <= rho 4/5), and at each rim (3, +-4) the sector of the unit disc between the two
/// outward normals (-1, 0) and (3, +-4) / 5, the angle pi - t0 with t0 = atan(4 / 3). By Pappus
/// the volume is 2 pi M, M the section's first moment about the axis: 128/3 (S) + 20 (hole
/// band, 8 (3^2 - 2^2) / 2) + 728/15 (ball band, (6^3 - 5^3) / 3 2 sin t0) + 2 (3/2 (pi - t0) -
/// 4/15) (sectors) = 332/3 + 3 (pi - t0). Each face's area is 2 pi times its meridian arc's
/// first moment:
/// - the ball's, the sphere of radius 6 for |z| <= 4.8: 2 pi 6 9.6;
/// - the hole's, the cylinder of radius 2 for |z| <= 4: 2 pi 2 8;
/// - each rim's tube, the arc of radius 1 about (3, +-4) from (2, +-4) to (3.6, +-4.8):
///   2 pi (3 (pi - t0) - 4/5).
///
/// Each area is measured within its relative accuracy, and each face lies within `e`, the
/// body's largest tolerance, of its exact surface, so to first order in `e` its area is within
/// `e (L + |2H| A)`: `L` the length of its boundary between two faces (a seam moves both sides
/// alike), `|2H|` a bound of twice its mean curvature (1/3 on the sphere of radius 6, 1/2 on
/// the cylinder of radius 2, 1 + 1/2 on a tube, whose principal curvatures are 1 and
/// cos(phi) / (3 + cos(phi)), at most 1/2 in size). The volume is within `e` times the area.
///
/// Topology: each face of the ring (the sphere's and the cylinder's, each with its seam) is
/// moved onto its offset, and each rim gets a tube between them, also with its seam: 4 faces,
/// 8 edges (the 4 circles between the faces and the 4 seams) and 4 vertices (one on each
/// circle, where the seams meet it); V - E + F = 0, as for any closed surface of genus 1.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_napkin_ring_grows_by_its_rims_ring_tori() {
    all_fixes();
    let (grown, ring_counts, made) = grown_napkin_ring(1.0);
    made.unwrap();
    assert_eq!(ring_counts, [2, 4, 2]);
    assert_eq!(grown.counts().unwrap(), [4, 8, 4]);
    assert!(grown.is_manifold_solid().unwrap());
    assert_eq!(grown.solid_count().unwrap(), 1);
    grown.check_solid().unwrap();
    let report = grown.check(crate::CheckLevel::All).unwrap();
    assert_eq!(report.failures, 0, "{}", report.text);
    let e = largest_tolerance(&grown);
    let turn = PI - det::atan2(4.0, 3.0);
    let tube = 2.0 * PI * (3.0 * turn - 0.8);
    let (wide, narrow) = (2.0 * PI * 3.6, 2.0 * PI * 2.0);
    let o = order(&grown);
    // each face by its box: the sphere reaches r = 6, the cylinder stays within r = 2 and
    // |z| = 4, each tube between z = 4 and 5 on its side
    let near = |a: f64, b: f64| (a - b).abs() < 1e-3;
    let faces: [(&str, usize, f64, f64, f64); 4] = [
        (
            "sphere",
            face(&grown, &o, |bx| near(bx.max().x, 6.0)),
            2.0 * PI * 6.0 * 9.6,
            2.0 * wide,
            1.0 / 3.0,
        ),
        (
            "cylinder",
            face(&grown, &o, |bx| {
                near(bx.max().x, 2.0) && near(bx.max().z, 4.0)
            }),
            2.0 * PI * 2.0 * 8.0,
            2.0 * narrow,
            0.5,
        ),
        (
            "upper tube",
            face(&grown, &o, |bx| {
                near(bx.min().z, 4.0) && near(bx.max().z, 5.0)
            }),
            tube,
            wide + narrow,
            1.5,
        ),
        (
            "lower tube",
            face(&grown, &o, |bx| {
                near(bx.min().z, -5.0) && near(bx.max().z, -4.0)
            }),
            tube,
            wide + narrow,
            1.5,
        ),
    ];
    let mut seen: Vec<usize> = faces.iter().map(|f| f.1).collect();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), 4, "four different faces");
    let mut want_area = 0.0;
    for (name, at, want, boundary, curved) in faces {
        let measured = grown.face_area(&o, at, 1e-8).unwrap();
        let bound = 1e-8 * want + e * (boundary + curved * want);
        assert!(
            (measured - want).abs() <= bound,
            "{name}: {measured} vs {want} within {bound} (e {e})"
        );
        want_area += want;
    }
    let want_volume = 2.0 * PI * (332.0 / 3.0 + 3.0 * turn);
    let measured = volume(&grown);
    let bound = 1e-8 * want_volume + e * want_area;
    assert!(
        (measured - want_volume).abs() <= bound,
        "volume {measured} vs {want_volume} within {bound} (e {e})"
    );
}

/// The certificate itself on the napkin ring's rims (#23493): the tube of radius `d` faces the
/// arc of normals from the hole's, toward the axis, to the ball's, and the rim's curvature
/// vector points at the axis with length 1/3, so `max u . k` over the arc is 1/3: the tube is
/// regular below `d = 3` and folds past it. At 2.9 it is proved regular from `d |k| < 1` alone;
/// at 3.5 it folds, so it is never proved regular (whether the loose normals let the fold be
/// proved or leave it not certified).
#[test]
fn the_napkin_rings_rim_tubes_are_regular_short_of_its_radius_only() {
    use solidcore::query::tangent_edge::{tube_regularity, TubeRegularity};
    use solidcore::topology::edgeuse::p1 as eu1;
    all_fixes();
    let ball = make_sphere([0.0; 3], 5.0).unwrap();
    let hole = make_cylinder([0.0, 0.0, -6.0], 3.0, 12.0).unwrap();
    let ring = crate::boolean::boolean(ball, hole, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    for (d, regular) in [(2.9, true), (3.5, false)] {
        let verdicts = session::with_body("tube_regularity", &ring, |k, b| {
            let mut out = Vec::new();
            for e in b.edge_list().to_vec() {
                let Some(eu) = eu1::primary_edgeuse(b, e)? else {
                    continue;
                };
                let Some(other) = eu1::radial(b, eu)? else {
                    continue;
                };
                // a rim is between the two faces; a seam has one face on both sides
                if eu1::face(b, eu)? != eu1::face(b, other)? {
                    out.push(tube_regularity(k, b, eu, d, true)?);
                }
            }
            Ok(Some(out))
        })
        .unwrap()
        .unwrap();
        assert_eq!(verdicts.len(), 2, "the two rims");
        for v in verdicts {
            assert_eq!(v == TubeRegularity::Regular, regular, "d {d}: {v:?}");
        }
    }
}

/// SolidCraft's cylinder from `base` up `height` along +Z: its circle from 0.6131 rad round
/// from +X (`SEAM_ANGLE`) swept and capped, as `solid.cylinder` extrudes it.
fn seamed_cylinder(base: [f64; 3], radius: f64, height: f64) -> Body {
    crate::sweep::extrude(
        &[crate::sweep::Curve::Arc {
            center: base,
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius,
            start: 0.6131,
            end: 0.6131 + 2.0 * PI,
        }],
        [0.0, 0.0, 1.0],
        height,
        0.0,
        crate::sweep::DraftCorner::Curvature,
        true,
    )
    .unwrap()
}

/// #18277's script as SolidCraft runs it: a cylinder r 1, 3 high, its top rim rounded r 0.1,
/// a hole r 0.12 at x 0.85 from z 2 up to the top (its side from rho 0.73 to 0.97, into the
/// round, whose contact circle is rho 0.9), the top moved up 0.8. Both cylinders start their
/// circles at 0.6131 rad, so the round's seam stays in it, away from the hole, and splits
/// each of its contact lines into two edges; the face move refused that as a contact line
/// "in pieces". The result is the part modelled 0.8 taller: the rounded cylinder 3.8 high
/// (Pappus: the r x r square at the rim, its centroid at R - r/2, less the quarter disc, its
/// centroid at R - r + 4r/(3 pi)) less the hole, 1.8 deep, but where the round dips under
/// the top: the integral over rho in [0.9, 0.97] of (r - sqrt(r^2 - (rho - 0.9)^2)) times the
/// hole's angular width 2 acos((rho^2 + c^2 - h^2) / (2 c rho)) times rho.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle and face picks, not ops geometry
fn a_small_hole_into_a_rim_round_off_its_seam_follows_the_top_up() {
    all_fixes();
    let (big, r, c, h) = (1.0_f64, 0.1_f64, 0.85_f64, 0.12_f64);
    let gap = integral(big - r, c + h, |rho| {
        let dip = r - (r * r - det::powi(rho - (big - r), 2)).max(0.0).sqrt();
        let width =
            2.0 * det::acos(((rho * rho + c * c - h * h) / (2.0 * c * rho)).clamp(-1.0, 1.0));
        dip * width * rho
    });
    let rounded = PI * big * big * 3.8
        - 2.0
            * PI
            * (r * r * (big - r / 2.0) - (PI * r * r / 4.0) * (big - r + 4.0 * r / (3.0 * PI)));
    let want = rounded - (PI * h * h * 1.8 - gap);
    assert!(
        rel(want, 11.843_512_207_825_7) < 1e-12,
        "the closed form {want}"
    );

    let part = seamed_cylinder([0.0; 3], big, 3.0);
    let rim = edge_at(&part, [0.0, big, 3.0]);
    blend(&part, Blend::Round, &[rim], &[r], &[], Corners::Filled).unwrap();
    let hole = seamed_cylinder([c, 0.0, 2.0], h, 1.0);
    let body = crate::boolean::boolean(part, hole, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let o = order(&body);
    let top = face(&body, &o, |bx| {
        (bx.min().z - 3.0).abs() < 1e-9 && (bx.max().z - 3.0).abs() < 1e-9
    });
    offset_faces(&body, &o, &[top], 0.8).unwrap_or_else(|e| panic!("the top moves up: {e}"));
    let report = body.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert!(body.is_manifold_solid().unwrap());
    let got = volume(&body);
    assert!(rel(got, want) < 1e-9, "volume {got:.13}, want {want:.13}");
}

/// #24675 (stress-corpus S0389): a frustum r 2 to 1, 3 high, its top rim rounded r 0.1, a hole
/// r 0.12 from z 2 up to the top at x = c, the top moved up 0.8. The cone's wall narrows to
/// r 0.7333 at z 3.8, inside the hole (from rho c - 0.12): the hole's rim and the top's outer
/// rim cross. The result is the part modelled 0.8 taller: the rounded frustum 3.8 high less
/// the hole's column from z 2 up through it, slice by slice: A(z) = pi R(z)^2 - lens(R(z)),
/// R the section's radius (the cone's 2 - z/3 up to where the round leaves it, then the round's
/// circle about its centre, at radius 2 - 3.7/3 - 0.1 sqrt(10)/3), the lens the hole's part of
/// that disc. Each row's closed form agrees with the same integral taken at 30 digits (mpmath)
/// to 1e-12. At c = 0.50 the hole stays clear of the round and the move builds as before.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle and face picks, not ops geometry
fn a_hole_the_narrowing_cone_passes_through_is_drilled_up_to_the_moved_top() {
    all_fixes();
    let (top, r, h) = (3.8_f64, 0.1_f64, 0.12_f64);
    let k = (10.0_f64 / 9.0).sqrt();
    let zc = top - r;
    let rc = 2.0 - zc / 3.0 - r * k;
    let zt = zc + r / (3.0 * k);
    let radius = |z: f64| {
        if z <= zt {
            2.0 - z / 3.0
        } else {
            rc + (r * r - (z - zc) * (z - zc)).max(0.0).sqrt()
        }
    };
    // the height where the section's radius is `want`, on the cone or on the round
    let at_radius = |want: f64| {
        if want >= radius(zt) {
            3.0 * (2.0 - want)
        } else {
            zc + (r * r - (want - rc) * (want - rc)).max(0.0).sqrt()
        }
    };
    let rounded = PI / 3.0 * zt * (4.0 + 2.0 * radius(zt) + radius(zt) * radius(zt))
        + integral(zt, top, |z| PI * radius(z) * radius(z));
    for (c, hand) in [
        (0.85_f64, 23.824_138_550_213_3),
        (0.8799, 23.828_159_087_458),
        (0.50, 23.807_989_678_072),
    ] {
        let lens = |big: f64| {
            if big >= c + h {
                return PI * h * h;
            }
            if big <= c - h {
                return 0.0;
            }
            let al = det::acos(((c * c + big * big - h * h) / (2.0 * c * big)).clamp(-1.0, 1.0));
            let be = det::acos(((c * c + h * h - big * big) / (2.0 * c * h)).clamp(-1.0, 1.0));
            big * big * (al - det::sin(al) * det::cos(al))
                + h * h * (be - det::sin(be) * det::cos(be))
        };
        let mut cuts = vec![2.0, zt, top];
        for want in [c + h, c - h] {
            let z = at_radius(want);
            if z > 2.0 && z < top {
                cuts.push(z);
            }
        }
        cuts.sort_by(f64::total_cmp);
        let hole: f64 = cuts
            .windows(2)
            .map(|w| integral(w[0], w[1], |z| lens(radius(z))))
            .sum();
        let want = rounded - hole;
        assert!(
            rel(want, hand) < 1e-12,
            "c {c}: the closed form {want}, by hand {hand}"
        );

        let part = crate::make_cone([0.0; 3], 2.0, 1.0, 3.0).unwrap();
        let rim = edge_at(&part, [0.0, 1.0, 3.0]);
        blend(&part, Blend::Round, &[rim], &[r], &[], Corners::Filled).unwrap();
        let drill = seamed_cylinder([c, 0.0, 2.0], h, 1.0);
        let body = crate::boolean::boolean(part, drill, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let o = order(&body);
        let face_top = face(&body, &o, |bx| {
            (bx.min().z - 3.0).abs() < 1e-9 && (bx.max().z - 3.0).abs() < 1e-9
        });
        offset_faces(&body, &o, &[face_top], 0.8)
            .unwrap_or_else(|e| panic!("c {c}: the top moves up: {e}"));
        let report = body.check(crate::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "c {c}: {}", report.text);
        assert!(body.is_manifold_solid().unwrap(), "c {c}");
        let got = volume(&body);
        assert!(
            rel(got, want) < 1e-9,
            "c {c}: volume {got:.13}, want {want:.13}"
        );
    }
}

/// #24675: the body the app hands the kernel for the issue's script at x = 0.85
/// (`data/issue_24675_cone_hole_from_the_app.smb`: the frustum, its round and the hole, as the
/// app's commands make them). Its hole's mouth runs through the round, and once the round is
/// taken off, the cap that fills the hole is fitted 1.7e-7 off the top's plane. Given that
/// plane, the cap runs into the top, and the top moves up 0.8 with the hole drilled again. The
/// volume is the closed form of the test above at c = 0.85.
#[test]
#[allow(clippy::disallowed_methods)] // a face pick, not ops geometry
fn the_apps_frustum_with_a_hole_through_its_round_moves_its_top_up() {
    all_fixes();
    let body = Body::from_smb(
        include_bytes!("../../tests/data/issue_24675_cone_hole_from_the_app.smb").to_vec(),
        false,
    )
    .unwrap();
    let o = order(&body);
    let top = face(&body, &o, |bx| {
        (bx.min().z - 3.0).abs() < 1e-9 && (bx.max().z - 3.0).abs() < 1e-9
    });
    offset_faces(&body, &o, &[top], 0.8).unwrap_or_else(|e| panic!("the top moves up: {e}"));
    let report = body.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert!(body.is_manifold_solid().unwrap());
    let (got, want) = (volume(&body), 23.824_138_550_213_3);
    assert!(rel(got, want) < 1e-9, "volume {got:.13}, want {want:.13}");
}

/// #26774: the body the app hands the kernel for the issue's script
/// (`data/issue_26774_plate_with_touching_bosses_from_the_app.smb`: a closed spline outline
/// extruded 1, and two R0.24 x 0.48 bosses on its top whose sides come within 1e-5 of each
/// other, so the top's inner loop runs round both and passes twice through the point between
/// them). As the app hands it over, ten of its edge uses have no UV trim curve, among them all
/// of that inner loop's. Its side drafted 3 degrees about the bottom, leaning in: the section of
/// the plate at height z is the outline moved in by d = z tan 3 degrees, so the plate is
/// A0 h - L t h^2 / 2 + pi t^2 h^3 / 3 (the closed form of #22809's test above), A0 and L read
/// off the undrafted body less its bosses (their volume 2 pi r^2 hb, their sides 4 pi r hb of
/// its area; each boss's top makes up for the hole it leaves in the plate's top), and the
/// bosses stand as they were. It was refused: the body built failed its check.
#[test]
#[allow(clippy::disallowed_methods)] // a face pick, not ops geometry
fn the_apps_spline_plate_with_touching_bosses_drafts_its_side() {
    all_fixes();
    let read = || {
        Body::from_smb(
            include_bytes!(
                "../../tests/data/issue_26774_plate_with_touching_bosses_from_the_app.smb"
            )
            .to_vec(),
            true,
        )
        .unwrap()
    };
    // measured and picked on a copy: the measures and the face's box read its faces' caches,
    // which make their UV trim curves face-level, the way the app's old pick did. Measured on
    // the body it drafts, this test passed without the fix in `draft_with`; on a copy, the body
    // drafted is the one the app hands over, and without the fix it is refused.
    let (probe, body) = (read(), read());
    let (h, r, hb) = (1.0, 0.24, 0.48);
    let bosses = 2.0 * PI * r * r * hb;
    let a0 = (volume(&probe) - bosses) / h;
    let l = (probe.area(1e-10).unwrap() - 2.0 * a0 - 4.0 * PI * r * hb) / h;
    let o = order(&probe);
    let side = face(&probe, &o, |bx| {
        bx.min().z.abs() < 1e-9 && (bx.max().z - h).abs() < 1e-9 && bx.max().x > 499.0
    });
    let three = PI / 60.0;
    super::draft(
        &body,
        &o,
        &[side],
        [0.0; 3],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0],
        three,
    )
    .unwrap_or_else(|e| panic!("the side drafts: {e}"));
    let report = body.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert!(body.is_manifold_solid().unwrap());
    let t = det::tan(three);
    let want = a0 * h - l * t * h * h / 2.0 + PI * t * t * h * h * h / 3.0 + bosses;
    assert!(rel(want, 160_507.272_948) < 1e-11, "closed form {want}");
    assert!(
        rel(volume(&body), want) < 1e-9,
        "volume {}, want {want}",
        volume(&body)
    );
}

/// SolidCraft #24317: a 100 mm cube with an R30 fillet on one edge, a through-hole puncturing
/// the fillet, and a 10 mm chamfer on the hole rim produces a swapped `ProceduralBlend` chamfer
/// face (`s` along `v`) meeting a plane, fillet cylinder, and cone chamfer at two 4-face corners.
/// Shelling 2 mm inward must extend the swapped blend along its spine (before its section, across
/// multiple spans as needed), split the curved 4-face corners along the analytic cylinder/cone
/// crossing, and produce valid closed and open-bottom manifold solids.
#[test]
fn cube_with_fillet_punctured_by_chamfered_hole_shells_closed_and_open() {
    all_fixes();
    let hole_r = 25.0;
    let wall = 2.0;
    // Removing the flat 2 mm bottom face removes (96^2 - pi * 27^2) * 2 mm^3.
    let expected_bottom_slab = (96.0 * 96.0 - PI * (hole_r + wall) * (hole_r + wall)) * wall;

    for y in [40.0, 45.0] {
        let b = make_box([0.0, 0.0, 0.0], [100.0, 100.0, 100.0]).unwrap();
        let fillet_edge = edge_at(&b, [50.0, 0.0, 100.0]);
        blend(
            &b,
            Blend::Round,
            &[fillet_edge],
            &[30.0],
            &[],
            Corners::Filled,
        )
        .unwrap();
        let hole = make_cylinder([50.0, y, -5.0], hole_r, 110.0).unwrap();
        let b = crate::boolean::boolean(b, hole, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let hole_edges = session::with_body("hole_rim_edges", &b, |k, brep| {
            let mut out = Vec::new();
            for (i, &ed) in brep.edge_list().iter().enumerate() {
                let eobj = brep.edge(ed)?;
                let mid_t = 0.5 * (eobj.interval.min() + eobj.interval.max());
                let Some(crv) = eobj.curve.as_ref() else {
                    continue;
                };
                let mid = crv.evaluate_point(k, mid_t)?;
                let dx = mid.x - 50.0;
                let dy = mid.y - y;
                let r2 = dx * dx + dy * dy;
                if r2 > (hole_r - 1.0) * (hole_r - 1.0)
                    && r2 < (hole_r + 1.0) * (hole_r + 1.0)
                    && mid.z > 60.0
                {
                    out.push(i);
                }
            }
            Ok(Some(out))
        })
        .unwrap()
        .unwrap();
        assert_eq!(hole_edges.len(), 3, "y={y}: expected 3 rim edges");
        let radii = vec![10.0; hole_edges.len()];
        blend(
            &b,
            Blend::Chamfer,
            &hole_edges,
            &radii,
            &[],
            Corners::Filled,
        )
        .unwrap();

        let ord = b.own_order();
        let closed = b.copy().unwrap();
        shell(&closed, &ord, &[], -wall)
            .unwrap_or_else(|e| panic!("y={y}: closed shell failed: {e:?}"));
        let rep = closed.check(crate::CheckLevel::All).unwrap();
        assert!(rep.is_valid(), "y={y}: closed shell invalid: {rep}");
        assert_eq!(closed.counts().unwrap(), [22, 56, 36]);
        let v_closed = closed.volume(1e-6).unwrap();

        let bottom = (0..ord.faces.len())
            .find(|&f| {
                b.face_plane_normal(&ord, f)
                    .unwrap()
                    .is_some_and(|n| n.value[2] < -0.5)
            })
            .unwrap();
        let open = b.copy().unwrap();
        shell(&open, &ord, &[bottom], -wall)
            .unwrap_or_else(|e| panic!("y={y}: open shell failed: {e:?}"));
        let rep_open = open.check(crate::CheckLevel::All).unwrap();
        assert!(rep_open.is_valid(), "y={y}: open shell invalid: {rep_open}");
        assert_eq!(open.counts().unwrap(), [22, 56, 36]);
        let v_open = open.volume(1e-6).unwrap();
        let diff = v_closed - v_open;
        assert!(
            (diff - expected_bottom_slab).abs() < 1e-2,
            "y={y}: removed bottom slab volume {diff} vs expected {expected_bottom_slab}"
        );
    }
}

/// solidcore#3495: a loft from a circle r 50 on z = 0 to a 100 x 25 rectangle centred on
/// z = 100, as SolidCraft lofts it (the record of its body: six ruled walls, each a quadratic
/// arc's span ruled to a straight piece, the long sides split at x = 0, the rulings from the
/// rectangle's corners to the circle at atan(1/4) off the x axis), shelled 2 inward, open at
/// both ends. The walls either side of a corner's ruling are tangent at the circle and cross
/// along the rest of it, so at the floor their offsets meet the floor's plane at a shallow
/// angle (each cut found to the tolerance lies 3.2e-4 along it from where the three surfaces
/// meet): the floor's and the walls' loops gained four slivers there, and the full check
/// refused their curves as cusps (the solidcore#3495 refusal).
///
/// The shell is a valid solid with the input's faces and their offsets: 6 + 6 walls and the
/// rims at z = 0 and z = 100, 14 faces; 18 + 18 edges (6 top, 6 bottom, 6 rulings, outside
/// and in) and 12 + 12 vertices. Its inner walls lie 2 inside the outer ones along their
/// normals: on the plane x = 0, square to the ruling from (0, 50, 0) to (0, 12.5, 100), and
/// on the short sides' middle rulings, vertical at x = +-50, along the x axis.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_circle_to_rectangle_loft_shells_open_at_both_ends() {
    use solidcore_record::brep::Brep as Record;
    session::set_thread_fixes(crate::test_corpus::solidcraft_fixes::solidcraft_fix_names())
        .unwrap();
    let record: Record = serde_json::from_str(include_str!(
        "../../tests/data/issue_3495_circle_to_rectangle_loft.record.json"
    ))
    .unwrap();
    let (b, o) = Body::from_record(&record, true).unwrap();
    let ends = [
        through(&b, &o, [0.0, 0.0, 0.0]),
        through(&b, &o, [0.0, 0.0, 100.0]),
    ];
    shell(&b, &o, &ends, -2.0).unwrap();
    let report = b.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(b.counts().unwrap(), [14, 36, 24]);

    // the ruling on x = 0 runs (0, -37.5, 100) per 100 up; its inward normal is
    // (0, -100, -37.5) / |(0, 100, 37.5)|
    let len = det::hypot(100.0, 37.5);
    let o = order(&b);
    let mut inside = Vec::new();
    for z in [5.0, 50.0, 95.0] {
        let y = 50.0 - 0.375 * z;
        for sy in [1.0, -1.0] {
            inside.push([0.0, sy * (y - 2.0 * 100.0 / len), z - 2.0 * 37.5 / len]);
        }
        for sx in [1.0, -1.0] {
            inside.push([sx * 48.0, 0.0, z]);
        }
    }
    let rows = b.face_distances_within(&o, &inside, 1e-3).unwrap();
    for (j, p) in inside.iter().enumerate() {
        let d = rows
            .iter()
            .filter_map(|row| row.get(j).copied().flatten())
            .fold(f64::INFINITY, f64::min);
        assert!(d < 1e-6, "{p:?} at {d} from the shell's faces");
    }
}

/// #29124: a surface loft from a circle r 10 on z = 0 to a rectangle 10.8 x 25.2 centred on z =
/// 11.5 (the issue's sketch), thickened 1 along its faces' normals (away from its axis). Its four
/// faces are tangent at the circle and meet at the rectangle's corners at up to 87.95 degrees,
/// so their offsets cross along each corner's ruling in a crease that meets the offsets of the
/// two top edges at two points 0.12 apart (only a square's mirror plane makes them one). The
/// straight bridge between them on the long side's offset ran over that offset's extension,
/// whose distance bound was not taken (refused, `LoopGapUncertified`); the long top edges' side
/// walls were then built on the bridge, and the triangle between the bridge and the two walls'
/// ends at the corner was left open.
///
/// The result is a valid closed solid: the 4 faces and their offsets, 8 side walls and a
/// triangle at each top corner, 20 faces, 40 edges, 20 vertices. Points of each face's offset
/// (S + n, n its unit normal, from the record's NURBS) lie on it. Its volume is the four faces'
/// slabs by Steiner's formula, the integral of `(d - H d^2 + K d^3 / 3) |S_u x S_v|` over each
/// face (800.2729 for d = 1), which it holds, plus the wedges where the slabs open at the four
/// creases, the integral of d^2 tan(theta / 2) along each ruling (theta the angle between the
/// faces' normals: 4 x 5.4879). That takes the offsets' tangent planes at the crease for the
/// offsets, which bend from them over the wedge, so it holds within 1e-3.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_circle_to_long_rectangle_loft_sheet_thickens_into_a_solid() {
    use solidcore_record::brep::Brep as Record;
    session::set_thread_fixes(crate::test_corpus::solidcraft_fixes::solidcraft_fix_names())
        .unwrap();
    let record: Record = serde_json::from_str(include_str!(
        "../../tests/data/issue_29124_circle_to_long_rectangle_loft.record.json"
    ))
    .unwrap();
    let (b, _) = Body::from_record(&record, true).unwrap();
    thicken(&b, 1.0, false).unwrap();
    let report = b.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert!(b.is_manifold_solid().unwrap());
    assert_eq!(b.counts().unwrap(), [20, 40, 20]);

    let slabs = 800.272_913_371_7;
    let want = slabs + 4.0 * 5.487_928_581;
    let v = volume(&b);
    assert!(v > slabs && rel(v, want) < 1e-3, "{v} vs {want}");

    // two points of each face's offset, on its middle line
    let on_offsets = [
        [0.0, 11.778_098_443_751, 3.329_954_574_518],
        [0.0, 12.817_726_589_310, 7.928_309_833_722],
        [9.548_476_690_885, 0.0, 3.821_390_676_354],
        [7.708_476_690_885, 0.0, 8.421_390_676_354],
        [0.0, -11.778_098_443_751, 3.329_954_574_518],
        [0.0, -12.817_726_589_310, 7.928_309_833_722],
        [-9.548_476_690_885, 0.0, 3.821_390_676_354],
        [-7.708_476_690_885, 0.0, 8.421_390_676_354],
    ];
    let o = order(&b);
    let rows = b.face_distances_within(&o, &on_offsets, 1e-3).unwrap();
    for (j, p) in on_offsets.iter().enumerate() {
        let d = rows
            .iter()
            .filter_map(|row| row.get(j).copied().flatten())
            .fold(f64::INFINITY, f64::min);
        assert!(d < 1e-6, "{p:?} at {d} from the thickened sheet's faces");
    }
}

/// #25014: an ellipse (semi-axes 30 and 20, as a rational quadratic B-spline) extruded 25 along
/// z, its side drafted `draft` inward (radians) about the bottom (the Draft, as the issue
/// builds it), shelled closed at `wall`. A side drafted inward from the bottom is, at height z,
/// the outline offset inward by z tan(draft), and its inward offset by the wall is the same
/// family at z tan(draft) + wall / cos(draft) (the issue's derivation). For an inward offset d
/// below the outline's least radius of curvature (20^2 / 30 = 13.3 here; d is at most 3.2) the
/// area is Steiner's `A(d) = A0 - L d + pi d^2`, `A0 = 600 pi`, L the ellipse's length
/// (quadrature). So the shell is
/// `int_0^25 A(z t) dz - int_wall^(25 - wall) A(z t + wall / cos(draft)) dz`, both polynomials
/// in z. The drafted side and its offset are certified B-spline approximations, so the shell's
/// volume is held to 1e-6 relative (the undrafted spline of the issue built within 8e-8 of its
/// closed form).
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn drafted_ellipse_shell(draft: f64, wall: f64) -> f64 {
    let (a, b, h) = (30.0_f64, 20.0_f64, 25.0_f64);
    let length = integral(0.0, 2.0 * PI, |th| {
        let (s, c) = det::sin_cos(th);
        (a * a * s * s + b * b * c * c).sqrt()
    });
    let t = det::tan(draft);
    // int A(t z + e) dz from z0 to z1
    let area = |z0: f64, z1: f64, e: f64| {
        let g = |z: f64| {
            600.0 * PI * z - length * (t * z * z / 2.0 + e * z)
                + PI * (t * t * z * z * z / 3.0 + t * e * z * z + e * e * z)
        };
        g(z1) - g(z0)
    };
    area(0.0, h, 0.0) - area(wall, h - wall, wall / det::cos(draft))
}

#[test]
fn a_drafted_spline_extrusion_shells_closed_to_its_offset_family() {
    use crate::sweep::{extrude, Curve, DraftCorner};
    let r = std::f64::consts::FRAC_1_SQRT_2;
    let (a, b) = (30.0, 20.0);
    let ellipse = Curve::Nurbs {
        degree: 2,
        points: vec![
            [a, 0.0, 0.0, 1.0],
            [a, b, 0.0, r],
            [0.0, b, 0.0, 1.0],
            [-a, b, 0.0, r],
            [-a, 0.0, 0.0, 1.0],
            [-a, -b, 0.0, r],
            [0.0, -b, 0.0, 1.0],
            [a, -b, 0.0, r],
            [a, 0.0, 0.0, 1.0],
        ],
        knots: vec![
            0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
        ],
    };
    let z = [0.0, 0.0, 1.0];
    // undrafted first: the same closed form at t = 0, against a body that builds today
    for (draft, wall) in [(0.0, 1.9), (3.0 * PI / 180.0, 1.9), (3.0 * PI / 180.0, 1.0)] {
        let part = extrude(
            std::slice::from_ref(&ellipse),
            z,
            25.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        // as the issue builds it: the side (the face that is not flat in z) drafted about the
        // bottom, pulled along z
        if draft != 0.0 {
            let o = part.own_order();
            let side = face(&part, &o, |bx| bx.max().z - bx.min().z > 1.0);
            crate::offset::draft(&part, &o, &[side], [0.0; 3], z, z, draft).unwrap();
        }
        let o = part.own_order();
        shell(&part, &o, &[], -wall)
            .unwrap_or_else(|e| panic!("draft {draft}, wall {wall}: {e:?}"));
        let want = drafted_ellipse_shell(draft, wall);
        let got = volume(&part);
        assert!(
            rel(got, want) < 1e-6,
            "draft {draft}, wall {wall}: {got} vs {want}"
        );
    }
}

/// #29728: #25014's ellipse drafted 3 degrees and scaled 40 times (semi-axes 1200 and 800,
/// 1000 tall), shelled closed at 76, 40 times the 1.9 that builds at full size. A shape and
/// its wall scaled by s give s^3 the volume, so the shell is 40^3 times
/// [`drafted_ellipse_shell`] at 3 degrees and 1.9: 64000 x 12769.641556909555 =
/// 817257059.6422115 mm^3 (the deepest inward offset, 1000 tan 3 + 76 / cos 3 = 128.5, is far
/// inside the least radius of curvature, 800^2 / 1200 = 533.3). The drafted side is built of
/// pieces that met only in position, and at this wall the shell refused their joints as
/// creases ("a crease inside the face"); 38 built.
#[test]
fn a_large_drafted_spline_extrusion_shells_past_its_pieces_joints() {
    use crate::sweep::{extrude, Curve, DraftCorner};
    let r = std::f64::consts::FRAC_1_SQRT_2;
    let (a, b) = (1200.0, 800.0);
    let ellipse = Curve::Nurbs {
        degree: 2,
        points: vec![
            [a, 0.0, 0.0, 1.0],
            [a, b, 0.0, r],
            [0.0, b, 0.0, 1.0],
            [-a, b, 0.0, r],
            [-a, 0.0, 0.0, 1.0],
            [-a, -b, 0.0, r],
            [0.0, -b, 0.0, 1.0],
            [a, -b, 0.0, r],
            [a, 0.0, 0.0, 1.0],
        ],
        knots: vec![
            0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
        ],
    };
    let z = [0.0, 0.0, 1.0];
    let draft = 3.0 * PI / 180.0;
    let part = extrude(
        std::slice::from_ref(&ellipse),
        z,
        1000.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let o = part.own_order();
    let side = face(&part, &o, |bx| bx.max().z - bx.min().z > 1.0);
    crate::offset::draft(&part, &o, &[side], [0.0; 3], z, z, draft).unwrap();
    let o = part.own_order();
    shell(&part, &o, &[], -76.0).unwrap_or_else(|e| panic!("wall 76: {e:?}"));
    let want = 64000.0 * drafted_ellipse_shell(draft, 1.9);
    let got = volume(&part);
    assert!(rel(got, want) < 1e-6, "{got} vs {want}");
}

/// #25333: #25014's ellipse extruded 25 with the draft in the extrusion itself (the taper
/// extrusion, one step), shelled closed. The side at height z is the outline offset inward by
/// z tan(draft), as the Draft about the bottom makes it, so the shell is the same closed form
/// ([`drafted_ellipse_shell`]). The rows are the issue's: 3 degrees at walls 1.9, 1 and 0.5,
/// and 1 degree at 1.9.
#[test]
fn a_tapered_spline_extrusion_shells_closed_to_its_offset_family() {
    use crate::sweep::{extrude, Curve, DraftCorner};
    let r = std::f64::consts::FRAC_1_SQRT_2;
    let (a, b) = (30.0, 20.0);
    let ellipse = Curve::Nurbs {
        degree: 2,
        points: vec![
            [a, 0.0, 0.0, 1.0],
            [a, b, 0.0, r],
            [0.0, b, 0.0, 1.0],
            [-a, b, 0.0, r],
            [-a, 0.0, 0.0, 1.0],
            [-a, -b, 0.0, r],
            [0.0, -b, 0.0, 1.0],
            [a, -b, 0.0, r],
            [a, 0.0, 0.0, 1.0],
        ],
        knots: vec![
            0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
        ],
    };
    let z = [0.0, 0.0, 1.0];
    let deg = PI / 180.0;
    for (draft, wall) in [
        (3.0 * deg, 1.9),
        (3.0 * deg, 1.0),
        (3.0 * deg, 0.5),
        (1.0 * deg, 1.9),
    ] {
        let part = extrude(
            std::slice::from_ref(&ellipse),
            z,
            25.0,
            draft,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        let o = part.own_order();
        shell(&part, &o, &[], -wall)
            .unwrap_or_else(|e| panic!("draft {draft}, wall {wall}: {e:?}"));
        let want = drafted_ellipse_shell(draft, wall);
        let got = volume(&part);
        assert!(
            rel(got, want) < 1e-6,
            "draft {draft}, wall {wall}: {got} vs {want}"
        );
    }
}

/// The tangent rule adds two triangular walls at each of the four profile corners.
/// The twelve upper and four lower vertices give the extrusion 14 faces and 28 edges.
/// Opening the top leaves the outside walls and a rim, and adds a four-sided cavity
/// with a floor. At 2 mm the cavity adds five faces, twelve edges, and eight vertices.
/// At both wall thicknesses the distance from the bottom at z = 0 to the cavity floor
/// is the requested wall.
#[test]
fn a_tapered_extrusion_with_one_spline_wall_shells_open() {
    use crate::fit_projection::fit_beziers;
    use crate::sweep::{extrude, join_profile_pieces, Curve, DraftCorner};
    use solidcore_record::Vec2;

    all_fixes();
    let fit = [
        Vec2::new(0.0, 20.0),
        Vec2::new(10.0, 25.0),
        Vec2::new(20.0, 14.0),
    ];
    let pieces: Vec<_> = fit_beziers(&fit, false)
        .unwrap()
        .into_iter()
        .map(|points| Curve::Nurbs {
            degree: 3,
            points: points.map(|p| [p.x, p.y, 0.0, 1.0]).to_vec(),
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        })
        .collect();
    let line = |start, end| Curve::Line { start, end };
    let profile = [
        join_profile_pieces(&pieces).unwrap(),
        line([20.0, 14.0, 0.0], [20.0, 0.0, 0.0]),
        line([20.0, 0.0, 0.0], [0.0; 3]),
        line([0.0; 3], [0.0, 20.0, 0.0]),
    ];
    for wall in [2.0, 0.5] {
        let body = extrude(
            &profile,
            [0.0, 0.0, 1.0],
            30.0,
            -3.0 * PI / 180.0,
            DraftCorner::Tangent,
            true,
        )
        .unwrap();
        let label = format!("{wall} mm wall");
        assert_eq!(body.counts().unwrap(), [14, 28, 16], "{label}");
        let order = body.own_order();
        let top = face(&body, &order, |bounds| (bounds.min.z - 30.0).abs() < 1e-6);
        shell(&body, &order, &[top], -wall).unwrap_or_else(|e| panic!("{label}: {e:?}"));
        if wall == 2.0 {
            assert_eq!(body.counts().unwrap(), [19, 40, 24], "{label}");
        }
        let (record, result_order) = body.to_record().unwrap();
        assert_eq!(record.shells.len(), 1, "{label}");
        assert_offset_plane(
            &body,
            &result_order,
            &record,
            [10.0, 10.0, wall],
            [0.0, 0.0, 1.0],
        );
        assert_offset_plane(
            &body,
            &result_order,
            &record,
            [10.0, 10.0, 0.0],
            [0.0, 0.0, -1.0],
        );
        assert!(body.is_manifold_solid().unwrap(), "{label}");
    }
}

/// #25015: a 0.48 cube on a 1000 x 200 plate turned 45 degrees about its vertical axis, its +X
/// corner 0.00001 past the plate's +X edge, shelled closed at 0.24, half the cube's width. The
/// issue's part is a 1000 x 200 x 1 plate split at z = 0.5, the upper part shelled; the same
/// slab built 0.5 thick is the control. Either way the body is a 1000 x 200 x 0.5 slab with
/// the cube on it: at that wall the cube holds no cavity (#22783), and the void is the slab
/// inset by the wall, 999.52 x 199.52 x 0.02 = 3988.484608, so the shell is 100000.110592 -
/// 3988.484608 = 96011.625984 (the corner past the edge adds about 5e-11). The cube's bottom
/// corner is the slab's top-edge vertex: the inner offset's source, the slab with the cube cut
/// off, has no vertex there, and the shell's inset of the slab's top no vertex 0.24 off it.
/// The shell proves its result a valid solid.
#[test]
fn a_slab_with_a_turned_pad_overhanging_its_edge_shells_split_or_not() {
    use crate::boolean::{boolean, BooleanOp};
    use crate::split::{split_body, Tool};
    let slab = |bottom: f64, height: f64| {
        let plate = make_box([-500.0, -100.0, bottom], [1000.0, 200.0, height]).unwrap();
        let pad = make_box([499.420_598_745_030_4, -0.24, 1.0], [0.48, 0.48, 0.48]).unwrap();
        let pivot = [499.660_598_745_030_4, 0.0, 1.0];
        let (c, s) = (
            std::f64::consts::FRAC_1_SQRT_2,
            std::f64::consts::FRAC_1_SQRT_2,
        );
        pad.transform(&[
            [c, s, 0.0, 0.0],
            [-s, c, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [pivot[0] - pivot[0] * c, -pivot[0] * s, 0.0, 1.0],
        ])
        .unwrap();
        boolean(plate, pad, BooleanOp::Union).unwrap().unwrap()
    };
    let tool = Tool {
        surface: solidcore_record::brep::Surface::Plane {
            origin: [0.0, 0.0, 0.5],
            u_axis: [1.0, 0.0, 0.0],
            v_axis: [0.0, 1.0, 0.0],
        },
        domain: [[-1000.0, 1000.0], [-1000.0, 1000.0]],
    };
    // the issue's: the part in front of the plane, z > 0.5
    let (_, split) = split_body(&slab(0.0, 1.0), &tool).unwrap().unwrap();
    let want = 100_000.110_592 - 999.52 * 199.52 * 0.02;
    for (name, part) in [("split", split), ("unsplit", slab(0.5, 0.5))] {
        let o = part.own_order();
        shell(&part, &o, &[], -0.24).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let got = volume(&part);
        assert!(rel(got, want) < 1e-8, "{name}: {got} vs {want}");
    }
}

/// A pipe r 20 along x from -120 to 120 with a branch r 8 up the z axis to z = 75, united,
/// the junction chord-rounded 3, shelled 2 in open at both pipe ends and the branch's top
/// (#20446). The round's skin was interpolated as an open strip, so its ring kinked across its
/// own seam (6.9e-5 rad) and the offset opened there by the wall times the kink: the check
/// refused a UV gap of a whole period.
///
/// The volume lies between closed forms. The sharp tee shelled: the pipe's and the branch's
/// walls, the branch above the pipe `75 pi r^2 - integral of 2 sqrt(r^2 - y^2) sqrt(R^2 - y^2)`.
/// The round adds at most its section times the junction's length to the outside and takes the
/// cavity's round, of radius r + 2, away: a section of chord c between faces opening at 90° or
/// more is at most the 90° one, `r^2 (tan(a/2) - a/2)` with `r = c / (2 sin(a/2))` at a = 90°
/// outside, and the cavity's with r + 2 at its largest over a <= 90°. Its points lie within the
/// tangent length (`c / sqrt 2` outside, plus the wall inside) of the junction, so the length is
/// the junction curve's grown in that ratio about the branch's axis.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle and face picks, not ops geometry
fn a_pipe_with_a_chord_rounded_branch_shells_inward() {
    crate::test_corpus::rig_fixes();
    let (pipe, branch, chord, wall) = (20.0_f64, 8.0_f64, 3.0_f64, 2.0_f64);
    let body = make_cylinder([0.0; 3], pipe, 240.0).unwrap();
    body.transform(&[
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0, 0.0],
        [-120.0, 0.0, 0.0, 1.0],
    ])
    .unwrap();
    let up = make_cylinder([0.0; 3], branch, 75.0).unwrap();
    let body = crate::boolean::boolean(body, up, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    let junction = edge_at(&body, [branch, 0.0, pipe]);
    blend(
        &body,
        Blend::Chord,
        &[junction],
        &[chord],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let o = order(&body);
    let flat_x =
        |bx: &Extent3d, at: f64| (bx.min().x - at).abs() < 1e-9 && (bx.max().x - at).abs() < 1e-9;
    let open = [
        face(&body, &o, |bx| flat_x(bx, -120.0)),
        face(&body, &o, |bx| flat_x(bx, 120.0)),
        face(&body, &o, |bx| {
            (bx.min().z - 75.0).abs() < 1e-9 && (bx.max().z - 75.0).abs() < 1e-9
        }),
    ];
    shell(&body, &o, &open, -wall).unwrap();
    let report = body.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert!(body.is_manifold_solid().unwrap());

    let above = |big: f64, r: f64| {
        75.0 * PI * r * r
            - integral(-r, r, |y| {
                2.0 * (r * r - y * y).sqrt() * (big * big - y * y).sqrt()
            })
    };
    let tee = |big: f64, r: f64| PI * big * big * 240.0 + above(big, r);
    let sharp = tee(pipe, branch) - tee(pipe - wall, branch - wall);
    let junction_length = |big: f64, r: f64| {
        integral(0.0, 2.0 * PI, |t| {
            let (s, c) = det::sin_cos(t);
            let dz = -r * r * s * c / (big * big - r * r * s * s).sqrt();
            (r * r + dz * dz).sqrt()
        })
    };
    let section = |radius: f64, a: f64| radius * radius * (det::tan(0.5 * a) - 0.5 * a);
    let quarter = 0.5 * PI;
    let outside = section(chord / (2.0 * det::sin(0.5 * quarter)), quarter);
    let inside = (1..=1000)
        .map(|i| {
            let a = quarter * f64::from(i) / 1000.0;
            section(chord / (2.0 * det::sin(0.5 * a)) + wall, a)
        })
        .fold(0.0_f64, f64::max);
    let reach = chord / 2.0_f64.sqrt();
    let lo = sharp
        - inside * junction_length(pipe - wall, branch - wall) * (branch + reach) / (branch - wall);
    let hi = sharp + outside * junction_length(pipe, branch) * (branch + reach) / branch;
    let got = volume(&body);
    assert!(
        lo < got && got < hi,
        "volume {got:.4} outside [{lo:.4}, {hi:.4}] (sharp tee shelled {sharp:.4})"
    );
}

/// A block `size` with a slot `width` wide cut through it from top to bottom, from `slot`
/// (its low corner in x and y) out through the block's far side in y, and the top edge of
/// one of the slot's walls, through `edge`, chamfered by `chamfer`.
fn slotted_block_with_a_chamfer(
    size: [f64; 3],
    slot: [f64; 2],
    width: f64,
    edge: [f64; 3],
    chamfer: f64,
) -> Body {
    let cut = make_box(
        [slot[0], slot[1], -1.0],
        [width, size[1] - slot[1] + 1.0, size[2] + 2.0],
    )
    .unwrap();
    let b = crate::boolean::boolean(
        make_box([0.0; 3], size).unwrap(),
        cut,
        crate::BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let picked = [edge_at(&b, edge)];
    blend(
        &b,
        Blend::Chamfer,
        &picked,
        &[chamfer],
        &[],
        Corners::Filled,
    )
    .unwrap();
    b
}

/// solidcraft#17130: an inward shell thicker than a small chamfer can survive. A chamfer of
/// c between two faces at a right angle is c √2 wide and its inset narrows by 2 t tan 22.5°,
/// so it closes at t = c √2 / (2 tan 22.5°) = c / (2 - √2), 0.854 for c = 0.5. Past that the
/// chamfer has no inset: the wall's and the top's insets meet in a sharp edge and the cavity
/// is the unchamfered body's. The outside keeps the chamfer, a prism of c² / 2 by its length.
///
/// First body: 37.5 x 37.5 x 7.5 with a slot 10 wide from (12.5, 20), 17.5 long, the top edge
/// of its wall x = 22.5 chamfered 0.5; open at the bottom. Its volume is
/// (37.5² - 10 17.5) 7.5 - 0.125 17.5 = 9232.1875, and the cavity at a wall of t is the
/// profile inset by t, (37.5 - 2t)² - (10 + 2t) 17.5, times 7.5 - t: 4824.875 at 2 and
/// 6826.625 at 1.
///
/// Second body: 20 x 40 x 15 with a slot 7.5 wide from (5, 20), 20 long, the top edge of its
/// wall x = 5 chamfered 0.5; open at the side x = 20. Its volume is
/// (20 40 - 7.5 20) 15 - 0.125 20 = 9747.5, and the cavity at t is
/// ((20 - t)(40 - 2t) - (7.5 + 2t) 20)(15 - 2t): 4598 at 2 and 6916 at 1.
///
/// Either shell has the outside's 11 faces, 27 edges and 18 vertices and a cavity of 9 faces
/// (7 or 8 walls, a floor or none, a ceiling) with 24 edges and 16 vertices: an eight-sided
/// prism, of which one face is the opening.
#[test]
fn a_shell_thicker_than_a_chamfer_drops_the_chamfer_from_its_cavity() {
    all_fixes();
    for (t, first, second) in [(2.0, 4824.875, 4598.0), (1.0, 6826.625, 6916.0)] {
        let b = slotted_block_with_a_chamfer(
            [37.5, 37.5, 7.5],
            [12.5, 20.0],
            10.0,
            [22.5, 28.75, 7.5],
            0.5,
        );
        assert!(rel(volume(&b), 9232.1875) < 1e-12, "{}", volume(&b));
        let o = order(&b);
        let open = through(&b, &o, [17.0, 17.5, 0.0]);
        shell(&b, &o, &[open], -t).unwrap();
        let want = 9232.1875 - first;
        assert!(rel(volume(&b), want) < 1e-9, "{t}: {} {want}", volume(&b));
        assert_eq!(b.counts().unwrap(), [20, 51, 34], "{t}");
        assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0, "{t}");

        let b = slotted_block_with_a_chamfer(
            [20.0, 40.0, 15.0],
            [5.0, 20.0],
            7.5,
            [5.0, 30.0, 15.0],
            0.5,
        );
        assert!(rel(volume(&b), 9747.5) < 1e-12, "{}", volume(&b));
        let o = order(&b);
        let open = through(&b, &o, [20.0, 20.0, 7.5]);
        shell(&b, &o, &[open], -t).unwrap();
        let want = 9747.5 - second;
        assert!(rel(volume(&b), want) < 1e-9, "{t}: {} {want}", volume(&b));
        assert_eq!(b.counts().unwrap(), [20, 51, 34], "{t}");
        assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0, "{t}");
    }
}

/// solidcraft#17130, where the strips that close meet each other: the 30 x 20 x 10 block with
/// its four top edges chamfered 0.5, shelled closed with a wall of 2. The chamfers take the
/// frame between the top and the top inset by s, s from 0 to c:
/// ∫ (600 - (30 - 2s)(20 - 2s)) ds = 50 c² - 4 c³ / 3. None of them has an inset, so the
/// cavity is the plain block's, 26 x 16 x 6 with 6 faces, 12 edges and 8 vertices, inside
/// the outside's 10 faces, 20 edges and 12 vertices.
#[test]
fn a_closed_shell_thicker_than_the_chamfers_round_a_top_has_a_plain_cavity() {
    all_fixes();
    let b = block();
    let picked = [
        edge_at(&b, [15.0, 0.0, 10.0]),
        edge_at(&b, [15.0, 20.0, 10.0]),
        edge_at(&b, [0.0, 10.0, 10.0]),
        edge_at(&b, [30.0, 10.0, 10.0]),
    ];
    blend(&b, Blend::Chamfer, &picked, &[0.5], &[], Corners::Filled).unwrap();
    let body = ABC - (50.0 * 0.25 - 4.0 * 0.125 / 3.0);
    assert!(rel(volume(&b), body) < 1e-12, "{}", volume(&b));
    shell(&b, &order(&b), &[], -2.0).unwrap();
    let want = body - 26.0 * 16.0 * 6.0;
    assert!(rel(volume(&b), want) < 1e-9, "{} {want}", volume(&b));
    assert_eq!(b.counts().unwrap(), [16, 32, 20]);
    assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0);
}

/// solidcraft#17130, where the strip that closes is not the chamfer: a 10 x 30 x 10 block
/// with both long top edges chamfered 4.5, which leaves a top 1 wide between two faces at
/// 45° to it. Its inset narrows by 2 t tan 22.5° and closes at t = 1.207, so at a wall of 2
/// the two chamfers' insets meet in a ridge. In section the cavity is bounded by x = 2,
/// x = 8, z = 2 and the chamfers' insets x + z = 15.5 - 2 √2 and z - x = 5.5 - 2 √2, which
/// leave the walls at z = 7.5 - 2 √2 and meet at x = 5, z = 10.5 - 2 √2, under the top's
/// inset z = 8: a rectangle 6 by 5.5 - 2 √2 under a triangle 6 wide and 3 high,
/// 42 - 12 √2, over a length of 26. The body is (100 - 4.5²) 30 = 2392.5. The cavity has 7 faces (floor, two
/// walls, two slopes, two ends), 15 edges and 10 vertices, inside the outside's 8, 18 and 12.
#[test]
fn a_shell_thicker_than_a_top_between_two_chamfers_ends_in_a_ridge() {
    all_fixes();
    let b = make_box([0.0; 3], [10.0, 30.0, 10.0]).unwrap();
    let picked = [
        edge_at(&b, [0.0, 15.0, 10.0]),
        edge_at(&b, [10.0, 15.0, 10.0]),
    ];
    blend(&b, Blend::Chamfer, &picked, &[4.5], &[], Corners::Filled).unwrap();
    assert!(rel(volume(&b), 2392.5) < 1e-12, "{}", volume(&b));
    shell(&b, &order(&b), &[], -2.0).unwrap();
    let want = 2392.5 - 26.0 * (42.0 - 12.0 * std::f64::consts::SQRT_2);
    assert!(rel(volume(&b), want) < 1e-9, "{} {want}", volume(&b));
    assert_eq!(b.counts().unwrap(), [15, 33, 22]);
    assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0);
}

/// A plate 20 high that narrows at 45 degrees from 20 wide at x = 60 to 8 wide at x = 66, and
/// ends in a flat 8 wide run to x = `end`.
fn tapered_plate(end: f64) -> Body {
    use crate::sweep::{extrude, Curve, DraftCorner};
    let at = [
        [0.0, -10.0],
        [60.0, -10.0],
        [66.0, -4.0],
        [end, -4.0],
        [end, 4.0],
        [66.0, 4.0],
        [60.0, 10.0],
        [0.0, 10.0],
    ];
    let profile: Vec<Curve> = at
        .iter()
        .zip(at.iter().cycle().skip(1))
        .map(|(a, b)| Curve::Line {
            start: [a[0], a[1], 0.0],
            end: [b[0], b[1], 0.0],
        })
        .collect();
    extrude(
        &profile,
        [0.0, 0.0, 1.0],
        20.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap()
}

/// solidcraft#37406: [`tapered_plate`] shelled by `t`, open at the top. The plate's section is
/// 60 20 + (20 + 8) / 2 6 = 1284 plus 8 (end - 66). The cavity is 20 - t deep and its section
/// is the plate's moved in by `t`: x >= t, |y| <= 10 - t, x <= end - t and |y| <= 70 - t √2 - x,
/// the 45 degree sides' inset. The inset of the flat's sides, |y| = 4 - t, meets the taper's at
/// x = 66 + t - t √2 and the end's at x = end - t, so it runs backwards, and is no part of the
/// cavity, where end - 66 < t (2 - √2): 1.757 at a wall of 3, 1.172 at 2.
///
/// End 67, walls 3 and 2. From x = t to 60 + t - t √2 the section is 20 - 2t wide, then it
/// narrows along the taper to 2 (3 + t - t √2) wide at x = 67 - t:
/// A = (60 - t √2) (20 - 2t) + (7 - 2t + t √2) (13 - t √2), 826.515 at 3 and 974.029 at 2.
/// The plate's section is 1292, so the shells are 25840 - 17 A = 11789.250 and
/// 25840 - 18 A = 8307.47.
///
/// End 70, wall 3: the flat keeps 4 - 1.757 of its inset. The section is 20 - 2t wide to
/// x = 60 + t - t √2, narrows over 6 to 8 - 2t wide at x = 66 + t - t √2, and runs on to
/// x = 70 - t: A = (60 - t √2) (20 - 2t) + 6 (14 - 2t) + (4 - 2t + t √2) (8 - 2t).
/// The plate's section is 1316.
#[test]
fn a_shell_thicker_than_a_flat_past_a_taper_ends_the_cavity_square() {
    all_fixes();
    let r = std::f64::consts::SQRT_2;
    let vanished =
        |t: f64| (60.0 - t * r) * (20.0 - 2.0 * t) + (7.0 - 2.0 * t + t * r) * (13.0 - t * r);
    let kept = |t: f64| {
        (60.0 - t * r) * (20.0 - 2.0 * t)
            + 6.0 * (14.0 - 2.0 * t)
            + (4.0 - 2.0 * t + t * r) * (8.0 - 2.0 * t)
    };
    for (end, t, section, cavity) in [
        (67.0, 3.0, 1292.0, vanished(3.0)),
        (67.0, 2.0, 1292.0, vanished(2.0)),
        (70.0, 3.0, 1316.0, kept(3.0)),
    ] {
        // outside: 8 walls, the floor and the rim; inside: the floor and 6 walls, or 8 with the
        // flat's sides
        let counts = if end == 67.0 {
            [17, 42, 28]
        } else {
            [19, 48, 32]
        };
        let b = tapered_plate(end);
        let body = 20.0 * section;
        assert!(rel(volume(&b), body) < 1e-12, "{}", volume(&b));
        let o = order(&b);
        let open = through(&b, &o, [30.0, 0.0, 20.0]);
        shell(&b, &o, &[open], -t).unwrap();
        let want = body - (20.0 - t) * cavity;
        assert!(
            rel(volume(&b), want) < 1e-9,
            "{end} {t}: {} {want}",
            volume(&b)
        );
        assert_eq!(b.counts().unwrap(), counts, "{end} {t}");
        assert_eq!(
            b.check(crate::CheckLevel::All).unwrap().failures,
            0,
            "{end} {t}"
        );
    }
}

/// solidcraft#17130, the face that must stay: a 20 x 30 x 10 block with both long sides
/// drafted inward by atan 0.3 about its base, so the section is 20 wide at the bottom and 14
/// at the top. The bottom lies between two faces that lean towards each other, with convex
/// edges, but it is no chamfer of their wedge (their ridge is 33.3 above the bottom, on the
/// far side of the body), and its inset bounds the cavity. Shelled closed by 2, the cavity's
/// section is between z = 2 and z = 8 with half-width 10 - 0.3 z - 2 √1.09 (a side's inset
/// moves 2 / cos of the draft across): ∫ 2 (10 - 0.3 z - 2 √1.09) dz = 102 - 24 √1.09, over
/// a length of 26. The body is (20 + 14) / 2 · 10 · 30 = 5100. Two six-faced solids: 12
/// faces, 24 edges, 16 vertices.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_base_between_two_sides_leaning_together_keeps_its_inset() {
    all_fixes();
    let b = make_box([-10.0, 0.0, 0.0], [20.0, 30.0, 10.0]).unwrap();
    let o = order(&b);
    let sides = [
        through(&b, &o, [-10.0, 15.0, 5.0]),
        through(&b, &o, [10.0, 15.0, 5.0]),
    ];
    let z = [0.0, 0.0, 1.0];
    super::draft(&b, &o, &sides, [0.0; 3], z, z, 0.3_f64.atan()).unwrap();
    assert!(rel(volume(&b), 5100.0) < 1e-9, "{}", volume(&b));
    shell(&b, &order(&b), &[], -2.0).unwrap();
    let want = 5100.0 - 26.0 * (102.0 - 24.0 * 1.09_f64.sqrt());
    assert!(rel(volume(&b), want) < 1e-9, "{} {want}", volume(&b));
    assert_eq!(b.counts().unwrap(), [12, 24, 16]);
    assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0);
}

/// A cylinder of radius 20 and height 30 on z = 0 with its top rim chamfered 3 back on the
/// top and 4 down the side: a cone through (r, z) = (17, 30) and (20, 26). The ring cut away
/// has the section of area 6 with its centroid at r = 19, so the body is
/// (12000 - 228) π = 11772 π. Every length is times `s`.
fn rim_chamfered_cylinder(s: f64) -> Body {
    let b = make_cylinder([0.0; 3], 20.0 * s, 30.0 * s).unwrap();
    let o = order(&b);
    let top = through(&b, &o, [0.0, 0.0, 30.0 * s]);
    let rim = {
        let k = Kernel::default();
        let brep = b.lock();
        let p = Point3::new(12.0 * s, 16.0 * s, 30.0 * s);
        o.edges
            .iter()
            .position(|&e| {
                edge_closest_point(&k, &brep, e, p).is_ok_and(|c| c.closest.distance < 1e-9 * s)
            })
            .unwrap()
    };
    crate::blend::chamfer_sides_ordered(
        &b,
        &o,
        &[rim],
        &[top],
        3.0 * s,
        crate::blend::ChamferSecond::Distance(4.0 * s),
    )
    .unwrap();
    b
}

/// solidcraft#29963: an inward shell thicker than a cylinder's rim chamfer can survive. The
/// chamfer of [`rim_chamfered_cylinder`] is the cone 4 r + 3 z = 158; inset by t it is
/// 4 r + 3 z = 158 - 5 t, which meets the top's inset z = 30 - t at r = 17 - t / 2 and the
/// side's inset r = 20 - t at z = 26 - t / 3. The two circles are one at t = 6: past it the
/// cone has no inset between them, the top's and the side's insets meet in a sharp circle and
/// the cavity is the plain cylinder of radius 20 - t and height 30 - t (open at the bottom).
/// Short of it the cavity is that cylinder less the ring of the triangle section with legs
/// 3 - t / 2 and 4 - 2 t / 3, whose centroid is at r = (17 - t / 2 + 2 (20 - t)) / 3.
///
/// The shell has the outside's side, cone and top, the cavity's side and top with the cone's
/// inset between them or not, and the rim at the bottom: 7 faces short of 6, 6 from there
/// on. Every edge is a whole circle with one vertex or a seam: the outside has 3 circles and
/// 2 seams, the cavity as many with the cone's inset and 2 circles and 1 seam without it. At
/// a hundredth and a thousand times the size, the walls of 6 and 6.5 of them.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_shell_thicker_than_a_rim_chamfer_drops_the_cone_from_its_cavity() {
    all_fixes();
    let cases = [
        (5.9, [7, 10, 6]),
        (6.0, [6, 8, 5]),
        (6.5, [6, 8, 5]),
        (8.0, [6, 8, 5]),
        (10.0, [6, 8, 5]),
    ];
    for (s, walls) in [(0.01, 6.0..=6.5), (1.0, 5.9..=10.0), (1000.0, 6.0..=6.5)] {
        let whole = 11772.0 * PI * s * s * s;
        for (t, counts) in cases.iter().copied().filter(|c| walls.contains(&c.0)) {
            let b = rim_chamfered_cylinder(s);
            assert!(rel(volume(&b), whole) < 1e-9, "{s}: {}", volume(&b));
            let o = order(&b);
            let open = through(&b, &o, [0.0, 0.0, 0.0]);
            shell(&b, &o, &[open], -t * s).unwrap_or_else(|e| panic!("{s}: wall {t}: {e}"));
            let (a, h) = ((3.0 - t / 2.0).max(0.0), (4.0 - 2.0 * t / 3.0).max(0.0));
            let ring = 2.0 * PI * (17.0 - t / 2.0 + 2.0 * (20.0 - t)) / 3.0 * (a * h / 2.0);
            let cavity = PI * (20.0 - t) * (20.0 - t) * (30.0 - t) - ring;
            let want = (11772.0 * PI - cavity) * s * s * s;
            let got = volume(&b);
            assert!((got - want).abs() < 1e-9 * want, "{s}: {t}: {got} {want}");
            assert_eq!(b.counts().unwrap(), counts, "{s}: {t}");
            let failures = b.check(crate::CheckLevel::All).unwrap().failures;
            assert_eq!(failures, 0, "{s}: {t}");
        }
    }
}

/// solidcraft#29963, the chamfer round a hole: a 60 x 60 x 20 block with a hole of radius 5
/// through its middle, the hole's top rim chamfered 1. The chamfer is the cone z - r = 14;
/// inset by t it is z - r = 14 - t √2, which meets the top's inset z = 20 - t at
/// r = 6 + t (√2 - 1) and the hole's inset r = 5 + t at z = 19 - t (√2 - 1): one circle at
/// t = 1 / (2 - √2) = 1.707. Shelled closed by 2 the cavity is the block's inset
/// 56 x 56 x 16 less the hole's, a cylinder of radius 7. The ring the chamfer cut away has
/// the section of area 1/2 with its centroid at r = 16/3, so the body is
/// 72000 - 500 π - 16 π / 3. The outside has the block's 6 faces, the bore and the cone, 17
/// edges (the block's 12, 3 circles, 2 seams) and 11 vertices; the cavity the 6 and the bore,
/// 15 edges and 10 vertices.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_closed_shell_thicker_than_a_holes_rim_chamfer_has_a_plain_bore() {
    all_fixes();
    let hole = make_cylinder([30.0, 30.0, -1.0], 5.0, 22.0).unwrap();
    let b = crate::boolean::boolean(
        make_box([0.0; 3], [60.0, 60.0, 20.0]).unwrap(),
        hole,
        crate::BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let rim = [edge_at(&b, [35.0, 30.0, 20.0])];
    blend(&b, Blend::Chamfer, &rim, &[1.0], &[], Corners::Filled).unwrap();
    let whole = 72000.0 - 500.0 * PI - 16.0 * PI / 3.0;
    assert!(rel(volume(&b), whole) < 1e-9, "{}", volume(&b));
    shell(&b, &order(&b), &[], -2.0).unwrap();
    let want = whole - (56.0 * 56.0 * 16.0 - 49.0 * PI * 16.0);
    assert!(rel(volume(&b), want) < 1e-9, "{} {want}", volume(&b));
    assert_eq!(b.counts().unwrap(), [15, 32, 21]);
    assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0);
}

/// A block from the origin, `size`, less the notch `cut` (x and y) at its far corner where
/// that is not zero, every upright edge rounded `r`, then every edge of its bottom chamfered
/// `d`: straight strips between the sides and the bottom, joined round each corner by a
/// sector of a cone.
fn rounded_block_with_a_chamfered_bottom(size: [f64; 3], cut: [f64; 2], r: f64, d: f64) -> Body {
    let [l, w, h] = size;
    let mut body = make_box([0.0; 3], size).unwrap();
    let mut corners = vec![[0.0, 0.0], [l, 0.0], [0.0, w]];
    if cut == [0.0; 2] {
        corners.push([l, w]);
    } else {
        let (x, y) = (l - cut[0], w - cut[1]);
        let notch = make_box([x, y, -1.0], [cut[0] + 1.0, cut[1] + 1.0, h + 2.0]).unwrap();
        body = crate::boolean::boolean(body, notch, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        corners.extend([[l, y], [x, w], [x, y]]);
    }
    let upright: Vec<usize> = corners
        .iter()
        .map(|&[x, y]| edge_at(&body, [x, y, h / 2.0]))
        .collect();
    blend(&body, Blend::Round, &upright, &[r], &[], Corners::Filled).unwrap();
    let bottom: Vec<usize> = {
        let brep = body.lock();
        let low = |v: solidcore::VertexId| {
            let at = solidcore::topology::vertex::point(&brep, v).unwrap();
            at.z.abs() < 1e-9
        };
        let edges = brep.edge_list();
        let on_bottom = |&i: &usize| {
            brep.edge(edges[i])
                .unwrap()
                .vertices
                .iter()
                .all(|&v| low(v))
        };
        (0..edges.len()).filter(on_bottom).collect()
    };
    assert_eq!(bottom.len(), 2 * corners.len());
    blend(&body, Blend::Chamfer, &bottom, &[d], &[], Corners::Filled).unwrap();
    body
}

/// The volume of [`rounded_block_with_a_chamfered_bottom`] with the radius `r` at its corners
/// and `inner` at its notch's. Its section `d - s` above the bottom is the outline inset by
/// `s`: the sharp outline's area `(l - 2s)(w - 2s)` less the notch, less `(1 - π/4) (r - s)²`
/// at each outward corner (square once `s` reaches `r`), more `(1 - π/4) (inner + s)²` in the
/// notch's.
fn chamfered_bottom_volume(size: [f64; 3], cut: [f64; 2], r: f64, inner: f64, d: f64) -> f64 {
    let [l, w, h] = size;
    let cube = |x: f64| x * x * x;
    let corner = 1.0 - PI / 4.0;
    let notched = cut != [0.0; 2];
    let outward = if notched { 5.0 } else { 4.0 };
    let left = r - r.min(d);
    let block = l * w * h - (l + w) * d * d + 4.0 / 3.0 * d * d * d - cut[0] * cut[1] * h;
    let convex = r * r * (h - d) + (cube(r) - cube(left)) / 3.0;
    let concave = inner * inner * (h - d) + (cube(inner + d) - cube(inner)) / 3.0;
    block - outward * corner * convex + if notched { corner * concave } else { 0.0 }
}

/// Shells [`rounded_block_with_a_chamfered_bottom`] `t` inward for each `(r, d, t)`, open at
/// its top and closed, turned by `turn`, and compares the volume (the hollow is the same
/// shape with every side moved in by `t`: outward corners of `r - t`, the notch's of `r + t`,
/// a chamfer of `d - (2 - √2) t` or none), the counts and the check. The misses.
fn chamfered_bottom_shell_misses(
    size: [f64; 3],
    cut: [f64; 2],
    turn: Option<&crate::affine::Matrix>,
    cases: &[(f64, f64, f64)],
) -> Vec<String> {
    let [l, w, h] = size;
    let sides = if cut == [0.0; 2] { 4 } else { 6 };
    let mut misses = Vec::new();
    for &(r, d, t) in cases {
        let kept = (d - (2.0 - std::f64::consts::SQRT_2) * t).max(0.0);
        // the round corners of the hollow: none but the notch's once the wall reaches r
        let round = if t < r { sides } else { sides - 4 - sides / 6 };
        for open in [true, false] {
            let body = rounded_block_with_a_chamfered_bottom(size, cut, r, d);
            let whole = chamfered_bottom_volume(size, cut, r, r, d);
            assert!(rel(volume(&body), whole) < 1e-9, "r {r}, d {d}: {whole}");
            let o = order(&body);
            let top = face(&body, &o, |bx| bx.min.z > h - 1e-3);
            if let Some(m) = turn {
                body.transform(m).unwrap();
            }
            let floor = if open { t } else { 2.0 * t };
            let hollow = [l - 2.0 * t, w - 2.0 * t, h - floor];
            let want = whole - chamfered_bottom_volume(hollow, cut, (r - t).max(0.0), r + t, kept);
            let opened = if open { vec![top] } else { Vec::new() };
            if let Err(e) = shell(&body, &o, &opened, -t) {
                misses.push(format!("r {r}, d {d}, wall {t}, open {open}: {e:?}"));
                continue;
            }
            // a ring of `n` sides between two flats, and a ring of `n` below it where the
            // chamfer is there
            let (n, outline) = (2 * sides, sides + round);
            let rings = if kept > 0.0 { 2 } else { 1 };
            let counts = [
                2 * n + 2 + rings * outline + 2 - usize::from(open),
                5 * n + (2 * rings + 1) * outline,
                3 * n + (rings + 1) * outline,
            ];
            let report = body.check(crate::CheckLevel::All).unwrap();
            let (got, found) = (volume(&body), body.counts().unwrap());
            if !body.is_manifold_solid().unwrap()
                || report.failures != 0
                || rel(got, want) >= 1e-9
                || found != counts
            {
                misses.push(format!(
                    "r {r}, d {d}, wall {t}, open {open}: {got} for {want}, {found:?} for \
                     {counts:?}, {} failures",
                    report.failures
                ));
            }
        }
    }
    misses
}

/// solidcraft#31609: an inward shell thicker than a chamfer that runs round rounded corners
/// can survive. A chamfer of `d` closes at a wall of `d / (2 - √2)`, 1.707 d, along its
/// straight strips and round its corners' cones alike, so past it the sides' and the bottom's
/// insets meet in one sharp edge of lines and arcs and the hollow is the unchamfered block's.
/// Short of it the chamfer's inset is there, round and all; from a wall of the corners' radius
/// on the corners are sharp too, and from √2 times it the cone has no offset of its own.
#[test]
fn a_shell_thicker_than_a_chamfer_round_rounded_corners_drops_it_from_its_cavity() {
    all_fixes();
    let size = [60.0, 40.0, 20.0];
    let cases = [
        (4.0, 0.5, 0.85),
        (4.0, 0.5, 0.86),
        (4.0, 0.5, 1.0),
        (4.0, 0.5, 4.0),
        (4.0, 0.5, 4.5),
        (4.0, 0.5, 6.0),
        (4.0, 1.0, 1.71),
        (4.0, 1.0, 2.0),
        (2.0, 0.5, 0.86),
        (2.0, 1.0, 2.5),
        (8.0, 1.0, 1.7),
        (8.0, 1.0, 2.0),
        (8.0, 1.0, 8.5),
        // the corner's radius is gone before the chamfer is
        (4.0, 3.0, 5.3),
    ];
    let misses = chamfered_bottom_shell_misses(size, [0.0; 2], None, &cases);
    assert!(misses.is_empty(), "{}", misses.join("\n"));
    let turn = crate::affine::rotation([0.0; 3], [1.0, 2.0, 3.0], 0.7).unwrap();
    let turned = [(4.0, 0.5, 1.0), (2.0, 1.0, 2.5)];
    let misses = chamfered_bottom_shell_misses(size, [0.0; 2], Some(&turn), &turned);
    assert!(misses.is_empty(), "turned:\n{}", misses.join("\n"));
}

/// solidcraft#31609, round a notch's corner too, where the cone opens the other way: the
/// wall's inset has the larger radius there, `r + t`.
#[test]
fn a_shell_thicker_than_a_chamfer_round_a_notch_drops_it_from_its_cavity() {
    all_fixes();
    let cases = [
        (4.0, 0.5, 0.85),
        (4.0, 0.5, 1.0),
        (4.0, 1.0, 2.0),
        (4.0, 0.5, 4.5),
    ];
    let misses = chamfered_bottom_shell_misses([60.0, 40.0, 20.0], [25.0, 15.0], None, &cases);
    assert!(misses.is_empty(), "{}", misses.join("\n"));
}

/// tangency-labs/solidcore#3668, the issue's stand-in: a 60 x 36 x 15 box, its four upright
/// edges rounded 4 and its four bottom edges chamfered 1, shelled with a wall of 3, open at
/// the top and closed, axis-aligned and turned. With c = 4 - π, the body is 14 above the
/// chamfer at 2160 - 16 c and, s from 1 to 0 inside its outline below, the frame
/// ∫ ((60 - 2s)(36 - 2s) - c (4 - s)²) ds = 2160 - 96 + 4/3 - 37 c / 3 in the chamfer:
/// 32102.4630638. The chamfer's inset closes at a wall of 1 / (2 - √2) = 1.707, so the
/// hollow is the 54 x 30 box with corners of 1, 12 high when open (19429.6991118, leaving
/// 12672.7639520) and 9 when closed (14572.2743339, leaving 17530.1887299). The outside has
/// 18 faces (top, bottom, 4 sides, 4 rounds, 4 strips, 4 cones), 40 edges in five rings of
/// 8 and 24 vertices; the hollow 8 walls and a floor (and a ceiling when closed), 24 edges
/// and 16 vertices.
#[test]
fn the_stand_in_shell_of_a_rounded_box_with_a_chamfered_bottom_builds_at_a_wall_of_3() {
    all_fixes();
    let size = [60.0, 36.0, 15.0];
    // the helper's closed form against the sums above
    let whole = chamfered_bottom_volume(size, [0.0; 2], 4.0, 4.0, 1.0);
    assert!(rel(whole, 32_102.463_063_798_38) < 1e-12, "{whole}");
    for (high, left) in [(12.0, 12_672.763_951_955_3), (9.0, 17_530.188_729_916_07)] {
        let hollow = chamfered_bottom_volume([54.0, 30.0, high], [0.0; 2], 1.0, 7.0, 0.0);
        assert!(rel(whole - hollow, left) < 1e-12, "{high}: {hollow}");
    }
    let cases = [(4.0, 1.0, 3.0)];
    let misses = chamfered_bottom_shell_misses(size, [0.0; 2], None, &cases);
    assert!(misses.is_empty(), "{}", misses.join("\n"));
    let turn = crate::affine::rotation([0.0; 3], [1.0, 2.0, 3.0], 0.7).unwrap();
    let misses = chamfered_bottom_shell_misses(size, [0.0; 2], Some(&turn), &cases);
    assert!(misses.is_empty(), "turned:\n{}", misses.join("\n"));
}

/// A second chamfer follows the entire bottom rim of a box with two rounded back corners
/// and an existing bevel along the front. The 1 mm chamfer's side strips have five edges
/// where they meet that bevel. At a wall of 2 the side strips and two corner cones disappear
/// from the cavity, while the second chamfer's front strip still bounds the inner floor.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_shell_drops_chamfer_strips_where_their_ends_meet_another_bevel() {
    use solidcore_record::brep::{Curve, Surface};

    all_fixes();
    let b = make_box([0.0; 3], [60.0, 36.0, 15.0]).unwrap();
    let round = [[0.0, 36.0, 7.5], [60.0, 36.0, 7.5]].map(|at| edge_at(&b, at));
    blend(&b, Blend::Round, &round, &[6.0], &[], Corners::Filled).unwrap();

    let front = edge_at(&b, [30.0, 0.0, 0.0]);
    blend(&b, Blend::Chamfer, &[front], &[4.0], &[], Corners::Filled).unwrap();

    let sqrt2 = std::f64::consts::SQRT_2;
    let arc = 6.0 / sqrt2;
    let rim = [
        [30.0, 4.0, 0.0],
        [0.0, 18.0, 0.0],
        [60.0, 18.0, 0.0],
        [30.0, 36.0, 0.0],
        [6.0 - arc, 30.0 + arc, 0.0],
        [54.0 + arc, 30.0 + arc, 0.0],
    ]
    .map(|at| edge_at(&b, at));
    blend(&b, Blend::Chamfer, &rim, &[1.0], &[], Corners::Filled).unwrap();
    assert_eq!(b.counts().unwrap(), [15, 35, 22]);

    // At height z the bottom chamfer narrows the sides and back by (1 - z)+. The two
    // front bevel lines are y + z = 4 and y + (1 + sqrt(2)) z = 5. Their intersection
    // is at z = 1 / sqrt(2). Between breakpoints the section's area is quadratic,
    // so Simpson's rule integrates it exactly.
    let corner_loss = 2.0 - PI / 2.0;
    let slope = 1.0 + sqrt2;
    let outer_area = |z: f64| {
        let setback = (1.0 - z).max(0.0);
        let front_y = 0.0_f64.max(4.0 - z).max(5.0 - slope * z);
        (60.0 - 2.0 * setback) * (36.0 - setback - front_y) - corner_loss * (6.0 - setback).powi(2)
    };
    let outer: f64 = [0.0, 1.0 / sqrt2, 1.0, 4.0, 15.0]
        .windows(2)
        .map(|span| {
            let (lo, hi) = (span[0], span[1]);
            (hi - lo) * (outer_area(lo) + 4.0 * outer_area((lo + hi) / 2.0) + outer_area(hi)) / 6.0
        })
        .sum();
    assert!(rel(volume(&b), outer) < 1e-9, "{} for {outer}", volume(&b));

    // The front planes move in by two times the lengths of their section normals.
    // At the inner floor z = 2 the first bevel cuts a right triangle with legs 2 sqrt(2).
    // The second cuts an additional triangle of width `extra` and height `extra / sqrt(2)`.
    let extra = 1.0 + 2.0 * (1.0 + slope * slope).sqrt() - 4.0 * sqrt2;
    let cavity =
        13.0 * (56.0 * 32.0 - corner_loss * 16.0) - 56.0 * (4.0 + extra * extra / (2.0 * sqrt2));

    let rotated = b.copy().unwrap();
    let turn =
        crate::affine::rotation([0.0; 3], [0.0, 0.0, 1.0], std::f64::consts::FRAC_PI_4).unwrap();
    rotated.transform(&turn).unwrap();
    let turn_back = crate::affine::inverse(&turn).unwrap();
    let want = outer - cavity;

    // At x = 2 the front bevel's inset runs from the inner floor to the first
    // bevel's inset. Both faces beside that new edge are analytic planes.
    let z = 2.0 + extra / sqrt2;
    let ends = [
        [2.0, 2.0 + 2.0 * sqrt2 + extra, 2.0],
        [2.0, 4.0 + 2.0 * sqrt2 - z, z],
    ];
    let near = |p: [f64; 3], q: [f64; 3]| p.into_iter().zip(q).all(|(p, q)| (p - q).abs() < 1e-8);
    for (body, placement, back) in [
        (&b, "axis-aligned", None),
        (&rotated, "45 degrees about Z", Some(&turn_back)),
    ] {
        let o = order(body);
        let top = face(body, &o, |bx| bx.min.z > 14.999);
        shell(body, &o, &[top], -2.0).unwrap_or_else(|err| panic!("{placement}: {err:?}"));
        let got = volume(body);
        assert!(rel(got, want) < 1e-9, "{placement}: {got} for {want}");
        // The cavity has the rounded rectangle's six sides and two extra front bevels.
        // Its two additional front seams add four vertices and six edges to a rounded prism.
        assert_eq!(body.counts().unwrap(), [24, 59, 38], "{placement}");
        let (record, _) = body.to_record().unwrap();
        assert_eq!(record.shells.len(), 1, "{placement}");
        assert!(body.is_manifold_solid().unwrap(), "{placement}");
        assert_eq!(
            body.check(crate::CheckLevel::All).unwrap().failures,
            0,
            "{placement}"
        );
        // The inverse turn is about the origin, so it carries the axes back too.
        let in_fixture = |p| back.map_or(p, |turn| crate::affine::apply_point(turn, p));
        let new_edge = record
            .edges
            .iter()
            .find(|edge| {
                let [a, b] = edge
                    .vertices
                    .map(|i| in_fixture(record.vertices[i as usize].point));
                (near(a, ends[0]) && near(b, ends[1])) || (near(a, ends[1]) && near(b, ends[0]))
            })
            .unwrap_or_else(|| panic!("{placement}: the clipped edge is missing"));
        assert!(matches!(new_edge.curve, Curve::Line { .. }), "{placement}");
        let mut supports = [false; 2];
        for edge_use in &new_edge.uses {
            let Surface::Plane { u_axis, v_axis, .. } =
                &record.faces[edge_use.face as usize].surface
            else {
                panic!("{placement}: the new edge is on a non-planar face");
            };
            let (u, v) = (in_fixture(*u_axis), in_fixture(*v_axis));
            supports[0] |= u[0].abs() < 1e-8 && v[0].abs() < 1e-8;
            let along_bevel = |axis: [f64; 3]| (axis[1] + slope * axis[2]).abs() < 1e-8;
            supports[1] |= along_bevel(u) && along_bevel(v);
        }
        assert_eq!(new_edge.uses.len(), 2, "{placement}");
        assert_eq!(supports, [true; 2], "{placement}");
    }
}

/// solidcraft#31609: a wall of half the block's height or width has no hollow, and is still
/// refused for that.
#[test]
fn a_shell_of_half_a_chamfered_rounded_block_is_refused() {
    all_fixes();
    for (open, t) in [(false, 10.0), (false, 12.0), (true, 20.0), (true, 25.0)] {
        let body = rounded_block_with_a_chamfered_bottom([60.0, 40.0, 20.0], [0.0; 2], 4.0, 0.5);
        let o = order(&body);
        let top = face(&body, &o, |bx| bx.min.z > 20.0 - 1e-3);
        let opened = if open { vec![top] } else { Vec::new() };
        assert!(shell(&body, &o, &opened, -t).is_err(), "{open}: {t}");
    }
}

/// solidcraft#29963, where the band that closes is not the chamfer. A disc of radius 20 and
/// height 4 with both rims chamfered 1.5 keeps a side 1 high between the cones r + z = 22.5
/// and r - z = 18.5; their insets r ± z = c - t √2 cut the side's inset r = 20 - t at
/// z = 2.5 - t (√2 - 1) and z = 1.5 + t (√2 - 1), one circle at t = 0.5 / (√2 - 1) = 1.207,
/// while each cone still stands between the side and its flat until t = 1.5 / (2 - √2) =
/// 2.56. Shelled closed by 1.5 the cones' insets meet in the ridge r = 20.5 - t √2 at z = 2
/// and the cavity is two frusta of height 2 - t from the flats' circles r = 18.5 - t (√2 - 1)
/// to it. Each chamfer cut a ring of section 1.125 with its centroid at r = 19.5, so the
/// body is (1600 - 87.75) π.
///
/// A tube of radii 10 and 20 and height 30 with both top rims chamfered 4 keeps a flat ring
/// from r = 14 to 16 between the cones z - r = 16 and r + z = 46, whose insets cut the
/// ring's inset at r = 14 + t (√2 - 1) and r = 16 - t (√2 - 1): one circle at
/// t = 1 / (√2 - 1) = 2.41. Shelled closed by 3 the cones' insets meet in the ridge r = 15,
/// and the cavity is the ring from r = 10 + t to 20 - t between z = t and 26 - t (√2 - 1),
/// where the cones' insets leave the walls', with the triangle of base 10 - 2 t and height
/// 5 - t on top, its centroid at r = 15. Each chamfer cut a ring of section 8, their
/// centroids at r = 10 + 4/3 and 20 - 4/3, so the body is (9000 - 480) π.
///
/// Either cavity has one face less than the outside, the band having no inset: 5 and 4
/// faces, 7 and 5 edges, 4 and 3 vertices for the disc; 6 and 5 faces, 10 and 9 edges, 6 and
/// 5 vertices for the tube.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_closed_shell_past_a_band_between_two_rim_chamfers_ends_in_a_ridge() {
    all_fixes();
    let r2 = std::f64::consts::SQRT_2;

    let b = make_cylinder([0.0; 3], 20.0, 4.0).unwrap();
    let rims = [
        edge_at(&b, [12.0, 16.0, 4.0]),
        edge_at(&b, [12.0, 16.0, 0.0]),
    ];
    blend(&b, Blend::Chamfer, &rims, &[1.5; 2], &[], Corners::Filled).unwrap();
    let whole = 1512.25 * PI;
    assert!(rel(volume(&b), whole) < 1e-9, "{}", volume(&b));
    let t = 1.5;
    shell(&b, &order(&b), &[], -t).unwrap();
    let (flat, ridge) = (18.5 - t * (r2 - 1.0), 20.5 - t * r2);
    let cavity = 2.0 * PI * (2.0 - t) / 3.0 * (flat * flat + flat * ridge + ridge * ridge);
    let want = whole - cavity;
    assert!(rel(volume(&b), want) < 1e-9, "{} {want}", volume(&b));
    assert_eq!(b.counts().unwrap(), [9, 12, 7]);
    assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0);

    let bore = make_cylinder([0.0, 0.0, -1.0], 10.0, 32.0).unwrap();
    let b = crate::boolean::boolean(
        make_cylinder([0.0; 3], 20.0, 30.0).unwrap(),
        bore,
        crate::BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let rims = [
        edge_at(&b, [12.0, 16.0, 30.0]),
        edge_at(&b, [6.0, 8.0, 30.0]),
    ];
    blend(&b, Blend::Chamfer, &rims, &[4.0; 2], &[], Corners::Filled).unwrap();
    let whole = 8520.0 * PI;
    assert!(rel(volume(&b), whole) < 1e-9, "{}", volume(&b));
    let t = 3.0;
    shell(&b, &order(&b), &[], -t).unwrap();
    let (inner, outer, top) = (10.0 + t, 20.0 - t, 26.0 - t * (r2 - 1.0));
    let cavity =
        PI * (outer * outer - inner * inner) * (top - t) + 2.0 * PI * 15.0 * (5.0 - t) * (5.0 - t);
    let want = whole - cavity;
    assert!(rel(volume(&b), want) < 1e-9, "{} {want}", volume(&b));
    assert_eq!(b.counts().unwrap(), [11, 19, 11]);
    assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0);
}

/// #24852: the inset circle no longer reaches the opening. The cavity boundary is
/// the radius-t circle about the original edge followed by the circle of radius r-t.
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
#[test]
fn a_round_ended_plate_shells_past_its_opening_mitre() {
    use crate::sweep::{extrude, Curve, DraftCorner};
    all_fixes();
    let c: f64 = 2.8125;
    let r: f64 = 12.8125;
    let theta = det::atan2(12.5, c);
    let profile = [
        Curve::Line {
            start: [0.0, 0.0, 0.0],
            end: [45.0, 0.0, 0.0],
        },
        Curve::Line {
            start: [45.0, 0.0, 0.0],
            end: [45.0, 25.0, 0.0],
        },
        Curve::Line {
            start: [45.0, 25.0, 0.0],
            end: [0.0, 25.0, 0.0],
        },
        Curve::Arc {
            center: [c, 12.5, 0.0],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: r,
            start: PI - theta,
            end: PI + theta,
        },
    ];
    // sqrt(a²-y²) = a cos(asin(y/a)); all transcendental calls use det.
    let integral = |a: f64, y: f64| {
        let angle = det::asin(y / a);
        (y * a * det::cos(angle) + a * a * angle) / 2.0
    };
    // The chord's half-height is 12.5, so sqrt(r²-c²) is exactly 12.5.
    let section = 45.0 * 25.0 + r * r * det::acos(c / r) - c * 12.5;
    // Below the loss of the mitre, retain the old result. Above it, both
    // symmetric openings need the edge tube, including its two end-plane cuts.
    for opening in [0.0_f64, 25.0] {
        for t in [0.2, 0.375, 0.75, 1.5, 3.0] {
            let body = extrude(
                &profile,
                [0.0, 0.0, 1.0],
                27.5,
                0.0,
                DraftCorner::Curvature,
                true,
            )
            .unwrap();
            let o = order(&body);
            let open = face(&body, &o, |b| {
                (b.min().y - opening).abs() < 1e-8 && (b.max().y - opening).abs() < 1e-8
            });
            shell(&body, &o, &[open], -t)
                .unwrap_or_else(|error| panic!("opening {opening}, wall {t}: {error:?}"));
            assert!(body.is_manifold_solid().unwrap());
            let report = body.check(crate::CheckLevel::All).unwrap();
            assert!(
                report.is_valid(),
                "opening {opening}, wall {t}: {}",
                report.text
            );
            let inner_r = r - t;
            let cavity = if t < r - 12.5 {
                (25.0 - t) * (45.0 - t - c) + integral(inner_r, 12.5 - t) - integral(inner_r, -12.5)
            } else {
                let join_y = 12.5 * t / r;
                (45.0 - t) * join_y - integral(t, join_y)
                    + (25.0 - t - join_y) * (45.0 - t - c)
                    + integral(inner_r, 12.5 - t)
                    - integral(inner_r, join_y - 12.5)
            };
            let expected = 27.5 * section - (27.5 - 2.0 * t) * cavity;
            let got = volume(&body);
            assert!(
                rel(got, expected) < 1e-8,
                "opening {opening}, wall {t}: {got} vs {expected}"
            );
        }
    }
}

/// #25577: rotating a rim notch cannot change the shell's volume. The expected
/// value integrates disc sections less their circular lens, as derived in the issue.
#[test]
fn a_cut_sphere_notched_beside_its_meridian_shells_like_a_rotated_notch() {
    crate::test_corpus::rig_fixes();
    for base in [
        [15.87516142891883, 1.9948056561399259, 0.0],
        [14.041320990245964, 7.670808617667248, 0.0],
    ] {
        let sphere = make_sphere([0.0; 3], 20.0).unwrap();
        let cutter = make_box([-30.0, -30.0, 12.0], [60.0, 60.0, 20.0]).unwrap();
        let cut = crate::boolean::boolean(sphere, cutter, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let notch = make_cylinder(base, 2.0, 12.0).unwrap();
        let body = crate::boolean::boolean(cut, notch, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let o = order(&body);
        let top = face(&body, &o, |bx| {
            (bx.min().z - 12.0).abs() < 1e-9 && (bx.max().z - 12.0).abs() < 1e-9
        });
        shell(&body, &o, &[top], -0.8).unwrap();
        let report = body.check(crate::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{}", report.text);
        assert!(body.is_manifold_solid().unwrap());
        let got = volume(&body);
        assert!((got - 3_235.719_686).abs() < 1e-5, "base {base:?}: {got}");
    }
}

/// SolidCraft #14376: corner cylinder lobes on a 30×30×12 box whose concave box-wall boundary
/// sits on `u = 0°/360°` (the `-X` lobes have a single 270° open-arc cylinder face with no seam
/// edge, and a filleted lobe top produces an open 270° `SurfOfRevolution` whose extension is
/// capped at 22.5°). Turning open-arc seams (and widening open revolutions to 360° with their
/// seam in the unused angular gap) lets inward shells succeed cleanly for unfilleted and filleted
/// corner lobes.
#[test]
#[allow(clippy::disallowed_methods)] // independent closed-form oracle
fn box_with_corner_cylinder_lobes_shells_unfilleted_and_filleted() {
    all_fixes();
    let sym = [(-15.0, 15.0), (15.0, 15.0), (15.0, -15.0), (-15.0, -15.0)];
    let asym = [(-15.0, 15.0), (16.5, 15.0), (15.0, -15.0), (-15.0, -15.0)];

    let build_lobed_box = |centers: &[(f64, f64)], fil_r: Option<f64>| {
        let mut body = make_box([-15.0, -15.0, 0.0], [30.0, 30.0, 12.0]).unwrap();
        for &(cx, cy) in centers {
            let cyl = make_cylinder([cx, cy, 0.0], 5.0, 6.0).unwrap();
            body = crate::boolean::boolean(body, cyl, crate::BooleanOp::Union)
                .unwrap()
                .unwrap();
        }
        if let Some(r) = fil_r {
            let edges: Vec<usize> = {
                let b = body.lock();
                b.edge_list()
                    .iter()
                    .enumerate()
                    .filter_map(|(idx, &e)| {
                        let (Some(va), Some(vb)) =
                            solidcore::topology::edge::start_end_vertices(&b, e).ok()?
                        else {
                            return None;
                        };
                        let pa = b.vertex(va).ok()?.point;
                        let pb = b.vertex(vb).ok()?.point;
                        if (pa.z - 6.0).abs() > 1e-6 || (pb.z - 6.0).abs() > 1e-6 {
                            return None;
                        }
                        let crv = b.edge(e).ok()?.curve.as_ref()?;
                        matches!(crv.kind(), solidcore::curve::curve::CurveKind::Ellipse(_))
                            .then_some(idx)
                    })
                    .collect()
            };
            let radii = vec![r; edges.len()];
            blend(&body, Blend::Round, &edges, &radii, &[], Corners::Filled).unwrap();
        }
        body
    };

    // Unfilleted symmetric 4-lobe box: compare against exact closed-form volume.
    for t in [1.0_f64, 2.0] {
        let body = build_lobed_box(&sym, None);
        let o = order(&body);
        let top = face(&body, &o, |b| {
            (b.min().z - 12.0).abs() < 1e-9 && (b.max().z - 12.0).abs() < 1e-9
        });
        shell(&body, &o, &[top], -t).unwrap_or_else(|e| panic!("sym unfilleted t={t}: {e:?}"));
        assert!(body.is_manifold_solid().unwrap(), "sym unfilleted t={t}");
        let rep = body.check(crate::CheckLevel::All).unwrap();
        assert!(rep.is_valid(), "sym unfilleted t={t}: {}", rep.text);

        let r = 5.0 - t;
        let v_out = 30.0 * 30.0 * 12.0 + 3.0 * PI * 25.0 * 6.0;
        let lobe_extra =
            0.75 * PI * r * r + t * (r * r - t * t).sqrt() + r * r * (t / r).asin() - t * t;
        let v_cav = (12.0 - t) * (30.0 - 2.0 * t).powi(2) + (6.0 - 2.0 * t) * 4.0 * lobe_extra;
        let expected = v_out - v_cav;
        let got = volume(&body);
        assert!(
            rel(got, expected) < 1e-7,
            "sym unfilleted t={t}: got {got} vs analytic {expected}"
        );
    }

    // Filleted symmetric 4-lobe boxes (R2.0 at t=2.0, R2.4 at t=1.0, R2.5 at t=1.0 and t=1.5)
    // and asymmetric (16.5, 15) corner lobe within its geometric wall-thickness limits.
    for (label, centers, fil_r, t) in [
        ("sym_fil2.0_t2.0", &sym[..], Some(2.0), 2.0),
        ("sym_fil2.4_t1.0", &sym[..], Some(2.4), 1.0),
        ("sym_fil2.5_t1.0", &sym[..], Some(2.5), 1.0),
        ("sym_fil2.5_t1.5", &sym[..], Some(2.5), 1.5),
        ("asym_unfil_t1.0", &asym[..], None, 1.0),
        ("asym_fil2.5_t0.8", &asym[..], Some(2.5), 0.8),
    ] {
        let body = build_lobed_box(centers, fil_r);
        let v_before = volume(&body);
        let o = order(&body);
        let top = face(&body, &o, |b| {
            (b.min().z - 12.0).abs() < 1e-9 && (b.max().z - 12.0).abs() < 1e-9
        });
        shell(&body, &o, &[top], -t).unwrap_or_else(|e| panic!("{label}: {e:?}"));
        assert!(body.is_manifold_solid().unwrap(), "{label}: not manifold");
        let rep = body.check(crate::CheckLevel::All).unwrap();
        assert!(rep.is_valid(), "{label}: invalid: {}", rep.text);
        let v_after = volume(&body);
        // Inner cavity strictly exceeds the box cavity `(12 - t)(30 - 2t)^2` and stays strictly
        // below the full outer solid.
        let min_cav = (12.0 - t) * (30.0 - 2.0 * t).powi(2);
        assert!(
            v_after > 0.0 && v_after < v_before - min_cav,
            "{label}: unexpected volume {v_after} vs v_before={v_before}, min_cav={min_cav}"
        );
    }
}

/// A radius-5 cylinder cut on y=-4 has a six-wide opening: its generators
/// start at x=-3 and x=3. Their edge tubes leave width 6-2t, strictly positive
/// only for t<3, even though the cylinder itself permits an inset up to 5.
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
#[test]
fn opposing_opening_tubes_refuse_when_their_original_rails_meet() {
    use crate::error::OffsetRefusal;
    use crate::sweep::{extrude, Curve, DraftCorner};
    all_fixes();
    let angle = det::atan2(4.0, 3.0);
    let profile = [
        Curve::Line {
            start: [-3.0, -4.0, 0.0],
            end: [3.0, -4.0, 0.0],
        },
        Curve::Arc {
            center: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: 5.0,
            start: -angle,
            end: PI + angle,
        },
    ];
    for t in [2.99, 3.0, 3.01] {
        let body = extrude(
            &profile,
            [0.0, 0.0, 1.0],
            20.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        let o = order(&body);
        let open = face(&body, &o, |b| {
            (b.min().y + 4.0).abs() < 1e-8 && (b.max().y + 4.0).abs() < 1e-8
        });
        let result = shell(&body, &o, &[open], -t);
        if t < 3.0 {
            result.unwrap();
            assert!(body.is_manifold_solid().unwrap());
            let report = body.check(crate::CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{}", report.text);
        } else {
            match result {
                Err(Error::OffsetRefused {
                    face: Some(f),
                    why: OffsetRefusal::FaceCloses { largest },
                }) => {
                    assert_eq!(f, open);
                    assert!((largest - 3.0).abs() < 1e-12, "{largest}");
                }
                other => panic!("wall {t}: {other:?}"),
            }
        }
    }
}

/// Regression test for #15480: a full-turn revolved diameter adapter (two cylinders joined by a
/// G1-tangent cubic Bézier spline) must allow offsetting all three lateral walls together (+3 mm
/// and -3 mm) and performing an outside shell (walls +3 mm minus open caps pushed +7 mm), both
/// directly after `revolve` (`SurfOfRevolution` wall) and after a record round-trip (`BSpline` ->
/// `OffsetSurface` wall, as SolidCraft passes between features).
#[test]
fn revolved_spline_adapter_outside_shell_and_wall_offset() {
    use crate::boolean::{boolean, BooleanOp};
    use crate::check::CheckLevel;
    use crate::sweep::{revolve, Curve};
    all_fixes();

    let p0 = [25.0_f64, 20.0];
    let p1 = [25.000_000_000_008_5_f64, 31.040_685_563_571_63];
    let p2 = [15.0_f64, 44.959_314_436_428_37];
    let p3 = [15.0_f64, 60.0];
    let profile = [
        Curve::Line {
            start: [0.0, 0.0, 0.0],
            end: [-p0[0], 0.0, 0.0],
        },
        Curve::Line {
            start: [-p0[0], 0.0, 0.0],
            end: [-p0[0], 0.0, p0[1]],
        },
        Curve::Nurbs {
            degree: 3,
            points: vec![
                [-p0[0], 0.0, p0[1], 1.0],
                [-p1[0], 0.0, p1[1], 1.0],
                [-p2[0], 0.0, p2[1], 1.0],
                [-p3[0], 0.0, p3[1], 1.0],
            ],
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        },
        Curve::Line {
            start: [-p3[0], 0.0, p3[1]],
            end: [-p3[0], 0.0, 80.0],
        },
        Curve::Line {
            start: [-p3[0], 0.0, 80.0],
            end: [0.0, 0.0, 80.0],
        },
        Curve::Line {
            start: [0.0, 0.0, 80.0],
            end: [0.0, 0.0, 0.0],
        },
    ];

    // Independent mathematical volume oracle: exact cylinders + fine frustum integral of the
    // exact parallel curve `(r(t), z(t)) + d * n(t)` along the cubic Bézier transition.
    let sqrt_approx = |s: f64| -> f64 {
        let mut x = s;
        for _ in 0..32 {
            x = 0.5 * (x + s / x);
        }
        x
    };
    let expected_volume = |d: f64| -> f64 {
        let r_bot = 25.0 + d;
        let r_top = 15.0 + d;
        let v_cyl = PI * (r_bot * r_bot * 20.0 + r_top * r_top * 20.0);
        let steps = 4000_usize;
        let eval_off = |i: usize| -> (f64, f64) {
            let t = i as f64 / steps as f64;
            let u = 1.0 - t;
            let u2 = u * u;
            let t2 = t * t;
            let r = u2 * u * p0[0] + 3.0 * u2 * t * p1[0] + 3.0 * u * t2 * p2[0] + t2 * t * p3[0];
            let z = u2 * u * p0[1] + 3.0 * u2 * t * p1[1] + 3.0 * u * t2 * p2[1] + t2 * t * p3[1];
            let dr =
                3.0 * (u2 * (p1[0] - p0[0]) + 2.0 * u * t * (p2[0] - p1[0]) + t2 * (p3[0] - p2[0]));
            let dz =
                3.0 * (u2 * (p1[1] - p0[1]) + 2.0 * u * t * (p2[1] - p1[1]) + t2 * (p3[1] - p2[1]));
            let ds = sqrt_approx(dr * dr + dz * dz);
            (r + d * (dz / ds), z - d * (dr / ds))
        };
        let mut v_spline = 0.0;
        let mut prev = eval_off(0);
        for i in 1..=steps {
            let cur = eval_off(i);
            v_spline +=
                (PI / 3.0) * (cur.1 - prev.1) * (prev.0 * prev.0 + prev.0 * cur.0 + cur.0 * cur.0);
            prev = cur;
        }
        v_cyl + v_spline
    };

    let want_base = expected_volume(0.0);
    let want_outer = expected_volume(3.0);
    let want_inner = expected_volume(-3.0);
    let want_shell = want_outer - want_base;
    let want_inward_shell = want_base - want_inner;

    let body_raw = revolve(&profile, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 2.0 * PI, true).unwrap();
    let (rec, _) = body_raw.to_record().unwrap();
    let (body_rt, _) = Body::from_record(&rec, true).unwrap();

    for (label, body) in [("raw", &body_raw), ("roundtrip", &body_rt)] {
        let o = order(body);
        let mut walls = Vec::new();
        let mut caps = Vec::new();
        {
            let b = body.lock();
            for (idx, &f) in o.faces.iter().enumerate() {
                let s = b.face(f).unwrap().surface.as_ref().unwrap();
                if matches!(s.kind(), solidcore::surface::surface::SurfaceKind::Plane(_)) {
                    caps.push(idx);
                } else {
                    walls.push(idx);
                }
            }
        }
        assert_eq!(walls.len(), 3, "{label}");
        assert_eq!(caps.len(), 2, "{label}");

        let outer = body.copy().unwrap();
        let oo = order(&outer);
        offset_faces(&outer, &oo, &walls, 3.0)
            .unwrap_or_else(|e| panic!("{label} walls +3: {e:?}"));
        assert!(outer.is_manifold_solid().unwrap(), "{label} outer manifold");
        let outer_vol = outer.volume(1e-8).unwrap();
        assert!(
            (outer_vol - want_outer).abs() < 1e-2,
            "{label} outer vol {outer_vol} vs {want_outer}"
        );

        let cavity = body.copy().unwrap();
        let oc = order(&cavity);
        offset_faces(&cavity, &oc, &caps, 7.0).unwrap_or_else(|e| panic!("{label} caps +7: {e:?}"));

        let shelled = boolean(outer, cavity, BooleanOp::Subtract)
            .unwrap_or_else(|e| panic!("{label} subtract: {e:?}"))
            .expect("outside shell produced empty body");
        assert!(
            shelled.is_manifold_solid().unwrap(),
            "{label} shell manifold"
        );
        let report = shelled.check(CheckLevel::All).unwrap();
        assert_eq!(report.failures, 0, "{label} check: {}", report.text);
        let shell_vol = shelled.volume(1e-8).unwrap();
        assert!(
            (shell_vol - want_shell).abs() < 1e-2,
            "{label} shell vol {shell_vol} vs {want_shell}"
        );

        let inner = body.copy().unwrap();
        let oi = order(&inner);
        offset_faces(&inner, &oi, &walls, -3.0)
            .unwrap_or_else(|e| panic!("{label} walls -3: {e:?}"));
        assert!(inner.is_manifold_solid().unwrap(), "{label} inner manifold");
        let inner_vol = inner.volume(1e-8).unwrap();
        assert!(
            (inner_vol - want_inner).abs() < 1e-2,
            "{label} inner vol {inner_vol} vs {want_inner}"
        );

        let inner_cavity = inner.copy().unwrap();
        let oic = order(&inner_cavity);
        let mut inner_caps = Vec::new();
        {
            let b = inner_cavity.lock();
            for (idx, &f) in oic.faces.iter().enumerate() {
                let s = b.face(f).unwrap().surface.as_ref().unwrap();
                if matches!(s.kind(), solidcore::surface::surface::SurfaceKind::Plane(_)) {
                    inner_caps.push(idx);
                }
            }
        }
        assert_eq!(inner_caps.len(), 2, "{label} inner caps");
        offset_faces(&inner_cavity, &oic, &inner_caps, 7.0)
            .unwrap_or_else(|e| panic!("{label} inner caps +7: {e:?}"));
        let inward_shelled = boolean(body.copy().unwrap(), inner_cavity, BooleanOp::Subtract)
            .unwrap_or_else(|e| panic!("{label} inward subtract: {e:?}"))
            .expect("inward shell produced empty body");
        assert!(
            inward_shelled.is_manifold_solid().unwrap(),
            "{label} inward shell manifold"
        );
        let inward_report = inward_shelled.check(CheckLevel::All).unwrap();
        assert_eq!(
            inward_report.failures, 0,
            "{label} inward check: {}",
            inward_report.text
        );
        let inward_vol = inward_shelled.volume(1e-8).unwrap();
        assert!(
            (inward_vol - want_inward_shell).abs() < 1e-2,
            "{label} inward shell vol {inward_vol} vs {want_inward_shell}"
        );
    }
}

/// A solid with a cavity offsets shell by shell (tangency-labs/solidcore#3526): the 20 mm cube
/// about the origin less the ball of radius 5 grown by 1 is the rounded 22 mm cube less the
/// ball of radius 4, and shrunk by 1 the 18 mm cube less the ball of radius 6. Closed forms:
/// the rounded box (a, b, c, d) has volume abc + 2(ab + bc + ca) d + pi (a + b + c) d^2 +
/// 4/3 pi d^3 and area 2(ab + bc + ca) + 2 pi (a + b + c) d + 4 pi d^2; the ball 4/3 pi r^3 and
/// 4 pi r^2. The cavity used to be lost: the result was the cube's offset alone.
#[test]
fn a_cavity_offsets_the_other_way() {
    all_fixes();
    let hollow = || {
        crate::boolean::boolean(
            make_box([-10.0; 3], [20.0; 3]).unwrap(),
            make_sphere([0.0; 3], 5.0).unwrap(),
            crate::BooleanOp::Subtract,
        )
        .unwrap()
        .unwrap()
    };
    let ball = |r: f64| (4.0 / 3.0 * PI * r * r * r, 4.0 * PI * r * r);
    let s = 20.0f64;
    let rounded = (
        s * s * s + 6.0 * s * s + 3.0 * PI * s + 4.0 / 3.0 * PI,
        6.0 * s * s + 6.0 * PI * s + 4.0 * PI,
    );
    for (d, round, (v, a)) in [
        (
            1.0,
            true,
            (rounded.0 - ball(4.0).0, rounded.1 + ball(4.0).1),
        ),
        (
            -1.0,
            true,
            (
                18.0 * 18.0 * 18.0 - ball(6.0).0,
                6.0 * 18.0 * 18.0 + ball(6.0).1,
            ),
        ),
        (
            -1.0,
            false,
            (
                18.0 * 18.0 * 18.0 - ball(6.0).0,
                6.0 * 18.0 * 18.0 + ball(6.0).1,
            ),
        ),
    ] {
        let x = hollow();
        offset_solid(&x, d, round).unwrap();
        let area = x.area(1e-10).unwrap();
        assert!(rel(volume(&x), v) < 1e-9, "d {d}: V {} vs {v}", volume(&x));
        assert!(rel(area, a) < 1e-9, "d {d}: A {area} vs {a}");
        assert!(x.check(crate::CheckLevel::All).unwrap().is_valid(), "d {d}");
    }
}

/// solidcraft#33641 (found by SCX's truth catalogue, brett19): the block 40 x 30 x 20 less a
/// blind hole r 5 about (c, c) from z = 10 up through the top, offset -2 with its edges rounded.
/// The inset is the points at least 2 inside: the block inset, [2, 38] x [2, 28] x [2, 18], less
/// the hole grown by 2: the cylinder r 7 from z = 10 up, and below it to z = 8 the disc swept by
/// the floor's rim tube, radius 5 + 2 cos t at z = 10 - 2 sin t. Each slice takes the part of its
/// disc with x, y >= 2: the disc less its two segments past x = 2 and y = 2 (each
/// r^2 acos(h / r) - h sqrt(r^2 - h^2), h = c - 2), plus their overlap past the corner where the
/// corner (2, 2) lies inside the disc (r^2 > 2 h^2): F(w) - F(h) - h (w - h), w = sqrt(r^2 - h^2),
/// F(u) = (u sqrt(r^2 - u^2) + r^2 asin(u / r)) / 2. With the hole at (6.5, 6.5) its offset
/// reaches past the block's inset corner (r 7 > 4.5 sqrt 2): the merge closed the lens between
/// the corner's two inset walls and the hole's offset beyond the corner as a lump of its own,
/// kept (3.47 more, two solids). At (6.5, 15) only x = 2 is reached and the overlap is empty.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_rounded_inset_of_a_hole_near_a_corner_keeps_no_lump_past_the_corner() {
    all_fixes();
    let removed = |cx: f64, cy: f64, r: f64| {
        let seg = |h: f64| {
            if h >= r {
                0.0
            } else {
                r * r * (h / r).acos() - h * (r * r - h * h).sqrt()
            }
        };
        let (hx, hy) = (cx - 2.0, cy - 2.0);
        let corner = if hx * hx + hy * hy < r * r {
            // the disc's part with x < 2 and y < 2: u = c - x from hx to the circle at y = 2
            let w = (r * r - hy * hy).sqrt();
            let big_f =
                |u: f64| 0.5 * (u * (r * r - u * u).max(0.0).sqrt() + r * r * (u / r).asin());
            big_f(w) - big_f(hx) - hy * (w - hx)
        } else {
            0.0
        };
        PI * r * r - seg(hx) - seg(hy) + corner
    };
    for (cx, cy) in [(6.5, 6.5), (6.5, 15.0)] {
        let blk = make_box([0.0; 3], [40.0, 30.0, 20.0]).unwrap();
        let hole = make_cylinder([cx, cy, 10.0], 5.0, 20.0).unwrap();
        let b = crate::boolean::boolean(blk, hole, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        // the tube's slices by its angle t (dz = 2 cos t dt), split where the overlap starts
        let tube = |t: f64| removed(cx, cy, 5.0 + 2.0 * t.cos()) * 2.0 * t.cos();
        let reach = (cx - 2.0).hypot(cy - 2.0);
        let kink = if reach > 5.0 && reach < 7.0 {
            ((reach - 5.0) / 2.0).acos()
        } else {
            0.0
        };
        let below = integral(0.0, kink, tube) + integral(kink, PI / 2.0, tube);
        let want = 36.0 * 26.0 * 16.0 - 8.0 * removed(cx, cy, 7.0) - below;
        offset_solid(&b, -2.0, true).unwrap_or_else(|e| panic!("({cx}, {cy}): {e:?}"));
        let got = volume(&b);
        assert!(rel(got, want) < 1e-9, "({cx}, {cy}): V {got} vs {want}");
        assert_eq!(b.solid_count().unwrap(), 1, "({cx}, {cy})");
        let report = b.check(crate::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "({cx}, {cy}): {}", report.text);
        if cx == cy {
            // the issue's figures: the body less the inset, 9391.829824066
            let body = 24_000.0 - PI * 25.0 * 10.0;
            assert!(
                (body - want - 9_391.829_824_066).abs() < 1e-6,
                "{}",
                body - want
            );
        }
    }
}

/// A torus grown past its hole is its tube's section outside the axis turned about the axis
/// (tangency-labs/solidcore#3526): R 4, r 2 grown by 3 is the disk of radius t = 5 about the
/// point 4 from the axis, cut at the axis (a segment of half-chord h = 3 lost), turned a whole
/// turn. Pappus: `V = 2 pi (pi t^2 R - S x_S)`, with `S = t^2 acos(R/t) - R h` the segment's
/// area and `x_S = R - 2 h^3 / (3 S)` its centroid's distance from the axis (negative: past
/// it); `A = 2 pi L x_L` for the kept arc, `L = 2 t a` and `x_L = R + t sin(a) / a`,
/// `a = acos(-R/t)`.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_torus_grown_past_its_hole_is_trimmed_at_its_axis() {
    all_fixes();
    let (big, t) = (4.0f64, 5.0f64);
    let h = det::sqrt(t * t - big * big);
    let seg = t * t * det::acos(big / t) - big * h;
    let seg_x = big - 2.0 * h * h * h / (3.0 * seg);
    let v = 2.0 * PI * (PI * t * t * big - seg * seg_x);
    let half = det::acos(-big / t);
    let a = 2.0 * PI * (2.0 * t * half) * (big + t * det::sin(half) / half);
    let x = crate::make_torus([0.0; 3], big, 2.0).unwrap();
    offset_solid(&x, 3.0, true).unwrap();
    let area = x.area(1e-10).unwrap();
    assert!(rel(volume(&x), v) < 1e-9, "V {} vs {v}", volume(&x));
    assert!(rel(area, a) < 1e-9, "A {area} vs {a}");
    assert!(x.check(crate::CheckLevel::All).unwrap().is_valid());
}

/// The torus of the test above, its one face moved 3 out (Offset Face of every face of the
/// solid): the move is the solid's offset, the same apple trimmed at the axis, by the same
/// closed form, and not the tube crossing itself through the axis, which the general move
/// keeps and refuses. Moved 1, short of the hole, it is the torus of tube 3 (Pappus,
/// `V = 2 pi^2 R t^2`, `A = 4 pi^2 R t`), as before.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_torus_face_moved_past_its_hole_is_trimmed_at_its_axis() {
    all_fixes();
    let (big, t) = (4.0f64, 5.0f64);
    let h = det::sqrt(t * t - big * big);
    let seg = t * t * det::acos(big / t) - big * h;
    let seg_x = big - 2.0 * h * h * h / (3.0 * seg);
    let v = 2.0 * PI * (PI * t * t * big - seg * seg_x);
    let half = det::acos(-big / t);
    let a = 2.0 * PI * (2.0 * t * half) * (big + t * det::sin(half) / half);
    let x = crate::make_torus([0.0; 3], big, 2.0).unwrap();
    let o = order(&x);
    offset_faces(&x, &o, &[0], 3.0).unwrap();
    let area = x.area(1e-10).unwrap();
    assert!(rel(volume(&x), v) < 1e-9, "V {} vs {v}", volume(&x));
    assert!(rel(area, a) < 1e-9, "A {area} vs {a}");
    assert!(x.check(crate::CheckLevel::All).unwrap().is_valid());

    let short = crate::make_torus([0.0; 3], big, 2.0).unwrap();
    let o = order(&short);
    offset_faces(&short, &o, &[0], 1.0).unwrap();
    let t = 3.0f64;
    let (v, a) = (2.0 * PI * PI * big * t * t, 4.0 * PI * PI * big * t);
    assert!(rel(volume(&short), v) < 1e-9, "V {} vs {v}", volume(&short));
    let area = short.area(1e-10).unwrap();
    assert!(rel(area, a) < 1e-9, "A {area} vs {a}");
}

/// Thickening a closed single-shell sheet produces a hollow two-shell solid (solidcraft#2693):
/// outer shell facing outward, inner shell facing into the void cavity. Tested against exact
/// closed-form volumes and areas on a sphere, a cube, a circular torus, and an inside-out box,
/// plus clear refusals when thickness exceeds curvature or leaves no room.
#[test]
fn closed_sheet_thickens_into_two_shell_hollow_solid() {
    all_fixes();

    let check_hollow = |b: &Body, want_v: f64, want_a: f64, label: &str| {
        assert!(
            b.is_manifold_solid().unwrap(),
            "{label}: not manifold solid"
        );
        let (rec, _) = b.to_record().unwrap();
        assert_eq!(
            rec.shells.len(),
            2,
            "{label}: expected 2 shells, got {}",
            rec.shells.len()
        );
        assert_eq!(
            rec.regions.len(),
            3,
            "{label}: expected infinite + solid + void"
        );
        assert!(
            !rec.regions[1].void && rec.regions[2].void,
            "{label}: {:?}",
            rec.regions
        );
        assert!(
            rel(volume(b), want_v) < 1e-9,
            "{label}: V {} vs {want_v}",
            volume(b)
        );
        let area = b.area(1e-10).unwrap();
        assert!(rel(area, want_a) < 1e-9, "{label}: A {area} vs {want_a}");
        assert!(
            b.check(crate::CheckLevel::All).unwrap().is_valid(),
            "{label}: check failed"
        );
    };

    // Sphere R = 10: outward +2, inward -2, symmetric 2 (±1).
    let sphere_v = |r: f64| (4.0 / 3.0) * PI * r * r * r;
    let sphere_a = |r: f64| 4.0 * PI * r * r;
    for (t, sym, ro, ri, label) in [
        (2.0, false, 12.0, 10.0, "sphere +2"),
        (-2.0, false, 10.0, 8.0, "sphere -2"),
        (2.0, true, 11.0, 9.0, "sphere sym 2"),
    ] {
        let s = make_sphere([0.0; 3], 10.0).unwrap();
        thicken_closed(&s, t, sym).unwrap();
        check_hollow(
            &s,
            sphere_v(ro) - sphere_v(ri),
            sphere_a(ro) + sphere_a(ri),
            label,
        );
        assert_eq!(s.counts().unwrap()[0], 2, "{label}");
    }

    // Cube 20x20x20: outward +2 (extended corners), inward -2, symmetric 2 (±1).
    let cube_v = |a: f64| a * a * a;
    let cube_a = |a: f64| 6.0 * a * a;
    for (t, sym, ao, ai, label) in [
        (2.0, false, 24.0, 20.0, "cube +2"),
        (-2.0, false, 20.0, 16.0, "cube -2"),
        (2.0, true, 22.0, 18.0, "cube sym 2"),
    ] {
        let c = make_box([0.0; 3], [20.0; 3]).unwrap();
        thicken_closed(&c, t, sym).unwrap();
        check_hollow(&c, cube_v(ao) - cube_v(ai), cube_a(ao) + cube_a(ai), label);
        assert_eq!(c.counts().unwrap(), [12, 24, 16], "{label}");
    }

    // Circular torus R = 20, r = 4: outward +1, inward -1, symmetric 2 (±1).
    let torus_v = |r: f64| 2.0 * PI * PI * 20.0 * r * r;
    let torus_a = |r: f64| 4.0 * PI * PI * 20.0 * r;
    for (t, sym, ro, ri, label) in [
        (1.0, false, 5.0, 4.0, "torus +1"),
        (-1.0, false, 4.0, 3.0, "torus -1"),
        (2.0, true, 5.0, 3.0, "torus sym 2"),
    ] {
        let tor = crate::make_torus([0.0; 3], 20.0, 4.0).unwrap();
        thicken_closed(&tor, t, sym).unwrap();
        check_hollow(
            &tor,
            torus_v(ro) - torus_v(ri),
            torus_a(ro) + torus_a(ri),
            label,
        );
        assert_eq!(tor.counts().unwrap()[0], 2, "{label}");
    }

    // Inside-out closed cube (all faces oriented inward): +2 grows inward along its normals,
    // -2 grows outward against its normals, symmetric 2 grows ±1.
    let inside_out_cube = || {
        let (mut rec, _) = make_box([0.0; 3], [20.0; 3]).unwrap().to_record().unwrap();
        if let solidcore_record::brep::Shell::Faces { faces, .. } = &mut rec.shells[0] {
            for f in faces {
                f.forward = !f.forward;
            }
        }
        let rec = rec.canonical().unwrap().brep;
        Body::from_record(&rec, true).unwrap().0
    };
    for (t, sym, ao, ai, label) in [
        (2.0, false, 20.0, 16.0, "inside-out cube +2"),
        (-2.0, false, 24.0, 20.0, "inside-out cube -2"),
        (2.0, true, 22.0, 18.0, "inside-out cube sym 2"),
    ] {
        let c = inside_out_cube();
        thicken_closed(&c, t, sym).unwrap();
        check_hollow(&c, cube_v(ao) - cube_v(ai), cube_a(ao) + cube_a(ai), label);
    }

    // Thickness too large for curvature / room is refused clearly.
    for (t, sym) in [(-10.0, false), (-12.0, false), (20.0, true), (24.0, true)] {
        let s = make_sphere([0.0; 3], 10.0).unwrap();
        assert!(
            thicken_closed(&s, t, sym).is_err(),
            "sphere R=10 t={t} sym={sym} must be refused"
        );
    }
    for (t, sym) in [(-10.0, false), (-12.0, false), (22.0, true)] {
        let c = make_box([0.0; 3], [20.0; 3]).unwrap();
        assert_eq!(
            thicken_closed(&c, t, sym),
            Err(Error::NoRoom),
            "cube 20 t={t} sym={sym}"
        );
    }
    for (t, sym) in [(-4.0, false), (-5.0, false), (10.0, true)] {
        let tor = crate::make_torus([0.0; 3], 20.0, 4.0).unwrap();
        assert!(
            thicken_closed(&tor, t, sym).is_err(),
            "torus r=4 t={t} sym={sym} must be refused"
        );
    }

    // Open sheet and already-hollow two-shell solid are refused as Argument by thicken_closed.
    let p = plate();
    assert_eq!(thicken_closed(&p, 2.0, false), Err(Error::Argument));
    let hollow = make_box([0.0; 3], [20.0; 3]).unwrap();
    thicken_closed(&hollow, -2.0, false).unwrap();
    assert_eq!(thicken_closed(&hollow, 1.0, false), Err(Error::Argument));
}

/// #26102: a bracket with a base, an end wall, a triangular gusset between them, and R 4 root
/// rounds where the gusset meets the base and the wall drafts 1.5° about `z = 0` in every
/// root-round configuration, matching the exact post-draft blend oracle for each:
/// - base root round only (side edge along the 45° gusset slope shortens during removal);
/// - both root rounds, drafting only the planar vertical walls (both rounds removed via
///   neighbour-trimming and reblended without being mistaken for a passed notch);
/// - both root rounds, drafting the vertical walls together with the vertical wall root round
///   as a cone (the exact `#26102` script: base root round removed against the cylindrical wall
///   root round and reblended).
#[test]
#[allow(clippy::disallowed_methods)] // closed-form pick point for drafted edge, not ops geometry
fn gusset_bracket_with_root_rounds_drafts_all_configurations() {
    use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};
    all_fixes();

    let angle = 1.5 * PI / 180.0;
    let tan_a = det::tan(angle);
    let cross_z = |u: [f64; 3], v: [f64; 3]| u[0] * v[1] - u[1] * v[0];

    let build_sharp = || -> Body {
        let base = make_box([-60.0, -40.0, 0.0], [120.0, 80.0, 10.0]).unwrap();
        let wall = make_box([-60.0, -40.0, 10.0], [10.0, 80.0, 80.0]).unwrap();
        let bw = crate::boolean::boolean(base, wall, crate::BooleanOp::Union)
            .unwrap()
            .unwrap();
        let plane = Plane {
            origin: Vec3::ZERO,
            x: Vec3::X,
            y: Vec3::Z,
        };
        let tri = Region2 {
            outer: Loop2::polygon(&[
                Vec2::new(-50.0, 10.0),
                Vec2::new(20.0, 10.0),
                Vec2::new(-50.0, 80.0),
            ]),
            holes: vec![],
        };
        let gusset = crate::prism::extrude_planar_regions(&plane, &[tri], -4.0, 4.0).unwrap();
        crate::boolean::boolean(bw, gusset, crate::BooleanOp::Union)
            .unwrap()
            .unwrap()
    };

    let draft_vertical = |body: &Body, include_wall_round: bool| {
        let o = order(body);
        let (rec, _) = body.to_record().unwrap();
        let k = Kernel::default();
        let mut draft_faces = Vec::new();
        for (idx, f) in rec.faces.iter().enumerate() {
            let pick =
                if let solidcore_record::brep::Surface::Plane { u_axis, v_axis, .. } = &f.surface {
                    cross_z(*u_axis, *v_axis).abs() < 1e-6
                } else {
                    let bx = face_bounding_box(&k, &body.lock(), o.faces[idx], true).unwrap();
                    include_wall_round && (bx.max().z - bx.min().z) > 30.0
                };
            if pick {
                draft_faces.push(idx);
            }
        }
        super::draft(
            body,
            &o,
            &draft_faces,
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, 1.0],
            angle,
        )
        .unwrap();
    };

    let base_root_post = [-15.0, 4.0 - 10.0 * tan_a, 10.0];
    let wall_root_post = [-50.0 - 45.0 * tan_a, 4.0 - 45.0 * tan_a, 45.0];

    // 1. Base root round only -> matches sharp -> draft -> base root round
    let base_only = build_sharp();
    let e_base = edge_at(&base_only, [-15.0, 4.0, 10.0]);
    blend(
        &base_only,
        Blend::Round,
        &[e_base],
        &[4.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    draft_vertical(&base_only, false);

    let oracle_base = build_sharp();
    draft_vertical(&oracle_base, false);
    let e_base_post = edge_at(&oracle_base, base_root_post);
    blend(
        &oracle_base,
        Blend::Round,
        &[e_base_post],
        &[4.0],
        &[],
        Corners::Filled,
    )
    .unwrap();

    assert!(base_only.is_manifold_solid().unwrap());
    assert_eq!(base_only.check(crate::CheckLevel::All).unwrap().failures, 0);
    assert_eq!(
        base_only.to_record().unwrap().0.faces.len(),
        oracle_base.to_record().unwrap().0.faces.len()
    );
    assert!(
        rel(volume(&base_only), volume(&oracle_base)) < 1e-9,
        "base_only: {} vs {}",
        volume(&base_only),
        volume(&oracle_base)
    );

    // 2. Both root rounds, drafting planar walls only -> matches sharp -> draft -> both rounds
    let both_planar = build_sharp();
    let e_both = [
        edge_at(&both_planar, [-15.0, 4.0, 10.0]),
        edge_at(&both_planar, [-50.0, 4.0, 45.0]),
    ];
    blend(
        &both_planar,
        Blend::Round,
        &e_both,
        &[4.0, 4.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    draft_vertical(&both_planar, false);

    let oracle_both_planar = build_sharp();
    draft_vertical(&oracle_both_planar, false);
    let e_both_post = [
        edge_at(&oracle_both_planar, base_root_post),
        edge_at(&oracle_both_planar, wall_root_post),
    ];
    blend(
        &oracle_both_planar,
        Blend::Round,
        &e_both_post,
        &[4.0, 4.0],
        &[],
        Corners::Filled,
    )
    .unwrap();

    assert!(both_planar.is_manifold_solid().unwrap());
    assert_eq!(
        both_planar.check(crate::CheckLevel::All).unwrap().failures,
        0
    );
    assert_eq!(
        both_planar.to_record().unwrap().0.faces.len(),
        oracle_both_planar.to_record().unwrap().0.faces.len()
    );
    assert!(
        rel(volume(&both_planar), volume(&oracle_both_planar)) < 1e-9,
        "both_planar: {} vs {}",
        volume(&both_planar),
        volume(&oracle_both_planar)
    );

    // 3. Both root rounds, drafting planar walls + vertical wall root round (exact #26102)
    //    -> matches wall root round -> draft (walls + wall round) -> base root round
    let both_with_wall = build_sharp();
    let e_both = [
        edge_at(&both_with_wall, [-15.0, 4.0, 10.0]),
        edge_at(&both_with_wall, [-50.0, 4.0, 45.0]),
    ];
    blend(
        &both_with_wall,
        Blend::Round,
        &e_both,
        &[4.0, 4.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    draft_vertical(&both_with_wall, true);

    let oracle_with_wall = build_sharp();
    let e_wall = edge_at(&oracle_with_wall, [-50.0, 4.0, 45.0]);
    blend(
        &oracle_with_wall,
        Blend::Round,
        &[e_wall],
        &[4.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    draft_vertical(&oracle_with_wall, true);
    let e_base_post = edge_at(&oracle_with_wall, base_root_post);
    blend(
        &oracle_with_wall,
        Blend::Round,
        &[e_base_post],
        &[4.0],
        &[],
        Corners::Filled,
    )
    .unwrap();

    assert!(both_with_wall.is_manifold_solid().unwrap());
    assert_eq!(
        both_with_wall
            .check(crate::CheckLevel::All)
            .unwrap()
            .failures,
        0
    );
    assert_eq!(
        both_with_wall.to_record().unwrap().0.faces.len(),
        oracle_with_wall.to_record().unwrap().0.faces.len()
    );
    assert!(
        rel(volume(&both_with_wall), volume(&oracle_with_wall)) < 1e-9,
        "both_with_wall: {} vs {}",
        volume(&both_with_wall),
        volume(&oracle_with_wall)
    );
}

/// Whole-neighbour shrinking defeaturing (`trim_neighbours`) in a multi-feature `FeatureExecutive`
/// batch leaves no uncapped `fbrep` on the rebuilt feature and translates disjoint pending
/// features' face and loop-edge IDs so subsequent features in the same batch still defeature
/// cleanly.
#[test]
fn trim_neighbours_batch_defeature_translates_pending_feature_ids() {
    use solidcore::blend::feature_executive::{FeatureExecutive, RebuildBrepType};
    use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};

    let build_sharp = || -> Body {
        let base = make_box([-60.0, -40.0, 0.0], [120.0, 80.0, 10.0]).unwrap();
        let wall = make_box([-60.0, -40.0, 10.0], [10.0, 80.0, 80.0]).unwrap();
        let bw = crate::boolean::boolean(base, wall, crate::BooleanOp::Union)
            .unwrap()
            .unwrap();
        let plane = Plane {
            origin: Vec3::ZERO,
            x: Vec3::X,
            y: Vec3::Z,
        };
        let tri = Region2 {
            outer: Loop2::polygon(&[
                Vec2::new(-50.0, 10.0),
                Vec2::new(20.0, 10.0),
                Vec2::new(-50.0, 80.0),
            ]),
            holes: vec![],
        };
        let gusset = crate::prism::extrude_planar_regions(&plane, &[tri], -4.0, 4.0).unwrap();
        crate::boolean::boolean(bw, gusset, crate::BooleanOp::Union)
            .unwrap()
            .unwrap()
    };

    let sharp = build_sharp();
    let pocket = make_box([40.0, 20.0, -1.0], [10.0, 10.0, 5.0]).unwrap();
    let body = crate::boolean::boolean(build_sharp(), pocket, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let e_base = edge_at(&body, [-15.0, 4.0, 10.0]);
    blend(&body, Blend::Round, &[e_base], &[4.0], &[], Corners::Filled).unwrap();

    let o = order(&body);
    let (rec, _) = body.to_record().unwrap();
    let mut k = Kernel::default();
    let mut round_faces = Vec::new();
    let mut pocket_faces = Vec::new();
    {
        let b = body.lock();
        for (idx, f) in rec.faces.iter().enumerate() {
            let fid = o.faces[idx];
            if !matches!(f.surface, solidcore_record::brep::Surface::Plane { .. }) {
                round_faces.push(fid);
                continue;
            }
            let bx = face_bounding_box(&k, &b, fid, true).unwrap();
            if bx.min().x >= 39.5
                && bx.max().x <= 50.5
                && bx.min().y >= 19.5
                && bx.max().y <= 30.5
                && bx.min().z >= -0.1
                && bx.max().z <= 4.5
            {
                pocket_faces.push(fid);
            }
        }
    }
    assert_eq!(round_faces.len(), 1);
    assert_eq!(pocket_faces.len(), 5);

    {
        let mut b = body.lock();
        let mut ex = FeatureExecutive::new(&mut k, &mut b).unwrap();
        ex.add_feature(
            &mut k,
            &round_faces,
            RebuildBrepType::ExtendSurface,
            RebuildBrepType::FromOtherBrep,
        )
        .unwrap()
        .unwrap();
        ex.add_feature(
            &mut k,
            &pocket_faces,
            RebuildBrepType::ExtendSurface,
            RebuildBrepType::FromOtherBrep,
        )
        .unwrap()
        .unwrap();
        let kept = ex.do_defeature(&mut k).unwrap();
        assert!(kept.is_empty(), "both features must be removed: {kept:?}");
        let fbreps = ex.into_feature_breps();
        assert!(
            fbreps[0].is_none(),
            "whole-neighbour rebuild must not expose an uncapped feature B-rep"
        );
    }

    assert!(body.is_manifold_solid().unwrap());
    assert_eq!(body.check(crate::CheckLevel::All).unwrap().failures, 0);
    assert!(
        rel(volume(&body), volume(&sharp)) < 1e-9,
        "batch defeature volume: {} vs {}",
        volume(&body),
        volume(&sharp)
    );
}

/// SolidCraft #25317: a chamfered through-hole near a box corner, its chamfer face moved
/// outward past both adjacent side faces (two separate lenses cutting the same chamfer cone)
/// and further past the corner edge itself (one lens spanning both side walls meeting at the
/// vertical corner edge). Both the single-face periodic cylinder and the two-half extruded
/// cylinder build closed manifold solids matching the exact analytical volume, while a move
/// leaving a pinch narrower than the input B-rep tolerance (`-0.7071 mm`, gap `9.56e-6 mm <
/// 1e-5 mm`) is refused as a typed crossing/touch refusal rather than failing post-stitch
/// `SmFace` test #38.
#[test]
#[allow(clippy::disallowed_methods, clippy::approx_constant)] // closed-form oracle and exact -0.7071 mm pinch input
fn offset_chamfered_hole_near_corner_past_adjacent_walls_and_corner() {
    use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};
    all_fixes();

    // Exact analytical volume of the 30x30x10 box ([-15,15]^2 x [0,10]) minus a Ø6 through-hole
    // at (10,10) and its 45° chamfer cone offset by d < 0 (top rim radius R = 4 - d*sqrt(2)):
    //   V = 9000 - 90*pi - integral_{r=3}^{R} (Area(disc(r) ∩ {x<=5, y<=5}) - 9*pi) dr
    let exact_corner_volume = |d: f64| -> f64 {
        let a = 5.0_f64;
        let big_r = 4.0 - d * 2.0_f64.sqrt();
        let area = |r: f64| -> f64 {
            let full = PI * r * r;
            if r <= a {
                return full;
            }
            let seg = r * r * (a / r).acos() - a * (r * r - a * a).sqrt();
            if r <= a * 2.0_f64.sqrt() {
                return full - 2.0 * seg;
            }
            let b = (r * r - a * a).sqrt();
            let antideriv = |x: f64| -> f64 {
                0.5 * x * (r * r - x * x).sqrt() + 0.5 * r * r * (x / r).asin() - a * x
            };
            let overlap = antideriv(b) - antideriv(a);
            full - 2.0 * seg + overlap
        };
        let mut pts = vec![3.0];
        for bp in [a, a * 2.0_f64.sqrt()] {
            if bp > 3.0 && bp < big_r {
                pts.push(bp);
            }
        }
        pts.push(big_r);
        let simpson = |lo: f64, hi: f64| -> f64 {
            let n = 4096_usize;
            let h = (hi - lo) / n as f64;
            let f = |r: f64| area(r) - 9.0 * PI;
            let mut sum = f(lo) + f(hi);
            for i in 1..n {
                let w = if i % 2 == 1 { 4.0 } else { 2.0 };
                sum += w * f(lo + h * i as f64);
            }
            sum * h / 3.0
        };
        let removed: f64 = pts
            .windows(2)
            .map(|w| match *w {
                [lo, hi] => simpson(lo, hi),
                _ => 0.0,
            })
            .sum();
        9000.0 - 90.0 * PI - removed
    };

    let make = |use_extrude: bool| -> (Body, Vec<usize>) {
        let bx = make_box([-15.0, -15.0, 0.0], [30.0, 30.0, 10.0]).unwrap();
        let cyl = if use_extrude {
            let plane = Plane {
                origin: Vec3::new(0.0, 0.0, -1.0),
                x: Vec3::X,
                y: Vec3::Y,
            };
            let reg = Region2 {
                outer: Loop2::circle(Vec2::new(10.0, 10.0), 3.0),
                holes: vec![],
            };
            crate::prism::extrude_planar_regions(&plane, &[reg], 0.0, 12.0).unwrap()
        } else {
            make_cylinder([10.0, 10.0, -1.0], 3.0, 12.0).unwrap()
        };
        let b = crate::boolean::boolean(bx, cyl, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let edges = if use_extrude {
            vec![
                edge_at(&b, [10.0, 13.0, 10.0]),
                edge_at(&b, [10.0, 7.0, 10.0]),
            ]
        } else {
            vec![edge_at(&b, [13.0, 10.0, 10.0])]
        };
        let sizes = vec![1.0; edges.len()];
        blend(&b, Blend::Chamfer, &edges, &sizes, &[], Corners::Filled).unwrap();
        let o = order(&b);
        let faces = if use_extrude {
            vec![
                through(&b, &o, [10.0, 13.5, 9.5]),
                through(&b, &o, [10.0, 6.5, 9.5]),
            ]
        } else {
            vec![through(&b, &o, [13.5, 10.0, 9.5])]
        };
        (b, faces)
    };

    // Two disjoint lenses cutting the same chamfer cone (-1.6, -2.0) and a single lens crossing
    // the box corner across both +X and +Y side walls (-2.5).
    for use_extrude in [false, true] {
        for d in [-1.6, -2.0, -2.5] {
            let (b, faces) = make(use_extrude);
            let o = order(&b);
            offset_faces(&b, &o, &faces, d)
                .unwrap_or_else(|e| panic!("use_extrude={use_extrude} d={d}: {e:?}"));
            let expected = exact_corner_volume(d);
            let measured = volume(&b);
            assert!(
                rel(measured, expected) < 1e-8,
                "use_extrude={use_extrude} d={d}: measured {measured} vs expected {expected}"
            );
            assert!(b.is_manifold_solid().unwrap());
            let report = b.check(crate::CheckLevel::All).unwrap();
            assert_eq!(
                report.failures, 0,
                "use_extrude={use_extrude} d={d}: {}",
                report.text
            );
        }
    }

    // Pinch narrower than input B-rep tolerance (gap 9.56e-6 mm < 1e-5 mm): typed refusal,
    // never an untyped post-stitch SmFace test #38 failure.
    for use_extrude in [false, true] {
        let (b, faces) = make(use_extrude);
        let o = order(&b);
        let err = offset_faces(&b, &o, &faces, -0.7071).unwrap_err();
        assert!(
            matches!(err, Error::WallsTouch),
            "use_extrude={use_extrude}: expected typed WallsTouch refusal at -0.7071, got {err:?}"
        );
    }
}

/// #29626: a large chamfered cylinder (r 20 m, h 30 m, 3 m × 4 m top chamfer, 2 m wall, bottom
/// open) standing far from the origin shells cleanly without a spurious `SmFace::Test #36`
/// ("Face Near missing Seam") failure on the offset chamfer B-spline face.
///
/// Exact shell volume:
/// - Outer cylinder + 3:4:5 frustum: `V_out = pi * (20^2 * 26 + 4/3 * (20^2 + 20*17 + 17^2)) * 10^9`
///   `= 11_772 * 10^9 * pi mm^3`.
/// - Inner cavity (`r_in = 18 m`, top at 28 m, inner chamfer shifted (-1.6 m, -1.2 m) meets `r = 18 m`
///   at `z = 76/3 m` and `z = 28 m` at `r = 16 m`): `V_in = (80_816 / 9) * 10^9 * pi mm^3`.
/// - `V_shell = (25_132 / 9) * 10^9 * pi ≈ 8_772_722_952_230.5625 mm^3`.
#[test]
fn chamfered_large_cylinder_off_origin_shells_without_near_seam_refusal() {
    let expected_volume = (25_132.0 / 9.0) * 1.0e9 * PI;
    for base in [[100_000.0, 0.0, 0.0], [100_000.0, -200_000.0, 50_000.0]] {
        let circle = crate::sweep::Curve::Arc {
            center: base,
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: 20_000.0,
            start: 0.6131,
            end: 0.6131 + std::f64::consts::TAU,
        };
        let b = crate::sweep::extrude(
            &[circle],
            [0.0, 0.0, 1.0],
            30_000.0,
            0.0,
            crate::sweep::DraftCorner::default(),
            true,
        )
        .unwrap();
        let (rec, _) = b.to_record().unwrap();
        let (b, _) = Body::from_record(&rec, true).unwrap();
        let edge = edge_at(
            &b,
            [base[0] + 12_000.0, base[1] + 16_000.0, base[2] + 30_000.0],
        );
        let o = order(&b);
        let top = face(&b, &o, |bx| {
            (bx.min().z - (base[2] + 30_000.0)).abs() < 1.0
                && (bx.max().z - (base[2] + 30_000.0)).abs() < 1.0
        });
        crate::blend::chamfer_sides_ordered(
            &b,
            &o,
            &[edge],
            &[top],
            3_000.0,
            crate::blend::ChamferSecond::Distance(4_000.0),
        )
        .unwrap();
        let (rec, _) = b.to_record().unwrap();
        let (b, _) = Body::from_record(&rec, true).unwrap();
        let o = order(&b);
        let bottom = face(&b, &o, |bx| {
            (bx.min().z - base[2]).abs() < 1.0 && (bx.max().z - base[2]).abs() < 1.0
        });
        shell_with(&b, &o, &[bottom], -2_000.0, Contract::Proved)
            .unwrap_or_else(|e| panic!("base {base:?}: {e:?}"));
        assert!(b.is_manifold_solid().unwrap(), "base {base:?}");
        let report = b.check(crate::CheckLevel::All).unwrap();
        assert_eq!(report.failures, 0, "base {base:?}: {}", report.text);
        let measured = volume(&b);
        assert!(
            rel(measured, expected_volume) < 1e-9,
            "base {base:?}: measured {measured} vs expected {expected_volume}"
        );
    }
}

/// A ring move that fails once built (#27064, review of #28584) leaves the wall to the general
/// move, which builds it from the body as it was (the ring's edit rolled back), so the ring never
/// refuses a wall the general way would move. A cancelled call, or one out of fuel, still stops
/// with that error rather than starting the general move.
#[test]
fn a_ring_that_fails_once_built_leaves_the_wall_to_the_general_move() {
    assert_eq!(super::ring_failed(Error::Cancelled), Some(Error::Cancelled));
    let fuel = Error::OutOfFuel {
        op: "OffsetFaces",
        spent: 2,
        limit: 1,
    };
    assert_eq!(super::ring_failed(fuel.clone()), Some(fuel));
    for failed in [Error::Argument, Error::Empty] {
        assert_eq!(
            super::ring_failed(failed.clone()),
            None,
            "{failed:?} moves the general way"
        );
    }
}

/// #32348: both sets of rounds are thinner than the wall of an open shell.
#[test]
fn shell_with_both_upright_and_top_rounds_thinner_than_the_wall() {
    use solidcore::surface::procedural_blend::{exact::ExactClass, BlendRef};
    use solidcore::surface::surface::{Surface, SurfaceKind};

    all_fixes();
    let b = make_box([0.0; 3], [60.0, 40.0, 25.0]).unwrap();
    let uprights = [
        [0.0, 0.0, 12.5],
        [60.0, 0.0, 12.5],
        [0.0, 40.0, 12.5],
        [60.0, 40.0, 12.5],
    ]
    .map(|p| edge_at(&b, p));
    blend(&b, Blend::Round, &uprights, &[4.0], &[], Corners::Filled).unwrap();
    let top = [
        [30.0, 0.0, 25.0],
        [30.0, 40.0, 25.0],
        [0.0, 20.0, 25.0],
        [60.0, 20.0, 25.0],
        [1.6, 0.8, 25.0],
        [1.6, 39.2, 25.0],
        [58.4, 0.8, 25.0],
        [58.4, 39.2, 25.0],
    ]
    .map(|p| edge_at(&b, p));
    blend(&b, Blend::Round, &top, &[2.0], &[], Corners::Filled).unwrap();
    let o = order(&b);
    let bottom = b.face_at(&o, [30.0, 20.0, 0.0], 1.0).unwrap().unwrap();
    for wall in [6.0, 4.0] {
        let (shelled, order) = b.copy_with_order(&o).unwrap();
        shell_with(&shelled, &order, &[bottom], -wall, Contract::Closed).unwrap();
        assert!(shelled.is_manifold_solid().unwrap());
        let report = shelled.check(crate::CheckLevel::All).unwrap();
        assert_eq!(report.failures, 0, "wall {wall}: {}", report.text);

        // Five outer planes, twelve rounds, one rim, five inner planes. The three
        // octagonal vertex rings contribute 24 vertices and 40 outer edges. The
        // rectangular cavity adds 8 vertices and 12 edges to the same shell.
        assert_eq!(shelled.counts().unwrap(), [23, 52, 32], "wall {wall}");
        assert_eq!(shelled.to_record().unwrap().0.shells.len(), 1);
        {
            let brep = shelled.lock();
            let surfaces = || brep.faces().iter().filter_map(|(_, f)| f.surface.as_ref());
            let corner_rounds = surfaces()
                .filter(|s| matches!(s.procedural_blend(), Some(BlendRef::Exact { round, .. })
                    if round.class() == ExactClass::Circle && round.radius().to_bits() == 2.0_f64.to_bits()))
                .count();
            assert_eq!(corner_rounds, 4, "outer toric rounds at wall {wall}");
            for (axis, level) in [
                (0, wall),
                (0, 60.0 - wall),
                (1, wall),
                (1, 40.0 - wall),
                (2, 25.0 - wall),
            ] {
                assert!(
                    surfaces().map(Surface::kind).any(|s| {
                        matches!(s, SurfaceKind::Plane(p)
                            if p.evaluate_normal().to_array()[axis].abs() > 1.0 - 1e-10
                                && (p.position().origin().to_array()[axis] - level).abs() < 1e-8)
                    }),
                    "missing cavity plane at axis {axis}, coordinate {level}"
                );
            }
        }

        // Integrate the rounded-rectangle sections. Over the top two millimetres,
        // the outline shrinks by the sag of the radius-2 quarter circle.
        let outer = 57_728.0 + (1648.0 / 3.0) * PI + 4.0 * PI * PI;
        let cavity = (60.0 - 2.0 * wall) * (40.0 - 2.0 * wall) * (25.0 - wall);
        let want = outer - cavity;
        let got = volume(&shelled);
        assert!(
            (got - want).abs() < 1e-7 * want,
            "wall {wall}: volume {got} vs {want}"
        );
    }
}

/// #29848: a 60 m × 40 m × 25 m tray whose four vertical edges are rounded to 3000.01 mm
/// and shelled inward by 3000 mm leaves 0.01 mm inner corner rounds that are 22 m tall.
/// Re-recognising those inner cylinders through `Cone::is_nurb_surface_cylinder` must keep
/// their ruling axis and pass `Surface::assert_valid` (`Test #10 Dist U`).
#[test]
fn large_tray_with_small_inner_corner_round_shells() {
    use crate::sweep::{extrude, Curve, DraftCorner};
    all_fixes();
    let curves = [
        Curve::Line {
            start: [0.0, 0.0, 0.0],
            end: [60000.0, 0.0, 0.0],
        },
        Curve::Line {
            start: [60000.0, 0.0, 0.0],
            end: [60000.0, 40000.0, 0.0],
        },
        Curve::Line {
            start: [60000.0, 40000.0, 0.0],
            end: [0.0, 40000.0, 0.0],
        },
        Curve::Line {
            start: [0.0, 40000.0, 0.0],
            end: [0.0, 0.0, 0.0],
        },
    ];
    let b0 = extrude(
        &curves,
        [0.0, 0.0, 1.0],
        25000.0,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    let (rec0, _) = b0.to_record().unwrap();
    let (b, _) = Body::from_record(&rec0, true).unwrap();
    let edges: Vec<usize> = [
        [0.0, 0.0, 12500.0],
        [60000.0, 0.0, 12500.0],
        [0.0, 40000.0, 12500.0],
        [60000.0, 40000.0, 12500.0],
    ]
    .into_iter()
    .map(|p| edge_at(&b, p))
    .collect();
    blend(
        &b,
        Blend::Round,
        &edges,
        &[3000.01; 4],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let (rec_mid, _) = b.to_record().unwrap();
    let (b_mid, _) = Body::from_record(&rec_mid, true).unwrap();
    let o_mid = order(&b_mid);
    let top_mid = b_mid
        .face_at(&o_mid, [30000.0, 20000.0, 25000.0], 1.0)
        .unwrap()
        .unwrap();
    shell_with(&b_mid, &o_mid, &[top_mid], -3000.0, Contract::Closed).unwrap();
    assert!(b_mid.is_manifold_solid().unwrap());
    let report = b_mid.check(crate::CheckLevel::All).unwrap();
    assert_eq!(report.failures, 0, "{}", report.text);

    // Every cylindrical wall (outer r=3000.01 and inner r=0.01) re-recognised by
    // `Cone::is_nurb_surface_cylinder` must pass `assert_valid` without generator drift.
    let mut inner_cyls = 0usize;
    session::with_body("recheck_cylinders", &b_mid, |k, brep| {
        use solidcore::geom::assert_array::{AssertArray, ObjectKey};
        use solidcore::surface::cone::Cone;
        use solidcore::surface::surface::{Surface, SurfaceKind};
        for (_, face) in brep.faces().iter() {
            if let Some(SurfaceKind::Cone(c)) = face.surface.as_ref().map(Surface::kind) {
                if c.is_cylinder() {
                    if c.base_radius() < 1.0 {
                        inner_cyls += 1;
                    }
                    let found = Cone::is_nurb_surface_cylinder(k, c.rev().base(), 1.0)?
                        .expect("cylinder wall recognised");
                    let mut rep = AssertArray::new();
                    let ok =
                        Surface::from(found).assert_valid(k, Some(&mut rep), 3, ObjectKey(1))?;
                    let failed: Vec<_> = rep.reports().iter().filter(|r| !r.ok).collect();
                    assert!(
                        ok && failed.is_empty(),
                        "r={} failed assert_valid: {failed:?}",
                        c.base_radius()
                    );
                }
            }
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(inner_cyls, 4);

    // Cut the floor hole (r = 5000, z in [0, 25000]) and check exact closed-form volume.
    let hole = make_cylinder([30000.0, 20000.0, 0.0], 5000.0, 25000.0).unwrap();
    let final_body = crate::boolean::boolean(b_mid, hole, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let expected = 93_539_969_999_994.0 / 5.0 + 1_500_015_000_003.0 / 10.0 * PI;
    let measured = volume(&final_body);
    assert!(
        rel(measured, expected) < 1e-10,
        "measured={measured} expected={expected}"
    );
    let report = final_body.check(crate::CheckLevel::All).unwrap();
    assert_eq!(report.failures, 0, "{}", report.text);
}

/// Regression for #30453: offsetting a non-uniformly scaled sphere (ellipsoid) must keep it
/// a closed, valid manifold solid so Combine -> Cut with a non-zero offset succeeds.
#[test]
fn offset_non_uniformly_scaled_sphere_stays_closed_solid() {
    all_fixes();
    let scales = [(1.0, 1.0, 2.0), (1.0, 1.5, 2.0), (2.0, 2.0, 0.5)];
    for (sx, sy, sz) in scales {
        let scale = [
            [sx, 0.0, 0.0, 0.0],
            [0.0, sy, 0.0, 0.0],
            [0.0, 0.0, sz, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        // Analytic ellipsoid volume: (4/3) pi a b c with a = 10 sx, b = 10 sy, c = 10 sz.
        let r = 10.0;
        let expected_base_vol = (4.0 / 3.0) * PI * (r * sx) * (r * sy) * (r * sz);
        for (d, round) in [(1.0, true), (1.0, false), (-1.0, true), (-1.0, false)] {
            let s = make_sphere([0.0; 3], r).unwrap();
            s.transform(&scale).unwrap();
            assert!(s.is_manifold_solid().unwrap());
            let base_vol = s.volume(1e-4).unwrap();
            assert!(
                (base_vol - expected_base_vol).abs() < 1e-1,
                "scale=({sx},{sy},{sz}): base vol {base_vol} vs {expected_base_vol}"
            );
            let res = offset_solid(&s, d, round);
            assert!(
                res.is_ok(),
                "offset_solid(scale=({sx},{sy},{sz}), d={d}, round={round}) failed: {res:?}"
            );
            assert!(s.is_manifold_solid().unwrap());
            let chk = s.check(crate::CheckLevel::All).unwrap();
            assert_eq!(
                chk.failures, 0,
                "scale=({sx},{sy},{sz}), d={d}, round={round}:\n{}",
                chk.text
            );
            let off_vol = s.volume(1e-4).unwrap();
            if d > 0.0 {
                assert!(
                    off_vol > base_vol,
                    "outward offset should grow volume: {off_vol} vs {base_vol}"
                );
            } else {
                assert!(
                    off_vol < base_vol && off_vol > 0.0,
                    "inward offset should shrink volume: {off_vol} vs {base_vol}"
                );
            }
        }
    }

    // End-to-end #30453 scenario: Combine -> Cut a disc with an offset non-uniformly scaled sphere.
    let scale_z2 = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 2.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let disc = make_cylinder([0.0, 0.0, -5.0], 25.0, 10.0).unwrap();
    let disc_vol = disc.volume(1e-4).unwrap();
    let tool = make_sphere([0.0; 3], 10.0).unwrap();
    tool.transform(&scale_z2).unwrap();
    offset_solid(&tool, 1.0, true).unwrap();
    let cut = crate::boolean::boolean(disc, tool, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    assert!(cut.is_manifold_solid().unwrap());
    let chk = cut.check(crate::CheckLevel::All).unwrap();
    assert_eq!(chk.failures, 0, "Combine Cut check:\n{}", chk.text);
    let cut_vol = cut.volume(1e-4).unwrap();
    assert!(
        cut_vol > 0.0 && cut_vol < disc_vol,
        "cut volume {cut_vol} should be strictly between 0 and disc volume {disc_vol}"
    );
}

/// solidcraft#27457: a 34 x 20 x 12 block with a countersunk hole as Hole cuts it: a 90 degree
/// cone from its rim of radius `rim` on the top face to 0.9 `bore`, then a cylinder of radius
/// `bore` from z = 2 up. The cylinder's seam is `turn` radians round from the cone's.
#[allow(clippy::disallowed_methods)] // the bore's placement, not ops geometry
fn tapped_countersink_block(bore: f64, rim: f64, turn: f64) -> Body {
    let cut = |b: Body, tool: Body| {
        crate::boolean::boolean(b, tool, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap()
    };
    let block = make_box([-17.0, -10.0, 0.0], [34.0, 20.0, 12.0]).unwrap();
    let deep = rim - 0.9 * bore;
    let cone = crate::make_cone([0.0, 0.0, 12.0 - deep], 0.9 * bore, rim, deep).unwrap();
    let drill = make_cylinder([0.0, 0.0, 2.0], bore, 14.0).unwrap();
    drill
        .transform(&crate::affine::rotation([0.0; 3], [0.0, 0.0, 1.0], turn).unwrap())
        .unwrap();
    cut(cut(block, cone), drill)
}

/// solidcraft#27457: the bore of a countersunk hole is moved to another radius, as a modelled
/// Thread moves it from its tap drill to its minor diameter (M3, M5 and M8 here), or 1.5 in.
/// The cut that made the bore ends its seam's UV trim where it found the cone: up to 3.5e-11
/// off the seam (`turn` 0), or at the cone's seam, 2.1e-6 off it (`turn` 1e-6), both within the
/// seam edge's tolerance of 1e-5. The move was refused, "its surface opens across its seam".
/// With the bore at radius r the 90 degree cone is s - r high for a rim of radius s, so the hole
/// takes out pi r^2 (10 - (s - r)) + pi (s - r) (s^2 + s r + r^2) / 3. The block's 6 faces, the
/// cone, the bore and its floor; its 12 edges, 3 circles and 2 seams; its 8 vertices and one on
/// each circle.
#[test]
fn a_countersunk_holes_bore_moves_to_another_radius() {
    all_fixes();
    for (bore, rim, to, turn) in [
        (1.25, 3.25, 1.229_367, 0.0),
        (2.1, 5.0, 2.066_987_5, 1e-6),
        (3.4, 7.5, 3.323_417_5, 0.0),
        (2.1, 5.0, 0.6, 0.0),
    ] {
        let case = format!("bore {bore} to {to}, turn {turn}");
        let b = tapped_countersink_block(bore, rim, turn);
        // (the face is found on a twin: the kernel moved the bore of a body already searched by
        // point before this was fixed, and Hole's body is not)
        let twin = tapped_countersink_block(bore, rim, turn);
        let wall = through(&twin, &order(&twin), [0.0, bore, 4.0]);
        offset_faces(&b, &order(&b), &[wall], bore - to).unwrap_or_else(|e| panic!("{case}: {e}"));
        let cone = rim - to;
        let hole =
            PI * to * to * (10.0 - cone) + PI * cone * (rim * rim + rim * to + to * to) / 3.0;
        let (got, want) = (volume(&b), 8160.0 - hole);
        assert!(rel(got, want) < 1e-9, "{case}: {got} {want}");
        assert_eq!(b.counts().unwrap(), [9, 17, 11], "{case}");
        let failures = b.check(crate::CheckLevel::All).unwrap().failures;
        assert_eq!(failures, 0, "{case}");
    }
}

#[test]
fn a_sharp_outset_names_the_faces_that_separate_at_a_tangent_tip() {
    use crate::sweep::{extrude, Curve, DraftCorner};
    use crate::OffsetRefusal;

    all_fixes();
    // Extrude the section between a straight top and the R5 notch.
    let extruded = |top_y, top_z, arc_end| {
        let profile = [
            Curve::Line {
                start: [0.0, top_y, top_z],
                end: [0.0, 8.0, top_z],
            },
            Curve::Line {
                start: [0.0, 8.0, top_z],
                end: [0.0, 8.0, 3.0],
            },
            Curve::Line {
                start: [0.0, 8.0, 3.0],
                end: [0.0, 4.0, 3.0],
            },
            Curve::Arc {
                center: [0.0; 3],
                axis: [1.0, 0.0, 0.0],
                reference: [0.0, 1.0, 0.0],
                radius: 5.0,
                start: 0.643_501_108_793_284_4, // atan2(3, 4)
                end: arc_end,
            },
        ];
        extrude(
            &profile,
            [1.0, 0.0, 0.0],
            8.0,
            0.0,
            DraftCorner::default(),
            true,
        )
        .unwrap()
    };
    // At (y, z) = (0, 5) the top and the notch have opposite outward normals.
    let tool = extruded(0.0, 5.0, PI / 2.0);
    // Eight times the section area: 8 * (22 - 12.5 * acos(0.6)).
    let expected_volume = 83.270_478_199_838_78;
    let turn = [0.342_897_807_455_451_34, 0.939_372_712_847_378_9]; // sin and cos of 0.35 rad
    for ([sin, cos], [x, y], placement) in [
        ([0.0, 1.0], [0.0, 0.0], "axis-aligned"),
        (turn, [0.0, 0.0], "rotated"),
        (turn, [10_000.0, -20_000.0], "rotated and translated"),
    ] {
        let tool = tool.copy().unwrap();
        tool.transform(&[
            [cos, -sin, 0.0, 0.0],
            [sin, cos, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [x, y, 0.0, 1.0],
        ])
        .unwrap();
        assert!(tool.is_manifold_solid().unwrap(), "{placement}");
        // The middle of the top at x = 4, y = 6, z = 5 is only on the planar face.
        let point = [x + 4.0 * cos + 6.0 * sin, y - 4.0 * sin + 6.0 * cos, 5.0];
        let picked = crate::pick::faces(&tool, &[point], 1e-4).unwrap().unwrap();
        let [planar_face] = picked.as_slice() else {
            panic!("expected one face at {point:?}");
        };
        for distance in [0.25, 0.5] {
            // The plane moves to z = 5 + d and the cylinder ends at z = 5 - d.
            // No extension of either support can close the gap of width 2d.
            let error = offset_solid(&tool, distance, false).unwrap_err();
            assert!(
                matches!(
                    error,
                    Error::OffsetRefused {
                        face: Some(face),
                        why: OffsetRefusal::FacesApart,
                    } if face == *planar_face
                ),
                "{placement}, {distance}: {error}"
            );
            assert_eq!(tool.counts().unwrap(), [6, 12, 8]);
            assert_eq!(tool.to_record().unwrap().0.shells.len(), 1);
            assert!(rel(volume(&tool), expected_volume) < 1e-8);
        }
    }

    // Clipping the tangent tip brings the moved plane within the smaller cylinder.
    let trimmed = extruded(3.0, 4.0, 0.927_295_218_001_612_2); // atan2(4, 3)
    offset_solid(&trimmed, 0.25, false).unwrap();
    assert!(trimmed.is_manifold_solid().unwrap());
    assert_eq!(trimmed.counts().unwrap(), [6, 12, 8]);
    assert_eq!(trimmed.to_record().unwrap().0.shells.len(), 1);
    // 8.5 * (8.25 * 1.5 - (F(4.25) - F(2.75))), where for r = 4.75,
    // F(z) = (z * sqrt(r² - z²) + r² * asin(z / r)) / 2 is the recess integral.
    let expected_trimmed = 65.111_450_601_958_3;
    assert!(rel(volume(&trimmed), expected_trimmed) < 1e-8);
}

/// An `l` x `w` x `h` tray on z = 0, centred on the z axis: a block with its four upright
/// edges rounded `r` and the eight edges round its bottom chamfered `d` (at most `r`). Each
/// corner of the chamfer is a cone about the corner round's axis, its small rim (radius
/// `r - d`) on the bottom, tangent to the flat chamfers either side.
fn chamfered_tray(l: f64, w: f64, h: f64, r: f64, d: f64) -> Body {
    let (x, y) = (l / 2.0, w / 2.0);
    let body = make_box([-x, -y, 0.0], [l, w, h]).unwrap();
    let upright =
        [[-x, -y], [x, -y], [x, y], [-x, y]].map(|[a, b]| edge_at(&body, [a, b, h / 2.0]));
    blend(&body, Blend::Round, &upright, &[r; 4], &[], Corners::Filled).unwrap();
    let brep = body.lock();
    let on_bottom = |e: solidcore::EdgeId| {
        brep.edge(e).unwrap().vertices.iter().all(|&v| {
            solidcore::topology::vertex::point(&brep, v)
                .unwrap()
                .z
                .abs()
                < 1e-9
        })
    };
    let bottom: Vec<usize> = brep
        .edge_list()
        .iter()
        .enumerate()
        .filter(|&(_, &e)| on_bottom(e))
        .map(|(i, _)| i)
        .collect();
    drop(brep);
    assert_eq!(bottom.len(), 8, "the bottom's four lines and four arcs");
    blend(
        &body,
        Blend::Chamfer,
        &bottom,
        &[d; 8],
        &[],
        Corners::Filled,
    )
    .unwrap();
    body
}

/// The volume of [`chamfered_tray`]: its section a height `d - s` above the bottom is the
/// rounded rectangle inset by `s`, of area `(l - 2s)(w - 2s) - (4 - π) max(r - s, 0)²`
/// (corners of radius `r - s`, square once `s` passes `r`), integrated over the chamfer's
/// height, under the full section for the rest.
fn chamfered_tray_volume(l: f64, w: f64, h: f64, r: f64, d: f64) -> f64 {
    let k = 4.0 - PI;
    let rim = r - r.min(d);
    (l * w - k * r * r) * (h - d) + l * w * d - (l + w) * d * d + 4.0 / 3.0 * d * d * d
        - k * (r * r * r - rim * rim * rim) / 3.0
}

/// The 60 x 40 x 20 [`chamfered_tray`] turned by `turn` about its top's middle and shelled
/// `t` inward, open at its top or closed, for each `(r, d, t)`: the misses, as the case and
/// what went wrong. The hollow is the tray of the walls moved in by `t`: corners of radius
/// `r - t` and a chamfer of `d - (2 - √2) t`, the bottom risen by `t` and the 45° faces
/// moved `t` along their normals.
#[allow(clippy::disallowed_methods)] // picking the test's own top face, not ops geometry
fn chamfered_tray_shell_misses(
    turn: Option<&crate::affine::Matrix>,
    cases: &[(f64, f64, f64)],
) -> Vec<String> {
    let (l, w, h) = (60.0, 40.0, 20.0);
    let mut misses = Vec::new();
    for &(r, d, t) in cases {
        for open in [true, false] {
            let body = chamfered_tray(l, w, h, r, d);
            let outer = chamfered_tray_volume(l, w, h, r, d);
            assert!(rel(volume(&body), outer) < 1e-9, "r {r}, d {d}: {outer}");
            if let Some(m) = turn {
                body.transform(m).unwrap();
            }
            let o = order(&body);
            let top = face(&body, &o, |bx| {
                bx.mid().distance(Point3::new(0.0, 0.0, h)) < 1e-3
            });
            let floor = if open { t } else { 2.0 * t };
            let cavity = chamfered_tray_volume(
                l - 2.0 * t,
                w - 2.0 * t,
                h - floor,
                r - t,
                d - (2.0 - std::f64::consts::SQRT_2) * t,
            );
            let at = format!("r {r}, d {d}, wall {t}, open {open}");
            let opened = if open { vec![top] } else { Vec::new() };
            if let Err(e) = shell(&body, &o, &opened, -t) {
                misses.push(format!("{at}: {e:?}"));
                continue;
            }
            let report = body.check(crate::CheckLevel::All).unwrap();
            let measured = volume(&body);
            if !body.is_manifold_solid().unwrap() {
                misses.push(format!("{at}: not a solid"));
            } else if report.failures != 0 {
                misses.push(format!("{at}: {}", report.text));
            } else if rel(measured, outer - cavity) >= 1e-9 {
                misses.push(format!("{at}: volume {measured} for {}", outer - cavity));
            }
        }
    }
    misses
}

/// solidcraft#31521: a tray whose bottom chamfer nearly reaches its corner radius shells
/// at walls where the corner cone's small rim, moved straight along the cone's normal,
/// passes the cone's axis (`t > √2 (r - d)`), while the hollow's cone, cut by the risen
/// bottom, still has a rim (`t < (r - d) / (√2 - 1)`): the hollow has the tray's faces and
/// edges. Volumes against the closed form, open and closed, as built and turned.
#[test]
fn a_tray_shells_where_its_corner_cones_rim_moves_past_the_axis() {
    all_fixes();
    let cases = [
        (4.0, 3.0, 1.0),
        (4.0, 3.0, 1.5),
        (4.0, 3.0, 1.7),
        (4.0, 3.0, 1.9),
        (4.0, 3.0, 2.0),
        (4.0, 3.0, 2.3),
        (4.0, 3.3, 0.5),
        (4.0, 3.3, 1.0),
        (4.0, 3.3, 1.6),
        (4.0, 3.5, 0.5),
        (4.0, 3.5, 0.8),
        (4.0, 3.5, 1.0),
        (4.0, 3.5, 1.1),
        (4.0, 3.9, 0.1),
        (4.0, 3.9, 0.2),
        (2.0, 1.5, 0.5),
        (2.0, 1.5, 1.0),
    ];
    let misses = chamfered_tray_shell_misses(None, &cases);
    assert!(misses.is_empty(), "{}", misses.join("\n"));
    let turn = crate::affine::rotation([0.0, 0.0, 20.0], [1.0, 2.0, 3.0], 0.7).unwrap();
    let turned = [(4.0, 3.0, 2.0), (4.0, 3.5, 1.0), (2.0, 1.5, 1.0)];
    let misses = chamfered_tray_shell_misses(Some(&turn), &turned);
    assert!(misses.is_empty(), "turned:\n{}", misses.join("\n"));
}

/// solidcraft#31521: the same trays at walls past `(r - d) / (√2 - 1)`, where the hollow's
/// bottom passes the corner cone's apex, and any wall on a chamfer as large as the corner
/// radius, whose cone ends in its apex on the bottom: the hollow's cone ends in its apex, and
/// from there to the bottom's square corner the two flat chamfers meet in a straight mitre.
#[test]
fn a_tray_shells_where_its_hollows_corner_ends_in_a_mitre() {
    all_fixes();
    let cases = [
        (4.0, 3.0, 2.5),
        (4.0, 3.0, 3.0),
        (4.0, 3.3, 2.0),
        (4.0, 3.5, 1.5),
        (4.0, 3.5, 2.9),
        (4.0, 3.9, 0.4),
        (4.0, 3.9, 1.0),
        (4.0, 3.9, 3.0),
        (4.0, 4.0, 0.05),
        (4.0, 4.0, 0.1),
        (4.0, 4.0, 0.4),
        (4.0, 4.0, 0.8),
        (4.0, 4.0, 1.0),
        (4.0, 4.0, 1.6),
        (4.0, 4.0, 3.0),
        (2.0, 1.75, 1.0),
        (2.0, 2.0, 0.4),
        (2.0, 2.0, 1.6),
    ];
    let misses = chamfered_tray_shell_misses(None, &cases);
    assert!(misses.is_empty(), "{}", misses.join("\n"));
    let turn = crate::affine::rotation([0.0, 0.0, 20.0], [1.0, 2.0, 3.0], 0.7).unwrap();
    let turned = [(4.0, 4.0, 1.0), (4.0, 3.5, 2.0), (2.0, 2.0, 1.0)];
    let misses = chamfered_tray_shell_misses(Some(&turn), &turned);
    assert!(misses.is_empty(), "turned:\n{}", misses.join("\n"));
}

/// solidcraft#31521: a quarter of a cone as a sheet (radius 4 at z = 3 to 1 at z = 0), whose
/// rims border no face, offset and thickened toward its axis past its small rim's radius. Its
/// offset by `s` is the quarter cone of radii `4 - s/√2` to `max(1 - s/√2, 0)`, cut at its
/// apex: area `π (R² - r²) / (4 sin 45°)`, and the thickened sheet's volume its integral over
/// `s`. No neighbour cuts the sheet's own cone moved along its axis, which holds a tray
/// corner's edges: with it the offset would keep rims of radius 4 and 1 (area 16.66).
#[test]
fn a_quarter_cone_sheet_offsets_past_its_small_rim_with_its_own_ends() {
    use crate::sweep::{revolve, Curve};
    all_fixes();
    let sheet = || {
        let line = Curve::Line {
            start: [4.0, 0.0, 3.0],
            end: [1.0, 0.0, 0.0],
        };
        revolve(&[line], [0.0; 3], [0.0, 0.0, 1.0], PI / 2.0, false).unwrap()
    };
    let radii = |s: f64| {
        let move_in = s / std::f64::consts::SQRT_2;
        (4.0 - move_in, (1.0 - move_in).max(0.0))
    };
    for t in [1.0, 1.5, 2.3] {
        let (big, small) = radii(t);
        let b = sheet();
        offset_sheet(&b, -t).unwrap();
        assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0, "{t}");
        let area = solidcore::mass::integrator::properties::brep_area(
            &Kernel::default(),
            &mut b.lock(),
            1e-9,
        )
        .unwrap();
        let expected = PI * (big * big - small * small) / (4.0 * std::f64::consts::FRAC_1_SQRT_2);
        assert!(rel(area, expected) < 1e-7, "{t}: {area} for {expected}");

        // a solid of the sheet's thickness, or a refusal: never another solid
        let b = sheet();
        let expected = PI / 6.0 * ((64.0 - big * big * big) - (1.0 - small * small * small));
        if thicken(&b, -t, false).is_ok() {
            let v = volume(&b);
            assert!(rel(v, expected) < 1e-9, "{t}: {v} for {expected}");
        } else {
            assert!(t > 1.0, "a wall short of the rim's radius builds");
        }
    }
}

/// solidcraft#31521: the quarter cone of radii 4 (at z = 3) to 1 (at z = 0) with a flat ring
/// from there in to 0.5, thickened `t` on both sides: past the cone's small rim the ring's
/// offset toward the axis would turn inside out (`1 - (√2 - 1) t < 0.5`), and the solid built
/// without the ring (46.411 for 52.868 at `t = 1.5`). Its section is the quadrilateral between
/// the cone's two offsets, from the ring's outer offset up its inner wall `r = 0.5`; its volume
/// `π / 2 ∫ r dA` over that. It builds so or is refused.
#[test]
fn a_quarter_cone_on_a_ring_never_thickens_without_the_ring() {
    use crate::sweep::{revolve, Curve};
    all_fixes();
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line {
        start: [a[0], 0.0, a[1]],
        end: [b[0], 0.0, b[1]],
    };
    for t in [1.0, 1.5, 2.3] {
        let (out, rise) = (
            t / std::f64::consts::SQRT_2,
            (std::f64::consts::SQRT_2 - 1.0) * t,
        );
        // the section, once round
        let rim = 1.0 - rise;
        let mut section = vec![
            [4.0 + out, 3.0 - out],
            [1.0 + rise, -t],
            [0.5, -t],
            [0.5, t + (0.5 - rim).max(0.0)],
        ];
        if rim > 0.5 {
            section.push([rim, t]);
        }
        section.push([4.0 - out, 3.0 + out]);
        let twice: f64 = (0..section.len())
            .map(|i| {
                let (a, b) = (section[i], section[(i + 1) % section.len()]);
                (a[0] * b[1] - b[0] * a[1]) * (a[0] + b[0]) / 3.0
            })
            .sum();
        let expected = PI / 4.0 * twice.abs();
        for side in [1.0, -1.0] {
            let b = revolve(
                &[line([4.0, 3.0], [1.0, 0.0]), line([1.0, 0.0], [0.5, 0.0])],
                [0.0; 3],
                [0.0, 0.0, 1.0],
                PI / 2.0,
                false,
            )
            .unwrap();
            if thicken(&b, 2.0 * t * side, true).is_ok() {
                let v = volume(&b);
                assert!(rel(v, expected) < 1e-9, "{t}: {v} for {expected}");
            } else {
                assert!(t > 1.0 || side < 0.0, "a wall short of the rim builds");
            }
        }
    }
}

/// #30902: a planar rectangle sheet built with `Line::from_points` edges (whose lazy NURB is
/// unmaterialised) must thicken into a valid 10 x 20 x 2 closed manifold solid (400 mm³) on both
/// one-sided (`+2`, `-2`) and symmetric (`2`) calls, matching `Line::create_line_segment`.
#[test]
fn one_sided_thicken_of_planar_rectangle_with_from_points_edges() {
    use solidcore::curve::curve::Curve;
    use solidcore::curve::line::Line;
    use solidcore::geom::vector3d::Point3;
    use solidcore::primitive::api_trim_ops::create_planar_faces_with_edges;

    let rectangle = |line: fn(Point3, Point3) -> Line| -> Body {
        let corners = [[0.0, 0.0], [10.0, 0.0], [10.0, 20.0], [0.0, 20.0]];
        let point = |i: usize| Point3::new(corners[i % 4][0], corners[i % 4][1], 0.0);
        let edges: Vec<Curve> = (0..4)
            .map(|i| Curve::from(line(point(i), point(i + 1))))
            .collect();
        let (mut brep, _) = run("rectangle", |k| {
            create_planar_faces_with_edges(k, &edges).map(Some)
        })
        .unwrap()
        .unwrap();
        brep.refresh_cached_topology();
        Body::new(brep)
    };

    let from_points: fn(Point3, Point3) -> Line = |a, b| Line::from_points(a, b, 3);
    let line_segment: fn(Point3, Point3) -> Line =
        |a, b| Line::create_line_segment(3, a, b, None).unwrap();

    for fixes_on in [false, true] {
        if fixes_on {
            all_fixes();
        } else {
            session::set_thread_fixes(std::iter::empty::<&str>()).unwrap();
        }
        for (name, ctor) in [
            ("Line::from_points", from_points),
            ("Line::create_line_segment", line_segment),
        ] {
            let sheet = rectangle(ctor);
            assert!(
                sheet.check(crate::CheckLevel::All).unwrap().is_valid(),
                "{name} (fixes={fixes_on}): input sheet must be valid"
            );
            for (thickness, symmetric, expected_z) in [
                (2.0, false, (0.0, 2.0)),
                (-2.0, false, (-2.0, 0.0)),
                (2.0, true, (-1.0, 1.0)),
            ] {
                let body = rectangle(ctor);
                thicken(&body, thickness, symmetric).unwrap_or_else(|e| {
                    panic!("{name} (fixes={fixes_on}): thicken({thickness}, {symmetric}) failed: {e:?}")
                });
                assert!(
                    body.is_manifold_solid().unwrap(),
                    "{name}: thicken({thickness}, {symmetric}) not manifold solid"
                );
                let chk = body.check(crate::CheckLevel::All).unwrap();
                assert_eq!(
                    chk.failures, 0,
                    "{name}: thicken({thickness}, {symmetric}) check failed:\n{}",
                    chk.text
                );
                assert_eq!(
                    body.counts().unwrap(),
                    [6, 12, 8],
                    "{name}: thicken({thickness}, {symmetric}) slab topology counts"
                );
                let vol = body.volume(1e-9).unwrap();
                assert!(
                    rel(vol, 400.0) < 1e-9,
                    "{name}: thicken({thickness}, {symmetric}) volume {vol} vs 400.0"
                );
                let (lo, hi) = body.bounds().unwrap();
                assert!(
                    (lo[0] - 0.0).abs() < 1e-9
                        && (hi[0] - 10.0).abs() < 1e-9
                        && (lo[1] - 0.0).abs() < 1e-9
                        && (hi[1] - 20.0).abs() < 1e-9
                        && (lo[2] - expected_z.0).abs() < 1e-9
                        && (hi[2] - expected_z.1).abs() < 1e-9,
                    "{name}: thicken({thickness}, {symmetric}) bounds ({lo:?}, {hi:?}) vs z={expected_z:?}"
                );
            }
        }
    }
}

/// #3639 through the app's +Z cylinder framing, rather than `make_cylinder`.
#[test]
#[allow(
    clippy::disallowed_methods,
    reason = "angle conversion in a test fixture"
)]
fn app_framed_cylinder_flat_drafts_past_the_lower_rim() {
    use crate::history::{recorded, Change, FaceOrigin, Made};

    all_fixes();
    let pick_edge = |b: &Body, o: &Order, p: Point3| {
        let k = Kernel::default();
        let brep = b.lock();
        let picks: Vec<_> = o
            .edges
            .iter()
            .enumerate()
            .filter_map(|(i, &e)| {
                edge_closest_point(&k, &brep, e, p)
                    .is_ok_and(|hit| hit.closest.distance < 1e-8)
                    .then_some(i)
            })
            .collect();
        let [i] = picks.as_slice() else {
            panic!("expected one edge at {p:?}; got {picks:?}");
        };
        *i
    };
    let z = [0.0, 0.0, 1.0];
    let mut failed = Vec::new();
    for (diameter, flat_y, degrees, expected) in [
        (41.0, 11.0, 15.0_f64, 44_166.059_856),
        (41.0, 11.0, 20.0, 45_053.297_035),
        (40.0, 11.5, 20.0, 43_378.508_967),
        (40.0, 13.0, 20.0, 44_083.693_718),
    ] {
        let cylinder = seamed_cylinder([0.0; 3], diameter / 2.0, 36.0);
        let cutter = make_box([-30.0, flat_y, -5.0], [60.0, 20.0, 50.0]).unwrap();
        let b = crate::boolean::boolean(cylinder, cutter, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let o = order(&b);
        let flat = face(&b, &o, |bx| {
            (bx.min().y - flat_y).abs() < 1e-8 && (bx.max().y - flat_y).abs() < 1e-8
        });
        let top = [
            Point3::new(0.0, flat_y, 36.0),
            Point3::new(0.0, -diameter / 2.0, 36.0),
        ];
        let inputs = top.map(|p| pick_edge(&b, &o, p));
        let h = match recorded(&b, &o, Made::Local { moved: &[flat] }, || {
            super::draft(
                &b,
                &o,
                &[flat],
                [0.0, 0.0, 36.0],
                z,
                z,
                degrees.to_radians(),
            )
        }) {
            Ok(h) => h,
            Err(e) => {
                failed.push(format!(
                    "diameter {diameter}, flat {flat_y}, {degrees} degrees: {e}"
                ));
                continue;
            }
        };
        assert!(b.is_manifold_solid().unwrap());
        assert_eq!(b.solid_count().unwrap(), 1);
        assert!(
            h.faces.iter().any(|f| f.change == Change::Modified
                && f.origins.as_slice() == [FaceOrigin::Face(flat)]),
            "{h:?}"
        );
        let out = order(&b);
        for (p, input) in top.into_iter().zip(inputs) {
            let output = pick_edge(&b, &out, p);
            assert_eq!(h.edges.get(output).unwrap().as_slice(), [input], "{p:?}");
        }
        let got = volume(&b);
        assert!(
            (got - expected).abs() <= 0.001,
            "{diameter}/{flat_y}: {got} vs {expected}"
        );
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// #3639. The flat face reaches the lower rim at atan((20.5 - 11) / 36).
/// The reference volumes integrate the disk clipped by y <= 11 + (36 - z) * tan(angle),
/// splitting the integral at the height where the plane is tangent to the cylinder.
#[test]
#[allow(
    clippy::disallowed_methods,
    reason = "angle conversion in an analytic test fixture"
)]
fn a_cylinder_flat_drafts_past_the_lower_rim() {
    use crate::history::{recorded, Change, FaceHistory, FaceOrigin, Made};

    all_fixes();
    let build = |bore: Option<f64>| {
        let cylinder = make_cylinder([0.0; 3], 20.5, 36.0).unwrap();
        let cutter = make_box([-30.0, 11.0, -5.0], [60.0, 20.0, 50.0]).unwrap();
        let b = crate::boolean::boolean(cylinder, cutter, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        if let Some(y) = bore {
            let hole = make_cylinder([0.0, y, -2.0], 2.0, 40.0).unwrap();
            return crate::boolean::boolean(b, hole, crate::BooleanOp::Subtract)
                .unwrap()
                .unwrap();
        }
        b
    };
    let draft = |b: &Body, degrees: f64| {
        let o = order(b);
        let flat = face(b, &o, |bx| {
            (bx.min().y - 11.0).abs() < 1e-8 && (bx.max().y - 11.0).abs() < 1e-8
        });
        let z = [0.0, 0.0, 1.0];
        recorded(b, &o, Made::Local { moved: &[flat] }, || {
            super::draft(b, &o, &[flat], [0.0, 0.0, 36.0], z, z, degrees.to_radians())
        })
        .map(|h| (h, flat))
    };
    let mut refusals = Vec::new();
    for (degrees, plain_volume) in [
        (14.78_f64, 44_113.655_202),
        (14.7826, 44_114.283430),
        (14.7829, 44_114.355904),
        (14.79, 44_116.070_287),
        (15.0, 44_166.059_856),
        (18.0, 44_755.735_525),
        (20.0, 45_053.297_035),
    ] {
        for bore in [None, Some(-6.0)] {
            let b = build(bore);
            let bore_face = bore.map(|_| {
                face(&b, &order(&b), |bx| {
                    (bx.min().y + 8.0).abs() < 1e-8 && (bx.max().y + 4.0).abs() < 1e-8
                })
            });
            let (h, flat) = match draft(&b, degrees) {
                Ok(value) => value,
                Err(e) => {
                    refusals.push(format!("{degrees} degrees, bore {bore:?}: {e}"));
                    continue;
                }
            };
            assert!(b.is_manifold_solid().unwrap(), "{degrees} degrees");
            let expected = plain_volume - bore.map_or(0.0, |_| 144.0 * PI);
            let got = volume(&b);
            assert!(
                (got - expected).abs() < 1e-3,
                "{degrees} degrees: {got} vs {expected}"
            );
            assert_eq!(
                h.faces
                    .iter()
                    .filter(|f| **f
                        == FaceHistory {
                            change: Change::Modified,
                            origins: vec![FaceOrigin::Face(flat)],
                        })
                    .count(),
                1,
                "{h:?}"
            );
            if degrees > 14.7826 {
                assert_eq!(
                    h.faces
                        .iter()
                        .filter(|f| f.change == Change::Merged
                            && f.origins.len() == 2
                            && !f.origins.contains(&FaceOrigin::Face(flat)))
                        .count(),
                    1,
                    "{h:?}"
                );
            }
            if let Some(bore_face) = bore_face {
                assert!(
                    h.faces.contains(&FaceHistory {
                        change: Change::Kept,
                        origins: vec![FaceOrigin::Face(bore_face)],
                    }),
                    "{h:?}"
                );
            }
        }
    }
    assert!(refusals.is_empty(), "{refusals:#?}");
    let breakout = build(Some(10.2));
    let before = serde_json::to_vec(&breakout.to_record().unwrap().0).unwrap();
    assert!(draft(&breakout, 20.0).is_err());
    assert_eq!(
        before,
        serde_json::to_vec(&breakout.to_record().unwrap().0).unwrap()
    );
}

/// Reference volumes use the same clipped-disk integral as the 41 mm sweep.
#[test]
#[allow(
    clippy::disallowed_methods,
    reason = "angle conversion in an analytic test fixture"
)]
fn both_40_mm_cylinder_flats_draft_past_the_lower_rim() {
    all_fixes();
    for (flat_y, expected) in [(11.5, 43_378.508_967), (13.0, 44_083.693_718)] {
        let cylinder = make_cylinder([0.0; 3], 20.0, 36.0).unwrap();
        let cutter = make_box([-30.0, flat_y, -5.0], [60.0, 20.0, 50.0]).unwrap();
        let b = crate::boolean::boolean(cylinder, cutter, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let o = order(&b);
        let flat = face(&b, &o, |bx| {
            (bx.min().y - flat_y).abs() < 1e-8 && (bx.max().y - flat_y).abs() < 1e-8
        });
        let z = [0.0, 0.0, 1.0];
        super::draft(
            &b,
            &o,
            &[flat],
            [0.0, 0.0, 36.0],
            z,
            z,
            20.0_f64.to_radians(),
        )
        .unwrap_or_else(|e| panic!("flat at {flat_y} mm: {e}"));
        assert!(b.is_manifold_solid().unwrap(), "flat at {flat_y} mm");
        assert_eq!(b.solid_count().unwrap(), 1, "flat at {flat_y} mm");
        let got = volume(&b);
        assert!(
            (got - expected).abs() < 1e-3,
            "flat at {flat_y} mm: {got} vs {expected}"
        );
    }
}

#[test]
#[allow(
    clippy::disallowed_methods,
    reason = "fixed angle conversion for Draft test"
)]
fn a_split_cylinder_flat_keeps_both_wall_origins() {
    use crate::history::{recorded, Change, FaceHistory, FaceOrigin, Made};

    all_fixes();
    let record: solidcore_record::brep::Brep = serde_json::from_str(include_str!(
        "../../tests/data/issue_3639_split_cylinder.record.json"
    ))
    .unwrap();
    let mut jittered = record.clone();
    let mut cylinders = jittered.faces.iter_mut().filter_map(|face| {
        if let solidcore_record::brep::Surface::Cylinder { radius, .. } = &mut face.surface {
            Some(radius)
        } else {
            None
        }
    });
    assert!(cylinders.next().is_some());
    let radius = cylinders.next().unwrap();
    // Two ULPs (about 7e-15 mm) preserve the surface within body tolerance,
    // but used to prevent the split wall from taking the rim route.
    *radius = radius.next_up().next_up();
    for record in [&record, &jittered] {
        for (degrees, expected) in [
            (14.78_f64, 44_113.655_202),
            (14.79, 44_116.070_287),
            (20.0, 45_053.297_035),
        ] {
            let (b, o) = Body::from_record(record, true).unwrap();
            assert!(b.is_manifold_solid().unwrap());
            assert_eq!(o.faces.len(), 5);
            assert!((volume(&b) - 39_183.764_006).abs() < 1e-3);
            let flat = face(&b, &o, |bx| {
                (bx.min().y - 11.0).abs() < 1e-8 && (bx.max().y - 11.0).abs() < 1e-8
            });
            let z = [0.0, 0.0, 1.0];
            let history = recorded(&b, &o, Made::Local { moved: &[flat] }, || {
                super::draft(
                    &b,
                    &o,
                    &[flat],
                    [0.0, 0.0, 36.0],
                    z,
                    z,
                    degrees.to_radians(),
                )
            })
            .unwrap_or_else(|e| panic!("{degrees} degrees: {e}"));
            assert!(b.is_manifold_solid().unwrap(), "{degrees} degrees");
            let got = volume(&b);
            assert!((got - expected).abs() < 1e-3, "{degrees} degrees: {got}");
            if degrees > 14.78 {
                // A one-to-one mapping of all five input faces proves that neither
                // cylindrical piece was lost, duplicated, or merged into the other.
                assert_eq!(history.faces.len(), o.faces.len(), "{history:?}");
                for i in 0..o.faces.len() {
                    let wanted = FaceHistory {
                        change: if i == flat {
                            Change::Modified
                        } else {
                            Change::Kept
                        },
                        origins: vec![FaceOrigin::Face(i)],
                    };
                    assert_eq!(
                        history.faces.iter().filter(|&f| *f == wanted).count(),
                        1,
                        "{history:?}"
                    );
                }
            }
        }
    }
}

/// The old top rim stays at the neutral plane. A later fillet must be able
/// to follow its original edge, not just find a fresh edge at the same point.
#[test]
#[allow(
    clippy::disallowed_methods,
    reason = "fixed Draft angles for a regression fixture"
)]
fn a_drafted_cylinder_flat_keeps_the_top_edge_for_a_later_fillet() {
    use crate::blend::{blend_ordered, BlendOptions};
    use crate::history::{recorded, Made};

    all_fixes();
    let pick = |b: &Body, o: &Order, point: [f64; 3]| {
        let k = Kernel::default();
        let brep = b.lock();
        let [x, y, z] = point;
        let point = Point3::new(x, y, z);
        let candidates: Vec<_> = o
            .edges
            .iter()
            .enumerate()
            .filter(|&(_, &e)| {
                edge_closest_point(&k, &brep, e, point).is_ok_and(|c| c.closest.distance < 1e-8)
            })
            .map(|(i, _)| i)
            .collect();
        let [index] = candidates.as_slice() else {
            panic!("expected one top edge at {point:?}; found {candidates:?}");
        };
        *index
    };

    let mut missing = Vec::new();
    for degrees in [14.78_f64, 14.79, 20.0] {
        let c = make_cylinder([0.0; 3], 20.5, 36.0).unwrap();
        let cut = make_box([-30.0, 11.0, -5.0], [60.0, 20.0, 50.0]).unwrap();
        let b = crate::boolean::boolean(c, cut, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let before = order(&b);
        let flat = face(&b, &before, |bb| {
            (bb.min().y - 11.0).abs() < 1e-8 && (bb.max().y - 11.0).abs() < 1e-8
        });
        let rim = [
            ("top chord", [0.0, 11.0, 36.0]),
            ("top arc", [12.3, -16.4, 36.0]),
        ];
        let originals = rim.map(|(_, p)| pick(&b, &before, p));
        let z = [0.0, 0.0, 1.0];
        let history = recorded(&b, &before, Made::Local { moved: &[flat] }, || {
            super::draft(
                &b,
                &before,
                &[flat],
                [0.0, 0.0, 36.0],
                z,
                z,
                degrees.to_radians(),
            )
        })
        .unwrap_or_else(|e| panic!("Draft {degrees}°: {e}"));
        assert!(b.is_manifold_solid().unwrap());
        let record = b.to_record().unwrap().0;
        // Separate copies so rounding one edge cannot affect the other probe.
        for ((label, p), input) in rim.into_iter().zip(originals) {
            let (reopened, reopened_order) = Body::from_record(&record, true).unwrap();
            let output = pick(&reopened, &reopened_order, p);
            let origins = history.edges.get(output).unwrap();
            let mapped: Vec<_> = history
                .edges
                .iter()
                .enumerate()
                .filter_map(|(i, origins)| origins.contains(&input).then_some(i))
                .collect();
            if mapped.as_slice() != [output] || origins.as_slice() != [input] {
                missing.push(format!(
                    "{degrees}° {label}: input {input}, physical output {output}, origins {origins:?}, mapped {mapped:?}"
                ));
            }
            blend_ordered(
                &reopened,
                &reopened_order,
                Blend::Round,
                &[output],
                &[0.25],
                &[],
                Corners::Filled,
                BlendOptions::default(),
            )
            .unwrap_or_else(|e| panic!("{degrees}° {label}: saved edge would not fillet: {e}"));
        }
    }
    assert!(
        missing.is_empty(),
        "lost top-edge history:\n{}",
        missing.join("\n")
    );
}

#[test]
#[allow(
    clippy::disallowed_methods,
    reason = "analytic angles in fixed Draft fixtures"
)]
fn a_cylinder_flat_can_draft_past_the_upper_rim() {
    all_fixes();
    let cylinder = make_cylinder([0.0; 3], 20.5, 36.0).unwrap();
    let cutter = make_box([-30.0, 11.0, -5.0], [60.0, 20.0, 50.0]).unwrap();
    let body = crate::boolean::boolean(cylinder, cutter, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let o = order(&body);
    let flat = face(&body, &o, |bx| {
        (bx.min().y - 11.0).abs() < 1e-8 && (bx.max().y - 11.0).abs() < 1e-8
    });
    let down = [0.0, 0.0, -1.0];
    super::draft(
        &body,
        &o,
        &[flat],
        [0.0; 3],
        down,
        down,
        20.0_f64.to_radians(),
    )
    .unwrap();
    assert!(body.is_manifold_solid().unwrap());
    assert!((volume(&body) - 45_053.297_035).abs() < 1e-3);
}

#[test]
#[allow(
    clippy::disallowed_methods,
    reason = "analytic angle in a fixed Draft fixture"
)]
fn a_double_d_shaft_keeps_its_opposite_flat_when_drafted() {
    use crate::history::{recorded, Change, FaceHistory, FaceOrigin, Made};

    all_fixes();
    let cylinder = make_cylinder([0.0; 3], 20.5, 36.0).unwrap();
    let cutter = make_box([-30.0, 11.0, -5.0], [60.0, 20.0, 50.0]).unwrap();
    let first = crate::boolean::boolean(cylinder, cutter, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let cutter = make_box([-30.0, -30.0, -5.0], [60.0, 19.0, 50.0]).unwrap();
    let body = crate::boolean::boolean(first, cutter, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let o = order(&body);
    let find_flat = |y: f64| {
        face(&body, &o, |bx| {
            (bx.min().y - y).abs() < 1e-8 && (bx.max().y - y).abs() < 1e-8
        })
    };
    let (flat, opposite) = (find_flat(11.0), find_flat(-11.0));
    let z = [0.0, 0.0, 1.0];
    let prior_volume = volume(&body);
    let history = recorded(&body, &o, Made::Local { moved: &[flat] }, || {
        super::draft(
            &body,
            &o,
            &[flat],
            [0.0, 0.0, 36.0],
            z,
            z,
            5.0_f64.to_radians(),
        )
    })
    .unwrap();
    assert!(body.is_manifold_solid().unwrap());
    assert!(volume(&body) > prior_volume);
    assert!(history.faces.contains(&FaceHistory {
        change: Change::Kept,
        origins: vec![FaceOrigin::Face(opposite)],
    }));
}

/// A cylinder of radius `r` from `base` for `h` along +x (`along_y` false) or +y (true), framed as
/// SolidCraft's `solid.cylinder` frames one on an axis: the circle's x the horizontal Z x axis
/// (+y for an axis along x, -x for one along y), its y the axis x that, and its seam turned
/// 0.6131 from x (`SEAM_ANGLE`, `crates/kernel-solidcore/src/build.rs`).
#[allow(clippy::disallowed_methods)] // the cylinder's placement, not ops geometry
fn lying_cylinder(base: [f64; 3], r: f64, h: f64, along_y: bool) -> Body {
    let c = make_cylinder([0.0; 3], r, h).unwrap();
    let (s, k) = det::sin_cos(0.6131_f64);
    let (ex, ey, n) = if along_y {
        ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0])
    } else {
        ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
    };
    let row = |a: f64, b: f64| [0, 1, 2].map(|i| a * ex[i] + b * ey[i]);
    let (x, y) = (row(k, s), row(-s, k));
    c.transform(&[
        [x[0], x[1], x[2], 0.0],
        [y[0], y[1], y[2], 0.0],
        [n[0], n[1], n[2], 0.0],
        [base[0], base[1], base[2], 1.0],
    ])
    .unwrap();
    c
}

/// solidcore#3454, the shell of SolidCraft's `fuzz_seed_158_shell` (#24551), rebuilt from the
/// issue's five steps: the box 27.5 x 57.5 x 10 less the cylinder r 5 along x about
/// (y, z) = (0, -2.5) from x = 25 (a notch at the corner, its end wall x = 25), a tower
/// 7.5 x 22.5 x 25 on top, and the cylinder r 3.75 along y about (x, z) = (27.5, -2.5) for
/// y in [0, 17.5] joined across the box's end wall and the notch, 6.25 below the bottom. With
/// its record order and the bottom face (z = 0) by its record index.
fn crossed_cut_and_join_cylinders() -> (Body, Order, usize) {
    let unite = |a, b| {
        crate::boolean::boolean(a, b, crate::BooleanOp::Union)
            .unwrap()
            .unwrap()
    };
    let b = make_box([0.0; 3], [27.5, 57.5, 10.0]).unwrap();
    let b = crate::boolean::boolean(
        b,
        lying_cylinder([25.0, 0.0, -2.5], 5.0, 17.5, false),
        crate::BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let b = unite(b, make_box([12.5, 25.0, 0.0], [7.5, 22.5, 25.0]).unwrap());
    let b = unite(b, lying_cylinder([27.5, 0.0, -2.5], 3.75, 17.5, true));
    let o = order(&b);
    let bottom = face(&b, &o, |bx| {
        bx.min().z.abs() < 1e-9 && bx.max().z.abs() < 1e-9
    });
    (b, o, bottom)
}

/// The cavity of [`crossed_cut_and_join_cylinders`] shelled `t` inward open at its bottom, by
/// the mitred construction (`docs/offset-and-shell.md` §5): each piece's faces move `t` into
/// the material, so the cavity is ((box inset, from the open plane z = 0) u (tower inset)) less
/// the cut cylinder grown to r 5 + t from x = 25 - t, u the join cylinder shrunk to r 3.75 - t
/// for y in [t, 17.5 - t]. It lies inside the body, so the shell's volume is the body's less
/// this one's.
fn crossed_cylinders_cavity(t: f64) -> Body {
    let boolean = |a, b, op| crate::boolean::boolean(a, b, op).unwrap().unwrap();
    let inside = make_box([t, t, 0.0], [27.5 - 2.0 * t, 57.5 - 2.0 * t, 10.0 - t]).unwrap();
    let tower = make_box(
        [12.5 + t, 25.0 + t, 1.0],
        [7.5 - 2.0 * t, 22.5 - 2.0 * t, 24.0 - t],
    )
    .unwrap();
    let q = boolean(inside, tower, crate::BooleanOp::Union);
    let cut = lying_cylinder([25.0 - t, 0.0, -2.5], 5.0 + t, 20.0, false);
    let q = boolean(q, cut, crate::BooleanOp::Subtract);
    let join = lying_cylinder([27.5, t, -2.5], 3.75 - t, 17.5 - 2.0 * t, true);
    boolean(q, join, crate::BooleanOp::Union)
}

/// solidcore#3454: past a wall of 1/8 the offset of the edge between the notch's end wall and
/// the join cylinder, x = 25 - t, z = -2.5 + sqrt((3.75 - t)^2 - (2.5 + t)^2), passes below the
/// open plane z = 0, and the shell was refused (not a manifold solid at 0.126; at 0.5 "an edge
/// of its offset closes to nothing", from 0.63 "a gap in its offset's loops cannot be
/// bridged"). Up to 1/8 it builds. Each wall shells to a valid solid whose volume is the body's
/// less the mitred cavity's.
///
/// Up to 1/8 (walls 0.05, 0.1 and 0.124, which keep the ordinary offset) the shell has the
/// body's 17 faces, the insets of the 16 that move, and the piece of the open plane that
/// floors the cavity over the join cylinder's wall: 34. Past it, up to 5/8 where the two
/// insets stop meeting, the cavity is made on each side of the open plane with that side's
/// seams turned clear of its rims and its seam splits joined, and has 17 faces too: the box's
/// five walls and the tower's five, the floor's piece, the notch's end wall, one face for the
/// cut cylinder (the body's two pieces of it, split by its seam, joined), the join cylinder's
/// inset on each side of the open plane, and its two ends (the inset of the face y = 0 is in
/// two, the box's front and the join cylinder's end). From 0.375 the side above the open
/// plane was refused with the whole body's seams ("the offset of face 4 leaves a gap").
#[test]
fn crossed_cylinders_shell_past_the_wall_where_their_edge_dips_below_the_open_face() {
    all_fixes();
    for (t, counts) in [
        (0.05, [34, 88, 58]),
        (0.1, [34, 88, 58]),
        (0.124, [34, 88, 58]),
        (0.126, [34, 87, 57]),
        (0.2, [34, 87, 57]),
        (0.3, [34, 87, 57]),
        (0.375, [34, 87, 57]),
        (0.5, [34, 87, 57]),
        (0.62, [34, 87, 57]),
    ] {
        let (body, o, bottom) = crossed_cut_and_join_cylinders();
        let expected = volume(&body) - volume(&crossed_cylinders_cavity(t));
        shell(&body, &o, &[bottom], -t).unwrap_or_else(|e| panic!("wall {t}: {e}"));
        let report = body.check(crate::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "wall {t}: {}", report.text);
        let v = volume(&body);
        assert!(rel(v, expected) < 1e-9, "wall {t}: {v} against {expected}");
        assert_eq!(
            body.counts().unwrap(),
            counts,
            "wall {t}: faces, edges, vertices"
        );
        // one shell: the outer wall and the cavity's meet at the opening
        assert_eq!(body.to_record().unwrap().0.shells.len(), 1, "wall {t}");
    }
}

/// #3639: the exact B-rep of a circle-and-chord sketch extruded by 36 mm.
/// At 20 degrees the angled plane misses the lower rim. Its clipped-disk
/// integral is the same as for the box-cut shape in the existing sweep.
#[test]
#[allow(
    clippy::disallowed_methods,
    reason = "fixed angle conversion for Draft test"
)]
fn extruded_d_drafts_past_the_lower_rim() {
    use crate::history::{recorded, Change, FaceOrigin, Made};

    all_fixes();
    let record: solidcore_record::brep::Brep = serde_json::from_str(include_str!(
        "../../tests/data/issue_3639_extruded_d_trace.record.json"
    ))
    .unwrap();
    let (b, o) = Body::from_record(&record, true).unwrap();
    let flat = face(&b, &o, |bx| {
        (bx.min().y - 11.0).abs() < 1e-8 && (bx.max().y - 11.0).abs() < 1e-8
    });
    let rim = [Point3::new(0.0, 11.0, 36.0), Point3::new(12.3, -16.4, 36.0)];
    let pick = |b: &Body, o: &Order, p: Point3| {
        let k = Kernel::default();
        let brep = b.lock();
        let picks: Vec<_> = o
            .edges
            .iter()
            .enumerate()
            .filter(|&(_, &e)| {
                edge_closest_point(&k, &brep, e, p).is_ok_and(|hit| hit.closest.distance < 1e-8)
            })
            .map(|(i, _)| i)
            .collect();
        let [i] = picks.as_slice() else {
            panic!("expected one edge at {p:?}; got {picks:?}")
        };
        *i
    };
    let inputs = rim.map(|p| pick(&b, &o, p));
    let z = [0.0, 0.0, 1.0];
    let history = recorded(&b, &o, Made::Local { moved: &[flat] }, || {
        super::draft(
            &b,
            &o,
            &[flat],
            [0.0, 0.0, 36.0],
            z,
            z,
            20.0_f64.to_radians(),
        )
    })
    .unwrap();
    assert!(b.is_manifold_solid().unwrap());
    assert_eq!(b.solid_count().unwrap(), 1);
    assert!((volume(&b) - 45_053.297_035).abs() < 1e-3);
    assert!(
        history
            .faces
            .iter()
            .any(|f| f.change == Change::Modified
                && f.origins.as_slice() == [FaceOrigin::Face(flat)]),
        "{history:?}"
    );
    let out = order(&b);
    for (p, input) in rim.into_iter().zip(inputs) {
        let output = pick(&b, &out, p);
        assert_eq!(
            history.edges.get(output).unwrap().as_slice(),
            [input],
            "{p:?}"
        );
    }
}

/// The certified plain-cylinder closure does not apply to a sketch extrusion
/// with a bore. Keep the specific closure refusal and leave its solid intact.
#[test]
#[allow(
    clippy::disallowed_methods,
    reason = "fixed angle conversion for Draft test"
)]
fn extruded_d_with_bore_reports_opening_and_rolls_back() {
    all_fixes();
    let record: solidcore_record::brep::Brep = serde_json::from_str(include_str!(
        "../../tests/data/issue_3639_extruded_d_trace.record.json"
    ))
    .unwrap();
    let (stock, _) = Body::from_record(&record, true).unwrap();
    let tool = make_cylinder([0.0, -6.0, -1.0], 2.0, 38.0).unwrap();
    let body = crate::boolean::boolean(stock, tool, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let o = order(&body);
    let flat = face(&body, &o, |bx| {
        (bx.min().y - 11.0).abs() < 1e-8 && (bx.max().y - 11.0).abs() < 1e-8
    });
    let z = [0.0, 0.0, 1.0];
    let before = serde_json::to_vec(&body.to_record().unwrap().0).unwrap();
    let err = super::draft(
        &body,
        &o,
        &[flat],
        [0.0, 0.0, 36.0],
        z,
        z,
        20.0_f64.to_radians(),
    )
    .unwrap_err();
    assert!(
        matches!(err, Error::Refused { operation: "draft", reason }
            if reason.contains("could not be extended to close the opening")),
        "{err:?}"
    );
    assert!(body.is_manifold_solid().unwrap());
    assert_eq!(
        serde_json::to_vec(&body.to_record().unwrap().0).unwrap(),
        before
    );
}

/// Issue #32126: shelling an open box whose cavity is narrow relative to the box size
/// (e.g. a 0.02 mm cavity in a 60000 x 40000 x 25000 block, or 0.003 mm in a 4000-wide
/// block) must not fail during offset geometry shrinking with `trim boundaries too close
/// together`.
#[test]
fn issue_32126_shell_open_narrow_cavity_on_large_block() {
    all_fixes();
    let cases = [
        (
            "60k far cavity 0.02",
            [100_000.0, -200_000.0, 50_000.0],
            [60_000.0, 40_000.0, 25_000.0],
            0.02,
        ),
        (
            "60k origin cavity 0.02",
            [0.0, 0.0, 0.0],
            [60_000.0, 40_000.0, 25_000.0],
            0.02,
        ),
        (
            "60k far cavity 0.03",
            [100_000.0, -200_000.0, 50_000.0],
            [60_000.0, 40_000.0, 25_000.0],
            0.03,
        ),
        (
            "60k origin cavity 0.03",
            [0.0, 0.0, 0.0],
            [60_000.0, 40_000.0, 25_000.0],
            0.03,
        ),
        (
            "60k far cavity 0.04",
            [100_000.0, -200_000.0, 50_000.0],
            [60_000.0, 40_000.0, 25_000.0],
            0.04,
        ),
        (
            "60k origin cavity 0.04",
            [0.0, 0.0, 0.0],
            [60_000.0, 40_000.0, 25_000.0],
            0.04,
        ),
        (
            "60k origin cavity 0.05",
            [0.0, 0.0, 0.0],
            [60_000.0, 40_000.0, 25_000.0],
            0.05,
        ),
        (
            "4k origin cavity 0.003",
            [0.0, 0.0, 0.0],
            [6_000.0, 4_000.0, 2_500.0],
            0.003,
        ),
    ];
    let mut failures = Vec::new();
    for (label, corner, size, cavity) in cases {
        let [a, b, c] = size;
        let t = 0.5 * (b - cavity);
        let blk = make_box(corner, size).unwrap();
        let o = order(&blk);
        let top_z = corner[2] + c;
        let top = face(&blk, &o, |bx| {
            (bx.min().z - top_z).abs() < 1e-6 && (bx.max().z - top_z).abs() < 1e-6
        });
        if let Err(e) = shell(&blk, &o, &[top], -t) {
            failures.push(format!("{label}: shell failed: {e}"));
            continue;
        }
        if !blk.is_manifold_solid().unwrap() {
            failures.push(format!("{label}: not manifold solid"));
            continue;
        }
        let check = blk.check(crate::CheckLevel::All).unwrap();
        if check.failures != 0 {
            failures.push(format!("{label}: check failed: {}", check.text));
            continue;
        }
        let full_vol = a * b * c;
        let want_cavity = (a - 2.0 * t) * (b - 2.0 * t) * (c - t);
        let got = volume(&blk);
        let got_cavity = full_vol - got;
        let tol = 1e-6 * want_cavity;
        assert!(
            want_cavity > tol,
            "{label}: tolerance {tol} exceeds cavity {want_cavity}"
        );
        if !got.is_finite() || (got_cavity - want_cavity).abs() > tol {
            failures.push(format!(
                "{label}: cavity {got_cavity} != {want_cavity} (tol {tol})"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "#32126 failures:\n{}",
        failures.join("\n")
    );
}

/// The rounded outset of a body whose round hole's rim tube pinches at the hole's axis (design
/// note `offset-tube-pinch`): with `d >= rho` the wall's offset vanishes, the hole is filled,
/// and over each rim the offset keeps the tube's part `v in [pi/2, v*]`, `cos v* = -rho/d`, a
/// torus face of major radius `rho` and minor `d` closing at the apex on the axis at
/// `h* = sqrt(d^2 - rho^2)` above the rim's plane, the dimple above it left out.
mod tube_pinch {
    use super::*;
    use solidcore::surface::surface::SurfaceKind;
    use solidcore::topology::vertex;

    /// A box `a x b x c` grown by `d`, rounded: `(V0, A0)`.
    fn grown_box(a: f64, b: f64, c: f64, d: f64) -> (f64, f64) {
        (
            a * b * c
                + 2.0 * (a * b + b * c + c * a) * d
                + PI * (a + b + c) * d * d
                + 4.0 * PI * d * d * d / 3.0,
            2.0 * (a * b + b * c + c * a) + 2.0 * PI * (a + b + c) * d + 4.0 * PI * d * d,
        )
    }

    /// The dimple over one rim, `(volume, torus area)`, its floor at `u` above the rim's plane
    /// where it is kept (above the apex): the space `r < rho`, `(rho - r)^2 + z^2 > d^2`,
    /// `max(u, .) < z <= d`, and the torus's area from `v = pi/2` to where it ends.
    #[allow(clippy::disallowed_methods)] // closed-form oracle
    fn dimple(rho: f64, d: f64, u: Option<f64>) -> (f64, f64) {
        let q = (d * d - rho * rho).max(0.0).sqrt();
        let phi = det::asin((rho / d).min(1.0));
        // the whole dimple: (pi rho^2 d) less the solid of revolution under the torus arc
        let whole = 2.0
            * PI
            * (d * rho * rho / 2.0 - rho / 2.0 * (rho * q + d * d * phi)
                + (d * d * d - q * q * q) / 3.0);
        let torus = |v: f64| 2.0 * PI * d * (rho * (v - PI / 2.0) - d * (1.0 - det::sin(v)));
        match u {
            Some(u) if u > q => {
                // cut at z = u: the torus to v_f = pi - asin(u/d), the floor disc of radius r_f
                let vf = PI - det::asin(u / d);
                let rf = rho + d * det::cos(vf);
                // the part of the dimple under u: r < rf at heights h(r)..u
                // volume between the torus and z = u over r < rf: integral of 2 pi r (u - h(r))
                // with h(r) = sqrt(d^2 - (rho - r)^2); as `whole` with d^2 - (rho-r)^2 bounds
                let below = {
                    // integral_0^rf 2 pi r sqrt(d^2 - (rho - r)^2) dr, t = rho - r
                    let f = |t: f64| {
                        // antiderivative of (rho - t) sqrt(d^2 - t^2) in t
                        let w = (d * d - t * t).max(0.0).sqrt();
                        rho * (t * w / 2.0 + d * d / 2.0 * det::asin((t / d).clamp(-1.0, 1.0)))
                            + w * w * w / 3.0
                    };
                    let integral = 2.0 * PI * (f(rho) - f(rho - rf));
                    PI * rf * rf * u - integral
                };
                (whole - below, torus(vf))
            }
            _ => (whole, torus(PI / 2.0 + phi)),
        }
    }

    /// The plate `[-w/2, w/2]^2 x [0, t]` less the cylinder of radius `rho` on the z axis
    /// from `z0` up past the top.
    fn holed(w: f64, t: f64, rho: f64, z0: f64) -> Body {
        let plate = make_box([-w / 2.0, -w / 2.0, 0.0], [w, w, t]).unwrap();
        let drill = make_cylinder([0.0, 0.0, z0], rho, t - z0 + 5.0).unwrap();
        crate::boolean::boolean(plate, drill, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap()
    }

    /// Checks `b` (the outset) against `(v, a)` and its dimples: a valid manifold solid, its
    /// torus faces of radii `(rho, d)` (`faces` of them), and a vertex on the z axis at each of
    /// `apexes`.
    fn assert_pinched(
        b: &Body,
        (v, a): (f64, f64),
        rho: f64,
        d: f64,
        faces: usize,
        apexes: &[f64],
    ) {
        let area = b.area(1e-10).unwrap();
        assert!(rel(volume(b), v) < 1e-9, "V {} vs {v}", volume(b));
        assert!(rel(area, a) < 1e-9, "A {area} vs {a}");
        assert!(b.is_manifold_solid().unwrap());
        assert!(b.check(crate::CheckLevel::All).unwrap().is_valid());
        let brep = b.lock();
        let tori = brep
            .face_list()
            .iter()
            .filter(|&&f| {
                brep.face(f).unwrap().surface.as_ref().is_some_and(|s| {
                    matches!(s.kind(), SurfaceKind::Torus(t)
                        if (t.major_radius() - rho).abs() < 1e-9
                            && (t.minor_radius() - d).abs() < 1e-9)
                })
            })
            .count();
        assert_eq!(tori, faces, "torus faces");
        for &z in apexes {
            assert!(
                brep.vertex_list().iter().any(|&x| {
                    let p = vertex::point(&brep, x).unwrap();
                    det::sqrt(p.x * p.x + p.y * p.y) < 1e-9 && (p.z - z).abs() < 1e-9
                }),
                "no apex at z {z}"
            );
        }
    }

    #[test]
    #[allow(clippy::disallowed_methods)] // closed-form oracle
    fn a_through_hole_grown_past_its_radius_fills_and_dimples_both_rims() {
        all_fixes();
        // spindle (d 4 > rho 3), horn (d = rho 3), and the horn at a wider scale
        for (w, t, rho, d, want) in [
            (20.0, 4.0, 3.0, 4.0, (8548.44724650172, 2430.166661073631)),
            (20.0, 4.0, 3.0, 3.0, (6300.904006357122, 2070.4846720026976)),
            (
                60.0,
                4.0,
                20.0,
                20.0,
                (362114.3483693319, 29124.708959805027),
            ),
        ] {
            let (v0, a0) = grown_box(w, w, t, d);
            let (dv, ta) = dimple(rho, d, None);
            let derived = (v0 - 2.0 * dv, a0 - 2.0 * PI * rho * rho + 2.0 * ta);
            assert!(rel(derived.0, want.0) < 1e-12 && rel(derived.1, want.1) < 1e-12);
            let x = holed(w, t, rho, -1.0);
            offset_solid(&x, d, true).unwrap_or_else(|e| panic!("rho {rho} d {d}: {e}"));
            let h = (d * d - rho * rho).sqrt();
            assert_pinched(&x, want, rho, d, 2, &[t + h, -h]);
        }
    }

    #[test]
    #[allow(clippy::disallowed_methods)] // closed-form oracle
    fn a_blind_bore_and_a_recess_grown_past_their_radius() {
        all_fixes();
        let (rho, d) = (3.0f64, 4.0f64);
        let h = (d * d - rho * rho).sqrt();
        // a bore 8 deep in a block 10 high: its floor, raised to 4 below the top, is buried
        let x = holed(20.0, 10.0, rho, 2.0);
        let (v0, a0) = grown_box(20.0, 20.0, 10.0, d);
        let (dv, ta) = dimple(rho, d, Some(d - 8.0));
        let want = (v0 - dv, a0 - PI * rho * rho + ta);
        assert!(rel(want.0, 13175.698418612252) < 1e-12 && rel(want.1, 3059.3310498558026) < 1e-12);
        offset_solid(&x, d, true).unwrap();
        assert_pinched(&x, want, rho, d, 1, &[10.0 + h]);
        // a recess 1 deep in a plate 4 high: its floor, raised to 3 above the top, is above the
        // apex (h* = sqrt 7): the floor's disc of radius 3 - sqrt 7 is kept
        let x = holed(20.0, 4.0, rho, 3.0);
        let (v0, a0) = grown_box(20.0, 20.0, 4.0, d);
        let (dv, ta) = dimple(rho, d, Some(d - 1.0));
        let rf = rho - (d * d - 9.0f64).sqrt();
        let want = (v0 - dv, a0 - PI * rho * rho + ta + PI * rf * rf);
        assert!(
            rel(want.0, 8554.14919531404) < 1e-12 && rel(want.1, 2428.3825924296486) < 1e-12,
            "{want:?}"
        );
        offset_solid(&x, d, true).unwrap();
        assert_pinched(&x, want, rho, d, 1, &[]);
    }

    /// The closed profile at height `z`: straight lines between `pts`, and an arc of radius
    /// `r` about `(cx, cy)` from angle `a0` to `a1` (radians, counter-clockwise) wherever the
    /// entry is an arc.
    enum Piece {
        To(f64, f64),
        Arc(f64, f64, f64, f64, f64),
    }

    #[allow(clippy::disallowed_methods)] // the test profile's arc ends, not ops geometry
    fn prism(z: f64, height: f64, start: (f64, f64), pieces: &[Piece]) -> Body {
        use crate::sweep::Curve as C;
        let mut at = start;
        let mut curves = Vec::new();
        for p in pieces {
            match *p {
                Piece::To(x, y) => {
                    curves.push(C::Line {
                        start: [at.0, at.1, z],
                        end: [x, y, z],
                    });
                    at = (x, y);
                }
                Piece::Arc(cx, cy, r, a0, a1) => {
                    curves.push(C::Arc {
                        center: [cx, cy, z],
                        axis: [0.0, 0.0, 1.0],
                        reference: [1.0, 0.0, 0.0],
                        radius: r,
                        start: a0,
                        end: a1,
                    });
                    at = (cx + r * det::cos(a1), cy + r * det::sin(a1));
                }
            }
        }
        crate::sweep::extrude(
            &curves,
            [0.0, 0.0, 1.0],
            height,
            0.0,
            crate::sweep::DraftCorner::Curvature,
            true,
        )
        .unwrap()
    }

    /// The rectangle `[x0, x1] x [y0, y1]` with its corners rounded to `r`, as a prism.
    fn rounded_rect(x0: f64, x1: f64, y0: f64, y1: f64, r: f64, z: f64, h: f64) -> Body {
        let q = PI / 2.0;
        prism(
            z,
            h,
            (x0 + r, y0),
            &[
                Piece::To(x1 - r, y0),
                Piece::Arc(x1 - r, y0 + r, r, -q, 0.0),
                Piece::To(x1, y1 - r),
                Piece::Arc(x1 - r, y1 - r, r, 0.0, q),
                Piece::To(x0 + r, y1),
                Piece::Arc(x0 + r, y1 - r, r, q, 2.0 * q),
                Piece::To(x0, y0 + r),
                Piece::Arc(x0 + r, y0 + r, r, 2.0 * q, 3.0 * q),
            ],
        )
    }

    /// `[I0, I1, I2, I3]`, the integrals of `cos^n` over `[a, b]`.
    #[allow(clippy::disallowed_methods)] // closed-form oracle
    fn cos_powers(a: f64, b: f64) -> [f64; 4] {
        let (sa, sb) = (det::sin(a), det::sin(b));
        [
            b - a,
            sb - sa,
            (b - a) / 2.0 + (det::sin(2.0 * b) - det::sin(2.0 * a)) / 4.0,
            (sb - sb * sb * sb / 3.0) - (sa - sa * sa * sa / 3.0),
        ]
    }

    /// `integral over [a, b] of (c0 + c1 cos + c2 cos^2 + c3 cos^3)`.
    fn cos_poly(a: f64, b: f64, c: [f64; 4]) -> f64 {
        let i = cos_powers(a, b);
        c[0] * i[0] + c[1] * i[1] + c[2] * i[2] + c[3] * i[3]
    }

    /// Over one rim of a `w x h` opening whose corners are rounded to `rho`, grown by `d >= rho`:
    /// the `(volume, area)` the rounded outset leaves open above the rim's plane. At the height
    /// `u = d sin(phi)` the section is the opening moved in by `s = d cos(phi)`, a `w - 2s` by
    /// `h - 2s` rectangle with corners of radius `rho - s` where `s < rho` (`phi > phi_c`,
    /// `cos(phi_c) = rho / d`), square where not; the area is its perimeter times `d dphi`.
    #[allow(clippy::disallowed_methods)] // closed-form oracle
    fn opening_above(w: f64, h: f64, rho: f64, d: f64) -> (f64, f64) {
        let (half, pc) = (PI / 2.0, det::acos(rho / d));
        // (w - 2s)(h - 2s) d cos, less (4 - pi)(rho - s)^2 d cos past phi_c
        let v = cos_poly(
            0.0,
            half,
            [0.0, w * h * d, -2.0 * (w + h) * d * d, 4.0 * d * d * d],
        ) - (4.0 - PI)
            * cos_poly(
                pc,
                half,
                [0.0, rho * rho * d, -2.0 * rho * d * d, d * d * d],
            );
        // (2(w + h) - 8s) d, less (8 - 2 pi)(rho - s) d past phi_c
        let a = cos_poly(0.0, half, [2.0 * (w + h) * d, -8.0 * d * d, 0.0, 0.0])
            - (8.0 - 2.0 * PI) * cos_poly(pc, half, [rho * d, -d * d, 0.0, 0.0]);
        (v, a)
    }

    /// Checks `b` against `(v, a)`: a valid manifold solid with `faces` tori of radii `(rho, d)`.
    fn assert_cornered(b: &Body, (v, a): (f64, f64), rho: f64, d: f64, faces: usize) {
        assert_pinched(b, (v, a), rho, d, faces, &[]);
    }

    /// Round corners of a pocket, a window and an inside corner grown past their radius: over
    /// each rim the opening's corner, square above the apex `sqrt(d^2 - rho^2)`, is rounded
    /// below it by the torus over the corner's arc. The closed forms integrate the sections
    /// (derived independently of the construction; they agree with the design note's numbers).
    #[test]
    #[allow(clippy::disallowed_methods)] // closed-form oracle
    fn round_corners_grown_past_their_radius_keep_their_torus_below_the_apex() {
        all_fixes();
        // a block 40 x 30 x 10, a pocket 20 x 14 with corners of radius 2, 6 deep, grown by 3
        let block = make_box([0.0; 3], [40.0, 30.0, 10.0]).unwrap();
        let x = crate::boolean::boolean(
            block,
            rounded_rect(10.0, 30.0, 8.0, 22.0, 2.0, 4.0, 7.0),
            crate::BooleanOp::Subtract,
        )
        .unwrap()
        .unwrap();
        // closed form from the sections (the opening moved in by s = d cos(phi) at the height
        // d sin(phi), its corners rounded to rho - s while s < rho): the box's outset less the
        // pocket's column under the top, from the raised floor up, and the opening over it
        let (w, h, rho, d, depth) = (20.0, 14.0, 2.0, 3.0, 6.0);
        let (v0, a0) = grown_box(40.0, 30.0, 10.0, d);
        let (ov, oa) = opening_above(w, h, rho, d);
        let (iw, ih) = (w - 2.0 * d, h - 2.0 * d);
        let want = (
            v0 - iw * ih * (depth - d) - ov,
            a0 - (w * h - (4.0 - PI) * rho * rho) + iw * ih + 2.0 * (iw + ih) * (depth - d) + oa,
        );
        assert!(
            rel(want.0, 25008.108658735356) < 1e-12 && rel(want.1, 5633.355635493959) < 1e-12,
            "{want:?}"
        );
        offset_solid(&x, d, true).unwrap_or_else(|e| panic!("pocket: {e}"));
        assert_cornered(&x, want, rho, d, 4);
        // the window: a plate 40 x 30 x 4 with the same opening through it
        let plate = make_box([0.0; 3], [40.0, 30.0, 4.0]).unwrap();
        let x = crate::boolean::boolean(
            plate,
            rounded_rect(10.0, 30.0, 8.0, 22.0, 2.0, -1.0, 6.0),
            crate::BooleanOp::Subtract,
        )
        .unwrap()
        .unwrap();
        let t = 4.0;
        let (v0, a0) = grown_box(40.0, 30.0, t, d);
        let want = (
            v0 - iw * ih * t - 2.0 * ov,
            a0 - 2.0 * (w * h - (4.0 - PI) * rho * rho) + 2.0 * (iw + ih) * t + 2.0 * oa,
        );
        assert!(
            rel(want.0, 14575.527268062979) < 1e-12 && rel(want.1, 4580.5521262063522) < 1e-12,
            "{want:?}"
        );
        offset_solid(&x, d, true).unwrap_or_else(|e| panic!("window: {e}"));
        assert_cornered(&x, want, rho, d, 8);
        // an L plate 8 thick, its inside corner rounded to 4, grown by 5
        let q = PI / 2.0;
        let x = prism(
            0.0,
            8.0,
            (0.0, 0.0),
            &[
                Piece::To(0.0, 15.0),
                Piece::To(5.0, 15.0),
                Piece::To(5.0, 9.0),
                Piece::Arc(9.0, 9.0, 4.0, 2.0 * q, 3.0 * q),
                Piece::To(20.0, 5.0),
                Piece::To(20.0, 0.0),
                Piece::To(0.0, 0.0),
            ],
        );
        // a prism: its outset's section at a height is the profile's planar outset by the reach
        // r there (d beside it, sqrt(d^2 - u^2) at u past an end); the sharp L (area 150,
        // perimeter 70, five convex right corners and one reflex) grows to
        // 150 + 70 r + (5 pi / 4 - 1) r^2, its perimeter to 70 + (5 pi / 2 - 2) r, and the round
        // inside corner adds (1 - pi / 4)(rho - r)^2 and (pi / 2 - 2)(rho - r) where r < rho
        let (rho, d, t) = (4.0, 5.0, 8.0);
        let k2 = 5.0 * PI / 4.0 - 1.0;
        let area_at = |r: f64| {
            let c = (rho - r).max(0.0);
            150.0 + 70.0 * r + k2 * r * r + (1.0 - PI / 4.0) * c * c
        };
        let perimeter_at =
            |r: f64| 70.0 + (5.0 * PI / 2.0 - 2.0) * r + (PI / 2.0 - 2.0) * (rho - r).max(0.0);
        let (half, pc) = (PI / 2.0, det::acos(rho / d));
        let end_v = cos_poly(0.0, half, [0.0, 150.0 * d, 70.0 * d * d, k2 * d * d * d])
            + (1.0 - PI / 4.0)
                * cos_poly(
                    pc,
                    half,
                    [0.0, rho * rho * d, -2.0 * rho * d * d, d * d * d],
                );
        let end_a = cos_poly(
            0.0,
            half,
            [70.0 * d, (5.0 * PI / 2.0 - 2.0) * d * d, 0.0, 0.0],
        ) + (PI / 2.0 - 2.0) * cos_poly(pc, half, [rho * d, -d * d, 0.0, 0.0]);
        let want = (
            area_at(d) * t + 2.0 * end_v,
            perimeter_at(d) * t + 2.0 * area_at(0.0) + 2.0 * end_a,
        );
        assert!(
            rel(want.0, 9324.099510940506) < 1e-12 && rel(want.1, 2485.947167501042) < 1e-12,
            "{want:?}"
        );
        offset_solid(&x, d, true).unwrap_or_else(|e| panic!("L: {e}"));
        assert_cornered(&x, want, rho, d, 2);
    }

    /// The L plate of the round-corner test turned 45 degrees about Z (the corner's diagonal
    /// along -X), with a 0.5 x 0.5 x 0.5 boss on its top 10 from the corner's axis along that
    /// diagonal, grown by 5. The corner changes the outset out to |K - C| = 4 sqrt 2 from its
    /// axis, and the boss comes within 5 of that (a box of the corner's radius plus 5, 9, would
    /// miss it along the diagonal): the corner is not this event's, and the outset is refused as
    /// the corner's tube fold, naming the largest distance short of its radius, the body as it
    /// came in.
    #[test]
    #[allow(clippy::disallowed_methods)] // the test's rotation
    fn a_boss_within_reach_of_a_round_corners_diagonal_is_refused() {
        all_fixes();
        let q = PI / 2.0;
        let (s, c) = (det::sin(PI / 4.0), det::cos(PI / 4.0));
        let turn = |x: f64, y: f64| (c * x - s * y, s * x + c * y);
        let p = |x: f64, y: f64| {
            let (u, v) = turn(x, y);
            Piece::To(u, v)
        };
        let (cx, cy) = turn(9.0, 9.0);
        let x = prism(
            0.0,
            8.0,
            turn(0.0, 0.0),
            &[
                p(0.0, 15.0),
                p(5.0, 15.0),
                p(5.0, 9.0),
                Piece::Arc(cx, cy, 4.0, 2.0 * q + PI / 4.0, 3.0 * q + PI / 4.0),
                p(20.0, 5.0),
                p(20.0, 0.0),
                p(0.0, 0.0),
            ],
        );
        // 10 from the axis along the diagonal through K (towards -X after the turn), on the top
        let at = (cx - 10.0, cy);
        let boss = make_box([at.0 - 0.25, at.1 - 0.25, 8.0], [0.5, 0.5, 0.5]).unwrap();
        let x = crate::boolean::boolean(x, boss, crate::BooleanOp::Union)
            .unwrap()
            .unwrap();
        let before = volume(&x);
        let e = offset_solid(&x, 5.0, true).unwrap_err();
        let Error::WallFolds {
            largest: Some(largest),
            ..
        } = e
        else {
            panic!("{e:?}");
        };
        assert!(largest < 4.0 && largest > 4.0 - 1e-3, "largest {largest}");
        assert!(rel(volume(&x), before) < 1e-12);
    }

    /// A teardrop window: a circle of radius 3 whose two tangents meet at a right angle, the wall
    /// its major arc (270 degrees) between them, through a 20 x 20 x 4 plate, grown by 4. Its wall
    /// is a cylinder between two tangent planes as a round corner's is, but the arc is not the
    /// minor one between its ends, so it is not this event's: refused as its tube's fold, naming
    /// the largest distance short of its radius.
    #[test]
    #[allow(clippy::disallowed_methods)] // the profile's points
    fn a_teardrop_windows_major_arc_is_not_a_round_corner() {
        all_fixes();
        let r = 3.0;
        let e = r * det::cos(PI / 4.0);
        let tip = -r * 2f64.sqrt();
        let drop = prism(
            -1.0,
            6.0,
            (e, -e),
            &[
                Piece::Arc(0.0, 0.0, r, -PI / 4.0, 5.0 * PI / 4.0),
                Piece::To(0.0, tip),
                Piece::To(e, -e),
            ],
        );
        let plate = make_box([-10.0, -10.0, 0.0], [20.0, 20.0, 4.0]).unwrap();
        let x = crate::boolean::boolean(plate, drop, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let before = volume(&x);
        let e = offset_solid(&x, 4.0, true).unwrap_err();
        let Error::WallFolds {
            largest: Some(largest),
            ..
        } = e
        else {
            panic!("{e:?}");
        };
        assert!(largest < 3.0 && largest > 3.0 - 1e-3, "largest {largest}");
        assert!(rel(volume(&x), before) < 1e-12);
    }

    /// A through hole's rim with a 2 x 2 x 2 boss on the top 3.5 from the hole's axis, grown by
    /// 4: the boss is within the distance of the dimple over the rim (its offset reaches into
    /// it), so the dimple is not the space the rim leaves alone and the hole is not this event's.
    /// Its tube folds: refused as the fold, naming the largest distance short of the hole's
    /// radius, the body as it came in.
    #[test]
    fn a_boss_beside_a_pinched_rim_is_refused_as_the_fold() {
        all_fixes();
        let x = holed(20.0, 4.0, 3.0, -1.0);
        let boss = make_box([3.5, -1.0, 4.0], [2.0, 2.0, 2.0]).unwrap();
        let x = crate::boolean::boolean(x, boss, crate::BooleanOp::Union)
            .unwrap()
            .unwrap();
        let before = volume(&x);
        let e = offset_solid(&x, 4.0, true).unwrap_err();
        let Error::WallFolds {
            largest: Some(largest),
            ..
        } = e
        else {
            panic!("{e:?}");
        };
        assert!(largest < 3.0 && largest > 3.0 - 1e-3, "largest {largest}");
        assert!(rel(volume(&x), before) < 1e-12);
    }

    /// A plate with an elliptic hole (semi-axes 5 and 3) grown by 4: its rim is not a circle,
    /// outside this event, and its offset stays refused.
    #[test]
    fn an_elliptic_rim_grown_past_its_curvature_stays_refused() {
        all_fixes();
        let s = core::f64::consts::FRAC_1_SQRT_2;
        let (a, b) = (5.0, 3.0);
        let pts = [
            (1.0, 0.0, 1.0),
            (1.0, 1.0, s),
            (0.0, 1.0, 1.0),
            (-1.0, 1.0, s),
            (-1.0, 0.0, 1.0),
            (-1.0, -1.0, s),
            (0.0, -1.0, 1.0),
            (1.0, -1.0, s),
            (1.0, 0.0, 1.0),
        ];
        let ellipse = crate::sweep::Curve::Nurbs {
            degree: 2,
            points: pts
                .iter()
                .map(|&(x, y, w)| [a * x, b * y, -1.0, w])
                .collect(),
            knots: vec![
                0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
            ],
        };
        let drill = crate::sweep::extrude(
            &[ellipse],
            [0.0, 0.0, 1.0],
            6.0,
            0.0,
            crate::sweep::DraftCorner::Curvature,
            true,
        )
        .unwrap();
        let plate = make_box([-10.0, -10.0, 0.0], [20.0, 20.0, 4.0]).unwrap();
        let x = crate::boolean::boolean(plate, drill, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let before = volume(&x);
        // refused as before (the tube's fold, under the executive's own status), the body as
        // it came in
        assert!(offset_solid(&x, 4.0, true).is_err());
        assert!(rel(volume(&x), before) < 1e-12);
    }
}

/// A body saved by SolidCraft for #20432, `b1` of `tests/data/issue_20432_<name>.bodies.json.gz`
/// (the solid before the shell, as the app built it), with its record order.
fn issue_20432_body(name: &str) -> (Body, Order) {
    use std::io::Read as _;
    let case = format!(
        "{}/../solidcore/tests/data/issue_20432_{name}.bodies.json.gz",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(case).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    let records: serde_json::Value = serde_json::from_str(&text).unwrap();
    let record: solidcore_record::brep::Brep =
        serde_json::from_value(records["b1"].clone()).unwrap();
    Body::from_record(&record, true).unwrap()
}

/// #20432 through the public operation: a 100 x 100 mm rounded square (15 mm corners) coiled a
/// quarter turn over 100 mm, with a 2 mm chamfer on its top rim, shelled 3 mm, its bottom open
/// (record face 16). The chamfered rim meets the twisted walls at four-face vertices whose loop
/// gaps lie on the chamfer's offset; `main` refused them unproved ("a gap in its offset's loops
/// cannot be bridged within tolerance"). The gap is now bounded from the chamfer's definition,
/// and the shell is one solid that passes the body's full validity check, with less material
/// than before (an inward shell), and with the faces, edges and vertices of a 3 mm wall: the 27
/// faces, 64 edges and 40 vertices `inspect.measure` gives for the app's result.
#[test]
fn a_coiled_rounded_square_with_a_chamfered_rim_shells_three_millimetres() {
    all_fixes();
    let (body, order) = issue_20432_body("coil_chamfered");
    let before = body.volume(1e-9).unwrap();
    shell(&body, &order, &[16], -3.0).unwrap_or_else(|e| panic!("the shell is refused: {e:?}"));
    let report = body.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report:?}");
    assert_eq!(body.solid_count().unwrap(), 1);
    assert_eq!(body.counts().unwrap(), [27, 64, 40]);
    let after = body.volume(1e-9).unwrap();
    assert!(after > 0.0 && after < before, "volume {before} -> {after}");
}

/// A shell `main` already builds keeps its result where the loop gaps' new bound is not
/// reached: the same rounded square and chamfer extruded straight (no twist), shelled 3 mm
/// open at the bottom (record face 17). `main` (baf10a3dfd) gives 35 faces, 80 edges and 48
/// vertices and a volume of 134854.39752894008 mm^3, and so does this change, to the last digit.
#[test]
fn an_extruded_rounded_square_with_a_chamfered_rim_keeps_mains_shell() {
    all_fixes();
    let (body, order) = issue_20432_body("extruded_chamfered");
    shell(&body, &order, &[17], -3.0).unwrap();
    assert!(body.check(crate::CheckLevel::All).unwrap().is_valid());
    assert_eq!(body.counts().unwrap(), [35, 80, 48]);
    let volume = body.volume(1e-9).unwrap();
    assert!(
        (volume - 134_854.397_528_940_08).abs() <= 1e-9 * volume,
        "volume {volume}"
    );
}

/// A 40 x 30 x 20 block with corner rounds of 0.2 is a valid solid ten metres from the origin,
/// and shells to a wall of 0.15 there with its top open, as at the origin. The check held the
/// rounds' angles to 9.1e-11 degrees, less than their coordinates can carry at that distance,
/// so the block was no valid solid and its shell was refused.
#[test]
fn a_block_with_small_corner_rounds_shells_far_from_the_origin() {
    use crate::sweep::{extrude, Curve, DraftCorner};

    let (w, h, high, r, wall) = (40.0, 30.0, 20.0, 0.2, 0.15);
    let area = |t: f64| (w - 2.0 * t) * (h - 2.0 * t) - (4.0 - PI) * (r - t) * (r - t);
    for o in [[0.0; 3], [1e4, -1e4, 1e4]] {
        let at = |x: f64, y: f64| [o[0] + x, o[1] + y, o[2]];
        let line = |a: [f64; 2], b: [f64; 2]| Curve::Line {
            start: at(a[0], a[1]),
            end: at(b[0], b[1]),
        };
        let round = |x: f64, y: f64, quarter: f64| Curve::Arc {
            center: at(x, y),
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: r,
            start: quarter * PI / 2.0,
            end: (quarter + 1.0) * PI / 2.0,
        };
        let profile = [
            line([r, 0.0], [w - r, 0.0]),
            round(w - r, r, 3.0),
            line([w, r], [w, h - r]),
            round(w - r, h - r, 0.0),
            line([w - r, h], [r, h]),
            round(r, h - r, 1.0),
            line([0.0, h - r], [0.0, r]),
            round(r, r, 2.0),
        ];
        let up = [0.0, 0.0, 1.0];
        let b = extrude(&profile, up, high, 0.0, DraftCorner::Curvature, true).unwrap();
        assert!(b.is_manifold_solid().unwrap(), "at {o:?}");
        assert!(rel(volume(&b), area(0.0) * high) < 1e-9, "at {o:?}");
        let order = order(&b);
        let top = face(&b, &order, |x| x.min().z > o[2] + high - 1e-3);
        shell(&b, &order, &[top], -wall).unwrap();
        assert!(b.is_manifold_solid().unwrap(), "at {o:?}");
        let expected = area(0.0) * high - area(wall) * (high - wall);
        assert!(rel(volume(&b), expected) < 1e-7, "at {o:?}: {}", volume(&b));
    }
}

/// #33411: drafting the +X face of a 20 x 20 x 20 mm cube inward about the top neutral plane
/// (z = 20) swallows an adjacent 1.5 x 1.5 mm chamfer on the bottom +X edge once the angle
/// exceeds `atan(1.5 / 20) ≈ 4.289 deg`, leaving a valid 6-face, 12-edge slanted wedge with
/// exact closed-form volume `8000 - 0.5 * 20 * (20 * tan(angle)) * 20`.
///
/// Covers both:
/// 1. A chamfered cube whose +X face plane has a tight pre-defeature domain `[1.5, 20]` (as
///    from an extruded profile or trimmed STEP body) drafted inward 25 deg — before this fix,
///    `move_onto_past` reused the stale pre-defeature drafted plane domain after removing the
///    chamfer, causing `local_operation` to fold at `z = 20 - 18.5 cos(25 deg)` and roll back
///    into `step_gaps` (`EdgeVanishes`).
/// 2. A chamfered cube drafted inward 4.5 deg (just above `atan(1.5 / 20)`) where every vertex
///    of the planar chamfer lies beyond the drafted plane while its AABB corner `(18.5, y, 1.5)`
///    does not, plus a 4.0 deg control where the chamfer remains as a 7-face solid.
#[test]
#[allow(clippy::disallowed_methods, reason = "closed-form Draft test oracle")]
fn issue_33411_draft_swallows_adjacent_bottom_chamfer() {
    use crate::sweep::{extrude, Curve, DraftCorner};

    all_fixes();

    // Case 1: extruded 5-vertex chamfered profile (tight +X face plane domain [1.5, 20]) drafted 25 deg.
    let profile = [
        Curve::Line {
            start: [0.0, 0.0, 0.0],
            end: [18.5, 0.0, 0.0],
        },
        Curve::Line {
            start: [18.5, 0.0, 0.0],
            end: [20.0, 0.0, 1.5],
        },
        Curve::Line {
            start: [20.0, 0.0, 1.5],
            end: [20.0, 0.0, 20.0],
        },
        Curve::Line {
            start: [20.0, 0.0, 20.0],
            end: [0.0, 0.0, 20.0],
        },
        Curve::Line {
            start: [0.0, 0.0, 20.0],
            end: [0.0, 0.0, 0.0],
        },
    ];
    let extruded = extrude(
        &profile,
        [0.0, 1.0, 0.0],
        20.0,
        0.0,
        DraftCorner::Round,
        true,
    )
    .expect("extruded chamfered cube");
    assert_eq!(extruded.counts().unwrap()[0], 7);
    let o_ext = order(&extruded);
    let plus_x_ext = face(&extruded, &o_ext, |bx| {
        (bx.min().x - 20.0).abs() < 1e-6 && (bx.max().x - 20.0).abs() < 1e-6
    });
    let angle_25 = 25.0_f64.to_radians();
    super::draft(
        &extruded,
        &o_ext,
        &[plus_x_ext],
        [0.0, 0.0, 20.0],
        [0.0, 0.0, -1.0],
        [0.0, 0.0, -1.0],
        angle_25,
    )
    .unwrap_or_else(|e| panic!("issue #33411 extruded 25 deg draft failed: {e:?}"));
    let report_ext = extruded.check(crate::CheckLevel::All).unwrap();
    assert!(
        report_ext.is_valid(),
        "extruded drafted wedge invalid: {report_ext:?}"
    );
    assert_eq!(extruded.counts().unwrap(), [6, 12, 8]);
    let expected_25 = 8000.0 - 0.5 * 20.0 * (20.0 * angle_25.tan()) * 20.0;
    let vol_ext = extruded.volume(1e-9).unwrap();
    assert!(
        (vol_ext - expected_25).abs() < 1e-5,
        "extruded 25 deg volume {vol_ext:.6} vs {expected_25:.6}"
    );

    // Case 2: box + 1.5 mm chamfer drafted at 4.5 deg (just past atan(1.5/20) = 4.289 deg) and 25 deg.
    for deg in [4.5_f64, 25.0] {
        let body = make_box([0.0, 0.0, 0.0], [20.0, 20.0, 20.0]).unwrap();
        let o0 = order(&body);
        let samples = body.edge_samples(&o0, &[0.5]).unwrap();
        let bottom_x = (0..o0.edges.len())
            .find(|&e| {
                let p = samples[e][0];
                (p[0] - 20.0).abs() < 1e-6 && p[2].abs() < 1e-6
            })
            .expect("bottom +X edge");
        crate::blend::blend_ordered(
            &body,
            &o0,
            Blend::Chamfer,
            &[bottom_x],
            &[1.5],
            &[],
            Corners::Filled,
            crate::BlendOptions::default(),
        )
        .expect("1.5 mm bottom chamfer must succeed");
        let o = order(&body);
        let plus_x = face(&body, &o, |bx| {
            (bx.min().x - 20.0).abs() < 1e-6 && (bx.max().x - 20.0).abs() < 1e-6
        });
        let angle = deg.to_radians();
        super::draft(
            &body,
            &o,
            &[plus_x],
            [0.0, 0.0, 20.0],
            [0.0, 0.0, -1.0],
            [0.0, 0.0, -1.0],
            angle,
        )
        .unwrap_or_else(|e| panic!("issue #33411 box+chamfer {deg} deg draft failed: {e:?}"));
        let report = body.check(crate::CheckLevel::All).unwrap();
        assert!(
            report.is_valid(),
            "{deg} deg drafted wedge invalid: {report:?}"
        );
        assert_eq!(body.counts().unwrap(), [6, 12, 8]);
        let expected = 8000.0 - 0.5 * 20.0 * (20.0 * angle.tan()) * 20.0;
        let vol = body.volume(1e-9).unwrap();
        assert!(
            (vol - expected).abs() < 1e-5,
            "{deg} deg volume {vol:.6} vs {expected:.6}"
        );
    }

    // Control: at 4.0 deg (< atan(1.5/20) = 4.289 deg), the bottom chamfer is NOT swallowed and
    // stays as a valid 7-face solid.
    let keep = make_box([0.0, 0.0, 0.0], [20.0, 20.0, 20.0]).unwrap();
    let ok0 = order(&keep);
    let sk = keep.edge_samples(&ok0, &[0.5]).unwrap();
    let bx_k = (0..ok0.edges.len())
        .find(|&e| {
            let p = sk[e][0];
            (p[0] - 20.0).abs() < 1e-6 && p[2].abs() < 1e-6
        })
        .expect("bottom +X edge");
    crate::blend::blend_ordered(
        &keep,
        &ok0,
        Blend::Chamfer,
        &[bx_k],
        &[1.5],
        &[],
        Corners::Filled,
        crate::BlendOptions::default(),
    )
    .unwrap();
    let ok1 = order(&keep);
    let px_k = face(&keep, &ok1, |bx| {
        (bx.min().x - 20.0).abs() < 1e-6 && (bx.max().x - 20.0).abs() < 1e-6
    });
    super::draft(
        &keep,
        &ok1,
        &[px_k],
        [0.0, 0.0, 20.0],
        [0.0, 0.0, -1.0],
        [0.0, 0.0, -1.0],
        4.0_f64.to_radians(),
    )
    .expect("4.0 deg draft keeping chamfer must succeed");
    assert!(keep.check(crate::CheckLevel::All).unwrap().is_valid());
    assert_eq!(keep.counts().unwrap()[0], 7);
}

/// #34110: offsetting the outer revolved quadratic Bezier face `(2,0)-(4,2)-(2,4)` (revolved a
/// full turn about `y`, closed by lines through `(1,4)` and `(1,0)`) inward by `-0.25` must
/// extend the offset surface past the original Bezier's `t = 0` and `t = 1` ends to meet the
/// `y = 0` and `y = 4` planar caps instead of failing with "the operation did nothing".
///
/// Closed-form volume oracle:
/// - Base curve: `x(t) = 2 + 4 t (1 - t)`, `y(t) = 4 t` (`t in [0, 1]`),
///   `V_0 = pi * integral_0^4 ((2 + y - y^2 / 4)^2 - 1) dy = 24.8 * pi`.
/// - Parallel offset at signed outward distance `d`:
///   `X(t) = x(t) + d / sqrt(1 + (2 t - 1)^2)`,
///   `Y(t) = 4 t + d * (2 t - 1) / sqrt(1 + (2 t - 1)^2)`.
///   - For `d > 0`, `Y(0) < 0` and `Y(1) > 4`, so the offset trims inside `[0, 1]` at
///     `Y(t_lo) = 0` and `Y(t_hi) = 4`, giving `V(d) = pi * integral_{t_lo}^{t_hi} (X^2 - 1) dY/dt dt`.
///   - For `d < 0`, `Y(0) > 0` and `Y(1) < 4`, so the offset executive extends the offset
///     surface past `t = 0` and `t = 1` with `Continuity::Ruled` (tangent-continuous ruled
///     extension, `solidcore/docs/definitions-and-certificates.md` §6.1), forming two C1-tangent
///     conical frustums down to `y = 0` and up to `y = 4` (`59.780173...`, within `0.0102 mm^3`
///     of natural parabolic continuation `59.769971...`).
#[test]
#[allow(clippy::disallowed_methods)] // independent closed-form volume oracle, not ops computing geometry
fn issue_34110_inward_offset_of_revolved_bezier_profile_extends_to_caps() {
    use crate::pick;
    use crate::sweep::{revolve, Curve};
    use std::f64::consts::{PI, TAU};

    all_fixes();

    let exact_volume = |d: f64| -> f64 {
        let eval = |t: f64| -> (f64, f64, f64, f64) {
            let u = 2.0 * t - 1.0;
            let s = (1.0 + u * u).sqrt();
            let s3 = s * s * s;
            let x = 2.0 + 4.0 * t * (1.0 - t) + d / s;
            let y = 4.0 * t + d * u / s;
            let dx_dt = (4.0 - 8.0 * t) - 2.0 * d * u / s3;
            let dy_dt = 4.0 + 2.0 * d / s3;
            (x, y, dx_dt, dy_dt)
        };
        let simpson = |a: f64, b: f64, n: usize| -> f64 {
            let h = (b - a) / n as f64;
            let mut sum = 0.0;
            for i in 0..=n {
                let t = a + i as f64 * h;
                let (x, _, _, dy_dt) = eval(t);
                let w = if i == 0 || i == n {
                    1.0
                } else if i % 2 == 1 {
                    4.0
                } else {
                    2.0
                };
                sum += w * (x * x - 1.0) * dy_dt;
            }
            PI * sum * h / 3.0
        };
        if d > 0.0 {
            let solve_y = |y_target: f64, mut t: f64| -> f64 {
                for _ in 0..40 {
                    let (_, y, _, dy_dt) = eval(t);
                    t -= (y - y_target) / dy_dt;
                }
                t
            };
            let t0 = solve_y(0.0, 0.0);
            let t1 = solve_y(4.0, 1.0);
            let s1 = simpson(t0, t1, 500);
            let s2 = simpson(t0, t1, 1000);
            assert!(
                (s1 - s2).abs() < 1e-8,
                "oracle did not converge: {s1} vs {s2}"
            );
            s2
        } else {
            let s1 = simpson(0.0, 1.0, 500);
            let s2 = simpson(0.0, 1.0, 1000);
            assert!(
                (s1 - s2).abs() < 1e-8,
                "oracle did not converge: {s1} vs {s2}"
            );
            let (x0, y0, dx0, dy0) = eval(0.0);
            let x_cap = x0 - (dx0 / dy0) * y0;
            let v_cap = PI * y0 * ((x_cap * x_cap + x_cap * x0 + x0 * x0) / 3.0 - 1.0);
            s2 + 2.0 * v_cap
        }
    };

    let make_body = || {
        let profile = vec![
            Curve::Nurbs {
                degree: 2,
                points: vec![
                    [2.0, 0.0, 0.0, 1.0],
                    [4.0, 2.0, 0.0, 1.0],
                    [2.0, 4.0, 0.0, 1.0],
                ],
                knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            },
            Curve::Line {
                start: [2.0, 4.0, 0.0],
                end: [1.0, 4.0, 0.0],
            },
            Curve::Line {
                start: [1.0, 4.0, 0.0],
                end: [1.0, 0.0, 0.0],
            },
            Curve::Line {
                start: [1.0, 0.0, 0.0],
                end: [2.0, 0.0, 0.0],
            },
        ];
        revolve(&profile, [0.0, 0.0, 0.0], [0.0, 1.0, 0.0], TAU, true).unwrap()
    };

    let base = make_body();
    let v0 = base.volume(1e-9).unwrap();
    let exact_v0 = 24.8 * PI;
    assert!(
        (v0 - exact_v0).abs() < 1e-6,
        "base volume {v0:.9} vs exact {exact_v0:.9}"
    );

    for d in [-0.25_f64, 0.25_f64] {
        let body = make_body();
        let o = order(&body);
        let picked = pick::faces(&body, &[[3.0, 2.0, 0.0]], 1e-4)
            .unwrap()
            .unwrap();
        assert_eq!(picked.len(), 1, "d={d}: expected one face at (3,2,0)");
        let face_idx = picked[0];
        offset_faces(&body, &o, &[face_idx], d)
            .unwrap_or_else(|e| panic!("offset_faces d={d} failed: {e:?}"));
        let report = body.check(crate::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "d={d}: invalid body: {report:?}");
        assert_eq!(body.solid_count().unwrap(), 1, "d={d}: expected 1 solid");
        let got = body.volume(1e-7).unwrap();
        let want = exact_volume(d);
        assert!(
            (got - want).abs() < 1e-4,
            "d={d}: volume {got:.9} vs exact {want:.9} (diff {:.3e})",
            (got - want).abs()
        );
    }
}

/// Regression for #34026: deep inward sharp offset (`offset_solid(-t, false)`) of a block
/// `[-30, 30] x [-20, 20] x [0, 25]` intersected with a ball of radius `35.75` centred at
/// `(0, 0, 12.5)`. At `t >= 4`, the inset box's corner distance
/// `sqrt((30 - t)^2 + (20 - t)^2 + (12.5 - t)^2)` is strictly less than the offset ball's
/// radius `35.75 - t` (e.g. `31.6899 < 31.75` at `t = 4`), so every spherical corner face
/// disappears cleanly and the exact inward offset is the plain box
/// `(60 - 2t) * (40 - 2t) * (25 - 2t)`: `28288` at `t = 4`, `17472` at `t = 6`, `576` at `t = 12`.
/// At `t = 3`, the corners remain trimmed by the offset sphere (`34882.1241`).
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn issue_34026_deep_inward_offset_of_ball_trimmed_block() {
    all_fixes();
    let make_trimmed = || {
        let block = make_box([-30.0, -20.0, 0.0], [60.0, 40.0, 25.0]).unwrap();
        let ball = make_sphere([0.0, 0.0, 12.5], 35.75).unwrap();
        crate::boolean::boolean(block, ball, crate::BooleanOp::Intersect)
            .unwrap()
            .unwrap()
    };

    // Deep insets where the inset box fits strictly inside the offset sphere:
    for t in [4.0, 6.0, 12.0] {
        let b = make_trimmed();
        offset_solid(&b, -t, false).unwrap_or_else(|e| panic!("t={t} should build: {e:?}"));
        let report = b.check(crate::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "t={t} invalid: {report:?}");
        assert_eq!(b.solid_count().unwrap(), 1, "t={t} solid count");
        assert_eq!(b.counts().unwrap(), [6, 12, 8], "t={t} plain box topology");
        let want = (60.0 - 2.0 * t) * (40.0 - 2.0 * t) * (25.0 - 2.0 * t);
        let got = b.volume(1e-9).unwrap();
        assert!(
            ((got - want) / want).abs() < 1e-6,
            "t={t}: got {got}, want {want}"
        );
    }

    // Positive control: at t = 3 the corners remain trimmed by the offset sphere (R = 32.75 < 33.29).
    // Exact volume of [-27, 27] x [-17, 17] x [-9.5, 9.5] ∩ B(0, 32.75): by 8-fold octant symmetry,
    // each octant loses area DeltaA(z) = a*b - 0.5*(a*y1 + b*x1 + rho^2*(asin(a/rho) - asin(x1/rho)))
    // for z in [sqrt(R^2 - a^2 - b^2), c] where rho^2 = R^2 - z^2, y1 = sqrt(rho^2 - a^2),
    // x1 = sqrt(rho^2 - b^2). Integrated via composite Simpson's rule (n = 100 vs 200 agree < 1e-9).
    let (r3, a3, b3_half, c3) = (32.75_f64, 27.0_f64, 17.0_f64, 9.5_f64);
    let z0 = (r3 * r3 - a3 * a3 - b3_half * b3_half).sqrt();
    let corner_area = |z: f64| -> f64 {
        let rho2 = r3 * r3 - z * z;
        let rho = rho2.sqrt();
        let y1 = (rho2 - a3 * a3).max(0.0).sqrt();
        let x1 = (rho2 - b3_half * b3_half).max(0.0).sqrt();
        a3 * b3_half
            - 0.5 * (a3 * y1 + b3_half * x1 + rho2 * ((a3 / rho).asin() - (x1 / rho).asin()))
    };
    let simpson = |n: usize| -> f64 {
        let h = (c3 - z0) / (n as f64);
        let mut s = corner_area(z0) + corner_area(c3);
        for i in 1..n {
            let w = if i % 2 == 1 { 4.0 } else { 2.0 };
            s += w * corner_area(z0 + (i as f64) * h);
        }
        8.0 * a3 * b3_half * c3 - 8.0 * s * h / 3.0
    };
    let want_v3 = simpson(200);
    assert!(
        (want_v3 - simpson(100)).abs() < 1e-9,
        "integral convergence"
    );

    let b3 = make_trimmed();
    offset_solid(&b3, -3.0, false).expect("t=3 should build");
    assert!(b3.check(crate::CheckLevel::All).unwrap().is_valid());
    assert_eq!(b3.solid_count().unwrap(), 1);
    let v3 = b3.volume(1e-9).unwrap();
    // Tolerance 1e-3 (2.9e-8 relative) easily rejects an incorrect radius like 32.80 (~34882.606).
    assert!(
        (v3 - want_v3).abs() < 1e-3,
        "t=3 volume {v3}, expected {want_v3}"
    );
}

/// tangency-labs/solidcraft#34111: a closed shell of a 30x20x10 block whose front top edge has a
/// G2 curvature-continuous round (size 4) and whose other three top edges have r = 1 rounds must
/// build at t = 1.5 as well as t = 2.0 (instead of refusing t = 1.5 as collapsing at curvature
/// radius 1 while t = 2.0 builds).
#[test]
fn issue_34111_g2_rounded_block_shell_past_curvature_builds_at_1_5() {
    all_fixes();

    let make_g2_only = |dx: f64, dy: f64, dz: f64, g2_size: f64| {
        let b = make_box([0.0, 0.0, 0.0], [dx, dy, dz]).unwrap();
        let front_top = edge_at(&b, [dx / 2.0, 0.0, dz]);
        blend(
            &b,
            Blend::Curvature,
            &[front_top],
            &[g2_size],
            &[],
            Corners::Filled,
        )
        .unwrap();
        b
    };

    let make_with_rounds = |dx: f64, dy: f64, dz: f64, g2_size: f64, r: f64| {
        let b = make_g2_only(dx, dy, dz, g2_size);
        let other_three = [
            edge_at(&b, [dx, dy / 2.0, dz]),
            edge_at(&b, [dx / 2.0, dy, dz]),
            edge_at(&b, [0.0, dy / 2.0, dz]),
        ];
        blend(&b, Blend::Round, &other_three, &[r], &[], Corners::Filled).unwrap();
        b
    };

    // Below the r = 1 collapse radius, the shell still builds a valid solid.
    {
        let b = make_with_rounds(30.0, 20.0, 10.0, 4.0, 1.0);
        let (_, order) = b.to_record().unwrap();
        shell(&b, &order, &[], -0.5).unwrap();
        let report = b.check(crate::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "t=0.5: invalid body: {}", report.text);
        assert_eq!(b.solid_count().unwrap(), 1);
    }

    // For every wall thickness t > r (below the G2 face's own curvature-fold
    // limit), the three r-radius rounds collapse into sharp edges of the inner
    // cavity, so the cavity is geometrically identical to shelling the same block
    // with only the G2 front round.
    for (r, thicknesses) in [
        (1.0_f64, &[1.05_f64, 1.2, 1.5, 1.75, 2.0, 2.3][..]),
        (1.2_f64, &[1.5_f64, 2.0][..]),
    ] {
        let mut prev_cavity = f64::INFINITY;
        for &t in thicknesses {
            let b = make_with_rounds(30.0, 20.0, 10.0, 4.0, r);
            let before = b.volume(1e-9).unwrap();
            let (_, order) = b.to_record().unwrap();
            shell(&b, &order, &[], -t).unwrap_or_else(|e| panic!("r={r} t={t} failed: {e:?}"));
            let report = b.check(crate::CheckLevel::All).unwrap();
            assert!(
                report.is_valid(),
                "r={r} t={t}: invalid body: {}",
                report.text
            );
            assert_eq!(b.solid_count().unwrap(), 1, "r={r} t={t}: expected 1 solid");
            let after = b.volume(1e-9).unwrap();
            let cavity = before - after;
            assert!(
                cavity > 0.0 && cavity < before && cavity < prev_cavity,
                "r={r} t={t}: unexpected cavity volume {cavity} (before={before}, prev={prev_cavity})"
            );
            prev_cavity = cavity;

            let reference = make_g2_only(30.0, 20.0, 10.0, 4.0);
            let ref_before = reference.volume(1e-9).unwrap();
            let (_, ref_order) = reference.to_record().unwrap();
            shell(&reference, &ref_order, &[], -t)
                .unwrap_or_else(|e| panic!("reference r={r} t={t} failed: {e:?}"));
            let ref_cavity = ref_before - reference.volume(1e-9).unwrap();
            assert!(
                (cavity - ref_cavity).abs() < 1e-4,
                "r={r} t={t}: cavity {cavity} disagrees with sharp-edged reference {ref_cavity}"
            );
        }
    }
}

/// The dumbbell plate of solidcore#3762: two 10 x 10 squares joined by a neck 4 long and 2
/// wide, (0, 0) to (24, 10) in plan, 6 tall.
fn dumbbell_plate() -> Body {
    use crate::sweep::{extrude, Curve, DraftCorner};
    let pts = [
        [0.0, 0.0],
        [10.0, 0.0],
        [10.0, 4.0],
        [14.0, 4.0],
        [14.0, 0.0],
        [24.0, 0.0],
        [24.0, 10.0],
        [14.0, 10.0],
        [14.0, 6.0],
        [10.0, 6.0],
        [10.0, 10.0],
        [0.0, 10.0],
    ];
    let curves: Vec<Curve> = (0..pts.len())
        .map(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
            Curve::Line {
                start: [a[0], a[1], 0.0],
                end: [b[0], b[1], 0.0],
            }
        })
        .collect();
    extrude(
        &curves,
        [0.0, 0.0, 1.0],
        6.0,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap()
}

/// solidcore#3762: [`dumbbell_plate`] shelled 1.5 inward, sharp, open at its top. The neck,
/// 2 wide, is narrower than two walls: every point of it is within 1.5 of its sides, so it
/// is left solid, and each head's pocket is its square moved in by 1.5, from 1.5 to 8.5 (and
/// 15.5 to 22.5) across and from z = 1.5 up: the walls at the neck's mouth are the heads'
/// faces x = 10 and x = 14 moved in, as if the neck were not there. V = 6 * 208 - 2 * 4.5 *
/// 49 = 807. It was refused ("not a manifold solid"): the bottom's inset loop ran up
/// x = 8.5 twice and the merge dropped the face.
#[test]
fn a_dumbbell_shelled_thicker_than_its_neck_fills_the_neck() {
    all_fixes();
    let b = dumbbell_plate();
    let o = order(&b);
    let top = face(&b, &o, |bx| {
        (bx.min().z - 6.0).abs() < 1e-9 && (bx.max().z - 6.0).abs() < 1e-9
    });
    shell(&b, &o, &[top], -1.5).unwrap_or_else(|e| panic!("{e:?}"));
    let v = 6.0 * 208.0 - 2.0 * 4.5 * 49.0;
    assert!(rel(volume(&b), v) < 1e-9, "{} against {v}", volume(&b));
    let report = b.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
}

/// solidcore#3762: [`dumbbell_plate`] shrunk 1.5, sharp. Its neck, 2 wide, holds no point 1.5
/// from its sides, and each head shrinks to its square moved in by 1.5, the faces at the
/// neck's mouth moved in with the rest of their heads' faces: two boxes 7 x 7 x 3, 294 in all.
/// It was refused ("not a manifold solid"). Rounded, it still builds as before, the heads'
/// insets bulging toward the neck past its mouth's corners.
#[test]
fn a_dumbbell_shrunk_past_its_neck_is_its_heads_shrunk() {
    all_fixes();
    let b = dumbbell_plate();
    offset_solid(&b, -1.5, false).unwrap_or_else(|e| panic!("{e:?}"));
    assert!(rel(volume(&b), 294.0) < 1e-9, "{} against 294", volume(&b));
    let report = b.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let rounded = dumbbell_plate();
    offset_solid(&rounded, -1.5, true).unwrap();
    assert!(volume(&rounded) > 294.0, "{}", volume(&rounded));
}

/// solidcore#3762 (review): [`dumbbell_plate`] with a hole of radius 1 through the first head
/// at (5, 5), its top rim rounded 2, shrunk 1.5 sharp past its neck. The neck is cut out before
/// the inset, and the copy cut keeps the faces' definitions, so the round is offset by its own
/// definition, as a plain inset offsets it: it stays a round, of radius 2 - 1.5 = 0.5 on the
/// hole grown to 2.5, not an offset of its net. The heads shrink as in
/// [`a_dumbbell_shrunk_past_its_neck_is_its_heads_shrunk`] (294), less the hole, pi 2.5² 3,
/// less the rim's round, by Pappus 2 pi (2.5 + c) 0.5² (1 - pi/4), the region's centroid c =
/// 0.5 (10 - 3 pi) / (12 - 3 pi) out from the hole's wall.
#[test]
fn a_dumbbell_with_a_rounded_hole_shrunk_past_its_neck_keeps_the_round() {
    use solidcore_record::brep::blend::{BlendDefinition, RadiusRecord};
    all_fixes();
    let plate = dumbbell_plate();
    let hole = make_cylinder([5.0, 5.0, -1.0], 1.0, 8.0).unwrap();
    let b = crate::boolean::boolean(plate, hole, crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let rim = edge_at(&b, [5.0, 6.0, 6.0]);
    blend(&b, Blend::Round, &[rim], &[2.0], &[], Corners::Filled).unwrap();
    offset_solid(&b, -1.5, false).unwrap_or_else(|e| panic!("{e:?}"));
    let (a, rho) = (2.5, 0.5);
    let c = rho * (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI);
    let v = 294.0 - PI * a * a * 3.0 - 2.0 * PI * (a + c) * rho * rho * (1.0 - PI / 4.0);
    assert!(rel(volume(&b), v) < 1e-9, "{} against {v}", volume(&b));
    let report = b.check(crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let (record, _) = b.to_record().unwrap();
    let mut radii = Vec::new();
    for f in &record.faces {
        let solidcore_record::brep::Surface::Blend { definition } = &f.surface else {
            continue;
        };
        radii.push(match definition.as_ref() {
            BlendDefinition::Procedural(d) => match &d.radius {
                RadiusRecord::Constant { offsets } => offsets[0].abs(),
                _ => continue,
            },
            BlendDefinition::ExactRound(d) => d.radius,
            BlendDefinition::Offset(_) | BlendDefinition::BlendOffset(_) => continue,
        });
    }
    assert_eq!(radii.len(), 1, "rounds kept as blends: {radii:?}");
    assert!(
        (radii[0] - 0.5).abs() < 1e-9,
        "the round's radius {}",
        radii[0]
    );
}

/// DM-1.1 (tangency-labs/solidcraft#16449): a face move refused because an edge closes to
/// nothing names that edge, the two faces beside it and how much of the move it takes. A
/// 10 x 10 x 15 box, its top moved (0, 0, -20): each vertical side edge is 15 long and shrinks
/// by the move, so it closes at 15 / 20 = 75 % of it, 15 mm of the 20 mm move, where the top
/// meets the bottom. The edge named is one of the four, a point on it at z = 7.5 (its middle),
/// between the two side faces it bounds.
#[test]
fn transform_face_names_the_edge_that_closes_and_where() {
    use crate::error::{EdgeCloses, OffsetRefusal};
    all_fixes();
    let b = make_box([0.0; 3], [10.0, 10.0, 15.0]).unwrap();
    let o = order(&b);
    let top = through(&b, &o, [5.0, 5.0, 15.0]);
    let _ = session::take_failure_code();
    let refused = transform_face(
        &b,
        &o,
        top,
        [0.0, 0.0, -20.0],
        [0.0; 3],
        [0.0, 0.0, 1.0],
        0.0,
    )
    .expect_err("the top moved past the bottom");
    // the failure the application reports is the move's own, not one of the reads that name
    // the edge
    let code = session::take_failure_code().expect("the refusal's failure code");
    assert_eq!(code.call, "TransformFace", "{code:?}");
    let Error::OffsetRefused {
        why: OffsetRefusal::EdgeVanishes { closes: Some(c) },
        ..
    } = &refused
    else {
        panic!("not a vanishing edge with its place: {refused:?}");
    };
    let EdgeCloses {
        edge,
        faces,
        middle,
        at,
        moved,
        distance,
        turned,
        angle,
    } = **c;
    assert!(
        at[0] <= 0.75 && 0.75 <= at[1] && at[1] - at[0] < 1e-9,
        "at {at:?}"
    );
    // the kernel's reach at the enclosure's two ends: about 0.75 of the 20 mm move, no turn
    assert!(
        moved[0] <= 15.0 && 15.0 <= moved[1] + 1e-12 && moved[1] - moved[0] < 1e-7,
        "{moved:?}"
    );
    assert!((distance - 20.0).abs() < 1e-12, "{distance}");
    assert!(turned == [0.0, 0.0] && angle == 0.0, "{turned:?} {angle}");
    // a vertical side edge: its middle at a corner of the square, halfway up
    let [x, y, z] = middle;
    let corner = |v: f64| v.abs() < 1e-9 || (v - 10.0).abs() < 1e-9;
    assert!(
        corner(x) && corner(y) && (z - 7.5).abs() < 1e-9,
        "middle {middle:?}"
    );
    // its two faces are the side planes through that corner, and the record edge is between them
    let side_x = through(&b, &o, [x, 5.0, 7.5]);
    let side_y = through(&b, &o, [5.0, y, 7.5]);
    let mut got = faces;
    got.sort_unstable();
    let mut want = [side_x, side_y];
    want.sort_unstable();
    assert_eq!(got, want, "edge {edge}");
    let words = refused.to_string();
    // the low end is within 20 * 1e-9 below 15, so rounded down it reads 14.999999 or 15
    assert!(
        words.contains(
            "closes when the move reaches 15 mm of its 20 mm (a move below 14.999999 mm keeps it)"
        ) || words.contains(
            "closes when the move reaches 15 mm of its 20 mm (a move below 15 mm keeps it)"
        ),
        "{words}"
    );
}

/// DM-1.1: the reads that name the edge a refused move closes are calls of their own, and one
/// that fails must leave the move's failure code and kernel words, which the application
/// reports, as the move left them. An Offset Face of the box's top by -20 (into the body
/// past its 15 mm height) is a read that fails here, with a failure of its own.
#[test]
fn a_read_after_a_refused_move_keeps_the_move_s_failure() {
    all_fixes();
    let b = make_box([0.0; 3], [10.0, 10.0, 15.0]).unwrap();
    let o = order(&b);
    let top = through(&b, &o, [5.0, 5.0, 15.0]);
    // alone, the read leaves its own failure
    let _ = session::take_failure_code();
    assert!(offset_faces(&b, &o, &[top], -20.0).is_err());
    let own = session::failed_so_far();
    assert!(own.0.is_some_and(|c| c.call != "TransformFace"), "{own:?}");
    // after the move's refusal, inside `keeping_failure`, it leaves the move's
    let _ = transform_face(
        &b,
        &o,
        top,
        [0.0, 0.0, -20.0],
        [0.0; 3],
        [0.0, 0.0, 1.0],
        0.0,
    )
    .expect_err("the top moved past the bottom");
    let refused = session::failed_so_far();
    assert_eq!(
        refused.0.map(|c| c.call),
        Some("TransformFace"),
        "{refused:?}"
    );
    let read = super::keeping_failure(|| offset_faces(&b, &o, &[top], -20.0).ok());
    assert!(read.is_none());
    assert_eq!(session::failed_so_far(), refused);
}

/// solidcore#3762 (review): two 10 x 10 x 6 blocks 4 apart joined by a bar 2 x 2 across, a
/// neck narrower than two walls of 1.5, shelled sharp and open at the first block's face the
/// bar stands on (x = 10). That face's plane is a shoulder plane of the neck: cutting the bar
/// out of the cavity's source would leave its mouth on that plane and open it too, so the neck
/// is not cut out there (`consumed::regularize_with` keeps the openings from gaining area) and
/// the shell is refused as it was, not built with the bar's mouth opened.
#[test]
fn a_bar_between_blocks_shelled_open_at_the_face_it_stands_on_keeps_its_refusal() {
    all_fixes();
    let a = make_box([0.0; 3], [10.0, 10.0, 6.0]).unwrap();
    let b = make_box([14.0, 0.0, 0.0], [10.0, 10.0, 6.0]).unwrap();
    let bar = make_box([10.0, 4.0, 2.0], [4.0, 2.0, 2.0]).unwrap();
    let ab = crate::boolean::boolean(a, bar, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    let body = crate::boolean::boolean(ab, b, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    let o = order(&body);
    let shoulder = face(&body, &o, |bx| {
        (bx.min().x - 10.0).abs() < 1e-9 && (bx.max().x - 10.0).abs() < 1e-9
    });
    let before = body.to_smb(false).unwrap();
    assert!(shell(&body, &o, &[shoulder], -1.5).is_err());
    assert_eq!(body.to_smb(false).unwrap(), before);
}

/// The record indices of the 10 x 10 x 15 box's four vertical edges, in order.
fn vertical_edges(b: &Body, o: &Order) -> Vec<usize> {
    use solidcore::topology::{edge, vertex};
    let brep = b.lock();
    (0..o.edges.len())
        .filter(|&i| {
            let ends = edge::vertices(&brep, o.edges[i], None).unwrap();
            let [Some(v), Some(w)] = ends[..] else {
                return false;
            };
            let (p, q) = (
                vertex::point(&brep, v).unwrap(),
                vertex::point(&brep, w).unwrap(),
            );
            p.x == q.x && p.y == q.y
        })
        .collect()
}

fn tall_box() -> Body {
    make_box([0.0; 3], [10.0, 10.0, 15.0]).unwrap()
}

/// The tall box's top, `z = 15`, by its record index.
fn tall_top(b: &Body, order: &Order) -> usize {
    face(b, order, |bx| bx.min().z == 15.0 && bx.max().z == 15.0)
}

fn lift(dz: f64) -> Motion {
    Motion {
        translate: [0.0, 0.0, dz],
        origin: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        angle: 0.0,
    }
}

/// The top of the 15 mm box moved down 20 mm passes its bottom three quarters of the way: the
/// four vertical edges shrink to points there, named by their record indices.
#[test]
fn local_events_names_the_box_side_edges_by_record_index() {
    let b = tall_box();
    let o = order(&b);
    let roof = tall_top(&b, &o);
    let found = local_events(&b, &o, &[roof], lift(-20.0)).unwrap();
    let mut edges: Vec<usize> = found
        .events
        .iter()
        .filter_map(|e| match e.kind {
            EventKind::EdgeVanishes { edge } => Some(edge),
            _ => None,
        })
        .collect();
    edges.sort_unstable();
    assert_eq!(edges, vertical_edges(&b, &o));
    // each side loses both its vertical edges there: its top and bottom edges meet
    let mut sides: Vec<usize> = found
        .events
        .iter()
        .filter_map(|e| match e.kind {
            EventKind::FaceToEdge { face } => Some(face),
            _ => None,
        })
        .collect();
    sides.sort_unstable();
    let mut want: Vec<usize> = (0..o.faces.len())
        .filter(|&f| f != roof && f != face(&b, &o, |bx| bx.max().z == 0.0))
        .collect();
    want.sort_unstable();
    assert_eq!(sides, want, "{found:?}");
    assert_eq!(found.events.len(), 8, "{found:?}");
    for e in &found.events {
        assert!(
            e.t[0] <= 0.75 && 0.75 <= e.t[1] && e.t[1] - e.t[0] <= 1e-12,
            "{e:?}"
        );
        assert_eq!(e.decided, Decided::Exact);
    }
    assert!(found.unclassified.is_empty(), "{found:?}");
    // the query only reads
    assert_eq!(b.counts().unwrap(), [6, 12, 8]);
}

/// A motion that is not finite, a turn with no axis, or a face past the record is refused; a
/// huge but finite move is answered (the top reaches the bottom 15 / 1e308 of the way; the
/// enclosure's floor near zero is wider than that, and still holds it).
#[test]
fn local_events_refuses_hostile_motion() {
    let b = tall_box();
    let o = order(&b);
    let roof = tall_top(&b, &o);
    let refused = |faces: &[usize], m: Motion| {
        assert!(
            matches!(local_events(&b, &o, faces, m), Err(Error::Argument)),
            "{m:?}"
        );
    };
    refused(&[roof], lift(f64::NAN));
    refused(
        &[roof],
        Motion {
            translate: [0.0; 3],
            origin: [0.0; 3],
            axis: [0.0; 3],
            angle: 1.0,
        },
    );
    refused(
        &[roof],
        Motion {
            angle: f64::INFINITY,
            ..lift(0.0)
        },
    );
    refused(&[o.faces.len()], lift(-20.0));

    let sideways = Motion {
        translate: [1e308, 0.0, 0.0],
        ..lift(0.0)
    };
    let found = local_events(&b, &o, &[roof], sideways).unwrap();
    assert!(
        found.events.is_empty() && found.unclassified.is_empty(),
        "{found:?}"
    );
    let found = local_events(&b, &o, &[roof], lift(-1e308)).unwrap();
    // the four side edges, and the four sides that close to an edge with them: the proof
    // that a side's two edges vanish together multiplies two coefficients near 1e308, which
    // leaves the doubles, so the sides are undecided
    assert_eq!(found.events.len(), 8, "{found:?}");
    for e in &found.events {
        let decided = match e.kind {
            EventKind::EdgeVanishes { .. } => Decided::Exact,
            _ => Decided::Ambiguous,
        };
        assert!(
            e.t[0] >= 0.0
                && e.t[0] <= 1.5e-307
                && 1.5e-307 <= e.t[1]
                && e.t[1] < 1e-290
                && e.decided == decided,
            "{e:?}"
        );
    }
    assert_eq!(
        local_events(&b, &o, &[], lift(-20.0)).unwrap(),
        LocalEvents::default()
    );
}

/// A cylinder's wall meets its caps at vertices of two faces: no closed-form path, named and
/// not guessed at.
#[test]
fn local_events_names_what_it_cannot_follow() {
    let b = make_cylinder([0.0; 3], 5.0, 10.0).unwrap();
    let o = order(&b);
    let wall = face(&b, &o, |e| {
        e.max().z - e.min().z > 9.0 && e.max().x - e.min().x > 9.0
    });
    let found = local_events(&b, &o, &[wall], lift(1.0)).unwrap();
    assert!(found.events.is_empty(), "{found:?}");
    assert!(!found.unclassified.is_empty(), "{found:?}");
    assert!(
        found
            .unclassified
            .iter()
            .all(|u| matches!(u, Unclassified::VertexDegree { degree: 2, .. })),
        "{found:?}"
    );
}

/// The frustum with base x and z in [0, 10] at y = 0 and top x and z in [4, 6] at y = 4 has
/// sides at 45 degrees: the top moved up 2 closes to a point half way, named by its record
/// index, and its four edges vanish there.
#[test]
fn local_events_names_a_frustum_top_that_closes_to_a_point() {
    let b = crate::make_wedge([0.0; 3], [10.0, 4.0, 10.0], [4.0, 6.0], [4.0, 6.0]).unwrap();
    let o = order(&b);
    let top = face(&b, &o, |bx| bx.min().y == 4.0 && bx.max().y == 4.0);
    let up = Motion {
        translate: [0.0, 2.0, 0.0],
        ..lift(0.0)
    };
    let found = local_events(&b, &o, &[top], up).unwrap();
    let closes: Vec<usize> = found
        .events
        .iter()
        .filter_map(|e| match e.kind {
            EventKind::FaceToPoint { face } => Some(face),
            _ => None,
        })
        .collect();
    assert_eq!(closes, vec![top], "{found:?}");
    assert_eq!(found.events.len(), 5, "{found:?}");
    for e in &found.events {
        assert!(
            e.t[0] <= 0.5 && 0.5 <= e.t[1] && e.t[1] - e.t[0] <= 1e-12,
            "{e:?}"
        );
        assert_eq!(e.decided, Decided::Exact);
    }
    assert!(found.unclassified.is_empty(), "{found:?}");
}

/// solidcraft#35124: a 60 x 40 x 12 plate whose bottom-front edge is an exact quarter-cylinder
/// of radius r = 3.5 (axis y = -16.5, z = 3.5), cut by a central 15 x 8 slot from the front
/// down to h = 5.5, and shelled open at the top for walls just past h - t = r (2.008..2.012).
/// At t = 2.008..2.0094 the inset slot floor (z = h - t) cuts the inset cylinder (R = r - t)
/// Δy = R - sqrt(R^2 - dz^2) ≈ 2.1e-5..3.0e-5 inside y = -17.992: the extended slot walls hold
/// 2e-5 at the front floor corners while the planar slot floor held 1e-5. When the floor is
/// merged between the two walls, +x merged into one 4e-5 vertex while -x kept two 1e-5 vertices
/// Δy apart, and `certified_vertex_gaps` refused the imprint.
///
/// Closed form (top opened, t < r):
///   `V_outer = 60*40*12 - (1 - pi/4) r^2 * 60 - 15*8*(12 - h)`
///   `V_inner = (60 - 2t)(40 - 2t)(12 - t) - (1 - pi/4)(r - t)^2 (60 - 2t)`
///             `- (15 + 2t) * (8 * (12 - (h - t)) - overlap(r - t, max(0, r - (h - t))))`
///   `overlap(ri, dz) = ri * dz - (dz * sqrt(ri^2 - dz^2) + ri^2 * asin(dz / ri)) / 2`
///   `V = V_outer - V_inner`.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_shell_slot_floor_just_past_an_exact_round_builds_in_every_face_order() {
    use crate::sweep::{extrude, Curve, DraftCorner};
    all_fixes();

    let (l, w, h_box, r, h) = (60.0_f64, 40.0_f64, 12.0_f64, 3.5_f64, 5.5_f64);
    let closed_form_vol = |t: f64| -> f64 {
        let v_outer = l * w * h_box - (1.0 - 0.25 * PI) * r * r * l - 15.0 * 8.0 * (h_box - h);
        let li = l - 2.0 * t;
        let wi = w - 2.0 * t;
        let hi = h_box - t;
        let ri = r - t;
        let dz = (r - (h - t)).max(0.0);
        let overlap = if dz > 0.0 {
            let sq = (ri * ri - dz * dz).sqrt();
            ri * dz - 0.5 * (dz * sq + ri * ri * (dz / ri).asin())
        } else {
            0.0
        };
        let v_slot_in = (15.0 + 2.0 * t) * (8.0 * (h_box - (h - t)) - overlap);
        let v_inner = li * wi * hi - (1.0 - 0.25 * PI) * ri * ri * li - v_slot_in;
        v_outer - v_inner
    };

    let x0 = -30.0;
    let plate_profile = [
        Curve::Line {
            start: [x0, -20.0 + r, 0.0],
            end: [x0, 20.0, 0.0],
        },
        Curve::Line {
            start: [x0, 20.0, 0.0],
            end: [x0, 20.0, h_box],
        },
        Curve::Line {
            start: [x0, 20.0, h_box],
            end: [x0, -20.0, h_box],
        },
        Curve::Line {
            start: [x0, -20.0, h_box],
            end: [x0, -20.0, r],
        },
        Curve::Arc {
            center: [x0, -20.0 + r, r],
            axis: [1.0, 0.0, 0.0],
            reference: [0.0, -1.0, 0.0],
            radius: r,
            start: 0.0,
            end: std::f64::consts::FRAC_PI_2,
        },
    ];

    let z_box = |x0: f64, x1: f64| {
        let prof = [
            Curve::Line {
                start: [x0, -24.0, h],
                end: [x1, -24.0, h],
            },
            Curve::Line {
                start: [x1, -24.0, h],
                end: [x1, -12.0, h],
            },
            Curve::Line {
                start: [x1, -12.0, h],
                end: [x0, -12.0, h],
            },
            Curve::Line {
                start: [x0, -12.0, h],
                end: [x0, -24.0, h],
            },
        ];
        extrude(&prof, [0.0, 0.0, 1.0], 7.0, 0.0, DraftCorner::Round, true).unwrap()
    };
    let base = extrude(
        &plate_profile,
        [1.0, 0.0, 0.0],
        l,
        0.0,
        DraftCorner::Round,
        true,
    )
    .unwrap();
    let slotted = crate::boolean::boolean(base, z_box(-7.5, 7.5), crate::BooleanOp::Subtract)
        .unwrap()
        .unwrap();

    // Locate the +x slot wall, -x slot wall, and slot floor on each copy, then test
    // shelling with the floor after both walls, between them (the #35124 order), and
    // before both walls.
    let orders: &[(&str, [usize; 3])] = &[
        ("walls_before_floor", [0, 1, 2]),
        ("wall_floor_wall", [0, 2, 1]),
        ("floor_before_walls", [2, 0, 1]),
    ];

    let walls = [2.008, 2.009, 2.0094, 2.0096, 2.012];
    let mut failures = Vec::new();
    for &(label, perm) in orders {
        for &t in &walls {
            let b = slotted.copy().unwrap();
            let o0 = order(&b);
            let trio = [
                o0.faces[face(&b, &o0, |bx| {
                    (bx.min().x - 7.5).abs() < 1e-3 && (bx.max().x - 7.5).abs() < 1e-3
                })],
                o0.faces[face(&b, &o0, |bx| {
                    (bx.min().x + 7.5).abs() < 1e-3 && (bx.max().x + 7.5).abs() < 1e-3
                })],
                o0.faces[face(&b, &o0, |bx| {
                    (bx.min().z - h).abs() < 1e-3 && (bx.max().z - h).abs() < 1e-3
                })],
            ];
            let mut face_order: Vec<solidcore::FaceId> = b
                .lock()
                .face_list()
                .iter()
                .copied()
                .filter(|f| !trio.contains(f))
                .collect();
            for &idx in &perm {
                face_order.push(trio[idx]);
            }
            b.lock().set_face_list(face_order).unwrap();
            let o = order(&b);
            let top = face(&b, &o, |bx| {
                (bx.min().z - h_box).abs() < 1e-3 && (bx.max().z - h_box).abs() < 1e-3
            });
            let want = closed_form_vol(t);
            match shell(&b, &o, &[top], -t) {
                Ok(()) => {
                    let v = volume(&b);
                    let chk = b.check(crate::CheckLevel::All).unwrap();
                    if !b.is_manifold_solid().unwrap() || chk.failures != 0 || rel(v, want) >= 1e-6
                    {
                        failures.push(format!(
                            "{label} t={t}: vol={v:.6} want={want:.6} chk={}",
                            chk.text
                        ));
                    }
                }
                Err(e) => failures.push(format!("{label} t={t}: {e}")),
            }
        }
    }
    assert!(failures.is_empty(), "failures:\n{}", failures.join("\n"));
}

/// The capsule of [`capsule`] with its rim in three pieces: the side's seam turned `seam` degrees
/// about z, and the ball turned so that its poles lie on the rim at y = -5 and y = 5 with its seam
/// below, inside the side. Each pole and the side's seam split the rim, so for a seam near 90
/// degrees one piece is short and its far end lies within the strip beside the long piece.
#[allow(clippy::disallowed_methods)] // the test's own input, not ops geometry
fn capsule_with_its_rim_in_three(seam: f64) -> Body {
    let (s, c) = det::sin_cos(seam.to_radians());
    let side = make_cylinder([0.0; 3], 5.0, 10.0).unwrap();
    side.transform(&[
        [c, s, 0.0, 0.0],
        [-s, c, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
    .unwrap();
    let ball = make_sphere([0.0; 3], 5.0).unwrap();
    ball.transform(&[
        [0.0, 0.0, -1.0, 0.0],
        [-1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 10.0, 1.0],
    ])
    .unwrap();
    let b = crate::boolean::boolean(side, ball, crate::BooleanOp::Union)
        .unwrap()
        .unwrap();
    assert_eq!(
        b.counts().unwrap(),
        [3, 5, 4],
        "seam {seam}: the rim in three pieces"
    );
    b
}

/// A plain capsule whose rim seams split in three, shelled inward and open at its dome
/// (#34220): the pieces are one tangent edge, so the dome holds the strip up to the inner wall as
/// in [`a_capsule_shelled_open_at_its_dome_keeps_the_dome_up_to_the_inner_wall`], whose closed
/// form this is. At t = 4.5 the crossing is 4.97 from the rim, past the short piece's far end;
/// before, that piece counted as an edge in the way and the rim was bridged, cut flat where the
/// dome begins (250 pi - 0.25 pi 5.5 = 248.625 pi).
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_capsule_whose_rim_seams_split_in_three_keeps_the_dome_up_to_the_inner_wall() {
    all_fixes();
    for seam in [80.0, 88.0, 89.5] {
        for (t, h) in [(1.0, 3.0), (2.0, 4.0), (4.5, 24.75_f64.sqrt())] {
            let (r, cap): (f64, f64) = (5.0 - t, 5.0 - h);
            let want = 1000.0 * PI / 3.0
                - PI * r * r * (10.0 - t + h)
                - PI * cap * cap * (15.0 - cap) / 3.0;
            let b = capsule_with_its_rim_in_three(seam);
            let o = order(&b);
            let dome = on_the_dome(&b, &o);
            assert_eq!(dome.len(), 1);
            if let Err(e) = shell(&b, &o, &dome, -t) {
                panic!("seam {seam}, wall {t}: {e:?}");
            }
            assert!(b.is_manifold_solid().unwrap(), "seam {seam}, wall {t}");
            assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0);
            assert!(
                rel(volume(&b), want) < 1e-9,
                "seam {seam}, wall {t}: {} {want}",
                volume(&b)
            );
        }
    }
}

/// The capsule of [`capsule_with_its_rim_in_three`] with a cube of side 1 cut from its rim at
/// x = -5, shelled 1 inward and open at the dome (#34220). The cut leaves two rim pieces on the
/// same wall, 1 apart across the notch: not pieces of one edge that a seam splits. The dome does
/// not hold the strip past the notch, so the rim stays bridged, as before: the cavity is the
/// cylinder r 4 from z = 1 to 10 and the whole dome, each less the notch grown 1 (the cube of
/// side 3 about it, the notch's walls moved 1 inward meeting square).
#[test]
#[allow(clippy::disallowed_methods)] // the test's own oracle, not ops geometry
fn a_capsule_notched_at_its_rim_keeps_the_rim_bridged() {
    all_fixes();
    for seam in [80.0, 88.0, 89.5] {
        let b = less(
            capsule_with_its_rim_in_three(seam),
            make_box([-5.5, -0.5, 9.5], [1.0, 1.0, 1.0]).unwrap(),
        );
        let grown = || make_box([-6.5, -1.5, 8.5], [3.0, 3.0, 3.0]).unwrap();
        let below = less(make_cylinder([0.0, 0.0, 1.0], 4.0, 9.0).unwrap(), grown());
        let side = make_box([-6.0, -6.0, -1.0], [12.0, 12.0, 11.0]).unwrap();
        let dome = less(less(capsule_with_its_rim_in_three(seam), side), grown());
        let want = volume(&b) - volume(&below) - volume(&dome);
        let o = order(&b);
        let open = on_the_dome(&b, &o);
        if let Err(e) = shell(&b, &o, &open, -1.0) {
            panic!("seam {seam}: {e:?}");
        }
        assert!(b.is_manifold_solid().unwrap(), "seam {seam}");
        assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0);
        assert!(
            rel(volume(&b), want) < 1e-9,
            "seam {seam}: {} {want}",
            volume(&b)
        );
    }
}

/// #19551: two slots through a half-cylinder, with the front end open.
/// Write A(r,z) for the area of the circular segment above z. The original
/// volume is 76.62 A(40,0) minus the two slot bands times their width 2.82.
/// At w >= 5 the expanded slot bands overlap each other and the base inset:
/// 17.1-w < 10.4+w and 3.9-w < w. In the expanded y strip (width 2.82+2w)
/// the cavity therefore starts at z=23.5+w; elsewhere it starts at z=w.
/// Its radius is 40-w and its length is 76.62-w (only the back end moves).
#[test]
#[allow(clippy::disallowed_methods)] // independent closed-form volume oracle
fn slotted_half_cylinder_shell_merges_overlapping_bridges() {
    all_fixes();
    let segment = |r: f64, z: f64| r * r * (z / r).acos() - z * (r * r - z * z).sqrt();
    let original = 76.62 * segment(40.0, 0.0)
        - 2.82
            * (segment(40.0, 3.9) - segment(40.0, 10.4) + segment(40.0, 17.1)
                - segment(40.0, 23.5));
    let mut failures = Vec::new();
    for w in [5.0, 6.5, 8.0] {
        let cylinder = make_cylinder([0.0; 3], 40.0, 76.62).unwrap();
        // +Z maps to +Y; the bottom end moves to y=-76.62.
        cylinder
            .transform(&[
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, -1.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, -76.62, 0.0, 1.0],
            ])
            .unwrap();
        let mut b = crate::boolean::boolean(
            cylinder,
            make_box([-50.0, -78.0, -41.0], [100.0, 80.0, 41.0]).unwrap(),
            crate::BooleanOp::Subtract,
        )
        .unwrap()
        .unwrap();
        for (lo, hi) in [(3.9, 10.4), (17.1, 23.5)] {
            b = crate::boolean::boolean(
                b,
                make_box([-50.0, -21.78, lo], [100.0, 2.82, hi - lo]).unwrap(),
                crate::BooleanOp::Subtract,
            )
            .unwrap()
            .unwrap();
        }
        assert!(rel(volume(&b), original) < 1e-8);
        let o = order(&b);
        let front = face(&b, &o, |bx| {
            (bx.min().y + 76.62).abs() < 1e-8 && (bx.max().y + 76.62).abs() < 1e-8
        });
        let strip = 2.82 + 2.0 * w;
        let want = original
            - (76.62 - w - strip) * segment(40.0 - w, w)
            - strip * segment(40.0 - w, 23.5 + w);
        // Independently construct the regularised cavity using exact analytic solids.
        // Extend it 1 mm through the open front, so subtraction leaves no front lid.
        // The union of the expanded slot bands and the base is z <= 23.5+w
        // inside the strip; subtracting it keeps both thin bridges as solid material.
        let cavity = make_cylinder([0.0; 3], 40.0 - w, 77.62 - w).unwrap();
        cavity
            .transform(&[
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, -1.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, -77.62, 0.0, 1.0],
            ])
            .unwrap();
        let cavity = crate::boolean::boolean(
            cavity,
            make_box([-50.0, -79.0, -41.0], [100.0, 80.0, 41.0 + w]).unwrap(),
            crate::BooleanOp::Subtract,
        )
        .unwrap()
        .unwrap();
        let cavity = crate::boolean::boolean(
            cavity,
            make_box([-50.0, -21.78 - w, -41.0], [100.0, strip, 64.5 + w]).unwrap(),
            crate::BooleanOp::Subtract,
        )
        .unwrap()
        .unwrap();
        assert!(cavity.is_manifold_solid().unwrap(), "oracle cavity w={w}");
        assert_eq!(cavity.check(crate::CheckLevel::All).unwrap().failures, 0);
        let cavity_want =
            (77.62 - w - strip) * segment(40.0 - w, w) + strip * segment(40.0 - w, 23.5 + w);
        assert!(rel(volume(&cavity), cavity_want) < 1e-8, "oracle w={w}");
        if let Err(e) = shell(&b, &o, &[front], -w) {
            let detail = session::with_body("SmApiShellBrepFull", &b, |k, brep| {
                let open = super::faces_of(brep, &o, &[front]).unwrap();
                Ok(super::shell_brep_full(k, brep, -w, &open).err())
            })
            .unwrap();
            failures.push(format!(
                "w={w}: expected volume {want}, got {e:?}; kernel: {detail:?}"
            ));
            continue;
        }
        assert!(b.is_manifold_solid().unwrap(), "w={w}");
        assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0);
        let got = volume(&b);
        assert!(rel(got, want) < 1e-8, "w={w}: {got} != {want}");
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// #19551 on planes alone: an 80 x 60 x 40 block with two slots 10 wide (x 35..45) through it
/// along y, at z 8..14 and 20..26, open at x = 0. The bridge between them is 6 high.
///
/// - 2 mm: the grown slots (z 6..16 and 18..28) stay 2 apart, two posts across the cavity.
/// - 3.5 mm: they overlap (4.5..17.5 and 16.5..29.5), one post 25 high; the floor (z = 3.5) is
///   clear of it.
/// - 5 mm: they overlap (3..19 and 15..31) and reach below the floor (z = 5), one post 26 high
///   above it.
///
/// The cavity is (80-w)(60-2w)(40-2w) less the posts, each 10+2w by 60-2w by its height.
#[test]
fn in_line_slots_whose_bridge_is_thinner_than_two_walls_shell_with_the_bridge_solid() {
    all_fixes();
    for (w, posts) in [(2.0, 20.0), (3.5, 25.0), (5.0, 26.0)] {
        let mut b = make_box([0.0; 3], [80.0, 60.0, 40.0]).unwrap();
        for z in [8.0, 20.0] {
            b = crate::boolean::boolean(
                b,
                make_box([35.0, -1.0, z], [10.0, 62.0, 6.0]).unwrap(),
                crate::BooleanOp::Subtract,
            )
            .unwrap()
            .unwrap();
        }
        let o = order(&b);
        let open = face(&b, &o, |bx| {
            bx.min().x.abs() < 1e-8 && bx.max().x.abs() < 1e-8
        });
        shell(&b, &o, &[open], -w).unwrap_or_else(|e| panic!("w={w}: {e:?}"));
        assert!(b.is_manifold_solid().unwrap(), "w={w}");
        assert_eq!(b.check(crate::CheckLevel::All).unwrap().failures, 0);
        let across = 60.0 - 2.0 * w;
        let cavity = across * ((80.0 - w) * (40.0 - 2.0 * w) - (10.0 + 2.0 * w) * posts);
        let want = 80.0 * 60.0 * 40.0 - 2.0 * 10.0 * 60.0 * 6.0 - cavity;
        let got = volume(&b);
        assert!(rel(got, want) < 1e-9, "w={w}: {got} != {want}");
    }
}

/// solidcraft#37378: a skin of the body moved over another whole, so no face crosses any other.
/// A 20 cube's side moved 15 over a separate 5 cube 5 beside it left that cube a hollow of the
/// 35 x 20 x 20 block (13 875). A piece in another's hollow, grown past the hollow's walls or past
/// the whole outer piece, is one block with it; a wall moved past a hollow leaves the hollow
/// nowhere, not a piece of its own; and a hollow grown past its whole piece leaves nothing, which
/// is refused. A move that stops short of the other skin changes neither.
#[test]
fn a_face_moved_over_a_whole_piece_or_hollow_leaves_one_block() {
    all_fixes();
    let cube = |at: f64, size: f64| make_box([at; 3], [size; 3]).unwrap();
    let op = |a: Body, b: Body, op| crate::boolean::boolean(a, b, op).unwrap().unwrap();
    let hollowed = |a: Body, b: Body| op(a, b, crate::BooleanOp::Subtract);
    let with = |a: Body, b: Body| op(a, b, crate::BooleanOp::Union);
    // the six sides of the cube from `at` to `at + size`
    let sides = |at: f64, size: f64| -> Vec<[f64; 3]> {
        let mid = at + size / 2.0;
        (0..6)
            .map(|i| {
                let mut p = [mid; 3];
                p[i / 2] = if i % 2 == 0 { at } else { at + size };
                p
            })
            .collect()
    };
    let beside = || {
        let piece = make_box([25.0, 5.0, 5.0], [5.0; 3]).unwrap();
        with(cube(0.0, 20.0), piece)
    };
    let nested = || {
        with(
            hollowed(cube(0.0, 40.0), cube(10.0, 20.0)),
            cube(15.0, 10.0),
        )
    };
    let long = || {
        let hollow = make_box([25.0, 5.0, 5.0], [5.0; 3]).unwrap();
        hollowed(make_box([0.0; 3], [40.0, 20.0, 20.0]).unwrap(), hollow)
    };
    let pick = |b: &Body, points: &[[f64; 3]]| -> Vec<_> {
        let o = order(b);
        points.iter().map(|&p| through(b, &o, p)).collect()
    };
    let (side, end) = (vec![[20.0, 10.0, 10.0]], vec![[40.0, 10.0, 10.0]]);
    let inner = sides(15.0, 10.0);
    for (what, b, points, by, want, faces) in [
        (
            "short of the piece",
            beside(),
            &side,
            3.0,
            9200.0 + 125.0,
            12,
        ),
        ("over the piece", beside(), &side, 15.0, 14_000.0, 6),
        (
            "inside the hollow",
            nested(),
            &inner,
            3.0,
            56_000.0 + 4096.0,
            18,
        ),
        ("past the hollow", nested(), &inner, 8.0, 64_000.0, 6),
        ("past the outer piece", nested(), &inner, 20.0, 125_000.0, 6),
        (
            "short of the hollow",
            long(),
            &end,
            -5.0,
            14_000.0 - 125.0,
            12,
        ),
        ("back over the hollow", long(), &end, -20.0, 8000.0, 6),
    ] {
        let picked = pick(&b, points);
        offset_faces(&b, &order(&b), &picked, by).unwrap_or_else(|e| panic!("{what}: {e:?}"));
        b.check_solid().unwrap();
        assert!(
            rel(volume(&b), want) <= 1e-9,
            "{what}: {} not {want}",
            volume(&b)
        );
        assert_eq!(b.counts().unwrap()[0], faces, "{what}");
    }
    let b = hollowed(cube(0.0, 20.0), cube(5.0, 10.0));
    let picked = pick(&b, &sides(5.0, 10.0));
    let moved = offset_faces(&b, &order(&b), &picked, -10.0);
    assert!(moved.is_err(), "{moved:?}: {}", volume(&b));
    assert!(rel(volume(&b), 7000.0) <= 1e-9, "{}", volume(&b));
}

/// The closed hollow of a ball stays when no face moved reaches it (#37378), whether the ball is the
/// body, a piece beside a block or a piece in the block's own hollow, and whether the ball or the
/// block is moved. A ball of radius 3 with a hollow of radius 1 is 4/3 pi (27 - 1); the ball grown
/// by 1 is 4/3 pi (64 - 1), and with a 2 mm cube for the hollow 4/3 pi 64 - 8. The 24 mm block with a
/// side moved out by 2 is 24 x 24 x 26. Grown over a separate 1 mm cube beside it, the ball is the
/// whole of it, and the block moved over the whole ball fills it.
#[test]
fn a_balls_hollow_stays_unless_a_face_moves_over_it() {
    fn cube(at: f64, size: f64) -> Body {
        make_box([at; 3], [size; 3]).unwrap()
    }
    fn op(a: Body, b: Body, op: crate::BooleanOp) -> Body {
        crate::boolean::boolean(a, b, op).unwrap().unwrap()
    }
    fn hollowed(a: Body, b: Body) -> Body {
        op(a, b, crate::BooleanOp::Subtract)
    }
    fn with(a: Body, b: Body) -> Body {
        op(a, b, crate::BooleanOp::Union)
    }
    fn ball(x: f64, r: f64) -> Body {
        make_sphere([x, 0.0, 0.0], r).unwrap()
    }
    fn shell(c: [f64; 3]) -> Body {
        hollowed(make_sphere(c, 3.0).unwrap(), make_sphere(c, 1.0).unwrap())
    }
    fn alone() -> Body {
        shell([0.0; 3])
    }
    fn beside() -> Body {
        with(cube(0.0, 24.0), shell([40.0, 12.0, 12.0]))
    }
    fn nested() -> Body {
        with(hollowed(cube(0.0, 24.0), cube(4.0, 16.0)), shell([12.0; 3]))
    }
    all_fixes();
    let sphere = |r3: f64| 4.0 / 3.0 * PI * r3;
    let grown = 24.0 * 24.0 * 26.0;
    let near_side = [24.0, 11.0, 13.0];
    let cases: [(_, fn() -> Body, _, _, _, _); 9] = [
        ("alone", alone, [3.0, 0.0, 0.0], 1.0, sphere(63.0), 2),
        (
            "off its centre",
            || hollowed(ball(0.0, 3.0), ball(0.6, 1.0)),
            [3.0, 0.0, 0.0],
            1.0,
            sphere(63.0),
            2,
        ),
        (
            "a cube in it",
            || hollowed(ball(0.0, 3.0), cube(-1.0, 2.0)),
            [3.0, 0.0, 0.0],
            1.0,
            sphere(64.0) - 8.0,
            7,
        ),
        ("the block", beside, near_side, 2.0, grown + sphere(26.0), 8),
        (
            "the block's far side",
            beside,
            [0.0, 11.0, 13.0],
            2.0,
            grown + sphere(26.0),
            8,
        ),
        (
            "the ball beside",
            beside,
            [43.0, 12.0, 12.0],
            1.0,
            13_824.0 + sphere(63.0),
            8,
        ),
        (
            "round the ball",
            nested,
            near_side,
            2.0,
            grown - 4096.0 + sphere(26.0),
            14,
        ),
        (
            "the ball over a cube",
            || with(alone(), make_box([4.0, -0.5, -0.5], [1.0; 3]).unwrap()),
            [-3.0, 0.0, 0.0],
            4.0,
            sphere(343.0 - 1.0),
            2,
        ),
        (
            "the block over the ball",
            beside,
            near_side,
            30.0,
            24.0 * 24.0 * 54.0,
            6,
        ),
    ];
    for (what, b, at, by, want, faces) in cases {
        let b = b();
        let picked = [through(&b, &order(&b), at)];
        offset_faces(&b, &order(&b), &picked, by).unwrap_or_else(|e| panic!("{what}: {e:?}"));
        b.check_solid().unwrap();
        assert!(
            rel(volume(&b), want) <= 1e-9,
            "{what}: {} not {want}",
            volume(&b)
        );
        assert_eq!(b.counts().unwrap()[0], faces, "{what}");
    }
}
