// They read and write exact shapes through solidcore-cadir (the `cadir` feature).
#![cfg(feature = "cadir")]
use super::*;

#[test]
fn only_a_retained_byte_budget_refusal_identifies_the_import_memory_limit() {
    use cadmpeg_core::decode::{ResourceDimension, ResourceFailure, ResourceLimit};
    let bytes = vec![0; 1024 * 1024];
    let policy = decode::policy(DEFAULT_MAX_BYTES);
    let failure = |dimension, reason| {
        let limit = ResourceLimit::new(dimension, reason, 536_870_912, 259_805_351, 360_854_798, "read");
        decode::decode_error("part.FCStd", "fcstd", cadmpeg_core::CodecError::ResourceLimit(limit), &bytes, &policy)
    };
    let error = failure(ResourceDimension::RetainedBytes, ResourceFailure::BudgetExceeded);
    assert!(matches!(error, ExchangeError::ImportMemory { required: 620_660_149, .. }));
    assert!(error.to_string().contains("RetainedBytes: BudgetExceeded"));
    assert!(matches!(failure(ResourceDimension::RetainedBytes, ResourceFailure::AllocationFailed), ExchangeError::Unreadable(_)));
    assert!(matches!(failure(ResourceDimension::RecursionDepth, ResourceFailure::BudgetExceeded), ExchangeError::Unreadable(_)));
}

#[test]
fn raising_the_import_limit_must_cover_the_request_within_the_input_allowance() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext};
    let policy = decode::policy(DEFAULT_MAX_BYTES);
    let refuse = |input, required| {
        let bytes = vec![0; input];
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        // Charge the real budget without allocating the requested output.
        let error = ctx.retain_bytes(required, "read").unwrap_err();
        decode::decode_error("part.FCStd", "fcstd", error, &bytes, &policy)
    };
    // A 256 KiB input permits 16 MiB + 1000 times its length, below the 512 MiB policy.
    assert!(matches!(refuse(256 << 10, (266 << 20) + 1), ExchangeError::Unreadable(_)));
    // A 512 KiB input permits 516 MiB. Raising the policy helps only up to that boundary.
    assert!(matches!(refuse(512 << 10, 516 << 20), ExchangeError::ImportMemory { .. }));
    assert!(matches!(refuse(512 << 10, (516 << 20) + 1), ExchangeError::Unreadable(_)));
}

/// A 10 × 20 × 30 mm box called "Block", saved by FreeCAD 1.1.4 (`fixtures/make_block_fcstd.py`).
const BLOCK_FCSTD: &[u8] = include_bytes!("fixtures/block.FCStd");
/// The same box as a Rhino 7 file, its object named "Block" (`fixtures/make_block_3dm.py`).
const BLOCK_3DM: &[u8] = include_bytes!("fixtures/block.3dm");
/// cadmpeg's Creo test files (Apache-2.0, synthetic: made byte by byte for cadmpeg's Creo codec
/// tests, `crates/cadmpeg-codec-creo/tests/golden/fixtures` at v0.7.3). A solid tetrahedron of
/// four planes, its corners at the origin, (1, 0, 0), (0, 0.5, 0) and (0, 0, 0.5) mm.
const TETRA_PRT: &[u8] = include_bytes!("fixtures/creo/closed_plane_intersection_brep.prt");
/// An assembly placing the part `BRACKET` twice and the subassembly `SUBASM` once, each a file of
/// its own that the assembly names.
const MEMBERS_ASM: &[u8] = include_bytes!("fixtures/creo/assembly_member_table.prt");
/// A Creo part with no geometry.
const EMPTY_PRT: &[u8] = include_bytes!("fixtures/creo/empty_part.prt");

/// cadmpeg's example model, a 10 mm cube from the origin to (10, 10, 10), written by cadmpeg's
/// writer for `codec` at `target`.
fn cube_written(codec: &dyn cadmpeg_ir::codec::write::Encoder, target: &str) -> Vec<u8> {
    use cadmpeg_ir::codec::write::{EncodeInput, target::TargetRequest};
    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let plan = codec.plan(EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit(target))).unwrap();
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
    cube_written(&cadmpeg_codec_usd::UsdCodec, "usda")
}

/// The bodies `imported`'s records build, each with its volume and its faces, edges and vertices.
fn imported_bodies(imported: &Imported) -> Vec<(f64, [usize; 3])> {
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
    let bodies = imported_bodies(imported);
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
/// cadmpeg is used. The one public module is `staged`, hidden from the documentation, for the
/// routes `crates/io` has not moved behind the API yet.
#[test]
fn the_api_names_no_cadmpeg_type_outside_staged() {
    let code = lib_code();
    for (k, line) in code.iter().enumerate() {
        assert!(!line.contains("cadmpeg_"), "lib.rs names a cadmpeg crate: {line}");
        let line = line.trim_start();
        assert!(!line.starts_with("pub use") && !line.starts_with("pub(crate) use"), "lib.rs re-exports: {line}");
        if line.starts_with("pub mod") {
            assert_eq!(line, "pub mod staged;", "lib.rs makes a module public: {line}");
            assert_eq!(code.get(k.wrapping_sub(1)).map(|l| l.trim()), Some("#[doc(hidden)]"), "`staged` is hidden");
        }
    }
    for module in ["mod assembly;", "mod decode;", "mod records;", "mod validation;"] {
        assert!(code.iter().any(|l| l.trim() == module), "{module} is private");
    }
}

/// The staged CADIR writer is solidcore-cadir's: a box's record is written as solidcore-cadir
/// writes it, and a record CADIR cannot hold is refused with solidcore's words whole.
#[test]
fn the_staged_writer_is_solidcore_cadirs() {
    use cadmpeg_ir::document::Topology as Model;
    use solidcraft_kernel::api::Vec3;
    let block = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
    let record = solidcraft_kernel::brep_record(&block).unwrap();
    let (mut staged_model, mut direct) = (Model::default(), Model::default());
    let w = export_build::write_body(&mut staged_model, &record, "solidcraft:part-1", Some("box")).unwrap();
    let d = solidcore_cadir::write_body(&mut direct, &record, "solidcraft:part-1", Some("box")).unwrap();
    assert_eq!(staged_model, direct);
    assert_eq!((&w.body, &w.regions, &w.faces, &w.edges), (&d.body, &d.regions, &d.faces, &d.edges));
    assert_eq!((w.faces.iter().flatten().count(), w.edges.iter().flatten().count()), (6, 12));
    let mut bad = record.clone();
    bad.faces.clear();
    let words = solidcore_cadir::write_body(&mut Model::default(), &bad, "solidcraft:part-2", None).unwrap_err().to_string();
    assert_eq!(export_build::write_body(&mut Model::default(), &bad, "solidcraft:part-2", None).unwrap_err(), words);
}

#[test]
fn formats_name_their_extensions() {
    let names: Vec<(&str, &[&str])> = formats().iter().map(|f| (f.name, f.extensions)).collect();
    assert_eq!(
        names,
        [
            ("FreeCAD", &["fcstd"][..]),
            ("Rhino", &["3dm"][..]),
            ("OpenUSD", &["usd", "usda", "usdc", "usdz"][..]),
            ("IGES", &["igs", "iges"][..]),
            ("Creo", &["prt", "asm"][..])
        ]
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
    assert_eq!(detect(TETRA_PRT), Some(Format::Creo));
    assert_eq!(detect(MEMBERS_ASM), Some(Format::Creo));
    let step = cube_written(&cadmpeg_codec_step::StepCodec::default(), "ap242e1");
    assert_eq!(detect(&step), None, "STEP is read by our own reader");
    assert_eq!(detect(b"not a CAD file"), None);
    assert_eq!(detect(&[]), None);
}

/// A FreeCAD file's box: one solid of 6000 mm³, written by FreeCAD, under a root named after the
/// file.
#[test]
fn a_freecad_box_reads_as_one_solid() {
    let imported = import(BLOCK_FCSTD, Format::FreeCad, &ImportOptions::new("dir/block.FCStd")).unwrap();
    assert_eq!(imported.format, Format::FreeCad);
    assert_eq!(imported.records.system, "FreeCAD");
    assert_eq!(imported.records.tree.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["block"]);
    assert!(imported.refused.is_empty() && !imported.y_up);
    assert_one_box(&imported, 6000.0, "block.FCStd");
}

/// [`BLOCK_FCSTD`] with a preview picture whose bytes don't match the checksum stored for them.
fn block_with_damaged_picture() -> Vec<u8> {
    let (name, picture) = (b"thumbnails/Thumbnail.png", b"not the picture that was saved");
    // From the version needed to the length of the extra field: stored as it is, its checksum 1.
    let mut entry = [20u16, 0, 0, 0, 0x21].map(u16::to_le_bytes).concat();
    entry.extend([1, picture.len() as u32, picture.len() as u32].map(u32::to_le_bytes).concat());
    entry.extend([name.len() as u16, 0].map(u16::to_le_bytes).concat());
    let end = BLOCK_FCSTD.windows(4).rposition(|w| w == b"PK\x05\x06").unwrap();
    let number = |at: usize| u32::from_le_bytes(BLOCK_FCSTD[at..at + 4].try_into().unwrap());
    let (listed, list) = (number(end + 12), number(end + 16));
    // The picture goes between the file's own entries and the list of them, and last in the list.
    let local = [&b"PK\x03\x04"[..], &entry, name, picture].concat();
    let central = [&b"PK\x01\x02\x14\0"[..], &entry, &[0; 10], &list.to_le_bytes(), name].concat();
    let mut out = [&BLOCK_FCSTD[..list as usize], &local, &BLOCK_FCSTD[list as usize..end], &central, &BLOCK_FCSTD[end..]].concat();
    let end = end + local.len() + central.len();
    out[end + 8] += 1;
    out[end + 10] += 1;
    out[end + 12..end + 16].copy_from_slice(&(listed + central.len() as u32).to_le_bytes());
    out[end + 16..end + 20].copy_from_slice(&(list + local.len() as u32).to_le_bytes());
    out
}

/// A damaged preview picture costs a FreeCAD file its picture, with a warning, not its solids.
#[test]
fn a_freecad_file_with_a_damaged_picture_still_opens() {
    let imported = import(&block_with_damaged_picture(), Format::FreeCad, &ImportOptions::new("block.FCStd")).unwrap();
    assert_one_box(&imported, 6000.0, "block.FCStd");
    assert!(imported.warnings.iter().any(|w| w.contains("thumbnails/Thumbnail.png")), "{:?}", imported.warnings);
}

/// An entry that could not be read is linked to the document when its span of the archive, which
/// cadmpeg 0.7.12 links it to, is not listed. A link to anything else that is missing is refused.
#[test]
fn an_unread_freecad_entry_is_linked_to_the_document() {
    let bytes = block_with_damaged_picture();
    let unread = |ir: &cadmpeg_ir::document::CadIr| {
        let records = &ir.native.namespace("fcstd").unwrap().arenas()["unknowns"];
        records.iter().map(|r| (r.id().to_string(), r.field("links").unwrap())).collect::<Vec<_>>()
    };
    let checked = |link: &str| {
        let mut ir = neutral(&bytes, "block.FCStd");
        let [(id, _)] = unread(&ir).try_into().unwrap();
        let link = cadmpeg_ir::ids::Identity::new(link).unwrap();
        assert!(cadmpeg_ir::unknown::part::link_committed(&mut ir, "fcstd", &id, link).unwrap());
        let result = decode::validated("block.FCStd", "fcstd", &mut ir, &bytes, DEFAULT_MAX_BYTES, &mut Vec::new());
        let document = ir.native.namespace("fcstd").unwrap().arenas()["document"][0].id().to_string();
        let [(_, links)] = unread(&ir).try_into().unwrap();
        (result, links == serde_json::json!([document]))
    };
    assert_eq!(checked("fcstd:native:archive-span#999"), (Ok(()), true));
    let (refused, relinked) = checked("fcstd:native:object#999");
    assert!(refused.is_err() && !relinked, "{refused:?}");
}

/// Each body of a FreeCAD file is named after its object's label, not the object's internal name: a
/// PartDesign Body called "Body" inside the file is "Bracket" in FreeCAD's tree (#16160).
#[test]
fn freecad_bodies_are_named_by_their_objects_labels() {
    let named = |bytes: &[u8], file: &str| {
        let imported = import(bytes, Format::FreeCad, &ImportOptions::new(file)).unwrap();
        let mut names: Vec<(String, bool)> = imported.records.bodies.iter().map(|b| (b.name.clone(), b.hidden)).collect();
        names.sort();
        names
    };
    assert_eq!(named(BLOCK_FCSTD, "part.FCStd"), [("Block".to_string(), false)]);
    let based = include_bytes!("../../io/src/native_cad/fixtures/based.FCStd");
    let want = [("Bar", false), ("Blank", true), ("Bracket", false), ("Stock", false)].map(|(n, hidden)| (n.to_string(), hidden));
    assert_eq!(named(based, "part.FCStd"), want);
}

/// A label is read as FreeCAD writes it, with its accents and escaped characters; an object with
/// no label, a blank one or XML that breaks off has none.
#[test]
fn a_freecad_label_is_read_from_the_objects_own_property() {
    let object = |properties: &str| format!("<Object name=\"Box\"><Properties Count=\"2\">{properties}</Properties></Object>");
    let label = |value: &str| format!("<Property name=\"Label\" type=\"App::PropertyString\"><String value=\"{value}\"/></Property>");
    let other = "<Property name=\"Label2\" type=\"App::PropertyString\"><String value=\"a note\"/></Property>";
    let read = |xml: String| decode::object_label(&xml);
    assert_eq!(
        read(object(&format!("{other}{}", label("Hülse Ø8 &amp; &quot;Deckel&quot; &lt;2&gt;")))).as_deref(),
        Some("Hülse Ø8 & \"Deckel\" <2>")
    );
    assert_eq!(read(object(&label("  lid ").replace("/>", "></String>"))).as_deref(), Some("lid"));
    for none in [object(other), object(&label(" ")), object(&label("&nosuch;")), "<Object><Property name=\"Label\"".to_string(), String::new()] {
        assert_eq!(read(none.clone()), None, "{none}");
    }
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
    assert!(matches!(&e, ExchangeError::WrongFormat(m) if m == "block.FCStd: rhino files are not supported here"), "{e:?}");
    for format in [Format::FreeCad, Format::Rhino, Format::Usd, Format::Iges, Format::Creo] {
        let e = import(b"not a CAD file", format, &ImportOptions::new("x")).unwrap_err();
        assert!(matches!(e, ExchangeError::WrongFormat(_) | ExchangeError::Unreadable(_)), "{format:?}: {e:?}");
    }
    let small = ImportOptions { max_bytes: 100, ..ImportOptions::new("block.3dm") };
    assert!(matches!(import(BLOCK_3DM, Format::Rhino, &small), Err(ExchangeError::TooLarge(_))));
}

/// The tetrahedron's volume, 1 × 0.5 × 0.5 / 6 mm³, from its corners.
const TETRA_VOLUME: f64 = 1.0 * 0.5 * 0.5 / 6.0;

/// A Creo part's solid: the tetrahedron, four faces, six edges and four corners, its volume the
/// closed form's, under a root named after the file.
#[test]
fn a_creo_part_reads_as_one_solid() {
    let imported = import(TETRA_PRT, Format::Creo, &ImportOptions::new("dir/tetra.prt")).unwrap();
    assert_eq!(imported.format, Format::Creo);
    assert_eq!(imported.records.system, "Creo");
    assert_eq!(imported.records.tree.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["tetra"]);
    let bodies = imported_bodies(&imported);
    assert_eq!(bodies.len(), 1, "{:?} {:?}", imported.records.warnings, imported.warnings);
    let (v, counts) = bodies[0];
    assert!((v - TETRA_VOLUME).abs() < 1e-9, "volume {v}, want {TETRA_VOLUME}");
    assert_eq!(counts, [4, 6, 4], "faces, edges, vertices");
}

/// A Creo file whose length unit cadmpeg does not know (the tetrahedron states none), and a part
/// that is an open surface: the import says each as an issue of its own kind, before cadmpeg's
/// many notes, and names the body as one that is no solid. The solid has no such note.
#[test]
fn a_creo_import_says_an_assumed_unit_and_an_open_part_first() {
    use solidcraft_kernel::IssueKind;
    let chain = crate::creo::Chain::default();
    let read = || crate::read_nested(TETRA_PRT, Format::Creo, &ImportOptions::new("tetra.prt"), &chain).unwrap();
    let kinds = |imported: &Imported| {
        let made = solidcraft_kernel::records_import(&imported.records).unwrap();
        let kinds: Vec<IssueKind> = made.report.issues.iter().map(|i| i.kind).filter(|k| *k != IssueKind::File).collect();
        (kinds, made)
    };

    let (whole, made) = kinds(&import(TETRA_PRT, Format::Creo, &ImportOptions::new("tetra.prt")).unwrap());
    assert_eq!(whole, [IssueKind::UnitAssumed], "{:?}", made.warnings);
    assert!(made.warnings[0].contains("taken as millimeters") && made.warnings[0].contains("25.4"), "{:?}", made.warnings);
    assert!(made.bodies[0].closed && made.bodies[0].refused.is_none());

    let (mut open, sources) = read();
    open.records.bodies[0].sheet = true;
    crate::creo::say_first(&mut open, "tetra.prt", &sources, &chain);
    let (found, made) = kinds(&open);
    assert_eq!(found, [IssueKind::UnitAssumed, IssueKind::ImportedAsSurfaces], "{:?}", made.warnings);
    assert!(
        made.warnings[1].contains("tetra: came in as an open surface, not a solid: all 4 faces found in the file were read, but they do not close"),
        "{:?}",
        made.warnings
    );
    assert_eq!(made.bodies[0].refused.as_ref(), Some(&made.warnings[1]));
    assert!(!made.bodies[0].closed);
}

/// A part that came in without some of its faces: the note says how many of the faces in the file
/// were read. The tetrahedron has four by its shape, and one is taken from what was read. A part
/// placed twice counts once, and a face read as two pieces is one face.
#[test]
fn an_open_creo_part_says_how_many_of_its_file_s_faces_were_read() {
    let chain = crate::creo::Chain::default();
    let read = || crate::read_nested(TETRA_PRT, Format::Creo, &ImportOptions::new("tetra.prt"), &chain).unwrap();
    let said = |imported: &Imported| imported.records.warnings.iter().find(|w| w.contains("open surface")).cloned().unwrap();

    let (mut open, mut sources) = read();
    open.records.bodies[0].sheet = true;
    open.records.bodies[0].face_origin.pop();
    let mut twice = open.clone();
    crate::creo::say_first(&mut open, "tetra.prt", &sources, &chain);
    let note = said(&open);
    assert!(note.contains("not a solid: only 3 of the 4 faces found in the file could be read"), "{note}");

    let again = twice.records.bodies[0].clone();
    twice.records.bodies.push(again);
    sources.push(sources[0].clone());
    let piece = twice.records.bodies[0].face_origin[0];
    twice.records.bodies[0].face_origin.push(piece);
    crate::creo::say_first(&mut twice, "tetra.prt", &sources, &chain);
    assert!(said(&twice).contains("only 3 of the 4 faces"), "{}", said(&twice));
}

/// A body said to be an open surface that the kernel then does not take (its placement is not
/// finite) is said to be not imported, and no longer to have come in as a surface.
#[test]
fn a_creo_part_that_is_not_imported_is_not_said_to_be_a_surface() {
    use solidcraft_kernel::IssueKind;
    let chain = crate::creo::Chain::default();
    let (mut open, sources) = crate::read_nested(TETRA_PRT, Format::Creo, &ImportOptions::new("tetra.prt"), &chain).unwrap();
    open.records.bodies[0].sheet = true;
    open.records.bodies[0].name = "kept".into();
    let mut lost = open.records.bodies[0].clone();
    lost.name = "lost".into();
    let mut placement = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    placement[3][0] = f64::NAN;
    lost.placement = Some(placement);
    open.records.bodies.push(lost);
    crate::creo::say_first(&mut open, "tetra.prt", &sources, &chain);
    let made = solidcraft_kernel::records_import(&open.records).unwrap();
    let of = |kind: IssueKind| made.report.issues.iter().filter(|i| i.kind == kind).map(|i| i.part.as_str()).collect::<Vec<_>>();
    assert_eq!(made.bodies.len(), 1);
    assert_eq!((of(IssueKind::ImportedAsSurfaces), of(IssueKind::NotImported)), (vec!["kept"], vec!["lost"]), "{:?}", made.warnings);
    assert!(!made.warnings.iter().any(|w| w.starts_with("lost: came in")), "{:?}", made.warnings);
    assert_eq!(made.warnings.len(), made.report.issues.len());
}

/// The files beside an assembly, by name: `BRACKET` is the tetrahedron, saved as version 2;
/// `SUBASM` is not there.
fn beside_members() -> Siblings {
    Siblings(std::sync::Arc::new(|object: &str, ext: &str| {
        (object == "BRACKET" && ext == "prt").then(|| ("BRACKET.prt.2".to_string(), TETRA_PRT.to_vec()))
    }))
}

/// A Creo assembly's part, a file of its own, comes in at each of its two placements: the first
/// keeps the part's record and the second is a copy of it, each placed as the assembly says, both
/// the tetrahedron's volume. The subassembly whose file is not there is left out, saying so.
#[test]
fn a_creo_assembly_places_its_parts_from_their_files() {
    let options = ImportOptions { siblings: Some(beside_members()), ..ImportOptions::new("top.asm") };
    let imported = import(MEMBERS_ASM, Format::Creo, &options).unwrap();
    let r = &imported.records;
    assert_eq!(r.bodies.len(), 2, "{:?}", r.warnings);
    assert!(r.bodies[0].brep.is_some() && r.bodies[0].copy_of.is_none());
    assert_eq!(r.bodies[1].copy_of, Some(0));
    // Column-major: the last column is where each placement puts the part's origin.
    let origin = |k: usize| r.bodies[k].placement.unwrap()[3];
    assert_eq!(origin(0), [340.0, 408.0, 0.0, 1.0]);
    assert_eq!(origin(1), [-355.0, 2.5, 619.0, 1.0]);
    // The assembly's own model name is the root, its components under it.
    assert_eq!(r.bodies[0].path, ["TOP_ASSY", "BRACKET"]);
    assert_eq!(r.tree.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["TOP_ASSY"]);
    let components = &r.tree[0].children;
    assert_eq!(components.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["SUBASM", "BRACKET", "BRACKET"]);
    assert!(components[0].bodies.is_empty());
    assert_eq!((components[1].bodies.as_slice(), components[2].bodies.as_slice()), (&[0][..], &[1][..]));
    assert_eq!(components[1].transform[3], [340.0, 408.0, 0.0, 1.0]);
    assert!(r.warnings.iter().any(|w| w.contains("SUBASM.asm") && w.contains("not found")), "{:?}", r.warnings);
    // cadmpeg does not open the files; the import does.
    assert!(!r.warnings.iter().chain(&imported.warnings).any(|w| w.contains("not opened")), "{:?} {:?}", r.warnings, imported.warnings);
    let bodies = imported_bodies(&imported);
    assert_eq!(bodies.len(), 2);
    for (v, counts) in bodies {
        assert!((v - TETRA_VOLUME).abs() < 1e-9, "volume {v}");
        assert_eq!(counts, [4, 6, 4]);
    }
}

/// [`MEMBERS_ASM`] with its three components renamed: each name as long as the one it replaces,
/// and an `asm` one a subassembly. In the file a component is its kind (1 an assembly, 2 a part)
/// followed by its name twice.
fn members(subasm: &str, brackets: [(&str, &str); 2]) -> Vec<u8> {
    let mut out = MEMBERS_ASM.to_vec();
    let find = |out: &[u8], from: usize, what: &[u8]| from + out[from..].windows(what.len()).position(|w| w == what).unwrap();
    for _ in 0..2 {
        let at = find(&out, 0, b"SUBASM\0");
        out[at..at + 6].copy_from_slice(subasm.as_bytes());
    }
    let mut from = 0;
    for (name, ext) in brackets {
        let at = find(&out, from, b"BRACKET\0BRACKET\0");
        assert_eq!(out[at - 1], 2, "a part");
        out[at - 1] = if ext == "asm" { 1 } else { 2 };
        out[at..at + 7].copy_from_slice(name.as_bytes());
        out[at + 8..at + 15].copy_from_slice(name.as_bytes());
        from = at + 16;
    }
    out
}

/// The files given, and every name asked for, in order.
fn beside(files: Vec<(String, Vec<u8>)>) -> (Siblings, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = asked.clone();
    let siblings = Siblings(std::sync::Arc::new(move |object: &str, ext: &str| {
        let name = format!("{object}.{ext}");
        log.lock().unwrap().push(name.clone());
        files.iter().find(|(n, _)| *n == name).cloned()
    }));
    (siblings, asked)
}

/// `file` with inches stated as its length unit, before the section that starts with `before`.
fn in_inches(file: &[u8], section: &[u8], before: &[u8]) -> Vec<u8> {
    let at = file.windows(before.len()).position(|w| w == before).unwrap();
    [&file[..at], section, b"_principal_sys_units_id\0\x36", &file[at..]].concat()
}

/// In an assembly the note about an assumed unit is about the file it names: a part of unknown unit
/// beside an inch part, which came in at its own size, or the assembly file, whose unit is that of
/// its parts' positions alone. Only a part's note says to scale, and only that part.
#[test]
fn a_creo_assembly_names_the_files_whose_unit_is_assumed() {
    use solidcraft_kernel::IssueKind::{PositionUnitAssumed, UnitAssumed};
    let inch_part = in_inches(TETRA_PRT, b"#\n#BasicData\n", b"#\n#VisibGeom");
    let unknown_top = members("ABSENT", [("BRACKET", "prt"), ("BRACKEU", "prt")]);
    let inch_top = in_inches(&unknown_top, b"", b"#\n#NeuAsmSld");
    let read = |top: &[u8], second: &[u8]| {
        let (siblings, _) = beside(vec![("BRACKET.prt".into(), inch_part.clone()), ("BRACKEU.prt".into(), second.to_vec())]);
        let imported = import(top, Format::Creo, &ImportOptions { siblings: Some(siblings), ..ImportOptions::new("dir/top.asm") }).unwrap();
        let volumes: Vec<f64> = imported_bodies(&imported).into_iter().map(|(v, _)| v / TETRA_VOLUME).collect();
        let made = solidcraft_kernel::records_import(&imported.records).unwrap();
        let units: Vec<_> = made.report.issues.iter().filter(|i| matches!(i.kind, UnitAssumed | PositionUnitAssumed)).cloned().collect();
        (volumes, units)
    };
    // How many times as large as in mm, by volume.
    let inch = 25.4f64 * 25.4 * 25.4;
    let sizes = |found: &[f64], want: [f64; 2]| {
        let mut found = found.to_vec();
        found.sort_by(f64::total_cmp);
        assert!(found.len() == 2 && found.iter().zip(want).all(|(f, w)| (f / w - 1.0).abs() < 1e-9), "{found:?} not {want:?}");
    };

    let (found, units) = read(&inch_top, &inch_part);
    sizes(&found, [inch, inch]);
    assert!(units.is_empty(), "{units:?}");

    let (found, units) = read(&inch_top, TETRA_PRT);
    sizes(&found, [1.0, inch]);
    assert_eq!(units.iter().map(|i| (i.kind, i.part.as_str())).collect::<Vec<_>>(), [(UnitAssumed, "BRACKEU.prt")]);
    assert!(units[0].detail.starts_with("BRACKEU.prt: ") && units[0].detail.contains("scale only this part by 25.4"), "{units:?}");

    let (found, units) = read(&unknown_top, &inch_part);
    sizes(&found, [inch, inch]);
    assert_eq!(units.iter().map(|i| (i.kind, i.part.as_str())).collect::<Vec<_>>(), [(PositionUnitAssumed, "top.asm")]);
    assert!(units[0].detail.contains("positions of its parts") && !units[0].detail.contains("25.4"), "{units:?}");

    let (_, units) = read(&unknown_top, TETRA_PRT);
    assert_eq!(units.iter().map(|i| (i.kind, i.part.as_str())).collect::<Vec<_>>(), [(PositionUnitAssumed, "top.asm"), (UnitAssumed, "BRACKEU.prt")]);
}

/// Two subassemblies and the assembly itself place the same part: it is looked up and read once,
/// and comes in as one part placed five times, the first with its records and the rest copies.
#[test]
fn a_part_two_creo_subassemblies_share_is_one_part() {
    let part = [("BRACKET", "prt"); 2];
    let top = members("SUBASM", [("SUBASMB", "asm"), ("BRACKET", "prt")]);
    let (siblings, asked) = beside(vec![
        ("SUBASM.asm".into(), members("ABSENT", part)),
        ("SUBASMB.asm".into(), members("ABSENT", part)),
        ("BRACKET.prt".into(), TETRA_PRT.to_vec()),
    ]);
    let options = ImportOptions { siblings: Some(siblings), ..ImportOptions::new("top.asm") };
    let imported = import(&top, Format::Creo, &options).unwrap();
    let r = &imported.records;
    assert_eq!(r.bodies.iter().map(|b| b.copy_of).collect::<Vec<_>>(), [None, Some(0), Some(0), Some(0), Some(0)], "{:?}", r.warnings);
    assert!(r.bodies[0].brep.is_some() && r.bodies[1..].iter().all(|b| b.brep.is_none()));
    assert_eq!(*asked.lock().unwrap(), ["SUBASM.asm", "ABSENT.asm", "BRACKET.prt", "SUBASMB.asm"]);
    assert_eq!(r.warnings.iter().filter(|w| w.starts_with("BRACKET.prt")).count(), {
        let alone = import(TETRA_PRT, Format::Creo, &ImportOptions::new("BRACKET.prt")).unwrap();
        alone.warnings.iter().collect::<std::collections::HashSet<_>>().len()
    });
    // Each placement stands where its own subassembly puts it.
    let origin = |k: usize| r.bodies[k].placement.unwrap()[3];
    assert_eq!(origin(4), [-355.0, 2.5, 619.0, 1.0]);
    assert_ne!(origin(0), origin(2));
    for (v, counts) in imported_bodies(&imported) {
        assert!((v - TETRA_VOLUME).abs() < 1e-9, "volume {v}");
        assert_eq!(counts, [4, 6, 4]);
    }
}

/// Subassemblies that each place the next one twice: every file is read once, however many
/// placements they come to, and a structure with more instances than an import takes ends with a
/// warning.
#[test]
fn creo_subassemblies_shared_at_every_level_are_read_once() {
    let level = |k: usize| format!("LEVEL{k:02}");
    let read = |levels: usize| {
        let mut files: Vec<_> = (1..levels).map(|k| (format!("{}.asm", level(k)), members("ABSENT", [(&*level(k + 1), "asm"); 2]))).collect();
        files.push((format!("{}.asm", level(levels)), members("ABSENT", [("BRACKET", "prt"); 2])));
        files.push(("BRACKET.prt".into(), TETRA_PRT.to_vec()));
        let (siblings, asked) = beside(files);
        let options = ImportOptions { siblings: Some(siblings), ..ImportOptions::new("top.asm") };
        let imported = import(&members("ABSENT", [(&*level(1), "asm"); 2]), Format::Creo, &options).unwrap();
        // The levels, the part and the missing file.
        assert_eq!(asked.lock().unwrap().len(), levels + 2);
        imported.records
    };
    let r = read(7);
    assert_eq!(r.bodies.len(), 1 << 8);
    assert_eq!(r.bodies.iter().filter(|b| b.copy_of.is_none()).count(), 1);
    let r = read(18);
    assert!(r.warnings.iter().any(|w| w.contains("component instances")), "{:?}", r.warnings.iter().take(5).collect::<Vec<_>>());
}

/// An assembly first read 32 levels down, where its part is nested too deeply to read, and placed
/// again at the top: the part comes in there. Every level places the next one twice, and each is
/// still read once.
#[test]
fn a_creo_subassembly_first_read_too_deep_is_whole_higher_up() {
    let last = solidcraft_kernel::IMPORT_MAX_DEPTH - 2;
    let level = |k: usize| format!("LEVEL{k:02}");
    let mut files: Vec<_> = (2..last).map(|k| (format!("{}.asm", level(k)), members("ABSENT", [(&*level(k + 1), "asm"); 2]))).collect();
    files.push(("SUBASM.asm".into(), members("ABSENT", [(&*level(2), "asm"); 2])));
    files.push((format!("{}.asm", level(last)), members("ABSENT", [("SHAREDX", "asm"); 2])));
    files.push(("SHAREDX.asm".into(), members("ABSENT", [("BRACKET", "prt"); 2])));
    files.push(("BRACKET.prt".into(), TETRA_PRT.to_vec()));
    let (siblings, asked) = beside(files);
    let options = ImportOptions { siblings: Some(siblings), ..ImportOptions::new("top.asm") };
    let imported = import(&members("SUBASM", [("SHAREDX", "asm"); 2]), Format::Creo, &options).unwrap();
    let r = &imported.records;
    // Two placements of SHAREDX at the top, with two of the part in each.
    assert_eq!(r.bodies.iter().map(|b| b.copy_of).collect::<Vec<_>>(), [None, Some(0), Some(0), Some(0)], "{:?}", r.warnings);
    // The one 32 levels down has no parts, and the import says so and why.
    let why = "sharedx.asm is nested too deeply";
    assert_eq!(r.warnings.iter().chain(&imported.warnings).filter(|w| w.contains(why)).count(), 1, "{:?} {:?}", r.warnings, imported.warnings);
    let asked = asked.lock().unwrap();
    let count = |name: &str| asked.iter().filter(|n| *n == name).count();
    assert_eq!((count("SHAREDX.asm"), count("BRACKET.prt"), count("LEVEL20.asm")), (2, 1, 1), "{asked:?}");
}

/// An assembly with a part at every one of forty levels opens as deep as an import's tree goes,
/// 32 levels with the root's, and says what is left out. A subassembly read whole at the top does
/// not go past that either where it is placed again further down.
#[test]
fn a_creo_assembly_nested_past_the_limit_opens_what_fits() {
    let level = |k: usize| format!("LEVEL{k:02}");
    let part = ("BRACKET", "prt");
    let read = |top: Vec<u8>, last: usize, end: (&str, &str)| {
        let mut files: Vec<_> = (1..last).map(|k| (format!("{}.asm", level(k)), members("ABSENT", [(&*level(k + 1), "asm"), part]))).collect();
        files.push((format!("{}.asm", level(last)), members("ABSENT", [end, part])));
        files.push(("SHAREDX.asm".into(), members("ABSENT", [part; 2])));
        files.push(("BRACKET.prt".into(), TETRA_PRT.to_vec()));
        let options = ImportOptions { siblings: Some(beside(files).0), ..ImportOptions::new("top.asm") };
        import(&top, Format::Creo, &options).unwrap()
    };
    let said = |imported: &Imported, why: &str| imported.records.warnings.iter().chain(&imported.warnings).any(|w| w.contains(why));
    // The root's part, and one of each of the levels 1 to 30, whose part is the 32nd.
    let imported = read(members("ABSENT", [(&*level(1), "asm"), part]), 40, part);
    assert_eq!(imported_bodies(&imported).len(), 1 + 30);
    assert!(said(&imported, "level31.asm is nested too deeply"), "{:?} {:?}", imported.records.warnings, imported.warnings);
    // SHAREDX's two at the top, and none of them under level 30.
    let imported = read(members("ABSENT", [("SHAREDX", "asm"), (&*level(1), "asm")]), 30, ("SHAREDX", "asm"));
    assert_eq!(imported_bodies(&imported).len(), 2 + 30);
    assert!(said(&imported, "sharedx.asm is nested too deeply"), "{:?} {:?}", imported.records.warnings, imported.warnings);
}

/// A Creo file's product is named without the version number or the extension.
#[test]
fn a_creo_files_name_leaves_its_version_out() {
    for (file, want) in [("plate.prt.3", "plate"), ("top.ASM.12", "top"), ("plate.prt", "plate"), ("a.b.prt", "a.b"), ("scan.3", "scan")] {
        assert_eq!(crate::creo::stem(file).as_deref(), Some(want), "{file}");
    }
}

/// Two subassemblies that place each other, both placed at the top: each holds the other there,
/// whichever is read first, and only the one inside itself is left out.
#[test]
fn creo_subassemblies_that_place_each_other_keep_their_parts() {
    let (siblings, _) = beside(vec![
        ("SUBASM.asm".into(), members("ABSENT", [("SHAREDX", "asm"), ("BRACKET", "prt")])),
        ("SHAREDX.asm".into(), members("SUBASM", [("BRACKET", "prt"); 2])),
        ("BRACKET.prt".into(), TETRA_PRT.to_vec()),
    ]);
    let options = ImportOptions { siblings: Some(siblings), ..ImportOptions::new("top.asm") };
    let r = import(&members("SUBASM", [("SHAREDX", "asm"), ("BRACKET", "prt")]), Format::Creo, &options).unwrap().records;
    // SUBASM: SHAREDX's two and its own. SHAREDX: SUBASM's own and its two. And the top's own.
    assert_eq!(r.bodies.len(), 3 + 3 + 1, "{:?}", r.warnings);
    for name in ["subasm.asm places itself", "sharedx.asm places itself"] {
        assert!(r.warnings.iter().any(|w| w.contains(name)), "{name}: {:?}", r.warnings);
    }
}

/// Twenty-four assemblies in a ring, each placing the next two, are reached along tens of
/// thousands of paths: the import ends, having read each once and at most 256 again.
#[test]
fn creo_assemblies_that_all_place_each_other_end() {
    let ring = |k: usize| format!("RING_{:02}", k % 24);
    let mut files: Vec<_> =
        (0..24).map(|k| (format!("{}.asm", ring(k)), members("ABSENT", [(&*ring(k + 1), "asm"), (&*ring(k + 2), "asm")]))).collect();
    files.push(("BRACKET.prt".into(), TETRA_PRT.to_vec()));
    let (siblings, asked) = beside(files);
    let options = ImportOptions { siblings: Some(siblings), ..ImportOptions::new("top.asm") };
    let imported = import(&members("ABSENT", [(&*ring(0), "asm"), ("BRACKET", "prt")]), Format::Creo, &options).unwrap();
    assert_eq!(imported.records.bodies.len(), 1, "{:?}", imported.records.warnings);
    assert!(imported.warnings.iter().chain(&imported.records.warnings).any(|w| w.contains("places itself")), "{:?}", imported.warnings);
    // The ring, the part and the missing file, and the reads again.
    let asked = asked.lock().unwrap().len();
    assert!(asked > 26 && asked <= 26 + 256, "{asked}");
}

/// With no files beside it to read (the browser), an assembly has nothing to import and says why;
/// a part with no geometry is refused too.
#[test]
fn a_creo_file_with_nothing_to_read_is_refused() {
    let e = import(MEMBERS_ASM, Format::Creo, &ImportOptions::new("top.asm")).unwrap_err();
    assert!(matches!(&e, ExchangeError::NothingToImport(_)), "{e:?}");
    let e = import(EMPTY_PRT, Format::Creo, &ImportOptions::new("empty.prt")).unwrap_err();
    assert!(matches!(&e, ExchangeError::NothingToImport(_)), "{e:?}");
}

/// A part that places itself (an assembly named as its own component) is left out, not read
/// forever.
#[test]
fn a_creo_assembly_that_places_itself_ends() {
    let siblings = Siblings(std::sync::Arc::new(|_: &str, _: &str| Some(("top.asm".to_string(), MEMBERS_ASM.to_vec()))));
    let options = ImportOptions { siblings: Some(siblings), ..ImportOptions::new("top.asm") };
    let e = import(MEMBERS_ASM, Format::Creo, &options).unwrap_err();
    assert!(matches!(&e, ExchangeError::NothingToImport(m) if m.contains("places itself")), "{e:?}");
}

/// A Creo file cut short or with its sections overwritten is refused or read, never a panic.
#[test]
fn a_corrupt_creo_file_is_refused() {
    let cut = &TETRA_PRT[..TETRA_PRT.len() / 2];
    let e = import(cut, Format::Creo, &ImportOptions::new("cut.prt")).unwrap_err();
    assert!(matches!(e, ExchangeError::Unreadable(_) | ExchangeError::NothingToImport(_)), "{e:?}");
    let mut garbled = TETRA_PRT.to_vec();
    for b in garbled.iter_mut().skip(40) {
        *b = 0xff;
    }
    let e = import(&garbled, Format::Creo, &ImportOptions::new("garbled.prt")).unwrap_err();
    assert!(matches!(e, ExchangeError::Unreadable(_) | ExchangeError::NothingToImport(_)), "{e:?}");
}

/// Cut, flipped and empty files of each format are refused or read, never a panic.
#[test]
fn hostile_files_never_panic() {
    let files = [
        (Format::FreeCad, BLOCK_FCSTD.to_vec()),
        (Format::Rhino, BLOCK_3DM.to_vec()),
        (Format::Iges, box_iges()),
        (Format::Usd, cube_usda()),
        (Format::Creo, TETRA_PRT.to_vec()),
        (Format::Creo, MEMBERS_ASM.to_vec()),
    ];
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
    for b in &mut ir.geometry.bodies {
        b.transform = Some(mirror);
    }
    let (records, _, refused) = records::traced_records(&ir, "cube", "test", false, false);
    assert!(records.bodies.is_empty(), "{:?}", records.warnings);
    assert_eq!(refused.len(), ir.geometry.bodies.len(), "{refused:?}");
    for r in &refused {
        assert!(!r.as_mesh && r.reason.contains("placement"), "{r:?}");
        assert!(records.warnings.iter().any(|w| w == &format!("{}: not imported: {}", r.body, r.reason)), "{:?}", records.warnings);
    }
}

// The reading of a decoded model into records, moved here from `crates/io` with the reader: the
// records compared with the STEP route (cadmpeg's STEP writer, then SolidCraft's STEP reader) and
// with SolidCraft's own STEP reader, assemblies, colours, hidden layers, parts given as triangles,
// and the check of the figures a file states. STEP files are decoded by cadmpeg's STEP codec, as
// `staged::step_records` reads them.

/// A PartDesign body from sketches: a 40 × 20 × 10 mm pad, a 6 mm hole pocketed through it and
/// its four vertical edges filleted 2 mm (`crates/io`'s `fixtures/make_bracket_fcstd.py`, FreeCAD 26.3).
const BRACKET_FCSTD: &[u8] = include_bytes!("../../io/src/native_cad/fixtures/bracket.FCStd");

/// A PartDesign body placed off the origin and turned: a sketch on its XZ plane revolved 270°, a
/// groove and a chamfer (`crates/io`'s `fixtures/make_knob_fcstd.py`, FreeCAD 26.3).
const KNOB_FCSTD: &[u8] = include_bytes!("../../io/src/native_cad/fixtures/knob.FCStd");

/// A PartDesign body saved from FreeCAD's window, so its tip's shape stays shown beside the
/// body's (`crates/io`'s `fixtures/make_plate_fcstd.py`, FreeCAD 26.3).
const PLATE_FCSTD: &[u8] = include_bytes!("../../io/src/native_cad/fixtures/plate.FCStd");

/// The route a FreeCAD or Rhino file takes by default (the STEP route), on the neutral model, to
/// compare with the records: cadmpeg's STEP writer (AP214), then SolidCraft's STEP reader. Returns the
/// import, or why there is none, and the writer's losses.
fn by_step_text(ir: &cadmpeg_ir::document::CadIr) -> (Result<solidcraft_kernel::StepImport, String>, Vec<String>) {
    use cadmpeg_ir::codec::write::{EncodeInput, Encoder, target::TargetRequest};
    let plan = match cadmpeg_codec_step::StepCodec::default().plan(EncodeInput::new(ir, None).with_target(TargetRequest::Explicit("ap214"))) {
        Ok(plan) => plan,
        Err(e) => return (Err(e.to_string()), Vec::new()),
    };
    let losses: Vec<String> = plan.report().losses.iter().map(|l| format!("{}: {}", l.code, l.message)).collect();
    let mut out = Vec::new();
    if let Err(e) = plan.write_to(&mut out) {
        return (Err(e.to_string()), losses);
    }
    (solidcraft_kernel::step_import(&String::from_utf8_lossy(&out)).map_err(|e| e.to_string()), losses)
}

/// The route they take with the cadmpeg reader: the neutral model read into records, the records made into bodies.
fn by_records(ir: &cadmpeg_ir::document::CadIr) -> (Result<solidcraft_kernel::StepImport, String>, Vec<String>) {
    let records = records::traced_records(ir, "compared", "test", true, false).0;
    let warnings = records.warnings.clone();
    (solidcraft_kernel::records_import(&records).map_err(|e| e.to_string()), warnings)
}

/// A file decoded by cadmpeg into its neutral model: FreeCAD, Rhino or (for comparison) STEP.
fn neutral(bytes: &[u8], name: &str) -> cadmpeg_ir::document::CadIr {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    let (_, decoded) = decode::decode(name, &ext, bytes, &["fcstd", "rhino", "step"], DEFAULT_MAX_BYTES).unwrap();
    decoded.into_parts().0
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

/// `entries` as a zip archive, each stored as it is.
fn stored_zip(entries: &[(&str, &str)]) -> Vec<u8> {
    let crc =
        |bytes: &[u8]| !bytes.iter().fold(!0u32, |crc, b| (0..8).fold(crc ^ u32::from(*b), |c, _| (c >> 1) ^ (0xEDB8_8320 & (c & 1).wrapping_neg())));
    let (mut files, mut list) = (Vec::new(), Vec::new());
    for (name, text) in entries {
        let size = text.len() as u32;
        // From the version needed to the length of the extra field.
        let mut entry = [20u16, 0, 0, 0, 0x21].map(u16::to_le_bytes).concat();
        entry.extend([crc(text.as_bytes()), size, size].map(u32::to_le_bytes).concat());
        entry.extend([name.len() as u16, 0].map(u16::to_le_bytes).concat());
        list.extend([&b"PK\x01\x02\x14\0"[..], &entry, &[0; 10], &(files.len() as u32).to_le_bytes(), name.as_bytes()].concat());
        files.extend([&b"PK\x03\x04"[..], &entry, name.as_bytes(), text.as_bytes()].concat());
    }
    let count = (entries.len() as u16).to_le_bytes();
    let end = [&b"PK\x05\x06\0\0\0\0"[..], &count, &count, &(list.len() as u32).to_le_bytes(), &(files.len() as u32).to_le_bytes(), &[0; 2]];
    [files, list, end.concat()].concat()
}

/// A FreeCAD part written by hand: the cylinder of radius 5 mm about z from z = 0 up to the plane
/// z = 10 + x, so 5√2 by 5 mm in the ellipse at its top. That ellipse is trimmed to a whole turn
/// from the angle `start`, where the cylinder's seam and vertices are; the solid stands `up` mm
/// higher by a placement of its own in the shape.
fn slanted_cylinder(start: f64, up: f64) -> Vec<u8> {
    slanted_cylinder_in(CUT_DOCUMENT, start, up)
}

/// [`slanted_cylinder`] as the shape of the object "Cut" in `document`.
fn slanted_cylinder_in(document: &str, start: f64, up: f64) -> Vec<u8> {
    use std::f64::consts::{FRAC_1_SQRT_2 as S, SQRT_2, TAU};
    let (n, c) = cad_geom::det::sin_cos(start);
    let (x, y, height, turned) = (5.0 * c, 5.0 * n, 10.0 + 5.0 * c, start + TAU);
    let round = format!("2 0 0 0 0 0 1 {c:?} {n:?} 0 {:?} {c:?} 0 5", -n);
    let slant = format!("{:?} 0 {S:?} {S:?} 0 {S:?} 0 1 0", -S);
    let vertex = |z: f64| format!("Ve\n1e-07\n{x:?} {y:?} {z:?}\n0 0\n\n0101101\n*");
    let edge = |curve: u8, from: f64, to: f64, ends: &str| format!("Ed\n 1e-07 1 1 0\n1  {curve} 0 {from:?} {to:?}\n0\n\n0101000\n{ends} *");
    let wire = |edges: &str| format!("Wi\n\n0101100\n{edges} *");
    let face = |surface: u8, flags: &str, wire: &str| format!("Fa\n0  1e-07 {surface} 0\n\n{flags}\n{wire} *");
    // Each shape names those before it by their place from the end of the list, 14 to 1.
    let shapes = [
        vertex(0.0),
        vertex(height),
        edge(1, 0.0, TAU, "+14 0 -14 0"),
        edge(2, start, turned, "+13 0 -13 0"),
        edge(3, 0.0, height, "+14 0 -13 0"),
        wire("+12 0"),
        wire("+11 0"),
        wire("+12 0 +10 0 -11 0 -10 0"),
        face(1, "0111000", "+9 0"),
        face(2, "0111000", "+8 0"),
        face(3, "0101000", "+7 0"),
        "Sh\n\n0101100\n-6 0 +5 0 +4 0 *".to_string(),
        "So\n\n0100000\n+3 0 *".to_string(),
        "Co\n\n1100000\n+2 1 *".to_string(),
    ];
    let curves = [round.clone(), format!("8 {start:?} {turned:?}\n3 0 0 10 {slant} {:?} 5", 5.0 * SQRT_2), format!("1 {x:?} {y:?} 0 0 0 1")];
    let surfaces = ["1 0 0 0 0 0 1 1 0 0 0 1 0".to_string(), format!("1 0 0 10 {slant}"), round];
    freecad_part_in(document, &format!("Locations 1\n1\n1 0 0 0\n0 1 0 0\n0 0 1 {up:?}"), &curves, &surfaces, &shapes)
}

/// The document of a FreeCAD part with one object, "Cut", and its stored shape.
const CUT_DOCUMENT: &str = r#"<?xml version='1.0' encoding='utf-8'?>
<Document SchemaVersion="4" ProgramVersion="0.21" FileVersion="1">
 <Properties Count="0"></Properties>
 <Objects Count="1"><Object type="Part::Feature" name="Cut" id="1"/></Objects>
 <ObjectData Count="1"><Object name="Cut"><Properties Count="2">
  <Property name="Label" type="App::PropertyString"><String value="Cut"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="PartShape.brp"/></Property>
 </Properties></Object></ObjectData>
</Document>"#;

/// A FreeCAD part of one stored shape, the last of `shapes`, on `curves` and `surfaces`.
fn freecad_part(locations: &str, curves: &[String], surfaces: &[String], shapes: &[String]) -> Vec<u8> {
    freecad_part_in(CUT_DOCUMENT, locations, curves, surfaces, shapes)
}

/// [`freecad_part`] with `document` as its `Document.xml`.
fn freecad_part_in(document: &str, locations: &str, curves: &[String], surfaces: &[String], shapes: &[String]) -> Vec<u8> {
    let brep = [
        format!("\nCASCADE Topology V1, (c) Matra-Datavision\n{locations}\nCurve2ds 0\nCurves {}\n{}", curves.len(), curves.join("\n")),
        format!("Polygon3D 0\nPolygonOnTriangulations 0\nSurfaces {}\n{}", surfaces.len(), surfaces.join("\n")),
        format!("Triangulations 0\n\nTShapes {}\n{}\n\n+1 0 \n", shapes.len(), shapes.join("\n")),
    ]
    .join("\n");
    stored_zip(&[("Document.xml", document), ("PartShape.brp", &brep)])
}

/// The part of [`slanted_cylinder`] with its side in two faces that meet at the angles `from` and
/// `to`, so the ellipse at its top is in two edges, each on a part of it trimmed to run from one
/// angle to the other. `up` places the solid that far up; `None` gives it no placement.
fn split_slanted_cylinder(from: f64, to: f64, up: Option<f64>) -> Vec<u8> {
    use std::f64::consts::{FRAC_1_SQRT_2 as S, SQRT_2, TAU};
    let slant = format!("{:?} 0 {S:?} {S:?} 0 {S:?} 0 1 0", -S);
    let round = "2 0 0 0 0 0 1 1 0 0 0 1 0 5".to_string();
    let arcs = [[from, to], [to, from + TAU]];
    let at = [from, to].map(|t| {
        let (n, c) = cad_geom::det::sin_cos(t);
        [5.0 * c, 5.0 * n, 10.0 + 5.0 * c]
    });
    let arc = |[a, b]: [f64; 2]| format!("8 {a:?} {b:?}\n3 0 0 10 {slant} {:?} 5", 5.0 * SQRT_2);
    let rise = |[x, y, _]: [f64; 3]| format!("1 {x:?} {y:?} 0 0 0 1");
    let curves = [round.clone(), arc(arcs[0]), arc(arcs[1]), rise(at[0]), rise(at[1])];
    let surfaces = ["1 0 0 0 0 0 1 1 0 0 0 1 0".to_string(), format!("1 0 0 10 {slant}"), round];
    let count = if up.is_some() { 21 } else { 20 };
    // The shapes used, each with its side, by their places in the list from 0: a shape names
    // another by its place from the end.
    let uses = |of: &[(char, usize)]| of.iter().map(|(side, i)| format!("{side}{} 0 ", count - i)).collect::<String>() + "*";
    let vertex = |[x, y, _]: [f64; 3], z: f64| format!("Ve\n1e-07\n{x:?} {y:?} {z:?}\n0 0\n\n0101101\n*");
    let edge = |curve: u8, [a, b]: [f64; 2], start, end| {
        format!("Ed\n 1e-07 1 1 0\n1  {curve} 0 {a:?} {b:?}\n0\n\n0101000\n{}", uses(&[('+', start), ('-', end)]))
    };
    let wire = |of: &[(char, usize)]| format!("Wi\n\n0101100\n{}", uses(of));
    let face = |surface: u8, wire| format!("Fa\n0  1e-07 {surface} 0\n\n0101000\n{}", uses(&[('+', wire)]));
    let mut shapes = vec![
        // 0 to 3: the vertices at `from` and `to`, below and above.
        vertex(at[0], 0.0),
        vertex(at[1], 0.0),
        vertex(at[0], at[0][2]),
        vertex(at[1], at[1][2]),
        // 4 to 9: the two arcs below, the two above, the rises at `from` and `to`.
        edge(1, arcs[0], 0, 1),
        edge(1, arcs[1], 1, 0),
        edge(2, arcs[0], 2, 3),
        edge(3, arcs[1], 3, 2),
        edge(4, [0.0, at[0][2]], 0, 2),
        edge(5, [0.0, at[1][2]], 1, 3),
        // 10 to 17: the wires of the bottom, the top and the two sides, then their faces.
        wire(&[('+', 4), ('+', 5)]),
        wire(&[('+', 6), ('+', 7)]),
        wire(&[('+', 4), ('+', 9), ('-', 6), ('-', 8)]),
        wire(&[('+', 5), ('+', 8), ('-', 7), ('-', 9)]),
        face(1, 10),
        face(2, 11),
        face(3, 12),
        face(3, 13),
        format!("Sh\n\n0101100\n{}", uses(&[('-', 14), ('+', 15), ('+', 16), ('+', 17)])),
        format!("So\n\n0100000\n{}", uses(&[('+', 18)])),
    ];
    let Some(up) = up else { return freecad_part("Locations 0", &curves, &surfaces, &shapes) };
    shapes.push("Co\n\n1100000\n+2 1 *".to_string());
    freecad_part(&format!("Locations 1\n1\n1 0 0 0\n0 1 0 0\n0 0 1 {up:?}"), &curves, &surfaces, &shapes)
}

/// A solid with an edge on an ellipse trimmed to start anywhere comes in whole by both routes
/// (#43878): three faces and 250π mm³ (the plane at its top is 10 mm up on average), from z = 0 to
/// 15, moved up with the solid's own placement. The trims start on the ellipse's axes, one ulp
/// off them (where cadmpeg no longer states the ellipse as one) and between them.
#[test]
fn a_freecad_solid_with_a_trimmed_ellipse_edge_is_whole() {
    use std::f64::consts::PI;
    for start in [0.0, PI, PI.next_up(), 0.5, PI / 2.0, 2.5] {
        for up in [0.0, 20.0] {
            let what = format!("trimmed from {start:?}, {up} mm up");
            let file = slanted_cylinder(start, up);
            assert_slanted_cylinder(&file, 3, up, &what);
        }
    }
}

/// `file`, the slanted cylinder `up` mm up, comes in as one closed solid by both routes: `faces`
/// faces and 250π mm³ (the plane at its top is 10 mm up on average), from z = `up` to 15 above it.
fn assert_slanted_cylinder(file: &[u8], faces: usize, up: f64, what: &str) {
    use std::f64::consts::PI;
    let (step, losses) = staged::restate_as_step("cut.FCStd", file, DEFAULT_MAX_BYTES).unwrap_or_else(|e| panic!("{what}: {e:?}"));
    let (records, warnings) = by_records(&neutral(file, "cut.FCStd"));
    let routes = [("STEP", solidcraft_kernel::step_import(&step).map_err(|e| e.to_string()), losses), ("records", records, warnings)];
    for (route, imported, notes) in routes {
        let bodies = built(&imported.unwrap_or_else(|e| panic!("{what}, {route}: {e} {notes:?}")));
        let [(true, count, volume, bbox)] = bodies.as_slice() else { panic!("{what}, {route}: {bodies:?} {notes:?}") };
        assert_eq!(*count, faces, "{what}, {route}: {notes:?}");
        assert!((volume - 250.0 * PI).abs() < 1e-6 * 250.0 * PI, "{what}, {route}: {volume}");
        assert!((bbox[2] - up).abs() < 1e-6 && (bbox[5] - up - 15.0).abs() < 1e-3, "{what}, {route}: {bbox:?}");
        assert!(!notes.iter().any(|n| n.contains("unsupported") || n.contains("ellipse")), "{what}, {route}: {notes:?}");
    }
}

/// So does one whose ellipse is in two edges, each a part of a turn, placed or not. cadmpeg takes
/// an edge of less than a turn on an ellipse only when it starts within the first turn from the
/// major axis, and refuses the file otherwise. The first arcs start in each quarter turn, and on
/// each axis, where rounding may put the start a little before it.
#[test]
fn a_freecad_solid_with_part_of_an_ellipse_for_an_edge_is_whole() {
    use std::f64::consts::{FRAC_PI_2, PI};
    for [from, to] in [[0.5, 2.0], [2.0, 3.5], [4.0, 5.0], [5.0, 6.5], [0.0, 1.0], [FRAC_PI_2, PI], [PI.next_up(), 4.0], [3.0 * FRAC_PI_2, 6.0]] {
        for up in [None, Some(0.0), Some(20.0)] {
            let file = split_slanted_cylinder(from, to, up);
            assert_slanted_cylinder(&file, 4, up.unwrap_or(0.0), &format!("in two at {from:?} and {to:?}, placed {up:?}"));
        }
    }
}

/// A box in a hand-written FreeCAD file: its size (mm) along x, y and z, and where its least corner is.
type PlacedBox = ([f64; 3], [f64; 3]);

/// An object of a hand-written FreeCAD file: its name and type, the objects in its `Group`,
/// whether FreeCAD shows it, and the boxes its shape holds.
type StoredObject<'a> = (&'a str, &'a str, &'a [&'a str], bool, &'a [PlacedBox]);

/// `boxes` as the shape text FreeCAD stores: each a solid at the origin with a placement of its
/// own, one alone or all in a compound (`together`), as a storey keeps its members' shapes.
fn stored_boxes(boxes: &[PlacedBox], together: bool) -> String {
    let count = 34 * boxes.len() + usize::from(together);
    // The shapes used, each with its side, by their places in the list from 0: a shape names
    // another by its place from the end.
    let uses = |of: &[(char, usize)]| of.iter().map(|(side, i)| format!("{side}{} 0 ", count - i)).collect::<String>() + "*";
    let along = |axis: usize| ["1 0 0", "0 1 0", "0 0 1"][axis % 3];
    let (mut locations, mut curves, mut surfaces, mut shapes) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (n, (size, at)) in boxes.iter().enumerate() {
        locations.push(format!("1\n1 0 0 {:?}\n0 1 0 {:?}\n0 0 1 {:?}", at[0], at[1], at[2]));
        // The box's 8 corners, 12 edges (4 along each axis), 6 wires, 6 faces, shell and solid.
        let (corner, edge, wire, face, shell) = (34 * n, 34 * n + 8, 34 * n + 20, 34 * n + 26, 34 * n + 32);
        let point = |i: usize| std::array::from_fn::<f64, 3, _>(|axis| if (i >> axis) & 1 == 1 { size[axis] } else { 0.0 });
        for i in 0..8 {
            let [x, y, z] = point(i);
            shapes.push(format!("Ve\n1e-07\n{x:?} {y:?} {z:?}\n0 0\n\n0101101\n*"));
        }
        for (axis, length) in size.iter().enumerate() {
            for i in 0..4 {
                let from = ((i & 1) << ((axis + 1) % 3)) | ((i >> 1) << ((axis + 2) % 3));
                let [x, y, z] = point(from);
                curves.push(format!("1 {x:?} {y:?} {z:?} {}", along(axis)));
                let ends = uses(&[('+', corner + from), ('-', corner + (from | (1 << axis)))]);
                shapes.push(format!("Ed\n 1e-07 1 1 0\n1  {} 0 0 {length:?}\n0\n\n0101000\n{ends}", curves.len()));
            }
        }
        // The two faces across each axis, their wires turning about it.
        let sides = (0..3).flat_map(|axis| [(axis, 0), (axis, 1)]);
        for (axis, side) in sides.clone() {
            let (u, v) = (edge + (axis + 1) % 3 * 4, edge + (axis + 2) % 3 * 4);
            shapes.push(format!("Wi\n\n0101100\n{}", uses(&[('+', u + 2 * side), ('+', v + side + 2), ('-', u + 1 + 2 * side), ('-', v + side)])));
        }
        for (i, (axis, side)) in sides.enumerate() {
            let [x, y, z] = point(side << axis);
            surfaces.push(format!("1 {x:?} {y:?} {z:?} {} {} {}", along(axis), along(axis + 1), along(axis + 2)));
            shapes.push(format!("Fa\n0  1e-07 {} 0\n\n0101000\n{}", surfaces.len(), uses(&[('+', wire + i)])));
        }
        let faces: Vec<(char, usize)> = (0..6).map(|i| (if i % 2 == 0 { '-' } else { '+' }, face + i)).collect();
        shapes.push(format!("Sh\n\n0101100\n{}", uses(&faces)));
        shapes.push(format!("So\n\n0100000\n{}", uses(&[('+', shell)])));
    }
    if together {
        let solids: String = (0..boxes.len()).map(|n| format!("+{} {} ", count - (34 * n + 33), n + 1)).collect();
        shapes.push(format!("Co\n\n1100000\n{solids}*"));
    }
    [
        format!("\nCASCADE Topology V1, (c) Matra-Datavision\nLocations {}\n{}", locations.len(), locations.join("\n")),
        format!("Curve2ds 0\nCurves {}\n{}\nPolygon3D 0\nPolygonOnTriangulations 0", curves.len(), curves.join("\n")),
        format!("Surfaces {}\n{}\nTriangulations 0\n", surfaces.len(), surfaces.join("\n")),
        format!("TShapes {count}\n{}\n\n+1 {} \n", shapes.join("\n"), usize::from(!together)),
    ]
    .join("\n")
}

/// A FreeCAD file of `objects`, saved with its window open, so it says which are shown.
fn freecad_file(objects: &[StoredObject<'_>]) -> Vec<u8> {
    let (mut list, mut data, mut views, mut shapes) = (String::new(), String::new(), String::new(), Vec::new());
    for (name, kind, holds, shown, boxes) in objects {
        list += &format!("<Object type=\"{kind}\" name=\"{name}\"/>");
        let links: String = holds.iter().map(|held| format!("<Link value=\"{held}\"/>")).collect();
        let mut properties = vec![format!(
            "<Property name=\"Group\" type=\"App::PropertyLinkList\"><LinkList count=\"{}\">{links}</LinkList></Property>",
            holds.len()
        )];
        if !boxes.is_empty() {
            let entry = format!("Shape{}.brp", shapes.len());
            properties.push(format!("<Property name=\"Shape\" type=\"Part::PropertyPartShape\"><Part file=\"{entry}\"/></Property>"));
            shapes.push((entry, stored_boxes(boxes, *kind == "App::GeometryPython")));
        }
        data += &format!("<Object name=\"{name}\"><Properties Count=\"{}\">{}</Properties></Object>", properties.len(), properties.concat());
        views += &format!(
            "<ViewProvider name=\"{name}\"><Properties Count=\"1\"><Property name=\"Visibility\" type=\"App::PropertyBool\"><Bool value=\"{shown}\"/></Property></Properties></ViewProvider>"
        );
    }
    let count = objects.len();
    let document = format!(
        "<Document SchemaVersion=\"4\" ProgramVersion=\"0.21\" FileVersion=\"1\"><Properties Count=\"0\"></Properties><Objects Count=\"{count}\">{list}</Objects><ObjectData Count=\"{count}\">{data}</ObjectData></Document>"
    );
    let gui =
        format!("<Document SchemaVersion=\"1\"><ViewProviderData Count=\"{count}\">{views}</ViewProviderData><Camera settings=\"\"/></Document>");
    let mut entries = vec![("Document.xml", document.as_str()), ("GuiDocument.xml", gui.as_str())];
    entries.extend(shapes.iter().map(|(name, text)| (name.as_str(), text.as_str())));
    stored_zip(&entries)
}

/// `file` comes in by both routes with the boxes `expected` shown and no other body, each whole.
fn assert_shown_boxes(file: &[u8], expected: &[PlacedBox], what: &str) {
    let (step, _) = staged::restate_as_step("house.FCStd", file, DEFAULT_MAX_BYTES).unwrap_or_else(|e| panic!("{what}: {e:?}"));
    let imported = import(file, Format::FreeCad, &ImportOptions::new("house.FCStd")).unwrap_or_else(|e| panic!("{what}: {e:?}"));
    let mut boxes: Vec<(f64, [f64; 6])> = expected
        .iter()
        .map(|(size, at)| (size.iter().product(), std::array::from_fn(|i| if i < 3 { at[i] } else { at[i - 3] + size[i - 3] })))
        .collect();
    boxes.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.partial_cmp(&b.1).unwrap()));
    let expected: Vec<(bool, usize, f64, [f64; 6])> = boxes.into_iter().map(|(volume, bbox)| (true, 6, volume, bbox)).collect();
    for (route, read) in [("STEP", solidcraft_kernel::step_import(&step)), ("records", solidcraft_kernel::records_import(&imported.records))] {
        let mut read = read.unwrap_or_else(|e| panic!("{what}, {route}: {e}"));
        read.bodies.retain(|b| !b.hidden);
        let shown = built(&read);
        assert!(same_bodies(&shown, &expected), "{what}, {route}: {shown:?}, not {expected:?}");
    }
}

const WALL: PlacedBox = ([40.0, 2.0, 25.0], [100.0, 0.0, 0.0]);
const SIDE: PlacedBox = ([2.0, 30.0, 25.0], [100.0, 2.0, 0.0]);

/// A FreeCAD storey keeps a shape of all its members' together, and a building one of its storeys',
/// both shown beside the members' own (#45427). Each wall comes in once, whether its storey holds
/// it or a plain group in the storey does, and what the user hid, a wall in a shown storey and a
/// whole storey, stays hidden.
#[test]
fn a_freecad_building_brings_each_wall_in_once() {
    const PARTITION: PlacedBox = ([20.0, 2.0, 25.0], [102.0, 15.0, 0.0]);
    const CRATE: PlacedBox = ([5.0, 5.0, 5.0], [110.0, 5.0, 25.0]);
    const SHED: PlacedBox = ([10.0, 10.0, 10.0], [200.0, 0.0, 0.0]);
    let file = freecad_file(&[
        ("Wall", "Part::FeaturePython", &[], true, &[WALL]),
        ("Side", "Part::FeaturePython", &[], true, &[SIDE]),
        ("Partition", "Part::FeaturePython", &[], false, &[PARTITION]),
        ("Crate", "Part::FeaturePython", &[], false, &[CRATE]),
        ("Shed", "Part::FeaturePython", &[], true, &[SHED]),
        ("Sides", "App::DocumentObjectGroup", &["Side"], true, &[]),
        ("Floor", "App::GeometryPython", &["Wall", "Sides", "Partition"], true, &[WALL, SIDE, PARTITION]),
        ("Attic", "App::GeometryPython", &["Crate"], false, &[CRATE]),
        ("House", "App::GeometryPython", &["Floor", "Attic"], true, &[WALL, SIDE, PARTITION, CRATE]),
    ]);
    assert_shown_boxes(&file, &[WALL, SIDE, SHED], "a building");
}

/// A solid of a storey's shape that no member has comes in, once, and only that one: where the
/// members are not in the file (its building's shape repeats the storey's then), where a wall moved
/// or grew since the storey was brought up to date, and where a member stores no shape itself, as
/// an array of beams does in FreeCAD's own BIM example.
#[test]
fn a_freecad_storey_keeps_the_solids_only_it_has() {
    let part = "Part::FeaturePython";
    let storey = "App::GeometryPython";
    let alone = freecad_file(&[("Floor", storey, &[], true, &[WALL, SIDE]), ("House", storey, &["Floor"], true, &[WALL, SIDE])]);
    assert_shown_boxes(&alone, &[WALL, SIDE], "a storey without its members");
    let (size, at) = WALL;
    let moved = (size, [at[0], at[1] + 0.001, at[2]]);
    let grown = ([size[0], size[1], size[2] + 0.001], at);
    for (before, what) in [(moved, "a wall moved"), (grown, "a wall grown")] {
        // The storey's shape is of before the change; the building's is of the wall as it is.
        let file = freecad_file(&[
            ("Wall", part, &[], true, &[WALL]),
            ("Side", part, &[], true, &[SIDE]),
            ("Floor", storey, &["Wall", "Side"], true, &[before, SIDE]),
            ("House", storey, &["Floor"], true, &[WALL, SIDE]),
        ]);
        assert_shown_boxes(&file, &[WALL, SIDE, before], what);
    }
    const BEAM: PlacedBox = ([2.0, 2.0, 40.0], [150.0, 0.0, 0.0]);
    let array = freecad_file(&[
        ("Wall", part, &[], true, &[WALL]),
        ("Side", part, &[], false, &[SIDE]),
        ("Beams", part, &[], true, &[]),
        ("Roof", storey, &["Wall", "Side", "Beams"], true, &[WALL, BEAM, SIDE]),
        ("House", storey, &["Roof"], true, &[WALL, BEAM, SIDE]),
    ]);
    assert_shown_boxes(&array, &[WALL, BEAM], "beams only the storey has, beside a hidden wall");
}

/// A member is found by its name whatever letters that has, and storeys that hold each other, as in
/// a damaged file, are not taken for copies of each other, which would leave nothing.
#[test]
fn a_freecad_storeys_members_are_found_by_name() {
    let named = freecad_file(&[("Mür", "Part::FeaturePython", &[], true, &[WALL]), ("Étage", "App::GeometryPython", &["Mür"], true, &[WALL])]);
    assert_shown_boxes(&named, &[WALL], "names outside ASCII");
    let circle = freecad_file(&[("A", "App::GeometryPython", &["B"], true, &[WALL]), ("B", "App::GeometryPython", &["A"], true, &[WALL])]);
    assert_shown_boxes(&circle, &[WALL, WALL], "two storeys that hold each other");
}

/// The parts compared between the two routes: every FreeCAD and Rhino fixture, and every
/// step-conformance part decoded by cadmpeg's STEP decoder (as the cadmpeg STEP reader reads it),
/// and the import kernel cases whose surfaces the records once read differently
/// ([`KERNEL_CASES`]).
fn compared_parts() -> Vec<(String, Vec<u8>)> {
    let mut parts: Vec<(String, Vec<u8>)> = [
        ("block.FCStd", BLOCK_FCSTD),
        ("block.3dm", BLOCK_3DM),
        ("bracket.FCStd", BRACKET_FCSTD),
        ("knob.FCStd", KNOB_FCSTD),
        ("plate.FCStd", PLATE_FCSTD),
    ]
    .into_iter()
    .map(|(n, b)| (n.to_string(), b.to_vec()))
    .collect();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance");
    let mut steps: Vec<_> =
        std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "step")).collect();
    steps.sort();
    assert!(steps.len() >= 17, "{} step-conformance parts", steps.len());
    parts.extend(steps.iter().map(|p| (p.file_name().unwrap().to_string_lossy().to_string(), std::fs::read(p).unwrap())));
    let cases = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/kernel-cases/import");
    parts.extend(KERNEL_CASES.iter().map(|c| (format!("{c}.step"), std::fs::read(cases.join(c).join("input.step")).unwrap())));
    parts
}

/// Import kernel cases on surfaces whose record form depends on the face, which the records route
/// once refused: a SURFACE_OF_LINEAR_EXTRUSION of an ellipse across the ellipse's parameter origin
/// (cadmpeg reads it as a procedural surface with no solved form), and a cone of nearly a right
/// angle that is a plane.
const KERNEL_CASES: [&str; 2] = ["3208-extruded-ellipse-face-over-parameter-seam", "4006-plane-written-as-cone-of-nearly-right-angle"];

/// Reading the neutral model into records builds the bodies the STEP route built (cadmpeg's
/// STEP writer, then our STEP reader): the same bodies, each as whole, with as many faces, the
/// same volume and the same box, for every part in [`compared_parts`], an assembly's parts at
/// each of their placements.
#[test]
fn records_build_the_bodies_the_step_route_built() {
    let mut differ = Vec::new();
    for (name, bytes) in &compared_parts() {
        let ir = neutral(bytes, name);
        let (old, _) = by_step_text(&ir);
        let (new, warnings) = by_records(&ir);
        let old = built(&old.unwrap_or_else(|e| panic!("{name}: the STEP route: {e}")));
        let new = built(&new.unwrap_or_else(|e| panic!("{name}: the records: {e} {warnings:?}")));
        if !same_bodies(&old, &new) {
            differ.push(name.clone());
        }
    }
    assert!(differ.is_empty(), "parts whose bodies differ between the two routes: {differ:?}");
}

/// An assembly read through cadmpeg's STEP decoder has the product tree SolidCraft's own STEP
/// reader gives it: the same products nested the same way, each placed in its parent, with its
/// bodies, and each body under its products' names and its occurrence's. A part used twice is
/// two bodies, one at each placement.
#[test]
fn an_assembly_read_into_records_has_the_tree_our_step_reader_gives_it() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance");
    for (name, bodies) in [("cylinder_placed.step", 1), ("cylinder_twice.step", 2)] {
        let bytes = std::fs::read(dir.join(name)).unwrap();
        let ours = solidcraft_kernel::step_import(&String::from_utf8_lossy(&bytes)).unwrap();
        let (theirs, warnings) = by_records(&neutral(&bytes, name));
        let theirs = theirs.unwrap_or_else(|e| panic!("{name}: {e} {warnings:?}"));
        assert_eq!(theirs.bodies.len(), bodies, "{name}");
        assert_eq!(tree_of(&theirs), tree_of(&ours), "{name}");
        assert!(same_bodies(&built(&theirs), &built(&ours)), "{name}: the bodies differ from our reader's");
        // The same part placed twice is one part to the design, as with our reader.
        let parts = |imp: &solidcraft_kernel::StepImport| imp.bodies.iter().map(|b| b.source_item).collect::<std::collections::BTreeSet<_>>().len();
        assert_eq!(parts(&theirs), parts(&ours), "{name}: parts");
    }
}

/// An import's product tree, one line a node: its depth and name, its placement in its parent
/// (rounded to a micrometre), and each of its bodies' product path and occurrence.
fn tree_of(imp: &solidcraft_kernel::StepImport) -> Vec<String> {
    fn walk(nodes: &[solidcraft_kernel::StepNode], imp: &solidcraft_kernel::StepImport, depth: usize, out: &mut Vec<String>) {
        for n in nodes {
            let m: Vec<String> = n.transform.iter().flatten().map(|v| format!("{:.3}", v + 0.0)).collect();
            let bodies: Vec<String> = n
                .bodies
                .iter()
                .filter_map(|b| imp.bodies.get(*b))
                .map(|b| format!("{}|{}", b.path.join("/"), b.instance.clone().unwrap_or_default()))
                .collect();
            out.push(format!("{depth} {} [{}] {bodies:?}", n.name, m.join(" ")));
            walk(&n.children, imp, depth + 1, out);
        }
    }
    let mut out = Vec::new();
    walk(&imp.tree, imp, 0, &mut out);
    out
}

/// The import kernel cases read into records build what each case expects: one whole body, its
/// faces and volume as `expected.json` gives them.
#[test]
fn kernel_cases_read_into_records_build_their_expected_bodies() {
    let cases = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/kernel-cases/import");
    for c in KERNEL_CASES {
        let expected: serde_json::Value = serde_json::from_slice(&std::fs::read(cases.join(c).join("expected.json")).unwrap()).unwrap();
        let ir = neutral(&std::fs::read(cases.join(c).join("input.step")).unwrap(), &format!("{c}.step"));
        let (imp, warnings) = by_records(&ir);
        let bodies = built(&imp.unwrap_or_else(|e| panic!("{c}: {e} {warnings:?}")));
        assert_eq!(bodies.len(), 1, "{c}: {bodies:?} {warnings:?}");
        let (whole, faces, volume, _) = bodies[0];
        assert!(whole, "{c}: {warnings:?}");
        assert_eq!(faces as u64, expected["faces"].as_u64().unwrap(), "{c}");
        let want = expected["volume_mm3"].as_f64().unwrap();
        assert!((volume - want).abs() < 1e-3 * want, "{c}: {volume} vs {want}");
    }
}

/// What the STEP route does with what the records leave out, each with the reason. A body placed
/// by a mirror: cadmpeg 0.7.1's STEP writer writes the reflected placement, so that route places
/// it, while the records leave it out. An elliptical cone: cadmpeg 0.7.12's STEP writer writes it
/// exactly, as a rational B-spline surface (0.7.3's wrote a circular cone, its ratio dropped),
/// while the records leave out its face.
#[test]
fn what_the_records_leave_out_by_the_step_route() {
    // The 10 × 20 × 30 mm block, mirrored in x and moved 100 mm along it: it belongs at x 90..100.
    let mut ir = neutral(BLOCK_FCSTD, "block.FCStd");
    for b in &mut ir.geometry.bodies {
        b.transform = Some(cadmpeg_ir::transform::Transform::affine([[-1.0, 0.0, 0.0, 100.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]).unwrap());
    }
    let (old, _) = by_step_text(&ir);
    let old = built(&old.unwrap());
    let [(true, 6, volume, bbox)] = old.as_slice() else { panic!("one whole block: {old:?}") };
    assert!((volume - 6000.0).abs() < 1e-6, "{old:?}");
    for (got, want) in bbox.iter().zip([90.0, 0.0, 0.0, 100.0, 20.0, 30.0]) {
        assert!((got - want).abs() < 1e-6, "the STEP route places the mirrored block: {old:?}");
    }
    let (new, warnings) = by_records(&ir);
    assert!(new.is_ok_and(|imp| imp.bodies.is_empty()), "{warnings:?}");
    assert!(warnings.iter().any(|w| w.contains("not imported: its placement:")), "{warnings:?}");

    // The knob's chamfer, a cone, made elliptical (the ratio of its minor to its major radius halved).
    let ir = neutral(KNOB_FCSTD, "knob.FCStd");
    let round = built(&by_step_text(&ir).0.unwrap());
    let mut json = serde_json::to_value(&ir).unwrap();
    fn halve_ratio(v: &mut serde_json::Value) -> usize {
        match v {
            serde_json::Value::Object(m) if m.contains_key("half_angle") && m.contains_key("ratio") => {
                m.insert("ratio".into(), 0.5.into());
                1
            }
            serde_json::Value::Object(m) => m.values_mut().map(halve_ratio).sum(),
            serde_json::Value::Array(a) => a.iter_mut().map(halve_ratio).sum(),
            _ => 0,
        }
    }
    assert!(halve_ratio(&mut json) > 0, "a cone in the model");
    let ir: cadmpeg_ir::document::CadIr = serde_json::from_value(json).unwrap();
    let (old, _) = by_step_text(&ir);
    // Its edges are still the round cone's circles, which the elliptical cone does not hold: the
    // body is not whole. Read as the round knob, as before cadmpeg 0.7.12, it was.
    let old = built(&old.unwrap());
    assert!(round.iter().all(|b| b.0) && old.iter().all(|b| !b.0), "the elliptical cone is not read as the round one: {old:?} vs {round:?}");
    let (_, warnings) = by_records(&ir);
    assert!(warnings.iter().any(|w| w.contains("an elliptical cone")), "{warnings:?}");
}

/// A component whose placement mirrors is left out with the reason, and the part's other
/// placement still comes in.
#[test]
fn a_mirrored_component_is_left_out_with_why() {
    let bytes = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance/cylinder_twice.step")).unwrap();
    let mut ir = neutral(&bytes, "cylinder_twice.step");
    let mirror = cadmpeg_ir::transform::Transform::affine([[-1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]).unwrap();
    // The assembly is the file's root: its two placements of the part are its occurrences.
    let leaf = ir.model.occurrences.first_mut().unwrap();
    leaf.transform = Some(mirror);
    let records = records::traced_records(&ir, "mirrored", "test", true, false).0;
    assert_eq!(records.bodies.len(), 1, "{:?}", records.warnings);
    assert!(records.warnings.iter().any(|w| w.contains("mirrors")), "{:?}", records.warnings);
}

/// A part whose every placement is left out (each mirrored, or the assembly that holds them)
/// does not come in at all, rather than where its file defines it, which the warning would deny.
/// The file's assembly is its root, placed nowhere, so the assembly is placed in another (as a
/// subassembly is) to mirror it.
#[test]
fn a_part_whose_every_placement_is_left_out_does_not_come_in() {
    use cadmpeg_ir::products::{ExternalDocument, Occurrence, ProductDefinition};
    let bytes = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance/cylinder_twice.step")).unwrap();
    let mirror = cadmpeg_ir::transform::Transform::affine([[-1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]).unwrap();
    // The assembly placed, mirrored, in a new root: what was the root is stored in it.
    let nested = |ir: &mut cadmpeg_ir::document::CadIr| {
        let old = ir.model.product_definitions.iter_mut().find(|d| d.is_root()).unwrap();
        old.storage = cadmpeg_ir::products::Storage::Embedded;
        let placed =
            Occurrence::new(cadmpeg_ir::ids::OccurrenceId::try_from("test:top:occurrence#0".to_string()).unwrap(), old.id.clone(), Some(mirror));
        let mut top = ProductDefinition::root(
            cadmpeg_ir::ids::ProductDefinitionId::try_from("test:top:product#0".to_string()).unwrap(),
            ExternalDocument::default(),
        );
        top.occurrences.push(placed.id.clone());
        ir.model.occurrences.push(placed);
        ir.model.product_definitions.push(top);
    };
    let leaves = |o: &Occurrence| o.id.as_str() != "test:top:occurrence#0";
    for (which, mirrored) in [("every placement", true), ("the assembly", false)] {
        let mut ir = neutral(&bytes, "cylinder_twice.step");
        if mirrored {
            for o in ir.model.occurrences.iter_mut().filter(|o| leaves(o)) {
                o.transform = Some(mirror);
            }
        } else {
            nested(&mut ir);
        }
        let (imp, warnings) = by_records(&ir);
        let imp = imp.unwrap();
        assert!(imp.bodies.is_empty(), "{which} mirrored: {} bodies", imp.bodies.len());
        assert!(warnings.iter().any(|w| w.contains("mirrors")), "{which} mirrored: {warnings:?}");
    }
}

/// Occurrences that contain each other end the walk with a warning, never a hang or a panic.
#[test]
fn occurrences_in_a_cycle_end_with_a_warning() {
    let bytes = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance/cylinder_twice.step")).unwrap();
    let mut ir = neutral(&bytes, "cylinder_twice.step");
    let placed: Vec<_> = ir.model.occurrences.iter().map(|o| (o.id.clone(), o.prototype.clone())).collect();
    // Each occurrence's part places the next: a cycle with no root, and one with the root kept.
    for d in &mut ir.model.product_definitions {
        d.occurrences.clear();
    }
    for (k, (_, part)) in placed.iter().enumerate() {
        let next = placed[(k + 1) % placed.len()].0.clone();
        if let Some(d) = ir.model.product_definitions.iter_mut().find(|d| d.id == *part) {
            d.occurrences.push(next);
        }
    }
    let records = records::traced_records(&ir, "cycle", "test", true, false).0;
    assert!(solidcraft_kernel::records_import(&records).is_ok());
    if let Some(root) = ir.model.product_definitions.iter_mut().find(|d| d.is_root()) {
        root.occurrences.push(placed[0].0.clone());
    }
    let records = records::traced_records(&ir, "cycle", "test", true, false).0;
    assert!(solidcraft_kernel::records_import(&records).is_ok(), "{:?}", records.warnings);
}

/// The washer with a named colour on the solid, a see-through named colour on one face, and a
/// pre-defined colour (`red`) on another: the see-through one's
/// transparency in a SURFACE_STYLE_RENDERING_WITH_PROPERTIES, as the CAx-IF recommended practice
/// for colours writes it.
fn coloured_washer() -> String {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance");
    let text = std::fs::read_to_string(dir.join("washer.step")).unwrap();
    let style = |id: u64, item: &str, colour: &str, extra: &str| {
        let n = |k: u64| id + k;
        format!(
            "#{}=STYLED_ITEM('',(#{}),{item});\n#{}=PRESENTATION_STYLE_ASSIGNMENT((#{}));\n#{}=SURFACE_STYLE_USAGE(.BOTH.,#{});\n#{}=SURFACE_SIDE_STYLE('',(#{}{extra}));\n#{}=SURFACE_STYLE_FILL_AREA(#{});\n#{}=FILL_AREA_STYLE('',(#{}));\n#{}=FILL_AREA_STYLE_COLOUR('',#{});\n#{}={colour};\n",
            n(0),
            n(1),
            n(1),
            n(2),
            n(2),
            n(3),
            n(3),
            n(4),
            n(4),
            n(5),
            n(5),
            n(6),
            n(6),
            n(7),
            n(7)
        )
    };
    let styles = style(200, "#99", "COLOUR_RGB('Body grey',0.5,0.5,0.5)", "")
        + &style(220, "#73", "COLOUR_RGB('Accent',0.,0.,1.)", ",#240")
        + &style(250, "#85", "DRAUGHTING_PRE_DEFINED_COLOUR('red')", "")
        + "#240=SURFACE_STYLE_RENDERING_WITH_PROPERTIES(.NORMAL_SHADING.,#227,(#242));\n#242=SURFACE_STYLE_TRANSPARENT(0.25);\n#241=MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION('',(#200,#220,#250),#5);\n";
    let at = text.rfind("ENDSEC;").unwrap();
    format!("{}{styles}{}", &text[..at], &text[at..])
}

/// A STEP file's colours read through cadmpeg come in as SolidCraft's reader brings them in: the
/// body's colour and its name, and each face's own colour, opacity and name, a pre-defined
/// colour's name being its own.
#[test]
fn colours_read_into_records_are_the_ones_our_step_reader_reads() {
    let text = coloured_washer();
    let ours = solidcraft_kernel::step_import(&text).unwrap();
    let (theirs, warnings) = by_records(&neutral(text.as_bytes(), "washer.step"));
    let theirs = theirs.unwrap_or_else(|e| panic!("{e} {warnings:?}"));
    let look = |imp: &solidcraft_kernel::StepImport| {
        let b = &imp.bodies[0].body;
        let p = b.paint().cloned().unwrap_or(solidcraft_kernel::Paint { opacity: 1.0, faces: Vec::new(), name: None, layer: None });
        let mut faces: Vec<String> = p.faces.iter().map(|f| format!("{:?} {:.3} {:?}", f.color, f.opacity, f.name)).collect();
        faces.sort();
        (b.color(), p.name, format!("{:.3}", p.opacity), faces)
    };
    let (o, t) = (look(&ours), look(&theirs));
    assert_eq!(o.0, Some([0.5, 0.5, 0.5]), "our reader: {o:?}");
    assert_eq!(o.3.len(), 2, "our reader: {o:?}");
    assert_eq!(t, o);
}

/// A part whose body was not imported (its conversion refused) is not compared with the figures
/// its file states, as if what did import were the whole part: the warning says it was not checked.
#[test]
fn a_part_whose_body_was_not_imported_is_said_not_checked() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance");
    let ours = solidcraft_kernel::step_import(&std::fs::read_to_string(dir.join("washer.step")).unwrap()).unwrap();
    let m = solidcraft_kernel::measure(&ours.bodies[0].body).unwrap();
    let text = washer_stating(m.volume, [m.centroid.x, m.centroid.y, m.centroid.z]);
    let mut ir = neutral(text.as_bytes(), "washer.step");
    assert!(!ir.model.declared_measures.is_empty());
    // Every region refused: a coedge missing from each.
    ir.geometry.coedges.clear();
    let (records, origins, _) = records::traced_records(&ir, "washer", "", true, false);
    assert!(records.bodies.is_empty(), "{:?}", records.warnings);
    let imp = solidcraft_kernel::records_import(&records).unwrap();
    let notes = validation::check(&ir, &records, &origins, &imp);
    assert!(!notes.is_empty() && notes.iter().all(|n| n.contains("was not checked")), "{notes:?}");
}

/// A part of two bodies, one imported and one whose region the reader refused, is said not
/// checked against the figures its file states for both: the imported body alone measures what
/// the file states here, so a comparison without the other would pass, unsaid.
#[test]
fn a_part_with_one_body_imported_and_one_not_is_said_not_checked() {
    use cadmpeg_ir::declared_measures::DeclaredTarget;
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance");
    let ours = solidcraft_kernel::step_import(&std::fs::read_to_string(dir.join("washer.step")).unwrap()).unwrap();
    let m = solidcraft_kernel::measure(&ours.bodies[0].body).unwrap();
    let text = washer_stating(m.volume, [m.centroid.x, m.centroid.y, m.centroid.z]);
    let mut ir = neutral(text.as_bytes(), "washer.step");
    assert!(!ir.model.declared_measures.is_empty());
    // A second body of the part, on a region the model does not have: refused.
    let mut refused = ir.geometry.bodies[0].clone();
    refused.id = cadmpeg_ir::ids::BodyId::try_from("test:refused:body#0".to_string()).unwrap();
    ir.geometry.regions.push(cadmpeg_ir::topology::Region::new(
        cadmpeg_ir::ids::RegionId::try_from("test:refused:region#0".to_string()).unwrap(),
        refused.id.clone(),
        vec![cadmpeg_ir::ids::ShellId::try_from("test:refused:shell#0".to_string()).unwrap()],
    ));
    let model = &mut ir.model;
    for stated in &mut model.declared_measures {
        match &mut stated.target {
            DeclaredTarget::Definition { definition } => {
                if let Some(d) = model.product_definitions.iter_mut().find(|d| d.id == *definition) {
                    d.bodies.push(refused.id.clone());
                }
            }
            DeclaredTarget::Bodies { bodies } => bodies.push(refused.id.clone()),
            DeclaredTarget::State(_) | DeclaredTarget::Unresolved => {}
        }
    }
    ir.geometry.bodies.push(refused);
    let (records, origins, _) = records::traced_records(&ir, "washer", "", true, false);
    assert!(!records.bodies.is_empty(), "the washer itself comes in: {:?}", records.warnings);
    let imp = solidcraft_kernel::records_import(&records).unwrap();
    let notes = validation::check(&ir, &records, &origins, &imp);
    assert!(!notes.is_empty() && notes.iter().all(|n| n.contains("was not checked")), "{notes:?}");
}

/// A part whose solid could not be closed, come in as an open surface of the faces that read, is
/// said not checked against the volume and centre its file states, not left out of them unsaid.
#[test]
fn a_part_whose_solid_came_in_open_is_said_not_checked() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance");
    let ours = solidcraft_kernel::step_import(&std::fs::read_to_string(dir.join("washer.step")).unwrap()).unwrap();
    let m = solidcraft_kernel::measure(&ours.bodies[0].body).unwrap();
    // One face's plane moved 5 mm off its edges: the reader names that face, and the solid comes
    // in open.
    let text = washer_stating(m.volume, [m.centroid.x, m.centroid.y, m.centroid.z])
        .replace("#50=CARTESIAN_POINT('',(0.0,0.0,0.0));", "#50=CARTESIAN_POINT('',(0.0,0.0,-5.0));");
    let ir = neutral(text.as_bytes(), "washer.step");
    let (records, origins, _) = records::traced_records(&ir, "washer", "", true, false);
    assert!(records.bodies.iter().any(|b| b.sheet), "{:?}", records.warnings);
    let imp = solidcraft_kernel::records_import(&records).unwrap();
    let notes = validation::check(&ir, &records, &origins, &imp);
    assert!(!notes.is_empty() && notes.iter().all(|n| n.contains("came in as open surfaces")), "{notes:?}");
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

/// The cylinder placed twice (`cylinder_twice.step`) with its part given as the tetrahedron's
/// triangles instead of its B-rep: a body with no regions that a tessellation is of.
fn mesh_placed_twice() -> cadmpeg_ir::document::CadIr {
    let bytes = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance/cylinder_twice.step")).unwrap();
    let mut ir = neutral(&bytes, "cylinder_twice.step");
    let mut t = neutral(TETRAHEDRON_PART.as_bytes(), "tetrahedron.step").model.tessellations[0].clone();
    let body = ir.geometry.regions.first().unwrap().body.clone();
    ir.geometry.regions.retain(|r| r.body != body);
    t.of = cadmpeg_ir::tessellation::Meshed::Body { body, faces: Vec::new() };
    ir.model.tessellations.push(t);
    ir
}

/// A part given as triangles that an assembly places twice is one mesh placed again: the copy
/// holds no triangles of its own, and both placements come in as mesh bodies.
#[test]
fn a_mesh_part_placed_twice_keeps_its_triangles_once() {
    let (records, _, _) = records::traced_records(&mesh_placed_twice(), "twice", "", true, false);
    let shape: Vec<(bool, Option<usize>)> = records.bodies.iter().map(|b| (b.mesh.is_some(), b.copy_of)).collect();
    assert_eq!(shape, [(true, None), (false, Some(0))], "{:?}", records.warnings);
    let imp = solidcraft_kernel::records_import(&records).unwrap();
    assert_eq!(imp.bodies.len(), 2, "{:?}", imp.warnings);
    assert!(imp.bodies.iter().all(|b| b.body.is_mesh()));
}

/// A part given as triangles of a body comes in hidden when a hidden layer names the triangles
/// (the tessellation), as when it names the body; on no layer it comes in shown.
#[test]
fn triangles_on_a_hidden_layer_come_in_hidden() {
    for on_layer in [false, true] {
        let mut ir = mesh_placed_twice();
        if on_layer {
            let t = ir.model.tessellations.last().unwrap().id.to_string();
            let layer = serde_json::json!({"id": "test:hidden:layer#0", "name": "Hidden parts", "visible": false, "items": [{"entity": {"kind": "tessellation", "tessellation": t}}]});
            ir.model.presentation_layers.push(serde_json::from_value(layer).unwrap());
        }
        let (records, _, _) = records::traced_records(&ir, "twice", "", true, false);
        assert_eq!(records.bodies.len(), 2, "{:?}", records.warnings);
        assert!(records.bodies.iter().all(|b| b.hidden == on_layer), "on a hidden layer: {on_layer}");
    }
}

/// Names come in trimmed, as SolidCraft's STEP reader trims them: a product written with a
/// trailing space ("Guma NR 60ShA černá ", as a real assembly writes one) is the same product to
/// both readers.
#[test]
fn product_names_come_in_trimmed() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance");
    let text = std::fs::read_to_string(dir.join("cylinder_placed.step"))
        .unwrap()
        .replace("PRODUCT('cylinder_placed','cylinder_placed'", "PRODUCT(' cylinder_placed  ',' cylinder_placed  '");
    let ours = solidcraft_kernel::step_import(&text).unwrap();
    let (theirs, warnings) = by_records(&neutral(text.as_bytes(), "cylinder_placed.step"));
    let theirs = theirs.unwrap_or_else(|e| panic!("{e} {warnings:?}"));
    assert_eq!(tree_of(&theirs), tree_of(&ours));
    let tree = tree_of(&theirs);
    assert!(tree.get(1).is_some_and(|l| l.starts_with("1 cylinder_placed [") && l.contains("/cylinder_placed|")), "{tree:?}");
}

/// Labels that say nothing about a copy: SolidCraft's STEP reader passes over them, and the copy is
/// numbered after its part.
const SAYS_NOTHING: [&str; 8] = ["Body001", "Solid (2)", "42", "none", "(spare)", "Two-step processor housing", "Unnamed", "=>[0:1:1:9]"];

/// A FreeCAD file whose object "Cut" ([`slanted_cylinder`]) is placed by links: three single ones
/// (`Fuß` without a label), an array of three with its elements as objects (`Füße` relabelled, one
/// with a blank label), an array of two without, an array of one, a link in a group, an array in
/// that group and in a second one, and a link for each label of [`SAYS_NOTHING`] and "Bodywork".
fn linked_copies() -> Vec<u8> {
    let label = |text: &str| format!(r#"<Property name="Label" type="App::PropertyString"><String value="{text}"/></Property>"#);
    let list = |names: &[&str]| {
        let links: String = names.iter().map(|n| format!(r#"<Link value="{n}"/>"#)).collect();
        format!(r#"<Property name="ElementList" type="App::PropertyLinkList"><LinkList count="{}">{links}</LinkList></Property>"#, names.len())
    };
    let cut = || r#"<Property name="LinkedObject" type="App::PropertyXLink"><XLink file="" stamp="" name="Cut"/></Property>"#.to_string();
    let shape = r#"<Property name="Shape" type="Part::PropertyPartShape"><Part file="PartShape.brp"/></Property>"#.to_string();
    let unlisted = r#"<Property name="ShowElement" type="App::PropertyBool"><Bool value="false"/></Property>"#.to_string();
    let two = r#"<Property name="ElementCount" type="App::PropertyIntegerConstraint"><Integer value="2"/></Property>"#.to_string();
    let link = |name: &str, text: &str| ("App::Link", name.to_string(), vec![label(text), cut()]);
    let element = |name: &str, text: &str| ("App::LinkElement", name.to_string(), vec![label(text), cut()]);
    let mut objects = vec![
        ("Part::Feature", "Cut".to_string(), vec![label("Cut"), shape]),
        link("Link", "Left foot"),
        link("Link001", "Hülse Ø8 &amp; Co"),
        ("App::Link", "Fuß".to_string(), vec![cut()]),
        ("App::Link", "Row".to_string(), vec![label("Row of feet"), cut(), list(&["Row_i0", "Füße", "Row_i2"])]),
        element("Row_i0", "Row_i0"),
        element("Füße", "Spare"),
        element("Row_i2", " "),
        ("App::Link", "Flat".to_string(), vec![label("Pair"), cut(), unlisted, two]),
        ("App::Link", "One".to_string(), vec![label("Only one"), cut(), list(&["One_i0"])]),
        element("One_i0", "One_i0"),
        ("App::LinkGroup", "Group".to_string(), vec![label("Kit"), list(&["Link003", "Shared"])]),
        link("Link003", "In the kit"),
        ("App::LinkGroup", "Group001".to_string(), vec![label("Second kit"), list(&["Shared"])]),
        ("App::Link", "Shared".to_string(), vec![label("Shared"), cut(), list(&["Shared_i0", "Shared_i1"])]),
        element("Shared_i0", "Near"),
        element("Shared_i1", "Far"),
    ];
    objects.extend(SAYS_NOTHING.iter().chain(&["Bodywork"]).enumerate().map(|(i, text)| link(&format!("Word{i}"), text)));
    let count = objects.len();
    let listing: String =
        objects.iter().enumerate().map(|(i, (kind, name, _))| format!(r#"<Object type="{kind}" name="{name}" id="{}"/>"#, i + 1)).collect();
    let data: String = objects
        .iter()
        .map(|(_, name, p)| format!(r#"<Object name="{name}"><Properties Count="{}">{}</Properties></Object>"#, p.len(), p.concat()))
        .collect();
    let document = format!(
        r#"<?xml version='1.0' encoding='utf-8'?>
<Document SchemaVersion="4" ProgramVersion="0.21" FileVersion="1">
 <Properties Count="0"></Properties>
 <Objects Count="{count}">{listing}</Objects>
 <ObjectData Count="{count}">{data}</ObjectData>
</Document>"#
    );
    slanted_cylinder_in(&document, 0.0, 0.0)
}

/// Each linked copy in a FreeCAD file is named after its label, the name FreeCAD's tree shows, by
/// both routes: a relabelled link, one with letters outside ASCII, an array's elements (in each
/// group that lists it), a group and a link in it. An array of one gives its own label, an object
/// with no label its internal name, and a label that says nothing leaves the copy to be numbered
/// after its part. Nothing is named by cadmpeg's internal ids (#45433).
#[test]
fn freecad_copies_are_named_by_their_labels() {
    fn copies(nodes: &[solidcraft_kernel::StepNode], imp: &solidcraft_kernel::StepImport, out: &mut Vec<(String, Option<String>)>) {
        for n in nodes {
            out.push((n.name.clone(), n.occurrence.clone()));
            for b in n.bodies.iter().filter_map(|b| imp.bodies.get(*b)) {
                assert_eq!(b.instance, n.occurrence, "the body of {}", n.name);
            }
            copies(&n.children, imp, out);
        }
    }
    let file = linked_copies();
    let cuts = |names: &[&'static str]| names.iter().map(|n| ("Cut", Some(*n))).collect::<Vec<_>>();
    let mut want = cuts(&["Left foot", "Hülse Ø8 & Co", "Fuß", "Row_i0", "Spare", "Row of feet", "Pair", "Pair", "Only one"]);
    want.extend(SAYS_NOTHING.map(|_| ("Cut", None)));
    want.extend(cuts(&["Bodywork", "Cut"]));
    want.push(("Kit", Some("Kit")));
    want.extend(cuts(&["In the kit", "Near", "Far"]));
    want.push(("Second kit", Some("Second kit")));
    want.extend(cuts(&["Near", "Far"]));
    let want: Vec<(String, Option<String>)> = want.into_iter().map(|(part, copy)| (part.to_string(), copy.map(str::to_string))).collect();

    // By both routes the file is the one root, and the copies are under it.
    let (step, _) = staged::restate_as_step("copies.FCStd", &file, DEFAULT_MAX_BYTES).unwrap();
    assert!(!step.contains("fcstd:"), "{}", step.lines().filter(|l| l.contains("fcstd:")).collect::<Vec<_>>().join("\n"));
    let by_step = solidcraft_kernel::step_import(&step).unwrap();
    let [root] = by_step.tree.as_slice() else { panic!("{:?}", by_step.tree) };
    let mut named = Vec::new();
    copies(&root.children, &by_step, &mut named);
    assert_eq!(named, want, "the STEP route");

    let imported = import(&file, Format::FreeCad, &ImportOptions::new("copies.FCStd")).unwrap();
    let by_records = solidcraft_kernel::records_import(&imported.records).unwrap();
    let [root] = by_records.tree.as_slice() else { panic!("{:?}", by_records.tree) };
    let mut named = Vec::new();
    copies(&root.children, &by_records, &mut named);
    assert_eq!(named, want, "the records");
}

/// A product cadmpeg's STEP writer has no name for is named after the file, written as a STEP
/// string so quotes and letters such as `ü` come through.
#[test]
fn an_unnamed_product_is_named_after_the_file() {
    let step = "#1=PRODUCT('cadmpeg_model','cadmpeg_model','',(#2));".to_string();
    assert_eq!(
        staged::name_unnamed_products(step, "dir/Hülse Bob's.FCStd"),
        "#1=PRODUCT('H\\X2\\00FC\\X0\\lse Bob''s','H\\X2\\00FC\\X0\\lse Bob''s','',(#2));"
    );
}

/// cadmpeg decodes under its tight `service` caps, with the size limit on the input; cadmpeg (since
/// 0.6.3) has no work-unit or collection-item budgets, and its service profile already admits the 8
/// million entities a detailed part needed (#1783). A raised limit raises every cap in proportion,
/// not only the input size.
#[test]
fn decoding_is_capped_in_proportion_to_the_limit() {
    let service = cadmpeg_core::decode::ResourceLimits::service();
    let limits = decode::policy(DEFAULT_MAX_BYTES).limits;
    assert_eq!(limits.max_input_bytes, DEFAULT_MAX_BYTES);
    assert_eq!(cadmpeg_core::decode::ResourceLimits { max_input_bytes: service.max_input_bytes, ..limits }, service);
    let raised = decode::policy(2 * DEFAULT_MAX_BYTES).limits;
    assert_eq!(raised.max_input_bytes, 2 * DEFAULT_MAX_BYTES);
    assert_eq!(raised.max_retained_bytes, 2 * service.max_retained_bytes);
    assert_eq!(raised.max_decompressed_bytes_total, 2 * service.max_decompressed_bytes_total);
    assert_eq!(raised.max_decompressed_bytes_per_expand, 2 * service.max_decompressed_bytes_per_expand);
    assert_eq!(raised.max_entities, 2 * service.max_entities);
    assert_eq!(raised.max_recursion_depth, service.max_recursion_depth);
}
