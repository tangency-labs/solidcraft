//! Resistance seam welds: every zone of a band along a line, a line and an arc turning either way,
//! a sharp corner (its notice and the rounded union), spots apart and overlapping, against their
//! closed-form volumes; the kernel's check on every body, on a tilted seam too; the refusals, an
//! arc bulging past the size limit among them; and the site of a seam drawn on stacks of boxes,
//! with a notch the path passes, an arc tighter than the seam and a joint off the face. The nugget
//! (T353) along a line, an arc, a corner and as spots, against its closed form. On sheets as found
//! (W24): apart, pressed in and tilted across or along the path, with their notices and the marks
//! on the real faces, the nugget centred in the gap, an arc's gap read at its middle, and on curved
//! shells as found, touching (built) and apart (refused with the gap and the fix). On curved sheets (T343): a seam along a tube's axis against its closed form,
//! near the tube's end, and round most of it.

use cad_geom::det::DetMath;
use std::f64::consts::{FRAC_PI_2, PI};

use solidcraft_kernel::api::record::Vec3;
use solidcraft_kernel::{BoolOp, SmlibCheck, affine, box_solid, validity};

use super::*;
use crate::weld_spot::{SpotNotice, SpotRefusal};

const T_U: f64 = 1.0;
const T_L: f64 = 1.5;
const W: f64 = 5.0;
/// The marks' thickness, `0.006 w`.
const H: f64 = 0.006 * W;
/// The zones' radii: core, band, edge.
const R: [f64; 3] = [0.55 * W / 2.0, W / 2.0, 1.05 * W / 2.0];

fn volume(b: &Body) -> f64 {
    b.volume_at(1e-9).unwrap()
}

/// The record's check, and the kernel's own at its strictest level.
fn check(b: &Body, what: &str) {
    let v = validity(b);
    assert!(v.record.is_ok() && matches!(v.smlib, Some(SmlibCheck::Valid)), "{what}: {v:?}");
}

fn close(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() <= 1e-6 * want.abs(), "{what}: volume {got} != {want}");
}

fn seam(path: Vec<SeamPiece>, look: SeamLook) -> SeamWeld {
    SeamWeld {
        start: [0.0; 3],
        path,
        normal: [0.0, 0.0, 1.0],
        thicknesses: vec![T_L, T_U],
        width: W,
        look,
        shows: SeamShows::Marks,
        room: f64::INFINITY,
    }
}

fn band(path: Vec<SeamPiece>) -> SeamWeld {
    seam(path, SeamLook::Band)
}

fn to(x: f64, y: f64) -> SeamPiece {
    SeamPiece::Line { to: [x, y, 0.0] }
}

/// Every zone's volume on both faces against `area`, the region within a radius of the path:
/// upper core, band, edge, then the same on the lower face.
fn zones_are(got: &Seam, area: impl Fn(f64) -> f64, what: &str) {
    assert_eq!(got.pieces.len(), 6, "{what}");
    let want = [area(R[0]), area(R[1]) - area(R[0]), area(R[2]) - area(R[1])].map(|a| a * H);
    for (i, piece) in got.pieces.iter().enumerate() {
        let side = if i < 3 { SpotSide::Upper } else { SpotSide::Lower };
        let zone = [SpotZone::Core, SpotZone::Band, SpotZone::Edge][i % 3];
        assert_eq!((piece.side, piece.zone), (side, zone), "{what}");
        close(volume(&piece.body), want[i % 3], &format!("{what}: {zone:?} {side:?}"));
        check(&piece.body, what);
    }
}

/// The region within `r` of a smooth path of length `l`: a strip with a half disc at each end.
fn smooth(r: f64, l: f64) -> f64 {
    2.0 * r * l + PI * r * r
}

/// A band along a 20 mm line: each zone the strip and round ends of its radius, on both outer
/// faces, standing off them by the marks' thickness.
#[test]
fn a_band_along_a_line_has_round_ends_on_both_faces() {
    let got = seam_weld(&band(vec![to(20.0, 0.0)])).unwrap();
    assert!(got.notices.is_empty());
    zones_are(&got, |r| smooth(r, 20.0), "line");
    for piece in &got.pieces {
        let bb = piece.body.exact_bounds().unwrap();
        let (lo, hi) = ([bb.min.x, bb.min.y, bb.min.z], [bb.max.x, bb.max.y, bb.max.z]);
        let (lo, hi) = (lo[2], hi[2]);
        match piece.side {
            SpotSide::Upper => assert!((lo - T_U).abs() < 1e-9 && (hi - T_U - H).abs() < 1e-9, "{lo}..{hi}"),
            SpotSide::Lower => assert!((hi + T_L).abs() < 1e-9 && (lo + T_L + H).abs() < 1e-9, "{lo}..{hi}"),
            SpotSide::Through => panic!("a seam has no body through the sheets"),
        }
    }
}

/// A line and an arc of radius 10 a quarter turn on, turning left and turning right: smooth, so
/// no notice, and each zone the strip of the path's whole length with round ends.
#[test]
fn a_line_and_an_arc_either_way_make_one_smooth_band() {
    let length = 10.0 + 10.0 * FRAC_PI_2;
    let left = SeamPiece::Arc { center: [10.0, 10.0, 0.0], to: [20.0, 10.0, 0.0], turn: Turn::Left };
    let right = SeamPiece::Arc { center: [10.0, -10.0, 0.0], to: [20.0, -10.0, 0.0], turn: Turn::Right };
    for (arc, what) in [(left, "left"), (right, "right")] {
        let got = seam_weld(&band(vec![to(10.0, 0.0), arc])).unwrap();
        assert!(got.notices.is_empty(), "{what}: {:?}", got.notices);
        zones_are(&got, |r| smooth(r, length), what);
    }
}

/// A seam along a tilted face (normal (1, 2, -2)) away from the origin builds and passes the check,
/// with the same volumes.
#[test]
fn a_tilted_seam_builds_and_passes_the_check() {
    let start = [10.0, -3.0, 7.0];
    let end = [14.0, -5.0, 7.0];
    let s = SeamWeld { start, path: vec![SeamPiece::Line { to: end }], normal: [1.0, 2.0, -2.0], ..band(vec![]) };
    let length = 20f64.sqrt();
    zones_are(&seam_weld(&s).unwrap(), |r| smooth(r, length), "tilted");
}

/// Two 10 mm lines meeting at a right angle: a notice for the corner at joint 1, a quarter turn
/// left; each zone the union of the two lines' regions (both hold the disc round the corner, and the
/// square inside it).
#[test]
fn a_sharp_corner_builds_rounded_with_a_notice() {
    let got = seam_weld(&band(vec![to(10.0, 0.0), to(10.0, 10.0)])).unwrap();
    let [SeamNotice::Corner { joint, angle }] = got.notices[..] else {
        panic!("{:?}", got.notices);
    };
    assert_eq!(joint, 1);
    assert!((angle - FRAC_PI_2).abs() < 1e-9, "{angle}");
    zones_are(&got, |r| 2.0 * smooth(r, 10.0) - r * r - 0.75 * PI * r * r, "corner");
}

/// Spots every 6 mm along 18 mm: four discs apart (6 is over the edge zone's 5.25), each zone their
/// rings.
#[test]
fn spots_apart_are_a_disc_each() {
    let got = seam_weld(&seam(vec![to(18.0, 0.0)], SeamLook::Spots { pitch: 6.0 })).unwrap();
    zones_are(&got, |r| 4.0 * PI * r * r, "apart");
}

/// Spots every 2 mm along 2 mm: two discs overlapping in every zone, each zone their union.
#[test]
fn overlapping_spots_are_their_union() {
    let got = seam_weld(&seam(vec![to(2.0, 0.0)], SeamLook::Spots { pitch: 2.0 })).unwrap();
    let d: f64 = 2.0;
    let lens = |r: f64| 2.0 * r * r * (d / (2.0 * r)).det_acos() - d / 2.0 * (4.0 * r * r - d * d).sqrt();
    zones_are(&got, |r| 2.0 * PI * r * r - lens(r), "overlapping");
}

/// The nugget's volume along a smooth path of `length` (T353): on each side the circular segment
/// through the band's rims and that side's depth, swept the length (along an arc too, the lens being
/// even about the path), and the half lens turned half round at each end, which together make
/// that side's spherical cap.
fn nugget_volume(length: f64, depths: [f64; 2]) -> f64 {
    let a = R[1];
    depths
        .iter()
        .map(|&h| {
            let r = (a * a + h * h) / (2.0 * h);
            let segment = r * r * ((r - h) / r).det_acos() - (r - h) * a;
            length * segment + PI * h * h * (3.0 * r - h) / 3.0
        })
        .sum()
}

/// The nugget alone, the one body of a seam showing it so.
fn nugget_of(path: Vec<SeamPiece>, depth: f64) -> Body {
    let got = seam_weld(&SeamWeld { shows: SeamShows::Nugget { depth }, ..band(path) }).unwrap();
    let [piece] = &got.pieces[..] else {
        panic!("{} bodies", got.pieces.len());
    };
    assert_eq!((piece.zone, piece.side), (SpotZone::Inside, SpotSide::Through));
    check(&piece.body, "nugget");
    piece.body.clone()
}

/// T353: the nugget along a 20 mm line, with the marks: the six marks as ever and the lens across
/// the line, reaching half of each sheet from the faying face, with round ends.
#[test]
fn a_nugget_along_a_line_is_a_lens_with_round_ends() {
    let got = seam_weld(&SeamWeld { shows: SeamShows::MarksAndNugget { depth: 0.5 }, ..band(vec![to(20.0, 0.0)]) }).unwrap();
    assert_eq!(got.pieces.len(), 7);
    let nugget = &got.pieces[6];
    assert_eq!((nugget.zone, nugget.side), (SpotZone::Inside, SpotSide::Through));
    close(volume(&nugget.body), nugget_volume(20.0, [0.5 * T_L, 0.5 * T_U]), "nugget");
    check(&nugget.body, "nugget");
    let bb = nugget.body.exact_bounds().unwrap();
    assert!((bb.min.z + 0.5 * T_L).abs() < 1e-6 && (bb.max.z - 0.5 * T_U).abs() < 1e-6, "{bb:?}");
    let alone = nugget_of(vec![to(20.0, 0.0)], 0.3);
    close(volume(&alone), nugget_volume(20.0, [0.3 * T_L, 0.3 * T_U]), "nugget alone");
}

/// T353: the nugget along a line and an arc, turning either way, is the lens swept along the whole
/// path; at a sharp corner it is one body, rounded on the outer side.
#[test]
fn a_nugget_follows_arcs_and_corners() {
    let length = 10.0 + 10.0 * FRAC_PI_2;
    let left = SeamPiece::Arc { center: [10.0, 10.0, 0.0], to: [20.0, 10.0, 0.0], turn: Turn::Left };
    let right = SeamPiece::Arc { center: [10.0, -10.0, 0.0], to: [20.0, -10.0, 0.0], turn: Turn::Right };
    for (arc, what) in [(left, "left"), (right, "right")] {
        close(volume(&nugget_of(vec![to(10.0, 0.0), arc], 0.5)), nugget_volume(length, [0.5 * T_L, 0.5 * T_U]), what);
    }
    // two 10 mm lines at a right angle: more than one line's lens, less than the two apart
    let corner = volume(&nugget_of(vec![to(10.0, 0.0), to(10.0, 10.0)], 0.5));
    let (one, two) = (nugget_volume(10.0, [0.5 * T_L, 0.5 * T_U]), 2.0 * nugget_volume(10.0, [0.5 * T_L, 0.5 * T_U]));
    assert!(one < corner && corner < two, "{one} < {corner} < {two}");
    // spots 6 mm apart along 18 mm: four whole lenses turned round, each the two caps
    let got = seam_weld(&SeamWeld { shows: SeamShows::Nugget { depth: 0.5 }, ..seam(vec![to(18.0, 0.0)], SeamLook::Spots { pitch: 6.0 }) }).unwrap();
    let [piece] = &got.pieces[..] else {
        panic!("{} bodies", got.pieces.len());
    };
    close(volume(&piece.body), 4.0 * nugget_volume(0.0, [0.5 * T_L, 0.5 * T_U]), "spots");
}

/// An arc of radius 2 is tighter than the edge zone (2.625): refused with the width that fits,
/// `2 · 2 / 1.05`.
#[test]
fn an_arc_tighter_than_the_seam_is_refused_with_the_width_that_fits() {
    let tight = SeamPiece::Arc { center: [0.0, 2.0, 0.0], to: [2.0, 2.0, 0.0], turn: Turn::Left };
    let got = seam_weld(&band(vec![tight]));
    let Err(SeamRefusal::ArcTighterThanSeam { piece: 0, fits }) = got else {
        panic!("{got:?}");
    };
    assert!((fits - 4.0 / 1.05).abs() < 1e-9, "{fits}");
}

/// No path, a bad width, pitch, normal or stack, a line of no length, an arc whose ends are not as
/// far from its centre or of a whole circle are bad input.
#[test]
fn bad_seams_are_refused_as_invalid_input() {
    let bad = |s: SeamWeld| matches!(seam_weld(&s), Err(SeamRefusal::Invalid(_)));
    let ok = band(vec![to(10.0, 0.0)]);
    assert!(bad(band(vec![])));
    for w in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(bad(SeamWeld { width: w, ..ok.clone() }), "width {w}");
    }
    for p in [0.0, -1.0, f64::NAN] {
        assert!(bad(seam(vec![to(10.0, 0.0)], SeamLook::Spots { pitch: p })), "pitch {p}");
    }
    assert!(bad(SeamWeld { normal: [0.0; 3], ..ok.clone() }));
    assert!(bad(SeamWeld { thicknesses: vec![1.0], ..ok.clone() }));
    assert!(bad(SeamWeld { thicknesses: vec![1.0, 0.0], ..ok.clone() }));
    assert!(bad(band(vec![to(0.0, 0.0)])));
    assert!(bad(band(vec![SeamPiece::Arc { center: [0.0, 10.0, 0.0], to: [12.0, 10.0, 0.0], turn: Turn::Left }])));
    assert!(bad(band(vec![SeamPiece::Arc { center: [0.0, 10.0, 0.0], to: [0.0, 0.0, 0.0], turn: Turn::Left }])));
    assert!(bad(SeamWeld { start: [f64::NAN, 0.0, 0.0], ..ok.clone() }));
    // a nugget on three sheets, or of a depth not over 0 and under 1
    let nugget = |depth: f64| SeamShows::MarksAndNugget { depth };
    assert!(bad(SeamWeld { thicknesses: vec![1.0, 1.0, 1.0], shows: nugget(0.5), ..ok.clone() }));
    for depth in [0.0, -0.5, 1.0, f64::NAN] {
        assert!(bad(SeamWeld { shows: nugget(depth), ..ok.clone() }), "depth {depth}");
        assert!(bad(SeamWeld { shows: SeamShows::Nugget { depth }, ..ok.clone() }), "depth {depth}");
    }
    // a 2 mm seam half into two 4 mm sheets would reach 2 mm, past its 1 mm half width: a quarter
    // fits, and builds as half circles
    let deep = |depth: f64| SeamWeld { width: 2.0, thicknesses: vec![4.0, 4.0], shows: nugget(depth), ..ok.clone() };
    let refused = seam_weld(&deep(0.5));
    assert!(matches!(refused, Err(SeamRefusal::NuggetDeeperThanWide { fits }) if (fits - 0.25).abs() < 1e-12), "{refused:?}");
    assert!(seam_weld(&deep(0.25)).is_ok());
    // centre 5e8 out, but the long way round over the top reaches y = 1.01e9, past the size limit
    let bulge = SeamPiece::Arc { center: [0.0, 5e8, 0.0], to: [1e8, 0.0, 0.0], turn: Turn::Right };
    assert!(bad(SeamWeld { start: [-1e8, 0.0, 0.0], path: vec![bulge], ..ok }));
}

// ---- where a seam sits ----

/// A 40 × 40 sheet from `z` up `t`, centred on the z axis.
fn sheet(z: f64, t: f64) -> Body {
    block([-20.0, -20.0, z], [40.0, 40.0, t])
}

/// The box from `corner` of `size`.
fn block(corner: [f64; 3], size: [f64; 3]) -> Body {
    let lo = Vec3::from(corner);
    box_solid(lo, lo + Vec3::from(size)).unwrap()
}

/// The record face of a box whose plane holds `p`.
fn face_at(b: &Body, p: [f64; 3]) -> usize {
    (0..b.face_count()).find(|&f| b.face_square_level(f, Vec3::new(0.0, 0.0, 1.0), p.into()).unwrap().is_some_and(|l| l.level.abs() < 1e-9)).unwrap()
}

fn site(sheets: &[&Body], picked: usize, start: [f64; 3], path: &[SeamPiece]) -> Result<SeamSite> {
    seam_site(sheets, picked, face_at(sheets[picked], start), start, path, W)
}

/// Drawn on the upper sheet's top from x = -10 to 10: the line runs down, the upper sheet first,
/// the path moved onto the faying face; the site builds the seam with its marks on the picked face
/// and the far one.
#[test]
fn a_seam_drawn_on_top_gives_the_frame_the_sheets_and_the_moved_path() {
    let lower = sheet(0.0, 1.5);
    let upper = sheet(1.5, 1.0);
    let s = site(&[&lower, &upper], 1, [-10.0, 0.0, 2.5], &[SeamPiece::Line { to: [10.0, 0.0, 2.5] }]).unwrap();
    assert!(s.normal.iter().zip([0.0, 0.0, -1.0]).all(|(a, b)| (a - b).abs() < 1e-9), "{s:?}");
    assert!((s.start[2] - 1.5).abs() < 1e-9 && (s.start[0] + 10.0).abs() < 1e-9, "{s:?}");
    let [SeamPiece::Line { to }] = s.path[..] else {
        panic!("{s:?}");
    };
    assert!((to[0] - 10.0).abs() < 1e-9 && (to[2] - 1.5).abs() < 1e-9, "{to:?}");
    assert_eq!(s.sheets.iter().map(|x| x.sheet).collect::<Vec<_>>(), [1, 0]);
    let weld = SeamWeld {
        start: s.start,
        path: s.path,
        normal: s.normal,
        thicknesses: s.sheets.iter().map(|x| x.thickness).collect(),
        width: W,
        look: SeamLook::Band,
        shows: SeamShows::Marks,
        room: s.room,
    };
    for piece in seam_weld(&weld).unwrap().pieces {
        let bb = piece.body.exact_bounds().unwrap();
        let (lo, hi) = ([bb.min.x, bb.min.y, bb.min.z], [bb.max.x, bb.max.y, bb.max.z]);
        match piece.side {
            // `Lower` is the first sheet's outer face: the picked one
            SpotSide::Lower => assert!(lo[2] >= 2.5 - 1e-9, "{lo:?}"),
            SpotSide::Upper => assert!(hi[2] <= 1e-9, "{hi:?}"),
            SpotSide::Through => panic!("a seam has no body through the sheets"),
        }
    }
}

/// The upper sheet has a notch from y = 1.5 out, 4 wide, over the middle of a path along the x
/// axis: both ends have room, but the path passes 1.5 from the notch, so a seam of 5 is refused
/// with the width that fits there, 3.
#[test]
fn a_path_passing_a_face_edge_is_refused_with_the_width_that_fits() {
    let lower = sheet(0.0, 1.5);
    let plate = sheet(1.5, 1.0);
    let notch = block([-2.0, 1.5, 1.0], [4.0, 30.0, 2.0]);
    let upper = solidcraft_kernel::boolean(&plate, &notch, BoolOp::Cut).unwrap().unwrap();
    let got = site(&[&lower, &upper], 0, [-15.0, 0.0, 0.0], &[SeamPiece::Line { to: [15.0, 0.0, 0.0] }]);
    let Err(SeamRefusal::PastFaceEdge { piece: 0, sheet: 1, width, fits, .. }) = got else {
        panic!("{got:?}");
    };
    assert_eq!(width, W);
    assert!((fits - 3.0).abs() < 1e-9, "fits {fits}");
}

/// The notch of the test above: a seam of 2.9, whose band (1.45 from the path) fits 1.5 from the
/// notch, is taken; its edge zone is drawn to the notch, 1.5, not to 1.05 × 1.45, so it stays on
/// the face.
#[test]
fn an_edge_zone_near_a_face_edge_is_drawn_only_as_far_as_the_room() {
    let lower = sheet(0.0, 1.5);
    let plate = sheet(1.5, 1.0);
    let notch = block([-2.0, 1.5, 1.0], [4.0, 30.0, 2.0]);
    let upper = solidcraft_kernel::boolean(&plate, &notch, BoolOp::Cut).unwrap().unwrap();
    let start = [-15.0, 0.0, 0.0];
    let s = seam_site(&[&lower, &upper], 0, face_at(&lower, start), start, &[SeamPiece::Line { to: [15.0, 0.0, 0.0] }], 2.9).unwrap();
    assert!((s.room - 1.5).abs() < 1e-6, "room {}", s.room);
    let weld = SeamWeld {
        start: s.start,
        path: s.path,
        normal: s.normal,
        thicknesses: s.sheets.iter().map(|x| x.thickness).collect(),
        width: 2.9,
        look: SeamLook::Band,
        shows: SeamShows::Marks,
        room: s.room,
    };
    let pieces = seam_weld(&weld).unwrap().pieces;
    assert!(pieces.iter().any(|p| p.zone == SpotZone::Edge), "{pieces:?}");
    for p in &pieces {
        let bb = p.body.exact_bounds().unwrap();
        assert!(bb.max.y <= 1.5 + 1e-6 && bb.min.y >= -1.5 - 1e-6, "{:?} {:?}", p.zone, bb);
    }
}

/// An arc of radius 2 drawn on the top is tighter than the edge zone (2.625): refused at the site,
/// as the build refuses it, with the same width that fits.
#[test]
fn a_site_refuses_an_arc_tighter_than_the_seam() {
    let lower = sheet(0.0, 1.5);
    let upper = sheet(1.5, 1.0);
    let tight = SeamPiece::Arc { center: [0.0, 0.0, 2.5], to: [2.0, 0.0, 2.5], turn: Turn::Left };
    let got = site(&[&lower, &upper], 1, [-2.0, 0.0, 2.5], &[tight]);
    let Err(SeamRefusal::ArcTighterThanSeam { piece: 0, fits }) = got else {
        panic!("{got:?}");
    };
    assert!((fits - 4.0 / 1.05).abs() < 1e-9, "{fits}");
}

/// A path whose end runs off the picked face is refused at that joint with the spot's reason.
#[test]
fn a_joint_off_the_face_is_refused_at_that_joint() {
    let lower = sheet(0.0, 1.5);
    let upper = sheet(1.5, 1.0);
    let got = site(&[&lower, &upper], 0, [0.0; 3], &[SeamPiece::Line { to: [30.0, 0.0, 0.0] }]);
    assert_eq!(got, Err(SeamRefusal::AtJoint { joint: 1, why: SpotRefusal::PointOffFace }));
}

// ---- on sheets as found (W24, #23629 for seams) ----

/// The sheet from `z = 1.5` up 1, tilted `deg` about `axis` through `(0, 0, 1.5)`.
fn tilted(axis: [f64; 3], deg: f64) -> Body {
    let b = block([-20.0, -20.0, 1.5], [40.0, 40.0, 1.0]);
    solidcraft_kernel::transform_matrix(&b, affine::rotation([0.0, 0.0, 1.5], axis, deg.to_radians()).unwrap()).unwrap()
}

/// Whether `mark` lies on the outside of `sheet` against its face with unit outward normal `n`:
/// clear of the sheet, and into it once moved 0.01 against `n` (a mark on another face of the
/// sheet moves away from it, or was in it already).
fn on_face_outside(mark: &Body, sheet: &Body, n: [f64; 3]) -> bool {
    let into = |b: &Body| solidcraft_kernel::boolean(b, sheet, solidcraft_kernel::BoolOp::Intersect).unwrap().is_some();
    let moved = solidcraft_kernel::transform_matrix(mark, solidcraft_kernel::affine::translation(n.map(|v| -0.01 * v)).unwrap()).unwrap();
    !into(mark) && into(&moved)
}

/// The seam from x = -10 to 10 drawn on the lower sheet's bottom, as found.
fn as_found(lower: &Body, upper: &Body) -> Result<SeamFound> {
    let path = [SeamPiece::Line { to: [10.0, 0.0, 0.0] }];
    seam_site_as_found(&[lower, upper], 0, face_at(lower, [0.0; 3]), [-10.0, 0.0, 0.0], &path, W)
}

/// As found, a seam under a sheet 0.5 above the picked one builds with a notice naming the gap:
/// the far marks lie on the far sheet's real face (z = 3), the picked ones under the picked face
/// (z = 0); its nugget is the lens centred in the middle of the gap (z = 1.75), reaching half of
/// each sheet's thickness from there (to z = 1 and 2.25), as #23629 centres a spot's ball. Under a
/// sheet pressed 0.5 into it, the overlap is
/// named and the far marks lie on that sheet's real face (z = 2); under one 100 above it, the far
/// marks reach it (z = 101.5). On flush sheets nothing is told and the site and the bodies are the
/// strict site's, along a face's edge too (the edge zone held to the room measured there).
#[test]
fn a_seam_on_sheets_apart_or_pressed_in_builds_as_found_with_the_marks_on_the_real_faces() {
    let lower = sheet(0.0, 1.5);
    let sides = |seam: &Seam, top: f64| {
        assert_eq!(seam.pieces.len(), 6);
        for piece in &seam.pieces {
            check(&piece.body, "marks as found");
            let bb = piece.body.exact_bounds().unwrap();
            match piece.side {
                SpotSide::Lower => assert!(bb.max.z <= 1e-9, "{bb:?}"),
                SpotSide::Upper => assert!((top - 1e-9..=top + 1e-6).contains(&bb.min.z), "{bb:?}"),
                SpotSide::Through => panic!("no nugget"),
            }
        }
    };
    let next = std::sync::atomic::AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(1, usize::from).min(4);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let next = &next;
                let lower = &lower;
                let sides = &sides;
                std::thread::Builder::new()
                    .stack_size(8 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        loop {
                            match next.fetch_add(1, std::sync::atomic::Ordering::Relaxed) {
                                0 => {
                                    let apart = sheet(2.0, 1.0);
                                    let found = as_found(lower, &apart).unwrap();
                                    let [SpotNotice::Gap { sheet: 1, gap }] = found.notices[..] else {
                                        panic!("{:?}", found.notices);
                                    };
                                    assert!((gap - 0.5).abs() < 1e-9, "gap {gap}");
                                    sides(&seam_weld_fitted(&[lower, &apart], &found, W, SeamShows::Marks).unwrap(), 3.0);
                                    let with_nugget =
                                        seam_weld_fitted(&[lower, &apart], &found, W, SeamShows::MarksAndNugget { depth: 0.5 }).unwrap();
                                    let (marks, lens): (Vec<&SpotPiece>, Vec<&SpotPiece>) =
                                        with_nugget.pieces.iter().partition(|p| p.side != SpotSide::Through);
                                    assert_eq!(marks.len(), 6);
                                    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
                                    for piece in &lens {
                                        check(&piece.body, "the nugget across a gap");
                                        let bb = piece.body.exact_bounds().unwrap();
                                        (lo, hi) = (lo.min(bb.min.z), hi.max(bb.max.z));
                                    }
                                    assert!(!lens.is_empty() && (lo - 1.0).abs() < 1e-6 && (hi - 2.25).abs() < 1e-6, "the nugget from {lo} to {hi}");
                                    let alone = seam_weld_fitted(&[lower, &apart], &found, W, SeamShows::Nugget { depth: 0.5 }).unwrap();
                                    assert!(alone.pieces.len() == lens.len() && alone.pieces.iter().all(|p| p.side == SpotSide::Through));
                                }
                                1 => {
                                    let sunk = sheet(1.0, 1.0);
                                    let found = as_found(lower, &sunk).unwrap();
                                    let [SpotNotice::Overlap { sheet: 1, overlap }] = found.notices[..] else {
                                        panic!("{:?}", found.notices);
                                    };
                                    assert!((overlap - 0.5).abs() < 1e-9, "overlap {overlap}");
                                    sides(&seam_weld_fitted(&[lower, &sunk], &found, W, SeamShows::Marks).unwrap(), 2.0);
                                }
                                2 => {
                                    let far = sheet(101.5, 1.0);
                                    let found = as_found(lower, &far).unwrap();
                                    assert!(matches!(found.notices[..], [SpotNotice::Gap { sheet: 1, .. }]), "{:?}", found.notices);
                                    sides(&seam_weld_fitted(&[lower, &far], &found, W, SeamShows::Marks).unwrap(), 102.5);
                                }
                                3 => {
                                    // flush, along the faces' edge at y = 20, 2.55 from it: past the band, inside the edge zone
                                    let upper = sheet(1.5, 1.0);
                                    let y = 20.0 - 2.55;
                                    let path = [SeamPiece::Line { to: [10.0, y, 0.0] }];
                                    let face = face_at(lower, [0.0; 3]);
                                    let flush = seam_site_as_found(&[lower, &upper], 0, face, [-10.0, y, 0.0], &path, W).unwrap();
                                    assert!(flush.notices.is_empty(), "{:?}", flush.notices);
                                    let strict = seam_site(&[lower, &upper], 0, face, [-10.0, y, 0.0], &path, W).unwrap();
                                    assert!((strict.room - 2.55).abs() < 1e-6, "room {}", strict.room);
                                    assert_eq!(flush.site, strict);
                                    let got = seam_weld_fitted(&[lower, &upper], &flush, W, SeamShows::Marks).unwrap();
                                    let want = seam_weld_on(&[lower, &upper], &strict, W, SeamShows::Marks).unwrap();
                                    assert_eq!((got.pieces.len(), want.pieces.len()), (6, 6));
                                    for (a, b) in got.pieces.iter().zip(&want.pieces) {
                                        assert_eq!((a.zone, a.side), (b.zone, b.side));
                                        close(volume(&a.body), volume(&b.body), "flush as found against the strict site");
                                    }
                                }
                                _ => break,
                            }
                        }
                    })
                    .expect("spawn seam as-found worker")
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// As found, a sheet tilted 5° about y, across the path, touching the lower sheet at x = 0: apart
/// by 10 tan 5° at the start and pressed in by as much at the end, both named, and each of its two
/// faces named tilted by 5°. Its marks lie on its tilted top face, outside the sheet: each zone
/// the picked face's zone over cos 5° (the same footprint seen along the line, on a face tilted
/// 5°). Tilted along
/// the path instead (about x), it touches all along and only the tilts are named.
#[test]
fn a_seam_on_a_tilted_sheet_names_the_gap_the_overlap_and_the_tilt() {
    let lower = sheet(0.0, 1.5);
    std::thread::scope(|scope| {
        let h_along = std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn_scoped(scope, || {
                let along = tilted([1.0, 0.0, 0.0], 5.0);
                let found = as_found(&lower, &along).unwrap();
                assert_eq!(found.notices.len(), 2, "{:?}", found.notices);
                assert!(found.notices.iter().all(|n| matches!(n, SpotNotice::Tilted { sheet: 1, .. })), "{:?}", found.notices);
                assert_eq!(seam_weld_fitted(&[&lower, &along], &found, W, SeamShows::Marks).unwrap().pieces.len(), 6);
            })
            .expect("spawn tilted along worker");

        let across = tilted([0.0, 1.0, 0.0], 5.0);
        let found = as_found(&lower, &across).unwrap();
        let off = 10.0 * 5f64.to_radians().det_tan();
        let (mut gaps, mut overlaps, mut tilts) = (0, 0, 0);
        for notice in &found.notices {
            match *notice {
                SpotNotice::Gap { sheet: 1, gap } => {
                    assert!((gap - off).abs() < 1e-9, "gap {gap}");
                    gaps += 1;
                }
                SpotNotice::Overlap { sheet: 1, overlap } => {
                    assert!((overlap - off).abs() < 1e-9, "overlap {overlap}");
                    overlaps += 1;
                }
                SpotNotice::Tilted { sheet: 1, angle, .. } => {
                    assert!((angle - 5f64.to_radians()).abs() < 1e-9, "{angle}");
                    tilts += 1;
                }
                n => panic!("{n:?}"),
            }
        }
        assert_eq!((gaps, overlaps, tilts), (1, 1, 2), "{:?}", found.notices);
        let seam = seam_weld_fitted(&[&lower, &across], &found, W, SeamShows::Marks).unwrap();
        assert_eq!(seam.pieces.len(), 6);
        for zone in [SpotZone::Core, SpotZone::Band, SpotZone::Edge] {
            let of = |side| seam.pieces.iter().find(|p| p.zone == zone && p.side == side).expect("a zone on each side");
            let (up, down) = (of(SpotSide::Upper), of(SpotSide::Lower));
            check(&up.body, "a zone on the tilted face");
            close(volume(&up.body), volume(&down.body) / 5f64.to_radians().det_cos(), "a zone on the tilted face");
            assert!(
                on_face_outside(&up.body, &across, [5f64.to_radians().det_sin(), 0.0, 5f64.to_radians().det_cos()]),
                "{zone:?} not on the top face"
            );
            assert!(on_face_outside(&down.body, &lower, [0.0, 0.0, -1.0]), "{zone:?} not on the picked face");
        }
        h_along.join().unwrap();
    });
}

/// As found, a semicircle of radius 10 from (0, -10) round through (10, 0) to (0, 10), under the
/// sheet tilted 5° about y: the sheets touch at both its ends (x = 0) and are pressed 10 tan 5°
/// together at its middle, read there (#24180 review); each tilted face is named too.
#[test]
fn a_seam_arc_reads_the_gap_at_its_middle() {
    let lower = sheet(0.0, 1.5);
    let across = tilted([0.0, 1.0, 0.0], 5.0);
    let path = [SeamPiece::Arc { center: [0.0; 3], to: [0.0, 10.0, 0.0], turn: Turn::Left }];
    let found = seam_site_as_found(&[&lower, &across], 0, face_at(&lower, [0.0; 3]), [0.0, -10.0, 0.0], &path, W).unwrap();
    let overlap = found.notices.iter().find_map(|n| match *n {
        SpotNotice::Overlap { sheet: 1, overlap } => Some(overlap),
        _ => None,
    });
    let want = 10.0 * 5f64.to_radians().det_tan();
    assert!(overlap.is_some_and(|o| (o - want).abs() < 1e-9), "{:?}", found.notices);
    assert_eq!(found.notices.iter().filter(|n| matches!(n, SpotNotice::Tilted { sheet: 1, .. })).count(), 2, "{:?}", found.notices);
    assert_eq!(seam_weld_fitted(&[&lower, &across], &found, W, SeamShows::Marks).unwrap().pieces.len(), 6);
}

// ---- on curved sheets (T343) ----

/// A cylinder-shell sector about Z between radii `ri` and `ro`, `z` from -15 to 15, from angle 0
/// to `angle`.
fn shell(ri: f64, ro: f64, angle: f64) -> Body {
    let l = |a: [f64; 3], b: [f64; 3]| profiles::ProfileCurve::Line { start: a, end: b };
    let p = [
        l([ri, 0.0, -15.0], [ro, 0.0, -15.0]),
        l([ro, 0.0, -15.0], [ro, 0.0, 15.0]),
        l([ro, 0.0, 15.0], [ri, 0.0, 15.0]),
        l([ri, 0.0, 15.0], [ri, 0.0, -15.0]),
    ];
    profiles::revolve_curves(&p, [0.0; 3], [0.0, 0.0, 1.0], angle, true, None).unwrap()
}

/// The point at radius `r`, azimuth `phi`, height `z`.
fn at(r: f64, phi: f64, z: f64) -> [f64; 3] {
    [r * phi.det_cos(), r * phi.det_sin(), z]
}

/// The two shells lapped (lower 50 to 51.5, upper 51.5 to 52.5, a radian round), and the site of a
/// seam of width `w` picked on the upper one's outside at azimuth `phi` from `z0` along `path`.
fn on_shells(angle: f64, phi: f64, z0: f64, path: &[SeamPiece], w: f64) -> (Body, Body, Result<SeamSite>) {
    let (lower, upper) = (shell(50.0, 51.5, angle), shell(51.5, 52.5, angle));
    let start = at(52.5, phi, z0);
    let out = at(1.0, phi, 0.0);
    let hits = upper.face_hits_by_ray(add(start, scale(out, 5.0)), scale(out, -1.0)).unwrap();
    let site = seam_site_curved(&[&lower, &upper], 1, hits[0].face, start, path, w);
    (lower, upper, site)
}

/// `∫ f` over `[-π/2, π/2]` by Simpson's rule.
fn simpson(f: impl Fn(f64) -> f64) -> f64 {
    let n = 4000;
    let step = PI / n as f64;
    (0..=n)
        .map(|i| {
            let k = if i == 0 || i == n {
                1.0
            } else if i % 2 == 1 {
                4.0
            } else {
                2.0
            };
            k * f(-FRAC_PI_2 + i as f64 * step)
        })
        .sum::<f64>()
        * step
        / 3.0
}

/// The part between the cylinders of radii `a < b` within `r` of a line `length` long along Z on
/// their near side, seen square to it (a strip with a half disc at each end): at `y` across, the
/// cylinders lie `√(b² - y²) - √(a² - y²)` apart along the line of sight.
fn shell_strip(a: f64, b: f64, r: f64, length: f64) -> f64 {
    let g = |y: f64| (b * b - y * y).sqrt() - (a * a - y * y).sqrt();
    simpson(|t| g(r * t.det_sin()) * (length * r * t.det_cos() + 2.0 * r * r * t.det_cos() * t.det_cos()))
}

/// T343: a seam 20 mm along the axis of two lapped cylinder shells: the line is the picked face's
/// inward normal, the path is on the faying face, and each mark zone on both outer faces is the
/// shell of the marks' thickness within its radius of the path, seen along the line.
#[test]
fn a_seam_along_a_tube_s_axis_has_each_zone_its_closed_form() {
    let phi = 0.5;
    let (lower, upper) = (shell(50.0, 51.5, 1.0), shell(51.5, 52.5, 1.0));
    let start = at(52.5, phi, -10.0);
    let out = at(1.0, phi, 0.0);
    let face = upper.face_hits_by_ray(add(start, scale(out, 5.0)), scale(out, -1.0)).unwrap()[0].face;
    let (site, off) = std::thread::scope(|scope| {
        let h_off = std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn_scoped(scope, || seam_site_curved(&[&lower, &upper], 1, face, start, &[SeamPiece::Line { to: at(62.5, phi, 10.0) }], W))
            .expect("spawn off-face worker");
        let site = seam_site_curved(&[&lower, &upper], 1, face, start, &[SeamPiece::Line { to: at(52.5, phi, 10.0) }], W).unwrap();
        (site, h_off.join().unwrap())
    });
    assert!(site.normal.iter().zip(at(1.0, phi, 0.0)).all(|(a, b)| (a + b).abs() < 1e-9), "{site:?}");
    assert!(site.start.iter().zip(at(51.5, phi, -10.0)).all(|(a, b)| (a - b).abs() < 1e-9), "{site:?}");
    assert_eq!(site.room, f64::INFINITY);
    // an end picked 10 mm off the picked face is refused, not seen along the line onto it
    assert!(matches!(off, Err(SeamRefusal::AtJoint { joint: 1, why: SpotRefusal::PointOffFace })), "{off:?}");
    let (got, nugget) = std::thread::scope(|scope| {
        let h_nugget = std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn_scoped(scope, || seam_weld_on(&[&lower, &upper], &site, W, SeamShows::MarksAndNugget { depth: 0.5 }))
            .expect("spawn nugget worker");
        let got = seam_weld_on(&[&lower, &upper], &site, W, SeamShows::Marks).unwrap();
        (got, h_nugget.join().unwrap())
    });
    // the nugget is not built on curved sheets yet
    assert!(matches!(nugget, Err(SeamRefusal::NotBuiltOnCurved(_))), "{nugget:?}");
    assert_eq!(got.pieces.len(), 6);
    let workers = std::thread::available_parallelism().map_or(1, usize::from).min(got.pieces.len());
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let next = &next;
                let pieces = &got.pieces;
                std::thread::Builder::new()
                    .stack_size(8 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(piece) = pieces.get(idx) else { break };
                            // the picked sheet's outer face (`Lower`) is the upper shell's outside
                            let (a, b) = match piece.side {
                                SpotSide::Lower => (52.5, 52.5 + H),
                                SpotSide::Upper => (50.0 - H, 50.0),
                                SpotSide::Through => panic!("no nugget in this look"),
                            };
                            let z = [SpotZone::Core, SpotZone::Band, SpotZone::Edge].iter().position(|&z| z == piece.zone).unwrap();
                            let radii = [0.0, R[0], R[1], R[2]];
                            let want = shell_strip(a, b, radii[z + 1], 20.0) - if z == 0 { 0.0 } else { shell_strip(a, b, radii[z], 20.0) };
                            close(volume(&piece.body), want, &format!("{:?} {:?}", piece.side, piece.zone));
                            check(&piece.body, "tube seam zone");
                        }
                    })
                    .expect("spawn tube seam check worker")
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// T343: a seam ending near the shells' end (z = 15): its band past the edge is refused; with the
/// band on the face but the edge zone past it, the edge zone is not drawn.
#[test]
fn a_seam_near_a_tube_s_end_is_refused_or_drawn_without_its_edge_zone() {
    let phi = 0.5;
    let (lower, upper) = (shell(50.0, 51.5, 1.0), shell(51.5, 52.5, 1.0));
    let start = at(52.5, phi, -10.0);
    let out = at(1.0, phi, 0.0);
    let face = upper.face_hits_by_ray(add(start, scale(out, 5.0)), scale(out, -1.0)).unwrap()[0].face;
    let (past, site) = std::thread::scope(|scope| {
        let h_past = std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn_scoped(scope, || seam_site_curved(&[&lower, &upper], 1, face, start, &[SeamPiece::Line { to: at(52.5, phi, 12.6) }], W))
            .expect("spawn past-end worker");
        let site = seam_site_curved(&[&lower, &upper], 1, face, start, &[SeamPiece::Line { to: at(52.5, phi, 12.45) }], W);
        (h_past.join().unwrap(), site)
    });
    assert!(matches!(past, Err(SeamRefusal::EdgeInsideSeam { .. })), "{past:?}");
    let site = site.unwrap();
    assert_eq!(site.room, R[1]);
    let got = seam_weld_on(&[&lower, &upper], &site, W, SeamShows::Marks).unwrap();
    assert_eq!(got.pieces.len(), 4, "{:?}", got.pieces.iter().map(|p| (p.side, p.zone)).collect::<Vec<_>>());
}

/// T343: an upper sheet whose inside is a cone touches the lower shell at the seam's start
/// (z = -10) and lifts 0.01 per mm along it: 0.2 apart at the end, refused there.
#[test]
fn a_seam_whose_sheets_part_along_it_is_refused() {
    let l = |a: [f64; 3], b: [f64; 3]| profiles::ProfileCurve::Line { start: a, end: b };
    let inside = |z: f64| 51.5 + 0.01 * (z + 10.0);
    let p = [
        l([inside(-15.0), 0.0, -15.0], [52.5, 0.0, -15.0]),
        l([52.5, 0.0, -15.0], [52.5, 0.0, 15.0]),
        l([52.5, 0.0, 15.0], [inside(15.0), 0.0, 15.0]),
        l([inside(15.0), 0.0, 15.0], [inside(-15.0), 0.0, -15.0]),
    ];
    let upper = profiles::revolve_curves(&p, [0.0; 3], [0.0, 0.0, 1.0], 1.0, true, None).unwrap();
    let lower = shell(50.0, 51.5, 1.0);
    let (phi, start) = (0.5, at(52.5, 0.5, -10.0));
    let out = at(1.0, phi, 0.0);
    let face = upper.face_hits_by_ray(add(start, scale(out, 5.0)), scale(out, -1.0)).unwrap()[0].face;
    let got = seam_site_curved(&[&lower, &upper], 1, face, start, &[SeamPiece::Line { to: at(52.5, phi, 10.0) }], W);
    assert!(matches!(got, Err(SeamRefusal::AtJoint { joint: 1, why: SpotRefusal::SheetsApart { gap, .. } }) if (gap - 0.2).abs() < 1e-6), "{got:?}");
}

/// T343: a seam round two radians of the tube turns past a quarter turn from its start's line:
/// refused, to be split where the sheet curves away.
#[test]
fn a_seam_round_most_of_a_tube_is_refused() {
    let (_, _, got) = on_shells(2.5, 0.2, 0.0, &[SeamPiece::Line { to: at(52.5, 2.2, 0.0) }], W);
    assert!(matches!(got, Err(SeamRefusal::FaceNotSingleValued { .. })), "{got:?}");
}

/// W24 on curved sheets: lapped shells touching take a seam as found as [`seam_site_curved`]
/// takes it, with nothing to tell; shells 0.5 apart (the upper from 52 to 53) are refused with the
/// gap measured and the fix, as curved sheets as found come later (#24180 review).
#[test]
fn a_seam_as_found_on_curved_sheets_builds_where_they_touch_and_names_the_gap_where_not() {
    let path = [SeamPiece::Line { to: at(52.5, 0.5, 5.0) }];
    let (lower, upper) = (shell(50.0, 51.5, 1.0), shell(51.5, 52.5, 1.0));
    let out = at(1.0, 0.5, 0.0);
    let face = |b: &Body, r: f64| b.face_hits_by_ray(add(at(r, 0.5, 0.0), scale(out, 5.0)), scale(out, -1.0)).unwrap()[0].face;
    let upper_face = face(&upper, 52.5);
    let (strict, found, got) = std::thread::scope(|scope| {
        let h_strict = std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn_scoped(scope, || seam_site_curved(&[&lower, &upper], 1, upper_face, at(52.5, 0.5, -5.0), &path, W))
            .expect("spawn strict curved seam worker");
        let h_apart = std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn_scoped(scope, || {
                let apart = shell(52.0, 53.0, 1.0);
                let apart_path = [SeamPiece::Line { to: at(53.0, 0.5, 5.0) }];
                seam_site_as_found(&[&lower, &apart], 1, face(&apart, 53.0), at(53.0, 0.5, -5.0), &apart_path, W)
            })
            .expect("spawn apart curved seam worker");
        let found = seam_site_as_found(&[&lower, &upper], 1, upper_face, at(52.5, 0.5, -5.0), &path, W).unwrap();
        assert!(!seam_weld_fitted(&[&lower, &upper], &found, W, SeamShows::Marks).unwrap().pieces.is_empty());
        (h_strict.join().unwrap(), found, h_apart.join().unwrap())
    });
    assert!(found.notices.is_empty(), "{:?}", found.notices);
    assert_eq!(found.site, strict.unwrap());
    let Err(SeamRefusal::AtJoint { joint: 0, why: SpotRefusal::CurvedApart { sheet: 0, gap } }) = got else {
        panic!("{got:?}");
    };
    assert!((gap - 0.5).abs() < 1e-6, "gap {gap}");
    assert!(SpotRefusal::CurvedApart { sheet: 0, gap }.to_string().contains("close the gap"));
}
