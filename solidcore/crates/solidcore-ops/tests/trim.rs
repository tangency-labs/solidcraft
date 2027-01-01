//! Trim along curves on a face against closed forms: the square sheet [0, 20]^2 at z = 0 cut by
//! curves drawn above it and projected down onto it (`sweep::project_curves`), its regions'
//! areas and the points inside them, the regions kept and discarded, and the refusals; and
//! bodies cut along curves dropped square onto their faces (`trim_by_dropped_curves`), keeping
//! the regions points pick; and edges of sheets and solids cut at parameters and points
//! (`split_edges`), where a cut falls (`edge_cut_lands`), and the refusals.
// The tests index and unwrap as tests do.
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use std::f64::consts::PI;

use solidcore::math::det;
use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::history::{Change, FaceOrigin};
use solidcore_ops::split::{split_faces, split_faces_or_why, Tool};
use solidcore_ops::stitch::stitch;
use solidcore_ops::sweep::{extrude, planar_faces, project_curves, Curve, DraftCorner};
use solidcore_ops::trim::split_sheet;
use solidcore_ops::trim::{
    edge_cut_lands, remove_faces, split_edges, split_edges_at, split_face_by_curves,
    split_faces_along_edges, trim_by_dropped_curves, trim_faces_by_curves, trim_sheet,
    trim_sheet_by_solid, CutAt, CutMade, EdgeCut, Lands, Region, SolidKeep, MAX_PICKS,
    SHEET_ON_THE_SOLID_BOUNDARY, SOLID_PICK_ON_THE_BOUNDARY,
};
use solidcore_ops::{make_box, make_cylinder, Body, CheckLevel, Error, Order};
use solidcore_record::brep::{Brep as Record, Surface};

const DOWN: [f64; 3] = [0.0, 0.0, -1.0];
const TOL: f64 = 1e-6;

fn line(a: [f64; 3], b: [f64; 3]) -> Curve {
    Curve::Line { start: a, end: b }
}

/// The closed polygon through `pts`.
fn polygon(pts: &[[f64; 3]]) -> Vec<Curve> {
    (0..pts.len())
        .map(|i| line(pts[i], pts[(i + 1) % pts.len()]))
        .collect()
}

/// The square from `lo` to `hi` along x and y at height `z`, as a closed polygon.
fn square(lo: f64, hi: f64, z: f64) -> Vec<Curve> {
    polygon(&[[lo, lo, z], [hi, lo, z], [hi, hi, z], [lo, hi, z]])
}

/// The square [0, 20]^2 at z = 0 as a sheet of one planar face, and its record order.
fn sheet() -> (Body, Order) {
    let b = planar_faces(&square(0.0, 20.0, 0.0)).unwrap();
    let (_, order) = b.to_record().unwrap();
    (b, order)
}

/// `curves` (drawn at z = 5) projected down onto the sheet's face.
fn projected(b: &Body, o: &Order, curves: &[Curve]) -> Vec<Curve> {
    project_curves(b, o, 0, curves, DOWN, TOL)
        .unwrap()
        .into_iter()
        .map(|(c, _)| c)
        .collect()
}

fn rel(a: f64, want: f64) -> f64 {
    (a - want).abs() / want.abs()
}

fn area(b: &Body) -> f64 {
    b.area(1e-8).unwrap()
}

/// A flat rectangle and the bottom half (or whole) of a cylinder resting on it.
fn flat_and_pipe(
    radius: f64,
    width: f64,
    height: f64,
    whole: bool,
    gap: f64,
) -> (Body, Body, Tool) {
    let flat = planar_faces(&polygon(&[
        [-width / 2.0, 0.0, 0.0],
        [width / 2.0, 0.0, 0.0],
        [width / 2.0, height, 0.0],
        [-width / 2.0, height, 0.0],
    ]))
    .unwrap();
    let end = if whole { PI } else { 0.0 };
    let pipe = extrude(
        &[Curve::Arc {
            center: [0.0, 0.0, radius + gap],
            axis: [0.0, -1.0, 0.0],
            reference: [1.0, 0.0, 0.0],
            radius,
            start: -PI,
            end,
        }],
        [0.0, 1.0, 0.0],
        height,
        0.0,
        DraftCorner::Round,
        false,
    )
    .unwrap();
    let tool = Tool {
        surface: Surface::Cylinder {
            frame: solidcore_record::brep::Frame {
                origin: [0.0, 0.0, radius + gap],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, 0.0, 1.0],
            },
            radius,
        },
        domain: [[-PI, end], [-height, 0.0]],
    };
    (flat, pipe, tool)
}

fn flat_tool(width: f64, height: f64) -> Tool {
    Tool {
        surface: Surface::Plane {
            origin: [0.0; 3],
            u_axis: [1.0, 0.0, 0.0],
            v_axis: [0.0, 1.0, 0.0],
        },
        domain: [[-width / 2.0, width / 2.0], [0.0, height]],
    }
}

#[test]
fn a_pipe_that_only_touches_does_not_partition_either_sheet() {
    for (r, w, h, whole) in [(8.0, 40.0, 30.0, true), (5.0, 8.0, 10.0, false)] {
        let (flat, pipe, tool) = flat_and_pipe(r, w, h, whole, 0.0);
        // Flat: w*h = 1200 or 80. Cylinder: its angle times r*h, 2*pi or pi.
        let pipe_area = if whole { 2.0 } else { 1.0 } * PI * r * h;
        for (target, cutter, keep, want, tool) in [
            (&flat, &pipe, [w / 4.0, h / 2.0, 0.0], w * h, tool),
            (&pipe, &flat, [r, h / 2.0, r], pipe_area, flat_tool(w, h)),
        ] {
            assert_eq!(
                trim_sheet(target, cutter, &[keep]).err(),
                Some(Error::CurveDoesNotCut)
            );
            assert!(split_faces(target, &target.own_order(), &[0], &[tool])
                .unwrap()
                .is_none());
            assert!(rel(area(target), want) < 1e-8, "the operand stays whole");
        }
    }
}

#[test]
fn a_split_tells_a_pipe_that_only_touches_from_one_that_misses() {
    // The flat is at z = 0 and the pipe's axis at z = r + gap: its lowest line is on the flat at
    // gap 0, off it at 0.5, and through it at -0.5.
    for (gap, split, only_touched) in [(0.0, false, true), (0.5, false, false), (-0.5, true, false)]
    {
        let (flat, _, tool) = flat_and_pipe(8.0, 40.0, 30.0, true, gap);
        let made = split_faces_or_why(&flat, &flat.own_order(), &[0], &[tool]).unwrap();
        assert_eq!(
            (made.split.is_some(), made.only_touched),
            (split, only_touched),
            "gap {gap}"
        );
    }
}

#[test]
fn an_ordinary_imprint_keeps_the_contact_edge() {
    let (flat, pipe, _) = flat_and_pipe(8.0, 40.0, 30.0, true, 0.0);
    let (imprinted, changed) = solidcore_ops::boolean::imprint_edges(flat, pipe).unwrap();
    // An imprint records the line x=0: two rectangles with six outer segments and
    // their shared contact edge. It removes no material: 40*30=1200.
    assert!(changed);
    assert_eq!(imprinted.counts().unwrap(), [2, 7, 6]);
    assert!(rel(area(&imprinted), 1200.0) < 1e-8);
}

#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
#[test]
fn a_pipe_above_misses_and_a_pipe_below_cuts_the_sheet() {
    for gap in [0.5, -0.5] {
        let (flat, pipe, tool) = flat_and_pipe(8.0, 40.0, 30.0, true, gap);
        let split = split_faces(&flat, &flat.own_order(), &[0], &[tool]).unwrap();
        let trimmed = trim_sheet(&flat, &pipe, &[[15.0, 15.0, 0.0]]);
        if gap > 0.0 {
            assert!(split.is_none());
            assert_eq!(trimmed.err(), Some(Error::CurveDoesNotCut));
        } else {
            // x^2 + 7.5^2 = 8^2 gives x = +/-sqrt(7.75). The right region is
            // (20 - sqrt(7.75))*30; both roots cross, so Split Face has three faces.
            let want = (20.0 - 7.75_f64.sqrt()) * 30.0;
            let trimmed = trimmed.unwrap();
            assert!(rel(area(&trimmed), want) < 1e-6);
            assert_eq!(trimmed.counts().unwrap()[0], 1);
            assert_eq!(split.unwrap().0.counts().unwrap()[0], 3);
        }
        assert!(rel(area(&flat), 1200.0) < 1e-9);
        if gap > 0.0 {
            assert_eq!(
                trim_sheet(&pipe, &flat, &[[8.0, 15.0, 8.5]]).err(),
                Some(Error::CurveDoesNotCut)
            );
            assert!(
                split_faces(&pipe, &pipe.own_order(), &[0], &[flat_tool(40.0, 30.0)])
                    .unwrap()
                    .is_none()
            );
        } else {
            // The lower arc subtends 2*acos(7.5/8), hence area r*h*angle.
            let want = 480.0 * det::acos(15.0 / 16.0);
            let kept = trim_sheet(&pipe, &flat, &[[0.0, 15.0, -0.5]]).unwrap();
            assert!(rel(area(&kept), want) < 1e-6);
            assert!(
                split_faces(&pipe, &pipe.own_order(), &[0], &[flat_tool(40.0, 30.0)])
                    .unwrap()
                    .is_some()
            );
        }
    }
}

/// A cubic in x, constant along y, with x affine on the Bezier interval.
fn cubic_partition_tool(heights: [f64; 4]) -> (Body, Tool) {
    let surface = Surface::Spline {
        u_knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: [-4.0, -4.0 / 3.0, 4.0 / 3.0, 4.0]
            .into_iter()
            .zip(heights)
            .map(|(x, z)| vec![[x, 0.0, z], [x, 10.0, z]])
            .collect(),
    };
    let (record, _) = solidcore_ops::net_sheet::sheet_from_surface(&surface).unwrap();
    let body = Body::from_record(&record, true).unwrap().0;
    (
        body,
        Tool {
            surface,
            domain: [[0.0, 1.0], [0.0, 1.0]],
        },
    )
}

#[test]
fn an_odd_order_crossing_cuts_and_an_even_order_contact_leaves_no_edge() {
    for (heights, want) in [
        ([-32.0 / 3.0, 32.0 / 3.0, -32.0 / 3.0, 32.0 / 3.0], 40.0),
        ([-4.8, 56.0 / 15.0, -8.0 / 3.0, 1.6], 60.0),
    ] {
        // With x=8u-4, x^3 has Bernstein coefficients [-64,64,-64,64]. Subtract
        // 2*x^2, whose cubic coefficients are [32,-32/3,-32/3,32], for x^2(x-2). The first is
        // taken at a sixth and the second at a twentieth: at full height the net's rows turn back
        // by over 170 degrees, which the check of a sheet refuses, and the height moves no
        // crossing or contact.
        // The first crosses at 0: 4*10=40. The second touches at 0 and crosses at 2:
        // (2-(-4))*10=60. In either split only one line parts the sheet: two faces,
        // four original sides split at two points and one partition edge: 7 edges.
        let (flat, _, _) = flat_and_pipe(5.0, 8.0, 10.0, false, 0.0);
        let (cutter, tool) = cubic_partition_tool(heights);
        let kept = trim_sheet(&flat, &cutter, &[[-1.0, 5.0, 0.0]]).unwrap();
        // The cut may lie the zone tolerance, 1e-5, off along its 10. The first cutter runs flat
        // through its crossing, so a height of nearly nothing is that far from it.
        let kept_area = area(&kept);
        assert!(
            (kept_area - want).abs() < 10.0 * 1e-5,
            "{kept_area}, not {want}"
        );
        assert_eq!(kept.counts().unwrap(), [1, 4, 4]);
        let (split, made) = split_faces(&flat, &flat.own_order(), &[0], &[tool])
            .unwrap()
            .unwrap();
        assert_eq!(made, [1]);
        assert_eq!(split.counts().unwrap(), [2, 7, 6]);
        assert!(rel(area(&split), 80.0) < 1e-8);
        assert!(split.check(CheckLevel::All).unwrap().is_valid());
        // The reverse face split uses the plane-section path. The cubic has the
        // same two regions as the flat, with the contact at x=0 joined away.
        let (reverse, made) =
            split_faces(&cutter, &cutter.own_order(), &[0], &[flat_tool(8.0, 10.0)])
                .unwrap()
                .unwrap();
        assert_eq!(made, [1]);
        assert_eq!(reverse.counts().unwrap(), [2, 7, 6]);
    }
}

/// A row of half pipes of radius 1 along x, each resting on z = 0, with one V in their place
/// from x = 2 `v` that reaches z = -1.
fn row_of_pipes_with_a_v(count: u32, v: u32, height: f64) -> Body {
    let mut profile = Vec::new();
    for i in 0..count {
        let x = f64::from(2 * i);
        if i == v {
            let low = [x + 1.0, 0.0, -1.0];
            profile.push(line([x, 0.0, 1.0], low));
            profile.push(line(low, [x + 2.0, 0.0, 1.0]));
        } else {
            profile.push(Curve::Arc {
                center: [x + 1.0, 0.0, 1.0],
                axis: [0.0, -1.0, 0.0],
                reference: [1.0, 0.0, 0.0],
                radius: 1.0,
                start: -PI,
                end: 0.0,
            });
        }
    }
    let up = [0.0, 1.0, 0.0];
    extrude(&profile, up, height, 0.0, DraftCorner::Round, false).unwrap()
}

#[test]
fn a_tool_of_many_faces_cuts_only_where_one_of_them_crosses() {
    // The V falls 2 over 1, so it crosses z = 0 at x = 10.5 and 11.5. The eleven half pipes only
    // touch, at x = 1, 3 ... 9, 13 ... 23, and leave no edge.
    let flat = planar_faces(&polygon(&[
        [0.5, 0.0, 0.0],
        [23.5, 0.0, 0.0],
        [23.5, 10.0, 0.0],
        [0.5, 10.0, 0.0],
    ]))
    .unwrap();
    let row = row_of_pipes_with_a_v(12, 5, 10.0);
    for (x, want) in [(2.0, 100.0), (11.0, 10.0), (20.0, 120.0)] {
        let kept = trim_sheet(&flat, &row, &[[x, 5.0, 0.0]]).unwrap();
        assert!(rel(area(&kept), want) < 1e-6, "{x}: {}", area(&kept));
        assert_eq!(kept.counts().unwrap(), [1, 4, 4], "{x}");
    }
}

/// A half pipe of radius 5 along y from 0 to 10, level at x = 0: resting on z = 0, or `over`
/// hanging under it. Cut along x = `cut`, the part with `keep` stays.
fn cut_half_pipe(over: bool, cut: f64, keep: [f64; 3]) -> Body {
    let (z, start, end) = if over {
        (-5.0, 0.0, PI)
    } else {
        (5.0, -PI, 0.0)
    };
    let half = Curve::Arc {
        center: [0.0, 0.0, z],
        axis: [0.0, -1.0, 0.0],
        reference: [1.0, 0.0, 0.0],
        radius: 5.0,
        start,
        end,
    };
    let up = [0.0, 1.0, 0.0];
    let pipe = extrude(&[half], up, 10.0, 0.0, DraftCorner::Round, false).unwrap();
    let wall = folded(&[[cut, -20.0], [cut, 20.0]], -1.0, 12.0);
    trim_sheet(&pipe, &wall, &[keep]).unwrap()
}

#[test]
fn an_s_bend_of_two_trimmed_pipes_cuts_where_it_is_level() {
    // The bend comes down on the upper pipe, is level at x = 0, and goes on down on the lower
    // one. Each pipe was drawn past x = 0, so its surface alone lies on one side of the sheet.
    let upper = cut_half_pipe(false, 0.0, [-4.0, 5.0, 2.0]);
    let lower = cut_half_pipe(true, 0.0, [4.0, 5.0, -2.0]);
    for piece in [&upper, &lower] {
        // A quarter of a pipe: 2.5*pi*10.
        assert!(rel(area(piece), 25.0 * PI) < 1e-6);
    }
    let bend = stitch(
        solidcore_ops::stitch::gather(&[&upper, &lower]).unwrap(),
        1e-6,
    )
    .unwrap()
    .0;
    // The sheet from x=-10 to 10, 10 wide: 100 on either side.
    let flat = folded(&[[-10.0, 0.0], [10.0, 0.0]], 0.0, 10.0);
    for x in [-5.0, 5.0] {
        let kept = trim_sheet(&flat, &bend, &[[x, 5.0, 0.0]]).unwrap();
        assert!(rel(area(&kept), 100.0) < 1e-6, "{x}: {}", area(&kept));
    }
    // With a wall from (-5, 5) down to (-30, -5), which crosses at x=-17.5, on a sheet from
    // x=-30 to 10: 125 left of it, 175 between the two crossings, 100 right of the bend.
    let wall = folded(&[[-5.0, 5.0], [-30.0, -5.0]], 0.0, 10.0);
    let tool = stitch(
        solidcore_ops::stitch::gather(&[&wall, &upper, &lower]).unwrap(),
        1e-6,
    )
    .unwrap()
    .0;
    let flat = folded(&[[-30.0, 0.0], [10.0, 0.0]], 0.0, 10.0);
    for (x, want) in [(-25.0, 125.0), (-9.0, 175.0), (5.0, 100.0)] {
        let kept = trim_sheet(&flat, &tool, &[[x, 5.0, 0.0]]).unwrap();
        assert!(rel(area(&kept), want) < 1e-6, "{x}: {}", area(&kept));
    }
}

#[test]
fn a_trimmed_pipe_that_touches_inside_its_face_cuts_nothing() {
    // Cut at x = 2, the half pipe still has its lowest line x = 0 inside.
    let pipe = cut_half_pipe(false, 2.0, [-4.0, 5.0, 2.0]);
    let flat = folded(&[[-10.0, 0.0], [10.0, 0.0]], 0.0, 10.0);
    assert_eq!(
        trim_sheet(&flat, &pipe, &[[-5.0, 5.0, 0.0]]).err(),
        Some(Error::CurveDoesNotCut)
    );
}

#[test]
fn shallow_crossing_planes_keep_their_partition() {
    let (flat, _, _) = flat_and_pipe(5.0, 8.0, 10.0, false, 0.0);
    let (cutter, tool) = cubic_partition_tool([-0.004, -0.004 / 3.0, 0.004 / 3.0, 0.004]);
    // z=0.001*x crosses at x=0, however small the normal angle: 4*10=40 kept.
    let kept = trim_sheet(&flat, &cutter, &[[-1.0, 5.0, 0.0]]).unwrap();
    assert!(rel(area(&kept), 40.0) < 1e-6);
    let (cut, _) = split_faces(&flat, &flat.own_order(), &[0], &[tool])
        .unwrap()
        .unwrap();
    assert_eq!(cut.counts().unwrap(), [2, 7, 6]);
}

#[test]
fn a_contact_preserves_the_sheets_existing_edge() {
    let (flat, _, _) = flat_and_pipe(5.0, 8.0, 10.0, false, 0.0);
    let plane = Tool {
        surface: Surface::Plane {
            origin: [0.0; 3],
            u_axis: [0.0, 1.0, 0.0],
            v_axis: [0.0, 0.0, 1.0],
        },
        domain: [[0.0, 10.0], [-100.0, 100.0]],
    };
    let (flat, _) = split_faces(&flat, &flat.own_order(), &[0], &[plane])
        .unwrap()
        .unwrap();
    let (cutter, tool) = cubic_partition_tool([-4.8, 56.0 / 15.0, -8.0 / 3.0, 1.6]);
    let (split, _) = split_faces(&flat, &flat.own_order(), &[0, 1], &[tool])
        .unwrap()
        .unwrap();
    // The original x=0 join remains; only x=2 adds a face: 3 rectangles and 10 edges.
    assert_eq!(split.counts().unwrap(), [3, 10, 8]);
    let kept = trim_sheet(&flat, &cutter, &[[-1.0, 5.0, 0.0]]).unwrap();
    // A common edge already on the sheet keeps its old meaning: the left 4*10=40.
    assert!(rel(area(&kept), 40.0) < 1e-6);
}

#[test]
fn a_turned_and_moved_contact_still_parts_neither_sheet() {
    let (flat, pipe, _) = flat_and_pipe(5.0, 8.0, 10.0, false, 0.0);
    // (x,y,z) -> (z+11,x-7,y+13), a proper rotation followed by translation.
    let frame = [
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0, 0.0],
        [11.0, -7.0, 13.0, 1.0],
    ];
    flat.transform(&frame).unwrap();
    pipe.transform(&frame).unwrap();
    assert_eq!(
        trim_sheet(&flat, &pipe, &[[11.0, -5.0, 18.0]]).err(),
        Some(Error::CurveDoesNotCut)
    );
    assert_eq!(
        trim_sheet(&pipe, &flat, &[[12.0, -4.0, 18.0]]).err(),
        Some(Error::CurveDoesNotCut)
    );
    assert!(rel(area(&flat), 80.0) < 1e-8);
    assert!(rel(area(&pipe), 50.0 * PI) < 1e-8);
}

/// The two regions of a cut, the smaller first, with their areas.
fn two(cut: &Body, regions: &[Region]) -> [(Region, f64); 2] {
    assert_eq!(regions.len(), 2, "{regions:?}");
    let (_, o) = cut.to_record().unwrap();
    assert_eq!(o.faces.len(), 2, "two faces");
    let mut out = [0, 1].map(|i| {
        let r = regions[i];
        (r, cut.face_area(&o, r.face, 1e-8).unwrap())
    });
    out.sort_by(|a, b| a.1.total_cmp(&b.1));
    out
}

/// Whether `p` is on the sheet, inside its boundary.
fn on_sheet(p: [f64; 3]) -> bool {
    p[2].abs() < 1e-9 && (0.0..=20.0).contains(&p[0]) && (0.0..=20.0).contains(&p[1])
}

/// Whether `p` is strictly inside the square [5, 15]^2.
fn in_middle(p: [f64; 3]) -> bool {
    p[0] > 5.0 && p[0] < 15.0 && p[1] > 5.0 && p[1] < 15.0
}

/// The square [5, 15]^2 projected onto the sheet cuts it into the square, area 100, and the
/// sheet round it, area 300, each with a point inside it. Keeping the inside discards the
/// sheet round it, keeping the outside discards the square.
#[test]
fn a_closed_curve_cuts_a_sheet_in_two() {
    let (b, o) = sheet();
    let curves = projected(&b, &o, &square(5.0, 15.0, 5.0));
    let (cut, regions) = split_face_by_curves(&b, &o, 0, &curves, TOL).unwrap();
    let [(inner, inner_area), (outer, outer_area)] = two(&cut, &regions);
    assert!(rel(inner_area, 100.0) < 1e-6, "inside {inner_area}");
    assert!(rel(outer_area, 300.0) < 1e-6, "outside {outer_area}");
    assert!(
        on_sheet(inner.inside) && in_middle(inner.inside),
        "{inner:?}"
    );
    assert!(
        on_sheet(outer.inside) && !in_middle(outer.inside),
        "{outer:?}"
    );
    let (_, co) = cut.to_record().unwrap();
    let inside = remove_faces(&cut, &co, &[outer.face]).unwrap();
    assert_eq!(inside.counts().unwrap()[0], 1, "keep inside: one face");
    assert!(rel(area(&inside), 100.0) < 1e-6, "keep inside");
    let outside = remove_faces(&cut, &co, &[inner.face]).unwrap();
    assert_eq!(outside.counts().unwrap()[0], 1, "keep outside: one face");
    assert!(rel(area(&outside), 300.0) < 1e-6, "keep outside");
    assert_eq!(cut.counts().unwrap()[0], 2, "the cut body stays as it was");
}

/// A line across the whole sheet at y = 10 cuts it into two halves of area 200, one point
/// below the line and one above.
#[test]
fn an_open_curve_from_edge_to_edge_cuts_a_sheet_in_two() {
    let (b, o) = sheet();
    let curves = projected(&b, &o, &[line([-5.0, 10.0, 5.0], [25.0, 10.0, 5.0])]);
    let (cut, regions) = split_face_by_curves(&b, &o, 0, &curves, TOL).unwrap();
    let [(a, a_area), (c, c_area)] = two(&cut, &regions);
    assert!(rel(a_area, 200.0) < 1e-6 && rel(c_area, 200.0) < 1e-6);
    assert!(on_sheet(a.inside) && on_sheet(c.inside), "{regions:?}");
    let below = |p: [f64; 3]| p[1] < 10.0;
    assert!(below(a.inside) != below(c.inside), "{regions:?}");
}

/// A line that stops short of the sheet's boundary at both ends leaves a slit, no region:
/// refused, and so is a curve off the face.
#[test]
fn an_open_curve_inside_the_face_is_refused() {
    let (b, o) = sheet();
    let curves = projected(&b, &o, &[line([5.0, 10.0, 5.0], [15.0, 10.0, 5.0])]);
    assert_eq!(
        split_face_by_curves(&b, &o, 0, &curves, TOL).err(),
        Some(Error::CurveDoesNotCut)
    );
    let off = [line([30.0, 30.0, 0.0], [40.0, 30.0, 0.0])];
    assert_eq!(
        split_face_by_curves(&b, &o, 0, &off, TOL).err(),
        Some(Error::CurveDoesNotCut)
    );
    assert_eq!(b.counts().unwrap()[0], 1, "the sheet stays as it was");
}

/// The sheet follows y=3 up to x=5, then y=3+0.4(x-5). It cuts the square into
/// area 5*3+5*(3+5)/2=35 below and 65 above. Extending either face alone is wrong.
#[test]
fn a_complete_sheet_cuts_regions_without_extending_its_faces() {
    let target = planar_faces(&square(0.0, 10.0, 0.0)).unwrap();
    let cutter = extrude(
        &[
            line([-5.0, 3.0, -5.0], [5.0, 3.0, -5.0]),
            line([5.0, 3.0, -5.0], [15.0, 7.0, -5.0]),
        ],
        [0.0, 0.0, 1.0],
        10.0,
        0.0,
        DraftCorner::Tangent,
        false,
    )
    .unwrap();
    assert_eq!(cutter.counts().unwrap()[0], 2);
    for (points, expected) in [
        (vec![[2.0, 1.0, 0.0]], 35.0),
        (vec![[2.0, 9.0, 0.0]], 65.0),
        (vec![[2.0, 1.0, 0.0], [2.0, 9.0, 0.0]], 100.0),
    ] {
        let kept = trim_sheet(&target, &cutter, &points).unwrap();
        assert!(
            rel(area(&kept), expected) < 1e-9,
            "{} vs {expected}",
            area(&kept)
        );
    }
    assert_eq!(target.counts().unwrap()[0], 1);
    assert_eq!(cutter.counts().unwrap()[0], 2);
}

/// A target of two separate sheets in one body (as a surface extrude of several profiles
/// makes): the walls x in [0, 10], z in [0, 10] at y = 0 and y = 5, each a shell. The sheet
/// z = 4 cuts each wall into 10*4 = 40 below and 10*6 = 60 above; a wall with no point picked
/// is discarded whole. Each kept piece is one rectangle of its wall, its own shell: one face,
/// four edges and four vertices, at the wall's corners on its side of z = 4 and the two points
/// where z = 4 crosses the wall's sides x = 0 and x = 10.
#[test]
fn a_complete_sheet_trims_a_target_of_several_separate_sheets() {
    // The corners of wall `y` from height `z0` to `z1`.
    let corners =
        |y: f64, z0: f64, z1: f64| vec![[0.0, y, z0], [10.0, y, z0], [10.0, y, z1], [0.0, y, z1]];
    let wall = |y: f64| {
        planar_faces(&polygon(&[
            [0.0, y, 0.0],
            [10.0, y, 0.0],
            [10.0, y, 10.0],
            [0.0, y, 10.0],
        ]))
        .unwrap()
    };
    let (a, b) = (wall(0.0), wall(5.0));
    let target = solidcore_ops::stitch::gather(&[&a, &b]).unwrap();
    assert_eq!(target.counts().unwrap()[0], 2);
    let cutter = planar_faces(&polygon(&[
        [-5.0, -5.0, 4.0],
        [15.0, -5.0, 4.0],
        [15.0, 10.0, 4.0],
        [-5.0, 10.0, 4.0],
    ]))
    .unwrap();
    for (points, expected, pieces) in [
        (vec![[2.0, 0.0, 1.0]], 40.0, vec![corners(0.0, 0.0, 4.0)]),
        (
            vec![[2.0, 0.0, 1.0], [2.0, 5.0, 1.0]],
            80.0,
            vec![corners(0.0, 0.0, 4.0), corners(5.0, 0.0, 4.0)],
        ),
        (
            vec![[2.0, 0.0, 1.0], [2.0, 5.0, 9.0]],
            100.0,
            vec![corners(0.0, 0.0, 4.0), corners(5.0, 4.0, 10.0)],
        ),
    ] {
        let kept = trim_sheet(&target, &cutter, &points).unwrap();
        assert!(
            rel(area(&kept), expected) < 1e-9,
            "{points:?}: {} vs {expected}",
            area(&kept)
        );
        let n = pieces.len();
        assert_eq!(kept.counts().unwrap(), [n, 4 * n, 4 * n], "{points:?}");
        let (record, _) = kept.to_record().unwrap();
        assert_eq!(record.shells.len(), n, "{points:?}: one shell per piece");
        let mut want: Vec<[f64; 3]> = pieces.concat();
        for v in &record.vertices {
            let i = want
                .iter()
                .position(|w| (0..3).all(|k| (v.point[k] - w[k]).abs() < 1e-9))
                .unwrap_or_else(|| {
                    panic!(
                        "{points:?}: vertex {:?} is no corner of a kept piece",
                        v.point
                    )
                });
            want.swap_remove(i);
        }
        assert!(want.is_empty(), "{points:?}: corners not found {want:?}");
    }
    assert_eq!(target.counts().unwrap()[0], 2, "the target stays as it was");
}

/// A split keeps every region, each its own body: the bent sheet of
/// `a_complete_sheet_cuts_regions_without_extending_its_faces` cuts the square [0, 10]^2 into
/// 35 below and 65 above, together the square's 100. Two separate walls cut by z = 4 make four
/// pieces, 40 and 60 of each, every piece one face of its own.
#[test]
fn a_complete_sheet_splits_a_sheet_into_every_region() {
    let target = planar_faces(&square(0.0, 10.0, 0.0)).unwrap();
    let cutter = extrude(
        &[
            line([-5.0, 3.0, -5.0], [5.0, 3.0, -5.0]),
            line([5.0, 3.0, -5.0], [15.0, 7.0, -5.0]),
        ],
        [0.0, 0.0, 1.0],
        10.0,
        0.0,
        DraftCorner::Tangent,
        false,
    )
    .unwrap();
    let pieces = split_sheet(&target, &cutter).unwrap();
    let mut areas: Vec<f64> = pieces.iter().map(area).collect();
    areas.sort_by(f64::total_cmp);
    assert_eq!(areas.len(), 2, "{areas:?}");
    assert!(
        rel(areas[0], 35.0) < 1e-9 && rel(areas[1], 65.0) < 1e-9,
        "{areas:?}"
    );
    for piece in &pieces {
        assert_eq!(piece.counts().unwrap()[0], 1, "each region is one face");
    }
    assert_eq!(target.counts().unwrap()[0], 1, "the target stays as it was");

    let wall = |y: f64| {
        planar_faces(&polygon(&[
            [0.0, y, 0.0],
            [10.0, y, 0.0],
            [10.0, y, 10.0],
            [0.0, y, 10.0],
        ]))
        .unwrap()
    };
    let (a, b) = (wall(0.0), wall(5.0));
    let walls = solidcore_ops::stitch::gather(&[&a, &b]).unwrap();
    let plane = planar_faces(&polygon(&[
        [-5.0, -5.0, 4.0],
        [15.0, -5.0, 4.0],
        [15.0, 10.0, 4.0],
        [-5.0, 10.0, 4.0],
    ]))
    .unwrap();
    let pieces = split_sheet(&walls, &plane).unwrap();
    let mut areas: Vec<f64> = pieces.iter().map(area).collect();
    areas.sort_by(f64::total_cmp);
    assert_eq!(areas.len(), 4, "{areas:?}");
    for (got, want) in areas.iter().zip([40.0, 40.0, 60.0, 60.0]) {
        assert!(rel(*got, want) < 1e-9, "{areas:?}");
    }
    for piece in &pieces {
        assert_eq!(
            piece.counts().unwrap(),
            [1, 4, 4],
            "each piece is one rectangle"
        );
    }
}

/// A closed sheet (a full turn of a surface: its shells close) splits into open regions. The
/// box [0, 10]^3 cut by the plane z = 4 makes the bottom and the four walls' lower 40 each,
/// 260, and the top and the walls' upper 60 each, 340: together the box's 600, each piece five
/// faces with an open rim.
#[test]
fn a_complete_sheet_splits_a_closed_sheet_into_open_regions() {
    let closed = make_box([0.0; 3], [10.0; 3]).unwrap();
    let plane = planar_faces(&polygon(&[
        [-5.0, -5.0, 4.0],
        [15.0, -5.0, 4.0],
        [15.0, 15.0, 4.0],
        [-5.0, 15.0, 4.0],
    ]))
    .unwrap();
    let pieces = split_sheet(&closed, &plane).unwrap();
    let mut areas: Vec<f64> = pieces.iter().map(area).collect();
    areas.sort_by(f64::total_cmp);
    assert_eq!(areas.len(), 2, "{areas:?}");
    assert!(
        rel(areas[0], 260.0) < 1e-9 && rel(areas[1], 340.0) < 1e-9,
        "{areas:?}"
    );
    for piece in &pieces {
        assert_eq!(piece.counts().unwrap()[0], 5, "a box's open half");
    }
    assert_eq!(closed.counts().unwrap()[0], 6, "the target stays as it was");
}

/// A closed sheet that holds nothing (the box [0, 10]^3 with its inside void) is trimmed as an
/// open one: by the plane z = 4 it keeps its bottom and the four walls' lower 40 each, 260, or
/// its top and the walls' upper 60 each, 340, five faces with an open rim. It cuts as a sheet
/// too: the plane, 20 x 20, keeps the 100 inside the box or the 300 outside. The same box as a
/// solid stays refused, as the body and as the cutter.
#[test]
fn a_closed_sheet_with_nothing_inside_trims_and_is_trimmed() {
    let solid = make_box([0.0; 3], [10.0; 3]).unwrap();
    let (mut record, _) = solid.to_record().unwrap();
    assert_eq!(record.regions.len(), 2);
    record.regions[1].void = true;
    let (closed, _) = Body::from_record(&record, true).unwrap();
    let plane = planar_faces(&polygon(&[
        [-5.0, -5.0, 4.0],
        [15.0, -5.0, 4.0],
        [15.0, 15.0, 4.0],
        [-5.0, 15.0, 4.0],
    ]))
    .unwrap();
    for (at, want) in [([5.0, 5.0, 0.0], 260.0), ([5.0, 5.0, 10.0], 340.0)] {
        let kept = trim_sheet(&closed, &plane, &[at]).unwrap();
        assert!(rel(area(&kept), want) < 1e-9, "{} vs {want}", area(&kept));
        assert_eq!(kept.counts().unwrap()[0], 5, "a box's open half");
        assert!(!kept.is_manifold_solid().unwrap(), "open again");
    }
    for (at, want) in [([5.0, 5.0, 4.0], 100.0), ([-4.0, -4.0, 4.0], 300.0)] {
        let kept = trim_sheet(&plane, &closed, &[at]).unwrap();
        assert!(rel(area(&kept), want) < 1e-9, "{} vs {want}", area(&kept));
        assert_eq!(kept.counts().unwrap()[0], 1);
    }
    for (a, b) in [(&solid, &plane), (&plane, &solid)] {
        assert_eq!(
            trim_sheet(a, b, &[[5.0, 5.0, 4.5]]).err(),
            Some(Error::Argument)
        );
    }
}

/// A body of an open and a closed sheet is one to trim and to cut with. Two boxes that hold
/// nothing, [0, 10]^3 and the same 20 along x, are one body of 1200; a square across the first
/// alone at z = 4 takes its lower 260 away and leaves 340 beside the other's 600. That body is
/// trimmed again on either piece, and cuts a wide sheet with both. With material in the closed
/// box it is refused, as the body and as the cutter.
#[test]
fn an_open_and_a_closed_sheet_in_one_body_trim_and_are_trimmed() {
    let boxes = [0.0, 20.0].map(|x| make_box([x, 0.0, 0.0], [10.0; 3]).unwrap());
    let both = solidcore_ops::stitch::gather(&[&boxes[0], &boxes[1]]).unwrap();
    let void = |b: &Body, void: bool| {
        let (mut record, _) = b.to_record().unwrap();
        assert!(record.regions.len() > 1);
        for region in record.regions.iter_mut().skip(1) {
            region.void = void;
        }
        Body::from_record(&record, true).unwrap().0
    };
    let across = |x0: f64, x1: f64, z: f64| {
        let at = [[x0, -5.0, z], [x1, -5.0, z], [x1, 15.0, z], [x0, 15.0, z]];
        planar_faces(&polygon(&at)).unwrap()
    };
    let (top, other) = ([5.0, 5.0, 10.0], [25.0, 5.0, 10.0]);
    let mixed = trim_sheet(&void(&both, true), &across(-5.0, 15.0, 4.0), &[top, other]).unwrap();
    assert!(rel(area(&mixed), 940.0) < 1e-9, "{}", area(&mixed));
    assert_eq!(mixed.counts().unwrap()[0], 11);
    for (cutter, want) in [
        (across(-5.0, 15.0, 6.0), 100.0 + 160.0 + 600.0),
        (across(15.0, 35.0, 6.0), 340.0 + 100.0 + 160.0),
        (across(-5.0, 35.0, 6.0), 2.0 * (100.0 + 160.0)),
    ] {
        let again = trim_sheet(&mixed, &cutter, &[top, other]).unwrap();
        assert!(rel(area(&again), want) < 1e-9, "{} vs {want}", area(&again));
    }
    let wide = across(-5.0, 35.0, 6.0);
    let inside = trim_sheet(&wide, &mixed, &[[5.0, 5.0, 6.0], [25.0, 5.0, 6.0]]).unwrap();
    assert!(rel(area(&inside), 200.0) < 1e-9, "{}", area(&inside));
    let filled = void(&mixed, false);
    for (a, b) in [(&filled, &wide), (&wide, &filled)] {
        assert_eq!(trim_sheet(a, b, &[top]).err(), Some(Error::Argument));
    }
}

/// A split refuses what a whole-sheet trim refuses: a cutter that separates nothing, a solid
/// cutter and the same sheet twice. A closed target the cutter misses separates nothing.
#[test]
fn whole_sheet_split_refuses_non_cuts_and_solid_cutters() {
    let target = planar_faces(&square(0.0, 10.0, 0.0)).unwrap();
    let far = planar_faces(&square(0.0, 10.0, 20.0)).unwrap();
    let solid = make_box([0.0; 3], [1.0; 3]).unwrap();
    for (a, b) in [(&target, &far), (&solid, &far)] {
        assert_eq!(split_sheet(a, b).err(), Some(Error::CurveDoesNotCut));
    }
    for (a, b) in [(&target, &solid), (&target, &target)] {
        assert_eq!(split_sheet(a, b).err(), Some(Error::Argument));
    }
}

#[test]
fn whole_sheet_trim_refuses_non_cuts_and_ambiguous_or_hostile_picks() {
    let target = planar_faces(&square(0.0, 10.0, 0.0)).unwrap();
    let cutter = planar_faces(&polygon(&[
        [-5.0, 3.0, -5.0],
        [15.0, 3.0, -5.0],
        [15.0, 3.0, 5.0],
        [-5.0, 3.0, 5.0],
    ]))
    .unwrap();
    assert_eq!(
        trim_sheet(&target, &cutter, &[]).err(),
        Some(Error::Argument)
    );
    assert_eq!(
        trim_sheet(&target, &cutter, &[[f64::NAN, 0.0, 0.0]]).err(),
        Some(Error::Argument)
    );
    assert!(matches!(
        trim_sheet(&target, &cutter, &[[2.0, 3.0, 0.0]]),
        Err(Error::Unsupported(_))
    ));
    let far = planar_faces(&square(0.0, 10.0, 20.0)).unwrap();
    assert_eq!(
        trim_sheet(&target, &far, &[[2.0, 1.0, 0.0]]).err(),
        Some(Error::CurveDoesNotCut)
    );
    let solid = make_box([0.0; 3], [1.0; 3]).unwrap();
    for (a, b) in [(&target, &solid), (&solid, &cutter), (&target, &target)] {
        assert_eq!(
            trim_sheet(a, b, &[[2.0, 1.0, 0.0]]).err(),
            Some(Error::Argument)
        );
    }
}

/// The flat sheet [-10, 30]^2 at z = 10 (40 * 40 = 1600) and the cube [0, 20]^3 (#34048). The
/// cube's walls cut the sheet along the square [0, 20]^2: inside it 20 * 20 = 400, outside it
/// 1600 - 400 = 1200, each one face (the outside one with the square as its hole). A point
/// inside the cube keeps the inside wherever it is, on the sheet or not; one outside keeps the
/// outside. Points pick regions as a cutting sheet's do: both regions keep all 1600, in two
/// faces. The operands are unchanged.
#[test]
fn a_solid_trims_a_sheet_to_its_inside_or_outside() {
    let target = planar_faces(&square(-10.0, 30.0, 10.0)).unwrap();
    let cube = make_box([0.0; 3], [20.0; 3]).unwrap();
    for (keep, expected, faces) in [
        (SolidKeep::Side([10.0, 10.0, 10.0]), 400.0, 1),
        (SolidKeep::Side([5.0, 15.0, 2.0]), 400.0, 1),
        (SolidKeep::Side([-5.0, -5.0, 10.0]), 1200.0, 1),
        (SolidKeep::Side([100.0, 0.0, -50.0]), 1200.0, 1),
        (SolidKeep::Regions(&[[10.0, 10.0, 10.0]]), 400.0, 1),
        (SolidKeep::Regions(&[[-5.0, -5.0, 10.0]]), 1200.0, 1),
        (
            SolidKeep::Regions(&[[-5.0, -5.0, 10.0], [10.0, 10.0, 10.0]]),
            1600.0,
            2,
        ),
    ] {
        let kept = trim_sheet_by_solid(&target, &cube, keep).unwrap();
        assert!(
            rel(area(&kept), expected) < 1e-9,
            "{keep:?}: {} vs {expected}",
            area(&kept)
        );
        assert_eq!(kept.counts().unwrap()[0], faces, "{keep:?}");
    }
    assert_eq!(target.counts().unwrap()[0], 1);
    assert_eq!(cube.counts().unwrap()[0], 6);
}

/// A U-shaped solid, the outline (0, 0), (30, 0), (30, 20), (20, 20), (20, 5), (10, 5),
/// (10, 20), (0, 20) extruded 20 up z, crossed by the wall y = 15 (x in [-10, 40], z in
/// [-10, 30], 50 * 40 = 2000). At y = 15 the U is its two arms, x in [0, 10] and [20, 30], so
/// the wall is cut into two rectangles inside, each 10 * 20 = 200, and the rest outside,
/// 2000 - 400 = 1600, one face with two holes. A point inside one arm keeps both arms (400, two
/// faces): the side, not the region. A point picking a region keeps that arm alone (200).
#[test]
fn a_solid_keeps_every_region_on_the_side_its_point_is_on() {
    let outline = polygon(&[
        [0.0, 0.0, 0.0],
        [30.0, 0.0, 0.0],
        [30.0, 20.0, 0.0],
        [20.0, 20.0, 0.0],
        [20.0, 5.0, 0.0],
        [10.0, 5.0, 0.0],
        [10.0, 20.0, 0.0],
        [0.0, 20.0, 0.0],
    ]);
    let u = extrude(
        &outline,
        [0.0, 0.0, 1.0],
        20.0,
        0.0,
        DraftCorner::Tangent,
        true,
    )
    .unwrap();
    let wall = planar_faces(&polygon(&[
        [-10.0, 15.0, -10.0],
        [40.0, 15.0, -10.0],
        [40.0, 15.0, 30.0],
        [-10.0, 15.0, 30.0],
    ]))
    .unwrap();
    for (keep, expected, faces) in [
        (SolidKeep::Side([5.0, 15.0, 10.0]), 400.0, 2),
        (SolidKeep::Side([25.0, 2.0, 1.0]), 400.0, 2),
        (SolidKeep::Side([15.0, 15.0, 10.0]), 1600.0, 1),
        (SolidKeep::Regions(&[[5.0, 15.0, 10.0]]), 200.0, 1),
    ] {
        let kept = trim_sheet_by_solid(&wall, &u, keep).unwrap();
        assert!(
            rel(area(&kept), expected) < 1e-9,
            "{keep:?}: {} vs {expected}",
            area(&kept)
        );
        assert_eq!(kept.counts().unwrap()[0], faces, "{keep:?}");
    }
}

/// The line through the (x, z) points of `profile` run `width` along y from `y0`: an open sheet of
/// one flat face a segment.
fn folded(profile: &[[f64; 2]], y0: f64, width: f64) -> Body {
    let lines: Vec<Curve> = profile
        .windows(2)
        .map(|w| line([w[0][0], y0, w[0][1]], [w[1][0], y0, w[1][1]]))
        .collect();
    extrude(
        &lines,
        [0.0, 1.0, 0.0],
        width,
        0.0,
        DraftCorner::Tangent,
        false,
    )
    .unwrap()
}

/// A sheet of several faces, trimmed by the cube [0, 20]^3: a region is what hangs together over
/// the sheet's own joins, and its side is that of all its faces.
///
/// The fold at x = 10: the floor z = 10 from x = -10 to 10 and the wall x = 10 from z = 10 to 30,
/// each 20 * 40 = 800, y in [-10, 30]. Inside the cube are the floor's x in [0, 10] and the wall's
/// z in [10, 20], both y in [0, 20]: 200 + 200 = 400 in two faces still joined. Outside: the
/// other 1600 - 400 = 1200, two faces.
///
/// The fold on the cube's wall x = 0: the floor z = 10 from x = -10 to 0 and the slope from
/// (0, 10) to (12, 15), sqrt(144 + 25) = 13 long and inside the cube wherever y in [0, 20] is. The
/// join lies on the cube's boundary and parts the two sides there. With y in [-10, 30]: inside is
/// the slope's 13 * 20 = 260, one face; the outside is the floor's 10 * 40 = 400 and the slope's
/// two margins 13 * 10 each, 660 in three faces. With y in [5, 15] the join is the only place the
/// boundary meets the sheet: inside is the whole slope, 13 * 10 = 130, outside the floor, 100.
#[test]
fn a_solid_trims_a_sheet_of_several_faces() {
    let cube = make_box([0.0; 3], [20.0; 3]).unwrap();
    let inside = SolidKeep::Side([10.0, 10.0, 5.0]);
    let outside = SolidKeep::Side([-5.0, 0.0, 0.0]);
    let bent = folded(&[[-10.0, 10.0], [10.0, 10.0], [10.0, 30.0]], -10.0, 40.0);
    let on_the_wall = [[-10.0, 10.0], [0.0, 10.0], [12.0, 15.0]];
    let wide = folded(&on_the_wall, -10.0, 40.0);
    let narrow = folded(&on_the_wall, 5.0, 10.0);
    for (name, sheet, keep, expected, faces) in [
        ("bent", &bent, inside, 400.0, 2),
        ("bent", &bent, outside, 1200.0, 2),
        ("wide", &wide, inside, 260.0, 1),
        ("wide", &wide, outside, 660.0, 3),
        ("narrow", &narrow, inside, 130.0, 1),
        ("narrow", &narrow, outside, 100.0, 1),
    ] {
        let kept = trim_sheet_by_solid(sheet, &cube, keep)
            .unwrap_or_else(|e| panic!("{name}, {keep:?}: {e}"));
        assert!(
            rel(area(&kept), expected) < 1e-9,
            "{name}, {keep:?}: {} vs {expected}",
            area(&kept)
        );
        assert_eq!(kept.counts().unwrap()[0], faces, "{name}, {keep:?}");
    }
}

/// A sheet that closes on itself, here the whole boundary of the cube [0, 20]^3, is cut by the
/// block [5, 35] x [-5, 25]^2: across x = 5 only. Outside it is the face x = 0 and four walls
/// 5 long, 400 + 4 * 5 * 20 = 800; inside, the face x = 20 and four walls 15 long,
/// 400 + 4 * 15 * 20 = 1600. Five faces each, open where they were cut.
///
/// The block [5, 35] x [-5, 20]^2 ends flush with two of the cube's walls: their 15 * 20 past
/// x = 5 lie on its boundary and are on neither side of it, so a side is refused. Picked by a
/// point, the part it leaves out is the same 800.
#[test]
fn a_solid_trims_a_closed_sheet_open() {
    let shell = make_box([0.0; 3], [20.0; 3]).unwrap();
    let block = make_box([5.0, -5.0, -5.0], [30.0; 3]).unwrap();
    let flush = make_box([5.0, -5.0, -5.0], [30.0, 25.0, 25.0]).unwrap();
    let (out, within) = ([0.0, 10.0, 10.0], [20.0, 10.0, 10.0]);
    for (solid, keep, expected) in [
        (&block, SolidKeep::Side(out), 800.0),
        (&block, SolidKeep::Side(within), 1600.0),
        (&flush, SolidKeep::Regions(&[out]), 800.0),
    ] {
        let kept = trim_sheet_by_solid(&shell, solid, keep).unwrap();
        assert!(
            rel(area(&kept), expected) < 1e-9,
            "{keep:?}: {} vs {expected}",
            area(&kept)
        );
        assert_eq!(kept.counts().unwrap()[0], 5, "{keep:?}");
        assert!(!kept.is_manifold_solid().unwrap(), "{keep:?}: open");
    }
    for p in [out, within] {
        assert_eq!(
            trim_sheet_by_solid(&shell, &flush, SolidKeep::Side(p)).err(),
            Some(Error::Unsupported(SHEET_ON_THE_SOLID_BOUNDARY)),
            "{p:?}"
        );
    }
}

/// Where the solid's boundary runs along the seam of a face that closes on itself, the seam is
/// a cut like any other: only a line of the sheet is on the boundary, no area of it.
///
/// The faces, all centred on the origin and closed about Z with their seam in the half plane
/// y = 0, x > 0: the wall of a cylinder (radius 10, z in [-10, 10], 2 pi 10 * 20 = 400 pi), open
/// at its ends or closed by them (2 * 100 pi more); a sphere of radius 10, 400 pi; and a torus of
/// radii 10 and 4, 4 pi^2 * 10 * 4 = 160 pi^2, whose other seam is a circle in z = 0. The blocks
/// reach past them all from planes through the origin. Each is mirror symmetric in the three
/// coordinate planes, so a block over y > 0 (its wall along the seam) holds half, as does one
/// over x > 0 (the seam inside what it keeps) or z > 0 (along the torus's other seam), and one
/// over a quarter turn (two walls that meet on the axis, one along the seam), or over y > 0 and z > 0, a
/// quarter. The rest is outside.
///
/// A block over x > 10 only touches the wall and the sphere, on the seam: it parts nothing.
#[test]
fn a_seam_on_the_solids_boundary_is_cut_like_any_line() {
    let can = make_cylinder([0.0, 0.0, -10.0], 10.0, 20.0).unwrap();
    let (_, order) = can.to_record().unwrap();
    let ends: Vec<usize> = (0..3)
        .filter(|&f| rel(can.face_area(&order, f, 1e-8).unwrap(), 100.0 * PI) < 1e-6)
        .collect();
    assert_eq!(ends.len(), 2, "two flat ends");
    let wall = remove_faces(&can, &order, &ends).unwrap();
    let sphere = solidcore_ops::make_sphere([0.0; 3], 10.0).unwrap();
    let torus = solidcore_ops::make_torus([0.0; 3], 10.0, 4.0).unwrap();
    let over = |lo: [f64; 3]| make_box(lo, lo.map(|x| if x < 0.0 { 60.0 } else { 30.0 })).unwrap();
    let mut wrong = Vec::new();
    for (name, sheet, whole) in [
        ("wall", &wall, 400.0 * PI),
        ("can", &can, 600.0 * PI),
        ("sphere", &sphere, 400.0 * PI),
        ("torus", &torus, 160.0 * PI * PI),
    ] {
        for (lo, part) in [
            ([-30.0, 0.0, -30.0], 0.5),
            ([0.0, -30.0, -30.0], 0.5),
            ([-30.0, -30.0, 0.0], 0.5),
            ([0.0, 0.0, -30.0], 0.25),
            ([-30.0, 0.0, 0.0], 0.25),
        ] {
            let solid = over(lo);
            for (p, share) in [([5.0; 3], part), ([-5.0; 3], 1.0 - part)] {
                match trim_sheet_by_solid(sheet, &solid, SolidKeep::Side(p)) {
                    Ok(kept) if rel(area(&kept), whole * share) < 1e-6 => {}
                    Ok(kept) => wrong.push(format!(
                        "{name}, block from {lo:?}, {p:?}: {} vs {}",
                        area(&kept),
                        whole * share
                    )),
                    Err(e) => wrong.push(format!("{name}, block from {lo:?}, {p:?}: {e}")),
                }
            }
        }
    }
    let beside = make_box([10.0, -5.0, -5.0], [20.0, 10.0, 10.0]).unwrap();
    for (name, sheet) in [("wall", &wall), ("sphere", &sphere)] {
        for p in [[15.0, 0.0, 0.0], [0.0; 3]] {
            let e = trim_sheet_by_solid(sheet, &beside, SolidKeep::Side(p)).err();
            if e != Some(Error::CurveDoesNotCut) {
                wrong.push(format!("{name}, touched at its seam, {p:?}: {e:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// What a trim by a solid refuses: a side picked on the solid's boundary; a sheet the solid
/// does not part (wholly inside it, wholly outside it, or standing on it along a fold); a side asked of a sheet lying on the
/// cube's top z = 20 (the square [0, 20]^2 of it is on the boundary and has no side, though
/// points still pick the ring around it, 1600 - 400 = 1200); a cutter that is no closed solid
/// (a sheet), the solid itself as the target, and bad picks.
#[test]
fn a_trim_by_a_solid_refuses_what_it_cannot_tell() {
    let target = planar_faces(&square(-10.0, 30.0, 10.0)).unwrap();
    let cube = make_box([0.0; 3], [20.0; 3]).unwrap();
    assert_eq!(
        trim_sheet_by_solid(&target, &cube, SolidKeep::Side([0.0, 10.0, 10.0])).err(),
        Some(Error::Unsupported(SOLID_PICK_ON_THE_BOUNDARY))
    );
    let within = planar_faces(&square(5.0, 15.0, 10.0)).unwrap();
    let beside = planar_faces(&square(40.0, 50.0, 10.0)).unwrap();
    for sheet in [&within, &beside] {
        for keep in [
            SolidKeep::Side([10.0, 10.0, 10.0]),
            SolidKeep::Side([-5.0, -5.0, 10.0]),
            SolidKeep::Regions(&[[10.0, 10.0, 10.0]]),
        ] {
            assert_eq!(
                trim_sheet_by_solid(sheet, &cube, keep).err(),
                Some(Error::CurveDoesNotCut),
                "{keep:?}"
            );
        }
    }
    // A V standing on the cube's top, its fold on the line x = 10, z = 20, y in [5, 15]: the two
    // only touch, both halves are outside, so neither side has anything to trim away.
    let v = folded(&[[0.0, 30.0], [10.0, 20.0], [20.0, 30.0]], 5.0, 10.0);
    for p in [[10.0, 10.0, 10.0], [10.0, 10.0, 40.0]] {
        assert_eq!(
            trim_sheet_by_solid(&v, &cube, SolidKeep::Side(p)).err(),
            Some(Error::CurveDoesNotCut),
            "{p:?}"
        );
    }
    // The sheet z = 20 over the cube's top: the part on the top is on the boundary.
    let lid = planar_faces(&square(-10.0, 30.0, 20.0)).unwrap();
    assert_eq!(
        trim_sheet_by_solid(&lid, &cube, SolidKeep::Side([10.0, 10.0, 10.0])).err(),
        Some(Error::Unsupported(SHEET_ON_THE_SOLID_BOUNDARY))
    );
    // Picked by points, the regions need no side: the ring around the top, 1600 - 400.
    let ring = trim_sheet_by_solid(&lid, &cube, SolidKeep::Regions(&[[-5.0, -5.0, 20.0]])).unwrap();
    assert!(rel(area(&ring), 1200.0) < 1e-9, "{}", area(&ring));
    for (a, b) in [(&target, &target), (&target, &within), (&cube, &cube)] {
        assert_eq!(
            trim_sheet_by_solid(a, b, SolidKeep::Side([10.0, 10.0, 10.0])).err(),
            Some(Error::Argument)
        );
    }
    for keep in [
        SolidKeep::Regions(&[]),
        SolidKeep::Side([f64::NAN, 0.0, 0.0]),
        SolidKeep::Regions(&[[f64::INFINITY, 0.0, 0.0]]),
    ] {
        assert_eq!(
            trim_sheet_by_solid(&target, &cube, keep).err(),
            Some(Error::Argument),
            "{keep:?}"
        );
    }
}

#[test]
fn bad_asks_are_refused() {
    let (b, o) = sheet();
    let curves = projected(&b, &o, &square(5.0, 15.0, 5.0));
    let split = |f, c: &[Curve], t| split_face_by_curves(&b, &o, f, c, t).err();
    assert_eq!(split(1, &curves, TOL), Some(Error::Argument), "no face 1");
    assert_eq!(split(0, &[], TOL), Some(Error::Argument), "no curve");
    assert_eq!(
        split(0, &curves, f64::NAN),
        Some(Error::Argument),
        "tolerance"
    );
    assert_eq!(split(0, &curves, 0.0), Some(Error::Argument), "tolerance");
    let remove = |faces: &[usize]| remove_faces(&b, &o, faces).err();
    assert_eq!(remove(&[]), Some(Error::Argument), "no face");
    assert_eq!(remove(&[0, 0]), Some(Error::Argument), "a face twice");
    assert_eq!(remove(&[1]), Some(Error::Argument), "no face 1");
    assert_eq!(remove(&[usize::MAX]), Some(Error::Argument));
    assert_eq!(remove(&[0]), Some(Error::Empty), "nothing left");
    assert_eq!(b.counts().unwrap()[0], 1, "the sheet stays as it was");
}

/// The half cylinder of radius 10 about Z over y >= 0, from z = 0 to 40: a sheet of one face,
/// area 10 pi * 40.
fn half_cylinder() -> Body {
    let arc = Curve::Arc {
        center: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: 10.0,
        start: 0.0,
        end: PI,
    };
    let b = extrude(
        &[arc],
        [0.0, 0.0, 1.0],
        40.0,
        0.0,
        DraftCorner::Round,
        false,
    )
    .unwrap();
    assert_eq!(b.counts().unwrap()[0], 1, "one face");
    b
}

/// The slot of half width `a` drawn in the plane y = `d`, about the line x = 0: straight sides
/// from z = 12 to 28 and round ends about (0, d, 12) and (0, d, 28). One closed loop.
fn slot(a: f64, d: f64) -> [Curve; 4] {
    // counter-clockwise seen from +y towards the axis: angle 0 along +x, a quarter turn at +z
    let end = |z: f64, start: f64| Curve::Arc {
        center: [0.0, d, z],
        axis: [0.0, -1.0, 0.0],
        reference: [1.0, 0.0, 0.0],
        radius: a,
        start,
        end: start + PI,
    };
    [
        line([a, d, 12.0], [a, d, 28.0]),
        end(28.0, 0.0),
        line([-a, d, 28.0], [-a, d, 12.0]),
        end(12.0, PI),
    ]
}

/// The area the slot of [`slot`] (half width `a`, drawn at the distance `d` from the axis)
/// covers on a cylinder of radius `r` about Z once dropped square onto it, in closed form. A
/// point (x, d, z) of the slot's plane has its foot on the cylinder at the angle atan2(d, x), at
/// the same height, so a width 2 w of the slot at one height lands on the arc 2 r atan(w / d):
/// - the straight run (w = a over a height of 16): 16 * 2 r atan(a / d);
/// - the two round ends (w = sqrt(a^2 - t^2) for t from -a to a, once each): the integral of
///   atan(sqrt(a^2 - t^2) / d) over t from 0 to a is (pi / 2) (sqrt(a^2 + d^2) - d), so the
///   ends cover 2 pi r (sqrt(a^2 + d^2) - d) together.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn slot_area_on_cylinder(r: f64, a: f64, d: f64) -> f64 {
    32.0 * r * det::atan(a / d) + 2.0 * PI * r * ((a * a + d * d).sqrt() - d)
}

/// A slot of half width a = 3 drawn in the plane y = d = 20 and dropped square onto the half
/// cylinder of radius 10 about Z: the piece inside it is [`slot_area_on_cylinder`], 61.7033...;
/// the piece outside is the rest of 10 pi * 40. The straight sides drop onto rulings, exactly;
/// the round ends are within TOL of their true drop, and no longer than the arcs they come from
/// (the drop scales widths by at most r / d < 1 and keeps heights), 2 pi a together: the area is
/// within TOL * 2 pi a of the closed form, 1.9e-5.
#[test]
fn a_slot_dropped_onto_a_half_cylinder_cuts_out_its_closed_form_area() {
    let (r, a, d) = (10.0_f64, 3.0_f64, 20.0_f64);
    let b = half_cylinder();
    let inside = slot_area_on_cylinder(r, a, d);
    let all = PI * r * 40.0;
    let bound = TOL * 2.0 * PI * a;
    // the foot of the slot's middle, and a point of the wall well outside the slot
    let (middle, beside) = ([0.0, r, 20.0], [r, 0.0, 20.0]);

    let slot = [slot(a, d).to_vec()];
    let kept = trim_by_dropped_curves(&b, &slot, &[middle], TOL).unwrap();
    assert_eq!(kept.counts().unwrap()[0], 1, "inside: one face");
    assert!(
        (area(&kept) - inside).abs() < bound,
        "inside {} against {inside}",
        area(&kept)
    );

    let rest = trim_by_dropped_curves(&b, &slot, &[beside], TOL).unwrap();
    assert_eq!(rest.counts().unwrap()[0], 1, "outside: one face");
    assert!(
        (area(&rest) - (all - inside)).abs() < bound,
        "outside {} against {}",
        area(&rest),
        all - inside
    );

    // both regions picked: the whole wall, cut in two faces
    let both = trim_by_dropped_curves(&b, &slot, &[middle, beside], TOL).unwrap();
    assert_eq!(both.counts().unwrap()[0], 2, "both: two faces");
    assert!(rel(area(&both), all) < 1e-9, "both {}", area(&both));
    assert_eq!(
        b.counts().unwrap()[0],
        1,
        "the half cylinder stays as it was"
    );
}

/// The drop is square to the surface, not along the sketch's normal: the same slot drawn twice
/// as far from the axis lands on a narrower arc (atan(a / 2d) for atan(a / d)), where a
/// projection along y would land on the same one. With d = 40 the inside is
/// [`slot_area_on_cylinder`]'s 31.0138...
#[test]
fn a_slot_drawn_farther_away_drops_onto_a_narrower_piece() {
    let (r, a, d) = (10.0_f64, 3.0_f64, 40.0_f64);
    let inside = slot_area_on_cylinder(r, a, d);
    let slot = [slot(a, d).to_vec()];
    let kept = trim_by_dropped_curves(&half_cylinder(), &slot, &[[0.0, r, 20.0]], TOL).unwrap();
    assert!(
        (area(&kept) - inside).abs() < TOL * 2.0 * PI * a,
        "inside {} against {inside}",
        area(&kept)
    );
}

/// Two walls in one body, joined at a right angle along the y axis: the floor z = 0 over
/// x in [0, 10] and the wall x = 0 over z in [0, 10], both over y in [0, 10]. The square
/// [3, 7]^2 drawn 5 above the floor drops onto the floor as itself, area 16; square to the wall
/// it drops onto the one segment y in [3, 7] at z = 5, which bounds nothing, so the wall stays
/// whole. Keeping the square's inside leaves 16; keeping the floor round it leaves the floor's
/// 84 and the whole wall's 100, one region across the join.
#[test]
fn a_face_the_dropped_curves_bound_nothing_on_stays_whole() {
    let chain = [
        line([0.0, 0.0, 10.0], [0.0, 0.0, 0.0]),
        line([0.0, 0.0, 0.0], [10.0, 0.0, 0.0]),
    ];
    let b = extrude(
        &chain,
        [0.0, 1.0, 0.0],
        10.0,
        0.0,
        DraftCorner::Round,
        false,
    )
    .unwrap();
    assert_eq!(b.counts().unwrap()[0], 2, "two faces");
    let above = [polygon(&[
        [3.0, 3.0, 5.0],
        [7.0, 3.0, 5.0],
        [7.0, 7.0, 5.0],
        [3.0, 7.0, 5.0],
    ])];
    let inside = trim_by_dropped_curves(&b, &above, &[[5.0, 5.0, 0.0]], TOL).unwrap();
    assert_eq!(inside.counts().unwrap()[0], 1);
    assert!(rel(area(&inside), 16.0) < 1e-9, "inside {}", area(&inside));
    // a point on the wall picks the wall's region, which runs on round the square
    let round = trim_by_dropped_curves(&b, &above, &[[0.0, 5.0, 8.0]], TOL).unwrap();
    assert_eq!(round.counts().unwrap()[0], 2);
    assert!(rel(area(&round), 184.0) < 1e-9, "round {}", area(&round));
}

/// Lines cut in on one face only: on two 10 square walls of an L, a square drawn on the floor
/// (z = 0) and named for it leaves 100 - 16 of it and the wall whole; and a line that ends on
/// another's in one piece of the face cuts there too. The 10 square floor cut across at x = 4,
/// and by the line y = 5 from x = 0 to x = 8 and the line x = 8 from y = 0 to y = 10: the first
/// line's far piece hangs in the face till the last is cut in, and the corner x > 8 is 20, the
/// middle's lower half 4 x 5 = 20, its left lower piece 4 x 5 = 20.
#[test]
fn chains_named_for_a_face_cut_that_face_in_every_piece_they_can() {
    let floor = planar_faces(&polygon(&[
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
    ]))
    .unwrap();
    let across = |x: f64| vec![line([x, 0.0, 0.0], [x, 10.0, 0.0])];
    let along = vec![line([0.0, 5.0, 0.0], [8.0, 5.0, 0.0])];
    let chains = [(0, across(4.0)), (0, along), (0, across(8.0))];
    for (pick, want) in [
        ([2.0, 2.0, 0.0], 20.0),
        ([6.0, 2.0, 0.0], 20.0),
        ([6.0, 7.0, 0.0], 20.0),
        ([9.0, 5.0, 0.0], 20.0),
    ] {
        let kept = trim_faces_by_curves(&floor, &chains, &[pick], TOL).unwrap();
        assert!(rel(area(&kept), want) < 1e-9, "{pick:?}: {}", area(&kept));
    }
    // a line that bounds nothing is left out; alone it is refused, and so is a face past the body's
    let hanging = vec![line([1.0, 1.0, 0.0], [2.0, 1.0, 0.0])];
    let with = [(0, across(4.0)), (0, hanging.clone())];
    let kept = trim_faces_by_curves(&floor, &with, &[[2.0, 5.0, 0.0]], TOL).unwrap();
    assert!(rel(area(&kept), 40.0) < 1e-9, "{}", area(&kept));
    assert_eq!(
        trim_faces_by_curves(&floor, &[(0, hanging)], &[[2.0, 5.0, 0.0]], TOL).err(),
        Some(Error::CurveDoesNotCut)
    );
    assert_eq!(
        trim_faces_by_curves(&floor, &[(1, across(4.0))], &[[2.0, 5.0, 0.0]], TOL).err(),
        Some(Error::Argument)
    );
}

/// What a dropped-curve trim refuses: a curve that bounds nothing (an open line that stops
/// inside the sheet), a curve that lands nowhere on the body, a point on the cut line itself,
/// and hostile numbers. The body stays as it was.
#[test]
fn a_dropped_trim_refuses_what_does_not_cut_or_cannot_be_picked() {
    let (b, _) = sheet();
    // one chain
    let trim =
        |c: &[Curve], p: &[[f64; 3]], t| trim_by_dropped_curves(&b, &[c.to_vec()], p, t).err();
    let inner = square(5.0, 15.0, 5.0);
    let on = [10.0, 10.0, 0.0];
    let slit = [line([5.0, 10.0, 5.0], [15.0, 10.0, 5.0])];
    assert_eq!(trim(&slit, &[on], TOL), Some(Error::CurveDoesNotCut));
    // a curve beside the sheet lands on no face, alone or with a square that does cut
    let off = [line([30.0, 30.0, 5.0], [40.0, 30.0, 5.0])];
    assert!(matches!(
        trim(&off, &[on], TOL),
        Some(Error::Unsupported(_))
    ));
    assert!(matches!(
        trim_by_dropped_curves(&b, &[inner.clone(), off.to_vec()], &[on], TOL),
        Err(Error::Unsupported(_))
    ));
    assert_eq!(
        trim_by_dropped_curves(&b, &[], &[on], TOL).err(),
        Some(Error::Argument),
        "no chain"
    );
    // on the cut line x = 5: as near the square as the sheet round it
    assert!(matches!(
        trim(&inner, &[[5.0, 10.0, 0.0]], TOL),
        Some(Error::Unsupported(_))
    ));
    assert_eq!(
        trim(&[], &[on], TOL),
        Some(Error::Argument),
        "an empty chain"
    );
    assert_eq!(trim(&inner, &[], TOL), Some(Error::Argument), "no point");
    assert_eq!(
        trim(&inner, &[[f64::NAN, 0.0, 0.0]], TOL),
        Some(Error::Argument)
    );
    assert_eq!(
        trim(&inner, &[[f64::INFINITY, 0.0, 0.0]], TOL),
        Some(Error::Argument)
    );
    assert_eq!(trim(&inner, &[on], f64::NAN), Some(Error::Argument));
    assert_eq!(trim(&inner, &[on], 0.0), Some(Error::Argument));
    let many = vec![on; MAX_PICKS + 1];
    assert_eq!(trim(&inner, &many, TOL), Some(Error::Argument));
    assert_eq!(b.counts().unwrap()[0], 1, "the sheet stays as it was");
    // and the square does cut it: inside 100, outside 300
    let kept = trim_by_dropped_curves(&b, std::slice::from_ref(&inner), &[on], TOL).unwrap();
    assert!(rel(area(&kept), 100.0) < 1e-9, "{}", area(&kept));
    let round = trim_by_dropped_curves(&b, &[inner], &[[1.0, 1.0, 0.0]], TOL).unwrap();
    assert!(rel(area(&round), 300.0) < 1e-9, "{}", area(&round));
}

/// The dropped curves are cut where the face ends, not where its surface's parameter box does:
/// the triangle (0, 0), (20, 0), (0, 20) at z = 0 is half of its box, and the line y = 5 drawn
/// above it from x = -5 to 25 drops onto the box's whole width. It divides the triangle into
/// the strip below it, 20 * 5 - 5^2 / 2 = 87.5, and the triangle above it, 15^2 / 2 = 112.5.
#[test]
fn a_dropped_curve_past_a_faces_boundary_is_cut_at_the_boundary() {
    let b = planar_faces(&polygon(&[
        [0.0, 0.0, 0.0],
        [20.0, 0.0, 0.0],
        [0.0, 20.0, 0.0],
    ]))
    .unwrap();
    let across = [vec![line([-5.0, 5.0, 5.0], [25.0, 5.0, 5.0])]];
    let below = trim_by_dropped_curves(&b, &across, &[[2.0, 1.0, 0.0]], TOL).unwrap();
    assert!(rel(area(&below), 87.5) < 1e-9, "below {}", area(&below));
    let above = trim_by_dropped_curves(&b, &across, &[[2.0, 9.0, 0.0]], TOL).unwrap();
    assert!(rel(area(&above), 112.5) < 1e-9, "above {}", area(&above));
}

/// On a whole cylinder (radius 10 about Z, 40 high, with its two flat ends) the wall is one
/// face closed on its seam, the ruling at y = 0, x = 10. A slot drawn facing the wall from
/// +y, -x or -y lies clear of the seam and cuts out [`slot_area_on_cylinder`]'s piece as one
/// face, within the bound of [`a_slot_dropped_onto_a_half_cylinder_cuts_out_its_closed_form_area`];
/// the flat ends, on which the dropped slot bounds nothing, stay whole. Facing the wall from +x
/// the slot's round ends cross the seam (#20836): the drop splits them cleanly on the seam, so
/// the cut keeps the slot as two faces joined along the body's seam edge (still one region,
/// since the seam is not a cut line) with the same closed-form area.
#[test]
fn a_slot_across_a_closed_faces_seam_cuts_like_one_clear_of_it() {
    let (r, a, d) = (10.0_f64, 3.0_f64, 20.0_f64);
    let can = make_cylinder([0.0; 3], r, 40.0).unwrap();
    assert_eq!(can.counts().unwrap()[0], 3, "a wall and two ends");
    let inside = slot_area_on_cylinder(r, a, d);
    // the slot of [`slot`] turned about Z to face the wall along the unit n
    let facing = |n: [f64; 2]| {
        let at = |s: f64, z: f64| [n[0] * d + n[1] * s, n[1] * d - n[0] * s, z];
        let end = |z: f64, start: f64| Curve::Arc {
            center: at(0.0, z),
            axis: [-n[0], -n[1], 0.0],
            reference: [n[1], -n[0], 0.0],
            radius: a,
            start,
            end: start + PI,
        };
        [
            line(at(a, 12.0), at(a, 28.0)),
            end(28.0, 0.0),
            line(at(-a, 28.0), at(-a, 12.0)),
            end(12.0, PI),
        ]
    };
    for (n, want_faces) in [
        ([0.0, 1.0], 1),
        ([-1.0, 0.0], 1),
        ([0.0, -1.0], 1),
        ([1.0, 0.0], 2),
    ] {
        let foot = [n[0] * r, n[1] * r, 20.0];
        let kept = trim_by_dropped_curves(&can, &[facing(n).to_vec()], &[foot], TOL).unwrap();
        assert_eq!(
            kept.counts().unwrap()[0],
            want_faces,
            "{n:?}: expected {want_faces} face(s)"
        );
        assert!(
            (area(&kept) - inside).abs() < TOL * 2.0 * PI * a,
            "{n:?}: inside {} against {inside}",
            area(&kept)
        );
    }
    assert_eq!(can.counts().unwrap()[0], 3, "the cylinder stays as it was");
}

/// Two lines that cross (x = 10 and y = 10, each a chain) cut the sheet [0, 20]^2 into four
/// squares of 100. The second line splits the first line's edge where they cross, and both
/// pieces of it stay cut lines: a point picks its own square alone, whichever it is, and two
/// points pick two.
#[test]
fn crossing_cut_lines_part_all_the_regions_they_bound() {
    let (b, _) = sheet();
    let cross = [
        vec![line([10.0, -5.0, 5.0], [10.0, 25.0, 5.0])],
        vec![line([-5.0, 10.0, 5.0], [25.0, 10.0, 5.0])],
    ];
    for p in [
        [5.0, 5.0, 0.0],
        [15.0, 5.0, 0.0],
        [15.0, 15.0, 0.0],
        [5.0, 15.0, 0.0],
    ] {
        let kept = trim_by_dropped_curves(&b, &cross, &[p], TOL).unwrap();
        assert_eq!(kept.counts().unwrap()[0], 1, "{p:?}");
        assert!(rel(area(&kept), 100.0) < 1e-9, "{p:?}: {}", area(&kept));
    }
    let opposite = [[5.0, 5.0, 0.0], [15.0, 15.0, 0.0]];
    let two = trim_by_dropped_curves(&b, &cross, &opposite, TOL).unwrap();
    assert_eq!(two.counts().unwrap()[0], 2);
    assert!(rel(area(&two), 200.0) < 1e-9, "{}", area(&two));
}

/// A chain that ends on another chain's line cuts whichever is listed first. The line y = 10
/// halves the sheet [0, 20]^2; the line x = 10 from y = 10 up past the sheet's edge halves the
/// upper half. Alone the second leaves a slit, so listed first it waits for the first. The
/// lower half is 200 and the two upper pieces are 100 each.
#[test]
fn a_chain_that_ends_on_another_chains_line_cuts_in_either_order() {
    let (b, _) = sheet();
    let across = vec![line([-5.0, 10.0, 5.0], [25.0, 10.0, 5.0])];
    let up = vec![line([10.0, 10.0, 5.0], [10.0, 25.0, 5.0])];
    for chains in [[across.clone(), up.clone()], [up, across]] {
        for (p, want) in [
            ([5.0, 5.0, 0.0], 200.0),
            ([5.0, 15.0, 0.0], 100.0),
            ([15.0, 15.0, 0.0], 100.0),
        ] {
            let kept = trim_by_dropped_curves(&b, &chains, &[p], TOL).unwrap();
            assert_eq!(kept.counts().unwrap()[0], 1, "{p:?}");
            assert!(rel(area(&kept), want) < 1e-9, "{p:?}: {}", area(&kept));
        }
    }
}

/// A chain that bounds nothing is refused, however well the others cut; it never goes missing
/// from a cut that succeeds. On the triangle (0, 0), (20, 0), (0, 20) the line y = 5 cuts, as
/// in [`a_dropped_curve_past_a_faces_boundary_is_cut_at_the_boundary`]. With it:
/// - a segment from (12, 12) to (15, 12) drops inside the triangle's parameter box but off the
///   triangle itself;
/// - a segment from (2, 8) to (4, 8) drops inside the triangle and ends there, a slit.
///
/// Each is refused in either order, and the triangle stays as it was.
#[test]
fn a_chain_that_bounds_nothing_is_refused_beside_one_that_cuts() {
    let b = planar_faces(&polygon(&[
        [0.0, 0.0, 0.0],
        [20.0, 0.0, 0.0],
        [0.0, 20.0, 0.0],
    ]))
    .unwrap();
    let across = vec![line([-5.0, 5.0, 5.0], [25.0, 5.0, 5.0])];
    let off_the_face = vec![line([12.0, 12.0, 5.0], [15.0, 12.0, 5.0])];
    let slit = vec![line([2.0, 8.0, 5.0], [4.0, 8.0, 5.0])];
    let keep = [[2.0, 1.0, 0.0]];
    for stray in [off_the_face, slit] {
        for chains in [[across.clone(), stray.clone()], [stray, across.clone()]] {
            assert_eq!(
                trim_by_dropped_curves(&b, &chains, &keep, TOL).err(),
                Some(Error::CurveDoesNotCut)
            );
        }
    }
    assert_eq!(b.counts().unwrap()[0], 1, "the triangle stays as it was");
}

/// A cut line that ends on an edge two faces share splits that edge, and both pieces still
/// join the faces. The floor and wall of
/// [`a_face_the_dropped_curves_bound_nothing_on_stays_whole`] with the line y = 5 drawn above
/// the floor from the fold to the floor's far side: the floor is cut in two halves of 50, each
/// still joined to the wall along its piece of the fold, so the whole body is one region. Any
/// point keeps all of it: three faces, 200.
#[test]
fn a_cut_that_splits_a_shared_edge_leaves_its_faces_joined() {
    let chain = [
        line([0.0, 0.0, 10.0], [0.0, 0.0, 0.0]),
        line([0.0, 0.0, 0.0], [10.0, 0.0, 0.0]),
    ];
    let b = extrude(
        &chain,
        [0.0, 1.0, 0.0],
        10.0,
        0.0,
        DraftCorner::Round,
        false,
    )
    .unwrap();
    let across = [vec![line([-5.0, 5.0, 5.0], [15.0, 5.0, 5.0])]];
    for p in [[5.0, 2.0, 0.0], [5.0, 8.0, 0.0], [0.0, 5.0, 8.0]] {
        let kept = trim_by_dropped_curves(&b, &across, &[p], TOL).unwrap();
        assert_eq!(kept.counts().unwrap()[0], 3, "{p:?}");
        assert!(rel(area(&kept), 200.0) < 1e-9, "{p:?}: {}", area(&kept));
    }
}

/// A cylinder wall of radius `R` = 200 over 0 to 240 degrees, `H` = 230.5898 high, cut by the
/// plane z = `Z0` - `NX` x - `NY` y, falls into three pieces: the wall under the plane, and above
/// it a piece at each end. The one at the 240 degree end is a corner about 21 high and 55 wide,
/// between two of the lines a point inside a face was looked for on, spread over the whole wall
/// (solidcraft#36950). Every piece has a point inside it, on the wall and on its own side of the
/// plane, and the areas are the closed forms: with `A` = |(NX, NY)|, `p` its angle and
/// z(t) = Z0 - R A cos(t - p), the integral of R |H - z(t)| over the angles where z(t) < H.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_small_corner_a_slanted_plane_cuts_off_a_cylinder_wall_has_a_point_inside() {
    const R: f64 = 200.0;
    const H: f64 = 230.5898;
    const Z0: f64 = 180.758_542_011_212_2;
    const NX: f64 = 0.421_272_279_379_319_55;
    const NY: f64 = -0.077_530_521_528_935_14;
    let end = 240.0_f64.to_radians();
    let arc = Curve::Arc {
        center: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: R,
        start: 0.0,
        end,
    };
    let up = [0.0, 0.0, 1.0];
    let wall = extrude(&[arc], up, H, 0.0, DraftCorner::Round, false).unwrap();
    // two unit directions of the plane, square to each other
    let len = det::hypot(NX, NY);
    let (cx, cy) = (NX / len, NY / len);
    let slope = det::hypot(1.0, len);
    let plane = Tool {
        surface: Surface::Plane {
            origin: [0.0, 0.0, Z0],
            u_axis: [cx / slope, cy / slope, -len / slope],
            v_axis: [-cy, cx, 0.0],
        },
        domain: [[-1000.0, 1000.0], [-1000.0, 1000.0]],
    };
    let (cut, _) = split_faces(&wall, &wall.own_order(), &[0], &[plane])
        .unwrap()
        .unwrap();
    let order = cut.own_order();
    let points = cut.face_internal_points(&order).unwrap();
    assert_eq!(points.len(), 3, "the plane leaves three pieces");

    let above = |p: [f64; 3]| p[2] - (Z0 - NX * p[0] - NY * p[1]);
    let mut areas = [0.0; 3];
    for (f, &p) in points.iter().enumerate() {
        assert!((det::hypot(p[0], p[1]) - R).abs() < 1e-6, "{p:?}");
        assert!(above(p).abs() > 1e-3, "{p:?} is on the cut");
        assert!(cut.point_on_face(&order, f, p, 1e-9).unwrap().is_some());
        let piece = if above(p) < 0.0 {
            0
        } else if p[1] > 0.0 {
            1
        } else {
            2
        };
        assert_eq!(areas[piece], 0.0, "two points in one piece");
        areas[piece] = cut.face_area(&order, f, 1e-8).unwrap();
    }

    // the plane meets the top edge at p + s and p + 2 pi - s
    let phase = det::atan2(NY, NX);
    let s = det::acos((Z0 - H) / (R * len));
    let over = |a: f64, b: f64| {
        R * ((H - Z0) * (b - a) + R * len * (det::sin(b - phase) - det::sin(a - phase)))
    };
    let first = over(0.0, phase + s);
    let corner = over(phase + 2.0 * PI - s, end);
    let below = R * end * H - first - corner;
    for (got, want) in areas.into_iter().zip([below, first, corner]) {
        assert!(rel(got, want) < 1e-7, "area {got}, by hand {want}");
    }
}

/// A cut made again along one of its two lines. The sheet [0, 20]^2 cut at x = 5 and at x = 15 is
/// three faces, 5 x 20 = 100, 10 x 20 = 200 and 5 x 20 = 100. The whole sheet cut along the edge
/// at x = 15 of that cut alone is two, 15 x 20 = 300 and 5 x 20 = 100, both from its one face; the
/// line at x = 5 is gone. No line, a face or an edge past its record is a bad argument.
#[test]
fn a_sheet_is_cut_again_along_one_line_of_an_earlier_cut() {
    let (b, o) = sheet();
    let across = |x: f64| line([x, -5.0, 5.0], [x, 25.0, 5.0]);
    let lines = projected(&b, &o, &[across(5.0), across(15.0)]);
    let (first, regions) = split_face_by_curves(&b, &o, 0, &lines, TOL).unwrap();
    assert_eq!(regions.len(), 3);
    let (record, first_order) = first.to_record().unwrap();
    // the edge whose both ends are at x = 15
    let at_15: Vec<usize> = (0..record.edges.len())
        .filter(|&e| {
            let ends = &record.edges[e].vertices;
            !ends.is_empty()
                && ends
                    .iter()
                    .all(|&v| (record.vertices[v as usize].point[0] - 15.0).abs() < 1e-9)
        })
        .collect();
    assert_eq!(at_15.len(), 1, "{at_15:?}");
    let (again, history) =
        split_faces_along_edges(&b, &o, &first, &first_order, &[(0, at_15[0])]).unwrap();
    let (_, order) = again.to_record().unwrap();
    let mut areas: Vec<f64> = (0..order.faces.len())
        .map(|f| again.face_area(&order, f, 1e-8).unwrap())
        .collect();
    areas.sort_by(f64::total_cmp);
    assert_eq!(areas.len(), 2, "{areas:?}");
    assert!(
        rel(areas[0], 100.0) < 1e-9 && rel(areas[1], 300.0) < 1e-9,
        "{areas:?}"
    );
    assert_eq!(history.faces.len(), 2);
    assert!(history
        .faces
        .iter()
        .all(|f| f.origins == [FaceOrigin::Face(0)]));
    assert!(rel(area(&b), 400.0) < 1e-9, "the sheet is unchanged");
    for bad in [&[][..], &[(1, at_15[0])], &[(0, record.edges.len())]] {
        assert!(matches!(
            split_faces_along_edges(&b, &o, &first, &first_order, bad),
            Err(Error::Argument)
        ));
    }
}

/// The wall of a cylinder of radius 10 about z from z = 0 to 40 (its caps taken out): an open
/// sheet of one face, with its seam and a closed circle at each end. Its record order, its
/// record, and the record indices of its circle at z = 0 and of its seam.
fn open_cylinder() -> (Body, Order, Record, usize, usize) {
    let solid = make_cylinder([0.0; 3], 10.0, 40.0).unwrap();
    let (_, order) = solid.to_record().unwrap();
    let caps: Vec<usize> = (0..order.faces.len())
        .filter(|&f| solid.face_plane_normal(&order, f).unwrap().is_some())
        .collect();
    let wall = remove_faces(&solid, &order, &caps).unwrap();
    let (r, o) = wall.to_record().unwrap();
    assert_eq!(r.faces.len(), 1, "one face");
    let seam = (0..r.edges.len())
        .find(|&e| r.edges[e].uses.len() == 2)
        .unwrap();
    let circle = (0..r.edges.len())
        .find(|&e| {
            let [s, z] = r.edges[e].vertices;
            r.edges[e].uses.len() == 1 && s == z && r.vertices[s as usize].point[2].abs() < 1e-9
        })
        .unwrap();
    (wall, o, r, circle, seam)
}

/// The closed cubic spline at height `z` through `n` points spaced evenly round the circle of
/// radius `r` about z, the first at `first` steps of 2 pi / n.
///
/// With t = 2 pi / n, a uniform cubic B-spline is (P0 + 4 P1 + P2) / 6 at the knot of its control
/// point P1, so control points t apart on a circle of radius 6 r / (4 + 2 cos t) meet the
/// points. Clamped at its two ends, its control points are its start, (2 P0 + P1) / 3, P1 to
/// P(n-1), (P(n-1) + 2 Pn) / 3 and its end.
#[allow(clippy::disallowed_methods)] // the test's construction, not ops computing geometry
fn spline_ring(r: f64, n: u32, first: f64, z: f64) -> Curve {
    let step = 2.0 * PI / f64::from(n);
    let c = 6.0 * r / (4.0 + 2.0 * det::cos(step));
    let control = |i: u32| {
        let a = (f64::from(i % n) + first) * step;
        [c * det::cos(a), c * det::sin(a)]
    };
    let mix = |parts: &[(f64, u32)]| {
        let mut p = [0.0, 0.0, z, 1.0];
        for &(w, i) in parts {
            let q = control(i);
            p[0] += w * q[0];
            p[1] += w * q[1];
        }
        p
    };
    let (third, sixth) = (1.0 / 3.0, 1.0 / 6.0);
    let end = mix(&[(sixth, n - 1), (4.0 * sixth, 0), (sixth, 1)]);
    let mut points = vec![end, mix(&[(2.0 * third, 0), (third, 1)])];
    points.extend((1..n).map(|i| mix(&[(1.0, i)])));
    points.push(mix(&[(third, n - 1), (2.0 * third, 0)]));
    points.push(end);
    let mut knots = vec![0.0; 4];
    knots.extend((1..n).map(f64::from));
    knots.extend([f64::from(n); 4]);
    Curve::Nurbs {
        degree: 3,
        points,
        knots,
    }
}

/// #36885: a spline ring through 17 or 33 points (the last on the first) at the height d on a
/// tube of radius R = 20 and height h = 20 cuts it in two there, also at 0.035 R and 0.04 R from
/// its edge, and from a start on the wall's seam or half a step beside it. The ring lies a little
/// inside the wall between its points, but at the height d throughout, and drops along the
/// wall's normals, which are level. So the areas are 2 pi R d and 2 pi R (h - d), each within
/// the tolerance's band along the cut, 2 pi R times the tolerance, twice for the fit's two ends.
#[test]
fn a_spline_ring_close_to_a_tubes_edge_cuts_the_tube_in_two() {
    let (r, h) = (20.0, 20.0);
    let solid = make_cylinder([0.0; 3], r, h).unwrap();
    let (_, order) = solid.to_record().unwrap();
    let caps: Vec<usize> = (0..order.faces.len())
        .filter(|&f| solid.face_plane_normal(&order, f).unwrap().is_some())
        .collect();
    let wall = remove_faces(&solid, &order, &caps).unwrap();
    let round = 2.0 * PI * r;
    let bound = 2.0 * round * TOL;
    for n in [16, 32] {
        for first in [0.0, 0.5] {
            for d in [0.035 * r, 0.04 * r] {
                let what = format!("{n} spans from {first} at {d}");
                let chain = [vec![spline_ring(r, n, first, d)]];
                // points of the wall opposite the seam, below and above the ring
                let (below, above) = ([-r, 0.0, d / 2.0], [-r, 0.0, (d + h) / 2.0]);
                let both = trim_by_dropped_curves(&wall, &chain, &[below, above], TOL).unwrap();
                assert_eq!(both.counts().unwrap()[0], 2, "{what}: two faces");
                for (point, want) in [(below, round * d), (above, round * (h - d))] {
                    let kept = trim_by_dropped_curves(&wall, &chain, &[point], TOL).unwrap();
                    assert_eq!(kept.counts().unwrap()[0], 1, "{what}: one face");
                    let got = area(&kept);
                    assert!((got - want).abs() < bound, "{what}: {got} against {want}");
                }
            }
        }
    }
}

/// Record edge `e`'s parameter at fraction `f` of its interval.
fn param(r: &Record, e: usize, f: f64) -> f64 {
    let [lo, hi] = r.edges[e].interval;
    lo + f * (hi - lo)
}

/// Record edge `e`'s point at its parameter `t`.
fn edge_point(r: &Record, e: usize, t: f64) -> [f64; 3] {
    let p = ExactCurve::new(r.edges[e].parameters())
        .unwrap()
        .point(t)
        .unwrap();
    [p.x, p.y, p.z]
}

#[allow(clippy::disallowed_methods)] // the test's distance, not ops computing geometry
fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// A box of sides 8, 16 and 32 (powers of two, so a straight edge's point at the middle of its
/// interval and that parameter map to each other exactly), and its record.
fn power_of_two_box() -> (Body, Order, Record) {
    let b = make_box([0.0; 3], [8.0, 16.0, 32.0]).unwrap();
    let (r, o) = b.to_record().unwrap();
    (b, o, r)
}

/// A sheet's edges cut at their own parameters: an open cylinder's circle at z = 0 four times,
/// out of order, one parameter repeated and two in one piece, and its seam once. Each new
/// vertex is its curve's point at its parameter, the repeat falls on the first cut's vertex,
/// each cut edge's pieces run in increasing parameter between its cuts, both uses of the seam
/// are cut, every face is kept and each piece comes from its edge. The result is a valid sheet
/// (no solid contract), and a second run gives the same record.
#[test]
fn a_sheets_edges_are_cut_at_their_parameters() {
    let (b, o, r, circle, seam) = open_cylinder();
    let t = [0.6, 0.2, 0.6, 0.3].map(|f| param(&r, circle, f));
    let mid = param(&r, seam, 0.5);
    let on = |edge, t| EdgeCut {
        edge,
        at: CutAt::Parameter(t),
    };
    let cuts = [
        on(circle, t[0]),
        on(circle, t[1]),
        on(seam, mid),
        on(circle, t[2]),
        on(circle, t[3]),
    ];
    let first = split_edges(&b, &o, &cuts).unwrap();
    let (cut, history) = first.split.as_ref().unwrap();
    let (cr, _) = cut.to_record().unwrap();
    let new = |i: usize| match first.cuts[i] {
        CutMade::Vertex(v) => v,
        m => panic!("cut {i}: {m:?}"),
    };
    // the curve's point at the parameter, to the rounding of two evaluations of one curve at
    // radius 10 (hundreds of ulps of 10, far below the edge's tolerance)
    for (i, e, t) in [
        (0, circle, t[0]),
        (1, circle, t[1]),
        (2, seam, mid),
        (4, circle, t[3]),
    ] {
        let p = cr.vertices[new(i)].point;
        assert!(dist(p, edge_point(&r, e, t)) < 1e-12, "cut {i}: {p:?}");
    }
    assert_eq!(first.cuts[3], CutMade::OnVertex(new(0)), "the repeat");
    let mut cut_edges = vec![circle, seam];
    cut_edges.sort_unstable();
    assert_eq!(
        first.pieces.iter().map(|(e, _)| *e).collect::<Vec<_>>(),
        cut_edges
    );
    for (e, pieces) in &first.pieces {
        let [lo, hi] = r.edges[*e].interval;
        let bounds = if *e == circle {
            vec![lo, t[1], t[3], t[0], hi]
        } else {
            vec![lo, mid, hi]
        };
        assert_eq!(pieces.len(), bounds.len() - 1, "{e}: {pieces:?}");
        for (p, w) in pieces.iter().zip(bounds.windows(2)) {
            assert_eq!(p.interval, [w[0], w[1]], "{e}: {pieces:?}");
            assert_eq!(history.edges[p.edge], vec![*e], "{e}: {pieces:?}");
            if *e == seam {
                assert_eq!(cr.edges[p.edge].uses.len(), 2, "both uses of the seam cut");
            }
        }
    }
    assert_eq!(history.faces.len(), 1);
    assert_eq!(history.faces[0].change, Change::Kept);
    assert_eq!(history.faces[0].origins, vec![FaceOrigin::Face(0)]);
    assert_eq!(history.edges.len(), r.edges.len() + 4);
    assert!(history.edges.iter().all(|h| h.len() == 1), "{history:?}");
    assert!(!cut.is_manifold_solid().unwrap());
    assert!(cut.check(CheckLevel::All).unwrap().is_valid());
    let again = split_edges(&b, &o, &cuts).unwrap();
    assert_eq!(again.cuts, first.cuts);
    assert_eq!(again.pieces, first.pieces);
    assert_eq!(again.split.unwrap().0.to_record().unwrap().0, cr);
}

/// Every edge of a solid cut at its middle parameter is the cut [`split_edges_at`] makes at that
/// parameter's point, whichever way the record's parameter runs along each line (with its
/// vector, or negated against it): the same record and history, a proved solid, every face
/// kept, both pieces from the edge.
#[test]
fn a_solids_edges_cut_at_a_parameter_are_the_cuts_at_their_points() {
    let (b, o, r) = power_of_two_box();
    for e in 0..r.edges.len() {
        let t = param(&r, e, 0.5);
        let at = [EdgeCut {
            edge: e,
            at: CutAt::Parameter(t),
        }];
        let by_t = split_edges(&b, &o, &at).unwrap();
        let (cut, history) = by_t.split.unwrap();
        cut.check_solid().unwrap();
        assert!(
            history
                .faces
                .iter()
                .all(|f| f.change == Change::Kept && f.origins.len() == 1),
            "edge {e}: {history:?}"
        );
        assert_eq!(by_t.pieces.len(), 1, "edge {e}");
        let (cut_edge, pieces) = &by_t.pieces[0];
        assert_eq!((*cut_edge, pieces.len()), (e, 2), "edge {e}");
        assert!(
            pieces.iter().all(|p| history.edges[p.edge] == vec![e]),
            "edge {e}"
        );
        let Ok(Some((by_point, point_history))) =
            split_edges_at(&b, &o, &[(e, edge_point(&r, e, t))])
        else {
            panic!("edge {e}: the point cut");
        };
        assert_eq!(
            cut.to_record().unwrap().0,
            by_point.to_record().unwrap().0,
            "edge {e}"
        );
        assert_eq!(history, point_history, "edge {e}");
    }
}

/// Where a lone cut falls is where `split_edges` puts it, asked without cutting: over
/// parameters inside the edge and at multiples of its end vertex's tolerance from both ends,
/// the query and the cut agree, half that tolerance from an end falls on that end, and every
/// cut made gives a valid solid (no piece shorter than its edge's tolerance). A second cut half
/// the tolerance from the end, on the piece a first cut left, falls on that end too. (The
/// split's own near-end test, which the ends' points within the edge's tolerance never reach
/// on this box, is `split_lands`' test in the kernel.)
#[test]
fn a_cut_falls_where_the_query_says() {
    let (b, o, r) = power_of_two_box();
    let e = 0;
    let [lo, hi] = r.edges[e].interval;
    let [s, z] = r.edges[e].vertices.map(|v| v as usize);
    // the edge is straight: parameter per unit of length
    let per = (hi - lo) / dist(r.vertices[s].point, r.vertices[z].point);
    let tol = r.vertices[z].tolerance;
    let mid = param(&r, e, 0.5);
    let on = |t| EdgeCut {
        edge: e,
        at: CutAt::Parameter(t),
    };
    let mut ts = vec![(mid, None), (param(&r, e, 0.25), None)];
    for k in [1e-6, 0.25, 0.5, 0.99, 1.01, 2.0, 4.0] {
        // half the end vertex's tolerance from an end, along the edge: on that end
        let (start, end) = if k == 0.5 {
            (Some(Lands::AtStart(s)), Some(Lands::AtEnd(z)))
        } else {
            (None, None)
        };
        ts.extend([(lo + k * tol * per, start), (hi - k * tol * per, end)]);
    }
    for (t, want) in ts {
        let lands = edge_cut_lands(&b, &o, e, t).unwrap();
        if let Some(want) = want {
            assert_eq!(lands, want, "{t}");
        }
        let one = split_edges(&b, &o, &[on(t)]).unwrap();
        match lands {
            Lands::Inside => {
                assert!(one.split.is_some(), "{t}");
                assert!(matches!(one.cuts[..], [CutMade::Vertex(_)]), "{t}");
            }
            Lands::AtStart(v) | Lands::AtEnd(v) => {
                assert!(one.split.is_none(), "{t}");
                assert_eq!(one.cuts, vec![CutMade::OnVertex(v)], "{t}");
            }
        }
    }
    assert_eq!(b.to_record().unwrap().0, r, "the queries edit nothing");
    let two = split_edges(&b, &o, &[on(mid), on(hi - 0.5 * tol * per)]).unwrap();
    assert!(matches!(two.cuts[0], CutMade::Vertex(_)), "{:?}", two.cuts);
    let CutMade::OnVertex(v) = two.cuts[1] else {
        panic!("{:?}", two.cuts);
    };
    let (cut, _) = two.split.unwrap();
    assert_eq!(
        cut.to_record().unwrap().0.vertices[v].point,
        r.vertices[z].point
    );
}

/// Point cuts that cut nothing: one within its tolerance of the edge's start falls on the
/// start (passed over by [`split_edges_at`], as it always has been), one off the edge is
/// missed.
#[test]
fn point_cuts_at_an_end_or_off_the_edge_cut_nothing() {
    let (b, o, r) = power_of_two_box();
    let e = 0;
    let [s, z] = r.edges[e].vertices.map(|v| v as usize);
    let (a, c) = (r.vertices[s].point, r.vertices[z].point);
    let tol = r.edges[e].tolerance.max(r.tolerance);
    let length = dist(a, c);
    let near: [f64; 3] = std::array::from_fn(|i| a[i] + 0.5 * tol * (c[i] - a[i]) / length);
    // at least sqrt(3) from every point of the box
    let off = [-1.0, -1.0, -1.0];
    let point = |p| EdgeCut {
        edge: e,
        at: CutAt::Point(p),
    };
    let none = split_edges(&b, &o, &[point(near), point(off)]).unwrap();
    assert!(none.split.is_none());
    assert_eq!(none.cuts, vec![CutMade::OnVertex(s), CutMade::Missed]);
    assert!(none.pieces.is_empty());
    assert!(matches!(
        split_edges_at(&b, &o, &[(e, near), (e, off)]),
        Ok(None)
    ));
}

/// Bad cuts are refused before anything is cut, and the operand stands.
#[test]
fn bad_edge_cuts_are_refused() {
    let (b, o, r) = power_of_two_box();
    let [lo, hi] = r.edges[0].interval;
    let mid = param(&r, 0, 0.5);
    let on = |edge, at| EdgeCut { edge, at };
    let refused = |cuts: &[EdgeCut]| matches!(split_edges(&b, &o, cuts), Err(Error::Argument));
    assert!(refused(&[]), "no cut");
    assert!(
        refused(&vec![on(0, CutAt::Parameter(mid)); 4097]),
        "too many"
    );
    assert!(
        refused(&[on(r.edges.len(), CutAt::Parameter(mid))]),
        "no such edge"
    );
    assert!(refused(&[on(0, CutAt::Parameter(f64::NAN))]), "NaN");
    assert!(refused(&[on(0, CutAt::Point([0.0, f64::NAN, 0.0]))]), "NaN");
    assert!(refused(&[on(0, CutAt::Parameter(lo))]), "at an end");
    assert!(
        refused(&[on(0, CutAt::Parameter(hi + (hi - lo)))]),
        "outside"
    );
    for t in [f64::NAN, lo, hi] {
        assert_eq!(edge_cut_lands(&b, &o, 0, t), Err(Error::Argument), "{t}");
    }
    assert_eq!(
        edge_cut_lands(&b, &o, r.edges.len(), mid),
        Err(Error::Argument)
    );
    assert_eq!(b.to_record().unwrap().0, r, "the operand stands");
}

/// The area of the disc of radius `r` about the origin inside `x0..x1` by `y0..y1`, whose
/// corners all lie outside the disc: the disc less the segments past the four sides.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn disc_in(r: f64, x0: f64, x1: f64, y0: f64, y1: f64) -> f64 {
    let segment = |d: f64| {
        if d >= r {
            return 0.0;
        }
        // half the angle the segment spans, from its height
        let half = 2.0 * det::asin(((r - d) / (2.0 * r)).sqrt());
        r * r * (half - 0.5 * det::sin(2.0 * half))
    };
    PI * r * r - [-x0, x1, -y0, y1].map(segment).iter().sum::<f64>()
}

/// The sheet `x0..x1` by `y0..y1` at z = 0, and a band of the ball of radius `r` about the
/// origin, 60 degrees up and down from its equator, all the way round.
fn sheet_and_ball(r: f64, x0: f64, x1: f64, y0: f64, y1: f64) -> (Body, Body) {
    let flat = polygon(&[[x0, y0, 0.0], [x1, y0, 0.0], [x1, y1, 0.0], [x0, y1, 0.0]]);
    let arc = Curve::Arc {
        center: [0.0; 3],
        axis: [0.0, -1.0, 0.0],
        reference: [1.0, 0.0, 0.0],
        radius: r,
        start: -PI / 3.0,
        end: PI / 3.0,
    };
    let ball = solidcore_ops::sweep::revolve(&[arc], [0.0; 3], [0.0, 0.0, 1.0], 2.0 * PI, false);
    (planar_faces(&flat).unwrap(), ball.unwrap())
}

/// #39190. Trims the sheet from `-r - near` to `r - near` by `-below` to `above` with a ball of
/// radius `r` about the origin: the disc kept, and the corners kept, have their closed-form
/// areas, to what the sheet's tolerance allows along the cut (2e-5 times the circle's length).
fn assert_ball_cuts_disc(r: f64, near: f64, below: f64, above: f64) {
    let (x0, x1) = (-r - near, r - near);
    let (flat, ball) = sheet_and_ball(r, x0, x1, -below, above);
    let disc = disc_in(r, x0, x1, -below, above);
    let corners = 2.0 * r * (below + above) - disc;
    let slack = 2e-5 * 2.0 * PI * r;
    let ends = [
        [-r, -below, 0.0],
        [r, -below, 0.0],
        [-r, above, 0.0],
        [r, above, 0.0],
    ];
    for (keep, want) in [(&[[0.0; 3]][..], disc), (&ends[..], corners)] {
        let got = area(&trim_sheet(&flat, &ball, keep).unwrap());
        assert!((got - want).abs() < slack, "{r} {near:e}: {got} vs {want}");
    }
}

/// #39190. A ball as wide as the sheet, a hair off centre: it crosses one long edge at two
/// points close together, and stops a hair short of the other. An arc that ended at one of the
/// two crossings on the sheet and between them on the ball was matched with none of the ball's
/// edges, and the sheet's corners past it stayed on.
#[test]
fn a_ball_that_just_crosses_a_sheets_edge_cuts_off_its_corners() {
    for (r, below, above) in [
        (2.079210297087786, 2.852988611515242, 3.341566304146305),
        (0.3, 0.4, 0.5),
        (12.0, 15.0, 14.0),
    ] {
        for gap in [1e-7, 6e-7, 2.374e-6, 4e-6, 1.5e-5, 3e-5] {
            assert_ball_cuts_disc(r, gap, below, above);
            assert_ball_cuts_disc(r, -gap, below, above);
        }
    }
}

/// #39190. The same with the ball far off the sheet's middle, or cutting an end of it too.
#[test]
fn a_ball_that_just_crosses_a_long_sheets_edge_cuts_off_its_corners() {
    for (r, near, below, above) in [
        (
            43.91720149764717,
            1.2251084827823e-9,
            104.68062012813489,
            78.6727322724691,
        ),
        (
            2.8642895055597175,
            1.0396825726228938e-7,
            3.759622241925009,
            7.105754052727888,
        ),
        (
            0.8983281714686311,
            3.834433000307106e-9,
            2.198051336562812,
            0.9090938532973878,
        ),
        (
            0.6488039418596596,
            3.981352225864873e-6,
            1.39473158793152,
            0.6350670964374321,
        ),
        (
            0.8084152075181851,
            -3.3266577286227953e-9,
            1.0547838122365807,
            0.9683230900201765,
        ),
        (
            0.7208746084810422,
            8.850914461554308e-6,
            1.0332924508090537,
            0.7392895467038938,
        ),
    ] {
        assert_ball_cuts_disc(r, near, below, above);
    }
}
