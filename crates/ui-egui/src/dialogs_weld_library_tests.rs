//! The form of the user's own weld library: what is typed comes into the library as weld.library.set takes
//! it. Every name here is made up.
use super::*;
use crate::dialogs::tool_body::Picks;
use crate::dialogs::{Dialog, run_dialog};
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
        ("thickness_mm.min", "0.125 in"),
        ("thickness_mm.max", "0.5"),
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
    drawn(&app, &mut d, Hand { types: &[("thickness_mm.min", ""), ("note", "made up")], ..Hand::default() });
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
    app.run(SET, json!({"filler": {"designation": "ISO 14341-A G 3Si1"}})).unwrap();
    assert_eq!(ids(&app), [SET]);
    let form = rows(&app).remove(0);
    run_item(&mut app, &form, egui::Pos2::ZERO);
    assert!(app.dialog.as_ref().is_some_and(|d| matches!(&d.kind, Kind::WeldLibrary(_))));
}

/// A library from a build that kept welders' certificates: at the first change the window says, until dismissed and in the
/// user's language, that they are kept no more and which file has them.
#[test]
fn the_window_says_once_where_a_library_s_certificates_are() {
    let (mut app, folder) = app("certificates");
    std::fs::create_dir_all(&folder.0).unwrap();
    let old = r#"{"format": "solidcraft-weld-library", "version": 2, "certificates": [{"welder_id": "W-07", "certificate_no": "C-1"}]}"#;
    std::fs::write(folder.0.join("weld-library.json"), old).unwrap();
    app.preferences.language = "de".into();
    let enter = |app: &mut SolveApp, number: &str| {
        app.status = None;
        let mut d = Dialog::for_command(app, SET).unwrap();
        drawn(app, &mut d, Hand { types: &[("number", number)], ..Hand::default() });
        run_dialog(app, &d).unwrap();
        app.status.clone().map(|(text, ..)| text).unwrap_or_default()
    };
    let told = enter(&mut app, "WPS-1");
    assert!(told.contains("nicht mehr") && told.contains("weld-library-with-certificates.json"), "{told}");
    assert!(app.status_sticky_at.is_some());
    assert_eq!(std::fs::read_to_string(folder.0.join("weld-library-with-certificates.json")).unwrap(), old);
    assert!(!enter(&mut app, "WPS-2").contains("weld-library-with-certificates"));
}
