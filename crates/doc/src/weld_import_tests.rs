use super::*;

fn errors(text: &str) -> Vec<String> {
    read_points(text.as_bytes()).expect_err("the file must be refused").iter().map(ToString::to_string).collect()
}

#[test]
fn a_file_of_points_reads_in_any_column_order() {
    let text = "\u{feff}external_id,x_mm,y_mm,z_mm,diameter_mm\r\nSP001,25.0,40.0,2.0,5.0\r\n\r\nSP002,65,40,2,5\r\n";
    let points = read_points(text.as_bytes()).unwrap();
    assert_eq!(points.len(), 2);
    assert_eq!((points[0].row, points[0].external_id.as_deref(), points[0].point, points[0].diameter), (2, Some("SP001"), [25.0, 40.0, 2.0], 5.0));
    assert_eq!(points[1].row, 4, "a blank line is left out and still counted");
    let swapped = "diameter_mm,z_mm,sheets,y_mm,x_mm,top_sheet\n5,2,\"Inner; Brace\",40,25,Outer\n";
    let points = read_points(swapped.as_bytes()).unwrap();
    assert_eq!(points[0].point, [25.0, 40.0, 2.0]);
    assert_eq!((points[0].top_sheet.as_deref(), points[0].sheets.clone()), (Some("Outer"), vec!["Inner".to_string(), "Brace".to_string()]));
    assert_eq!(points[0].external_id, None);
    // spaces round an id or a name are not part of it, in a quoted cell either
    let spaced = "external_id,x_mm,y_mm,z_mm,diameter_mm,top_sheet,sheets\n\" SP007 \", 1 , 2 ,3,5,\" Outer \",\" Inner ; Brace \"\n";
    let points = read_points(spaced.as_bytes()).unwrap();
    assert_eq!((points[0].external_id.as_deref(), points[0].top_sheet.as_deref()), (Some("SP007"), Some("Outer")));
    assert_eq!((points[0].sheets.clone(), points[0].point), (vec!["Inner".to_string(), "Brace".to_string()], [1.0, 2.0, 3.0]));
}

#[test]
fn a_file_saved_as_csv_macintosh_reads() {
    let points = read_points(b"x_mm,y_mm,z_mm,diameter_mm\r1,2,3,5\r4,5,6,5\r").unwrap();
    assert_eq!(points.iter().map(|p| (p.row, p.point)).collect::<Vec<_>>(), [(2, [1.0, 2.0, 3.0]), (3, [4.0, 5.0, 6.0])]);
}

#[test]
fn a_pasted_minus_reads_like_a_typed_one() {
    let typed = "external_id,x_mm,y_mm,z_mm,diameter_mm,top_sheet\nSP-1,-25.5,-4e-1,0,5,A-B\n";
    let pasted = typed.replace("-25.5,-4e-1", "−25.5,–4e−1").replace("SP-1", "SP−1");
    let points = read_points(pasted.as_bytes()).unwrap();
    assert_eq!(points[0].point, [-25.5, -0.4, 0.0]);
    assert_eq!(points[0].point, read_points(typed.as_bytes()).unwrap()[0].point);
    assert_eq!(points[0].external_id.as_deref(), Some("SP−1"), "a name keeps its characters");
}

#[test]
fn a_point_becomes_a_resistance_spot_with_the_given_diameter_only() {
    let settings = spot_settings([1.0, 2.0, 3.0], 5.0);
    assert_eq!((settings.weld_type.as_str(), settings.process.as_deref()), ("spot", Some("21")));
    assert_eq!(settings.size.iter().map(|(k, v)| (k.as_str(), *v)).collect::<Vec<_>>(), [("d", 5.0)]);
    assert_eq!(settings.picks["point"][0].point, Some([1.0, 2.0, 3.0]));
    assert!(!settings.picks.contains_key("area"), "named sheets are found by the importing command");
    settings.validate().unwrap();
}

#[test]
fn the_header_must_name_the_columns() {
    assert_eq!(errors(""), ["the file is empty: it needs a header row"]);
    assert_eq!(errors("x_mm,y_mm,z_mm,diameter_mm\n"), ["the file has a header row and no points"]);
    assert_eq!(errors("x_mm,y_mm,z_mm\n1,2,3\n"), ["row 1, `diameter_mm`: the column is missing"]);
    assert_eq!(errors("x_mm,y_mm,z_mm,diameter_mm,x_mm\n1,2,3,4,5\n"), ["row 1, `x_mm`: the column is there twice"]);
    let unknown = errors("x_mm,y_mm,z_mm,diameter\n1,2,3,4\n");
    assert!(unknown[0].starts_with("row 1: unknown column `diameter`"), "{unknown:?}");
}

#[test]
fn every_bad_cell_is_reported_with_its_row_and_column() {
    let text = "external_id,x_mm,y_mm,z_mm,diameter_mm\nA,1,2,3,\nB,nan,2 mm,inf,5\nC,1,2,3,0\nD,1e9,2,3,5\nE,\"1,5\",2,3,5\nF,1,2,3,5,6\n";
    let found = errors(text);
    assert_eq!(found[0], "row 2, `diameter_mm`: the value is missing");
    assert_eq!(found[1], "row 3, `x_mm`: `nan` is not a finite number");
    assert!(found[2].starts_with("row 3, `y_mm`: `2 mm` is not a number"), "{found:?}");
    assert_eq!(found[3], "row 3, `z_mm`: `inf` is not a finite number");
    assert!(found[4].starts_with("row 4, `diameter_mm`: size values must be between"), "the record's own limit: {found:?}");
    assert!(found[5].starts_with("row 5: a pick accepts"), "the record's own coordinate limit: {found:?}");
    assert!(found[6].starts_with("row 6, `x_mm`: `1,5` is not a number"), "a decimal comma: {found:?}");
    assert_eq!(found[7], "row 7: the row has 6 cells and the header 5");
    assert_eq!(found.len(), 8);
}

#[test]
fn hostile_files_are_refused_without_a_panic() {
    assert!(read_points(&[0xff, 0xfe, b'x']).unwrap_err()[0].reason.starts_with("the file is not UTF-8 text"));
    assert_eq!(errors("x_mm,y_mm,z_mm,diameter_mm\n1,2,3,\"5\n"), ["row 2: a quote is opened and never closed"]);
    assert!(errors("x_mm,y_mm,z_mm,diameter_mm\n1,2,3,\"5\"x\n")[0].starts_with("row 2: a quoted cell"));
    let long = format!("x_mm,y_mm,z_mm,diameter_mm,external_id\n1,2,3,5,{}\n", "a".repeat(MAX_TEXT_BYTES + 1));
    assert!(errors(&long)[0].starts_with("row 2, `external_id`: the text must be at most"));
    assert_eq!(
        errors("x_mm,y_mm,z_mm,diameter_mm,sheets\n1,2,3,5,A;;B\n"),
        ["row 2, `sheets`: a sheet's name is empty: separate the names with one `;`"]
    );
    for junk in ["\"", ",,,,", "\n\n\n", "x_mm\n\"\"\"", "\u{feff}", "x_mm,y_mm,z_mm,diameter_mm\n,,,\n"] {
        assert!(read_points(junk.as_bytes()).is_err(), "{junk:?}");
    }
}
