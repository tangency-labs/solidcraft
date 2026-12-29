//! The library in a profile of the test's own: nothing until something is entered, designs keep their
//! copies, files are shared, and a file that is wrong changes nothing.

use super::FILE;
use crate::Session;
use crate::schema::output_schema_for;
use crate::schema::tests::conforms;
use crate::schema::weld_certificate::*;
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
        (file(1, json!({"certificates": [certificate("C-1", "135")]})), "version 2"),
        (file(2, json!({"certificates": [certificate("C-1", "135"), certificate("C-1", "141")]})), "certificate 2 is there twice"),
        (file(2, json!({"certificates": [{"welder_id": "W-07", "certificate_no": "C-1", "valid_until": "2028-02-30"}]})), "certificate 1"),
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

/// A made-up certificate of the made-up welder W-07: fillets of 3 mm and over in `process`.
fn certificate(number: &str, process: &str) -> Value {
    json!({"welder_id": "W-07", "certificate_no": number, "name": "Example Welder",
        "cover": {"processes": [process], "weld_kinds": ["fillet"], "positions": ["PA", "PB"], "thickness_mm": {"min": 3.0}}})
}

/// Welds are compared with certificates; an expired one is told; none of it reaches a design.
#[test]
fn a_weld_is_compared_with_welder_certificates_kept_in_the_profile() {
    let profile = Profile::new("certificates");
    let mut s = profile.session();
    let check = |s: &mut Session, p: Value| run(s, "weld.library.certificate.check", p, output_schema_for::<WelderCertificateChecked>());
    // a fillet between a base and a web, both 8 thick
    let p = crate::tests::tee_weld(&mut s, 0, json!({"process": "135", "position": "PB"}));
    let id = s.execute("weld.create", &p).unwrap()["id"].clone();
    let (doc, undo) = (s.doc.to_json(), s.undo.len());
    assert_eq!(check(&mut s, json!({"on": "2026-01-31"})), json!({"on": "2026-01-31", "welds": []}));
    assert!(s.execute("weld.library.certificate.delete", &json!({"welder_id": "W-07", "certificate_no": "C-1"})).is_err());
    assert!(!profile.0.exists(), "nothing is written for one who has entered nothing");

    // the first to enter covers another process, the second ends in January, the third covers the weld
    let mut ending = certificate("C-2", "135");
    ending["valid_until"] = json!("2026-01-31");
    let all = [certificate("C-1", "141"), ending, certificate("C-3", "135")];
    for (n, own) in all.iter().enumerate() {
        let held = run(&mut s, "weld.library.certificate.set", json!({"certificate": own}), output_schema_for::<WelderCertificatesHeld>());
        assert_eq!(held, json!({"certificates": n + 1}));
    }
    let list = |s: &mut Session, p: Value| run(s, "weld.library.certificate.list", p, output_schema_for::<WelderCertificates>());
    // the app's own Assistant, which the user lets read them
    let assistant = |s: &mut Session, p: Value| crate::private_data::telling(true, || list(s, p));
    let whole = |listed: &Value| listed["certificates"].as_array().unwrap().iter().map(|row| row["certificate"].clone()).collect::<Vec<_>>();
    assert_eq!(whole(&assistant(&mut s, json!({"names": true}))), all);
    let without = assistant(&mut s, json!({}));
    assert_eq!((&without["names_left_out"], whole(&without).len()), (&json!(3), 3));
    assert!(without.to_string().contains("W-07") && !without.to_string().contains("Example Welder"), "{without}");
    // an outside program: the row, what is covered and the last day, whatever it asks for
    let people = |said: &Value| ["W-07", "C-1", "C-2", "C-3", "Example Welder"].iter().any(|word| said.to_string().contains(word));
    for p in [json!({}), json!({"names": true})] {
        let outside = list(&mut s, p);
        assert_eq!(outside["certificates"][1], json!({"row": 2, "cover": all[1]["cover"], "valid_until": "2026-01-31"}));
        assert_eq!((&outside["personal_details_left_out"], &outside["names_left_out"]), (&json!(true), &Value::Null));
        assert!(!people(&outside), "{outside}");
    }
    // by the rows of the list
    let told = |checked: &Value| {
        let of = checked["welds"][0]["certificates"].as_array().unwrap().iter();
        of.map(|c| (c["row"].as_u64().unwrap(), c["expired"] == true, c["fit"].as_str().unwrap().to_owned())).collect::<Vec<_>>()
    };
    let row = |row: u64, expired: bool, fit: &str| (row, expired, fit.to_owned());
    // valid on its last day, not on the next
    let checked = check(&mut s, json!({"ids": [id], "on": "2026-01-31"}));
    assert_eq!(told(&checked), [row(2, false, "fits"), row(3, false, "fits"), row(1, false, "outside")]);
    assert!(checked["personal_details_left_out"] == true && !people(&checked), "{checked}");
    let assisted = crate::private_data::telling(true, || check(&mut s, json!({"on": "2026-01-31"})));
    assert_eq!((told(&assisted), &assisted["welds"][0]["certificates"][0]["certificate_no"]), (told(&checked), &json!("C-2")));
    assert!(!assisted.to_string().contains("Example Welder"), "the welder's identity is enough here");
    let checked = check(&mut s, json!({"on": "2026-02-01"}));
    assert_eq!(told(&checked), [row(3, false, "fits"), row(1, false, "outside"), row(2, true, "fits")]);
    assert_eq!(check(&mut s, json!({}))["on"].as_str().unwrap().len(), 10, "today");
    assert_eq!((s.doc.to_json(), s.undo.len()), (doc, undo), "never in the design");

    for (id, wrong) in [
        ("weld.library.certificate.set", json!({"certificate": {"welder_id": "W-07"}})),
        ("weld.library.certificate.set", json!({"certificate": {"welder_id": "W-07", "certificate_no": "C-1", "valid_until": "soon"}})),
        ("weld.library.certificate.delete", json!({"welder_id": "W-08", "certificate_no": "C-1"})),
        ("weld.library.certificate.check", json!({"on": "2026-02-30"})),
    ] {
        assert!(s.execute(id, &wrong).is_err(), "{id} {wrong}");
    }

    // no refusal repeats what was given, whoever checks the parameters
    let own = json!({"welder_id": "W-07", "name": "Example Welder"});
    let cut = json!({"format": "solidcraft-weld-library", "version": 2, "certificates": [own]}).to_string();
    let mut in_a_batch = 0;
    for level in [crate::schema::ParamCheck::Off, crate::schema::ParamCheck::Strict] {
        s.param_check = level;
        for (id, wrong) in [
            ("weld.library.certificate.set", json!({"certificate": {"welder_id": "W-07", "certificate_no": "C-9", "Example Welder": 1}})),
            ("weld.library.certificate.set", json!({"certificate": "Example Welder, W-07, C-9"})),
            (
                "weld.library.certificate.set",
                json!({"certificate": {"welder_id": "W-07", "certificate_no": "C-9", "multiple_electrodes": "Example Welder"}}),
            ),
            ("weld.library.certificate.set", json!({"certificate": {"welder_id": "W-07", "certificate_no": "C-9", "valid_until": "Example Welder"}})),
            ("weld.library.certificate.set", json!({"certificate": {"welder_id": "W-07 ", "certificate_no": "C-9"}})),
            ("weld.library.certificate.delete", json!({"welder_id": "W-07", "certificate_no": "C-9"})),
            ("weld.library.certificate.check", json!({"on": "C-9"})),
            ("weld.library.import", json!({"text": cut})),
            ("weld.library.import", json!({"text": cut.replace("\"W-07\"", "[\"W-07\"]")})),
            ("weld.library.import", json!({"text": cut.replace("\"name\"", "\"certificate_no\": \"C-9\", \"multiple_electrodes\"")})),
        ] {
            let refused = s.execute(id, &wrong).unwrap_err().to_string();
            assert!(!["W-07", "C-9", "Example Welder"].iter().any(|word| refused.contains(word)), "{id}: {refused}");
            // nor a batch, which looks at its steps before the first runs
            let steps = [json!({"command": id, "params": wrong})];
            if let Some(refusal) = crate::batch_preflight::check(&steps, crate::schema::ParamCheck::Strict, &[]) {
                assert_eq!(refusal.error, crate::params::bad(id, crate::private_data::UNREAD).to_string());
                in_a_batch += 1;
            }
        }
    }
    // the field that is none, the text for a record, the text for true or false: at both levels
    assert!(in_a_batch >= 6, "{in_a_batch}");
    s.param_check = crate::schema::ParamCheck::Off;

    // shared only when asked for
    let export = |s: &mut Session, p: Value| run(s, "weld.library.export", p, output_schema_for::<WeldLibraryExported>());
    let without = export(&mut s, json!({}));
    let text = without["text"].as_str().unwrap();
    assert_eq!((&without["certificates_left_out"], text.contains("W-07"), text.contains("\"version\": 1")), (&json!(3), false, true));
    // an outside program gets none, and no file is begun
    let file = profile.0.join("shared.json");
    for p in [json!({"certificates": true}), json!({"certificates": true, "path": file})] {
        let refused = s.execute("weld.library.export", &p).unwrap_err().to_string();
        assert!(refused.contains("no outside program is given") && !file.exists(), "{refused}");
    }
    let with = crate::private_data::telling(true, || export(&mut s, json!({"certificates": true})));
    assert_eq!((&with["certificates"], with["text"].as_str().unwrap().contains("\"version\": 2")), (&json!(3), true));
    let theirs = Profile::new("certificates-shared");
    let mut b = theirs.session();
    let imported = run(&mut b, "weld.library.import", json!({"text": with["text"]}), output_schema_for::<WeldLibraryImported>());
    assert_eq!(imported["added"], json!(["certificate 1", "certificate 2", "certificate 3"]), "not whose they are");

    // the last one gone, the file is again one the first version reads
    for number in ["C-1", "C-2", "C-3"] {
        s.execute("weld.library.certificate.delete", &json!({"welder_id": "W-07", "certificate_no": number})).unwrap();
    }
    assert!(std::fs::read_to_string(profile.file()).unwrap().contains("\"version\": 1"));
}

/// The library is the user's, not the design's: a plugin reaches it only with the `app` permission.
#[test]
fn a_plugin_needs_leave_for_the_library() {
    let ids: Vec<&str> = super::COMMANDS.iter().chain(super::super::weld_certificate::COMMANDS).map(|c| c.id).collect();
    assert_eq!(ids.len(), 11);
    assert!(ids.iter().all(|id| crate::plugin::command_group(id) == Some("app")), "{ids:?}");
}
