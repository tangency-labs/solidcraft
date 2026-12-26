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

/// A hole no other face uses leaves no face free (#34054's note), in place or copied out.
#[test]
fn a_lamina_hole_frees_no_face() {
    let (b, o) = sheet();
    for (outer, in_place) in [(false, true), (true, true), (false, false)] {
        let u = untrim_face_noted(&b, &o, 0, Holes::All, outer, in_place, true).unwrap();
        one_face("every hole", &u.body, SQUARE);
        assert!(u.freed.is_empty(), "{outer} {in_place}: {:?}", u.freed);
    }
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

/// [`block`] as a closed sheet: the same faces, its inside empty space instead of material (a
/// surface body whose shells close).
fn closed_sheet() -> (Body, Order) {
    let (b, o) = block();
    {
        let mut g = b.lock();
        let infinite = g.infinite_region();
        let regions = solidcore::topology::brep::p1::regions(&g, None).unwrap();
        assert_eq!(regions.len(), 2, "the infinite region and the inside");
        for r in regions {
            // (void in every body: what tells a closed sheet from a solid is the other one)
            if Some(r) == infinite {
                assert_eq!(g.region(r).unwrap().is_void(), 1);
            } else {
                assert_eq!(g.region(r).unwrap().is_void(), 0);
                g.region_mut(r).unwrap().set_is_void(1);
            }
        }
    }
    (b, o)
}

/// A solid and a closed sheet of the same faces, the bore's wall sewn into the top's hole. With
/// the outer boundary kept, the top can't be made whole: the wall would lie inside with a free
/// edge. Each is refused as what it is, by its own reason, a closed sheet not as a solid.
#[test]
fn a_hole_the_bore_is_sewn_into_is_refused_as_what_the_body_is() {
    for ((b, o), why) in [(block(), SOLID_IN_PLACE), (closed_sheet(), CLOSED_IN_PLACE)] {
        for holes in [Holes::All, Holes::Along(&[4])] {
            let r = untrim_face(&b, &o, 0, holes, false, true);
            assert_eq!(r.err(), Some(Error::Unsupported(why)));
        }
    }
}

/// The same two with the outer boundary restored: the top is a square of its own, 20 x 20 = 400,
/// and its old edges are its neighbours' alone: the four sides (4 x 20 x 10 = 800), the bottom
/// (400 - 16 pi) and the bore (2 pi x 4 x 10 = 80 pi) stay, 1600 + 64 pi in all, and the four
/// sides and the bore are named. The body is open then, whatever it was. The bore is not on the
/// top's plane, so asking for sewn faces to be merged or not makes no difference.
#[test]
fn a_solids_and_a_closed_sheets_outer_boundary_go_back_in_place() {
    for (what, (b, o)) in [("solid", block()), ("closed sheet", closed_sheet())] {
        rig_fixes();
        for merge in [true, false] {
            let u = untrim_face_noted(&b, &o, 0, Holes::All, true, true, merge).unwrap();
            assert_eq!(u.body.counts().unwrap()[0], 7, "{what} {merge}: faces");
            let a = area(&u.body);
            assert!(
                rel(a, 1600.0 + 64.0 * PI) < 1e-9,
                "{what} {merge}: area {a}"
            );
            assert_eq!(u.freed.len(), 5, "{what} {merge}: {:?}", u.freed);
            assert!(!u.freed.contains(&0), "{what} {merge}: {:?}", u.freed);
        }
    }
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
