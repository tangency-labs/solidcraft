//! Replace on one strong case per layout family a face gives : a box's top
//! (one chart), a cylinder's cap (the O-grid) and a plate's top round a drilled hole (the ring),
//! each a plane face of a solid whose edges meet their neighbours sharply, so the old face's own
//! orders are G0 everywhere. A plane face makes the fit exact to rounding (ψ is
//! the plane's affine preimage of the start), so each case checks: the fit's report at rounding
//! with no station left out; the new face's control points in the old plane (a surface lies in the
//! hull of its control points, positive weights); a closed valid solid whose volume differs from
//! the old one by at most that height times the face's area (plus the volume's own accuracy); the
//! history (every other face kept, the old face gone, the sheet's faces generated, the loops'
//! edges glued one to one with the sheet's boundary). The refusals ride on the same cases: a
//! cylinder's side (it wraps round its seam), and a wall of an open tube (its open edge).
//!
//! A linear cage rides on the box too, at every spans from 2 to 8: its result is checked valid
//! but for the kinks its squares meet at (the join module notes, step 6).
//!
//! The shaped path rides on the box: the start on the replaced cage again is the
//! cage itself, offsets zero within rounding, and a free point lifted builds a closed solid of more
//! volume, which the report sees.
//!
//! Every test runs under the app's fix set on its own thread (`test_corpus::rig_fixes`).
//! Test oracles: closed forms and measures of the result, not ops geometry.
#![allow(clippy::disallowed_methods)]

use super::*;
use crate::body::{make_box, make_cylinder};
use crate::boolean::{boolean, BooleanOp};
use crate::history::{Change, FaceOrigin};
use crate::sweep::{extrude, Curve as Profile, DraftCorner};
use crate::tspline_fill::tests::assert_covers;
use crate::tspline_sheet::sheet_record;
use solidcore_record::brep::Surface;
use std::f64::consts::PI;

/// Rounding at part scale: the fits, solves and evaluations here are a few thousand operations on
/// numbers up to 100, each off by at most `u · 100 ≈ 1e-14`; 1e-9 leaves a factor 1e5 for their
/// sum and stays far below any shape (a misplaced point moves the surface by its basis value times
/// the misplacement).
const ROUNDING: f64 = 1e-9;

/// The faces of `rec` all of whose loops' vertices pass `keep`.
fn faces_where(rec: &Brep, keep: impl Fn([f64; 3]) -> bool) -> Vec<usize> {
    (0..rec.faces.len())
        .filter(|&f| {
            rec.faces[f].loops.iter().all(|l| match l {
                Loop::Edges { edges } => edges.iter().all(|u| {
                    rec.edges[u.edge as usize]
                        .vertices
                        .iter()
                        .all(|&v| keep(rec.vertices[v as usize].point))
                }),
                Loop::Vertex { vertex } => keep(rec.vertices[*vertex as usize].point),
            })
        })
        .collect()
}

fn replacing(body: &Body, face: usize) -> ReplaceFace<'_> {
    ReplaceFace {
        body,
        face,
        order: None,
        orders: Vec::new(),
        spans: 3,
        degree: 3,
    }
}

/// `cage` with its points at `points` (weights 1), its T-mesh, frames or charts kept.
fn with_points(cage: &TSpline, points: &[solidcore_record::Vec3]) -> TSpline {
    let ctrl = points
        .iter()
        .map(|&v| solidcore_nurbs::spline::HPoint::weighted(v, 1.0))
        .collect();
    if cage.chart_count() == 1 {
        TSpline::with_frames(cage.mesh().clone(), cage.degree(), cage.frames(), ctrl)
    } else {
        TSpline::from_charts(cage.degree(), &cage.chart_defs(), cage.joins(), ctrl)
    }
    .unwrap()
}

/// A plane face `face` of `before` (at height `z`, of area `area`) replaced: the module notes'
/// promises. `volume` is the solid's.
fn assert_replaced(made: &ReplaceBody, before: &Body, face: usize, z: f64, area: f64, volume: f64) {
    let rec = before.to_record().unwrap().0;
    // the fit: exact to rounding on a plane, every station on the face
    let fit = made.fit;
    assert!(fit.stations > 0, "{fit:?}");
    assert_eq!((fit.left_out, fit.folded), (0, 0), "{fit:?}");
    assert!(
        fit.worst <= ROUNDING * z.abs().max(1.0) && fit.mean <= fit.worst,
        "{fit:?}"
    );
    // the new face in the old plane
    let mut height = 0.0f64;
    for f in &made.fill.filled.sheet.faces {
        for h in f.surface.homogeneous() {
            height = height.max((h.z / h.w - z).abs());
        }
    }
    assert!(height <= ROUNDING, "a control point {height} off the plane");
    // a closed solid of the same volume, within the height over the face's area; on a linear
    // cage valid but for its kinks (the join module notes, step 6)
    assert!(made.fill.join && made.fill.closed);
    if made.fill.filled.cage.degree().contains(&1) {
        made.fill.body.check_solid_allowing_kinks().unwrap();
    } else {
        made.fill.body.check_solid().unwrap();
    }
    let after = made.fill.body.volume(1e-9).unwrap();
    assert!(
        (after - volume).abs() <= height * area + 1e-6 * volume,
        "the volume {after}, before {volume}"
    );
    // history: every other face kept once, the old face gone, the sheet's faces generated
    let mut kept = BTreeSet::new();
    let mut generated = 0;
    for h in &made.fill.history.faces {
        match h.change {
            Change::Generated => {
                assert!(h.origins.is_empty(), "{h:?}");
                generated += 1;
            }
            Change::Kept | Change::Modified => {
                let [FaceOrigin::Face(i)] = h.origins[..] else {
                    panic!("{h:?}")
                };
                assert!(kept.insert(i), "face {i} kept twice");
            }
            other => panic!("{other:?}: {h:?}"),
        }
    }
    assert_eq!(generated, made.fill.filled.sheet.faces.len());
    let others: BTreeSet<usize> = (0..rec.faces.len()).filter(|&f| f != face).collect();
    assert_eq!(kept, others);
    // the loops' edges glued, one to one with the sheet's boundary
    let tolerance = before.tolerance().unwrap();
    let boundary = sheet_record(&made.fill.filled.sheet.faces, tolerance)
        .unwrap()
        .edges
        .iter()
        .filter(|e| e.uses.len() == 1)
        .count();
    assert_eq!(made.fill.glued.len(), boundary);
    let loop_edges: BTreeSet<usize> = made
        .loops
        .rim
        .iter()
        .chain(made.loops.holes.iter().flatten())
        .map(|&(e, _)| e)
        .collect();
    let glued: BTreeSet<usize> = made.fill.glued.iter().map(|g| g.target).collect();
    assert_eq!(glued, loop_edges);
    for g in &made.fill.glued {
        assert_eq!(made.fill.history.edges[g.edge], [g.target], "{g:?}");
    }
}

/// One chart, on a box: the top of a box 40 × 30 × 20 replaced at the old face's
/// orders (its edges meet the walls at 90°: G0) is a closed solid of 24000 with its top at z = 20.
///
/// Shaped: the start and fit on the replaced cage ([`replace_start_on`]) is that cage
/// again, so each offset `absolute − start` gives each point back within the two roundings of
/// `s + (x − s)`, `2u(|x − s| + |x|)`; a free point lifted 1 mm and replaced on
/// ([`replace_on`] with the cage) gives a closed solid of more volume (the basis functions are not
/// negative, so the lifted point moves no part of the top down and the part over it up), and its
/// report measures the lift: above rounding. Neither turns over.
///
/// Refused: a wall of an open square tube (extruded, not capped), whose top edge
/// bounds no other face, with the tip to use Fill.
#[test]
fn a_box_top_is_replaced_by_a_flat_one_chart_sheet_and_shaped() {
    crate::test_corpus::rig_fixes();
    let body = make_box([0.0; 3], [40.0, 30.0, 20.0]).unwrap();
    let rec = body.to_record().unwrap().0;
    let top = faces_where(&rec, |p| (p[2] - 20.0).abs() < 1e-9);
    assert_eq!(top.len(), 1, "the box's top");
    let made = replace(&replacing(&body, top[0])).unwrap();
    assert_eq!(made.orders, vec![0; 4], "the box's edges are sharp: G0");
    assert_eq!(made.fill.filled.start.cage.chart_count(), 1, "one chart");
    assert_replaced(&made, &body, top[0], 20.0, 1200.0, 24000.0);
    // shaped: the start again, offsets zero to rounding
    let rf = replacing(&body, top[0]);
    let cage = &made.fill.filled.cage;
    let (start, roles) = replace_start_on(&rf, cage).unwrap();
    let (absolute, starts) = (cage.points(), start.points());
    assert_eq!(starts.len(), absolute.len());
    assert_eq!(roles.len(), absolute.len());
    let u = f64::EPSILON / 2.0;
    for (a, s) in absolute.iter().zip(&starts) {
        for (x, y) in [(a.x, s.x), (a.y, s.y), (a.z, s.z)] {
            let back = y + (x - y);
            assert!(
                (back - x).abs() <= 2.0 * u * ((x - y).abs() + x.abs()),
                "{y} + ({x} − {y}) = {back}"
            );
        }
    }
    // a free point lifted, replaced on
    let free = roles.iter().position(|r| *r == Role::Free).unwrap();
    let mut points = start.points();
    points[free].z += 1.0;
    let lifted = with_points(&start, &points);
    let bumped = replace_on(&rf, Some(&lifted)).unwrap();
    assert!(bumped.fill.closed);
    bumped.fill.body.check_solid().unwrap();
    let bulged = bumped.fill.body.volume(1e-9).unwrap();
    assert!(
        bulged > 24000.0 * (1.0 + 1e-6),
        "the lifted top holds {bulged}, the box 24000"
    );
    assert!(bumped.fit.worst > ROUNDING, "{:?}", bumped.fit);
    let over = |m: &ReplaceBody| m.fill.filled.sheet.turned_over;
    assert_eq!((over(&made), over(&bumped)), (None, None));
    // an open tube's wall: its top edge bounds no other face
    let square = [[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]];
    let profile: Vec<Profile> = (0..4)
        .map(|i| {
            let [x0, y0] = square[i];
            let [x1, y1] = square[(i + 1) % 4];
            Profile::Line {
                start: [x0, y0, 0.0],
                end: [x1, y1, 0.0],
            }
        })
        .collect();
    let tube = extrude(
        &profile,
        [0.0, 0.0, -1.0],
        10.0,
        0.0,
        DraftCorner::Round,
        false,
    )
    .unwrap();
    let refused = replace(&replacing(&tube, 0)).unwrap_err();
    assert!(
        matches!(&refused, Error::Declined { words, .. }
            if words.contains("bounds no other face") && words.contains("Fill")),
        "{refused:?}"
    );
}

/// A linear cage: the top of a box 40 × 40 × 20 at (−20, −20, 0) replaced on a cage of degree 1
/// at every spans from 2 to 8 (4 is the app's default). A linear cage's squares meet at kinks
/// across every knot line: from 4 spans on, the sheet's middle face is more than one square
/// across, and its edges along the cage's lines bend in the plane at their knots. The result is
/// still the box, a closed solid valid but for those kinks (the join module notes, step 6): the
/// fit exact on the plane, every control point at z = 20, a volume of 40 · 40 · 20 = 32000 within
/// the height over the face's area, and the history and glue of any replacement.
#[test]
fn a_box_top_is_replaced_on_a_linear_cage_at_any_spans() {
    crate::test_corpus::rig_fixes();
    let body = make_box([-20.0, -20.0, 0.0], [40.0, 40.0, 20.0]).unwrap();
    let rec = body.to_record().unwrap().0;
    let top = faces_where(&rec, |p| (p[2] - 20.0).abs() < 1e-9);
    assert_eq!(top.len(), 1, "the box's top");
    for spans in 2..=8 {
        let face = ReplaceFace {
            spans,
            degree: 1,
            ..replacing(&body, top[0])
        };
        let made = replace(&face).unwrap_or_else(|e| panic!("{spans} spans: {e}"));
        assert_eq!(made.fill.filled.cage.degree(), [1, 1]);
        assert_replaced(&made, &body, top[0], 20.0, 1600.0, 32000.0);
    }
}

/// The O-grid: the top cap of a cylinder of radius 10 and height 20 replaced at the old
/// face's orders (G0: the cap meets the side at 90°) is a closed solid of `π · 10² · 20` with its
/// top at z = 20. The cylinder's side is refused: it wraps round its seam (or, without one, its
/// loops run round the period), which Replace does not lay a surface round yet, with the tip to
/// split it along its length.
#[test]
fn a_cylinder_cap_is_replaced_by_an_o_grid_and_its_side_is_refused() {
    crate::test_corpus::rig_fixes();
    let body = make_cylinder([0.0; 3], 10.0, 20.0).unwrap();
    let rec = body.to_record().unwrap().0;
    let cap = faces_where(&rec, |p| (p[2] - 20.0).abs() < 1e-9);
    assert_eq!(cap.len(), 1, "the cylinder's top cap");
    let made = replace(&replacing(&body, cap[0])).unwrap();
    assert!(made.orders.iter().all(|&o| o == 0), "{:?}", made.orders);
    assert!(made.loops.holes.is_empty());
    assert_eq!(made.fill.filled.start.cage.chart_count(), 5, "the O-grid");
    assert_replaced(&made, &body, cap[0], 20.0, PI * 100.0, PI * 100.0 * 20.0);
    let side = (0..rec.faces.len())
        .find(|&f| matches!(rec.faces[f].surface, Surface::Cylinder { .. }))
        .unwrap();
    let refused = replace(&replacing(&body, side)).unwrap_err();
    assert!(
        matches!(&refused, Error::Declined { words, .. }
            if words.contains("split the face along its length")),
        "{refused:?}"
    );
}

/// The ring: the top of a plate 40 × 40 × 20 with a hole of radius 8 drilled through it,
/// replaced at the old face's orders (G0), lays out as a ring round the hole (the face's outer
/// loop the rim, its hole's loop the hole, as the record gives them: no nesting asked) and is a
/// closed solid of `40 · 40 · 20 − π · 8² · 20` with its top at z = 20.
#[test]
fn a_plate_top_round_a_hole_is_replaced_by_a_ring() {
    crate::test_corpus::rig_fixes();
    let block = make_box([0.0; 3], [40.0, 40.0, 20.0]).unwrap();
    let drill = make_cylinder([20.0, 20.0, -1.0], 8.0, 22.0).unwrap();
    let body = boolean(block, drill, BooleanOp::Subtract).unwrap().unwrap();
    let rec = body.to_record().unwrap().0;
    let top = faces_where(&rec, |p| (p[2] - 20.0).abs() < 1e-9);
    assert_eq!(top.len(), 1, "the plate's top");
    let made = replace(&replacing(&body, top[0])).unwrap();
    assert_eq!(made.loops.holes.len(), 1, "one hole");
    assert!(made.orders.iter().all(|&o| o == 0), "{:?}", made.orders);
    assert_eq!(
        made.fill.filled.start.layout().family,
        solidcore_nurbs::layout::Family::Ring
    );
    let hole = PI * 64.0;
    assert_replaced(
        &made,
        &body,
        top[0],
        20.0,
        1600.0 - hole,
        (1600.0 - hole) * 20.0,
    );
}

/// A flat face with a hole whose smooth ring doubles back in its own plane: a prism on an irregular
/// hexagon, 160 high, with a hole of radius 32 through it, its top replaced on 4 spans. At the old
/// face's orders, by position, the start is opened and the new top covers the old one once: the
/// hexagon's area less 32²π. At Curvature the walls pull the sheet out of the plane, where nothing opens
/// it, and it turns over. It closes the solid and meets its neighbours, so only its own turning over
/// tells of it, and it is told.
#[test]
fn a_flat_ring_is_covered_once_or_told_to_double_back() {
    crate::test_corpus::rig_fixes();
    let at = [
        [162.6854, -20.2193],
        [85.5638, 127.0165],
        [-34.6710, 109.0974],
        [-115.8113, 6.5810],
        [-34.5135, -119.1703],
        [115.8004, -85.5080],
    ];
    let profile: Vec<Profile> = (0..at.len())
        .map(|i| {
            let ([x0, y0], [x1, y1]) = (at[i], at[(i + 1) % at.len()]);
            Profile::Line {
                start: [x0, y0, 0.0],
                end: [x1, y1, 0.0],
            }
        })
        .collect();
    let prism = extrude(
        &profile,
        [0.0, 0.0, 1.0],
        160.0,
        0.0,
        DraftCorner::Round,
        true,
    )
    .unwrap();
    let drill = make_cylinder([0.0, 0.0, -1.0], 32.0, 162.0).unwrap();
    let body = boolean(prism, drill, BooleanOp::Subtract).unwrap().unwrap();
    let rec = body.to_record().unwrap().0;
    let top = faces_where(&rec, |p| (p[2] - 160.0).abs() < 1e-9);
    assert_eq!(top.len(), 1, "the prism's top");
    let on = |order: Option<usize>| {
        let face = ReplaceFace {
            spans: 4,
            order,
            ..replacing(&body, top[0])
        };
        replace(&face).unwrap().fill
    };
    let made = on(None);
    assert_eq!(made.filled.sheet.turned_over, None);
    let twice: f64 = (0..at.len())
        .map(|i| {
            let ([x0, y0], [x1, y1]) = (at[i], at[(i + 1) % at.len()]);
            x0 * y1 - x1 * y0
        })
        .sum();
    let area = twice / 2.0 - 1024.0 * PI;
    assert_covers(&made, body.tolerance().unwrap(), area);
    let over = on(Some(2)).filled.sheet.turned_over;
    assert!(over.is_some(), "a sheet that turns over is not told");
}
