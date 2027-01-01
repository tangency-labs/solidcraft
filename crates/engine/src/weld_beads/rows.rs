//! What the weld check says of the lengths a fillet is laid in (T253), with the thickness of its parts as they are now.

use crate::Session;
use solidcraft_doc::ModelState;
use solidcraft_doc::kernel::Body;
use solidcraft_doc::weld::WeldSettings;
use solidcraft_doc::weld_build::WeldNotice;
use solidcraft_feature_weld::weld_grade::{Finding, of_ends, of_lengths, of_member};

/// The rows on the lengths of the weld of `settings` on `world`, which its builder told `notices` of. The parts are read only
/// where it has lengths or a From/To.
pub(crate) fn length_findings(settings: &WeldSettings, world: &ModelState, notices: &[WeldNotice]) -> Vec<Finding> {
    if settings.extent.is_none() && settings.spans_of(false).is_none() && settings.spans_of(true).is_none() {
        return Vec::new();
    }
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    let thinner = solidcraft_feature_weld::weld_build::thinner_part(settings, &parts);
    let ends = of_ends(settings, thinner, notices).into_iter().chain(of_member(settings, thinner, &parts, notices));
    of_lengths(settings, thinner).into_iter().chain(ends).collect()
}

impl Session {
    /// The same rows for weld `id` as it stands in the design, for the Weld panel; none for one left out.
    pub fn weld_lengths_told(&self, id: u64) -> Vec<Finding> {
        let Some(weld) = self.doc.welds.iter().find(|w| w.id == id && !w.suppressed) else { return Vec::new() };
        let Ok(world) = self.world_state() else { return Vec::new() };
        let settings = WeldSettings { inches: super::in_inches(&self.doc), ..weld.settings.clone() };
        length_findings(&settings, &world, self.weld_notices(id).as_deref().unwrap_or_default())
    }
}

/// H65: a web of 100 x 8 on a flange of 120 x 10, both 300 long, is a built-up member: 0.75 x 100 = 75 mm at each end on
/// each side (EN 1993-1-8:2005 4.3.2.2(5), 2024 6.3.2.3). Three lengths of 40 at 130 are too short there, two of 80 at 220 are not. On a
/// flange of 400 the web is a stiffener on a plate, and nothing is asked.
#[test]
fn a_built_up_member_is_told_of_its_end_lengths_h65() {
    use serde_json::json;
    for (flange, count, long, pitch, told) in [(300.0, 3, 40, 130, Some((40.0, 75.0))), (300.0, 2, 80, 220, None), (400.0, 3, 40, 130, None)] {
        let mut s = Session::default();
        for (name, size, corner) in [("Flange", [flange, 120.0, 10.0], [0.0, -60.0, -10.0]), ("Web", [300.0, 8.0, 100.0], [0.0, -4.0, 0.0])] {
            let asked = json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner, "operation": "new", "body_name": name});
            s.execute("solid.box", &asked).unwrap();
        }
        let world = s.world_state().unwrap();
        let hit = |name: &str, from: [f64; 3], dir: [f64; 3]| {
            let hit = world.body(name).unwrap().body.face_hits_by_ray(from, dir).unwrap()[0];
            json!({"face": hit.point, "body": name, "index": hit.face})
        };
        let line = [hit("Web", [150.0, -100.0, 20.0], [0.0, 1.0, 0.0]), hit("Flange", [150.0, -30.0, 50.0], [0.0, 0.0, -1.0])];
        let spans = json!({"count": count, "length_mm": long, "pitch_mm": pitch});
        let weld = json!({"weld_type": "fillet", "size": {"a": 3}, "both_sides": true, "spans": spans, "picks": {"line": line}});
        let id = s.execute("weld.create", &weld).unwrap()["id"].as_u64().unwrap();
        let _ = s.weld_beads();
        let row = s.weld_lengths_told(id).into_iter().find(|row| row.rule == "member_ends");
        let read = row.map(|row| (row.value.unwrap(), row.limit.unwrap()));
        assert_eq!(read.is_some(), told.is_some(), "{flange} {count}: {read:?}");
        if let (Some(read), Some(told)) = (read, told) {
            assert!((read.0 - told.0).abs() < 0.01 && (read.1 - told.1).abs() < 0.01, "{read:?}");
        }
    }
}

/// One fillet on two webs, 10 and 5 thick, on a plate of 8: lengths of 30 at 100 leave gaps of 70, under 12 x 8 = 96 at the
/// first joint, over 12 x 5 = 60 at the second (EN 1993-1-8:2005 4.3.2.2(2), 2024 6.3.2.3). A second web of 3 is under 4 mm and not judged.
/// (Clicked together the webs are a weld each; the first takes the second in.)
#[test]
fn the_thinnest_of_a_weld_s_joints_is_judged_t253() {
    use serde_json::json;
    for (thin, read, told) in [(5.0, 5.0, vec!["intermittent_gap"]), (3.0, 8.0, vec![])] {
        let mut s = Session::default();
        for (name, thick, corner) in [("Base", 200.0, [-100.0, 0.0, 0.0]), ("Thick", 10.0, [-60.0, 0.0, 8.0]), ("Thin", thin, [40.0, 0.0, 8.0])] {
            let height = if name == "Base" { 8.0 } else { 50.0 };
            let asked = json!({"length": thick, "width": 200, "height": height, "corner": corner, "operation": "new", "body_name": name});
            s.execute("solid.box", &asked).unwrap();
        }
        let world = s.world_state().unwrap();
        let hit = |name: &str, from: [f64; 3], dir: [f64; 3]| {
            let hit = world.body(name).unwrap().body.face_hits_by_ray(from, dir).unwrap()[0];
            json!({"face": hit.point, "body": name, "index": hit.face})
        };
        let line = [
            hit("Thick", [0.0, 100.0, 20.0], [-1.0, 0.0, 0.0]),
            hit("Base", [-45.0, 100.0, 50.0], [0.0, 0.0, -1.0]),
            hit("Thin", [90.0, 100.0, 20.0], [-1.0, 0.0, 0.0]),
        ];
        let spans = json!({"count": 2, "length_mm": 30, "pitch_mm": 100});
        let mut weld = json!({"weld_type": "fillet", "size": {"a": 3}, "spans": spans, "picks": {"line": line}});
        let id = s.execute("weld.create", &weld).unwrap()["id"].as_u64().unwrap();
        let others: Vec<u64> = s.doc.welds.iter().map(|w| w.id).filter(|other| *other != id).collect();
        assert_eq!(others.len(), 1, "a weld for each web");
        (weld["replace"], weld["fuse"]) = (json!(id), json!(others));
        s.execute("weld.create", &weld).unwrap();
        assert_eq!(s.doc.welds.len(), 1);
        let world = s.world_state().unwrap();
        let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
        assert_eq!(solidcraft_feature_weld::weld_build::thinner_part(&s.doc.welds[0].settings, &parts), Some(read), "web {thin}");
        let rules: Vec<&str> = s.weld_lengths_told(id).iter().map(|row| row.rule).filter(|rule| *rule != "intermittent_ends").collect();
        assert_eq!(rules, told, "web {thin}");
    }
}

/// Two lengths of 20 mm at 60 on a stem and a plate, both 8 mm thick: under the 30 mm a fillet carries load from
/// (EN 1993-1-8:2005 4.5.1(2), 2024 6.5.1(2)), told alike by the view and weld.status; 30 mm long, nothing is. The stem is 100 long and has a
/// length at each end; two of 30 at 60 leave 10 mm bare at the one (4.3.2.2(4), 2024 6.3.2.3), told alike too.
#[test]
fn a_row_of_short_lengths_is_a_notice_t253() {
    use serde_json::json;
    let (mut s, id, _) = super::stem_welded();
    let mut told = |length: f64, pitch: f64, rule: &str, words: &str| {
        let spans = json!({"count": 2, "length_mm": length, "pitch_mm": pitch});
        s.execute("weld.edit", &json!({"ids": [id], "set": {"spans": spans, "quality": "ISO 5817-C", "process": "135", "wps": "WPS 1"}})).unwrap();
        let checked = s.execute("inspect.weld_check", &json!({"enabled": true})).unwrap();
        let status = s.execute("weld.status", &json!({"id": id})).unwrap()["welds"][0].clone();
        let rows = checked["findings"].as_array().unwrap().iter().filter(|f| f["rule"] == rule).count();
        let said = status["notices"].to_string().contains(words);
        (rows, said, checked["notice"].clone(), status["grade"].clone())
    };
    let short = ["fillet_length", "not to be designed to carry load"];
    assert_eq!(told(20.0, 80.0, short[0], short[1]), (1, true, json!(1), json!("notice")));
    assert_eq!(told(30.0, 70.0, short[0], short[1]), (0, false, json!(0), json!("ok")));
    assert_eq!(told(30.0, 60.0, "intermittent_ends", "at one end of the part: 10.00 mm"), (1, true, json!(1), json!("notice")));
    let world = s.world_state().unwrap();
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    assert_eq!(solidcraft_feature_weld::weld_build::thinner_part(&s.doc.welds[0].settings, &parts), Some(8.0));
}
