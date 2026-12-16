use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use solidcraft_engine::doc::drawing::{Drawing, Source as DrawnSource};
use solidcraft_engine::doc::{DesignLink, Document};
use solidcraft_engine::geom::drawing_sheet::{Orientation, PaperSize, Sheet};

use super::*;

fn folder(case: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-hub-folder-{case}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn source(dir: &Path) -> Arc<dyn Source> {
    let settings = BTreeMap::from([("path".to_string(), dir.to_string_lossy().into_owned())]);
    FolderType.create(&settings, &SourceContext::default()).unwrap()
}

fn drawing(name: &str, sources: &[Option<&str>]) -> Drawing {
    let mut ids = solidcraft_engine::doc::ids::IdSource::seeded(3890);
    let sheet = Sheet::standard(PaperSize::A4, Orientation::Landscape);
    let mut d = Drawing::new(name, "en", "Sheet 1", sheet, None, &Default::default(), &mut ids).unwrap();
    for path in sources {
        let id = d.allocate_id(&mut ids).unwrap();
        d.sources.push(DrawnSource { id, path: path.map(Into::into) });
    }
    d.sources.sort_by_key(|s| s.id);
    d
}

/// A design saved at `dir/rel` linking to `links`, with one drawing of `drawn` when given.
fn design(dir: &Path, rel: &str, links: &[&str], drawn: Option<(&str, &[Option<&str>])>) {
    let mut doc = Document::default();
    for (i, link) in links.iter().enumerate() {
        doc.links.insert(i as u64 + 1, DesignLink { path: (*link).into(), feature: 1, ..Default::default() });
    }
    if let Some((name, sources)) = drawn {
        doc.drawings.push(Arc::new(drawing(name, sources)));
    }
    file(dir, rel, &solidcraft_engine::io::write_design_container(&doc).unwrap());
}

fn file(dir: &Path, rel: &str, bytes: &[u8]) {
    let path = dir.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn at(tree: &Tree, location: &str) -> NodeId {
    tree.at(location).unwrap_or_else(|| panic!("no {location}"))
}

#[test]
fn a_project_needs_a_path_and_a_missing_folder_is_not_found() {
    assert_eq!(FolderType.create(&BTreeMap::new(), &SourceContext::default()).err(), Some(SourceError::Setting("path".into())));
    let missing = std::env::temp_dir().join("solidcraft-hub-folder-missing-never-made");
    assert!(matches!(source(&missing).scan(), Err(SourceError::NotFound(_))));
    let caps = source(&missing).caps();
    assert!(caps.write && caps.uses && caps.drawings && !caps.versions && !caps.sync_remote);
}

#[test]
fn the_scan_lists_folders_designs_and_imports_with_their_locations() {
    let dir = folder("scan");
    design(&dir, "Rover/Chassis/Plate.sc", &[], None);
    design(&dir, "Old.solidcraft", &[], None);
    file(&dir, "Rover/Bracket.STEP", b"x");
    file(&dir, "Rover/cover.stl", b"x");
    file(&dir, "notes.txt", b"x");
    file(&dir, ".hidden/Secret.sc", b"x");
    file(&dir, "~lock.sc", b"x");
    file(&dir, "Rover/.git.sc", b"x");
    let tree = source(&dir).scan().unwrap();
    assert_eq!(tree.nodes.len(), 6, "{:?}", tree.nodes.iter().map(|n| &n.location).collect::<Vec<_>>());
    let plate = tree.node(at(&tree, "Rover/Chassis/Plate.sc")).unwrap();
    assert_eq!((plate.name.as_str(), plate.kind), ("Plate", Kind::Design { form: Some(Form::Part) }));
    assert!(plate.size.is_some() && plate.modified.is_some());
    assert_eq!(plate.parent, tree.at("Rover/Chassis"));
    assert_eq!(tree.node(at(&tree, "Rover/Bracket.STEP")).unwrap().kind, Kind::Import { format: Format::Step });
    assert_eq!(tree.node(at(&tree, "Rover/cover.stl")).unwrap().kind, Kind::Import { format: Format::Mesh });
    assert_eq!(tree.node(at(&tree, "Old.solidcraft")).unwrap().name, "Old");
    assert_eq!(tree.node(at(&tree, "Rover")).unwrap().kind, Kind::Folder);
    assert!(tree.at("notes.txt").is_none() && tree.at(".hidden").is_none() && tree.at("~lock.sc").is_none());
}

#[test]
fn a_file_that_cannot_be_read_is_listed_without_a_form() {
    let dir = folder("garbage");
    file(&dir, "bad.sc", b"PK\x03\x04 nonsense");
    let tree = source(&dir).scan().unwrap();
    assert_eq!(tree.node(at(&tree, "bad.sc")).unwrap().kind, Kind::Design { form: None });
}

#[test]
fn links_and_drawings_are_resolved_to_nodes_of_the_project() {
    let dir = folder("uses");
    design(&dir, "parts/a.sc", &[], Some(("A sheet", &[None])));
    file(&dir, "parts/b.step", b"x");
    design(&dir, "asm/top.sc", &["../parts/a.sc", "../parts/b.step", "../outside/none.sc"], Some(("Top sheet", &[None, Some("../parts/a.sc")])));
    let drawing_file = solidcraft_engine::io::write_drawing_container(&drawing("Own file", &[Some("../asm/top.sc")])).unwrap();
    file(&dir, "sheets/top.scdwg", &drawing_file);
    let tree = source(&dir).scan().unwrap();
    let (a, b, top, sheet) = (at(&tree, "parts/a.sc"), at(&tree, "parts/b.step"), at(&tree, "asm/top.sc"), at(&tree, "sheets/top.scdwg"));
    assert_eq!(tree.node(sheet).unwrap().kind, Kind::Drawing);
    assert_eq!(tree.node(top).unwrap().uses, [a, b], "a link outside the project names no node");
    assert!(tree.node(a).unwrap().uses.is_empty(), "a design does not use its drawings");
    let refs = |id: NodeId| {
        let mut refs = tree.node(id).unwrap().drawings.iter().map(|d| (d.name.clone(), d.design)).collect::<Vec<_>>();
        refs.sort();
        refs
    };
    assert_eq!(refs(a), [("A sheet".to_string(), a), ("Top sheet".to_string(), top)]);
    assert_eq!(refs(top), [("Own file".to_string(), sheet), ("Top sheet".to_string(), top)]);
    assert_eq!(tree.node(sheet).unwrap().uses, [top]);
}

#[test]
fn a_link_loop_in_the_folders_is_walked_once() {
    let dir = folder("loop");
    design(&dir, "a/Plate.sc", &[], None);
    let link = dir.join("a/back");
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_dir(&dir, &link).is_ok()
        || std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&link).arg(&dir).output().is_ok_and(|o| o.status.success());
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(&dir, &link).is_ok();
    #[cfg(not(any(windows, unix)))]
    let made = false;
    if !made {
        return;
    }
    let tree = source(&dir).scan().unwrap();
    assert_eq!(tree.nodes.iter().filter(|n| n.name == "Plate").count(), 1);
    assert!(tree.nodes.len() < 10);
    // Deleting the link leaves what it led to.
    source(&dir).delete("a/back").unwrap();
    assert!(dir.join("a/Plate.sc").exists() && !link.exists());
}

#[test]
fn folders_are_made_renamed_moved_copied_and_deleted_on_disk() {
    let dir = folder("edit");
    let s = source(&dir);
    assert_eq!(s.create_folder(None, " Rover ").unwrap(), "Rover");
    assert_eq!(s.create_folder(Some("Rover"), "Parts").unwrap(), "Rover/Parts");
    assert!(matches!(s.create_folder(None, "rover"), Err(SourceError::Exists(_))));
    assert!(matches!(s.create_folder(None, "a/b"), Err(SourceError::Refused(_))));
    assert!(matches!(s.create_folder(Some("Nope"), "x"), Err(SourceError::NotFound(_))));
    design(&dir, "Rover/Parts/Plate.sc", &[], None);
    design(&dir, "Rover/Other.sc", &[], None);

    assert_eq!(s.rename("Rover/Parts/Plate.sc", "Base").unwrap(), "Rover/Parts/Base.sc");
    assert!(dir.join("Rover/Parts/Base.sc").is_file());
    assert_eq!(s.rename("Rover/Parts/Base.sc", "BASE.sc").unwrap(), "Rover/Parts/BASE.sc", "its own name in other case, extension given");
    design(&dir, "Rover/Parts/Lid.sc", &[], None);
    assert!(matches!(s.rename("Rover/Parts/Lid.sc", "base"), Err(SourceError::Exists(_))));
    assert!(matches!(s.rename("Rover/Parts/Lid.sc", "a:b"), Err(SourceError::Refused(_))));

    assert_eq!(s.move_to("Rover/Other.sc", Some("Rover/Parts")).unwrap(), "Rover/Parts/Other.sc");
    assert!(matches!(s.move_to("Rover/Parts/Lid.sc", Some("Rover/Parts")), Ok(l) if l == "Rover/Parts/Lid.sc"));
    design(&dir, "Other.sc", &[], None);
    assert!(matches!(s.move_to("Other.sc", Some("Rover/Parts")), Err(SourceError::Exists(_))));
    assert!(matches!(s.move_to("Rover", Some("Rover/Parts")), Err(SourceError::Refused(_))));

    assert_eq!(s.copy("Other.sc", None).unwrap(), "Other 2.sc");
    assert_eq!(s.copy("Other.sc", None).unwrap(), "Other 3.sc");
    assert_eq!(s.copy("Rover", None).unwrap(), "Rover 2");
    assert!(dir.join("Rover 2/Parts/Lid.sc").is_file());
    assert!(matches!(s.copy("Rover", Some("Rover/Parts")), Err(SourceError::Refused(_))));

    s.delete("Rover").unwrap();
    assert!(!dir.join("Rover").exists() && dir.join("Rover 2").exists());
    s.delete("Other 2.sc").unwrap();
    assert!(matches!(s.delete("Other 2.sc"), Err(SourceError::NotFound(_))));
    assert!(matches!(s.fetch("Other 2.sc"), Err(SourceError::NotFound(_))));
    assert!(matches!(s.fetch("Other.sc"), Ok(Fetched::Local(p)) if p == dir.join("Other.sc")));
    assert_eq!(s.local_root(), Some(dir));
}

#[test]
fn a_file_is_written_whole_with_its_folders_and_a_name_in_use_is_kept_or_replaced() {
    let dir = folder("write");
    let from = folder("write-from").join("in.sc");
    std::fs::write(&from, b"one").unwrap();
    let s = source(&dir);
    assert!(!s.exists(Some("New"), "sub/in.sc"));
    assert_eq!(s.write_file(None, "New/sub/in.sc", &from, Conflict::Refuse).unwrap(), "New/sub/in.sc");
    assert_eq!(std::fs::read(dir.join("New/sub/in.sc")).unwrap(), b"one");
    assert!(s.exists(Some("New"), "sub/in.sc") && s.exists(Some("New"), "SUB/IN.sc"));
    std::fs::write(&from, b"two").unwrap();
    assert!(matches!(s.write_file(Some("New"), "sub/in.sc", &from, Conflict::Refuse), Err(SourceError::Exists(_))));
    assert_eq!(std::fs::read(dir.join("New/sub/in.sc")).unwrap(), b"one");
    assert_eq!(s.write_file(Some("New"), "sub/in.sc", &from, Conflict::Replace).unwrap(), "New/sub/in.sc");
    assert_eq!(std::fs::read(dir.join("New/sub/in.sc")).unwrap(), b"two");
    let left: Vec<_> = std::fs::read_dir(dir.join("New/sub")).unwrap().flatten().collect();
    assert_eq!(left.len(), 1, "no temporary file is left");
    assert!(matches!(s.write_file(None, "New/sub", &from, Conflict::Replace), Err(SourceError::Exists(_))), "a folder is never replaced");
}

#[test]
fn hostile_locations_never_leave_the_project() {
    let dir = folder("hostile");
    let outside = folder("hostile-outside");
    std::fs::write(outside.join("x.sc"), b"x").unwrap();
    let s = source(&dir);
    let from = outside.join("x.sc");
    for bad in ["../x", "a/../../x", "/abs", "C:\\x", "C:/x", "a\\b", "", "a//b", "./x", "a/.", "..", "con", "a/NUL.sc", "x?"] {
        assert!(matches!(s.fetch(bad), Err(SourceError::Refused(_))), "fetch {bad:?}");
        assert!(matches!(s.delete(bad), Err(SourceError::Refused(_))), "delete {bad:?}");
        assert!(matches!(s.rename(bad, "n"), Err(SourceError::Refused(_))), "rename {bad:?}");
        assert!(matches!(s.copy(bad, None), Err(SourceError::Refused(_))), "copy {bad:?}");
        assert!(matches!(s.move_to(bad, None), Err(SourceError::Refused(_))), "move {bad:?}");
        assert!(matches!(s.write_file(None, bad, &from, Conflict::Replace), Err(SourceError::Refused(_))), "write {bad:?}");
        assert!(!s.exists(None, bad), "exists {bad:?}");
    }
    assert!(matches!(s.write_file(Some("../.."), "x.sc", &from, Conflict::Replace), Err(SourceError::Refused(_))));
    assert!(matches!(s.create_folder(Some(".."), "x"), Err(SourceError::Refused(_))));
    assert!(matches!(s.copy("x", Some("/tmp")), Err(SourceError::Refused(_)) | Err(SourceError::NotFound(_))));
    assert!(outside.join("x.sc").exists());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
}
