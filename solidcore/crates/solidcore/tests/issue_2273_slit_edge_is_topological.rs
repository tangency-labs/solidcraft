//! tangency-labs/solidcore#2273 (the fork's tangency-labs/smlib@8d0fbff, in smlib#79): an
//! edge with one face on both sides, its primary edge use and that use's radial partner in
//! the face's two loop uses (the radial pairing running the face's two sides). `SmEdge::
//! IsTopological` read edge uses 0 and 2, in one loop use, as a slit and called the edge
//! removable; `SmBrep::DeleteEdge` reads the primary and its radial, sees two loop uses and
//! merges the face into itself, deleting it with the surface it was to keep, and
//! `SmMerge::BooleanPostProcess` then sets the deleted face's domain (a SIGSEGV in the
//! fork, found by its capi test `middle_edge_of_an_arc_tangent_chain_r0_25`). The fork's
//! blend made that pairing; here it is made directly, by swapping the last two radial list
//! members of the slit that tangency-labs/solidcore#1120's union leaves in a cylinder wall
//! without the union's own clean-up of slits (WR-304).
//! `IsTopological` now reads the pair `DeleteEdge` reads: such an edge is not removable,
//! and the clean-up leaves the body as it was (UB-290). Without the fix `IsTopological`
//! returns true here and `boolean_post_process` fails with `NotFound` partway through
//! `DeleteEdge`.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers
use solidcore::boolean::api_brep::boolean_with_options;
use solidcore::boolean::merge::p1::{boolean_post_process, CleanupRelations};
use solidcore::boolean::merge::MergeOptions;
use solidcore::curve::curve::Curve;
use solidcore::curve::ellipse::Ellipse;
use solidcore::geom::a_object::BooleanOperation;
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::geom::axis2_placement::Axis2Placement;
use solidcore::geom::extent1d::Extent1d;
use solidcore::geom::object::ObjectRef;
use solidcore::math::{Point3, Vec3};
use solidcore::primitive::api_primitives::create_cylinder;
use solidcore::sweep::api_brep::create_linear_sweep;
use solidcore::topology::brep::p1;
use solidcore::topology::brep::p4::{delete_edge, DeleteEnv};
use solidcore::topology::edge;
use solidcore::topology::edgeuse::p1 as eu1;
use solidcore::topology::face::p2::set_uv_domain;
use solidcore::topology::topology::NotifyRecords;
use solidcore::topology::vertex;
use solidcore::{Brep, EdgeId, EntityRef, Kernel};

const R: f64 = 30.0;

/// The r 30 circle about the Z axis in z = 0 over `[start, end]` degrees.
fn half_arc(k: &Kernel, start: f64, end: f64) -> Curve {
    let mut frame = Axis2Placement::default();
    frame
        .set_canonical(
            Point3::ZERO,
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        )
        .unwrap();
    let interval = Extent1d::from_min_max(start, end);
    Curve::from(Ellipse::create_canonical_circle(k, &frame, R, Some(&interval), None).unwrap())
}

/// #1120's body: a cylinder r 30, z -6..0, joined to a disc r 30, z 0..5 extruded from
/// two half arcs, with the line between the disc's halves left in the wall as a slit, as
/// SMLib's union leaves it (the union's own clean-up removes it now, WR-304, so this is the
/// union without its clean-up, then SMLib's clean-up of the intersection edges only).
fn joined(k: &mut Kernel) -> Brep {
    let flange = create_cylinder(k, Point3::new(0.0, 0.0, -6.0), R, 6.0).unwrap();
    let a = half_arc(k, 0.0, 180.0);
    let b = half_arc(k, 180.0, 360.0);
    let disc = create_linear_sweep(
        k,
        &[Some(&a), Some(&b)],
        Vec3::new(0.0, 0.0, 1.0),
        5.0,
        true,
    )
    .unwrap();
    let options = MergeOptions::new(false, false, false, false, false);
    let mut b = boolean_with_options(k, flange, disc, BooleanOperation::Union, options)
        .unwrap()
        .result;
    // SMLib's clean-up of the union removes only the intersection edges (the rims at z = 0
    // between the disc's two wall halves and the flange's wall); the line between the
    // halves is left with the merged wall on both sides. (Their end vertices stay.)
    let at_zero = |b: &Brep, e: EdgeId| {
        let (s, t) = edge::start_end_vertices(b, e).unwrap();
        [s, t]
            .iter()
            .all(|v| vertex::point(b, v.unwrap()).unwrap().z.abs() < 1e-9)
    };
    let rims: Vec<EdgeId> = p1::edges(&b, None)
        .unwrap()
        .into_iter()
        .filter(|&e| at_zero(&b, e))
        .collect();
    assert_eq!(rims.len(), 2, "the two rim arcs at z = 0");
    let mut records = NotifyRecords::new();
    let mut attributes = AttributeStore::default();
    let key = |_: EntityRef| ObjectRef {
        key: ObjectKey(0),
        type_code: 0,
    };
    let mut env = DeleteEnv {
        records: &mut records,
        attributes: &mut attributes,
        key_of: &key,
        context: None,
    };
    // each rim as `boolean_post_process` removes it (`IsTopological`, then `DeleteEdge`
    // keeping that surface, then the merged face's domain)
    b.set_editing_enabled(true);
    for e in rims {
        let topological = edge::is_topological_without_growth(k, &mut b, e).unwrap();
        assert!(topological.is_topological, "the rim is topological");
        let keep = topological.surf_to_keep.unwrap();
        let faces = edge::faces(&b, e, None).unwrap();
        let domain = b
            .face(keep)
            .unwrap()
            .surface
            .as_ref()
            .unwrap()
            .natural_uv_domain_with_nurb(k)
            .unwrap();
        set_uv_domain(&mut b, keep, &domain).unwrap();
        delete_edge(k, &mut b, &mut env, e, Some(keep)).unwrap();
        let keep = if b.face(keep).is_ok() {
            keep
        } else {
            *faces.iter().find(|&&f| f != keep).unwrap()
        };
        set_uv_domain(
            &mut b,
            keep,
            &topological.merged_face_domain.unwrap_or_default(),
        )
        .unwrap();
    }
    b.set_editing_enabled(false);
    b
}

/// The removable edges with one face on both sides: the slits.
fn slits(k: &Kernel, b: &mut Brep) -> Vec<EdgeId> {
    let mut out = Vec::new();
    for e in p1::edges(b, None).unwrap() {
        if edge::faces(b, e, None).unwrap().len() == 1
            && edge::is_topological(k, b, e, 10.0).unwrap().is_topological
        {
            out.push(e);
        }
    }
    out
}

/// The loop use of the edge's primary edge use and of its radial partner.
fn primary_and_radial_loopuses(b: &Brep, e: EdgeId) -> (bool, bool) {
    let primary = eu1::primary_edgeuse(b, e).unwrap().unwrap();
    let radial = eu1::radial(b, primary).unwrap().unwrap();
    let third = edge::edgeuses(b, e, None, None).unwrap()[2];
    let lu = eu1::loopuse(b, primary).unwrap();
    (
        lu == eu1::loopuse(b, radial).unwrap(),
        lu == eu1::loopuse(b, third).unwrap(),
    )
}

/// The pairing the fork's blend left (smlib@8d0fbff): the face's loop use runs the edge
/// twice the same way, so the primary's radial partner is the use in the face's other loop
/// use. Made from a slit `[a, a', b', b]` (`a`, `b` in the loop use `L`, their mates `a'`,
/// `b'` in the other, `b` against the edge): `b` and `b'` exchange their places in the
/// radial list, their orientations and their trim curve, so `b` in `L` runs with the edge
/// as `a` does and `b'` against it: `[a, a', b, b']`.
fn pair_across_the_faces_two_sides(b: &mut Brep, e: EdgeId) {
    let list = edge::edgeuses(b, e, None, None).unwrap();
    let (mate, used) = (list[2], list[3]);
    let (o_mate, o_used) = (
        b.edgeuse(mate).unwrap().orientation,
        b.edgeuse(used).unwrap().orientation,
    );
    let (c_mate, c_used) = (
        b.edgeuse_mut(mate).unwrap().uv_trim_curve.take(),
        b.edgeuse_mut(used).unwrap().uv_trim_curve.take(),
    );
    b.edgeuse_mut(mate).unwrap().orientation = o_used;
    b.edgeuse_mut(mate).unwrap().uv_trim_curve = c_used;
    b.edgeuse_mut(used).unwrap().orientation = o_mate;
    b.edgeuse_mut(used).unwrap().uv_trim_curve = c_mate;
    b.edge_mut(e).unwrap().edgeuses.swap(2, 3);
}

#[test]
fn issue_2273_slit_paired_across_the_faces_two_sides_is_not_removed() {
    let mut k = Kernel::default();
    let mut b = joined(&mut k);
    let slit = slits(&k, &mut b);
    assert_eq!(
        slit.len(),
        1,
        "the union without its clean-up leaves one slit in the wall"
    );
    let e = slit[0];
    // A slit: the primary edge use and its radial in one loop use, the third (the radial's
    // mate) in the other.
    assert_eq!(primary_and_radial_loopuses(&b, e), (true, false));

    // The radial pairing the other way round: the primary's radial partner in the face's
    // other loop use, the third use still in the primary's.
    pair_across_the_faces_two_sides(&mut b, e);
    assert_eq!(primary_and_radial_loopuses(&b, e), (false, true));
    let face = edge::faces(&b, e, None).unwrap()[0];
    let faces = p1::faces(&b, None).unwrap().len();

    assert!(
        !edge::is_topological(&k, &mut b, e, 10.0)
            .unwrap()
            .is_topological,
        "IsTopological reads the pair DeleteEdge reads: not removable"
    );
    b.set_editing_enabled(true);
    boolean_post_process(&mut k, &mut b, &CleanupRelations::default(), true).unwrap();
    assert!(b.face(face).is_ok(), "the wall is not deleted");
    assert!(b.edge(e).is_ok(), "the edge stays");
    assert_eq!(p1::faces(&b, None).unwrap().len(), faces);
}

#[test]
fn issue_2273_slit_in_one_loopuse_is_still_removed() {
    // The same slit, paired as made: `DeleteEdge` splits it off the loop, as before.
    let mut k = Kernel::default();
    let mut b = joined(&mut k);
    let e = slits(&k, &mut b)[0];
    let face = edge::faces(&b, e, None).unwrap()[0];
    b.set_editing_enabled(true);
    boolean_post_process(&mut k, &mut b, &CleanupRelations::default(), true).unwrap();
    assert!(b.face(face).is_ok());
    assert!(b.edge(e).is_err(), "the slit is removed");
}

// tangency-labs/solidcraft#40674: two cylinders of radius 5 stacked at z = 20, the upper
// one's axis 1e-7 beside the lower one's, are one cylinder to the union's clean-up (the upper
// wall is covered within a tenth of the face tolerance, #15418). The merged wall keeps the
// lower surface, whose seam the upper wall's seam edge then lies 1e-7 beside. Its UV trims
// are made on the seam all the same, as for any edge within the tolerance of one, and
// `SmEdge::IsTopological` reads only the trims: it kept the edge as "along a seam", and the
// face's seam test refused the union (`SmFace::Test #36`, "Face Near missing Seam").
// `is_topological_unless_on_seam` keeps such an edge only where its curve lies on the seam:
// this one is a slit to remove, and the lower wall's own seam edge, and an upper seam edge
// that is off the surface but not beside its seam, stay.
const STACK_R: f64 = 5.0;
const STACK_H: f64 = 20.0;

/// The z of the edge's two ends.
fn ends_z(b: &Brep, e: EdgeId) -> [f64; 2] {
    let (s, t) = edge::start_end_vertices(b, e).unwrap();
    [s, t].map(|v| vertex::point(b, v.unwrap()).unwrap().z)
}

/// The two cylinders joined, the upper one's axis at `(x, y)`, with the two walls made one
/// as `boolean_post_process` makes them (`IsTopological` on the rim between them, `DeleteEdge`
/// keeping that surface, then the merged face's domain) and nothing else of its clean-up:
/// the merged body, the lower wall's seam edge and the upper wall's.
fn stacked(k: &mut Kernel, x: f64, y: f64) -> (Brep, EdgeId, EdgeId) {
    let lower = create_cylinder(k, Point3::ZERO, STACK_R, STACK_H).unwrap();
    let upper = create_cylinder(k, Point3::new(x, y, STACK_H), STACK_R, STACK_H).unwrap();
    let options = MergeOptions::new(false, false, false, false, false);
    let mut b = boolean_with_options(k, lower, upper, BooleanOperation::Union, options)
        .unwrap()
        .result;
    let on_rim = |z: [f64; 2]| z.iter().all(|z| (z - STACK_H).abs() < 1e-9);
    let rims: Vec<EdgeId> = p1::edges(&b, None)
        .unwrap()
        .into_iter()
        .filter(|&e| on_rim(ends_z(&b, e)))
        .collect();
    assert_eq!(rims.len(), 1, "one rim between the two walls");
    let rim = rims[0];
    let mut records = NotifyRecords::new();
    let mut attributes = AttributeStore::default();
    let key = |_: EntityRef| ObjectRef {
        key: ObjectKey(0),
        type_code: 0,
    };
    let mut env = DeleteEnv {
        records: &mut records,
        attributes: &mut attributes,
        key_of: &key,
        context: None,
    };
    b.set_editing_enabled(true);
    let topological = edge::is_topological_without_growth(k, &mut b, rim).unwrap();
    assert!(topological.is_topological, "the walls are one cylinder");
    let keep = topological.surf_to_keep.unwrap();
    let faces = edge::faces(&b, rim, None).unwrap();
    let domain = b
        .face(keep)
        .unwrap()
        .surface
        .as_ref()
        .unwrap()
        .natural_uv_domain_with_nurb(k)
        .unwrap();
    set_uv_domain(&mut b, keep, &domain).unwrap();
    delete_edge(k, &mut b, &mut env, rim, Some(keep)).unwrap();
    let keep = if b.face(keep).is_ok() {
        keep
    } else {
        *faces.iter().find(|&&f| f != keep).unwrap()
    };
    set_uv_domain(
        &mut b,
        keep,
        &topological.merged_face_domain.unwrap_or_default(),
    )
    .unwrap();
    // the seam edges run from the rim's height to an end of the stack
    let seam_to = |b: &Brep, z_end: f64| -> EdgeId {
        let found: Vec<EdgeId> = p1::edges(b, None)
            .unwrap()
            .into_iter()
            .filter(|&e| {
                let z = ends_z(b, e);
                z.iter().any(|z| (z - STACK_H).abs() < 1e-9)
                    && z.iter().any(|z| (z - z_end).abs() < 1e-9)
            })
            .collect();
        assert_eq!(found.len(), 1, "one seam edge to z = {z_end}");
        found[0]
    };
    let (lower_seam, upper_seam) = (seam_to(&b, 0.0), seam_to(&b, 2.0 * STACK_H));
    (b, lower_seam, upper_seam)
}

/// The direction of the lower wall's seam from the axis, as (cos, sin).
fn seam_direction(b: &Brep, lower_seam: EdgeId) -> (f64, f64) {
    let (s, _) = edge::start_end_vertices(b, lower_seam).unwrap();
    let p = vertex::point(b, s.unwrap()).unwrap();
    (p.x / STACK_R, p.y / STACK_R)
}

#[test]
fn issue_40674_a_taken_in_seam_beside_the_kept_seam_is_a_slit() {
    let mut k = Kernel::default();
    let (c, s) = {
        let (b, lower_seam, _) = stacked(&mut k, 0.0, 0.0);
        seam_direction(&b, lower_seam)
    };
    // across the seam, to either side of it: the upper seam edge lies `d` beside the kept
    // surface's seam
    for d in [1e-7, -1e-7, 1e-8, -1e-8] {
        let (mut b, lower_seam, upper_seam) = stacked(&mut k, -d * s, d * c);
        assert!(
            edge::is_seam(&k, &mut b, upper_seam).unwrap(),
            "{d:e}: its trims are on the seam's two sides"
        );
        assert!(
            !edge::is_topological_without_growth(&k, &mut b, upper_seam)
                .unwrap()
                .is_topological,
            "{d:e}: IsTopological reads the trims: along a seam"
        );
        let topological = edge::is_topological_unless_on_seam(&k, &mut b, upper_seam).unwrap();
        assert!(
            topological.is_topological,
            "{d:e}: the curve is beside the seam: a slit"
        );
        assert_eq!(
            topological.surf_to_keep,
            Some(edge::faces(&b, upper_seam, None).unwrap()[0])
        );
        assert!(
            !edge::is_topological_unless_on_seam(&k, &mut b, lower_seam)
                .unwrap()
                .is_topological,
            "{d:e}: the kept surface's own seam edge is on its seam"
        );
    }
}

#[test]
fn issue_40674_a_taken_in_seam_on_the_kept_seam_stays() {
    let mut k = Kernel::default();
    let (c, s) = {
        let (mut b, lower_seam, upper_seam) = stacked(&mut k, 0.0, 0.0);
        for e in [lower_seam, upper_seam] {
            assert!(
                !edge::is_topological_unless_on_seam(&k, &mut b, e)
                    .unwrap()
                    .is_topological,
                "the same axis: both seam edges are on the seam"
            );
        }
        seam_direction(&b, lower_seam)
    };
    // along the seam's own direction from the axis: the upper seam edge is 1e-7 off the
    // kept surface, on the line through its seam and the axis, so not beside the seam
    let d = 1e-7;
    let (mut b, _, upper_seam) = stacked(&mut k, d * c, d * s);
    assert!(
        !edge::is_topological_unless_on_seam(&k, &mut b, upper_seam)
            .unwrap()
            .is_topological,
        "off the surface, not beside its seam"
    );
}

/// tangency-labs/solidcraft#40674: a vertex can stand beside the seam its edge's curve runs on, by
/// up to its tolerance: the edge is the seam and stays. Read at the vertex, a piece of a torus's
/// seam was removed and the rest of the seam left open.
#[test]
fn issue_40674_a_seam_whose_vertex_stands_beside_it_stays() {
    let mut k = Kernel::default();
    for end in 0..2 {
        let (mut b, lower_seam, upper_seam) = stacked(&mut k, 0.0, 0.0);
        let (c, s) = seam_direction(&b, lower_seam);
        let (first, last) = edge::start_end_vertices(&b, upper_seam).unwrap();
        let v = [first, last][end].unwrap();
        let beside = vertex::tolerance(&b, v).unwrap() / 2.0;
        assert!(beside > 1e-7, "more than the near miss: {beside:e}");
        b.set_editing_enabled(true);
        let record = b.vertex_mut(v).unwrap();
        record.point += Vec3::new(-s, c, 0.0) * beside;
        assert!(
            !edge::is_topological_unless_on_seam(&k, &mut b, upper_seam)
                .unwrap()
                .is_topological,
            "end {end}: the curve is on the seam"
        );
    }
}

/// The union of the two cylinders before its clean-up, the upper one's axis at `(x, y)`, with
/// the lower wall's seam edge and the upper wall's.
fn stacked_before_clean_up(k: &mut Kernel, x: f64, y: f64) -> (Brep, EdgeId, EdgeId) {
    let lower = create_cylinder(k, Point3::ZERO, STACK_R, STACK_H).unwrap();
    let upper = create_cylinder(k, Point3::new(x, y, STACK_H), STACK_R, STACK_H).unwrap();
    let options = MergeOptions::new(false, false, false, false, false);
    let b = boolean_with_options(k, lower, upper, BooleanOperation::Union, options)
        .unwrap()
        .result;
    let seam_between = |z0: f64, z1: f64| -> EdgeId {
        let found: Vec<EdgeId> = p1::edges(&b, None)
            .unwrap()
            .into_iter()
            .filter(|&e| {
                let z = ends_z(&b, e);
                z.iter().any(|z| (z - z0).abs() < 1e-9) && z.iter().any(|z| (z - z1).abs() < 1e-9)
            })
            .collect();
        assert_eq!(found.len(), 1, "one seam edge from z = {z0} to {z1}");
        found[0]
    };
    let seams = (
        seam_between(0.0, STACK_H),
        seam_between(STACK_H, 2.0 * STACK_H),
    );
    (b, seams.0, seams.1)
}

/// tangency-labs/solidcraft#40674 where the clean-up looks at every edge of the body
/// (`check_all_edges`): the upper wall's seam edge is in the queue from the start, as a seam
/// of its own wall, and is looked at again once the walls are one and it lies beside the kept
/// seam. It goes, the lower one stays, and the cylinder is two caps, one wall, two rims and
/// one seam.
#[test]
fn issue_40674_a_taken_in_seam_queued_from_the_start_is_looked_at_again() {
    let mut k = Kernel::default();
    let (c, s) = {
        let (b, lower_seam, _) = stacked_before_clean_up(&mut k, 0.0, 0.0);
        seam_direction(&b, lower_seam)
    };
    for d in [1e-7, -1e-8] {
        let (mut b, _, upper_seam) = stacked_before_clean_up(&mut k, -d * s, d * c);
        b.set_editing_enabled(true);
        boolean_post_process(&mut k, &mut b, &CleanupRelations::default(), true).unwrap();
        assert!(
            b.edge(upper_seam).is_err(),
            "{d:e}: the upper seam edge is beside the kept seam: removed"
        );
        assert_eq!(p1::faces(&b, None).unwrap().len(), 3, "{d:e}");
        assert_eq!(p1::edges(&b, None).unwrap().len(), 3, "{d:e}");
    }
}

/// tangency-labs/solidcraft#40674: the two bounds of the rim's turn onto the kept seam. The
/// upper cylinder's axis is 1e-7 across the lower one's seam, so its rim starts 1e-7 beside
/// the kept seam, and the clean-up turns the rim until its vertex lies on the seam. It leaves
/// the vertex where it is when that is more than half the vertex's tolerance away (here a
/// tolerance of 1.5e-7), and when the rim ends 1.5e-5 before its circle closes.
#[test]
fn issue_40674_a_rim_is_turned_onto_the_seam_only_whole_and_within_half_its_tolerance() {
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Case {
        Plain,
        TightVertex,
        ShortRim,
    }
    let mut k = Kernel::default();
    let (c, s) = {
        let (b, lower_seam, _) = stacked_before_clean_up(&mut k, 0.0, 0.0);
        seam_direction(&b, lower_seam)
    };
    let d = 1e-7;
    for case in [Case::Plain, Case::TightVertex, Case::ShortRim] {
        let (mut b, _, upper_seam) = stacked_before_clean_up(&mut k, -d * s, d * c);
        let (start, end) = edge::start_end_vertices(&b, upper_seam).unwrap();
        let top = [start, end]
            .into_iter()
            .flatten()
            .find(|&v| (vertex::point(&b, v).unwrap().z - 2.0 * STACK_H).abs() < 1e-9)
            .unwrap();
        let before = vertex::point(&b, top).unwrap();
        // beside the seam line through (5 c, 5 s): the part of the point across it
        let beside = |p: Point3| p.y * c - p.x * s;
        assert!(
            (beside(before) - d).abs() < 1e-12,
            "{case:?}: {}",
            beside(before)
        );
        match case {
            Case::Plain => {}
            Case::TightVertex => vertex::set_tolerance(&mut b, top, 1.5e-7, false, false).unwrap(),
            Case::ShortRim => {
                let rims: Vec<EdgeId> = vertex::edges(&b, top, None)
                    .unwrap()
                    .into_iter()
                    .filter(|&e| edge::is_closed(&b, e).unwrap())
                    .collect();
                assert_eq!(rims.len(), 1, "the top rim");
                let whole = edge::interval(&b, rims[0]).unwrap();
                let short = Extent1d::from_min_max(whole.min(), whole.max() - 1.5e-5);
                edge::set_interval(&mut b, rims[0], &short).unwrap();
            }
        }
        b.set_editing_enabled(true);
        boolean_post_process(&mut k, &mut b, &CleanupRelations::default(), true).unwrap();
        assert!(
            b.edge(upper_seam).is_err(),
            "{case:?}: the upper seam edge is removed"
        );
        let after = vertex::point(&b, top).unwrap();
        if case == Case::Plain {
            assert!(beside(after).abs() < 1e-12, "{case:?}: {}", beside(after));
        } else {
            assert_eq!(after, before, "{case:?}: the vertex stays");
        }
    }
}
