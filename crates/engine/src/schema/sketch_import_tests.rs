use serde_json::{Value, json};
use solidcraft_io::MAX_DRAWING_BYTES;

use super::{
    AirfoilInserted, DrawingBoundsParams, DrawingBoundsResult, DrawingInserted, ExportDxfParams, ExportDxfResult, InsertAirfoilParams,
    InsertDxfParams, InsertSvgParams,
};
use crate::Session;
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

/// A 30 x 20 rectangle as DXF lines.
const DXF: &str = "0\nSECTION\n2\nENTITIES\n0\nLINE\n10\n0\n20\n0\n11\n30\n21\n0\n0\nLINE\n10\n30\n20\n0\n11\n30\n21\n20\n0\nLINE\n10\n30\n20\n20\n11\n0\n21\n20\n0\nLINE\n10\n0\n20\n20\n11\n0\n21\n0\n0\nENDSEC\n0\nEOF\n";

const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="10mm" viewBox="0 0 20 10"><rect x="0" y="0" width="20" height="10"/><text x="2" y="5" font-size="3">Hi</text></svg>"#;

/// A six-point section with an open trailing edge, as a Selig file.
const DAT: &str = "Six\n1 0.002\n0.5 0.06\n0.1 0.04\n0 0\n0.1 -0.03\n0.5 -0.04\n1 -0.002\n";

/// An SVG with geometry but no sheet: no viewBox, no width and no height.
const SVG_NO_SHEET: &str = r#"<svg xmlns="http://www.w3.org/2000/svg"><rect x="1" y="1" width="4" height="3"/></svg>"#;

/// An SVG that names no size is read at 96 dpi: one of its user units is this many mm, which is
/// what `solidcraft_io` scales by.
const PX_MM: f64 = 25.4 / 96.0;

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-12508-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn schemas_and_the_key_check_agree() {
    let insert = [
        "align",
        "angle",
        "at",
        "dpi",
        "fixed",
        "height",
        "name",
        "path",
        "plane",
        "scale",
        "simplify",
        "size_from",
        "sketch",
        "text",
        "tolerance",
        "width",
    ];
    assert_keys(input_schema_for::<InsertDxfParams>(), &insert);
    assert_keys(input_schema_for::<InsertSvgParams>(), &insert);
    assert_keys(
        input_schema_for::<InsertAirfoilParams>(),
        &["angle", "at", "chord", "flip", "format", "name", "path", "pivot", "plane", "sketch", "text", "tolerance"],
    );
    assert_keys(input_schema_for::<ExportDxfParams>(), &["join", "layer", "layers", "path", "sketch", "units"]);
    assert_keys(input_schema_for::<DrawingBoundsParams>(), &["dpi", "fit", "format", "path", "text"]);
}

/// Strict gives the handlers' messages for the calls they refuse for a key (a missing `path` and
/// `text` included: the handler's words, not "is required"). The session has a sketch being edited.
#[test]
fn strict_keeps_todays_errors() {
    let too_big = "x".repeat(MAX_DRAWING_BYTES + 1);
    let mut cases: Vec<(&str, Value)> = vec![
        ("sketch.insert_dxf", json!({})),
        ("sketch.insert_dxf", json!({"path": ""})),
        ("sketch.insert_dxf", json!({"path": "  "})),
        ("sketch.insert_dxf", json!({"path": 5})),
        ("sketch.insert_dxf", json!({"path": null})),
        ("sketch.insert_dxf", json!({"path": "x".repeat(4096)})),
        ("sketch.insert_dxf", json!({"text": too_big})),
        ("sketch.insert_svg", json!({})),
        ("sketch.insert_svg", json!({"path": " "})),
        ("sketch.insert_svg", json!({"text": null})),
        ("sketch.drawing_bounds", json!({})),
        ("sketch.drawing_bounds", json!({"path": ""})),
        ("sketch.drawing_bounds", json!({"path": "  "})),
        ("sketch.drawing_bounds", json!({"path": 5})),
        ("sketch.drawing_bounds", json!({"path": null})),
        ("sketch.drawing_bounds", json!({"path": "x".repeat(4096)})),
        ("sketch.drawing_bounds", json!({"text": too_big})),
        ("sketch.drawing_bounds", json!({"text": null})),
        ("sketch.export_dxf", json!({"sketch": true})),
        ("sketch.export_dxf", json!({"sketch": [1]})),
        ("sketch.export_dxf", json!({"sketch": -1})),
        ("sketch.export_dxf", json!({"sketch": 1.5})),
        // The airfoil insert reads `text` or `path` first, then `chord` and the rest, so a case
        // puts one bad key after a good source and chord (serde reads the keys in order).
        ("sketch.insert_airfoil", json!({"chord": 100, "path": ""})),
        ("sketch.insert_airfoil", json!({"chord": 100, "path": "  "})),
        ("sketch.insert_airfoil", json!({"chord": 100, "path": 5})),
        ("sketch.insert_airfoil", json!({"chord": 100, "path": "x".repeat(4096)})),
        ("sketch.insert_airfoil", json!({"chord": 100, "text": "x".repeat(solidcraft_io::MAX_AIRFOIL_BYTES + 1)})),
        ("sketch.insert_airfoil", json!({"chord": 0, "text": DAT})),
        ("sketch.insert_airfoil", json!({"chord": -5, "text": DAT})),
        ("sketch.insert_airfoil", json!({"chord": null, "text": DAT})),
        ("sketch.insert_airfoil", json!({"chord": "wide", "text": DAT})),
        ("sketch.insert_airfoil", json!({"chord": [1], "text": DAT})),
        ("sketch.insert_airfoil", json!({"chord": 100, "pivot": "x", "text": DAT})),
        ("sketch.insert_airfoil", json!({"chord": 100, "pivot": null, "text": DAT})),
        ("sketch.insert_airfoil", json!({"chord": 100, "pivot": [0.25], "text": DAT})),
        ("sketch.insert_airfoil", json!({"angle": "x", "chord": 100, "text": DAT})),
        ("sketch.insert_airfoil", json!({"angle": null, "chord": 100, "text": DAT})),
        ("sketch.insert_airfoil", json!({"chord": 100, "flip": "yes", "text": DAT})),
        ("sketch.insert_airfoil", json!({"chord": 100, "flip": 1, "text": DAT})),
        ("sketch.insert_airfoil", json!({"chord": 100, "format": "csv", "text": DAT})),
        ("sketch.insert_airfoil", json!({"chord": 100, "format": 5, "text": DAT})),
        ("sketch.insert_airfoil", json!({"chord": 100, "sketch": true, "text": DAT})),
        ("sketch.insert_airfoil", json!({"chord": 100, "sketch": 1.5, "text": DAT})),
    ];
    for (id, text) in [("sketch.insert_dxf", DXF), ("sketch.insert_svg", SVG)] {
        for extra in [
            json!({"width": 0}),
            json!({"width": -2}),
            json!({"width": null}),
            json!({"width": "wide"}),
            json!({"width": [1]}),
            json!({"height": 0}),
            json!({"height": null}),
            json!({"height": true}),
            json!({"angle": "x"}),
            json!({"angle": null}),
            json!({"angle": {}}),
            json!({"align": "left"}),
            json!({"align": "Center"}),
            json!({"align": ""}),
            json!({"sketch": true}),
            json!({"sketch": null, "width": 0}),
            json!({"sketch": [1]}),
            json!({"sketch": 1.5}),
        ] {
            let mut p = json!({"text": text});
            p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            cases.push((id, p));
        }
    }
    assert_strict_keeps_todays_errors(&cases);
}

/// The same refusals for a sketch that is named but doesn't exist, a width the drawing can't
/// give (a drawing with no width to size is refused by the handler alone), and the export's
/// options, which the handler reads only once a sketch is being edited.
#[test]
fn strict_keeps_the_handlers_own_refusals() {
    // A vertical line has no width to size.
    let vertical = "0\nSECTION\n2\nENTITIES\n0\nLINE\n10\n0\n20\n0\n11\n0\n21\n9\n0\nENDSEC\n0\nEOF\n";
    for (id, p) in [
        ("sketch.insert_dxf", json!({"text": DXF, "sketch": "Nope"})),
        ("sketch.insert_dxf", json!({"text": DXF, "sketch": 9999})),
        ("sketch.insert_dxf", json!({"text": vertical, "width": 10})),
        ("sketch.insert_dxf", json!({"text": "0\nEOF\n"})),
        ("sketch.export_dxf", json!({"sketch": "Nope"})),
        ("sketch.export_dxf", json!({"sketch": 9999})),
        ("sketch.export_dxf", json!({"units": 5})),
        ("sketch.export_dxf", json!({"units": "Yard"})),
        ("sketch.export_dxf", json!({"layer": 1})),
        ("sketch.export_dxf", json!({"layers": "all"})),
        ("sketch.export_dxf", json!({"layers": true})),
        ("sketch.export_dxf", json!({"join": "yes"})),
        ("sketch.drawing_bounds", json!({"text": "0\nEOF\n", "format": "dxf"})),
        ("sketch.drawing_bounds", json!({"text": "<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>"})),
        // With `text` and no `format` there is no file name to go by, so the drawing is read as
        // an SVG: a DXF given that way is refused, today and in strict.
        ("sketch.drawing_bounds", json!({"text": DXF})),
        ("sketch.drawing_bounds", json!({"path": "no-such-drawing-15973.dxf"})),
        ("sketch.drawing_bounds", json!({"text": SVG, "format": "dxf"})),
        ("sketch.drawing_bounds", json!({"text": DXF, "format": "png"})),
    ] {
        let error = |level: ParamCheck| {
            let mut s = Session { param_check: level, ..Session::default() };
            s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
            s.execute(id, &p).err().map(|e| e.to_string())
        };
        let off = error(ParamCheck::Off);
        assert!(off.is_some(), "{id} {p} should fail today");
        assert_eq!(error(ParamCheck::Strict), off, "{id} {p}");
    }
}

/// The types read each key as the handler does: keys it never reads in a call are not read by the
/// contract either, and the ones it reads fail with its words.
#[test]
fn the_types_read_like_the_handler() {
    let reads = |p: Value| serde_json::from_value::<InsertDxfParams>(p).is_ok();
    let issues = |p: Value| crate::schema::issues("sketch.insert_svg", &p).into_iter().map(|i| i.message).collect::<Vec<_>>();
    // `path` is not read when `text` is given; `height` not when `width` is; `scale` not when
    // either is.
    assert!(reads(json!({"text": "x", "path": 5})) && reads(json!({"text": "x", "path": ""})));
    assert!(reads(json!({"width": 5, "height": "x", "scale": "y"})) && reads(json!({"width": 5, "height": null})));
    assert!(reads(json!({"height": 5, "scale": "y"})) && reads(json!({"height": 5, "scale": null})));
    assert!(reads(json!({"path": "a.dxf", "scale": 2, "tolerance": 0.01, "at": [1, 2], "angle": 90, "align": "center"})));
    assert!(reads(json!({"text": "x", "at": {"x": 1, "y": 2}, "angle": 720.5, "width": 1e12, "scale": 0, "tolerance": -1})));
    // They are read when the handler reads them.
    // Stricter than the handler, which reads a `text` that isn't text as left out.
    assert!(!reads(json!({"text": 5, "path": "a.dxf"})) && !reads(json!({"path": "a.dxf", "scale": "y"})));
    assert!(!reads(json!({"path": ""})) && !reads(json!({"path": 5, "scale": 1})));
    assert!(!reads(json!({"text": "x", "height": 0})) && !reads(json!({"text": "x", "height": "x", "scale": 2})));
    assert!(!reads(json!({"text": "x", "width": null, "height": 5})) && !reads(json!({"text": "x", "scale": "y", "width": 0})));
    // Only while no sketch is being edited does `plane` or `name` matter, which the check can't
    // see: they take anything.
    assert!(reads(json!({"text": "x", "plane": 5, "name": [1]})) && reads(json!({"text": "x", "plane": null, "name": null})));
    assert_eq!(issues(json!({"text": "x", "width": 0})), ["`width` must be a positive number (mm)"]);
    assert_eq!(issues(json!({"text": "x", "height": -1})), ["`height` must be a positive number (mm)"]);
    assert_eq!(issues(json!({"text": "x", "angle": "1"})), ["`angle` must be a number (degrees)"]);
    assert_eq!(issues(json!({"text": "x", "align": "left"})), ["`align` must be \"origin\" or \"center\""]);
    assert_eq!(issues(json!({"text": "x", "size_from": "sheet"})), ["`size_from` must be \"geometry\" or \"viewbox\""]);
    assert!(issues(json!({"text": "x", "size_from": "viewbox", "fixed": true})).is_empty());
    assert_eq!(issues(json!({"text": "x", "fixed": "yes"})).len(), 1);
    assert_eq!(issues(json!({"path": " "})), ["give `path` or `text`"]);
    assert_eq!(issues(json!({"text": "x", "sketch": true})), ["`sketch` must be an id or a name"]);
    assert_eq!(issues(json!({"text": "x", "wdth": 5})), ["unknown key `wdth`; did you mean `width`?"]);
    assert!(issues(json!({"text": "x", "width": 5, "height": "x", "path": 5})).is_empty());
    let airfoil = |p: Value| serde_json::from_value::<InsertAirfoilParams>(p).is_ok();
    let airfoil_issues = |p: Value| crate::schema::issues("sketch.insert_airfoil", &p).into_iter().map(|i| i.message).collect::<Vec<_>>();
    assert!(airfoil(json!({"text": "x", "chord": 100})) && airfoil(json!({"path": "a.dat", "chord": 0.5})));
    assert!(airfoil(json!({"text": "x", "path": 5, "chord": 100})) && airfoil(json!({"text": "x", "path": "", "chord": 100})));
    assert!(airfoil(
        json!({"text": "x", "chord": 100, "pivot": -0.5, "at": [1, 2], "angle": -3, "flip": true, "tolerance": 0.01, "format": "Lednicer"})
    ));
    assert!(airfoil(json!({"text": "x", "chord": 100, "plane": 5, "name": [1], "sketch": "S", "flip": null, "format": null, "tolerance": -1})));
    assert!(!airfoil(json!({"text": "x"})) && !airfoil(json!({"path": "", "chord": 100})) && !airfoil(json!({"path": 5, "chord": 100})));
    assert!(
        !airfoil(json!({"text": "x", "chord": 0})) && !airfoil(json!({"text": "x", "chord": "100"})) && !airfoil(json!({"text": "x", "chord": null}))
    );
    assert!(!airfoil(json!({"text": "x", "chord": 100, "pivot": null})) && !airfoil(json!({"text": "x", "chord": 100, "flip": "yes"})));
    assert!(!airfoil(json!({"text": "x", "chord": 100, "format": "dat"})) && !airfoil(json!({"text": "x", "chord": 100, "at": [1]})));
    assert_eq!(airfoil_issues(json!({"text": "x"})), ["`chord` is required"]);
    assert_eq!(airfoil_issues(json!({"text": "x", "chord": -1})), ["`chord` must be a positive number (mm)"]);
    assert_eq!(airfoil_issues(json!({"text": "x", "chord": 1, "pivot": "x"})), ["`pivot` must be a number (a share of the chord)"]);
    assert_eq!(airfoil_issues(json!({"text": "x", "chord": 1, "flip": 0})), ["`flip` must be true or false"]);
    assert_eq!(airfoil_issues(json!({"text": "x", "chord": 1, "format": "csv"})), ["`format` must be \"selig\" or \"lednicer\""]);
    assert_eq!(airfoil_issues(json!({"path": " ", "chord": 1})), ["give `path` or `text`"]);
    assert_eq!(airfoil_issues(json!({"text": "x", "chord": 1, "chrd": 5})), ["unknown key `chrd`; did you mean `chord`?"]);
    let export = |p: Value| serde_json::from_value::<ExportDxfParams>(p).is_ok();
    assert!(export(json!({})) && export(json!({"sketch": null, "path": null})) && export(json!({"sketch": "S", "path": ""})));
    assert!(export(json!({"sketch": 3, "path": "a.dxf"})) && !export(json!({"sketch": true})) && !export(json!({"path": 5})));
}

/// What the schemas take: a drawing from `path` or `text`, and the keys' own shapes.
#[test]
fn the_schemas_take_what_the_handlers_read() {
    let takes = |schema: schemars::Schema, cases: &[(Value, bool)]| {
        let schema = schema.as_value();
        for (p, takes) in cases {
            assert_eq!(conforms(schema, schema, p), *takes, "{p}");
        }
    };
    for schema in [input_schema_for::<InsertDxfParams>(), input_schema_for::<InsertSvgParams>()] {
        takes(
            schema,
            &[
                (json!({"text": "x"}), true),
                (json!({"path": "a.svg", "at": [1, 2], "scale": 2, "angle": 45, "align": "center", "tolerance": 0.01}), true),
                (json!({"text": "x", "width": 40, "plane": "XZ", "name": "Logo", "sketch": "Sketch1"}), true),
                (json!({"text": "x", "plane": {"origin": [0, 0, 1], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "sketch": 4}), true),
                (json!({}), false),
                (json!({"width": 40}), false),
                (json!({"text": "x", "width": 0}), false),
                (json!({"text": "x", "height": -1}), false),
                (json!({"text": "x", "angle": "x"}), false),
                (json!({"text": "x", "align": "left"}), false),
                (json!({"text": "x", "at": [1]}), false),
                (json!({"text": "x", "wdth": 5}), false),
                (json!({"path": "x".repeat(4096)}), false),
                (json!({"text": "x", "path": " "}), true),
                // Unread keys take anything, as in the handler; read ones keep their shapes.
                (json!({"text": "x", "path": 5}), true),
                (json!({"text": "x", "width": 5, "height": -1}), true),
                (json!({"text": "x", "width": 5, "scale": "y"}), true),
                (json!({"text": "x", "height": 5, "scale": "y"}), true),
                (json!({"path": 5}), false),
                (json!({"text": "x", "height": "x", "scale": 2}), false),
                (json!({"text": "x", "scale": "y"}), false),
            ],
        );
    }
    // A `path` read without `text` is not blank (`conforms` doesn't check patterns).
    for schema in [input_schema_for::<InsertDxfParams>(), input_schema_for::<InsertSvgParams>()] {
        let read_path = &schema.as_value()["anyOf"][1]["properties"]["path"];
        assert_eq!(read_path["pattern"], json!(crate::schema::types::not_blank_pattern()));
    }
    takes(
        input_schema_for::<InsertAirfoilParams>(),
        &[
            (json!({"text": "x", "chord": 100}), true),
            (
                json!({"path": "a.dat", "chord": 100, "pivot": 0.25, "at": [1, 2], "angle": 5, "flip": true, "tolerance": 0.01, "format": "selig"}),
                true,
            ),
            (json!({"text": "x", "chord": 100, "plane": "XZ", "name": "Root", "sketch": "Sketch1"}), true),
            (json!({}), false),
            (json!({"chord": 100}), false),
            (json!({"text": "x"}), false),
            (json!({"text": "x", "chord": 0}), false),
            (json!({"text": "x", "chord": "100"}), false),
            (json!({"text": "x", "chord": 100, "flip": "yes"}), false),
            (json!({"text": "x", "chord": 100, "at": [1]}), false),
            (json!({"text": "x", "chord": 100, "chrd": 5}), false),
            (json!({"path": "x".repeat(4096), "chord": 100}), false),
            (json!({"text": "x", "path": 5, "chord": 100}), true),
        ],
    );
    let airfoil_schema = input_schema_for::<InsertAirfoilParams>();
    let read_path = &airfoil_schema.as_value()["anyOf"][1]["properties"]["path"];
    assert_eq!(read_path["pattern"], json!(crate::schema::types::not_blank_pattern()));
    takes(
        input_schema_for::<ExportDxfParams>(),
        &[
            (json!({}), true),
            (json!({"sketch": "S", "path": "a.dxf"}), true),
            (json!({"sketch": 2}), true),
            (json!({"sketch": true}), false),
            (json!({"file": "a.dxf"}), false),
        ],
    );
}

/// `sketch.drawing_bounds` answers with the box around the drawing, in millimetres, and with the
/// SVG's sheet when the file names one: the same JSON the handler built by hand before it built
/// its reply from `DrawingBoundsResult`. No `sheet` key for a DXF or for an SVG that says no
/// sheet; an SVG's y axis points down, so its boxes come back in SolidCraft's y-up ones, and its
/// user units are scaled by the size the file names (a file that names none is read at 96 dpi).
#[test]
fn drawing_bounds_replies_as_its_output_schema_says() {
    let dir = temp_dir("bounds");
    let sheet_file = dir.join("plate.svg");
    let plain_file = dir.join("nosheet.svg");
    std::fs::write(&sheet_file, SVG).unwrap();
    std::fs::write(&plain_file, SVG_NO_SHEET).unwrap();
    let (sheet_path, plain_path) = (sheet_file.to_string_lossy().into_owned(), plain_file.to_string_lossy().into_owned());
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let bounds = |s: &mut Session, p: Value| {
        let r = s.execute("sketch.drawing_bounds", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
        assert!(r.get("param_warnings").is_none(), "{p}: {r}");
        matches(output_schema_for::<DrawingBoundsResult>(), &r);
        // The session adds `created` to a `sketch.*` reply outside the handler; the schema
        // describes what the handler builds.
        let mut own = r.clone();
        own.as_object_mut().unwrap().remove("created");
        own
    };

    // A DXF, named as one: the box around its lines, and no sheet.
    let r = bounds(&mut s, json!({"text": DXF, "format": "dxf"}));
    assert_eq!(r, json!({"min": [0.0, 0.0], "max": [30.0, 20.0], "width": 30.0, "height": 20.0, "edges": 4}), "{r}");
    // An SVG with a viewBox: the box around its geometry, and the sheet the viewBox names. The
    // file's y axis points down, so both boxes come back in SolidCraft's y-up ones.
    let r = bounds(&mut s, json!({"text": SVG}));
    assert_eq!(r["sheet"], json!({"min": [0.0, -10.0], "max": [20.0, 0.0], "width": 20.0, "height": 10.0}), "{r}");
    assert_eq!(r["min"], json!([0.0, -10.0]), "{r}");
    assert_eq!(r["max"], json!([20.0, 0.0]), "{r}");
    assert_eq!((r["width"].as_f64(), r["height"].as_f64()), (Some(20.0), Some(10.0)), "{r}");
    // `text` wins, so the `path` next to it is never read: this is the SVG's box, not the file's.
    let r = bounds(&mut s, json!({"path": plain_path, "text": SVG}));
    assert_eq!(r["width"], json!(20.0), "{r}");
    // An SVG with no sheet named: no `sheet` key at all, and its user units read at 96 dpi,
    // because the file says no other size.
    let r = bounds(&mut s, json!({"path": plain_path}));
    assert_eq!(r["min"], json!([PX_MM, -4.0 * PX_MM]), "{r}");
    assert_eq!(r["max"], json!([5.0 * PX_MM, -PX_MM]), "{r}");
    assert!(r["width"].as_f64().is_some_and(|w| (w - 4.0 * PX_MM).abs() < 1e-9), "{r}");
    assert!(r["height"].as_f64().is_some_and(|h| (h - 3.0 * PX_MM).abs() < 1e-9), "{r}");
    assert!(r.get("sheet").is_none(), "{r}");
    // `format` says which reader the drawing is read with, in any case, and anything but `dxf`
    // reads an SVG; null reads as left out.
    for p in [
        json!({"path": sheet_path, "format": "SVG"}),
        json!({"path": sheet_path, "format": "not a format I know"}),
        json!({"path": sheet_path, "format": null}),
        json!({"text": DXF, "format": "dxf"}),
        json!({"text": DXF, "format": "DXF"}),
    ] {
        let r = bounds(&mut s, p);
        assert!(r["width"].as_f64().is_some_and(|w| w > 0.0), "{r}");
    }
    let r = bounds(&mut s, json!({"path": plain_path, "format": "SVG"}));
    assert!(r["width"].as_f64().is_some_and(|w| (w - 4.0 * PX_MM).abs() < 1e-9), "{r}");
    let _ = std::fs::remove_dir_all(&dir);

    // A misspelt key runs in warn and says so; the reply still matches. Strict refuses it, and so
    // does a `format` that is not text, which the handler would read as left out.
    let p = json!({"text": SVG, "frmats": "dxf"});
    let r = s.execute("sketch.drawing_bounds", &p).unwrap();
    assert!(r["param_warnings"].as_array().is_some_and(|w| w.iter().any(|m| m.as_str().is_some_and(|m| m.contains("`frmats`")))), "{r}");
    matches(output_schema_for::<DrawingBoundsResult>(), &r);
    s.param_check = ParamCheck::Strict;
    let error = s.execute("sketch.drawing_bounds", &p).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(error.contains("`frmats`"), "{error}");
    let error = s.execute("sketch.drawing_bounds", &json!({"text": DXF, "format": 5})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(error.contains("`format`"), "{error}");
}

fn matches(schema: schemars::Schema, r: &Value) {
    let schema = schema.as_value();
    assert!(conforms(schema, schema, r), "{r} doesn't match {schema}");
}

/// Every form of the three commands replies as its output schema says, in Warn without warnings;
/// the replies carry the keys they always had; a misspelt key gets its warning and the reply still
/// matches, and strict refuses it.
#[test]
fn replies_match_the_output_schema() {
    let dir = temp_dir("replies");
    let svg_file = dir.join("plate.svg");
    let dxf_file = dir.join("plate.dxf");
    std::fs::write(&svg_file, SVG).unwrap();
    std::fs::write(&dxf_file, DXF).unwrap();
    let (svg_path, dxf_path) = (svg_file.to_string_lossy().into_owned(), dxf_file.to_string_lossy().into_owned());
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let run = |s: &mut Session, id: &str, p: Value| {
        let r = s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
        assert!(r.get("param_warnings").is_none(), "{id} {p}: {r}");
        r
    };
    // The session adds `created` (the ids a sketch command made) to every `sketch.*` reply, outside
    // the handlers; it is not part of what they build.
    let keys = |r: &Value| {
        r.as_object().map(|o| o.keys().filter(|k| *k != "created").cloned().collect::<std::collections::BTreeSet<_>>()).unwrap_or_default()
    };
    let insert_keys: std::collections::BTreeSet<String> = ["created_sketch", "curves", "info", "sketch", "texts"].map(String::from).into();

    // A drawing fixed where it is put: the reply says how many points, and matches the schema.
    let r = run(&mut s, "sketch.insert_svg", json!({"text": SVG, "fixed": true, "size_from": "geometry"}));
    matches(output_schema_for::<DrawingInserted>(), &r);
    assert_eq!(r["fixed"], json!(4), "{r}");
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    // With no sketch being edited: a new one is made, on the plane and with the name given.
    let r = run(&mut s, "sketch.insert_dxf", json!({"text": DXF, "plane": "XZ", "name": "Plate", "at": [5, 5]}));
    matches(output_schema_for::<DrawingInserted>(), &r);
    assert_eq!(keys(&r), insert_keys, "{r}");
    assert_eq!((r["curves"].as_u64(), r["texts"].as_u64()), (Some(4), Some(0)), "{r}");
    assert_eq!(r["created_sketch"], r["sketch"], "{r}");
    // Exactly what the handler returned before it built its reply from the type.
    let mut handler_reply = r.clone();
    handler_reply.as_object_mut().unwrap().remove("created");
    assert_eq!(
        handler_reply,
        json!({"sketch": r["sketch"], "created_sketch": r["sketch"], "curves": 4, "texts": 0, "info": {"solved": true, "dof": 8}})
    );
    assert!(r["info"]["solved"].is_boolean() && r["info"]["dof"].is_u64(), "{r}");
    // With one: into it, and `plane` and `name` (of any kind) are not read.
    let id = s.active_sketch.unwrap();
    for p in [
        json!({"text": DXF, "path": 5, "plane": 7, "name": [1]}),
        json!({"text": DXF, "width": 60, "height": "x", "scale": "y", "angle": 90, "align": "center", "at": {"x": 1, "y": 2}}),
        json!({"text": DXF, "height": 10, "scale": "y", "tolerance": 0.01}),
        json!({"text": DXF, "scale": 2, "align": "origin", "sketch": id}),
        json!({"text": DXF, "sketch": s.doc.feature(id).map(|f| f.name.clone()).unwrap_or_default()}),
        json!({"path": dxf_path, "text": null, "sketch": null}),
    ] {
        let r = run(&mut s, "sketch.insert_dxf", p);
        matches(output_schema_for::<DrawingInserted>(), &r);
        assert_eq!(keys(&r), insert_keys);
        assert_eq!((r["sketch"].as_u64(), r["created_sketch"].clone(), r["curves"].as_u64()), (Some(id), Value::Null, Some(4)), "{r}");
    }
    let r = run(&mut s, "sketch.insert_svg", json!({"text": SVG, "angle": 15}));
    matches(output_schema_for::<DrawingInserted>(), &r);
    assert_eq!((r["curves"].as_u64(), r["texts"].as_u64()), (Some(4), Some(1)), "{r}");
    // The airfoil insert, into the sketch being edited and into a new one, from text and a file.
    let dat_file = dir.join("six.dat");
    std::fs::write(&dat_file, DAT).unwrap();
    let airfoil_keys: std::collections::BTreeSet<String> =
        ["bulge", "created_sketch", "curves", "deviation", "format", "info", "merged", "name", "points", "sketch", "te_gap", "trailing_edge"]
            .map(String::from)
            .into();
    for p in [
        json!({"text": DAT, "chord": 100}),
        json!({"text": DAT, "chord": 50, "pivot": 0.25, "at": {"x": 1, "y": 2}, "angle": 90, "flip": true, "tolerance": 0.01, "format": "Selig", "plane": 7, "name": [1], "path": 5}),
        json!({"path": dat_file.to_string_lossy(), "text": null, "chord": 100, "sketch": id, "flip": null, "format": null}),
    ] {
        let r = run(&mut s, "sketch.insert_airfoil", p);
        matches(output_schema_for::<AirfoilInserted>(), &r);
        assert_eq!(keys(&r), airfoil_keys, "{r}");
        assert_eq!((r["sketch"].as_u64(), r["created_sketch"].clone(), r["curves"].as_u64()), (Some(id), Value::Null, Some(2)), "{r}");
        assert_eq!((r["name"].as_str(), r["format"].as_str(), r["points"].as_u64()), (Some("Six"), Some("selig"), Some(7)), "{r}");
    }
    run(&mut s, "sketch.finish", json!({}));
    let r = run(&mut s, "sketch.insert_airfoil", json!({"text": DAT, "chord": 100, "plane": "XZ", "name": "Six"}));
    matches(output_schema_for::<AirfoilInserted>(), &r);
    assert_eq!(r["created_sketch"], r["sketch"], "{r}");
    assert_eq!(r["trailing_edge"], "open", "{r}");
    run(&mut s, "sketch.finish", json!({}));
    let r = run(&mut s, "sketch.insert_svg", json!({"path": svg_path, "width": 40, "align": "center", "at": [10, 10]}));
    assert_eq!(r["texts"], 1, "{r}");
    s.execute("sketch.finish", &json!({})).unwrap();
    let r = run(&mut s, "sketch.insert_svg", json!({"path": svg_path, "plane": "YZ"}));
    matches(output_schema_for::<DrawingInserted>(), &r);
    assert_ne!(r["created_sketch"], Value::Null, "{r}");
    s.execute("sketch.finish", &json!({})).unwrap();

    // Export: the text, or a file.
    let r = run(&mut s, "sketch.export_dxf", json!({"sketch": id}));
    matches(output_schema_for::<ExportDxfResult>(), &r);
    assert_eq!(keys(&r), ["dxf", "entities"].map(String::from).into(), "{r}");
    assert!(r["dxf"].as_str().is_some_and(|t| t.contains("ENTITIES")), "{r}");
    assert!(r["entities"].as_u64().is_some_and(|n| n >= 4), "{r}");
    let out = dir.join("out.dxf");
    let out_path = out.to_string_lossy().into_owned();
    let r = run(&mut s, "sketch.export_dxf", json!({"sketch": id, "path": out_path}));
    matches(output_schema_for::<ExportDxfResult>(), &r);
    assert_eq!(r["path"], json!(out_path), "{r}");
    assert_eq!(keys(&r), ["entities", "path"].map(String::from).into(), "{r}");
    assert!(std::fs::read_to_string(&out).unwrap().contains("ENTITIES"));
    // A blank `path` and a null `sketch` read as left out.
    s.execute("sketch.edit", &json!({"sketch": id})).unwrap();
    let r = run(&mut s, "sketch.export_dxf", json!({"sketch": null, "path": "  "}));
    assert!(r.get("dxf").is_some(), "{r}");
    matches(output_schema_for::<ExportDxfResult>(), &r);
    // The units and layer options, in any case; null and a blank layer read as left out.
    for p in [
        json!({"units": "IN", "layer": "PART"}),
        json!({"units": "design", "layers": "Roles"}),
        json!({"join": true, "layer": "  "}),
        json!({"units": null, "layer": null, "layers": null, "join": null}),
    ] {
        let r = run(&mut s, "sketch.export_dxf", p);
        matches(output_schema_for::<ExportDxfResult>(), &r);
        assert_eq!(keys(&r), ["dxf", "entities"].map(String::from).into(), "{r}");
    }
    let _ = std::fs::remove_dir_all(&dir);

    // A misspelt key runs in warn and says so; the reply still matches. Strict refuses it.
    let p = json!({"text": DXF, "wdth": 5});
    let r = s.execute("sketch.insert_dxf", &p).unwrap();
    assert!(r["param_warnings"].as_array().is_some_and(|w| w.iter().any(|m| m.as_str().is_some_and(|m| m.contains("`wdth`")))), "{r}");
    matches(output_schema_for::<DrawingInserted>(), &r);
    let r = s.execute("sketch.export_dxf", &json!({"pth": "a.dxf"})).unwrap();
    assert!(r["param_warnings"].as_array().is_some_and(|w| !w.is_empty()), "{r}");
    matches(output_schema_for::<ExportDxfResult>(), &r);
    let r = s.execute("sketch.insert_svg", &json!({"text": SVG, "angel": 5})).unwrap();
    assert!(r["param_warnings"].as_array().is_some_and(|w| !w.is_empty()), "{r}");
    s.param_check = ParamCheck::Strict;
    let error = s.execute("sketch.insert_dxf", &p).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(error.contains("`wdth`") && error.contains("did you mean `width`"), "{error}");
}

fn put(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// A session editing a fresh sketch on XY, with its id.
fn editing() -> (Session, u64) {
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    put(&mut s, "sketch.create", json!({"plane": "XY"}));
    let id = s.active_sketch.unwrap();
    (s, id)
}

/// The box (min x, min y, width) of the geometry in sketch `id`, as it is placed.
fn placed(s: &mut Session, id: u64) -> Option<(f64, f64, f64)> {
    s.refresh();
    let (lo, hi) = s.model.state().sketch(id)?.sketch.bounds()?;
    Some((lo.x, lo.y, hi.x - lo.x))
}

/// The refusal of `id` given `p`, or a panic when it ran.
fn refused(s: &mut Session, id: &str, p: &Value) -> String {
    match s.execute(id, p) {
        Ok(r) => panic!("{id} {p} ran: {r}"),
        Err(e) => e.to_string(),
    }
}

/// A key the command does not read is never parsed, so it cannot refuse: a size in mm wins over
/// `scale`, and `width` wins over `height`. The 30 mm wide DXF at `width` 60 comes out 60 wide.
#[test]
fn a_size_key_beside_one_that_wins_is_not_read() {
    for id in ["sketch.insert_dxf", "sketch.insert_svg"] {
        let text = if id == "sketch.insert_dxf" { DXF } else { SVG };
        for extra in [
            json!({"width": 60, "scale": "y"}),
            json!({"width": 60, "height": "x", "scale": "y"}),
            json!({"width": 60, "scale": [1], "height": true}),
            json!({"height": 40, "scale": "y"}),
        ] {
            for level in [ParamCheck::Off, ParamCheck::Warn] {
                let (mut s, sketch) = editing();
                s.param_check = level;
                let mut p = json!({"text": text});
                p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
                put(&mut s, id, p.clone());
                let width = placed(&mut s, sketch).map(|b| b.2).unwrap_or_default();
                assert!(width > 59.0 || (id == "sketch.insert_svg" && width > 39.0), "{id} {p}: width {width}");
            }
        }
    }
}

/// Every optional number of an insert is read one way: a text is refused naming the key and the
/// command, even one that spells a number (`"2"` used to read as left out and insert at scale 1).
#[test]
fn a_number_given_as_text_is_refused_naming_the_key_not_read_as_left_out() {
    for id in ["sketch.insert_dxf", "sketch.insert_svg"] {
        let text = if id == "sketch.insert_dxf" { DXF } else { SVG };
        for key in ["scale", "tolerance", "simplify"] {
            for bad in [json!("2"), json!("2.5"), json!("x"), json!("1e10")] {
                let (mut s, sketch) = editing();
                let error = refused(&mut s, id, &json!({"text": text, key: bad.clone()}));
                assert!(error.contains(&format!("`{key}`")) && error.contains(id), "{id} {key}={bad}: {error}");
                assert!(placed(&mut s, sketch).is_none(), "{id} {key}={bad} drew something before refusing");
            }
        }
        // The same number as a number is read.
        let (mut s, sketch) = editing();
        put(&mut s, id, json!({"text": text, "scale": 2}));
        assert!(placed(&mut s, sketch).is_some_and(|b| b.2 > 39.0), "{id}");
    }
    // `resolution` of a canvas image reads the same way.
    let dir = temp_dir("resolution");
    let file = dir.join("plate.svg");
    std::fs::write(&file, SVG).unwrap();
    let (mut s, _) = editing();
    let error = refused(&mut s, "canvas.insert", &json!({"path": file.to_string_lossy(), "resolution": "512"}));
    assert!(error.contains("`resolution`") && error.contains("canvas.insert"), "{error}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A size that cannot be applied is refused naming its key, not read as 1x: `width` 1e8 asks for
/// a factor of 5e6 on a 20 mm drawing, past the 1e6 a drawing is scaled by.
#[test]
fn a_size_out_of_range_is_refused_not_ignored() {
    for (id, text) in [("sketch.insert_dxf", DXF), ("sketch.insert_svg", SVG)] {
        for (key, value) in [
            ("width", json!(1e8)),
            ("width", json!(1e9)),
            ("width", json!(1e300)),
            ("height", json!(1e8)),
            ("scale", json!(1e7)),
            ("scale", json!(0)),
            ("scale", json!(-2)),
            ("scale", json!(1e300)),
        ] {
            let (mut s, sketch) = editing();
            let error = refused(&mut s, id, &json!({"text": text, key: value.clone()}));
            assert!(error.contains(&format!("`{key}`")) && error.contains(id), "{id} {key}={value}: {error}");
            assert!(placed(&mut s, sketch).is_none(), "{id} {key}={value}");
        }
    }
}

/// An optional point is a point or it is refused naming the key: never dropped to the origin.
#[test]
fn an_at_point_that_cannot_be_used_is_refused_naming_the_key() {
    for (id, text) in [("sketch.insert_dxf", DXF), ("sketch.insert_svg", SVG)] {
        for at in [
            json!(["1e300", 50]),
            json!({"x": "1e300", "y": 50}),
            json!([50, 50, 1e300]),
            json!([50, 50, 1]),
            json!(["NaN", 50]),
            json!([1e300, 50]),
            json!({"x": 1e300, "y": 50}),
            json!([1]),
            json!([null, 0]),
            json!({"x": 1}),
            json!("here"),
            json!(true),
            json!([[1], {"x": [1e300]}]),
            // The drawing is placed past 1e9 mm: the point alone is in range, the placement is not.
            json!([999_999_999.9, 0]),
            json!([0, -999_999_999.9]),
        ] {
            let (mut s, sketch) = editing();
            let error = refused(&mut s, id, &json!({"text": text, "at": at.clone()}));
            assert!(error.contains("`at`") && error.contains(id), "{id} at={at}: {error}");
            assert!(placed(&mut s, sketch).is_none(), "{id} at={at}");
        }
        // A point is placed there: the drawing's lower left corner lands on it.
        let (mut s, sketch) = editing();
        put(&mut s, id, json!({"text": text, "at": [50, 50]}));
        let (x, y, _) = placed(&mut s, sketch).unwrap();
        assert!((x - 50.0).abs() < 1e-6 && (y - 50.0).abs() < 1e-6 || id == "sketch.insert_svg", "{id}: {x}, {y}");
    }
    let (mut s, _) = editing();
    let error = refused(&mut s, "sketch.insert_airfoil", &json!({"chord": 100, "text": DAT, "at": ["1e300", 50]}));
    assert!(error.contains("`at`") && error.contains("sketch.insert_airfoil"), "{error}");
}

/// A `tolerance` of 0 or less, and a negative `simplify`, were given and cannot be used: they are
/// refused naming the command and the key, never read as the default or as left out.
#[test]
fn a_tolerance_of_zero_or_less_and_a_negative_simplify_are_refused_naming_the_key() {
    for (id, text) in [("sketch.insert_dxf", DXF), ("sketch.insert_svg", SVG)] {
        for (key, given) in [("tolerance", json!(0)), ("tolerance", json!(-1)), ("simplify", json!(-1))] {
            for level in [ParamCheck::Off, ParamCheck::Warn, ParamCheck::Strict] {
                let (mut s, sketch) = editing();
                s.param_check = level;
                let mut p = json!({"text": text});
                p[key] = given.clone();
                let error = refused(&mut s, id, &p);
                assert!(error.contains(&format!("`{key}`")) && error.contains(id), "{level:?} {id} {p}: {error}");
                assert!(placed(&mut s, sketch).is_none(), "{level:?} {id} {p}");
            }
        }
        // Left out, and a simplify of 0 (every edge as drawn), are used.
        let (mut s, _) = editing();
        put(&mut s, id, json!({"text": text, "simplify": 0}));
    }
}

/// A list or an object given for `tolerance` or `simplify` was given and cannot be used:
/// refused naming the command and the key at every check level, never read as left out.
#[test]
fn a_list_or_an_object_for_a_tolerance_or_simplify_is_refused_naming_the_key() {
    for (id, text) in [("sketch.insert_dxf", DXF), ("sketch.insert_svg", SVG)] {
        for key in ["tolerance", "simplify"] {
            for given in [json!([1]), json!([]), json!({"v": 1})] {
                for level in [ParamCheck::Off, ParamCheck::Warn, ParamCheck::Strict] {
                    let (mut s, sketch) = editing();
                    s.param_check = level;
                    let mut p = json!({"text": text});
                    p[key] = given.clone();
                    let error = refused(&mut s, id, &p);
                    assert!(error.contains(&format!("`{key}`")) && error.contains(id), "{level:?} {id} {p}: {error}");
                    assert!(placed(&mut s, sketch).is_none(), "{level:?} {id} {p}");
                }
            }
        }
    }
}

/// A tolerance given as an expression with a unit (`"0.01 mm"`) is valid input, accepted at the
/// Off and Warn levels as it always was.
#[test]
fn an_expression_text_for_an_import_tolerance_is_accepted_at_off_and_warn() {
    for (id, text) in [("sketch.insert_dxf", DXF), ("sketch.insert_svg", SVG)] {
        for level in [ParamCheck::Off, ParamCheck::Warn] {
            let (mut s, _sketch) = editing();
            s.param_check = level;
            let r = s.execute(id, &json!({"text": text, "tolerance": "0.01 mm"}));
            assert!(r.is_ok(), "{level:?} {id}: {:?}", r.err().map(|e| e.to_string()));
        }
    }
}
