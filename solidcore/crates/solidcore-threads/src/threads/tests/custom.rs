//! Custom threads (`crate::threads::custom`) through the catalogue: each profile's basic groove at a size no
//! standard lists, against its standard's construction worked by hand; a custom thread at a listed size against
//! its family's thread; the canonical spelling and how a designation reads back; what a custom thread has (no
//! classes, one tap drill, no taper, the user's standing); and the refusals, each with its reason.

use super::common::failure;

use crate::math::det;
use crate::threads::catalogue::{
    self, Class, Family, FamilyThread, Group, Item, Pitch, Standing, TapDrillFrom, Thread, Unit,
};
use crate::threads::custom::{self, Profile};
use crate::threads::{metric, unified, Side, ThreadFailure};

/// Whether two numbers agree within `tolerance`.
fn near(a: f64, b: f64, tolerance: f64) -> bool {
    (a - b).abs() <= tolerance
}

/// The tangent of an angle in degrees.
fn tan(degrees: f64) -> f64 {
    det::tan(degrees.to_radians())
}

/// The catalogue's thread of a designation, which must be a custom one.
fn custom_thread(designation: &str) -> Thread {
    let t = catalogue::find(designation).unwrap_or_else(|e| panic!("{designation}: {e}"));
    assert_eq!(t.item(), Item::Custom, "{designation}");
    t
}

/// A groove's numbers: (flank towards -z, flank towards +z, crest radius, crest flat, root radius, basic depth),
/// the angles in degrees. A custom thread's groove is parallel.
fn groove_numbers(t: Thread, side: Side) -> [f64; 6] {
    let g = t.groove(side).unwrap_or_else(|e| panic!("{t} {side}: {e}"));
    assert_eq!(g.internal, side == Side::Internal, "{t} {side}");
    assert_eq!(
        (g.taper, g.gauge_length, g.thread_length),
        (None, None, None),
        "{t} {side}"
    );
    [
        g.flank_lo.to_degrees(),
        g.flank_hi.to_degrees(),
        g.crest_r,
        g.crest_flat,
        g.root_r,
        g.basic_depth,
    ]
}

/// The groove of a custom designation's thread on one side, each number within `tolerance` of the one wanted.
fn check(designation: &str, side: Side, want: [f64; 6], tolerance: f64) {
    let got = groove_numbers(custom_thread(designation), side);
    for (k, (g, w)) in got.iter().zip(want).enumerate() {
        assert!(
            near(*g, w, tolerance),
            "{designation} {side} [{k}]: {got:?}, want {want:?}"
        );
    }
}

/// A groove's axial width at radius `r` in a thread of this pitch: the pitch less the tooth there, which widens
/// from its crest flat by the tangents of both flanks per unit of radius towards its root.
fn width(g: &catalogue::Groove, pitch: f64, r: f64) -> f64 {
    let into = if g.internal {
        r - g.crest_r
    } else {
        g.crest_r - r
    };
    pitch - g.crest_flat - into * (det::tan(g.flank_lo) + det::tan(g.flank_hi))
}

// ---------------------------------------------------------------------------------------------------------------
// Each profile's groove, worked by hand
// ---------------------------------------------------------------------------------------------------------------

/// `Custom 10x1.5x60` is the ISO metric basic groove of M10 (P 1.5), both sides: ISO 68-1's construction at 60
/// degrees, H = sqrt(3)/2 P = 1.299038 mm, 5H/8 = 0.811899 mm deep, the external tooth P/8 = 0.1875 wide at its
/// crest and the groove P/4 = 0.375 at its root, D1 = 10 - 5H/4 = 8.376202 (ISO 724's D1 of M10, 8.376); the
/// internal tooth P/4 at its crest and the groove P/8 at its root. The library's ISO metric groove takes ISO 724's
/// six-place 0.649519 P and 1.082532 P, which agree with 3H/4 and 5H/4 to 2.5e-7 P: the two grooves agree within
/// 1e-6 mm.
#[test]
fn a_v60_is_the_iso_metric_basic_groove() {
    let m10 = catalogue::find("M10x1.5").unwrap();
    let v60 = custom_thread("Custom 10x1.5x60");
    for side in [Side::External, Side::Internal] {
        let (a, b) = (groove_numbers(v60, side), groove_numbers(m10, side));
        for (k, (x, y)) in a.iter().zip(b).enumerate() {
            assert!(near(*x, y, 1e-6), "{side} [{k}]: {a:?}, M10 {b:?}");
        }
    }
    let h = 1.5 * 3f64.sqrt() / 2.0;
    let r1 = (10.0 - 1.25 * h) / 2.0;
    assert!(near(2.0 * r1, 8.376202, 1e-6), "{r1}");
    let external = [30.0, 30.0, 5.0, 0.1875, r1, 0.625 * h];
    check("Custom 10x1.5x60", Side::External, external, 1e-12);
    let internal = [30.0, 30.0, r1, 0.375, 5.0, 0.625 * h];
    check("Custom 10x1.5x60", Side::Internal, internal, 1e-12);
    let g = v60.groove(Side::External).unwrap();
    assert!(near(width(&g, 1.5, g.root_r), 0.375, 1e-12), "{g:?}");
}

/// A V of any angle from 20 to 90 degrees is ISO 68-1's construction at that angle: H = P / (2 tan(a/2)), the pitch
/// diameter d - 3H/4 (where each groove is half a pitch wide), both sides 5H/8 deep to D1 = d - 5H/4, the external
/// tooth P/8 wide at its crest and its groove P/4 at its root, the internal tooth P/4 and its groove P/8. At 90
/// degrees H = P/2 and the depth is 5P/16 = 0.3125 P (`Custom 12x2x90`: 0.625 mm, D1 = 12 - 1.25 = 10.75); the
/// others at 20, 29.5, 47.5, 55 and 82.5 degrees, at sizes no standard lists.
#[test]
fn a_v_of_any_angle_is_iso_68_1s_construction() {
    check(
        "Custom 12x2x90",
        Side::External,
        [45.0, 45.0, 6.0, 0.25, 5.375, 0.625],
        1e-12,
    );
    check(
        "Custom 12x2x90",
        Side::Internal,
        [45.0, 45.0, 5.375, 0.5, 6.0, 0.625],
        1e-12,
    );
    let v90 = custom_thread("Custom 12x2x90").groove(Side::External);
    assert!(v90.is_ok_and(|g| near(g.basic_depth, 0.3125 * 2.0, 1e-12)));
    for (designation, angle, d, p) in [
        ("Custom 30x1x20", 20.0, 30.0, 1.0),
        ("Custom 20x3x29.5", 29.5, 20.0, 3.0),
        ("Custom 8x0.75x47.5", 47.5, 8.0, 0.75),
        ("Custom 14x1.25x55", 55.0, 14.0, 1.25),
        ("Custom 9x2x82.5", 82.5, 9.0, 2.0),
        ("Custom 12x2x90", 90.0, 12.0, 2.0),
    ] {
        let h = p / (2.0 * tan(angle / 2.0));
        let (half, r1, depth) = (angle / 2.0, (d - 1.25 * h) / 2.0, 0.625 * h);
        let external = [half, half, d / 2.0, p / 8.0, r1, depth];
        check(designation, Side::External, external, 1e-9);
        let internal = [half, half, r1, p / 4.0, d / 2.0, depth];
        check(designation, Side::Internal, internal, 1e-9);
        let t = custom_thread(designation);
        let dims = t.dimensions().unwrap();
        let d2 = d - 0.75 * h;
        assert!(
            dims.pitch_diameter.is_some_and(|x| near(x, d2, 1e-9)),
            "{designation}"
        );
        assert_eq!(dims.major_internal, None, "{designation}");
        for (side, root) in [(Side::External, p / 4.0), (Side::Internal, p / 8.0)] {
            let g = t.groove(side).unwrap();
            assert!(
                near(width(&g, p, d2 / 2.0), p / 2.0, 1e-9),
                "{designation} {side}"
            );
            assert!(
                near(width(&g, p, g.root_r), root, 1e-9),
                "{designation} {side}"
            );
        }
    }
}

/// `Custom Tr20x2.5`, a pitch off ISO 2902's list (the catalogue's trapezoidal reader takes none), by ISO 2904's
/// design profile with the crest clearance of its pitch, ac = 0.25 mm (ISO 2904: 0.25 for the pitches 2 to 5):
/// d2 = 18.75, d3 = 20 - 2.5 - 0.5 = 17, D1 = 17.5, D4 = 20.5, h3 = 1.5; each tooth P/2 (1 - tan 15) = 0.366025 P
/// wide at its crest and the external groove 0.366 P - 0.536 ac at its root. The clearance steps as the
/// trapezoidal family's rule takes any pitch: 0.15 mm up to 1.5 mm, 0.25 mm above it up to 5, 0.5 mm up to 12,
/// 1 mm above.
#[test]
fn a_custom_trapezoidal_thread_takes_the_clearance_of_its_pitch() {
    assert!(catalogue::find("Tr 20x2.5").is_err());
    let flat = 1.25 * (1.0 - tan(15.0));
    let external = [15.0, 15.0, 10.0, flat, 8.5, 1.25];
    check("Custom Tr20x2.5", Side::External, external, 1e-12);
    let internal = [15.0, 15.0, 8.75, flat, 10.25, 1.25];
    check("Custom Tr20x2.5", Side::Internal, internal, 1e-12);
    assert!(near(flat, 0.366025 * 2.5, 1e-5), "{flat}");
    let t = custom_thread("Custom Tr20x2.5");
    let d = t.dimensions().unwrap();
    assert_eq!(d.crest_clearance, Some(0.25));
    assert_eq!(
        (d.pitch_diameter, d.root_external, d.minor_internal),
        (Some(18.75), Some(17.0), Some(17.5))
    );
    assert_eq!((d.major_internal, d.thread_height), (Some(20.5), Some(1.5)));
    let g = t.groove(Side::External).unwrap();
    let root = width(&g, 2.5, g.root_r);
    assert!(near(root, 0.366025 * 2.5 - 0.535898 * 0.25, 1e-5), "{root}");
    for (designation, ac) in [
        ("Custom Tr9x1.5", 0.15),
        ("Custom Tr9x1.75", 0.25),
        ("Custom Tr30x5", 0.25),
        ("Custom Tr30x5.5", 0.5),
        ("Custom Tr60x12", 0.5),
        ("Custom Tr60x13", 1.0),
    ] {
        let d = custom_thread(designation).dimensions().unwrap();
        assert_eq!(d.crest_clearance, Some(ac), "{designation}");
        let (major, p) = (d.major, d.pitch);
        let root = d.root_external.unwrap();
        assert!(near(root, major - p - 2.0 * ac, 1e-12), "{designation}");
        let internal = d.major_internal.unwrap();
        assert!(near(internal, major + 2.0 * ac, 1e-12), "{designation}");
    }
}

/// `Custom Acme30x4` and `Custom Acme12x2`, sizes no Acme series lists, by the handbook's general purpose form:
/// 29 degrees, h = P/2, each tooth P/2 (1 - tan 14.5) = 0.3707 P wide at its crest (table XII.1), and the clearance
/// of its pitch on the diameter, 0.020 in = 0.508 mm at 6.35 threads per inch (10 and coarser) and 0.010 in =
/// 0.254 mm at 12.7 (finer): the external root at D1 - c, the internal root at d + c.
#[test]
fn a_custom_acme_thread_takes_the_clearance_of_its_pitch() {
    for (designation, d, p, c) in [
        ("Custom Acme30x4", 30.0, 4.0, 0.508),
        ("Custom Acme12x2", 12.0, 2.0, 0.254),
    ] {
        let flat = p / 2.0 * (1.0 - tan(14.5));
        let external = [14.5, 14.5, d / 2.0, flat, (d - p - c) / 2.0, p / 2.0];
        check(designation, Side::External, external, 1e-9);
        let internal = [14.5, 14.5, (d - p) / 2.0, flat, (d + c) / 2.0, p / 2.0];
        check(designation, Side::Internal, internal, 1e-9);
        assert!(near(flat, 0.3707 * p, 5e-5 * p), "{designation}");
    }
}

/// `Custom S21x2.5`, a pitch off the metric buttress thread's list, by DIN 513's construction as the buttress
/// family builds it: flanks of 3 and 30 degrees, the steep one on the external groove's -z wall and the internal
/// groove's +z wall; d2 = d - 0.75 P, D1 = d - 1.5 P = 17.25, d3 = d - 2 x 0.86777 P = 16.66115, the internal root
/// at d; each tooth P/2 - 3/8 P (tan 3 + tan 30) = 0.26384 P wide at its crest (DIN 513's w).
#[test]
fn a_custom_metric_buttress_thread() {
    let (d, p) = (21.0, 2.5);
    let flat = p / 2.0 - 0.375 * p * (tan(3.0) + tan(30.0));
    let external = [3.0, 30.0, 10.5, flat, 16.66115 / 2.0, 0.75 * p];
    check("Custom S21x2.5", Side::External, external, 1e-9);
    let internal = [30.0, 3.0, (d - 1.5 * p) / 2.0, flat, 10.5, 0.75 * p];
    check("Custom S21x2.5", Side::Internal, internal, 1e-9);
    assert!(near(flat, 0.26384 * p, 1e-4), "{flat}");
}

/// `Custom Butt30x2.5` by the inch buttress form of the handbook in millimetres: flanks of 7 and 45 degrees,
/// h = 0.6 P, D1 = d - 1.2 P = 27, Ks = d - 1.32542 P = 26.68645, Dn = d + 0.12542 P = 30.31355; each tooth P/2 -
/// 0.3 P (tan 7 + 1) wide at its crest (figure XIV.1's F = 0.16316 P), the external thread hs = 0.66271 P deep.
#[test]
fn a_custom_inch_buttress_thread() {
    let p = 2.5;
    let flat = p / 2.0 - 0.3 * p * (tan(7.0) + 1.0);
    let external = [7.0, 45.0, 15.0, flat, 26.68645 / 2.0, 0.6 * p];
    check("Custom Butt30x2.5", Side::External, external, 1e-9);
    let internal = [45.0, 7.0, 13.5, flat, 30.31355 / 2.0, 0.6 * p];
    check("Custom Butt30x2.5", Side::Internal, internal, 1e-9);
    assert!(near(flat, 0.16316 * p, 5e-5 * p), "{flat}");
    let dims = custom_thread("Custom Butt30x2.5").dimensions().unwrap();
    assert!(dims
        .thread_height
        .is_some_and(|h| near(h, 0.66271 * p, 1e-12)));
}

/// `Custom Square17x3`, a size the square thread's table does not list: square flanks, each side half a pitch
/// deep, tooth and groove each half a pitch wide.
#[test]
fn a_custom_square_thread() {
    let external = [0.0, 0.0, 8.5, 1.5, 7.0, 1.5];
    check("Custom Square17x3", Side::External, external, 1e-12);
    let internal = [0.0, 0.0, 7.0, 1.5, 8.5, 1.5];
    check("Custom Square17x3", Side::Internal, internal, 1e-12);
    assert_eq!(custom_thread("Custom Square17x3").form().flanks, None);
}

/// At a size its family lists, each profile is that family's own thread: `Custom Tr40x7` cuts the groove of
/// Tr 40x7, `Custom S40x7` of S40x7, `Custom Acme12.7x2.54` of 1/2-10 ACME, `Custom Butt63.5x3.175` of
/// 2.5-8 BUTT (2 1/2 in, 8 threads per inch) and `Custom Square22x5` of Sq 22x5, both sides, to the rounding of
/// an inch thread's millimetres.
#[test]
fn a_custom_thread_at_a_listed_size_is_its_familys() {
    for (text, listed) in [
        ("Custom Tr40x7", "Tr 40x7"),
        ("Custom S40x7", "S40x7"),
        ("Custom Acme12.7x2.54", "1/2-10 ACME"),
        ("Custom Butt63.5x3.175", "2.5-8 BUTT"),
        ("Custom Square22x5", "Sq 22x5"),
    ] {
        let (c, l) = (custom_thread(text), catalogue::find(listed).unwrap());
        for side in [Side::External, Side::Internal] {
            let (a, b) = (groove_numbers(c, side), groove_numbers(l, side));
            for (k, (x, y)) in a.iter().zip(b).enumerate() {
                assert!(
                    near(*x, y, 1e-9),
                    "{text} {side} [{k}]: {a:?}, {listed} {b:?}"
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Reading and writing a designation
// ---------------------------------------------------------------------------------------------------------------

/// A custom designation is read in any case, with spaces between its parts and around the `x`, `x`, `X` or `×`, a
/// decimal point or comma and trailing zeros; its designation writes it canonically (a V's `Custom <d>x<P>x<angle>`,
/// another profile's `Custom <symbol><d>x<P>`, each number without trailing zeros), and reading that gives the same
/// thread. A trailing `LH` is the thread's hand, which the designation leaves to the thread feature.
#[test]
fn a_custom_designation_reads_back_as_written_canonically() {
    for (text, canonical) in [
        ("Custom 10x1.5x60", "Custom 10x1.5x60"),
        ("custom 10 x 1.5 x 60", "Custom 10x1.5x60"),
        ("  CUSTOM   10 X 1.500 X  60 ", "Custom 10x1.5x60"),
        ("Custom 10×1.5×60", "Custom 10x1.5x60"),
        ("Custom 8.000x0.750x47.50", "Custom 8x0.75x47.5"),
        ("Custom 20x3x29.123456", "Custom 20x3x29.123456"),
        ("Custom 10,5x1,25x60", "Custom 10.5x1.25x60"),
        ("Custom 12.7x1.5875x60", "Custom 12.7x1.5875x60"),
        ("Custom .5x.1x60", "Custom 0.5x0.1x60"),
        ("Custom tr20x2.5", "Custom Tr20x2.5"),
        ("Custom Tr 20x2.5", "Custom Tr20x2.5"),
        ("Custom ACME25.4x5.08", "Custom Acme25.4x5.08"),
        ("Custom s 21 x 2.5", "Custom S21x2.5"),
        ("Custom butt30x2.5", "Custom Butt30x2.5"),
        ("Custom square17x3", "Custom Square17x3"),
        ("CustomSquare17x3", "Custom Square17x3"),
    ] {
        let r = catalogue::read(text).unwrap_or_else(|e| panic!("{text}: {e}"));
        let t = r.thread;
        assert_eq!(t.designation(), canonical, "{text}");
        assert_eq!(t.to_string(), canonical, "{text}");
        assert_eq!((r.starts, r.left_hand, r.class), (1, false, None), "{text}");
        assert_eq!(catalogue::find(canonical), Ok(t), "{text}: read back");
        assert!(
            matches!(t.family_thread(), FamilyThread::Custom(_)),
            "{text}"
        );
        let family = custom::Thread::try_from(t).unwrap();
        assert_eq!(family.designation(), canonical, "{text}");
        assert_eq!(
            custom::Thread::from_designation(canonical),
            Ok(family),
            "{text}"
        );
        assert_eq!(Thread::from(family), t, "{text}");
    }
    let r = catalogue::read("Custom 10x1.5x60 LH").unwrap();
    assert_eq!(r.thread.designation(), "Custom 10x1.5x60");
    assert!(r.left_hand);
    assert!(catalogue::read("Custom Tr20x2.5-LH").is_ok_and(|r| r.left_hand));
    // The numbers as held: nanometres, and a V's angle in millionths of a degree.
    let t = custom::Thread::from_designation("Custom 12.7x1.5875x47.5").unwrap();
    assert_eq!(t.profile(), Profile::V(47_500_000));
    assert_eq!((t.major_mm(), t.pitch_mm()), (12.7, 1.5875));
    let made = custom::Thread::new(Profile::Trapezoidal, 20_000_000, 2_500_000);
    assert_eq!(
        made.map(custom::Thread::designation),
        Ok("Custom Tr20x2.5".to_string())
    );
    for (token, profile) in [
        ("V60", Profile::V(60_000_000)),
        ("v 20", Profile::V(20_000_000)),
        ("Tr", Profile::Trapezoidal),
        ("ACME", Profile::Acme),
        ("s", Profile::MetricButtress),
        ("Butt", Profile::InchButtress),
        ("square", Profile::Square),
    ] {
        assert_eq!(Profile::from_token(token), Ok(profile), "{token}");
        assert_eq!(
            Profile::from_token(&profile.token()),
            Ok(profile),
            "{token}"
        );
    }
}

/// A custom thread of a profile, a diameter and a pitch in millimetres, as a Thread tool's rows give them, each held
/// to six decimals as its designation writes it: the designation reads back as the same thread, its numbers those
/// given (the Thread tool's cases, with their spellings). A V's angle in degrees is held in millionths (`V60`, 60
/// 000 000; `V29.5`), and an angle off 20 to 90 degrees is refused as the designation's is, as are numbers that are no
/// length above zero, a pitch above the diameter and one too coarse for it (a 60 degree V of pitch 10 on a 10 mm
/// diameter has no minor diameter: 10 - 5/4 x 10 x sqrt(3)/2 < 0).
#[test]
fn a_custom_thread_of_numbers_in_millimetres() {
    let v = |angle: f64| Profile::v(angle).unwrap();
    assert_eq!(v(60.0), Profile::V(60_000_000));
    assert_eq!(v(29.5), Profile::V(29_500_000));
    assert_eq!(v(20.0), Profile::V(20_000_000));
    assert_eq!(v(90.0), Profile::V(90_000_000));
    assert_eq!(custom::degrees(47_500_000), 47.5);
    assert_eq!(custom::degrees(60_000_000), 60.0);
    for (profile, d, p, written) in [
        (v(60.0), 10.0, 1.5, "Custom 10x1.5x60"),
        (v(29.5), 12.0, 1.75, "Custom 12x1.75x29.5"),
        (Profile::Trapezoidal, 20.0, 2.5, "Custom Tr20x2.5"),
        (Profile::Acme, 25.4, 5.08, "Custom Acme25.4x5.08"),
        (Profile::MetricButtress, 20.0, 4.0, "Custom S20x4"),
        (Profile::InchButtress, 50.8, 6.35, "Custom Butt50.8x6.35"),
        (Profile::Square, 20.0, 4.0, "Custom Square20x4"),
    ] {
        let t = custom::Thread::of_mm(profile, d, p).unwrap();
        assert_eq!(t.designation(), written, "{written}");
        assert_eq!((t.major_mm(), t.pitch_mm()), (d, p), "{written}");
        assert_eq!(
            custom::Thread::from_designation(written),
            Ok(t),
            "{written}"
        );
    }
    for angle in [19.9, 90.5, -60.0, 1e300] {
        let refused = Profile::v(angle);
        assert!(
            matches!(failure(&refused), Some(ThreadFailure::Invalid { .. })),
            "{angle}: {refused:?}"
        );
    }
    let refused = Profile::v(f64::NAN);
    assert!(matches!(
        failure(&refused),
        Some(ThreadFailure::NotFinite { .. })
    ));
    let sixty = v(60.0);
    for (d, p) in [
        (0.0, 1.0),
        (-10.0, 1.0),
        (10.0, 0.0),
        (10.0, 20.0),
        (f64::NAN, 1.0),
        (10.0, f64::INFINITY),
        (1e5, 1.0),
    ] {
        let refused = custom::Thread::of_mm(sixty, d, p);
        let numbers = matches!(
            failure(&refused),
            Some(ThreadFailure::NotFinite { .. } | ThreadFailure::OutOfRange { .. })
        );
        assert!(numbers, "{d} {p}: {refused:?}");
    }
    let coarse = custom::Thread::of_mm(sixty, 10.0, 10.0);
    assert!(
        matches!(failure(&coarse), Some(ThreadFailure::Invalid { .. })),
        "{coarse:?}"
    );
}

// ---------------------------------------------------------------------------------------------------------------
// What a custom thread has
// ---------------------------------------------------------------------------------------------------------------

/// A custom thread stands in the last item, `Custom`, alone in the last group, and the catalogue lists none: it is
/// in millimetres, has its profile's form with no taper, no classes (so its limits, a modelled groove in a class
/// and a taper are refused), the user's standing, and one tap drill, its internal thread's basic minor diameter
/// to 0.001 mm (`Custom 10x1.5x60`: 10 - 5/4 x 1.299038 = 8.376202, 8.376; the others' D1 as the module doc
/// gives it: 17.5, 26, 17.25, 27, 14).
#[test]
fn what_a_custom_thread_has() {
    assert_eq!(Item::ALL.last(), Some(&Item::Custom));
    assert_eq!(Group::ALL.last(), Some(&Group::Custom));
    assert_eq!(Group::Custom.items(), [Item::Custom]);
    assert_eq!(Family::Custom.items(), [Item::Custom]);
    assert_eq!(
        (Item::Custom.name(), Item::Custom.group()),
        ("Custom", Group::Custom)
    );
    assert_eq!(Item::from_name("custom"), Some(Item::Custom));
    assert!(Item::Custom.threads().is_empty());
    assert!(catalogue::all().iter().all(|t| t.item() != Item::Custom));
    let found = Item::Custom.find(10.0, Pitch::Length(1.5));
    assert!(matches!(
        failure(&found),
        Some(ThreadFailure::NotFound { .. })
    ));
    let six_g = Class::Metric(metric::Class::from_name("6g").unwrap());
    let two_a = Class::Unified(unified::Class::A2);
    for (designation, profile, flanks, drill) in [
        (
            "Custom 10x1.5x60",
            catalogue::Profile::V,
            Some((30.0, 30.0)),
            8.376,
        ),
        (
            "Custom Tr20x2.5",
            catalogue::Profile::Trapezoidal,
            Some((15.0, 15.0)),
            17.5,
        ),
        (
            "Custom Acme30x4",
            catalogue::Profile::Trapezoidal,
            Some((14.5, 14.5)),
            26.0,
        ),
        (
            "Custom S21x2.5",
            catalogue::Profile::Buttress,
            Some((3.0, 30.0)),
            17.25,
        ),
        (
            "Custom Butt30x2.5",
            catalogue::Profile::Buttress,
            Some((7.0, 45.0)),
            27.0,
        ),
        ("Custom Square17x3", catalogue::Profile::Square, None, 14.0),
    ] {
        let t = custom_thread(designation);
        assert!(!t.is_listed(), "{designation}");
        assert!(
            Thread::try_from(t.family_thread()).is_err(),
            "{designation}"
        );
        assert_eq!(
            (t.group(), t.family(), t.unit()),
            (Group::Custom, Family::Custom, Unit::Millimetre),
            "{designation}"
        );
        let form = t.form();
        assert_eq!(
            (form.profile, form.flanks, form.taper),
            (profile, flanks, None),
            "{designation}"
        );
        assert_eq!(t.standing(), Standing::UserDefined, "{designation}");
        assert!(t.classes().is_empty(), "{designation}");
        let drills = t.tap_drill().unwrap();
        assert_eq!(drills.len(), 1, "{designation}");
        assert_eq!(drills[0].from, TapDrillFrom::BasicMinor, "{designation}");
        assert_eq!(drills[0].diameter_mm, drill, "{designation}");
        assert!(drills[0].drill.is_none(), "{designation}");
        assert_eq!(t.default_tap_drill(), Ok(drill), "{designation}");
        let d = t.dimensions().unwrap();
        assert_eq!((d.unit, d.tpi), (Unit::Millimetre, None), "{designation}");
        assert_eq!(t.dimensions_mm(), Ok(d), "{designation}");
        for side in [Side::External, Side::Internal] {
            let basic = t.groove(side).unwrap();
            assert_eq!(t.modelled_groove(side, None), Ok(basic), "{designation}");
            let face = t.modelled_crest_diameter(side, None);
            assert_eq!(face, Ok(2.0 * basic.crest_r), "{designation}");
        }
        for class in [six_g, two_a] {
            let refused = [
                t.limits(class).map(|_| ()),
                t.taper(class).map(|_| ()),
                t.modelled_groove(class.side(), Some(&class)).map(|_| ()),
            ];
            for r in refused {
                assert!(
                    matches!(failure(&r), Some(ThreadFailure::NotFound { .. })),
                    "{designation} {class}"
                );
            }
        }
    }
    let v60 = custom_thread("Custom 10x1.5x60").dimensions().unwrap();
    assert!(v60.minor_internal.is_some_and(|m| near(m, 8.376202, 1e-6)));
}

// ---------------------------------------------------------------------------------------------------------------
// Refusals
// ---------------------------------------------------------------------------------------------------------------

/// A designation that starts with `Custom` and names no thread is refused, by the catalogue as by the family's
/// reader, with the reason: a V's angle outside 20 to 90 degrees (19, 91, 19.999999, 90.000001, 0, -60; both ends
/// are taken) or no number (none, a space inside it, two points, a class after it); a pitch too coarse for the
/// diameter (a 60 degree V of 1 mm at a pitch of 1 mm, whose minor diameter 1 - 1.0825 would be below zero); more
/// than six decimals; a text of neither form, `Custom <d>x<P>x<angle>` or `Custom <symbol><d>x<P>` (a size without
/// its pitch, no size, a V without its angle, and the symbol `V` of the old `Custom V60 10x1.5`); a number that is
/// no decimal number (`1e1`, `2 20`, a class after the pitch); a diameter or pitch of zero or below, a diameter
/// above 10 000 mm, a pitch above the diameter and a number too large to hold (`OutOfRange`); a symbol of no profile
/// of the list (`NotFound`). Text longer than 64 bytes is not read. A trapezoidal pitch so fine that the crest
/// clearance leaves its groove no root is read, and its groove refused.
#[test]
fn a_custom_designation_that_names_no_thread_is_refused_with_the_reason() {
    let refused = |text: &str| -> ThreadFailure {
        let r = catalogue::read(text);
        let f = failure(&r).copied();
        let f = f.unwrap_or_else(|| panic!("{text}: read as {r:?}"));
        let family = custom::Thread::from_designation(text);
        assert_eq!(failure(&family).copied(), Some(f), "{text}");
        f
    };
    let invalid = |text: &str, part: &str| match refused(text) {
        ThreadFailure::Invalid { why } => assert!(why.contains(part), "{text}: {why}"),
        other => panic!("{text}: {other:?}"),
    };
    for text in [
        "Custom 10x1.5x19",
        "Custom 10x1.5x91",
        "Custom 10x1.5x19.999999",
        "Custom 10x1.5x90.000001",
        "Custom 10x1.5x0",
        "Custom 10x1.5x-60",
    ] {
        invalid(text, "from 20 to 90 degrees");
    }
    for text in ["Custom 10x1x20", "Custom 10x1x90"] {
        assert!(catalogue::read(text).is_ok(), "{text}");
    }
    for text in [
        "Custom 10x1.5x",
        "Custom 10x1.5x6 0",
        "Custom 10x1.5x60.5.5",
        "Custom 10x1.5x60-6g",
    ] {
        invalid(text, "is not a number of degrees");
    }
    invalid("Custom 1x1x60", "too coarse");
    invalid("Custom 3x1x20", "too coarse");
    invalid("Custom 10x1.5000001x60", "six decimals");
    invalid("Custom 10x1.5x60.0000001", "six decimals");
    for text in [
        "Custom 10",
        "Custom Tr20",
        "Custom",
        "Custom Square",
        "Custom 10x1.5",
        "Custom V60 10x1.5",
        "Custom V 10x1.5",
    ] {
        invalid(text, "Custom <d>x<P>x<angle> for a V");
    }
    for text in [
        "Custom 10xx60",
        "Custom Tr ax2.5",
        "Custom 10x1.5.5x60",
        "Custom 1e1x1x60",
        "Custom Tr2 20x2.5",
        "Custom Tr20x2.5-7e",
    ] {
        invalid(text, "not a decimal number");
    }
    for (text, what) in [
        ("Custom 0x1.5x60", "diameter"),
        ("Custom -10x1.5x60", "diameter"),
        ("Custom 0.000x1.5x60", "diameter"),
        ("Custom 10x0x60", "pitch"),
        ("Custom 10x-1.5x60", "pitch"),
        ("Custom Tr20x-2.5", "pitch"),
        ("Custom 10001x2x60", "diameter"),
        ("Custom 10x12x60", "pitch"),
        ("Custom 99999999999999999999999999999999x1x60", "diameter"),
    ] {
        assert!(
            matches!(refused(text), ThreadFailure::OutOfRange { what: w, .. } if w == what),
            "{text}"
        );
    }
    for text in [
        "Custom Foo10x1.5",
        "Custom Trapezoid20x2.5",
        "Custom Vx10x1.5",
    ] {
        assert!(
            matches!(refused(text), ThreadFailure::NotFound { .. }),
            "{text}"
        );
    }
    // A hostile length: neither the catalogue nor the family reads text longer than 64 bytes.
    let long = format!("Custom {}x1.5x60", "1".repeat(60));
    assert!(long.len() > catalogue::MAX_DESIGNATION_BYTES);
    let not_read =
        |r: crate::Result<()>| matches!(failure(&r), Some(ThreadFailure::NotFound { .. }));
    assert!(not_read(catalogue::read(&long).map(|_| ())));
    assert!(not_read(
        custom::Thread::from_designation(&long).map(|_| ())
    ));
    assert!(not_read(
        Profile::from_token(&format!("V{}", "6".repeat(70))).map(|_| ())
    ));
    // Not a custom designation: the family's reader does not take it.
    for text in ["M10x1.5", "10x1.5x60", ""] {
        assert!(
            not_read(custom::Thread::from_designation(text).map(|_| ())),
            "{text}"
        );
    }
    // Tr 10x0.2: the root of the external groove would be 0.1 (1 - tan 15) - 0.3 tan 15 = -0.0072 mm wide.
    let fine = custom_thread("Custom Tr10x0.2").groove(Side::External);
    assert!(matches!(
        failure(&fine),
        Some(ThreadFailure::Invalid { .. })
    ));
}
