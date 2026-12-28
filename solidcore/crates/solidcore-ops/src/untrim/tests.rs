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
use crate::test_corpus::{area, entry, operand, raw_counts, rel, rig, rig_fixes, valid};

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
            let tool = crate::make_box(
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
    let cutter = crate::make_box([3.0, -11.0, -1.0], [3.0, 22.0, 6.0]).unwrap();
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
