//! History of the offset family (tangency-labs/solidcore#3138): a face the offset made as a
//! copy is that face's offset because the kernel says so, never by where it lies; a wall
//! made along a sheet's edge stands on that edge; a moved face is modified.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::disallowed_methods // the closed form's oracle, not ops geometry
)]

use std::f64::consts::PI;

use solidcore::math::det;
use solidcore_ops::boolean::boolean;
use solidcore_ops::history::{recorded, Change, FaceOrigin, History, Made};
use solidcore_ops::sweep::{planar_faces, Curve};
use solidcore_ops::{
    make_box, make_cylinder, make_sphere, offset_faces, offset_sheet, session, shell, thicken,
    Body, BooleanOp, Order,
};

fn all_fixes() {
    session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
}

fn near(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol * b.abs().max(1.0)
}

/// The record face whose centroid is `at`.
fn face_at(b: &Body, o: &Order, at: [f64; 3]) -> usize {
    (0..o.faces.len())
        .find(|&f| {
            let c = b.face_centroid(o, f, 1e-8).unwrap().centroid;
            c.iter().zip(at).all(|(x, y)| (x - y).abs() < 1e-9)
        })
        .unwrap()
}

fn origins(h: &History, change: Change) -> Vec<FaceOrigin> {
    let mut v: Vec<FaceOrigin> = h
        .faces
        .iter()
        .filter(|f| f.change == change)
        .flat_map(|f| f.origins.iter().copied())
        .collect();
    v.sort_unstable();
    v
}

/// A 10 cube shelled 1 inward, open at its top: volume 1000 − 8·8·9 = 424. The five inner
/// walls are the offsets of the five faces left closed, which are kept; the top is kept as its
/// rim; every edge of the cube is carried somewhere.
#[test]
fn a_shelled_box_s_inner_walls_are_its_faces_offsets() {
    all_fixes();
    let b = make_box([0.0; 3], [10.0; 3]).unwrap();
    let (_, o) = b.to_record().unwrap();
    let top = face_at(&b, &o, [5.0, 5.0, 10.0]);
    let h = recorded(&b, &o, Made::Offset, || shell(&b, &o, &[top], -1.0)).unwrap();
    assert!(near(b.volume(1e-8).unwrap(), 424.0, 1e-9));
    assert_eq!(h.faces.len(), 11);
    let closed: Vec<usize> = (0..6).filter(|&f| f != top).collect();
    let offsets: Vec<FaceOrigin> = closed.iter().map(|&f| FaceOrigin::OffsetOf(f)).collect();
    assert_eq!(origins(&h, Change::Generated), offsets, "{h:?}");
    let kept: Vec<FaceOrigin> = (0..6).map(FaceOrigin::Face).collect();
    assert_eq!(origins(&h, Change::Kept), kept, "{h:?}");
    let mut carried: Vec<usize> = h.edges.iter().flatten().copied().collect();
    carried.sort_unstable();
    carried.dedup();
    assert_eq!(carried, (0..12).collect::<Vec<_>>(), "{h:?}");
    // the tags and roles are gone: read again as an offset, nothing is an offset copy
    let (_, o2) = b.to_record().unwrap();
    let again = recorded(&b, &o2, Made::Offset, || Ok(())).unwrap();
    assert!(
        again.faces.iter().all(|f| f.change == Change::Kept),
        "{again:?}"
    );
}

/// A 60 x 40 x 10 block with a pocket of radius 3 down to z = 2 and a hole of radius 1.5 through the
/// floor left, shelled 3 inward and open at its bottom (solidcraft#44084): the shell is made without
/// the hole, which is cut out again, and still every face is kept as itself, the hole's too. The
/// bottom is split in two pieces, the block's rim and the ring of radius 6 under the pocket. The
/// hollow's walls are the offsets of the block's sides, its top and the pocket's side; the pocket's
/// floor and the hole have none.
#[test]
fn a_hole_through_a_floor_that_stays_solid_keeps_its_history_in_a_shell() {
    all_fixes();
    let less = |a, b| boolean(a, b, BooleanOp::Subtract).unwrap().unwrap();
    let block = make_box([-30.0, -20.0, 0.0], [60.0, 40.0, 10.0]).unwrap();
    let pocket = make_cylinder([12.0, 0.0, 2.0], 3.0, 8.0).unwrap();
    let hole = make_cylinder([12.0, 0.0, 0.0], 1.5, 2.0).unwrap();
    let b = less(less(block, pocket), hole);
    let (_, o) = b.to_record().unwrap();
    assert_eq!(o.faces.len(), 9);
    let at = |p: [f64; 3]| b.face_at(&o, p, 1e-6).unwrap().unwrap();
    let bottom = at([-10.0, 3.0, 0.0]);
    let without = [bottom, at([12.0, 2.0, 2.0]), at([12.0, 1.5, 1.0])];
    let h = recorded(&b, &o, Made::Offset, || shell(&b, &o, &[bottom], -3.0)).unwrap();
    assert_eq!(h.faces.len(), 16);
    let kept: Vec<FaceOrigin> = (0..9)
        .filter(|f| *f != bottom)
        .map(FaceOrigin::Face)
        .collect();
    assert_eq!(origins(&h, Change::Kept), kept, "{h:?}");
    assert_eq!(
        origins(&h, Change::Split),
        [FaceOrigin::Face(bottom); 2],
        "{h:?}"
    );
    let offsets: Vec<FaceOrigin> = (0..9)
        .filter(|f| !without.contains(f))
        .map(FaceOrigin::OffsetOf)
        .collect();
    assert_eq!(origins(&h, Change::Generated), offsets, "{h:?}");
}

/// The shell route for a prism opened at one end (`solidcore::prism::shell`) gives the history the
/// general shell gives: a 95 x 66 x 24 block with radius-6 vertical edges, shelled 2 inward open
/// at its top, has the general shell's 19 faces and volume, every face it keeps kept, and each
/// inner wall and the floor the offset (`OffsetOf`) of the face it lies 2 inside, as the cube's
/// are above. Volume: `A(w,d,r) h - A(w-2t,d-2t,r-t)(h-t)`, `A` the rounded rectangle's area.
#[test]
fn a_shelled_rounded_block_s_inner_walls_are_its_faces_offsets() {
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
    all_fixes();
    let (w, d, h, r, t) = (95.0, 66.0, 24.0, 6.0, 2.0);
    let v = Vec2::new;
    let arc = |c: Vec2, start: f64| Seg2::Arc {
        center: c,
        radius: r,
        start,
        sweep: PI / 2.0,
    };
    let outline = Loop2 {
        segs: vec![
            Seg2::Line {
                a: v(r, 0.0),
                b: v(w - r, 0.0),
            },
            arc(v(w - r, r), -PI / 2.0),
            Seg2::Line {
                a: v(w, r),
                b: v(w, d - r),
            },
            arc(v(w - r, d - r), 0.0),
            Seg2::Line {
                a: v(w - r, d),
                b: v(r, d),
            },
            arc(v(r, d - r), PI / 2.0),
            Seg2::Line {
                a: v(0.0, d - r),
                b: v(0.0, r),
            },
            arc(v(r, r), PI),
        ],
    };
    let region = Region2 {
        outer: outline,
        holes: Vec::new(),
    };
    let b = solidcore_ops::prism::extrude_planar_regions(&Plane::XY, &[region], 0.0, h).unwrap();
    let (_, o) = b.to_record().unwrap();
    assert_eq!(o.faces.len(), 10);
    let top = face_at(&b, &o, [w / 2.0, d / 2.0, h]);
    let taken = solidcore::prism::shell::routes_taken();
    let hist = recorded(&b, &o, Made::Offset, || shell(&b, &o, &[top], -t)).unwrap();
    // the prism route made it, not the general shell after it
    assert_eq!(solidcore::prism::shell::routes_taken(), taken + 1);
    let area = |w: f64, d: f64, r: f64| w * d - (4.0 - PI) * r * r;
    let want = area(w, d, r) * h - area(w - 2.0 * t, d - 2.0 * t, r - t) * (h - t);
    assert!(
        near(b.volume(1e-8).unwrap(), want, 1e-9),
        "{} against {want}",
        b.volume(1e-8).unwrap()
    );
    assert_eq!(hist.faces.len(), 19);
    let closed: Vec<FaceOrigin> = (0..10)
        .filter(|&f| f != top)
        .map(FaceOrigin::OffsetOf)
        .collect();
    assert_eq!(origins(&hist, Change::Generated), closed, "{hist:?}");
    let kept: Vec<FaceOrigin> = (0..10).map(FaceOrigin::Face).collect();
    assert_eq!(origins(&hist, Change::Kept), kept, "{hist:?}");
}

/// A 10 × 10 square sheet thickened 1: volume 100. The sheet stays, its copy is its offset,
/// and each of the four walls stands on its own edge of the square.
#[test]
fn a_thickened_sheet_s_walls_stand_on_its_edges() {
    all_fixes();
    let p = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
    ];
    let sides: Vec<Curve> = (0..4)
        .map(|i| Curve::Line {
            start: p[i],
            end: p[(i + 1) % 4],
        })
        .collect();
    let s = planar_faces(&sides).unwrap();
    let (_, o) = s.to_record().unwrap();
    assert_eq!((o.faces.len(), o.edges.len()), (1, 4));
    let h = recorded(&s, &o, Made::Offset, || thicken(&s, 1.0, false)).unwrap();
    assert!(near(s.volume(1e-8).unwrap(), 100.0, 1e-9));
    assert_eq!(
        origins(&h, Change::Kept),
        vec![FaceOrigin::Face(0)],
        "{h:?}"
    );
    let made = origins(&h, Change::Generated);
    let mut want = vec![FaceOrigin::OffsetOf(0)];
    want.extend((0..4).map(FaceOrigin::AlongEdge));
    want.sort_unstable();
    assert_eq!(made, want, "{h:?}");
}

/// A 10 cube's top moved up 2: volume 1200; the top is modified, the other five kept.
#[test]
fn a_moved_face_is_modified() {
    all_fixes();
    let b = make_box([0.0; 3], [10.0; 3]).unwrap();
    let (_, o) = b.to_record().unwrap();
    let top = face_at(&b, &o, [5.0, 5.0, 10.0]);
    let h = recorded(&b, &o, Made::Local { moved: &[top] }, || {
        offset_faces(&b, &o, &[top], 2.0)
    })
    .unwrap();
    assert!(near(b.volume(1e-8).unwrap(), 1200.0, 1e-9));
    assert_eq!(
        origins(&h, Change::Modified),
        vec![FaceOrigin::Face(top)],
        "{h:?}"
    );
    assert_eq!(origins(&h, Change::Kept).len(), 5, "{h:?}");
}

/// #865's plate (30 × 20 × 6 less an r 1.5 hole 1 from its front) offset 1.5 inward: the
/// hole's offset (r 3) crosses the front's, so the kernel rebuilds the top and bottom offsets
/// whose loops cross and relates the rebuilt faces in place of the old ones. The volume is
/// (27 · 17 − (πr² − segment)) · 3. Every face is an offset copy, the rebuilt top's of the top
/// too: the roles are read where the relations are final.
#[test]
fn an_offset_whose_loops_cross_keeps_the_rebuilt_faces_roles() {
    all_fixes();
    let plate = make_box([0.0; 3], [30.0, 20.0, 6.0]).unwrap();
    let hole = make_cylinder([15.0, 2.5, -1.0], 1.5, 8.0).unwrap();
    let b = boolean(plate, hole, BooleanOp::Subtract).unwrap().unwrap();
    let (_, o) = b.to_record().unwrap();
    let top = face_at_z(&b, &o, 6.0);
    let h = recorded(&b, &o, Made::Offset, || offset_sheet(&b, -1.5)).unwrap();
    let (t, r) = (1.5_f64, 3.0_f64);
    let d = 2.5 - t;
    let segment = r * r * det::acos(d / r) - d * (r * r - d * d).sqrt();
    let want = (27.0 * 17.0 - (PI * r * r - segment)) * 3.0;
    assert!(near(b.volume(1e-8).unwrap(), want, 1e-6), "{}", want);
    assert!(
        h.faces.iter().all(|f| f.change == Change::Generated
            && !f.origins.is_empty()
            && f.origins
                .iter()
                .all(|o| matches!(o, FaceOrigin::OffsetOf(_)))),
        "{h:?}"
    );
    let (_, after) = b.to_record().unwrap();
    let new_top = face_at_z(&b, &after, 4.5);
    assert_eq!(
        h.faces[new_top].origins,
        vec![FaceOrigin::OffsetOf(top)],
        "{h:?}"
    );
}

/// The one planar face at height `z` facing +z.
fn face_at_z(b: &Body, o: &Order, z: f64) -> usize {
    (0..o.faces.len())
        .find(|&f| {
            b.face_plane_normal(o, f)
                .unwrap()
                .is_some_and(|n| n.value[2] > 0.5)
                && (b.face_centroid(o, f, 1e-8).unwrap().centroid[2] - z).abs() < 1e-9
        })
        .unwrap()
}

/// #30905: a second `offset::shell` on a body must clear the `OFFSET_ROLE` marks left by the
/// first shell from the notification store so only the faces made by the second shell carry
/// `OFFSET_ROLE` (11 of 22 faces, matching the result when the first shell's marks are cleared
/// before the second shell).
#[test]
fn a_second_shell_clears_earlier_offset_role_marks() {
    use solidcore::error::EntityRef;
    use solidcore::geom::attribute::ids;

    let count_roles = |b: &Body| -> (usize, usize) {
        let brep = b.lock();
        let faces = brep.face_list();
        let marked = faces
            .iter()
            .filter(|&&f| {
                brep.entity_attributes(EntityRef::Face(f))
                    .into_iter()
                    .any(|(_, a)| a.attribute_id() == ids::OFFSET_ROLE)
            })
            .count();
        (marked, faces.len())
    };

    let face_in_x_plane = |b: &Body, o: &Order, x: f64| -> usize {
        (0..o.faces.len())
            .find(|&f| {
                b.face_plane_normal(o, f)
                    .unwrap()
                    .is_some_and(|n| n.value[0].abs() > 0.5)
                    && (b.face_centroid(o, f, 1e-8).unwrap().centroid[0] - x).abs() < 1e-9
            })
            .unwrap()
    };

    // Test both outward (+2, +1 opening x = 0: #30905's exact 6/11 -> 11/22 case) and inward
    // (-2, -0.5 opening x = 0) double shells against a fresh record-round-tripped baseline.
    for (first_t, second_t, want_first) in
        [(2.0_f64, 1.0_f64, (6, 11)), (-2.0_f64, -0.5_f64, (5, 11))]
    {
        let b = make_box([0.0, 0.0, 0.0], [40.0, 30.0, 20.0]).unwrap();
        let order = b.own_order();
        let top = face_at_z(&b, &order, 20.0);
        shell(&b, &order, &[top], first_t).unwrap();
        assert_eq!(count_roles(&b), want_first, "first_t={first_t}");

        // Baseline: stripping attributes via record round-trip before the second shell.
        let (rec, _) = b.to_record().unwrap();
        let (fresh, fresh_order) = Body::from_record(&rec, true).unwrap();
        let fresh_side = face_in_x_plane(&fresh, &fresh_order, 0.0);
        shell(&fresh, &fresh_order, &[fresh_side], second_t).unwrap();
        let baseline = count_roles(&fresh);
        if first_t > 0.0 {
            assert_eq!(baseline, (11, 22));
        }

        // Second shell directly on `b` (carrying first shell's OFFSET_ROLE marks): must match.
        let order = b.own_order();
        let side = face_in_x_plane(&b, &order, 0.0);
        shell(&b, &order, &[side], second_t).unwrap();
        assert_eq!(count_roles(&b), baseline, "first_t={first_t}");

        // Every face carrying OFFSET_ROLE must carry at most one OFFSET_ROLE attribute.
        let brep = b.lock();
        for &f in brep.face_list() {
            let count = brep
                .entity_attributes(EntityRef::Face(f))
                .into_iter()
                .filter(|(_, a)| a.attribute_id() == ids::OFFSET_ROLE)
                .count();
            assert!(
                count <= 1,
                "first_t={first_t}: face {f:?} carried {count} OFFSET_ROLE marks"
            );
        }
    }
}

/// tangency-labs/solidcraft#31454: a 60 × 40 × 30 block with a radius 5 ball cut from a side
/// face (the ball's centre on the face) is hollowed with walls `t` thick, closed. The dimple's
/// half sphere is bounded by two meridians from pole to pole, and was refused at every wall
/// (`LoopGapUncertified`) unless its seam already ran across it (the -X side). The cavity is the
/// block shrunk by `t`, less the cap of the ball grown to 5 + t that reaches past the cavity's
/// wall, a cap of height 5: π·25·(3(5 + t) − 5)/3.
#[test]
fn a_block_with_a_half_ball_dimple_in_a_side_shells_closed() {
    all_fixes();
    let ball = (2.0 / 3.0) * PI * 125.0;
    let sides = [
        ([5.0, -20.0, 15.0], 1.0),
        ([5.0, -20.0, 15.0], 0.2),
        ([5.0, 20.0, 15.0], 1.0),
        ([30.0, 5.0, 15.0], 1.0),
        ([-30.0, 5.0, 15.0], 1.0),
    ];
    for (centre, t) in sides {
        let b = make_box([-30.0, -20.0, 0.0], [60.0, 40.0, 30.0]).unwrap();
        let dimple = make_sphere(centre, 5.0).unwrap();
        let b = boolean(b, dimple, BooleanOp::Subtract).unwrap().unwrap();
        let order = b.own_order();
        shell(&b, &order, &[], -t).unwrap_or_else(|e| panic!("{centre:?}, wall {t}: {e:?}"));
        let cavity = (60.0 - 2.0 * t) * (40.0 - 2.0 * t) * (30.0 - 2.0 * t)
            - PI * 25.0 * (3.0 * (5.0 + t) - 5.0) / 3.0;
        let want = 60.0 * 40.0 * 30.0 - ball - cavity;
        let got = b.volume(1e-9).unwrap();
        assert!(
            near(got, want, 1e-6),
            "{centre:?}, wall {t}: volume {got} vs {want}"
        );
    }
}

/// The prism shell route propagates `ids::USER_1+` and `ids::OPS_HISTORY` attributes from every
/// source edge and vertex onto its offset copy (inner walls, inner floor, and rim), skips
/// non-propagating `Behavior::Temp` attributes, and matches `shell_brep_simple` on boxes (top and
/// bottom opened), rounded-corner prisms, and two-arc cylinders.
#[test]
fn prism_shell_propagates_edge_and_vertex_attributes_matching_general_shell() {
    use solidcore::geom::attribute::{ids, Attribute, Behavior};
    use solidcore::offset::offset_executive::p2::{shell_brep_simple, OffsetOptions, ShellOptions};
    use solidcore::prism::shell::routes_taken;
    use solidcore::topology::{edge, vertex};
    use solidcore::{Brep, EntityRef, Kernel};
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
    use std::collections::BTreeMap;
    type EdgeKey = ([i64; 3], [i64; 3], [i64; 3]);

    all_fixes();
    let tag_id = ids::USER_1 + 9001;
    let temp_id = ids::USER_1 + 9002;
    let ref_id = ids::USER_1 + 9003;

    let q3 = |x: f64, y: f64, z: f64| -> [i64; 3] {
        [
            (x * 1e4).round() as i64,
            (y * 1e4).round() as i64,
            (z * 1e4).round() as i64,
        ]
    };

    let tag_entries = |b: &Brep, er: EntityRef, id: u64| -> Vec<(i64, Behavior)> {
        let mut vals: Vec<(i64, Behavior)> = b
            .entity_attributes(er)
            .into_iter()
            .filter_map(|(_, a)| {
                (a.attribute_id() == id)
                    .then(|| a.long_value().map(|v| (v, a.behavior())))
                    .flatten()
            })
            .collect();
        vals.sort_unstable();
        vals
    };

    let edge_tags_by_geom =
        |k: &Kernel, b: &Brep, id: u64| -> BTreeMap<EdgeKey, Vec<(i64, Behavior)>> {
            let mut out = BTreeMap::new();
            for &e in b.edge_list() {
                let v0 = edge::start_vertex(b, e).unwrap().unwrap();
                let v1 = edge::other_vertex(b, e, Some(v0)).unwrap().unwrap();
                let p0 = vertex::point(b, v0).unwrap();
                let p1 = vertex::point(b, v1).unwrap();
                let ed = b.edge(e).unwrap();
                let t_mid = 0.5 * (ed.interval.min() + ed.interval.max());
                let pm = ed.curve.as_ref().unwrap().evaluate_point(k, t_mid).unwrap();
                let a = q3(p0.x, p0.y, p0.z);
                let bpt = q3(p1.x, p1.y, p1.z);
                let m = q3(pm.x, pm.y, pm.z);
                let key = if a <= bpt { (a, m, bpt) } else { (bpt, m, a) };
                assert!(
                    out.insert(key, tag_entries(b, EntityRef::Edge(e), id))
                        .is_none(),
                    "duplicate geometric edge key {key:?}"
                );
            }
            out
        };

    let vert_tags_by_geom = |b: &Brep, id: u64| -> BTreeMap<[i64; 3], Vec<(i64, Behavior)>> {
        let mut out = BTreeMap::new();
        for (v, _) in b.vertices().iter() {
            let p = vertex::point(b, v).unwrap();
            out.insert(q3(p.x, p.y, p.z), tag_entries(b, EntityRef::Vertex(v), id));
        }
        out
    };

    let check_case = |label: &str,
                      body: Body,
                      open_at: [f64; 3],
                      wall: f64,
                      want_f: usize,
                      want_e: usize,
                      want_v: usize| {
        let (_, order) = body.to_record().unwrap();
        let open_idx = face_at(&body, &order, open_at);
        let open_fid = order.faces[open_idx];
        {
            let mut g = body.lock();
            for (i, &f) in order.faces.iter().enumerate() {
                g.add_attribute(
                    EntityRef::Face(f),
                    Attribute::long(tag_id, i as i64, Behavior::Copy),
                )
                .unwrap();
                g.add_attribute(
                    EntityRef::Face(f),
                    Attribute::long(temp_id, i as i64, Behavior::Temp),
                )
                .unwrap();
                g.add_attribute(
                    EntityRef::Face(f),
                    Attribute::long(ref_id, i as i64, Behavior::Reference),
                )
                .unwrap();
            }
            for (i, &e) in order.edges.iter().enumerate() {
                g.add_attribute(
                    EntityRef::Edge(e),
                    Attribute::long(tag_id, 100 + i as i64, Behavior::Copy),
                )
                .unwrap();
                g.add_attribute(
                    EntityRef::Edge(e),
                    Attribute::long(temp_id, 100 + i as i64, Behavior::Temp),
                )
                .unwrap();
                g.add_attribute(
                    EntityRef::Edge(e),
                    Attribute::long(ref_id, 100 + i as i64, Behavior::Reference),
                )
                .unwrap();
            }
            for (i, &v) in order.vertices.iter().enumerate() {
                g.add_attribute(
                    EntityRef::Vertex(v),
                    Attribute::long(tag_id, 200 + i as i64, Behavior::Copy),
                )
                .unwrap();
                g.add_attribute(
                    EntityRef::Vertex(v),
                    Attribute::long(temp_id, 200 + i as i64, Behavior::Temp),
                )
                .unwrap();
                g.add_attribute(
                    EntityRef::Vertex(v),
                    Attribute::long(ref_id, 200 + i as i64, Behavior::Reference),
                )
                .unwrap();
            }
        }

        // Reference: general shell on an identical copy.
        let mut k = Kernel::default();
        k.fixes.linear_sweep_arc_is_cylinder = true;
        let opts = ShellOptions {
            offset: OffsetOptions {
                distance: -wall,
                extend_convex_edges: true,
                merge_results: true,
            },
            create_offset_solid: true,
            merge_sheet_side_walls: true,
        };
        let general = shell_brep_simple(&mut k, &body.lock(), opts, &[open_fid]).unwrap();

        // Prism route through ops::shell + ops::history::recorded.
        let before_routes = routes_taken();
        let hist = recorded(&body, &order, Made::Offset, || {
            shell(&body, &order, &[open_idx], -wall)
        })
        .unwrap();
        assert_eq!(
            routes_taken(),
            before_routes + 1,
            "{label}: expected prism_shell route to be taken"
        );

        let g = body.lock();
        assert_eq!(g.face_list().len(), want_f, "{label}: face count");
        assert_eq!(g.edge_list().len(), want_e, "{label}: edge count");
        assert_eq!(g.vertices().iter().count(), want_v, "{label}: vertex count");

        // Every face, edge, and vertex must carry the exact same copied USER_1+ tag as general.
        assert_eq!(
            g.face_list()
                .iter()
                .filter(|&&f| !tag_entries(&g, EntityRef::Face(f), tag_id).is_empty())
                .count(),
            want_f,
            "{label}: all faces tagged"
        );
        assert_eq!(
            g.face_list()
                .iter()
                .filter(|&&f| {
                    tag_entries(&g, EntityRef::Face(f), ref_id)
                        .iter()
                        .any(|&(_, beh)| beh == Behavior::Reference)
                })
                .count(),
            want_f,
            "{label}: all faces keep Behavior::Reference"
        );
        assert_eq!(
            g.edge_list()
                .iter()
                .filter(|&&e| !tag_entries(&g, EntityRef::Edge(e), tag_id).is_empty())
                .count(),
            want_e,
            "{label}: all edges tagged"
        );
        assert_eq!(
            g.vertices()
                .iter()
                .filter(|&(v, _)| !tag_entries(&g, EntityRef::Vertex(v), tag_id).is_empty())
                .count(),
            want_v,
            "{label}: all vertices tagged"
        );
        assert_eq!(
            edge_tags_by_geom(&k, &g, tag_id),
            edge_tags_by_geom(&k, &general, tag_id),
            "{label}: edge USER_1+ tags must match general shell"
        );
        assert_eq!(
            vert_tags_by_geom(&g, tag_id),
            vert_tags_by_geom(&general, tag_id),
            "{label}: vertex USER_1+ tags must match general shell"
        );
        assert_eq!(
            edge_tags_by_geom(&k, &g, ref_id),
            edge_tags_by_geom(&k, &general, ref_id),
            "{label}: edge Behavior::Reference tags must match general shell"
        );
        assert_eq!(
            vert_tags_by_geom(&g, ref_id),
            vert_tags_by_geom(&general, ref_id),
            "{label}: vertex Behavior::Reference tags must match general shell"
        );

        // Behavior::Temp attributes must never propagate onto inner entities (matches general).
        assert_eq!(
            edge_tags_by_geom(&k, &g, temp_id),
            edge_tags_by_geom(&k, &general, temp_id),
            "{label}: Behavior::Temp edge tags must match general shell"
        );
        assert_eq!(
            vert_tags_by_geom(&g, temp_id),
            vert_tags_by_geom(&general, temp_id),
            "{label}: Behavior::Temp vertex tags must match general shell"
        );

        // ops::history::recorded must report non-empty edge origins on every result edge (both
        // outer and inner/rim), with every source edge appearing twice.
        assert_eq!(hist.edges.len(), want_e, "{label}: history edge count");
        assert!(
            hist.edges.iter().all(|e| !e.is_empty()),
            "{label}: every result edge must carry OPS_HISTORY origin: {:?}",
            hist.edges
        );
    };

    // 1. Box opened at top (z = 20) and at bottom (z = 0).
    check_case(
        "box_top",
        make_box([0.0; 3], [20.0; 3]).unwrap(),
        [10.0, 10.0, 20.0],
        2.0,
        11,
        24,
        16,
    );
    check_case(
        "box_bottom",
        make_box([0.0; 3], [20.0; 3]).unwrap(),
        [10.0, 10.0, 0.0],
        2.0,
        11,
        24,
        16,
    );

    // 2. Rounded-corner prism (8 side faces).
    let (w, d, h, r) = (95.0, 66.0, 24.0, 6.0);
    let v = Vec2::new;
    let arc = |c: Vec2, start: f64| Seg2::Arc {
        center: c,
        radius: r,
        start,
        sweep: PI / 2.0,
    };
    let rounded = Region2 {
        outer: Loop2 {
            segs: vec![
                Seg2::Line {
                    a: v(r, 0.0),
                    b: v(w - r, 0.0),
                },
                arc(v(w - r, r), -PI / 2.0),
                Seg2::Line {
                    a: v(w, r),
                    b: v(w, d - r),
                },
                arc(v(w - r, d - r), 0.0),
                Seg2::Line {
                    a: v(w - r, d),
                    b: v(r, d),
                },
                arc(v(r, d - r), PI / 2.0),
                Seg2::Line {
                    a: v(0.0, d - r),
                    b: v(0.0, r),
                },
                arc(v(r, r), PI),
            ],
        },
        holes: Vec::new(),
    };
    let rounded_body =
        solidcore_ops::prism::extrude_planar_regions(&Plane::XY, &[rounded], 0.0, h).unwrap();
    check_case(
        "rounded_prism",
        rounded_body,
        [w / 2.0, d / 2.0, h],
        2.0,
        19,
        48,
        32,
    );

    // 3. Two-arc cylinder (n = 2): exercises 2-candidate vertical edge / corner disambiguation.
    let two_arc = Region2 {
        outer: Loop2 {
            segs: vec![
                Seg2::Arc {
                    center: v(0.0, 0.0),
                    radius: 10.0,
                    start: 0.0,
                    sweep: PI,
                },
                Seg2::Arc {
                    center: v(0.0, 0.0),
                    radius: 10.0,
                    start: PI,
                    sweep: PI,
                },
            ],
        },
        holes: Vec::new(),
    };
    let cyl_body =
        solidcore_ops::prism::extrude_planar_regions(&Plane::XY, &[two_arc], 0.0, 20.0).unwrap();
    check_case(
        "two_arc_cylinder",
        cyl_body,
        [0.0, 0.0, 20.0],
        2.0,
        7,
        12,
        8,
    );
}
