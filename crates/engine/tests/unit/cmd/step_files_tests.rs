//! STEP in several files (#36646): an assembly whose parts are in files of their own, named by
//! anchors and references (ISO 10303-21:2016), loose in a folder or packed in one archive, and
//! packed exports.

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;
use crate::tests::{Folder, box_file, step_xml};

const MAIN: &str = "main.stp";

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// A folder of the test's own with these files in it.
fn folder(tag: &str, files: &[(&str, Vec<u8>)]) -> Folder {
    let folder = Folder::new(&format!("step-files-{tag}"));
    for (name, bytes) in files {
        let path = folder.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    folder
}

fn packed(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let files: Vec<(&str, &[u8])> = files.iter().map(|(name, bytes)| (*name, bytes.as_slice())).collect();
    solidcraft_io::safe_zip::write(&files).unwrap()
}

/// The number of the first instance of `text` whose record starts with `record`.
fn instance(text: &str, record: &str) -> String {
    let line = text.lines().find(|line| line.split_once('=').is_some_and(|(_, value)| value.trim_start().starts_with(record)));
    line.unwrap_or_else(|| panic!("no {record}")).split('=').next().unwrap().trim().to_owned()
}

/// A cube of `size` mm in a file of its own, which calls its product, its shape and its origin `pin`,
/// `pin-shape` and `pin-origin` (or by another name than `pin`). Every such file has the same numbers.
fn cube(size: f64, name: &str) -> Vec<u8> {
    let made = Folder::new(&format!("step-files-cube-{size}-{name}-{:?}", std::thread::current().id()).replace(['(', ')'], ""));
    box_file(&made.0, "cube.stp", [size; 3]);
    let text = std::fs::read_to_string(made.path("cube.stp")).unwrap();
    let (product, shape) = (instance(&text, "PRODUCT_DEFINITION("), instance(&text, "ADVANCED_BREP_SHAPE_REPRESENTATION("));
    let origin = instance(&text, "AXIS2_PLACEMENT_3D(");
    let anchors = format!("ANCHOR;\n<{name}>={product};\n<{name}-shape>={shape};\n<{name}-origin>={origin};\nENDSEC;\nDATA;");
    assert_eq!(text.matches("\nDATA;").count(), 1);
    text.replacen("DATA;", &anchors, 1).into_bytes()
}

/// An assembly of `left`, at the origin, and `right`, at x = 10, each a file and the name of a part in
/// it. With `swapped` the references are listed the other way round.
fn pair(left: &str, right: &str, swapped: bool) -> Vec<u8> {
    let references =
        |first: u32, resource: &str| format!("#{}=<{resource}>;\n#{}=<{resource}-shape>;\n#{}=<{resource}-origin>;\n", first, first + 1, first + 2);
    let (left, right) = (references(101, left), references(201, right));
    let references = if swapped { [right, left] } else { [left, right] }.concat();
    let placed = |first: u32, part: u32, name: &str, at: u32| {
        format!(
            "#{first}=NEXT_ASSEMBLY_USAGE_OCCURRENCE('{name}','{name}','',#6,#{part},$);\n\
             #{}=PRODUCT_DEFINITION_SHAPE('','',#{first});\n\
             #{}=ITEM_DEFINED_TRANSFORMATION('','',#{},#{at});\n\
             #{}=(REPRESENTATION_RELATIONSHIP('','',#{},#20) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#{}) SHAPE_REPRESENTATION_RELATIONSHIP());\n\
             #{}=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#{},#{});\n",
            first + 1,
            first + 2,
            part + 2,
            first + 3,
            part + 1,
            first + 2,
            first + 4,
            first + 3,
            first + 1,
        )
    };
    format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('two parts'),'4;1');\nFILE_NAME('main.stp','',(''),(''),'','','');\n\
         FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF {{ 1 0 10303 442 1 1 4 }}'));\nENDSEC;\nREFERENCE;\n{references}ENDSEC;\nDATA;\n\
         #1=APPLICATION_CONTEXT('managed model based 3d engineering');\n\
         #2=PRODUCT_CONTEXT('',#1,'mechanical');\n\
         #3=PRODUCT('Pair','Pair','',(#2));\n\
         #4=PRODUCT_DEFINITION_FORMATION('','',#3);\n\
         #5=PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');\n\
         #6=PRODUCT_DEFINITION('design','',#4,#5);\n\
         #7=PRODUCT_DEFINITION_SHAPE('','',#6);\n\
         #8=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
         #9=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\n\
         #10=(NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT());\n\
         #11=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-6),#8,'distance_accuracy_value','');\n\
         #12=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#11)) GLOBAL_UNIT_ASSIGNED_CONTEXT((#8,#9,#10)) REPRESENTATION_CONTEXT('',''));\n\
         #13=DIRECTION('',(0.,0.,1.));\n\
         #14=DIRECTION('',(1.,0.,0.));\n\
         #15=CARTESIAN_POINT('',(0.,0.,0.));\n\
         #16=CARTESIAN_POINT('',(10.,0.,0.));\n\
         #17=AXIS2_PLACEMENT_3D('',#15,#13,#14);\n\
         #18=AXIS2_PLACEMENT_3D('',#16,#13,#14);\n\
         #20=SHAPE_REPRESENTATION('',(#17,#18),#12);\n\
         #21=SHAPE_DEFINITION_REPRESENTATION(#7,#20);\n\
         {}{}ENDSEC;\nEND-ISO-10303-21;\n",
        placed(30, 101, "Left", 17),
        placed(40, 201, "Right", 18),
    )
    .into_bytes()
}

/// The two cubes of the issue, both `pin` in a file `part.stp`, and the assembly of them.
fn cubes(right: f64, swapped: bool) -> Vec<(&'static str, Vec<u8>)> {
    vec![
        (MAIN, pair("left/part.stp#pin", "right/part.stp#pin", swapped)),
        ("left/part.stp", cube(2.0, "pin")),
        ("right/part.stp", cube(right, "pin")),
    ]
}

/// Every body: where it starts along x, and its volume, both to 1e-6.
fn shown(s: &Session) -> Vec<(f64, f64)> {
    let round = |v: f64| (v * 1e6).round() / 1e6 + 0.0;
    let state = s.world_state().unwrap();
    let mut out: Vec<(f64, f64)> = state
        .bodies
        .iter()
        .map(|b| {
            let m = solidcraft_kernel::measure(&b.body).unwrap();
            (round(m.bbox.min.x), round(m.volume))
        })
        .collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

fn inserted(path: &str) -> (Session, Value) {
    let mut s = Session::default();
    let reply = run(&mut s, "file.insert_step", json!({"path": path}));
    (s, reply)
}

fn warnings(reply: &Value) -> String {
    reply["warnings"].to_string()
}

#[test]
fn an_assembly_takes_its_parts_from_the_files_it_names() {
    let first = folder("pair", &cubes(3.0, false));
    let (s, reply) = inserted(&first.path(MAIN));
    assert_eq!(shown(&s), [(0.0, 8.0), (10.0, 27.0)], "{reply}");
    // The reply says that the design holds a copy. Nothing is wrong, so the feature has no warning.
    assert!(warnings(&reply).contains("holds a copy") && reply["warnings"].as_array().unwrap().len() == 1, "{reply}");
    assert!(s.model.results.iter().all(|r| r.warning.is_none()), "{:?}", s.model.results.iter().map(|r| &r.warning).collect::<Vec<_>>());
    // A part file that changed, in a folder of another name, with the references the other way round.
    let second = folder("pair-moved", &cubes(4.0, true));
    let (again, reply) = inserted(&second.path(MAIN));
    assert_eq!(shown(&again), [(0.0, 8.0), (10.0, 64.0)], "{reply}");
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": second.path(MAIN)}));
    assert_eq!(shown(&opened), [(0.0, 8.0), (10.0, 64.0)]);
    // Saved, the design needs none of the files again.
    let design = s.doc.to_json();
    drop((first, second));
    let kept = Session::new(solidcraft_doc::Document::from_json(&design).unwrap());
    assert_eq!(shown(&kept), [(0.0, 8.0), (10.0, 27.0)]);
}

#[test]
fn an_archive_of_an_assembly_reads_as_its_folder_does() {
    let mut below: Vec<(&str, Vec<u8>)> = vec![("top/main.stp", pair("left/part.stp#pin", "../right/part.stp#pin", false))];
    below.push(("top/left/part.stp", cube(2.0, "pin")));
    below.push(("right/part.stp", cube(3.0, "pin")));
    let named: Vec<_> = below.iter().cloned().chain([("stpa.ini", b"[root files]\nNames = \"top/main.stp\"\n".to_vec())]).collect();
    // The main file by the index, or as the one no other file names.
    let mut files = vec![("named/main.stpA", packed(&named)), ("plain/main.stpA", packed(&below))];
    // Loose, only what is below the main file's folder is read, so the right part lies there.
    files.extend(
        ["loose/main.stp", "loose/left/part.stp", "loose/right/part.stp"].into_iter().zip(cubes(3.0, false).into_iter().map(|(_, bytes)| bytes)),
    );
    let dir = folder("packed", &files);
    // The design without its own identity: units, components, names, placements and attributes.
    let made = |s: &Session| {
        let mut doc: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        for own in ["id", "links"] {
            doc.as_object_mut().unwrap().remove(own);
        }
        doc
    };
    let (loose, _) = inserted(&dir.path("loose/main.stp"));
    assert_eq!(shown(&loose), [(0.0, 8.0), (10.0, 27.0)]);
    for file in ["named/main.stpA", "plain/main.stpA"] {
        let (s, reply) = inserted(&dir.path(file));
        assert_eq!(shown(&s), [(0.0, 8.0), (10.0, 27.0)], "{file}: {reply}");
        assert!(!warnings(&reply).contains("not followed"), "{file}: {reply}");
        assert_eq!(made(&s), made(&loose), "{file}");
    }
}

/// A link that leads nowhere is named, and only what needs it is missing. No address is opened.
#[test]
fn a_link_that_leads_nowhere_leaves_out_its_part_alone() {
    let circle = b"ISO-10303-21;\nHEADER;\nENDSEC;\nANCHOR;\n<pin>=<../right/part.stp#pin>;\n<pin-shape>=<#pin-shape>;\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n";
    for (tag, resource, right, why) in [
        ("no-anchor", "right/part.stp#pin", cube(3.0, "other"), "nothing by that name"),
        ("no-file", "right/gone.stp#pin", cube(3.0, "pin"), "the file was not found"),
        ("address", "https://example.com/part.stp#pin", cube(3.0, "pin"), "it is an address"),
        ("outside", "../part.stp#pin", cube(3.0, "pin"), "out of the folder"),
        ("circle", "right/part.stp#pin", circle.to_vec(), "in a circle"),
    ] {
        let mut files = cubes(3.0, false);
        files[0].1 = pair("left/part.stp#pin", resource, false);
        files[2].1 = right;
        let dir = folder(tag, &files);
        let (s, reply) = inserted(&dir.path(MAIN));
        assert_eq!(shown(&s), [(0.0, 8.0)], "{tag}: {reply}");
        assert!(warnings(&reply).contains(why), "{tag}: {reply}");
    }
}

/// A link that was made to a plain file follows it once it takes its parts from others, and then follows
/// those: Update Links sees one of them change, go and come back, though the file it links stays as it
/// was, also in a design saved and opened again.
#[test]
fn a_linked_file_that_takes_parts_from_others_follows_them() {
    let dir = folder("linked", &[(MAIN, cube(5.0, "pin"))]);
    let (mut s, _) = inserted(&dir.path(MAIN));
    assert_eq!(shown(&s), [(0.0, 125.0)]);
    assert_eq!(s.doc.links.len(), 1, "a plain file is linked");
    for (name, bytes) in cubes(3.0, false) {
        let path = dir.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    let updated = |s: &mut Session| run(s, "component.update_links", json!({}));
    let changed = |s: &mut Session| run(s, "component.links", json!({}))["links"][0]["changed"].clone();
    updated(&mut s);
    assert_eq!(shown(&s), [(0.0, 8.0), (10.0, 27.0)]);
    assert_eq!(updated(&mut s)["updated"], json!([]), "nothing changed");
    let right = dir.path("right/part.stp");
    for (size, volumes) in [(Some(4.0), vec![(0.0, 8.0), (10.0, 64.0)]), (None, vec![(0.0, 8.0)]), (Some(3.0), vec![(0.0, 8.0), (10.0, 27.0)])] {
        match size {
            Some(size) => std::fs::write(&right, cube(size, "pin")).unwrap(),
            None => std::fs::remove_file(&right).unwrap(),
        }
        assert_eq!(changed(&mut s), json!(true), "{size:?}");
        let saved = solidcraft_io::write_design_container(&s.doc).unwrap();
        let mut opened = crate::session_new(solidcraft_io::read_design(&saved).unwrap());
        for s in [&mut s, &mut opened] {
            let reply = updated(s);
            assert_eq!(shown(s), volumes, "{size:?}: {reply}");
            assert_eq!(size.is_none(), warnings(&reply).contains("the file was not found"), "{reply}");
            assert_eq!(updated(s)["updated"], json!([]), "{size:?}: nothing changed since");
            assert_eq!(changed(s), json!(false), "{size:?}");
        }
    }
}

/// A file whose link leads to a file without the name asked for takes nothing from there, nor from a
/// third file that one links to: opened and inserted.
#[test]
fn a_file_that_does_not_give_the_part_brings_in_no_third_one() {
    let mut files = cubes(3.0, false);
    files[0].1 = pair("left/part.stp#pin", "right/part.stp#gone", false);
    files[2].1 = pair("../third.stp#pin", "../third.stp#pin", false);
    files.push(("third.stp", cube(4.0, "pin")));
    let dir = folder("third", &files);
    let (s, reply) = inserted(&dir.path(MAIN));
    assert_eq!(shown(&s), [(0.0, 8.0)], "{reply}");
    let mut s = Session::default();
    let reply = run(&mut s, "doc.open", json!({"path": dir.path(MAIN)}));
    assert_eq!(shown(&s), [(0.0, 8.0)], "{reply}");
    assert!(warnings(&reply).contains("nothing by that name"), "{reply}");
}

/// Several files that could each be the main one are listed, never guessed at, and `root` picks one.
#[test]
fn the_main_file_of_an_archive_is_chosen_not_guessed() {
    let small = [("a.stp", cube(2.0, "pin")), ("b.stp", cube(3.0, "pin"))];
    let dir = folder("roots", &[("two.stpA", packed(&small)), ("two.stpZ", packed(&small))]);
    for file in ["two.stpA", "two.stpZ"] {
        let path = dir.path(file);
        let mut s = Session::default();
        for id in ["file.insert_step", "doc.open"] {
            let refused = s.execute(id, &json!({"path": path})).unwrap_err().to_string();
            assert!(refused.contains("a.stp") && refused.contains("b.stp") && refused.contains("`root`"), "{id}: {refused}");
            assert!(s.doc.features.is_empty(), "{id}: nothing was added");
            for (root, volume) in [("a.stp", 8.0), ("b.stp", 27.0)] {
                let mut s = Session::default();
                run(&mut s, id, json!({"path": path, "root": root}));
                assert_eq!(shown(&s).iter().map(|(_, v)| *v).collect::<Vec<_>>(), [volume], "{id} {root}");
            }
        }
        let missing = s.execute("file.insert_step", &json!({"path": path, "root": "c.stp"})).unwrap_err().to_string();
        assert!(missing.contains("c.stp") && missing.contains("no such STEP file"), "{missing}");
    }
}

/// STEP XML with its parts in the same archive (`.stpA`), and packed alone (`.stpxZ`), where its parts
/// are not at hand.
#[test]
fn a_packed_step_xml_takes_its_parts_from_the_archive() {
    let made = Folder::new("step-files-xml-parts");
    box_file(&made.0, "block.stp", [2.0, 2.0, 2.0]);
    let block = std::fs::read(made.path("block.stp")).unwrap();
    let xml = step_xml("milli metre", &[("Block", "block.stp", &[])], "").into_bytes();
    let dir = folder(
        "xml",
        &[("all.stpA", packed(&[("block.stp", block.clone()), ("main.stpx", xml.clone())])), ("alone.stpxZ", packed(&[("main.stpx", xml)]))],
    );
    let (s, reply) = inserted(&dir.path("all.stpA"));
    assert_eq!(shown(&s), [(0.0, 8.0)], "{reply}");
    // A file beside the archive is not in it: it is not taken.
    std::fs::write(dir.path("block.stp"), block).unwrap();
    let mut s = Session::default();
    let alone = s.execute("file.insert_step", &json!({"path": dir.path("alone.stpxZ")}));
    let said = alone.map_or_else(|e| e.to_string(), |reply| reply.to_string());
    assert!(said.contains("could be read from the archive") && said.contains("not found: `block.stp`"), "{said}");
    assert!(shown(&s).is_empty());
    // A part that is there but needs a file that is not: that one is named.
    let needs = pair("missing.stp#pin", "missing.stp#pin", false);
    let xml = step_xml("milli metre", &[("Block", "block.stp", &[])], "").into_bytes();
    std::fs::write(dir.path("needs.stpA"), packed(&[("block.stp", needs), ("main.stpx", xml)])).unwrap();
    let refused = s.execute("file.insert_step", &json!({"path": dir.path("needs.stpA")})).unwrap_err().to_string();
    assert!(refused.contains("missing.stp") && refused.contains("is not in the archive"), "{refused}");
}

/// A watch that asks to stop at once.
struct Stop;

impl solidcraft_kernel::watch::Watch for Stop {
    fn cancelled(&self) -> bool {
        true
    }
    fn progress(&self, _: &'static str, _: usize, _: usize) {}
}

#[test]
fn a_cancelled_unpacking_leaves_the_design_and_the_folder_as_they_were() {
    let dir = folder("cancel", &[("pair.stpA", packed(&cubes(3.0, false)))]);
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1}));
    let before = s.doc.to_json();
    let path = dir.path("pair.stpA");
    let stopped = solidcraft_kernel::watch::watching(std::sync::Arc::new(Stop), || s.execute("file.insert_step", &json!({"path": path})));
    assert!(stopped.unwrap_err().to_string().contains("cancelled"));
    assert_eq!(s.doc.to_json(), before);
    let left: Vec<_> = std::fs::read_dir(&dir.0).unwrap().map(|entry| entry.unwrap().file_name()).collect();
    assert_eq!(left, ["pair.stpA"]);
    run(&mut s, "file.insert_step", json!({"path": path}));
    assert_eq!(shown(&s).len(), 3);
}

/// A packed export is a container of the file, not the plain file under a packed name: checked on the
/// container's own bytes, since the import reads a plain file under any name.
#[test]
fn a_packed_export_is_packed() {
    let dir = Folder::new("step-files-export");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5}));
    for (file, zipped) in [("part.stpZ", true), ("part.STEPZ", true), ("part.stp.gz", false), ("part.Step.GZ", false)] {
        let path = dir.path(file);
        run(&mut s, "file.export_step", json!({"path": path}));
        let bytes = std::fs::read(&path).unwrap();
        if zipped {
            let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes.as_slice())).unwrap();
            assert_eq!(archive.len(), 1, "{file}");
            assert_eq!(archive.by_index(0).unwrap().name().unwrap(), if file == "part.stpZ" { "part.stp" } else { "part.STEP" });
        } else {
            assert_eq!(bytes[..2], [0x1f, 0x8b], "{file}");
        }
        run(&mut s, "file.export_step", json!({"path": path}));
        assert!(std::fs::read(&path).unwrap() == bytes, "{file}: the same bytes each time");
        assert_eq!(inserted(&path).1["warnings"], json!([]), "{file}");
        assert_eq!(shown(&inserted(&path).0).iter().map(|(_, v)| *v).collect::<Vec<_>>(), [1000.0], "{file}");
    }
    // The control: a plain file under a packed name reads too, and is no container.
    run(&mut s, "file.export_step", json!({"path": dir.path("plain.stp")}));
    std::fs::rename(dir.path("plain.stp"), dir.path("renamed.stpZ")).unwrap();
    assert_eq!(shown(&inserted(&dir.path("renamed.stpZ")).0).len(), 1);
    assert!(zip::ZipArchive::new(std::fs::File::open(dir.path("renamed.stpZ")).unwrap()).is_err());
    // What is not written is refused before a file is made, and before one that is there is replaced.
    std::fs::write(dir.path("kept.StpA"), "kept").unwrap();
    assert!(s.execute("file.export_step", &json!({"path": dir.path("kept.StpA")})).is_err());
    assert_eq!(std::fs::read(dir.path("kept.StpA")).unwrap(), b"kept");
    for file in ["part.stpA", "part.stpxZ", "part.stpx", "part.STPXZ"] {
        let refused = s.execute("file.export_step", &json!({"path": dir.path(file)})).unwrap_err().to_string();
        assert!(!dir.0.join(file).exists(), "{file}: {refused}");
    }
}
