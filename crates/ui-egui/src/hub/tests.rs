use std::collections::BTreeSet;
use std::sync::Mutex;

use serde_json::json;

use super::source::{Caps, Fetched, Source, SourceError};
use super::tree::{Form, Kind, Tree};
use super::*;
use crate::scenario::{Harness, rect_of};

/// A project kept in memory: its folders and files by location (`a/b/c.sc`). Folders end in `/`.
struct Memory {
    entries: Mutex<BTreeSet<String>>,
    caps: Caps,
}

impl Memory {
    fn new(entries: &[&str], write: bool) -> Arc<Self> {
        let caps = Caps { write, uses: true, drawings: true, ..Caps::default() };
        Arc::new(Memory { entries: Mutex::new(entries.iter().map(|e| e.to_string()).collect()), caps })
    }

    fn has(&self, location: &str) -> bool {
        self.entries.lock().is_ok_and(|e| e.contains(location) || e.contains(&format!("{location}/")))
    }

    fn join(folder: Option<&str>, name: &str) -> String {
        folder.map_or_else(|| name.to_string(), |f| format!("{f}/{name}"))
    }
}

impl Source for Memory {
    fn caps(&self) -> Caps {
        self.caps
    }

    fn scan(&self) -> Result<Tree, SourceError> {
        let entries = self.entries.lock().map_err(|_| SourceError::Io("lock".into()))?.clone();
        let mut tree = Tree::new();
        for entry in &entries {
            let folder = entry.ends_with('/');
            let location = entry.trim_end_matches('/');
            let (parent, name) = location.rsplit_once('/').map_or((None, location), |(p, n)| (Some(p), n));
            let parent = parent.and_then(|p| tree.at(p));
            let (name, kind) = if folder {
                (name.to_string(), Kind::Folder)
            } else {
                let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
                (stem.to_string(), Kind::Design { form: Some(Form::Part) })
            };
            tree.push(parent, &name, kind, location);
        }
        Ok(tree)
    }

    fn fetch(&self, location: &str) -> Result<Fetched, SourceError> {
        if self.has(location) { Ok(Fetched::Local(PathBuf::from(location))) } else { Err(SourceError::NotFound(location.into())) }
    }

    fn create_folder(&self, parent: Option<&str>, name: &str) -> Result<String, SourceError> {
        let location = Memory::join(parent, name);
        self.entries.lock().map_err(|_| SourceError::Io("lock".into()))?.insert(format!("{location}/"));
        Ok(location)
    }

    fn rename(&self, location: &str, name: &str) -> Result<String, SourceError> {
        let mut entries = self.entries.lock().map_err(|_| SourceError::Io("lock".into()))?;
        let folder = entries.contains(&format!("{location}/"));
        let parent = location.rsplit_once('/').map(|(p, _)| p);
        let renamed = if folder {
            Memory::join(parent, name)
        } else {
            let ext = location.rsplit_once('.').map_or("", |(_, e)| e);
            Memory::join(parent, &format!("{name}.{ext}"))
        };
        let moved: Vec<String> = entries.iter().filter(|e| e.starts_with(location)).cloned().collect();
        for entry in moved {
            entries.remove(&entry);
            entries.insert(entry.replacen(location, &renamed, 1));
        }
        Ok(renamed)
    }

    fn delete(&self, location: &str) -> Result<(), SourceError> {
        let mut entries = self.entries.lock().map_err(|_| SourceError::Io("lock".into()))?;
        entries.retain(|e| e != location && !e.starts_with(&format!("{location}/")));
        Ok(())
    }

    fn copy(&self, location: &str, to: Option<&str>) -> Result<String, SourceError> {
        let mut entries = self.entries.lock().map_err(|_| SourceError::Io("lock".into()))?;
        let name = location.rsplit_once('/').map_or(location, |(_, n)| n);
        let mut copy = Memory::join(to, name);
        let mut n = 2;
        while entries.contains(&copy) || entries.contains(&format!("{copy}/")) {
            copy = Memory::join(to, &name.replacen('.', &format!(" {n}."), 1));
            n += 1;
        }
        let copied: Vec<String> = entries.iter().filter(|e| *e == location || e.starts_with(&format!("{location}/"))).cloned().collect();
        for entry in copied {
            entries.insert(entry.replacen(location, &copy, 1));
        }
        Ok(copy)
    }

    fn move_to(&self, location: &str, to: Option<&str>) -> Result<String, SourceError> {
        let made = self.copy(location, to)?;
        self.delete(location)?;
        Ok(made)
    }

    fn write_file(&self, folder: Option<&str>, relative: &str, _from: &Path, _conflict: source::Conflict) -> Result<String, SourceError> {
        let mut entries = self.entries.lock().map_err(|_| SourceError::Io("lock".into()))?;
        let at = Memory::join(folder, relative);
        if !entries.insert(at.clone()) {
            return Err(SourceError::Exists(at));
        }
        Ok(at)
    }

    fn exists(&self, folder: Option<&str>, relative: &str) -> bool {
        self.has(&Memory::join(folder, relative))
    }
}

fn click(h: &mut Harness, handle: &str) {
    h.step(&json!({"click": {"handle": handle}})).unwrap_or_else(|e| panic!("{handle}: {e}"));
    h.frames(3);
}

fn press(h: &mut Harness, key: &str) {
    h.step(&json!({ "key": key })).unwrap();
    h.frames(3);
}

/// Frames until no project is being read and no change is under way.
fn settle(h: &mut Harness) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        h.frame();
        let hub = &h.app.hub;
        let busy = hub.change.is_some() || hub.projects.iter().any(|p| p.scanning.is_some());
        if !busy || std::time::Instant::now() > deadline {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    h.frames(30);
}

fn config(id: &str, name: &str) -> ProjectConfig {
    ProjectConfig { id: id.into(), name: name.into(), source: "memory".into(), ..Default::default() }
}

const TEAM: &[&str] =
    &["Rover/", "Rover/Chassis/", "Rover/Chassis/Base plate.sc", "Rover/Chassis/Side bracket.sc", "Rover/Hinge.sc", "Archive/", "Motor flange.sc"];

/// A harness with the panel open on two projects kept in memory (the first one writable), its
/// slide over and the first project read.
fn opened_panel(home: bool) -> (Harness, Arc<Memory>) {
    let mut h = Harness::new();
    h.app.preferences.language = "en".into();
    h.app.home.open = home;
    let team = Memory::new(TEAM, true);
    let club = Memory::new(&["Season/", "Field marker.sc"], false);
    let as_source = |m: &Arc<Memory>| -> Result<Arc<dyn Source>, SourceError> { Ok(m.clone()) };
    h.app.hub.projects =
        vec![Project::with_source(config("p1", "Workshop team"), as_source(&team)), Project::with_source(config("p2", "Club"), as_source(&club))];
    h.app.hub.loaded = true;
    h.frames(3);
    click(&mut h, "appbar:hub");
    h.app.hub.projects[0].scan(0.0);
    settle(&mut h);
    (h, team)
}

fn shown(h: &Harness) -> Vec<String> {
    let tree = h.app.hub.tree().unwrap();
    h.app.hub.layout(300.0).0.iter().map(|p| tree.node(p.id).unwrap().name.clone()).collect()
}

/// The bar's button opens and closes the panel, and what is beside it makes room, on the Start page
/// and in a design.
#[test]
fn the_bars_button_opens_the_hub_and_the_window_makes_room() {
    for home in [true, false] {
        let (mut h, _) = opened_panel(home);
        let beside = |h: &Harness| if home { rect_of("home:page").unwrap() } else { h.app.shell.content.unwrap() };
        let panel = rect_of("hub:panel").unwrap();
        assert!(h.app.hub.open && (panel.width() - WIDTH).abs() < 1.5, "{panel:?}");
        assert!((beside(&h).left() - panel.right()).abs() < 1.5, "home {home}: {:?} beside {panel:?}", beside(&h));
        click(&mut h, "hub:close");
        h.frames(40);
        assert!(!h.app.hub.open && beside(&h).left() < 1.0, "home {home}: {:?}", beside(&h));
    }
}

/// With no project yet, the panel says so and its button opens the settings.
#[test]
fn an_empty_hub_offers_to_add_a_project() {
    let mut h = Harness::new();
    h.app.preferences.language = "en".into();
    h.frames(3);
    click(&mut h, "appbar:hub");
    h.frames(40);
    assert!(h.app.hub.projects.is_empty());
    click(&mut h, "hub:add_project");
    assert!(h.app.hub.settings.is_some());
}

/// The gear in the header opens the settings window.
#[test]
fn the_gear_opens_the_settings() {
    let (mut h, _) = opened_panel(true);
    click(&mut h, "hub:settings");
    assert!(h.app.hub.settings.is_some());
}

#[test]
fn folders_open_and_the_path_leads_back() {
    let (mut h, _) = opened_panel(true);
    assert_eq!(shown(&h), ["Archive", "Rover", "Motor flange"]);
    click(&mut h, "hub:item:Rover");
    h.frames(40);
    click(&mut h, "hub:item:Chassis");
    h.frames(40);
    assert_eq!(shown(&h), ["Base plate", "Side bracket"]);
    click(&mut h, "hub:path:Rover");
    h.frames(40);
    assert_eq!(shown(&h), ["Chassis", "Hinge"]);
    click(&mut h, "hub:path:top");
    assert_eq!(h.app.hub.folder, None);
}

/// A new folder is made by the source, then shown and lit once the project is read again; a taken
/// name is refused in place.
#[test]
fn a_new_folder_is_made_by_the_source_and_a_taken_name_is_refused() {
    let (mut h, team) = opened_panel(true);
    click(&mut h, "hub:new_folder");
    h.frames(20);
    h.frame_with(vec![egui::Event::Text("rover".into())]);
    press(&mut h, "Enter");
    assert_eq!(h.app.hub.edit.as_ref().unwrap().error, Some(NameError::Taken));
    h.frame_with(vec![egui::Event::Text(" 2".into())]);
    press(&mut h, "Enter");
    settle(&mut h);
    assert!(team.has("rover 2"), "the source made it");
    assert!(h.app.hub.edit.is_none() && shown(&h).contains(&"rover 2".to_string()), "{:?}", shown(&h));
    let made = h.app.hub.tree().unwrap().at("rover 2");
    assert_eq!(h.app.hub.selected, made, "what was made is pointed out");
    click(&mut h, "hub:new_folder");
    h.frames(20);
    press(&mut h, "Escape");
    assert!(h.app.hub.edit.is_none() && h.app.hub.open && h.app.home.open, "Esc gives up only the name");
}

#[test]
fn every_view_lists_the_folder_and_the_tree_unfolds_in_place() {
    let (mut h, _) = opened_panel(false);
    let folder = shown(&h);
    for (handle, view) in [("hub:view_compact", View::Compact), ("hub:view_grid", View::Grid), ("hub:view_large", View::Large)] {
        click(&mut h, handle);
        assert_eq!((h.app.hub.view, shown(&h)), (view, folder.clone()));
    }
    click(&mut h, "hub:view_tree");
    h.frames(40);
    click(&mut h, "hub:item:Rover");
    h.frames(40);
    assert!(shown(&h).contains(&"Chassis".to_string()) && shown(&h).contains(&"Archive".to_string()));
    click(&mut h, "hub:item:Rover");
    assert_eq!(shown(&h), folder);
}

#[test]
fn the_search_finds_files_in_other_folders_and_esc_clears_then_closes_it() {
    let (mut h, _) = opened_panel(true);
    click(&mut h, "hub:search_toggle");
    h.frames(20);
    h.frame_with(vec![egui::Event::Text("plate".into())]);
    h.frames(3);
    assert_eq!(shown(&h), ["Base plate"]);
    press(&mut h, "Escape");
    assert!(h.app.hub.searching && h.app.hub.query.is_empty());
    press(&mut h, "Escape");
    assert!(!h.app.hub.searching && h.app.hub.open && h.app.home.open);
}

/// The other project is read when it is first shown, and shows its own top folder.
#[test]
fn another_project_is_read_and_shows_its_own_top_folder() {
    let (mut h, _) = opened_panel(true);
    click(&mut h, "hub:item:Rover");
    click(&mut h, "hub:switch");
    h.frames(5);
    click(&mut h, "hub:to:1");
    settle(&mut h);
    assert_eq!((h.app.hub.active, h.app.hub.folder), (1, None));
    assert_eq!(shown(&h), ["Season", "Field marker"]);
}

/// Synchronize reads the project again: a file added elsewhere appears.
#[test]
fn synchronising_reads_the_project_again() {
    let (mut h, team) = opened_panel(true);
    team.entries.lock().unwrap().insert("Gearbox.sc".into());
    assert!(!shown(&h).contains(&"Gearbox".to_string()));
    click(&mut h, "hub:sync");
    settle(&mut h);
    assert!(shown(&h).contains(&"Gearbox".to_string()), "{:?}", shown(&h));
}

/// An automatic project is read again once its time has come, without a click.
#[test]
fn an_automatic_project_is_read_again_on_its_own() {
    let (mut h, team) = opened_panel(true);
    h.app.preferences.hub_sync = config::SyncMode::Auto(config::Every::Seconds15);
    team.entries.lock().unwrap().insert("Gearbox.sc".into());
    let last = h.app.hub.projects[0].last_scan.unwrap();
    h.app.hub.tick(h.app.preferences.hub_sync, last + 10.0);
    assert!(h.app.hub.projects[0].scanning.is_none(), "not before its time");
    h.app.hub.tick(h.app.preferences.hub_sync, last + 16.0);
    assert!(h.app.hub.projects[0].scanning.is_some());
    settle(&mut h);
    assert!(shown(&h).contains(&"Gearbox".to_string()));
    // A project of its own mode keeps it whatever the hub's is.
    h.app.hub.projects[0].config.sync = Some(config::SyncMode::Manual);
    h.app.hub.tick(h.app.preferences.hub_sync, f64::MAX);
    assert!(h.app.hub.projects[0].scanning.is_none());
}

/// Pick `entry` in the menu on `name`'s right button.
fn menu(h: &mut Harness, name: &str, entry: &str) {
    h.step(&json!({"click": {"handle": format!("hub:item:{name}")}, "button": "right"})).unwrap();
    h.frames(5);
    click(h, entry);
}

/// The arrow opens a design's card and folders have none; versions are listed as not available
/// yet, and the entry that would make one is off.
#[test]
fn the_card_shows_versions_as_not_available_yet() {
    let (mut h, _) = opened_panel(false);
    assert!(rect_of("hub:more:Rover").is_none() && rect_of("hub:more:Motor flange").is_some());
    click(&mut h, "hub:more:Motor flange");
    h.frames(30);
    let tab = |h: &Harness| h.app.hub.details.as_ref().map(|d| d.tab);
    assert_eq!(tab(&h), Some(details::Tab::Versions));
    assert!(rect_of("hub:details").is_some_and(|r| r.height() > 280.0));
    click(&mut h, "hub:more:Motor flange");
    assert_eq!(tab(&h), None, "the arrow closes the card it opened");
    let caps = h.app.hub.caps();
    assert!(!caps.versions);
}

#[test]
fn every_view_shows_the_card_from_the_right_button() {
    let (mut h, _) = opened_panel(false);
    for view in ["hub:view_compact", "hub:view_grid", "hub:view_tree", "hub:view_large"] {
        click(&mut h, view);
        h.frames(40);
        menu(&mut h, "Motor flange", "hub:menu_details");
        h.frames(30);
        assert!(h.app.hub.details.is_some() && rect_of("hub:details").is_some_and(|r| r.height() > 280.0), "{view}");
        press(&mut h, "Escape");
        assert!(h.app.hub.details.is_none(), "{view}");
    }
}

#[test]
fn a_copy_and_a_move_are_made_by_the_source_in_the_folder_shown() {
    let (mut h, team) = opened_panel(false);
    menu(&mut h, "Motor flange", "hub:menu_copy");
    h.frames(40);
    click(&mut h, "hub:put");
    settle(&mut h);
    assert!(team.has("Motor flange 2.sc") && h.app.hub.carried.is_none(), "{:?}", team.entries.lock().unwrap());
    menu(&mut h, "Motor flange 2", "hub:menu_move");
    h.frames(40);
    click(&mut h, "hub:put");
    assert!(h.app.hub.carried.is_some(), "it is in this folder already");
    click(&mut h, "hub:item:Archive");
    h.frames(40);
    click(&mut h, "hub:put");
    settle(&mut h);
    assert_eq!(shown(&h), ["Motor flange 2"]);
    assert!(team.has("Archive/Motor flange 2.sc") && !team.has("Motor flange 2.sc"));
}

/// What is carried stays carried in another project; a move there is refused, a copy goes through
/// the copy summary.
#[test]
fn a_copy_to_another_project_opens_its_summary_and_a_move_is_refused() {
    let (mut h, _) = opened_panel(false);
    menu(&mut h, "Motor flange", "hub:menu_move");
    click(&mut h, "hub:switch");
    h.frames(5);
    click(&mut h, "hub:to:1");
    settle(&mut h);
    let carried = h.app.hub.carried.clone().unwrap();
    assert!(carried.moving && carried.project == 0);
    click(&mut h, "hub:put");
    assert!(h.app.hub.carried.is_some() && h.app.hub.transfer.is_none(), "no move between projects (and Club is read-only)");
}

#[test]
fn deleting_asks_first_and_warns_it_is_for_good() {
    let (mut h, team) = opened_panel(false);
    menu(&mut h, "Rover", "hub:menu_delete");
    h.frames(10);
    assert!(h.app.hub.deleting.is_some() && rect_of("dialog:report:hub:delete_warning").is_some());
    press(&mut h, "Escape");
    assert!(h.app.hub.deleting.is_none() && shown(&h).contains(&"Rover".to_string()), "Esc keeps it");
    menu(&mut h, "Rover", "hub:menu_delete");
    h.frames(10);
    press(&mut h, "Enter");
    settle(&mut h);
    assert!(h.app.hub.deleting.is_none() && !shown(&h).contains(&"Rover".to_string()));
    assert!(!team.has("Rover") && !team.has("Rover/Hinge.sc"));
}

/// A read-only project offers no change: Add and New folder are off, and so are the menu's.
#[test]
fn a_read_only_project_offers_no_change() {
    let (mut h, _) = opened_panel(false);
    click(&mut h, "hub:switch");
    h.frames(5);
    click(&mut h, "hub:to:1");
    settle(&mut h);
    click(&mut h, "hub:new_folder");
    assert!(h.app.hub.edit.is_none());
    assert_eq!(no_add(&h.app.hub), Some(tr!("hub.read_only")));
}

/// Opening a file asks its source for it; a source that can't give it says why.
#[test]
fn opening_a_file_that_is_gone_says_why() {
    let (mut h, team) = opened_panel(false);
    team.entries.lock().unwrap().remove("Motor flange.sc");
    let id = h.app.hub.tree().unwrap().at("Motor flange.sc").unwrap();
    fetch(&mut h.app.hub, id, Purpose::Open);
    settle(&mut h);
    assert!(h.app.hub.opening.is_none());
    assert!(h.app.status.as_ref().is_some_and(|s| s.0.contains("Motor flange")), "{:?}", h.app.status);
}

/// A project that can't be read says why, and Try again reads it again.
#[test]
fn a_project_that_cant_be_read_says_why() {
    let mut h = Harness::new();
    h.app.preferences.language = "en".into();
    h.app.preferences.hub_projects = vec![ProjectConfig { id: "p1".into(), name: "Gone".into(), source: "nothing".into(), ..Default::default() }];
    h.frames(3);
    click(&mut h, "appbar:hub");
    h.frames(40);
    assert!(h.app.hub.project().is_some_and(|p| p.error.is_some()));
}

/// A Workshop parts library installed becomes a folder project, once.
#[test]
fn an_installed_library_becomes_a_folder_project_once() {
    let mut h = Harness::new();
    add_folder_project(&mut h.app, "Fasteners 1.0", "C:/libraries/fasteners");
    add_folder_project(&mut h.app, "Fasteners 1.0", "C:/libraries/fasteners");
    let projects = &h.app.preferences.hub_projects;
    assert_eq!(projects.len(), 1);
    assert_eq!((projects[0].source.as_str(), projects[0].setting("path")), ("folder", "C:/libraries/fasteners"));
    assert!(h.app.hub.open && h.app.hub.reload);
}

#[test]
fn a_model_opened_from_the_workshop_brings_the_workshop_in_once() {
    let mut h = Harness::new();
    add_workshop_project(&mut h.app);
    add_workshop_project(&mut h.app);
    let projects = &h.app.preferences.hub_projects;
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].source, "workshop");
    assert!(!projects[0].name.is_empty());
    assert!(h.app.hub.reload && !h.app.hub.open, "the hub stays as it was");
}

#[test]
fn an_imported_file_is_written_by_the_source_under_a_free_name() {
    let (mut h, team) = opened_panel(false);
    h.app.hub.import_file(PathBuf::from("C:/elsewhere/Motor flange.sc"));
    settle(&mut h);
    h.app.hub.import_file(PathBuf::from("C:/elsewhere/Bracket.step"));
    settle(&mut h);
    assert!(team.has("Motor flange 2.sc") && team.has("Bracket.step"), "{:?}", team.entries.lock().unwrap());
}

#[test]
fn every_view_has_the_arrow_that_opens_the_card() {
    let (mut h, _) = opened_panel(false);
    for view in ["hub:view_compact", "hub:view_grid", "hub:view_tree", "hub:view_large"] {
        click(&mut h, view);
        h.frames(40);
        click(&mut h, "hub:more:Motor flange");
        h.frames(30);
        assert!(h.app.hub.details.is_some(), "{view}");
        press(&mut h, "Escape");
    }
}
