//! Beads along joints as bodies of their own (#15130), on a tee of two plates: the volumes
//! against their closed forms, the parts left as they were, one body per part, the joints'
//! faces, beads meeting at a vertex joined, and the refusals.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use solidcore::surface::procedural_blend::bead::half_circle_bound;
use solidcore_ops::bead::{
    beads, between_angle, inside_corners, legs_and_throat, meet_angle, meet_read, pair_angle,
    weld_among, weld_among_within, weld_body, BeadFace, Between, End, Joint, Meet, OutsideCorner,
    Placed, Run, Size, StopCause,
};
use solidcore_ops::boolean::imprint;
use solidcore_ops::boolean::union_all;
use solidcore_ops::measure::PointClass;
use solidcore_ops::{edge_faces_along, make_box, Body, Error, FitKind};

/// The legs of every case.
const LEG: f64 = 6.0;
/// The tee's length along y, the joints' length.
const LENGTH: f64 = 100.0;

/// A web 10 thick and 50 high standing on a base plate 100 wide and 10 thick, `dx` along x:
/// the inside corners run along y at x = dx + 45 and x = dx + 55, z = 10.
fn tee(dx: f64) -> Body {
    let base = make_box([dx, 0.0, 0.0], [100.0, LENGTH, 10.0]).unwrap();
    let web = make_box([dx + 45.0, 0.0, 10.0], [10.0, LENGTH, 50.0]).unwrap();
    union_all(vec![base, web]).unwrap()
}

/// The native index of the edge of `body` through `p`.
fn edge_at(body: &Body, p: [f64; 3]) -> usize {
    solidcore_ops::pick::edges(body, &[p], 1e-6)
        .unwrap()
        .unwrap()[0]
}

fn joint(body: usize, edge: usize, legs: [f64; 2]) -> Joint {
    Joint::Edge {
        body,
        edge,
        legs,
        faces: None,
    }
}

fn close(got: f64, want: f64) -> bool {
    (got - want).abs() <= 1e-9 * want
}

/// The circular segment between a chord `c` and its arc at height `h` over its middle.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn segment_area(c: f64, h: f64) -> f64 {
    let h = h.abs();
    let r = (c * c / 4.0 + h * h) / (2.0 * h);
    r * r * (c / (2.0 * r)).asin() - (c / 2.0) * (r - h)
}

#[test]
fn a_flat_bead_is_its_triangle_along_the_edge_and_leaves_the_tee() {
    let t = tee(0.0);
    let before = t.to_smb(false).unwrap();
    let e = edge_at(&t, [45.0, 50.0, 10.0]);
    let got = beads(&[&t], &[joint(0, e, [LEG, LEG])], 0.0).unwrap();
    assert_eq!(got.len(), 1);
    let bead = &got[0];
    assert_eq!(bead.counts().unwrap(), [5, 9, 6]);
    bead.check_solid().unwrap();
    let v = bead.volume(1e-12).unwrap();
    assert!(close(v, LEG * LEG / 2.0 * LENGTH), "{v}");
    assert_eq!(t.to_smb(false).unwrap(), before, "the tee changed");
}

#[test]
#[allow(clippy::disallowed_methods)] // the chord's closed form
fn a_convex_bead_adds_its_segment_and_a_concave_one_takes_it() {
    let t = tee(0.0);
    let e = edge_at(&t, [45.0, 50.0, 10.0]);
    let triangle = LEG * LEG / 2.0;
    let segment = segment_area(LEG * 2.0_f64.sqrt(), 1.0);
    for (h, area) in [(1.0, triangle + segment), (-1.0, triangle - segment)] {
        let got = beads(&[&t], &[joint(0, e, [LEG, LEG])], h).unwrap();
        got[0].check_solid().unwrap();
        let v = got[0].volume(1e-12).unwrap();
        assert!(close(v, area * LENGTH), "sagitta {h}: {v}");
    }
}

/// Two beads on one part that do not meet: one body, both beads in it.
#[test]
fn beads_on_one_part_are_one_body() {
    let t = tee(0.0);
    let right = edge_at(&t, [55.0, 50.0, 10.0]);
    let left = edge_at(&t, [45.0, 50.0, 10.0]);
    let got = beads(
        &[&t],
        &[joint(0, right, [LEG, LEG]), joint(0, left, [LEG, LEG])],
        0.0,
    )
    .unwrap();
    assert_eq!(got.len(), 1);
    got[0].check_solid().unwrap();
    let (lo, hi) = got[0].bounds().unwrap();
    assert!(
        close(lo[0], 45.0 - LEG) && close(hi[0], 55.0 + LEG),
        "{lo:?} {hi:?}"
    );
    let v = got[0].volume(1e-12).unwrap();
    assert!(close(v, 2.0 * LEG * LEG / 2.0 * LENGTH), "{v}");
}

#[test]
fn the_first_leg_runs_along_the_first_face_named() {
    let t = tee(0.0);
    let (e, base, web) = left_corner(&t);
    for (faces, reach) in [
        ([base, web], [45.0 - 4.0, 10.0 + 8.0]),
        ([web, base], [45.0 - 8.0, 10.0 + 4.0]),
    ] {
        let j = Joint::Edge {
            body: 0,
            edge: e,
            legs: [4.0, 8.0],
            faces: Some(faces),
        };
        let (lo, hi) = beads(&[&t], &[j], 0.0).unwrap()[0].bounds().unwrap();
        assert!(
            close(lo[0], reach[0]) && close(hi[2], reach[1]),
            "{lo:?} {hi:?}"
        );
    }
}

#[test]
fn one_call_lays_beads_on_two_bodies_and_leaves_both() {
    let (a, b) = (tee(0.0), tee(200.0));
    let before = [a.to_smb(false).unwrap(), b.to_smb(false).unwrap()];
    let ea = edge_at(&a, [45.0, 50.0, 10.0]);
    let eb = edge_at(&b, [255.0, 50.0, 10.0]);
    let got = beads(
        &[&a, &b],
        &[joint(1, eb, [LEG, LEG]), joint(0, ea, [LEG, LEG])],
        0.0,
    )
    .unwrap();
    // one body per part, in the order of the parts
    assert_eq!(got.len(), 2);
    assert!(close(got[0].bounds().unwrap().1[0], 45.0));
    assert!(close(got[1].bounds().unwrap().0[0], 255.0));
    for bead in &got {
        assert!(close(bead.volume(1e-12).unwrap(), LEG * LEG / 2.0 * LENGTH));
    }
    assert_eq!([a.to_smb(false).unwrap(), b.to_smb(false).unwrap()], before);
}

/// The tee's left inside corner, with the faces on it that the base's top and the web's
/// side are there.
fn left_corner(t: &Body) -> (usize, usize, usize) {
    let e = edge_at(t, [45.0, 50.0, 10.0]);
    let faces = edge_faces_along(t, e, [0.0, 0.0, 1.0]).unwrap();
    if faces[0].1 > faces[1].1 {
        (e, faces[0].0, faces[1].0)
    } else {
        (e, faces[1].0, faces[0].0)
    }
}

#[test]
fn a_leg_past_its_face_is_refused_with_the_leg_that_fits_and_its_face() {
    let t = tee(0.0);
    let before = t.to_smb(false).unwrap();
    let (e, base, web) = left_corner(&t);
    // the base reaches 45 from the joint; the web's leg fits
    let along = |legs| Joint::Edge {
        body: 0,
        edge: e,
        legs,
        faces: Some([base, web]),
    };
    let got = beads(&[&t], &[along([60.0, LEG])], 0.0);
    let Err(Error::TooLarge {
        size,
        kind,
        at,
        face: Some(face),
        ..
    }) = got
    else {
        panic!("{got:?}")
    };
    assert_eq!(kind, FitKind::Leg);
    // the kernel halves the leg down until its bracket is 1e-7 (1 + hi) wide, hi its upper end
    // (just past 45, so under 4.7e-6), below the toe's limit, 45 plus the face's tolerance (a
    // toe holds up to it past the face's edge), then takes that tolerance off
    assert!((45.0 - 4.7e-6..=45.0).contains(&size), "{size}");
    assert!(at.is_some());
    // the toe at that leg, on the base's top: the leg along the base is the one to shrink
    assert!(
        close(face[2], 10.0) && (face[0] - (45.0 - size)).abs() < 1e-9,
        "{face:?}"
    );
    assert_eq!(t.to_smb(false).unwrap(), before, "the tee changed");
    beads(&[&t], &[along([size, LEG])], 0.0).unwrap();
}

/// A plate with a block standing on it whose side ends `w` short of the plate's end: the
/// joint's edge, the plate's top, which runs only `w` past it, and the block's side.
fn narrow_top(w: f64) -> (Body, usize, usize, usize) {
    let plate = make_box([0.0, 0.0, 0.0], [100.0, 100.0, 10.0]).unwrap();
    let block = make_box([40.0, 0.0, 10.0], [60.0 - w, 100.0, 10.0]).unwrap();
    let part = union_all(vec![plate, block]).unwrap();
    let e = edge_at(&part, [100.0 - w, 50.0, 10.0]);
    let faces = edge_faces_along(&part, e, [0.0, 0.0, 1.0]).unwrap();
    let (top, side) = if faces[0].1 > faces[1].1 {
        (faces[0].0, faces[1].0)
    } else {
        (faces[1].0, faces[0].0)
    };
    (part, e, top, side)
}

fn along_top(e: usize, top: usize, side: usize, leg: f64) -> Joint {
    Joint::Edge {
        body: 0,
        edge: e,
        legs: [leg, 1.0],
        faces: Some([top, side]),
    }
}

/// A leg of 1e6 along a face that runs only 0.05 past the edge: the halving's bracket shrinks
/// with the leg it finds, not the leg asked, so the fit is the face's 0.05, not 0 (#21560).
#[test]
fn a_leg_far_past_a_narrow_face_is_refused_with_the_leg_that_fits() {
    let (part, e, top, side) = narrow_top(0.05);
    let got = beads(&[&part], &[along_top(e, top, side, 1e6)], 0.0);
    let Err(Error::TooLarge {
        size,
        kind: FitKind::Leg,
        ..
    }) = got
    else {
        panic!("{got:?}")
    };
    // the bracket ends 1e-7 (1 + hi) wide, hi just past 0.05 (so under 1.1e-7), below the
    // toe's limit, 0.05 plus the face's tolerance, which is then taken off
    assert!((0.05 - 1.1e-7..=0.05).contains(&size), "{size}");
    assert_eq!(
        beads(&[&part], &[along_top(e, top, side, size)], 0.0)
            .unwrap()
            .len(),
        1
    );
}

/// A face that runs only 5e-5 past the edge, under eight times the body's tolerance (1e-5):
/// the leg that keeps its toe on it is below the smallest leg the body builds, so no leg
/// fits, whatever the leg asked (#21560).
#[test]
fn a_face_narrower_than_the_body_s_resolution_leaves_no_room() {
    let (part, e, top, side) = narrow_top(5e-5);
    for leg in [1.0, 1e6] {
        let got = beads(&[&part], &[along_top(e, top, side, leg)], 0.0);
        assert!(matches!(got, Err(Error::NoRoom)), "{leg}: {got:?}");
    }
}

#[test]
#[allow(clippy::disallowed_methods)] // the bounds' closed forms
fn a_sagitta_past_its_bound_is_refused_with_the_sagitta_that_builds() {
    let t = tee(0.0);
    let (e, _, _) = left_corner(&t);
    let one = [joint(0, e, [LEG, LEG])];
    // the toes at 45 degrees: convex below (c / 2) tan(67.5), concave below (c / 2) tan(22.5)
    let half = 3.0 * 2.0_f64.sqrt();
    for (h, bound) in [(20.0, half + 6.0), (-5.0, 6.0 - half)] {
        let got = beads(&[&t], &one, h);
        let Err(Error::TooLarge { size, kind, at, .. }) = got else {
            panic!("{h}: {got:?}")
        };
        assert_eq!(kind, FitKind::Sagitta);
        assert!(close(size, bound), "{h}: {size} {bound}");
        assert!(at.is_some(), "{h}");
        let retry = if h < 0.0 { -size } else { size };
        beads(&[&t], &one, retry).unwrap();
    }
}

#[test]
fn each_joint_s_faces_order_its_own_legs_only() {
    // a block on a plate: the plate's top runs along both of the block's opposite foot edges
    let plate = make_box([0.0, 0.0, 0.0], [100.0, 100.0, 10.0]).unwrap();
    let block = make_box([40.0, 40.0, 10.0], [20.0, 20.0, 20.0]).unwrap();
    let part = union_all(vec![plate, block]).unwrap();
    let up = |e| {
        let f = edge_faces_along(&part, e, [0.0, 0.0, 1.0]).unwrap();
        if f[0].1 > f[1].1 {
            (f[0].0, f[1].0)
        } else {
            (f[1].0, f[0].0)
        }
    };
    let (front, back) = (
        edge_at(&part, [50.0, 40.0, 10.0]),
        edge_at(&part, [50.0, 60.0, 10.0]),
    );
    let (top, front_side) = up(front);
    let (back_top, side) = up(back);
    let j = |edge, faces| Joint::Edge {
        body: 0,
        edge,
        legs: [4.0, 8.0],
        faces: Some(faces),
    };
    let got = beads(
        &[&part],
        &[j(front, [top, front_side]), j(back, [side, back_top])],
        0.0,
    )
    .unwrap();
    // front: 4 along the plate, 8 up the block; back: 4 up the block, 8 along the plate (one
    // body: the front reaches y 36 and z 18, the back y 68 and z 14)
    assert_eq!(got.len(), 1);
    let (lo, hi) = got[0].bounds().unwrap();
    assert!(
        close(lo[1], 36.0) && close(hi[1], 68.0) && close(hi[2], 18.0),
        "{lo:?} {hi:?}"
    );
    let v = got[0].volume(1e-12).unwrap();
    assert!(close(v, 2.0 * 4.0 * 8.0 / 2.0 * 20.0), "{v}");
}

#[test]
fn the_kernel_s_refusals_of_its_input_come_through_with_its_reasons() {
    let t = tee(0.0);
    let (e, base, web) = left_corner(&t);
    let right = edge_at(&t, [55.0, 50.0, 10.0]);
    let top = edge_at(&t, [45.0, 50.0, 60.0]);
    // faces not on the joint's edge
    let off = Joint::Edge {
        body: 0,
        edge: right,
        legs: [LEG, LEG],
        faces: Some([web, base]),
    };
    for (joints, want) in [
        (vec![joint(0, e, [LEG, LEG]), joint(0, e, [LEG, LEG])], "each edge is listed once"),
        (vec![joint(0, top, [LEG, LEG])], "a weld bead lies in an inside corner (a concave edge) only, not on an outside or a tangent edge"),
        (vec![off], "a bead's two faces are two different faces of its edge"),
    ] {
        let got = beads(&[&t], &joints, 0.0);
        assert!(matches!(got, Err(Error::Refused { reason, .. }) if reason == want), "{want}: {got:?}");
    }
    let got = beads(&[&t], &[joint(0, e, [1e-9, LEG])], 0.0);
    let Err(Error::BlendFailed {
        class,
        status,
        phrase,
    }) = &got
    else {
        panic!("{got:?}")
    };
    assert_eq!(*class, solidcore::error::ErrorKind::InvalidInput);
    assert_eq!(*status, 1007);
    assert!(
        phrase.contains("is below eight times the body's tolerance"),
        "{phrase}"
    );
}

/// Two joints whose sagitta bounds differ (legs 6 and 6, legs 4 and 8), on one body and on
/// two: the refusal names the smaller of the two fits, whichever joint or body comes first,
/// and a retry at it builds both beads.
#[test]
fn a_sagitta_too_large_for_several_joints_is_refused_with_the_smallest_fit() {
    let (a, b) = (tee(0.0), tee(200.0));
    let (left, _, _) = left_corner(&a);
    let right = edge_at(&a, [55.0, 50.0, 10.0]);
    let other = edge_at(&b, [245.0, 50.0, 10.0]);
    let fit_of = |bodies: &[&Body], joints: &[Joint]| match beads(bodies, joints, 20.0) {
        Err(Error::TooLarge {
            size,
            kind: FitKind::Sagitta,
            ..
        }) => size,
        got => panic!("{got:?}"),
    };
    let wide = fit_of(&[&a], &[joint(0, left, [LEG, LEG])]);
    let narrow = fit_of(&[&a], &[joint(0, right, [4.0, 8.0])]);
    assert!(narrow < wide, "{narrow} {wide}");
    // one body, the wider joint first
    let one = [joint(0, left, [LEG, LEG]), joint(0, right, [4.0, 8.0])];
    assert_eq!(fit_of(&[&a], &one).to_bits(), narrow.to_bits());
    assert_eq!(beads(&[&a], &one, narrow).unwrap().len(), 1);
    // two bodies, the wider body first
    let two = [joint(0, left, [LEG, LEG]), joint(1, other, [4.0, 8.0])];
    assert_eq!(fit_of(&[&a, &b], &two).to_bits(), narrow.to_bits());
    assert_eq!(beads(&[&a, &b], &two, narrow).unwrap().len(), 2);
}

/// Beads meeting at an inside corner are joined there (the kernel's corners, #17916): one
/// body, the part left as it was.
#[test]
fn beads_meeting_at_a_vertex_are_one_body_and_the_part_left() {
    // a block on a plate: its four inside corners meet at its foot's corners
    let plate = make_box([0.0, 0.0, 0.0], [100.0, 100.0, 10.0]).unwrap();
    let block = make_box([40.0, 40.0, 10.0], [20.0, 20.0, 20.0]).unwrap();
    let part = union_all(vec![plate, block]).unwrap();
    let before = part.to_smb(false).unwrap();
    let a = edge_at(&part, [50.0, 40.0, 10.0]);
    let b = edge_at(&part, [40.0, 50.0, 10.0]);
    let got = beads(
        &[&part],
        &[joint(0, a, [LEG, LEG]), joint(0, b, [LEG, LEG])],
        0.0,
    )
    .unwrap();
    assert_eq!(got.len(), 1);
    got[0].check_solid().unwrap();
    let (lo, hi) = got[0].bounds().unwrap();
    assert!(
        close(lo[0], 40.0 - LEG) && close(lo[1], 40.0 - LEG) && close(hi[2], 10.0 + LEG),
        "{lo:?} {hi:?}"
    );
    assert_eq!(part.to_smb(false).unwrap(), before, "the part changed");
}

/// Two flat beads round the outside corner at a block's foot on a plate (T31, Q03): wrapped
/// round it by default, mitred to a sharp point when asked; each the beads along the block's
/// 20 mm sides and, at the corner, the section turned a quarter (Pappus) or carried past it
/// to the plane halfway between the sides (`L^3 / 6` per bead). The part is left as it was.
#[test]
fn beads_round_an_outside_corner_wrap_by_default_and_mitre_when_asked() {
    use solidcore_ops::bead::beads_with;
    let plate = make_box([0.0, 0.0, 0.0], [100.0, 100.0, 10.0]).unwrap();
    let block = make_box([40.0, 40.0, 10.0], [20.0, 20.0, 20.0]).unwrap();
    let part = union_all(vec![plate, block]).unwrap();
    let before = part.to_smb(false).unwrap();
    let joints = [
        joint(0, edge_at(&part, [50.0, 40.0, 10.0]), [LEG, LEG]),
        joint(0, edge_at(&part, [40.0, 50.0, 10.0]), [LEG, LEG]),
    ];
    let along = 2.0 * LEG * LEG / 2.0 * 20.0;
    let wrapped = along + LEG * LEG / 2.0 * (LEG / 3.0) * std::f64::consts::FRAC_PI_2;
    let mitred = along + LEG * LEG * LEG / 3.0;
    for (got, want) in [
        (beads(&[&part], &joints, 0.0), wrapped),
        (
            beads_with(&[&part], &joints, 0.0, OutsideCorner::Mitre),
            mitred,
        ),
    ] {
        let got = got.unwrap();
        assert_eq!(got.len(), 1);
        got[0].check_solid().unwrap();
        let v = got[0].volume(1e-12).unwrap();
        assert!(close(v, want), "{v} {want}");
    }
    assert_eq!(part.to_smb(false).unwrap(), before, "the part changed");
}

/// A bar 20 square and 20 high on a plate, two parts, its upright edge at `x = y = 40` rounded to
/// `r` (0: sharp); the joints along its sides at `y = 40` and `x = 40`, from that corner on, at
/// `beads`' sizes (the first leg on the plate) and faces, and the face of the round.
#[allow(clippy::type_complexity)]
fn round_a_bar(
    r: f64,
    beads: [(Size, BeadFace); 2],
) -> (
    [(Body, solidcore_ops::Order); 2],
    [(Placed, BeadFace); 2],
    Option<[usize; 2]>,
) {
    let bar = make_box([40.0, 40.0, 10.0], [20.0, 20.0, 20.0]).unwrap();
    if r > 0.0 {
        let e = edge_at(&bar, [40.0, 40.0, 20.0]);
        solidcore_ops::blend(
            &bar,
            solidcore_ops::Blend::Round,
            &[e],
            &[r],
            &[],
            solidcore_ops::Corners::Filled,
        )
        .unwrap();
    }
    let plate = make_box([0.0; 3], [100.0, 100.0, 10.0]).unwrap();
    let (top, plate_order) = record_face_at(&plate, [10.0, 10.0, 10.0]);
    let (wall_a, bar_order) = record_face_at(&bar, [55.0, 40.0, 20.0]);
    let (wall_b, _) = record_face_at(&bar, [40.0, 55.0, 20.0]);
    let round = (r > 0.0).then(|| {
        let d = 40.0 + r - r * std::f64::consts::FRAC_1_SQRT_2;
        [0, record_face_at(&bar, [d, d, 20.0]).0]
    });
    let from = 40.0 + r;
    let [(size_a, face_a), (size_b, face_b)] = beads;
    let joint = |wall, line, size| {
        Placed::Between(Between {
            parts: [1, 0],
            faces: [top, wall],
            line,
            size,
        })
    };
    let a = joint(wall_a, [[from, 40.0, 10.0], [60.0, 40.0, 10.0]], size_a);
    let b = joint(wall_b, [[40.0, from, 10.0], [40.0, 60.0, 10.0]], size_b);
    (
        [(bar, bar_order), (plate, plate_order)],
        [(a, face_a), (b, face_b)],
        round,
    )
}

/// The piece round the corner between two separate beads of different size, at a sharp edge and
/// round one of radius 4 (his answer of 24 Dec on w591): throats 5 and 3 flat, unequal legs that
/// cross over (8 on the plate and 4 up, 3 and 5), a convex face beside a concave one and beside a
/// flat one, and equal legs 6 round the radius, the section's revolve (Pappus: `pi / 2 * 18 * (4 +
/// 2)`). The other volumes are the written-out faces' (`z` over the plate, and apart from it the
/// divergence theorem; both agree to 1e-9), integrated outside this code. One of another order is
/// the same body. It is one sound body with its two beads: their volumes add up, nothing shared.
#[test]
fn a_corner_piece_grows_from_one_bead_s_size_to_the_other_s() {
    use solidcore_ops::bead::corner_between;
    let flat = BeadFace::Arc(0.0);
    let throats = [(Size::Throat(5.0), flat), (Size::Throat(3.0), flat)];
    let crossing = [
        (Size::Legs([8.0, 4.0]), flat),
        (Size::Legs([3.0, 5.0]), flat),
    ];
    let bent = [
        (Size::Legs([7.0; 2]), BeadFace::Arc(0.7)),
        (Size::Legs([4.0; 2]), BeadFace::Arc(-0.3)),
    ];
    let to_flat = [bent[0], (Size::Legs([4.0; 2]), flat)];
    let same = [(Size::Legs([LEG; 2]), flat); 2];
    let revolve = std::f64::consts::FRAC_PI_2 * 18.0 * 6.0;
    for (name, r, sizes, want) in [
        ("throats 5 and 3", 0.0, throats, 47.657_741_008),
        ("throats 5 and 3, round", 4.0, throats, 150.471_891_230),
        ("crossing legs", 0.0, crossing, 32.971_511_988),
        ("crossing legs, round", 4.0, crossing, 109.298_939_348),
        ("convex to concave", 0.0, bent, 48.449_372_312),
        ("convex to concave, round", 4.0, bent, 154.232_760_035),
        ("convex to flat, round", 4.0, to_flat, 162.293_507_634),
        ("the same, round", 4.0, same, revolve),
    ] {
        let near = |got: f64, want: f64| (got - want).abs() <= 1e-7 * want;
        let (parts, beads, round) = round_a_bar(r, sizes);
        let parts = [(&parts[0].0, &parts[0].1), (&parts[1].0, &parts[1].1)];
        let before = [
            parts[0].0.to_smb(false).unwrap(),
            parts[1].0.to_smb(false).unwrap(),
        ];
        let piece =
            corner_between(&parts, beads, round).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        piece
            .check_solid()
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let v = piece.volume(1e-10).unwrap();
        assert!(near(v, want), "{name}: {v} {want}");
        let turned = corner_between(&parts, [beads[1], beads[0]], round).unwrap();
        let back = turned.volume(1e-10).unwrap();
        assert!(near(back, want), "{name}, the other way: {back} {want}");
        let after = [
            parts[0].0.to_smb(false).unwrap(),
            parts[1].0.to_smb(false).unwrap(),
        ];
        assert_eq!(after, before, "{name}: a part changed");

        let mut all = vec![piece];
        let mut sum = want;
        for (joint, face) in beads {
            let bead = weld_among(&parts, &[joint], face, &[], [End::Square; 2]).unwrap();
            sum += bead.volume(1e-10).unwrap();
            all.push(bead);
        }
        let all = union_all(all).unwrap_or_else(|e| panic!("{name}, united: {e:?}"));
        all.check_solid()
            .unwrap_or_else(|e| panic!("{name}, united: {e:?}"));
        assert_eq!(all.solid_count().unwrap(), 1, "{name}: not joined");
        let v = all.volume(1e-10).unwrap();
        assert!((v - sum).abs() <= 1e-6 * sum, "{name}, united: {v} {sum}");
    }
}

/// Where the corner piece runs: throats 5 and 3 flat, the throat at 45 degrees round the corner is
/// 3.86 at the sharp edge and 3.92 round the radius of 4 (from the written-out face), so 3.7 is
/// inside and 4.1 outside; and at a sharp edge it is the corner one weld of both sizes builds.
#[test]
fn a_corner_piece_s_throat_lies_between_the_two_beads_throats() {
    use solidcore_ops::bead::corner_between;
    let flat = BeadFace::Arc(0.0);
    let sizes = [(Size::Throat(5.0), flat), (Size::Throat(3.0), flat)];
    let c = std::f64::consts::FRAC_1_SQRT_2;
    for r in [0.0, 4.0] {
        let (parts, beads, round) = round_a_bar(r, sizes);
        let parts = [(&parts[0].0, &parts[0].1), (&parts[1].0, &parts[1].1)];
        let piece = corner_between(&parts, beads, round).unwrap();
        // `a` along the bisector of the section at 45 degrees, from the edge's foot
        let at = |a: f64| {
            let d = 40.0 + r - (r + a * c) * c;
            [d, d, 10.0 + a * c]
        };
        let got: Vec<PointClass> = piece
            .classify_points(&[at(3.7), at(4.1)])
            .unwrap()
            .into_iter()
            .map(Result::unwrap)
            .collect();
        assert_eq!(got, [PointClass::Inside, PointClass::Outside], "r {r}");
        if r == 0.0 {
            let joints = beads.map(|(joint, _)| joint);
            let whole = weld_among(&parts, &joints, flat, &[], [End::Square; 2]).unwrap();
            // the beads: `a^2` a mm (legs `a sqrt 2` at 90 degrees) along 20 each
            let want = 20.0 * (25.0 + 9.0) + piece.volume(1e-10).unwrap();
            let v = whole.volume(1e-10).unwrap();
            assert!((v - want).abs() <= 1e-7 * want, "{v} {want}");
        }
    }
}

/// What the corner piece refuses, each with an error to tell by: beads with no common corner (the
/// rounded bar's round not named), a `round` that is no cylinder, a face index past the record, a
/// concave face deep enough to cut into the plate (3 over a chord of `5 sqrt 2 * sqrt 2 = 10`; the
/// bound at toes of 45 degrees is `5 tan(22.5) = 2.07`), and two halves beside an arc. Two halves
/// beside a flat face build.
#[test]
fn a_corner_piece_not_built_is_refused_by_its_reason() {
    use solidcore_ops::bead::corner_between;
    let flat = BeadFace::Arc(0.0);
    let legs = Size::Legs([5.0 * std::f64::consts::SQRT_2; 2]);
    let build = |r: f64, faces: [BeadFace; 2], named: Option<Option<[usize; 2]>>| {
        let (parts, beads, round) = round_a_bar(r, faces.map(|face| (legs, face)));
        let parts = [(&parts[0].0, &parts[0].1), (&parts[1].0, &parts[1].1)];
        corner_between(&parts, beads, named.unwrap_or(round))
    };
    let halves = BeadFace::Halves([0.4, -0.2]);
    for (name, got) in [
        ("the round not named", build(4.0, [flat; 2], Some(None))),
        ("a flat round", build(0.0, [flat; 2], Some(Some([1, 0])))),
    ] {
        assert!(matches!(got, Err(Error::Refused { .. })), "{name}: {got:?}");
    }
    let past = build(4.0, [flat; 2], Some(Some([0, 99])));
    assert!(matches!(past, Err(Error::Argument)), "{past:?}");
    for (name, faces) in [
        ("too deep", [BeadFace::Arc(-3.0), flat]),
        ("two halves beside an arc", [halves, BeadFace::Arc(0.5)]),
    ] {
        for r in [0.0, 4.0] {
            let got = build(r, faces, None);
            assert!(
                matches!(got, Err(Error::BlendFailed { .. })),
                "{name}, r {r}: {got:?}"
            );
        }
    }
    let piece = build(4.0, [halves, flat], None).unwrap();
    piece.check_solid().unwrap();
}

/// All round a block's foot on a plate with one corner picked to mitre (pg2 W2): that corner
/// mitred (`L^3 / 3`), the other three wrapped (the section turned a quarter, Pappus), and the
/// four corners read back, each one where a mitre builds; every toe is proved on its face.
#[test]
fn single_outside_corners_meet_as_asked_and_read_back() {
    use solidcore_ops::bead::{weld_body_within, OutsideCorners};
    let plate = make_box([0.0, 0.0, 0.0], [100.0, 100.0, 10.0]).unwrap();
    let block = make_box([40.0, 40.0, 10.0], [20.0, 20.0, 20.0]).unwrap();
    let part = union_all(vec![plate, block]).unwrap();
    let feet = [
        [50.0, 40.0, 10.0],
        [60.0, 50.0, 10.0],
        [50.0, 60.0, 10.0],
        [40.0, 50.0, 10.0],
    ];
    let order = record_edge_at(&part, feet[0]).1;
    let runs: Vec<Run> = feet
        .iter()
        .map(|&p| Run {
            edge: record_edge_at(&part, p).0,
            faces: None,
            size: Size::Legs([LEG, LEG]),
        })
        .collect();
    let picked = [60.0, 60.0, 10.0];
    let corner = OutsideCorners {
        all: OutsideCorner::Wrap,
        at: vec![(picked, OutsideCorner::Mitre)],
        read: true,
    };
    let (bead, reads, toes) = weld_body_within(
        &part,
        &order,
        &runs,
        0.0,
        &[],
        &[],
        [End::Square; 2],
        corner,
    )
    .unwrap();
    bead.check_solid().unwrap();
    let wrap = LEG * LEG / 2.0 * (LEG / 3.0) * std::f64::consts::FRAC_PI_2;
    let want = 4.0 * LEG * LEG / 2.0 * 20.0 + 3.0 * wrap + LEG * LEG * LEG / 3.0;
    let v = bead.volume(1e-12).unwrap();
    assert!(close(v, want), "{v} {want}");
    assert!(toes.is_empty(), "{toes:?}");
    assert_eq!(reads.len(), 4, "{reads:?}");
    assert!(reads.iter().all(|r| r.mitre_builds), "{reads:?}");
    let mitred: Vec<_> = reads.iter().filter(|r| r.mitred).collect();
    assert!(
        mitred.len() == 1 && mitred[0].at.iter().zip(picked).all(|(a, b)| close(*a, b)),
        "{reads:?}"
    );
}

/// A wall 10 thick on a base of one part, welded on both sides: legs of 5 on the one, legs of 35
/// on the other, whose toe on the base runs over a notch 1 mm wide 30 mm from the joint, between
/// the stations the toes are read at (every 3.125 mm along the 100 mm joint). Both beads are built
/// whole, (5 x 5 + 35 x 35) / 2 along 100 mm = 62500 mm3, and the second joint asked is told with a
/// point of the notch, by [`weld_body_within`] and by [`weld_among_within`] alike; the first is
/// not.
#[test]
fn a_toe_not_proved_on_its_face_is_built_and_told_by_its_joint() {
    use solidcore_ops::bead::weld_body_within;
    use solidcore_ops::boolean::{boolean, BooleanOp};
    let base = make_box([-50.0, 0.0, 0.0], [110.0, LENGTH, 10.0]).unwrap();
    let wall = make_box([0.0, 0.0, 10.0], [10.0, LENGTH, 40.0]).unwrap();
    let notch = make_box([40.0, 51.0, -1.0], [21.0, 1.0, 12.0]).unwrap();
    let part = union_all(vec![base, wall]).unwrap();
    let part = boolean(part, notch, BooleanOp::Subtract).unwrap().unwrap();
    let order = record_edge_at(&part, [0.0, 50.0, 10.0]).1;
    let run = |x: f64, leg: f64| Run {
        edge: record_edge_at(&part, [x, 50.0, 10.0]).0,
        faces: None,
        size: Size::Legs([leg; 2]),
    };
    let runs = [run(0.0, 5.0), run(10.0, 35.0)];
    let (ends, wrap) = ([End::Square; 2], OutsideCorner::Wrap);
    let (one, _, of_one) =
        weld_body_within(&part, &order, &runs, 0.0, &[], &[], ends, wrap).unwrap();
    let placed = runs.map(|run| Placed::Run { part: 0, run });
    let (among, .., of_among) =
        weld_among_within(&[(&part, &order)], &placed, 0.0, &[], ends, &[], wrap).unwrap();
    for (bead, toes) in [(one, of_one), (among, of_among)] {
        let v = bead.volume(1e-9).unwrap();
        assert!((v - 62_500.0).abs() <= 1e-5 * 62_500.0, "{v}");
        assert_eq!(toes.len(), 1, "{toes:?}");
        let ([x, y, z], tol) = (toes[0].at.unwrap(), 1e-6);
        assert_eq!(toes[0].joint, 1, "{toes:?}");
        assert!(
            (40.0 - tol..=45.0).contains(&x)
                && (51.0 - tol..=52.0 + tol).contains(&y)
                && (z - 10.0).abs() < tol,
            "{toes:?}"
        );
    }
}

/// A bead's toe over a notch on a body read from a record, as every body of the app is: its lines are
/// unbounded there, and the toe's proof stopped at its limit beside the notch. The wall's left foot at
/// x = 45, a notch 1 mm wide from the base's edge to x = 15, 30 mm from the joint, legs of 35: the toe
/// lies at x = 10, over the notch. Once the notch lies between two of the stations the toe is read at
/// (every 3.125 mm along the 100 mm joint: 50 and 53.125), once over the one at 50. The bead is built
/// whole, 35 x 35 / 2 along 100 mm = 61250 mm3, and told once, with a point of the notch's rim.
#[test]
fn a_toe_over_a_notch_of_a_body_from_a_record_is_told_once_with_its_place() {
    use solidcore_ops::bead::weld_body_within;
    use solidcore_ops::boolean::{boolean, BooleanOp};
    for from in [51.0, 49.5] {
        let base = make_box([0.0, 0.0, 0.0], [100.0, LENGTH, 10.0]).unwrap();
        let wall = make_box([45.0, 0.0, 10.0], [10.0, LENGTH, 50.0]).unwrap();
        let notch = make_box([-1.0, from, -1.0], [16.0, 1.0, 12.0]).unwrap();
        let made = union_all(vec![base, wall]).unwrap();
        let made = boolean(made, notch, BooleanOp::Subtract).unwrap().unwrap();
        let (record, _) = made.to_record().unwrap();
        let (part, _) = Body::from_record(&record, true).unwrap();
        let (edge, order) = record_edge_at(&part, [45.0, 60.0, 10.0]);
        let run = Run {
            edge,
            faces: None,
            size: Size::Legs([35.0; 2]),
        };
        let (ends, wrap) = ([End::Square; 2], OutsideCorner::Wrap);
        let (bead, _, toes) =
            weld_body_within(&part, &order, &[run], 0.0, &[], &[], ends, wrap).unwrap();
        let v = bead.volume(1e-9).unwrap();
        assert!(
            (v - 61_250.0).abs() <= 1e-5 * 61_250.0,
            "a notch at {from}: {v}"
        );
        assert_eq!(toes.len(), 1, "a notch at {from}: {toes:?}");
        let ([x, y, z], tol) = (toes[0].at.unwrap(), 1e-6);
        assert!(
            (10.0..=15.0 + tol).contains(&x)
                && (from - tol..=from + 1.0 + tol).contains(&y)
                && (z - 10.0).abs() < tol,
            "a notch at {from}: {toes:?}"
        );
    }
}

#[test]
fn bad_arguments_are_refused() {
    let t = tee(0.0);
    let e = edge_at(&t, [45.0, 50.0, 10.0]);
    let ok = joint(0, e, [LEG, LEG]);
    for (bodies, joints, h) in [
        (vec![&t], vec![], 0.0),
        (vec![&t], vec![ok], f64::NAN),
        (vec![&t, &t], vec![ok], 0.0),
        (vec![&t], vec![joint(1, e, [LEG, LEG])], 0.0),
        (vec![&t], vec![joint(0, e, [0.0, LEG])], 0.0),
        (vec![&t], vec![joint(0, e, [LEG, f64::INFINITY])], 0.0),
        (vec![&t], vec![joint(0, usize::MAX, [LEG, LEG])], 0.0),
        (
            vec![&t],
            vec![Joint::Edge {
                body: 0,
                edge: e,
                legs: [LEG, LEG],
                faces: Some([usize::MAX, 0]),
            }],
            0.0,
        ),
    ] {
        let got = beads(&bodies, &joints, h);
        assert!(matches!(got, Err(Error::Argument)), "{got:?}");
    }
}

/// The record index of the edge of `body`'s record through `p`, and the record's order.
fn record_edge_at(body: &Body, p: [f64; 3]) -> (usize, solidcore_ops::Order) {
    let (record, order) = body.to_record().unwrap();
    let e = (0..record.edges.len())
        .find(|&e| solidcore_ops::pick::stored_edge(&record, e, p).unwrap())
        .unwrap();
    (e, order)
}

/// One weld's beads as one body ([`weld_body`]), by record indices: a throat gives the legs of
/// its angle (here 90 degrees: `a sqrt 2`), spans lay their share of the edge, shaped ends take
/// from the spans' ends, and the tee is left as it was whatever is built or refused. The tee's
/// corner is its one inside corner, at 90 degrees.
#[test]
fn one_weld_s_beads_are_one_body_sized_by_legs_or_throat_along_spans() {
    let t = tee(0.0);
    // the record names the edges and faces; making it gives the union's edge uses the uv curves
    // it left out (as every body SolidCraft holds already has), so the bytes are read after it
    let (e, order) = record_edge_at(&t, [45.0, 50.0, 10.0]);
    let before = t.to_smb(false).unwrap();
    let corners = inside_corners(&t, &order, e).unwrap();
    assert_eq!(corners.len(), 1, "{corners:?}");
    let angle = pair_angle(&t, &order, e, None).unwrap();
    assert!(
        (angle - std::f64::consts::FRAC_PI_2).abs() < 1e-12,
        "{angle}"
    );
    let triangle = LEG * LEG / 2.0;
    let run = |size| Run {
        edge: e,
        faces: None,
        size,
    };
    let square = [End::Square; 2];
    for size in [
        Size::Legs([LEG, LEG]),
        Size::Throat(LEG / std::f64::consts::SQRT_2),
    ] {
        let bead = weld_body(&t, &order, &[run(size)], 0.0, &[], square).unwrap();
        bead.check_solid().unwrap();
        let v = bead.volume(1e-12).unwrap();
        assert!(close(v, triangle * LENGTH), "{size:?}: {v}");
    }
    let spans = [[0.1, 0.4], [0.6, 0.9]];
    let bead = weld_body(
        &t,
        &order,
        &[run(Size::Legs([LEG, LEG]))],
        0.0,
        &spans,
        square,
    )
    .unwrap();
    let v = bead.volume(1e-12).unwrap();
    assert!(close(v, triangle * LENGTH * 0.6), "spans: {v}");
    for ends in [[End::Taper; 2], [End::Round; 2]] {
        let shaped = weld_body(
            &t,
            &order,
            &[run(Size::Legs([LEG, LEG]))],
            1.0,
            &spans,
            ends,
        )
        .unwrap();
        shaped.check_solid().unwrap();
        let v = shaped.volume(1e-12).unwrap();
        assert!(v > 0.0, "{ends:?}");
        // the end zones' faces are sampled, not proved: listed, and no proof is made
        let unchecked = shaped.unchecked_faces().unwrap();
        assert_eq!(unchecked.len(), 4, "{ends:?}: two spans' two ends");
        let proofs = shaped.prove_unchecked(None).unwrap();
        assert!(
            proofs
                .iter()
                .all(|(_, p)| *p == solidcore_ops::blend_definition::FaceProof::NotProved),
            "{ends:?}: {proofs:?}"
        );
        // and the bead still unites with the tee: their volumes add up
        let tee_volume = t.volume(1e-12).unwrap();
        let joined = union_all(vec![t.copy().unwrap(), shaped]).unwrap();
        joined.check_solid().unwrap();
        let both = joined.volume(1e-9).unwrap();
        assert!(
            (both - (tee_volume + v)).abs() <= 1e-6 * both,
            "{ends:?}: {both} against {}",
            tee_volume + v
        );
    }
    for (runs, sagitta, spans) in [
        (vec![], 0.0, vec![]),
        (vec![run(Size::Throat(f64::NAN))], 0.0, vec![]),
        (vec![run(Size::Legs([LEG, 0.0]))], 0.0, vec![]),
        (
            vec![Run {
                edge: usize::MAX,
                faces: None,
                size: Size::Legs([LEG, LEG]),
            }],
            0.0,
            vec![],
        ),
        (vec![run(Size::Legs([LEG, LEG]))], f64::INFINITY, vec![]),
        (
            vec![run(Size::Legs([LEG, LEG]))],
            0.0,
            vec![[0.5, f64::NAN]],
        ),
    ] {
        assert!(
            matches!(
                weld_body(&t, &order, &runs, sagitta, &spans, square),
                Err(Error::Argument)
            ),
            "{runs:?} {sagitta} {spans:?}"
        );
    }
    assert_eq!(t.to_smb(false).unwrap(), before, "the tee changed");
}

/// A weld follows its part: the tee turned by 37 degrees about z and about x (and that turn
/// about (1, 2, 3) shifted too), each read back from its record as SolidCraft holds a moved
/// part, takes the bead it takes in place. Read back, the joint's ends sit off their faces by
/// the turn's rounding (nanometres), past the rounding the feet are otherwise solved to; the
/// feet are solved to that gap there.
#[test]
fn a_bead_on_a_turned_tee_is_the_bead_in_place() {
    // the turns by 37 degrees about z, about x and about (1, 2, 3), as numbers (rows the images
    // of x, y and z): written out, so the test turns the part by exactly these
    let about_z = [
        [0.7986355100472928, 0.6018150231520483, 0.0],
        [-0.6018150231520483, 0.7986355100472928, 0.0],
        [0.0, 0.0, 1.0],
    ];
    let about_x = [
        [1.0, 0.0, 0.0],
        [0.0, 0.7986355100472928, 0.6018150231520483],
        [0.0, -0.6018150231520483, 0.7986355100472928],
    ];
    let about_123 = [
        [0.8130186879010576, 0.5112918471750422, -0.2785341274170473],
        [-0.45375913575998295, 0.856168221462352, 0.24714089761175967],
        [0.36483319453963614, -0.07454276336658207, 0.928084110731176],
    ];
    let triangle = LEG * LEG / 2.0;
    for (name, a, shift) in [
        ("z", about_z, [0.0; 3]),
        ("x", about_x, [0.0; 3]),
        ("(1, 2, 3)", about_123, [10.0, -20.0, 5.0]),
    ] {
        let t = tee(0.0);
        let row = |i: usize| [a[i][0], a[i][1], a[i][2], 0.0];
        t.transform(&[row(0), row(1), row(2), [shift[0], shift[1], shift[2], 1.0]])
            .unwrap();
        let (record, _) = t.to_record().unwrap();
        let (moved, _) = Body::from_record(&record, false).unwrap();
        let p = [45.0, 50.0, 10.0];
        let q: [f64; 3] =
            std::array::from_fn(|j| p[0] * a[0][j] + p[1] * a[1][j] + p[2] * a[2][j] + shift[j]);
        let (e, order) = record_edge_at(&moved, q);
        let run = Run {
            edge: e,
            faces: None,
            size: Size::Legs([LEG, LEG]),
        };
        let bead = weld_body(&moved, &order, &[run], 0.0, &[], [End::Square; 2])
            .unwrap_or_else(|err| panic!("{name}: {err:?}"));
        bead.check_solid().unwrap();
        // a foot at the joint's end is taken at its face's edge, within twice the end's gap
        // (nanometres) of the solved foot, so the volume is the one in place to the bead's area
        // (about 2000 mm^2) times that: 1e-5 mm^3 holds a gap up to 2.5 nm
        let v = bead.volume(1e-12).unwrap();
        assert!((v - triangle * LENGTH).abs() <= 1e-5, "{name}: {v}");
        // a leg past the base's 45 mm is still refused on the turned part, with a leg that fits:
        // only a foot past its face's edge by the edge's own rounding is taken at that edge
        let long = Run {
            edge: e,
            faces: None,
            size: Size::Legs([60.0, 60.0]),
        };
        match weld_body(&moved, &order, &[long], 0.0, &[], [End::Square; 2]) {
            Err(Error::TooLarge { size, .. }) => {
                assert!(size > 0.0 && size < 60.0, "{name}: fits at {size}");
            }
            other => panic!("{name}: a leg of 60 gave {:?}", other.map(|_| "a bead")),
        }
    }
}

/// The record index of the face of `body`'s record through `p`, and the record's order.
fn record_face_at(body: &Body, p: [f64; 3]) -> (usize, solidcore_ops::Order) {
    let (record, order) = body.to_record().unwrap();
    let f = (0..record.faces.len())
        .find(|&f| solidcore_ops::pick::stored_face(&record, f, p).unwrap())
        .unwrap();
    (f, order)
}

/// One weld between two separate parts ([`weld_among`], T289): a web standing on a base, the
/// web's side and the base's top welded along the line where they meet, in place and with both
/// parts turned by 37 degrees about z, about x and about (1, 2, 3) (and moved), each read back
/// from its record as a saved document holds it (T216). The bead is the triangle along the
/// joint, the faces meet at 90 degrees, a throat gives the legs of that angle, and neither part
/// changes, built or refused; a line off the faces is refused.
#[test]
fn a_weld_between_two_parts_turned_and_read_back_is_the_weld_in_place() {
    // as numbers (rows the images of x, y and z), as `a_bead_on_a_turned_tee_is_the_bead_in_place`
    let none = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let about_z = [
        [0.7986355100472928, 0.6018150231520483, 0.0],
        [-0.6018150231520483, 0.7986355100472928, 0.0],
        [0.0, 0.0, 1.0],
    ];
    let about_x = [
        [1.0, 0.0, 0.0],
        [0.0, 0.7986355100472928, 0.6018150231520483],
        [0.0, -0.6018150231520483, 0.7986355100472928],
    ];
    let about_123 = [
        [0.8130186879010576, 0.5112918471750422, -0.2785341274170473],
        [-0.45375913575998295, 0.856168221462352, 0.24714089761175967],
        [0.36483319453963614, -0.07454276336658207, 0.928084110731176],
    ];
    let triangle = LEG * LEG / 2.0;
    for (name, a, shift) in [
        ("in place", none, [0.0; 3]),
        ("z", about_z, [0.0; 3]),
        ("x", about_x, [0.0; 3]),
        ("(1, 2, 3)", about_123, [10.0, -20.0, 5.0]),
    ] {
        let moved = |b: Body| {
            let row = |i: usize| [a[i][0], a[i][1], a[i][2], 0.0];
            b.transform(&[row(0), row(1), row(2), [shift[0], shift[1], shift[2], 1.0]])
                .unwrap();
            let (record, _) = b.to_record().unwrap();
            Body::from_record(&record, false).unwrap().0
        };
        let at = |p: [f64; 3]| -> [f64; 3] {
            std::array::from_fn(|j| p[0] * a[0][j] + p[1] * a[1][j] + p[2] * a[2][j] + shift[j])
        };
        let web = moved(make_box([45.0, 0.0, 10.0], [10.0, LENGTH, 50.0]).unwrap());
        let base = moved(make_box([0.0; 3], [100.0, LENGTH, 10.0]).unwrap());
        let before = [web.to_smb(false).unwrap(), base.to_smb(false).unwrap()];
        let (side, web_order) = record_face_at(&web, at([45.0, 50.0, 35.0]));
        let (top, base_order) = record_face_at(&base, at([30.0, 50.0, 10.0]));
        let parts = [(&web, &web_order), (&base, &base_order)];
        let between = |line: [[f64; 3]; 2], size: Size| Between {
            parts: [0, 1],
            faces: [side, top],
            line,
            size,
        };
        let joint = [at([45.0, 0.0, 10.0]), at([45.0, LENGTH, 10.0])];
        let legs = between(joint, Size::Legs([LEG, LEG]));
        let angle = between_angle(&parts, &legs).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert!(
            (angle - std::f64::consts::FRAC_PI_2).abs() <= 1e-9,
            "{name}: {angle}"
        );
        for size in [
            Size::Legs([LEG, LEG]),
            Size::Throat(LEG / std::f64::consts::SQRT_2),
        ] {
            let bead = weld_among(
                &parts,
                &[Placed::Between(between(joint, size))],
                0.0,
                &[],
                [End::Square; 2],
            )
            .unwrap_or_else(|e| panic!("{name} {size:?}: {e:?}"));
            bead.check_solid().unwrap();
            let v = bead.volume(1e-12).unwrap();
            // as the turned tee's bead: within the feet's nanometre gaps at the joint's ends
            assert!(
                (v - triangle * LENGTH).abs() <= 1e-5,
                "{name} {size:?}: {v}"
            );
            // where it lies: the triangular prism in the web's foot, its corners at the joint and
            // the two toes, a point inside the triangle inside, one past the hypotenuse outside
            assert_eq!(bead.counts().unwrap(), [5, 9, 6], "{name} {size:?}");
            let mut on = Vec::new();
            for y in [0.0, LENGTH] {
                on.extend([
                    at([45.0, y, 10.0]),
                    at([39.0, y, 10.0]),
                    at([45.0, y, 16.0]),
                ]);
            }
            for (p, got) in on.iter().zip(bead.classify_points(&on).unwrap()) {
                assert_eq!(
                    got.unwrap(),
                    PointClass::OnBoundary,
                    "{name} {size:?}: {p:?}"
                );
            }
            let [inside, past] = [at([43.0, 50.0, 12.0]), at([40.0, 50.0, 15.0])];
            let got = bead.classify_points(&[inside, past]).unwrap();
            assert_eq!(
                got.into_iter().map(Result::unwrap).collect::<Vec<_>>(),
                [PointClass::Inside, PointClass::Outside],
                "{name} {size:?}"
            );
        }
        // found from the parts ([`Meet`]): the web's foot on the base's top, the same bead
        let meet = Meet {
            parts: [0, 1],
            faces: [side, top],
            size: Size::Legs([LEG, LEG]),
        };
        let angle = meet_angle(&parts, &meet)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"))
            .unwrap_or_else(|| panic!("{name}: no joint found"));
        assert!(
            (angle - std::f64::consts::FRAC_PI_2).abs() <= 1e-9,
            "{name}: {angle}"
        );
        let bead = weld_among(&parts, &[Placed::Meet(meet)], 0.0, &[], [End::Square; 2])
            .unwrap_or_else(|e| panic!("{name} meet: {e:?}"));
        let v = bead.volume(1e-12).unwrap();
        assert!((v - triangle * LENGTH).abs() <= 1e-5, "{name} meet: {v}");
        // the line lifted off the base's top lies on the web's side only
        let off = [at([45.0, 0.0, 20.0]), at([45.0, LENGTH, 20.0])];
        let got = weld_among(
            &parts,
            &[Placed::Between(between(off, Size::Legs([LEG, LEG])))],
            0.0,
            &[],
            [End::Square; 2],
        );
        assert!(got.is_err(), "{name}: a line off the base's top was built");
        assert_eq!(
            [web.to_smb(false).unwrap(), base.to_smb(false).unwrap()],
            before,
            "{name}: a part changed"
        );
    }
    // the same part twice (valid indices), and a part past the list (distinct parts), are bad
    // arguments
    let web = make_box([45.0, 0.0, 10.0], [10.0, LENGTH, 50.0]).unwrap();
    let base = make_box([0.0; 3], [100.0, LENGTH, 10.0]).unwrap();
    let (side, order) = record_face_at(&web, [45.0, 50.0, 35.0]);
    let (top, base_order) = record_face_at(&base, [30.0, 50.0, 10.0]);
    let joint = |parts: [usize; 2], faces: [usize; 2]| {
        Placed::Between(Between {
            parts,
            faces,
            line: [[45.0, 0.0, 10.0], [45.0, LENGTH, 10.0]],
            size: Size::Legs([LEG, LEG]),
        })
    };
    let twice = weld_among(
        &[(&web, &order), (&web, &order)],
        &[joint([0, 1], [side, side])],
        0.0,
        &[],
        [End::Square; 2],
    );
    assert!(matches!(twice, Err(Error::Argument)), "{twice:?}");
    let past = weld_among(
        &[(&web, &order), (&base, &base_order)],
        &[joint([0, 2], [side, top])],
        0.0,
        &[],
        [End::Square; 2],
    );
    assert!(matches!(past, Err(Error::Argument)), "{past:?}");
}

/// The flat bead of legs [`LEG`] at the foot of a web standing at x = 45 on a base's top (z = 10),
/// the web's side flat up to z = 15 and then turning over a round of radius 3 (centre x = 48,
/// z = 15) that breaks its top edge: the leg up the web runs on over the round, its toe on it
/// [`LEG`] from the root (what a leg gauge reads). Its section's area: the quadrilateral root, toe
/// on the base, toe on the round, the round's start, less the round's segment under its chord.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn section_over_the_round() -> f64 {
    let (a, r) = (5.0_f64, 3.0_f64);
    let toe = |phi: f64| [45.0 + r * (1.0 - phi.cos()), 10.0 + a + r * phi.sin()];
    let reach = |phi: f64| {
        let [x, z] = toe(phi);
        ((x - 45.0).powi(2) + (z - 10.0).powi(2)).sqrt()
    };
    let (mut lo, mut hi) = (0.0, std::f64::consts::FRAC_PI_2);
    for _ in 0..100 {
        let mid = 0.5 * (lo + hi);
        if reach(mid) < LEG {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let phi = 0.5 * (lo + hi);
    let corners = [[45.0, 10.0], [39.0, 10.0], toe(phi), [45.0, 15.0]];
    let mut twice = 0.0;
    for (i, p) in corners.iter().enumerate() {
        let q = corners[(i + 1) % corners.len()];
        twice += p[0] * q[1] - q[0] * p[1];
    }
    0.5 * twice.abs() - 0.5 * r * r * (phi - phi.sin())
}

/// T201 (a toe lands on a rounded edge): a web 8 high on a base, its top edge at x = 45 broken by
/// a round of radius 3, welded with legs 6: the leg up the web runs past the flat side (5) and on
/// over the round instead of being refused. Between the two parts ([`Meet`], [`weld_among`]) in
/// place and with both parts turned by 37 degrees about (1, 2, 3) and moved, each read back from its
/// record; and on one part (the two united, its edge). The bead is the section of
/// [`section_over_the_round`] along the joint: a point above where a leg of 5 would end is inside,
/// a point of the round's material under the chord to the toe is not (the bead follows the round).
/// A leg of 10, past the round onto the web's top, is still refused. No part changes.
#[test]
fn a_leg_past_a_rounded_edge_runs_on_over_the_round() {
    let none = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let about_123 = [
        [0.8130186879010576, 0.5112918471750422, -0.2785341274170473],
        [-0.45375913575998295, 0.856168221462352, 0.24714089761175967],
        [0.36483319453963614, -0.07454276336658207, 0.928084110731176],
    ];
    let want = section_over_the_round() * LENGTH;
    let rounded_web = || {
        let web = make_box([45.0, 0.0, 10.0], [10.0, LENGTH, 8.0]).unwrap();
        let e = edge_at(&web, [45.0, 50.0, 18.0]);
        solidcore_ops::blend(
            &web,
            solidcore_ops::Blend::Round,
            &[e],
            &[3.0],
            &[],
            solidcore_ops::Corners::Filled,
        )
        .unwrap();
        web
    };
    let base = || make_box([0.0; 3], [100.0, LENGTH, 10.0]).unwrap();
    for (name, a, shift) in [
        ("in place", none, [0.0; 3]),
        ("(1, 2, 3)", about_123, [10.0, -20.0, 5.0]),
    ] {
        let moved = |b: Body| {
            let row = |i: usize| [a[i][0], a[i][1], a[i][2], 0.0];
            b.transform(&[row(0), row(1), row(2), [shift[0], shift[1], shift[2], 1.0]])
                .unwrap();
            let (record, _) = b.to_record().unwrap();
            Body::from_record(&record, false).unwrap().0
        };
        let at = |p: [f64; 3]| -> [f64; 3] {
            std::array::from_fn(|j| p[0] * a[0][j] + p[1] * a[1][j] + p[2] * a[2][j] + shift[j])
        };
        let web = moved(rounded_web());
        let base = moved(base());
        let before = [web.to_smb(false).unwrap(), base.to_smb(false).unwrap()];
        let (side, web_order) = record_face_at(&web, at([45.0, 50.0, 12.0]));
        let (top, base_order) = record_face_at(&base, at([30.0, 50.0, 10.0]));
        let parts = [(&web, &web_order), (&base, &base_order)];
        let meet = |legs: [f64; 2]| Meet {
            parts: [0, 1],
            faces: [side, top],
            size: Size::Legs(legs),
        };
        let bead = weld_among(
            &parts,
            &[Placed::Meet(meet([LEG, LEG]))],
            0.0,
            &[],
            [End::Square; 2],
        )
        .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        bead.check_solid().unwrap();
        let v = bead.volume(1e-12).unwrap();
        // within the round's own fit (the face's tolerance) of the closed form
        assert!(
            (v - want).abs() <= 1e-6 * want,
            "{name}: {v} against {want}"
        );
        // above z = 15 (a leg of 5) but under the chord to the toe on the round: inside; between
        // that chord and the round (x 45.04 to 45.09 at z = 15.5): the round's, outside
        let points = [
            at([43.0, 50.0, 12.0]),
            at([44.5, 50.0, 15.2]),
            at([45.06, 50.0, 15.5]),
        ];
        let got = bead.classify_points(&points).unwrap();
        assert_eq!(
            got.into_iter().map(Result::unwrap).collect::<Vec<_>>(),
            [PointClass::Inside, PointClass::Inside, PointClass::Outside],
            "{name}"
        );
        // 10 up the web reaches past the round (at most sqrt(3^2 + 8^2) = 8.54 from the root):
        // refused with the leg that fits on the flat side, 5 (the halving's bracket and the
        // face's tolerance below it), which builds
        let past = weld_among(
            &parts,
            &[Placed::Meet(meet([10.0, LEG]))],
            0.0,
            &[],
            [End::Square; 2],
        );
        let Err(Error::TooLarge {
            size,
            kind: FitKind::Leg,
            ..
        }) = past
        else {
            panic!(
                "{name}: a leg past the round gave {:?}",
                past.map(|_| "a bead")
            )
        };
        assert!((5.0 - 1e-4..=5.0).contains(&size), "{name}: fits at {size}");
        weld_among(
            &parts,
            &[Placed::Meet(meet([size, LEG]))],
            0.0,
            &[],
            [End::Square; 2],
        )
        .unwrap_or_else(|e| panic!("{name}: the leg that fits, {size}: {e:?}"));
        assert_eq!(
            [web.to_smb(false).unwrap(), base.to_smb(false).unwrap()],
            before,
            "{name}: a part changed"
        );
    }
    // one part: the rounded web united with the base, the edge at its foot
    let t = union_all(vec![base(), rounded_web()]).unwrap();
    let before = t.to_smb(false).unwrap();
    let e = edge_at(&t, [45.0, 50.0, 10.0]);
    let got = beads(&[&t], &[joint(0, e, [LEG, LEG])], 0.0).unwrap();
    got[0].check_solid().unwrap();
    let v = got[0].volume(1e-12).unwrap();
    assert!(
        (v - want).abs() <= 1e-6 * want,
        "one part: {v} against {want}"
    );
    assert_eq!(t.to_smb(false).unwrap(), before, "the part changed");
    // a batch: that joint carries, and a second, at the foot of a sharp-topped web 4 high asked
    // for legs of 10, blocks: the refusal is the second's, with its own fit (4), not the first's
    // flat side (5)
    let short = make_box([80.0, 0.0, 10.0], [5.0, LENGTH, 4.0]).unwrap();
    let two = union_all(vec![base(), rounded_web(), short]).unwrap();
    let a = edge_at(&two, [45.0, 50.0, 10.0]);
    let b = edge_at(&two, [80.0, 50.0, 10.0]);
    match beads(
        &[&two],
        &[joint(0, a, [LEG, LEG]), joint(0, b, [10.0, 10.0])],
        0.0,
    ) {
        Err(Error::TooLarge {
            size,
            kind: FitKind::Leg,
            ..
        }) => assert!((4.0 - 1e-4..=4.0).contains(&size), "batch: fits at {size}"),
        got => panic!("batch: {:?}", got.map(|_| "a bead")),
    }
}

/// Q286 with the parts moved (T216): two webs, separate parts, stand on a base and meet in a
/// square inside corner at the origin, the first's side along x and the second's along y. One weld
/// lays a bead along each web's foot, from the corner over the spans 0..0.5 and 0.6..1 of its 40,
/// so both spans reach the corner: it is joined square, as without spans, and the tapered and
/// rounded ends go on the free ends only. Square, the body is the two triangles along their 36 less
/// the corner's overlap `L^3 / 3`; shaped, it is less than that and the same in place and with all
/// three parts turned by 37 degrees about (1, 2, 3) and moved, each read back from its record. No
/// part changes.
#[test]
fn spans_reaching_a_corner_between_parts_turned_and_moved_are_the_weld_in_place() {
    let none = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let about_123 = [
        [0.8130186879010576, 0.5112918471750422, -0.2785341274170473],
        [-0.45375913575998295, 0.856168221462352, 0.24714089761175967],
        [0.36483319453963614, -0.07454276336658207, 0.928084110731176],
    ];
    let square = LEG * LEG / 2.0 * 2.0 * 36.0 - LEG * LEG * LEG / 3.0;
    let spans = [[0.0, 0.5], [0.6, 1.0]];
    for end in [End::Square, End::Taper, End::Round] {
        let mut in_place = None;
        for (name, a, shift) in [
            ("in place", none, [0.0; 3]),
            ("(1, 2, 3)", about_123, [10.0, -20.0, 5.0]),
        ] {
            let moved = |b: Body| {
                let row = |i: usize| [a[i][0], a[i][1], a[i][2], 0.0];
                b.transform(&[row(0), row(1), row(2), [shift[0], shift[1], shift[2], 1.0]])
                    .unwrap();
                let (record, _) = b.to_record().unwrap();
                Body::from_record(&record, false).unwrap().0
            };
            let at = |p: [f64; 3]| -> [f64; 3] {
                std::array::from_fn(|j| p[0] * a[0][j] + p[1] * a[1][j] + p[2] * a[2][j] + shift[j])
            };
            let first = moved(make_box([-10.0, -10.0, 0.0], [50.0, 10.0, 30.0]).unwrap());
            let second = moved(make_box([-10.0, 0.0, 0.0], [10.0, 40.0, 30.0]).unwrap());
            let base = moved(make_box([-20.0, -20.0, -10.0], [80.0, 80.0, 10.0]).unwrap());
            let before = [
                first.to_smb(false).unwrap(),
                second.to_smb(false).unwrap(),
                base.to_smb(false).unwrap(),
            ];
            let (side_x, first_order) = record_face_at(&first, at([20.0, 0.0, 15.0]));
            let (side_y, second_order) = record_face_at(&second, at([0.0, 20.0, 15.0]));
            let (top, base_order) = record_face_at(&base, at([30.0, 30.0, 0.0]));
            let parts = [
                (&first, &first_order),
                (&second, &second_order),
                (&base, &base_order),
            ];
            let foot = |part: usize, side: usize, to: [f64; 3]| {
                Placed::Between(Between {
                    parts: [part, 2],
                    faces: [side, top],
                    line: [at([0.0; 3]), at(to)],
                    size: Size::Legs([LEG, LEG]),
                })
            };
            let bead = weld_among(
                &parts,
                &[
                    foot(0, side_x, [40.0, 0.0, 0.0]),
                    foot(1, side_y, [0.0, 40.0, 0.0]),
                ],
                0.0,
                &spans,
                [end; 2],
            )
            .unwrap_or_else(|e| panic!("{end:?} {name}: {e:?}"));
            bead.check_solid().unwrap();
            let v = bead.volume(1e-12).unwrap();
            println!("{end:?} {name}: volume {v}");
            if end == End::Square {
                assert!((v - square).abs() <= 1e-5, "{end:?} {name}: {v} {square}");
            } else {
                assert!(v < square, "{end:?} {name}: {v} {square}");
            }
            match in_place {
                None => in_place = Some(v),
                Some(w) => assert!((v - w).abs() <= 1e-5, "{end:?} {name}: {v} {w}"),
            }
            // the corner is the beads' (square there), and it went with the parts
            let near = [at([1.0, 1.0, 1.0]), at([10.0, 10.0, 10.0])];
            let got = bead.classify_points(&near).unwrap();
            assert_eq!(
                got.into_iter().map(Result::unwrap).collect::<Vec<_>>(),
                [PointClass::Inside, PointClass::Outside],
                "{end:?} {name}"
            );
            assert_eq!(
                [
                    first.to_smb(false).unwrap(),
                    second.to_smb(false).unwrap(),
                    base.to_smb(false).unwrap()
                ],
                before,
                "{end:?} {name}: a part changed"
            );
        }
    }
}

/// A joint between two parts found from the parts ([`Meet`], T289): a rod of radius 15 standing on
/// a plate, its side and the plate's top meeting round its foot's circle, in place and turned by
/// 37 degrees about (1, 2, 3) and moved, both read back from their records (T216). The bead is the
/// triangle of legs 6 swept round the rod: Pappus, the triangle's area 18 times the path of its
/// centroid at radius 17, to the fitted face's deviation (well within 1e-3 of it here); the faces
/// meet at 90 degrees; neither part changes. The rod's top and the plate's top meet nowhere.
#[test]
fn a_weld_round_a_rod_on_a_plate_is_found_from_the_parts_turned_and_read_back() {
    let none = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let about_123 = [
        [0.8130186879010576, 0.5112918471750422, -0.2785341274170473],
        [-0.45375913575998295, 0.856168221462352, 0.24714089761175967],
        [0.36483319453963614, -0.07454276336658207, 0.928084110731176],
    ];
    let pappus = 18.0 * std::f64::consts::TAU * 17.0;
    for (name, a, shift) in [
        ("in place", none, [0.0; 3]),
        ("(1, 2, 3)", about_123, [10.0, -20.0, 5.0]),
    ] {
        let moved = |b: Body| {
            let row = |i: usize| [a[i][0], a[i][1], a[i][2], 0.0];
            b.transform(&[row(0), row(1), row(2), [shift[0], shift[1], shift[2], 1.0]])
                .unwrap();
            let (record, _) = b.to_record().unwrap();
            Body::from_record(&record, false).unwrap().0
        };
        let at = |p: [f64; 3]| -> [f64; 3] {
            std::array::from_fn(|j| p[0] * a[0][j] + p[1] * a[1][j] + p[2] * a[2][j] + shift[j])
        };
        let rod = moved(solidcore_ops::make_cylinder([50.0, 50.0, 10.0], 15.0, 50.0).unwrap());
        let plate = moved(make_box([0.0; 3], [100.0, 100.0, 10.0]).unwrap());
        let before = [rod.to_smb(false).unwrap(), plate.to_smb(false).unwrap()];
        let (side, rod_order) = record_face_at(&rod, at([65.0, 50.0, 35.0]));
        let (top, plate_order) = record_face_at(&plate, at([30.0, 50.0, 10.0]));
        let parts = [(&rod, &rod_order), (&plate, &plate_order)];
        let meet = Meet {
            parts: [0, 1],
            faces: [side, top],
            size: Size::Legs([LEG, LEG]),
        };
        let angle = meet_angle(&parts, &meet)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"))
            .unwrap_or_else(|| panic!("{name}: no joint found"));
        assert!(
            (angle - std::f64::consts::FRAC_PI_2).abs() <= 1e-6,
            "{name}: {angle}"
        );
        let bead = weld_among(&parts, &[Placed::Meet(meet)], 0.0, &[], [End::Square; 2])
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        bead.check_solid().unwrap();
        let v = bead.volume(1e-9).unwrap();
        assert!(
            (v - pappus).abs() <= 1e-3 * pappus,
            "{name}: {v} against {pappus}"
        );
        let (rod_top, _) = record_face_at(&rod, at([50.0, 50.0, 60.0]));
        let apart = Meet {
            parts: [0, 1],
            faces: [rod_top, top],
            size: Size::Legs([LEG, LEG]),
        };
        assert_eq!(meet_angle(&parts, &apart).unwrap(), None, "{name}");
        assert_eq!(
            [rod.to_smb(false).unwrap(), plate.to_smb(false).unwrap()],
            before,
            "{name}: a part changed"
        );
    }
}

/// Joints found from both faces ([`Meet`]): a web stepped down past the end of a plate, the plate
/// stepped out under the web's other half. Along y from 0 to 50 the plate's top edge lies on the
/// web's side (an edge of the plate's face); from 50 to 100 the web's foot lies on the plate's top
/// (an edge of the web's face). Both stretches are welded whichever face is named first: one bead
/// along the whole 100, the triangle of legs 6 along it; neither part changes.
#[test]
fn joints_found_from_both_faces_do_not_depend_on_which_is_named_first() {
    let web = union_all(vec![
        make_box([45.0, 0.0, 0.0], [10.0, 50.0, 60.0]).unwrap(),
        make_box([45.0, 50.0, 10.0], [10.0, 50.0, 50.0]).unwrap(),
    ])
    .unwrap();
    let plate = union_all(vec![
        make_box([0.0; 3], [45.0, 50.0, 10.0]).unwrap(),
        make_box([0.0, 50.0, 0.0], [100.0, 50.0, 10.0]).unwrap(),
    ])
    .unwrap();
    let (side, web_order) = record_face_at(&web, [45.0, 25.0, 35.0]);
    let (top, plate_order) = record_face_at(&plate, [20.0, 75.0, 10.0]);
    // after the records: a union's faces lack the UV trims a box's have, and reading its record
    // attaches them (`Body::to_record` edits the body so); the weld must change nothing more
    let before = [web.to_smb(false).unwrap(), plate.to_smb(false).unwrap()];
    let parts = [(&web, &web_order), (&plate, &plate_order)];
    for (name, meet) in [
        (
            "web first",
            Meet {
                parts: [0, 1],
                faces: [side, top],
                size: Size::Legs([LEG, LEG]),
            },
        ),
        (
            "plate first",
            Meet {
                parts: [1, 0],
                faces: [top, side],
                size: Size::Legs([LEG, LEG]),
            },
        ),
    ] {
        let bead = weld_among(&parts, &[Placed::Meet(meet)], 0.0, &[], [End::Square; 2])
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        bead.check_solid().unwrap();
        let v = bead.volume(1e-12).unwrap();
        assert!((v - LEG * LEG / 2.0 * LENGTH).abs() <= 1e-5, "{name}: {v}");
    }
    assert_eq!(
        [web.to_smb(false).unwrap(), plate.to_smb(false).unwrap()],
        before,
        "a part changed"
    );
}

/// A part that ends mid-weld (T208): a web 140 long (y from -20 to 120) standing on a base 100
/// long, their faces picked ([`Meet`]). The bead stops at the base's ends: the triangle of legs 6
/// along the 100 where the web's foot lies on the base, and [`meet_read`] says the joint was cut
/// short, 100 of the edge's 140 (each end inside the base by a few zone tolerances). In place, and with both
/// parts turned by 37 degrees about z and about (1, 2, 3) (and moved), each read back from its
/// record (T216). A point in the bead's triangle over the base is inside it, one past the base's
/// end outside; neither part changes. A web on the whole base is not cut short.
#[test]
fn a_weld_stops_where_the_part_under_it_ends() {
    let none = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let about_z = [
        [0.7986355100472928, 0.6018150231520483, 0.0],
        [-0.6018150231520483, 0.7986355100472928, 0.0],
        [0.0, 0.0, 1.0],
    ];
    let about_123 = [
        [0.8130186879010576, 0.5112918471750422, -0.2785341274170473],
        [-0.45375913575998295, 0.856168221462352, 0.24714089761175967],
        [0.36483319453963614, -0.07454276336658207, 0.928084110731176],
    ];
    let triangle = LEG * LEG / 2.0;
    for (name, a, shift) in [
        ("in place", none, [0.0; 3]),
        ("z", about_z, [0.0; 3]),
        ("(1, 2, 3)", about_123, [10.0, -20.0, 5.0]),
    ] {
        let moved = |b: Body| {
            let row = |i: usize| [a[i][0], a[i][1], a[i][2], 0.0];
            b.transform(&[row(0), row(1), row(2), [shift[0], shift[1], shift[2], 1.0]])
                .unwrap();
            let (record, _) = b.to_record().unwrap();
            Body::from_record(&record, false).unwrap().0
        };
        let at = |p: [f64; 3]| -> [f64; 3] {
            std::array::from_fn(|j| p[0] * a[0][j] + p[1] * a[1][j] + p[2] * a[2][j] + shift[j])
        };
        let base = moved(make_box([0.0; 3], [100.0, LENGTH, 10.0]).unwrap());
        for (from, to) in [(-20.0, 120.0), (0.0, LENGTH)] {
            let web = moved(make_box([45.0, from, 10.0], [10.0, to - from, 50.0]).unwrap());
            let (side, web_order) = record_face_at(&web, at([45.0, 50.0, 35.0]));
            let (top, base_order) = record_face_at(&base, at([30.0, 50.0, 10.0]));
            let before = [web.to_smb(false).unwrap(), base.to_smb(false).unwrap()];
            let parts = [(&web, &web_order), (&base, &base_order)];
            let meet = Meet {
                parts: [0, 1],
                faces: [side, top],
                size: Size::Legs([LEG, LEG]),
            };
            let read = meet_read(&parts, &meet)
                .unwrap_or_else(|e| panic!("{name} {from}: {e:?}"))
                .unwrap_or_else(|| panic!("{name} {from}: no joint found"));
            assert!(
                (read.angle - std::f64::consts::FRAC_PI_2).abs() <= 1e-9,
                "{name} {from}: {}",
                read.angle
            );
            if from < 0.0 {
                assert!(
                    matches!(read.cut_short.as_slice(), [c] if (c.length - LENGTH).abs() <= 1e-4
                        && (c.edge_length - (to - from)).abs() <= 1e-9),
                    "{name}: {:?}",
                    read.cut_short
                );
            } else {
                assert!(read.cut_short.is_empty(), "{name}: {:?}", read.cut_short);
            }
            let bead = weld_among(&parts, &[Placed::Meet(meet)], 0.0, &[], [End::Square; 2])
                .unwrap_or_else(|e| panic!("{name} {from}: {e:?}"));
            bead.check_solid().unwrap();
            let v = bead.volume(1e-12).unwrap();
            // each end inside the base's by at most three times its zone tolerance (3e-5): the
            // triangle times 6e-5 at most
            assert!((v - triangle * LENGTH).abs() <= 1e-3, "{name} {from}: {v}");
            let [inside, past] = [at([43.0, 99.0, 12.0]), at([43.0, 101.0, 12.0])];
            let got = bead.classify_points(&[inside, past]).unwrap();
            assert_eq!(
                got.into_iter().map(Result::unwrap).collect::<Vec<_>>(),
                [PointClass::Inside, PointClass::Outside],
                "{name} {from}"
            );
            assert_eq!(
                [web.to_smb(false).unwrap(), base.to_smb(false).unwrap()],
                before,
                "{name} {from}: a part changed"
            );
        }
    }
}

/// A slot in the base under a web's foot (#24180 W19): a web from y = 0 to 100 on a base with a
/// slot through it from y = 30 to 50 under the web, their faces picked ([`Meet`]). [`meet_read`]
/// gives both joints, each with its ends and its length (30 and 50), and says each was cut at a
/// gap at the slot, not where the base ends.
#[test]
fn a_meet_read_gives_every_joint_and_its_gap() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    let base = make_box([0.0; 3], [100.0, LENGTH, 10.0]).unwrap();
    let slot = make_box([40.0, 30.0, -1.0], [20.0, 20.0, 12.0]).unwrap();
    let base = boolean(base, slot, BooleanOp::Subtract).unwrap().unwrap();
    let web = make_box([45.0, 0.0, 10.0], [10.0, LENGTH, 50.0]).unwrap();
    let (side, web_order) = record_face_at(&web, [45.0, 50.0, 35.0]);
    let (top, base_order) = record_face_at(&base, [20.0, 10.0, 10.0]);
    let parts = [(&web, &web_order), (&base, &base_order)];
    let meet = Meet {
        parts: [0, 1],
        faces: [side, top],
        size: Size::Legs([LEG, LEG]),
    };
    let read = meet_read(&parts, &meet).unwrap().unwrap();
    assert_eq!(read.joints, 2, "{read:?}");
    assert_eq!(read.each.len(), 2, "{read:?}");
    let mut lengths: Vec<f64> = read.each.iter().map(|j| j.length).collect();
    lengths.sort_by(f64::total_cmp);
    assert!(
        (lengths[0] - 30.0).abs() <= 1e-3 && (lengths[1] - 50.0).abs() <= 1e-3,
        "{lengths:?}"
    );
    for joint in &read.each {
        let ys = joint.ends.map(|p| p[1]);
        let span = (ys[1] - ys[0]).abs();
        assert!((span - joint.length).abs() <= 1e-9, "{joint:?}");
    }
    assert_eq!(read.cut_short.len(), 2, "{read:?}");
    for cut in &read.cut_short {
        assert_eq!(
            [0, 1].map(|i| cut.ends[i] && !cut.gaps[i]),
            [false; 2],
            "{cut:?}"
        );
        assert!(cut.gaps.iter().any(|&g| g), "{cut:?}");
    }
}

/// A notch splits a face of one body in two (#24180 W19): a web joined onto a base, with a notch
/// cut from the base's edge to under the web's foot (y from 45 to 55). The base's top beside the
/// web is two faces, each flush with the other: [`Body::faces_flush_with`] gives the other piece,
/// and neither the web's side, the base's bottom (the plane turned the other way) nor the top
/// past the web (its own plane, but not among those asked).
#[test]
fn faces_split_by_a_notch_are_flush() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    let base = make_box([0.0; 3], [100.0, LENGTH, 10.0]).unwrap();
    let web = make_box([45.0, 0.0, 10.0], [10.0, LENGTH, 50.0]).unwrap();
    let one = boolean(base, web, BooleanOp::Union).unwrap().unwrap();
    let notch = make_box([-1.0, 45.0, -1.0], [48.0, 10.0, 12.0]).unwrap();
    let one = boolean(one, notch, BooleanOp::Subtract).unwrap().unwrap();
    let (near, order) = record_face_at(&one, [20.0, 20.0, 10.0]);
    let (far, _) = record_face_at(&one, [20.0, 80.0, 10.0]);
    let (side, _) = record_face_at(&one, [45.0, 20.0, 30.0]);
    let (bottom, _) = record_face_at(&one, [80.0, 20.0, 0.0]);
    assert_ne!(near, far, "the notch splits the top");
    let flush = one
        .faces_flush_with(&order, near, &[near, far, side, bottom])
        .unwrap();
    assert_eq!(flush, [far]);
}

/// The stretches of a joint (#24180 W19): joints whose ends meet are one stretch, and the gap
/// between two that do not is told; their length is the sum of theirs.
#[test]
fn joints_meeting_end_to_end_are_one_stretch() {
    use solidcore_ops::bead::{stretches, JointRead};
    let joint = |a: f64, b: f64| JointRead {
        ends: [[0.0, a, 0.0], [0.0, b, 0.0]],
        length: b - a,
    };
    // 0 to 30 and 30 to 45 meet; 55 to 100 stands apart
    let (count, length) = stretches(
        &[joint(0.0, 30.0), joint(55.0, 100.0), joint(30.0, 45.0)],
        1e-6,
    );
    assert_eq!(count, 2);
    assert!((length - 90.0).abs() < 1e-12, "{length}");
    assert_eq!(stretches(&[joint(0.0, 100.0)], 1e-6), (1, 100.0));
    assert_eq!(stretches(&[], 1e-6), (0, 0.0));
    // a ring of two arcs meeting at both ends is one stretch
    let ring = [
        JointRead {
            ends: [[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0]],
            length: 3.0,
        },
        JointRead {
            ends: [[-1.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
            length: 3.0,
        },
    ];
    assert_eq!(stretches(&ring, 1e-6), (1, 6.0));
}

/// Which toes lie over a hole (#24180 W19 item 2): a web on a base with a hole through it under
/// the base's leg (x from 40 to 44, y from 41 to 49), legs 6. Two parts, their faces picked: the
/// bead is built over the hole (the triangle along 100), and [`holes_under`] names the base, the
/// second part, for the one joint; over a span past the hole (from 0.6 to 1 of the joint) it
/// names none. One body, the same joint as a run: its bead is built over the hole too, the
/// triangle to the accuracy of its closed form, and the body itself is named.
#[test]
fn holes_under_names_the_part_with_a_hole_under_its_toe() {
    use solidcore_ops::bead::{holes_under, HoleUnder};
    use solidcore_ops::boolean::{boolean, BooleanOp};
    let holed = || {
        let base = make_box([0.0; 3], [100.0, LENGTH, 10.0]).unwrap();
        let hole = make_box([40.0, 41.0, -1.0], [4.0, 8.0, 12.0]).unwrap();
        boolean(base, hole, BooleanOp::Subtract).unwrap().unwrap()
    };
    let web = || make_box([45.0, 0.0, 10.0], [10.0, LENGTH, 50.0]).unwrap();
    let triangle = LEG * LEG / 2.0 * LENGTH;

    let (w, base) = (web(), holed());
    let (side, web_order) = record_face_at(&w, [45.0, 50.0, 35.0]);
    let (top, base_order) = record_face_at(&base, [20.0, 10.0, 10.0]);
    let parts = [(&w, &web_order), (&base, &base_order)];
    let meet = Placed::Meet(Meet {
        parts: [0, 1],
        faces: [side, top],
        size: Size::Legs([LEG, LEG]),
    });
    let bead = weld_among(&parts, &[meet], 0.0, &[], [End::Square; 2]).unwrap();
    let v = bead.volume(1e-12).unwrap();
    assert!((v - triangle).abs() <= 1e-3, "{v}");
    assert_eq!(
        holes_under(&parts, &[meet], 0.0, &[]).unwrap(),
        [HoleUnder { joint: 0, part: 1 }]
    );
    assert_eq!(
        holes_under(&parts, &[meet], 0.0, &[[0.6, 1.0]]).unwrap(),
        []
    );

    let one = boolean(web(), holed(), BooleanOp::Union).unwrap().unwrap();
    let (edge, order) = record_edge_at(&one, [45.0, 20.0, 10.0]);
    let (side, _) = record_face_at(&one, [45.0, 20.0, 30.0]);
    let (top, _) = record_face_at(&one, [20.0, 10.0, 10.0]);
    let run = Run {
        edge,
        faces: Some([side, top]),
        size: Size::Legs([LEG, LEG]),
    };
    let bead = weld_body(&one, &order, &[run], 0.0, &[], [End::Square; 2]).unwrap();
    let v = bead.volume(1e-12).unwrap();
    assert!((v - triangle).abs() <= 1e-6 * triangle, "{v}");
    assert_eq!(
        holes_under(&[(&one, &order)], &[Placed::Run { part: 0, run }], 0.0, &[]).unwrap(),
        [HoleUnder { joint: 0, part: 0 }]
    );
}

/// Spans that meet are one span to the hole query as to the build (#24180 W19 item 2): a narrow
/// hole across the base's top under the toe at y = 50 (49.996 to 50.004), the weld in two spans
/// that meet there. The bead is built over the hole whole, and the hole is told, as for the one
/// span `[0, 1]`: no end margin between the two spans clears it.
#[test]
fn spans_that_meet_tell_a_hole_where_they_meet() {
    use solidcore_ops::bead::{holes_under, HoleUnder};
    use solidcore_ops::boolean::{boolean, BooleanOp};
    let base = make_box([0.0; 3], [100.0, LENGTH, 10.0]).unwrap();
    let hole = make_box([40.0, 49.996, -1.0], [4.0, 0.008, 12.0]).unwrap();
    let base = boolean(base, hole, BooleanOp::Subtract).unwrap().unwrap();
    let w = make_box([45.0, 0.0, 10.0], [10.0, LENGTH, 50.0]).unwrap();
    let (side, web_order) = record_face_at(&w, [45.0, 20.0, 35.0]);
    let (top, base_order) = record_face_at(&base, [20.0, 10.0, 10.0]);
    let parts = [(&w, &web_order), (&base, &base_order)];
    let meet = Placed::Meet(Meet {
        parts: [0, 1],
        faces: [side, top],
        size: Size::Legs([LEG, LEG]),
    });
    let told = [HoleUnder { joint: 0, part: 1 }];
    assert_eq!(
        holes_under(&parts, &[meet], 0.0, &[[0.0, 1.0]]).unwrap(),
        told
    );
    assert_eq!(
        holes_under(&parts, &[meet], 0.0, &[[0.0, 0.5], [0.5, 1.0]]).unwrap(),
        told
    );
}

/// The hole query refuses spans the build refuses on any part, before it answers none for parts
/// with no hole (`CodeRabbit` on #29090): overlapping spans on a plain tee, as on a holed one.
/// Spans that meet, and no spans (the whole joint), stay usable.
#[test]
fn the_hole_query_refuses_overlapping_spans_on_a_part_with_no_hole() {
    use solidcore_ops::bead::holes_under;
    let base = make_box([0.0; 3], [100.0, LENGTH, 10.0]).unwrap();
    let w = make_box([45.0, 0.0, 10.0], [10.0, LENGTH, 50.0]).unwrap();
    let (side, web_order) = record_face_at(&w, [45.0, 20.0, 35.0]);
    let (top, base_order) = record_face_at(&base, [20.0, 10.0, 10.0]);
    let parts = [(&w, &web_order), (&base, &base_order)];
    let meet = Placed::Meet(Meet {
        parts: [0, 1],
        faces: [side, top],
        size: Size::Legs([LEG, LEG]),
    });
    assert!(matches!(
        holes_under(&parts, &[meet], 0.0, &[[0.0, 0.7], [0.5, 1.0]]),
        Err(Error::Argument)
    ));
    assert_eq!(
        holes_under(&parts, &[meet], 0.0, &[[0.0, 0.5], [0.5, 1.0]]).unwrap(),
        []
    );
    assert_eq!(holes_under(&parts, &[meet], 0.0, &[]).unwrap(), []);
}

/// A hole in the piece a toe runs on onto past a split of its face lies under the toe too
/// (#24180 W19 item 2): the tee's base top split 3 mm from the joint (an imprint along x = 42,
/// [`split_at_42`]), a hole cut through the next piece at x from 39.5 to 41.5, under the toe at
/// legs 6 (which reaches x = 39). The bead is built over it, and the hole is told as one on the
/// face the joint lies on is.
#[test]
fn a_hole_past_a_split_of_the_toe_s_face_is_told() {
    use solidcore_ops::bead::{holes_under, HoleUnder};
    use solidcore_ops::boolean::{boolean, BooleanOp};
    let hole = make_box([39.5, 41.0, -1.0], [2.0, 8.0, 12.0]).unwrap();
    let holed = boolean(tee(0.0), hole, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let t = split_at_42(holed);
    let (edge, order) = record_edge_at(&t, [45.0, 50.0, 10.0]);
    let run = Run {
        edge,
        faces: None,
        size: Size::Legs([LEG, LEG]),
    };
    let bead = weld_body(&t, &order, &[run], 0.0, &[], [End::Square; 2]).unwrap();
    let v = bead.volume(1e-12).unwrap();
    assert!((v - LEG * LEG / 2.0 * LENGTH).abs() <= 1e-5, "{v}");
    assert_eq!(
        holes_under(&[(&t, &order)], &[Placed::Run { part: 0, run }], 0.0, &[]).unwrap(),
        [HoleUnder { joint: 0, part: 0 }]
    );
}

/// A toe landing inside a hole of the piece past a split of its face (#29090 review): the tee's
/// base top split at x = 42 ([`split_at_42`]), a hole through the next piece at x from 38 to 41
/// and y from 45 to 55, so the toe at legs 6 (x = 39) runs through it. The station toe check and
/// the strip leave that piece's holes out as they do the joint face's: the bead is built over the
/// hole, and the hole is told.
#[test]
fn a_toe_inside_a_hole_past_a_split_of_its_face_builds_over_it() {
    use solidcore_ops::bead::{holes_under, HoleUnder};
    use solidcore_ops::boolean::{boolean, BooleanOp};
    let hole = make_box([38.0, 45.0, -1.0], [3.0, 10.0, 12.0]).unwrap();
    let holed = boolean(tee(0.0), hole, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let t = split_at_42(holed);
    let (edge, order) = record_edge_at(&t, [45.0, 50.0, 10.0]);
    let run = Run {
        edge,
        faces: None,
        size: Size::Legs([LEG, LEG]),
    };
    let bead = weld_body(&t, &order, &[run], 0.0, &[], [End::Square; 2])
        .unwrap_or_else(|e| panic!("{e:?}"));
    let v = bead.volume(1e-12).unwrap();
    assert!((v - LEG * LEG / 2.0 * LENGTH).abs() <= 1e-5, "{v}");
    assert_eq!(
        holes_under(&[(&t, &order)], &[Placed::Run { part: 0, run }], 0.0, &[]).unwrap(),
        [HoleUnder { joint: 0, part: 0 }]
    );
}

/// Parts with no hole (no face of more than one loop) answer [`holes_under`] at once, without
/// finding their joints, which every fillet weld would pay for (#24180 W19 item 2): the web's
/// side and the base's bottom, which don't meet, answer none, where building the weld refuses;
/// an unusable span is still refused.
#[test]
fn holes_under_answers_none_at_once_for_parts_with_no_hole() {
    use solidcore_ops::bead::holes_under;
    let w = make_box([45.0, 0.0, 10.0], [10.0, LENGTH, 50.0]).unwrap();
    let base = make_box([0.0; 3], [100.0, LENGTH, 10.0]).unwrap();
    let (side, web_order) = record_face_at(&w, [45.0, 50.0, 35.0]);
    let (bottom, base_order) = record_face_at(&base, [20.0, 10.0, 0.0]);
    let parts = [(&w, &web_order), (&base, &base_order)];
    let apart = Placed::Meet(Meet {
        parts: [0, 1],
        faces: [side, bottom],
        size: Size::Legs([LEG, LEG]),
    });
    assert!(weld_among(&parts, &[apart], 0.0, &[], [End::Square; 2]).is_err());
    assert_eq!(holes_under(&parts, &[apart], 0.0, &[]).unwrap(), []);
    // an unusable span is refused there too, as on parts with a hole
    assert!(matches!(
        holes_under(&parts, &[apart], 0.0, &[[0.8, 0.2]]),
        Err(Error::Argument)
    ));
}

/// One body whose station toe lands inside a hole (x from 38 to 44, y from 44 to 56): the exact
/// flat bead's own toe check ignores the hole too, so the exact bead is built, not left to the
/// foot blend's fitted net. A convex face 1 high tells them apart: over the hole it is the same
/// bead as on the body with no hole, to rounding.
#[test]
fn one_body_keeps_its_exact_bead_over_a_hole() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    let body = |hole: bool| {
        let mut base = make_box([0.0; 3], [100.0, LENGTH, 10.0]).unwrap();
        if hole {
            let cut = make_box([38.0, 44.0, -1.0], [6.0, 12.0, 12.0]).unwrap();
            base = boolean(base, cut, BooleanOp::Subtract).unwrap().unwrap();
        }
        let web = make_box([45.0, 0.0, 10.0], [10.0, LENGTH, 50.0]).unwrap();
        boolean(web, base, BooleanOp::Union).unwrap().unwrap()
    };
    let convex = |one: &Body| {
        let (edge, order) = record_edge_at(one, [45.0, 20.0, 10.0]);
        let (side, _) = record_face_at(one, [45.0, 20.0, 30.0]);
        let (top, _) = record_face_at(one, [20.0, 10.0, 10.0]);
        let run = Run {
            edge,
            faces: Some([side, top]),
            size: Size::Legs([LEG, LEG]),
        };
        weld_body(one, &order, &[run], 1.0, &[], [End::Square; 2])
            .unwrap()
            .volume(1e-12)
            .unwrap()
    };
    let (holed, whole) = (convex(&body(true)), convex(&body(false)));
    assert!((holed - whole).abs() <= 1e-9 * whole, "{holed} {whole}");
}

/// A turn of a test part: its name, the turn (rows the images of x, y and z) and the shift.
type Turn = (&'static str, [[f64; 3]; 3], [f64; 3]);

/// The turns of the split-face cases (T205), as numbers (rows the images of x, y and z), as
/// `a_bead_on_a_turned_tee_is_the_bead_in_place`: none, 37 degrees about z, and 37 degrees about
/// (1, 2, 3) with a shift.
const SPLIT_TURNS: [Turn; 3] = [
    (
        "in place",
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        [0.0; 3],
    ),
    (
        "z",
        [
            [0.7986355100472928, 0.6018150231520483, 0.0],
            [-0.6018150231520483, 0.7986355100472928, 0.0],
            [0.0, 0.0, 1.0],
        ],
        [0.0; 3],
    ),
    (
        "(1, 2, 3)",
        [
            [0.8130186879010576, 0.5112918471750422, -0.2785341274170473],
            [-0.45375913575998295, 0.856168221462352, 0.24714089761175967],
            [0.36483319453963614, -0.07454276336658207, 0.928084110731176],
        ],
        [10.0, -20.0, 5.0],
    ),
];

/// `body` with the edges of a block from x = -5 to 42 (z from 5 to 15, past the body along y)
/// imprinted on it: a top at z = 10 from x = 0 is split in two along x = 42.
fn split_at_42(body: Body) -> Body {
    let block = make_box([-5.0, -1.0, 5.0], [47.0, LENGTH + 2.0, 10.0]).unwrap();
    let (split, changed) = imprint(body, block).unwrap();
    assert!(changed, "the imprint split no face");
    split
}

/// `body` turned by `a` and shifted by `shift`, read back from its record as SolidCraft holds a
/// moved part (T216).
fn turned(body: &Body, a: [[f64; 3]; 3], shift: [f64; 3]) -> Body {
    let row = |i: usize| [a[i][0], a[i][1], a[i][2], 0.0];
    body.transform(&[row(0), row(1), row(2), [shift[0], shift[1], shift[2], 1.0]])
        .unwrap();
    let (record, _) = body.to_record().unwrap();
    Body::from_record(&record, false).unwrap().0
}

/// T205: a toe that crosses a split of its face runs on onto the next piece. The tee's base top
/// beside the web is split 3 mm from the joint (an imprint along x = 42): a bead of legs 6 is
/// the bead on the whole top, and a leg past the whole top is refused with the leg that fits on
/// it, 45 as on the top of one face (`a_leg_past_its_face_is_refused_with_the_leg_that_fits_and_its_face`).
/// The same on the tee turned by 37 degrees about z and about (1, 2, 3) and read back from its
/// record, where the pieces' planes agree only to the turn's rounding.
#[test]
fn a_toe_across_a_split_face_runs_on_onto_the_next_piece() {
    let t = split_at_42(tee(0.0));
    let before = t.to_smb(false).unwrap();
    let (e, base, web) = left_corner(&t);
    let along = |legs| Joint::Edge {
        body: 0,
        edge: e,
        legs,
        faces: Some([base, web]),
    };
    let got = beads(&[&t], &[along([LEG, LEG])], 0.0).unwrap();
    got[0].check_solid().unwrap();
    let v = got[0].volume(1e-12).unwrap();
    assert!(close(v, LEG * LEG / 2.0 * LENGTH), "{v}");
    let (lo, _) = got[0].bounds().unwrap();
    assert!(close(lo[0], 45.0 - LEG), "{lo:?}");
    let got = beads(&[&t], &[along([60.0, LEG])], 0.0);
    let Err(Error::TooLarge { size, kind, .. }) = got else {
        panic!("{got:?}")
    };
    assert_eq!(kind, FitKind::Leg);
    assert!((45.0 - 4.7e-6..=45.0).contains(&size), "{size}");
    assert_eq!(t.to_smb(false).unwrap(), before, "the tee changed");
    for (name, a, shift) in SPLIT_TURNS {
        let moved = turned(&split_at_42(tee(0.0)), a, shift);
        let at = |p: [f64; 3]| -> [f64; 3] {
            std::array::from_fn(|j| p[0] * a[0][j] + p[1] * a[1][j] + p[2] * a[2][j] + shift[j])
        };
        let (e, order) = record_edge_at(&moved, at([45.0, 50.0, 10.0]));
        let run = |legs| Run {
            edge: e,
            faces: None,
            size: Size::Legs(legs),
        };
        let bead = weld_body(
            &moved,
            &order,
            &[run([LEG, LEG])],
            0.0,
            &[],
            [End::Square; 2],
        )
        .unwrap_or_else(|err| panic!("{name}: {err:?}"));
        bead.check_solid().unwrap();
        // as the turned tee's bead: within the feet's nanometre gaps at the joint's ends
        let v = bead.volume(1e-12).unwrap();
        assert!((v - LEG * LEG / 2.0 * LENGTH).abs() <= 1e-5, "{name}: {v}");
        // past the whole top (45) and the web (50): the leg named fits one of them, not the
        // 3 mm piece the joint lies on
        match weld_body(
            &moved,
            &order,
            &[run([60.0, 60.0])],
            0.0,
            &[],
            [End::Square; 2],
        ) {
            Err(Error::TooLarge { size, .. }) => {
                assert!((44.0..=50.0).contains(&size), "{name}: fits at {size}");
            }
            other => panic!("{name}: a leg of 60 gave {:?}", other.map(|_| "a bead")),
        }
    }
}

/// T205 between two separate parts ([`weld_among`]): a web standing on a base whose top is split
/// 3 mm beside the web (an imprint along x = 42), the web's side and the base's top piece under
/// the web welded along x = 45. The toe along the base crosses the split onto the other piece:
/// the bead is the triangle along the joint, and a leg past the whole top is refused with the
/// leg that fits on it (45). In place and with both parts turned by 37 degrees about z and about
/// (1, 2, 3) and read back from their records; neither part changes.
#[test]
fn a_weld_between_two_parts_runs_on_across_a_split_face() {
    for (name, a, shift) in SPLIT_TURNS {
        let at = |p: [f64; 3]| -> [f64; 3] {
            std::array::from_fn(|j| p[0] * a[0][j] + p[1] * a[1][j] + p[2] * a[2][j] + shift[j])
        };
        let web = turned(
            &make_box([45.0, 0.0, 10.0], [10.0, LENGTH, 50.0]).unwrap(),
            a,
            shift,
        );
        let base = turned(
            &split_at_42(make_box([0.0; 3], [100.0, LENGTH, 10.0]).unwrap()),
            a,
            shift,
        );
        let (side, web_order) = record_face_at(&web, at([45.0, 50.0, 35.0]));
        let (top, base_order) = record_face_at(&base, at([70.0, 50.0, 10.0]));
        let before = [web.to_smb(false).unwrap(), base.to_smb(false).unwrap()];
        let parts = [(&web, &web_order), (&base, &base_order)];
        let between = |size: Size| {
            Placed::Between(Between {
                parts: [0, 1],
                faces: [side, top],
                line: [at([45.0, 0.0, 10.0]), at([45.0, LENGTH, 10.0])],
                size,
            })
        };
        let bead = weld_among(
            &parts,
            &[between(Size::Legs([LEG, LEG]))],
            0.0,
            &[],
            [End::Square; 2],
        )
        .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        bead.check_solid().unwrap();
        let v = bead.volume(1e-12).unwrap();
        assert!((v - LEG * LEG / 2.0 * LENGTH).abs() <= 1e-5, "{name}: {v}");
        let [inside, past] = [at([40.0, 50.0, 10.5]), at([38.0, 50.0, 10.5])];
        let got = bead.classify_points(&[inside, past]).unwrap();
        assert_eq!(
            got.into_iter().map(Result::unwrap).collect::<Vec<_>>(),
            [PointClass::Inside, PointClass::Outside],
            "{name}"
        );
        let got = weld_among(
            &parts,
            &[between(Size::Legs([LEG, 60.0]))],
            0.0,
            &[],
            [End::Square; 2],
        );
        let Err(Error::TooLarge { size, kind, .. }) = got else {
            panic!("{name}: {:?}", got.map(|_| "a bead"))
        };
        assert_eq!(kind, FitKind::Leg, "{name}");
        assert!((44.0..=45.0).contains(&size), "{name}: fits at {size}");
        assert_eq!(
            [web.to_smb(false).unwrap(), base.to_smb(false).unwrap()],
            before,
            "{name}: a part changed"
        );
    }
}

/// `body` with the bottom edge of a block from z = 13 up (wider than the rod of radius 15 round
/// x = y = 50) imprinted on it: the rod's side, a cylinder from z = 10, is split in two along the
/// circle at z = 13, 3 mm above the rod's foot.
fn rod_split_at_13(body: Body) -> Body {
    let block = make_box([20.0, 20.0, 13.0], [60.0, 60.0, 100.0]).unwrap();
    let (split, changed) = imprint(body, block).unwrap();
    assert!(changed, "the imprint split no face");
    split
}

/// The leg that fits of a leg refusal `got`.
fn leg_fit<T>(got: Result<T, Error>, name: &str) -> f64 {
    let Err(Error::TooLarge { size, kind, .. }) = got else {
        panic!("{name}: {:?}", got.map(|_| "built"))
    };
    assert_eq!(kind, FitKind::Leg, "{name}");
    size
}

/// The beads of legs `legs` round the foot of the rod of `part` (a rod of radius 15 round
/// x = y = 50 standing on a plate at z = 10, as one part), the first leg up the rod, picked at
/// (50, 65, 10) (off the rod's seam, where two edges of the foot meet).
fn round_the_rod_s_foot(part: &Body, legs: [f64; 2]) -> Result<Vec<Body>, Error> {
    let e = edge_at(part, [50.0, 65.0, 10.0]);
    let faces = edge_faces_along(part, e, [0.0, 0.0, 1.0]).unwrap();
    // the plate's top faces up, the rod's side sideways
    let [side, top] = if faces[0].1 > faces[1].1 {
        [faces[1].0, faces[0].0]
    } else {
        [faces[0].0, faces[1].0]
    };
    beads(
        &[part],
        &[Joint::Edge {
            body: 0,
            edge: e,
            legs,
            faces: Some([side, top]),
        }],
        0.0,
    )
}

/// T362: a toe that crosses a split of a curved face runs on onto the next piece, as on a flat
/// one (T205). A rod of radius 15 standing on a plate, as one part, its side split 3 mm above
/// the foot: a bead of legs 6 round the foot runs up the rod past the split (a point at height
/// 4 is inside it, one at 7 outside), and a leg along the rod past its whole side is refused
/// with the leg that fits on the same part with its side whole, not the 3 mm piece.
#[test]
fn a_toe_across_a_split_curved_face_runs_on_onto_the_next_piece() {
    let rod_on_plate = || {
        let rod = solidcore_ops::make_cylinder([50.0, 50.0, 10.0], 15.0, 50.0).unwrap();
        let plate = make_box([0.0; 3], [100.0, 100.0, 10.0]).unwrap();
        union_all(vec![plate, rod]).unwrap()
    };
    let part = rod_split_at_13(rod_on_plate());
    let before = part.to_smb(false).unwrap();
    let got = round_the_rod_s_foot(&part, [LEG, LEG]).unwrap();
    got[0].check_solid().unwrap();
    let classes = got[0]
        .classify_points(&[[50.0, 65.5, 14.0], [50.0, 65.5, 17.0]])
        .unwrap();
    assert_eq!(
        classes.into_iter().map(Result::unwrap).collect::<Vec<_>>(),
        [PointClass::Inside, PointClass::Outside]
    );
    let split = leg_fit(round_the_rod_s_foot(&part, [60.0, LEG]), "split");
    let whole = leg_fit(round_the_rod_s_foot(&rod_on_plate(), [60.0, LEG]), "whole");
    assert!(
        split > 10.0 && (split - whole).abs() <= 1e-3,
        "fits at {split}, {whole} on the whole side"
    );
    assert_eq!(part.to_smb(false).unwrap(), before, "the part changed");
}

/// T362 between two separate parts ([`weld_among`]): a rod of radius 15 standing on a plate, its
/// side split 3 mm above the foot, the rod's side and the plate's top welded round the foot. The
/// toe up the rod crosses the split onto the other piece: the bead is the ring of the triangle of
/// legs 6 round the rod (Pappus), past the split. In place and with both parts turned by 37
/// degrees about z and about (1, 2, 3) and read back from their records, where the pieces'
/// surfaces may no longer be stored alike; neither part changes. In place, a leg along the rod
/// past its whole side is refused with the leg that fits with the rod's side whole.
#[test]
fn a_weld_between_two_parts_runs_on_across_a_split_curved_face() {
    let pappus = LEG * LEG / 2.0 * std::f64::consts::TAU * (15.0 + LEG / 3.0);
    for (name, a, shift) in SPLIT_TURNS {
        let at = |p: [f64; 3]| -> [f64; 3] {
            std::array::from_fn(|j| p[0] * a[0][j] + p[1] * a[1][j] + p[2] * a[2][j] + shift[j])
        };
        let new_rod = || solidcore_ops::make_cylinder([50.0, 50.0, 10.0], 15.0, 50.0).unwrap();
        let rod = turned(&rod_split_at_13(new_rod()), a, shift);
        let plate = turned(&make_box([0.0; 3], [100.0, 100.0, 10.0]).unwrap(), a, shift);
        let (top, plate_order) = record_face_at(&plate, at([30.0, 50.0, 10.0]));
        let before = [rod.to_smb(false).unwrap(), plate.to_smb(false).unwrap()];
        // the rod's side at the foot and the plate's top welded, the first leg up the rod
        let weld = |rod: &Body, legs: [f64; 2]| {
            let (side, rod_order) = record_face_at(rod, at([65.0, 50.0, 11.0]));
            let meet = Placed::Meet(Meet {
                parts: [0, 1],
                faces: [side, top],
                size: Size::Legs(legs),
            });
            weld_among(
                &[(rod, &rod_order), (&plate, &plate_order)],
                &[meet],
                0.0,
                &[],
                [End::Square; 2],
            )
        };
        let bead = weld(&rod, [LEG, LEG]).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        bead.check_solid().unwrap();
        let v = bead.volume(1e-9).unwrap();
        assert!(
            (v - pappus).abs() <= 1e-3 * pappus,
            "{name}: {v} against {pappus}"
        );
        let got = bead
            .classify_points(&[at([65.5, 50.0, 14.0]), at([65.5, 50.0, 17.0])])
            .unwrap();
        assert_eq!(
            got.into_iter().map(Result::unwrap).collect::<Vec<_>>(),
            [PointClass::Inside, PointClass::Outside],
            "{name}"
        );
        // in place only: each refusal round the rod takes minutes (all three turns took 36 min)
        if name == "in place" {
            let split = leg_fit(weld(&rod, [60.0, LEG]), name);
            let whole = leg_fit(weld(&turned(&new_rod(), a, shift), [60.0, LEG]), name);
            assert!(
                split > 10.0 && (split - whole).abs() <= 1e-3,
                "{name}: fits at {split}, {whole} on the whole side"
            );
        }
        assert_eq!(
            [rod.to_smb(false).unwrap(), plate.to_smb(false).unwrap()],
            before,
            "{name}: a part changed"
        );
    }
}

/// A main tube of diameter 40 along z and a branch of 38 along x as two parts, the branch cut
/// by the main so its end is the saddle on the main's side (#24180 W20, the usual weldment),
/// welded round where the branch's side meets the main's ([`Meet`]) with 2 mm legs: the faces
/// open from 90 degrees to `180 - acos(19 / 20)` = 161.81 at the sides. Asked to stop past 135
/// degrees ([`weld_among_within`]), the bead stops four times on the one joint round the saddle,
/// each stop on the one placed joint, inside its joint, the angle's, at 135 degrees within 1e-9
/// rad; the bead is a sound solid and neither tube changes. With no stops asked it is
/// [`weld_among`]'s: the same refusal or the same volume. (Two tubes of one diameter touch, and
/// the kernel finds no joint between them as two parts yet.)
#[test]
fn a_weld_round_a_branch_tube_on_a_main_tube_stops_where_the_faces_open_past_135_degrees() {
    // a quarter turn about y: the cylinder's z axis along x
    let along_x = [
        [0.0, 0.0, -1.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let main = || solidcore_ops::make_cylinder([0.0, 0.0, -60.0], 20.0, 120.0).unwrap();
    let bar = solidcore_ops::make_cylinder([0.0; 3], 19.0, 60.0).unwrap();
    bar.transform(&along_x).unwrap();
    let branch =
        solidcore_ops::boolean::boolean(bar, main(), solidcore_ops::boolean::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
    let main = main();
    let (side, branch_order) = record_face_at(&branch, [40.0, 0.0, 19.0]);
    let (round, main_order) = record_face_at(&main, [-20.0, 0.0, 30.0]);
    let before = [branch.to_smb(false).unwrap(), main.to_smb(false).unwrap()];
    let parts = [(&branch, &branch_order), (&main, &main_order)];
    let joints = [Placed::Meet(Meet {
        parts: [0, 1],
        faces: [side, round],
        size: Size::Legs([2.0; 2]),
    })];
    let limit = 3.0 * std::f64::consts::FRAC_PI_4;
    let ends = [End::Square; 2];
    let wrap = OutsideCorner::Wrap;
    let (bead, stops, ..) =
        weld_among_within(&parts, &joints, 0.0, &[], ends, &[Some(limit)], wrap)
            .unwrap_or_else(|e| panic!("{e:?}"));
    bead.check_solid().unwrap();
    assert_eq!(stops.len(), 4, "{stops:?}");
    for s in &stops {
        assert_eq!(s.placed, 0, "{s:?}");
        assert!(s.at.is_some_and(|at| 0.0 < at && at < 1.0), "{s:?}");
        assert_eq!(s.stop.cause, StopCause::Angle, "{s:?}");
        assert!(
            s.stop.angle <= limit && limit - s.stop.angle < 1e-9,
            "{s:?}"
        );
    }
    let plain = weld_among(&parts, &joints, 0.0, &[], ends);
    let unasked = weld_among_within(&parts, &joints, 0.0, &[], ends, &[], wrap);
    match (plain, unasked) {
        (Ok(a), Ok((b, told, ..))) => {
            assert!(told.is_empty(), "{told:?}");
            assert_eq!(a.volume(1e-9).unwrap(), b.volume(1e-9).unwrap());
        }
        (Err(a), Err(b)) => assert_eq!(format!("{a:?}"), format!("{b:?}")),
        (a, b) => panic!("{a:?} against {b:?}"),
    }
    assert_eq!(
        [branch.to_smb(false).unwrap(), main.to_smb(false).unwrap()],
        before,
        "a tube changed"
    );
}

/// A bead of two halves ([`BeadFace::Halves`]) along the tee's corner, through the foot blend
/// (never the planar bead): the flat bead's triangle, plus the convex half's segment over its
/// half-chord, less the concave half's.
#[test]
fn a_two_half_bead_adds_one_half_and_takes_the_other() {
    let t = tee(0.0);
    let (e, order) = record_edge_at(&t, [45.0, 50.0, 10.0]);
    let run = Run {
        edge: e,
        faces: None,
        size: Size::Legs([LEG, LEG]),
    };
    let triangle = LEG * LEG / 2.0;
    let half_chord = LEG * std::f64::consts::SQRT_2 / 2.0;
    let signed = |h: f64| segment_area(half_chord, h).copysign(h);
    for [a, b] in [[0.6, -0.3], [-0.3, 0.6], [0.5, -0.5]] {
        let face = BeadFace::Halves([a, b]);
        let bead = weld_body(&t, &order, &[run], face, &[], [End::Square; 2]).unwrap();
        bead.check_solid().unwrap();
        let v = bead.volume(1e-12).unwrap();
        let want = (triangle + signed(a) + signed(b)) * LENGTH;
        assert!((v - want).abs() <= 1e-6 * want, "{face:?}: {v} {want}");
    }
}

/// Two beads of two halves in the inside corner at the foot of an L-shaped block on a plate:
/// one body, and on each joint the convex half (`Halves([0.6, 0.0])`'s first) lies on the side
/// of the face listed first, the plate's for one joint and the wall's for the other.
#[test]
fn two_half_beads_join_round_an_inside_corner_with_each_half_on_its_own_face() {
    let plate = make_box([0.0, 0.0, 0.0], [100.0, 100.0, 10.0]).unwrap();
    let long = make_box([40.0, 40.0, 10.0], [20.0, 40.0, 20.0]).unwrap();
    let wide = make_box([40.0, 40.0, 10.0], [40.0, 20.0, 20.0]).unwrap();
    let part = union_all(vec![plate, long, wide]).unwrap();
    // the walls' feet meet in the inside corner at (60, 60, 10)
    let (a, order) = record_edge_at(&part, [60.0, 70.0, 10.0]);
    let (b, _) = record_edge_at(&part, [70.0, 60.0, 10.0]);
    let (floor, _) = record_face_at(&part, [90.0, 90.0, 10.0]);
    let (wall_a, _) = record_face_at(&part, [60.0, 70.0, 20.0]);
    let (wall_b, _) = record_face_at(&part, [70.0, 60.0, 20.0]);
    let runs = [
        Run {
            edge: a,
            faces: Some([floor, wall_a]),
            size: Size::Legs([LEG, LEG]),
        },
        Run {
            edge: b,
            faces: Some([wall_b, floor]),
            size: Size::Legs([LEG, LEG]),
        },
    ];
    let face = BeadFace::Halves([0.6, 0.0]);
    let bead = weld_body(&part, &order, &runs, face, &[], [End::Square; 2]).unwrap();
    bead.check_solid().unwrap();
    // in each joint's section: the floor's toe 6 out along the floor, the wall's 6 up it, the
    // chord's middle at (3, 3) from the root; each half's middle stood 0.3 off its chord
    // (inside the convex half's segment, outside the flat half)
    let off = 0.3 / std::f64::consts::SQRT_2;
    let (on_floor, on_wall) = ([4.5 + off, 1.5 + off], [1.5 + off, 4.5 + off]);
    // joint a runs along y at x = 60, its bead toward +x; joint b along x at y = 60, toward +y
    let at_a = |[out, up]: [f64; 2]| [60.0 + out, 70.0, 10.0 + up];
    let at_b = |[out, up]: [f64; 2]| [70.0, 60.0 + out, 10.0 + up];
    let probes = [at_a(on_floor), at_a(on_wall), at_b(on_wall), at_b(on_floor)];
    let got: Vec<PointClass> = bead
        .classify_points(&probes)
        .unwrap()
        .into_iter()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        got,
        [
            PointClass::Inside,
            PointClass::Outside,
            PointClass::Inside,
            PointClass::Outside
        ]
    );
}

/// A half past its bound is refused naming that half ([`FitKind::SagittaFirstHalf`],
/// [`FitKind::SagittaSecondHalf`]) with the height that fits it, a magnitude below the half's
/// bound on its half-chord; a retry at it, the other half as asked, builds. The error says which
/// half.
#[test]
#[allow(clippy::disallowed_methods)] // the bounds' closed forms
fn a_two_half_bead_past_its_bound_names_the_half() {
    let t = tee(0.0);
    let (e, order) = record_edge_at(&t, [45.0, 50.0, 10.0]);
    let runs = [Run {
        edge: e,
        faces: None,
        size: Size::Legs([LEG, LEG]),
    }];
    let square = [End::Square; 2];
    // the half-chord 3 sqrt 2, the toes at 45 degrees: a concave half below a quarter of the
    // chord times tan(22.5), a convex one below the capped half circle on its half-chord
    let quarter = LEG * std::f64::consts::SQRT_2 / 4.0;
    let capped = half_circle_bound(quarter * 2.0);
    let concave = quarter * (std::f64::consts::PI / 8.0).tan();
    for (face, kind, bound) in [
        (
            BeadFace::Halves([0.3, -5.0]),
            FitKind::SagittaSecondHalf,
            concave,
        ),
        (
            BeadFace::Halves([-5.0, 0.3]),
            FitKind::SagittaFirstHalf,
            concave,
        ),
        // a little under the half circle is one piece's limit (its weight's floor): refused
        // naming the half, and its retry at the fit builds
        (
            BeadFace::Halves([0.3, 20.0]),
            FitKind::SagittaSecondHalf,
            capped,
        ),
    ] {
        let got = weld_body(&t, &order, &runs, face, &[], square);
        let Err(
            e @ Error::TooLarge {
                size, kind: got, ..
            },
        ) = got
        else {
            panic!("{face:?}: {got:?}")
        };
        assert_eq!(got, kind, "{face:?}");
        assert!(size > 0.0 && size <= bound, "{face:?}: {size} {bound}");
        assert!(e.to_string().contains(kind.word()), "{face:?}: {e}");
        let BeadFace::Halves([a, b]) = face else {
            panic!("{face:?}")
        };
        let retry = match kind {
            FitKind::SagittaFirstHalf => BeadFace::Halves([size.copysign(a), b]),
            _ => BeadFace::Halves([a, size.copysign(b)]),
        };
        weld_body(&t, &order, &runs, retry, &[], square).unwrap();
    }
}

/// Two beads of two halves round the outside corner at a block's foot on a plate, wrapped
/// round it: one body, the halves split at the chord's middle in the wrap too (so the kink is
/// an edge, and the body is sound), and along each side and halfway round the corner the
/// convex half (`Halves([0.4, -0.2])`'s first) on the floor, the face listed first, and the
/// concave half on the wall.
#[test]
fn two_half_beads_wrap_round_an_outside_corner_with_each_half_on_its_own_face() {
    let plate = make_box([0.0, 0.0, 0.0], [100.0, 100.0, 10.0]).unwrap();
    let block = make_box([40.0, 40.0, 10.0], [20.0, 20.0, 20.0]).unwrap();
    let part = union_all(vec![plate, block]).unwrap();
    let (a, order) = record_edge_at(&part, [50.0, 40.0, 10.0]);
    let (b, _) = record_edge_at(&part, [40.0, 50.0, 10.0]);
    let (floor, _) = record_face_at(&part, [10.0, 10.0, 10.0]);
    let (wall_a, _) = record_face_at(&part, [50.0, 40.0, 20.0]);
    let (wall_b, _) = record_face_at(&part, [40.0, 50.0, 20.0]);
    let run = |edge, wall| Run {
        edge,
        faces: Some([floor, wall]),
        size: Size::Legs([LEG, LEG]),
    };
    let face = BeadFace::Halves([0.4, -0.2]);
    let runs = [run(a, wall_a), run(b, wall_b)];
    let bead = weld_body(&part, &order, &runs, face, &[], [End::Square; 2]).unwrap();
    bead.check_solid().unwrap();
    // in a section: the floor half's middle 0.2 off its chord (inside its convex segment), the
    // wall half's middle on its chord (outside: the concave half dips 0.2 below it there)
    let off = 0.2 / std::f64::consts::SQRT_2;
    let (on_floor, on_wall) = ([4.5 + off, 1.5 + off], [1.5, 4.5]);
    let diagonal = std::f64::consts::FRAC_1_SQRT_2;
    let sections: [&dyn Fn([f64; 2]) -> [f64; 3]; 3] = [
        &|[out, up]| [50.0, 40.0 - out, 10.0 + up],
        &|[out, up]| [40.0 - out, 50.0, 10.0 + up],
        &|[out, up]| [40.0 - out * diagonal, 40.0 - out * diagonal, 10.0 + up],
    ];
    for (i, at) in sections.iter().enumerate() {
        let got: Vec<PointClass> = bead
            .classify_points(&[at(on_floor), at(on_wall)])
            .unwrap()
            .into_iter()
            .map(Result::unwrap)
            .collect();
        assert_eq!(
            got,
            [PointClass::Inside, PointClass::Outside],
            "section {i}"
        );
    }
}

/// Sized by its throat, a concave half past its bound is refused with a fit that holds at the
/// same throat (#29353): the half's dip grows the throat's legs, so the kernel's fit at the legs
/// it built (about 0.79 for a 3 mm throat and a 1.2 deep half: legs about 5.4) shrinks the legs
/// to about 4.9, where about 0.72 fits, and would be refused again. The named fit is below that,
/// and a retry at it, still sized by the throat, builds, for either half.
#[test]
fn a_concave_half_sized_by_its_throat_is_refused_with_a_fit_at_that_throat() {
    let t = tee(0.0);
    let (e, order) = record_edge_at(&t, [45.0, 50.0, 10.0]);
    let runs = [Run {
        edge: e,
        faces: None,
        size: Size::Throat(3.0),
    }];
    let square = [End::Square; 2];
    for (face, kind) in [
        (BeadFace::Halves([-1.2, 0.0]), FitKind::SagittaFirstHalf),
        (BeadFace::Halves([0.2, -1.2]), FitKind::SagittaSecondHalf),
    ] {
        let got = weld_body(&t, &order, &runs, face, &[], square);
        let Err(Error::TooLarge {
            size, kind: got, ..
        }) = got
        else {
            panic!("{face:?}: {got:?}")
        };
        assert_eq!(got, kind, "{face:?}");
        assert!(size > 0.0 && size < 0.75, "{face:?}: {size}");
        let BeadFace::Halves([a, b]) = face else {
            panic!("{face:?}")
        };
        let retry = match kind {
            FitKind::SagittaFirstHalf => BeadFace::Halves([-size, b]),
            _ => BeadFace::Halves([a, -size]),
        };
        weld_body(&t, &order, &runs, retry, &[], square).unwrap();
    }
}

/// A weld of a face size (mm) to try.
type Weld<'a> = &'a dyn Fn(f64) -> Result<Body, Error>;

/// A concave arc sized by its throat is refused with the fit at that throat, whatever depth was
/// asked (#31456), on one part and between two. At 90 degrees the throat a and the dip h give a
/// chord of 2 (a + h) and toes of 45 degrees, so h stays below (a + h) tan(22.5) =
/// (a + h) (sqrt 2 - 1): h = a / sqrt 2, 2.1213 for a = 3.
#[test]
fn a_concave_arc_sized_by_its_throat_is_refused_with_the_fit_at_that_throat() {
    let t = tee(0.0);
    let (e, order) = record_edge_at(&t, [45.0, 50.0, 10.0]);
    let runs = [Run {
        edge: e,
        faces: None,
        size: Size::Throat(3.0),
    }];
    let web = make_box([45.0, 0.0, 10.0], [10.0, LENGTH, 50.0]).unwrap();
    let base = make_box([0.0; 3], [100.0, LENGTH, 10.0]).unwrap();
    let (side, web_order) = record_face_at(&web, [45.0, 50.0, 35.0]);
    let (top, base_order) = record_face_at(&base, [30.0, 50.0, 10.0]);
    let parts = [(&web, &web_order), (&base, &base_order)];
    let between = [Placed::Between(Between {
        parts: [0, 1],
        faces: [side, top],
        line: [[45.0, 0.0, 10.0], [45.0, LENGTH, 10.0]],
        size: Size::Throat(3.0),
    })];
    let square = [End::Square; 2];
    let on_one = |h: f64| weld_body(&t, &order, &runs, BeadFace::Arc(h), &[], square);
    let on_two = |h: f64| weld_among(&parts, &between, BeadFace::Arc(h), &[], square);
    let builds = [("one part", &on_one as Weld), ("two parts", &on_two)];
    let want = 3.0 * std::f64::consts::FRAC_1_SQRT_2;
    for (name, weld) in builds {
        for asked in [2.2, 3.0, 20.0] {
            let got = weld(-asked);
            let Err(Error::TooLarge {
                size,
                kind: FitKind::Sagitta,
                ..
            }) = got
            else {
                panic!("{name} {asked}: {got:?}")
            };
            assert!((size - want).abs() <= 1e-8, "{name} {asked}: {size}");
            weld(-size)
                .unwrap_or_else(|err| panic!("{name} {asked}: at {size}: {err:?}"))
                .check_solid()
                .unwrap();
        }
        // a depth that fits still builds
        weld(-2.0).unwrap();
    }
}

/// Beside a bead sized by its throat, one sized by its legs keeps its own bound (#31456). With
/// the throat 3 (bound 3 / sqrt 2 = 2.1213), legs of 6 have a chord of 6 sqrt 2 and take
/// 3 sqrt 2 tan(22.5) = 6 - 3 sqrt 2 = 1.7574, the smaller: it is named as it is. Legs of 7.4
/// take 7.4 - 3.7 sqrt 2 = 2.1674, named first at a depth of 3 and too deep for the throat: the
/// throat's bound is named.
#[test]
fn a_concave_arc_s_fit_is_the_least_of_a_throat_s_and_the_legs_beside_it() {
    let t = tee(0.0);
    let (left, order) = record_edge_at(&t, [45.0, 50.0, 10.0]);
    let (right, _) = record_edge_at(&t, [55.0, 50.0, 10.0]);
    let run = |edge, size| Run {
        edge,
        faces: None,
        size,
    };
    let root = std::f64::consts::SQRT_2;
    for (leg, want) in [(6.0, 6.0 - 3.0 * root), (7.4, 3.0 / root)] {
        let runs = [
            run(left, Size::Throat(3.0)),
            run(right, Size::Legs([leg; 2])),
        ];
        let weld = |h: f64| weld_body(&t, &order, &runs, BeadFace::Arc(h), &[], [End::Square; 2]);
        let got = weld(-3.0);
        let Err(Error::TooLarge {
            size,
            kind: FitKind::Sagitta,
            ..
        }) = got
        else {
            panic!("{leg}: {got:?}")
        };
        assert!((size - want).abs() <= 1e-8, "{leg}: {size} against {want}");
        weld(-size).unwrap_or_else(|err| panic!("{leg}: at {size}: {err:?}"));
    }
}

/// [`legs_and_throat`] gives no sizes for halves the build refuses between two planes (#29353),
/// as for an arc past its bound: 5 mm legs at 90 degrees take a 2 mm convex half on neither
/// side (its half circle's bound there is about 1.68), by legs or by the throat of those legs,
/// and take a 1 mm one.
#[test]
fn legs_and_throat_gives_no_sizes_for_a_half_past_its_bound() {
    let right = std::f64::consts::FRAC_PI_2;
    let throat = 5.0 / std::f64::consts::SQRT_2;
    for face in [BeadFace::Halves([2.0, 0.0]), BeadFace::Halves([0.0, 2.0])] {
        assert_eq!(
            legs_and_throat(Size::Legs([5.0; 2]), right, face),
            None,
            "{face:?}"
        );
        assert_eq!(
            legs_and_throat(Size::Throat(throat), right, face),
            None,
            "{face:?}"
        );
    }
    let (legs, a) =
        legs_and_throat(Size::Legs([5.0; 2]), right, BeadFace::Halves([1.0, 0.0])).unwrap();
    assert_eq!(legs, [5.0; 2]);
    assert!((a - throat).abs() <= 1e-12, "{a}");
    assert!(legs_and_throat(Size::Throat(throat), right, BeadFace::Halves([1.0, 0.0])).is_some());
}

/// Beads round two ribs that cross run into each other (tangency-labs/solidcraft#46272): on a base
/// a rib `w` wide along x from -80 to 80, another along y halved over it, so that its foot stands
/// from w / 2 to 80 each way. With legs of a * sqrt(2) a bead holds a * a to the millimetre: two of
/// 160 beside the first rib, four of 80 - w / 2 beside the other. For w = 8, a = 3 that is
/// 9 * (2 * 160 + 4 * 76) = 5616, for w = 6, a = 2 it is 4 * (2 * 160 + 4 * 77) = 2512. An end
/// of each of the four lies in a long one, against the first rib's side, so the beads have edges
/// in common and a point of a bead's end can lie inside the other. Each stays a solid of its
/// own, in whatever order they are asked for; what two hold in common is the caller's to join.
#[test]
fn beads_that_run_into_each_other_stay_solids_of_their_own() {
    let sizes = [(8.0, 3.0, 5616.0), (6.0, 2.0, 2512.0)];
    for ((w, a, want), m) in sizes.into_iter().flat_map(|s| [(s, 0.0), (s, 600.0)]) {
        let (half, leg) = (w / 2.0, a * std::f64::consts::SQRT_2);
        let cut = |from: [f64; 3], size: [f64; 3], tool: [f64; 3]| {
            let (whole, notch) = (make_box(from, size), make_box(tool, [w, w, 25.0]));
            let op = solidcore_ops::BooleanOp::Subtract;
            solidcore_ops::boolean::boolean(whole.unwrap(), notch.unwrap(), op)
                .unwrap()
                .unwrap()
        };
        let base = make_box([-100.0, m - 100.0, 0.0], [200.0, 200.0, 10.0]).unwrap();
        let notch = |z: f64| [-half, m - half, z];
        let along_x = cut([-80.0, m - half, 10.0], [160.0, w, 50.0], notch(35.0));
        let along_y = cut([-half, m - 80.0, 10.0], [w, 160.0, 50.0], notch(10.0));
        let (top, base_order) = record_face_at(&base, [50.0, m + 50.0, 10.0]);
        let (_, x_order) = along_x.to_record().unwrap();
        let (_, y_order) = along_y.to_record().unwrap();
        let parts = [
            (&along_x, &x_order),
            (&along_y, &y_order),
            (&base, &base_order),
        ];
        let between = |part: usize, on: [f64; 3], line: [[f64; 3]; 2]| {
            let (side, _) = record_face_at(parts[part].0, on);
            Placed::Between(Between {
                parts: [part, 2],
                faces: [side, top],
                line,
                size: Size::Legs([leg, leg]),
            })
        };
        let mut joints = Vec::new();
        for s in [-half, half] {
            let at = |x: f64| [x, m + s, 10.0];
            joints.push(between(0, [50.0, m + s, 20.0], [at(-80.0), at(80.0)]));
        }
        for s in [-half, half] {
            for way in [-1.0, 1.0] {
                let at = |y: f64| [s, m + way * y, 10.0];
                joints.push(between(1, [s, m + 50.0, 50.0], [at(half), at(80.0)]));
            }
        }
        for first in 0..joints.len() {
            for back in [false, true] {
                let mut order = joints.clone();
                order.rotate_left(first);
                if back {
                    order.reverse();
                }
                let name =
                    format!("{w} wide, a {a}, about y = {m}, from joint {first}, back {back}");
                let made = weld_among(&parts, &order, 0.0, &[], [End::Square; 2])
                    .unwrap_or_else(|e| panic!("{name}: {e:?}"));
                let v = made.volume(1e-9);
                let v = v.unwrap_or_else(|e| panic!("{name}: {e:?}"));
                assert!((v - want).abs() <= 1e-3, "{name}: {v}");
                assert_eq!(made.solid_count().unwrap(), 6, "{name}");
            }
        }
    }
}

/// The crossing beads above (w = 8, a = 3: 5616) in one weld with others that are joined to them.
/// Either a bead whose leg of 6 runs on over a round ([`section_over_the_round`], 60 long), beside a
/// web clear of the ribs, or the two beads that wrap round a corner of a bar: two of 9 x 20 and,
/// round the corner, a quarter cone of pi / 12 of the leg cubed. Each crossing bead is kept,
/// whichever joints come first, and the corner beads' flat faces are stored as planes, as a union
/// stores those of a body it adds.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn beads_that_cross_are_kept_beside_one_over_a_round_and_two_at_a_corner() {
    let leg = 3.0 * std::f64::consts::SQRT_2;
    let cut = |from: [f64; 3], size: [f64; 3], tool: [f64; 3]| {
        let (whole, notch) = (make_box(from, size), make_box(tool, [8.0, 8.0, 25.0]));
        let op = solidcore_ops::BooleanOp::Subtract;
        solidcore_ops::boolean::boolean(whole.unwrap(), notch.unwrap(), op)
            .unwrap()
            .unwrap()
    };
    let base = make_box([-100.0, -100.0, 0.0], [200.0, 200.0, 10.0]).unwrap();
    let along_x = cut([-80.0, -4.0, 10.0], [160.0, 8.0, 50.0], [-4.0, -4.0, 35.0]);
    let along_y = cut([-4.0, -80.0, 10.0], [8.0, 160.0, 50.0], [-4.0, -4.0, 10.0]);
    let web = make_box([45.0, 20.0, 10.0], [10.0, 60.0, 8.0]).unwrap();
    let e = edge_at(&web, [45.0, 50.0, 18.0]);
    solidcore_ops::blend(
        &web,
        solidcore_ops::Blend::Round,
        &[e],
        &[3.0],
        &[],
        solidcore_ops::Corners::Filled,
    )
    .unwrap();
    let bar = make_box([-60.0, -60.0, 10.0], [20.0, 20.0, 20.0]).unwrap();
    let (top, base_order) = record_face_at(&base, [90.0, 90.0, 10.0]);
    let orders = [&along_x, &along_y, &web, &bar].map(|b| b.to_record().unwrap().1);
    let parts = [
        (&along_x, &orders[0]),
        (&along_y, &orders[1]),
        (&web, &orders[2]),
        (&bar, &orders[3]),
        (&base, &base_order),
    ];
    let between = |part: usize, on: [f64; 3], line: [[f64; 3]; 2], leg: f64| {
        let (side, _) = record_face_at(parts[part].0, on);
        Placed::Between(Between {
            parts: [part, 4],
            faces: [side, top],
            line,
            size: Size::Legs([leg, leg]),
        })
    };
    let mut ribs = Vec::new();
    for s in [-4.0, 4.0] {
        let line = [[-80.0, s, 10.0], [80.0, s, 10.0]];
        ribs.push(between(0, [50.0, s, 20.0], line, leg));
        for way in [-1.0, 1.0] {
            let line = [[s, 4.0 * way, 10.0], [s, 80.0 * way, 10.0]];
            ribs.push(between(1, [s, 50.0, 50.0], line, leg));
        }
    }
    let over_the_round = between(
        2,
        [45.0, 50.0, 12.0],
        [[45.0, 20.0, 10.0], [45.0, 80.0, 10.0]],
        LEG,
    );
    let corner = [-60.0, -60.0, 10.0];
    let round_the_corner = [
        ([-50.0, -60.0, 20.0], [-40.0, -60.0, 10.0]),
        ([-60.0, -50.0, 20.0], [-60.0, -40.0, 10.0]),
    ]
    .map(|(on, end)| between(3, on, [corner, end], leg));
    let quarter = std::f64::consts::PI / 12.0 * leg.powi(3);
    // the middle of each corner bead's own face, sloped and flat
    let out = leg / 2.0;
    let slopes = vec![
        [-50.0, -60.0 - out, 10.0 + out],
        [-60.0 - out, -50.0, 10.0 + out],
    ];
    for (name, more, want, flat) in [
        (
            "over a round",
            vec![over_the_round],
            60.0 * section_over_the_round(),
            vec![],
        ),
        (
            "at a corner",
            round_the_corner.to_vec(),
            2.0 * 9.0 * 20.0 + quarter,
            slopes,
        ),
    ] {
        for first in [false, true] {
            let order = if first {
                [more.clone(), ribs.clone()].concat()
            } else {
                [ribs.clone(), more.clone()].concat()
            };
            let made = weld_among(&parts, &order, 0.0, &[], [End::Square; 2])
                .unwrap_or_else(|e| panic!("{name}, first {first}: {e:?}"));
            let v = made.volume(1e-9).unwrap();
            let solids = made.solid_count().unwrap();
            assert!(
                (v - 5616.0 - want).abs() <= 1e-3,
                "{name}, first {first}: {v} in {solids}, not {}",
                5616.0 + want
            );
            assert_eq!(solids, 7, "{name}, first {first}");
            let record = made.to_record().unwrap().0;
            for &p in &flat {
                let face = &record.faces[record_face_at(&made, p).0].surface;
                assert!(
                    matches!(face, solidcore_record::brep::Surface::Plane { .. }),
                    "{name}, first {first}: {face:?} at {p:?}"
                );
            }
        }
    }
}
