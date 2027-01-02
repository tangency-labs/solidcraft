//! Spot welds: every style's bodies against their closed-form volumes at several sizes, the
//! kernel's check on every body, the ball that does not reach a face, the pin's dishes, the
//! placement at any spot and normal, stacks of three and four sheets, the refusals, the named
//! looks; and the site of a spot picked on stacks of boxes, with every typed refusal of a stack
//! that does not take it. Moved from solidcore's `weld_spot`, `weld_spot_site` and ops'
//! `weld_spot_looks` tests (#18409).

use cad_geom::det::DetMath;
use std::f64::consts::PI;

use solidcraft_kernel::api::record::Vec3;
use solidcraft_kernel::{SmlibCheck, affine, box_solid, join_apart, transform_matrix, validity};

use super::*;

const T_U: f64 = 1.0;
const T_L: f64 = 1.5;
const D: f64 = 5.0;

/// Six styles, the looks' own: marks; a ball of d with marks where it doesn't reach a face; marks
/// and a small ball; marks and a thin pin; marks and a pin with dished ends; dished marks.
const STYLES: [SpotStyle; 6] = [
    SpotLook::Marks.style(),
    SpotLook::Ball.style(),
    SpotLook::MarksSmallBall.style(),
    SpotLook::MarksThinPin.style(),
    SpotLook::MarksPinConcaveEnds.style(),
    SpotLook::Dent.style(),
];

/// Sheets and diameters (upper, lower, d): the usual spot, equal sheets, a large spot, a spot under
/// `0.6` of the sheet (the pin's dish held to a half sphere), a tiny one, and two thick-plate spots
/// at the proposed `5 √t` (the ball hidden in both sheets, in one).
const SIZES: [(f64, f64, f64); 7] = [
    (T_U, T_L, D),
    (2.0, 2.0, 7.0),
    (1.0, 1.5, 40.0),
    (3.0, 3.0, 1.0),
    (1.0, 1.0, 0.05),
    (8.0, 8.0, 14.142_135_623_730_951),
    (1.0, 8.0, 14.142_135_623_730_951),
];

const NONE: SpotStyle = SpotStyle { marks: None, ball: None, pin: None };

fn volume(b: &Body) -> f64 {
    b.volume_at(1e-9).unwrap()
}

/// The kernel's check, every test: the record's, and the kernel's own at its strictest level.
fn check(b: &Body, what: &str) {
    let v = validity(b);
    assert!(v.record.is_ok() && matches!(v.smlib, Some(SmlibCheck::Valid)), "{what}: {v:?}");
}

/// The lowest and highest height (along +Z) of a body: its tight box.
fn extent(b: &Body) -> (f64, f64) {
    let bb = b.exact_bounds().unwrap();
    (bb.min.z, bb.max.z)
}

fn spot(style: SpotStyle) -> SpotWeld {
    SpotWeld { at: [0.0; 3], normal: [0.0, 0.0, 1.0], thicknesses: vec![T_L, T_U], diameter: D, style }
}

fn sized(style: SpotStyle, (t_u, t_l, d): (f64, f64, f64)) -> SpotWeld {
    SpotWeld { thicknesses: vec![t_l, t_u], diameter: d, ..spot(style) }
}

fn close(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() <= 1e-6 * want.abs(), "{what}: volume {got} != {want}");
}

/// A flat ring between radii `a` and `b`, `h` high.
fn ring(a: f64, b: f64, h: f64) -> f64 {
    PI * (b * b - a * a) * h
}

/// A dished zone between radii `a` and `b`: the volume between the face and a sphere's cap that
/// stands `rim` off the face at radius `ro` and `middle` on the axis.
fn dish_zone(a: f64, b: f64, rim: f64, middle: f64, ro: f64) -> f64 {
    let c = rim - middle;
    let rs = (ro * ro + c * c) / (2.0 * c);
    let zc = middle + rs;
    PI * zc * (b * b - a * a) + 2.0 * PI / 3.0 * ((rs * rs - b * b).det_powf(1.5) - (rs * rs - a * a).det_powf(1.5))
}

/// The marks' three zone volumes (core, band, edge) on one face.
fn zone_volumes(m: &SpotMarks, d: f64) -> [f64; 3] {
    let r = [0.0, m.core * d / 2.0, m.band * d / 2.0, m.edge * d / 2.0];
    let zone = |i: usize| match m.top {
        MarkTop::Flat { thickness } => ring(r[i], r[i + 1], thickness * d),
        MarkTop::Dish { rim, middle } => dish_zone(r[i], r[i + 1], rim * d, middle * d, r[3]),
    };
    [zone(0), zone(1), zone(2)]
}

/// The closed-form volume of all of a style's bodies on sheets `t_u`, `t_l` at diameter `d`: marks
/// on the faces they are drawn on, a ball, a pin less each end's spherical cap.
fn style_volume(s: &SpotStyle, (t_u, t_l, d): (f64, f64, f64)) -> f64 {
    let mut v = 0.0;
    let ball = s.ball.map(|b| b.diameter * d / 2.0);
    if let Some(r) = ball {
        // less the caps past the outer faces: the ball is cut flush there
        let cap = |t: f64| (r - t).max(0.0).det_powi(2) * PI * (2.0 * r + t) / 3.0;
        v += 4.0 / 3.0 * PI * r.det_powi(3) - cap(t_u) - cap(t_l);
    }
    if let Some(p) = s.pin {
        let r = p.diameter * d / 2.0;
        let cap = |t: f64| {
            p.dish.map_or(0.0, |f| {
                let c = (f * t).min(r);
                PI * c * (3.0 * r * r + c * c) / 6.0
            })
        };
        v += PI * r * r * (t_u + t_l) - cap(t_u) - cap(t_l);
    }
    if let Some(m) = s.marks {
        let one: f64 = zone_volumes(&m, d).iter().sum();
        for t in [t_u, t_l] {
            if m.faces == MarkFaces::Both || ball.is_none_or(|r| r <= t) {
                v += one;
            }
        }
    }
    v
}

fn pieces(s: &SpotWeld) -> Vec<SpotPiece> {
    spot_weld(s).unwrap()
}

/// The flat marks lie on both outer faces as three zones, each its closed-form ring.
#[test]
fn the_marks_lie_on_both_outer_faces_as_core_band_and_edge() {
    let got = pieces(&spot(STYLES[0]));
    assert_eq!(got.len(), 6);
    let want = zone_volumes(&MARKS, D);
    for (i, piece) in got.iter().enumerate() {
        let side = if i < 3 { SpotSide::Upper } else { SpotSide::Lower };
        let zone = [SpotZone::Core, SpotZone::Band, SpotZone::Edge][i % 3];
        assert_eq!((piece.side, piece.zone), (side, zone));
        close(volume(&piece.body), want[i % 3], "zone");
    }
}

/// Runs `cases` across available threads (8 MiB stack each for kernel calls) via dynamic work
/// stealing so every independent geometry case finishes without serial tail latency.
fn run_cases_parallel<T: Sync>(cases: &[T], f: impl Fn(&T) + Sync) {
    let workers = std::thread::available_parallelism().map_or(1, usize::from).min(cases.len().max(1));
    if workers <= 1 {
        for case in cases {
            f(case);
        }
        return;
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let next = &next;
                let f = &f;
                std::thread::Builder::new()
                    .stack_size(8 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        loop {
                            let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(case) = cases.get(i) else { break };
                            f(case);
                        }
                    })
                    .expect("spawn weld test worker")
            })
            .collect();
        for h in handles {
            if let Err(p) = h.join() {
                std::panic::resume_unwind(p);
            }
        }
    });
}

/// Every style at every size in `SIZES` against its closed form: balls, pins, the dished pin ends
/// as spherical caps, the dished marks, and marks only where the ball is hidden.
#[test]
fn every_style_has_its_closed_form_volume() {
    let mut cases = Vec::with_capacity(SIZES.len() * STYLES.len());
    for size in SIZES {
        for (i, style) in STYLES.iter().enumerate() {
            cases.push((size, i, *style));
        }
    }
    run_cases_parallel(&cases, |&(size, i, style)| {
        let got: f64 = pieces(&sized(style, size)).iter().map(|p| volume(&p.body)).sum();
        close(got, style_volume(&style, size), &format!("style {i} at {size:?}"));
    });
}

/// Every body of every style passes the kernel's check, at every size in `SIZES`, on the axis and
/// moved to a spot with a tilted normal.
#[test]
fn every_body_of_every_style_passes_the_check() {
    let poses = [([0.0; 3], [0.0, 0.0, 1.0]), ([10.0, -3.0, 7.0], [1.0, 2.0, -2.0])];
    let mut cases = Vec::with_capacity(poses.len() * SIZES.len() * STYLES.len());
    for (at, normal) in poses {
        for size in SIZES {
            for (i, style) in STYLES.iter().enumerate() {
                cases.push((at, normal, size, i, *style));
            }
        }
    }
    run_cases_parallel(&cases, |&(at, normal, size, i, style)| {
        for piece in pieces(&SpotWeld { at, normal, ..sized(style, size) }) {
            check(&piece.body, &format!("style {i} at {size:?} {at:?} {:?}/{:?}", piece.zone, piece.side));
        }
    });
}

/// A ball of the spot diameter shows on a face only where its radius passes that sheet: on two
/// 8 mm plates at the proposed `5 √8` (radius 7.07) it is hidden in both, so the marks stand in on
/// both faces; on 1 mm over 8 mm it reaches the upper face only, cut flush there (guide SP16: it
/// never stands out of the sheets), and the marks stand in on the lower.
#[test]
fn a_ball_that_does_not_reach_a_face_gets_marks_there_and_one_that_does_is_cut_flush() {
    let d = proposed_spot_diameter(&[8.0, 8.0]).unwrap();
    for ((t_u, t_l), want) in [((8.0, 8.0), vec![SpotSide::Upper, SpotSide::Lower]), ((1.0, 8.0), vec![SpotSide::Lower]), ((1.0, 1.5), vec![])] {
        let got = pieces(&sized(STYLES[1], (t_u, t_l, d)));
        let ball = got.iter().find(|p| p.zone == SpotZone::Inside).unwrap();
        let (lo, hi) = extent(&ball.body);
        let r = d / 2.0;
        assert!((hi - r.min(t_u)).abs() < 1e-9 && (lo + r.min(t_l)).abs() < 1e-9, "{lo}..{hi}");
        assert_eq!(r > t_u, !want.contains(&SpotSide::Upper));
        assert_eq!(r > t_l, !want.contains(&SpotSide::Lower));
        let mut sides: Vec<SpotSide> = got.iter().filter(|p| p.zone == SpotZone::Core).map(|p| p.side).collect();
        sides.dedup();
        assert_eq!(sides, want, "{t_u} on {t_l}");
    }
}

/// The dished marks are thick at the rim and thin in the middle: each zone's volume, and each body
/// between the face and the rim height.
#[test]
fn the_dish_is_thick_at_the_rim_and_thin_in_the_middle() {
    let got = pieces(&spot(STYLES[5]));
    assert_eq!(got.len(), 6);
    let want = zone_volumes(&STYLES[5].marks.unwrap(), D);
    let rim = 0.04 * D;
    for (i, piece) in got.iter().enumerate() {
        close(volume(&piece.body), want[i % 3], "dish zone");
        let (lo, hi) = extent(&piece.body);
        if piece.side == SpotSide::Upper {
            assert!(lo >= T_U - 1e-9 && hi <= T_U + rim + 1e-9, "{lo}..{hi}");
        } else {
            assert!(lo >= -T_L - rim - 1e-9 && hi <= -T_L + 1e-9, "{lo}..{hi}");
        }
    }
}

/// Each end of the dished pin is dished from the sheet it lies in, `0.3` of it, and held to a half
/// sphere of the pin's radius below `0.6` of the sheet: the pin runs from face to face either way.
#[test]
fn each_pin_end_is_dished_from_its_own_sheet_at_most_a_half_sphere() {
    for size in [(1.0, 3.0, 5.0), (3.0, 3.0, 1.0)] {
        let got = pieces(&sized(STYLES[4], size));
        let pin = got.iter().find(|p| p.zone == SpotZone::Inside).unwrap();
        let (lo, hi) = extent(&pin.body);
        assert!((lo + size.1).abs() < 1e-9 && (hi - size.0).abs() < 1e-9, "pin from {lo} to {hi}");
        let r = size.2 / 2.0;
        let cap = |t: f64| {
            let c = (0.3 * t).min(r);
            PI * c * (3.0 * r * r + c * c) / 6.0
        };
        close(volume(&pin.body), PI * r * r * (size.0 + size.1) - cap(size.0) - cap(size.1), "pin");
    }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// A spot at (10, −3, 7) with normal (1, 2, −2): every body's vertices lie at the right heights
/// along the normal and within the edge's radius of the spot's axis.
#[test]
fn a_spot_is_placed_at_its_point_along_its_normal() {
    let at = [10.0, -3.0, 7.0];
    let unit = [1.0 / 3.0, 2.0 / 3.0, -2.0 / 3.0];
    for style in STYLES {
        for piece in pieces(&SpotWeld { at, normal: [1.0, 2.0, -2.0], ..spot(style) }) {
            for v in &piece.body.record().vertices {
                let p = [v.point[0] - at[0], v.point[1] - at[1], v.point[2] - at[2]];
                let along = dot(p, unit);
                let off = (dot(p, p) - along * along).max(0.0).sqrt();
                assert!(off <= 1.05 * D / 2.0 + 1e-9, "off the axis by {off}");
                let (lo, hi) = match piece.side {
                    SpotSide::Upper => (T_U, T_U + 0.04 * D),
                    SpotSide::Lower => (-T_L - 0.04 * D, -T_L),
                    SpotSide::Through => (-T_L.max(D / 2.0), T_U.max(D / 2.0)),
                };
                assert!(along >= lo - 1e-9 && along <= hi + 1e-9, "{along} not in {lo}..{hi}");
            }
        }
    }
}

fn refused(s: &SpotWeld) {
    match spot_weld(s) {
        Err(SpotRefusal::Invalid(_)) => {}
        other => panic!("not refused as the spot's invalid input: {other:?}"),
    }
}

/// Bad sizes, points, normals and styles are refused as the spot's own invalid input.
#[test]
fn bad_sizes_normals_and_styles_are_refused_as_invalid_input() {
    let s = spot(STYLES[0]);
    for t in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        for thicknesses in [vec![t, T_U], vec![T_L, t], vec![T_L, T_U, t]] {
            refused(&SpotWeld { thicknesses, ..s.clone() });
        }
        refused(&SpotWeld { diameter: t, ..s.clone() });
    }
    for thicknesses in [vec![], vec![T_L]] {
        refused(&SpotWeld { thicknesses, ..s.clone() });
    }
    // a ball (looks B and C) only on two sheets
    for style in [STYLES[1], STYLES[2]] {
        refused(&SpotWeld { thicknesses: vec![T_L, T_U, T_U], ..spot(style) });
    }
    // an edge as wide as the band (a site's room held it there) draws no edge zone, not refused
    let flush = pieces(&SpotWeld { style: SpotStyle { marks: Some(SpotMarks { edge: 1.0, ..MARKS }), ..NONE }, ..s.clone() });
    assert_eq!(flush.len(), 4);
    assert!(flush.iter().all(|p| p.zone != SpotZone::Edge));
    refused(&SpotWeld { normal: [0.0; 3], ..s.clone() });
    refused(&SpotWeld { at: [f64::NAN, 0.0, 0.0], ..s.clone() });
    let bad_marks = [
        SpotMarks { core: 0.0, ..MARKS },
        SpotMarks { band: 0.5, ..MARKS },
        SpotMarks { edge: 0.9, ..MARKS },
        SpotMarks { top: MarkTop::Flat { thickness: 0.0 }, ..MARKS },
        SpotMarks { top: MarkTop::Dish { rim: 0.04, middle: 0.04 }, ..MARKS },
        // deeper than its outer radius: 0.9 d deep under a radius of 0.525 d
        SpotMarks { top: MarkTop::Dish { rim: 1.0, middle: 0.1 }, ..MARKS },
    ];
    let mut styles = vec![
        NONE,
        SpotStyle { ball: Some(SpotBall { diameter: -1.0 }), ..NONE },
        SpotStyle { pin: Some(SpotPin { diameter: 1.0, dish: Some(0.0) }), ..NONE },
    ];
    styles.extend(bad_marks.map(|m| SpotStyle { marks: Some(m), ..NONE }));
    for style in styles {
        refused(&SpotWeld { style, ..s.clone() });
    }
    // a dish of exactly a half sphere (0.75 deep under a radius of 0.75 of d) still builds
    let half = SpotMarks { band: 1.0, edge: 1.5, top: MarkTop::Dish { rim: 1.0, middle: 0.25 }, ..MARKS };
    let built = spot_weld(&SpotWeld { style: SpotStyle { marks: Some(half), ..NONE }, ..s.clone() });
    assert!(built.is_ok(), "{built:?}");
    // a pin of 20 on two 1 mm sheets: its dished ends meet on the axis at a dish of 1 and cross at
    // 1.2; at 0.99 they stay 0.02 apart, and it builds and passes the check
    let pinned = |dish| SpotWeld {
        thicknesses: vec![1.0, 1.0],
        style: SpotStyle { pin: Some(SpotPin { diameter: 20.0 / D, dish: Some(dish) }), ..NONE },
        ..s.clone()
    };
    for dish in [1.0, 1.2] {
        refused(&pinned(dish));
    }
    for piece in pieces(&pinned(0.99)) {
        check(&piece.body, "pin dished 0.99");
    }
}

/// Finite sizes the model cannot hold are refused as the spot's own invalid input before an ops
/// call sees them: a diameter or sheet so large the spot passes the coordinate limit, or so small a
/// piece is thinner than the zone tolerance (a mark of `0.006 d` at `d = 1e-10`, a `1e-9` sheet).
#[test]
fn finite_sizes_the_model_cannot_hold_are_refused() {
    for style in STYLES {
        for size in [(T_U, T_L, 1e200), (1e200, T_L, D), (T_U, T_L, 1e-10), (1e-9, T_L, D)] {
            refused(&sized(style, size));
        }
    }
    // far from the origin: the spot passes the limit though each piece is small
    refused(&SpotWeld { at: [2.0 * solidcraft_kernel::profiles::MAX_COORD, 0.0, 0.0], ..spot(STYLES[0]) });
}

/// The proposed diameter is `5 √t` of the thinnest sheet; fewer than two sheets, or a thickness
/// that is not finite and positive, is refused instead of giving NaN.
#[test]
fn the_proposed_diameter_is_five_root_t_of_the_thinnest_sheet() {
    assert!((proposed_spot_diameter(&[1.0, 1.5]).unwrap() - 5.0).abs() < 1e-12);
    assert!((proposed_spot_diameter(&[4.0, 2.25]).unwrap() - 7.5).abs() < 1e-12);
    assert!((proposed_spot_diameter(&[2.0, 1.0, 4.0]).unwrap() - 5.0).abs() < 1e-12);
    let no = |t: &[f64]| matches!(proposed_spot_diameter(t), Err(SpotRefusal::Invalid(_)));
    assert!(no(&[]) && no(&[1.0]));
    for t in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(no(&[t, 1.0]) && no(&[1.0, t]) && no(&[1.0, 1.0, t]));
    }
}

/// Through three and four stacked sheets, every look without a ball: the marks lie on the first and
/// the last sheet's outer faces, the pin runs from face to face with each end dished from its own
/// outer sheet, every body has its closed-form volume and passes the check.
#[test]
fn a_spot_through_a_stack_reaches_both_outer_faces() {
    let stacks: [&[f64]; 2] = [&[1.0, 1.5, 1.0], &[2.0, 0.8, 1.2, 3.0]];
    let mut cases = Vec::new();
    for t in stacks {
        for (i, style) in STYLES.iter().enumerate().filter(|(_, s)| s.ball.is_none()) {
            cases.push((t, i, *style));
        }
    }
    run_cases_parallel(&cases, |&(t, i, style)| {
        let (first, last) = (t[0], t[t.len() - 1]);
        let above: f64 = t.iter().skip(1).sum();
        let d = proposed_spot_diameter(t).unwrap();
        let got = pieces(&SpotWeld { thicknesses: t.to_vec(), diameter: d, ..spot(style) });
        // the two outer sheets as a two-sheet spot, plus the pin through the middle
        let pin = style.pin.map_or(0.0, |p| PI * (p.diameter * d / 2.0).det_powi(2) * (above - last));
        let want = style_volume(&style, (last, first, d)) + pin;
        let mut sum = 0.0;
        for piece in &got {
            let (lo, hi) = extent(&piece.body);
            let ok = match piece.side {
                SpotSide::Upper => (lo - above).abs() < 1e-9,
                SpotSide::Lower => (hi + first).abs() < 1e-9,
                SpotSide::Through => (lo + first).abs() < 1e-9 && (hi - above).abs() < 1e-9,
            };
            assert!(ok, "style {i} on {t:?} {:?}: {lo}..{hi}", piece.side);
            check(&piece.body, &format!("style {i} on {t:?}"));
            sum += volume(&piece.body);
        }
        close(sum, want, &format!("style {i} on {t:?}"));
    });
}

/// Every look builds on (1, 1.5) and (8, 8) at the proposed diameter and its bodies pass the check;
/// every look shows on both outer faces, the ball's included.
#[test]
fn every_look_builds_and_its_bodies_pass_the_check() {
    let mut cases = Vec::with_capacity(SpotLook::ALL.len() * 2);
    for look in SpotLook::ALL {
        for (t_u, t_l) in [(1.0, 1.5), (8.0, 8.0)] {
            cases.push((look, t_u, t_l));
        }
    }
    run_cases_parallel(&cases, |&(look, t_u, t_l)| {
        let got = pieces(&SpotWeld { thicknesses: vec![t_l, t_u], diameter: proposed_spot_diameter(&[t_l, t_u]).unwrap(), ..spot(look.style()) });
        let marks = got.iter().filter(|p| p.zone == SpotZone::Core).count();
        let ball_shows = look == SpotLook::Ball && t_u < 2.0;
        assert_eq!(marks, if ball_shows { 0 } else { 2 }, "{look:?} on {t_u}/{t_l}");
        for piece in &got {
            check(&piece.body, &format!("{look:?}"));
        }
    });
}

/// On three sheets the looks without a ball build, marks on both outer faces; the ball looks are
/// refused as invalid input.
#[test]
fn on_three_sheets_only_the_looks_without_a_ball_build() {
    let t = [1.0, 1.5, 1.0];
    for look in SpotLook::ALL {
        let got = spot_weld(&SpotWeld { thicknesses: t.to_vec(), diameter: proposed_spot_diameter(&t).unwrap(), ..spot(look.style()) });
        if look.style().ball.is_some() {
            assert!(matches!(got, Err(SpotRefusal::Invalid(_))), "{look:?}");
        } else {
            assert_eq!(got.unwrap().iter().filter(|p| p.zone == SpotZone::Core).count(), 2, "{look:?}");
        }
    }
}

#[test]
fn the_default_look_is_the_marks_alone() {
    let style = SpotLook::DEFAULT.style();
    assert_eq!(SpotLook::DEFAULT, SpotLook::Marks);
    assert_eq!(style.marks, Some(MARKS));
    assert!(style.ball.is_none() && style.pin.is_none());
}

// ---- where a spot sits ----

/// A body and its record order.
/// A 40 × 40 sheet from `z` up `t`, centred on the z axis.
fn sheet(z: f64, t: f64) -> Body {
    block([-20.0, -20.0, z], [40.0, 40.0, t])
}

/// The box from `corner` of `size`.
fn block(corner: [f64; 3], size: [f64; 3]) -> Body {
    let lo = Vec3::from(corner);
    box_solid(lo, lo + Vec3::from(size)).unwrap()
}

/// The record face of a box whose plane holds `p` (a point inside its top or bottom).
fn face_at(b: &Body, p: [f64; 3]) -> usize {
    (0..b.face_count()).find(|&f| b.face_square_level(f, Vec3::new(0.0, 0.0, 1.0), p.into()).unwrap().is_some_and(|l| l.level.abs() < 1e-9)).unwrap()
}

fn site(sheets: &[&Body], picked: usize, p: [f64; 3]) -> Result<SpotSite> {
    spot_site(sheets, picked, face_at(sheets[picked], p), p, D)
}

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-9)
}

/// Two sheets (1.5 mm below, 1.0 mm above), picked on the upper sheet's top: the line runs down,
/// the upper sheet first, the spot's point on the faying face; the site builds the spot with its
/// marks on both outer faces.
#[test]
fn two_sheets_picked_on_top_give_the_frame_and_each_sheet() {
    let lower = sheet(0.0, 1.5);
    let upper = sheet(1.5, 1.0);
    let s = site(&[&lower, &upper], 1, [2.0, 3.0, 2.5]).unwrap();
    assert!(near(s.normal, [0.0, 0.0, -1.0]), "{s:?}");
    assert!(near(s.at, [2.0, 3.0, 1.5]), "{s:?}");
    let got: Vec<(usize, f64)> = s.sheets.iter().map(|x| (x.sheet, x.thickness)).collect();
    assert_eq!((got[0].0, got[1].0), (1, 0));
    assert!((got[0].1 - 1.0).abs() < 1e-9 && (got[1].1 - 1.5).abs() < 1e-9, "{got:?}");
    assert_eq!(s.sheets[0].near, face_at(&upper, [0.0, 0.0, 2.5]));
    assert_eq!(s.sheets[1].far, face_at(&lower, [0.0, 0.0, 0.0]));
    // the site builds the spot: marks on the picked face (z = 2.5) and on the far one (z = 0)
    let spot = SpotWeld { at: s.at, normal: s.normal, thicknesses: s.sheets.iter().map(|x| x.thickness).collect(), diameter: D, style: STYLES[0] };
    for piece in pieces(&spot) {
        let (lo, hi) = extent(&piece.body);
        match piece.side {
            // `Lower` is the first sheet's outer face: the picked one
            SpotSide::Lower => assert!(lo >= 2.5 - 1e-9, "{lo}"),
            SpotSide::Upper => assert!(hi <= 1e-9, "{hi}"),
            SpotSide::Through => panic!("no pin in this style"),
        }
    }
}

/// Three sheets listed in any order, picked on the bottom: the line runs up, the sheets come in
/// stack order with their thicknesses.
#[test]
fn three_sheets_come_in_stack_order_from_the_picked_face() {
    let (a, b, c) = (sheet(0.0, 1.0), sheet(1.0, 2.0), sheet(3.0, 0.8));
    let s = site(&[&c, &a, &b], 1, [0.0; 3]).unwrap();
    assert!(near(s.normal, [0.0, 0.0, 1.0]));
    assert_eq!(s.sheets.iter().map(|x| x.sheet).collect::<Vec<_>>(), [1, 2, 0]);
    for (x, t) in s.sheets.iter().zip([1.0, 2.0, 0.8]) {
        assert!((x.thickness - t).abs() < 1e-9, "{x:?}");
    }
    assert!(near(s.at, [0.0, 0.0, 1.0]));
}

/// A point beside the picked face (past its edge, in its plane) is off the face.
#[test]
fn a_point_off_the_picked_face_is_refused() {
    let lower = sheet(0.0, 1.5);
    let upper = sheet(1.5, 1.0);
    let face = face_at(&upper, [0.0, 0.0, 2.5]);
    assert_eq!(spot_site(&[&lower, &upper], 1, face, [30.0, 0.0, 2.5], D), Err(SpotRefusal::PointOffFace));
}

/// Sheets 0.5 apart are refused with the gap; sheets that overlap by 0.5 are refused.
#[test]
fn sheets_apart_or_overlapping_are_refused() {
    let lower = sheet(0.0, 1.5);
    let apart = sheet(2.0, 1.0);
    let Err(SpotRefusal::SheetsApart { sheet: 0, gap }) = site(&[&lower, &apart], 1, [0.0, 0.0, 3.0]) else {
        panic!("not apart");
    };
    assert!((gap - 0.5).abs() < 1e-9, "gap {gap}");
    let sunk = sheet(1.0, 1.0);
    assert_eq!(site(&[&lower, &sunk], 1, [0.0, 0.0, 2.0]), Err(SpotRefusal::SheetsOverlap { sheet: 0 }));
}

/// The spot as built on a site found: the site's frame and thicknesses, diameter `D`.
fn on_site(s: &SpotSite, style: SpotStyle) -> SpotWeld {
    SpotWeld { at: s.at, normal: s.normal, thicknesses: s.sheets.iter().map(|x| x.thickness).collect(), diameter: D, style }
}

/// As found, sheets 0.5 apart build with a notice naming the gap: the far marks lie on the far
/// sheet's real face (z = 3), the picked marks on the picked face (z = 0), and a ball sits in the
/// middle of the gap (z = 1.75), cut flush with the far sheet's outer face (z = 3).
#[test]
fn sheets_apart_build_as_found_with_the_gap_named_and_the_marks_on_the_real_faces() {
    let lower = sheet(0.0, 1.5);
    let apart = sheet(2.0, 1.0);
    let found = spot_site_as_found(&[&lower, &apart], 0, face_at(&lower, [0.0; 3]), [0.0; 3], D).unwrap();
    let [SpotNotice::Gap { sheet: 1, gap }] = found.notices[..] else {
        panic!("{:?}", found.notices);
    };
    assert!((gap - 0.5).abs() < 1e-9, "gap {gap}");
    assert!(found.fit.gaps.len() == 1 && found.fit.upper.is_none(), "{:?}", found.fit);
    for piece in spot_weld_fitted(&on_site(&found.site, STYLES[0]), &found.fit).unwrap() {
        check(&piece.body, "marks across a gap");
        let (lo, hi) = extent(&piece.body);
        match piece.side {
            SpotSide::Lower => assert!(hi <= 1e-9, "{hi}"),
            SpotSide::Upper => assert!(lo >= 3.0 - 1e-9, "{lo}"),
            SpotSide::Through => panic!("no pin in this style"),
        }
    }
    let got = spot_weld_fitted(&on_site(&found.site, SpotLook::MarksSmallBall.style()), &found.fit).unwrap();
    let ball = got.iter().find(|p| p.side == SpotSide::Through).expect("a ball");
    let (lo, hi) = extent(&ball.body);
    // the small ball (radius 1.5) from 0.25, held under the far face
    assert!((lo - 0.25).abs() < 1e-6 && (hi - 3.0).abs() < 1e-6, "ball from {lo} to {hi}");
}

/// As found, sheets that overlap by 0.5 build with a notice naming the overlap; the far marks lie
/// on the far sheet's real face (z = 2). Gaps not one per faying face are bad input. A sheet whose
/// outer face lies inside the first sheet (#23629 review: [0.25, 1.25] in [0, 1.5]) is refused as
/// an overlap, and a fit that puts it there is bad input, not a piece too thin.
#[test]
fn sheets_overlapping_build_as_found_with_the_overlap_named() {
    let lower = sheet(0.0, 1.5);
    let sunk = sheet(1.0, 1.0);
    let found = spot_site_as_found(&[&lower, &sunk], 0, face_at(&lower, [0.0; 3]), [0.0; 3], D).unwrap();
    let [SpotNotice::Overlap { sheet: 1, overlap }] = found.notices[..] else {
        panic!("{:?}", found.notices);
    };
    assert!((overlap - 0.5).abs() < 1e-9, "overlap {overlap}");
    let spot = on_site(&found.site, STYLES[0]);
    for piece in spot_weld_fitted(&spot, &found.fit).unwrap() {
        let (lo, _) = extent(&piece.body);
        if piece.side == SpotSide::Upper {
            assert!((2.0 - 1e-9..=2.0 + 1e-6).contains(&lo), "{lo}");
        }
    }
    let wrong = SpotFit { gaps: vec![0.0, 0.0], upper: None };
    assert!(matches!(spot_weld_fitted(&spot, &wrong), Err(SpotRefusal::Invalid(_))));
    let buried = sheet(0.25, 1.0);
    let face = face_at(&lower, [0.0; 3]);
    assert!(matches!(spot_site_as_found(&[&lower, &buried], 0, face, [0.0; 3], D), Err(SpotRefusal::SheetsOverlap { sheet: 1 })));
    let inside = SpotFit { gaps: vec![-1.25], upper: None };
    let Err(SpotRefusal::Invalid(why)) = spot_weld_fitted(&spot, &inside) else {
        panic!("a fit with the outer face inside the first sheet");
    };
    assert!(why.contains("inside the first sheet"), "{why}");
}

/// As found, a sheet tilted 5° builds with a notice for each of its tilted faces, 5° each; the far
/// marks lie on its tilted outer face, the same rings as on the picked face, tilted. A curved face
/// is still refused, naming the curved spot as the fix.
#[test]
fn a_tilted_sheet_builds_as_found_with_its_marks_on_the_tilted_face() {
    let lower = sheet(0.0, 1.5);
    let tilted = block([-20.0, -20.0, 1.5], [40.0, 40.0, 1.0]);
    let tilted = transform_matrix(&tilted, affine::rotation([0.0, 0.0, 1.5], [0.0, 1.0, 0.0], 5f64.to_radians()).unwrap()).unwrap();
    let found = spot_site_as_found(&[&lower, &tilted], 0, face_at(&lower, [0.0; 3]), [0.0; 3], D).unwrap();
    assert_eq!(found.notices.len(), 2, "{:?}", found.notices);
    for notice in &found.notices {
        let SpotNotice::Tilted { sheet: 1, angle, .. } = *notice else {
            panic!("{notice:?}");
        };
        assert!((angle - 5f64.to_radians()).abs() < 1e-9, "{angle}");
    }
    let (_, n) = found.fit.upper.expect("the outer face is tilted");
    assert!(near(n, [5f64.to_radians().det_sin(), 0.0, 5f64.to_radians().det_cos()]), "{n:?}");
    let got = spot_weld_fitted(&on_site(&found.site, STYLES[0]), &found.fit).unwrap();
    let edge = |side| got.iter().find(|p| p.side == side && p.zone == SpotZone::Edge).expect("an edge ring");
    let (up, down) = (edge(SpotSide::Upper), edge(SpotSide::Lower));
    check(&up.body, "tilted edge ring");
    close(volume(&up.body), volume(&down.body), "tilted edge ring");
    let (lo, hi) = extent(&up.body);
    assert!(hi - lo >= 1.05 * D * 5f64.to_radians().det_sin(), "{lo} {hi}");
    let ball = solidcraft_kernel::profiles::ball([0.0, 0.0, 10.0], 5.0, None).unwrap();
    assert_eq!(spot_site_as_found(&[&ball, &lower], 0, 0, [0.0, 0.0, 15.0], D), Err(SpotRefusal::FaceNotFlat { sheet: 0, face: 0 }));
}

/// As found, a sheet tilted 60° whose lower face's edge lies 3 from where the line crosses that
/// face, along the face, and 1.5 from the line itself: the room is the line's (#23629 review), so a
/// spot of 5 is refused naming 3, and one of 2.9 is taken with a room of 1.5. Both its faces are
/// named tilted by 60°.
#[test]
fn a_tilted_face_s_room_is_measured_from_the_line() {
    let lower = sheet(0.0, 1.5);
    let steep = block([-10.0, -10.0, 1.5], [13.0, 20.0, 0.2]);
    let steep = transform_matrix(&steep, affine::rotation([0.0, 0.0, 1.5], [0.0, 1.0, 0.0], 60f64.to_radians()).unwrap()).unwrap();
    let face = face_at(&lower, [0.0; 3]);
    let got = spot_site_as_found(&[&lower, &steep], 0, face, [0.0; 3], D);
    let Err(SpotRefusal::PastFaceEdge { sheet: 1, fits, .. }) = got else {
        panic!("{got:?}");
    };
    assert!((fits - 3.0).abs() < 1e-6, "fits {fits}");
    let found = spot_site_as_found(&[&lower, &steep], 0, face, [0.0; 3], 2.9).unwrap();
    assert!((found.site.room - 1.5).abs() < 1e-6, "room {}", found.site.room);
    assert_eq!(found.notices.len(), 2, "{:?}", found.notices);
    for notice in &found.notices {
        let SpotNotice::Tilted { sheet: 1, angle, .. } = *notice else {
            panic!("{notice:?}");
        };
        assert!((angle - 60f64.to_radians()).abs() < 1e-9, "{angle}");
    }
}

/// A listed sheet the line does not reach is missed; one on the outer side of the picked face means
/// the face is not an outer face of the stack.
#[test]
fn a_sheet_missed_or_beyond_the_picked_face_is_refused() {
    let lower = sheet(0.0, 1.5);
    let upper = sheet(1.5, 1.0);
    let aside = block([50.0, 0.0, 0.0], [5.0, 5.0, 1.0]);
    assert_eq!(site(&[&lower, &upper, &aside], 0, [0.0; 3]), Err(SpotRefusal::SheetMissed { sheet: 2 }));
    let below = sheet(-5.0, 1.0);
    assert_eq!(site(&[&lower, &upper, &below], 0, [0.0; 3]), Err(SpotRefusal::FaceNotOuter { sheet: 2 }));
}

/// A sheet the line crosses twice with open space between (two lumps one above the other, as a
/// tube's two walls) is welded at its first wall only (SP30).
#[test]
fn a_sheet_crossed_twice_apart_is_welded_at_its_first_wall() {
    let lower = sheet(0.0, 1.5);
    let twice = join_apart(&[sheet(1.5, 1.0), sheet(4.0, 1.0)]).unwrap().unwrap();
    let s = site(&[&lower, &twice], 0, [0.0; 3]).unwrap();
    let got: Vec<(usize, f64)> = s.sheets.iter().map(|x| (x.sheet, x.thickness)).collect();
    assert_eq!(got.len(), 2, "{got:?}");
    assert_eq!((got[0].0, got[1].0), (0, 1));
    assert!((got[0].1 - 1.5).abs() < 1e-9 && (got[1].1 - 1.0).abs() < 1e-9, "{got:?}");
}

/// B25-1: two touching 1.5 mm sheets lying on a slope, clicked at 12 places up it, each on the upper
/// face to within rounding: every one is taken, wherever it is and whatever the slope (5 of the 12
/// on 30°, and 4 on 1.7°, were said to be off the face).
#[test]
fn a_spot_on_a_slope_is_taken_wherever_it_is_clicked() {
    for slope in [1.7_f64, 30.0, 45.0] {
        let (sin, cos) = (slope.to_radians().det_sin(), slope.to_radians().det_cos());
        let p = |u: f64, v: f64, y: f64| [u * cos - v * sin, y, u * sin + v * cos];
        // 100 up the slope, 60 wide, from `lo` to `hi` over it
        let slab = |lo: f64, hi: f64| {
            let at = [p(0.0, lo, 60.0), p(100.0, lo, 60.0), p(100.0, hi, 60.0), p(0.0, hi, 60.0)];
            let section = [pline(at[0], at[1]), pline(at[1], at[2]), pline(at[2], at[3]), pline(at[3], at[0])];
            solidcraft_kernel::profiles::extrude_curves(&section, [0.0, -1.0, 0.0], 60.0, true).unwrap()
        };
        let (lower, upper) = (slab(0.0, 1.5), slab(1.5, 3.0));
        for u in [5.0, 12.0, 20.0, 33.0, 41.0, 50.0, 57.3, 66.0, 73.0, 81.0, 90.0, 95.0] {
            let at = p(u, 3.0, 30.0);
            let face = upper.face_within(at.into(), 1e-6).unwrap().unwrap();
            let s = spot_site(&[&lower, &upper], 1, face, at, D).unwrap_or_else(|e| panic!("{slope} degrees, {u} up: {e}"));
            assert_eq!(s.sheets.iter().map(|x| x.sheet).collect::<Vec<_>>(), [1, 0], "{slope} degrees, {u} up");
            assert!(s.sheets.iter().all(|x| (x.thickness - 1.5).abs() < 1e-9), "{slope} degrees, {u} up: {s:?}");
        }
    }
}

/// A curved picked face is not flat; a sheet tilted 5° under the line is not square to it.
#[test]
fn a_face_not_flat_or_not_square_is_refused() {
    let ball = solidcraft_kernel::profiles::ball([0.0, 0.0, 10.0], 5.0, None).unwrap();
    let lower = sheet(0.0, 1.5);
    assert_eq!(spot_site(&[&ball, &lower], 0, 0, [0.0, 0.0, 15.0], D), Err(SpotRefusal::FaceNotFlat { sheet: 0, face: 0 }));
    // a sheet whose lower face passes through (0, 0, 1.5), tilted 5° about the y axis
    let tilted = block([-20.0, -20.0, 1.5], [40.0, 40.0, 1.0]);
    let tilted = transform_matrix(&tilted, affine::rotation([0.0, 0.0, 1.5], [0.0, 1.0, 0.0], 5f64.to_radians()).unwrap()).unwrap();
    let got = site(&[&lower, &tilted], 0, [0.0; 3]);
    assert!(matches!(got, Err(SpotRefusal::FaceNotSquare { sheet: 1, .. })), "{got:?}");
}

/// A spot of 5 on a 3 × 3 sheet passes its edges; it fits up to 3 (the distance to the nearest
/// edge, twice), and just under that it builds.
#[test]
fn a_footprint_past_a_face_edge_is_refused_with_the_diameter_that_fits() {
    let lower = sheet(0.0, 1.5);
    let small = block([-1.5, -1.5, 1.5], [3.0, 3.0, 1.0]);
    let got = site(&[&lower, &small], 0, [0.0; 3]);
    let Err(SpotRefusal::PastFaceEdge { sheet: 1, diameter, fits, .. }) = got else {
        panic!("{got:?}");
    };
    assert_eq!(diameter, D);
    assert!((fits - 3.0).abs() < 1e-9, "fits {fits}");
    let face = face_at(&lower, [0.0; 3]);
    assert!(spot_site(&[&lower, &small], 0, face, [0.0; 3], 2.99).is_ok());
}

/// On the 3 × 3 sheet a spot of 2.9 fits (1.45 to its band, 1.5 to the edges): taken, and its
/// marks' edge zone is drawn to the edges, 1.5, not to 1.05 × 1.45, so it stays on the face.
#[test]
fn an_edge_zone_near_a_face_edge_is_drawn_only_as_far_as_the_room() {
    let lower = sheet(0.0, 1.5);
    let small = block([-1.5, -1.5, 1.5], [3.0, 3.0, 1.0]);
    let face = face_at(&lower, [0.0; 3]);
    let d = 2.9;
    let s = spot_site(&[&lower, &small], 0, face, [0.0; 3], d).unwrap();
    assert!((s.room - 1.5).abs() < 1e-6, "room {}", s.room);
    let spot = SpotWeld {
        at: s.at,
        normal: s.normal,
        thicknesses: s.sheets.iter().map(|x| x.thickness).collect(),
        diameter: d,
        style: SpotLook::Marks.style().within(d, s.room),
    };
    let pieces = spot_weld(&spot).unwrap();
    assert!(pieces.iter().any(|p| p.zone == SpotZone::Edge), "{pieces:?}");
    for p in &pieces {
        let bb = p.body.exact_bounds().unwrap();
        assert!(bb.max.x <= 1.5 + 1e-6 && bb.min.x >= -1.5 - 1e-6, "{:?} {:?}", p.zone, bb);
    }
}

/// Fewer than two sheets, a picked sheet or face not listed, a point that is not finite or a
/// diameter that is not finite and positive are bad input.
#[test]
fn bad_site_input_is_refused_as_invalid_input() {
    let lower = sheet(0.0, 1.5);
    let upper = sheet(1.5, 1.0);
    let face = face_at(&lower, [0.0; 3]);
    let both: &[&Body] = &[&lower, &upper];
    let bad = |r: Result<SpotSite>| matches!(r, Err(SpotRefusal::Invalid(_)));
    assert!(bad(spot_site(&[&lower], 0, face, [0.0; 3], D)));
    assert!(bad(spot_site(both, 2, face, [0.0; 3], D)));
    assert!(bad(spot_site(both, 0, 99, [0.0; 3], D)));
    assert!(bad(spot_site(both, 0, face, [f64::NAN, 0.0, 0.0], D)));
    for d in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(bad(spot_site(both, 0, face, [0.0; 3], d)));
    }
}

// ---- on curved sheets (#21144) ----

fn pline(a: [f64; 3], b: [f64; 3]) -> solidcraft_kernel::profiles::ProfileCurve {
    solidcraft_kernel::profiles::ProfileCurve::Line { start: a, end: b }
}

/// A sphere-shell cap about +Z between radii `ri` and `ro`, out to polar angle `cap`.
fn dome(ri: f64, ro: f64, cap: f64) -> Body {
    let arc = |r: f64| solidcraft_kernel::profiles::ProfileCurve::Arc {
        center: [0.0; 3],
        axis: [0.0, 1.0, 0.0],
        reference: [0.0, 0.0, 1.0],
        radius: r,
        start: 0.0,
        end: cap,
    };
    let at = |r: f64| [r * cap.det_sin(), 0.0, r * cap.det_cos()];
    let p = [pline([0.0, 0.0, ri], [0.0, 0.0, ro]), arc(ro), pline(at(ro), at(ri)), arc(ri)];
    solidcraft_kernel::profiles::revolve_curves(&p, [0.0; 3], [0.0, 0.0, 1.0], std::f64::consts::TAU, true, None).unwrap()
}

/// A cylinder-shell sector about Z between radii `ri` and `ro`, `z` from -15 to 15, from angle 0
/// to `angle`.
fn shell(ri: f64, ro: f64, angle: f64) -> Body {
    let p = [
        pline([ri, 0.0, -15.0], [ro, 0.0, -15.0]),
        pline([ro, 0.0, -15.0], [ro, 0.0, 15.0]),
        pline([ro, 0.0, 15.0], [ri, 0.0, 15.0]),
        pline([ri, 0.0, 15.0], [ri, 0.0, -15.0]),
    ];
    solidcraft_kernel::profiles::revolve_curves(&p, [0.0; 3], [0.0, 0.0, 1.0], angle, true, None).unwrap()
}

/// The near-side volume between the spheres of radii `a < b` about the origin within `rho` of a
/// line through the origin.
fn sphere_disc(a: f64, b: f64, rho: f64) -> f64 {
    let cap = |r: f64| r.det_powi(3) - (r * r - rho * rho).det_powf(1.5);
    std::f64::consts::TAU / 3.0 * (cap(b) - cap(a))
}

/// The face the ray from `from` along `dir` meets first in `b`, and where.
fn first_hit(b: &Body, from: [f64; 3], dir: [f64; 3]) -> (usize, [f64; 3]) {
    let h = b.face_hits_by_ray(from, dir).unwrap();
    (h[0].face, h[0].point)
}

/// The unit direction at polar angle `polar` from +Z, `azimuth` round it.
fn radial(polar: f64, azimuth: f64) -> [f64; 3] {
    [polar.det_sin() * azimuth.det_cos(), polar.det_sin() * azimuth.det_sin(), polar.det_cos()]
}

/// Two flat, square sheets: the curved site is the flat site and the bodies on it are
/// [`spot_weld`]'s, every look.
#[test]
fn on_flat_square_sheets_the_curved_site_and_bodies_are_the_flat_ones() {
    let lower = sheet(0.0, 1.5);
    let upper = sheet(1.5, 1.0);
    let both: &[&Body] = &[&lower, &upper];
    let p = [2.0, 3.0, 2.5];
    let face = face_at(&upper, p);
    let flat = spot_site(both, 1, face, p, D).unwrap();
    let curved = spot_site_curved(both, 1, face, p, D).unwrap();
    assert!(near(flat.at, curved.at) && near(flat.normal, curved.normal), "{flat:?} {curved:?}");
    assert!((flat.room - curved.room).abs() < 1e-9, "{flat:?} {curved:?}");
    for (a, b) in flat.sheets.iter().zip(&curved.sheets) {
        assert!((a.sheet, a.near, a.far) == (b.sheet, b.near, b.far) && (a.thickness - b.thickness).abs() < 1e-9, "{a:?} {b:?}");
    }
    run_cases_parallel(&STYLES, |&style| {
        let spot = SpotWeld { at: flat.at, normal: flat.normal, thicknesses: flat.sheets.iter().map(|x| x.thickness).collect(), diameter: D, style };
        let want = pieces(&spot);
        let got = spot_weld_on(both, &curved, D, style).unwrap();
        assert_eq!(got.len(), want.len());
        for (g, w) in got.iter().zip(&want) {
            assert_eq!((g.zone, g.side), (w.zone, w.side));
            close(volume(&g.body), volume(&w.body), "flat stack through the curved path");
        }
    });
}

/// A pressed dome (concentric sphere shells, R 50 to 51.5 below, 51.5 to 52.5 above), picked on
/// its top off the revolve seam: the line runs radially in; every mark zone is the closed-form
/// solid between its sphere and the sphere the marks' thickness out, on the convex top and on the
/// concave underside, each outside its sheet; the thin pin is the solid between the outer spheres
/// within its radius; the ball is the part of a ball between the two outer faces.
#[test]
fn on_a_dome_each_mark_zone_and_the_pin_are_their_closed_form() {
    let lower = dome(50.0, 51.5, 0.5);
    let upper = dome(51.5, 52.5, 0.5);
    let both: &[&Body] = &[&lower, &upper];
    let dir = radial(0.25, 1.0);
    let (face, p) = first_hit(&upper, dir.map(|v| 60.0 * v), dir.map(|v| -v));
    let site = spot_site_curved(both, 1, face, p, D).unwrap();
    assert!(site.normal.iter().zip(dir).all(|(a, b)| (a + b).abs() < 1e-9), "{site:?}");
    let h = 0.006 * D;
    let radii = [0.0, 0.55 * D / 2.0, D / 2.0, 1.05 * D / 2.0];
    let (marks, pinned, ball) = std::thread::scope(|scope| {
        let h_marks = std::thread::Builder::new()
            .stack_size(8 << 20)
            .spawn_scoped(scope, || spot_weld_on(both, &site, D, SpotLook::Marks.style()).unwrap())
            .expect("spawn dome marks");
        let h_pinned = std::thread::Builder::new()
            .stack_size(8 << 20)
            .spawn_scoped(scope, || spot_weld_on(both, &site, D, SpotLook::MarksThinPin.style()).unwrap())
            .expect("spawn dome thin pin");
        let ball = spot_weld_on(both, &site, D, SpotLook::Ball.style()).unwrap();
        (h_marks.join().expect("dome marks panicked"), h_pinned.join().expect("dome thin pin panicked"), ball)
    });
    assert_eq!(marks.len(), 6);
    let indexed: Vec<(usize, &SpotPiece)> = marks.iter().enumerate().collect();
    run_cases_parallel(&indexed, |&(i, piece)| {
        // the first sheet is the picked one: its outer face (`Lower`) is the convex top
        let (a, b, sheet) = match piece.side {
            SpotSide::Lower => (52.5, 52.5 + h, &upper),
            SpotSide::Upper => (50.0 - h, 50.0, &lower),
            SpotSide::Through => panic!("no pin in this look"),
        };
        let z = i % 3;
        close(volume(&piece.body), sphere_disc(a, b, radii[z + 1]) - sphere_disc(a, b, radii[z]), "dome mark zone");
        assert!(boolean(&piece.body, sheet, BoolOp::Intersect).unwrap().is_none(), "mark {i} inside its sheet");
        check(&piece.body, "dome mark zone");
    });
    let pin: Vec<_> = pinned.iter().filter(|x| x.zone == SpotZone::Inside).collect();
    assert_eq!(pin.len(), 1);
    close(volume(&pin[0].body), sphere_disc(50.0, 52.5, 0.55 * D / 2.0), "dome pin");
    let inside: Vec<_> = ball.iter().filter(|x| x.zone == SpotZone::Inside).collect();
    assert_eq!(inside.len(), 1);
    // cut flush with both outer faces (guide SP16): the ball's lens inside R 52.5 less its lens
    // inside R 50, the two spheres' closed-form intersection
    let (r, d) = (D / 2.0, site.at.iter().map(|v| v * v).sum::<f64>().sqrt());
    let lens = |big: f64| {
        PI * (big + r - d).det_powi(2) * (d * d + 2.0 * d * r - 3.0 * r * r + 2.0 * d * big + 6.0 * r * big - 3.0 * big * big) / (12.0 * d)
    };
    close(volume(&inside[0].body), lens(52.5) - lens(50.0), "dome ball");
}

/// B25-6: the domes 0.05 apart, or pressed 0.1 into each other, build as found and tell it, where the
/// strict site refuses them: the marks are on the two outer spheres where they are (R 50, and 52.55 or
/// 52.4), the pin runs from one to the other, and the ball is centred midway between the faces that
/// should touch (R 51.525, or 51.45), cut flush with both.
#[test]
fn domes_apart_or_pressed_in_build_as_found_on_their_real_faces() {
    let lower = dome(50.0, 51.5, 0.5);
    let dir = radial(0.25, 1.0);
    let zones = [0.0, 0.55 * D / 2.0, D / 2.0, 1.05 * D / 2.0];
    let h = 0.006 * D;
    for (gap, top, middle) in [(0.05, 52.55, 51.525), (-0.1, 52.4, 51.45)] {
        let upper = dome(51.5 + gap, top, 0.5);
        let both: &[&Body] = &[&lower, &upper];
        let (face, p) = first_hit(&upper, dir.map(|v| 60.0 * v), dir.map(|v| -v));
        let strict = spot_site_curved(both, 1, face, p, D);
        assert!(matches!(strict, Err(SpotRefusal::SheetsApart { sheet: 0, .. } | SpotRefusal::SheetsOverlap { sheet: 0 })), "{strict:?}");
        let found = spot_site_curved_as_found(both, 1, face, p, D).unwrap();
        let told = match found.notices[..] {
            [SpotNotice::Gap { sheet: 0, gap }] => gap,
            [SpotNotice::Overlap { sheet: 0, overlap }] => -overlap,
            _ => panic!("{:?}", found.notices),
        };
        assert!((told - gap).abs() < 1e-6, "{told} against {gap}");
        let marks = spot_weld_found(both, &found, D, SpotLook::Marks.style()).unwrap();
        assert_eq!(marks.len(), 6);
        for (i, piece) in marks.iter().enumerate() {
            let (a, b) = if piece.side == SpotSide::Lower { (top, top + h) } else { (50.0 - h, 50.0) };
            let z = i % 3;
            close(volume(&piece.body), sphere_disc(a, b, zones[z + 1]) - sphere_disc(a, b, zones[z]), "a mark on domes as found");
            check(&piece.body, "a mark on domes as found");
        }
        let inside = |look: SpotLook| {
            let mut got = spot_weld_found(both, &found, D, look.style()).unwrap();
            got.retain(|x| x.zone == SpotZone::Inside);
            assert_eq!(got.len(), 1, "{look:?}");
            volume(&got[0].body)
        };
        close(inside(SpotLook::MarksThinPin), sphere_disc(50.0, top, 0.55 * D / 2.0), "a pin across domes as found");
        // the ball's lens inside a sphere, the closed form of the test above
        let (r, d) = (D / 2.0, middle);
        let lens = |big: f64| {
            PI * (big + r - d).det_powi(2) * (d * d + 2.0 * d * r - 3.0 * r * r + 2.0 * d * big + 6.0 * r * big - 3.0 * big * big) / (12.0 * d)
        };
        close(inside(SpotLook::Ball), lens(top) - lens(50.0), "a ball between domes as found");
    }
}

/// Spots on one pair of rolled sheets (R 100 to 102 and 102 to 104) are one spot moved round and along
/// them: every look's second spot, at another angle and height, is the one built there on its own, and
/// lies there (the marks' box at its place). A plane and a cylinder tell by themselves that a face is
/// single-valued, as its footprint does, on a whole tube too; past an eighth of a turn they do not.
#[test]
fn a_second_spot_on_rolled_sheets_is_the_first_one_moved() {
    let (inner, outer) = (shell(100.0, 102.0, 0.5), shell(102.0, 104.0, 0.5));
    let both: &[&Body] = &[&inner, &outer];
    let place = |angle: f64, z: f64| {
        let out = [angle.det_cos(), angle.det_sin(), 0.0];
        let (face, p) = first_hit(&outer, [120.0 * out[0], 120.0 * out[1], z], out.map(|v| -v));
        spot_site_curved(both, 1, face, p, D).unwrap()
    };
    let (first, second) = (place(0.15, -5.0), place(0.32, 6.0));
    for look in SpotLook::ALL {
        let alone = spot_weld_on(both, &second, D, look.style()).unwrap();
        let _repeats = weld_repeat::Repeats::start();
        spot_weld_on(both, &first, D, look.style()).unwrap();
        let moved = spot_weld_on(both, &second, D, look.style()).unwrap();
        assert_eq!(moved.len(), alone.len(), "{look:?}");
        for (m, a) in moved.iter().zip(&alone) {
            assert_eq!((m.zone, m.side, m.body.face_count()), (a.zone, a.side, a.body.face_count()), "{look:?}");
            let (vm, va) = (volume(&m.body), volume(&a.body));
            assert!((vm - va).abs() <= 1e-5 * va, "{look:?}: {vm} against {va}");
            let ((ml, mh), (al, ah)) = (extent(&m.body), extent(&a.body));
            assert!((ml - al).abs() < 1e-4 && (mh - ah).abs() < 1e-4, "{look:?}: {ml}..{mh} against {al}..{ah}");
        }
    }

    let tol = profiles::zone_tolerance().unwrap();
    let told = |b: &Body, face: usize, at: [f64; 3], u: [f64; 3], r: f64| told_by_surface(b, face, at, u, r, tol).unwrap();
    for s in &first.sheets {
        for face in [s.near, s.far] {
            let hit = both[s.sheet].face_hits_by_ray(along(first.at, first.normal, -10.0), first.normal).unwrap();
            let at = hit.iter().find(|h| h.face == face).unwrap().point;
            assert!(told(both[s.sheet], face, at, first.normal, D / 2.0));
            assert!(single_valued(&face_sheet(both[s.sheet], face, tol).unwrap(), at, first.normal, D / 2.0).unwrap());
        }
    }
    let flat = sheet(0.0, 1.5);
    let top = face_at(&flat, [0.0, 0.0, 1.5]);
    assert!(told(&flat, top, [0.0, 0.0, 1.5], [0.0, 0.0, -1.0], 2.5));
    let tube = shell(8.0, 10.0, TAU);
    let (face, p) = first_hit(&tube, [12.0, 16.0, 0.0], [-0.6, -0.8, 0.0]);
    let into_tube = [-0.6, -0.8, 0.0];
    assert!(told(&tube, face, p, into_tube, 1.0), "the wall clicked, not the tube's far side");
    assert!(single_valued(&face_sheet(&tube, face, tol).unwrap(), p, into_tube, 1.0).unwrap(), "its footprint is that wall alone");
    let into = affine::directed_unit([-120.0, -10.0, 0.0]).unwrap();
    let (face, p) = first_hit(&outer, [120.0, 10.0, 0.0], into);
    assert!(told(&outer, face, p, into, 70.0) && !told(&outer, face, p, into, 75.0), "R 104 / sqrt 2 is 73.5");
}

/// B25-2: a saddle (R 30 to 31.5) on a whole tube (R 28 to 30), a spot at 1.2 radian. Every look is
/// the one on the same tube cut open (2.5 radian of it), on the wall clicked: nothing lies on the far
/// side. The marks are two discs of 1.05 d by 0.006 d, 1.2989 mm3, a hundredth more or less for the
/// curve. A 4 mm hole in the far wall, straight opposite, changes nothing.
#[test]
fn a_spot_on_a_whole_tube_is_on_the_wall_clicked() {
    let (tube, open, saddle) = (shell(28.0, 30.0, TAU), shell(28.0, 30.0, 2.5), shell(30.0, 31.5, 2.5));
    let out = [1.2_f64.det_cos(), 1.2_f64.det_sin(), 0.0];
    let back = out.map(|v| -v);
    let drill = cylinder(v3([0.0; 3]), v3(back), 2.0, 40.0).unwrap();
    let drilled = boolean(&tube, &drill, BoolOp::Cut).unwrap().unwrap();
    let (face, p) = first_hit(&saddle, out.map(|v| 40.0 * v), back);
    let build = |under: &Body, look: SpotLook| {
        let both: &[&Body] = &[&saddle, under];
        let site = spot_site_curved(both, 0, face, p, D).unwrap();
        spot_weld_on(both, &site, D, look.style()).unwrap()
    };
    for look in SpotLook::ALL {
        let want = build(&open, look);
        for under in [&tube, &drilled] {
            let got = build(under, look);
            assert_eq!(got.len(), want.len(), "{look:?}");
            for (g, w) in got.iter().zip(&want) {
                let (vg, vw) = (volume(&g.body), volume(&w.body));
                assert!((vg - vw).abs() <= 1e-5 * vw, "{look:?} {:?}: {vg} against {vw}", g.zone);
                let b = g.body.exact_bounds().unwrap();
                let middle = affine::distance_along([0.0; 3], out, [(b.min.x + b.max.x) / 2.0, (b.min.y + b.max.y) / 2.0, 0.0]);
                assert!(middle > 25.0, "{look:?} {:?}: {middle} from the axis", g.zone);
            }
        }
    }
    let marks: f64 = build(&tube, SpotLook::Marks).iter().map(|x| volume(&x.body)).sum();
    assert!((marks - 1.2989).abs() < 1.3e-2, "{marks}");
}

/// B25-13: on rolled sheets (R 48.5 to 50 and 50 to 51.5) every look but the dent is built from the
/// sheets' cylinders, clicked outside or inside: piece for piece the bodies cut from the faces.
#[test]
fn a_spot_on_rolled_sheets_is_built_from_their_cylinders() {
    let (inner, outer) = (shell(48.5, 50.0, 1.0), shell(50.0, 51.5, 1.0));
    let both: &[&Body] = &[&inner, &outer];
    let out = [0.5_f64.det_cos(), 0.5_f64.det_sin(), 0.0];
    let tol = profiles::zone_tolerance().unwrap();
    for (picked, from, way) in [(1, 60.0, -1.0), (0, 40.0, 1.0)] {
        let (face, p) = first_hit(both[picked], out.map(|v| from * v), out.map(|v| way * v));
        let site = spot_site_curved(both, picked, face, p, D).unwrap();
        for look in SpotLook::ALL {
            let layout = checked_layout(&spot_at(&site, D, look.style())).unwrap().0;
            let Some(got) = rolled_pieces(both, &site, &layout, tol).unwrap() else {
                assert_eq!(look, SpotLook::Dent);
                continue;
            };
            let want = curved_pieces(both, &site, D, &layout, tol).unwrap();
            assert_eq!(got.len(), want.len(), "{look:?}");
            for (g, w) in got.iter().zip(&want) {
                assert_eq!((g.zone, g.side), (w.zone, w.side), "{look:?}");
                let (vg, vw) = (volume(&g.body), volume(&w.body));
                assert!((vg - vw).abs() <= 1e-4 * vw, "{look:?} {:?} {:?}: {vg} against {vw}", g.zone, g.side);
                check(&g.body, "a piece on rolled sheets");
            }
        }
    }
}

/// A footprint's column runs only along the face sheet's box ([`span`]), not the sheets' boxes
/// summed: on the dome (line tilted off every axis) and inside a small pipe (R 2, line in the XY
/// plane), every face the spot crosses has the footprint that a column 1000 each way cuts, at the
/// spot's radius and at twice it.
#[test]
fn a_footprint_s_short_column_cuts_what_a_long_one_does() {
    let area = |b: &Body| (0..b.face_count()).map(|f| b.face_area(f).unwrap().unwrap()).sum::<f64>();
    let tol = profiles::zone_tolerance().unwrap();
    let (dome_low, dome_up) = (dome(50.0, 51.5, 0.5), dome(51.5, 52.5, 0.5));
    let (pipe_low, pipe_up) = (shell(2.0, 2.8, 2.5), shell(2.8, 3.6, 2.5));
    let dir = radial(0.25, 1.0);
    let on_dome = first_hit(&dome_up, dir.map(|v| 60.0 * v), dir.map(|v| -v));
    let on_pipe = first_hit(&pipe_low, [0.0; 3], [1.25_f64.det_cos(), 1.25_f64.det_sin(), 0.0]);
    let mut jobs = Vec::new();
    for (both, picked, (face, p), d) in [([&dome_low, &dome_up], 1, on_dome, D), ([&pipe_low, &pipe_up], 0, on_pipe, 1.2)] {
        let site = spot_site_curved(&both, picked, face, p, d).unwrap();
        let (at, u) = (site.at, site.normal);
        for s in &site.sheets {
            for f in [s.near, s.far] {
                jobs.push((both[s.sheet], s.sheet, f, at, u, d));
            }
        }
    }
    let workers = std::thread::available_parallelism().map_or(1, usize::from).min(jobs.len()).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            handles.push(
                std::thread::Builder::new()
                    .stack_size(8 * 1024 * 1024)
                    .spawn_scoped(scope, || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&(body, sheet_idx, f, at, u, d)) = jobs.get(idx) else { break };
                            let sheet = face_sheet(body, f, tol).unwrap();
                            for r in [d / 2.0, d] {
                                let short = footprint(&sheet, at, u, r).unwrap().expect("a footprint");
                                let long = cylinder(v3(along(at, u, -1000.0)), v3(u), r, 2000.0).unwrap();
                                let long = boolean(&sheet, &long, BoolOp::Intersect).unwrap().expect("a footprint");
                                let (a, b) = (area(&short), area(&long));
                                assert!((a - b).abs() <= 1e-6 * b, "sheet {sheet_idx} face {f} r {r}: {a} != {b}");
                            }
                        }
                    })
                    .unwrap(),
            );
        }
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// `∫ 2πρ h dρ` from `a` to `b` of the height `h(ρ) = s (√(rf² - ρ²) - rf)` off its tangent plane
/// at the axis of a sphere of radius `rf` crossed by the axis: `s = 1` for a convex face (seen
/// from outside), `-1` for a concave one.
fn sag_volume(rf: f64, s: f64, a: f64, b: f64) -> f64 {
    s * (2.0 * PI / 3.0 * ((rf * rf - a * a).det_powf(1.5) - (rf * rf - b * b).det_powf(1.5)) - PI * rf * (b * b - a * a))
}

/// What a dished end of depth `c` takes off a pin of radius `r` whose end is a sphere of radius
/// `rf` crossed by the axis (`s` as in [`sag_volume`]): the pin within the end's sphere, the
/// sphere through the rim at height 0 and `c` in on the axis.
fn dished_end(rf: f64, s: f64, r: f64, c: f64) -> f64 {
    let rp = (r * r + c * c) / (2.0 * c);
    // the end's face less the sphere's cap, as heights off the tangent plane
    let gap = |rho: f64| s * ((rf * rf - rho * rho).sqrt() - rf) - (rp - c - (rp * rp - rho * rho).sqrt());
    // on a convex end the sphere leaves the face inside the rim: where the two cross
    let edge = if gap(r) >= 0.0 {
        r
    } else {
        let (mut lo, mut hi) = (0.0, r);
        for _ in 0..200 {
            let mid = 0.5 * (lo + hi);
            if gap(mid) > 0.0 { lo = mid } else { hi = mid }
        }
        lo
    };
    // ∫ 2πρ (rp - c - √(rp² - ρ²)) dρ from 0 to edge, the cap's heights
    let cap = PI * (rp - c) * edge * edge - 2.0 * PI / 3.0 * (rp.det_powi(3) - (rp * rp - edge * edge).det_powf(1.5));
    sag_volume(rf, s, 0.0, edge) - cap
}

/// The dished looks on the pressed dome: [`SpotLook::Dent`]'s three zones on the convex top and
/// on the concave underside are each the closed-form solid between the face and the flat look's
/// sphere placed at the point, each outside its sheet; [`SpotLook::MarksPinConcaveEnds`]' pin is
/// the solid between the outer spheres within its radius less what each end's sphere takes (on
/// the convex top it leaves the face inside the rim, on the concave underside it cuts the pin's
/// wall down to the rim).
#[test]
fn on_a_dome_the_dished_looks_are_their_closed_form() {
    let lower = dome(50.0, 51.5, 0.5);
    let upper = dome(51.5, 52.5, 0.5);
    let both: &[&Body] = &[&lower, &upper];
    let dir = radial(0.25, 1.0);
    let (face, p) = first_hit(&upper, dir.map(|v| 60.0 * v), dir.map(|v| -v));
    let site = spot_site_curved(both, 1, face, p, D).unwrap();
    // the dent's dish: 0.04 d high at the rim, 0.004 d in the middle
    let (rim, middle) = (0.04 * D, 0.004 * D);
    let radii = [0.0, 0.55 * D / 2.0, D / 2.0, 1.05 * D / 2.0];
    let (dent, pinned) = std::thread::scope(|scope| {
        let h_dent = std::thread::Builder::new()
            .stack_size(8 << 20)
            .spawn_scoped(scope, || spot_weld_on(both, &site, D, SpotLook::Dent.style()).unwrap())
            .expect("spawn dome dent");
        let pinned = spot_weld_on(both, &site, D, SpotLook::MarksPinConcaveEnds.style()).unwrap();
        (h_dent.join().expect("dome dent panicked"), pinned)
    });
    assert_eq!(dent.len(), 6);
    let indexed: Vec<(usize, &SpotPiece)> = dent.iter().enumerate().collect();
    run_cases_parallel(&indexed, |&(i, piece)| {
        // the first sheet is the picked one: its outer face (`Lower`) is the convex top
        let (rf, s, sheet) = match piece.side {
            SpotSide::Lower => (52.5, 1.0, &upper),
            SpotSide::Upper => (50.0, -1.0, &lower),
            SpotSide::Through => panic!("no pin in this look"),
        };
        let z = i % 3;
        let (a, b) = (radii[z], radii[z + 1]);
        close(volume(&piece.body), dish_zone(a, b, rim, middle, radii[3]) - sag_volume(rf, s, a, b), "dome dished zone");
        assert!(boolean(&piece.body, sheet, BoolOp::Intersect).unwrap().is_none(), "dished mark {i} inside its sheet");
        check(&piece.body, "dome dished zone");
    });
    let pin: Vec<_> = pinned.iter().filter(|x| x.zone == SpotZone::Inside).collect();
    assert_eq!((pinned.len(), pin.len()), (7, 1));
    // the pin's ends: the convex top in the picked sheet (1.0 thick), the concave underside in the other (1.5)
    let r = D / 2.0;
    let want = sphere_disc(50.0, 52.5, r) - dished_end(52.5, 1.0, r, 0.3 * 1.0) - dished_end(50.0, -1.0, r, 0.3 * 1.5);
    close(volume(&pin[0].body), want, "dome pin with dished ends");
    check(&pin[0].body, "dome pin with dished ends");
}

/// Dished marks on the inside of a small pipe (R 2): the face curves up into the dish's sphere,
/// so the marks would dip under it; the diameter named clears and builds.
#[test]
fn dished_marks_a_concave_face_curves_into_are_refused_with_a_diameter_that_builds() {
    let lower = shell(2.0, 2.8, 2.5);
    let upper = shell(2.8, 3.6, 2.5);
    let both: &[&Body] = &[&lower, &upper];
    let dir = [1.25_f64.det_cos(), 1.25_f64.det_sin(), 0.0];
    let (face, p) = first_hit(&lower, [0.0; 3], dir);
    let d = 1.2;
    let site = spot_site_curved(both, 0, face, p, d).unwrap();
    let got = spot_weld_on(both, &site, d, SpotLook::Dent.style());
    let Err(SpotRefusal::DishUnderFace { sheet: 0, diameter, fits, .. }) = got else {
        panic!("{got:?}");
    };
    assert_eq!(diameter, d);
    let fits = fits.expect("a smaller dish clears the face");
    assert!(fits < d, "fits {fits}");
    let site = spot_site_curved(both, 0, face, p, fits).unwrap();
    let marks = spot_weld_on(both, &site, fits, SpotLook::Dent.style()).unwrap();
    assert_eq!(marks.len(), 6);
    for piece in &marks {
        let sheet = if piece.side == SpotSide::Lower { &lower } else { &upper };
        assert!(boolean(&piece.body, sheet, BoolOp::Intersect).unwrap().is_none(), "dished mark inside its sheet");
    }
}

/// Near the dome's rim the edges lie closer to the spot's line than half the diameter: refused
/// with twice the distance from the line to the nearest rim (on the R 50 face, 50 sin 0.03), and a
/// spot just under it fits.
#[test]
fn a_spot_near_a_dome_s_rim_is_refused_with_the_distance_to_the_line() {
    let lower = dome(50.0, 51.5, 0.5);
    let upper = dome(51.5, 52.5, 0.5);
    let both: &[&Body] = &[&lower, &upper];
    let dir = radial(0.47, 1.0);
    let (face, p) = first_hit(&upper, dir.map(|v| 60.0 * v), dir.map(|v| -v));
    let got = spot_site_curved(both, 1, face, p, D);
    let Err(SpotRefusal::PastFaceEdge { diameter, fits, .. }) = got else {
        panic!("{got:?}");
    };
    assert_eq!(diameter, D);
    let want = 2.0 * 50.0 * 0.03_f64.det_sin();
    assert!((fits - want).abs() < 1e-6, "fits {fits} != {want}");
    assert!(spot_site_curved(both, 1, face, p, 0.99 * want).is_ok());
}

/// A spot whose line passes a rim closer than the marks' edge zone reaches: the site's room is
/// the distance from the line to the nearest rim, and the marks held to it
/// ([`SpotStyle::within`]) build on both outer faces, the edge zone out to the room, each zone its
/// closed form and outside its sheet. The nearest rim is the faying face's (the upper shell is
/// the smaller), so neither outer face's rim cuts into a mark: marks follow the face's normals,
/// so on a concave face a rim at the room would trim the mark's inner side.
#[test]
fn near_a_dome_s_rim_the_marks_held_to_the_room_build() {
    let lower = dome(50.0, 51.5, 0.6);
    let upper = dome(51.5, 52.5, 0.5);
    let both: &[&Body] = &[&lower, &upper];
    // the line 1.02 d / 2 from the upper shell's inner rim (R 51.5, 0.5 from the pole)
    let room = 1.02 * D / 2.0;
    let dir = radial(0.5 - (room / 51.5).det_asin(), 1.0);
    let (face, p) = first_hit(&upper, dir.map(|v| 60.0 * v), dir.map(|v| -v));
    let site = spot_site_curved(both, 1, face, p, D).unwrap();
    assert!((site.room - room).abs() < 1e-6, "room {} != {room}", site.room);
    let h = 0.006 * D;
    let radii = [0.0, 0.55 * D / 2.0, D / 2.0, room];
    let marks = spot_weld_on(both, &site, D, SpotLook::Marks.style().within(D, site.room)).unwrap();
    assert_eq!(marks.len(), 6);
    for (i, piece) in marks.iter().enumerate() {
        // the first sheet is the picked one: its outer face (`Lower`) is the convex top
        let (a, b, sheet) = match piece.side {
            SpotSide::Lower => (52.5, 52.5 + h, &upper),
            SpotSide::Upper => (50.0 - h, 50.0, &lower),
            SpotSide::Through => panic!("no pin in this look"),
        };
        let z = i % 3;
        close(volume(&piece.body), sphere_disc(a, b, radii[z + 1]) - sphere_disc(a, b, radii[z]), "held mark zone");
        assert!(boolean(&piece.body, sheet, BoolOp::Intersect).unwrap().is_none(), "mark {i} inside its sheet");
        check(&piece.body, "held mark zone");
    }
}

/// A sheet whose top curls over into a ledge beside the spot (one B-spline face): within the
/// footprint the face turns away from the line, so it is not single-valued there; a fit, when the
/// search names one, is a site that holds.
#[test]
fn a_face_curling_over_within_the_footprint_is_not_single_valued() {
    let lower = block([-30.0, -20.0, -1.0], [60.0, 40.0, 1.0]);
    let top = solidcraft_kernel::profiles::ProfileCurve::Nurbs {
        degree: 3,
        points: [(-30.0, 1.0), (-10.0, 1.0), (1.0, 1.0), (3.0, 1.0), (3.0, 4.0), (0.0, 4.0), (1.0, 5.5), (30.0, 5.5)]
            .iter()
            .map(|&(x, z)| [x, -20.0, z, 1.0])
            .collect(),
        knots: vec![0.0, 0.0, 0.0, 0.0, 0.2, 0.4, 0.6, 0.8, 1.0, 1.0, 1.0, 1.0],
    };
    let profile = [
        pline([30.0, -20.0, 0.0], [-30.0, -20.0, 0.0]),
        pline([-30.0, -20.0, 0.0], [-30.0, -20.0, 1.0]),
        top,
        pline([30.0, -20.0, 5.5], [30.0, -20.0, 0.0]),
    ];
    let upper = solidcraft_kernel::profiles::extrude_curves(&profile, [0.0, 1.0, 0.0], 40.0, true).unwrap();
    let both: &[&Body] = &[&lower, &upper];
    let p = [0.0, 0.0, -1.0];
    let face = face_at(&lower, p);
    let got = spot_site_curved(both, 0, face, p, D);
    let Err(SpotRefusal::FaceNotSingleValued { sheet: 1, diameter, fits, .. }) = got else {
        panic!("{got:?}");
    };
    assert_eq!(diameter, D);
    if let Some(fits) = fits {
        assert!(fits < D, "fits {fits}");
        assert!(spot_site_curved(both, 0, face, p, fits).is_ok(), "fits {fits}");
    }
}

/// Marks on the inside of a small pipe (R 2), thicker than its radius: the offset folds; the
/// diameter named builds there.
#[test]
fn marks_thicker_than_a_concave_face_curves_are_refused_with_a_diameter_that_builds() {
    let lower = shell(2.0, 2.8, 2.5);
    let upper = shell(2.8, 3.6, 2.5);
    let both: &[&Body] = &[&lower, &upper];
    let dir = [1.25_f64.det_cos(), 1.25_f64.det_sin(), 0.0];
    let (face, p) = first_hit(&lower, [0.0; 3], dir);
    let d = 1.2;
    let site = spot_site_curved(both, 0, face, p, d).unwrap();
    // marks 2 d thick: 2.4 off the R 2 face, towards its axis
    let style = SpotStyle { marks: Some(SpotMarks { top: MarkTop::Flat { thickness: 2.0 }, ..MARKS }), ..NONE };
    let got = spot_weld_on(both, &site, d, style);
    let Err(SpotRefusal::OffsetFolds { sheet: 0, diameter, fits, .. }) = got else {
        panic!("{got:?}");
    };
    assert_eq!(diameter, d);
    assert!(fits < d && fits > 0.5, "fits {fits}");
    let site = spot_site_curved(both, 0, face, p, fits).unwrap();
    assert_eq!(spot_weld_on(both, &site, fits, style).unwrap().len(), 6);
}

/// Every look on `site` builds with [`spot_weld_on`], each body passing the kernel's check.
fn every_look_builds_on(sheets: &[&Body], site: &SpotSite, what: &str) {
    run_cases_parallel(&STYLES, |&style| {
        let got = spot_weld_on(sheets, site, D, style).unwrap_or_else(|e| panic!("{what}, {style:?}: {e:?}"));
        assert!(!got.is_empty(), "{what}, {style:?}");
        for piece in &got {
            check(&piece.body, what);
        }
    });
}

/// A sheet whose top is a gentle bump along x (a B-spline profile extruded along y, the wall an
/// extrusion of a B-spline curve) on a flat sheet, picked on the bump off its crest: the curved
/// site takes it (#24081 proves the extrusion's normals), its line tilted off the vertical with
/// the face, and every look builds on it.
#[test]
fn a_spot_on_an_extruded_spline_face_builds_every_look() {
    let lower = block([-30.0, -20.0, -1.5], [60.0, 40.0, 1.5]);
    let top = solidcraft_kernel::profiles::ProfileCurve::Nurbs {
        degree: 3,
        points: [(-30.0, 1.0), (-15.0, 1.0), (-5.0, 2.0), (5.0, 2.0), (15.0, 1.0), (30.0, 1.0)].iter().map(|&(x, z)| [x, -20.0, z, 1.0]).collect(),
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0, 1.0, 1.0, 1.0],
    };
    let profile = [
        pline([30.0, -20.0, 0.0], [-30.0, -20.0, 0.0]),
        pline([-30.0, -20.0, 0.0], [-30.0, -20.0, 1.0]),
        top,
        pline([30.0, -20.0, 1.0], [30.0, -20.0, 0.0]),
    ];
    let upper = solidcraft_kernel::profiles::extrude_curves(&profile, [0.0, 1.0, 0.0], 40.0, true).unwrap();
    let both: &[&Body] = &[&lower, &upper];
    let (face, p) = first_hit(&upper, [4.0, 3.0, 10.0], [0.0, 0.0, -1.0]);
    let site = spot_site_curved(both, 1, face, p, D).unwrap_or_else(|e| panic!("{e:?}"));
    assert!(site.normal[2] < -0.9 && site.normal[0].abs() > 1e-3, "{site:?}");
    assert_eq!(site.sheets.iter().map(|s| s.sheet).collect::<Vec<_>>(), [1, 0]);
    every_look_builds_on(both, &site, "an extruded spline face");
}

/// Two sheets cut from one slab by a bicubic B-spline sheet (one Bezier patch over x and y from
/// -30 to 30, its middle control points 3 up: `z = 3 w(t) w(s)`, `w(t) = 3 t (1 - t)`), so their
/// faying faces are B-spline faces; picked on the slab's flat top off the bump's middle: the
/// curved site proves the B-spline faces single-valued over the footprint (#24081), each sheet's
/// thickness along the vertical line is the bump's height there, and every look builds.
#[test]
fn a_spot_across_b_spline_faying_faces_builds_every_look() {
    use solidcraft_geom::bspline::{HPoint, NurbsSurface};
    let xs = [-30.0, -10.0, 10.0, 30.0];
    let ctrl = xs
        .iter()
        .flat_map(|&y| xs.iter().map(move |&x| HPoint::weighted(Vec3::new(x, y, if x.abs() < 20.0 && y.abs() < 20.0 { 3.0 } else { 0.0 }), 1.0)))
        .collect();
    let knots = || vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let surface = NurbsSurface::from_homogeneous([3, 3], [knots(), knots()], ctrl).unwrap();
    let cutter = solidcraft_kernel::nurbs_sheet(&surface).unwrap();
    let slab = block([-20.0, -20.0, -2.0], [40.0, 40.0, 6.0]);
    let parts = split_body_by_sheet_where_it_cuts(&slab, &cutter, 0).unwrap().expect("the bump cuts the slab in two");
    assert_eq!(parts.len(), 2);
    let top_of = |b: &Body| b.exact_bounds().unwrap().max.z;
    let (lower, upper) = if top_of(&parts[0]) < top_of(&parts[1]) { (&parts[0], &parts[1]) } else { (&parts[1], &parts[0]) };
    let both: &[&Body] = &[lower, upper];
    let (face, p) = first_hit(upper, [3.0, 2.0, 10.0], [0.0, 0.0, -1.0]);
    let site = spot_site_curved(both, 1, face, p, D).unwrap_or_else(|e| panic!("{e:?}"));
    let w = |t: f64| 3.0 * t * (1.0 - t);
    let z = 3.0 * w(33.0 / 60.0) * w(32.0 / 60.0);
    assert_eq!(site.sheets.iter().map(|s| s.sheet).collect::<Vec<_>>(), [1, 0]);
    let (t_up, t_low) = (site.sheets[0].thickness, site.sheets[1].thickness);
    assert!((t_up - (4.0 - z)).abs() < 1e-6 && (t_low - (z + 2.0)).abs() < 1e-6, "{t_up} {t_low}, bump {z}");
    every_look_builds_on(both, &site, "B-spline faying faces");
}
