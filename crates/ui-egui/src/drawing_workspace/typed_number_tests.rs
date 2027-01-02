//! Every number field of the drawing panels takes a decimal comma as well as a point, as a numeric
//! keypad types either: they all read what is typed with [`crate::ui_kit::parse_number`] (#22084), a
//! length that takes a unit with [`crate::length_input::typed`], which reads a bare number with it.

use super::{detail, gdt, margins, note, panels, parts_list, placed_symbol, placement};

/// Each panel's file with what its fields read `typed` as.
fn fields(typed: &str) -> Vec<(&'static str, Vec<(&'static str, Option<f64>)>)> {
    vec![
        ("detail.rs", detail::typed_numbers(typed)),
        ("gdt.rs", gdt::typed_numbers(typed)),
        ("margins.rs", margins::typed_numbers(typed)),
        ("note.rs", note::typed_numbers(typed)),
        ("panels.rs", panels::typed_numbers(typed)),
        ("parts_list.rs", parts_list::typed_numbers(typed)),
        ("placed_symbol.rs", placed_symbol::typed_numbers(typed)),
        ("placement.rs", placement::typed_numbers(typed)),
    ]
}

#[test]
fn every_drawing_number_field_takes_a_decimal_comma() {
    for typed in ["40,5", "40.5", " 40,5 "] {
        for (file, fields) in fields(typed) {
            for (field, read) in fields {
                assert!(read.is_some_and(|value| (value - 40.5).abs() < 1e-9), "{file}, {field}: `{typed}` reads {read:?}");
            }
        }
    }
    for typed in ["1.234,5", "4,0,5", "ten", ""] {
        for (file, fields) in fields(typed) {
            assert!(fields.iter().all(|(_, read)| read.is_none()), "{file}: `{typed}` is no number, {fields:?}");
        }
    }
}

/// So do the scale fields, the sheet's and a view's, which read theirs with [`panels::typed_scale`] (a
/// new view's too, in the test of its scale list): what a comma drawing prints, `1:2,5`, can be typed
/// back (#22084).
#[test]
fn every_drawing_scale_field_takes_a_decimal_comma() {
    for (typed, scale) in [("1:2,5", "1:2.5"), (" 2,5 ", "2.5"), ("1:2.5", "1:2.5")] {
        let scale = scale.parse::<solidcraft_engine::geom::drawing_view::Scale>().unwrap();
        for (field, read) in [("sheet", panels::typed_scale(typed)), ("view", panels::typed_view_scale(typed))] {
            assert_eq!(read, Some(scale), "{field}: `{typed}`");
        }
    }
    assert_eq!(panels::typed_scale("1:2,5,1"), None);
}

/// A field added to a panel is in the list above: each reading of a typed number in the panels' files
/// is one of its fields, and none reads one another way.
#[test]
fn every_drawing_number_field_is_in_the_list() {
    let listed: std::collections::BTreeMap<&str, usize> = fields("40,5").into_iter().map(|(file, fields)| (file, fields.len())).collect();
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/drawing_workspace");
    let mut seen = 0;
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        if !name.ends_with(".rs") || name.ends_with("_tests.rs") {
            continue;
        }
        // A checkout on Windows ends its lines in CRLF.
        let source = std::fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
        let shipped = source.split("\n#[cfg(test)]\nmod ").next().unwrap();
        for (at, line) in shipped.lines().enumerate() {
            let other = ["parse::<f64>", "parse::<f32>", "parse::<Scale>", ".parse()"].iter().any(|way| line.contains(way));
            assert!(!other, "{name}:{}: read a typed number with ui_kit::parse_number, which takes a decimal comma: {}", at + 1, line.trim());
        }
        let reads = shipped.matches("parse_number(").count() + shipped.matches("length_input::typed(").count();
        assert_eq!(reads, listed.get(name.as_str()).copied().unwrap_or(0), "{name}: list each number field in its typed_numbers");
        seen += reads;
    }
    assert_eq!(seen, listed.values().sum::<usize>());
}
