//! `engine.formats` (#36653): the list says what opening and writing such files does.

use std::collections::BTreeMap;

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_engine::cmd::formats::info;
use solidcraft_engine::schema::formats::{Becomes, WriteOf};
use solidcraft_io::formats::{FORMATS, find};

use crate::Session;

fn listed(s: &mut Session) -> Vec<Value> {
    let reply = s.execute("engine.formats", &json!({})).unwrap();
    assert_eq!((&reply["version"], &reply["browser"]), (&json!(env!("CARGO_PKG_VERSION")), &json!(false)), "{reply}");
    assert_eq!(reply["plugins"], json!([]), "no plugin is installed");
    reply["formats"].as_array().unwrap().clone()
}

fn row<'a>(formats: &'a [Value], id: &str) -> &'a Value {
    formats.iter().find(|format| format["id"] == id).unwrap_or_else(|| panic!("{id} is not listed"))
}

#[test]
fn every_format_of_the_registry_is_listed_with_what_it_becomes() {
    let mut s = crate::session();
    let revision = s.revision;
    let formats = listed(&mut s);
    assert_eq!(s.revision, revision, "only read");
    assert_eq!(formats.iter().map(|format| &format["id"]).collect::<Vec<_>>(), FORMATS.iter().map(|format| format.id).collect::<Vec<_>>());
    for (id, command, becomes) in [
        ("step", "doc.open", json!(["exact_bodies"])),
        ("stl", "doc.open", json!(["mesh_bodies"])),
        ("ply", "doc.open", json!(["point_cloud", "mesh_bodies"])),
        ("usd", "doc.open", json!(["mesh_bodies", "exact_bodies"])),
        ("design-json", "doc.open", json!(["design"])),
        ("dxf-sketch", "sketch.insert_dxf", json!(["sketch"])),
        ("svg-sketch", "sketch.insert_svg", json!(["sketch"])),
    ] {
        let read = &row(&formats, id)["read"];
        assert_eq!((&read["command"], &read["becomes"]), (&json!(command), &becomes), "{id}");
    }
    for (id, command, of) in [
        ("step", "file.export", "bodies"),
        ("urdf", "file.export", "design"),
        ("view-dxf", "file.export_view_dxf", "view"),
        ("design-json", "file.export", "everything"),
    ] {
        let write = &row(&formats, id)["write"];
        assert_eq!((&write["command"], &write["of"]), (&json!(command), &json!(of)), "{id}");
    }
    assert!(row(&formats, "fcstd")["write"].is_null() && row(&formats, "urdf")["read"].is_null());
    assert!(formats.iter().all(|format| format["left_out"].is_null()), "the desktop app leaves nothing out");
}

/// A file named like each format, with nothing readable in it: where the list says `doc.open`
/// takes the format, its reader refuses the contents; where it says nothing does, `doc.open` says
/// so and points to the list.
#[test]
fn doc_open_takes_the_listed_files_and_points_to_the_list_for_others() {
    let mut s = crate::session();
    let folder = std::env::temp_dir().join(format!("solidcraft-formats-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    // Two formats can share an extension (`.dxf` is read into a sketch and written of a view).
    let mut opened: BTreeMap<String, bool> = BTreeMap::from([("xyz1".into(), false)]);
    for format in listed(&mut s) {
        for extension in format["extensions"].as_array().unwrap() {
            let read = !format["read"].is_null();
            *opened.entry(extension.as_str().unwrap().into()).or_default() |= read;
        }
    }
    assert!(opened.values().filter(|read| **read).count() > 20 && opened.values().any(|read| !read), "{opened:?}");
    for (extension, read) in opened {
        let path = folder.join(format!("broken.{extension}"));
        std::fs::write(&path, "nothing any reader takes").unwrap();
        // A text point cloud skips the lines it can't read, so such a file could open.
        let said = s.execute("doc.open", &json!({"path": path.to_string_lossy()})).err().map(|e| e.to_string()).unwrap_or_default();
        assert_eq!(said.contains("SolidCraft can't open"), !read, ".{extension}: {said}");
        assert_eq!(said.contains("Help › About SolidCraft") && said.contains("engine.formats"), !read, ".{extension}: {said}");
    }
    let _ = std::fs::remove_dir_all(&folder);
}

/// The commands and parameters the list names exist, so what it says can be called.
#[test]
fn the_listed_commands_take_the_listed_options() {
    let mut s = crate::session();
    let mut options = 0;
    for format in listed(&mut s) {
        for way in ["read", "write"].iter().filter_map(|way| format[way].as_object()) {
            let described = s.execute("engine.describe", &json!({"command": way["command"]})).unwrap();
            for option in way["options"].as_array().unwrap() {
                assert!(
                    described["input"]["properties"].get(option.as_str().unwrap()).is_some(),
                    "{}: {} has no {option}",
                    format["id"],
                    way["command"]
                );
                options += 1;
            }
        }
    }
    assert!(options > 5, "{options} options");
}

/// In a browser the list says what is missing and why, and keeps what works there.
#[test]
fn the_browsers_list_says_what_is_missing() {
    let in_browser = |id| info(find(id).unwrap(), true);
    let xml = in_browser("step-xml");
    assert!(xml.read.is_none() && xml.write.is_none() && xml.left_out.is_some_and(|why| why.contains("files beside it")), "{xml:?}");
    let rhino = in_browser("3dm");
    assert!(rhino.read.is_some() && rhino.write.is_none() && rhino.left_out.is_some_and(|why| why.contains("temporary file")), "{rhino:?}");
    let creo = in_browser("creo");
    assert!(creo.read.is_some() && creo.left_out.is_some_and(|why| why.contains("only parts are read")), "{creo:?}");
    let step = in_browser("step");
    assert_eq!(step.read.unwrap().becomes, [Becomes::ExactBodies]);
    assert_eq!((step.write.unwrap().of, step.left_out), (WriteOf::Bodies, None));
}
