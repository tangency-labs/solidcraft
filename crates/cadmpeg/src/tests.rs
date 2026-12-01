use super::*;

/// A 10 × 20 × 30 mm box called "Block", saved by FreeCAD 1.1.4 (`fixtures/make_block_fcstd.py`).
const BLOCK_FCSTD: &[u8] = include_bytes!("fixtures/block.FCStd");
/// The same box as a Rhino 7 file, its object named "Block" (`fixtures/make_block_3dm.py`).
const BLOCK_3DM: &[u8] = include_bytes!("fixtures/block.3dm");

/// cadmpeg's example model, a 10 mm cube from the origin to (10, 10, 10), written by cadmpeg's
/// writer for `codec` at `target`.
fn cube_written(codec: cadmpeg_registry::Format, target: &str) -> Vec<u8> {
    use cadmpeg_ir::codec::write::{EncodeInput, target::TargetRequest};
    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let plan = cadmpeg_registry::build_encoder(codec).plan(EncodeInput::new(&ir, None), TargetRequest::Explicit(target)).unwrap();
    let mut out = Vec::new();
    plan.write_to(&mut out).unwrap();
    out
}

/// A 10 × 20 × 30 mm box called "Block" as SolidCraft's own IGES export writes it: its global
/// section names the file `box.igs` (field 4) and the program `SolidCraft` (field 5).
fn box_iges() -> Vec<u8> {
    use solidcraft_kernel::api::Vec3;
    let block = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
    let body = solidcraft_kernel::ExportBody { name: "Block".into(), body: &block, color: None };
    let header = solidcraft_kernel::StepHeader { file_name: "box.igs".into(), ..Default::default() };
    solidcraft_kernel::iges_export_bodies(&[body], &header).unwrap().into_bytes()
}

fn cube_usda() -> Vec<u8> {
    cube_written(cadmpeg_registry::Format::Usd, "usda")
}

/// The bodies `imported`'s records build, each with its volume and its faces, edges and vertices.
fn built(imported: &Imported) -> Vec<(f64, [usize; 3])> {
    let imp = solidcraft_kernel::records_import(&imported.records).unwrap();
    imp.bodies
        .iter()
        .map(|b| {
            let volume = solidcraft_kernel::measure(&b.body).unwrap().volume;
            (volume, [b.body.face_count(), b.body.edge_count(), b.body.vertex_count()])
        })
        .collect()
}

/// One solid box of `volume` mm³: six faces, twelve edges, eight vertices.
fn assert_one_box(imported: &Imported, volume: f64, what: &str) {
    let bodies = built(imported);
    assert_eq!(bodies.len(), 1, "{what}: {:?} {:?}", imported.records.warnings, imported.warnings);
    let (v, counts) = bodies[0];
    assert!((v - volume).abs() < 1e-6 * volume, "{what}: volume {v}, want {volume}");
    assert_eq!(counts, [6, 12, 8], "{what}: faces, edges, vertices");
}

/// Every line of `lib.rs` with its `//` comment cut off.
fn lib_code() -> Vec<String> {
    include_str!("lib.rs").lines().map(|l| l.split("//").next().unwrap_or_default().to_string()).collect()
}

/// The crate's API names no cadmpeg type: every public item is in `lib.rs`, which names no
/// cadmpeg crate outside its comments, and re-exports nothing from the private modules, where
/// cadmpeg is used.
#[test]
fn the_api_names_no_cadmpeg_type() {
    for line in lib_code() {
        assert!(!line.contains("cadmpeg_"), "lib.rs names a cadmpeg crate: {line}");
        let line = line.trim_start();
        assert!(!line.starts_with("pub mod") && !line.starts_with("pub use") && !line.starts_with("pub(crate) use"), "lib.rs re-exports: {line}");
    }
    for module in ["mod assembly;", "mod decode;", "mod records;"] {
        assert!(lib_code().iter().any(|l| l.trim() == module), "{module} is private");
    }
}

#[test]
fn formats_name_their_extensions() {
    let names: Vec<(&str, &[&str])> = formats().iter().map(|f| (f.name, f.extensions)).collect();
    assert_eq!(
        names,
        [("FreeCAD", &["fcstd"][..]), ("Rhino", &["3dm"][..]), ("OpenUSD", &["usd", "usda", "usdc", "usdz"][..]), ("IGES", &["igs", "iges"][..])]
    );
    for f in formats() {
        assert_eq!(f.format.info(), f);
    }
}

/// Each format is told from its contents alone; STEP, which is ours, and other contents are none.
#[test]
fn detects_each_format_from_its_contents() {
    assert_eq!(detect(BLOCK_FCSTD), Some(Format::FreeCad));
    assert_eq!(detect(BLOCK_3DM), Some(Format::Rhino));
    assert_eq!(detect(&box_iges()), Some(Format::Iges));
    assert_eq!(detect(&cube_usda()), Some(Format::Usd));
    let step = cube_written(cadmpeg_registry::Format::Step, "ap242e1");
    assert_eq!(detect(&step), None, "STEP is read by our own reader");
    assert_eq!(detect(b"not a CAD file"), None);
    assert_eq!(detect(&[]), None);
}

/// A FreeCAD file's box: one solid of 6000 mm³, written by FreeCAD, under a root named after the
/// file. FreeCAD's object label does not come through cadmpeg, so the body has no name.
#[test]
fn a_freecad_box_reads_as_one_solid() {
    let imported = import(BLOCK_FCSTD, Format::FreeCad, &ImportOptions::new("dir/block.FCStd")).unwrap();
    assert_eq!(imported.format, Format::FreeCad);
    assert_eq!(imported.records.system, "FreeCAD");
    assert_eq!(imported.records.tree.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["block"]);
    assert!(imported.refused.is_empty() && !imported.y_up);
    assert_one_box(&imported, 6000.0, "block.FCStd");
}

/// A Rhino file's box: one solid of 6000 mm³ that keeps its object's name.
#[test]
fn a_rhino_box_reads_as_one_named_solid() {
    let imported = import(BLOCK_3DM, Format::Rhino, &ImportOptions::new("block.3dm")).unwrap();
    assert_eq!(imported.records.system, "Rhino");
    assert_eq!(imported.records.bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Block"]);
    assert!(imported.refused.is_empty());
    assert_one_box(&imported, 6000.0, "block.3dm");
}

/// An IGES file's box: one solid of 6000 mm³, the program that wrote it named from the file's
/// global section.
#[test]
fn an_iges_box_reads_as_one_solid() {
    let bytes = box_iges();
    let imported = import(&bytes, Format::Iges, &ImportOptions::new("box.igs")).unwrap();
    assert_one_box(&imported, 6000.0, "box.igs");
    assert_eq!(imported.records.system, "SolidCraft");
    // A caller's own reading of the global section names the writer.
    let options = ImportOptions { iges_system: |_| "named by the caller".into(), ..ImportOptions::new("box.iges") };
    assert_eq!(import(&bytes, Format::Iges, &options).unwrap().records.system, "named by the caller");
}

/// A global section with bytes that are not UTF-8 in the file name (field 4, its byte count kept)
/// still names the program in field 5: the fields are split before their text is read.
#[test]
fn an_iges_file_name_that_is_not_utf8_keeps_the_program() {
    let mut bytes = box_iges();
    let start = bytes.windows(9).position(|w| w == b"7Hbox.igs").unwrap() + 2;
    bytes[start..start + 7].copy_from_slice(&[0xa5, 0x44, 0xb6, 0x62, b'.', b'i', b'g']);
    let imported = import(&bytes, Format::Iges, &ImportOptions::new("box.igs")).unwrap();
    assert_one_box(&imported, 6000.0, "box.igs");
    assert_eq!(imported.records.system, "SolidCraft");
}

/// An OpenUSD layer's cube: one solid of 1000 mm³, up the way the layer says.
#[test]
fn an_openusd_cube_reads_as_one_solid() {
    let bytes = cube_usda();
    let imported = import(&bytes, Format::Usd, &ImportOptions::new("cube.usda")).unwrap();
    assert_eq!(imported.records.system, "OpenUSD");
    assert_one_box(&imported, 1000.0, "cube.usda");
    let text = String::from_utf8_lossy(&bytes);
    assert_eq!(imported.y_up, !text.contains("upAxis = \"Z\""), "{text}");
}

/// Contents of another format than the one asked for, and contents of none, are refused; so is
/// a file over the size limit.
#[test]
fn other_contents_and_large_files_are_refused() {
    let e = import(BLOCK_3DM, Format::FreeCad, &ImportOptions::new("block.FCStd")).unwrap_err();
    assert!(matches!(&e, ExchangeError::WrongFormat(m) if m == "block.FCStd: the contents are a Rhino file, not FreeCAD"), "{e:?}");
    for format in [Format::FreeCad, Format::Rhino, Format::Usd, Format::Iges] {
        let e = import(b"not a CAD file", format, &ImportOptions::new("x")).unwrap_err();
        assert!(matches!(e, ExchangeError::WrongFormat(_) | ExchangeError::Unreadable(_)), "{format:?}: {e:?}");
    }
    let small = ImportOptions { max_bytes: 100, ..ImportOptions::new("block.3dm") };
    assert!(matches!(import(BLOCK_3DM, Format::Rhino, &small), Err(ExchangeError::TooLarge(_))));
}

/// Cut, flipped and empty files of each format are refused or read, never a panic.
#[test]
fn hostile_files_never_panic() {
    let files =
        [(Format::FreeCad, BLOCK_FCSTD.to_vec()), (Format::Rhino, BLOCK_3DM.to_vec()), (Format::Iges, box_iges()), (Format::Usd, cube_usda())];
    for (format, bytes) in files {
        let mut cases = vec![Vec::new(), bytes.iter().map(|b| !b).collect::<Vec<u8>>()];
        for cut in [1, 2, 3, 5, 8] {
            cases.push(bytes.get(..bytes.len() * cut / 9).unwrap_or_default().to_vec());
        }
        let mut middle = bytes.clone();
        let half = middle.len() / 2;
        for b in middle.iter_mut().skip(half).take(64) {
            *b = b'9';
        }
        cases.push(middle);
        for case in cases {
            // The guard turns a panic inside cadmpeg or the kernel into `Internal`.
            let r = import(&case, format, &ImportOptions::new("hostile"));
            assert!(!matches!(r, Err(ExchangeError::Internal(_))), "{format:?}: {r:?}");
            let _ = detect(&case);
        }
    }
}

/// A body whose B-rep is not read is named in `refused` with the reason, as its warning says: here
/// the cube placed by a mirror, which no record takes.
#[test]
fn a_body_not_read_is_refused_with_why() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let mirror = cadmpeg_ir::transform::Transform::affine([[-1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]).unwrap();
    for b in &mut ir.model.bodies {
        b.transform = Some(mirror);
    }
    let (records, _, refused) = records::traced_records(&ir, "cube", "test", false, false);
    assert!(records.bodies.is_empty(), "{:?}", records.warnings);
    assert_eq!(refused.len(), ir.model.bodies.len(), "{refused:?}");
    for r in &refused {
        assert!(!r.as_mesh && r.reason.contains("placement"), "{r:?}");
        assert!(records.warnings.iter().any(|w| w == &format!("{}: not imported: {}", r.body, r.reason)), "{:?}", records.warnings);
    }
}
