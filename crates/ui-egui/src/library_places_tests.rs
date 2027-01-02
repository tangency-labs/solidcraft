use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};

use crate::scenario::Harness;

/// A one-library folder in the temporary folder, removed when dropped.
struct Shop(PathBuf);

impl Shop {
    fn new(name: &str) -> Self {
        let shop = Shop(std::env::temp_dir().join(format!("sc-library-places-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&shop.0);
        shop.named(&format!("user.{name}"), "Shop");
        shop
    }
    /// Writes its manifest: the library's id and name.
    fn named(&self, id: &str, name: &str) {
        std::fs::create_dir_all(&self.0).unwrap();
        let manifest = json!({"format": "solidcraft-library-folder/1", "id": id, "name": name, "provenance": {"license": "CC0-1.0"}});
        std::fs::write(self.0.join("Shop.sclibrary.json"), manifest.to_string()).unwrap();
    }
    fn path(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }
}

impl Drop for Shop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(h: &mut Harness, id: &str, params: Value) -> Value {
    let out = h.call("engine.execute", json!({ "command": id, "params": params }));
    assert!(out["error"].is_null(), "{id}: {out}");
    out["result"].clone()
}

/// Runs a command that must be refused: why it was.
fn refused(h: &mut Harness, id: &str, params: Value) -> String {
    let out = h.call("engine.execute", json!({ "command": id, "params": params }));
    assert_eq!(out["ok"], json!(false), "{id}: {out}");
    out["error"].as_str().unwrap_or_default().to_string()
}

/// Opens a new tab in front of the design shown: that design's id, now in a background tab.
fn send_behind(h: &mut Harness) -> String {
    // An empty design's own tab would be reused.
    run(h, "parameters.add", json!({"name": "width", "expression": "12 mm"}));
    let background = h.app.session.document_id.clone();
    assert_eq!(h.call("ui.documents", json!({"action": "new"}))["ok"], true);
    assert_ne!(h.app.session.document_id, background, "a tab of its own");
    background
}

/// The built-in library's entries of `kind`, by id.
fn built_in(h: &mut Harness, kind: &str) -> Vec<String> {
    let listed = run(h, "library.entry.list", json!({"library": "solidcraft.builtin"}));
    let entries = listed["entries"].as_array().cloned().unwrap_or_default();
    entries.iter().filter(|e| e["kind"] == kind).filter_map(|e| e["id"].as_str().map(str::to_string)).collect()
}

/// The places as `library.places.list` gives them, the built-in library left out.
fn places(h: &mut Harness) -> Vec<Value> {
    let listed = run(h, "library.places.list", json!({}));
    listed["places"].as_array().map(|p| p.iter().skip(1).cloned().collect()).unwrap_or_default()
}

fn finish(h: &mut Harness) {
    crate::library_places::finish(&mut h.app, &h.ctx, Duration::from_secs(30));
}

/// A place added through its command is in the preferences at once, the next command sees it,
/// and its libraries are listed once its scan is done. A rescan reads the folder again.
#[test]
fn a_place_added_through_its_command_is_scanned_and_listed() {
    let shop = Shop::new("added");
    let mut h = Harness::new();
    run(&mut h, "library.places.add", json!({"path": shop.path(), "kind": "library"}));
    assert_eq!(
        serde_json::to_value(&h.app.preferences.library_places).unwrap(),
        json!([{"place": {"kind": "library", "path": shop.path()}, "read_only": false}])
    );
    assert_eq!(h.app.session.libraries.rows(), h.app.preferences.library_places.as_slice(), "the next command sees the place at once");

    h.frame();
    finish(&mut h);
    let listed = places(&mut h);
    assert_eq!((&listed[0]["scan"], &listed[0]["libraries"][0]["id"]), (&json!("scanned"), &json!("user.added")), "{listed:?}");
    assert_eq!(listed[0]["libraries"][0]["available"], json!(true));

    shop.named("user.added", "Renamed shop");
    run(&mut h, "library.places.refresh", json!({"path": shop.path()}));
    h.frame();
    finish(&mut h);
    assert_eq!(places(&mut h)[0]["libraries"][0]["name"], json!("Renamed shop"), "a rescan reads the folder again");

    run(&mut h, "library.places.remove", json!({"path": shop.path()}));
    assert!(h.app.preferences.library_places.is_empty());
    assert!(places(&mut h).is_empty());
}

/// Changes in one batch all land: each one's echo gives the session its rows before the next runs.
#[test]
fn each_place_change_in_a_batch_sees_the_ones_before_it() {
    let (a, b) = (Shop::new("batch-a"), Shop::new("batch-b"));
    let mut h = Harness::new();
    let add = |shop: &Shop| json!({"command": "library.places.add", "params": {"path": shop.path(), "kind": "library"}});
    // The engine checks the second step against the place the first one added.
    let set = json!({"command": "library.places.set", "params": {"path": a.path(), "read_only": true}});
    let out = h.call("engine.batch", json!({"commands": [add(&a), set, add(&b)]}));
    assert!(out["error"].is_null(), "{out}");
    let rows: Vec<_> = h.app.preferences.library_places.iter().map(|row| (row.place.path().map(str::to_string), row.read_only)).collect();
    assert_eq!(rows, [(Some(a.path()), true), (Some(b.path()), false)]);
}

/// A scan reads with the scope of whoever starts it: a narrower scope refuses the place, and the
/// place says why.
#[test]
fn a_scan_reads_only_what_its_scope_allows() {
    let (shop, other) = (Shop::new("scoped"), Shop::new("scope-root"));
    let mut h = Harness::new();
    // Set directly, so no frame outside the scope starts the scan first.
    let place = solidcraft_engine::io::library::Place::Library(shop.path());
    h.app.preferences.library_places = vec![solidcraft_engine::io::library::PlaceRow { place, read_only: false }];
    let narrow = solidcraft_engine::io::vfs::PathScope::new([other.0.clone()]);
    let ctx = h.ctx.clone();
    solidcraft_engine::io::vfs::scoped(Some(narrow), || crate::library_places::sync(&mut h.app, &ctx));
    finish(&mut h);
    let listed = places(&mut h);
    assert_eq!(listed[0]["scan"], json!("scanned"), "{listed:?}");
    assert!(listed[0]["why"].is_string(), "the place says why it can't be read: {listed:?}");
    assert!(listed[0]["libraries"].as_array().is_some_and(Vec::is_empty), "{listed:?}");
}

/// Preferences set through `ui.prefs` follow the same rules as the commands for the folder a
/// later scan reads: inside the caller's scope, and never the built-in library again.
#[test]
fn places_set_as_preferences_stay_inside_the_callers_scope() {
    let (allowed, elsewhere) = (Shop::new("prefs-allowed"), Shop::new("prefs-elsewhere"));
    let mut h = Harness::new();
    let row = |shop: &Shop| json!({"place": {"kind": "library", "path": shop.path()}, "read_only": false});
    let scope = solidcraft_engine::io::vfs::PathScope::new([allowed.0.clone()]);
    solidcraft_engine::io::vfs::scoped(Some(scope), || {
        assert!(crate::prefs::set(&mut h.app, &json!({"library_places": [row(&allowed)]})).is_ok());
        let refused = crate::prefs::set(&mut h.app, &json!({"library_places": [row(&allowed), row(&elsewhere)]}));
        assert!(refused.is_err(), "{refused:?}");
    });
    assert!(crate::prefs::set(&mut h.app, &json!({"library_places": [{"place": {"kind": "built_in"}, "read_only": true}]})).is_err());
    // A relative or empty folder would be read from wherever SolidCraft started.
    for folder in ["relative/lib", ""] {
        let row = json!({"place": {"kind": "folder", "path": folder}, "read_only": false});
        assert!(crate::prefs::set(&mut h.app, &json!({"library_places": [row]})).is_err(), "{folder:?}");
    }
    assert!(crate::prefs::set(&mut h.app, &json!({"my_library_folder": "relative/lib"})).is_err());
    assert_eq!(h.app.preferences.library_places.len(), 1);
}

/// Writes in one batch all land, and the app keeps them: each write leaves its library read again
/// in the session, so the next one finds what it wrote, and the frame after keeps it.
#[test]
fn a_library_write_is_seen_at_once_and_kept_by_the_next_frame() {
    let shop = Shop::new("write-batch");
    let mut h = Harness::new();
    run(&mut h, "library.places.add", json!({"path": shop.path(), "kind": "library"}));
    h.frame();
    finish(&mut h);
    let steel = json!({"kind": "material", "value": {"name": "Steel", "density_g_cm3": 7.85}});
    let add = json!({"command": "library.entry.add", "params": {"library": "user.write-batch", "definition": steel}});
    let out = h.call("engine.batch", json!({"commands": [add]}));
    assert!(out["error"].is_null(), "{out}");
    let listed = run(&mut h, "library.entry.list", json!({"library": "user.write-batch"}));
    let added = listed["entries"][0].clone();
    let firmer = json!({"kind": "material", "value": {"name": "Steel", "density_g_cm3": 7.9}});
    let edit = json!({"command": "library.entry.edit", "params": {"entry": added["id"], "revision": added["revision"], "definition": firmer}});
    let out = h.call("engine.batch", json!({"commands": [edit]}));
    assert!(out["error"].is_null(), "{out}");
    h.frame();
    let listed = run(&mut h, "library.entry.list", json!({"library": "user.write-batch"}));
    assert_eq!(listed["entries"].as_array().map(Vec::len), Some(1), "{listed}");
    assert_ne!(listed["entries"][0]["revision"], added["revision"], "the frame after kept the write: {listed}");
}

/// A changed-only refresh (window open and focus) keeps the scan of a place whose files are as
/// they were, the same shared value, so nothing reads it again, and scans again a place whose
/// files changed. The Refresh button's full rescan is the test above.
#[test]
fn a_changed_only_refresh_keeps_an_unchanged_place_and_reads_a_changed_one() {
    let (same, edited) = (Shop::new("check-same"), Shop::new("check-edited"));
    let mut h = Harness::new();
    for shop in [&same, &edited] {
        run(&mut h, "library.places.add", json!({"path": shop.path(), "kind": "library"}));
    }
    h.frame();
    finish(&mut h);
    let scans = |h: &Harness| h.app.session.libraries.set().places().to_vec();
    let before = scans(&h);
    assert_eq!(before.len(), 3, "the built-in library and both places");
    let echo = run(&mut h, "library.places.refresh", json!({"changed_only": true}));
    assert_eq!(echo["changed_only"], json!(true));
    h.frame();
    finish(&mut h);
    let after = scans(&h);
    assert!(before.iter().zip(&after).all(|(a, b)| std::sync::Arc::ptr_eq(a, b)), "nothing changed: every scan kept");

    edited.named("user.check-edited", "Renamed shop");
    run(&mut h, "library.places.refresh", json!({"changed_only": true}));
    h.frame();
    finish(&mut h);
    let listed = places(&mut h);
    assert_eq!(listed[1]["libraries"][0]["name"], json!("Renamed shop"), "{listed:?}");
    let again = scans(&h);
    assert!(std::sync::Arc::ptr_eq(&after[1], &again[1]), "the unchanged place keeps its scan");
    assert!(!std::sync::Arc::ptr_eq(&after[2], &again[2]));
}

/// The test harness's app never reads the developer's own My Library folder: not at its start,
/// and not after either kind of restart.
#[test]
fn the_harness_app_has_no_my_library_after_a_restart() {
    let mut h = Harness::new();
    assert_eq!(h.app.preferences.my_library_folder, "");
    for how in ["crash", "close"] {
        h.step(&json!({"restart": how})).unwrap();
        assert_eq!(h.app.preferences.my_library_folder, "", "{how}");
    }
}

/// A copy of a library entry goes first in the recent entries, once, at most 32. A material's star
/// goes into the user's library favourites and an appearance's into the Render library's, by its
/// look, the key the Appearance panel's own star gives. The next command sees each change.
#[test]
fn copies_and_stars_of_library_entries_are_kept_in_the_preferences() {
    let mut h = Harness::new();
    run(&mut h, "solid.box", json!({"body_name": "Specimen", "length": 10, "width": 10, "height": 10}));
    let (materials, looks) = (built_in(&mut h, "material"), built_in(&mut h, "appearance"));
    assert!(materials.len() > 33 && !looks.is_empty(), "{} materials", materials.len());
    for id in &materials[..33] {
        run(&mut h, "material.assign", json!({"bodies": ["Specimen"], "entry": id}));
    }
    let recent = &h.app.preferences.library_recent;
    assert_eq!((recent.len(), recent.front()), (32, Some(&materials[32])), "newest first, the oldest gone");
    run(&mut h, "material.assign", json!({"bodies": ["Specimen"], "entry": materials[5]}));
    let recent = &h.app.preferences.library_recent;
    assert_eq!((recent.len(), recent.front(), recent.iter().filter(|id| **id == materials[5]).count()), (32, Some(&materials[5]), 1));
    run(&mut h, "appearance.assign", json!({"bodies": ["Specimen"], "entry": looks[0]}));
    assert_eq!(h.app.preferences.library_recent.front(), Some(&looks[0]), "a look's copy counts too");
    let picks = run(&mut h, "library.entry.picks", json!({}));
    assert_eq!(picks["recent"][0]["entry"], json!(looks[0]), "the next command sees it");

    run(&mut h, "library.entry.favorite", json!({"entry": materials[0], "favorite": true}));
    assert!(h.app.preferences.library_favorites.contains(&materials[0]));
    let picks = run(&mut h, "library.entry.picks", json!({}));
    assert_eq!((&picks["favorites"][0]["entry"], &picks["favorites"][0]["state"]), (&json!(materials[0]), &json!("usable")));
    run(&mut h, "library.entry.favorite", json!({"entry": materials[0], "favorite": false}));
    assert!(h.app.preferences.library_favorites.is_empty());

    let before = h.app.preferences.render_library_favorites.clone();
    let starred = run(&mut h, "library.entry.favorite", json!({"entry": looks[0], "favorite": true}));
    let with_star = h.app.preferences.render_library_favorites.clone();
    assert_eq!(with_star.len(), before.len() + 1, "one list: the Render library's");
    assert!(h.app.preferences.library_favorites.is_empty());
    run(&mut h, "library.entry.favorite", json!({"entry": looks[0], "favorite": false}));
    assert_eq!(h.app.preferences.render_library_favorites, before);
    run(&mut h, "appearance.favorite", json!({"look": starred["look"], "favorite": true}));
    assert_eq!(h.app.preferences.render_library_favorites, with_star, "the Appearance panel's star is the same one");
}

/// Stars and copies made on a design in a background tab are kept as the shown tab's are, and each
/// tab's next command lists the picks made on the other (#35760).
#[test]
fn picks_made_on_a_background_tab_are_kept_and_every_tab_reads_the_same_ones() {
    let mut h = Harness::new();
    run(&mut h, "solid.box", json!({"body_name": "Specimen", "length": 10, "width": 10, "height": 10}));
    let (materials, looks) = (built_in(&mut h, "material"), built_in(&mut h, "appearance"));
    let background = send_behind(&mut h);
    let shown = h.app.session.document_id.clone();
    let behind = |h: &mut Harness, id: &str, params: Value| -> Value {
        let out = h.call_queued("engine.execute", json!({"document": background, "command": id, "params": params})).0;
        assert_eq!(out["ok"], json!(true), "{id}: {out}");
        out["result"].clone()
    };
    let entries = |picks: &Value, list: &str| -> Vec<Value> {
        picks[list].as_array().map(|rows| rows.iter().map(|row| row["entry"].clone()).collect()).unwrap_or_default()
    };

    behind(&mut h, "library.entry.favorite", json!({"entry": materials[0], "favorite": true}));
    assert!(h.app.preferences.library_favorites.contains(&materials[0]), "a background tab's star is kept");
    assert_eq!(entries(&run(&mut h, "library.entry.picks", json!({})), "favorites"), [json!(materials[0])]);
    run(&mut h, "library.entry.favorite", json!({"entry": materials[0], "favorite": false}));
    run(&mut h, "library.entry.favorite", json!({"entry": materials[1], "favorite": true}));
    let picks = behind(&mut h, "library.entry.picks", json!({}));
    assert_eq!(entries(&picks, "favorites"), [json!(materials[1])], "the background tab lists the shown tab's star");

    behind(&mut h, "material.assign", json!({"bodies": ["Specimen"], "entry": materials[2]}));
    behind(&mut h, "appearance.assign", json!({"bodies": ["Specimen"], "entry": looks[0]}));
    assert_eq!(h.app.preferences.library_recent, [looks[0].clone(), materials[2].clone()], "copies made there are recent, newest first");
    assert_eq!(entries(&run(&mut h, "library.entry.picks", json!({})), "recent"), [json!(looks[0]), json!(materials[2])]);

    run(&mut h, "solid.box", json!({"body_name": "Front", "length": 10, "width": 10, "height": 10}));
    run(&mut h, "material.assign", json!({"bodies": ["Front"], "entry": materials[3]}));
    let picks = behind(&mut h, "library.entry.picks", json!({}));
    assert_eq!(entries(&picks, "recent").first(), Some(&json!(materials[3])), "the background tab lists the shown tab's copy");

    // A batch's next step sees the step before it.
    let star = json!({"command": "library.entry.favorite", "params": {"entry": materials[1], "favorite": false}});
    let steps = json!([star, {"command": "library.entry.picks", "params": {}}]);
    let out = h.call_queued("engine.batch", json!({"document": background, "commands": steps})).0;
    assert_eq!(out["result"]["completed"], json!(2), "{out}");
    assert_eq!(out["result"]["results"][1]["favorites"], json!([]), "{out}");

    // A look's star, by its entry and by the look itself, is the Render library's there too.
    let before = h.app.preferences.render_library_favorites.clone();
    let starred = behind(&mut h, "library.entry.favorite", json!({"entry": looks[0], "favorite": true}));
    assert_eq!(h.app.preferences.render_library_favorites.len(), before.len() + 1);
    behind(&mut h, "appearance.favorite", json!({"look": starred["look"], "favorite": false}));
    assert_eq!(h.app.preferences.render_library_favorites, before);
    assert_eq!(h.app.session.document_id, shown, "the shown tab stayed");
}

/// With the Render library's 256 favourites kept, another look's star is refused with the limit, by
/// its entry and by the look, in the shown tab and in a background one; one already kept is starred
/// again without a change (#35760).
#[test]
fn a_look_star_past_the_render_librarys_limit_is_refused() {
    let mut h = Harness::new();
    let looks = built_in(&mut h, "appearance");
    let kept = run(&mut h, "library.entry.favorite", json!({"entry": looks[0], "favorite": true}));
    for i in h.app.preferences.render_library_favorites.len()..256 {
        h.app.preferences.render_library_favorites.insert(("surfaces".into(), format!("SURF-{i}")));
    }
    let full = h.app.preferences.render_library_favorites.clone();
    assert_eq!(full.len(), 256);
    let star = json!({"entry": looks[1], "favorite": true});
    let why = refused(&mut h, "library.entry.favorite", star.clone());
    assert!(why.contains("at most 256"), "{why}");
    let why = refused(&mut h, "appearance.favorite", json!({"look": {"name": "Shop blue", "color": [20, 40, 200]}, "favorite": true}));
    assert!(why.contains("at most 256"), "{why}");
    run(&mut h, "library.entry.favorite", json!({"entry": looks[0], "favorite": true}));
    run(&mut h, "appearance.favorite", json!({"look": kept["look"], "favorite": true}));

    let background = send_behind(&mut h);
    let look = json!({"look": {"name": "Shop blue", "color": [20, 40, 200]}, "favorite": true});
    for (id, params) in [("library.entry.favorite", star), ("appearance.favorite", look)] {
        let out = h.call_queued("engine.execute", json!({"document": background, "command": id, "params": params})).0;
        assert!(out["error"].as_str().is_some_and(|why| why.contains("at most 256")), "{id}: {out}");
    }
    assert_eq!(h.app.preferences.render_library_favorites, full, "nothing was added or lost");
}

/// While a library can't be read, a material's star still goes, by its id. An appearance's is kept
/// by its look, which can't be read then: taking it away by its entry is refused and says how to,
/// never reported as done (#35760).
#[test]
fn a_look_star_of_an_offline_library_is_refused_not_reported_gone() {
    let shop = Shop::new("offline");
    let mut h = Harness::new();
    run(&mut h, "library.places.add", json!({"path": shop.path(), "kind": "library"}));
    h.frame();
    finish(&mut h);
    let steel = json!({"kind": "material", "value": {"name": "Steel", "density_g_cm3": 7.85}});
    let blue = json!({"kind": "appearance", "value": {"name": "Shop blue", "color": [20, 40, 200], "opacity": 1.0}});
    let steel = run(&mut h, "library.entry.add", json!({"library": "user.offline", "definition": steel}))["entry"].clone();
    let blue = run(&mut h, "library.entry.add", json!({"library": "user.offline", "definition": blue}))["entry"].clone();
    run(&mut h, "library.entry.favorite", json!({"entry": steel, "favorite": true}));
    let look = run(&mut h, "library.entry.favorite", json!({"entry": blue, "favorite": true}))["look"].clone();
    let with_star = h.app.preferences.render_library_favorites.clone();

    std::fs::remove_dir_all(&shop.0).unwrap();
    run(&mut h, "library.places.refresh", json!({"path": shop.path()}));
    h.frame();
    finish(&mut h);
    run(&mut h, "library.entry.favorite", json!({"entry": steel, "favorite": false}));
    assert!(h.app.preferences.library_favorites.is_empty(), "a material's star goes by its id");
    let why = refused(&mut h, "library.entry.favorite", json!({"entry": blue, "favorite": false}));
    assert!(why.contains("appearance.favorite"), "it says how to take the star away: {why}");
    assert_eq!(h.app.preferences.render_library_favorites, with_star);
    run(&mut h, "appearance.favorite", json!({"look": look, "favorite": false}));
    assert_eq!(h.app.preferences.render_library_favorites.len(), with_star.len() - 1, "the way it names works");
    run(&mut h, "library.entry.favorite", json!({"entry": steel, "favorite": false}));
}

/// A design in a background tab reads the user's libraries as they are now: a library added while
/// it was behind is starred from, an entry written there is seen by the shown tab, and one changed
/// in the shown tab is starred by its new look (#35760).
#[test]
fn a_background_tab_stars_from_the_libraries_as_they_are_now() {
    let shop = Shop::new("behind");
    let mut h = Harness::new();
    let background = send_behind(&mut h);
    let behind = |h: &mut Harness, id: &str, params: Value| -> Value {
        let out = h.call_queued("engine.execute", json!({"document": background, "command": id, "params": params})).0;
        assert_eq!(out["ok"], json!(true), "{id}: {out}");
        out["result"].clone()
    };
    run(&mut h, "library.places.add", json!({"path": shop.path(), "kind": "library"}));
    h.frame();
    finish(&mut h);
    let blue = |color: [u8; 3]| json!({"kind": "appearance", "value": {"name": "Shop blue", "color": color, "opacity": 1.0}});
    let added = behind(&mut h, "library.entry.add", json!({"library": "user.behind", "definition": blue([20, 40, 200])}));
    let listed = run(&mut h, "library.entry.list", json!({"library": "user.behind"}));
    assert_eq!(listed["entries"][0]["id"], added["entry"], "the shown tab sees the entry written behind it: {listed}");
    let edit = json!({"entry": added["entry"], "revision": listed["entries"][0]["revision"], "definition": blue([10, 20, 150])});
    run(&mut h, "library.entry.edit", edit);
    let starred = behind(&mut h, "library.entry.favorite", json!({"entry": added["entry"], "favorite": true}));
    assert_eq!(starred["look"]["color"], json!("#0a1496"), "the look as it is now");
}

/// The library places are the user's, not a design's: added, changed, refreshed and removed through
/// a design in a background tab, they change as through the shown one, and every tab sees it.
#[test]
fn places_changed_through_a_background_tab_change_for_every_tab() {
    let (shop, other) = (Shop::new("places-behind"), Shop::new("places-behind-too"));
    let mut h = Harness::new();
    let background = send_behind(&mut h);
    let shown = h.app.session.document_id.clone();
    let behind = |h: &mut Harness, id: &str, params: Value| -> Value {
        let out = h.call_queued("engine.execute", json!({"document": background, "command": id, "params": params})).0;
        assert_eq!(out["ok"], json!(true), "{id}: {out}");
        out["result"].clone()
    };
    let rows = |h: &Harness| -> Vec<(Option<String>, bool)> {
        h.app.preferences.library_places.iter().map(|row| (row.place.path().map(str::to_string), row.read_only)).collect()
    };

    behind(&mut h, "library.places.add", json!({"path": shop.path(), "kind": "library"}));
    assert_eq!(rows(&h), [(Some(shop.path()), false)], "added");
    h.frame();
    finish(&mut h);
    assert_eq!(places(&mut h)[0]["libraries"][0]["name"], json!("Shop"), "the shown tab lists its library");

    behind(&mut h, "library.places.set", json!({"path": shop.path(), "read_only": true}));
    assert_eq!(rows(&h), [(Some(shop.path()), true)], "set");

    shop.named("user.places-behind", "Renamed shop");
    behind(&mut h, "library.places.refresh", json!({"path": shop.path()}));
    h.frame();
    finish(&mut h);
    assert_eq!(places(&mut h)[0]["libraries"][0]["name"], json!("Renamed shop"), "refreshed");
    let listed = behind(&mut h, "library.places.list", json!({}));
    assert_eq!(listed["places"][1]["libraries"][0]["name"], json!("Renamed shop"), "the background tab lists it too: {listed}");

    behind(&mut h, "library.places.remove", json!({"path": shop.path()}));
    assert!(rows(&h).is_empty() && places(&mut h).is_empty(), "removed: {:?}", rows(&h));
    let listed = behind(&mut h, "library.places.list", json!({}));
    assert_eq!(listed["places"].as_array().map(Vec::len), Some(1), "only the built-in library is left there: {listed}");

    // A batch's next step sees the step before it.
    let steps = json!([
        {"command": "library.places.add", "params": {"path": other.path(), "kind": "library"}},
        {"command": "library.places.set", "params": {"path": other.path(), "read_only": true}},
    ]);
    let out = h.call_queued("engine.batch", json!({"document": background, "commands": steps})).0;
    assert_eq!(out["result"]["completed"], json!(2), "{out}");
    assert_eq!(rows(&h), [(Some(other.path()), true)], "a batch");
    assert_eq!(h.app.session.document_id, shown, "the shown tab stayed");
}

/// A dry run's batch (`discard`), and a step its client sends on its own (`dry_run`), leave the
/// library places as they were, in the shown tab and in a background one, and so do the libraries
/// the next command reads.
#[test]
fn a_dry_run_leaves_the_places_as_they_were() {
    let (shop, other) = (Shop::new("dry-places"), Shop::new("dry-places-too"));
    let mut h = Harness::new();
    run(&mut h, "library.places.add", json!({"path": shop.path(), "kind": "library"}));
    let before = h.app.preferences.library_places.clone();
    let dry = json!({"discard": true, "commands": [
        {"command": "library.places.add", "params": {"path": other.path(), "kind": "library"}},
        {"command": "library.places.remove", "params": {"path": shop.path()}},
        {"command": "library.places.list", "params": {}},
    ]});
    let out = h.call("engine.batch", dry.clone());
    assert_eq!(out["result"]["completed"], json!(3), "{out}");
    assert_eq!(out["result"]["results"][2]["places"][1]["path"], json!(other.path()), "its own steps see them: {out}");
    assert_eq!(h.app.preferences.library_places, before, "in the shown tab");
    assert_eq!(h.app.session.libraries.rows(), before.as_slice());
    let mut step = dry["commands"][0].clone();
    step["dry_run"] = json!(true);
    let out = h.call("engine.execute", step.clone());
    assert_eq!(out["ok"], json!(true), "{out}");
    assert_eq!(h.app.preferences.library_places, before, "a step on its own in the shown tab");
    assert_eq!(h.app.session.libraries.rows(), before.as_slice());

    let background = send_behind(&mut h);
    let mut behind = dry;
    behind["document"] = json!(background);
    let out = h.call_queued("engine.batch", behind).0;
    assert_eq!(out["result"]["completed"], json!(3), "{out}");
    assert_eq!(h.app.preferences.library_places, before, "in a background tab");
    assert_eq!(h.app.session.libraries.rows(), before.as_slice());
    // Looked at before the next frame, which reads the places from the preferences again.
    let (req, reply) = crate::ControlRequest::new("engine.execute", step);
    let slot = h.app.docs.background_mut().find(|slot| slot.session.document_id == background).expect("the tab behind");
    slot.jobs.chat_jobs.held.push_back(req);
    h.app.drain_background_chat_jobs(&h.ctx);
    let out = reply.try_recv().expect("answered at once");
    assert_eq!(out["ok"], json!(true), "{out}");
    assert_eq!(h.app.preferences.library_places, before, "a step on its own in a background tab");
    assert_eq!(h.app.session.libraries.rows(), before.as_slice());
}

/// A dry run's batch (`discard`) leaves the user's picks as they were, in the shown tab and in a
/// background one: its client puts only the design back.
#[test]
fn a_dry_run_leaves_the_picks_as_they_were() {
    let mut h = Harness::new();
    run(&mut h, "solid.box", json!({"body_name": "Specimen", "length": 10, "width": 10, "height": 10}));
    let (materials, looks) = (built_in(&mut h, "material"), built_in(&mut h, "appearance"));
    let step = |id: &str, params: Value| json!({"command": id, "params": params});
    let dry = json!({"discard": true, "commands": [
        step("library.entry.favorite", json!({"entry": materials[0], "favorite": true})),
        step("library.entry.favorite", json!({"entry": looks[0], "favorite": true})),
        step("material.assign", json!({"bodies": ["Specimen"], "entry": materials[1]})),
        step("library.entry.picks", json!({})),
    ]});
    let picks = |h: &Harness| {
        let p = &h.app.preferences;
        (p.library_favorites.clone(), p.library_recent.clone(), p.render_library_favorites.clone())
    };
    let before = picks(&h);
    let out = h.call("engine.batch", dry.clone());
    assert_eq!(out["result"]["completed"], json!(4), "{out}");
    assert_eq!(out["result"]["results"][3]["favorites"][0]["entry"], json!(materials[0]), "its own steps see them: {out}");
    assert_eq!(picks(&h), before, "in the shown tab");

    let mut behind = dry;
    behind["document"] = json!(send_behind(&mut h));
    let out = h.call_queued("engine.batch", behind).0;
    assert_eq!(out["result"]["completed"], json!(4), "{out}");
    assert_eq!(picks(&h), before, "in a background tab");
}

/// #45157: a dry run that puts the design back itself, because it reads it first (`dry_run` on a
/// batch) or sends its steps one by one (`dry_run` on each), leaves the recent entries as they
/// were too, in the shown tab and in a background one. The same step on its own is kept.
#[test]
fn a_dry_run_put_back_by_its_client_leaves_the_recent_entries_as_they_were() {
    let mut h = Harness::new();
    run(&mut h, "solid.box", json!({"body_name": "Specimen", "length": 10, "width": 10, "height": 10}));
    let materials = built_in(&mut h, "material");
    let step = |entry: &Value| json!({"command": "material.assign", "params": {"bodies": ["Specimen"], "entry": entry}});
    run(&mut h, "material.assign", step(&json!(materials[0]))["params"].clone());
    let before = h.app.preferences.library_recent.clone();
    assert_eq!(before.front(), Some(&materials[0]));

    let mut execute = step(&json!(materials[1]));
    execute["dry_run"] = json!(true);
    let batch = json!({"dry_run": true, "commands": [step(&json!(materials[1]))]});
    let kept = step(&json!(materials[1]));
    for (method, params) in [("engine.execute", &execute), ("engine.batch", &batch)] {
        let out = h.call(method, params.clone());
        assert_eq!(out["ok"], json!(true), "{out}");
        assert!(out["result"].get("discarded").is_none(), "it ran on the design, which its client reads next: {out}");
        assert_eq!(h.app.preferences.library_recent, before, "{method} in the shown tab");
        assert_eq!(h.app.session.library_picks.recent, before, "{method}: the next command reads them so");
    }

    let behind = json!(send_behind(&mut h));
    for (method, params) in [("engine.execute", execute), ("engine.batch", batch)] {
        let mut params = params;
        params["document"] = behind.clone();
        let out = h.call_queued(method, params).0;
        assert_eq!(out["ok"], json!(true), "{out}");
        assert_eq!(h.app.preferences.library_recent, before, "{method} in a background tab");
    }
    let mut params = kept;
    params["document"] = behind;
    let out = h.call_queued("engine.execute", params).0;
    assert_eq!(out["ok"], json!(true), "{out}");
    assert_eq!(h.app.preferences.library_recent.front(), Some(&materials[1]), "a real assignment is kept");
}
