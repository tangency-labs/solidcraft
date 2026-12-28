//! The form of the user's own weld library: what is typed comes into the library as weld.library.set takes
//! it, and nothing of a certificate goes anywhere else. Every name here is made up.
use super::*;
use crate::dialogs::tool_body::Picks;
use crate::dialogs::{Dialog, apply_commands, run_dialog};
use crate::tool_form::Element;

/// A settings folder that is gone again after the test.
struct Folder(std::path::PathBuf);
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// An app whose library is in a folder of its own; there is none yet.
fn app(name: &str) -> (SolveApp, Folder) {
    crate::i18n::install();
    let folder = Folder(std::env::temp_dir().join(format!("solidcraft-weld-library-{name}-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&folder.0);
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.session.plugin_state.user.user_settings_dir = Some(folder.0.clone());
    (app, folder)
}

/// The form drawn with no window: texts typed, a row chosen, an action clicked or a box ticked, each by its id.
#[derive(Default)]
struct Hand<'a> {
    types: &'a [(&'a str, &'a str)],
    choose: &'a [(&'a str, usize)],
    press: &'a [&'a str],
    /// The ids of the fields, and what they show.
    seen: Vec<String>,
}
impl Hand<'_> {
    fn field(&mut self, field: Field<'_>) {
        self.seen.push(field.id.to_owned());
        match field.element {
            Element::Text { value, .. } => {
                if let Some((_, text)) = self.types.iter().find(|(id, _)| *id == field.id) {
                    *value = (*text).to_owned();
                }
                self.seen.push(value.clone());
            }
            Element::Choice { selected, options, .. } => {
                if let Some((_, row)) = self.choose.iter().find(|(id, _)| *id == field.id) {
                    *selected = *row;
                }
                self.seen.extend(options.iter().map(|option| (*option).to_owned()));
            }
            Element::Toggle(_, on) | Element::Binary { value: on, .. } => *on ^= self.press.contains(&field.id),
            Element::Action { clicked, enabled, .. } => *clicked |= enabled && self.press.contains(&field.id),
            Element::Section { children, .. } => children.into_iter().for_each(|child| self.field(child)),
            _ => {}
        }
    }
}
impl ToolBody for Hand<'_> {
    fn picks(&mut self, _: Picks<'_>) {}
    fn fields(&mut self, fields: Vec<Field<'_>>) {
        fields.into_iter().for_each(|field| self.field(field));
    }
}

/// Whether `text` has anything of the made-up welder.
fn people(text: &str) -> bool {
    ["W-07", "EX-4711", "Example Welder"].iter().any(|own| text.contains(own))
}

fn drawn(app: &SolveApp, d: &mut Dialog, mut hand: Hand<'_>) -> Vec<String> {
    let Kind::WeldLibrary(form) = &mut d.kind else { panic!() };
    rows(app, &mut hand, form);
    hand.seen
}

#[test]
fn a_procedure_is_entered_changed_and_deleted() {
    let (mut app, folder) = app("procedure");
    app.run("document.units", json!({"units": "in"})).unwrap();
    let mut d = Dialog::for_command(&app, SET).expect("search offers the form");
    drawn(&app, &mut d, Hand::default());
    assert_eq!(run_dialog(&mut app, &d).unwrap_err(), tr!("ui.weld.library.unnamed"));
    assert!(!folder.0.exists(), "opening the form, and an OK that is refused, write nothing");

    // 0.125 in = 3.175 mm; a bare 0.5 is inches here = 12.7 mm
    drawn(&app, &mut d, Hand { press: &["weld_run_add", "fillet"], ..Hand::default() });
    let types = [
        ("number", " WPS-017 "),
        ("processes", "135, 138"),
        ("positions", "pa pb"),
        ("materials", "S355; Steel, mild"),
        ("thickness_mm/min", "0.125 in"),
        ("thickness_mm/max", "0.5"),
        ("designation", "ISO 14341-A G 3Si1"),
        ("preheat", "min 100 °C"),
        ("current", "180 - 220 A"),
    ];
    drawn(&app, &mut d, Hand { types: &types, choose: &[("form", 2)], ..Hand::default() });
    run_dialog(&mut app, &d).unwrap();
    let held = |app: &mut SolveApp| app.run("weld.library.list", json!({})).unwrap()["procedures"].clone();
    let procedure = held(&mut app)[0]["procedure"].clone();
    let cover = json!({
        "processes": ["135", "138"], "weld_kinds": ["fillet"], "positions": ["PA", "PB"], "materials": ["S355", "Steel, mild"],
        "thickness_mm": {"min": 3.175, "max": 12.7},
    });
    assert_eq!(
        procedure,
        json!({
            "number": "WPS-017", "cover": cover, "filler": {"designation": "ISO 14341-A G 3Si1", "form": "wire"},
            "preheat": "min 100 °C", "runs": [{"current": "180 - 220 A"}],
        })
    );

    // picked again: what it is stands in the rows, and what nobody changed stays as it was
    let mut d = Dialog::for_command(&app, SET).unwrap();
    let seen = drawn(&app, &mut d, Hand { choose: &[("weld_library_entry", 0)], ..Hand::default() });
    assert!(["0.5 in", "S355; Steel, mild", "180 - 220 A"].iter().all(|text| seen.iter().any(|own| own == text)), "{seen:?}");
    drawn(&app, &mut d, Hand { types: &[("thickness_mm/min", ""), ("note", "made up")], ..Hand::default() });
    run_dialog(&mut app, &d).unwrap();
    let mut changed = procedure;
    changed["note"] = json!("made up");
    changed["cover"]["thickness_mm"] = json!({"max": 12.7});
    assert_eq!(held(&mut app).as_array().map(Vec::len), Some(1));
    assert_eq!(held(&mut app)[0]["procedure"], changed);

    // a new one of that number does not go in its place; the one picked can be deleted
    let mut d = Dialog::for_command(&app, SET).unwrap();
    drawn(&app, &mut d, Hand { types: &[("number", "WPS-017")], ..Hand::default() });
    assert_eq!(run_dialog(&mut app, &d).unwrap_err(), tr!("ui.weld.library.taken"));
    // nor in the place of one entered since the form read the library, as another window does
    drawn(&app, &mut d, Hand { types: &[("number", "WPS-018")], ..Hand::default() });
    app.run(SET, json!({"procedure": {"number": "WPS-018", "cover": {}}})).unwrap();
    assert_eq!(run_dialog(&mut app, &d).unwrap_err(), tr!("ui.weld.library.taken"));
    app.run("weld.library.delete", json!({"procedure": "WPS-018"})).unwrap();
    drawn(&app, &mut d, Hand { choose: &[("weld_library_entry", 0)], press: &["weld_library_delete"], ..Hand::default() });
    run_dialog(&mut app, &d).unwrap();
    assert_eq!(held(&mut app), json!([]));

    // the same form takes a filler alone
    let mut d = Dialog::for_command(&app, SET).unwrap();
    let types = [("designation", "ISO 14341-A G 3Si1"), ("density", "7850")];
    drawn(&app, &mut d, Hand { types: &types, choose: &[("weld_library_what", 1)], ..Hand::default() });
    run_dialog(&mut app, &d).unwrap();
    let fillers = app.run("weld.library.list", json!({})).unwrap()["fillers"].clone();
    assert_eq!(fillers, json!([{"designation": "ISO 14341-A G 3Si1", "density": 7850.0}]));
}

/// A butt weld on a pipe of 114.3 x 6.3 mm in PH, TIG, FM1: ISO 9606-1 gives from 3 to 2 x 6.3 = 12.6 mm
/// (Table 6), from 0.5 x 114.3 = 57.15 mm outside diameter (Table 7), PA, PE and PF (Table 9), FM1 and FM2
/// (Table 3).
#[test]
fn a_range_is_proposed_on_a_click_and_can_be_changed() {
    let (mut app, _folder) = app("range");
    let mut d = Dialog::for_command(&app, SET_CERTIFICATE).unwrap();
    drawn(&app, &mut d, Hand { press: &["test_product"], ..Hand::default() });
    let types = [
        ("welder_id", "W-07"),
        ("certificate_no", "EX-4711"),
        ("test_process", "141"),
        ("test_thickness", "6.3"),
        ("test_diameter", "114.3 mm"),
        ("thickness_mm/max", "5"),
    ];
    // of a butt weld on a pipe: PA, PC, PH
    drawn(&app, &mut d, Hand { types: &types, choose: &[("test_position", 2), ("test_filler_group", 1)], ..Hand::default() });
    let asked = |d: &Dialog| {
        let Kind::WeldLibrary(form) = &d.kind else { panic!() };
        form.asked(&app.session.doc, None).unwrap().1["certificate"].clone()
    };
    assert_eq!(asked(&d)["cover"], json!({"thickness_mm": {"max": 5.0}}), "nothing is proposed unasked");
    drawn(&app, &mut d, Hand { press: &["test_propose"], ..Hand::default() });
    let cover = json!({
        "processes": ["141", "142", "143", "145"], "weld_kinds": ["butt"], "positions": ["PA", "PE", "PF", "PH"],
        "thickness_mm": {"min": 3.0, "max": 12.6}, "outside_diameter_mm": {"min": 57.15},
    });
    let made = asked(&d);
    assert_eq!((&made["cover"], &made["filler_group"], &made["standard"]), (&cover, &json!("FM1, FM2"), &json!("ISO 9606-1")));
    let seen = drawn(&app, &mut d, Hand { types: &[("positions", "PA")], ..Hand::default() });
    assert!(seen.iter().any(|id| id == "test_told") && !seen.iter().any(|id| id == "test_refused"), "{seen:?}");
    assert_eq!(asked(&d)["cover"]["positions"], json!(["PA"]), "the user's word counts");

    // W72: tested with gas backing and a solid rod: Table 11 and Table 5; the note stays the user's
    let more = [("test_backing", 4), ("test_filler_type", 1)];
    drawn(&app, &mut d, Hand { choose: &more, ..Hand::default() });
    drawn(&app, &mut d, Hand { press: &["test_propose"], ..Hand::default() });
    let made = asked(&d);
    assert_eq!((&made["backing"], &made["filler_types"]), (&json!("ss mb, bs, ss gb"), &json!("S, M")));
    drawn(&app, &mut d, Hand { types: &[("note", "my own")], choose: &[("test_filler_type", 0)], ..Hand::default() });
    drawn(&app, &mut d, Hand { press: &["test_propose"], ..Hand::default() });
    assert_eq!(asked(&d)["note"], json!("my own"));
    assert_eq!(asked(&d).get("filler_types"), None, "not said now, and what was proposed goes");
    // H104: a backing typed by hand stays, and the standard's is told
    drawn(&app, &mut d, Hand { types: &[("backing", "with backing gas")], ..Hand::default() });
    drawn(&app, &mut d, Hand { press: &["test_propose"], ..Hand::default() });
    assert_eq!(asked(&d)["backing"], json!("with backing gas"));

    // a process the standard does not have changes nothing, and is told
    drawn(&app, &mut d, Hand { types: &[("test_process", "21")], press: &["test_propose"], ..Hand::default() });
    let seen = drawn(&app, &mut d, Hand::default());
    assert!(seen.iter().any(|id| id == "test_refused") && !seen.iter().any(|id| id == "test_told"), "{seen:?}");
    assert_eq!(asked(&d)["cover"]["thickness_mm"], cover["thickness_mm"]);

    // without filler only the material group of the test is covered (5.6, NOTE): nothing until it is entered,
    // and no filler group
    let propose = || Hand { press: &["test_propose"], ..Hand::default() };
    drawn(&app, &mut d, Hand { types: &[("test_process", "142")], ..propose() });
    assert_eq!(asked(&d)["cover"]["processes"], cover["processes"]);
    drawn(&app, &mut d, Hand { types: &[("material_group", "8.1")], ..Hand::default() });
    drawn(&app, &mut d, propose());
    let made = asked(&d);
    assert_eq!((&made["cover"]["processes"], &made["cover"]["material_group"]), (&json!(["142"]), &json!("8.1")));
    assert_eq!(made.get("filler_group"), None);

    // another test piece, and what was told of the last one goes
    drawn(&app, &mut d, Hand { types: &[("test_thickness", "8")], ..Hand::default() });
    assert!(!drawn(&app, &mut d, Hand::default()).iter().any(|id| id == "test_told"));
    // nothing over a certificate to another standard
    drawn(&app, &mut d, Hand { types: &[("standard", "AWS D1.1")], ..Hand::default() });
    drawn(&app, &mut d, propose());
    assert!(drawn(&app, &mut d, Hand::default()).iter().any(|id| id == "test_refused"));
    assert_eq!(asked(&d)["cover"], made["cover"]);
    run_dialog(&mut app, &d).unwrap();
}

/// H104: a butt weld on a plate of 10 in PF by 141, with a supplementary fillet weld (5.4 e): its fillet welds are a further range,
/// PA, PB and PF from 3 mm (Tables 8 and 10), once, however often it is proposed. Then 135 as a further range, 9 mm on material
/// backing: 3 to 18 mm (Table 6). It is saved and read back, and a click takes a range out.
#[test]
fn a_certificate_has_further_ranges_h104() {
    let (mut app, _folder) = app("further");
    let mut d = Dialog::for_command(&app, SET_CERTIFICATE).unwrap();
    let asked = |d: &Dialog, app: &SolveApp| {
        let Kind::WeldLibrary(form) = &d.kind else { panic!() };
        form.asked(&app.session.doc, None).unwrap().1["certificate"].clone()
    };
    let types = [("welder_id", "W-07"), ("certificate_no", "EX-4711"), ("test_process", "141"), ("test_thickness", "10")];
    // of a butt weld on a plate: PA, PC, PE, PF
    drawn(&app, &mut d, Hand { types: &types, choose: &[("test_position", 3)], press: &["test_fillets"], ..Hand::default() });
    for _ in 0..2 {
        drawn(&app, &mut d, Hand { press: &["test_propose"], ..Hand::default() });
    }
    let made = asked(&d, &app);
    assert_eq!((&made["cover"]["weld_kinds"], &made["cover"]["positions"]), (&json!(["butt"]), &json!(["PA", "PF"])));
    let fillets = json!([{"cover": {
        "processes": ["141", "142", "143", "145"], "weld_kinds": ["fillet"], "positions": ["PA", "PB", "PF"],
        "thickness_mm": {"min": 3.0}, "outside_diameter_mm": {"min": 500.0},
    }}]);
    assert_eq!(made["more"], fillets);

    let types = [("test_process", "135"), ("test_thickness", "9")];
    drawn(&app, &mut d, Hand { types: &types, choose: &[("test_backing", 2)], press: &["test_fillets"], ..Hand::default() });
    drawn(&app, &mut d, Hand { press: &["test_further"], ..Hand::default() });
    let made = asked(&d, &app);
    assert_eq!(made["cover"]["processes"], json!(["141", "142", "143", "145"]), "the first range stays");
    let second = &made["more"][1];
    assert_eq!((&second["cover"]["processes"], &second["backing"]), (&json!(["135", "138"]), &json!("ss mb, bs")));
    assert_eq!(second["cover"]["thickness_mm"], json!({"min": 3.0, "max": 18.0}));
    run_dialog(&mut app, &d).unwrap();

    let mut d = Dialog::for_command(&app, SET_CERTIFICATE).unwrap();
    drawn(&app, &mut d, Hand { choose: &[("weld_library_entry", 0)], ..Hand::default() });
    assert_eq!(asked(&d, &app)["more"], made["more"]);
    // (every section's button is pressed at once: the last of them counts)
    drawn(&app, &mut d, Hand { press: &["weld_range_remove"], ..Hand::default() });
    assert_eq!(asked(&d, &app)["more"], fillets);
}

/// The Welds folder's menu has each form once the library holds something for it, and a click opens it.
#[test]
fn the_welds_folder_s_menu_has_a_form_once_the_library_holds_something_w72() {
    use crate::context_menu::{Target, entries, run_item};
    let (mut app, _folder) = app("menu");
    let rows = |app: &SolveApp| {
        let all = entries(app, &Target::Folder { component: 0, folder: "welds".into(), scope: "c0".into() });
        all.into_iter().filter(|item| item.id.starts_with("weld.library.")).collect::<Vec<_>>()
    };
    let ids = |app: &SolveApp| rows(app).into_iter().map(|item| item.id).collect::<Vec<_>>();
    crate::dialogs_weld::tests::tee_weld(&mut app, 0);
    assert!(ids(&app).is_empty());
    app.run(SET_CERTIFICATE, json!({"certificate": {"welder_id": "W-07", "certificate_no": "EX-4711", "cover": {}}})).unwrap();
    assert_eq!(ids(&app), [SET_CERTIFICATE]);
    app.run(SET, json!({"filler": {"designation": "ISO 14341-A G 3Si1"}})).unwrap();
    assert_eq!(ids(&app), [SET, SET_CERTIFICATE]);
    let certificate = rows(&app).remove(1);
    run_item(&mut app, &certificate, egui::Pos2::ZERO);
    assert!(app.dialog.as_ref().is_some_and(|d| matches!(&d.kind, Kind::WeldLibrary(form) if form.of == Of::Certificate)));
}

/// The button is there once a certificate is saved. The file has the certificate, the status line says neither whose it is
/// nor where it went, and a program outside is refused the same export before and after.
#[test]
fn the_library_is_exported_with_its_certificates_on_a_click_alone_w72() {
    let mut h = crate::scenario::Harness::new();
    h.app.preferences.language = "en".into();
    h.app.session.plugin_state.user.user_settings_dir = Some(h.dir.join("settings"));
    let file = h.dir.join("Example Welder.json");
    let picked = file.to_string_lossy().into_owned();
    h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(picked.clone())))));
    let button = |seen: &[String]| seen.iter().any(|id| id == "weld_library_export");
    let mut d = Dialog::for_command(&h.app, SET_CERTIFICATE).unwrap();
    assert!(!button(&drawn(&h.app, &mut d, Hand::default())), "nothing to export");
    let own = json!({"welder_id": "W-07", "certificate_no": "EX-4711", "name": "Example Welder", "cover": {}});
    h.app.run(SET_CERTIFICATE, json!({"certificate": own})).unwrap();
    let outside = |h: &mut crate::scenario::Harness| h.app.run("weld.library.export", json!({"certificates": true})).is_err();
    assert!(outside(&mut h));

    let mut d = Dialog::for_command(&h.app, SET_CERTIFICATE).unwrap();
    assert!(button(&drawn(&h.app, &mut d, Hand { press: &["weld_library_export"], ..Hand::default() })));
    let Kind::WeldLibrary(form) = &mut d.kind else { panic!() };
    export_asked(&mut h.app, form);
    h.frames(3);
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("EX-4711") && text.contains("Example Welder"), "{text}");
    assert!(!people(&h.call("ui.messages", json!({})).to_string()));
    assert!(!solidcraft_engine::private_data::was_told() && outside(&mut h));
}

#[test]
fn a_certificate_is_entered_and_told_nowhere_else() {
    let (mut app, _folder) = app("certificate");
    let mut d = Dialog::for_command(&app, SET_CERTIFICATE).expect("search offers the form");
    let types = [("welder_id", "W-07"), ("certificate_no", "EX-4711"), ("name", "Example Welder"), ("valid_until", "2030-12-31")];
    drawn(&app, &mut d, Hand { types: &types, choose: &[("multiple_electrodes", 2)], ..Hand::default() });
    // what ui.inspect and a problem report say of the open form
    assert_eq!(apply_commands(&app, &d), Ok(Vec::new()));
    assert!(!people(&format!("{:?}", d.kind)));
    run_dialog(&mut app, &d).unwrap();
    let list = |app: &mut SolveApp| app.run("weld.library.certificate.list", json!({"names": true})).unwrap();
    assert!(!people(&list(&mut app).to_string()), "an outside program is not told whose it is");
    let listed = solidcraft_engine::private_data::telling(true, || list(&mut app));
    let held = json!([listed["certificates"][0]["certificate"]]);
    let whole = json!([{
        "welder_id": "W-07", "certificate_no": "EX-4711", "name": "Example Welder", "cover": {}, "multiple_electrodes": false,
        "valid_until": "2030-12-31",
    }]);
    assert_eq!(held, whole);

    // and in no picture the app takes of itself
    let mut d = Dialog::for_command(&app, SET_CERTIFICATE).unwrap();
    let seen = drawn(&app, &mut d, Hand { choose: &[("weld_library_entry", 0)], ..Hand::default() });
    assert!(people(&seen.join("\n")), "{seen:?}");
    app.shots.queued.push((1, 0.0, 0));
    assert_eq!(drawn(&app, &mut d, Hand::default()), ["weld_library_pictured"]);
    app.shots.queued.clear();
    assert!(people(&drawn(&app, &mut d, Hand::default()).join("\n")), "back once the picture is there");
}

/// A program on the control channel opens the form and its list by itself, and asks for all that is on
/// screen. (That the library itself tells it no more is tested with `weld.library.certificate.list`.)
#[test]
fn an_outside_client_sees_nothing_of_a_certificate() {
    let mut h = crate::scenario::Harness::new();
    h.app.preferences.language = "en".into();
    h.app.session.plugin_state.user.user_settings_dir = Some(h.dir.join("settings"));
    let own = json!({"welder_id": "W-07", "certificate_no": "EX-4711", "name": "Example Welder", "cover": {}});
    h.app.run(SET_CERTIFICATE, json!({"certificate": own})).unwrap();
    let ask = |h: &mut crate::scenario::Harness| {
        let mut said = String::new();
        for (method, params) in [
            ("ui.handles", json!({"prefix": ""})),
            ("ui.inspect", json!({})),
            ("ui.describe", json!({"all": true})),
            ("ui.messages", json!({})),
            ("ui.documents", json!({})),
            ("ui.browser", json!({})),
            ("ui.selection", json!({})),
            ("document.inspect", json!({})),
            ("document.export", json!({})),
        ] {
            said += &h.call(method, params).to_string();
        }
        said
    };

    let started = h.call("ui.start", json!({"command": SET_CERTIFICATE}));
    assert_eq!(started["result"]["dialog"]["command"], SET_CERTIFICATE);
    let list = format!("dialog:{}", tr!(h.app, "ui.weld.library.entry"));
    let at = crate::scenario::handle_at(&list).expect("the row itself can be found");
    h.call("ui.click", json!({"x": at.x, "y": at.y}));
    let entry = "W-07 · EX-4711";
    let [x, y] = h.widget(entry).expect("the user sees the open list");
    let said = ask(&mut h);
    assert!(said.contains(&list) && !people(&said), "{said}");
    assert_eq!(h.call("ui.at", json!({"handle": format!("{list}:{entry}")}))["ok"], false);

    // picked, its name stands in a row of the form: for the user alone
    h.call("ui.click", json!({"x": x, "y": y}));
    assert!(h.widget("Example Welder").is_some(), "the user sees the entry picked");
    let said = ask(&mut h);
    assert!(said.contains(&list) && !people(&said), "{said}");
}
