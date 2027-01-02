use super::*;
use cad_geom::det::DetMath;

/// A 10 × 20 × 30 mm box called "Block", saved by FreeCAD 1.1.4 (`fixtures/make_block_fcstd.py`).
const BLOCK_FCSTD: &[u8] = include_bytes!("fixtures/block.FCStd");
/// "Revolved", a whole turn of a profile with a B-spline side, and "Extruded", an outline with a
/// B-spline side extruded 10 mm: a surface of revolution and one of extrusion, with planes. Each
/// is a compound of the solid and the same solid moved 100 along y, whose faces are placed again
/// (`fixtures/make_swept_fcstd.py`, FreeCAD 26.3).
const SWEPT_FCSTD: &[u8] = include_bytes!("fixtures/swept.FCStd");
/// One object holding a compound of the same box and, again, the box's own 12 edges, as a
/// compound made from a vendor STEP can (`fixtures/make_edged_block_fcstd.py`, FreeCAD 26.3).
const EDGED_BLOCK_FCSTD: &[u8] = include_bytes!("fixtures/edged_block.FCStd");
/// One object holding a compound of the same box, a wire of 4 of the box's own edges, a line and a
/// point clear of the box (`fixtures/make_loose_block_fcstd.py`, FreeCAD 26.3).
const LOOSE_BLOCK_FCSTD: &[u8] = include_bytes!("fixtures/loose_block.FCStd");
/// A PartDesign body holding one sketch and no solid, its internal faces off, so the file holds
/// the sketch's edges and no face; and a body with nothing in it (`fixtures/make_sketch_only_fcstd.py`,
/// FreeCAD 26.3).
const SKETCH_ONLY_FCSTD: &[u8] = include_bytes!("fixtures/sketch_only.FCStd");
const EMPTY_BODY_FCSTD: &[u8] = include_bytes!("fixtures/empty_body.FCStd");

/// The same box as a Rhino 7 file, written with McNeel's MIT-licensed rhino3dm package
/// (`fixtures/make_block_3dm.py`).
const BLOCK_3DM: &[u8] = include_bytes!("fixtures/block.3dm");

/// A PartDesign body from sketches: a 40 × 20 × 10 mm pad, a 6 mm hole pocketed through it and
/// its four vertical edges filleted 2 mm (`fixtures/make_bracket_fcstd.py`, FreeCAD 26.3).
const BRACKET_FCSTD: &[u8] = crate::BRACKET_FCSTD;

/// A PartDesign body placed off the origin and turned: a sketch on its XZ plane revolved 270°, a
/// groove and a chamfer (`fixtures/make_knob_fcstd.py`, FreeCAD 26.3).
const KNOB_FCSTD: &[u8] = include_bytes!("fixtures/knob.FCStd");

/// A PartDesign body saved from FreeCAD's window, so its tip's shape stays shown beside the
/// body's: a sketch with two holes padded, a slot pocketed along the X axis and mirrored, holes
/// repeated about Z and along X, a shape binder and filleted corners (`fixtures/make_plate_fcstd.py`,
/// FreeCAD 26.3).
const PLATE_FCSTD: &[u8] = include_bytes!("fixtures/plate.FCStd");

/// A PartDesign body whose history ends in a Thickness, which is not rebuilt, with its three
/// sketches (fixtures/make_shelled_fcstd.py).
const SHELLED_FCSTD: &[u8] = include_bytes!("fixtures/shelled.FCStd");

/// Two PartDesign bodies that each start from a BaseFeature, a copy of a Part box, saved from
/// FreeCAD's window: "Bracket" copies the hidden 40 × 20 × 10 mm box "Blank", with a 10 × 10 mm
/// square padded 25 mm through the base and a 6 mm circle pocketed 4 mm into its top; "Stock"
/// holds only its BaseFeature, a copy of the shown 10 × 10 × 30 mm box "Bar"
/// (`fixtures/make_based_fcstd.py`, FreeCAD 1.0.0).
const BASED_FCSTD: &[u8] = include_bytes!("fixtures/based.FCStd");

/// STEP text, which these importers refuse.
const STEP_TEXT: &str = "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n";

/// Both readers of a FreeCAD or Rhino file: the STEP route (the default) and the records.
const READERS: [crate::StepReader; 2] = [crate::StepReader::SolidCraft, crate::StepReader::Cadmpeg];

/// `bytes` (a file called `file`) read into an Import feature by `reader`.
fn read(bytes: &[u8], file: &str, reader: crate::StepReader) -> crate::StepFeature {
    crate::step_import_feature_read(bytes, file, crate::StepNames::default(), reader).unwrap_or_else(|e| panic!("{file} ({reader:?}): {e}"))
}

/// The file imports as one solid with the box's volume, through the same Import feature as STEP.
/// By default cadmpeg's STEP writer restates it and the feature keeps that STEP text, as on main;
/// with the cadmpeg reader the feature keeps the records the file was read into and no STEP text.
fn imports_the_block(bytes: &[u8], file: &str) {
    let step = native_cad_to_step(bytes, file).unwrap().0;
    assert!(step.contains("MANIFOLD_SOLID_BREP"), "{file}: no solid in the restated STEP");
    let default = crate::step_import_feature(bytes, &format!("dir/{file}")).unwrap();
    assert!(
        matches!(&default.kind, solidcraft_doc::FeatureKind::Import { step, records: None, .. } if step.contains("MANIFOLD_SOLID_BREP")),
        "{file}: by default the feature keeps the restated STEP"
    );
    for reader in READERS {
        let sf = read(bytes, &format!("dir/{file}"), reader);
        assert_eq!(sf.import.bodies.len(), 1, "{file} ({reader:?})");
        let solidcraft_doc::FeatureKind::Import { file: held, step, records, .. } = &sf.kind else { panic!("not an Import feature") };
        assert_eq!(held, file);
        match reader {
            crate::StepReader::SolidCraft => {
                assert!(step.contains("MANIFOLD_SOLID_BREP"), "{file}: the feature keeps the restated STEP");
                assert!(!step.contains("cadmpeg_model"), "{file}");
                assert!(records.is_none(), "{file}: no records on the STEP route");
            }
            crate::StepReader::Cadmpeg => {
                assert!(step.is_empty(), "{file}: no STEP text in between");
                assert_eq!(records.as_ref().map(|r| r.bodies.len()), Some(1), "{file}: the feature keeps the records");
            }
        }
        let v = solidcraft_kernel::measure(&sf.import.bodies[0].body).unwrap().volume;
        assert!((v - 6000.0).abs() < 1e-6, "{file} ({reader:?}): volume {v}");
        // A Rhino object keeps its name, a FreeCAD object its label.
        let stem = file.rsplit_once('.').unwrap().0;
        assert!(["Block", stem].contains(&sf.body_names[0].as_str()), "{file} ({reader:?}): {:?}", sf.body_names);
        assert_eq!(sf.body_names, ["Block"], "{file} ({reader:?})");
    }
}

/// The bodies of a FreeCAD file are named after their objects' labels by both readers, with names
/// chosen automatically or by the solid: "Bracket" is a PartDesign Body whose internal name is
/// "Body" (#16160). Named by product they take the file's name, as the file is one product.
#[test]
fn freecad_bodies_take_their_labels_not_the_files_name() {
    use crate::StepNames::{Auto, Product, Solid};
    for reader in READERS {
        let named = |names| {
            let mut got = crate::step_import_feature_read(BASED_FCSTD, "dir/two parts.FCStd", names, reader).unwrap().body_names;
            got.sort();
            got
        };
        for names in [Auto, Solid] {
            assert_eq!(named(names), ["Bar", "Blank", "Bracket", "Stock"], "{reader:?} {names:?}");
        }
        assert_eq!(named(Product), ["two parts"; 4], "{reader:?}");
    }
}

/// A label's accents and escaped characters come through both readers; a body whose object has a
/// blank label is named after the file, as before.
#[test]
fn a_freecad_label_keeps_its_letters_and_a_blank_one_gives_the_files_name() {
    use std::io::{Cursor, Read, Write};
    // The box again, its object's label (the last in the file, after the document's own) `label`.
    let relabelled = |label: &str| {
        let mut files = zip::ZipArchive::new(Cursor::new(BLOCK_FCSTD)).unwrap();
        let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for i in 0..files.len() {
            let mut f = files.by_index(i).unwrap();
            let (name, mut bytes) = (f.name().unwrap().to_string(), Vec::new());
            f.read_to_end(&mut bytes).unwrap();
            if name == "Document.xml" {
                let xml = String::from_utf8(bytes).unwrap();
                let at = xml.rfind("name=\"Label\"").unwrap();
                let (before, after) = xml.split_at(at);
                assert!(after.contains("<String value=\"Block\"/>"));
                bytes = format!("{before}{}", after.replacen("value=\"Block\"", &format!("value=\"{label}\""), 1)).into_bytes();
            }
            out.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            out.write_all(&bytes).unwrap();
        }
        out.finish().unwrap().into_inner()
    };
    for reader in READERS {
        assert_eq!(read(&relabelled("H\u{fc}lse &amp; \u{d8}8's"), "dir/part.FCStd", reader).body_names, ["H\u{fc}lse & \u{d8}8's"], "{reader:?}");
        // FreeCAD's stock label, which its tree shows for the part, is a label like any other.
        assert_eq!(read(&relabelled("Body"), "dir/part.FCStd", reader).body_names, ["Body"], "{reader:?}");
        assert_eq!(read(&relabelled(" "), "dir/part.FCStd", reader).body_names, ["part"], "{reader:?}");
    }
}

#[test]
fn extensions() {
    assert!(is_native_cad_path("a/Part.FCStd") && is_native_cad_path("x.3DM") && is_native_cad_path("y.fcstd"));
    for other in ["c.sat", "c.sab", "c.smt", "c.smb", "c.f3d", "c.sldprt", "c.step", "fcstd"] {
        assert!(!is_native_cad_path(other), "{other}");
    }
    assert!(crate::is_step_path("c.FCStd") && crate::is_step_path("c.3dm"), "read as an Import feature like STEP and IGES");
    // Creo: parts and assemblies, each version saved as a file of its own.
    for creo in ["a/Part.PRT", "top.asm", "part.prt.3", "TOP.ASM.12"] {
        assert!(is_native_cad_path(creo) && crate::is_creo_path(creo) && crate::is_step_path(creo), "{creo}");
    }
    for other in ["part.3", "part.step.2", "c.prt.x", "prt"] {
        assert!(!crate::is_creo_path(other), "{other}");
    }
    assert_eq!(crate::creo_unversioned("dir/part.prt.3"), "dir/part.prt");
    assert_eq!(crate::creo_unversioned("model.step.2"), "model.step.2");
}

/// cadmpeg's synthetic Creo test files (Apache-2.0, `crates/cadmpeg/src/fixtures/creo`): a solid
/// tetrahedron of volume 1 × 0.5 × 0.5 / 6 mm³, an assembly placing the part `BRACKET` twice and
/// the subassembly `SUBASM` once, and a part with no geometry.
const TETRA_PRT: &[u8] = include_bytes!("../../../cadmpeg/src/fixtures/creo/closed_plane_intersection_brep.prt");
const MEMBERS_ASM: &[u8] = include_bytes!("../../../cadmpeg/src/fixtures/creo/assembly_member_table.prt");
const EMPTY_PRT: &[u8] = include_bytes!("../../../cadmpeg/src/fixtures/creo/empty_part.prt");

/// A Creo assembly opened from a folder reads the part it places from the file beside it, the
/// latest version of it (version 10 holds the tetrahedron, the others nothing), whichever reader is
/// chosen: two placements of one solid, a component for each.
#[test]
fn a_creo_assembly_reads_its_parts_from_its_folder() {
    let dir = std::env::temp_dir().join(format!("solidcraft-creo-assembly-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("top.asm.4"), MEMBERS_ASM).unwrap();
    for older in ["bracket.prt", "bracket.prt.1", "bracket.prt.9"] {
        std::fs::write(dir.join(older), EMPTY_PRT).unwrap();
    }
    std::fs::write(dir.join("Bracket.PRT.10"), TETRA_PRT).unwrap();
    let file = dir.join("top.asm.4").to_string_lossy().to_string();
    for reader in [crate::StepReader::SolidCraft, crate::StepReader::Cadmpeg] {
        let sf =
            crate::step_import_feature_read(MEMBERS_ASM, &file, crate::StepNames::default(), reader).unwrap_or_else(|e| panic!("{reader:?}: {e}"));
        assert_eq!(sf.import.bodies.len(), 2, "{reader:?}: {:?}", sf.warnings);
        for b in &sf.import.bodies {
            let v = solidcraft_kernel::measure(&b.body).unwrap().volume;
            assert!((v - 1.0 * 0.5 * 0.5 / 6.0).abs() < 1e-9, "{reader:?}: volume {v}");
            assert_eq!(b.body.face_count(), 4);
        }
        assert!(matches!(&sf.kind, solidcraft_doc::FeatureKind::Import { file, records: Some(_), .. } if file == "top.asm"), "{reader:?}");
        assert!(sf.warnings.iter().any(|w| w.contains("SUBASM.asm") && w.contains("not found")), "{:?}", sf.warnings);
    }
    // A folder that is not there holds nothing to read, and the message says so.
    let e = native_cad_records(MEMBERS_ASM, &dir.join("gone/top.asm").to_string_lossy()).expect_err("no folder");
    assert!(e.starts_with("top.asm") && e.contains("no files beside the assembly"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// An assembly named without a folder is in the current one, and so are its parts: `top.asm`
/// reads what `./top.asm` does.
#[test]
fn a_bare_creo_assembly_name_is_in_the_current_folder() {
    let folder = |file: &str| creo_folder(file).map(|d| d.to_string_lossy().to_string());
    assert_eq!(folder("top.asm").as_deref(), Some("."));
    assert_eq!(folder("./top.asm.3").as_deref(), Some("."));
    assert_eq!(folder("jobs/top.asm").as_deref(), Some("jobs"));
    // The parts are looked for there, not refused for want of a folder.
    let e = native_cad_records(MEMBERS_ASM, "top.asm").expect_err("no parts in this crate's folder");
    assert!(e.contains("was not found beside the assembly"), "{e}");
}

/// A caller confined to some folders gets no part from outside them, not even through a link in
/// the assembly's own folder.
#[cfg(unix)]
#[test]
fn a_creo_assembly_reads_no_part_outside_the_callers_folders() {
    let root = std::env::temp_dir().join(format!("solidcraft-creo-scope-{}", std::process::id()));
    let (inside, outside) = (root.join("inside"), root.join("outside"));
    std::fs::create_dir_all(&inside).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("bracket.prt"), TETRA_PRT).unwrap();
    std::os::unix::fs::symlink(outside.join("bracket.prt"), inside.join("bracket.prt")).unwrap();
    let file = inside.join("top.asm").to_string_lossy().to_string();
    assert_eq!(native_cad_records(MEMBERS_ASM, &file).unwrap().records.bodies.len(), 2, "with no limit the link is followed");
    let scope = crate::vfs::PathScope::new([inside.clone()]);
    let e = crate::vfs::scoped(Some(scope), || native_cad_records(MEMBERS_ASM, &file)).expect_err("the part is outside");
    assert!(e.contains("was not found beside the assembly"), "{e}");
    let _ = std::fs::remove_dir_all(&root);
}

/// A Creo part is read whatever its version number, and a cut one is refused naming the file.
#[test]
fn a_creo_part_imports_and_a_cut_one_is_refused() {
    let sf = crate::step_import_feature_read(TETRA_PRT, "tetra.prt.7", crate::StepNames::default(), crate::StepReader::SolidCraft).unwrap();
    assert_eq!(sf.import.bodies.len(), 1);
    assert_eq!(sf.name, "tetra");
    // The file states no unit: that is the first thing the import says, before cadmpeg's notes.
    assert!(sf.warnings[0].contains("taken as millimeters"), "{:?}", sf.warnings);
    let e = native_cad_records(&TETRA_PRT[..TETRA_PRT.len() / 2], "cut.prt").expect_err("cut");
    assert!(e.starts_with("cut.prt"), "{e}");
    // Another program's `.prt` says what it is not.
    for other in [&b"UGII part file of another program"[..], b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1\0\0\0\0", b""] {
        let e = native_cad_records(other, "other.prt").expect_err("not Creo");
        assert_eq!(e, "other.prt: not a Creo file, though it is named like one");
    }
}

#[test]
fn freecad_box_imports_as_a_solid() {
    let bytes = BLOCK_FCSTD;
    assert!(bytes.starts_with(b"PK"), "an FCStd file is a ZIP archive");
    imports_the_block(bytes, "block.FCStd");
}

/// The STEP route writes a surface of revolution and of extrusion exactly, not sampled, and keeps
/// their faces, the moved copies' too: each solid comes in closed, with FreeCAD's volume. The records route does not read a moved
/// copy of a swept surface yet.
#[test]
fn surfaces_of_revolution_and_extrusion_keep_their_faces() {
    let (step, warnings) = native_cad_to_step(SWEPT_FCSTD, "swept.FCStd").unwrap_or_else(|e| panic!("{e}"));
    assert!(!warnings.iter().any(|w| w.contains("unknown or STEP-unsupported surface") || w.contains("sampled")), "{warnings:?}");
    for entity in ["SURFACE_OF_REVOLUTION", "SURFACE_OF_LINEAR_EXTRUSION", "SURFACE_REPLICA"] {
        assert!(step.contains(entity), "no {entity}");
    }
    let sf = read(SWEPT_FCSTD, "dir/swept.FCStd", crate::StepReader::SolidCraft);
    assert!(sf.warnings.iter().all(|w| !w.contains("left out") && !w.contains("open")), "{:?}", sf.warnings);
    assert_eq!(sf.import.bodies.len(), 4, "{:?}", sf.warnings);
    let mut volumes: Vec<f64> =
        sf.import.bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).map(|m| m.volume).unwrap_or_else(|e| panic!("{e}"))).collect();
    volumes.sort_by(f64::total_cmp);
    for (v, want) in volumes.iter().zip([3945.430093, 3945.430093, 10461.076454, 10461.076454]) {
        assert!((v - want).abs() < 1e-3, "volumes {volumes:?}");
    }
}

/// cadmpeg reads the compound's loose edges and points as shells beside the box's faces; they are
/// left out with a warning, and the box imports alone, written to STEP as a solid. The compound
/// lists a wire of four of the box's own edges, a line and a point: cadmpeg 0.7.1 gives the box's
/// edges to its faces, so the line and the point are what is left out, counted as edges and
/// points, not as the shells cadmpeg holds them in; what cadmpeg says of the wire's edges goes
/// with it.
#[test]
fn a_compound_with_other_loose_edges_and_points_imports_the_solid() {
    let (step, warnings) = native_cad_to_step(LOOSE_BLOCK_FCSTD, "loose.FCStd").unwrap_or_else(|e| panic!("{e}"));
    assert!(step.contains("MANIFOLD_SOLID_BREP"), "no solid in the restated STEP");
    assert!(warnings.iter().any(|w| w.contains("2 loose edges and points")), "{warnings:?}");
    assert!(!warnings.iter().any(|w| w.contains("wire-ownership")), "{warnings:?}");
    for reader in READERS {
        let sf = read(LOOSE_BLOCK_FCSTD, "dir/loose.FCStd", reader);
        assert_eq!(sf.import.bodies.len(), 1, "{reader:?}");
        let v = sf.import.bodies.first().map(|b| solidcraft_kernel::measure(&b.body).map(|m| m.volume));
        assert!(matches!(v, Some(Ok(v)) if (v - 6000.0).abs() < 1e-6), "{reader:?}: volume {v:?}");
    }
}

/// A compound that lists the box's twelve edges again beside the box: cadmpeg 0.7.1 gives each to
/// the box's faces, leaving its wire shell empty, so the box imports alone, a solid, and nothing
/// it holds is said to be left out.
#[test]
fn a_compound_listing_its_solids_edges_again_imports_the_solid() {
    let (step, warnings) = native_cad_to_step(EDGED_BLOCK_FCSTD, "edged.FCStd").unwrap_or_else(|e| panic!("{e}"));
    assert!(step.contains("MANIFOLD_SOLID_BREP"), "no solid in the restated STEP");
    assert!(!warnings.iter().any(|w| w.contains("loose edges and points") || w.contains("wire-ownership")), "{warnings:?}");
    for reader in READERS {
        let sf = read(EDGED_BLOCK_FCSTD, "dir/edged.FCStd", reader);
        assert_eq!(sf.import.bodies.len(), 1, "{reader:?}");
        let v = sf.import.bodies.first().map(|b| solidcraft_kernel::measure(&b.body).map(|m| m.volume));
        assert!(matches!(v, Some(Ok(v)) if (v - 6000.0).abs() < 1e-6), "{reader:?}: volume {v:?}");
    }
}

#[test]
fn rhino_box_imports_as_a_solid() {
    let bytes = BLOCK_3DM;
    assert!(bytes.starts_with(b"3D Geometry File Format"), "a 3dm file starts with its signature");
    imports_the_block(bytes, "block.3dm");
}

#[test]
fn a_file_name_with_umlauts_names_the_product() {
    imports_the_block(BLOCK_FCSTD, "Hülse.FCStd");
    imports_the_block(BLOCK_3DM, "Würfel ä.3dm");
}

/// Only FreeCAD and Rhino contents are read: STEP text, garbage, a bad ZIP and empty input are
/// refused with a message, as are ACIS, ShapeManager and commercial formats whatever their bytes.
#[test]
fn other_contents_are_refused() {
    let step = STEP_TEXT;
    let fcstd = BLOCK_FCSTD;
    let cases: [(&[u8], &str); 9] = [
        (step.as_bytes(), "x.3dm"),
        (step.as_bytes(), "x.fcstd"),
        (b"\0\0garbage", "x.3dm"),
        (b"PK\x03\x04junk", "x.fcstd"),
        (b"", "x.3dm"),
        (b"700 0 1 0\n", "x.sat"),
        (b"ASM BinaryFile4", "x.smb"),
        (fcstd, "x.f3d"),
        (fcstd, "x.sldprt"),
    ];
    for (bytes, name) in cases {
        let e = native_cad_records(bytes, name).expect_err(name);
        assert!(e.starts_with(name), "{name}: the message names the file: {e}");
        let e = native_cad_to_step(bytes, name).expect_err(name);
        assert!(e.starts_with(name), "{name}: the message names the file: {e}");
    }
    // A Rhino file named .FCStd is still read as what it is.
    imports_the_block(BLOCK_3DM, "renamed.FCStd");
}

/// Truncated, bit-flipped and garbage-tailed variants of valid FreeCAD and Rhino files give an
/// error or a solid, never a panic.
#[test]
fn hostile_native_cad_never_panics() {
    for (good, name) in [(BLOCK_FCSTD, "hostile.FCStd"), (BLOCK_3DM, "hostile.3dm")] {
        let mut cases: Vec<Vec<u8>> = (0..good.len()).step_by((good.len() / 60).max(1)).map(|n| good[..n].to_vec()).collect();
        for i in (0..good.len()).step_by((good.len() / 80).max(1)) {
            let mut b = good.to_vec();
            b[i] ^= 0x5a;
            cases.push(b);
            let mut b = good.to_vec();
            b[i] = 0xff;
            cases.push(b);
        }
        let mut tail = good.to_vec();
        tail.extend((0..4096u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8));
        cases.push(tail);
        cases.push(good.iter().rev().copied().collect());
        for (i, bytes) in cases.iter().enumerate() {
            for reader in READERS {
                let r = std::panic::catch_unwind(|| crate::step_import_feature_read(bytes, name, crate::StepNames::default(), reader));
                assert!(r.is_ok(), "{name} ({reader:?}): case {i} panicked");
            }
        }
    }
}

/// cadmpeg decodes with our STEP size limit, whose default is the size `crates/cadmpeg` scales its
/// decode caps against: at the default, cadmpeg's own `service` caps.
#[test]
fn decoding_is_capped() {
    assert_eq!(cadmpeg_limit(), crate::MAX_STEP_BYTES as u64);
    assert_eq!(cadmpeg_options("x.FCStd").max_bytes, cadmpeg_limit());
    assert_eq!(solidcraft_cadmpeg::DEFAULT_MAX_BYTES, crate::MAX_STEP_BYTES as u64);
}

/// A raised "File size limits" limit is the limit cadmpeg reads with on every route
/// ([`cadmpeg_limit`]), which raises every decode cap in proportion (`crates/cadmpeg`'s tests), not
/// only the input size.
#[test]
fn a_raised_limit_raises_the_decode_caps() {
    const TEST: &str = "native_cad::tests::a_raised_limit_raises_the_decode_caps";
    const CHILD: &str = "SOLIDCRAFT_IO_RAISED_LIMIT_CHILD";
    // The limit is process-wide, so it is raised in a child process of its own.
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", TEST, "--nocapture", "--test-threads=1"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{}\n{stdout}\n{stderr}", output.status);
        assert!(stdout.contains("test result: ok. 1 passed; 0 failed;"), "the child must run the test: {stdout}");
        return;
    }
    crate::limits::set_override(Some(crate::limits::GB)).unwrap();
    assert_eq!(cadmpeg_limit(), crate::limits::GB);
    assert_eq!(cadmpeg_options("x.FCStd").max_bytes, crate::limits::GB);
}

/// A FreeCAD archive whose Document.xml inflates past the per-entry cap (a ZIP bomb, 300 MB of
/// zeros in a few hundred KB) is refused.
#[test]
fn a_zip_bomb_is_refused() {
    use std::io::Write;
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file("Document.xml", zip::write::SimpleFileOptions::default().large_file(true)).unwrap();
    let zeros = vec![0u8; 1 << 20];
    for _ in 0..300 {
        zip.write_all(&zeros).unwrap();
    }
    let bytes = zip.finish().unwrap().into_inner();
    assert!(bytes.len() < 2 << 20, "{} bytes", bytes.len());
    assert!(native_cad_records(&bytes, "bomb.FCStd").is_err());
    assert!(native_cad_to_step(&bytes, "bomb.FCStd").is_err());
}

/// Records of which not one body can be made are refused as a file with no solids is, with the
/// reason, not imported as an Import feature with no bodies; the same records whole import.
#[test]
fn records_that_make_no_body_are_refused_with_why() {
    let read = native_cad_records(BLOCK_FCSTD, "block.FCStd").unwrap();
    let mut broken = read.clone();
    for b in &mut broken.records.bodies {
        b.face_origin.clear();
    }
    let e = crate::records_import_feature(broken, "block.FCStd", crate::StepNames::default()).err().map(|e| e.to_string());
    assert!(e.as_deref().is_some_and(|e| e.contains("no bodies could be made") && e.contains("face origins")), "{e:?}");
    let f = crate::records_import_feature(read, "block.FCStd", crate::StepNames::default()).unwrap();
    assert!(!f.import.bodies.is_empty());
}

fn types(d: &NativeDesign) -> Vec<&'static str> {
    d.doc.features.iter().map(|f| f.kind.type_name()).collect()
}

fn measured(d: &NativeDesign) -> Vec<solidcraft_kernel::BodyMeasure> {
    design::evaluate(&d.doc).unwrap().iter().map(|b| solidcraft_kernel::measure(b).unwrap()).collect()
}

/// A tangent the file has where a line's end only touches a circle is kept: it takes away no
/// degree of freedom, but holds the end firmly. The same tangent once more is left out.
#[test]
fn a_tangent_where_a_line_only_touches_a_circle_is_kept() {
    use cad_values::Vec2;
    use solidcraft_doc::sketch::{ConstraintKind, CurveKind, Sketch, solve};
    let mut sk = Sketch::new();
    let circle = sk.add_circle(Vec2::new(0.0, 0.0), 5.0, None, None).unwrap();
    sk.curves[circle].fixed = true;
    let CurveKind::Circle { c, .. } = sk.curves[circle].kind else { panic!("a circle") };
    sk.points[c].fixed = true;
    let a = sk.add_point(Vec2::new(5.0, 0.0), None).unwrap();
    let b = sk.add_point(Vec2::new(5.0, 10.0), None).unwrap();
    let line = sk.add_curve(CurveKind::Line { a, b }, None).unwrap();
    let (geometry, mut doc) = (sk.clone(), solidcraft_doc::Document::default());
    let mut held = solve(&mut sk.clone());
    let tangent = ConstraintKind::Tangent { a: circle, b: line };
    for k in [
        ConstraintKind::PointOnCurve { p: a, c: circle },
        ConstraintKind::Vertical { l: line },
        ConstraintKind::DistanceX { p: c, q: a, value: 5.0 },
        ConstraintKind::Distance { p: a, q: b, value: 10.0 },
        tangent.clone(),
    ] {
        held = design::try_add(&mut sk, &mut doc, k.clone(), &held, &geometry).unwrap().unwrap_or_else(|| panic!("{k:?} is left out"));
    }
    assert_eq!((held.dof, held.touching), (0, 0), "{held:?}");
    assert!(design::try_add(&mut sk, &mut doc, tangent, &held, &geometry).unwrap().is_none());
}

/// A FreeCAD body's history comes in as features: its sketches, with every constraint FreeCAD
/// solved them with, the pad and pocket that use them, and the fillet, building the volume FreeCAD
/// built (7840 − 50π mm³).
#[test]
fn freecad_history_rebuilds_as_features() {
    let d = native_cad_design(BRACKET_FCSTD, "bracket.FCStd").unwrap();
    assert_eq!(types(&d), ["Sketch", "ExtrudeFeature", "Sketch", "ExtrudeFeature", "FilletFeature"]);
    let names: Vec<&str> = d.doc.features.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["Profile", "Pad", "HoleSketch", "Pocket", "Fillet"]);
    assert_eq!(d.doc.features[1].body_names, ["Bracket"], "the pad makes the body FreeCAD calls Bracket");
    assert!(d.warnings.is_empty(), "every constraint came over: {:?}", d.warnings);
    let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &d.doc.features[0].kind else { panic!("not a sketch") };
    assert_eq!(solidcraft_doc::sketch::solve(&mut sketch.clone()).dof, 0, "the rectangle is fully constrained, as in FreeCAD");
    assert_eq!(sketch.constraints.iter().filter(|c| c.param.is_some()).count(), 2, "its 40 and 20 mm dimensions are parameters");
    let m = measured(&d);
    assert_eq!(m.len(), 1);
    let expected = 7840.0 - 50.0 * std::f64::consts::PI;
    assert!((m[0].volume - expected).abs() < 0.05, "volume {}", m[0].volume);
}

/// A revolved body placed off the origin: the sketch on the body's XZ plane, the revolution and
/// groove turning the way FreeCAD turns them, and the chamfered edge found where the body puts it.
#[test]
fn freecad_revolutions_rebuild_in_their_body_placement() {
    let d = native_cad_design(KNOB_FCSTD, "knob.FCStd").unwrap();
    assert_eq!(types(&d), ["Sketch", "RevolveFeature", "Sketch", "RevolveFeature", "ChamferFeature"]);
    let m = measured(&d);
    // FreeCAD: 2564.878 mm³; the body is turned 30° about Z and moved 50 mm along X.
    assert!((m[0].volume - 2564.878).abs() < 0.3, "volume {}", m[0].volume);
    assert!(m[0].bbox.min.x > 37.9 && m[0].bbox.max.x < 60.5 && (m[0].bbox.max.z - 8.0).abs() < 1e-6, "{:?}", m[0].bbox);
}

/// A Part workbench primitive is a primitive feature; Rhino files have no history to rebuild.
#[test]
fn freecad_primitives_rebuild_and_rhino_has_no_history() {
    let d = native_cad_design(BLOCK_FCSTD, "block.FCStd").unwrap();
    assert_eq!(types(&d), ["BoxFeature"]);
    assert_eq!(d.doc.features[0].body_names, ["Block"]);
    assert!((measured(&d)[0].volume - 6000.0).abs() < 1e-6);
    let e = native_cad_design(BLOCK_3DM, "block.3dm").err().unwrap();
    assert!(e.contains("no feature history"), "{e}");
}

/// #32612: the hole refers to a face, not a sketch. Keep the bracket's saved
/// shapes, changing only the history of the through hole in Document.xml.
#[test]
fn freecad_hole_on_a_face_keeps_the_saved_solid() {
    use std::io::{Cursor, Read, Write};

    let mut source = zip::ZipArchive::new(Cursor::new(BRACKET_FCSTD)).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..source.len() {
        let mut entry = source.by_index(i).unwrap();
        if entry.name().unwrap() != "Document.xml" {
            out.raw_copy_file(entry).unwrap();
            continue;
        }
        let mut xml = String::new();
        entry.read_to_string(&mut xml).unwrap();
        let xml = xml
            .replace("PartDesign::Pocket", "PartDesign::Hole")
            .replace(r#"<LinkSub value="HoleSketch" count="0">"#, r#"<LinkSub value="Pad" count="1"><Sub value="Face3"/>"#);
        let (before, pocket) = xml.split_once(r#"<Object name="Pocket" "#).unwrap();
        let pocket = pocket.replacen(
            r#"<Properties Count="39" TransientCount="3">"#,
            r#"<Properties Count="42" TransientCount="3">
               <Property name="Diameter" type="App::PropertyLength"><Float value="6"/></Property>
               <Property name="DepthType" type="App::PropertyEnumeration"><Integer value="1"/></Property>
               <Property name="DrillPoint" type="App::PropertyEnumeration"><Integer value="0"/></Property>"#,
            1,
        );
        out.start_file("Document.xml", zip::write::SimpleFileOptions::default()).unwrap();
        write!(out, r#"{before}<Object name="Pocket" {pocket}"#).unwrap();
    }
    let bytes = out.finish().unwrap().into_inner();
    for reader in READERS {
        let sf = read(&bytes, "face-hole.FCStd", reader);
        assert_eq!(sf.import.bodies.len(), 1);
        assert!(sf.import.bodies[0].refused.is_none());
        let volume = solidcraft_kernel::measure(&sf.import.bodies[0].body).unwrap().volume;
        assert!((volume - (7840.0 - 50.0 * std::f64::consts::PI)).abs() < 0.05, "{reader:?}: volume {volume}");
    }
    let history = convert::history("face-hole.FCStd", &bytes).unwrap();
    assert!(history.features.iter().any(|f| f.pointer("/definition/operation/kind").is_some_and(|k| k == "hole")));
}

/// #37556: a file with two drawing views of its Body ([`crate::bracket_with_drawing_views`]). The
/// Body comes in as it does without them, with a warning about the drawings.
#[test]
fn a_freecad_file_with_a_drawing_of_its_body_opens() {
    let bytes = crate::bracket_with_drawing_views();
    let warned = |sf: &crate::StepFeature| sf.warnings.iter().any(|w| w.contains("drawings are not imported"));
    for reader in READERS {
        let plain = read(BRACKET_FCSTD, "bracket.FCStd", reader);
        // Under the same file name: a lone body is named after its file.
        let drawn = read(&bytes, "bracket.FCStd", reader);
        assert_eq!((plain.import.bodies.len(), drawn.import.bodies.len()), (1, 1), "{reader:?}");
        assert_eq!(drawn.import.bodies[0].name, plain.import.bodies[0].name, "{reader:?}");
        let volume = solidcraft_kernel::measure(&drawn.import.bodies[0].body).unwrap().volume;
        assert!((volume - (7840.0 - 50.0 * std::f64::consts::PI)).abs() < 0.05, "{reader:?}: volume {volume}");
        assert_eq!((warned(&plain), warned(&drawn)), (false, true), "{reader:?}: {:?}", drawn.warnings);
    }
    // Its history comes over too.
    let d = native_cad_design(&bytes, "drawn.FCStd").unwrap();
    assert_eq!(types(&d), ["Sketch", "ExtrudeFeature", "Sketch", "ExtrudeFeature", "FilletFeature"]);
    let notes = |d: &NativeDesign| d.warnings.iter().filter(|w| w.contains("drawings are not imported")).count();
    assert_eq!(notes(&d), 1, "{:?}", d.warnings);
    assert_eq!(notes(&native_cad_design(BRACKET_FCSTD, "bracket.FCStd").unwrap()), 0);
}

/// The window names only an import's first warning, so the note about the drawings comes before
/// the others: beside loose edges that were left out, and beside a sketch's constraint that was.
#[test]
fn the_note_about_freecad_drawings_comes_first() {
    let first = |warnings: &[String], other: &str| {
        assert!(warnings.iter().any(|w| w.contains(other)), "no other warning to come before: {warnings:?}");
        assert!(warnings[0].contains("drawings are not imported"), "{warnings:?}");
    };
    let loose = crate::with_drawing_views(LOOSE_BLOCK_FCSTD, "LooseBlock");
    first(&native_cad_to_step(&loose, "loose.FCStd").unwrap().1, "2 loose edges and points");
    for reader in READERS {
        first(&read(&loose, "loose.FCStd", reader).warnings, "2 loose edges and points");
    }
    // The profile's first vertical line called horizontal: the others hold the outline as it is, so
    // that constraint is left out.
    let odd = crate::with_document_xml(&crate::bracket_with_drawing_views(), |xml| {
        assert!(xml.contains(r#"MetaData="" Type="3""#));
        xml.replacen(r#"MetaData="" Type="3""#, r#"MetaData="" Type="2""#, 1)
    });
    let design = native_cad_design(&odd, "bracket.FCStd").unwrap();
    first(&design.warnings, "5 of its 6 constraints came over");
}

/// A PartDesign file's solids are its bodies' own shapes: FreeCAD keeps each pad's, pocket's and
/// tool's shape hidden in the file, and those are not imported (they were before).
#[test]
fn freecad_hidden_intermediate_shapes_are_not_imported() {
    for reader in READERS {
        let sf = read(BRACKET_FCSTD, "bracket.FCStd", reader);
        let solidcraft_doc::FeatureKind::Import { skip, .. } = &sf.kind else { panic!("not an Import feature") };
        let built: Vec<_> = sf.import.bodies.iter().zip(0u64..).filter(|(_, i)| !skip.contains(i)).map(|(b, _)| b).collect();
        assert_eq!(built.len(), 1, "{reader:?}: {} bodies in the file, {} skipped", sf.import.bodies.len(), skip.len());
        let v = solidcraft_kernel::measure(&built[0].body).unwrap().volume;
        assert!((v - (7840.0 - 50.0 * std::f64::consts::PI)).abs() < 0.05, "{reader:?}: volume {v}");
        // A Part workbench file has nothing hidden.
        let sf = read(BLOCK_FCSTD, "block.FCStd", reader);
        assert!(matches!(&sf.kind, solidcraft_doc::FeatureKind::Import { skip, .. } if skip.is_empty()), "{reader:?}");
    }
}

/// The hidden-shape skip follows the format detected in the file's contents, not its name: a
/// FreeCAD file called .3dm is still a FreeCAD file, so its hidden intermediate shapes are left
/// out; a Rhino file called .FCStd is still a Rhino file, whose hidden objects would import.
/// cadmpeg 0.7.0 keeps a FreeCAD body's intermediate shapes in its design (each feature's stored
/// state), not as bodies of the model, so neither route has any to leave out: the file comes in
/// as its one solid, whatever its name.
#[test]
fn hidden_items_follow_the_detected_format_not_the_file_name() {
    // The STEP route, on the INVISIBILITY the STEP writer writes.
    let step = "#1=MANIFOLD_SOLID_BREP('body',#2);\n#9=INVISIBILITY((#1));\n";
    assert!(crate::native_cad::hidden_items("part.FCStd", BLOCK_FCSTD, step).contains(&1), "a FreeCAD body's hidden shape is left out");
    assert!(crate::native_cad::hidden_items("renamed.3dm", BLOCK_FCSTD, step).contains(&1), "the contents say FreeCAD, not the name");
    assert!(crate::native_cad::hidden_items("renamed.FCStd", BLOCK_3DM, step).is_empty(), "a Rhino file's hidden object still imports");
    assert!(crate::native_cad::hidden_items("part.3dm", BLOCK_3DM, step).is_empty());
    // Both routes, on the files.
    for reader in READERS {
        let skipped = |bytes: &[u8], file: &str| match read(bytes, file, reader).kind {
            solidcraft_doc::FeatureKind::Import { skip, .. } => skip.len(),
            _ => panic!("not an Import feature"),
        };
        // Its one body is the finished bracket, 7840 − 50π mm³, not the pad-and-pocket shape
        // before the fillet (8000 − 90π).
        let bodies = |bytes: &[u8], file: &str| {
            let sf = read(bytes, file, reader);
            let finished = 7840.0 - 50.0 * std::f64::consts::PI;
            for b in &sf.import.bodies {
                let v = solidcraft_kernel::measure(&b.body).unwrap().volume;
                assert!((v - finished).abs() < 0.05, "{reader:?} {file}: a body of {v} mm³");
            }
            sf.import.bodies.len()
        };
        assert_eq!((skipped(BRACKET_FCSTD, "bracket.FCStd"), bodies(BRACKET_FCSTD, "bracket.FCStd")), (0, 1), "{reader:?}: the body's shape alone");
        assert_eq!(
            (skipped(BRACKET_FCSTD, "renamed.3dm"), bodies(BRACKET_FCSTD, "renamed.3dm")),
            (0, 1),
            "{reader:?}: the contents say FreeCAD, not the name"
        );
        assert_eq!(skipped(BLOCK_3DM, "renamed.FCStd"), 0, "{reader:?}: a Rhino file leaves nothing out");
    }
}

/// FreeCAD places a PartDesign body's shape by the body's placement: the knob, placed off the
/// origin and turned, comes in where FreeCAD shows it (the file's own history, rebuilt, agrees).
#[test]
fn a_placed_freecad_body_imports_where_freecad_shows_it() {
    for reader in READERS {
        let sf = read(KNOB_FCSTD, "knob.FCStd", reader);
        let solidcraft_doc::FeatureKind::Import { skip, .. } = &sf.kind else { panic!("not an Import feature") };
        let built: Vec<_> = sf.import.bodies.iter().zip(0u64..).filter(|(_, i)| !skip.contains(i)).map(|(b, _)| b).collect();
        assert_eq!(built.len(), 1, "{reader:?}");
        let m = solidcraft_kernel::measure(&built[0].body).unwrap();
        assert!((m.bbox.min.x - 38.0).abs() < 1e-6 && (m.bbox.min.y + 12.0).abs() < 1e-6, "{reader:?}: {:?}", m.bbox);
        assert!((m.volume - 2564.8775).abs() < 1e-3, "{reader:?}: volume {}", m.volume);
    }
}

/// A FreeCAD design is detected from its contents, not from the file's name.
#[test]
fn detects_freecad_from_contents() {
    assert!(detects_freecad(BLOCK_FCSTD), "a FreeCAD design");
    assert!(detects_freecad(BRACKET_FCSTD), "a FreeCAD design built from sketches");
    assert!(!detects_freecad(BLOCK_3DM), "a Rhino file");
    assert!(!detects_freecad(b"not a CAD file"), "unrecognised contents");
}

/// The history rebuild reads hostile files without a panic.
#[test]
fn hostile_freecad_history_never_panics() {
    for good in [BRACKET_FCSTD, KNOB_FCSTD, BASED_FCSTD] {
        for i in (0..good.len()).step_by((good.len() / 40).max(1)) {
            let mut b = good.to_vec();
            b[i] ^= 0x5a;
            let r = std::panic::catch_unwind(|| native_cad_design(&b, "hostile.FCStd"));
            assert!(r.is_ok(), "byte {i} panicked");
        }
        let r = std::panic::catch_unwind(|| native_cad_design(&good[..good.len() / 2], "hostile.FCStd"));
        assert!(r.is_ok());
    }
}

/// A body with holes in its sketch, a pocket along an origin axis, a mirror, polar and linear
/// patterns and a binder rebuilds step for step: FreeCAD's volume, 7818.009 mm³.
#[test]
fn freecad_patterns_and_mirrors_rebuild() {
    let d = native_cad_design(PLATE_FCSTD, "plate.FCStd").unwrap();
    let kinds = types(&d);
    for kind in ["MirrorFeature", "CircularPatternFeature", "RectangularPatternFeature", "FilletFeature"] {
        assert!(kinds.contains(&kind), "{kind}: {kinds:?}");
    }
    assert_eq!(kinds.iter().filter(|k| **k == "Sketch").count(), 4, "the binder makes no feature: {kinds:?}");
    let m = measured(&d);
    assert_eq!(m.len(), 1);
    assert!((m[0].volume - 7818.009).abs() < 0.05, "volume {}", m[0].volume);
}

/// `m` has `volume` (mm³) and the bounding box from `lo` to `hi` (mm).
fn measures(m: &solidcraft_kernel::BodyMeasure, volume: f64, lo: [f64; 3], hi: [f64; 3]) -> bool {
    let (a, b) = (m.bbox.min, m.bbox.max);
    (m.volume - volume).abs() < 0.05 && [a.x, a.y, a.z, b.x, b.y, b.z].iter().zip(lo.iter().chain(&hi)).all(|(got, want)| (got - want).abs() < 1e-6)
}

/// A body that starts from a BaseFeature: the base comes in as the solid the file stores for it,
/// an Import feature, and the pad and the pocket after it are rebuilt on that solid. "Bracket"
/// has the volume FreeCAD built (8000 + 1500 − 36π mm³) where FreeCAD puts it, 30 mm along y.
/// "Stock", whose BaseFeature is its last feature, is the 3000 mm³ copy of "Bar" at (60, 30, 0),
/// beside "Bar" itself. The hidden box "Blank", which "Bracket" copies, is left out with a
/// warning, as the file's solids come in without it.
#[test]
fn freecad_features_rebuild_on_a_base_feature() {
    let d = native_cad_design(BASED_FCSTD, "based.FCStd").unwrap();
    let names: Vec<&str> = d.doc.features.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["BaseFeature", "PostSketch", "Pad", "HoleSketch", "Pocket", "BaseFeature001", "Bar"]);
    assert_eq!(types(&d), ["BaseFeature", "Sketch", "ExtrudeFeature", "Sketch", "ExtrudeFeature", "BaseFeature", "BoxFeature"]);
    assert_eq!(d.doc.features[0].body_names, ["Bracket"], "the base makes the body FreeCAD calls Bracket");
    assert_eq!(d.doc.features[5].body_names, ["Stock"]);
    assert!(matches!(&d.doc.features[0].kind, solidcraft_doc::FeatureKind::Import { file, records: Some(_), .. } if file == "based.FCStd"));
    assert_eq!(d.warnings, ["Blank: hidden in FreeCAD, where a body starts from a copy of it; left out"]);
    // The base alone is the box the BaseFeature copies, where the body puts it: not the body's
    // finished shape, which the pad and the pocket would leave as it is.
    let mut alone = d.doc.clone();
    for f in alone.features.iter_mut().skip(1) {
        f.suppressed = true;
    }
    let base = design::evaluate(&alone).unwrap();
    assert_eq!(base.len(), 1);
    let base = solidcraft_kernel::measure(&base[0]).unwrap();
    assert!(measures(&base, 8000.0, [0.0, 30.0, 0.0], [40.0, 50.0, 10.0]), "{base:?}");
    let m = measured(&d);
    assert_eq!(m.len(), 3, "{m:?}");
    let bracket = 9500.0 - 36.0 * std::f64::consts::PI;
    assert!(m.iter().any(|b| measures(b, bracket, [0.0, 30.0, 0.0], [40.0, 50.0, 25.0])), "Bracket: {m:?}");
    assert!(m.iter().any(|b| measures(b, 3000.0, [60.0, 30.0, 0.0], [70.0, 40.0, 30.0])), "Stock: {m:?}");
    assert!(m.iter().any(|b| measures(b, 3000.0, [60.0, 0.0, 0.0], [70.0, 10.0, 30.0])), "Bar: {m:?}");
}

/// A history that cannot be rebuilt says every feature type that stops it, each with its
/// features, not only the first: here two types that are not rebuilt, and then a pad with no
/// profile before one of them, which stops the rebuild first. The types are those the file gives
/// its objects (#45577).
#[test]
fn every_feature_type_that_is_not_rebuilt_is_named() {
    let feature = |name: &str, kind: &str| {
        let id = format!("fcstd:design:feature#{name}");
        serde_json::json!({"id": id, "name": name, "definition": {"operation": {"kind": kind, "value": {}}}})
    };
    let shelled = convert::history("shelled.FCStd", SHELLED_FCSTD).unwrap();
    let e = design::rebuild(&shelled, "shelled.FCStd").err().unwrap();
    assert_eq!(e, "Shell: FreeCAD PartDesign::Thickness (shell) is not rebuilt yet");
    let bracket = convert::history("bracket.FCStd", BRACKET_FCSTD).unwrap();
    let mut history = bracket.clone();
    for (name, kind, tag) in [
        ("Hole", "hole", "PartDesign::Hole"),
        ("Shell", "shell", "PartDesign::Thickness"),
        ("Hole001", "hole", "PartDesign::Hole"),
        ("Hole002", "hole", "PartDesign::Hole"),
    ] {
        history.features.push(feature(name, kind));
        history.types.insert(format!("fcstd:design:feature#{name}"), tag.to_string());
    }
    let e = design::rebuild(&history, "bracket.FCStd").err().unwrap();
    assert_eq!(
        e,
        "Hole, Hole001 and Hole002: FreeCAD PartDesign::Hole (hole) is not rebuilt yet; Shell: FreeCAD PartDesign::Thickness (shell) is not rebuilt yet"
    );
    history.features.push(feature("Hole003", "hole"));
    history.types.insert("fcstd:design:feature#Hole003".to_string(), "PartDesign::Hole".to_string());
    let e = design::rebuild(&history, "bracket.FCStd").err().unwrap();
    assert!(e.starts_with("Hole, Hole001 and 2 more: FreeCAD PartDesign::Hole (hole) is not rebuilt yet; "), "{e}");
    // A feature of a type that is rebuilt stops it first; the types after it are still named.
    let mut history = bracket;
    history.features.extend([feature("Pad001", "extrude"), feature("Hole", "hole"), feature("Pad002", "extrude")]);
    let e = design::rebuild(&history, "bracket.FCStd").err().unwrap();
    assert_eq!(e, "Pad001: no profile; Hole: FreeCAD feature (hole) is not rebuilt yet");
    // A feature that is not rebuilt after a base feature that is.
    let mut history = convert::history("based.FCStd", BASED_FCSTD).unwrap();
    history.features.push(feature("Hole", "hole"));
    let e = design::rebuild(&history, "based.FCStd").err().unwrap();
    assert_eq!(e, "Hole: FreeCAD feature (hole) is not rebuilt yet");
}

/// A body starts from its base only when the file stores one solid for the base, and the base is
/// the body's first solid. What else is refused, saying why.
#[test]
fn a_base_feature_that_cannot_start_a_body_is_refused_with_why() {
    let based = convert::history("based.FCStd", BASED_FCSTD).unwrap();
    let solid = based.stored.after("fcstd:design:feature#BaseFeature").unwrap().unwrap();
    assert_eq!(design::one_solid("Base", &solid), Ok(()));
    let mut none = solid.clone();
    none.bodies.clear();
    assert_eq!(design::one_solid("Base", &none).unwrap_err(), "Base: its stored shape could not be read");
    let mut two = solid.clone();
    two.bodies.extend(solid.bodies.first().cloned());
    assert_eq!(design::one_solid("Base", &two).unwrap_err(), "Base: a copied shape of 2 bodies is not rebuilt yet");
    let mut open = solid.clone();
    open.bodies[0].sheet = true;
    assert_eq!(design::one_solid("Base", &open).unwrap_err(), "Base: a copied shape that is not a solid is not rebuilt yet");

    let copy = |name: &str| {
        let id = format!("fcstd:design:feature#{name}");
        serde_json::json!({"id": id, "name": name, "definition": {"operation": {"kind": "extract", "value": {}}}})
    };
    // A second copy in the body, after the base.
    let mut history = based.clone();
    history.features.insert(1, copy("Later"));
    history.bodies.insert("fcstd:design:feature#Later".to_string(), ("Bracket".to_string(), "Body".to_string()));
    let e = design::rebuild(&history, "based.FCStd").err().unwrap();
    assert_eq!(e, "Later: a copied shape after its body's first solid is not rebuilt yet");
    // The hidden object a body copies is left out whatever its type; a shown one of a type that
    // is not rebuilt stops the rebuild, named.
    let retyped = |object: &str| {
        let mut history = based.clone();
        let id = format!("fcstd:design:feature#{object}");
        for f in history.features.iter_mut().filter(|f| f["id"] == id.as_str()) {
            f["definition"]["operation"] = serde_json::json!({"kind": "stored", "value": {}});
        }
        history
    };
    let d = design::rebuild(&retyped("Blank"), "based.FCStd").unwrap();
    assert_eq!(d.warnings, ["Blank: hidden in FreeCAD, where a body starts from a copy of it; left out"]);
    let e = design::rebuild(&retyped("Bar"), "based.FCStd").err().unwrap();
    assert_eq!(e, "Bar: FreeCAD Part::Box (stored) is not rebuilt yet");
    // A copy that starts another body, for which the file stores no shape.
    let mut history = based;
    history.features.push(copy("Lone"));
    history.bodies.insert("fcstd:design:feature#Lone".to_string(), ("Other".to_string(), "Other".to_string()));
    let e = design::rebuild(&history, "based.FCStd").err().unwrap();
    assert_eq!(e, "Lone: the file stores no shape for it");
}

/// In a file saved from FreeCAD's window the tip feature's shape is shown, and so is a binder;
/// neither is imported beside the body's own shape.
#[test]
fn freecad_shown_tip_and_binders_are_not_imported_twice() {
    for reader in READERS {
        let sf = read(PLATE_FCSTD, "plate.FCStd", reader);
        let solidcraft_doc::FeatureKind::Import { skip, .. } = &sf.kind else { panic!("not an Import feature") };
        let built: Vec<_> = sf.import.bodies.iter().zip(0u64..).filter(|(_, i)| !skip.contains(i)).map(|(b, _)| b).collect();
        assert_eq!(built.len(), 1, "{reader:?}: {} bodies in the file, {} skipped", sf.import.bodies.len(), skip.len());
        let v = solidcraft_kernel::measure(&built[0].body).unwrap().volume;
        assert!((v - 7818.009).abs() < 0.05, "{reader:?}: volume {v}");
    }
}

/// [`BASED_FCSTD`] with a PartDesign Boolean for each `(holder, tool)`: it lists `tool` in its
/// `Group` as FreeCAD lists a tool body, and `holder`, when not empty, is the body it is in, with
/// the dependencies FreeCAD records for both. The file still marks the tool visible.
fn based_with_booleans(booleans: &[(&str, &str)]) -> Vec<u8> {
    use std::io::{Cursor, Read, Write};

    let mut source = zip::ZipArchive::new(Cursor::new(BASED_FCSTD)).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..source.len() {
        let mut entry = source.by_index(i).unwrap();
        if entry.name().unwrap() != "Document.xml" {
            out.raw_copy_file(entry).unwrap();
            continue;
        }
        let mut xml = String::new();
        entry.read_to_string(&mut xml).unwrap();
        for (n, (holder, tool)) in booleans.iter().enumerate() {
            let name = format!("Boolean{n}");
            let mut deps = format!(r#"<Dep Name="{tool}"/>"#);
            if !holder.is_empty() {
                deps += &format!(r#"<Dep Name="{holder}"/>"#);
                let start = format!(r#"<ObjectDeps Name="{holder}" Count=""#);
                let (before, after) = xml.split_once(&start).unwrap();
                let (count, after) = after.split_once(r#"">"#).unwrap();
                let count = count.parse::<usize>().unwrap() + 1;
                xml = format!(r#"{before}{start}{count}"><Dep Name="{name}"/>{after}"#);
            }
            let count = 1 + usize::from(!holder.is_empty());
            let deps = format!(r#"<ObjectDeps Name="{name}" Count="{count}">{deps}</ObjectDeps>"#);
            let object = format!(r#"<Object type="PartDesign::Boolean" name="{name}" id="{}" />"#, 9000 + n);
            let data = format!(
                r#"<Object name="{name}"><Properties Count="1" TransientCount="0"><Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="{tool}"/></LinkList></Property></Properties></Object>"#
            );
            xml = xml
                .replacen("</Objects>", &format!("{object}</Objects>"), 1)
                .replacen("<Object type=", &format!("{deps}<Object type="), 1)
                .replacen("</ObjectData>", &format!("{data}</ObjectData>"), 1);
        }
        let count = 25 + booleans.len();
        for tag in ["Objects", "ObjectData"] {
            xml = xml.replacen(&format!(r#"<{tag} Count="25""#), &format!(r#"<{tag} Count="{count}""#), 1);
        }
        out.start_file("Document.xml", zip::write::SimpleFileOptions::default()).unwrap();
        out.write_all(xml.as_bytes()).unwrap();
    }
    out.finish().unwrap().into_inner()
}

/// The volumes of the bodies an import of `bytes` builds, smallest first.
fn built_volumes(bytes: &[u8], reader: crate::StepReader) -> Vec<f64> {
    let sf = read(bytes, "tools.FCStd", reader);
    let solidcraft_doc::FeatureKind::Import { skip, .. } = &sf.kind else { panic!("not an Import feature") };
    let mut out: Vec<f64> = sf
        .import
        .bodies
        .iter()
        .zip(0u64..)
        .filter(|(_, i)| !skip.contains(i))
        .map(|(b, _)| solidcraft_kernel::measure(&b.body).unwrap().volume)
        .collect();
    out.sort_by(f64::total_cmp);
    out
}

/// #45426: the bodies a PartDesign Boolean uses as tools are not imported beside its result,
/// though the file marks them visible; a body no Boolean uses stays, as does the body a Boolean is
/// in. A tool that is itself a Boolean's result is left out too. Only bodies are tools: the Part box
/// "Bar", which a Boolean depends on here, stays.
#[test]
fn freecad_boolean_tool_bodies_are_not_imported() {
    let bracket = 9500.0 - 36.0 * std::f64::consts::PI;
    let all: &[f64] = &[3000.0, 3000.0, bracket];
    let cases: [(&[(&str, &str)], &[f64]); 4] =
        [(&[], all), (&[("Body", "Stock")], &[3000.0, bracket]), (&[("Body", "Stock"), ("", "Body")], &[3000.0]), (&[("Body", "Bar")], all)];
    for reader in READERS {
        for (booleans, expected) in cases {
            let volumes = built_volumes(&based_with_booleans(booleans), reader);
            let same = volumes.len() == expected.len() && volumes.iter().zip(expected).all(|(a, b)| (a - b).abs() < 0.05);
            assert!(same, "{reader:?}, {booleans:?}: {volumes:?}, not {expected:?}");
        }
    }
}

/// What an import built, body by body, ordered by volume: whether it is whole (not a surface body
/// of the faces that read), its faces, volume and bounding box.
fn built(imp: &solidcraft_kernel::StepImport) -> Vec<(bool, usize, f64, [f64; 6])> {
    let mut out: Vec<_> = imp
        .bodies
        .iter()
        .map(|b| {
            let m = solidcraft_kernel::measure(&b.body).unwrap();
            (b.refused.is_none(), m.faces, m.volume, [m.bbox.min.x, m.bbox.min.y, m.bbox.min.z, m.bbox.max.x, m.bbox.max.y, m.bbox.max.z])
        })
        .collect();
    // By volume and then box, each to a thousandth, so two bodies of nearly one volume (a part
    // placed twice) keep one order whatever the last digits of their volumes are.
    let key = |b: &(bool, usize, f64, [f64; 6])| {
        let mut k = vec![(b.2 * 1e3).round() as i64];
        k.extend(b.3.iter().map(|v| (v * 1e3).round() as i64));
        k
    };
    out.sort_by_key(key);
    out
}

/// Whether two imports built the same bodies: the same number, each as whole, with as many faces,
/// the same volume and the same box (to a millionth of the part's size).
fn same_bodies(a: &[(bool, usize, f64, [f64; 6])], b: &[(bool, usize, f64, [f64; 6])]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            let size = a.3.iter().chain(&b.3).fold(1.0f64, |m, v| m.max(v.abs()));
            a.0 == b.0
                && a.1 == b.1
                && (a.2 - b.2).abs() <= 1e-6 * a.2.abs().max(b.2.abs()).max(1.0)
                && a.3.iter().zip(&b.3).all(|(x, y)| (x - y).abs() <= 1e-6 * size)
        })
}

/// An IGES file read by either reader: by SolidCraft's the Import feature keeps the file restated
/// as STEP text, by cadmpeg's (its IGES decoder) the records the neutral model was read into,
/// with no STEP text in between, as a STEP file read by cadmpeg is kept.
fn read_iges(bytes: &[u8], file: &str, reader: crate::StepReader) -> crate::StepFeature {
    let sf = read(bytes, file, reader);
    let solidcraft_doc::FeatureKind::Import { file: held, step, records, .. } = &sf.kind else { panic!("{file}: not an Import feature") };
    assert_eq!(held, std::path::Path::new(file).file_name().unwrap().to_str().unwrap());
    match reader {
        crate::StepReader::SolidCraft => {
            assert!(step.starts_with("ISO-10303-21"), "{file}: the feature keeps the IGES file restated as STEP");
            assert!(records.is_none(), "{file}: no records with SolidCraft's reader");
        }
        crate::StepReader::Cadmpeg => {
            assert!(step.is_empty(), "{file}: no STEP text in between");
            assert_eq!(records.as_ref().map(|r| r.bodies.len()), Some(sf.import.bodies.len()), "{file}: the feature keeps the records");
        }
    }
    sf
}

/// A solid of known size in an IGES file: its name, colour, volume, area and box.
struct KnownSolid {
    name: &'static str,
    color: Option<[f32; 3]>,
    volume: f64,
    area: f64,
    bbox: [f64; 6],
}

/// Three manifold solid B-reps (186) of known size, each with its name and the first two with a
/// colour (314), as SolidCraft's IGES export writes them: a 10 × 20 × 30 mm box (V = 6000,
/// A = 2(200 + 300 + 600) = 2200), a cylinder of radius 5 and height 12 on the XY plane
/// (V = 300π, A = 2π·5·12 + 2·25π = 170π) and a ball of radius 10 at (50, 0, 0) (V = 4000π/3,
/// A = 400π). Each colour definition is made as IGES 5.3 (4.77) has it, which cadmpeg's decoder
/// requires and SolidCraft's export does not yet write: its status a definition (use flag 02),
/// and its empty name left out rather than written as a zero-length Hollerith string (`0H`).
fn known_solids_iges() -> (String, [KnownSolid; 3]) {
    use cad_values::Vec3;
    use std::f64::consts::PI;
    let block = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
    let pin = solidcraft_kernel::cylinder(Vec3::new(30.0, 0.0, 0.0), Vec3::Z, 5.0, 12.0).unwrap();
    let ball = solidcraft_kernel::sphere(Vec3::new(50.0, 0.0, 0.0), 10.0).unwrap();
    let known = [
        KnownSolid { name: "Block", color: Some([1.0, 0.5, 0.0]), volume: 6000.0, area: 2200.0, bbox: [0.0, 0.0, 0.0, 10.0, 20.0, 30.0] },
        KnownSolid { name: "Pin", color: Some([0.0, 0.0, 1.0]), volume: 300.0 * PI, area: 170.0 * PI, bbox: [25.0, -5.0, 0.0, 35.0, 5.0, 12.0] },
        KnownSolid { name: "Ball", color: None, volume: 4000.0 * PI / 3.0, area: 400.0 * PI, bbox: [40.0, -10.0, -10.0, 60.0, 10.0, 10.0] },
    ];
    let bodies: Vec<solidcraft_kernel::ExportBody> = [&block, &pin, &ball]
        .iter()
        .zip(&known)
        .map(|(body, k)| solidcraft_kernel::ExportBody { name: k.name.into(), body, color: k.color })
        .collect();
    let header = solidcraft_kernel::StepHeader { file_name: "solids.igs".into(), ..Default::default() };
    let text = solidcraft_kernel::iges_export_bodies(&bodies, &header).unwrap();
    let text: String = text
        .lines()
        .map(|l| {
            let section = l.get(72..73);
            let seq: u64 = l.get(73..).and_then(|s| s.trim().parse().ok()).unwrap_or(0);
            if section == Some("P") && l.contains(",0H;") {
                // A parameter line ending in an empty name (`,0H;`) ends with the field left out.
                format!("{}\n", l.replacen(",0H;", ";   ", 1))
            } else if section == Some("D") && seq % 2 == 1 && l.get(..8).is_some_and(|t| t.trim() == "314") {
                format!("{}00000200{}\n", &l[..64], &l[72..])
            } else {
                format!("{l}\n")
            }
        })
        .collect();
    (text, known)
}

/// IGES solids come in with their names, colours, volumes, areas and boxes through either reader,
/// the reader chosen as for STEP: SolidCraft's keeps the STEP it restates the file as, cadmpeg's
/// IGES decoder the records.
#[test]
fn iges_solids_keep_their_names_colours_and_sizes_with_either_reader() {
    let (text, known) = known_solids_iges();
    for reader in READERS {
        let sf = read_iges(text.as_bytes(), "parts/solids.IGS", reader);
        assert_eq!(sf.import.bodies.len(), known.len(), "{reader:?}: {:?}", sf.warnings);
        for k in &known {
            let what = format!("{} ({reader:?})", k.name);
            let i = sf.body_names.iter().position(|n| n == k.name).unwrap_or_else(|| panic!("{what}: names {:?}", sf.body_names));
            let b = &sf.import.bodies[i];
            assert!(b.refused.is_none(), "{what}: a whole solid");
            assert_eq!(b.body.color(), k.color, "{what}: {:?}", sf.warnings);
            let m = solidcraft_kernel::measure(&b.body).unwrap();
            assert!((m.volume - k.volume).abs() < 1e-3 * k.volume, "{what}: volume {} vs {}", m.volume, k.volume);
            assert!((m.area - k.area).abs() < 1e-3 * k.area, "{what}: area {} vs {}", m.area, k.area);
            let got = [m.bbox.min.x, m.bbox.min.y, m.bbox.min.z, m.bbox.max.x, m.bbox.max.y, m.bbox.max.z];
            assert!(got.iter().zip(k.bbox).all(|(g, w)| (g - w).abs() < 1e-3), "{what}: box {got:?} vs {:?}", k.bbox);
        }
    }
    let by = READERS.map(|r| built(&read(text.as_bytes(), "solids.igs", r).import));
    assert!(same_bodies(&by[0], &by[1]), "the two readers built different bodies: {:?} vs {:?}", by[0], by[1]);
}

/// The IGES import kernel cases: boxes of trimmed planes (one, or two apart), a dome of a
/// revolved arc and a patch with a square hole, each of a size `expected.json` derives by hand.
const IGES_CASES: [&str; 7] = [
    "3359-iges-trim-pieces-written-end-to-start",
    "3806-iges-revolved-arc-spherical-cap-dome",
    "3845-iges-trim-pieces-miss-by-a-gap",
    "3886-iges-bspline-curve-over-tiny-knot-span",
    "3912-iges-hole-trim-first-piece-reversed",
    "3913-iges-trim-curve-first-piece-reversed",
    "3972-iges-two-separate-closed-boxes",
];

/// Each IGES kernel case read by SolidCraft's reader builds what the case expects (its bodies,
/// faces, area, volume and, where given, box). cadmpeg's IGES decoder (0.7.12) reads trimmed
/// surfaces (144), but these files are written by hand, with numbers that run from one card on to
/// the next, which IGES does not allow: it leaves each such surface out with a warning naming it.
/// With the cadmpeg reader a file is therefore refused with a message naming it, read in part
/// with every missing face named, or read whole as the same bodies; never imported as something
/// else without saying so.
#[test]
fn iges_kernel_cases_with_either_reader() {
    const UNREAD: &str = "iges/parameter.data-quarantined";
    let cases = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/kernel-cases/import");
    for c in IGES_CASES {
        let expected: serde_json::Value = serde_json::from_slice(&std::fs::read(cases.join(c).join("expected.json")).unwrap()).unwrap();
        let bytes = std::fs::read(cases.join(c).join("input.igs")).unwrap();
        let file = format!("dir/{c}.igs");
        let sf = read_iges(&bytes, &file, crate::StepReader::SolidCraft);
        let measured: Vec<_> = sf.import.bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap()).collect();
        let what = format!("{c}: {:?}", sf.warnings);
        assert_eq!(measured.len() as u64, expected["body_count"].as_u64().unwrap(), "{what}");
        assert_eq!(measured.iter().map(|m| m.faces as u64).sum::<u64>(), expected["faces"].as_u64().unwrap(), "{what}");
        let area: f64 = measured.iter().map(|m| m.area).sum();
        let want = expected["area_mm2"].as_f64().unwrap();
        assert!((area - want).abs() < 1e-3 * want, "{what}: area {area} vs {want}");
        if let Some(want) = expected["volume_mm3"].as_f64() {
            let volume: f64 = measured.iter().map(|m| m.volume).sum();
            assert!((volume - want).abs() < 1e-3 * want, "{what}: volume {volume} vs {want}");
        }
        if let Some(bbox) = expected.get("bbox") {
            let m = &measured[0].bbox;
            let got = [m.min.x, m.min.y, m.min.z, m.max.x, m.max.y, m.max.z];
            let want: Vec<f64> = ["min", "max"].iter().flat_map(|k| bbox[k].as_array().unwrap().iter().map(|v| v.as_f64().unwrap())).collect();
            assert!(got.iter().zip(&want).all(|(g, w)| (g - w).abs() < 1e-3), "{what}: box {got:?} vs {want:?}");
        }
        match crate::step_import_feature_read(&bytes, &file, crate::StepNames::default(), crate::StepReader::Cadmpeg) {
            Err(e) => assert!(e.to_string().contains(&format!("{c}.igs")), "{c}: the message names the file: {e}"),
            Ok(theirs) if theirs.warnings.iter().any(|w| w.contains(UNREAD)) => {
                // Read in part: the faces that came in and the ones named as unread are all of them.
                let read: usize = built(&theirs.import).iter().map(|b| b.1).sum();
                let unread = theirs.warnings.iter().filter(|w| w.contains(UNREAD)).count();
                assert_eq!((read + unread) as u64, expected["faces"].as_u64().unwrap(), "{c}: {:?}", theirs.warnings);
            }
            Ok(theirs) => assert!(same_bodies(&built(&theirs.import), &built(&sf.import)), "{c}: cadmpeg built different bodies"),
        }
    }
}

#[test]
fn a_byte_counted_legacy_file_name_preserves_the_iges_producer_and_solid() {
    // Replace the seven data bytes of the global file name, keeping its length and the
    // following producer field. The old text-first reader lost the G card after decoding it.
    let mut bytes = box_iges("Example CAD").into_bytes();
    let start = bytes.windows(9).position(|w| w == b"7Hbox.igs").unwrap() + 2;
    bytes[start..start + 7].copy_from_slice(&[0xa5, 0x44, 0xb6, 0x62, b'.', b'i', b'g']);
    let feature = read_iges(&bytes, "box.igs", crate::StepReader::SolidCraft);
    assert_eq!(feature.import.bodies.len(), 1);
    assert_eq!(feature.import.system, "Example CAD");
}

#[test]
fn an_iges_body_keeps_a_utf8_character_split_between_parameter_cards() {
    let prefix = "a".repeat(60);
    let mut bytes = named_box_iges(&format!("{prefix}XX end")).into_bytes();
    let mut cards = bytes.split_mut(|b| *b == b'\n').filter(|line| line.get(72) == Some(&b'P'));
    let first = cards.find(|card| card[63] == b'X').unwrap();
    first[63] = 0xc3;
    let next = cards.next().unwrap();
    assert_eq!(next[0], b'X');
    next[0] = 0xa9;
    let feature = read_iges(&bytes, "box.igs", crate::StepReader::SolidCraft);
    assert_eq!(feature.body_names, [format!("{prefix}é end")]);
}

/// The cadmpeg IGES reader reads only IGES: STEP text named `.igs`, garbage and an empty file
/// are refused with a message naming the file, and IGES contents are not read as STEP.
#[test]
fn the_cadmpeg_iges_reader_refuses_what_is_not_iges() {
    for (bytes, name) in [(STEP_TEXT.as_bytes(), "x.igs"), (b"\0\0garbage".as_slice(), "x.iges"), (b"".as_slice(), "x.igs")] {
        let e = cadmpeg_iges_records(bytes, name).expect_err(name);
        assert!(e.starts_with(name), "{name}: the message names the file: {e}");
    }
    let (iges, _) = known_solids_iges();
    assert!(cadmpeg_iges_records(iges.as_bytes(), "solids.step").is_err(), "only .igs and .iges");
    assert!(cadmpeg_step_records(iges.as_bytes(), "solids.step").is_err(), "IGES contents are not STEP");
}

/// A 10 × 20 × 30 mm box as SolidCraft's STEP export writes it, its header saying it is from
/// `description` (FILE_DESCRIPTION), `preprocessor` and `system` (FILE_NAME's preprocessor version
/// and originating system), each written as it stands between the quotes.
fn box_step(description: &str, preprocessor: &str, system: &str) -> String {
    let block = solidcraft_kernel::box_solid(cad_values::Vec3::ZERO, cad_values::Vec3::new(10.0, 20.0, 30.0)).unwrap();
    let text = solidcraft_kernel::step_export(&[&block], "").unwrap();
    let (described, named) = ("FILE_DESCRIPTION(('SolidCraft model')", "'SolidCraft','SolidCraft'");
    assert!(text.contains(described) && text.contains(named), "{text}");
    text.replacen(described, &format!("FILE_DESCRIPTION(('{description}')"), 1).replacen(named, &format!("'{preprocessor}','{system}'"), 1)
}

fn named_box_iges(name: &str) -> String {
    let block = solidcraft_kernel::box_solid(cad_values::Vec3::ZERO, cad_values::Vec3::new(10.0, 20.0, 30.0)).unwrap();
    let body = solidcraft_kernel::ExportBody { name: name.into(), body: &block, color: None };
    let header = solidcraft_kernel::StepHeader { file_name: "box.igs".into(), ..Default::default() };
    solidcraft_kernel::iges_export_bodies(&[body], &header).unwrap()
}

/// The same box as SolidCraft's IGES export writes it, its global section's native system ID
/// (field 5) `native` as a Hollerith string (left out when empty). The global section is
/// rewritten whole: its fields run on from line to line, 72 columns each.
fn box_iges(native: &str) -> String {
    let text = named_box_iges("Block");
    let section = |l: &str| l.get(72..73).unwrap_or("").to_string();
    let global: String = text.lines().filter(|l| section(l) == "G").map(|l| l[..72].trim_end()).collect();
    // Field 4 (the file name) then field 5 (the native system ID) then 6 (the preprocessor).
    let field = "7Hbox.igs,10HSolidCraft,19H";
    assert!(global.contains(field), "{global}");
    let holl = if native.is_empty() { String::new() } else { format!("{}H{native}", native.len()) };
    let global: Vec<char> = global.replacen(field, &format!("7Hbox.igs,{holl},19H"), 1).chars().collect();
    let mut out = String::new();
    let mut lines = 0;
    for l in text.lines() {
        match section(l).as_str() {
            "G" if lines == 0 => {
                for chunk in global.chunks(72) {
                    lines += 1;
                    out.push_str(&format!("{:<72}G{lines:>7}\n", chunk.iter().collect::<String>()));
                }
            }
            "G" => {}
            "T" => out.push_str(&format!("{}G{lines:>7}{}\n", &l[..8], &l[16..])),
            _ => out.push_str(&format!("{l}\n")),
        }
    }
    out
}

/// The program that wrote a STEP file is read by the cadmpeg route as SolidCraft's reader reads
/// it, so a file from a Y-up program is offered the same stand-up: the originating system and
/// preprocessor version of FILE_NAME and the FILE_DESCRIPTION text, from the headers written here,
/// a doubled quote, an escaped character and an `ENDSEC;` inside a string included.
#[test]
fn both_readers_name_the_program_that_wrote_a_step_file() {
    let cases = [
        (("SolidCraft model", "SolidCraft", "SolidCraft"), ("SolidCraft model", "SolidCraft", "SolidCraft")),
        (("Part", "SwSTEP 2.0", "SolidWorks 2021"), ("Part", "SwSTEP 2.0", "SolidWorks 2021")),
        (("SolidWorks export", "Example CAD", "Example CAD"), ("SolidWorks export", "Example CAD", "Example CAD")),
        (("Part", "Example CAD", "Example CAD"), ("Part", "Example CAD", "Example CAD")),
        (("Part", "", ""), ("Part", "", "")),
        (("It''s ENDSEC; here", "Caf\\X2\\00E9\\X0\\ CAD", "Example CAD"), ("It's ENDSEC; here", "Café CAD", "Example CAD")),
    ];
    for ((description, preprocessor, system), want) in cases {
        let text = box_step(description, preprocessor, system);
        for reader in READERS {
            let sf = read(text.as_bytes(), "dir/box.step", reader);
            let i = &sf.import;
            assert_eq!((i.description.as_str(), i.preprocessor.as_str(), i.system.as_str()), want, "{reader:?}");
        }
        let records = cadmpeg_step_records(text.as_bytes(), "box.step").unwrap();
        assert_eq!(records.records.system, want.2, "the records keep the program");
    }
}

/// A header field's text may hold the `ENDSEC` keyword many times: each is inside a string and
/// ends nothing, so the header's real end is still found and the program named, and the keyword
/// text does not use up the tries.
#[test]
fn keyword_text_in_a_header_field_does_not_hide_the_header_end() {
    let noise = "ENDSEC ".repeat(super::STEP_HEADER_ENDS + 8);
    let text = box_step(&noise, "Example CAD", "SolidWorks 2021");
    let got = super::step_producer(text.as_bytes());
    assert_eq!((got.system.as_str(), got.preprocessor.as_str()), ("SolidWorks 2021", "Example CAD"));
}

/// A header comment may hold the `ENDSEC` keyword too: each ends nothing, so the header's real
/// end is still found and the program named, and the keyword text does not use up the tries.
#[test]
fn keyword_text_in_a_header_comment_does_not_hide_the_header_end() {
    let noise = format!("/* {} */", "ENDSEC ".repeat(super::STEP_HEADER_ENDS + 8));
    let text = box_step("Part", "Example CAD", "SolidWorks 2021");
    let text = text.replacen("FILE_DESCRIPTION(", &format!("{noise}FILE_DESCRIPTION("), 1);
    let got = super::step_producer(text.as_bytes());
    assert_eq!((got.system.as_str(), got.preprocessor.as_str()), ("SolidWorks 2021", "Example CAD"));
}

/// Every STEP file of the conformance set and the import kernel cases: its header read alone is
/// the header SolidCraft's parser reads with the whole file.
#[test]
fn a_step_header_read_alone_is_the_whole_files() {
    let mut files: Vec<std::path::PathBuf> = Vec::new();
    for dir in ["../../tests/step-conformance", "../../tests/kernel-cases/import"] {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(dir);
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            if p.extension().is_some_and(|e| e == "step") {
                files.push(p);
            } else if p.join("input.step").is_file() {
                files.push(p.join("input.step"));
            }
        }
    }
    assert!(files.len() > 30, "{} files", files.len());
    for p in files {
        let bytes = std::fs::read(&p).unwrap();
        let Ok(ex) = solidcraft_kernel::api::record::step::p21::parse(&crate::step_text(&bytes)) else { continue };
        let got = super::step_producer(&bytes);
        assert_eq!((got.system, got.preprocessor, got.description), (ex.originating_system, ex.preprocessor, ex.description), "{}", p.display());
    }
}

/// The program that wrote an IGES file (its global section's native system ID) is read by the
/// cadmpeg route, from the cards cadmpeg keeps, as SolidCraft's reader reads it: a Y-up program,
/// another one, a name with a backslash and spaces around it (ASCII without control characters, a
/// backslash a space, trimmed), one that runs on to the next line, and none.
#[test]
fn both_readers_name_the_program_that_wrote_an_iges_file() {
    let long = "A long name that runs on past the end of the global section's line, onto the next";
    for (native, want) in
        [("SolidWorks 2021", "SolidWorks 2021"), ("Example CAD", "Example CAD"), ("  Solid\\Works 2019 ", "Solid Works 2019"), (long, long), ("", "")]
    {
        let text = box_iges(native);
        assert_eq!(solidcraft_kernel::iges_native_system(&text), want, "{native:?}: {text}");
        for reader in READERS {
            let sf = read_iges(text.as_bytes(), "dir/box.igs", reader);
            assert_eq!(sf.import.system, want, "{native:?} ({reader:?}): {:?}", sf.warnings);
        }
    }
}

/// Hostile headers never panic either reader: a very long program name, control characters,
/// bytes that are not UTF-8, no FILE_NAME or no header at all, `ENDSEC` again and again where the
/// header should end; and an IGES global section that is long, has control characters, or is
/// missing. Where both readers read the file, they name the same program.
#[test]
fn hostile_headers_never_panic_either_reader() {
    let long = "W".repeat(200_000);
    let full = box_step("Part", "Example CAD", "Example CAD");
    let data = full.find("DATA;").unwrap();
    let mut steps: Vec<Vec<u8>> = [
        box_step("Part", "Example CAD", &long),
        box_step("Part\u{1}\u{7f}", "Solid\u{0}Works", "SolidWorks\u{8}\u{1b}[2J"),
        box_step("Part", "Example CAD", "Solid\\Works\\"),
        full.replacen("FILE_NAME(", "FILE_NAMES(", 1),
        full.replacen("FILE_DESCRIPTION((", "/* ENDSEC ENDSEC ENDSEC ENDSEC ENDSEC ENDSEC ENDSEC ENDSEC ENDSEC */FILE_DESCRIPTION((", 1),
        format!("ISO-10303-21;\n{}", &full[data..]),
    ]
    .into_iter()
    .map(String::into_bytes)
    .collect();
    let mut latin = box_step("Part", "Example CAD", "SolidWorks Caf_").into_bytes();
    let at = latin.windows(4).position(|w| w == b"Caf_").unwrap() + 3;
    latin[at] = 0xe9;
    steps.push(latin);
    let header = |i: &solidcraft_kernel::StepImport| (i.system.clone(), i.preprocessor.clone(), i.description.clone());
    for b in &steps {
        let _ = super::step_producer(b);
        let ours = crate::step_import_feature_read(b, "x.step", crate::StepNames::default(), crate::StepReader::SolidCraft);
        let theirs = crate::step_import_feature_read(b, "x.step", crate::StepNames::default(), crate::StepReader::Cadmpeg);
        if let (Ok(o), Ok(t)) = (ours, theirs) {
            assert_eq!(header(&o.import), header(&t.import));
        }
    }
    let mut igs = vec![box_iges(&"W".repeat(100_000)), box_iges("Solid\u{1}Works\u{7f}"), box_iges("SolidWorks")];
    let no_global: String = igs[2].lines().filter(|l| l.get(72..73) != Some("G")).map(|l| format!("{l}\n")).collect();
    igs.push(no_global);
    for text in &igs {
        let _ = solidcraft_kernel::iges_native_system(text);
        let ours = crate::step_import_feature_read(text.as_bytes(), "x.igs", crate::StepNames::default(), crate::StepReader::SolidCraft);
        let theirs = crate::step_import_feature_read(text.as_bytes(), "x.igs", crate::StepNames::default(), crate::StepReader::Cadmpeg);
        if let (Ok(o), Ok(t)) = (ours, theirs) {
            assert_eq!(o.import.system, t.import.system);
        }
    }
    for garbage in [b"".as_slice(), b"ENDSEC;ENDSEC;", b"ISO-10303-21;\nHEADER;FILE_NAME('", &[0xff; 300]] {
        assert_eq!(super::step_producer(garbage), super::Producer::default());
        let _ = solidcraft_kernel::iges_native_system(&String::from_utf8_lossy(garbage));
    }
}

/// A header followed by one line longer than the bytes read for it (a file written without line
/// breaks after its first) is read, and so is one where the limit splits a UTF-8 character: the
/// program is the one SolidCraft's reader names from the whole file.
#[test]
fn a_step_header_before_a_long_line_is_read() {
    let text = box_step("Part", "SwSTEP 2.0", "SolidWorks 2021");
    let (first, rest) = text.split_once('\n').unwrap();
    let rest = rest.replace(['\r', '\n'], "");
    let data = rest.find("DATA;").unwrap() + "DATA;".len();
    for pad in ["x", "é"] {
        // A comment in the data section takes the line past the limit; with "é" the limit falls
        // inside a two-byte character.
        let before = first.len() + 1 + data + "/*".len();
        let mut comment = "x".repeat(super::STEP_HEADER_BYTES - before - 1);
        comment.push_str(&pad.repeat(300 << 10));
        let long = format!("{first}\n{}/*{comment}*/{}", &rest[..data], &rest[data..]);
        assert!(long.len() > super::STEP_HEADER_BYTES && long.lines().nth(1).unwrap().len() > super::STEP_HEADER_BYTES);
        if pad == "é" {
            assert!(!long.is_char_boundary(super::STEP_HEADER_BYTES), "the limit splits a character");
        }
        let got = super::step_producer(long.as_bytes());
        assert_eq!((got.system.as_str(), got.preprocessor.as_str(), got.description.as_str()), ("SolidWorks 2021", "SwSTEP 2.0", "Part"), "{pad:?}");
        let ours = solidcraft_kernel::step_import(&long).unwrap();
        assert_eq!(got.system, ours.system, "{pad:?}");
    }
}

/// The washer with the CAx-IF validation properties a CAD system writes for it: its volume and its
/// centre, as `volume` and `centre` give them.
fn washer_stating(volume: f64, centre: [f64; 3]) -> String {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance");
    let text = std::fs::read_to_string(dir.join("washer.step")).unwrap();
    let [x, y, z] = centre;
    let props = format!(
        "#300=PROPERTY_DEFINITION('geometric validation property','volume and centre',#13);\n\
         #301=REPRESENTATION('',(#302,#303),#5);\n\
         #302=MEASURE_REPRESENTATION_ITEM('volume measure',VOLUME_MEASURE({volume:?}),#304);\n\
         #303=CARTESIAN_POINT('centre point',({x:?},{y:?},{z:?}));\n\
         #304=DERIVED_UNIT((#305));\n#305=DERIVED_UNIT_ELEMENT(#1,3.);\n\
         #306=PROPERTY_DEFINITION_REPRESENTATION(#300,#301);\n"
    );
    let at = text.rfind("ENDSEC;").unwrap();
    format!("{}{props}{}", &text[..at], &text[at..])
}

/// A part whose bodies measure what its file states imports with no warning about it; one whose
/// file states another volume or centre is named, with both figures, as an issue about the file in
/// the import's report (what the History tooltip, the status line and Copy Warning Message show)
/// and once among the open's warnings.
#[test]
fn a_part_that_measures_other_than_its_file_says_is_named() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance");
    let ours = solidcraft_kernel::step_import(&std::fs::read_to_string(dir.join("washer.step")).unwrap()).unwrap();
    let m = solidcraft_kernel::measure(&ours.bodies[0].body).unwrap();
    let (v, c) = (m.volume, [m.centroid.x, m.centroid.y, m.centroid.z]);
    let checked = |text: String| {
        let f = crate::step_import_feature_read(text.as_bytes(), "washer.step", crate::StepNames::default(), crate::StepReader::Cadmpeg).unwrap();
        let issues: Vec<String> = f
            .import
            .report
            .issues
            .iter()
            .filter(|i| i.kind == solidcraft_kernel::IssueKind::File && i.detail.contains("the file states"))
            .map(|i| i.detail.clone())
            .collect();
        let warned: Vec<&String> = f.warnings.iter().filter(|w| w.contains("the file states")).collect();
        assert_eq!(warned, issues.iter().collect::<Vec<_>>(), "the open's warnings say each once");
        // The design keeps it with its records: an evaluation of them reports it too.
        let solidcraft_doc::FeatureKind::Import { records: Some(records), .. } = &f.kind else { panic!("an import kept as records") };
        assert_eq!(solidcraft_kernel::records_import(records).unwrap().report, f.import.report);
        issues
    };
    assert_eq!(checked(washer_stating(v, c)), Vec::<String>::new(), "the washer as its file states it");
    let volume = checked(washer_stating(v * 1.1, c));
    assert!(volume.len() == 1 && volume[0].contains("volume") && volume[0].contains("9.091% off"), "{volume:?}");
    let centre = checked(washer_stating(v, [c[0] + 5.0, c[1], c[2]]));
    assert!(centre.len() == 1 && centre[0].contains("centre") && centre[0].contains("5.0000 mm away"), "{centre:?}");
}

/// In an assembly the file states a part's centre in the part's own coordinates: a part placed
/// turned and moved is checked there, not where the assembly puts it.
#[test]
fn a_placed_parts_centre_is_checked_in_its_own_coordinates() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance");
    let text = std::fs::read_to_string(dir.join("cylinder_placed.step")).unwrap();
    // Our reader's world centre, taken back through our reader's placement of the part.
    let ours = solidcraft_kernel::step_import(&text).unwrap();
    let m = solidcraft_kernel::measure(&ours.bodies[0].body).unwrap();
    let t = ours.tree[0].children[0].transform;
    let p = [m.centroid.x - t[3][0], m.centroid.y - t[3][1], m.centroid.z - t[3][2]];
    let own: [f64; 3] = std::array::from_fn(|i| (0..3).map(|j| t[i][j] * p[j]).sum());
    let world = [m.centroid.x, m.centroid.y, m.centroid.z];
    assert!((0..3).map(|i| (own[i] - world[i]).det_powi(2)).sum::<f64>().sqrt() > 1.0, "the part is placed away from where it is defined");
    let stating = |c: [f64; 3]| {
        let [x, y, z] = c;
        let props = format!(
            "#300=PROPERTY_DEFINITION('geometric validation property','centre',#21);\n\
             #301=REPRESENTATION('',(#303),#5);\n\
             #303=CARTESIAN_POINT('centre point',({x:?},{y:?},{z:?}));\n\
             #306=PROPERTY_DEFINITION_REPRESENTATION(#300,#301);\n"
        );
        let at = text.rfind("ENDSEC;").unwrap();
        let records = cadmpeg_step_records(format!("{}{props}{}", &text[..at], &text[at..]).as_bytes(), "cylinder_placed.step").unwrap().records;
        records.warnings.into_iter().filter(|w| w.contains("the file states")).collect::<Vec<_>>()
    };
    assert_eq!(stating(own), Vec::<String>::new());
    assert_eq!(stating(world).len(), 1, "the world centre is not the part's own");
    // A figure on the assembly (#13) is a total over its placed parts, which the neutral model does
    // not compose: it is not compared, rather than against the assembly's own bodies (none).
    let props = "#300=PROPERTY_DEFINITION('geometric validation property','volume',#13);\n\
         #301=REPRESENTATION('',(#302),#5);\n\
         #302=MEASURE_REPRESENTATION_ITEM('volume measure',VOLUME_MEASURE(1.),#304);\n\
         #304=DERIVED_UNIT((#305));\n#305=DERIVED_UNIT_ELEMENT(#1,3.);\n\
         #306=PROPERTY_DEFINITION_REPRESENTATION(#300,#301);\n";
    let at = text.rfind("ENDSEC;").unwrap();
    let super::RecordsRead { records, warnings, .. } =
        cadmpeg_step_records(format!("{}{props}{}", &text[..at], &text[at..]).as_bytes(), "cylinder_placed.step").unwrap();
    assert!(!records.warnings.iter().chain(&warnings).any(|w| w.contains("the file states")), "{warnings:?}");
}

// Export through cadmpeg. Expected boxes, volumes, names and colours come from the designs'
// own dimensions and looks; nothing is taken from SolidCraft's output.

/// A box `size` with its corner at `at`, as a new body in component `component`.
fn add_box(doc: &mut solidcraft_doc::Document, at: cad_values::Vec3, size: [f64; 3], component: u64) {
    let id = doc
        .add_feature(
            solidcraft_doc::FeatureKind::Box {
                corner: solidcraft_doc::point_expr(at),
                length: size[0].to_string().into(),
                width: size[1].to_string().into(),
                height: size[2].to_string().into(),
                operation: solidcraft_doc::Operation::NewBody,
                centred: false,
                turn: None,
            },
            None,
        )
        .unwrap();
    doc.feature_mut(id).unwrap().component = component;
}

/// A 6 mm cylinder 15 mm high standing at x = 80 mm, as a new body.
fn add_cylinder(doc: &mut solidcraft_doc::Document) {
    doc.add_feature(
        solidcraft_doc::FeatureKind::Cylinder {
            base: solidcraft_doc::point_expr(cad_values::Vec3::new(80.0, 0.0, 0.0)),
            axis: solidcraft_doc::dir_expr(cad_values::Vec3::Z),
            radius: "6".into(),
            height: "15".into(),
            operation: solidcraft_doc::Operation::NewBody,
            references: Vec::new(),
        },
        None,
    )
    .unwrap();
}

/// A sphere of radius 6 mm at x = 80 mm.
fn add_sphere(doc: &mut solidcraft_doc::Document) {
    doc.add_feature(
        solidcraft_doc::FeatureKind::Sphere {
            center: solidcraft_doc::point_expr(cad_values::Vec3::new(80.0, 0.0, 0.0)),
            radius: "6".into(),
            operation: solidcraft_doc::Operation::NewBody,
        },
        None,
    )
    .unwrap();
}

fn evaluated(doc: &solidcraft_doc::Document) -> solidcraft_doc::Model {
    let mut model = solidcraft_doc::Model::new();
    model.evaluate(doc);
    model
}

/// `doc` exported through cadmpeg as `file` in `format`, every body, at standard quality.
fn exported(doc: &solidcraft_doc::Document, file: &str, format: crate::Format) -> Result<(Vec<u8>, Vec<String>), String> {
    let model = evaluated(doc);
    let world = solidcraft_doc::world_state(doc, &model.state()).unwrap();
    cadmpeg_export(doc, &model.state(), &world, &[], &crate::CadmpegOptions::default(), file, crate::MeshQuality::Standard, format)
        .map(|e| (e.bytes, e.warnings))
}

/// Each imported body's volume and box (`[min, max]`), sorted, rounded to a micrometre.
fn solids(sf: &crate::StepFeature) -> Vec<(i64, [i64; 6])> {
    let mut out: Vec<(i64, [i64; 6])> = sf
        .import
        .bodies
        .iter()
        .map(|b| {
            let m = solidcraft_kernel::measure(&b.body).unwrap();
            let bb = [m.bbox.min.x, m.bbox.min.y, m.bbox.min.z, m.bbox.max.x, m.bbox.max.y, m.bbox.max.z];
            ((m.volume * 1e3).round() as i64, bb.map(|v| (v * 1e3).round() as i64))
        })
        .collect();
    out.sort();
    out
}

fn solid(volume: f64, bb: [f64; 6]) -> (i64, [i64; 6]) {
    ((volume * 1e3).round() as i64, bb.map(|v| (v * 1e3).round() as i64))
}

/// An imported body's box, in micrometres.
fn body_box(b: &solidcraft_kernel::ImportedBody) -> [i64; 6] {
    let bb = solidcraft_kernel::measure(&b.body).unwrap().bbox;
    [bb.min.x, bb.min.y, bb.min.z, bb.max.x, bb.max.y, bb.max.z].map(|v| (v * 1e3).round() as i64)
}

/// A frame holding a needle placed twice: the first needle turned a quarter about Z and moved
/// 100 mm along X, the second moved 50 mm along Y. Each box is 10 × 20 × 30 mm; the needle's
/// corner is at x = 5 mm in its component.
fn galvanometer() -> solidcraft_doc::Document {
    use cad_values::Vec3;
    let mut doc = solidcraft_doc::Document::new("Galvanometer");
    let frame = doc.add_component(Some("Frame"), 0).unwrap();
    let needle = doc.add_component(Some("Needle"), frame).unwrap();
    add_box(&mut doc, Vec3::ZERO, [10.0, 20.0, 30.0], frame);
    add_box(&mut doc, Vec3::new(5.0, 0.0, 0.0), [10.0, 20.0, 30.0], needle);
    let turned = solidcraft_doc::rigid(Vec3::new(100.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, std::f64::consts::FRAC_PI_2);
    doc.occurrences.iter_mut().find(|o| o.component == needle).unwrap().transform = turned;
    doc.add_occurrence(needle, frame, solidcraft_doc::rigid(Vec3::new(0.0, 50.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0)).unwrap();
    doc
}

/// Where the galvanometer's three boxes are: a quarter turn about Z takes the needle's x 5..15,
/// y 0..20 to x -20..-0, y 5..15, then 100 mm along X.
fn galvanometer_solids() -> Vec<(i64, [i64; 6])> {
    let mut want = vec![
        solid(6000.0, [0.0, 0.0, 0.0, 10.0, 20.0, 30.0]),
        solid(6000.0, [80.0, 5.0, 0.0, 100.0, 15.0, 30.0]),
        solid(6000.0, [5.0, 50.0, 0.0, 15.0, 70.0, 30.0]),
    ];
    want.sort();
    want
}

/// A 10 × 20 × 30 mm box exports to Rhino as an exact solid, named after the body, and reads back
/// through both of SolidCraft's Rhino readers as that box, with nothing reported lost.
#[test]
fn a_box_exports_to_rhino_and_reads_back() {
    let mut doc = solidcraft_doc::Document::new("Block");
    add_box(&mut doc, cad_values::Vec3::ZERO, [10.0, 20.0, 30.0], 0);
    let (bytes, warnings) = exported(&doc, "block.3dm", crate::Format::RHINO).unwrap();
    assert!(bytes.starts_with(b"3D Geometry File Format "), "{:?}", bytes.get(..32));
    assert!(warnings.is_empty(), "{warnings:?}");
    let name = evaluated(&doc).state().bodies[0].name.clone();
    for reader in READERS {
        let sf = read(&bytes, "block.3dm", reader);
        assert_eq!(solids(&sf), vec![solid(6000.0, [0.0, 0.0, 0.0, 10.0, 20.0, 30.0])], "{reader:?}");
        // `Body1` reads as a placeholder, so by default the body is named after the file; the
        // records keep the object's own name.
        assert_eq!(sf.body_names, vec!["block".to_string()], "{reader:?}");
        if reader == crate::StepReader::Cadmpeg {
            let own = crate::step_import_feature_read(&bytes, "block.3dm", crate::StepNames::Solid, reader).unwrap();
            assert_eq!(own.body_names, vec![name.clone()]);
        }
    }
}

/// A body's look is its colour in the Rhino file, sRGB as SolidCraft keeps it (a Rhino colour is
/// the bytes themselves); a sphere, whose round faces cadmpeg's Rhino writer cannot write
/// exactly yet, is written as its mesh, with warnings naming it, and that mesh spans the
/// sphere: radius 6 mm, at x = 80 mm.
#[test]
fn rhino_export_keeps_colours_and_writes_a_sphere_as_its_mesh() {
    let mut doc = solidcraft_doc::Document::new("Parts");
    add_box(&mut doc, cad_values::Vec3::ZERO, [10.0, 20.0, 30.0], 0);
    add_sphere(&mut doc);
    let names: Vec<String> = evaluated(&doc).state().bodies.iter().map(|b| b.name.clone()).collect();
    doc.appearances.bodies.insert(names[0].clone(), solidcraft_doc::appearance::Look::custom([255, 128, 0], 1.0));
    doc.appearances.bodies.insert(names[1].clone(), solidcraft_doc::appearance::Look::custom([0, 64, 255], 1.0));
    let (bytes, warnings) = exported(&doc, "parts.3dm", crate::Format::RHINO).unwrap();
    let sphere = &names[1];
    assert!(warnings.iter().any(|w| w.starts_with(&format!("{sphere}: written as its mesh only"))), "{warnings:?}");
    assert!(warnings.iter().any(|w| w.starts_with(&format!("{sphere}: written as a mesh without its name or colour"))), "{warnings:?}");
    // The box reads back through SolidCraft's readers. The mesh is not a solid: SolidCraft's own
    // Rhino reader leaves it out, and cadmpeg's brings it in as a mesh body spanning the sphere.
    for reader in READERS {
        let sf = read(&bytes, "parts.3dm", reader);
        let mut got = solids(&sf);
        if reader == crate::StepReader::Cadmpeg {
            // Straight from the file, a Rhino object's colour is not taken: it is often its layer's.
            assert!(sf.import.bodies.iter().all(|b| b.color.is_none() && b.body.paint().is_none()), "a Rhino file's colours");
            let mesh = sf.import.bodies.iter().position(|b| b.body.is_mesh()).unwrap_or_else(|| panic!("no mesh body: {got:?}"));
            let m = solidcraft_kernel::measure(&sf.import.bodies[mesh].body).unwrap();
            let bb = [m.bbox.min.x, m.bbox.min.y, m.bbox.min.z, m.bbox.max.x, m.bbox.max.y, m.bbox.max.z];
            for (got, want) in bb.iter().zip([74.0, -6.0, -6.0, 86.0, 6.0, 6.0]) {
                assert!((got - want).abs() < 0.01, "{bb:?}");
            }
            got.retain(|s| s.1 != bb.map(|v| (v * 1e3).round() as i64));
        }
        assert_eq!(got, vec![solid(6000.0, [0.0, 0.0, 0.0, 10.0, 20.0, 30.0])], "{reader:?}");
    }
}

/// A hidden body Rhino writes as its exact shape is hidden in the file; a hidden sphere, which
/// cadmpeg's Rhino writer writes as a mesh with no visibility, is said to be written shown.
#[test]
fn a_hidden_body_rhino_writes_as_a_mesh_is_said_to_be_shown() {
    let mut doc = solidcraft_doc::Document::new("Parts");
    add_box(&mut doc, cad_values::Vec3::ZERO, [10.0, 20.0, 30.0], 0);
    add_sphere(&mut doc);
    let model = evaluated(&doc);
    let names: Vec<String> = model.state().bodies.iter().map(|b| b.name.clone()).collect();
    let world = solidcraft_doc::world_state(&doc, &model.state()).unwrap();
    let options =
        crate::CadmpegOptions { hidden: crate::Hidden { bodies: names.iter().cloned().collect(), ..Default::default() }, ..Default::default() };
    let warnings = cadmpeg_export(&doc, &model.state(), &world, &[], &options, "parts.3dm", crate::MeshQuality::Standard, crate::Format::RHINO)
        .unwrap()
        .warnings;
    let shown = |name: &str| warnings.iter().any(|w| w.starts_with(&format!("{name}: hidden, but written shown")));
    assert!(shown(&names[1]), "{warnings:?}");
    assert!(!shown(&names[0]), "{warnings:?}");
}

/// Rhino has no assemblies here, so every body of the galvanometer is written where the design
/// shows it, with a warning, and reads back there.
#[test]
fn an_assembly_exports_to_rhino_where_the_design_shows_it() {
    let (bytes, warnings) = exported(&galvanometer(), "galvanometer.3dm", crate::Format::RHINO).unwrap();
    assert!(warnings.iter().any(|w| w.contains("components and placements are not written")), "{warnings:?}");
    for reader in READERS {
        let sf = read(&bytes, "galvanometer.3dm", reader);
        assert_eq!(solids(&sf), galvanometer_solids(), "{reader:?}");
    }
}

/// FreeCAD is refused with why: cadmpeg 0.7.0 only writes back a FreeCAD file it read. A design
/// with nothing to write, an unknown body and a format cadmpeg does not write here are refused;
/// odd names and placements never panic.
#[test]
fn cadmpeg_export_refuses_what_it_cannot_write() {
    let mut doc = solidcraft_doc::Document::new("Block");
    add_box(&mut doc, cad_values::Vec3::ZERO, [10.0, 20.0, 30.0], 0);
    let e = exported(&doc, "block.FCStd", crate::Format::FREECAD).unwrap_err();
    assert!(e.contains("FreeCAD files cannot be exported yet"), "{e}");
    let e = exported(&doc, "block.obj", crate::Format::OBJ).unwrap_err();
    assert!(e.contains("not written through cadmpeg"), "{e}");
    // The plain export says the same of FreeCAD, and sends Rhino to `file.export`.
    let state = evaluated(&doc).state();
    let painted = doc.painted(&state);
    let e = crate::export(&painted, &[], crate::Format::FREECAD, "Block").unwrap_err().to_string();
    assert!(e.contains("FreeCAD files cannot be exported yet"), "{e}");
    let e = crate::export(&painted, &[], crate::Format::RHINO, "Block").unwrap_err().to_string();
    assert!(e.contains("use file.export"), "{e}");
    assert!(exported(&solidcraft_doc::Document::new("Empty"), "empty.3dm", crate::Format::RHINO).is_err());
    let model = evaluated(&doc);
    let st = model.state();
    assert!(
        cadmpeg_export(
            &doc,
            &st,
            &st,
            &["Nothing".into()],
            &crate::CadmpegOptions::default(),
            "x.3dm",
            crate::MeshQuality::Standard,
            crate::Format::RHINO
        )
        .is_err()
    );
    let mut odd = solidcraft_doc::Document::new("\0\u{7}  ");
    add_box(&mut odd, cad_values::Vec3::new(1e9, -1e9, 0.0), [1e-3, 1e6, 1.0], 0);
    let r = std::panic::catch_unwind(|| exported(&odd, "\0.3dm", crate::Format::RHINO));
    assert!(r.is_ok(), "an odd design panicked");
}

/// `bytes`, an IGES file, read by cadmpeg's IGES decoder into records and an Import feature, as
/// a STEP file is with the cadmpeg reader.
fn iges_by_cadmpeg(bytes: &[u8]) -> crate::StepFeature {
    crate::records_import_feature(cadmpeg_iges_records(bytes, "x.igs").unwrap(), "x.igs", crate::StepNames::default()).unwrap()
}

/// An imported body's colour: its own, else the one colour every face of it has (cadmpeg's STEP
/// writer styles a body's faces, each with the body's colour).
fn colour_of(b: &solidcraft_kernel::ImportedBody) -> Option<[f32; 3]> {
    b.color.or_else(|| {
        let faces = &b.body.paint()?.faces;
        let first = faces.first()?.color;
        (faces.len() == b.body.face_count() && faces.iter().all(|f| f.color == first)).then_some(first)
    })
}

/// A 10 × 20 × 30 mm box and a cylinder of radius 6 mm, 15 mm high at x = 80 mm (volume
/// π·36·15), coloured #0040FF.
fn box_and_cylinder() -> (solidcraft_doc::Document, Vec<(i64, [i64; 6])>) {
    let mut doc = solidcraft_doc::Document::new("Parts");
    add_box(&mut doc, cad_values::Vec3::ZERO, [10.0, 20.0, 30.0], 0);
    add_cylinder(&mut doc);
    let names: Vec<String> = evaluated(&doc).state().bodies.iter().map(|b| b.name.clone()).collect();
    doc.appearances.bodies.insert(names[1].clone(), solidcraft_doc::appearance::Look::custom([0, 64, 255], 1.0));
    let mut want =
        vec![solid(6000.0, [0.0, 0.0, 0.0, 10.0, 20.0, 30.0]), solid(std::f64::consts::PI * 36.0 * 15.0, [74.0, -6.0, 0.0, 86.0, 6.0, 15.0])];
    want.sort();
    (doc, want)
}

/// cadmpeg writes STEP (AP242 edition 1, as SolidCraft's own writer declares) and IGES 5.3 from
/// the design: a box with a coloured cylinder, and the galvanometer (a part placed twice). Each
/// file reads back through SolidCraft's own reader and through cadmpeg's, every solid with the
/// volume and box the design's dimensions give, the cylinder in its colour. STEP keeps the
/// assembly: each needle under Galvanometer › Frame › Needle; IGES has none here, so its bodies
/// are where the design shows them, with a warning.
#[test]
fn cadmpeg_writes_step_and_iges_that_both_readers_read_back() {
    let (parts, parts_want) = box_and_cylinder();
    let blue = [0.0, 64.0 / 255.0, 1.0];
    for (label, doc, want) in [("parts", parts, parts_want), ("galvanometer", galvanometer(), galvanometer_solids())] {
        for (file, format) in [("x.step", crate::Format::STEP), ("x.igs", crate::Format::IGES)] {
            let (bytes, warnings) = exported(&doc, file, format).unwrap_or_else(|e| panic!("{label} {file}: {e}"));
            let assembly = label == "galvanometer";
            let flattened = warnings.iter().any(|w| w.contains("components and placements are not written"));
            assert_eq!(flattened, assembly && format == crate::Format::IGES, "{label} {file}: {warnings:?}");
            // STEP names the components but not the solids; nothing else is reported lost.
            let unnamed = warnings.iter().any(|w| w.contains("the bodies' names are not written"));
            assert_eq!(unnamed, format == crate::Format::STEP, "{label} {file}: {warnings:?}");
            assert_eq!(warnings.len(), usize::from(flattened) + usize::from(unnamed), "{label} {file}: {warnings:?}");
            let ours = crate::step_import_feature_read(&bytes, file, crate::StepNames::default(), crate::StepReader::SolidCraft).unwrap();
            assert_eq!(solids(&ours), want, "{label} {file}: SolidCraft's reader");
            let theirs = if format == crate::Format::STEP {
                crate::step_import_feature_read(&bytes, file, crate::StepNames::default(), crate::StepReader::Cadmpeg).unwrap()
            } else {
                iges_by_cadmpeg(&bytes)
            };
            assert_eq!(solids(&theirs), want, "{label} {file}: cadmpeg's reader");
            let theirs: Vec<_> = theirs.import.bodies.iter().map(|b| (colour_of(b), b.path.clone(), body_box(b))).collect();
            if format == crate::Format::STEP {
                assert!(ours.import.schema.contains("AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF"), "{}", ours.import.schema);
            }
            let ours: Vec<_> = ours.import.bodies.iter().map(|b| (colour_of(b), b.path.clone(), body_box(b))).collect();
            for (reader, bodies) in [("SolidCraft", ours), ("cadmpeg", theirs)] {
                if !assembly {
                    // Names need not survive a writer: the cylinder is the body with its box.
                    let cylinder = bodies
                        .iter()
                        .find(|(_, _, bb)| *bb == [74_000, -6_000, 0, 86_000, 6_000, 15_000])
                        .unwrap_or_else(|| panic!("{label} {file} {reader}: no cylinder body: {bodies:?}"));
                    let colour = cylinder.0.unwrap_or_else(|| panic!("{label} {file} {reader}: the cylinder is not coloured"));
                    for (got, want) in colour.iter().zip(blue) {
                        assert!((f64::from(*got) - want).abs() < 1e-3, "{label} {file} {reader}: the cylinder's colour: {colour:?}");
                    }
                    assert_eq!(
                        bodies.iter().filter(|(c, _, _)| c.is_some()).count(),
                        1,
                        "{label} {file} {reader}: only the cylinder is coloured: {bodies:?}"
                    );
                } else if format == crate::Format::STEP {
                    let needles = bodies.iter().filter(|(_, p, _)| p.iter().map(String::as_str).eq(["Galvanometer", "Frame", "Needle"])).count();
                    assert_eq!(needles, 2, "{label} {file} {reader}: {bodies:?}");
                }
            }
        }
    }
}

/// STEP written by cadmpeg has no mesh beside the exact shape, so a face's own look is bound to
/// its B-rep face: a grey box with a red top face reads back, through both readers, with one red
/// face and the others grey.
#[test]
fn cadmpeg_step_keeps_a_faces_own_colour() {
    let mut doc = solidcraft_doc::Document::new("Block");
    add_box(&mut doc, cad_values::Vec3::ZERO, [10.0, 20.0, 30.0], 0);
    let body = evaluated(&doc).state().bodies[0].name.clone();
    doc.appearances.bodies.insert(body.clone(), solidcraft_doc::appearance::Look::custom([128, 128, 128], 1.0));
    doc.appearances.faces.push(solidcraft_doc::appearance::FaceLook {
        body,
        point: cad_values::Vec3::new(5.0, 10.0, 30.0),
        look: solidcraft_doc::appearance::Look::custom([255, 0, 0], 1.0),
        name: None,
        strict_name: false,
        certificate: None,
    });
    let (bytes, warnings) = exported(&doc, "x.step", crate::Format::STEP).unwrap();
    assert!(warnings.iter().all(|w| w.contains("the bodies' names are not written")), "{warnings:?}");
    for reader in [crate::StepReader::SolidCraft, crate::StepReader::Cadmpeg] {
        let read = crate::step_import_feature_read(&bytes, "x.step", crate::StepNames::default(), reader).unwrap();
        let [b] = read.import.bodies.as_slice() else { panic!("{reader:?}: one body") };
        let faces = &b.body.paint().unwrap_or_else(|| panic!("{reader:?}: no paint")).faces;
        let red = faces.iter().filter(|f| f.color[0] > 0.99 && f.color[1] < 0.01 && f.color[2] < 0.01).count();
        assert_eq!(red, 1, "{reader:?}: {faces:?}");
    }
}

/// A part an AP242 file gives as triangles alone: a 1 cm tetrahedron, as a TRIANGULATED_SURFACE_SET
/// in a TESSELLATED_SHAPE_REPRESENTATION, in centimetres.
const TETRAHEDRON_PART: &str = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('tetrahedron','',(''),(''),'','','');\n\
FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 1 1 4 }'));\nENDSEC;\nDATA;\n\
#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.CENTI.,.METRE.));\n#2=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\n\
#3=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2)) REPRESENTATION_CONTEXT('','3D'));\n\
#4=APPLICATION_CONTEXT('managed model based 3d engineering');\n#5=PRODUCT_CONTEXT('',#4,'mechanical');\n\
#6=PRODUCT('Tetrahedron','Tetrahedron','',(#5));\n#7=PRODUCT_DEFINITION_FORMATION('','',#6);\n\
#8=PRODUCT_DEFINITION_CONTEXT('part definition',#4,'design');\n#9=PRODUCT_DEFINITION('design','',#7,#8);\n\
#10=PRODUCT_DEFINITION_SHAPE('','',#9);\n\
#11=COORDINATES_LIST('',4,((0.,0.,0.),(1.,0.,0.),(0.,1.,0.),(0.,0.,1.)));\n\
#12=TRIANGULATED_SURFACE_SET('',#11,4,(),(),((1,3,2),(1,2,4),(2,3,4),(3,1,4)));\n\
#13=TESSELLATED_SHAPE_REPRESENTATION('',(#12),#3);\n#14=SHAPE_DEFINITION_REPRESENTATION(#10,#13);\n\
ENDSEC;\nEND-ISO-10303-21;\n";

/// A part given as triangles alone comes in as a mesh body, in millimetres, with its triangles,
/// its volume and its box, where it was left out before.
#[test]
fn a_part_given_as_triangles_comes_in_as_a_mesh_body() {
    let super::RecordsRead { records, warnings, .. } = cadmpeg_step_records(TETRAHEDRON_PART.as_bytes(), "tetrahedron.step").unwrap();
    let imp = solidcraft_kernel::records_import(&records).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{warnings:?} {:?}", imp.warnings);
    let b = &imp.bodies[0];
    assert!(b.body.is_mesh() && b.closed, "{b:?}");
    let m = solidcraft_kernel::measure(&b.body).unwrap();
    assert_eq!(m.faces, 4);
    assert!((m.volume - 1000.0 / 6.0).abs() < 1e-6, "{}", m.volume);
    let (lo, hi) = ([m.bbox.min.x, m.bbox.min.y, m.bbox.min.z], [m.bbox.max.x, m.bbox.max.y, m.bbox.max.z]);
    assert!(lo.iter().all(|v| v.abs() < 1e-9) && hi.iter().all(|v| (v - 10.0).abs() < 1e-9), "{lo:?} {hi:?}");
}

/// A mesh kept as records is hostile input like any record: too many vertices, a triangle naming
/// a vertex the mesh lacks, or a vertex that is not finite leaves the body out with the reason.
#[test]
fn a_broken_mesh_record_is_left_out_with_why() {
    let super::RecordsRead { records, .. } = cadmpeg_step_records(TETRAHEDRON_PART.as_bytes(), "tetrahedron.step").unwrap();
    for (breaking, why) in [
        (
            Box::new(|m: &mut solidcraft_kernel::RecordMesh| m.triangles[0][0] = 99) as Box<dyn Fn(&mut solidcraft_kernel::RecordMesh)>,
            "names a vertex",
        ),
        (Box::new(|m: &mut solidcraft_kernel::RecordMesh| m.positions[0][0] = f64::NAN), "not finite"),
        (Box::new(|m: &mut solidcraft_kernel::RecordMesh| m.positions.resize(1_000_001, [0.0; 3])), "at most"),
        (Box::new(|m: &mut solidcraft_kernel::RecordMesh| m.triangles.clear()), "at most"),
    ] {
        let mut r = records.clone();
        if let Some(mesh) = r.bodies[0].mesh.as_mut() {
            breaking(mesh);
        }
        let imp = solidcraft_kernel::records_import(&r).unwrap();
        assert!(imp.bodies.is_empty() && imp.warnings.iter().any(|w| w.contains(why)), "{why}: {:?}", imp.warnings);
    }
}

/// A part on a layer the file hides (INVISIBILITY naming a PRESENTATION_LAYER_ASSIGNMENT) comes in
/// hidden, as with SolidCraft's reader; on a layer that is not hidden it comes in shown.
#[test]
fn a_part_on_a_hidden_layer_comes_in_hidden() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance");
    let text = std::fs::read_to_string(dir.join("washer.step")).unwrap();
    let with = |extra: &str| {
        let at = text.rfind("ENDSEC;").unwrap();
        let t = format!("{}{extra}{}", &text[..at], &text[at..]);
        let super::RecordsRead { records, warnings, .. } = cadmpeg_step_records(t.as_bytes(), "washer.step").unwrap();
        assert_eq!(records.bodies.len(), 1, "{warnings:?}");
        records.bodies[0].hidden
    };
    assert!(with("#300=PRESENTATION_LAYER_ASSIGNMENT('Hidden parts','',(#99));\n#301=INVISIBILITY((#300));\n"), "on a hidden layer");
    assert!(!with("#300=PRESENTATION_LAYER_ASSIGNMENT('Parts','',(#99));\n"), "on a shown layer");
    assert!(!with(""), "on no layer");
}

/// `box_step` with its `FILE_SCHEMA(...);` statement replaced by `file_schema_stmt`.
fn box_step_with_schema(file_schema_stmt: &str) -> String {
    let text = box_step("Part", "Example CAD", "Example CAD");
    let start = text.find("FILE_SCHEMA(").unwrap();
    let end = start + text[start..].find("));").unwrap() + "));".len();
    format!("{}{file_schema_stmt}{}", &text[..start], &text[end..])
}

/// cadmpeg's STEP reader accepts STEP files whose `FILE_SCHEMA` header carries a non-OID `{...}`
/// suffix such as `{UNKNOWN IMPLEMENTATION LEVEL}`, matching SolidCraft's own STEP reader: single
/// entries (`AUTOMOTIVE_DESIGN`, `CONFIG_CONTROL_DESIGN`), multiple entries, lowercase keywords,
/// comments and multiline headers.
#[test]
fn cadmpeg_step_accepts_non_oid_file_schema_suffixes() {
    let cases = [
        "FILE_SCHEMA(('AUTOMOTIVE_DESIGN {UNKNOWN IMPLEMENTATION LEVEL}'));",
        "FILE_SCHEMA(('CONFIG_CONTROL_DESIGN {UNKNOWN IMPLEMENTATION LEVEL}'));",
        "/* schema */\nfile_schema (\n  (\n    'AUTOMOTIVE_DESIGN\n {UNKNOWN IMPLEMENTATION LEVEL}'\n  )\n);",
        "FILE_SCHEMA(('AUTOMOTIVE_DESIGN {UNKNOWN IMPLEMENTATION LEVEL}', 'CONFIG_CONTROL_DESIGN {UNKNOWN IMPLEMENTATION LEVEL}'));",
    ];
    for stmt in cases {
        let text = box_step_with_schema(stmt);
        let read_rec = cadmpeg_step_records(text.as_bytes(), "box.step").unwrap_or_else(|e| panic!("{stmt}: {e}"));
        assert_eq!(read_rec.records.bodies.len(), 1, "{stmt}");
        let imp = solidcraft_kernel::records_import(&read_rec.records).unwrap_or_else(|e| panic!("{stmt}: {e}"));
        assert_eq!(imp.bodies.len(), 1, "{stmt}");
        let v = solidcraft_kernel::measure(&imp.bodies[0].body).unwrap().volume;
        assert!((v - 6000.0).abs() < 1e-6, "{stmt}: volume {v}");
        for reader in READERS {
            let sf = read(text.as_bytes(), "box.step", reader);
            assert_eq!(sf.import.bodies.len(), 1, "{stmt} ({reader:?})");
        }
    }
}

/// Normal `FILE_SCHEMA` headers (valid OID suffixes and bare schema names) are untouched with no
/// allocation, and literal `FILE_SCHEMA` / `{UNKNOWN IMPLEMENTATION LEVEL}` text in `DATA;` or in
/// other header strings is never altered.
#[test]
fn step_file_schema_normalization_leaves_valid_headers_and_data_untouched() {
    for valid_stmt in [
        "FILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));",
        "FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 1 1 4 }'));",
        "FILE_SCHEMA(('AUTOMOTIVE_DESIGN { iso standard 10303 part(214) version(1) }'));",
        "FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));",
    ] {
        let text = box_step_with_schema(valid_stmt);
        let normalized = super::normalize_step_file_schema(text.as_bytes());
        assert!(matches!(normalized, std::borrow::Cow::Borrowed(_)), "{valid_stmt}: should stay borrowed");
        assert_eq!(normalized.as_ref(), text.as_bytes(), "{valid_stmt}");
        let read_rec = cadmpeg_step_records(text.as_bytes(), "box.step").unwrap_or_else(|e| panic!("{valid_stmt}: {e}"));
        assert_eq!(read_rec.records.bodies.len(), 1, "{valid_stmt}");
    }

    // `FILE_DESCRIPTION` containing literal `FILE_SCHEMA` text inside a string is untouched.
    let desc_with_schema = box_step("FILE_SCHEMA((''AUTOMOTIVE_DESIGN {UNKNOWN IMPLEMENTATION LEVEL}''))", "Example CAD", "Example CAD");
    assert!(matches!(super::normalize_step_file_schema(desc_with_schema.as_bytes()), std::borrow::Cow::Borrowed(_)));

    // `DATA;` containing literal `FILE_SCHEMA` and `{UNKNOWN IMPLEMENTATION LEVEL}` is untouched
    // both when the header is valid and when the header itself is normalized.
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance");
    let washer = std::fs::read_to_string(dir.join("washer.step")).unwrap();
    let sentinel = "FILE_SCHEMA((''AUTOMOTIVE_DESIGN {UNKNOWN IMPLEMENTATION LEVEL}'')) {UNKNOWN IMPLEMENTATION LEVEL}";
    let washer_with_data_sentinel = washer.replacen("PRODUCT('washer','washer',''", &format!("PRODUCT('washer','washer','{sentinel}'"), 1);
    assert!(washer_with_data_sentinel.contains(sentinel));

    // Valid header + sentinel in DATA;: completely untouched (Borrowed).
    let untouched = super::normalize_step_file_schema(washer_with_data_sentinel.as_bytes());
    assert!(matches!(untouched, std::borrow::Cow::Borrowed(_)));
    assert_eq!(untouched.as_ref(), washer_with_data_sentinel.as_bytes());

    // Non-OID header + sentinel in DATA;: header normalized, DATA; byte-for-byte identical.
    let bad_header = washer_with_data_sentinel.replacen(
        "FILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));",
        "FILE_SCHEMA(('AUTOMOTIVE_DESIGN {UNKNOWN IMPLEMENTATION LEVEL}'));",
        1,
    );
    let normalized = super::normalize_step_file_schema(bad_header.as_bytes());
    assert!(matches!(normalized, std::borrow::Cow::Owned(_)));
    let normalized_text = std::str::from_utf8(normalized.as_ref()).unwrap();
    assert!(normalized_text.contains("FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));"), "{normalized_text}");
    let orig_data = bad_header.split_once("DATA;").unwrap().1;
    let norm_data = normalized_text.split_once("DATA;").unwrap().1;
    assert_eq!(norm_data, orig_data, "DATA; section must be untouched byte-for-byte");
    assert!(norm_data.contains(sentinel), "sentinel in DATA; must be preserved");
    let read_rec = cadmpeg_step_records(bad_header.as_bytes(), "washer.step").unwrap();
    assert_eq!(read_rec.records.bodies.len(), 1);

    // Hostile or non-STEP inputs never panic and stay untouched.
    for hostile in [
        b"".as_slice(),
        b"not a step file",
        b"ISO-10303-21;\nHEADER;\n/* unterminated comment",
        b"ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN {UNKNOWN",
        b"ISO-10303-21;\nHEADER;\nDATA;\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN {UNKNOWN IMPLEMENTATION LEVEL}'));\n",
    ] {
        assert!(matches!(super::normalize_step_file_schema(hostile), std::borrow::Cow::Borrowed(_)));
    }
}

/// A FreeCAD file that holds no face, only a sketch (#26882), gives its sketches for the import to
/// bring alone; one with no sketch either says none can be read. A file that holds a face (a
/// solid) gives none, so its import's own result stands, as does a Rhino file's.
#[test]
fn a_file_with_no_face_gives_its_sketches_alone() {
    let design = native_cad_shapeless_sketches(SKETCH_ONLY_FCSTD, "dir/sketch_only.FCStd").expect("no face").unwrap_or_else(|e| panic!("{e}"));
    let sketches: Vec<&str> =
        design.doc.features.iter().filter(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Sketch { .. })).map(|f| f.name.as_str()).collect();
    assert_eq!((sketches, design.doc.features.len()), (vec!["Outline"], 1));
    let Some(Err(e)) = native_cad_shapeless_sketches(EMPTY_BODY_FCSTD, "empty_body.FCStd") else { panic!("no face and no sketch") };
    assert!(e.contains("no sketch"), "{e}");
    assert!(native_cad_shapeless_sketches(BLOCK_FCSTD, "block.FCStd").is_none());
    assert!(native_cad_shapeless_sketches(BLOCK_3DM, "block.3dm").is_none());
}

/// #45394: the sketches a FreeCAD file hides are named, for the import to start them hidden. A file
/// saved with a window says it with its views, whatever the objects' own `Visibility` says: a
/// sketch is hidden itself, or by a body or part that holds it, not by a plain folder. A file saved
/// without one says it with that `Visibility` alone, which counts only for a sketch that another
/// object was built from, as it does for solids: `Reference` is used by nothing, and stays shown.
#[test]
fn a_freecad_file_says_which_sketches_it_hides() {
    let all = ["BaseSketch", "HoleSketch", "Reference"];
    let set = |shown: bool| all.map(|name| (name, shown));
    let hidden = |bytes: &[u8]| -> Vec<String> {
        let design = native_cad_sketches(bytes, "shelled.FCStd").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(design.doc.features.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), all, "every sketch still comes in");
        let named = design.hidden_sketches.iter().map(|id| design.doc.feature(*id).unwrap().name.clone());
        named.collect()
    };
    let none: [&str; 0] = [];
    assert_eq!(hidden(SHELLED_FCSTD), none);
    // Saved with a window.
    assert_eq!(hidden(&crate::with_visibility(SHELLED_FCSTD, &set(false), &set(false))), all);
    assert_eq!(hidden(&crate::with_visibility(SHELLED_FCSTD, &set(false), &set(true))), none, "the window has the last word");
    let one = [("BaseSketch", true), ("HoleSketch", true), ("Reference", false)];
    assert_eq!(hidden(&crate::with_visibility(SHELLED_FCSTD, &one, &one)), ["Reference"]);
    let body = [("Body", false), ("BaseSketch", true), ("HoleSketch", true), ("Reference", true)];
    assert_eq!(hidden(&crate::with_visibility(SHELLED_FCSTD, &[], &body)), all, "a hidden body hides what it holds");
    for (kind, expected) in [("App::Part", all.as_slice()), ("App::DocumentObjectGroup", none.as_slice())] {
        let held = crate::with_objects(SHELLED_FCSTD, &[(kind, "Holder")], "Group", "Body");
        let views = [("Holder", false), ("Body", true), ("BaseSketch", true), ("HoleSketch", true), ("Reference", true)];
        assert_eq!(hidden(&crate::with_visibility(&held, &[], &views)), expected, "a body in a hidden {kind}");
    }
    // Saved without one.
    assert_eq!(hidden(&crate::with_visibility(SHELLED_FCSTD, &set(false), &[])), ["BaseSketch", "HoleSketch"]);
    let referred = crate::with_objects(SHELLED_FCSTD, &[("Part::FeaturePython", "Note")], "Base", "Reference");
    assert_eq!(hidden(&crate::with_visibility(&referred, &set(false), &[])), ["BaseSketch", "HoleSketch"], "naming a sketch is not using it");
    // A rebuilt history says it too.
    let design = native_cad_design(BRACKET_FCSTD, "bracket.FCStd").unwrap();
    let named: Vec<&str> = design.hidden_sketches.iter().map(|id| design.doc.feature(*id).unwrap().name.as_str()).collect();
    assert_eq!(named, ["Profile", "HoleSketch"]);
}

/// A FreeCAD file's design is read once: what was read for the rebuild gives the sketches too,
/// the same as a reading of their own gives, whether the rebuild came out or not. A second rebuild
/// from one reading is refused: the first let go of the shapes it needs.
#[test]
fn a_freecad_history_read_once_gives_the_rebuild_and_the_sketches() {
    let named = |d: Result<NativeDesign, String>| d.map(|d| (d.doc.features.iter().map(|f| f.name.clone()).collect::<Vec<_>>(), d.warnings));
    for (bytes, file, rebuilds, alone) in [
        (BRACKET_FCSTD, "bracket.FCStd", true, false),
        (SHELLED_FCSTD, "shelled.FCStd", false, false),
        (SKETCH_ONLY_FCSTD, "sketch_only.FCStd", false, true),
        (BLOCK_3DM, "block.3dm", false, false),
    ] {
        let mut history = native_cad_history(bytes, file);
        assert_eq!(history.design(bytes, file).is_ok(), rebuilds, "{file}");
        assert!(history.design(bytes, file).is_err(), "{file}");
        let sketches = history.into_sketches();
        assert_eq!(sketches.alone, alone, "{file}");
        assert_eq!(sketches.read.is_ok(), file != "block.3dm", "{file}");
        assert_eq!(named(sketches.read), named(native_cad_sketches(bytes, file)), "{file}");
    }
}

/// A polar pattern's pitch becomes our angle only where it means the same: four copies 90° apart
/// are a whole turn, four 30° apart the 90° from the first to the last; four 120° apart, or a hair
/// under (which the written angle's rounding takes to a whole turn, spread 90° apart), have none.
#[test]
fn a_polar_pitch_becomes_an_angle_only_where_it_means_the_same() {
    let deg = |d: f64| d.to_radians();
    let turn = std::f64::consts::TAU;
    assert_eq!(design::polar_angle(deg(90.0), 4.0), Some(turn));
    assert!(design::polar_angle(deg(30.0), 4.0).is_some_and(|a| (a - deg(90.0)).abs() < 1e-12));
    assert_eq!(design::polar_angle(deg(120.0), 4.0), None);
    assert_eq!(design::polar_angle(deg(119.999_999_980_866_68), 4.0), None);
    assert_eq!(design::polar_angle(deg(150.0), 4.0), None);
}

/// macOS's file dialog goes by a name's last extension, which for `plate.prt.12` is the version.
#[test]
fn a_dialog_that_goes_by_the_last_extension_lists_creo_versions() {
    let listed = |name: &str| {
        let last = std::path::Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or_default().to_string();
        dialog_last_extensions("prt").contains(&last)
    };
    for name in ["plate.prt", "plate.prt.1", "plate.prt.12", "plate.prt.99"] {
        assert!(listed(name), "{name}");
    }
    for name in ["plate.prt.bak", "notes.txt", "plate.prt.0"] {
        assert!(!listed(name), "{name}");
    }
    assert_eq!(dialog_last_extensions("step"), ["step"]);
    assert_eq!(dialog_last_extensions("step.gz"), ["gz"], "all such a dialog sees of part.step.gz");
}

// Small FreeCAD files to compare import routes with, face by face (#42580). Beside each lies the
// list of its faces, worked out by hand from the script that made it, not read from an import.
macro_rules! listed {
    ($name:literal) => {
        ListedFile {
            file: concat!($name, ".FCStd"),
            bytes: include_bytes!(concat!("fixtures/", $name, ".FCStd")),
            faces: include_str!(concat!("fixtures/", $name, ".faces.json")),
        }
    };
}

/// A FreeCAD file and its list of faces.
struct ListedFile {
    file: &'static str,
    bytes: &'static [u8],
    faces: &'static str,
}

/// A colour as the list has it, or none.
fn listed_colour(face: &serde_json::Value) -> Option<[f32; 3]> {
    Some(serde_json::from_value::<[u8; 3]>(face.get("colour")?.clone()).unwrap().map(|c| f32::from(c) / 255.0))
}

/// Why face `i` of `body` is not the listed `face`: its surface, area, centre, colour or opacity
/// (1 where the list has none), or a listed point it does not run through.
fn face_misses(body: &solidcraft_kernel::Body, i: usize, face: &serde_json::Value) -> Option<String> {
    use solidcraft_geom::prelude::*;
    use solidcraft_kernel::FaceSurface;
    let number = |k: &str| face[k].as_f64().unwrap();
    let vector = |v: &serde_json::Value| cad_values::Vec3::from(serde_json::from_value::<[f64; 3]>(v.clone()).unwrap());
    let along = |a: cad_values::Vec3, b: cad_values::Vec3| (a - b).len() < 1e-9;
    let surface = solidcraft_kernel::face_surface(body, i);
    let as_listed = match (face["surface"].as_str().unwrap(), surface) {
        // Its place is its centre's.
        ("plane", Some(FaceSurface::Plane { normal, .. })) => along(normal.vec(), vector(&face["normal"])),
        ("cylinder", Some(FaceSurface::Cylinder { origin, axis, radius })) => {
            let (axis, listed) = (axis.vec(), vector(&face["axis"]));
            let off = origin - vector(&face["axis_through"]);
            (radius - number("radius")).abs() < 1e-6
                && (along(axis, listed) || along(axis * -1.0, listed))
                && (off - listed * off.dot(listed)).len() < 1e-6
        }
        // A flat face the file holds as a spline may stay one, but it has to be flat.
        ("plane", None) if face["held_as"] == "spline" => {
            body.face_plane_normal(i).unwrap().is_some_and(|n| along(cad_values::Vec3::from(n.value), vector(&face["normal"])))
        }
        ("other", None) => true,
        _ => false,
    };
    if !as_listed {
        return Some(format!("surface {surface:?}"));
    }
    let Ok(Some((area, centre))) = body.face_centroid(i) else { return Some("no area".into()) };
    if (area - number("area")).abs() > 1e-6 * number("area") {
        return Some(format!("area {area}"));
    }
    if (centre - vector(&face["centre"])).len() > 1e-5 {
        return Some(format!("centre {centre:?}"));
    }
    for p in face["points"].as_array().into_iter().flatten().map(vector) {
        if !body.faces_within(p, 1e-6).unwrap().iter().any(|(f, _)| *f == i) {
            return Some(format!("does not run through {p:?}"));
        }
    }
    let own = body.paint().and_then(|p| p.faces.iter().find(|f| f.face == i));
    let painted = own.map(|f| f.color).or_else(|| body.color());
    let opacity = own.map(|f| f.opacity).or_else(|| body.paint().map(|p| p.opacity)).unwrap_or(1.0);
    let same = match (painted, listed_colour(face)) {
        (Some(got), Some(want)) => got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1.0 / 510.0),
        (got, want) => got == want,
    };
    if !same {
        return Some(format!("colour {painted:?}"));
    }
    let listed = face["opacity"].as_f64().unwrap_or(1.0);
    ((f64::from(opacity) - listed).abs() > 1e-6).then(|| format!("opacity {opacity}"))
}

/// The ways in which `bodies` are not the listed ones: a volume, a face more or less, and every
/// listed face none of theirs is, with what its nearest face is instead. A listed body is
/// compared with the one whose faces lie nearest its own, so their order does not matter.
fn differences(listed: &ListedFile, bodies: &[solidcraft_kernel::Body]) -> Vec<String> {
    use solidcraft_geom::prelude::*;
    let list: serde_json::Value = serde_json::from_str(listed.faces).unwrap();
    let want = list["bodies"].as_array().unwrap();
    let mut out = Vec::new();
    if bodies.len() != want.len() {
        out.push(format!("{} bodies, not {}", bodies.len(), want.len()));
    }
    let mut free: Vec<usize> = (0..bodies.len()).collect();
    for (n, body) in want.iter().enumerate() {
        let faces = body["faces"].as_array().unwrap();
        let misses = |b: usize| {
            let found: Vec<Vec<Option<String>>> =
                faces.iter().map(|f| (0..bodies[b].face_count()).map(|i| face_misses(&bodies[b], i, f)).collect()).collect();
            let mut out = Vec::new();
            let mut used = std::collections::BTreeSet::new();
            for (f, tried) in faces.iter().zip(&found) {
                match tried.iter().enumerate().find(|(i, why)| why.is_none() && !used.contains(i)) {
                    Some((i, _)) => {
                        used.insert(i);
                    }
                    None => {
                        let at: [f64; 3] = serde_json::from_value(f["centre"].clone()).unwrap();
                        let near = (0..bodies[b].face_count())
                            .filter_map(|i| Some((i, (bodies[b].face_centroid(i).ok()??.1 - cad_values::Vec3::from(at)).len())))
                            .min_by(|a, b| a.1.total_cmp(&b.1));
                        let why = near.and_then(|(i, _)| tried[i].clone()).unwrap_or_else(|| "no face".into());
                        out.push(format!("body {n}: {} at {at:?}, area {}: {why}", f["surface"], f["area"]));
                    }
                }
            }
            if bodies[b].face_count() != faces.len() {
                out.push(format!("body {n}: {} faces, not {}", bodies[b].face_count(), faces.len()));
            }
            let volume = body["volume"].as_f64().unwrap();
            match solidcraft_kernel::measure(&bodies[b]) {
                Ok(m) if (m.volume - volume).abs() <= 1e-6 * volume => {}
                m => out.push(format!("body {n}: volume {:?}, not {volume}", m.map(|m| m.volume))),
            }
            out
        };
        // How far each listed face's centre is from the nearest of the body's, added up.
        let away = |b: usize| -> f64 {
            let centres: Vec<_> = (0..bodies[b].face_count()).filter_map(|i| Some(bodies[b].face_centroid(i).ok()??.1)).collect();
            let from = |f: &serde_json::Value| cad_values::Vec3::from(serde_json::from_value::<[f64; 3]>(f["centre"].clone()).unwrap());
            faces.iter().map(|f| centres.iter().map(|c| (*c - from(f)).len()).fold(f64::MAX, f64::min)).sum()
        };
        let Some(k) = (0..free.len()).min_by(|&a, &b| away(free[a]).total_cmp(&away(free[b]))) else { continue };
        out.extend(misses(free.remove(k)));
    }
    out
}

/// What `reader` makes of `listed`, less the hidden shapes the import leaves out, against its list.
fn read_differences(listed: &ListedFile, reader: crate::StepReader) -> Vec<String> {
    let sf = read(listed.bytes, listed.file, reader);
    let solidcraft_doc::FeatureKind::Import { skip, .. } = &sf.kind else { panic!("not an Import feature") };
    let bodies: Vec<_> = sf.import.bodies.iter().zip(0u64..).filter(|(_, n)| !skip.contains(n)).map(|(b, _)| b.body.clone()).collect();
    differences(listed, &bodies)
}

const COLOURED_PARTS: ListedFile = listed!("coloured_parts");
const WINDOWED_PLATE: ListedFile = listed!("windowed_plate");
const HALF_ROUND: ListedFile = listed!("half_round");
const DISH: ListedFile = listed!("dish");
const TROUGH: ListedFile = listed!("trough");
const PAINTED_BOX: ListedFile = listed!("painted_box");
const TURNED_HOLES: ListedFile = listed!("turned_holes");
const STALE_HOLES: ListedFile = listed!("stale_holes");

/// #42580: every face of every comparison file comes in over STEP as listed: a face with two inner
/// loops, a cylinder used on both sides of its seam, a paraboloid, an offset surface, holes in
/// their place, and in a part and two instances of it an orange, a black and four blue faces.
#[test]
fn freecad_comparison_files_come_in_over_step_as_listed() {
    for listed in [&PAINTED_BOX, &COLOURED_PARTS, &WINDOWED_PLATE, &HALF_ROUND, &DISH, &TROUGH, &TURNED_HOLES, &STALE_HOLES] {
        assert_eq!(read_differences(listed, crate::StepReader::SolidCraft), Vec::<String>::new(), "{}", listed.file);
    }
}

/// #42580: read straight from the file's geometry, the faces both routes can hold are as listed.
#[test]
fn freecad_comparison_files_come_in_without_step_as_listed() {
    for listed in [&WINDOWED_PLATE, &HALF_ROUND, &TURNED_HOLES, &STALE_HOLES] {
        assert_eq!(read_differences(listed, crate::StepReader::Cadmpeg), Vec::<String>::new(), "{}", listed.file);
    }
}

/// #42580: a swept parabola and an offset surface are read over STEP only. Without STEP the import
/// says which faces it left out, and the flat ones beside them are as listed.
#[test]
fn a_face_only_the_step_route_can_hold_is_left_out_with_a_warning() {
    for (listed, flat) in [(&DISH, 1), (&TROUGH, 4)] {
        let sf = read(listed.bytes, listed.file, crate::StepReader::Cadmpeg);
        assert!(sf.warnings.iter().any(|w| w.contains("left out") && w.contains("not supported yet")), "{}: {:?}", listed.file, sf.warnings);
        let [body] = sf.import.bodies.as_slice() else { panic!("{}: one body", listed.file) };
        let list: serde_json::Value = serde_json::from_str(listed.faces).unwrap();
        let planes: Vec<_> = list["bodies"][0]["faces"].as_array().unwrap().iter().filter(|f| f["surface"] == "plane").collect();
        assert_eq!((body.closed, body.body.face_count(), planes.len()), (false, flat, flat), "{}", listed.file);
        for face in planes {
            let misses: Vec<_> = (0..flat).map(|i| face_misses(&body.body, i, face)).collect();
            assert!(misses.contains(&None), "{}: {face}: {misses:?}", listed.file);
        }
    }
}

/// #44766: FreeCAD's colours come in without STEP too: a part's, its faces' own, black, a
/// transparent part's, a new part's and those of turned instances.
#[test]
fn a_freecad_parts_colours_come_in_without_step() {
    for listed in [&PAINTED_BOX, &COLOURED_PARTS] {
        assert_eq!(read_differences(listed, crate::StepReader::Cadmpeg), Vec::<String>::new());
    }
}

/// `fcstd` with one more property on `object`'s view provider: an empty list `name`, as FreeCAD
/// writes one (`file=""`).
fn with_empty_list(fcstd: &[u8], object: &str, name: &str, kind: &str) -> Vec<u8> {
    use std::io::{Read as _, Write as _};
    let mut source = zip::ZipArchive::new(std::io::Cursor::new(fcstd)).unwrap();
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for i in 0..source.len() {
        let mut entry = source.by_index(i).unwrap();
        if entry.name().unwrap() != "GuiDocument.xml" {
            out.raw_copy_file(entry).unwrap();
            continue;
        }
        let mut xml = String::new();
        entry.read_to_string(&mut xml).unwrap();
        let provider = xml.find(&format!("<ViewProvider name=\"{object}\"")).unwrap();
        let open = provider + xml[provider..].find("<Properties Count=\"").unwrap() + "<Properties Count=\"".len();
        let quote = open + xml[open..].find('"').unwrap();
        let end = quote + xml[quote..].find('>').unwrap() + 1;
        let count: usize = xml[open..quote].parse().unwrap();
        let property = format!("<Property name=\"{name}\" type=\"App::Property{kind}\"><{kind} file=\"\"/></Property>");
        xml.insert_str(end, &property);
        xml.replace_range(open..quote, &(count + 1).to_string());
        out.start_file("GuiDocument.xml", zip::write::SimpleFileOptions::default()).unwrap();
        out.write_all(xml.as_bytes()).unwrap();
    }
    out.finish().unwrap().into_inner()
}

/// #45392: an empty colour or material list says an object has no colours of its own. It costs no
/// other object its colours, and shows nothing FreeCAD hides.
#[test]
fn an_empty_colour_list_changes_nothing() {
    // Each on an object that has no list of that name: a view provider has one of each.
    for (file, bytes, object, name, kind) in [
        ("painted_box.FCStd", PAINTED_BOX.bytes, "Moved", "DiffuseColor", "ColorList"),
        ("painted_box.FCStd", PAINTED_BOX.bytes, "Moved", "LineColorArray", "ColorList"),
        ("painted_box.FCStd", PAINTED_BOX.bytes, "Moved", "PointColorArray", "ColorList"),
        ("based.FCStd", BASED_FCSTD, "Bar", "DiffuseColor", "ColorList"),
        ("based.FCStd", BASED_FCSTD, "Origin", "ShapeAppearance", "MaterialList"),
    ] {
        let empty = with_empty_list(bytes, object, name, kind);
        let records = |b: &[u8]| {
            let read = native_cad_records(b, file).unwrap();
            format!("{:?} {:?}", read.records, read.warnings)
        };
        assert_eq!(records(&empty), records(bytes), "{file}: {name}");
        assert_eq!(native_cad_to_step(&empty, file).unwrap(), native_cad_to_step(bytes, file).unwrap(), "{file}: {name}");
    }
}

/// #42580: holes drawn on a turned sketch are rebuilt where FreeCAD has them, not a quarter turn
/// off, where the volume, area, extent and centroid would be the same.
#[test]
fn a_rebuilt_history_has_the_holes_of_a_turned_sketch_in_place() {
    let d = native_cad_design(TURNED_HOLES.bytes, TURNED_HOLES.file).unwrap();
    assert_eq!(types(&d), ["Sketch", "ExtrudeFeature", "Sketch", "ExtrudeFeature"]);
    assert_eq!(differences(&TURNED_HOLES, &design::evaluate(&d.doc).unwrap()), Vec::<String>::new());
}

/// #4553: a history that rebuilds holes elsewhere than the file's solid has them is not taken for
/// it, though the volume, extent and centroid agree.
#[test]
fn a_rebuilt_history_with_the_holes_elsewhere_is_refused() {
    if let Ok(d) = native_cad_design(STALE_HOLES.bytes, STALE_HOLES.file) {
        assert_eq!(differences(&STALE_HOLES, &design::evaluate(&d.doc).unwrap()), Vec::<String>::new());
    }
}

/// #44767: solids with the same volume, extent and centroid are told apart by where their faces
/// lie: holes a quarter turn off, a pocket turned about its middle, a pocket's mirror image. The
/// same solid with a cylinder's seam elsewhere, its holes cut in another order, or listed after
/// another, is still the same.
#[cfg(feature = "solidcore")]
#[test]
fn a_rebuilt_solid_is_told_by_where_its_faces_lie() {
    use cad_values::Vec3;
    use solidcraft_geom::prelude::*;
    use solidcraft_kernel::{Body, BoolOp, boolean, box_solid, cylinder, transform};
    use std::f64::consts::FRAC_PI_2;
    let cut = |a: &Body, b: &Body| boolean(a, b, BoolOp::Cut).unwrap().unwrap();
    let plate = || box_solid(Vec3::new(-30.0, -20.0, 0.0), Vec3::new(30.0, 20.0, 10.0)).unwrap();
    let hole = |x: f64, y: f64| cylinder(Vec3::new(x, y, -1.0), Vec3::Z, 2.0, 12.0).unwrap();
    let slot = |x: [f64; 2], y: [f64; 2]| box_solid(Vec3::new(x[0], y[0], 6.0), Vec3::new(x[1], y[1], 11.0)).unwrap();
    let turned = |b: &Body, angle: f64| transform(b, Vec3::ZERO, Vec3::ZERO, Vec3::Z, angle).unwrap();

    let across = cut(&cut(&plate(), &hole(-12.0, 0.0)), &hole(12.0, 0.0));
    let along = cut(&cut(&plate(), &hole(0.0, -12.0)), &hole(0.0, 12.0));
    // The same holes, the other first, each cut by a rod turned 1 rad about its own axis.
    let spun = |x: f64| transform(&hole(x, 0.0), Vec3::ZERO, Vec3::new(x, 0.0, 0.0), Vec3::Z, 1.0).unwrap();
    let across_again = cut(&cut(&plate(), &spun(12.0)), &spun(-12.0));

    let pocket = slot([-9.0, 9.0], [-3.0, 3.0]);
    let (lying, standing) = (cut(&plate(), &pocket), cut(&plate(), &turned(&pocket, FRAC_PI_2)));

    // An S of three slots and its mirror image in x = 0, both even under a half turn.
    let s_of = |side: f64| {
        let ends = [slot([4.0, 14.0], [2.0, 6.0]), slot([-14.0, -4.0], [-6.0, -2.0])];
        let ends = if side > 0.0 { ends } else { [slot([-14.0, -4.0], [2.0, 6.0]), slot([4.0, 14.0], [-6.0, -2.0])] };
        cut(&cut(&cut(&plate(), &slot([-4.0, 4.0], [-6.0, 6.0])), &ends[0]), &ends[1])
    };
    let (s, mirrored) = (s_of(1.0), s_of(-1.0));

    for (a, b) in [(&across, &along), (&lying, &standing), (&s, &mirrored)] {
        let (m, n) = (solidcraft_kernel::measure(a).unwrap(), solidcraft_kernel::measure(b).unwrap());
        assert!((m.volume - n.volume).abs() < 1e-6 && (m.centroid - n.centroid).len() < 1e-9, "the case is one the figures cannot tell");
        for (rebuilt, file) in [(a, b), (b, a)] {
            let why = design::check_against(std::slice::from_ref(rebuilt), std::slice::from_ref(file)).unwrap_err();
            assert!(why.contains("its faces lie elsewhere"), "{why}");
        }
    }
    for (a, b) in [(&across, &across_again), (&across_again, &across), (&lying, &lying), (&s, &s)] {
        assert_eq!(design::check_against(std::slice::from_ref(a), std::slice::from_ref(b)), Ok(Vec::new()));
    }
    // Two solids the figures cannot tell, in either order; and the same one twice is not both.
    assert_eq!(design::check_against(&[across.clone(), along.clone()], &[along.clone(), across_again.clone()]), Ok(Vec::new()));
    assert!(design::check_against(&[across.clone(), across_again], &[along, across]).is_err());
}

// A plate of 60 x 40 x 10 mm, its corner at the origin, and a ball of radius 12 mm about (30, 20, 12) mm
// joined to it. The ball's round face is bounded by its rim on the plate's top, z = 10 mm, and by its
// seam in the plane y = 20 mm, which runs from the rim up to the ball's top and back.
//
// Seven faces: the plate's six and the ball's. By hand the ball rises h = 14 mm over the plate's top,
// so the part's volume is 60 * 40 * 10 + pi h^2 (3 * 12 - h) / 3 = 28515.5 mm^3.

/// The part as STEP, stating an accuracy of 0.005 mm, its curves and surfaces exact and the ball's top
/// point written [`DOMED_PLATE_TOP`]: 0.002 mm beside (30, 20, 24) mm, where it belongs.
const DOMED_PLATE_STEP: &str = include_str!("fixtures/domed_plate.step");
const DOMED_PLATE_TOP: &str = "CARTESIAN_POINT('',(30.002,20.0,24.0))";
/// The same part saved by FreeCAD, which states 1e-7 mm for every face, edge and vertex but the top
/// point's: that lies 0.0015 mm beside its place along x and along y, and states as much for itself
/// (`fixtures/make_domed_plate_fcstd.py`, FreeCAD 26.3).
const DOMED_PLATE_FCSTD: &[u8] = include_bytes!("fixtures/domed_plate.FCStd");

/// The plate of [`DOMED_PLATE_STEP`] with its ball's top point `off` its place.
fn domed_plate(off: [f64; 3]) -> crate::StepFeature {
    assert_eq!(DOMED_PLATE_STEP.matches(DOMED_PLATE_TOP).count(), 1);
    let [x, y, z] = [30.0 + off[0], 20.0 + off[1], 24.0 + off[2]];
    let text = DOMED_PLATE_STEP.replace(DOMED_PLATE_TOP, &format!("CARTESIAN_POINT('',({x:?},{y:?},{z:?}))"));
    read(text.as_bytes(), "domed_plate.step", crate::StepReader::SolidCraft)
}

/// The import is the plate: one closed solid of seven faces and the volume worked out by hand, and
/// nothing about it to repair.
fn is_the_domed_plate(sf: &crate::StepFeature, what: &str) {
    let volume = 24_000.0 + std::f64::consts::PI * 14.0 * 14.0 * (36.0 - 14.0) / 3.0;
    assert_eq!(sf.import.bodies.len(), 1, "{what}: {:?}", sf.import.warnings);
    let body = &sf.import.bodies[0].body;
    assert!(!body.is_surface(), "{what}: open: {:?}", sf.import.warnings);
    assert_eq!(body.face_count(), 7, "{what}: {:?}", sf.import.warnings);
    let got = solidcraft_kernel::measure(body).unwrap().volume;
    assert!((got - volume).abs() < 0.05, "{what}: {got} mm3, by hand {volume}");
    let check = solidcraft_kernel::failing_check(body).unwrap();
    assert_eq!(check, solidcraft_kernel::Checked::Passed, "{what}: needs repair");
}

/// #46165: the ball's top point beside its place by no more than the file states, along each axis
/// and both ways. Between about 0.0005 and 0.005 mm the round face was left out and the plate came in
/// open; nearer, it needed repair.
#[test]
fn a_domed_plate_whose_top_point_is_off_within_the_files_accuracy_comes_in_whole() {
    is_the_domed_plate(&read(DOMED_PLATE_STEP.as_bytes(), "domed_plate.step", crate::StepReader::SolidCraft), "as the file is");
    is_the_domed_plate(&domed_plate([0.0; 3]), "in its place");
    for length in [1e-4, 1e-3, 2e-3, 4.9e-3] {
        for axis in 0..3 {
            for off in [length, -length] {
                let off = std::array::from_fn(|k| if k == axis { off } else { 0.0 });
                is_the_domed_plate(&domed_plate(off), &format!("{off:?}"));
            }
        }
    }
}

/// #46165: a top point beside the seam by more than the file states is not taken for the ball's top
/// without a word: the import says what it left out, or the body needs repair.
#[test]
fn a_domed_plate_whose_top_point_is_off_by_more_than_the_files_accuracy_says_so() {
    for y in [0.006, -0.006, 0.02, -0.02] {
        let sf = domed_plate([0.0, y, 0.0]);
        let sound = |b: &solidcraft_kernel::ImportedBody| solidcraft_kernel::failing_check(&b.body).unwrap() == solidcraft_kernel::Checked::Passed;
        assert!(!sf.import.report.issues.is_empty() || !sf.import.bodies.iter().all(sound), "{y}: nothing said");
    }
}

/// #46169: the same plate from a FreeCAD file, which states a tolerance for the top point alone.
#[test]
fn a_domed_plate_whose_top_vertex_states_its_own_tolerance_comes_in_whole() {
    for reader in READERS {
        is_the_domed_plate(&read(DOMED_PLATE_FCSTD, "domed_plate.FCStd", reader), &format!("{reader:?}"));
    }
}
