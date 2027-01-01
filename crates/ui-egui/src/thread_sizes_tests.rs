use super::*;
use serde_json::json;

fn row(name: &str, designation: &str) -> serde_json::Value {
    json!({"name": name, "designation": designation})
}

/// A saved size keeps only a custom thread of numbers the thread service reads: a parameter in it
/// would mean another thread, or none, in another design, and a standard size is no custom thread.
/// Rows that break that, repeat a name (ignoring case) or come past the 64th are dropped one by
/// one, never the whole library, and unknown fields of a newer version are kept.
#[test]
fn a_saved_library_keeps_only_custom_threads_of_numbers() {
    let mut rows = vec![
        row("Printed M10", "Custom 10x1.5x90"),
        row("printed m10", "Custom 12x1.5x90"),
        row("Parametric", "'Custom ' + number((D + 0 mm) / 1 mm, 6) + 'x1.5x60'"),
        row("Standard", "M10"),
        row("Too coarse", "Custom 3x5x60"),
        row(" padded", "Custom 8x1x60"),
        json!(null),
        json!({"name": "Newer", "designation": "Custom 20x2x60", "fit": "loose"}),
    ];
    rows.extend((0..80).map(|i| row(&format!("S{i}"), "Custom 6x1x60")));
    let library: Library = serde_json::from_value(json!(rows)).unwrap();
    let names: Vec<&str> = library.0.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names.first().copied(), Some("Printed M10"));
    assert!(names.contains(&"Newer"));
    for refused in ["printed m10", "Parametric", "Standard", "Too coarse", " padded"] {
        assert!(!names.contains(&refused), "{refused} must be dropped");
    }
    // 64 rows were read: eight before S0 (two of them kept), then S0 to S55.
    assert_eq!(names.len(), 2 + 56);
    let saved = serde_json::to_value(&library).unwrap();
    assert_eq!(saved[1]["fit"], "loose", "a newer version's field survives a round trip");
    assert_eq!(library.recall("Newer"), Err(UNSUPPORTED));
    assert_eq!(library.recall("PRINTED M10"), Ok("Custom 10x1.5x90"));
}

/// Save, overwrite and rename refuse what the library could not read back, and leave it as it was.
#[test]
fn saving_renaming_and_overwriting_keep_the_library_readable() {
    let mut library = Library::default();
    assert_eq!(library.save("Loose M8", None), Err(INVALID_VALUES), "rows that make no thread are not saved");
    library.save("Loose M8", Some("Custom 8x1.25x60".into())).unwrap();
    assert_eq!(library.save("LOOSE m8", Some("Custom 8x1x60".into())), Err(NAME_EXISTS));
    assert_eq!(library.save("Tr", Some("M8".into())), Err(INVALID_VALUES));
    assert_eq!(library.save("bad\nname", Some("Custom 8x1x60".into())), Err(INVALID_NAME));
    library.save("Printed", Some("Custom 8x1.25x90".into())).unwrap();
    assert_eq!(library.rename("Printed", "loose m8"), Err(NAME_EXISTS));
    library.rename("Printed", "Printed 90").unwrap();
    assert!(library.modified("Printed 90", Some("Custom 8x1.5x90")));
    assert!(!library.modified("Printed 90", Some("Custom 8x1.25x90")));
    assert_eq!(library.overwrite("Printed 90", Some("M8".into())), Err(INVALID_VALUES));
    library.overwrite("Printed 90", Some("Custom 8x1.5x90".into())).unwrap();
    let back: Library = serde_json::from_value(serde_json::to_value(&library).unwrap()).unwrap();
    assert_eq!(back, library, "everything saved reads back");
    assert_eq!(back.recall("Printed 90"), Ok("Custom 8x1.5x90"));
}

#[test]
fn pending_rename_refuses_a_size_replaced_under_the_same_name() {
    let mut library = Library::default();
    library.save("Shared", Some("Custom 8x1.25x60".into())).unwrap();
    let expected = serde_json::to_value(&library.0[0]).unwrap();
    library.remove("Shared");
    library.save("Shared", Some("Custom 10x1.5x60".into())).unwrap();
    assert_eq!(library.rename_matching("Shared", "Renamed", Some(&expected)), Err(MISSING));
    assert_eq!(library.recall("Shared"), Ok("Custom 10x1.5x60"));
    assert_eq!(library.recall("Renamed"), Err(MISSING));
}

/// The rows of a parametric custom thread are saved as the numbers they come to now, so the size
/// is the same thread in a design without that parameter; a row that is no length (a parameter
/// the design lacks) gives nothing to save.
#[test]
fn rows_with_a_parameter_are_saved_as_their_numbers() {
    let mut doc = Document::default();
    doc.set_param("D", "10 mm", Some("mm"), None).unwrap();
    let mut rows = crate::dialogs_thread::CustomRows::of("Custom 6x1x60").unwrap();
    rows.diameter = "D".into();
    rows.pitch = "1.5 mm".into();
    assert_eq!(rows.portable(&doc).as_deref(), Some("Custom 10x1.5x60"));
    rows.pitch = "P".into();
    assert_eq!(rows.portable(&doc), None);
}
