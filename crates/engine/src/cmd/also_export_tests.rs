use std::path::{Path, PathBuf};

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-also-export-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    dir
}

fn plate() -> Session {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length": 10, "width": 20, "height": 5, "body_name": "Plate"})).unwrap_or_else(|e| panic!("{e}"));
    s
}

fn save(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// What is in `dir`, by name, sorted: no staging folder or temporary file may be left.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{e}"))
        .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
        .collect();
    names.sort();
    names
}

/// Each format asked for is written beside the design with its base name, as File › Export
/// writes it; none asked for writes nothing but the design.
#[test]
fn a_save_also_writes_each_format_asked_for_beside_the_design() {
    let dir = folder("each");
    let design = dir.join("part.sc");
    let design_path = design.to_string_lossy().into_owned();
    let mut s = plate();
    let plain = save(&mut s, "file.save_as", json!({"path": design_path}));
    assert!(plain.get("also_exported").is_none(), "{plain}");
    assert_eq!(names(&dir), ["part.sc"]);
    for format in ["stl", "3mf", "step"] {
        let reply = save(&mut s, "file.save", json!({"also_export": [format]}));
        let sibling = dir.join(format!("part.{format}"));
        assert_eq!(reply["also_exported"], json!([{"format": format, "path": sibling.to_string_lossy()}]), "{reply}");
        // The same bytes File › Export writes for the whole design.
        let exported = dir.join(format!("exported.{format}"));
        save(&mut s, "file.export", json!({"path": exported.to_string_lossy()}));
        let (beside, by_export) = (std::fs::read(&sibling).unwrap_or_default(), std::fs::read(&exported).unwrap_or_default());
        assert!(!beside.is_empty(), "{format}");
        // Binary STL's 80-byte header carries the file's name; the triangles are the same.
        if format == "stl" {
            assert_eq!(beside.get(80..), by_export.get(80..), "{format}: as file.export writes it");
        }
        std::fs::remove_file(&exported).unwrap_or_else(|e| panic!("{e}"));
    }
    assert_eq!(names(&dir), ["part.3mf", "part.sc", "part.sc.bak", "part.step", "part.stl"]);
    // All three at once, in a fixed order, through Save As to a new name.
    let other = dir.join("other.sc");
    let reply = save(&mut s, "file.save_as", json!({"path": other.to_string_lossy(), "also_export": ["STEP", "stl", "3mf", "stl"]}));
    let formats: Vec<&str> = reply["also_exported"].as_array().into_iter().flatten().filter_map(|e| e["format"].as_str()).collect();
    assert_eq!(formats, ["stl", "3mf", "step"], "{reply}");
    assert!(reply["also_exported"].as_array().into_iter().flatten().all(|e| e.get("error").is_none()), "{reply}");
    for format in ["stl", "3mf", "step"] {
        assert!(dir.join(format!("other.{format}")).is_file(), "{format}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A design whose name nearly fills a file name still gets its exports: the folder each is
/// written in shortens the name. An export whose own name would be too long says so.
#[test]
fn a_design_with_a_very_long_name_is_exported_beside_it() {
    let dir = folder("long-name");
    let mut s = plate();
    let design = dir.join(format!("{}.sc", "x".repeat(231)));
    let reply = save(&mut s, "file.save_as", json!({"path": design.to_string_lossy(), "also_export": ["step"]}));
    let step = design.with_extension("step");
    assert_eq!(reply["also_exported"], json!([{"format": "step", "path": step.to_string_lossy()}]), "{reply}");
    assert!(step.is_file(), "{reply}");
    // `<name>.sc` fits, `<name>.step` does not.
    let design = dir.join(format!("{}.sc", "y".repeat(252)));
    let reply = save(&mut s, "file.save_as", json!({"path": design.to_string_lossy(), "also_export": ["step"]}));
    let error = reply["also_exported"][0]["error"].as_str().unwrap_or_default();
    assert!(error.contains("y.step is longer than a file system allows"), "{reply}");
    assert!(design.is_file());
    assert!(names(&dir).iter().all(|n| !n.ends_with(".export")), "no staging folder is left");
    let _ = std::fs::remove_dir_all(&dir);
}

/// An export that can't be written is listed with why, the others are written, and the save
/// itself succeeds with the design file written.
#[test]
fn an_export_that_fails_does_not_fail_the_save() {
    let dir = folder("fails");
    let design = dir.join("part.sc");
    // A folder where the STL file would go.
    std::fs::create_dir(dir.join("part.stl")).unwrap_or_else(|e| panic!("{e}"));
    let mut s = plate();
    let reply = save(&mut s, "file.save_as", json!({"path": design.to_string_lossy(), "also_export": ["stl", "step"]}));
    assert!(design.is_file());
    assert!(!s.is_dirty());
    let listed = reply["also_exported"].as_array().cloned().unwrap_or_default();
    assert_eq!(listed.len(), 2, "{reply}");
    assert_eq!(listed[0]["format"], "stl");
    assert!(listed[0]["error"].as_str().is_some_and(|e| !e.is_empty()), "{reply}");
    assert_eq!(listed[1]["format"], "step");
    assert!(listed[1].get("error").is_none(), "{reply}");
    assert!(dir.join("part.step").is_file());
    assert!(dir.join("part.stl").is_dir(), "the folder is left as it was");
    assert_eq!(names(&dir), ["part.sc", "part.step", "part.stl"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A failed export leaves the file already there as it was, and no staging folder behind; a
/// successful one replaces it whole.
#[test]
fn each_export_replaces_the_file_atomically() {
    let dir = folder("atomic");
    let design = dir.join("part.sc").to_string_lossy().into_owned();
    let step = dir.join("part.step");
    std::fs::write(&step, b"a good STEP file from before").unwrap_or_else(|e| panic!("{e}"));
    let mut s = plate();
    save(&mut s, "file.save_as", json!({"path": design}));
    // A writer `file.export` refuses: the export fails before anything replaces the file.
    let failed = super::export_beside(&mut s, &design, &["step"], Some("no-such-writer"), None);
    assert_eq!(failed.len(), 1);
    assert!(failed[0].error.is_some(), "{failed:?}");
    assert_eq!(std::fs::read(&step).unwrap_or_default(), b"a good STEP file from before");
    assert_eq!(names(&dir), ["part.sc", "part.step"]);
    let written = super::export_beside(&mut s, &design, &["step"], None, None);
    assert_eq!(written[0].error, None);
    let text = std::fs::read_to_string(&step).unwrap_or_default();
    assert!(text.starts_with("ISO-10303-21;") && text.trim_end().ends_with("END-ISO-10303-21;"), "{text}");
    assert_eq!(names(&dir), ["part.sc", "part.step"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The triangle count in a binary STL's header.
fn stl_triangles(path: &Path) -> u32 {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{e}"));
    bytes.get(80..84).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes).unwrap_or_default()
}

/// The triangles of a 3MF, read back as a mesh.
fn triangles_3mf(path: &Path) -> usize {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{e}"));
    let (objects, _) = solidcraft_io::read_3mf(&bytes).unwrap_or_else(|e| panic!("{e}"));
    objects.iter().map(|o| o.triangles.len()).sum()
}

/// `compact` flat faces reach the STL and the 3MF, a box as 12 triangles in each; left out, both
/// are shaped, as `file.export` writes them. STEP has no such choice and is written either way.
#[test]
fn compact_flat_faces_reach_the_meshes_and_not_step() {
    let dir = folder("flat-faces");
    let design = dir.join("part.sc").to_string_lossy().into_owned();
    let mut s = plate();
    save(&mut s, "file.save_as", json!({"path": design}));
    let mut write = |flat_faces: Option<&str>| {
        let written = super::export_beside(&mut s, &design, &["stl", "3mf", "step"], None, flat_faces);
        assert_eq!(written.len(), 3, "{written:?}");
        assert!(written.iter().all(|w| w.error.is_none()), "{written:?}");
        let step = std::fs::read_to_string(dir.join("part.step")).unwrap_or_default();
        assert!(step.starts_with("ISO-10303-21;"), "{flat_faces:?}");
        (stl_triangles(&dir.join("part.stl")), triangles_3mf(&dir.join("part.3mf")))
    };
    let shaped = write(None);
    assert!(shaped.0 > 12 && shaped.1 > 12, "{shaped:?}");
    assert_eq!(write(Some("shaped")), shaped, "shaped is the default");
    // Six rectangles, two triangles each.
    assert_eq!(write(Some("compact")), (12, 12));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A STEP file the design links, `part.step` beside `part.sc`, is the design's source, not its
/// export: a save that also writes STEP leaves it as it is and says why.
#[test]
fn an_export_never_replaces_a_file_the_design_links() {
    let dir = folder("linked");
    let source = dir.join("part.step");
    save(&mut plate(), "file.export", json!({"path": source.to_string_lossy()}));
    let bytes = std::fs::read(&source).unwrap_or_else(|e| panic!("{e}"));
    let mut s = Session::default();
    save(&mut s, "file.insert_step", json!({"path": source.to_string_lossy()}));
    assert_eq!(s.doc.links.len(), 1);
    let design = dir.join("part.sc");
    let reply = save(&mut s, "file.save_as", json!({"path": design.to_string_lossy(), "also_export": ["stl", "step"]}));
    assert_eq!(std::fs::read(&source).unwrap_or_else(|e| panic!("{e}")), bytes, "{reply}");
    let error = reply["also_exported"][1]["error"].as_str().unwrap_or_default();
    assert!(error.contains("links"), "{reply}");
    assert!(dir.join("part.stl").is_file(), "{reply}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A design with no bodies has nothing to export: no files and no errors.
#[test]
fn a_design_with_no_bodies_writes_no_exports() {
    let dir = folder("empty");
    let design = dir.join("empty.sc");
    let mut s = Session::default();
    let reply = save(&mut s, "file.save_as", json!({"path": design.to_string_lossy(), "also_export": ["stl", "3mf", "step"]}));
    assert_eq!(reply["also_exported"], json!([]), "{reply}");
    assert_eq!(names(&dir), ["empty.sc"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A format it doesn't write is refused before the design is written.
#[test]
fn also_export_takes_only_stl_3mf_and_step() {
    let dir = folder("refused");
    let design = dir.join("part.sc");
    let mut s = plate();
    for bad in [json!(["obj"]), json!("stl"), json!([3])] {
        let e = s.execute("file.save_as", &json!({"path": design.to_string_lossy(), "also_export": bad})).unwrap_err().to_string();
        assert!(e.contains("also_export"), "{e}");
    }
    assert_eq!(names(&dir), Vec::<String>::new());
    assert_eq!(super::sibling_path("/a/b/part.sc", "step"), Path::new("/a/b/part.step").to_string_lossy());
    assert_eq!(super::sibling_path("/a/b/part.v2.sc", "stl"), Path::new("/a/b/part.v2.stl").to_string_lossy());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The choice is the design's own: saved in it, followed by every save that names none, and
/// kept through a reopen; a save's own list (empty for none) wins.
#[test]
fn a_save_follows_the_designs_own_choice() {
    let dir = folder("per-design");
    let design = dir.join("part.sc");
    let design_path = design.to_string_lossy().into_owned();
    let mut s = plate();
    save(&mut s, "document.metadata.set", json!({"key": "also_export", "value": ["step", "stl"]}));
    let reply = save(&mut s, "file.save_as", json!({"path": design_path}));
    let formats: Vec<&str> = reply["also_exported"].as_array().into_iter().flatten().filter_map(|e| e["format"].as_str()).collect();
    assert_eq!(formats, ["stl", "step"], "{reply}");
    assert_eq!(names(&dir), ["part.sc", "part.step", "part.stl"]);
    // Reopened, the design still has it.
    let mut reopened = Session::default();
    save(&mut reopened, "doc.open", json!({"path": design_path}));
    assert_eq!(reopened.doc.metadata.also_export(), ["stl", "step"]);
    std::fs::remove_file(dir.join("part.stl")).unwrap_or_else(|e| panic!("{e}"));
    let none = save(&mut reopened, "file.save", json!({"also_export": []}));
    assert!(none.get("also_exported").is_none(), "{none}");
    assert!(!dir.join("part.stl").exists(), "an empty list writes none");
    save(&mut reopened, "file.save", json!({}));
    assert!(dir.join("part.stl").is_file(), "the design's choice again");
    // Turned off in the design: a save writes only the design.
    save(&mut reopened, "document.metadata.set", json!({"key": "also_export", "value": []}));
    let off = save(&mut reopened, "file.save", json!({}));
    assert!(off.get("also_exported").is_none(), "{off}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A design saved under a name with a dot and no design extension, `rev 1.2`, keeps that whole
/// name for its exports: `rev 1.3` saved beside it has its own, and neither replaces the other's.
#[test]
fn a_design_name_with_a_dot_keeps_it_in_the_export_names() {
    let dir = folder("dotted");
    let mut s = plate();
    for name in ["rev 1.2", "rev 1.3"] {
        let design = dir.join(name);
        let reply = save(&mut s, "file.save_as", json!({"path": design.to_string_lossy(), "also_export": ["stl"]}));
        let sibling = dir.join(format!("{name}.stl"));
        assert_eq!(reply["also_exported"], json!([{"format": "stl", "path": sibling.to_string_lossy()}]), "{reply}");
    }
    assert_eq!(names(&dir), ["rev 1.2", "rev 1.2.stl", "rev 1.3", "rev 1.3.stl"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A design saved on a network share gets its exports in that same folder, and only there: a
/// plain file name, never another folder or share, a device name or an alternate data stream.
#[test]
fn beside_a_design_on_a_share_only_its_own_folder_is_written() {
    let refused = |design: &str, path: &str| super::destination_refusal(design, path).is_some();
    for design in [
        r"\\STORAGE\NAS-CAD-Files\Solid Craft\Test\Test.sc",
        "//storage/share/Test.sc",
        r"\\?\UNC\storage\share\Test.sc",
        r"Z:\Test\Test.sc",
        r"\\?\C:\Test\Test.sc",
    ] {
        for format in ["stl", "3mf", "step"] {
            let path = super::sibling_path(design, format);
            assert!(!refused(design, &path), "{design} -> {path}");
        }
    }
    let design = r"\\storage\share\job\part.sc";
    for path in [
        r"\\storage\share\part.step",
        r"\\storage\share\job\sub\part.step",
        r"\\storage\share\job\..\part.step",
        r"\\storage\share\job\..",
        r"\\storage\share\job\",
        r"\\storage\other\job\part.step",
        r"\\elsewhere\share\job\part.step",
        r"\\?\UNC\elsewhere\share\job\part.step",
        r"\\storage\share\job\NUL.step",
        r"\\storage\share\job\con.stl",
        r"\\storage\share\job\part.sc:stream.step",
        r"\\.\pipe\part.step",
        r"C:\job\part.step",
    ] {
        assert!(refused(design, path), "{path}");
    }
    // A design on this computer never has an export sent out, and a device name is never written.
    assert!(refused(r"C:\job\part.sc", r"\\storage\share\job\part.step"));
    assert!(refused(r"C:\job\NUL.sc", r"C:\job\NUL.step"));
    assert!(refused(r"\\.\pipe\part.sc", r"\\.\pipe\part.step"));
}

/// The whole save on a share (on Unix `//folder/...` reads as one and is a local folder): the
/// exports are written, and a link at an export's name is left alone with its target.
#[cfg(unix)]
#[test]
fn a_save_to_a_share_writes_its_exports_and_follows_no_link_there() {
    let dir = folder("share");
    let away = folder("share-away");
    let target = away.join("kept.stl");
    std::fs::write(&target, b"someone else's file").unwrap_or_else(|e| panic!("{e}"));
    std::os::unix::fs::symlink(&target, dir.join("part.stl")).unwrap_or_else(|e| panic!("{e}"));
    let design = format!("/{}", dir.join("part.sc").to_string_lossy());
    let mut s = plate();
    let reply = save(&mut s, "file.save_as", json!({"path": design, "also_export": ["stl", "step"]}));
    let error = reply["also_exported"][0]["error"].as_str().unwrap_or_default();
    assert!(error.contains("a link on the network location"), "{reply}");
    assert!(reply["also_exported"][1].get("error").is_none(), "{reply}");
    assert!(dir.join("part.step").is_file(), "{reply}");
    assert_eq!(std::fs::read(&target).unwrap_or_default(), b"someone else's file");
    assert_eq!(names(&dir), ["part.sc", "part.step", "part.stl"]);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&away);
}
