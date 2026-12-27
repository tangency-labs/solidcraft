use super::*;
use serde_json::{Value, json};
use std::path::Path;

const ID: &str = "user.shop";

fn header(id: &str) -> Value {
    json!({"format": FORMAT, "id": id, "name": "Shop", "provenance": {"license": "CC0-1.0"}})
}
fn material(id: &str, local: &str, name: &str, density: f64) -> Entry {
    let definition = Definition::Material(LibraryMaterial { name: name.into(), density_g_cm3: density, appearance: None, physical_card: None });
    Entry::with_id(id, local, definition, Provenance::default()).unwrap()
}
fn look(id: &str, local: &str, name: &str) -> Entry {
    let definition = Definition::Appearance(LibraryLook { name: name.into(), color: [10, 20, 30], opacity: 1.0, pbr: None });
    Entry::with_id(id, local, definition, Provenance::default()).unwrap()
}
fn put(path: &Path, bytes: impl AsRef<[u8]>) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}
fn put_json(path: &Path, value: &impl serde::Serialize) {
    put(path, serde_json::to_vec_pretty(value).unwrap());
}
/// A library folder with a manifest, two materials and one appearance.
fn shop(dir: &Path, id: &str) {
    put_json(&dir.join("Shop.sclibrary.json"), &header(id));
    put_json(&dir.join("materials/Steel S275.json"), &material(id, "s275", "Steel S275", 7.85));
    put_json(&dir.join("materials/PLA.json"), &material(id, "pla", "PLA", 1.24));
    put_json(&dir.join("appearances/Blue.json"), &look(id, "blue", "Blue"));
}
fn path(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}
/// The one library a library place holds, its place read without trouble.
fn library_at(dir: &Path) -> Library {
    library_with(dir, &LIMITS)
}
fn library_with(dir: &Path, limits: &Limits) -> Library {
    let scanned = scan_with(&Place::Library(path(dir)), limits);
    assert_eq!((scanned.status(), scanned.libraries().len()), (&Status::Available, 1), "{scanned:?}");
    scanned.libraries()[0].clone()
}
fn unavailable(status: &Status) -> Reason {
    match status {
        Status::Unavailable(reason) => reason.clone(),
        Status::Available => panic!("expected unavailable"),
    }
}
fn refused<'a>(library: &'a Library, label: &str) -> &'a Reason {
    let listed = library.entries().iter().find(|l| l.label() == label).unwrap_or_else(|| panic!("{label} not listed"));
    listed.entry().expect_err(label)
}

#[test]
fn a_library_folder_reads_back_exactly() {
    let dir = tempfile::tempdir().unwrap();
    shop(dir.path(), ID);
    let library = library_at(dir.path());
    assert_eq!(library.status(), &Status::Available);
    assert_eq!((library.id(), library.name()), (Some(ID), Some("Shop")));
    assert_eq!(library.read_only(), None);
    let mut entries: Vec<(&str, Kind, Entry)> = library.entries().iter().map(|l| (l.label(), l.kind(), l.entry().unwrap().clone())).collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));
    assert_eq!(
        entries,
        vec![
            ("Blue.json", Kind::Appearance, look(ID, "blue", "Blue")),
            ("PLA.json", Kind::Material, material(ID, "pla", "PLA", 1.24)),
            ("Steel S275.json", Kind::Material, material(ID, "s275", "Steel S275", 7.85)),
        ]
    );
    // A file name is a label: the id inside is the identity.
    std::fs::rename(dir.path().join("materials/PLA.json"), dir.path().join("materials/renamed.json")).unwrap();
    let set = Set::new(vec![scan(&Place::Library(path(dir.path())))]);
    assert_eq!(set.get("user.shop/pla"), Some(&material(ID, "pla", "PLA", 1.24)));
}

#[test]
fn an_edited_entry_keeps_its_id_and_changes_its_revision() {
    let before = material(ID, "pla", "PLA", 1.24);
    let after = material(ID, "pla", "PLA", 1.25);
    assert_eq!(before.id, after.id);
    assert_ne!(before.revision, after.revision);
    let bad_local = Entry::with_id(ID, "Not An Id", before.definition.clone(), Provenance::default());
    assert!(bad_local.is_err());
}

#[test]
fn a_place_or_library_that_cannot_be_read_stays_listed_with_its_reason() {
    let dir = tempfile::tempdir().unwrap();
    let gone = path(&dir.path().join("gone"));
    for place in [Place::Library(gone.clone()), Place::Folder(gone)] {
        let missing = scan(&place);
        assert_eq!(unavailable(missing.status()), Reason::Missing);
        assert_eq!(missing.place(), &place);
        assert!(missing.libraries().is_empty());
    }
    // The folder itself is there; the library in it can't be used.
    let reason = |name: &str| unavailable(library_at(&dir.path().join(name)).status());

    std::fs::create_dir_all(dir.path().join("empty")).unwrap();
    assert_eq!(reason("empty"), Reason::NoManifest);

    put_json(&dir.path().join("two/A.sclibrary.json"), &header("user.a"));
    put_json(&dir.path().join("two/B.sclibrary.json"), &header("user.b"));
    assert_eq!(reason("two"), Reason::TwoManifests);

    put(&dir.path().join("damaged/D.sclibrary.json"), b"{not json");
    assert!(matches!(reason("damaged"), Reason::Invalid(_)));
    put_json(&dir.path().join("bad-id/D.sclibrary.json"), &header("Has Spaces"));
    assert!(matches!(reason("bad-id"), Reason::Invalid(_)));

    let mut h = header(ID);
    h["format"] = json!("solidcraft-library-folder/2");
    put_json(&dir.path().join("newer-version/N.sclibrary.json"), &h);
    assert_eq!(reason("newer-version"), Reason::NewerFormat);

    let mut h = header(ID);
    h["categories"] = json!(["metals"]);
    put_json(&dir.path().join("newer-field/N.sclibrary.json"), &h);
    assert_eq!(reason("newer-field"), Reason::NewerFormat);
}

/// A folder can't stand in for SolidCraft's own library, wherever it sits in the list.
#[test]
fn a_library_folder_cannot_take_solidcrafts_own_ids() {
    let dir = tempfile::tempdir().unwrap();
    for (folder, id) in [("builtin", BUILT_IN_ID), ("other", "solidcraft.metals")] {
        shop(&dir.path().join(folder), id);
        let why = unavailable(library_at(&dir.path().join(folder)).status());
        assert!(matches!(&why, Reason::Invalid(why) if why.contains("solidcraft.")), "{id}: {why:?}");
    }
    let set = Set::new(vec![scan(&Place::Library(path(&dir.path().join("builtin")))), scan(&Place::BuiltIn)]);
    assert_eq!(set.get("solidcraft.builtin/s275"), None);
    assert!(set.get("solidcraft.builtin/material-steel").is_some());
}

#[test]
fn a_bad_entry_stays_listed_as_refused_and_the_rest_of_the_library_reads() {
    let dir = tempfile::tempdir().unwrap();
    shop(dir.path(), ID);
    let m = dir.path().join("materials");
    put(&m.join("broken.json"), b"{\"id\": ");
    let mut tampered = serde_json::to_value(material(ID, "tampered", "Tampered", 2.0)).unwrap();
    tampered["definition"]["value"]["density_g_cm3"] = json!(3.0);
    put_json(&m.join("tampered.json"), &tampered);
    put_json(&m.join("foreign.json"), &material("user.other", "foreign", "Foreign", 2.0));
    put_json(&m.join("look in materials.json"), &look(ID, "misplaced", "Misplaced"));
    let mut newer = serde_json::to_value(material(ID, "newer", "Newer", 2.0)).unwrap();
    newer["definition"]["value"]["hardness"] = json!({"scale": "HB", "value": 120});
    put_json(&m.join("newer.json"), &newer);
    put(&m.join("notes.txt"), b"not an entry");

    let library = library_at(dir.path());
    assert_eq!(library.status(), &Status::Available);
    assert!(matches!(refused(&library, "broken.json"), Reason::Invalid(_)));
    assert!(matches!(refused(&library, "tampered.json"), Reason::Invalid(_)));
    assert_eq!(refused(&library, "foreign.json"), &Reason::ForeignId);
    assert_eq!(refused(&library, "look in materials.json"), &Reason::WrongKind);
    assert_eq!(refused(&library, "newer.json"), &Reason::NewerFormat);
    assert!(library.entries().iter().all(|l| l.label() != "notes.txt"));
    let set = Set::new(vec![scan(&Place::Library(path(dir.path())))]);
    assert!(set.get("user.shop/s275").is_some());
    assert!(set.get("user.shop/tampered").is_none(), "a refused entry is never used");
    assert_eq!(set.entries().filter(|(_, l)| l.entry().is_ok()).count(), 3);
}

/// An editor that saves UTF-8 with a byte order mark (Windows Notepad) does not spoil a library's
/// manifest or an entry.
#[test]
fn a_manifest_and_an_entry_with_a_byte_order_mark_read() {
    let dir = tempfile::tempdir().unwrap();
    shop(dir.path(), ID);
    for name in ["Shop.sclibrary.json", "materials/PLA.json", "appearances/Blue.json"] {
        let file = dir.path().join(name);
        let marked = [b"\xEF\xBB\xBF".as_slice(), &std::fs::read(&file).unwrap()].concat();
        put(&file, marked);
    }
    // A refused entry that has the mark is still known by its id.
    put(&dir.path().join("materials/newer.json"), "\u{feff}{\"id\":\"user.shop/newer\",\"added_later\":1}");
    let library = library_at(dir.path());
    assert_eq!(library.status(), &Status::Available);
    assert_eq!(library.entries().iter().filter(|l| l.entry().is_ok()).count(), 3);
    assert_eq!(refused(&library, "newer.json"), &Reason::NewerFormat);
    let newer = library.entries().iter().find(|l| l.label() == "newer.json").unwrap();
    assert_eq!(newer.named.as_deref(), Some("user.shop/newer"));
}

/// A field a newer SolidCraft added deep inside an entry (here in a material card, whose reader
/// puts its own words before serde's) still reads as newer, not as damage.
#[test]
fn an_unknown_field_inside_a_material_card_reads_as_newer() {
    let dir = tempfile::tempdir().unwrap();
    shop(dir.path(), ID);
    let card = solidcraft_doc::physical_material::ValidatedCard::from_value(
        &json!({"schema_version":1,"designation":"Original synthetic card","family":"other",
        "sources":[{"id":"fixture","title":"Original invented constants","kind":"illustrative"}],
        "properties":[{"source_id":"fixture","data":{"kind":"elasticity","model":{
            "symmetry":"isotropic","young_modulus_pa":12.25e9,"poisson_ratio":0.25}}}]}),
    )
    .unwrap();
    let definition = Definition::Material(LibraryMaterial { name: "Carded".into(), density_g_cm3: 2.0, appearance: None, physical_card: Some(card) });
    let mut entry = serde_json::to_value(Entry::with_id(ID, "carded", definition, Provenance::default()).unwrap()).unwrap();
    let file = dir.path().join("materials/carded.json");
    put_json(&file, &entry);
    assert!(library_at(dir.path()).entries().iter().all(|l| l.entry().is_ok()), "the card reads as it is");
    entry["definition"]["value"]["physical_card"]["sources"][0]["edition"] = json!("2027");
    put_json(&file, &entry);
    assert_eq!(refused(&library_at(dir.path()), "carded.json"), &Reason::NewerFormat);
}

/// An entry's schema 2 card reads. A hardness scale this build doesn't know reads as newer, as a
/// field a newer SolidCraft added does.
#[test]
fn a_version_2_card_reads_and_an_unknown_hardness_scale_reads_as_newer() {
    let dir = tempfile::tempdir().unwrap();
    shop(dir.path(), ID);
    let card = solidcraft_doc::physical_material::ValidatedCard::from_value(
        &json!({"schema_version":2,"designation":"Original synthetic rubber","family":"polymer","similar_to":["Generic EPDM"],
        "sources":[{"id":"fixture","title":"Original invented constants","kind":"illustrative"}],
        "properties":[{"source_id":"fixture","basis":"typical","data":{"kind":"hardness","scale":"shore_a","value":70.0}}]}),
    )
    .unwrap();
    let definition = Definition::Material(LibraryMaterial { name: "Rubber".into(), density_g_cm3: 1.1, appearance: None, physical_card: Some(card) });
    let entry = Entry::with_id(ID, "rubber", definition, Provenance::default()).unwrap();
    let file = dir.path().join("materials/rubber.json");
    put_json(&file, &entry);
    let set = Set::new(vec![scan(&Place::Library(path(dir.path())))]);
    assert_eq!(set.get("user.shop/rubber"), Some(&entry));
    let mut newer = serde_json::to_value(&entry).unwrap();
    newer["definition"]["value"]["physical_card"]["properties"][0]["data"]["scale"] = json!("janka");
    put_json(&file, &newer);
    assert_eq!(refused(&library_at(dir.path()), "rubber.json"), &Reason::NewerFormat);
}

#[test]
fn limits_are_kept_at_their_boundaries() {
    let small = Limits {
        manifest_bytes: 400,
        entry_bytes: 600,
        entries_per_kind: 3,
        library_bytes: 2_000,
        files_beside_manifest: 2,
        libraries_per_folder: 2,
    };
    let dir = tempfile::tempdir().unwrap();
    let lib = dir.path().join("lib");
    put_json(&lib.join("L.sclibrary.json"), &header(ID));
    for i in 0..3 {
        put_json(&lib.join(format!("materials/m{i}.json")), &material(ID, &format!("m{i}"), &format!("M{i}"), 1.0));
    }
    let entry_size = std::fs::metadata(lib.join("materials/m0.json")).unwrap().len();
    assert!(entry_size <= small.entry_bytes, "{entry_size}");
    let read = |limits: &Limits| library_with(&lib, limits);
    assert_eq!(read(&small).status(), &Status::Available, "3 entries is the cap, not over it");

    put_json(&lib.join("materials/m3.json"), &material(ID, "m3", "M3", 1.0));
    assert_eq!(unavailable(read(&small).status()), Reason::OverLimit { cap: Cap::EntriesPerKind(Kind::Material), limit: 3 });
    std::fs::remove_file(lib.join("materials/m3.json")).unwrap();

    // One entry file at the cap reads; one byte more is refused, alone.
    let exact = Limits { entry_bytes: entry_size, ..small };
    assert!(read(&exact).entries().iter().all(|l| l.entry().is_ok()));
    let under = Limits { entry_bytes: entry_size - 1, ..small };
    assert!(read(&under).entries().iter().all(|l| matches!(l.entry(), Err(Reason::OverLimit { cap: Cap::EntryBytes, .. }))));
    assert_eq!(read(&under).status(), &Status::Available);

    // The library as a whole: the manifest and every entry file are counted.
    let manifest = std::fs::metadata(lib.join("L.sclibrary.json")).unwrap().len();
    let all = manifest + 3 * entry_size;
    assert_eq!(read(&Limits { library_bytes: all, ..small }).status(), &Status::Available);
    assert_eq!(unavailable(read(&Limits { library_bytes: all - 1, ..small }).status()), Reason::OverLimit { cap: Cap::LibraryBytes, limit: all - 1 });

    let big_manifest = Limits { manifest_bytes: manifest - 1, ..small };
    assert_eq!(unavailable(read(&big_manifest).status()), Reason::OverLimit { cap: Cap::ManifestBytes, limit: manifest - 1 });
    // The size is asked before the file is read: in the browser a read copies the stored bytes first.
    let manifest_path = path(&lib.join("L.sclibrary.json"));
    let calls = crate::vfs::file_calls();
    assert_eq!(
        read_capped(&manifest_path, Cap::ManifestBytes, manifest - 1),
        Err(Reason::OverLimit { cap: Cap::ManifestBytes, limit: manifest - 1 })
    );
    assert_eq!(crate::vfs::file_calls() - calls, 1, "one size check, nothing opened");
    assert_eq!(read_capped(&manifest_path, Cap::ManifestBytes, manifest).map(|b| b.len() as u64), Ok(manifest));
    assert_eq!(read_capped(&path(&lib.join("gone.json")), Cap::EntryBytes, 10), Err(Reason::Missing));

    // Too many files beside the manifest: the place itself can't be listed.
    put(&lib.join("README.md"), b"a note");
    put(&lib.join("LICENSE"), b"CC0");
    assert_eq!(unavailable(scan_with(&Place::Library(path(&lib)), &small).status()), Reason::OverLimit { cap: Cap::FilesBesideManifest, limit: 2 });
    assert_eq!(LIMITS.entries_per_kind, crate::catalog::MAX_ENTRIES);
    assert_eq!(LIMITS.library_bytes, crate::catalog::MAX_BYTES as u64);
}

#[test]
fn a_folder_place_lists_each_library_folder_in_name_order() {
    let dir = tempfile::tempdir().unwrap();
    let place = Place::Folder(path(dir.path()));
    let empty = scan(&place);
    assert_eq!((empty.status(), empty.libraries().len()), (&Status::Available, 0), "an empty folder place is listed, with no library");

    shop(&dir.path().join("b shop"), "user.b");
    shop(&dir.path().join("a shop"), "user.a");
    std::fs::create_dir_all(dir.path().join("plain folder/materials")).unwrap();
    put(&dir.path().join("loose.json"), b"{}");
    put_json(&dir.path().join("broken/One.sclibrary.json"), &header("user.c"));
    put_json(&dir.path().join("broken/Two.sclibrary.json"), &header("user.d"));
    let found = scan(&place);
    let ids: Vec<Option<&str>> = found.libraries().iter().map(Library::id).collect();
    assert_eq!(ids, vec![Some("user.a"), Some("user.b"), None], "a plain folder isn't a library; a broken one is listed");
    assert_eq!(unavailable(found.libraries()[2].status()), Reason::TwoManifests);

    // The cap counts subfolders, libraries or not: 4 here.
    let few = Limits { libraries_per_folder: 4, ..LIMITS };
    assert_eq!(scan_with(&place, &few).libraries().len(), 3);
    shop(&dir.path().join("c shop"), "user.e");
    let over = scan_with(&place, &few);
    assert_eq!(unavailable(over.status()), Reason::OverLimit { cap: Cap::LibrariesPerFolder, limit: 4 });
    assert!(over.libraries().is_empty());
}

#[test]
fn the_set_keeps_both_names_and_flags_a_second_library_with_the_same_id() {
    let dir = tempfile::tempdir().unwrap();
    shop(&dir.path().join("one"), "user.one");
    shop(&dir.path().join("two"), "user.two");
    shop(&dir.path().join("copy"), "user.one");
    put_json(&dir.path().join("copy/materials/extra.json"), &material("user.one", "extra", "Extra", 3.0));
    let places = ["one", "two", "copy"].map(|d| Place::Library(path(&dir.path().join(d))));
    let scans: Vec<Scanned> = places.iter().map(scan).collect();
    let set = Set::new(scans.clone());

    let pla: Vec<&str> = set.entries().filter(|(_, l)| l.label() == "PLA.json").filter_map(|(lib, _)| lib.id()).collect();
    assert_eq!(pla, vec!["user.one", "user.two"], "the same name in two libraries: both, each with its library");
    let statuses: Vec<&Status> = set.libraries().map(|(_, s)| s).collect();
    assert_eq!(statuses[2], &Status::Unavailable(Reason::DuplicateId { other: path(&dir.path().join("one")) }));
    assert!(set.get("user.one/extra").is_none(), "the later library is never used in the first one's place");

    // The verdict is the set's: the scan's own status is untouched, so the same scans merge again.
    assert_eq!(set.places()[2].libraries()[0].status(), &Status::Available);
    let reversed = Set::new(scans.into_iter().rev().collect());
    assert!(reversed.get("user.one/extra").is_some(), "the first in the list wins, whichever that is");

    // Two files with one entry id in one library: neither is used, and each names the other.
    put_json(&dir.path().join("two/materials/PLA again.json"), &material("user.two", "pla", "PLA", 1.24));
    let two = library_at(&dir.path().join("two"));
    assert_eq!(refused(&two, "PLA.json"), &Reason::DuplicateId { other: "materials/PLA again.json".into() });
    assert_eq!(refused(&two, "PLA again.json"), &Reason::DuplicateId { other: "materials/PLA.json".into() });
    assert!(Set::new(vec![scan(&places[1])]).get("user.two/pla").is_none());
    // The same file name in both kind folders, with one id: each still names the other, by its folder.
    put_json(&dir.path().join("two/materials/Common.json"), &material("user.two", "common", "Common", 1.0));
    put_json(&dir.path().join("two/appearances/Common.json"), &look("user.two", "common", "Common"));
    let two = library_at(&dir.path().join("two"));
    let common: Vec<(Kind, &Reason)> =
        two.entries().iter().filter(|l| l.label() == "Common.json").map(|l| (l.kind(), l.entry().expect_err("common"))).collect();
    assert_eq!(
        common,
        vec![
            (Kind::Material, &Reason::DuplicateId { other: "appearances/Common.json".into() }),
            (Kind::Appearance, &Reason::DuplicateId { other: "materials/Common.json".into() }),
        ]
    );
}

fn row(place: Place) -> PlaceRow {
    PlaceRow { place, read_only: false }
}

#[test]
fn a_sessions_libraries_follow_the_places_order_and_share_the_scans_they_keep() {
    let dir = tempfile::tempdir().unwrap();
    shop(&dir.path().join("mine/Mine"), "user.one");
    shop(&dir.path().join("one"), "user.one");
    shop(&dir.path().join("two"), "user.two");
    let mine = row(Place::Folder(path(&dir.path().join("mine"))));
    let [one, two] = ["one", "two"].map(|d| row(Place::Library(path(&dir.path().join(d)))));
    let built_in = Arc::new(scan(&Place::BuiltIn));
    let scans: Vec<Arc<Scanned>> = [&mine, &one, &two].iter().map(|r| Arc::new(scan(&r.place))).collect();
    let libraries = Libraries::new(Arc::clone(&built_in), Some(mine.clone()), vec![one.clone(), two.clone()], &scans, &[]);

    // The built-in library first, then My Library, then the places in their order.
    let ids: Vec<Option<&str>> = libraries.set().libraries().map(|(l, _)| l.id()).collect();
    assert_eq!(ids, vec![Some(BUILT_IN_ID), Some("user.one"), Some("user.one"), Some("user.two")]);
    let statuses: Vec<&Status> = libraries.set().libraries().map(|(_, s)| s).collect();
    let mine_library = path(&dir.path().join("mine").join("Mine"));
    assert_eq!(statuses[2], &Status::Unavailable(Reason::DuplicateId { other: mine_library }), "the earlier place wins a shared id");
    assert_eq!(libraries.rows(), [one.clone(), two.clone()]);
    assert!(libraries.places().all(|(_, state)| *state == RowState::Scanned));

    // A rescan of one place: the others' scans are the same values, shared, not copied.
    let rescanned = vec![Arc::clone(&scans[0]), Arc::clone(&scans[1]), Arc::new(scan(&two.place))];
    let again = Libraries::new(Arc::clone(&built_in), Some(mine), vec![one.clone(), two.clone()], &rescanned, &[]);
    let kept = |l: &Libraries, i: usize| Arc::ptr_eq(&l.set().places()[i], &libraries.set().places()[i]);
    assert!(kept(&again, 0) && kept(&again, 1) && kept(&again, 2) && !kept(&again, 3));

    // A place with no scan yet is listed as scanning; one whose scan couldn't start says why. Neither is made up.
    let waiting = Libraries::new(built_in, None, vec![one.clone(), two.clone()], &[], &[(two.place.clone(), "no thread".into())]);
    let states: Vec<&RowState> = waiting.places().map(|(_, s)| s).collect();
    assert_eq!(states, vec![&RowState::Scanning, &RowState::NotScanned("no thread".into())]);
    assert_eq!(waiting.set().places().len(), 1, "only the built-in scan is in the set");
}

#[test]
fn the_places_list_changes_by_one_rule() {
    let built_in = Arc::new(scan(&Place::BuiltIn));
    let [a, b, c] = ["a", "b", "c"].map(|d| row(Place::Library(format!("/lib/{d}"))));
    let mine = row(Place::Folder("/data/libraries".into()));
    let libraries = |rows: Vec<PlaceRow>| Libraries::new(Arc::clone(&built_in), Some(mine.clone()), rows, &[], &[]);
    let list = libraries(vec![a.clone(), b.clone()]);
    let add = |row: &PlaceRow, at| PlaceEdit::Add { row: row.clone(), at };

    assert_eq!(list.edit(&add(&c, None)), Ok(vec![a.clone(), b.clone(), c.clone()]));
    assert_eq!(list.edit(&add(&c, Some(0))), Ok(vec![c.clone(), a.clone(), b.clone()]));
    assert_eq!(list.edit(&PlaceEdit::Remove { path: "/lib/a".into() }), Ok(vec![b.clone()]));
    let set = |path: &str, read_only, at| PlaceEdit::Set { path: path.into(), read_only, at };
    assert_eq!(list.edit(&set("/lib/a", None, Some(1))), Ok(vec![b.clone(), a.clone()]));
    assert_eq!(list.edit(&set("/lib/b", Some(true), None)), Ok(vec![a.clone(), PlaceRow { read_only: true, ..b.clone() }]));

    // Refused, each with its reason: the list is unchanged.
    assert_eq!(list.edit(&add(&a, None)), Err("/lib/a is listed already".into()));
    assert_eq!(list.edit(&add(&row(Place::Folder("/lib/a/".into())), None)), Err("/lib/a/ is listed already".into()));
    assert_eq!(list.edit(&add(&row(Place::Library("/data/libraries".into())), None)), Err("/data/libraries is listed already".into()));
    assert_eq!(list.edit(&add(&row(Place::BuiltIn), None)), Err("the built-in library is always listed".into()));
    assert_eq!(list.edit(&add(&c, Some(3))), Err("`at` is 3, past the end of the 2 places".into()));
    assert_eq!(list.edit(&set("/lib/a", None, Some(2))), Err("`at` is 2, past the end of the 1 places".into()));
    assert_eq!(list.edit(&PlaceEdit::Remove { path: "/lib/z".into() }), Err("no place is listed at /lib/z".into()));

    // At most MAX_PLACES: the last one fits, one more doesn't.
    let many: Vec<PlaceRow> = (0..MAX_PLACES - 1).map(|i| row(Place::Library(format!("/many/{i}")))).collect();
    let full = libraries(many).edit(&add(&c, None)).unwrap();
    assert_eq!(full.len(), MAX_PLACES);
    assert_eq!(libraries(full).edit(&add(&row(Place::Library("/one/more".into())), None)), Err(format!("a list holds at most {MAX_PLACES} places")));
}

/// One folder is one place however it is spelled: on Windows, case and separators don't count.
#[cfg(windows)]
#[test]
fn a_folder_spelled_two_ways_is_one_place_on_windows() {
    let list = Libraries::new(Arc::new(scan(&Place::BuiltIn)), None, vec![row(Place::Library(r"C:\Lib".into()))], &[], &[]);
    for spelling in ["c:/lib/", r"C:\LIB\"] {
        assert!(list.edit(&PlaceEdit::Add { row: row(Place::Library(spelling.into())), at: None }).is_err(), "{spelling}");
    }
}

/// Repeated separators, `.` parts and a trailing separator don't make a second place, on every system.
#[test]
fn a_folder_with_repeated_separators_or_dot_parts_is_one_place() {
    let list = Libraries::new(Arc::new(scan(&Place::BuiltIn)), None, vec![row(Place::Library("/work/Shop".into()))], &[], &[]);
    for spelling in ["/work//Shop", "/work/./Shop", "/work/Shop/.", "/work/Shop//"] {
        assert!(list.edit(&PlaceEdit::Add { row: row(Place::Library(spelling.into())), at: None }).is_err(), "{spelling}");
    }
}

#[cfg(not(windows))]
#[test]
fn a_folders_case_counts_elsewhere() {
    let list = Libraries::new(Arc::new(scan(&Place::BuiltIn)), None, vec![row(Place::Library("/lib".into()))], &[], &[]);
    assert!(list.edit(&PlaceEdit::Add { row: row(Place::Library("/Lib".into())), at: None }).is_ok());
}

/// Designs and library copies will point at these ids, so they never change once shipped: a built-in
/// renamed later keeps its old id by hand. The 14 old material names keep today's values exactly
/// (card 6: they stay generic entries).
#[test]
fn the_built_in_library_has_fixed_ids_and_todays_values() {
    let scanned = scan(&Place::BuiltIn);
    assert_eq!((scanned.status(), scanned.libraries().len()), (&Status::Available, 1));
    let library = &scanned.libraries()[0];
    assert_eq!(library.status(), &Status::Available);
    assert_eq!(library.read_only(), Some(&Reason::BuiltIn));
    assert_eq!(library.id(), Some(BUILT_IN_ID));
    let usable: Vec<&Entry> = library.entries().iter().filter_map(|l| l.entry().ok()).collect();
    let ids: Vec<&str> = usable.iter().map(|e| e.id.as_str()).collect();
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), ids.len(), "no id twice");
    // Each entry names its table, with the licence ATTRIBUTION.md gives that table.
    assert!(usable.iter().all(|e| e.provenance.license == "MIT OR Apache-2.0"));
    let from = |source: &str| usable.iter().filter(|e| e.provenance.source_url.as_deref() == Some(source)).count();
    let starters = from("crates/doc/embedded/assets/appearances/starter_pack.rs");
    assert_eq!(
        [
            from("crates/doc/embedded/assets/materials/library.rs"),
            from("crates/doc/embedded/assets/appearances/library.rs"),
            from("crates/doc/embedded/assets/appearances/opaque_finishes.rs"),
            starters,
        ],
        [14, solidcraft_doc::appearance::LIBRARY.len(), solidcraft_doc::appearance::OPAQUE_FINISHES.len(), 34]
    );
    // Written out, not read from the starter pack: renaming a preset there must fail here. The pack's usable presets
    // (its refused glass recipes are not entries) follow the 40 entries counted above, and the curated ones follow them.
    assert_eq!(
        ids.get(40..40 + starters).unwrap(),
        [
            "solidcraft.builtin/starter.wood.oak-honey",
            "solidcraft.builtin/starter.wood.oak-smoked",
            "solidcraft.builtin/starter.wood.walnut-dark",
            "solidcraft.builtin/starter.wood.maple-light",
            "solidcraft.builtin/starter.wood.cherry-warm",
            "solidcraft.builtin/starter.wood.ash-pale",
            "solidcraft.builtin/starter.wood.birch-cream",
            "solidcraft.builtin/starter.wood.teak-golden",
            "solidcraft.builtin/starter.metal.carbon-steel-polished",
            "solidcraft.builtin/starter.metal.stainless-soft-satin",
            "solidcraft.builtin/starter.metal.aluminum-bead-blast",
            "solidcraft.builtin/starter.metal.aluminum-silver-polish",
            "solidcraft.builtin/starter.metal.copper-aged-warm",
            "solidcraft.builtin/starter.metal.brass-champagne",
            "solidcraft.builtin/starter.metal.bronze-dark-cast",
            "solidcraft.builtin/starter.metal.titanium-matte",
            "solidcraft.builtin/starter.metal.gold-warm",
            "solidcraft.builtin/starter.metal.silver-cool",
            "solidcraft.builtin/starter.plastic.abs-charcoal",
            "solidcraft.builtin/starter.plastic.abs-warm-white",
            "solidcraft.builtin/starter.plastic.pla-coral",
            "solidcraft.builtin/starter.plastic.petg-cyan-opaque",
            "solidcraft.builtin/starter.plastic.nylon-ivory",
            "solidcraft.builtin/starter.plastic.pc-graphite-opaque",
            "solidcraft.builtin/starter.plastic.hdpe-natural-opaque",
            "solidcraft.builtin/starter.plastic.pom-black",
            "solidcraft.builtin/starter.plastic.tpu-matte-black",
            "solidcraft.builtin/starter.plastic.peek-amber-opaque",
            "solidcraft.builtin/starter.solar.mono-blue",
            "solidcraft.builtin/starter.solar.thin-film-dark",
            "solidcraft.builtin/starter.regolith.mare-charcoal",
            "solidcraft.builtin/starter.regolith.highland-pale",
            "solidcraft.builtin/starter.regolith.dust-neutral",
            "solidcraft.builtin/starter.regolith.agglutinate-dark",
        ],
        "the starter presets keep their own ids"
    );
    assert_eq!(
        ids.get(..40).unwrap(),
        [
            "solidcraft.builtin/material-default",
            "solidcraft.builtin/material-steel",
            "solidcraft.builtin/material-stainless-steel",
            "solidcraft.builtin/material-aluminum",
            "solidcraft.builtin/material-brass",
            "solidcraft.builtin/material-copper",
            "solidcraft.builtin/material-titanium",
            "solidcraft.builtin/material-cast-iron",
            "solidcraft.builtin/material-abs-plastic",
            "solidcraft.builtin/material-pla",
            "solidcraft.builtin/material-nylon",
            "solidcraft.builtin/material-polycarbonate",
            "solidcraft.builtin/material-oak",
            "solidcraft.builtin/material-glass",
            "solidcraft.builtin/appearance-aluminum-satin",
            "solidcraft.builtin/appearance-aluminum-anodized-black",
            "solidcraft.builtin/appearance-aluminum-anodized-blue",
            "solidcraft.builtin/appearance-steel-satin",
            "solidcraft.builtin/appearance-stainless-steel-brushed",
            "solidcraft.builtin/appearance-cast-iron",
            "solidcraft.builtin/appearance-brass-polished",
            "solidcraft.builtin/appearance-copper",
            "solidcraft.builtin/appearance-titanium",
            "solidcraft.builtin/appearance-abs-white",
            "solidcraft.builtin/appearance-abs-black",
            "solidcraft.builtin/appearance-abs-red",
            "solidcraft.builtin/appearance-abs-blue",
            "solidcraft.builtin/appearance-abs-yellow",
            "solidcraft.builtin/appearance-abs-green",
            "solidcraft.builtin/appearance-rubber-black",
            "solidcraft.builtin/appearance-glass-clear",
            "solidcraft.builtin/appearance-glass-smoked",
            "solidcraft.builtin/appearance-wood-oak",
            "solidcraft.builtin/appearance-paint-gloss-white",
            "solidcraft.builtin/appearance-steel-satin-pbr",
            "solidcraft.builtin/appearance-aluminum-satin-pbr",
            "solidcraft.builtin/appearance-copper-clean-pbr",
            "solidcraft.builtin/appearance-abs-molded-pbr",
            "solidcraft.builtin/appearance-pla-smooth-pbr",
            "solidcraft.builtin/appearance-wood-oak-uniform-pbr-preview",
        ]
    );
    // The glass recipes need real refraction: listed, refused with the reason, never a see-through stand-in.
    let glass: Vec<&Listed> = library.entries().iter().filter(|l| l.entry().is_err()).collect();
    assert_eq!(glass.len(), 6);
    assert!(glass.iter().all(|l| matches!(l.entry(), Err(Reason::Unsupported(why)) if why.contains("refraction"))));

    // Today's values for the 14 old names, exactly.
    let materials: Vec<(&str, f64, Option<([u8; 3], f64)>)> = usable
        .iter()
        .filter(|e| e.provenance.source_url.as_deref() == Some(OLD_MATERIALS))
        .filter_map(|e| match &e.definition {
            Definition::Material(m) => Some((m.name.as_str(), m.density_g_cm3, m.appearance.as_ref().map(|a| (a.color, a.opacity)))),
            Definition::Appearance(_) | Definition::Profile(_) => None,
        })
        .collect();
    assert_eq!(
        materials,
        vec![
            ("Default", 1.29, None),
            ("Steel", 7.85, Some(([158, 164, 172], 1.0))),
            ("Stainless Steel", 8.0, Some(([186, 191, 198], 1.0))),
            ("Aluminum", 2.70, Some(([204, 208, 214], 1.0))),
            ("Brass", 8.50, Some(([208, 172, 88], 1.0))),
            ("Copper", 8.96, Some(([204, 122, 80], 1.0))),
            ("Titanium", 4.43, Some(([150, 148, 158], 1.0))),
            ("Cast Iron", 7.20, Some(([104, 104, 110], 1.0))),
            ("ABS Plastic", 1.06, Some(([222, 222, 216], 1.0))),
            ("PLA", 1.24, Some(([110, 160, 222], 1.0))),
            ("Nylon", 1.14, Some(([236, 230, 214], 1.0))),
            ("Polycarbonate", 1.20, Some(([196, 216, 232], 1.0))),
            ("Oak", 0.75, Some(([190, 146, 92], 1.0))),
            ("Glass", 2.50, Some(([170, 208, 218], 0.25))),
        ]
    );
}

/// The curated entries' ids within the built-in library, sorted. Like every built-in id, each one
/// is fixed once shipped.
const CURATED_IDS: &[&str] = &[
    "material-1-4016",
    "material-1-4057",
    "material-1-4301",
    "material-1-4305",
    "material-1-4307",
    "material-1-4401",
    "material-1-4404",
    "material-1-4462-duplex",
    "material-1-4542",
    "material-1050a-h14",
    "material-2024-t3-extruded-bar-d-50-mm",
    "material-42crmo4-qt",
    "material-5052-h32",
    "material-5083-h111",
    "material-5754-h22",
    "material-6061-t6",
    "material-6063-t5",
    "material-6063-t6",
    "material-6082-t6",
    "material-7075-t6",
    "material-abs",
    "material-abs-printed-generic",
    "material-aisi-4140-annealed",
    "material-asa-printed-generic",
    "material-az91d-die-cast",
    "material-birch-plywood",
    "material-borosilicate-glass",
    "material-brass-cuzn37-sheet",
    "material-brass-cuzn39pb3",
    "material-c45-n-normalised",
    "material-c45-qt",
    "material-concrete-c25-30",
    "material-cr-60-shore-a",
    "material-cu-etp-half-hard-r290-h040",
    "material-cu-of",
    "material-en-ac-42100-alsi7mg0-3-t6",
    "material-en-ac-43000-alsi10mg",
    "material-en-gjl-250",
    "material-en-gjs-400-18",
    "material-en-gjs-500-7",
    "material-epdm-70-shore-a",
    "material-fkm-75-shore-a",
    "material-hdpe",
    "material-mdf",
    "material-mil-hdbk-5j-2024-t3-sheet",
    "material-mil-hdbk-5j-6061-t6-sheet",
    "material-mil-hdbk-5j-7075-t6-sheet",
    "material-mil-hdbk-5j-aisi-4130-sheet",
    "material-mil-hdbk-5j-ti-6al-4v-annealed-sheet",
    "material-nbr-70-shore-a",
    "material-nr-60-shore-a",
    "material-pa11-cf-printed",
    "material-pa11-printed",
    "material-pa6",
    "material-pa66",
    "material-pa66-gf30",
    "material-pc",
    "material-pc-printed-generic",
    "material-peek",
    "material-peek-printed-generic",
    "material-pet",
    "material-petg-printed-generic",
    "material-phosphor-bronze-cusn5",
    "material-phosphor-bronze-cusn8",
    "material-pla-plus-printed-generic",
    "material-pla-printed-generic",
    "material-pmma-cast-sheet",
    "material-pom-c",
    "material-pom-h",
    "material-pp-h",
    "material-ptfe",
    "material-pvc-u",
    "material-red-pine",
    "material-resin-standard-sla-msla",
    "material-resin-tough-sla-msla",
    "material-s235jr",
    "material-s275jr",
    "material-s355j2",
    "material-soda-lime-glass",
    "material-titanium-grade-2",
    "material-titanium-grade-5-ti-6al-4v",
    "material-tool-steel-d2",
    "material-tool-steel-h13",
    "material-tool-steel-o1",
    "material-tpu-95a-printed-generic",
    "material-uhmw-pe",
    "material-vmq-60-shore-a",
    "material-white-oak",
    "material-zamak-3",
    "material-zamak-5",
];
/// The rubbers: a density and a Shore A hardness, never a stiffness (a rubber's isn't one number).
const RUBBERS: &[&str] = &[
    "material-cr-60-shore-a",
    "material-epdm-70-shore-a",
    "material-fkm-75-shore-a",
    "material-nbr-70-shore-a",
    "material-nr-60-shore-a",
    "material-vmq-60-shore-a",
];
/// The licence texts a curated card's source may carry.
const US_FEDERAL_WORK: &str = "US federal government work, not under US copyright (17 U.S.C. 105); facts cited.";
const EU_REUSE: &str = "European Commission reuse policy (Decision 2011/833/EU); facts cited.";
/// Hosts a curated value never comes from: their terms forbid reuse, or they copy paid works,
/// or they are pointers only. And the AGPL slicers' repositories.
const REFUSED_SOURCES: &[&str] = &[
    "matweb.com",
    "makeitfrom.com",
    "engineeringtoolbox.com",
    "azom.com",
    "matmatch.com",
    "totalmateria.com",
    "ansys.com",
    "grantadesign.com",
    "matereality.com",
    "ulprospector.com",
    "campusplastics.com",
    "wikipedia.org",
    "scribd.com",
    "github.com/prusa3d/prusaslicer",
    "github.com/softfever/orcaslicer",
    "github.com/bambulab/bambustudio",
    "github.com/ultimaker",
];

/// Every curated entry as the built-in library lists it, with the file it came from.
fn curated_listed(library: &Library) -> Vec<&Listed> {
    library.entries().iter().filter(|l| curated::CURATED.iter().any(|(file, _)| *file == l.label())).collect()
}
fn built_in_library() -> Library {
    scan(&Place::BuiltIn).libraries()[0].clone()
}
/// Each curated entry: its id within the library, its material and its card.
fn curated_cards(library: &Library) -> Vec<(&str, &LibraryMaterial, &solidcraft_doc::physical_material::MaterialCard)> {
    curated_listed(library)
        .into_iter()
        .filter_map(|l| l.entry().ok())
        .map(|e| match &e.definition {
            Definition::Material(m) => {
                let local = e.id.split_once('/').map(|(_, local)| local).unwrap();
                (local, m, m.physical_card.as_ref().unwrap_or_else(|| panic!("{} has no card", e.id)).card())
            }
            Definition::Appearance(_) | Definition::Profile(_) => panic!("{} is not a material", e.id),
        })
        .collect()
}

/// The curated grades, classes, plastics, printing materials and rubbers (#12982): every file
/// becomes a usable entry, under its planned id.
#[test]
fn the_curated_entries_are_all_usable_under_their_ids() {
    let library = built_in_library();
    let listed = curated_listed(&library);
    let refused: Vec<String> = listed.iter().filter_map(|l| l.entry().err().map(|why| format!("{}: {why}", l.label()))).collect();
    assert!(refused.is_empty(), "{refused:#?}");
    let mut ids: Vec<&str> = curated_cards(&library).iter().map(|(id, ..)| *id).collect();
    ids.sort_unstable();
    assert_eq!(ids, CURATED_IDS);
}

/// The old names stay as they are, byte for byte (card 6): what a design names is what it gets.
/// A grade that a generic stands for names the generic in its `similar_to`.
#[test]
fn the_old_built_in_materials_keep_their_bytes_and_no_curated_name_takes_one() {
    let library = built_in_library();
    let old: Vec<(&str, &str)> = library
        .entries()
        .iter()
        .filter_map(|l| l.entry().ok())
        .filter(|e| e.provenance.source_url.as_deref() == Some(OLD_MATERIALS))
        .map(|e| (e.id.as_str(), e.revision.as_str()))
        .collect();
    assert_eq!(old, OLD_REVISIONS);
    let key = |name: &str| name.trim().to_lowercase();
    let mut names: Vec<String> = solidcraft_doc::MATERIALS.iter().map(|(name, ..)| key(name)).collect();
    for (id, material, card) in curated_cards(&library) {
        assert_eq!(material.name, card.designation, "{id}: the name is the card's designation");
        assert!(!names.contains(&key(&material.name)), "{id}: `{}` is taken", material.name);
        names.push(key(&material.name));
    }
    let similar = |old: &str| curated_cards(&library).iter().filter(|(.., card)| card.similar_to.iter().any(|s| s == old)).count();
    for (old, ..) in solidcraft_doc::MATERIALS.iter().filter(|(name, ..)| *name != solidcraft_doc::DEFAULT_MATERIAL) {
        let wanted = usize::from(!NO_GRADE_YET.contains(old));
        assert_eq!(similar(old), wanted, "{wanted} grade names `{old}` in similar_to");
    }
}
/// Old names no curated grade stands for yet: the grade's card has no density from a usable public
/// page, so it is held back.
const NO_GRADE_YET: &[&str] = &[];
/// The 14 old entries' ids and revisions as they were before the curated entries. A revision hashes the
/// entry's provenance too, so these follow the table's path (`crates/doc/embedded/...` since main's
/// asset move); the values in them are unchanged.
const OLD_REVISIONS: &[(&str, &str)] = &[
    ("solidcraft.builtin/material-default", "ebfbe86dae32d0761c399d76ac653d156485050683126dbe5854f4e3aae38c8d"),
    ("solidcraft.builtin/material-steel", "e4a342975e5bafb4342a9901dd3bf48e39b350f4e8d3b4c4ed42b30fedc52d83"),
    ("solidcraft.builtin/material-stainless-steel", "8b8e2a4322a296e8e3b4c808f23c57e1667eaa0407aa175f6b06d3e87c1314f8"),
    ("solidcraft.builtin/material-aluminum", "b4b5ba53718115da3853cbf3a5464d5be5a89b7b732ad56efeb38011710c98b7"),
    ("solidcraft.builtin/material-brass", "57f74da954a75a4dbc0650b9eeac0ca6e0f7830a048a41d55b3f574eed746b58"),
    ("solidcraft.builtin/material-copper", "4f03603879dd8ae67af7c0fb9fbe759f43111c4f58efe499d7e80ca97dae7357"),
    ("solidcraft.builtin/material-titanium", "5ff25f10dc00146b9bcc09bfe46065d7570105d0481171cdff80c0af6e6bd7a6"),
    ("solidcraft.builtin/material-cast-iron", "06cb885c5228ac9c1b07ef0e2b2e22614c498594f79533550d84cfe40253b700"),
    ("solidcraft.builtin/material-abs-plastic", "0d55b200b4fe150909f83d3c4a2645799c0bf285c696d8fac6a4697aa028ed47"),
    ("solidcraft.builtin/material-pla", "c8e2d18abf9e87be44c7d9b5dc24a70e55399a5b9c10b3fea269797e83d83110"),
    ("solidcraft.builtin/material-nylon", "a586d90cb33e9f97351f09ef0d07223f3d6b3ef9bc6126af64ca8b5a0b4a0ccf"),
    ("solidcraft.builtin/material-polycarbonate", "62033e9ffba5ce446fa522e76550a33dd8c57478f59ab3dfa01662c24036ff7f"),
    ("solidcraft.builtin/material-oak", "1ee586db279fcda58ef538bc2109df57a56f4c48bfa17b3e520a3237b48cee82"),
    ("solidcraft.builtin/material-glass", "6ac1cbcc10b52f86048bc56d3baf7f0397554c66a43a8cdc12a00fb56d0689a6"),
];

/// Every curated value says what it promises, where it holds and where it was read, and the entry
/// takes its density and look from one place each.
#[test]
fn every_curated_card_is_complete_and_cites_a_usable_public_source() {
    use solidcraft_doc::physical_material::{PropertyData, SourceKind};
    let library = built_in_library();
    for (id, material, card) in curated_cards(&library) {
        let validation = card.validate().unwrap_or_else(|e| panic!("{id}: {e}"));
        // Schema 2, or the newer schema a card needs, such as 3 for the handbook design values (#27576).
        assert_eq!(card.schema_version, card.needed_version().max(2), "{id}");
        for property in &card.properties {
            let label = property.label();
            // A temperature only where the page prints one: the card reports a missing one
            // (`missing_condition_fields`) rather than claim a room temperature the page never gave.
            let state = property.conditions.state.as_deref().unwrap_or_else(|| panic!("{id}: {label} needs a state"));
            // A basis only where the page prints one, and the state says when it doesn't: the
            // card reports the value as `unspecified_basis` rather than guess Typical.
            let unstated = state.contains("basis not stated on the page");
            assert_eq!(property.basis.is_none(), unstated, "{id}: {label}: basis {:?}, state `{state}`", property.basis);
        }
        assert_eq!(validation.unspecified_basis.len(), card.properties.iter().filter(|p| p.basis.is_none()).count(), "{id}");
        for source in &card.sources {
            assert_eq!(source.kind, SourceKind::PublicReference, "{id}: {}", source.id);
            let license = source.license.as_deref().unwrap_or_else(|| panic!("{id}: {} has no licence", source.id));
            let cited = license.starts_with("Facts cited from ") && license.ends_with("; the page is not copied or redistributed.");
            assert!(cited || license == US_FEDERAL_WORK || license == EU_REUSE, "{id}: {} licence `{license}`", source.id);
            let reference = source.reference.as_deref().unwrap_or_else(|| panic!("{id}: {} has no link", source.id)).to_lowercase();
            assert!(reference.starts_with("https://"), "{id}: {reference}");
            let at = reference.trim_start_matches("https://");
            let host = at.split('/').next().unwrap();
            for refused in REFUSED_SOURCES {
                let hit = if refused.contains('/') { at.starts_with(refused) } else { host == *refused || host.ends_with(&format!(".{refused}")) };
                assert!(!hit, "{id}: {} cites {refused}", source.id);
            }
        }
        let density = card.properties.iter().find_map(|p| match p.data {
            PropertyData::Density { kg_m3 } => Some(kg_m3),
            _ => None,
        });
        assert_eq!(Some(material.density_g_cm3), density.map(|d| d / 1000.0), "{id}: the density is the card's");
        let file = curated::CURATED.iter().find(|(file, _)| file.strip_suffix(".json") == Some(id)).map(|(_, json)| *json).unwrap();
        let look = serde_json::from_str::<Value>(file).unwrap()["look"].as_str().map(str::to_string);
        let built_in =
            look.map(|look| match library.entries().iter().filter_map(|l| l.entry().ok()).find(|e| e.id == format!("{BUILT_IN_ID}/{look}")) {
                Some(Entry { definition: Definition::Appearance(look), .. }) => look.clone(),
                _ => panic!("{id}: no built-in appearance {look}"),
            });
        assert_eq!(material.appearance, built_in, "{id}: the look is the built-in appearance's");
    }
}

/// Rubbers carry a density and a Shore A hardness and no stiffness. Printed materials give their
/// strengths and moduli by direction, from a sheet whose title names its version.
#[test]
fn rubbers_have_no_stiffness_and_printed_values_have_a_direction() {
    use solidcraft_doc::physical_material::{HardnessScale, PropertyData};
    let library = built_in_library();
    let cards = curated_cards(&library);
    for rubber in RUBBERS {
        let (.., card) = cards.iter().find(|(id, ..)| id == rubber).unwrap_or_else(|| panic!("{rubber} is missing"));
        let has = |f: &dyn Fn(&PropertyData) -> bool| card.properties.iter().any(|p| f(&p.data));
        assert!(has(&|d| matches!(d, PropertyData::Density { .. })), "{rubber}");
        assert!(has(&|d| matches!(d, PropertyData::Hardness { scale: HardnessScale::ShoreA, .. })), "{rubber}");
        assert!(
            !has(&|d| matches!(d, PropertyData::Elasticity { .. } | PropertyData::TensileModulus { .. } | PropertyData::FlexuralModulus { .. })),
            "{rubber}"
        );
    }
    for (id, _, card) in cards.iter().filter(|(id, ..)| id.ends_with("-printed-generic")) {
        for property in &card.properties {
            let directed = matches!(
                property.data,
                PropertyData::TensileStrength { .. }
                    | PropertyData::YieldStrength { .. }
                    | PropertyData::TensileModulus { .. }
                    | PropertyData::FlexuralStrength { .. }
                    | PropertyData::FlexuralModulus { .. }
                    | PropertyData::ElongationBreak { .. }
            );
            assert!(!directed || property.conditions.direction.is_some(), "{id}: {} has no direction", property.label());
        }
        for source in &card.sources {
            let title = source.title.to_lowercase();
            // A version, or what the sheet prints instead: its revision date or its document code.
            let versioned =
                title.split(|c: char| c.is_whitespace() || c == ',').any(|w| w.len() > 1 && w.starts_with('v') && w.as_bytes()[1].is_ascii_digit());
            let dated = title.contains("revision date") || title.contains("document code");
            assert!(versioned || dated, "{id}: `{}` names no version, revision date or document code", source.title);
        }
    }
}

/// A value measured in one direction says so in its structured `direction`, never only in its
/// state text; a thermal value measured lengthwise (`long.`) is not written on all three axes;
/// and an Rp0.2 is a yield strength, not a fastener's proof stress.
#[test]
fn a_value_measured_one_way_names_its_direction_and_rp02_is_a_yield_strength() {
    use solidcraft_doc::physical_material::PropertyData;
    let library = built_in_library();
    let cards = curated_cards(&library);
    assert!(!cards.is_empty());
    for (id, _, card) in &cards {
        for property in &card.properties {
            let state = property.conditions.state.as_deref().unwrap_or_default().to_lowercase();
            let label = property.label();
            let one_way = ["transverse", "parallel to grain", "horizontal", "long."].iter().any(|w| state.contains(w))
                && !state.contains("parallel and perpendicular");
            match property.data {
                PropertyData::ThermalExpansion { .. } | PropertyData::ThermalConductivity { .. } => {
                    assert!(!one_way, "{id}: {label} is measured one way but written on every axis: {state}")
                }
                PropertyData::ProofStress { .. } => assert!(!state.contains("rp0"), "{id}: {label} is an Rp0.2, a yield strength"),
                _ => assert!(!one_way || property.conditions.direction.is_some(), "{id}: {label} says its direction only in its state: {state}"),
            }
        }
    }
}

/// Values a page prints in US units are converted exactly: each converts back to the printed number.
#[test]
fn values_printed_in_us_units_convert_back_to_the_printed_number() {
    use solidcraft_doc::physical_material::PropertyData;
    /// kg/m³ per lb/in³ and per lb/ft³, W/(m·K) per international table BTU/(h·ft·°F), and per K per µin/(in·°F).
    const LB_IN3: f64 = 0.453_592_37 / (0.0254 * 0.0254 * 0.0254);
    const LB_FT3: f64 = 0.453_592_37 / (0.3048 * 0.3048 * 0.3048);
    const BTU_IT: f64 = 1_055.055_852_62 / (3600.0 * 0.3048 * 5.0 / 9.0);
    const UIN_F: f64 = 1.8e-6;
    fn density(d: &PropertyData) -> Option<f64> {
        if let PropertyData::Density { kg_m3 } = d { Some(*kg_m3) } else { None }
    }
    fn conductivity(d: &PropertyData) -> Option<f64> {
        if let PropertyData::ThermalConductivity { w_m_k, .. } = d { Some(w_m_k[0]) } else { None }
    }
    fn expansion(d: &PropertyData) -> Option<f64> {
        if let PropertyData::ThermalExpansion { per_k, .. } = d { Some(per_k[0]) } else { None }
    }
    let library = built_in_library();
    let cards = curated_cards(&library);
    for (id, pick, factor, printed) in [
        ("material-az91d-die-cast", density as fn(&PropertyData) -> Option<f64>, LB_IN3, 0.066),
        ("material-az91d-die-cast", conductivity, BTU_IT, 41.8),
        ("material-az91d-die-cast", expansion, UIN_F, 14.0),
        ("material-zamak-3", conductivity, BTU_IT, 65.3),
        ("material-zamak-5", conductivity, BTU_IT, 62.9),
        ("material-5052-h32", density, LB_IN3, 0.097),
        ("material-5052-h32", expansion, UIN_F, 13.2),
        ("material-white-oak", density, LB_FT3, 46.8),
        ("material-red-pine", density, LB_FT3, 31.4),
    ] {
        let (.., card) = cards.iter().find(|(found, ..)| *found == id).unwrap_or_else(|| panic!("{id} is missing"));
        let value = card.properties.iter().find_map(|p| pick(&p.data)).unwrap_or_else(|| panic!("{id}: no such value"));
        let back = value / factor;
        assert!((back - printed).abs() <= 1e-12 * printed, "{id}: {back} is not the printed {printed}");
    }
}

/// The MIL-HDBK-5J cards (#27576) keep the handbook's own rules. Each value cites its table and
/// page, holds for one product form and thickness range, and converts back to the number the table
/// prints. Within a card, an A-basis value is at most the B-basis value of the same row, a yield
/// value is at most its ultimate, and the values the handbook prints are pinned at a few places.
#[test]
fn the_mil_hdbk_5j_cards_keep_the_handbooks_rules() {
    use solidcraft_doc::physical_material::{Basis, Elasticity, ProductForm, PropertyData};
    /// Pa per ksi and kg/m³ per lb/in³, both exact by definition.
    const KSI: f64 = 1000.0 * 0.453_592_37 * 9.806_65 / (0.0254 * 0.0254);
    const LB_IN3: f64 = 0.453_592_37 / (0.0254 * 0.0254 * 0.0254);
    let close = |a: f64, b: f64| (a - b).abs() <= 1e-12 * b.abs();
    let library = built_in_library();
    let cards: Vec<_> = curated_cards(&library).into_iter().filter(|(id, ..)| id.starts_with("material-mil-hdbk-5j-")).collect();
    assert_eq!(cards.len(), 5);
    // (kind, direction, edge distance, basis) -> value in ksi
    let ksi = |card: &solidcraft_doc::physical_material::MaterialCard, kind: &str, label: &str| -> Option<f64> {
        card.properties.iter().find(|p| p.data.kind() == kind && p.label() == label).and_then(|p| match p.data {
            PropertyData::TensileStrength { pa }
            | PropertyData::YieldStrength { pa }
            | PropertyData::CompressiveYieldStrength { pa }
            | PropertyData::ShearStrength { pa }
            | PropertyData::BearingUltimateStrength { pa, .. }
            | PropertyData::BearingYieldStrength { pa, .. } => Some(pa / KSI),
            _ => None,
        })
    };
    for (id, _, card) in &cards {
        assert_eq!(card.schema_version, 3, "{id}");
        assert!(
            card.sources.len() == 1 && card.sources[0].id == "MIL-HDBK-5J" && card.sources[0].license.as_deref() == Some(US_FEDERAL_WORK),
            "{id}"
        );
        assert!(card.designation.ends_with("(MIL-HDBK-5J)"), "{id}");
        for p in &card.properties {
            let label = p.label();
            let c = &p.conditions;
            let state = c.state.as_deref().unwrap_or_default();
            assert!(state.starts_with("Table ") && state.contains(", page "), "{id}: {label} cites no table and page: {state}");
            // The state is the citation and the printed number only: the form, thickness and
            // basis it holds for are in their own fields, never repeated as text.
            let (cite, printed) = state.split_once("; ").unwrap_or_else(|| panic!("{id}: {label}: {state}"));
            assert!(printed.starts_with("printed ") && !printed.contains(';'), "{id}: {label}: {state}");
            assert!(
                cite.contains(" row") && !cite.contains(" in.") && !cite.contains("sheet"),
                "{id}: {label} repeats its form or thickness: {state}"
            );
            assert_eq!(c.product_form, Some(ProductForm::Sheet), "{id}: {label}");
            assert!(c.thickness_max_m.is_some(), "{id}: {label} has no thickness range");
            // Every strength the handbook prints is a whole number of ksi.
            if let Some(value) = ksi(card, p.data.kind(), &label) {
                assert!(close(value, value.round()) && value.round() > 0.0, "{id}: {label} is {value} ksi");
            }
        }
        for p in card.properties.iter().filter(|p| p.basis == Some(Basis::ABasis)) {
            let a = p.label();
            let b = a.replace(":a_basis", ":b_basis");
            if let (Some(a_value), Some(b_value)) = (ksi(card, p.data.kind(), &a), ksi(card, p.data.kind(), &b)) {
                assert!(a_value <= b_value, "{id}: {a} {a_value} is above {b} {b_value}");
            }
        }
        for (yield_kind, ultimate_kind) in [("yield_strength", "tensile_strength"), ("bearing_yield_strength", "bearing_ultimate_strength")] {
            for p in card.properties.iter().filter(|p| p.data.kind() == yield_kind) {
                let y = p.label();
                let u = y.replacen(yield_kind, ultimate_kind, 1);
                let (y_value, u_value) = (ksi(card, yield_kind, &y).unwrap(), ksi(card, ultimate_kind, &u).unwrap_or(f64::INFINITY));
                assert!(y_value <= u_value, "{id}: {y} {y_value} is above {u} {u_value}");
            }
        }
    }
    let card = |id: &str| cards.iter().find(|(found, ..)| *found == id).map(|(.., card)| *card).unwrap_or_else(|| panic!("{id} is missing"));
    // Printed values, read from the tables: Table 3.6.2.0(b1), 5.4.1.0(b) and 2.3.1.0(c1).
    let al = card("material-mil-hdbk-5j-6061-t6-sheet");
    assert_eq!(ksi(al, "tensile_strength", "tensile_strength:long_transverse:a_basis").map(f64::round), Some(42.0));
    assert_eq!(ksi(al, "compressive_yield_strength", "compressive_yield_strength:longitudinal:b_basis").map(f64::round), Some(37.0));
    assert_eq!(ksi(al, "bearing_ultimate_strength", "bearing_ultimate_strength:e_d_2:b_basis").map(f64::round), Some(90.0));
    let ti = card("material-mil-hdbk-5j-ti-6al-4v-annealed-sheet");
    let e = ti.properties.iter().find_map(|p| match &p.data {
        PropertyData::Elasticity { model: Elasticity::Isotropic { young_modulus_pa, poisson_ratio } } => Some((*young_modulus_pa, *poisson_ratio)),
        _ => None,
    });
    assert!(e.is_some_and(|(e, nu)| close(e, 16.0e3 * KSI) && nu == 0.31), "{e:?}");
    // Table 5.4.1.0(b) prints G beside E and Poisson's ratio, which imply 6.11 x 10^3 ksi.
    let g = ti.properties.iter().find_map(|p| if let PropertyData::ShearModulus { pa } = p.data { Some(pa) } else { None });
    assert!(g.is_some_and(|g| close(g, 6.2e3 * KSI)), "{g:?}");
    // The elongation holds for the thinner sheet only: the handbook gives 10 % from 0.063 in.
    let elongation = ti.properties.iter().find(|p| matches!(p.data, PropertyData::ElongationBreak { .. })).unwrap();
    assert!(close(elongation.conditions.thickness_max_m.unwrap(), 0.062 * 0.0254));
    let steel = card("material-mil-hdbk-5j-aisi-4130-sheet");
    let density = steel.properties.iter().find_map(|p| if let PropertyData::Density { kg_m3 } = p.data { Some(kg_m3) } else { None });
    assert!(density.is_some_and(|d| close(d, 0.283 * LB_IN3)), "{density:?}");
    assert_eq!(ksi(steel, "tensile_strength", "tensile_strength:minimum").map(f64::round), Some(95.0));
}

/// A card quotes its source only in short passages, such as a label or a column heading. Anything
/// longer is put in our own words. Quote marks come in pairs, so a stray one can't hide a quote.
#[test]
fn a_card_quotes_its_source_only_in_short_passages() {
    const MOST_WORDS: usize = 12;
    let library = built_in_library();
    for (id, _, card) in curated_cards(&library) {
        let states = card.properties.iter().filter_map(|p| p.conditions.state.as_deref());
        for text in card.description.as_deref().into_iter().chain(states) {
            let parts: Vec<&str> = text.split('"').collect();
            assert!(parts.len() % 2 == 1, "{id}: an unpaired quote mark in `{text}`");
            for quote in parts.iter().skip(1).step_by(2) {
                let words = quote.split_whitespace().count();
                assert!(words <= MOST_WORDS, "{id}: a {words}-word quote: \"{quote}\"");
            }
        }
    }
}

/// The list and the folder agree: each file in `crates/io/inputs/assets/materials/curated/` is listed once, in
/// order, under its own id, with its own contents.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_curated_list_names_every_file_in_its_folder() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("inputs/assets/materials/curated");
    let mut files: Vec<String> =
        std::fs::read_dir(&dir).map_or_else(|_| Vec::new(), |d| d.map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect());
    files.sort_unstable();
    let listed: Vec<&str> = curated::CURATED.iter().map(|(file, _)| *file).collect();
    assert_eq!(listed, files.iter().map(String::as_str).collect::<Vec<_>>(), "sorted, once each");
    for (file, json) in curated::CURATED {
        assert_eq!(std::fs::read_to_string(dir.join(file)).unwrap(), *json, "{file}");
        let id = serde_json::from_str::<Value>(json).unwrap()["id"].as_str().map(|id| format!("{id}.json"));
        assert_eq!(id.as_deref(), Some(*file), "a curated file is named after its id");
    }
}

/// A link inside a place is never followed: a library can't reach files outside it.
#[cfg(unix)]
#[test]
fn links_inside_a_place_are_not_followed() {
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("outside");
    shop(&outside, "user.outside");
    let lib = dir.path().join("places/lib");
    shop(&lib, ID);
    std::os::unix::fs::symlink(outside.join("materials/PLA.json"), lib.join("materials/linked.json")).unwrap();
    // A link named `appearances` is not the library's appearances folder.
    std::fs::remove_dir_all(lib.join("appearances")).unwrap();
    std::os::unix::fs::symlink(outside.join("appearances"), lib.join("appearances")).unwrap();
    std::os::unix::fs::symlink(&outside, dir.path().join("places/linked library")).unwrap();
    let found = scan(&Place::Folder(path(&dir.path().join("places"))));
    assert_eq!(found.libraries().len(), 1, "the linked library folder is not one of the place's");
    let library = &found.libraries()[0];
    assert!(library.entries().iter().all(|l| l.label() != "linked.json"));
    assert!(library.entries().iter().all(|l| l.kind() == Kind::Material), "the linked appearances folder is not read");
}

/// A library place follows the network rules a design's links follow.
#[test]
fn a_library_place_on_a_network_location_is_refused() {
    let calls = crate::vfs::file_calls();
    for place in [Place::Library(r"\\evil.example\lib".into()), Place::Folder(r"\\evil.example\libs".into())] {
        let found = scan(&place);
        let reason = match found.status() {
            Status::Unavailable(reason) => reason.to_string(),
            Status::Available => String::new(),
        };
        assert!(reason.contains(r"network location \\evil.example"), "{place:?}: {reason}");
        assert!(found.libraries().is_empty(), "{place:?}");
    }
    assert_eq!(crate::vfs::file_calls(), calls);
}

/// Only Windows opens a network folder by its `\\host\share` name. Elsewhere that text is a
/// relative path, so a place spelled so is refused there, named by its host, before any read.
#[test]
fn a_network_folders_windows_name_is_a_place_only_on_windows() {
    let why = place_refusal(r"\\nas.example\lib");
    assert_eq!(why.is_none(), cfg!(windows), "{why:?}");
    assert!(why.is_none_or(|why| why.contains(r"network location \\nas.example")));
}

/// Seeded fuzz (the readers' mutations, #469): hostile place lists and hostile library files. Nothing
/// panics, every cap holds, and every bad input is reported with its reason: a place that can't be
/// read is listed with why, and every entry file that is there is listed, used or refused.
#[test]
fn hostile_place_lists_and_library_files_are_refused_with_a_reason() {
    // Place lists: seeded edits over awkward folder names, from lists of 0, 1, 64 and 65 places.
    let long = format!("/lib/{}", "n".repeat(5_000));
    let names = ["/lib/a", "/lib/a/", "/LIB/A", r"C:\Lib", "c:/lib/", "", " ", "/lib/a/../a", "/lib/ünï cödé", "/lib/\u{202e}txt", long.as_str()];
    let built_in = Arc::new(scan(&Place::BuiltIn));
    let mut seed = 0x0012_9820_5eed_u64;
    let mut next = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let keys = |rows: &[PlaceRow]| {
        let mut keys: Vec<String> = rows.iter().filter_map(|r| r.place.path().map(place_key)).collect();
        keys.sort_unstable();
        keys
    };
    for start in [0, 1, MAX_PLACES, MAX_PLACES + 1] {
        let mut rows: Vec<PlaceRow> = (0..start).map(|i| row(Place::Library(format!("/many/{i}")))).collect();
        for step in 0..2_000 {
            let path = format!("{}{}", names[next(names.len())], ["", "/x", "/0", "/1"][next(4)]);
            let place = if next(2) == 0 { Place::Library(path.clone()) } else { Place::Folder(path.clone()) };
            let at = (next(2) == 0).then(|| next(MAX_PLACES + 3));
            let edit = match next(3) {
                0 => PlaceEdit::Add { row: PlaceRow { place, read_only: next(2) == 0 }, at },
                1 => PlaceEdit::Remove { path: path.clone() },
                _ => PlaceEdit::Set { path: path.clone(), read_only: Some(next(2) == 0), at },
            };
            let case = format!("start {start}, step {step}: {edit:?}");
            match Libraries::new(Arc::clone(&built_in), None, rows.clone(), &[], &[]).edit(&edit) {
                Err(why) => assert!(!why.is_empty(), "{case}: refused with no reason"),
                Ok(after) => {
                    assert!(after.len() <= rows.len() || after.len() <= MAX_PLACES, "{case}: {} places", after.len());
                    let mut unique = keys(&after);
                    unique.dedup();
                    assert_eq!(unique.len(), after.len(), "{case}: a folder listed twice");
                    let listed = keys(&after).contains(&place_key(&path));
                    assert_eq!(listed, !matches!(edit, PlaceEdit::Remove { .. }), "{case}");
                    rows = after;
                }
            }
        }
    }

    // Places that can't be read: each is listed with its reason, never an empty success.
    let dir = tempfile::tempdir().unwrap();
    put(&dir.path().join("a file"), b"not a folder");
    for folder in [
        path(&dir.path().join("missing")),
        path(&dir.path().join("a file")),
        path(&dir.path().join("n".repeat(300))),
        String::new(),
        "relative/lib".into(),
    ] {
        for place in [Place::Library(folder.clone()), Place::Folder(folder.clone())] {
            let found = scan(&place);
            assert!(!unavailable(found.status()).to_string().is_empty(), "{place:?}");
            assert!(found.libraries().is_empty(), "{place:?}");
        }
    }
    // Never read from wherever SolidCraft started: an empty or relative folder is refused by its text.
    for folder in ["", "relative/lib"] {
        let why = Reason::Unreadable("a library place needs an absolute path".into());
        assert_eq!(unavailable(scan(&Place::Library(folder.into())).status()), why, "{folder:?}");
    }
    let odd = dir.path().join("ünï cödé lib");
    shop(&odd, ID);
    assert_eq!(library_at(&odd).entries().iter().filter(|l| l.entry().is_ok()).count(), 3, "an odd folder name reads");

    // A folder place at its cap: 64 subfolders are read, 65 are refused as over it, not cut short.
    let many = dir.path().join("many");
    for i in 0..LIMITS.libraries_per_folder {
        std::fs::create_dir_all(many.join(format!("{i:02}"))).unwrap();
    }
    shop(&many.join("00"), "user.zero");
    assert_eq!(scan(&Place::Folder(path(&many))).libraries().len(), 1);
    std::fs::create_dir_all(many.join("64")).unwrap();
    let limit = LIMITS.libraries_per_folder as u64;
    assert_eq!(unavailable(scan(&Place::Folder(path(&many))).status()), Reason::OverLimit { cap: Cap::LibrariesPerFolder, limit });

    // Lies the mutations rarely make: each entry is refused with its reason, the rest still read.
    let lib = dir.path().join("lies");
    shop(&lib, ID);
    let m = lib.join("materials");
    let mut huge = serde_json::to_value(material(ID, "huge", "Huge", 1.0)).unwrap();
    huge["definition"]["value"]["density_g_cm3"] = json!(f64::MAX);
    huge["definition"]["value"]["physical_card"] = json!(0);
    let huge = serde_json::to_string(&huge).unwrap();
    let overflow = huge.replace("1.7976931348623157e+308", "1e400");
    let deep = huge.replace("\"physical_card\":0", &format!("\"physical_card\":{}{}", "[".repeat(100_000), "]".repeat(100_000)));
    assert!(overflow != huge && deep != huge, "{huge}");
    put(&m.join("empty.json"), b"");
    put(&m.join("deep.json"), deep);
    put(&m.join("huge.json"), &huge);
    put(&m.join("overflow.json"), overflow);
    put(&m.join("big.json"), vec![b' '; LIMITS.entry_bytes as usize + 1]);
    let library = library_at(&lib);
    for label in ["empty.json", "deep.json", "huge.json", "overflow.json", "big.json"] {
        assert!(!refused(&library, label).to_string().is_empty(), "{label}");
    }
    assert_eq!(refused(&library, "big.json"), &Reason::OverLimit { cap: Cap::EntryBytes, limit: LIMITS.entry_bytes });
    assert_eq!(library.entries().iter().filter(|l| l.entry().is_ok()).count(), 3);
    // The same library id in two places: the set flags the later one.
    let twin = dir.path().join("twin");
    shop(&twin, ID);
    let set = Set::new(vec![scan(&Place::Library(path(&lib))), scan(&Place::Library(path(&twin)))]);
    assert!(matches!(set.libraries().nth(1), Some((_, Status::Unavailable(Reason::DuplicateId { .. })))));

    // Mutated manifests and entry files: each case reads or is refused with its reason, and every
    // entry file that is there is listed.
    let fuzz = dir.path().join("fuzz");
    shop(&fuzz, ID);
    let on_disk = || {
        let mut labels: Vec<String> = ["materials", "appearances"]
            .iter()
            .flat_map(|kind| std::fs::read_dir(fuzz.join(kind)).unwrap())
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        labels.sort_unstable();
        labels
    };
    for (file, seed) in [("Shop.sclibrary.json", 0x5c1), ("materials/PLA.json", 0x5c2), ("appearances/Blue.json", 0x5c3)] {
        // A damaged entry file is that entry's problem only: its library stays available.
        let entry_file = !file.ends_with(MANIFEST_SUFFIX);
        let file = fuzz.join(file);
        let good = std::fs::read(&file).unwrap();
        solidcraft_testkit::survives(&path(&file), &solidcraft_testkit::mutations(&good, true, seed), 2 * LIMITS.entries_per_kind, |bytes| {
            put(&file, bytes);
            let found = scan(&Place::Library(path(&fuzz)));
            let Some(library) = found.libraries().first() else {
                assert!(!unavailable(found.status()).to_string().is_empty());
                return None;
            };
            if let Status::Unavailable(why) = library.status() {
                assert!(!why.to_string().is_empty());
                assert!(!entry_file, "a damaged entry file made its library unavailable: {why}");
                return None;
            }
            let mut labels: Vec<String> = library.entries().iter().map(|l| l.label().to_string()).collect();
            labels.sort_unstable();
            assert_eq!(labels, on_disk(), "every entry file is listed, used or refused");
            Some(labels.len())
        });
        put(&file, &good);
    }

    // Writes with hostile names: each is refused with a reason, or reads back as it was written.
    let writes = dir.path().join("writes");
    shop(&writes, ID);
    let mut libraries = libraries_of(vec![row(Place::Library(path(&writes)))]);
    for name in names.iter().chain(["CON", "..", "a/b", "\u{202e}gpj.exe", "~1", "Steel", "steel"].iter()) {
        let definition = Definition::Material(LibraryMaterial { name: name.to_string(), density_g_cm3: 1.0, appearance: None, physical_card: None });
        match libraries.add_entry(ID, definition.clone(), Provenance::default()) {
            Err(why) => assert!(!why.is_empty(), "{name:?}"),
            Ok((next, written)) => {
                let entry = next.set().get(written.entry.as_deref().unwrap_or_default()).unwrap_or_else(|| panic!("{name:?}: {written:?}"));
                assert_eq!(entry.definition, definition, "{name:?}");
                assert!(writes.join(&written.file).is_file(), "{name:?}: {written:?}");
                libraries = next;
            }
        }
    }
}
/// The libraries of `rows`, each place scanned, as a session holds them.
fn libraries_of(rows: Vec<PlaceRow>) -> Libraries {
    let scans: Vec<Arc<Scanned>> = rows.iter().map(|r| Arc::new(scan(&r.place))).collect();
    Libraries::new(Arc::new(scan(&Place::BuiltIn)), None, rows, &scans, &[])
}
fn library_in<'a>(libraries: &'a Libraries, id: &str) -> Option<&'a Library> {
    libraries.set().libraries().find(|(l, _)| l.id() == Some(id)).map(|(l, _)| l)
}
fn steel(density: f64) -> Definition {
    Definition::Material(LibraryMaterial { name: "Steel".into(), density_g_cm3: density, appearance: None, physical_card: None })
}

/// A new library gets a folder of its own in a folder place, or takes an empty library place, and
/// the next command finds it. A name made twice gets a second folder and id, never the first's.
#[test]
fn a_new_library_is_made_in_its_own_folder_and_read_back_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let place = path(&dir.path().join("libraries"));
    let libraries = libraries_of(vec![row(Place::Folder(place.clone()))]);
    let (libraries, made) = libraries.create_library(&place, "Shop", Provenance::default()).unwrap();
    let expected = write::Written { library: "user.shop".into(), entry: None, revision: None, file: "Shop.sclibrary.json".into() };
    assert_eq!(made, expected);
    let folder = dir.path().join("libraries").join("Shop");
    assert!(folder.join("Shop.sclibrary.json").is_file() && folder.join("materials").is_dir() && folder.join("appearances").is_dir());
    assert_eq!(library_in(&libraries, "user.shop").and_then(Library::folder), Some(path(&folder).as_str()));
    let (libraries, again) = libraries.create_library(&place, "shop", Provenance::default()).unwrap();
    assert_eq!(again.library, "user.shop-2");
    assert!(dir.path().join("libraries/shop (2)/shop.sclibrary.json").is_file());
    assert_eq!(libraries.set().libraries().filter(|(_, s)| **s == Status::Available).count(), 3, "the built-in library and both");

    // A library place: an empty folder becomes the library; a second one there, or a folder with
    // anything in it, is refused.
    let empty = dir.path().join("empty");
    let full = dir.path().join("full");
    std::fs::create_dir_all(&empty).unwrap();
    put(&full.join("notes.txt"), b"someone's folder");
    let places = [&empty, &full].map(|d| row(Place::Library(path(d))));
    let libraries = libraries_of(places.to_vec());
    let (libraries, _) = libraries.create_library(&path(&empty), "Bench", Provenance::default()).unwrap();
    assert!(empty.join("Bench.sclibrary.json").is_file());
    let err = libraries.create_library(&path(&empty), "Other", Provenance::default()).unwrap_err();
    assert!(err.contains("holds a library already"), "{err}");
    let err = libraries.create_library(&path(&full), "Other", Provenance::default()).unwrap_err();
    assert!(err.contains("isn't empty"), "{err}");
    assert_eq!(std::fs::read_dir(&full).unwrap().count(), 1, "nothing written");

    // A create stopped before its manifest leaves only the empty kind folders: trying again works,
    // in the same folder, in a library place and in a folder place.
    let stopped = dir.path().join("stopped");
    for kind in ["materials", "appearances"] {
        std::fs::create_dir_all(stopped.join(kind)).unwrap();
    }
    libraries_of(vec![row(Place::Library(path(&stopped)))]).create_library(&path(&stopped), "Bench", Provenance::default()).unwrap();
    assert!(stopped.join("Bench.sclibrary.json").is_file());
    let again = dir.path().join("again");
    std::fs::create_dir_all(again.join("Bench/materials")).unwrap();
    libraries_of(vec![row(Place::Folder(path(&again)))]).create_library(&path(&again), "Bench", Provenance::default()).unwrap();
    assert!(again.join("Bench/Bench.sclibrary.json").is_file(), "the stopped create's folder, not a second one");

    // Refused before anything is written: a read-only place, a place not listed, a bad name.
    let locked = dir.path().join("locked");
    let libraries = libraries_of(vec![PlaceRow { place: Place::Folder(path(&locked)), read_only: true }]);
    assert!(libraries.create_library(&path(&locked), "Shop", Provenance::default()).unwrap_err().contains("read-only"));
    assert!(!locked.exists());
    assert!(libraries.create_library(&path(&dir.path().join("elsewhere")), "Shop", Provenance::default()).unwrap_err().contains("no place"));
    for name in [String::new(), "n".repeat(129)] {
        assert!(libraries_of(vec![row(Place::Folder(place.clone()))]).create_library(&place, &name, Provenance::default()).is_err(), "{name:?}");
    }
}

/// A write outside the caller's folders is refused before anything is made, and the refusal names
/// the folder once (the folder check's own words, not the path again in front of them).
#[test]
fn a_write_outside_the_callers_folders_names_its_folder_once() {
    // The temporary folder spelled with long names: a caller's folder list refuses Windows short
    // (8.3) names, which `std::env::temp_dir` can give.
    let dir = tempfile::Builder::new().prefix("solidcraft-library-scope-").tempdir_in(crate::vfs::temp_dir()).unwrap();
    let place = dir.path().join("libraries");
    std::fs::create_dir_all(&place).unwrap();
    let libraries = libraries_of(vec![row(Place::Folder(path(&place)))]);
    let elsewhere = crate::vfs::PathScope::new([dir.path().join("elsewhere")]);
    let err = crate::vfs::scoped(Some(elsewhere), || libraries.create_library(&path(&place), "Shop", Provenance::default())).unwrap_err();
    assert!(err.contains("outside the folders"), "{err}");
    assert_eq!(err.matches(path(&place).as_str()).count(), 1, "{err}");
    assert_eq!(std::fs::read_dir(&place).unwrap().count(), 0, "nothing written");
}

/// An entry is added under a new id, changed and removed only from the revision the caller read,
/// and copied with its provenance; a removed file goes to the library's bin, which no scan reads.
#[test]
fn entries_are_added_changed_copied_and_moved_to_the_bin_by_the_revision_read() {
    let dir = tempfile::tempdir().unwrap();
    shop(dir.path(), ID);
    let libraries = libraries_of(vec![row(Place::Library(path(dir.path())))]);
    let (libraries, added) = libraries.add_entry(ID, steel(7.85), Provenance::default()).unwrap();
    assert_eq!((added.entry.as_deref(), added.file.as_str()), (Some("user.shop/material-steel"), "materials/Steel.json"));
    let revision = added.revision.clone().unwrap();
    assert_eq!(libraries.set().get("user.shop/material-steel").map(|e| &e.revision), Some(&revision), "the next command sees it");
    let (libraries, twin) = libraries.add_entry(ID, steel(7.85), Provenance::default()).unwrap();
    assert_eq!((twin.entry.as_deref(), twin.file.as_str()), (Some("user.shop/material-steel-2"), "materials/Steel (2).json"));

    // A change names the revision it was made from: any other is refused, and the file stays.
    let stale = "0".repeat(64);
    let err = libraries.edit_entry("user.shop/material-steel", &stale, steel(7.9), None).unwrap_err();
    assert!(err.contains("changed since it was read"), "{err}");
    let (libraries, edited) = libraries.edit_entry("user.shop/material-steel", &revision, steel(7.9), None).unwrap();
    assert_eq!((edited.entry.as_deref(), edited.file.as_str()), (Some("user.shop/material-steel"), "materials/Steel.json"));
    assert_ne!(edited.revision.as_ref(), Some(&revision), "the id stays, the revision follows the content");
    assert!(libraries.edit_entry("user.shop/material-steel", &revision, steel(8.0), None).is_err(), "the old revision is stale now");
    let blue = look(ID, "x", "Blue").definition;
    let current = edited.revision.clone().unwrap();
    assert!(libraries.edit_entry("user.shop/material-steel", &current, blue, None).unwrap_err().contains("kind can't change"));

    // A copy from the built-in library keeps its definition and provenance, under an id of this library.
    let source = libraries.set().entries().filter(|(l, _)| l.id() == Some(BUILT_IN_ID)).find_map(|(_, e)| e.entry().ok()).unwrap().clone();
    let (libraries, copied) = libraries.copy_entry(&source.id, ID).unwrap();
    let copy = libraries.set().get(copied.entry.as_deref().unwrap()).unwrap();
    assert!(copy.id.starts_with("user.shop/"));
    assert_eq!((&copy.definition, &copy.provenance), (&source.definition, &source.provenance));

    // Removed: into the bin, out of every list. A second file of the same name never replaces it there.
    assert!(libraries.remove_entry("user.shop/material-steel", &revision).unwrap_err().contains("changed since it was read"));
    let (libraries, removed) = libraries.remove_entry("user.shop/material-steel", &current).unwrap();
    assert_eq!(removed.file, format!("{}/materials/Steel.json", write::BIN));
    assert!(!dir.path().join("materials/Steel.json").exists());
    assert!(libraries.set().get("user.shop/material-steel").is_none());
    let (libraries, again) = libraries.add_entry(ID, steel(7.7), Provenance::default()).unwrap();
    assert_eq!(again.file, "materials/Steel.json");
    let (libraries, _) = libraries.remove_entry(again.entry.as_deref().unwrap(), again.revision.as_deref().unwrap()).unwrap();
    let bin = dir.path().join(write::BIN).join("materials");
    assert_eq!(std::fs::read_dir(&bin).unwrap().count(), 2);
    assert!(bin.join("Steel (2).json").is_file());
    // The bin is not a library's: a fresh scan lists only the kind folders.
    let fresh = library_at(dir.path());
    assert_eq!(fresh.entries().len(), library_in(&libraries, ID).unwrap().entries().len());
}

/// A material card file as a pack holds it: the id within its library, a look and the card.
fn card_file(local: &str, look: Option<&str>) -> Value {
    json!({"id": local, "look": look, "card": {
        "schema_version": 2, "designation": "2024-T3 sheet", "family": "metal", "description": "Bare sheet.",
        "sources": [{"id": "s", "title": "Handbook", "kind": "public_reference", "license": null, "reference": null}],
        "properties": [
            {"data": {"kind": "tensile_strength", "pa": 4.4e8}, "source_id": "s", "conditions": {"state": "printed 64 ksi"}, "basis": "a_basis"},
            {"data": {"kind": "density", "kg_m3": 2768.0}, "source_id": "s", "conditions": {"state": "printed 0.100 lb/in.^3"}, "basis": "typical"},
        ],
    }})
}

/// A file in `materials/` may hold a card alone, the shape the built-in cards have: the entry's name
/// and density are the card's, its provenance the library's, and its revision is made when it is read.
#[test]
fn a_card_file_in_a_library_folder_is_an_entry_like_any_other() {
    let dir = tempfile::tempdir().unwrap();
    shop(dir.path(), ID);
    put_json(&dir.path().join("materials/2024.json"), &card_file("al-2024-t3", Some("appearance-aluminum-satin")));
    put_json(&dir.path().join("materials/Plain.json"), &card_file("plain", None));
    let library = library_at(dir.path());
    assert!(library.entries().iter().all(|l| l.entry().is_ok()), "{:?}", library.entries());
    let entry = library.entries().iter().find(|l| l.label() == "2024.json").unwrap().entry().unwrap();
    assert_eq!((entry.id.as_str(), &entry.provenance), ("user.shop/al-2024-t3", &library.header().unwrap().provenance));
    let Definition::Material(material) = &entry.definition else { panic!("a material") };
    assert_eq!((material.name.as_str(), material.density_g_cm3), ("2024-T3 sheet", 2.768));
    assert_eq!(material.physical_card.as_ref().unwrap().card().properties.len(), 2);
    let built_in = built_in_library();
    let satin = built_in.entries().iter().filter_map(|l| l.entry().ok()).find(|e| e.id == "solidcraft.builtin/appearance-aluminum-satin").unwrap();
    assert_eq!(material.appearance.clone().map(Definition::Appearance), Some(satin.definition.clone()));

    // The same content in the catalog's shape is the same entry, revision included.
    let twin = tempfile::tempdir().unwrap();
    shop(twin.path(), ID);
    put_json(&twin.path().join("materials/2024.json"), entry);
    let read = library_at(twin.path());
    assert_eq!(read.entries().iter().find(|l| l.label() == "2024.json").unwrap().entry().unwrap(), entry);
}

/// A card file saved with a byte order mark is the entry it is without one, revision included.
#[test]
fn a_card_file_with_a_byte_order_mark_reads() {
    let dir = tempfile::tempdir().unwrap();
    shop(dir.path(), ID);
    let file = dir.path().join("materials/Card.json");
    let read = || library_at(dir.path()).entries().iter().find(|l| l.label() == "Card.json").unwrap().entry().cloned().map_err(Reason::clone);
    put_json(&file, &card_file("card", None));
    let plain = read().unwrap();
    let marked = [b"\xEF\xBB\xBF".as_slice(), &std::fs::read(&file).unwrap()].concat();
    put(&file, marked);
    assert_eq!(read(), Ok(plain));
}

/// A card names an appearance of its own library first, then a built-in one.
#[test]
fn a_card_file_looks_like_its_librarys_own_appearance_before_a_built_in_one() {
    let dir = tempfile::tempdir().unwrap();
    shop(dir.path(), ID);
    put_json(&dir.path().join("materials/Own.json"), &card_file("own", Some("blue")));
    put_json(&dir.path().join("appearances/Satin.json"), &look(ID, "appearance-aluminum-satin", "Shop satin"));
    put_json(&dir.path().join("materials/Shadow.json"), &card_file("shadow", Some("appearance-aluminum-satin")));
    put_json(&dir.path().join("materials/None.json"), &card_file("none", Some("no-such-look")));
    let library = library_at(dir.path());
    let name = |label: &str| match &library.entries().iter().find(|l| l.label() == label).unwrap().entry().unwrap().definition {
        Definition::Material(m) => m.appearance.as_ref().unwrap().name.clone(),
        Definition::Appearance(_) | Definition::Profile(_) => panic!("a material"),
    };
    assert_eq!((name("Own.json").as_str(), name("Shadow.json").as_str()), ("Blue", "Shop satin"));
    assert!(matches!(refused(&library, "None.json"), Reason::Invalid(why) if why.contains("no-such-look")));
    // Two appearances with one id: neither is used, so neither is the card that names it.
    put_json(&dir.path().join("appearances/Blue 2.json"), &look(ID, "blue", "Blue 2"));
    assert!(matches!(refused(&library_at(dir.path()), "Own.json"), Reason::Invalid(why) if why.contains("blue")));
}

/// A card is refused with the appearance of its own library that it names, whatever is wrong with that
/// appearance: it never gets the built-in one of the same id instead.
#[test]
fn a_card_file_is_refused_with_its_librarys_own_appearance() {
    let reason = |satin: Value, extra: Option<Entry>| {
        let dir = tempfile::tempdir().unwrap();
        shop(dir.path(), ID);
        put_json(&dir.path().join("appearances/Satin.json"), &satin);
        put_json(&dir.path().join("materials/Card.json"), &card_file("card", Some("appearance-aluminum-satin")));
        if let Some(extra) = extra {
            put_json(&dir.path().join("materials/Extra.json"), &extra);
        }
        let library = library_at(dir.path());
        assert!(library.entries().iter().any(|l| l.label() == "Steel S275.json" && l.entry().is_ok()));
        refused(&library, "Card.json").clone()
    };
    let satin = serde_json::to_value(look(ID, "appearance-aluminum-satin", "Shop satin")).unwrap();
    let unusable = Reason::Invalid("this library's appearance appearance-aluminum-satin can't be used".into());
    // Damaged by hand, made by a newer SolidCraft, and refused because a material has its id.
    let mut stale = satin.clone();
    stale["definition"]["value"]["opacity"] = json!(0.5);
    assert_eq!(reason(stale, None), unusable);
    let mut newer = satin.clone();
    newer["definition"]["value"]["finish"] = json!("anodised");
    assert_eq!(reason(newer, None), unusable);
    assert_eq!(reason(satin, Some(material(ID, "appearance-aluminum-satin", "Not a look", 1.0))), unusable);
}

/// A card file that can't be used stays listed with its reason, and the rest of the library reads.
#[test]
fn a_bad_card_file_is_refused_with_its_reason() {
    let dir = tempfile::tempdir().unwrap();
    shop(dir.path(), ID);
    let with = |change: &dyn Fn(&mut Value)| {
        let mut file = card_file("card", None);
        change(&mut file);
        file
    };
    for (label, file) in [
        ("density.json", with(&|f| drop(f["card"]["properties"].as_array_mut().unwrap().pop()))),
        ("id.json", with(&|f| f["id"] = json!("other.library/card"))),
        ("version.json", with(&|f| f["card"]["schema_version"] = json!(1))),
    ] {
        put_json(&dir.path().join("materials").join(label), &file);
    }
    put_json(&dir.path().join("materials/newer.json"), &with(&|f| f["finish"] = json!("anodised")));
    put_json(&dir.path().join("materials/newer kind.json"), &with(&|f| f["card"]["properties"][0]["data"]["kind"] = json!("later_kind")));
    put_json(&dir.path().join("appearances/card.json"), &card_file("elsewhere", None));
    // The same id as the shop's own PLA entry, in the other shape.
    put_json(&dir.path().join("materials/twin.json"), &card_file("pla", None));
    let library = library_at(dir.path());
    assert!(matches!(refused(&library, "density.json"), Reason::Invalid(why) if why.contains("needs a density")));
    assert!(matches!(refused(&library, "id.json"), Reason::Invalid(why) if why.contains("identifier")));
    assert!(matches!(refused(&library, "version.json"), Reason::Invalid(why) if why.contains("schema_version")));
    assert_eq!(refused(&library, "newer.json"), &Reason::NewerFormat);
    assert_eq!(refused(&library, "newer kind.json"), &Reason::NewerFormat);
    assert_eq!(refused(&library, "card.json"), &Reason::WrongKind);
    assert_eq!(refused(&library, "twin.json"), &Reason::DuplicateId { other: "materials/PLA.json".into() });
    assert!(library.entries().iter().any(|l| l.label() == "Steel S275.json" && l.entry().is_ok()));
}

/// A card file's entry is changed, copied and removed like any other, from the revision the caller
/// read; that revision also covers the library's appearance the card names.
#[test]
fn a_card_files_entry_is_edited_copied_and_removed_by_its_revision() {
    let dir = tempfile::tempdir().unwrap();
    let (from, to) = (dir.path().join("from"), dir.path().join("to"));
    shop(&from, ID);
    shop(&to, "user.other");
    for local in ["edited", "removed", "stale"] {
        put_json(&from.join(format!("materials/{local}.json")), &card_file(local, Some("blue")));
    }
    let libraries = libraries_of(vec![row(Place::Library(path(&from))), row(Place::Library(path(&to)))]);
    let revision = |id: &str| libraries.set().get(id).unwrap().revision.clone();
    let stale = revision("user.shop/stale");

    let (after, copied) = libraries.copy_entry("user.shop/edited", "user.other").unwrap();
    let copy = after.set().get(copied.entry.as_deref().unwrap()).unwrap();
    assert_eq!(copy.definition, libraries.set().get("user.shop/edited").unwrap().definition);

    let (after, edited) = libraries.edit_entry("user.shop/edited", &revision("user.shop/edited"), steel(7.9), None).unwrap();
    assert_eq!((edited.entry.as_deref(), edited.file.as_str()), (Some("user.shop/edited"), "materials/edited.json"));
    assert_eq!(after.set().get("user.shop/edited").unwrap().definition, steel(7.9));

    let (after, _) = libraries.remove_entry("user.shop/removed", &revision("user.shop/removed")).unwrap();
    assert!(after.set().get("user.shop/removed").is_none() && !from.join("materials/removed.json").exists());

    // Another program gave the file another id, its content the same: not the entry read either.
    let mut renamed = card_file("stale", Some("blue"));
    renamed["id"] = json!("renamed");
    put_json(&from.join("materials/stale.json"), &renamed);
    let err = libraries.remove_entry("user.shop/stale", &stale).unwrap_err();
    assert!(err.contains("changed since it was read"), "{err}");
    put_json(&from.join("materials/stale.json"), &card_file("stale", Some("blue")));

    // The appearance it names changed behind the session's back: the entry isn't the one read.
    put_json(&from.join("appearances/Blue.json"), &look(ID, "blue", "Navy"));
    let err = libraries.remove_entry("user.shop/stale", &stale).unwrap_err();
    assert!(err.contains("changed since it was read"), "{err}");
    assert!(from.join("materials/stale.json").exists());
}

/// A library with the most materials it can hold still lets one be edited: the new file waiting beside
/// the old one isn't counted as one material too many.
#[test]
fn a_card_files_entry_is_edited_in_a_full_library() {
    let dir = tempfile::tempdir().unwrap();
    put_json(&dir.path().join("Shop.sclibrary.json"), &header(ID));
    put_json(&dir.path().join("materials/card.json"), &card_file("card", None));
    for i in 1..LIMITS.entries_per_kind {
        put_json(&dir.path().join(format!("materials/m{i}.json")), &material(ID, &format!("m{i}"), &format!("M{i}"), 1.0));
    }
    let libraries = libraries_of(vec![row(Place::Library(path(dir.path())))]);
    let revision = libraries.set().get("user.shop/card").unwrap().revision.clone();
    let (after, _) = libraries.edit_entry("user.shop/card", &revision, steel(7.9), None).unwrap();
    assert_eq!(after.set().get("user.shop/card").unwrap().definition, steel(7.9));
    assert_eq!(library_in(&after, ID).unwrap().entries().len(), LIMITS.entries_per_kind);
}

/// Writes go only where they may, and only over the file a scan read: never the built-in library,
/// a read-only place, an unavailable library, a file changed or removed since, nor past a cap.
#[test]
fn writes_refuse_read_only_places_the_built_in_library_and_files_changed_since_they_were_read() {
    let dir = tempfile::tempdir().unwrap();
    let (open, locked, twin) = (dir.path().join("open"), dir.path().join("locked"), dir.path().join("twin"));
    shop(&open, ID);
    shop(&locked, "user.locked");
    shop(&twin, ID);
    let rows =
        vec![row(Place::Library(path(&open))), PlaceRow { place: Place::Library(path(&locked)), read_only: true }, row(Place::Library(path(&twin)))];
    let libraries = libraries_of(rows);
    let files = |d: &Path| std::fs::read_dir(d.join("materials")).unwrap().count();

    assert!(libraries.add_entry("user.locked", steel(7.85), Provenance::default()).unwrap_err().contains("read-only place"));
    assert_eq!(files(&locked), 2);
    assert_eq!(libraries.add_entry(BUILT_IN_ID, steel(7.85), Provenance::default()).unwrap_err(), Reason::BuiltIn.to_string());
    assert!(libraries.add_entry("user.nobody", steel(7.85), Provenance::default()).unwrap_err().contains("no library"));
    // The second library with an id is unavailable, so the first is the one written.
    let (_, written) = libraries.add_entry(ID, steel(7.85), Provenance::default()).unwrap();
    assert_eq!((files(&open), files(&twin)), (3, 2), "{written:?}");

    // Changed or removed behind the session's back: refused, the file as the other writer left it.
    let pla = material(ID, "pla", "PLA", 1.24);
    put_json(&open.join("materials/PLA.json"), &material(ID, "pla", "PLA", 1.3));
    let err = libraries.edit_entry(&pla.id, &pla.revision, steel(1.0), None).unwrap_err();
    assert!(err.contains("changed since it was read"), "{err}");
    assert_eq!(std::fs::read(open.join("materials/PLA.json")).unwrap(), serde_json::to_vec_pretty(&material(ID, "pla", "PLA", 1.3)).unwrap());
    std::fs::remove_file(open.join("materials/PLA.json")).unwrap();
    assert!(libraries.remove_entry(&pla.id, &pla.revision).unwrap_err().contains("removed since it was read"));

    // Changed by another app while the change is written, after the first check: still refused, and
    // the other app's file stays as it left it.
    fn theirs(file: &Path) {
        std::fs::write(file, b"their change").unwrap();
    }
    let s275 = material(ID, "s275", "Steel S275", 7.85);
    crate::safe_write::meanwhile::before_the_last_step(theirs);
    let err = libraries.edit_entry(&s275.id, &s275.revision, steel(1.0), None).unwrap_err();
    assert!(err.contains("changed since it was read"), "{err}");
    assert_eq!(std::fs::read(open.join("materials/Steel S275.json")).unwrap(), b"their change");

    // A write that would take the library past its cap would leave it unavailable: refused. Files a
    // scan refuses still count, as a scan counts every byte it reads.
    let full = dir.path().join("full");
    shop(&full, "user.full");
    let room = |used: u64| (LIMITS.library_bytes - used) as usize;
    let used = || library_in(&libraries_of(vec![row(Place::Library(path(&full)))]), "user.full").unwrap().bytes;
    for i in 0..15 {
        put(&full.join(format!("materials/pad-{i:02}.json")), vec![b' '; LIMITS.entry_bytes as usize]);
    }
    put(&full.join("materials/pad-last.json"), vec![b' '; room(used()) - 100]);
    let libraries = libraries_of(vec![row(Place::Library(path(&full)))]);
    assert!(library_in(&libraries, "user.full").is_some_and(|l| l.status() == &Status::Available), "at its cap, still read");
    assert!(libraries.add_entry("user.full", steel(7.85), Provenance::default()).unwrap_err().contains("would be larger"));

    // A kind folder at its cap: one more file would make the library unavailable.
    let many = dir.path().join("many");
    shop(&many, "user.many");
    for i in 0..LIMITS.entries_per_kind - 2 {
        put(&many.join(format!("materials/{i:04}.txt")), b"");
    }
    let libraries = libraries_of(vec![row(Place::Library(path(&many)))]);
    assert!(libraries.add_entry("user.many", steel(7.85), Provenance::default()).unwrap_err().contains("holds the most entries"));
}

/// Two apps with the same places, each with its own scan: a write decides its new id and the
/// library's size from what is on disk now, so the app whose scan is older neither hands out an id
/// the other took nor fills the library past its cap.
#[test]
fn a_write_takes_its_id_and_size_from_the_library_on_disk_now() {
    let dir = tempfile::tempdir().unwrap();
    let lib = dir.path().join("lib");
    shop(&lib, ID);
    let rows = vec![row(Place::Library(path(&lib)))];
    let (one, other) = (libraries_of(rows.clone()), libraries_of(rows));
    let (_, first) = one.add_entry(ID, steel(7.85), Provenance::default()).unwrap();
    let (_, second) = other.add_entry(ID, steel(7.9), Provenance::default()).unwrap();
    assert_eq!(first.entry.as_deref(), Some("user.shop/material-steel"));
    assert_eq!(second.entry.as_deref(), Some("user.shop/material-steel-2"), "an id taken since the older scan");
    assert!(library_at(&lib).entries().iter().all(|l| l.entry().is_ok()), "no entry refused as a duplicate");

    // Filled near its cap since the older scan: the add is refused, as the next scan would find the
    // library over it.
    for i in 0..15 {
        put(&lib.join(format!("materials/pad-{i:02}.json")), vec![b' '; LIMITS.entry_bytes as usize]);
    }
    let used = library_at(&lib).bytes;
    put(&lib.join("materials/pad-last.json"), vec![b' '; (LIMITS.library_bytes - used) as usize - 100]);
    assert!(other.add_entry(ID, steel(8.0), Provenance::default()).unwrap_err().contains("would be larger"));

    // A library of the same name made since the older scan: the new one gets another id.
    let place = path(&dir.path().join("libraries"));
    let rows = vec![row(Place::Folder(place.clone()))];
    let (one, other) = (libraries_of(rows.clone()), libraries_of(rows));
    assert_eq!(one.create_library(&place, "Bench", Provenance::default()).unwrap().1.library, "user.bench");
    assert_eq!(other.create_library(&place, "Bench", Provenance::default()).unwrap().1.library, "user.bench-2");
}

/// A refused file still names its id: a new entry takes another one. Two files a sync tool left
/// with one id are both refused; a third would be refused with them. A file a newer SolidCraft
/// made reads there as the entry it names, so a second entry with that id would lose both.
#[test]
fn a_new_entry_leaves_the_ids_of_refused_files_alone() {
    let dir = tempfile::tempdir().unwrap();
    shop(dir.path(), ID);
    let twin = material(ID, "material-steel", "Steel", 7.85);
    put_json(&dir.path().join("materials/Steel.json"), &twin);
    put_json(&dir.path().join("materials/Steel (conflicted copy).json"), &twin);
    let mut newer = serde_json::to_value(material(ID, "material-brass", "Brass", 8.5)).unwrap();
    newer["later_field"] = json!(1);
    put_json(&dir.path().join("materials/Brass.json"), &newer);
    let libraries = libraries_of(vec![row(Place::Library(path(dir.path())))]);

    let (libraries, added) = libraries.add_entry(ID, steel(7.8), Provenance::default()).unwrap();
    assert_eq!(added.entry.as_deref(), Some("user.shop/material-steel-2"));
    assert!(libraries.set().get("user.shop/material-steel-2").is_some(), "the new entry is usable");
    let brass = material(ID, "x", "Brass", 8.4).definition;
    let (_, added) = libraries.add_entry(ID, brass, Provenance::default()).unwrap();
    assert_eq!(added.entry.as_deref(), Some("user.shop/material-brass-2"));
}

/// A library place on a network location takes no write either, and nothing is asked of the network.
#[test]
fn a_library_cannot_be_made_on_a_network_location() {
    let place = r"\\evil.example\libs";
    let libraries = libraries_of(vec![row(Place::Folder(place.into()))]);
    let calls = crate::vfs::file_calls();
    let err = libraries.create_library(place, "Shop", Provenance::default()).unwrap_err();
    assert!(err.contains(r"network location \\evil.example"), "{err}");
    assert_eq!(crate::vfs::file_calls(), calls);
}

/// A change never writes through a link at the entry's name, even one to a file with the same
/// content: the file the link points at stays as it was.
#[cfg(unix)]
#[test]
fn a_change_never_writes_through_a_link_at_the_entrys_name() {
    let dir = tempfile::tempdir().unwrap();
    let lib = dir.path().join("lib");
    shop(&lib, ID);
    let libraries = libraries_of(vec![row(Place::Library(path(&lib)))]);
    let pla = material(ID, "pla", "PLA", 1.24);
    let outside = dir.path().join("outside.json");
    std::fs::copy(lib.join("materials/PLA.json"), &outside).unwrap();
    let before = std::fs::read(&outside).unwrap();
    std::fs::remove_file(lib.join("materials/PLA.json")).unwrap();
    std::os::unix::fs::symlink(&outside, lib.join("materials/PLA.json")).unwrap();
    let _ = libraries.edit_entry(&pla.id, &pla.revision, steel(1.0), None);
    let _ = libraries.remove_entry(&pla.id, &pla.revision);
    assert_eq!(std::fs::read(&outside).unwrap(), before, "the linked file is untouched");
}

/// Library writes refuse a linked folder, as the scan does: with a link where a kind folder or the
/// bin goes, an add or a removal is refused, nothing is made where the link points, and the entry
/// stays where it was.
#[cfg(unix)]
#[test]
fn library_writes_refuse_a_linked_folder_as_the_scan_does() {
    let dir = tempfile::tempdir().unwrap();
    let lib = dir.path().join("lib");
    shop(&lib, ID);
    let outside = dir.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::remove_dir_all(lib.join("appearances")).unwrap();
    std::os::unix::fs::symlink(&outside, lib.join("appearances")).unwrap();
    std::os::unix::fs::symlink(&outside, lib.join(write::BIN)).unwrap();
    let libraries = libraries_of(vec![row(Place::Library(path(&lib)))]);

    let err = libraries.add_entry(ID, look(ID, "x", "Red").definition, Provenance::default()).unwrap_err();
    assert!(err.contains("link"), "{err}");
    let pla = material(ID, "pla", "PLA", 1.24);
    let err = libraries.remove_entry(&pla.id, &pla.revision).unwrap_err();
    assert!(err.contains("link"), "{err}");
    assert!(lib.join("materials/PLA.json").is_file(), "the entry stays");
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0, "nothing made where the links point");
}

/// A new file's name works on every system SolidCraft runs on, hides no format character, and is
/// never one the folder has, whatever the case.
#[test]
fn a_new_files_name_is_safe_on_every_system_and_never_one_already_there() {
    let free = |_: &str| false;
    for (name, file) in [
        ("Steel S275", "Steel S275.json"),
        ("a/b\\c:d*e?f\"g<h>i|j", "a_b_c_d_e_f_g_h_i_j.json"),
        ("CON", "_CON.json"),
        ("com1.x", "_com1.x.json"),
        (" .hidden. ", "hidden.json"),
        ("", "entry.json"),
        ("...", "entry.json"),
        ("PROGRA~1", "PROGRA-1.json"),
        ("left\u{202e}txt.exe", "left_txt.exe.json"),
        ("zero\u{200b}width\u{feff}", "zero_width_.json"),
        ("tab\there", "tab_here.json"),
    ] {
        assert_eq!(write::file_name(name, free).as_deref(), Some(file), "{name:?}");
    }
    let long = write::file_name(&"é".repeat(300), free).unwrap();
    assert!(long.len() <= 105 && long.ends_with(".json"), "{long}");
    assert_eq!(write::file_name("Steel", |n| n == "steel.json").as_deref(), Some("Steel (2).json"));
    assert_eq!(write::file_name("Steel", |_| true), None);
}

/// A name already there in another Unicode form (`é` as one character, or as `e` with a combining
/// accent) is one file name on macOS: the new library or entry gets a `(2)`, not a refusal.
#[test]
fn a_name_already_there_in_another_unicode_form_gets_a_number() {
    let (composed, apart) = ("\u{c9}tain", "E\u{301}tain");
    let dir = tempfile::tempdir().unwrap();
    let place = path(&dir.path().join("libraries"));
    let libraries = libraries_of(vec![row(Place::Folder(place.clone()))]);
    let (libraries, _) = libraries.create_library(&place, composed, Provenance::default()).unwrap();
    libraries.create_library(&place, apart, Provenance::default()).unwrap();
    assert!(dir.path().join("libraries").join(format!("{apart} (2)")).is_dir());

    let dir = tempfile::tempdir().unwrap();
    shop(dir.path(), ID);
    let libraries = libraries_of(vec![row(Place::Library(path(dir.path())))]);
    let named = |name: &str| Definition::Material(LibraryMaterial { name: name.into(), density_g_cm3: 7.3, appearance: None, physical_card: None });
    let (libraries, first) = libraries.add_entry(ID, named(composed), Provenance::default()).unwrap();
    let (_, second) = libraries.add_entry(ID, named(apart), Provenance::default()).unwrap();
    assert_eq!(first.file, format!("materials/{composed}.json"));
    assert_eq!(second.file, format!("materials/{apart} (2).json"));
}

/// A changed-only refresh scans a place again only when a listing its scan made comes out
/// different: an entry file's length or time, a file or folder added or gone, in a library place
/// and in a folder place. A place whose files are as they were keeps its scan.
#[test]
fn a_place_is_scanned_again_only_when_a_listing_changed() {
    let dir = tempfile::tempdir().unwrap();
    let lib = dir.path().join("Shop");
    shop(&lib, ID);
    let first = scan(&Place::Library(path(&lib)));
    assert_eq!(rescan_if_changed(&first), None, "nothing changed");
    put_json(&lib.join("materials/PLA.json"), &material(ID, "pla", "PLA, dried", 1.25));
    let edited = rescan_if_changed(&first).expect("an edited entry file");
    assert_ne!(edited, first);
    assert_eq!(rescan_if_changed(&edited), None, "the new scan's own listings");
    // The same length, a later time: the time alone tells.
    let file = lib.join("materials/PLA.json");
    let text = std::fs::read_to_string(&file).unwrap().replace("1.25", "1.26");
    let later = std::fs::metadata(&file).unwrap().modified().unwrap() + std::time::Duration::from_secs(5);
    std::fs::write(&file, text).unwrap();
    std::fs::File::options().write(true).open(&file).unwrap().set_modified(later).unwrap();
    let edited = rescan_if_changed(&edited).expect("an edit that kept the length");
    put_json(&lib.join("appearances/Red.json"), &look(ID, "red", "Red"));
    let added = rescan_if_changed(&edited).expect("a new entry file");
    assert_eq!(added.libraries()[0].entries().len(), 4);
    std::fs::remove_file(lib.join("appearances/Red.json")).unwrap();
    let removed = rescan_if_changed(&added).expect("an entry file gone");
    std::fs::create_dir(lib.join("textures")).unwrap();
    assert!(rescan_if_changed(&removed).is_some(), "a new folder beside the manifest");

    // A folder place: a new library, and a folder that becomes one when a manifest appears in it.
    let folder = dir.path().join("all");
    shop(&folder.join("a"), "user.a");
    let first = scan(&Place::Folder(path(&folder)));
    assert_eq!(rescan_if_changed(&first), None);
    std::fs::create_dir_all(folder.join("b")).unwrap();
    let empty = rescan_if_changed(&first).expect("a new subfolder");
    assert_eq!(empty.libraries().len(), 1, "a folder with no manifest isn't a library");
    put_json(&folder.join("b/B.sclibrary.json"), &header("user.b"));
    assert_eq!(rescan_if_changed(&empty).expect("a manifest in the subfolder").libraries().len(), 2);
    assert_eq!(rescan_if_changed(&scan(&Place::BuiltIn)), None, "the built-in library never changes");
}

/// A place that goes missing, turns unreadable or goes over a cap between the scan and the check
/// counts as changed, and so does one that comes back: the check lists through the scan's own path
/// checks and caps, so it reaches the same outcome the next scan would.
#[test]
fn a_place_that_turns_unreadable_or_over_a_cap_or_comes_back_counts_as_changed() {
    let dir = tempfile::tempdir().unwrap();
    let lib = dir.path().join("Shop");
    shop(&lib, ID);
    let place = Place::Library(path(&lib));
    let first = scan(&place);
    let away = dir.path().join("away");
    std::fs::rename(&lib, &away).unwrap();
    let missing = rescan_if_changed(&first).expect("the folder gone");
    assert_eq!(unavailable(missing.status()), Reason::Missing);
    assert_eq!(rescan_if_changed(&missing), None, "still missing: nothing changed");
    put(&lib, b"a file where the folder was");
    let unreadable = rescan_if_changed(&missing).expect("unreadable now");
    assert!(matches!(unavailable(unreadable.status()), Reason::Unreadable(_)), "{unreadable:?}");
    assert_eq!(rescan_if_changed(&unreadable), None, "the same reason again");
    std::fs::remove_file(&lib).unwrap();
    std::fs::rename(&away, &lib).unwrap();
    assert_eq!(rescan_if_changed(&unreadable).expect("back").status(), &Status::Available);

    // Over a cap: the check uses the cap the scan used, both ways.
    // Two subfolders and the manifest: within two of each.
    let small = Limits { files_beside_manifest: 2, ..LIMITS };
    let within = scan_with(&place, &small);
    assert_eq!(within.libraries()[0].status(), &Status::Available);
    put(&lib.join("notes.txt"), b"a second file");
    assert_eq!(rescan_with(&within, &small).expect("a file more").status(), &Status::Available);
    let within = scan_with(&place, &small);
    put(&lib.join("more notes.txt"), b"a third file");
    let over = rescan_with(&within, &small).expect("over the cap");
    assert_eq!(unavailable(over.status()), Reason::OverLimit { cap: Cap::FilesBesideManifest, limit: 2 });
    assert_eq!(rescan_with(&over, &small), None, "still over");
    std::fs::remove_file(lib.join("more notes.txt")).unwrap();
    assert_eq!(rescan_with(&over, &small).expect("within again").status(), &Status::Available);
}

/// Makes `file` unreadable to other readers until the closure returned runs: held open with no
/// sharing on Windows, its permissions taken away elsewhere.
fn hold(file: &Path) -> impl FnOnce() + use<> {
    #[cfg(windows)]
    let held = {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::OpenOptions::new().read(true).share_mode(0).open(file).unwrap()
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o000)).unwrap();
    }
    let file = file.to_path_buf();
    move || {
        #[cfg(windows)]
        drop(held);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        let _ = file;
    }
}

/// A file the scan couldn't read is read again by the next check, though no listing changed:
/// another program held it, which shows in no listing.
#[test]
fn a_file_the_scan_could_not_read_is_read_again_by_the_check() {
    let dir = tempfile::tempdir().unwrap();
    shop(dir.path(), ID);
    let release = hold(&dir.path().join("Shop.sclibrary.json"));
    let first = scan(&Place::Library(path(dir.path())));
    let unread = matches!(first.libraries()[0].status(), Status::Unavailable(Reason::Unreadable(_)));
    release();
    if !unread {
        // This system let the held file be read (a Unix test run as root): nothing to check.
        return;
    }
    let again = rescan_if_changed(&first).expect("the unread file is read again");
    assert_eq!(again.libraries()[0].status(), &Status::Available);
    assert_eq!(rescan_if_changed(&again), None, "read now: nothing to read again");
}

/// The limit of a changed-only check, kept on purpose: an edit that keeps a file's length and its
/// time (a drive that keeps time in 2 s steps, FAT, and an edit inside one step) isn't seen. The
/// Refresh button scans again in full; this test pins the limit so a change to it is a choice.
#[test]
fn a_same_length_edit_at_the_same_time_is_left_to_the_full_rescan() {
    let dir = tempfile::tempdir().unwrap();
    shop(dir.path(), ID);
    let file = dir.path().join("materials/PLA.json");
    let when = std::fs::metadata(&file).unwrap().modified().unwrap();
    let first = scan(&Place::Library(path(dir.path())));
    let text = std::fs::read_to_string(&file).unwrap().replace("1.24", "1.25");
    std::fs::write(&file, text).unwrap();
    std::fs::File::options().write(true).open(&file).unwrap().set_modified(when).unwrap();
    assert_eq!(rescan_if_changed(&first), None);
    let full = scan(first.place());
    assert_ne!(full, first, "the full rescan reads the edit");
}

/// A write leaves its place's scan current: the check after it finds nothing to scan again, so a
/// window that checks on focus doesn't read a library it just wrote.
#[test]
fn a_write_leaves_its_place_current_for_the_check() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("libraries");
    shop(&folder.join("Shop"), ID);
    let libraries = libraries_of(vec![row(Place::Folder(path(&folder)))]);
    let (libraries, _) = libraries.add_entry(ID, steel(7.85), Provenance::default()).unwrap();
    let written = libraries.set().places().get(1).unwrap();
    assert_eq!(rescan_if_changed(written), None, "an added entry");
    let (libraries, _) = libraries.create_library(&path(&folder), "Bench", Provenance::default()).unwrap();
    assert_eq!(rescan_if_changed(libraries.set().places().get(1).unwrap()), None, "a new library");
}
