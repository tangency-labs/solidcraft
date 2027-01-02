//! Edit Welds on several welds: what they share is shown, and only what is changed reaches them.
use super::*;
use crate::context_menu::{self, Target};
use crate::dialogs::run_dialog;
use crate::dialogs::tool_body::Picks;
use crate::tool_form::Element;

/// The form drawn with no window: texts typed and rows chosen by name, each by its id.
#[derive(Default)]
struct Hand<'a> {
    types: &'a [(&'a str, &'a str)],
    choose: &'a [(&'a str, &'a str)],
    /// Each row's id, with what stands in it and the greyed text of a blank one.
    seen: Vec<(String, String, String)>,
}
impl ToolBody for Hand<'_> {
    fn picks(&mut self, _: Picks<'_>) {}
    fn fields(&mut self, fields: Vec<Field<'_>>) {
        for field in fields {
            let id = field.id;
            match field.element {
                Element::Text { value, placeholder, .. } => {
                    self.seen.push((id.to_owned(), value.clone(), placeholder.to_owned()));
                    if let Some((_, text)) = self.types.iter().find(|(own, _)| *own == id) {
                        *value = (*text).to_owned();
                    }
                }
                Element::Choice { selected, options, .. } => {
                    self.seen.push((id.to_owned(), options[*selected].to_owned(), String::new()));
                    if let Some((_, name)) = self.choose.iter().find(|(own, _)| *own == id) {
                        *selected = options.iter().position(|option| option == name).expect("a row of that name");
                    }
                }
                Element::Status(text, _) | Element::Hint(text) => self.seen.push((id.to_owned(), text.to_owned(), String::new())),
                _ => {}
            }
        }
    }
}

fn drawn(app: &mut SolveApp, mut hand: Hand<'_>) -> Vec<(String, String, String)> {
    let Some(Kind::WeldsEdit(form)) = app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("the form for several welds") };
    rows(&mut hand, form);
    hand.seen
}

fn done(app: &mut SolveApp) -> Result<(), String> {
    let d = app.dialog.take().unwrap();
    run_dialog(app, &d)
}

/// Three fillets on joints of their own, and how they were saved: the first two share the filler and differ in
/// WPS, quality and tests.
fn three(app: &mut SolveApp) -> [u64; 3] {
    let ids = [0, 1, 2].map(|n| crate::dialogs_weld::tests::tee_weld(app, n));
    let first = json!({"filler": "G 3Si1", "wps": "WPS-1", "quality": "ISO 5817-B", "ndt": {"methods": {"VT": 100.0}, "note": "old"}});
    for (id, set) in [(ids[0], first), (ids[1], json!({"filler": "G 3Si1", "wps": "WPS-2"}))] {
        app.run(EDIT, json!({"ids": [id], "set": set})).unwrap();
    }
    ids
}

fn saved(app: &SolveApp) -> Vec<WeldSettings> {
    app.session.doc.welds.iter().map(|w| w.settings.clone()).collect()
}

#[test]
fn several_welds_are_edited_together_and_only_in_what_is_changed_w687() {
    crate::i18n::install();
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    let ids = three(&mut app);
    let before = saved(&app);
    crate::browser::set_picked_welds(&mut app, vec![ids[0], ids[1]], ids[1]);
    let items = context_menu::items(&app, &Target::Weld { id: ids[0] });
    let item = items.iter().find(|item| item.label == tr!("cmd.weld.edit")).expect("Edit Welds");
    context_menu::run_item(&mut app, item, egui::pos2(0.0, 0.0));

    let seen = drawn(&mut app, Hand::default());
    let row = |id: &str| seen.iter().find(|(own, ..)| own == id).map(|(_, text, blank)| (text.as_str(), blank.as_str())).unwrap();
    let differs = tr!("ui.weld.several.differs");
    assert_eq!((row("filler"), row("wps"), row("ndt")), (("G 3Si1", tr!("ui.weld.several.not_set")), ("", differs), ("", differs)));
    assert_eq!((row("quality").0, row("position").0), (differs, tr!("ui.weld.several.not_set")));

    assert!(!seen.iter().any(|(id, ..)| id == "emptied"), "{seen:?}");

    // nothing changed: nothing is done, so there is no step to undo
    let undo = app.session.undo.len();
    done(&mut app).unwrap();
    assert_eq!((saved(&app), app.session.undo.len()), (before.clone(), undo));

    edit(&mut app, vec![ids[0], ids[1]]);
    drawn(&mut app, Hand { types: &[("tail_text", " site "), ("ndt", "at random")], choose: &[("quality", "ISO 5817-C")], ..Hand::default() });
    done(&mut app).unwrap();
    let now = saved(&app);
    for (now, before) in now.iter().zip(&before).take(2) {
        assert_eq!((now.tail_text.as_deref(), now.quality.as_deref()), (Some("site"), Some("ISO 5817-C")));
        assert_eq!((&now.wps, &now.filler, &now.process, &now.size), (&before.wps, &before.filler, &before.process, &before.size));
        // the methods are each weld's own still
        let (ndt, own) = (now.ndt.clone().unwrap(), before.ndt.clone().unwrap_or_default());
        assert_eq!((ndt.note.as_deref(), ndt.methods), (Some("at random"), own.methods));
    }
    assert_eq!(now[2], before[2], "a weld not picked");
    assert_eq!(app.session.undo.len(), undo + 1);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(saved(&app), before);
}

/// H9 (W65): fillets of a 3 and a 4 told as different, then all a 5 and concave in one step, all else as it was. A size
/// emptied changes nothing. Beside a butt weld, which has other sizes, there is no such row.
#[test]
fn the_sizes_and_the_finish_of_several_welds_are_set_together_h9() {
    crate::i18n::install();
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    let ids = three(&mut app);
    app.run(EDIT, json!({"ids": [ids[1]], "set": {"size": {"a": 4}}})).unwrap();
    let before = saved(&app);
    edit(&mut app, ids.to_vec());
    let differs = tr!("ui.weld.several.differs");
    let seen = drawn(&mut app, Hand { types: &[("size_a", "5")], choose: &[("face", tr!("ui.weld.concave"))], ..Hand::default() });
    assert!(seen.contains(&("size_a".to_owned(), String::new(), differs.to_owned())), "{seen:?}");
    let undo = app.session.undo.len();
    done(&mut app).unwrap();
    assert_eq!(app.session.undo.len(), undo + 1);
    for (now, before) in saved(&app).iter().zip(&before) {
        assert_eq!((now.size["a"], now.face.as_str()), (5.0, "concave"));
        assert_eq!((&now.wps, &now.picks, &now.quality), (&before.wps, &before.picks, &before.quality));
    }
    edit(&mut app, ids.to_vec());
    drawn(&mut app, Hand { types: &[("size_a", "")], ..Hand::default() });
    done(&mut app).unwrap();
    assert_eq!(app.session.undo.len(), undo + 1);

    app.session.doc_mut().welds[2].settings.weld_type = "butt".into();
    edit(&mut app, ids.to_vec());
    let seen = drawn(&mut app, Hand::default());
    assert!(!seen.iter().any(|(id, ..)| id.starts_with("size_") || id == "face"), "{seen:?}");
}

/// Of the treatment only the part that is changed reaches the welds: each keeps its own of the others.
#[test]
fn one_part_of_the_treatment_is_changed_and_the_others_stay_f038m() {
    crate::i18n::install();
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    let ids = three(&mut app);
    for (id, treatment) in
        [(ids[0], json!({"preheat": "min 100 °C", "interpass": "max 250 °C", "pwht": "580 °C 2 h"})), (ids[1], json!({"low_hydrogen": true}))]
    {
        app.run(EDIT, json!({"ids": [id], "set": {"treatment": treatment}})).unwrap();
    }
    let before = saved(&app);
    edit(&mut app, ids.to_vec());
    drawn(&mut app, Hand { types: &[("preheat", "min 150 °C")], ..Hand::default() });
    done(&mut app).unwrap();
    let parts = |weld: &WeldSettings| weld.treatment.clone().map(|t| (t.preheat, t.interpass, t.pwht, t.low_hydrogen));
    let preheat = || Some("min 150 °C".to_owned());
    let want = [
        Some((preheat(), Some("max 250 °C".to_owned()), Some("580 °C 2 h".to_owned()), false)),
        Some((preheat(), None, None, true)),
        Some((preheat(), None, None, false)),
    ];
    assert_eq!(saved(&app).iter().map(parts).collect::<Vec<_>>(), want);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(saved(&app), before);

    // interpass edited independently on all welds: preheat, PWHT and low hydrogen stay each weld's own
    edit(&mut app, ids.to_vec());
    let seen = drawn(&mut app, Hand { types: &[("interpass", "max 200 °C")], ..Hand::default() });
    assert!(seen.contains(&("interpass".to_owned(), String::new(), tr!("ui.weld.several.differs").to_owned())), "{seen:?}");
    done(&mut app).unwrap();
    let interpass = || Some("max 200 °C".to_owned());
    let want_interpass = [
        Some((Some("min 100 °C".to_owned()), interpass(), Some("580 °C 2 h".to_owned()), false)),
        Some((None, interpass(), None, true)),
        Some((None, interpass(), None, false)),
    ];
    assert_eq!(saved(&app).iter().map(parts).collect::<Vec<_>>(), want_interpass);
    // clearing interpass removes the third weld's empty treatment while keeping the first two's other fields
    edit(&mut app, ids.to_vec());
    drawn(&mut app, Hand { types: &[("interpass", "")], ..Hand::default() });
    done(&mut app).unwrap();
    assert_eq!(
        saved(&app).iter().map(parts).collect::<Vec<_>>(),
        [Some((Some("min 100 °C".to_owned()), None, Some("580 °C 2 h".to_owned()), false)), Some((None, None, None, true)), None,]
    );
    app.run("edit.undo", json!({})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(saved(&app), before);

    // low hydrogen off on all of them: the second weld's treatment was nothing else, so it goes
    edit(&mut app, ids.to_vec());
    drawn(&mut app, Hand { choose: &[("low_hydrogen", "Not set")], ..Hand::default() });
    done(&mut app).unwrap();
    assert_eq!(saved(&app).iter().map(parts).collect::<Vec<_>>(), [parts(&before[0]), None, None]);

    // welds with no consumable (friction, 42) are not asked for it
    app.run(EDIT, json!({"ids": ids, "set": {"process": "42"}})).unwrap();
    edit(&mut app, ids.to_vec());
    assert!(!drawn(&mut app, Hand::default()).iter().any(|(id, ..)| id == "low_hydrogen"));
}

/// A row they differ in is taken off them all by typing in it and emptying it; one that is refused changes no weld.
#[test]
fn a_row_emptied_is_taken_off_and_a_refusal_changes_no_weld_w687() {
    crate::i18n::install();
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    let ids = three(&mut app);
    edit(&mut app, ids.to_vec());
    drawn(&mut app, Hand { types: &[("wps", "x"), ("ndt", "x")], ..Hand::default() });
    drawn(&mut app, Hand { types: &[("wps", ""), ("ndt", "")], ..Hand::default() });
    let seen = drawn(&mut app, Hand::default());
    assert!(seen.contains(&("wps".to_owned(), String::new(), tr!("ui.weld.several.not_set").to_owned())), "{seen:?}");
    let taken_off = tr!("ui.weld.several.emptied", names = "WPS, Testing note");
    assert!(seen.contains(&("emptied".to_owned(), taken_off, String::new())), "{seen:?}");
    done(&mut app).unwrap();
    let now = saved(&app);
    assert!(now.iter().all(|weld| weld.wps.is_none()));
    let methods = now[0].ndt.as_ref().map(|ndt| (ndt.note.clone(), ndt.methods.len()));
    assert_eq!((methods, &now[1].ndt, &now[2].ndt), (Some((None, 1)), &None, &None));

    // a WPS has at most 64 bytes, a testing note 256: the note's step is refused after the first one ran
    let long = "x".repeat(257);
    edit(&mut app, ids.to_vec());
    drawn(&mut app, Hand { types: &[("wps", "WPS-3"), ("ndt", long.as_str())], ..Hand::default() });
    done(&mut app).unwrap_err();
    assert_eq!(saved(&app), now);
}

/// The welds too large for their joints are listed, and OK gives them the sizes that fit only where that is ticked; with
/// none there is no such row (w868).
#[test]
fn welds_too_large_take_the_sizes_that_fit_when_ticked_w868() {
    crate::i18n::install();
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    let ids = three(&mut app);
    edit(&mut app, ids.to_vec());
    let listed = |app: &mut SolveApp| {
        let rows = drawn(app, Hand::default()).into_iter();
        rows.filter(|(id, ..)| id.starts_with("fit")).map(|(_, text, _)| text).collect::<Vec<_>>()
    };
    assert!(listed(&mut app).is_empty(), "drawn as asked");
    let form = |app: &mut SolveApp, on: bool| {
        let Some(Kind::WeldsEdit(form)) = app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("the form for several welds") };
        form.fit = Fit { welds: vec![(ids[1], "W2: a 2.00 mm fits".into())], on };
        form.steps(&app.session.doc)
    };
    assert!(form(&mut app, false).is_empty());
    assert_eq!(listed(&mut app), [tr!("ui.weld.several.fit_which"), "W2: a 2.00 mm fits"]);
    assert_eq!(form(&mut app, true), [(EDIT, json!({"ids": [ids[1]], "fit": true}))]);
}

/// A weld deleted while the form is open (by a program, say) does not keep the others from being edited.
#[test]
fn a_weld_deleted_while_the_form_is_open_is_left_out_w687() {
    crate::i18n::install();
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    let ids = three(&mut app);
    edit(&mut app, vec![ids[0], ids[1]]);
    drawn(&mut app, Hand { types: &[("wps", "WPS-9"), ("ndt", "at random")], ..Hand::default() });
    let d = app.dialog.take().unwrap();
    app.run("weld.delete", json!({"ids": [ids[0]]})).unwrap();
    run_dialog(&mut app, &d).unwrap();
    let now: Vec<_> = saved(&app).into_iter().map(|weld| (weld.wps, weld.ndt.and_then(|ndt| ndt.note))).collect();
    assert_eq!(now, [(Some("WPS-9".to_owned()), Some("at random".to_owned())), (None, None)]);
}
