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

/// A second length of the same seam, a quarter turned and 30 along, is the first moved: every zone's
/// closed-form area by its height, its box round its own path (y from 30 to 50, the edge zone past it).
#[test]
fn a_second_length_of_a_seam_is_the_first_moved() {
    let alone = seam_weld(&band(vec![to(0.0, 20.0)])).unwrap();
    let _repeats = weld_repeat::Repeats::start();
    seam_weld(&band(vec![to(20.0, 0.0)])).unwrap();
    let got = seam_weld(&SeamWeld { start: [0.0, 30.0, 0.0], ..band(vec![to(0.0, 50.0)]) }).unwrap();
    zones_are(&got, |r| smooth(r, 20.0), "a second length");
    for piece in got.pieces.iter().filter(|p| p.zone == SpotZone::Edge) {
        assert_eq!(piece.body.face_count(), alone.pieces[2].body.face_count(), "{:?}", piece.side);
        let bb = piece.body.exact_bounds().unwrap();
        let off = [bb.min.x + R[2], bb.max.x - R[2], bb.min.y - 30.0 + R[2], bb.max.y - 50.0 - R[2]];
        assert!(off.iter().all(|d| d.abs() < 1e-6), "{bb:?}");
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

/// The area of `n` discs of radius `r` in a row, `d` apart: each past the first adds itself less the lens it
/// shares with the one before (what two farther apart share, the one between them holds).
fn row_area(r: f64, n: usize, d: f64) -> f64 {
    let shared = if d < 2.0 * r { 2.0 * r * r * (d / (2.0 * r)).det_acos() - d / 2.0 * (4.0 * r * r - d * d).sqrt() } else { 0.0 };
    n as f64 * PI * r * r - (n - 1) as f64 * shared
}

/// Every mark of a row of `n` spots `d` apart, its zones of `radii`, on flat sheets.
fn row_is(got: &Seam, radii: [f64; 3], n: usize, d: f64, what: &str) {
    let areas = radii.map(|r| row_area(r, n, d));
    assert_eq!(got.pieces.len(), 6, "{what}");
    for piece in &got.pieces {
        let z = [SpotZone::Core, SpotZone::Band, SpotZone::Edge].iter().position(|&z| z == piece.zone).unwrap();
        close(volume(&piece.body), (areas[z] - if z == 0 { 0.0 } else { areas[z - 1] }) * H, &format!("{what}: {:?} {:?}", piece.side, piece.zone));
        check(&piece.body, what);
    }
}

/// w872: three spots whose cores (2.75 wide), bands (5) or edge zones (5.25) would only touch: that zone is
/// drawn 0.01 apart, its radius half of pitch less 0.01, the others as they are. The nugget is as wide as the
/// band: at 5 apart three whole lenses of half width 2.495.
#[test]
fn spots_that_just_touch_are_drawn_a_hair_apart_w872() {
    for (zone, pitch) in [(0, 2.75), (1, 5.0), (2, 5.25)] {
        let row = seam(vec![to(2.0 * pitch, 0.0)], SeamLook::Spots { pitch });
        let mut radii = R;
        radii[zone] = (pitch - 0.01) / 2.0;
        row_is(&seam_weld(&row).unwrap(), radii, 3, pitch, &format!("touching at {pitch}"));
    }
    let row = SeamWeld { shows: SeamShows::Nugget { depth: 0.5 }, ..seam(vec![to(10.0, 0.0)], SeamLook::Spots { pitch: 5.0 }) };
    let got = seam_weld(&row).unwrap();
    let cap = |h: f64| {
        let r = (2.495 * 2.495 + h * h) / (2.0 * h);
        PI * h * h * (3.0 * r - h) / 3.0
    };
    assert_eq!(got.pieces.len(), 1);
    close(volume(&got.pieces[0].body), 3.0 * (cap(0.75) + cap(0.5)), "three nuggets");
    check(&got.pieces[0].body, "three nuggets");
}

/// w872: AWS C1.1M/C1.1:2012 Table 3 by the thinnest sheet: 1.5 is nearest 1.57, 7 welds per inch, 25.4 / 7; 3.18 has
/// 4.5; 5 and 0.1 are not in the table.
#[test]
fn a_row_s_pitch_is_proposed_by_the_thinnest_sheet_w872() {
    assert_eq!(proposed_seam_pitch(&[3.0, 1.5]), Some(25.4 / 7.0));
    assert_eq!(proposed_seam_pitch(&[3.18, 6.0]), Some(25.4 / 4.5));
    assert_eq!([proposed_seam_pitch(&[5.0, 6.0]), proposed_seam_pitch(&[0.1, 1.0]), proposed_seam_pitch(&[])], [None; 3]);
}

/// w872: round a square of 10 (40 in all) a pitch of 6 goes 6.67 times: 7 spots, 40 / 7 = 5.714 along the
/// path apart, the start's not laid twice. An open path keeps its pitch: 0, 6, 12 and 18 of 20.
#[test]
fn a_row_round_a_closed_path_closes_w872() {
    let tol = profiles::zone_tolerance().unwrap();
    let spots = |path: &[SeamPiece]| stations(&lay([0.0; 3], path, [0.0, 0.0, 1.0], tol).unwrap(), 6.0, tol).unwrap();
    let round = spots(&[to(10.0, 0.0), to(10.0, 10.0), to(0.0, 10.0), to(0.0, 0.0)]);
    assert_eq!(round.len(), 7, "{round:?}");
    assert!((round[1][0] - 40.0 / 7.0).abs() < 1e-9 && (round[6][1] - 40.0 / 7.0).abs() < 1e-9, "{round:?}");
    let open = spots(&[to(20.0, 0.0)]);
    assert_eq!(open.len(), 4);
    assert!((open[3][0] - 18.0).abs() < 1e-9, "{open:?}");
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

/// w872: a row of spots on sheets 0.5 apart, along the 20 of [`as_found`]'s path: at 6 four spots clear of
/// each other, at 3 seven overlapping ones, at 5 five whose bands would touch (drawn 4.99 wide). The faces
/// are flat, so each zone is its discs by the marks' thickness; the nugget at 6 is four lenses.
#[test]
fn a_row_of_spots_lies_on_sheets_apart_w872() {
    let (lower, apart) = (sheet(0.0, 1.5), sheet(2.0, 1.0));
    let found = as_found(&lower, &apart).unwrap();
    assert!(!found.notices.is_empty());
    for (pitch, n, band) in [(6.0, 4, R[1]), (3.0, 7, R[1]), (5.0, 5, 2.495)] {
        let look = SeamLook::Spots { pitch };
        let got = seam_laid_fitted(&[&lower, &apart], &found, W, look, SeamShows::Marks).unwrap();
        row_is(&got, [R[0], band, R[2]], n, pitch, &format!("apart, {pitch}"));
    }
    let look = SeamLook::Spots { pitch: 6.0 };
    let got = seam_laid_fitted(&[&lower, &apart], &found, W, look, SeamShows::Nugget { depth: 0.5 }).unwrap();
    assert_eq!(got.pieces.len(), 1);
    close(volume(&got.pieces[0].body), 4.0 * nugget_volume(0.0, [0.75, 0.5]), "four nuggets in the gap");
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
            .spawn_scoped(scope, || seam_weld_on(&[&lower, &upper], &site, W, SeamShows::MarksAndNugget { depth: 0.5 }).unwrap())
            .expect("spawn nugget worker");
        let got = seam_weld_on(&[&lower, &upper], &site, W, SeamShows::Marks).unwrap();
        (got, h_nugget.join().unwrap())
    });
    // the nugget (w692): the flat one's lens, its rims on the faying face, which falls 0.0607 away 2.5
    // across (51.5 - root(51.5² - 2.5²)): 0.5607 high into the picked sheet, 0.6893 into the other
    assert_eq!(nugget.pieces.len(), 7);
    let sag = 51.5 - (51.5_f64 * 51.5 - 2.5 * 2.5).sqrt();
    close(volume(&nugget.pieces[6].body), nugget_volume(20.0, [0.5 + sag, 0.75 - sag]), "nugget along a tube");
    check(&nugget.pieces[6].body, "nugget along a tube");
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

/// B25-13: a face tells by its cylinder and its edges that it takes a straight seam's column: along the
/// shells of [`on_shells`], ending 2.7 from their end (z = 15) with an edge zone of 2.625, and not 2.6
/// from it; not at 0.9 radian round, past an eighth of a turn. A second length of the same seam, 5 along
/// and 0.2 round, is the first moved, each zone its closed form there.
#[test]
fn a_round_face_tells_that_it_takes_a_seam_and_its_lengths_are_one() {
    let tol = profiles::zone_tolerance().unwrap();
    let (lower, upper) = (shell(50.0, 51.5, 2.0), shell(51.5, 52.5, 2.0));
    let clear = |phi: f64, to: [f64; 3]| {
        let start = at(52.5, phi, -10.0);
        let u = at(-1.0, phi, 0.0);
        let on = sub(to, scale(u, dot(sub(to, start), u)));
        let laid = lay(start, &[SeamPiece::Line { to: on }], u, tol).unwrap();
        let strips = strips(&laid, u, 50.0).unwrap().unwrap();
        let hits = upper.face_hits_by_ray(add(start, scale(u, -5.0)), u).unwrap();
        clear_by_surface(&upper, hits[0].face, &laid, &strips, u, [R[2], 50.0], tol).unwrap()
    };
    assert!(clear(0.9, at(52.5, 0.9, 12.3)));
    assert!(!clear(0.9, at(52.5, 0.9, 12.4)));
    assert!(!clear(0.9, at(52.5, 1.8, -10.0)));

    let both: &[&Body] = &[&lower, &upper];
    let _repeats = weld_repeat::Repeats::start();
    for (phi, z) in [(0.8, -10.0), (1.0, -5.0)] {
        let hits = upper.face_hits_by_ray(at(60.0, phi, z), at(-1.0, phi, 0.0)).unwrap();
        let site = seam_site_curved(both, 1, hits[0].face, at(52.5, phi, z), &[SeamPiece::Line { to: at(52.5, phi, z + 8.0) }], W).unwrap();
        let got = seam_weld_on(both, &site, W, SeamShows::Marks).unwrap();
        assert_eq!(got.pieces.len(), 6);
        for piece in &got.pieces {
            let (a, b) = if piece.side == SpotSide::Lower { (52.5, 52.5 + H) } else { (50.0 - H, 50.0) };
            let zone = [SpotZone::Core, SpotZone::Band, SpotZone::Edge].iter().position(|&z| z == piece.zone).unwrap();
            let want = shell_strip(a, b, R[zone], 8.0) - if zone == 0 { 0.0 } else { shell_strip(a, b, R[zone - 1], 8.0) };
            close(volume(&piece.body), want, &format!("{:?} {:?} at {phi}", piece.side, piece.zone));
            let there = piece.body.exact_bounds().unwrap();
            assert!((there.min.z - (z - R[zone])).abs() < 1e-4 && (there.max.z - (z + 8.0 + R[zone])).abs() < 1e-4, "{there:?}");
        }
    }
}

/// W542: a column 5 wide along 8 mm on a tube of radius 52.5, reaching to the tube's axis (the model's
/// Z axis) and as far out, builds at any angle round it, seen inwards or outwards: a strip 8 x 5 with a
/// half disc of radius 2.5 at each end, 59.635 mm2, 105 long: 6261.67 mm3.
#[test]
fn a_column_that_ends_on_a_tube_s_axis_builds_all_round_it_w542() {
    let tol = profiles::zone_tolerance().unwrap();
    for k in 0..12 {
        let phi = 0.3 + 0.5 * f64::from(k);
        for side in [-1.0, 1.0] {
            let u = at(side, phi, 0.0);
            let laid = lay(at(52.5, phi, -10.0), &[SeamPiece::Line { to: at(52.5, phi, -2.0) }], u, tol).unwrap();
            let quarter = affine::rotation([0.0; 3], u, FRAC_PI_2).unwrap();
            let made = column(&laid, u, &quarter, R[1], 52.5).unwrap_or_else(|e| panic!("at {phi}, {side}: {e}"));
            close(volume(&made), (8.0 * 5.0 + PI * 6.25) * 105.0, &format!("at {phi}, {side}"));
        }
    }
}

/// w692: the nugget of a seam round the shells, 0.2 radian on the picked face: its lens turned about the
/// tube's axis, 0.5 out into the picked sheet and 0.75 in, each side's segment by the way its centroid
/// goes, and the two half lenses at its ends. Seen along the start's line the path is 52.5 sin 0.2 =
/// 10.4301 across, so on the faying face (51.5) it turns asin(10.4301 / 51.5) = 0.20393. A run askew to
/// the axis has its marks and no nugget, and the panel does not offer it one.
#[test]
fn a_seam_round_a_tube_has_its_nugget_and_one_askew_does_not_w692() {
    let shows = SeamShows::Nugget { depth: 0.5 };
    let to = SeamPiece::Line { to: at(52.5, 0.5, 0.0) };
    let (lower, upper, site) = on_shells(1.0, 0.3, 0.0, &[to], W);
    let both: &[&Body] = &[&lower, &upper];
    let site = site.unwrap();
    let got = seam_weld_on(both, &site, W, shows).unwrap();
    assert_eq!(got.pieces.len(), 1);
    let side = |h: f64, way: f64| {
        let r = (R[1] * R[1] + h * h) / (2.0 * h);
        let area = r * r * ((r - h) / r).det_acos() - (r - h) * R[1];
        let centroid = (2.0 * R[1]).det_powi(3) / (12.0 * area) - (r - h);
        area * (51.5 + way * centroid)
    };
    let angle = (52.5 * 0.2_f64.det_sin() / 51.5).det_asin();
    let want = angle * (side(0.5, 1.0) + side(0.75, -1.0)) + nugget_volume(0.0, [0.5, 0.75]);
    close(volume(&got.pieces[0].body), want, "nugget round a tube");
    check(&got.pieces[0].body, "nugget round a tube");
    assert!(nugget_builds(both, &site.sheets, site.start, site.normal, &[to]));

    let to = SeamPiece::Line { to: at(52.5, 0.5, 8.0) };
    let (_, _, site) = on_shells(1.0, 0.3, 0.0, &[to], W);
    let site = site.unwrap();
    assert_eq!(seam_weld_on(both, &site, W, SeamShows::Marks).unwrap().pieces.len(), 6);
    assert!(matches!(seam_weld_on(both, &site, W, shows), Err(SeamRefusal::NotBuiltOnCurved(_))));
    assert!(!nugget_builds(both, &site.sheets, site.start, site.normal, &[to]));
}

/// w872: rows on the shells. Along their axis, 20 long, four spots at 6: each zone four discs seen on the
/// round face, a strip of no length each, and the nugget four lenses, their rims sunk as the band's. At 5
/// the five bands would touch: each drawn 4.99 wide. Round them the path is seen 10.43 long: two spots at 6,
/// two whole lenses.
#[test]
fn a_row_of_spots_lies_on_round_sheets_w872() {
    let phi = 0.5;
    let (lower, upper, site) = on_shells(1.0, phi, -10.0, &[SeamPiece::Line { to: at(52.5, phi, 10.0) }], W);
    let both: &[&Body] = &[&lower, &upper];
    let site = site.unwrap();
    for (pitch, n, band) in [(6.0, 4.0, R[1]), (5.0, 5.0, 2.495)] {
        let got = seam_laid_on(both, &site, W, SeamLook::Spots { pitch }, SeamShows::Marks).unwrap();
        assert_eq!(got.pieces.len(), 6);
        // (at 5 the edge zones, 5.25 wide, overlap: no closed form here)
        for piece in got.pieces.iter().filter(|p| p.zone != SpotZone::Edge || pitch > 5.25) {
            let (a, b) = if piece.side == SpotSide::Lower { (52.5, 52.5 + H) } else { (50.0 - H, 50.0) };
            let disc = |r: f64| shell_strip(a, b, r, 0.0);
            let want = match piece.zone {
                SpotZone::Core => disc(R[0]),
                SpotZone::Band => disc(band) - disc(R[0]),
                _ => disc(R[2]) - disc(band),
            };
            close(volume(&piece.body), n * want, &format!("{pitch}: {:?} {:?}", piece.side, piece.zone));
            check(&piece.body, "a row along a tube");
        }
    }
    let nugget = SeamShows::Nugget { depth: 0.5 };
    let look = SeamLook::Spots { pitch: 6.0 };
    let got = seam_laid_on(both, &site, W, look, nugget).unwrap();
    let sag = 51.5 - (51.5_f64 * 51.5 - 2.5 * 2.5).sqrt();
    close(volume(&got.pieces[0].body), 4.0 * nugget_volume(0.0, [0.5 + sag, 0.75 - sag]), "nuggets along a tube");

    let (lower, upper, site) = on_shells(1.0, 0.3, 0.0, &[SeamPiece::Line { to: at(52.5, 0.5, 0.0) }], W);
    let got = seam_laid_on(&[&lower, &upper], &site.unwrap(), W, look, nugget).unwrap();
    close(volume(&got.pieces[0].body), 2.0 * nugget_volume(0.0, [0.5, 0.75]), "nuggets round a tube");
    check(&got.pieces[0].body, "nuggets round a tube");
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
/// (z = -10) and lifts 0.01 per mm along it: 0.2 apart at the end, refused there; as found (B25-6)
/// it builds and tells those 0.2, the most it stands off.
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
    let found = seam_site_as_found(&[&lower, &upper], 1, face, start, &[SeamPiece::Line { to: at(52.5, phi, 10.0) }], W).unwrap();
    assert!(matches!(found.notices[..], [SpotNotice::Gap { sheet: 0, gap }] if (gap - 0.2).abs() < 1e-6), "{:?}", found.notices);
}

/// T343: a seam round two radians of the tube turns past a quarter turn from its start's line:
/// refused, to be split where the sheet curves away.
#[test]
fn a_seam_round_most_of_a_tube_is_refused() {
    let (_, _, got) = on_shells(2.5, 0.2, 0.0, &[SeamPiece::Line { to: at(52.5, 2.2, 0.0) }], W);
    assert!(matches!(got, Err(SeamRefusal::FaceNotSingleValued { .. })), "{got:?}");
}

/// W24 on curved sheets: lapped shells touching take a seam as found as [`seam_site_curved`]
/// takes it, with nothing to tell; shells 0.5 apart (the upper from 52 to 53) build too (B25-6) and
/// tell the gap, each mark zone the shell of the marks' thickness on the outer face where it is. A
/// seam 0.7 radian round them tells the same 0.5, not the 0.67 the shells are apart at its end along
/// the start's line. The nugget lies in the middle of the gap.
#[test]
fn a_seam_as_found_on_curved_sheets_builds_where_they_touch_and_names_the_gap_where_not() {
    let path = [SeamPiece::Line { to: at(52.5, 0.5, 5.0) }];
    let (lower, upper) = (shell(50.0, 51.5, 1.0), shell(51.5, 52.5, 1.0));
    let out = at(1.0, 0.5, 0.0);
    let face = |b: &Body, r: f64| b.face_hits_by_ray(add(at(r, 0.5, 0.0), scale(out, 5.0)), scale(out, -1.0)).unwrap()[0].face;
    let upper_face = face(&upper, 52.5);
    let (strict, found, (apart, apart_found)) = std::thread::scope(|scope| {
        let h_strict = std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn_scoped(scope, || seam_site_curved(&[&lower, &upper], 1, upper_face, at(52.5, 0.5, -5.0), &path, W))
            .expect("spawn strict curved seam worker");
        let h_apart = std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn_scoped(scope, || {
                let apart = shell(52.0, 53.0, 1.0);
                let apart_path = [SeamPiece::Line { to: at(53.0, 0.5, 5.0) }];
                let apart_found = seam_site_as_found(&[&lower, &apart], 1, face(&apart, 53.0), at(53.0, 0.5, -5.0), &apart_path, W).unwrap();
                (apart, apart_found)
            })
            .expect("spawn apart curved seam worker");
        let found = seam_site_as_found(&[&lower, &upper], 1, upper_face, at(52.5, 0.5, -5.0), &path, W).unwrap();
        assert!(!seam_weld_fitted(&[&lower, &upper], &found, W, SeamShows::Marks).unwrap().pieces.is_empty());
        (h_strict.join().unwrap(), found, h_apart.join().unwrap())
    });
    assert!(found.notices.is_empty(), "{:?}", found.notices);
    assert_eq!(found.site, strict.unwrap());

    let both: &[&Body] = &[&lower, &apart];
    let told = |found: &SeamFound| {
        assert!(matches!(found.notices[..], [SpotNotice::Gap { sheet: 0, gap }] if (gap - 0.5).abs() < 1e-6), "{:?}", found.notices);
    };
    told(&apart_found);
    let found = apart_found;
    let got = seam_weld_fitted(both, &found, W, SeamShows::Marks).unwrap();
    assert_eq!(got.pieces.len(), 6);
    for piece in &got.pieces {
        let (a, b) = if piece.side == SpotSide::Lower { (53.0, 53.0 + H) } else { (50.0 - H, 50.0) };
        let z = [SpotZone::Core, SpotZone::Band, SpotZone::Edge].iter().position(|&z| z == piece.zone).unwrap();
        let want = shell_strip(a, b, R[z], 10.0) - if z == 0 { 0.0 } else { shell_strip(a, b, R[z - 1], 10.0) };
        close(volume(&piece.body), want, &format!("{:?} {:?} as found", piece.side, piece.zone));
        check(&piece.body, "tube seam zone as found");
    }
    // about radius 51.75, half way between 52 and 51.5
    let got = seam_weld_fitted(both, &found, W, SeamShows::MarksAndNugget { depth: 0.5 }).unwrap();
    assert_eq!(got.pieces.len(), 7);
    let sag = 51.75 - (51.75_f64 * 51.75 - 2.5 * 2.5).sqrt();
    close(volume(&got.pieces[6].body), nugget_volume(10.0, [0.5 + sag, 0.75 - sag]), "nugget as found");
    let round = [SeamPiece::Line { to: at(53.0, 0.85, 0.0) }];
    told(&seam_site_as_found(both, 1, face(&apart, 53.0), at(53.0, 0.15, 0.0), &round, W).unwrap());
}
