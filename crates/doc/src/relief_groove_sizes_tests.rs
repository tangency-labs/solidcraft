//! Relief groove size tests. The rows are checked against each other by what the standard's columns must be:
//! sizes of one column that follow on with no gap, radii of the series the table puts them in, a face height
//! `g` that the shape of form F comes to from `r`, `t2` and the 8° flank, and table 3's chamfer of the hub that
//! is the rise of form E's round at its largest radius. A row typed wrong breaks one of them.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use cad_geom::relief_groove::{Form, Numbers, section};

const E: GrooveForm = GrooveForm::E;
const F: GrooveForm = GrooveForm::F;
const G: GrooveForm = GrooveForm::G;
const H: GrooveForm = GrooveForm::H;

/// The name of the size `form` takes on a shaft `d` mm across in the column `load`.
fn name(form: GrooveForm, load: GrooveLoad, d: f64) -> Option<&'static str> {
    for_diameter(form, load, d).map(|s| s.name)
}

#[test]
fn twelve_sizes_for_forms_e_and_f_and_three_for_g_and_h() {
    assert_eq!(sizes_of(E).count(), 12);
    assert_eq!(sizes_of(F).count(), 12);
    assert_eq!(sizes_of(G).count(), 1);
    assert_eq!(sizes_of(H).count(), 2);
    assert_eq!(groove_sizes().len(), 15);
    for s in groove_sizes() {
        assert_eq!(s.name, format!("{}x{}", s.radius, s.depth), "a size is called by its radius and depth");
        assert!(s.depth < s.radius && s.face_depth < s.radius, "{}: t1 and t2 under r", s.name);
        assert!(s.over < s.up_to.unwrap_or(f64::INFINITY), "{}", s.name);
        assert!(s.width > s.radius && s.face_height > s.depth, "{}", s.name);
    }
}

/// Each column's series 1 sizes follow on from the smallest shaft with no gap and no overlap, up to the one with
/// no upper diameter; series 2 sizes lie within them; under normal loads one series 2 size, for the smallest
/// shafts, has no series 1 size beside it.
#[test]
fn each_column_runs_on_with_no_gap() {
    for (load, from) in [(GrooveLoad::Normal, 3.0), (GrooveLoad::Fatigue, 18.0)] {
        let ones: Vec<&GrooveSize> = sizes_of(E).filter(|s| s.load == load && s.series == 1).collect();
        assert!((ones[0].over - from).abs() < 1e-9, "{load:?} starts over {}", ones[0].over);
        for pair in ones.windows(2) {
            assert_eq!(pair[0].up_to, Some(pair[1].over), "{} then {}", pair[0].name, pair[1].name);
        }
        assert_eq!(ones.last().unwrap().up_to, None, "{load:?}: the largest size has no upper diameter");
        for two in sizes_of(E).filter(|s| s.load == load && s.series == 2) {
            let beside = ones.iter().any(|one| one.fits(two.up_to.unwrap_or(two.over + 1.0)));
            assert!(beside || two.name == "0.2x0.1", "{} has no series 1 size beside it", two.name);
        }
    }
    let smallest = for_diameter(E, GrooveLoad::Normal, 2.0).unwrap();
    assert_eq!((smallest.name, smallest.series, smallest.over, smallest.up_to), ("0.2x0.1", 2, 1.6, Some(3.0)));
}

/// The radii are those of the two series the standard's note names: series 1 is preferred.
#[test]
fn the_radii_are_of_their_series() {
    for s in groove_sizes() {
        let series_1 = [0.4, 0.8, 1.2, 1.6, 2.5, 4.0].contains(&s.radius);
        let series_2 = [0.2, 0.6, 1.0].contains(&s.radius);
        assert!(if s.series == 1 { series_1 } else { series_2 }, "{}: r {} is not of series {}", s.name, s.radius, s.series);
    }
}

/// The boundaries: a size is for shafts over its first diameter and up to its second.
#[test]
fn a_diameter_takes_the_size_of_its_range_series_1_first() {
    let normal = GrooveLoad::Normal;
    let fatigue = GrooveLoad::Fatigue;
    for (d, want) in [
        (1.6, None),
        (2.0, Some("0.2x0.1")),
        (3.0, Some("0.2x0.1")),
        (3.0001, Some("0.4x0.2")),
        (15.0, Some("0.4x0.2")),
        (18.0, Some("0.4x0.2")),
        (18.0001, Some("0.8x0.3")),
        (80.0, Some("0.8x0.3")),
        (80.1, Some("1.2x0.4")),
        (2000.0, Some("1.2x0.4")),
    ] {
        assert_eq!(name(E, normal, d), want, "E normal {d}");
        assert_eq!(name(F, normal, d), want, "F normal {d}");
    }
    for (d, want) in [
        (18.0, None),
        (30.0, Some("1.2x0.2")),
        (50.0, Some("1.2x0.2")),
        (50.1, Some("1.6x0.3")),
        (125.0, Some("2.5x0.4")),
        (125.1, Some("4x0.5")),
    ] {
        assert_eq!(name(E, fatigue, d), want, "E fatigue {d}");
    }
    assert_eq!(name(G, normal, 12.0), Some("0.4x0.2"));
    assert_eq!(name(G, normal, 20.0), None);
    assert_eq!(name(G, fatigue, 12.0), None);
    assert_eq!(name(H, normal, 30.0), Some("0.8x0.3"));
    assert_eq!(name(H, fatigue, 30.0), Some("1.2x0.3"));
    assert_eq!(name(H, fatigue, 60.0), None);
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -5.0, 0.0] {
        assert_eq!(name(E, normal, bad), None, "{bad}");
    }
}

/// A size is found by its name in the ways a drawing writes it, with its form's letter or the standard's name
/// before it; a series 2 size is found too.
#[test]
fn a_size_is_found_by_its_name() {
    for text in ["0.6x0.3", "0.6 x 0.3", "0,6 X 0,3", "0.6×0.3", "F 0.6 x 0.3", "f0.6x0.3", "DIN 509 - F 0.6 x 0.3", "ISO 18388 - F 0.6 x 0.3"] {
        let (letter, r, t1) = read_name(text).unwrap_or_else(|| panic!("{text}"));
        assert!((r - 0.6).abs() < 1e-12 && (t1 - 0.3).abs() < 1e-12, "{text}");
        assert!(letter.is_none() || letter == Some(F), "{text}");
        assert_eq!(by_numbers(F, r, t1).map(|s| (s.name, s.series)), Some(("0.6x0.3", 2)), "{text}");
    }
    assert_eq!(read_name("G 0.4 x 0.2").map(|(letter, ..)| letter), Some(Some(G)));
    assert_eq!(by_numbers(G, 1.0, 0.4), None);
    assert_eq!(by_numbers(E, 1.0, 0.4).map(|s| s.label()), Some("1 x 0.4".to_string()));
    for text in ["", "auto", "0.6", "x", "0.6x", "Fx0.3", "nanxnan", "infx1"] {
        assert!(read_name(text).is_none_or(|(_, r, t1)| by_numbers(F, r, t1).is_none()), "{text}");
    }
}

/// F: the face height `g` the shape comes to from r, t2, the 8° flank and the round tangent to both is the
/// table's to 0.05 mm (the table gives g for information, rounded). E: table 3's chamfer of the hub is the rise
/// of the round above the shaft, r - t1, with r at its upper tolerance, +0.1.
#[test]
fn the_face_heights_and_the_hubs_chamfers_agree_with_the_shapes() {
    for s in sizes_of(E) {
        let n = |form: Form, r: f64| Numbers {
            form,
            shaft_radius: 50.0,
            radius: r,
            depth: s.depth,
            width: s.width,
            face_depth: s.face_depth,
            room: 60.0,
            shoulder_radius: 70.0,
        };
        let f = section(&n(Form::F, s.radius)).unwrap();
        let g = f.face_height.unwrap();
        assert!((g - s.face_height).abs() <= 0.05, "F {}: g {g} against {}", s.name, s.face_height);
        let a_e = s.radius - s.depth + 0.1;
        assert!((s.mating_chamfer(E) - a_e).abs() < 1e-9, "E {}: a {} against {a_e}", s.name, s.mating_chamfer(E));
        let rise = section(&n(Form::F, s.radius + 0.1)).unwrap().rise;
        let gap = s.mating_chamfer(F) - rise;
        assert!((-1e-9..0.05).contains(&gap), "F {}: a {} against the rise {rise}", s.name, s.mating_chamfer(F));
    }
    for s in sizes_of(G).chain(sizes_of(H)) {
        let form = if s.forms == SizeForms::G { Form::G } else { Form::H };
        let made = section(&Numbers {
            form,
            shaft_radius: 50.0,
            radius: s.radius,
            depth: s.depth,
            width: 0.0,
            face_depth: s.face_depth,
            room: 60.0,
            shoulder_radius: 70.0,
        })
        .unwrap();
        assert!((made.width - s.width).abs() <= 0.05, "{}: f {}", s.name, made.width);
        assert!((made.face_height.unwrap() - s.face_height).abs() <= 0.05, "{}: g {:?}", s.name, made.face_height);
        assert_eq!(s.mating[0], s.mating[1], "{}: one chamfer", s.name);
    }
}
