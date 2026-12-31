//! Standard size tests. Each size's section, built from its dimensions, is held to the area its
//! published table gives; the tables round to three significant figures, so within 0.5 %.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cad_geom::det::DetMath;

use super::super::section;
use super::*;

/// The area of `s`'s built section, mm².
fn built_area(s: &StandardSize) -> f64 {
    section(&s.profile.region().unwrap_or_else(|e| panic!("{}: {e}", s.name))).area
}

#[test]
fn every_size_builds_with_its_published_area() {
    let all = standard_sizes();
    for &family in Family::ALL {
        assert!(all.iter().any(|s| s.family == family), "{family:?} has sizes");
    }
    for s in &all {
        let got = built_area(s);
        let off = (got / s.area - 1.0).abs();
        assert!(off <= 0.005, "{}: built {got:.1} mm², the table {:.1} mm² ({:.2} % off)", s.name, s.area, off * 100.0);
    }
    // No two sizes share a name.
    let mut names: Vec<&str> = all.iter().map(|s| s.name.as_str()).collect();
    names.sort_unstable();
    let count = names.len();
    names.dedup();
    assert_eq!(names.len(), count, "names are unique");
}

#[test]
fn the_taper_flange_channels_bend_as_published() {
    // BS 4:1993 (roymech.org, chanA_dimprop): Ix, Iy (cm⁴) and the centroid's distance from the
    // back of the web Cy (cm). With parallel flanges Iy would be 15 % off; with the 5° slope it
    // is within the table's rounding.
    for (name, ix, iy, cy) in [("RSC 203x89", 2492.0, 265.0, 2.65), ("RSC 152x76", 852.0, 114.0, 2.21), ("RSC 432x102", 21373.0, 627.0, 2.31)] {
        let size = find(name).unwrap_or_else(|| panic!("{name}"));
        let s = section(&size.profile.region().unwrap());
        let back = -size.profile.size().0 / 2.0;
        for (what, got, want) in [("Ix", s.ixx / 1e4, ix), ("Iy", s.iyy / 1e4, iy), ("Cy", (s.centroid[0] - back) / 10.0, cy)] {
            assert!((got / want - 1.0).abs() <= 0.005, "{name} {what}: {got:.3}, the table {want}");
        }
    }
}

#[test]
fn the_european_sections_bend_as_published() {
    // Iy and Iz (cm⁴), about the strong and the weak axis: IPE and HE B from STAD's tables, UPN
    // from the ArcelorMittal Orange Book (the sources `Family::source` gives). Read the other way
    // round (the 8 % sizes' flange thickness at the middle of the flange, the 5 % sizes' half the
    // width from the back of the web), UPN 200's Iz would be 2.4 % off and UPN 320's 1.8 %.
    for (name, iy, iz) in [("IPE 200", 1943.0, 142.0), ("HEB 300", 25166.0, 8563.0), ("UPN 200", 1910.0, 148.0), ("UPN 320", 10900.0, 597.0)] {
        let size = find(name).unwrap_or_else(|| panic!("{name}"));
        let s = section(&size.profile.region().unwrap());
        for (what, got, want) in [("Iy", s.ixx / 1e4, iy), ("Iz", s.iyy / 1e4, iz)] {
            assert!((got / want - 1.0).abs() <= 0.005, "{name} {what}: {got:.1}, the table {want}");
        }
    }
    // The slopes are 8 % and 5 %.
    assert!((UPN_FLANGE_SLOPE.to_radians().det_tan() - 0.08).abs() < 1e-12);
    assert!((UPN_DEEP_FLANGE_SLOPE.to_radians().det_tan() - 0.05).abs() < 1e-12);
}

#[test]
fn the_unequal_angles_stand_on_their_long_leg() {
    // Steel for Life Blue Book: Iy and Iz (cm⁴), and the centroid's distances from the heel along
    // the long leg, cy, and along the short one, cz (cm). The long leg is the profile's height, so
    // Iy is about its x axis; the other way up, Iy and Iz would swap.
    for (name, iy, iz, cy, cz) in [("UA 100x50x8", 116.0, 19.7, 3.6, 1.13), ("UA 200x100x15", 1760.0, 299.0, 7.16, 2.22)] {
        let size = find(name).unwrap_or_else(|| panic!("{name}"));
        let s = section(&size.profile.region().unwrap());
        let (w, h) = size.profile.size();
        let (cz_got, cy_got) = ((s.centroid[0] + w / 2.0) / 10.0, (s.centroid[1] + h / 2.0) / 10.0);
        for (what, got, want) in [("Iy", s.ixx / 1e4, iy), ("Iz", s.iyy / 1e4, iz), ("cy", cy_got, cy), ("cz", cz_got, cz)] {
            assert!((got / want - 1.0).abs() <= 0.005, "{name} {what}: {got:.3}, the table {want}");
        }
    }
}

#[test]
fn sizes_are_found_by_the_names_drawings_use() {
    for (asked, found) in [
        ("RSC 203x89", "RSC 203x89"),
        ("RSC203x89", "RSC 203x89"),
        ("rsc 203 × 89", "RSC 203x89"),
        ("RSC 203x89x30", "RSC 203x89"),
        ("RSC152x76", "RSC 152x76"),
        ("PFC 200x90x30", "PFC 200x90x30"),
        ("PFC 200x90", "PFC 200x90x30"),
        ("RSA50x50x5", "RSA 50x50x5"),
        ("EA 50x50x5", "RSA 50x50x5"),
        ("L 50x50x5.0", "RSA 50x50x5"),
        ("SHS 100x100x5", "SHS 100x100x5"),
        // A square named as an RHS, as some libraries name it.
        ("RHS100x100x5", "SHS 100x100x5"),
        ("RHS 200x100x6.3", "RHS 200x100x6.3"),
        ("CHS42.4x3.2", "CHS 42.4x3.2"),
        ("CHS 48.3x3.2", "CHS 48.3x3.2"),
        ("IPE 200", "IPE 200"),
        ("ipe200", "IPE 200"),
        ("HEA 200", "HEA 200"),
        // EN 10365's own way: the series after the number.
        ("HE 200 A", "HEA 200"),
        ("he200b", "HEB 200"),
        ("HE 1000 M", "HEM 1000"),
        ("UPE 200", "UPE 200"),
        ("UPN 200", "UPN 200"),
        ("UPN50", "UPN 50"),
        ("UA 100x50x8", "UA 100x50x8"),
        // An RSA or an L with unequal legs is the UA it is; an equal angle by one leg and its thickness.
        ("RSA 100x50x8", "UA 100x50x8"),
        ("l 100 × 65 × 7", "UA 100x65x7"),
        ("L 60x6", "RSA 60x60x6"),
        ("EA60x6", "RSA 60x60x6"),
    ] {
        assert_eq!(find(asked).map(|s| s.name), Some(found.to_string()), "{asked}");
    }
    for asked in ["", "RSC", "203x89", "RSC 203x89x31", "RSC 203", "XYZ 1x1", "RSC 203xx89", "RSC 1e400x89", &"9".repeat(100), "RSC 203x89 y"] {
        assert!(find(asked).is_none(), "{asked:?} is no size");
    }
    // A designation the tables don't have; an H section without its series, with one they don't
    // have or with it twice; depth by width (these sizes go by their designation); a stray letter.
    for asked in ["IPE 201", "HE 200", "HE 200 X", "HE A", "HE 200 AA", "HEA 200 A", "IPE 200x100", "UPN 200x75", "HE 200 Aé"] {
        assert!(find(asked).is_none(), "{asked:?} is no size");
    }
    // An equal angle's name for unequal legs; the short leg first; a UA with equal legs; too few
    // or too many numbers.
    for asked in ["EA 100x50x8", "UA 50x100x8", "UA 60x60x6", "UA 100x50", "L 60", "L 60x60x6x6"] {
        assert!(find(asked).is_none(), "{asked:?} is no size");
    }
}

#[test]
fn sizes_carry_their_dimensions() {
    let rsc = find("RSC 203x89").unwrap();
    assert_eq!(
        rsc.profile,
        Profile::Channel {
            height: 203.2,
            width: 88.9,
            web: 8.1,
            flange: 12.9,
            root_radius: Some(13.7),
            toe_radius: Some(3.2),
            flange_slope: Some(RSC_FLANGE_SLOPE)
        }
    );
    // An RHS is named depth by width: the depth is its height.
    let rhs = find("RHS 200x100x6.3").unwrap();
    assert_eq!(rhs.profile, Profile::RectTube { width: 100.0, height: 200.0, wall: 6.3, outer_radius: Some(1.5 * 6.3), inner_radius: Some(6.3) });
    let rsa = find("RSA 50x50x5").unwrap();
    assert_eq!(rsa.profile, Profile::Angle { width: 50.0, height: 50.0, thickness: 5.0, root_radius: Some(7.0), toe_radius: Some(3.5) });
    assert!(!rsa.additional);
    assert!(find("RSA 150x150x18").unwrap().additional);
    // A UA is named long leg by short leg: the long leg is its height.
    let ua = find("UA 100x50x8").unwrap();
    assert_eq!(ua.profile, Profile::Angle { width: 50.0, height: 100.0, thickness: 8.0, root_radius: Some(8.0), toe_radius: Some(4.0) });
    assert!(!ua.additional);
    assert!(find("UA 100x65x7").unwrap().additional);
    assert_eq!(find("CHS 42.4x3.2").unwrap().profile, Profile::RoundTube { diameter: 42.4, wall: 3.2 });
    assert_eq!(find("IPE 200").unwrap().profile, Profile::IBeam { height: 200.0, width: 100.0, web: 5.6, flange: 8.5, root_radius: Some(12.0) });
    // Named by its designation: an HEA 200 is 190 mm deep.
    assert_eq!(find("HEA 200").unwrap().profile, Profile::IBeam { height: 190.0, width: 200.0, web: 6.5, flange: 10.0, root_radius: Some(18.0) });
    assert_eq!(
        find("UPE 200").unwrap().profile,
        Profile::Channel {
            height: 200.0,
            width: 80.0,
            web: 6.0,
            flange: 11.0,
            root_radius: Some(13.0),
            toe_radius: Some(0.0),
            flange_slope: Some(0.0)
        }
    );
    // UPN 200's table gives its flange 11.5 thick half the width from the back of the web; the
    // channel's flange is the one 4.25 further out, 8 % of that thinner. UPN 320's is as given.
    for (name, height, width, web, flange, r1, r2, slope) in [
        ("UPN 200", 200.0, 75.0, 8.5, 11.5 - 0.08 * 4.25, 11.5, 6.0, UPN_FLANGE_SLOPE),
        ("UPN 320", 320.0, 100.0, 14.0, 17.5, 17.5, 9.0, UPN_DEEP_FLANGE_SLOPE),
    ] {
        let size = find(name).unwrap();
        let Profile::Channel { flange: tf, .. } = size.profile else { panic!("{name} is a channel") };
        assert!((tf - flange).abs() < 1e-9, "{name}: flange {tf}, not {flange}");
        assert_eq!(
            size.profile,
            Profile::Channel { height, width, web, flange: tf, root_radius: Some(r1), toe_radius: Some(r2), flange_slope: Some(slope) },
            "{name}"
        );
    }
}
