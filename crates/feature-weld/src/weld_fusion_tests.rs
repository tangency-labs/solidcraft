//! Fusion spot and seam welds: a spot with a straight or tapered zone, partly into the second sheet
//! or melted through with its root; a seam along a line, and along a line and an arc; a sharp
//! corner; against their closed-form volumes, every body through the kernel's check; the shape a
//! process starts with; the refusals, an arc bulging past the size limit among them; and the site
//! of a fusion seam with an arc tighter than the weld, or between its widest part and the
//! resistance seam's.

use cad_geom::det::DetMath;
use std::f64::consts::{FRAC_PI_2, PI};

use cad_values::Vec3;
use solidcraft_kernel::{Body, SmlibCheck, box_solid, validity};

use super::*;
use crate::weld_seam::Turn;

const T1: f64 = 1.0;
const T2: f64 = 1.5;
const W: f64 = 3.0;

fn volume(b: &Body) -> f64 {
    b.volume_at(1e-9).unwrap()
}

/// The record's check, and the kernel's own at its strictest level.
fn check(b: &Body, what: &str) {
    let v = validity(b);
    assert!(v.record.is_ok() && matches!(v.smlib, Some(SmlibCheck::Valid)), "{what}: {v:?}");
}

/// A body's box, lowest and highest corner.
fn bounds(b: &Body) -> ([f64; 3], [f64; 3]) {
    let bb = b.exact_bounds().unwrap();
    ([bb.min.x, bb.min.y, bb.min.z], [bb.max.x, bb.max.y, bb.max.z])
}

fn close(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() <= 1e-6 * want.abs(), "{what}: volume {got} != {want}");
}

fn weld(path: Vec<SeamPiece>, shape: FusionShape, depth: f64) -> FusionWeld {
    FusionWeld { start: [0.0; 3], path, normal: [0.0, 0.0, 1.0], thicknesses: vec![T1, T2], width: W, shape, depth }
}

fn to(x: f64, y: f64) -> SeamPiece {
    SeamPiece::Line { to: [x, y, 0.0] }
}

/// Two bars 2 x 1, 12 long each, that lie 4 over one another: 2 x 1 x (12 + 12 - 4) = 40 mm3 in one, 20 long. That reaches as far as
/// both; the first alone, as the kernel once gave it for two caps, does not reach the second one's end.
#[test]
fn a_union_that_lost_a_run_is_seen() {
    let bar = |x: f64| box_solid(Vec3::new(x, 0.0, 0.0), Vec3::new(x + 12.0, 2.0, 1.0)).unwrap();
    let (first, second) = (bar(0.0), bar(8.0));
    let whole = solidcraft_kernel::union_all(&[&first, &second]).unwrap();
    close(volume(&whole), 40.0, "both bars");
    assert!(reaches(&whole, &first) && reaches(&whole, &second), "the union reaches as far as both");
    assert!(reaches(&first, &first) && !reaches(&first, &second), "the first alone does not");
}

/// A second spot, and a second length of the same seam turned a quarter, are the first moved: the zone
/// of a straight spot is the cylinder of radius 0.35 w from the top face to half way into the second
/// sheet, at its own place.
#[test]
fn a_second_fusion_weld_of_the_same_sizes_is_the_first_moved() {
    let _repeats = weld_repeat::Repeats::start();
    let first = weld(vec![], FusionShape::Straight, 0.5);
    let (r, deep) = (0.35 * W, T1 + 0.5 * T2);
    let mut faces = Vec::new();
    for start in [first.start, [40.0, -7.0, 0.0]] {
        let got = fusion_weld(&FusionWeld { start, ..first.clone() }).unwrap();
        let zone = &got.pieces.iter().find(|p| p.zone == SpotZone::Inside).unwrap().body;
        close(volume(zone), PI * r * r * deep, "zone");
        faces.push(zone.face_count());
        let (lo, hi) = bounds(zone);
        assert!((0..2).all(|k| (lo[k] + r - start[k]).abs() < 1e-6 && (hi[k] - r - start[k]).abs() < 1e-6), "{lo:?} {hi:?} at {start:?}");
    }
    assert_eq!(faces[0], faces[1]);
    let along = |to: [f64; 3]| fusion_weld(&weld(vec![SeamPiece::Line { to }], FusionShape::Tapered, 0.5)).unwrap();
    let (x, y) = (along([12.0, 0.0, 0.0]), along([0.0, 12.0, 0.0]));
    for (a, b) in x.pieces.iter().zip(&y.pieces) {
        close(volume(&b.body), volume(&a.body), "a length turned");
        assert_eq!(a.body.face_count(), b.body.face_count());
        let ((al, ah), (bl, bh)) = (bounds(&a.body), bounds(&b.body));
        assert!((ah[0] - bh[1]).abs() < 1e-6 && (al[0] - bl[1]).abs() < 1e-6 && (ah[2] - bh[2]).abs() < 1e-6, "{al:?} {ah:?} {bl:?} {bh:?}");
    }
}

/// A sphere's cap `2a` across and `h` high.
fn cap(a: f64, h: f64) -> f64 {
    PI * h * (3.0 * a * a + h * h) / 6.0
}

/// The circular segment `2a` across and `h` high (the cap's cross-section).
fn segment(a: f64, h: f64) -> f64 {
    let r = (a * a + h * h) / (2.0 * h);
    r * r * ((r - h) / r).det_acos() - (r - h) * (2.0 * r * h - h * h).sqrt()
}

/// The zone's radii at the top face and at its bottom.
fn zone_radii(shape: FusionShape) -> (f64, f64) {
    match shape {
        FusionShape::Straight => (0.35 * W, 0.35 * W),
        FusionShape::Tapered => (0.5 * W, 0.175 * W),
    }
}

/// Every body's volume: the cap, the zone and (melted through) the root, each `along` the path
/// (its cross-section times the path's length) plus the same body turned a whole turn (the round
/// ends of a smooth path, or the spot itself).
fn volumes_are(got: &Fusion, shape: FusionShape, depth: f64, along: f64, what: &str) {
    let (top, bottom) = zone_radii(shape);
    let l = T1 + depth * T2;
    let mut want = vec![
        (SpotZone::Core, SpotSide::Lower, segment(0.5 * W, 0.08 * W) * along + cap(0.5 * W, 0.08 * W)),
        (SpotZone::Inside, SpotSide::Through, (top + bottom) * l * along + PI * l * (top * top + top * bottom + bottom * bottom) / 3.0),
    ];
    if depth >= 1.0 {
        want.push((SpotZone::Core, SpotSide::Upper, segment(1.2 * bottom, 0.05 * W) * along + cap(1.2 * bottom, 0.05 * W)));
    }
    assert_eq!(got.pieces.len(), want.len(), "{what}");
    for (piece, (zone, side, v)) in got.pieces.iter().zip(want) {
        assert_eq!((piece.zone, piece.side), (zone, side), "{what}");
        close(volume(&piece.body), v, &format!("{what}: {zone:?} {side:?}"));
        check(&piece.body, what);
    }
}

/// A fusion spot, straight or tapered, half into the second sheet or melted through: the cap on
/// the top face, the zone down to its depth, the root only when melted through.
#[test]
fn a_fusion_spot_has_its_cap_its_zone_and_a_root_only_when_melted_through() {
    for shape in [FusionShape::Straight, FusionShape::Tapered] {
        for depth in [DEPTH, 1.0] {
            let got = fusion_weld(&weld(vec![], shape, depth)).unwrap();
            assert!(got.notices.is_empty());
            volumes_are(&got, shape, depth, 0.0, &format!("spot {shape:?} {depth}"));
            let (lo, hi) = bounds(&got.pieces[1].body);
            assert!((lo[2] + T1).abs() < 1e-9 && (hi[2] - depth * T2).abs() < 1e-9, "zone {lo:?}..{hi:?}");
            let (lo, _) = bounds(&got.pieces[0].body);
            assert!((lo[2] + T1 + 0.08 * W).abs() < 1e-9, "cap {lo:?}");
        }
    }
}

/// A fusion seam along a 20 mm line, and along a line and an arc of radius 10 a quarter turn on:
/// each body its cross-section along the path and its round ends.
#[test]
fn a_fusion_seam_is_the_spot_drawn_along_its_path() {
    let arc = SeamPiece::Arc { center: [10.0, 10.0, 0.0], to: [20.0, 10.0, 0.0], turn: Turn::Left };
    let cases = [
        (vec![to(20.0, 0.0)], 20.0, FusionShape::Straight, DEPTH),
        (vec![to(20.0, 0.0)], 20.0, FusionShape::Tapered, 1.0),
        (vec![to(10.0, 0.0), arc], 10.0 + 10.0 * FRAC_PI_2, FusionShape::Straight, DEPTH),
        (vec![to(10.0, 0.0), arc], 10.0 + 10.0 * FRAC_PI_2, FusionShape::Tapered, 1.0),
    ];
    std::thread::scope(|sc| {
        let handles: Vec<_> = cases
            .into_iter()
            .map(|(path, along, shape, depth)| {
                sc.spawn(move || {
                    let got = fusion_weld(&weld(path, shape, depth)).unwrap();
                    assert!(got.notices.is_empty(), "{:?}", got.notices);
                    volumes_are(&got, shape, depth, along, &format!("seam {along} {shape:?} {depth}"));
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// The seams of guide cases SE08 and SE10 (laser and MAG mid-overlap, 6 wide) build where they
/// sit in the model, as they do at the origin: their round ends no longer overlap the swept band,
/// whose sides a whole turn touched along a line (the kernel's union failed on it, "not a closed
/// solid"). Its cornered stake (SE27) builds too.
#[test]
fn a_fusion_seam_far_out_builds_with_halfturn_ends() {
    let at = |w: [f64; 3], shape: FusionShape| FusionWeld {
        start: w,
        path: vec![SeamPiece::Line { to: [w[0] + 188.0, w[1], w[2]] }],
        normal: [0.0, 0.0, -1.0],
        thicknesses: vec![1.5, 1.5],
        width: 6.0,
        shape,
        depth: DEPTH,
    };
    let far_cases = [(2106.0, -7340.0, FusionShape::Tapered), (2106.0, -7350.0, FusionShape::Tapered), (2706.0, -7340.0, FusionShape::Straight)];
    let corner = FusionWeld {
        start: [622.0, -7630.0, 40.0],
        path: vec![SeamPiece::Line { to: [718.0, -7630.0, 40.0] }, SeamPiece::Line { to: [718.0, -7552.0, 40.0] }],
        normal: [0.0, 0.0, -1.0],
        thicknesses: vec![3.0, 6.0],
        width: 6.0,
        shape: FusionShape::Tapered,
        depth: 0.5,
    };
    let (near_tapered, near_straight, far_vols) = std::thread::scope(|sc| {
        let h_nt = sc.spawn(|| fusion_weld(&at([0.0; 3], FusionShape::Tapered)).unwrap().pieces.iter().map(|p| volume(&p.body)).collect::<Vec<_>>());
        let h_ns = sc.spawn(|| fusion_weld(&at([0.0; 3], FusionShape::Straight)).unwrap().pieces.iter().map(|p| volume(&p.body)).collect::<Vec<_>>());
        let h_corner = sc.spawn(|| {
            for piece in fusion_weld(&corner).unwrap().pieces {
                check(&piece.body, "cornered stake");
            }
        });
        let h_fars: Vec<_> = far_cases
            .into_iter()
            .map(|(x, y, shape)| {
                sc.spawn(move || {
                    let far = fusion_weld(&at([x, y, 1.5], shape)).unwrap_or_else(|e| panic!("{x} {y} {shape:?}: {e}"));
                    let vols: Vec<f64> = far
                        .pieces
                        .iter()
                        .map(|f| {
                            check(&f.body, "far seam");
                            volume(&f.body)
                        })
                        .collect();
                    (x, y, shape, vols)
                })
            })
            .collect();
        h_corner.join().unwrap();
        let nt = h_nt.join().unwrap();
        let ns = h_ns.join().unwrap();
        let fars: Vec<_> = h_fars.into_iter().map(|h| h.join().unwrap()).collect();
        (nt, ns, fars)
    });
    for (x, y, shape, vols) in far_vols {
        let near = match shape {
            FusionShape::Tapered => &near_tapered,
            FusionShape::Straight => &near_straight,
        };
        assert_eq!(vols.len(), near.len(), "{x} {y} {shape:?}");
        for (fv, nv) in vols.into_iter().zip(near.iter().copied()) {
            close(fv, nv, &format!("{x} {y} {shape:?}"));
        }
    }
}

/// A sharp corner builds, with the seam's notice.
#[test]
fn a_sharp_corner_builds_with_a_notice() {
    let got = fusion_weld(&weld(vec![to(10.0, 0.0), to(10.0, 10.0)], FusionShape::Tapered, DEPTH)).unwrap();
    assert!(matches!(got.notices[..], [SeamNotice::Corner { joint: 1, .. }]), "{:?}", got.notices);
    for piece in &got.pieces {
        check(&piece.body, "corner");
    }
}

/// Three sheets of 1 are melted down to half the last, 1.5 under the first faying face.
#[test]
fn a_fusion_spot_goes_through_all_but_the_last_sheet() {
    let got = fusion_weld(&FusionWeld { thicknesses: vec![1.0; 3], ..weld(vec![], FusionShape::Straight, DEPTH) }).unwrap();
    let (lo, hi) = bounds(&got.pieces[1].body);
    assert!((lo[2] + 1.0).abs() < 1e-9 && (hi[2] - 1.5).abs() < 1e-9, "zone {lo:?}..{hi:?}");
}

/// Fewer than two sheets, a depth outside `0 < depth <= 1`, a bad width or normal, a path the seam
/// refuses, and an arc tighter than the weld (radius 1 under the cap's 1.5: at most 2 wide) are
/// refused.
#[test]
fn bad_fusion_welds_are_refused() {
    let bad = |w: FusionWeld| matches!(fusion_weld(&w), Err(FusionRefusal::Invalid(_)));
    let ok = weld(vec![], FusionShape::Straight, DEPTH);
    assert!(bad(FusionWeld { thicknesses: vec![1.0], ..ok.clone() }));
    for depth in [0.0, -0.5, 1.5, f64::NAN] {
        assert!(bad(FusionWeld { depth, ..ok.clone() }), "depth {depth}");
    }
    for width in [0.0, f64::NAN, f64::INFINITY] {
        assert!(bad(FusionWeld { width, ..ok.clone() }), "width {width}");
    }
    assert!(bad(FusionWeld { normal: [0.0; 3], ..ok.clone() }));
    assert!(matches!(fusion_weld(&FusionWeld { path: vec![to(0.0, 0.0)], ..ok.clone() }), Err(FusionRefusal::Path(SeamRefusal::Invalid(_)))));
    let tight = SeamPiece::Arc { center: [0.0, 1.0, 0.0], to: [1.0, 1.0, 0.0], turn: Turn::Left };
    let got = fusion_weld(&FusionWeld { path: vec![tight], ..ok.clone() });
    let Err(FusionRefusal::ArcTighterThanSeam { piece: 0, fits }) = got else {
        panic!("{got:?}");
    };
    assert!((fits - 2.0).abs() < 1e-9, "{fits}");
    // ends 1e8 out, but the long way round over the top reaches y = 1.01e9, past the size limit
    let bulge = SeamPiece::Arc { center: [0.0, 5e8, 0.0], to: [1e8, 0.0, 0.0], turn: Turn::Right };
    assert!(bad(FusionWeld { start: [-1e8, 0.0, 0.0], path: vec![bulge], ..ok }));
}

// ---- where a fusion seam sits ----

/// A 40 × 40 sheet from `z` up `t`, centred on the z axis.
fn sheet(z: f64, t: f64) -> Body {
    box_solid(Vec3::new(-20.0, -20.0, z), Vec3::new(20.0, 20.0, z + t)).unwrap()
}

/// A fusion seam of width 3 drawn on the upper sheet's top along a half circle of `radius` about
/// the z axis.
fn arc_site(radius: f64) -> Result<SeamSite> {
    let lower = sheet(0.0, T2);
    let upper = sheet(T2, T1);
    let top = T1 + T2;
    let face = (0..upper.face_count())
        .find(|&f| upper.face_square_level(f, Vec3::new(0.0, 0.0, 1.0), [0.0, 0.0, top].into()).unwrap().is_some_and(|l| l.level.abs() < 1e-9))
        .unwrap();
    let path = [SeamPiece::Arc { center: [0.0, 0.0, top], to: [radius, 0.0, top], turn: Turn::Left }];
    fusion_seam_site(&[&lower, &upper], 1, face, [-radius, 0.0, top], &path, W)
}

/// An arc of radius 1.4 is tighter than the cap (1.5): refused at the site with the width that
/// fits, 2.8, as the build would. One of 1.55 is wider than the cap though tighter than the
/// resistance seam's edge zone (1.575): the fusion seam's site takes it, and the weld builds.
#[test]
fn a_fusion_seam_site_takes_the_arcs_the_weld_builds() {
    let got = arc_site(1.4);
    let Err(FusionRefusal::Path(SeamRefusal::ArcTighterThanSeam { piece: 0, fits })) = got else {
        panic!("{got:?}");
    };
    assert!((fits - 2.8).abs() < 1e-9, "{fits}");
    let s = arc_site(1.55).unwrap();
    let w = FusionWeld {
        start: s.start,
        path: s.path,
        normal: s.normal,
        thicknesses: s.sheets.iter().map(|x| x.thickness).collect(),
        width: W,
        shape: FusionShape::Tapered,
        depth: DEPTH,
    };
    for piece in fusion_weld(&w).unwrap().pieces {
        check(&piece.body, "arc of 1.55");
    }
}
