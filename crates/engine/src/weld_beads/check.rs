//! The Weld Check view (`inspect.weld_check`, #24180 W69 and W64): each weld's grade read from what its builder
//! told of the beads held for the view, with nothing built for it. View state, never saved.
use crate::Session;
use crate::schema::weld_check::{WeldFinding, WeldGrade};
use solidcraft_color::AnalysisColors;
use solidcraft_doc::weld::WeldRecord;
use solidcraft_doc::weld_build::WeldNotice;
use solidcraft_doc::weld_process::{CHECK_FAULT, Look};
use solidcraft_doc::{Document, ModelState};
use solidcraft_feature_weld::weld_grade::{Finding, Grade, changed_since, counts, of_record, of_tests};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Weak};

/// The view's switch, and the grades last read.
#[derive(Default)]
pub(super) struct Check {
    on: bool,
    /// What the grades were read of (the design, its model and [`super::WeldBeads::told`]), the grades and what they come
    /// from: the view asks for them at every frame and bead.
    kept: Option<(Weak<Document>, Weak<ModelState>, u64, Checked)>,
    /// The vent and drain holes of the galvanised parts, as last read (W70).
    pub(super) vents: Option<super::vents::Vents>,
}

/// Each graded weld's grade, by its id, and what was said of the welds, the worst first.
type Checked = (Arc<BTreeMap<u64, WeldGrade>>, Arc<[WeldFinding]>);

impl WeldGrade {
    /// Its colour in the view and the legend: a draft analysis's green, yellow and red.
    pub fn colour(self, colours: &AnalysisColors) -> [f32; 3] {
        let [ok, notice, fault] = colours.draft;
        match self {
            Self::Ok => ok,
            Self::Notice => notice,
            Self::Fault => fault,
        }
    }
}

impl Session {
    /// Whether the Weld Check view is on.
    pub fn weld_check(&self) -> bool {
        self.weld_beads.lock().is_ok_and(|held| held.check.on)
    }

    /// Turn the Weld Check view on or off, in every view of the design.
    pub fn set_weld_check(&self, on: bool) {
        if let Ok(mut held) = self.weld_beads.lock() {
            held.check.on = on;
        }
    }

    /// Each weld's grade as its beads stand in the view. Left out: a weld suppressed or put aside with its part, one
    /// that is a body now (drawn as an ordinary body), and one not built yet; one being built again has the grade
    /// it had.
    pub fn weld_grades(&self) -> Arc<BTreeMap<u64, WeldGrade>> {
        self.checked_welds().0
    }

    /// What was said of the welds [`Session::weld_grades`] grades, the worst first, then in the design's order.
    pub fn weld_findings(&self) -> Arc<[WeldFinding]> {
        self.checked_welds().1
    }

    fn checked_welds(&self) -> Checked {
        let model = self.model.state();
        // (and whether an exploded view is shown: the vent holes are looked at anew once it is left)
        let told = self.weld_beads_told().wrapping_mul(2).wrapping_add(u64::from(self.shown_apart()));
        if let Ok(held) = self.weld_beads.lock()
            && let Some((doc, of, at, checked)) = &held.check.kept
            && (doc.as_ptr(), of.as_ptr(), *at) == (Arc::as_ptr(&self.doc), Arc::as_ptr(&model), told)
        {
            return checked.clone();
        }
        let converted = self.converted_welds();
        let (class, procedures) = (self.doc.weld_execution_class, self.has_weld_procedures());
        let vents = self.vent_findings();
        let (mut grades, mut findings) = (BTreeMap::new(), Vec::new());
        for weld in self.doc.welds.iter().filter(|w| !converted.contains(&w.id)) {
            let Some(mut found) = self.held_findings(weld) else { continue };
            found.extend(vents.iter().filter(|(id, _)| *id == weld.id).map(|(_, vent)| vent.clone()));
            let found: Vec<Finding> = found
                .into_iter()
                .chain(of_record(&weld.settings, class, procedures))
                .chain(of_tests(&weld.tests))
                .chain(changed_since(&weld.tests, &weld.settings))
                .collect();
            grades.insert(weld.id, found.iter().map(|f| f.grade).max().unwrap_or_default().into());
            findings.extend(found.into_iter().map(|f| WeldFinding {
                weld: weld.id,
                number: format!("W{}", weld.number),
                label: weld.label.clone(),
                rule: f.rule.to_owned(),
                grade: f.grade.into(),
                value: f.value,
                limit: f.limit,
                unit: f.unit.to_owned(),
                source: f.source.map(str::to_owned),
                text: self.weld_text(&f.text),
            }));
        }
        findings.sort_by_key(|f| std::cmp::Reverse(f.grade));
        let checked: Checked = (Arc::new(grades), findings.into());
        if let Ok(mut held) = self.weld_beads.lock() {
            held.check.kept = Some((Arc::downgrade(&self.doc), Arc::downgrade(&model), told, checked.clone()));
        }
        checked
    }

    /// The grade of the weld whose bead the view drew as body `name`, while the view is on.
    pub fn weld_bead_grade(&self, name: &str) -> Option<WeldGrade> {
        if !self.weld_check() {
            return None;
        }
        self.weld_grades().get(&self.weld_of_body(name)?).copied()
    }

    /// A number that changes when a bead's colour in the view may: 0 while it is off.
    pub fn weld_check_key(&self) -> u64 {
        use std::hash::{Hash as _, Hasher as _};
        if !self.weld_check() {
            return 0;
        }
        let mut h = std::hash::DefaultHasher::new();
        self.weld_grades().hash(&mut h);
        h.finish() | 1
    }

    /// The hatching of each bead past a limit, by its body's name, in place of the process textures
    /// ([`Session::weld_bead_looks`]) while the view is on.
    pub fn weld_check_looks(&self) -> HashMap<String, (Look, Option<[u8; 3]>)> {
        let faults: Vec<u64> = self.weld_grades().iter().filter(|(_, g)| **g == WeldGrade::Fault).map(|(id, _)| *id).collect();
        self.weld_bead_names(&faults).into_iter().map(|name| (name, (CHECK_FAULT, None))).collect()
    }

    /// What was said of one weld that is not a body now, `None` for one [`Session::weld_grades`] leaves out.
    fn held_findings(&self, weld: &WeldRecord) -> Option<Vec<Finding>> {
        // (one put aside with a part that is suppressed or rolled back is hidden with it, W529)
        if weld.suppressed || self.weld_put_aside(weld.id).is_some() {
            return None;
        }
        // (the lock let go before the design is asked: it is taken again there)
        let told = {
            let held = self.weld_beads.lock().ok()?;
            let built = held.built.get(&weld.id).filter(|_| !held.early.contains(&weld.id))?;
            match (built.failed.as_ref(), &built.beads) {
                (Some(why), _) | (None, Err(why)) => Err(why.clone()),
                (None, Ok(beads)) => Ok((built.notices.clone(), held.shared.runs_into(weld.id, beads))),
            }
        };
        let settings = solidcraft_doc::weld::WeldSettings { inches: super::in_inches(&self.doc), ..weld.settings.clone() };
        let flat = self.flat_sheets();
        if !flat.is_empty()
            && let Ok(world) = self.world_state()
            && self.weld_in_flat(weld, &[], &flat, &world).is_some()
        {
            return None;
        }
        // (spots of it hidden so join nothing now, and are no fault)
        let hidden = self.weld_spots_aside(weld.id);
        let stands = |n: &&WeldNotice| hidden.is_none() || !matches!(n, WeldNotice::SpotJoinsNothing { .. });
        let found: Vec<Finding> = match told {
            Ok((notices, into)) => {
                let world = self.world_state().ok();
                let notices = world.and_then(|world| self.spots_by_metal(&notices, &world)).map_or(notices, Arc::from);
                // (a value the user set on the symbol alone is told, as weld.status does, and is what he asked for)
                let by_hand = self.weld_symbol_told(weld.id).map(|what| crate::cmd::weld::symbol_only(&what));
                let by_hand = by_hand.map(|text| Finding::plain("symbol", Grade::Ok, text));
                let class = self.doc.weld_execution_class;
                let told = notices.iter().filter(stands).filter(|n| counts(n, class)).filter_map(|n| n.finding(&settings));
                let hidden = hidden.clone().map(|text| Finding::plain("spots_hidden", Grade::Ok, text));
                let world = self.world_state().ok();
                let lengths = world.map(|world| super::rows::length_findings(&settings, &world, &notices)).unwrap_or_default();
                // (information: where two welds meet in a corner their beads always share some metal)
                let into = into.iter().filter_map(|(other, taken)| {
                    let other = self.doc.welds.iter().find(|w| w.id == *other)?.name();
                    let text = format!(
                        "This weld runs into {other}, made before it: {taken:.2} mm³ of its bead are left to that weld's, so the metal is drawn and weighed once."
                    );
                    Some(Finding::plain("runs_into", Grade::Ok, text))
                });
                told.chain(hidden).chain(by_hand).chain(lengths).chain(into).collect()
            }
            Err(why) => vec![Finding::plain("not_built", Grade::Fault, why)],
        };
        Some(found)
    }
}

/// W71: a result entered on a weld shows in the view at once, with no bead built again: rejected is a fault.
#[test]
fn a_rejected_weld_is_red_in_the_weld_check_w71() {
    use serde_json::json;
    let (mut s, id, _) = super::stem_welded();
    s.execute("inspect.weld_check", &json!({"enabled": true})).unwrap();
    let grade = |s: &Session| s.weld_grades().get(&id).copied();
    let before = grade(&s).unwrap();
    assert!(before != WeldGrade::Fault);
    let enter = |s: &mut Session, result: &str| {
        s.execute("weld.inspection", &json!({"ids": [id], "test": {"method": "MT", "result": result}})).unwrap();
    };
    enter(&mut s, "rejected");
    assert_eq!(grade(&s), Some(WeldGrade::Fault));
    assert!(s.weld_findings().iter().any(|f| f.rule == "test_result" && f.text.contains("MT rejected")));
    enter(&mut s, "accepted");
    assert_eq!(grade(&s), Some(before));
}

/// H65: a weld tested and then given another throat is told in the weld check, with what was tested; a result put right
/// after that does not take it away, a new test does. Its density changes nothing of it.
#[test]
fn a_weld_changed_after_its_test_is_told_h65() {
    use serde_json::json;
    let (mut s, id, _) = super::stem_welded();
    s.execute("inspect.weld_check", &json!({"enabled": true})).unwrap();
    let told = |s: &Session| s.weld_findings().iter().find(|f| f.rule == "test_outdated").map(|f| f.text.clone());
    let enter = |s: &mut Session, at: Option<usize>, day: &str| {
        let mut asked = json!({"ids": [id], "test": {"method": "MT", "result": "accepted", "date": day}});
        if let Some(at) = at {
            asked["at"] = json!(at);
        }
        s.execute("weld.inspection", &asked).unwrap();
    };
    enter(&mut s, None, "2026-12-20");
    s.execute("weld.edit", &json!({"ids": [id], "set": {"tail_text": "site"}})).unwrap();
    assert_eq!(told(&s), None);
    s.execute("weld.edit", &json!({"ids": [id], "set": {"size": {"a": 6}}})).unwrap();
    let words = told(&s).unwrap();
    assert!(words.contains("MT of 2026-12-20 was of \"fillet a ") && words.contains("the weld is \"fillet a 6 "), "{words}");
    enter(&mut s, Some(0), "2026-12-21");
    assert!(told(&s).is_some_and(|words| words.contains("MT of 2026-12-21")), "put right, not tested again");
    enter(&mut s, None, "2026-12-22");
    assert_eq!(told(&s), None, "tested again");
}

/// Nothing says that a WPS is missing until a procedure is entered, in the user's own library or in the design; a library
/// with a filler alone has none.
#[test]
fn a_missing_wps_is_told_once_a_procedure_is_entered_w69() {
    use serde_json::json;
    let (mut s, id, _) = super::stem_welded();
    let folder = std::env::temp_dir().join(format!("solidcraft-weld-check-wps-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    s.plugin_state.user.user_settings_dir = Some(folder.clone());
    // (each time at another quality level, so that the design is read anew)
    let empty = |s: &mut Session, level: &str| {
        s.execute("weld.edit", &json!({"ids": [id], "set": {"quality": level, "process": "135"}})).unwrap();
        s.execute("inspect.weld_check", &json!({"enabled": true})).unwrap();
        s.weld_findings().iter().filter(|f| f.rule == "record_empty").map(|f| f.text.clone()).collect::<Vec<_>>()
    };
    let procedure = json!({"number": "WPS-017", "cover": {"processes": ["135"]}});
    let none: [&str; 0] = [];
    assert_eq!(empty(&mut s, "ISO 5817-B"), none);
    s.execute("weld.library.set", &json!({"filler": {"designation": "ER70S-6"}})).unwrap();
    assert_eq!(empty(&mut s, "ISO 5817-C"), none);
    s.execute("weld.library.set", &json!({"procedure": procedure})).unwrap();
    assert_eq!(empty(&mut s, "ISO 5817-B"), ["Not filled in: WPS."], "in the library");
    s.execute("weld.library.delete", &json!({"procedure": "WPS-017"})).unwrap();
    assert_eq!(empty(&mut s, "ISO 5817-C"), none);
    s.execute("weld.procedure.set", &json!({"procedure": procedure})).unwrap();
    assert_eq!(empty(&mut s, "ISO 5817-B"), ["Not filled in: WPS."], "in the design");
    let _ = std::fs::remove_dir_all(&folder);
}

/// A weld at ISO 5817 level C in a design of EXC3, which asks for B (BS EN 1090-2:2008+A1:2011 7.6): yellow in the
/// view, told by weld.status, and not changed; without the class it is green again.
#[test]
fn a_weld_s_level_below_the_design_s_class_is_a_notice_w69() {
    use serde_json::json;
    let (mut s, id, _) = super::stem_welded();
    s.execute("weld.edit", &json!({"ids": [id], "set": {"quality": "ISO 5817-C", "process": "135", "wps": "WPS 1"}})).unwrap();
    let of = |s: &mut Session| {
        let checked = s.execute("inspect.weld_check", &json!({"enabled": true})).unwrap();
        let status = s.execute("weld.status", &json!({"id": id})).unwrap()["welds"][0].clone();
        assert_eq!(checked["findings"].as_array().map(Vec::len), Some(status["notices"].as_array().map_or(0, Vec::len)), "{checked} {status}");
        (s.weld_grades()[&id], status["grade"].clone(), checked["findings"][0]["text"].as_str().unwrap_or_default().to_owned())
    };
    assert_eq!(of(&mut s), (WeldGrade::Ok, json!("ok"), String::new()));
    let welds = s.doc.welds.clone();
    s.execute("weld.execution_class", &json!({"class": "EXC3"})).unwrap();
    let (grade, status, text) = of(&mut s);
    assert_eq!((grade, status), (WeldGrade::Notice, json!("notice")));
    assert!(text.contains("level C is lower than the level B") && text.contains("7.6"), "{text}");
    assert_eq!(s.doc.welds, welds, "a notice only");
    s.execute("weld.execution_class", &json!({"class": "EXC2"})).unwrap();
    assert_eq!(of(&mut s).0, WeldGrade::Ok);
}

/// W30, W70: AWS documents allow 1/16 in under a plug weld in a design in inches, 1.5875 mm, and 2 mm in one in mm: a gap of
/// 1.8 is a fault there and a notice here, in the view and in weld.status.
#[test]
fn a_gap_is_graded_in_the_design_s_unit_w70() {
    use serde_json::json;
    let mut s = Session::default();
    for (name, z) in [("Low", -8.0), ("Top", 1.8)] {
        let p = json!({"length":60,"width":60,"height":8,"corner":[-30, -30, z],"operation":"new","name":name,"body_name":name});
        s.execute("solid.box", &p).unwrap();
    }
    let hole = json!({"base":[0, 0, 0.8],"diameter":16,"height":10,"operation":"cut","targets":["Top"],"name":"Hole"});
    s.execute("solid.cylinder", &hole).unwrap();
    let wall = s.world_state().unwrap().body("Top").unwrap().body.nearest_face([8.0, 0.0, 5.8].into()).unwrap().1;
    let picks = json!({"hole":[{"body":"Top","index":wall,"face":[8, 0, 5.8]}]});
    s.execute("weld.create", &json!({"weld_type":"plug","symbol_standard":"aws_a2_4_2020","face":"flat","picks":picks})).unwrap();
    for (unit, want) in [("mm", "notice"), ("in", "fault")] {
        s.execute("document.units", &json!({"units": unit})).unwrap();
        let checked = s.execute("inspect.weld_check", &json!({"enabled": true})).unwrap();
        assert_eq!(checked[want], 1, "{unit}: {checked}");
        assert_eq!(s.execute("weld.status", &json!({})).unwrap()["welds"][0]["grade"], want, "{unit}");
    }
}

/// Throat 4 with a convex face 1.5 high meets the parts at 135 - 2 atan(1.5 / 4) = 93.9 degrees, 1.4 high at 96.4, under the
/// 100 of ISO 5817 no. 505 at level C: a notice. EN 1090-2 7.6 leaves no. 505 out, so in a design with a class nothing
/// tells of it: not the check, not weld.status, not the reply that places the weld.
#[test]
fn no_toe_angle_is_told_in_a_design_with_an_execution_class_w69() {
    use serde_json::json;
    let mut s = Session::default();
    let convex = json!({"symbol_standard":"iso2553_2019_a","face":"convex"});
    let mut weld = crate::tests::tee_weld(&mut s, 0, convex);
    let toe = |said: &serde_json::Value| said.as_array().is_some_and(|all| all.iter().any(|t| t.as_str().is_some_and(|t| t.contains("at its toe"))));
    // (each time in another size, so that it is built and told anew)
    let mut told = |s: &mut Session, high: f64| {
        weld["size"] = json!({"a":4,"h":high});
        let placed = s.execute("weld.create", &weld).unwrap();
        weld["replace"] = placed["id"].clone();
        let checked = s.execute("inspect.weld_check", &json!({"enabled": true})).unwrap();
        let status = s.execute("weld.status", &json!({})).unwrap()["welds"][0].clone();
        let row = checked["findings"].as_array().unwrap().iter().any(|f| f["rule"] == "toe_angle");
        ([toe(&placed["notes"]), row, toe(&status["notices"])], status["grade"].clone())
    };
    assert_eq!(told(&mut s, 1.5), ([true; 3], json!("notice")));
    s.execute("weld.execution_class", &json!({"class": "EXC1"})).unwrap();
    assert_eq!(told(&mut s, 1.4), ([false; 3], json!("ok")));
}

/// The view colours a built weld green, and red one whose stem was made 10 mm higher up, off its plate; it grades no
/// bead while it is off, nor a suppressed weld, nor one whose part is suppressed.
#[test]
fn the_view_grades_the_beads_it_holds_w69() {
    use serde_json::json;
    let (mut s, id, world) = super::stem_welded();
    s.with_weld_beads(world);
    let bead = s.weld_bead_names(&[id]).remove(0);
    assert_eq!((s.weld_check_key(), s.weld_bead_grade(&bead)), (0, None), "off");
    let count = |v: &serde_json::Value| ["ok", "notice", "fault"].map(|k| v[k].as_u64().unwrap());
    assert_eq!(count(&s.execute("inspect.weld_check", &json!({"enabled": true})).unwrap()), [1, 0, 0]);
    assert_eq!(s.weld_bead_grade(&bead), Some(WeldGrade::Ok));
    assert!(s.weld_check_looks().is_empty() && s.weld_bead_grade("Plate").is_none());
    let was = s.weld_check_key();
    let stem = s.doc.features[1].id;
    let lift = |s: &mut Session, z: f64| {
        s.execute("timeline.edit", &json!({"feature": stem, "set": {"corner": [-50, -4, z]}})).unwrap();
        s.with_weld_beads(s.world_state().unwrap());
    };

    // it does not build there: its last good bead is red and hatched
    lift(&mut s, 10.0);
    assert_eq!(s.weld_grades().get(&id), Some(&WeldGrade::Fault), "{:?}", s.weld_problem(id));
    assert!(s.weld_check_key() != was);
    let bead = s.weld_bead_names(&[id]).remove(0);
    assert_eq!(s.weld_check_looks().get(&bead).map(|(look, _)| *look), Some(CHECK_FAULT));
    let findings = s.execute("inspect.weld_check", &json!({"enabled": true})).unwrap()["findings"].clone();
    let row = |key: &str| findings[0][key].clone();
    assert_eq!((row("weld"), row("number"), row("rule"), row("grade")), (json!(id), json!("W1"), json!("not_built"), json!("fault")));
    assert!(row("text").as_str().is_some_and(|why| why.contains("10.0 mm apart")), "{findings}");
    // W898: its label beside the number, once it has one
    assert_eq!(row("label"), json!(null));
    s.execute("weld.rename", &json!({"id": id, "name": "Rib"})).unwrap();
    let named = s.execute("inspect.weld_check", &json!({"enabled": true})).unwrap()["findings"][0].clone();
    assert_eq!((&named["number"], &named["label"]), (&json!("W1"), &json!("Rib")), "{named}");
    s.execute("weld.rename", &json!({"id": id, "name": ""})).unwrap();
    lift(&mut s, 0.0);
    assert_eq!(s.weld_grades().get(&id), Some(&WeldGrade::Ok));

    // its stem suppressed: put aside, not at fault
    s.execute("timeline.suppress", &json!({"feature": stem, "suppressed": true})).unwrap();
    s.with_weld_beads(s.world_state().unwrap());
    assert_eq!(s.weld_grades().get(&id), None);
    s.execute("timeline.suppress", &json!({"feature": stem, "suppressed": false})).unwrap();
    s.execute("weld.suppress", &json!({"ids": [id], "suppressed": true})).unwrap();
    assert_eq!(s.weld_grades().get(&id), None);
    assert_eq!(s.execute("inspect.weld_check", &json!({})).unwrap()["enabled"], false, "left out: turned off again");
    assert!(!s.weld_check());
}

/// Two spots picked on one sheet, each over a sheet of its own: a notice, as they go through different sheets (W49). One lower
/// sheet suppressed, its spot is hidden and nothing is off with the one left; both suppressed, the weld is hidden and in no
/// count. One set 15 mm lower: at fault.
#[test]
fn a_spot_hidden_with_its_lower_sheet_is_no_fault_w69() {
    use serde_json::json;
    let mut s = Session::default();
    for (name, size, corner) in [
        ("Top", [120.0, 40.0, 1.0], [-60.0, -20.0, 0.0]),
        ("Left", [58.0, 40.0, 1.5], [-60.0, -20.0, -1.5]),
        ("Right", [58.0, 40.0, 1.5], [2.0, -20.0, -1.5]),
    ] {
        let p = json!({"length":size[0],"width":size[1],"height":size[2],"corner":corner,"operation":"new","name":name,"body_name":name});
        s.execute("solid.box", &p).unwrap();
    }
    let (_, face) = s.world_state().unwrap().body("Top").unwrap().body.nearest_face([0.0, 0.0, 1.0].into()).unwrap();
    let points: Vec<_> = [-30, 30].iter().map(|x| json!({"body":"Top","index":face,"face":[x,0,1]})).collect();
    s.execute("weld.create", &json!({"weld_type":"spot","size":{"d":5},"picks":{"point":points}})).unwrap();
    let id = s.doc.welds[0].id;
    let grade = |s: &mut Session| {
        s.with_weld_beads(s.world_state().unwrap());
        s.weld_grades().get(&id).copied()
    };
    assert_eq!(grade(&mut s), Some(WeldGrade::Notice), "its spots go through different sheets");
    s.execute("timeline.suppress", &json!({"feature":"Right","suppressed":true})).unwrap();
    assert_eq!(grade(&mut s), Some(WeldGrade::Ok), "one spot is left");
    s.execute("timeline.suppress", &json!({"feature":"Left","suppressed":true})).unwrap();
    assert_eq!(grade(&mut s), None);
    s.execute("timeline.suppress", &json!({"feature":"Left","suppressed":false})).unwrap();
    s.execute("timeline.suppress", &json!({"feature":"Right","suppressed":false})).unwrap();
    s.execute("timeline.edit", &json!({"feature":"Right","set":{"corner":[2.0, -20.0, -16.5]}})).unwrap();
    assert_eq!(grade(&mut s), Some(WeldGrade::Fault), "really lost");
}

/// #46543: a 3.004 mm butt joint offset by 0.884 mm agrees across `weld.status` and `inspect.weld_check`
/// after creation, quality edit, unit change, container save/reopen and rebuild, with findings staying in
/// mm and `weld.export` QA v1 unchanged.
#[test]
fn butt_misalignment_agrees_in_status_and_weld_check() {
    use serde_json::json;

    let mut s = Session::default();
    for (name, corner) in [("Left", [-40.0, 0.0, 0.0]), ("Right", [0.0, 0.0, 0.884])] {
        let p = json!({"length":40.0,"width":80.0,"height":3.004,"corner":corner,"operation":"new","name":name,"body_name":name});
        s.execute("solid.box", &p).unwrap();
    }
    let world = s.world_state().unwrap();
    let pick = |name: &str, at: [f64; 3]| {
        let index = world.body(name).unwrap().body.nearest_face(at.into()).unwrap().1;
        json!({"body":name,"index":index,"face":at})
    };
    let picks = json!({"groove":[pick("Left", [0.0, 40.0, 1.5]), pick("Right", [0.0, 40.0, 2.3])]});
    s.execute(
        "weld.create",
        &json!({"weld_type":"butt","symbol_standard":"iso2553_2019_a","quality":"ISO 5817-C","face":"flat","size":{"h":1},"picks":picks}),
    )
    .unwrap();
    let id = s.doc.welds[0].id;

    let check_agrees = |s: &mut Session, want_grade: &str, want_limit: f64, label: &str| {
        let checked = s.execute("inspect.weld_check", &json!({"enabled": true})).unwrap();
        let status = s.execute("weld.status", &json!({"id": id})).unwrap()["welds"][0].clone();
        assert_eq!(status["grade"], json!(want_grade), "{label}: status={status}");
        assert_eq!(checked[want_grade], json!(1), "{label}: checked={checked}");
        let row =
            checked["findings"].as_array().unwrap().iter().find(|f| f["rule"] == "misalignment").unwrap_or_else(|| panic!("{label}: {checked}"));
        assert_eq!(row["grade"], json!(want_grade), "{label}: {row}");
        assert_eq!(row["unit"], json!("mm"), "{label}: {row}");
        assert!((row["value"].as_f64().unwrap() - 0.884).abs() < 1e-6, "{label}: {row}");
        assert!((row["limit"].as_f64().unwrap() - want_limit).abs() < 1e-6, "{label}: {row}");
    };

    // Initial creation: ISO 5817-C on 3.004 mm plates -> fault, limit = 0.15 * 3.004 = 0.4506 mm.
    check_agrees(&mut s, "fault", 0.4506, "created ISO 5817-C");

    // Quality edit to ISO 10042-B (aluminium): silent = 0.2 * 3.004 = 0.6008, outside = 0.4 * 3.004 = 1.2016 -> notice.
    s.execute("weld.edit", &json!({"ids": [id], "set": {"quality": "ISO 10042-B"}})).unwrap();
    check_agrees(&mut s, "notice", 0.6008, "edited ISO 10042-B");

    // Back to ISO 5817-C -> fault again.
    s.execute("weld.edit", &json!({"ids": [id], "set": {"quality": "ISO 5817-C"}})).unwrap();
    check_agrees(&mut s, "fault", 0.4506, "back to ISO 5817-C");

    // Unit change to inches: numeric finding stays in mm and grade stays fault.
    s.execute("document.units", &json!({"units": "in"})).unwrap();
    check_agrees(&mut s, "fault", 0.4506, "units in");
    s.execute("document.units", &json!({"units": "mm"})).unwrap();

    // Save and reopen container: saved bead keeps exact numbers and agrees across status and check.
    let bytes = s.design_container(solidcraft_io::DesignCompression::Fast, false, true).unwrap();
    let (doc, model) = solidcraft_io::read_design_with_model(&bytes).unwrap();
    let mut reopened = Session::opened(doc, model.as_ref());
    check_agrees(&mut reopened, "fault", 0.4506, "reopened with saved beads");

    // Rebuilt from scratch (no saved model): agrees identically.
    let (doc_only, _) = solidcraft_io::read_design_with_model(&bytes).unwrap();
    let mut rebuilt = Session::opened(doc_only, None);
    let _ = rebuilt.weld_beads();
    check_agrees(&mut rebuilt, "fault", 0.4506, "rebuilt without saved beads");

    // `weld.export` QA v1 JSON version stays 1 and CSV header stays unchanged.
    let exported = reopened.execute("weld.export", &json!({"with_status": true})).unwrap();
    let qa: serde_json::Value = serde_json::from_str(exported["text"].as_str().unwrap()).unwrap();
    assert_eq!(qa["version"], json!(1), "{qa}");
    let csv = reopened.execute("weld.export", &json!({"format": "csv"})).unwrap();
    assert!(
        csv["text"].as_str().unwrap().lines().next().unwrap().starts_with("\"id\",\"number\",\"label\",\"side\",\"side_count\",\"weld_type\","),
        "{csv}"
    );
}
