//! Untrim against closed forms (moved from SolidCraft's untrim tests), on the corpus's bodies:
//! a 20 x 20 sheet with a round hole r 4 (`cov-untrim-sheet-hole-in-place`), the block
//! 20 x 20 x 10 with that hole through it (`cov-untrim-solid-top-face-copied-out`, its record face
//! 0 the top z = 10) and a quarter cylinder r 10, 20 high, with a window
//! (`cov-untrim-cylinder-sheet-hole-in-place`). In each record, face 0's outer loop has edges
//! 0-3 and its hole edge 4 (4-7 on the cylinder). The corpus's own cases are checked against the
//! rig's area and counts.
// The closed forms use pi; the tests compute them, not ops.
#![allow(clippy::disallowed_methods, clippy::unwrap_used, clippy::panic)]

use std::f64::consts::PI;

use super::*;
use crate::boolean::{boolean, BooleanOp};
use crate::stitch::{gather, stitch};
use crate::test_corpus::{
    area, entry, kernel_order, operand, raw_counts, rel, rig, rig_fixes, valid,
};
use crate::trim::remove_faces;
use crate::{make_box, make_cylinder, make_sphere, make_torus};

const SHEET: &str = "surfaces/cov-untrim-sheet-hole-in-place";
const BLOCK: &str = "surfaces/cov-untrim-solid-top-face-copied-out";
const QUARTER: &str = "surfaces/cov-untrim-cylinder-sheet-hole-in-place";

/// The whole square, and the square less the hole.
const SQUARE: f64 = 400.0;
const HOLED: f64 = 400.0 - 16.0 * PI;

fn sheet() -> (Body, Order) {
    operand(SHEET, "b1")
}

fn block() -> (Body, Order) {
    operand(BLOCK, "b12")
}

/// One face of `want` area, valid.
fn one_face(what: &str, b: &Body, want: f64) {
    rig_fixes();
    valid(what, b);
    assert_eq!(b.counts().unwrap()[0], 1, "{what}: faces");
    let a = area(b);
    assert!(rel(a, want) < 1e-9, "{what}: area {a} vs {want}");
}

#[test]
fn a_sheets_holes_go_in_place() {
    let (b, o) = sheet();
    let all = untrim_face(&b, &o, 0, Holes::All, false, true).unwrap();
    one_face("every hole", &all, SQUARE);
    let one = untrim_face(&b, &o, 0, Holes::Along(&[4]), false, true).unwrap();
    one_face("the hole along edge 4", &one, SQUARE);
}

/// The outer boundary back on the plane's box of the face's span, the hole kept or gone.
#[test]
fn a_sheets_outer_boundary_goes_back() {
    let (b, o) = sheet();
    let kept = untrim_face(&b, &o, 0, Holes::Along(&[]), true, true).unwrap();
    one_face("hole kept", &kept, HOLED);
    let gone = untrim_face(&b, &o, 0, Holes::All, true, true).unwrap();
    one_face("holes gone", &gone, SQUARE);
    assert_eq!(gone.counts().unwrap(), [1, 4, 4]);
}

/// Two slots from the bottom of a vertical sheet. Reproduce the offset's independent
/// rounding of the U minimum: the trim starts one spacing of the width below zero,
/// while the underlying plane starts at zero.
#[test]
fn two_notches_with_a_rounded_outer_trim() {
    use crate::trim::{trim_sheet_by_solid, SolidKeep};
    use solidcore::geom::extent2d::Extent2d;
    use solidcore::math::{Vec2, Vec3};
    use solidcore::surface::plane::Plane;
    use solidcore::topology::brep::sheet::sheet_on;

    rig_fixes();
    for width in [8100.0_f64, 9000.0, 9900.0] {
        let scale = width / 9000.0;
        let mut k = Kernel::default();
        let bounds = |u| Extent2d::from_bounds(u, 400.0 * scale, width, 2400.0 * scale);
        let plane = Plane::new(
            Point3::new(0.0, 3000.0 * scale, 0.0),
            Vec3::X,
            Vec3::Z,
            Vec2::new(1.0, 1.0),
            &bounds(width - width.next_up()),
        );
        let mut wall = Body::new(sheet_on(&mut k, Surface::from(plane), 1e-5).unwrap().0);
        for x in [2800.0, 5800.0] {
            let tool = make_box(
                [x * scale, 0.0, 0.0],
                [400.0 * scale, width, 1800.0 * scale],
            )
            .unwrap();
            wall = trim_sheet_by_solid(&wall, &tool, SolidKeep::Side([0.0; 3])).unwrap();
        }
        let order = wall.own_order();
        let face = *order.faces.first().unwrap();
        let set_min = |u| {
            let mut b = wall.lock();
            let f = b.face_mut(face).unwrap();
            f.uv_domain = bounds(u);
            let surface = f.surface.as_mut().unwrap();
            surface.adjust_step_uv_domain(&k, &f.uv_domain).unwrap();
        };
        set_min(0.0);
        one_face("notched", &wall, 16_880_000.0 * scale * scale);
        for in_place in [true, false] {
            let whole = untrim_face(&wall, &order, 0, Holes::All, Outer::Span, in_place).unwrap();
            one_face("restored", &whole, 18_000_000.0 * scale * scale);
            assert_eq!(whole.counts().unwrap(), [1, 4, 4]);
        }
        // A trim a millimetre outside the plane is genuinely invalid.
        set_min(1.0);
        for in_place in [true, false] {
            assert_outside_surface(&wall, &order, in_place);
        }
    }
}

/// Ops maps topology failures to a shared status. Check the kernel's exact
/// refusal retained by the session as well.
fn assert_outside_surface(wall: &Body, order: &Order, in_place: bool) {
    use solidcore::error::topology::TopologyFailure;

    let error = untrim_face(wall, order, 0, Holes::All, Outer::Span, in_place).unwrap_err();
    assert!(error.is_generic_kernel_failure());
    let expected = solidcore::SolidError::topology(
        "topology::brep::p8",
        TopologyFailure::UvDomainOutsideSurface,
    );
    assert_eq!(
        crate::session::take_failure_detail(),
        Some(expected.to_string())
    );
}

/// Reproject a turned wall from its edges a kilometre away. Moving the
/// plane's lower bound by even a nanometre is a real cut.
#[test]
fn untrim_distant_plane_distinguishes_projection_from_a_cut() {
    use solidcore::geom::extent2d::Extent2d;
    use solidcore::math::{Vec2, Vec3};
    use solidcore::surface::plane::Plane;
    use solidcore::topology::brep::sheet::sheet_on;
    use solidcore::topology::trimming_tools::clear_uv_trim_curves;

    rig_fixes();
    let mut k = Kernel::default();
    let bounds = |u| Extent2d::from_bounds(u, 0.0, 90.0, 20.0);
    let (sin, cos) = solidcore::math::det::sin_cos(17.0_f64.to_radians());
    let plane = Plane::new(
        Point3::new(1_000_000.0, -2222.2, 777.7),
        Vec3::new(cos, sin, 0.0),
        Vec3::Z,
        Vec2::new(1.0, 1.0),
        &bounds(0.0),
    );
    let (mut b, f) = sheet_on(&mut k, Surface::from(plane), 1e-5).unwrap();
    clear_uv_trim_curves(&mut b, f).unwrap();
    let wall = Body::new(b);
    let order = wall.own_order();
    for in_place in [true, false] {
        let whole = untrim_face(&wall, &order, 0, Holes::All, Outer::Span, in_place).unwrap();
        one_face("distant wall", &whole, 90.0 * 20.0);
    }
    for cut in [1e-6, 1e-4, 1e-2, 1.0] {
        {
            let mut b = wall.lock();
            let face = b.face_mut(f).unwrap();
            face.uv_domain = bounds(cut);
            face.surface
                .as_mut()
                .unwrap()
                .adjust_step_uv_domain(&k, &face.uv_domain)
                .unwrap();
        }
        for in_place in [true, false] {
            assert_outside_surface(&wall, &order, in_place);
        }
    }

    // Translating an XY plane along its normal adds no rounding to X or Y
    // projection, so a real cut in U must still be rejected.
    let shifted = Plane::new(
        Point3::new(0.0, 0.0, 1e12),
        Vec3::X,
        Vec3::Y,
        Vec2::new(1.0, 1.0),
        &bounds(0.0),
    );
    let (mut b, f) = sheet_on(&mut k, Surface::from(shifted), 1e-5).unwrap();
    clear_uv_trim_curves(&mut b, f).unwrap();
    let shifted_wall = Body::new(b);
    let shifted_order = shifted_wall.own_order();
    for in_place in [true, false] {
        let whole = untrim_face(
            &shifted_wall,
            &shifted_order,
            0,
            Holes::All,
            Outer::Span,
            in_place,
        )
        .unwrap();
        one_face("normal-shifted wall", &whole, 90.0 * 20.0);
    }
    {
        let mut b = shifted_wall.lock();
        let face = b.face_mut(f).unwrap();
        face.uv_domain = bounds(1e-3);
        face.surface
            .as_mut()
            .unwrap()
            .adjust_step_uv_domain(&k, &face.uv_domain)
            .unwrap();
    }
    for in_place in [true, false] {
        assert_outside_surface(&shifted_wall, &shifted_order, in_place);
    }
}

/// A box across the bottom of a quarter cylinder removes a notch but leaves both
/// angular ends and both heights. The restored area is a quarter turn times r × h.
#[test]
fn a_notched_cylinder_keeps_its_angular_span() {
    use crate::trim::{trim_sheet_by_solid, SolidKeep};

    let (b, o) = operand(QUARTER, "b10");
    let quarter = untrim_face(&b, &o, 0, Holes::All, Outer::Span, false).unwrap();
    let cutter = make_box([3.0, -11.0, -1.0], [3.0, 22.0, 6.0]).unwrap();
    let cut = trim_sheet_by_solid(&quarter, &cutter, SolidKeep::Side([0.0; 3])).unwrap();
    let removed = 5.0 * 10.0 * (0.3_f64.acos() - 0.6_f64.acos());
    one_face("notched cylinder", &cut, 100.0 * PI - removed);
    for in_place in [true, false] {
        let whole =
            untrim_face(&cut, &cut.own_order(), 0, Holes::All, Outer::Span, in_place).unwrap();
        one_face("quarter cylinder", &whole, 100.0 * PI);
    }
}

/// A solid's top face copied out, its hole taken away or its outer boundary put back.
#[test]
fn a_solids_face_comes_out() {
    let (b, o) = block();
    let all = untrim_face(&b, &o, 0, Holes::All, false, false).unwrap();
    one_face("every hole", &all, SQUARE);
    let one = untrim_face(&b, &o, 0, Holes::Along(&[4]), false, false).unwrap();
    one_face("the hole along edge 4", &one, SQUARE);
    let kept = untrim_face(&b, &o, 0, Holes::Along(&[]), true, false).unwrap();
    one_face("hole kept", &kept, HOLED);
    let gone = untrim_face(&b, &o, 0, Holes::All, true, false).unwrap();
    one_face("holes gone", &gone, SQUARE);
}

/// In the solid, the hole's edges are the bore's too: no hole of a sheet.
#[test]
fn a_hole_of_a_solid_stays_in_place() {
    let (b, o) = block();
    assert!(matches!(
        untrim_face(&b, &o, 0, Holes::All, false, true),
        Err(Error::Unsupported(_))
    ));
}

#[test]
fn bad_asks_are_refused() {
    let (b, o) = sheet();
    let refused = |face, holes, outer| untrim_face(&b, &o, face, holes, outer, true).err();
    assert_eq!(
        refused(1, Holes::All, false),
        Some(Error::Argument),
        "no face 1"
    );
    assert_eq!(
        refused(0, Holes::Along(&[]), false),
        Some(Error::Argument),
        "nothing to do"
    );
    assert_eq!(
        refused(0, Holes::Along(&[99]), false),
        Some(Error::Argument),
        "no edge 99"
    );
    // edge 0 is on the outer loop, no hole
    assert_eq!(
        refused(0, Holes::Along(&[0]), false),
        Some(Error::Argument),
        "edge on no hole"
    );
}

/// The body untrimmed is never changed.
#[test]
fn the_body_stays_as_it_was() {
    let (b, o) = block();
    let was = b.counts().unwrap();
    let _ = untrim_face(&b, &o, 0, Holes::All, true, false);
    let _ = untrim_face(&b, &o, 0, Holes::All, false, true);
    assert_eq!(b.counts().unwrap(), was);
}

/// A corpus case: the traced untrim on its operand, against the rig's area and the result
/// record's counts.
fn corpus_case(case: &str, operand_name: &str) {
    rig_fixes();
    let e = entry(case);
    let call = e["calls"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["op"] == "untrim_face")
        .unwrap();
    let p = &call["params"];
    assert!(p["holes"].is_null(), "{case}: every hole");
    let face = usize::try_from(p["face"]["picked"][0]["index"].as_u64().unwrap()).unwrap();
    let (outer, in_place) = (
        p["outer"].as_bool().unwrap(),
        p["in_place"].as_bool().unwrap(),
    );
    let (b, o) = operand(case, operand_name);
    let r = untrim_face(&b, &o, face, Holes::All, outer, in_place).unwrap();
    valid(case, &r);
    let (a, m) = (area(&r), rig(&e));
    println!(
        "{case}: area {a} (rig {}), counts {:?} (rig raw {:?})",
        m.area,
        r.counts().unwrap(),
        raw_counts(&e)
    );
    assert!(rel(a, m.area) < 1e-9, "{case}: area {a} vs rig {}", m.area);
    assert_eq!(r.counts().unwrap(), raw_counts(&e), "{case}: counts");
}

/// The whole square, 400, one plane face with its 4 outer edges free.
#[test]
fn corpus_untrim_sheet_hole_in_place() {
    corpus_case(SHEET, "b1");
}

/// The block's top copied out without its hole: 400.
#[test]
fn corpus_untrim_solid_top_face_copied_out() {
    corpus_case(BLOCK, "b12");
}

/// The quarter cylinder whole again: (pi / 2) 10 20 = 100 pi, its two arcs and two rulings.
#[test]
fn corpus_untrim_cylinder_sheet_hole_in_place() {
    corpus_case(QUARTER, "b10");
    let (b, o) = operand(QUARTER, "b10");
    let r = untrim_face(&b, &o, 0, Holes::All, false, true).unwrap();
    assert!(rel(area(&r), 100.0 * PI) < 1e-9);
}

/// A body whose face and edge lists are not in id order (as an importer may leave them): the
/// record's face and hole edge are the body's own, not those of a renumbered copy.
#[test]
fn lists_out_of_id_order_untrim_the_face_asked() {
    let (b, o) = block();
    {
        let mut g = b.lock();
        let mut faces = g.face_list().to_vec();
        faces.reverse();
        g.set_face_list(faces).unwrap();
        let mut edges = g.edge_list().to_vec();
        edges.reverse();
        g.set_edge_list(edges).unwrap();
    }
    let o = Order {
        split_edges: 0,
        faces: o.faces.iter().rev().copied().collect(),
        edges: o.edges.iter().rev().copied().collect(),
        vertices: o.vertices.clone(),
    };
    let (top, hole) = (o.faces.len() - 1, o.edges.len() - 1 - 4);
    let one = untrim_face(&b, &o, top, Holes::Along(&[hole]), false, false).unwrap();
    one_face("the hole along the reversed edge 4", &one, SQUARE);
    let kept = untrim_face(&b, &o, top, Holes::Along(&[]), true, false).unwrap();
    one_face("the reversed top, hole kept", &kept, HOLED);
}

/// The quarter cylinder (r 10, 20 high, angles 0 to 90 degrees) with its outer boundary full:
/// the cylinder closes round its axis, so the face goes all the way round, its height kept:
/// 2 pi 10 20 = 400 pi. With its window kept, the window is what the quarter with the window
/// lacks of the quarter without it (100 pi less that face's area), and the full face lacks the
/// same: 400 pi - (100 pi - kept). The span asked as before is unchanged: 100 pi.
#[test]
fn a_quarter_cylinder_goes_all_the_way_round() {
    let (b, o) = operand(QUARTER, "b10");
    let full = untrim_face(&b, &o, 0, Holes::All, Outer::Full, true).unwrap();
    one_face("full", &full, 400.0 * PI);
    let span = untrim_face(&b, &o, 0, Holes::All, Outer::Span, true).unwrap();
    one_face("span", &span, 100.0 * PI);
    let kept = area(&untrim_face(&b, &o, 0, Holes::Along(&[]), Outer::Span, true).unwrap());
    let windowed = untrim_face(&b, &o, 0, Holes::Along(&[]), Outer::Full, true).unwrap();
    one_face(
        "full, window kept",
        &windowed,
        400.0 * PI - (100.0 * PI - kept),
    );
    // copied out of the body too
    let copied = untrim_face(&b, &o, 0, Holes::All, Outer::Full, false).unwrap();
    one_face("full, copied", &copied, 400.0 * PI);
}

/// A plane never closes: full is the span, the square of the sheet.
#[test]
fn a_planes_full_boundary_is_its_span() {
    let (b, o) = sheet();
    let full = untrim_face(&b, &o, 0, Holes::All, Outer::Full, true).unwrap();
    one_face("plane, full", &full, SQUARE);
}

/// Where the kernel cannot grow the face's surface (`closed_whole` fails as a call upstream
/// would, `SM_ERR`), Full is refused and says why, pointing at the span; nothing grown is no
/// refusal; a stop is the kernel's own error, never that refusal.
#[test]
fn a_surface_full_cannot_grow_is_refused_with_why() {
    use solidcore::SolidError;
    let refused = grown_or_refused(Err(SolidError::sm_err("closed_whole"))).unwrap();
    let e = refused.err().unwrap();
    assert_eq!(e, Error::Unsupported(NOT_GROWN));
    assert_eq!(
        e.to_string(),
        "not supported yet: growing this face's surface to its full turn (outer: true restores its span)"
    );
    assert!(matches!(grown_or_refused(Ok(None)), Ok(Ok(None))));
    assert!(matches!(
        grown_or_refused(Err(SolidError::cancelled("closed_whole"))),
        Err(SolidError::Cancelled { .. })
    ));
}

/// `solid` less a bore of radius 2 up from `z` on the z axis, blind, and the skin round it: every
/// face but the bore's wall and floor, a sheet open at the bore's mouth alone. Each with its order.
fn bored(solid: Body, z: f64) -> [(Body, Order); 2] {
    let bore = make_cylinder([0.0, 0.0, z], 2.0, 30.0).unwrap();
    let holed = boolean(solid, bore, BooleanOp::Subtract).unwrap().unwrap();
    let order = kernel_order(&holed);
    // the bore's floor is 4 pi, its wall the one cylinder; every other face is larger
    let inside: Vec<usize> = (0..order.faces.len())
        .filter(|&f| {
            let g = holed.lock();
            let wall = face_p2::surface(&g, order.faces[f]).unwrap().unwrap();
            let wall = matches!(wall.kind(), SurfaceKind::Cone(_));
            drop(g);
            wall || holed.face_area(&order, f, 1e-8).unwrap() < 4.1 * PI
        })
        .collect();
    assert_eq!(inside.len(), 2, "the bore's wall and floor");
    let skin = remove_faces(&holed, &order, &inside).unwrap();
    let of_skin = kernel_order(&skin);
    [(holed, order), (skin, of_skin)]
}

/// The one face of `b` with a hole.
fn holed_face(b: &Body, o: &Order) -> usize {
    let g = b.lock();
    let holed: Vec<usize> = (0..o.faces.len())
        .filter(|&f| face_p2::loops(&g, o.faces[f], false, None).unwrap().len() == 2)
        .collect();
    let [f] = holed[..] else {
        panic!("one face with a hole: {holed:?}");
    };
    f
}

/// Valid by the kernel and as a record (whose closed shells each bound two regions), of area
/// `want_area` and holding `want_volume` of material.
fn closed(what: &str, b: &Body, want_area: f64, want_volume: f64) {
    valid(what, b);
    b.to_record().unwrap_or_else(|e| panic!("{what}: {e}"));
    let (a, v) = (area(b), b.volume(1e-9).unwrap());
    assert!(rel(a, want_area) < 1e-9, "{what}: area {a} vs {want_area}");
    assert!(
        (v - want_volume).abs() < 1e-8 * want_area,
        "{what}: volume {v} vs {want_volume}"
    );
}

/// A skin's only opening taken away (tangency-labs/solidcraft#41746) closes it round an empty
/// space, and a stitch of it fills that. The box 20 x 20 x 10 has area 2 (400 + 200 + 200) and
/// volume 4000; the ball r 10 has 400 pi and 4000 pi / 3; the ring of radii 10 and 5 has
/// 4 pi^2 10 5 and 2 pi^2 10 5^2. The ball's and the ring's one face closes so by itself too,
/// copied out of the bored solid.
#[test]
fn a_skins_last_opening_goes() {
    rig_fixes();
    let block = make_box([-10.0, -10.0, 0.0], [20.0, 20.0, 10.0]).unwrap();
    let ball = make_sphere([4.0, 0.0, 0.0], 10.0).unwrap();
    let ring = make_torus([9.0, 0.0, 0.0], 10.0, 5.0).unwrap();
    for (what, solid, z, want_area, want_volume) in [
        ("box", block, 5.0, 1600.0, 4000.0),
        ("ball", ball, 0.0, 400.0 * PI, 4000.0 * PI / 3.0),
        ("ring", ring, 0.0, 200.0 * PI * PI, 500.0 * PI * PI),
    ] {
        let [(holed, order), (skin, of_skin)] = bored(solid, z);
        let f = holed_face(&skin, &of_skin);
        let whole = untrim_face(&skin, &of_skin, f, Holes::All, false, true).unwrap();
        closed(what, &whole, want_area, 0.0);
        assert_eq!(
            whole.counts().unwrap()[0],
            skin.counts().unwrap()[0],
            "{what}: faces"
        );
        let (filled, shut) = stitch(whole, 1e-6).unwrap();
        assert!(shut, "{what}");
        closed(
            &format!("{what}, stitched"),
            &filled,
            want_area,
            want_volume,
        );
        if what != "box" {
            let f = holed_face(&holed, &order);
            let alone = untrim_face(&holed, &order, f, Holes::All, false, false).unwrap();
            closed(&format!("{what}'s face alone"), &alone, want_area, 0.0);
        }
    }
}

/// What lies in the skin when it closes, and beside it, stays what it was: a ball r 2 inside
/// (area 16 pi), a cube of side 3 outside (54) and a 2 x 2 sheet inside. The space between them
/// stays empty. The ball and the cube are solids, then closed sheets with nothing inside.
#[test]
fn a_closing_skin_fills_and_empties_nothing() {
    rig_fixes();
    let block = make_box([-10.0, -10.0, 0.0], [20.0, 20.0, 10.0]).unwrap();
    let [_, (skin, _)] = bored(block, 5.0);
    let ball = make_sphere([5.0, 5.0, 5.0], 2.0).unwrap();
    let cube = make_box([30.0, 0.0, 0.0], [3.0, 3.0, 3.0]).unwrap();
    let small = make_box([-6.0, -6.0, 4.0], [2.0, 2.0, 2.0]).unwrap();
    let sheet = remove_faces(&small, &kernel_order(&small), &[1, 2, 3, 4, 5]).unwrap();
    for solid in [true, false] {
        if !solid {
            for b in [&ball, &cube] {
                let mut g = b.lock();
                for r in regions(&g, None).unwrap() {
                    g.region_mut(r).unwrap().set_is_void(1);
                }
            }
        }
        let all = gather(&[&skin, &ball, &cube, &sheet]).unwrap();
        let order = kernel_order(&all);
        let f = holed_face(&all, &order);
        let made = untrim_face(&all, &order, f, Holes::All, false, true).unwrap();
        // the box's 6 faces, the ball's one, the cube's 6, the sheet
        assert_eq!(made.counts().unwrap()[0], 14);
        if solid {
            // (no record holds solids and closed sheets in one body)
            valid("solids in and beside the skin", &made);
        } else {
            let want = 1600.0 + 16.0 * PI + 54.0 + 4.0;
            closed("sheets in and beside the skin", &made, want, 0.0);
        }
        let g = made.lock();
        let mut shells_and_void: Vec<_> = regions(&g, None)
            .unwrap()
            .into_iter()
            .map(|r| g.region(r).unwrap())
            .map(|r| (r.shells.len(), r.is_void() != 0))
            .collect();
        shells_and_void.sort_unstable();
        // the ball's inside and the cube's; the space around it all, beside the skin and the
        // cube; the skin's inside, beside the skin, the ball and the sheet
        let want = [(1, !solid), (1, !solid), (2, true), (3, true)];
        assert_eq!(shells_and_void, want);
    }
}

/// Two openings of one skin, on two of its faces: the first taken away leaves a sheet still open
/// at the other, the second closes it.
#[test]
fn a_skin_closes_with_its_second_opening() {
    rig_fixes();
    let block = make_box([-10.0, -10.0, 0.0], [20.0, 20.0, 10.0]).unwrap();
    let below = make_cylinder([5.0, 5.0, -5.0], 1.0, 8.0).unwrap();
    let block = boolean(block, below, BooleanOp::Subtract).unwrap().unwrap();
    let above = make_cylinder([-5.0, -5.0, 7.0], 1.0, 8.0).unwrap();
    let block = boolean(block, above, BooleanOp::Subtract).unwrap().unwrap();
    let order = kernel_order(&block);
    let inside: Vec<usize> = (0..order.faces.len())
        .filter(|&f| block.face_area(&order, f, 1e-8).unwrap() < 100.0)
        .collect();
    assert_eq!(inside.len(), 4, "two walls and two floors");
    let mut skin = remove_faces(&block, &order, &inside).unwrap();
    for (regions_left, want) in [(1, 1600.0 - PI), (2, 1600.0)] {
        let order = kernel_order(&skin);
        let f = (0..order.faces.len())
            .find(|&f| {
                face_p2::loops(&skin.lock(), order.faces[f], false, None)
                    .unwrap()
                    .len()
                    == 2
            })
            .unwrap();
        skin = untrim_face(&skin, &order, f, Holes::All, false, true).unwrap();
        closed("skin", &skin, want, 0.0);
        assert_eq!(regions(&skin.lock(), None).unwrap().len(), regions_left);
    }
}
