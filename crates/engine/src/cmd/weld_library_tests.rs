//! The library in a profile of the test's own: nothing until something is entered, designs keep their
//! copies, files are shared, and a file that is wrong changes nothing.

use super::FILE;
use crate::Session;
use crate::schema::output_schema_for;
use crate::schema::tests::conforms;
use crate::schema::weld_cover::WeldCoverChecked;
use crate::schema::weld_library::*;
use crate::schema::weld_procedure::WeldProcedureApplied;
use serde_json::{Value, json};
use std::path::PathBuf;

/// A settings folder that is gone again after the test.
struct Profile(PathBuf);
impl Profile {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("solidcraft-weld-library-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        Self(folder)
    }
    fn session(&self) -> Session {
        let mut s = Session::default();
        s.plugin_state.user.user_settings_dir = Some(self.0.clone());
        s
    }
    fn file(&self) -> PathBuf {
        self.0.join(FILE)
    }
}
impl Drop for Profile {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Runs `id` and checks its reply against `schema`.
fn run(s: &mut Session, id: &str, p: Value, schema: schemars::Schema) -> Value {
    let reply = s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    let schema = serde_json::to_value(schema).unwrap();
    assert!(conforms(&schema, &schema, &reply), "{reply}");
    reply
}

fn listed(s: &mut Session) -> Value {
    run(s, "weld.library.list", json!({}), output_schema_for::<WeldLibrary>())
}

fn wps(process: &str) -> Value {
    json!({"number": "WPS-017", "cover": {"processes": [process]}})
}

#[test]
fn a_design_takes_its_own_copy_and_a_changed_library_changes_nothing_by_itself() {
    let profile = Profile::new("copy");
    let mut s = profile.session();
    assert_eq!(listed(&mut s), json!({"procedures": [], "fillers": []}));
    let empty = json!({"text": r#"{"format": "solidcraft-weld-library", "version": 1}"#});
    run(&mut s, "weld.library.import", empty, output_schema_for::<WeldLibraryImported>());
    assert!(s.execute("weld.library.delete", &json!({"procedure": "WPS-017"})).is_err());
    s.plugin_state.preview = true;
    assert!(s.execute("weld.library.set", &json!({"procedure": wps("135")})).is_err(), "a preview is thrown away");
    s.plugin_state.preview = false;
    assert!(!profile.0.exists(), "nothing is written for one who has entered nothing");
    let p = crate::tests::tee_weld(&mut s, 0, json!({}));
    let id = s.execute("weld.create", &p).unwrap()["id"].clone();

    let (doc, undo) = (s.doc.to_json(), s.undo.len());
    let filler = json!({"designation": "ISO 14341-A G 3Si1", "product": "Made Up 70"});
    let held = run(&mut s, "weld.library.set", json!({"procedure": wps("135"), "filler": filler}), output_schema_for::<WeldLibraryChanged>());
    assert_eq!(held, json!({"procedures": 1, "fillers": 1}));
    assert_eq!((s.doc.to_json(), s.undo.len()), (doc, undo), "the profile's, not the design's");
    assert_eq!(listed(&mut s), json!({"procedures": [{"procedure": wps("135"), "in_design": "none"}], "fillers": [filler]}));

    // compared with the weld before the design has a copy: the weld names no process yet
    let checked = run(&mut s, "weld.library.check", json!({}), output_schema_for::<WeldCoverChecked>());
    let first = &checked["welds"][0]["procedures"][0];
    assert_eq!((&checked["welds"][0]["id"], &first["number"], &first["fit"]), (&id, &json!("WPS-017"), &json!("not_checked")));
    // no weld names it yet, so the weld is given
    assert!(s.execute("weld.library.apply", &json!({"number": "WPS-017"})).is_err());
    let applied = run(&mut s, "weld.library.apply", json!({"number": "WPS-017", "ids": [id]}), output_schema_for::<WeldProcedureApplied>());
    assert_eq!(applied, json!({"number": "WPS-017", "applied": [id]}));
    assert_eq!(s.undo.len(), undo + 1, "copy and weld in one undo step");
    assert_eq!(listed(&mut s)["procedures"][0]["in_design"], "same");

    s.execute("weld.library.set", &json!({"procedure": wps("138")})).unwrap();
    assert_eq!(listed(&mut s)["procedures"][0]["in_design"], "different");
    let process = |s: &Session| (s.doc.weld_procedures[0].procedure.cover.processes[0].clone(), s.doc.welds[0].settings.process.clone());
    assert_eq!(process(&s), ("135".to_owned(), Some("135".to_owned())), "nothing follows by itself");
    s.execute("weld.library.apply", &json!({"number": "WPS-017"})).unwrap();
    assert_eq!(process(&s), ("138".to_owned(), Some("138".to_owned())));

    run(&mut s, "weld.library.delete", json!({"procedure": "WPS-017"}), output_schema_for::<WeldLibraryChanged>());
    assert_eq!(listed(&mut s)["procedures"], json!([]));
    assert_eq!(s.doc.weld_procedures.len(), 1, "the design keeps its copy");
    assert!(s.execute("weld.library.delete", &json!({"procedure": "WPS-017"})).is_err());
}

/// The design's WPS-017 is another shop's, with no mark or that shop's own: the list does not call it different from the
/// user's own WPS-017, until his is applied and then changed.
#[test]
fn another_shop_s_procedure_of_the_same_number_is_not_called_different() {
    let profile = Profile::new("another");
    let mut s = profile.session();
    let p = crate::tests::tee_weld(&mut s, 0, json!({}));
    let id = s.execute("weld.create", &p).unwrap()["id"].clone();
    s.execute("weld.library.set", &json!({"procedure": wps("138")})).unwrap();
    let copy = |s: &mut Session| listed(s)["procedures"][0]["in_design"].clone();
    assert_eq!(copy(&mut s), "none");
    s.execute("weld.procedure.set", &json!({"procedure": wps("135")})).unwrap();
    assert_eq!(copy(&mut s), "another");
    s.execute("weld.procedure.set", &json!({"procedure": wps("111"), "origin": "0123456789abcdef0123456789abcdef"})).unwrap();
    assert_eq!(copy(&mut s), "another");
    s.execute("weld.library.apply", &json!({"number": "WPS-017", "ids": [id]})).unwrap();
    assert_eq!(copy(&mut s), "same");
    s.execute("weld.library.set", &json!({"procedure": wps("141")})).unwrap();
    assert_eq!(copy(&mut s), "different");
}

#[test]
fn a_library_is_shared_as_a_file() {
    let (mine, theirs) = (Profile::new("mine"), Profile::new("theirs"));
    let (mut a, mut b) = (mine.session(), theirs.session());
    a.execute("weld.library.set", &json!({"procedure": wps("135"), "filler": {"designation": "ER70S-6"}})).unwrap();
    let path = mine.0.join("shop.json").to_string_lossy().into_owned();
    let told = run(&mut a, "weld.library.export", json!({"path": path}), output_schema_for::<WeldLibraryExported>());
    assert_eq!(told, json!({"procedures": 1, "fillers": 1, "path": path}));
    let text = run(&mut a, "weld.library.export", json!({}), output_schema_for::<WeldLibraryExported>())["text"].clone();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text.as_str().unwrap());

    let imported = |b: &mut Session, p: Value| run(b, "weld.library.import", p, output_schema_for::<WeldLibraryImported>());
    let names = json!(["WPS-017", "ER70S-6"]);
    assert_eq!(imported(&mut b, json!({"path": path})), json!({"added": names, "replaced": [], "skipped": [], "unchanged": []}));
    assert_eq!(imported(&mut b, json!({"text": text})), json!({"added": [], "replaced": [], "skipped": [], "unchanged": names}));
    // one's own stays unless the file's is asked for
    b.execute("weld.library.set", &json!({"procedure": wps("111")})).unwrap();
    assert_eq!(imported(&mut b, json!({"path": path}))["skipped"], json!(["WPS-017"]));
    assert_eq!(listed(&mut b)["procedures"][0]["procedure"], wps("111"));
    assert_eq!(imported(&mut b, json!({"path": path, "replace": true}))["replaced"], json!(["WPS-017"]));
    assert_eq!(listed(&mut b)["procedures"][0]["procedure"], wps("135"));
    assert!(a.execute("weld.library.export", &json!({"path": mine.0.join("part.sc").to_string_lossy()})).is_err(), "only a .json");
}

#[test]
fn a_wrong_file_changes_nothing() {
    let profile = Profile::new("wrong");
    let mut s = profile.session();
    s.execute("weld.library.set", &json!({"procedure": wps("135")})).unwrap();
    let kept = std::fs::read(profile.file()).unwrap();
    let file = |version: u32, rest: Value| {
        let mut file = json!({"format": "solidcraft-weld-library", "version": version});
        file.as_object_mut().unwrap().extend(rest.as_object().unwrap().clone());
        file.to_string()
    };
    let good = json!({"number": "WPS-1"});
    for (text, says) in [
        ("{".to_owned(), "EOF"),
        (json!({"format": "solidcraft-sheet-rules", "version": 1}).to_string(), "not a weld library"),
        (file(4, json!({"machines": []})), "newer SolidCraft"),
        (file(3, json!({"procedures": [good], "origins": {"WPS-1": "Example Shop"}})), "origin of `WPS-1`"),
        (file(0, json!({})), "version"),
        (file(1, json!({"procedure": []})), "unknown field"),
        (file(1, json!({"procedures": [{"number": "WPS-1", "proces": "135"}]})), "unknown field"),
        // the good one before it is not taken either
        (file(1, json!({"procedures": [good, {"number": "WPS-2", "cover": {"processes": ["MAG"]}}]})), "procedure 2"),
        (file(1, json!({"procedures": [good, good]})), "twice"),
        (file(1, json!({"fillers": [{"designation": "a\nb"}]})), "filler 1"),
        (file(1, json!({"procedures": vec![good.clone(); 1001]})), "at most 1000"),
        (" ".repeat((1 << 20) + 1), "over 1 MiB"),
    ] {
        let refused = s.execute("weld.library.import", &json!({"text": text})).unwrap_err().to_string();
        assert!(refused.contains(says), "{says}: {refused}");
    }
    for wrong in [json!({}), json!({"text": "{}", "path": "x.json"}), json!({"path": profile.0.join("none.json").to_string_lossy()})] {
        assert!(s.execute("weld.library.import", &wrong).is_err(), "{wrong}");
    }
    assert!(s.execute("weld.library.set", &json!({})).is_err());
    assert_eq!(std::fs::read(profile.file()).unwrap(), kept);

    // the profile's own file broken by hand: told, and never written over
    std::fs::write(profile.file(), "{").unwrap();
    for (id, p) in [("weld.library.list", json!({})), ("weld.library.set", json!({"procedure": wps("135")}))] {
        let told = s.execute(id, &p).unwrap_err().to_string();
        assert!(told.contains(FILE), "{told}");
    }
    assert_eq!(std::fs::read(profile.file()).unwrap(), b"{");
}

/// The library's folder has the user's own name in it: no refusal says where it is.
#[test]
fn a_trouble_with_the_file_does_not_say_where_it_is() {
    let profile = Profile::new("Example User");
    let mut s = profile.session();
    // a folder in the file's place: neither read nor written
    std::fs::create_dir_all(profile.file()).unwrap();
    for (id, p) in [("weld.library.list", json!({})), ("weld.library.set", json!({"procedure": wps("135")}))] {
        let refused = s.execute(id, &p).unwrap_err().to_string();
        assert!(refused.contains("weld-library.json: it is not a regular file") && !refused.contains("Example User"), "{refused}");
    }
    let said = super::trouble(&profile.file(), format!("{}: not a regular file", profile.file().display())).to_string();
    assert!(said.ends_with("weld-library.json: not a regular file") && !said.contains("Example User"), "{said}");
}

/// What only fails without values is not offered by search, which reads it from the schema.
#[test]
fn a_change_says_in_its_schema_that_it_needs_values() {
    let schemas = [
        crate::schema::input_schema_for::<WeldLibrarySetParams>(),
        crate::schema::input_schema_for::<WeldLibraryDeleteParams>(),
        crate::schema::input_schema_for::<WeldLibraryImportParams>(),
    ];
    for schema in schemas {
        let schema = serde_json::to_value(schema).unwrap();
        assert!(schema["anyOf"].as_array().is_some_and(|any| any.iter().all(|one| one["required"][0].is_string())), "{schema}");
    }
}

/// A library from a build that kept welders' certificates still opens, with its procedures and fillers. Of a certificate
/// nothing is read or told, and none is in the library again: SolidCraft keeps no data about people.
#[test]
fn a_library_that_holds_certificates_opens_without_them() {
    let profile = Profile::new("certificates");
    let mut s = profile.session();
    let filler = json!({"designation": "ISO 14341-A G 3Si1"});
    let certificate = json!({"welder_id": "W-07", "certificate_no": "C-1", "name": "Example Welder", "cover": {"processes": ["135"]},
        "valid_until": "2028-01-31"});
    let file = |certificates: Value| {
        json!({"format": "solidcraft-weld-library", "version": 3, "procedures": [wps("135")], "fillers": [filler],
            "certificates": certificates, "origins": {"WPS-017": "0123456789abcdef0123456789abcdef"}})
        .to_string()
    };
    let people = |text: &str| ["certificate", "W-07", "C-1", "Example Welder"].iter().any(|word| text.contains(word));

    std::fs::create_dir_all(&profile.0).unwrap();
    std::fs::write(profile.file(), file(json!([certificate]))).unwrap();
    let held = listed(&mut s);
    assert_eq!((&held["procedures"][0]["procedure"], &held["fillers"]), (&wps("135"), &json!([filler])));
    let exported = s.execute("weld.library.export", &json!({})).unwrap();
    assert_eq!((&exported["procedures"], &exported["fillers"]), (&json!(1), &json!(1)));
    assert!(!people(&held.to_string()) && !people(&exported.to_string()), "{held} {exported}");
    // gone from the file with the next change to it, and what else it held stays
    let changed = s.execute("weld.library.set", &json!({"filler": {"designation": "ISO 636-A W 3Si1"}})).unwrap();
    assert!(changed["warning"].is_string() && !["W-07", "C-1", "Example Welder"].iter().any(|word| changed.to_string().contains(word)), "{changed}");
    let kept = std::fs::read_to_string(profile.file()).unwrap();
    assert!(!people(&kept) && kept.contains("0123456789abcdef0123456789abcdef"), "{kept}");
    assert_eq!(listed(&mut s)["fillers"].as_array().map(Vec::len), Some(2));

    // a shared file with them is taken in the same way, whatever stands there
    let theirs = Profile::new("certificates-shared");
    let mut b = theirs.session();
    for certificates in [json!([certificate]), json!("Example Welder")] {
        let told = b.execute("weld.library.import", &json!({"text": file(certificates)})).unwrap();
        assert!(!people(&told.to_string()), "{told}");
    }
    assert_eq!(listed(&mut b)["procedures"][0]["procedure"], wps("135"));
    assert!(!people(&std::fs::read_to_string(theirs.file()).unwrap()));
}

/// A library file of a build that kept welders' certificates.
fn with_certificates() -> String {
    // (spaced as no writer here does it: a copy written anew would show)
    let own = r#"{"welder_id":   "W-07", "certificate_no": "C-1"}"#;
    format!(r#"{{"format": "solidcraft-weld-library", "version": 2,  "fillers": [{{"designation": "Made Up 70"}}], "certificates": [{own}]}}"#)
}

/// The certificates are the user's records: before the first change to such a library its file is kept as it was under
/// another name, over no other file, and that is told once.
#[test]
fn a_library_that_held_certificates_is_kept_as_it_was_before_its_first_change() {
    let profile = Profile::new("certificates-kept");
    let mut s = profile.session();
    let (first, second) = (profile.0.join("weld-library-with-certificates.json"), profile.0.join("weld-library-with-certificates-2.json"));
    std::fs::create_dir_all(&profile.0).unwrap();
    std::fs::write(profile.file(), with_certificates()).unwrap();
    std::fs::write(&first, "an older copy").unwrap();

    // looking, and a change that changes nothing, leave all as it is
    listed(&mut s);
    let set = |s: &mut Session, filler: &str| {
        run(s, "weld.library.set", json!({"filler": {"designation": filler}}), output_schema_for::<WeldLibraryChanged>())["warning"].clone()
    };
    assert_eq!(set(&mut s, "Made Up 70"), Value::Null);
    assert!(!second.exists() && std::fs::read_to_string(profile.file()).unwrap() == with_certificates());

    let told = set(&mut s, "Made Up 80");
    let told = told.as_str().expect("the first change tells it");
    assert!(told.contains("no longer kept") && told.contains("weld-library-with-certificates-2.json"), "{told}");
    assert!(!told.contains(&*profile.0.to_string_lossy()), "the folder has the user's name in it: {told}");
    assert_eq!(std::fs::read_to_string(&second).unwrap(), with_certificates());
    assert_eq!(std::fs::read_to_string(&first).unwrap(), "an older copy");
    assert!(!std::fs::read_to_string(profile.file()).unwrap().contains("W-07"));

    // once: there are none in it any more
    assert_eq!(set(&mut s, "Made Up 90"), Value::Null);
    assert_eq!(listed(&mut s)["fillers"].as_array().map(Vec::len), Some(3));
    assert!(!profile.0.join("weld-library-with-certificates-3.json").exists());
}

/// Where that copy cannot be written the library is not changed either, and why is told: here every name for it is taken.
#[test]
fn a_library_whose_certificates_cannot_be_kept_is_not_changed() {
    let profile = Profile::new("certificates-not-kept");
    let mut s = profile.session();
    std::fs::create_dir_all(&profile.0).unwrap();
    std::fs::write(profile.file(), with_certificates()).unwrap();
    for n in 1..=super::KEPT_NAMES {
        let name = if n == 1 { "weld-library-with-certificates.json".to_owned() } else { format!("weld-library-with-certificates-{n}.json") };
        std::fs::write(profile.0.join(name), "another").unwrap();
    }
    for (id, p) in [
        ("weld.library.set", json!({"filler": {"designation": "Made Up 80"}})),
        ("weld.library.delete", json!({"filler": "Made Up 70"})),
        (
            "weld.library.import",
            json!({"text": r#"{"format": "solidcraft-weld-library", "version": 1, "fillers": [{"designation": "Made Up 80"}]}"#}),
        ),
    ] {
        let refused = s.execute(id, &p).unwrap_err().to_string();
        assert!(refused.contains("nothing was changed") && refused.contains("too many such files"), "{id}: {refused}");
        assert_eq!(std::fs::read_to_string(profile.file()).unwrap(), with_certificates(), "{id}");
    }
}

/// The library is the user's, not the design's: a plugin reaches it only with the `app` permission.
#[test]
fn a_plugin_needs_leave_for_the_library() {
    let ids: Vec<&str> = super::COMMANDS.iter().map(|c| c.id).collect();
    assert_eq!(ids.len(), 7);
    assert!(ids.iter().all(|id| crate::plugin::command_group(id) == Some("app")), "{ids:?}");
}

#[test]
fn library_keeps_and_applies_independent_64_byte_preheat_and_interpass() {
    let (mine, theirs) = (Profile::new("interpass-mine"), Profile::new("interpass-theirs"));
    let (mut a, mut b) = (mine.session(), theirs.session());
    let (preheat, interpass) = ("p".repeat(64), "i".repeat(64));
    let procedure = json!({"number": "WPS-LONG", "preheat": preheat, "interpass": interpass});
    run(&mut a, "weld.library.set", json!({"procedure": procedure}), output_schema_for::<WeldLibraryChanged>());
    let text = run(&mut a, "weld.library.export", json!({}), output_schema_for::<WeldLibraryExported>())["text"].clone();
    run(&mut b, "weld.library.import", json!({"text": text}), output_schema_for::<WeldLibraryImported>());

    let p = crate::tests::tee_weld(&mut b, 0, json!({}));
    let id = b.execute("weld.create", &p).unwrap()["id"].clone();
    run(&mut b, "weld.library.apply", json!({"number": "WPS-LONG", "ids": [id]}), output_schema_for::<WeldProcedureApplied>());
    let t = b.doc.welds[0].settings.treatment.as_ref().unwrap();
    assert_eq!((t.preheat.as_deref(), t.interpass.as_deref()), (Some(preheat.as_str()), Some(interpass.as_str())));

    // an invalid 65-byte interpass in an import rejects the whole file without partial import
    let kept = std::fs::read(theirs.file()).unwrap();
    let bad = json!({
        "format": "solidcraft-weld-library",
        "version": 1,
        "procedures": [
            {"number": "WPS-GOOD", "interpass": "max 200 °C"},
            {"number": "WPS-BAD", "interpass": "i".repeat(65)}
        ]
    })
    .to_string();
    assert!(b.execute("weld.library.import", &json!({"text": bad})).is_err());
    assert_eq!(std::fs::read(theirs.file()).unwrap(), kept);
}
