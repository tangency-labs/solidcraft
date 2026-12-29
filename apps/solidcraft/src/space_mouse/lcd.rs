//! The SpaceMouse Enterprise's display through smed (its API 2): what keys 1–12 do, as one
//! environment of labels and icons, shown while SolidCraft's window has the focus. A key with a long
//! job of its own carries that job's icon in its tile's corner, and a command the key would not run
//! now is drawn greyed out. Display only:
//! the keys still run their jobs from smed's `key` events, so the `command` callbacks smed also
//! sends are ignored. smed draws the page; SolidCraft sends names, labels and SVG icons.

use smed_client::{App, ClientMessage, Command, Environment};
use solidcraft_ui_egui::space_mouse::ButtonJob;
use std::collections::BTreeMap;

/// The one environment's id. Its name is the Buttons section's, translated.
const ENVIRONMENT: &str = "buttons";
/// SolidCraft's icon in the display's header, by the id it is sent under.
const APP_ICON: &str = "solidcraft";
const APP_SVG: &str = include_str!("../../../../assets/branding/logo/solidcraft-mark.svg");

/// What the display shows: plain data, compared every frame, with icons by name only (their SVG is
/// looked up when the page is sent).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    /// The environment's name, in the header next to "SolidCraft".
    pub name: String,
    /// The keys 1–12 that have a job, in order.
    pub tiles: Vec<Tile>,
    /// The keys 1–12 that have a long job of their own, in order; smed marks their tiles' corner.
    pub long: Vec<Tile>,
    /// The commands of `tiles` and `long` that their key would not run now, sorted: smed greys them.
    pub unavailable: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    /// The key printed 1–12 (not its button number: key 1 is 3Dconnexion's button 13).
    pub key: u8,
    /// The job's command id for smed, the same for the same job on two keys.
    pub command: String,
    pub label: String,
    /// An icon of SolidCraft's set.
    pub icon: Option<&'static str>,
}

/// The page for `device`'s jobs on keys 1–12, short and long, `paused` while the keys do nothing.
/// Nothing is greyed while paused: the header says why no key runs, and the tiles stay readable.
pub fn page(app: &solidcraft_ui_egui::SolveApp, device: &str, paused: bool) -> Page {
    page_of(
        &solidcraft_ui_egui::space_mouse::button_jobs(app, device),
        &solidcraft_ui_egui::space_mouse::button_long_jobs(app, device),
        |job| solidcraft_ui_egui::prefs::button_job_label(app, false, Some(job)),
        |job| paused || solidcraft_ui_egui::space_mouse::job_runs_now(app, job),
        name(app, paused),
    )
}

/// The environment's name: the Buttons section's, with "paused" while the keys do nothing, so the
/// display tells why a key does not run what its tile shows.
fn name(app: &solidcraft_ui_egui::SolveApp, paused: bool) -> String {
    let buttons = solidcraft_ui_egui::tr!(app, "ui.3d_mouse_buttons");
    if paused { solidcraft_ui_egui::tr!(app, "ui.3d_mouse_display_paused", name = buttons) } else { buttons.to_string() }
}

/// The page for the short `jobs` and the `long` ones (by button number), each named by `label`;
/// a job `runs` false for is unavailable. A long job that is its key's short job again gets no
/// mark: a long press does the same as a short one, as with no long job.
fn page_of(
    jobs: &BTreeMap<u8, ButtonJob>,
    long: &BTreeMap<u8, ButtonJob>,
    label: impl Fn(&ButtonJob) -> String,
    runs: impl Fn(&ButtonJob) -> bool,
    name: String,
) -> Page {
    let mut unavailable = Vec::new();
    let mut tiles_of = |jobs: &BTreeMap<u8, ButtonJob>| -> Vec<Tile> {
        (1..=12)
            .filter_map(|key: u8| {
                let job = jobs.get(&smed_client::key_id(&key.to_string())?)?;
                let tile = Tile { key, command: command_id(job), label: label(job), icon: job_icon(job) };
                if !runs(job) {
                    unavailable.push(tile.command.clone());
                }
                Some(tile)
            })
            .collect()
    };
    let tiles = tiles_of(jobs);
    let own: BTreeMap<u8, ButtonJob> =
        long.iter().filter(|&(number, job)| jobs.get(number) != Some(job)).map(|(&number, job)| (number, job.clone())).collect();
    let long = tiles_of(&own);
    unavailable.sort();
    unavailable.dedup();
    Page { name, tiles, long, unavailable }
}

/// The messages that put `page` on the display: icons first (smed needs them before the commands
/// that use them), then the catalogue (the long jobs' commands too), the environment and its
/// choice. smed forgets all of it when the connection ends, so a new connection gets the whole page
/// again. What is unavailable goes separately ([`unavailable`]).
pub fn messages(page: &Page) -> Vec<ClientMessage> {
    let mut messages = vec![ClientMessage::SetIcon { id: APP_ICON.into(), svg: Some(APP_SVG.into()), png: None }];
    let mut sent: Vec<&str> = Vec::new();
    let mut commands: Vec<Command> = Vec::new();
    for tile in page.tiles.iter().chain(&page.long) {
        let mut command = Command::new(tile.command.clone(), tile.label.clone());
        if let Some(name) = tile.icon
            && let Some(svg) = icon_svg(name)
        {
            if !sent.contains(&name) {
                sent.push(name);
                messages.push(ClientMessage::SetIcon { id: name.into(), svg: Some(svg.into()), png: None });
            }
            command = command.with_icon(name);
        }
        if !commands.iter().any(|known| known.id == command.id) {
            commands.push(command);
        }
    }
    messages.push(ClientMessage::SetCommands { app: App::new("SolidCraft").with_icon(APP_ICON), commands });
    messages.push(environments(page));
    messages.push(ClientMessage::SetEnvironment { id: ENVIRONMENT.into() });
    messages
}

/// The page's one environment: its name and which command each key runs, short and long. Alone,
/// it is what a page that only changed its name sends: smed keeps the icons, the catalogue and the
/// choice, and draws the new header once.
pub fn environments(page: &Page) -> ClientMessage {
    let environment = page
        .tiles
        .iter()
        .fold(Environment::new(ENVIRONMENT, page.name.clone()), |environment, tile| environment.with_key(tile.key.to_string(), tile.command.clone()));
    let environment = page.long.iter().fold(environment, |environment, tile| environment.with_long_key(tile.key.to_string(), tile.command.clone()));
    ClientMessage::SetEnvironments { environments: vec![environment] }
}

/// The commands smed greys: the whole list, which replaces the one sent before.
pub fn unavailable(page: &Page) -> ClientMessage {
    ClientMessage::SetUnavailable { commands: page.unavailable.clone() }
}

/// A job's command id for smed: one id per distinct job.
fn command_id(job: &ButtonJob) -> String {
    match job {
        ButtonJob::Settings => "settings".into(),
        ButtonJob::View(view) => format!("view.{view}"),
        ButtonJob::Key(key) => format!("key.{key:?}").to_lowercase(),
        ButtonJob::Command(id) => id.clone(),
        ButtonJob::Ring(id) => format!("ring.{id}"),
    }
}

/// The icon a job shows: a command's own, the 3D mouse settings', for Fit and Home the toolbar's,
/// and for a standard view its view command's (`front` is `view.front`, `iso` is
/// `view.isometric`). Keys and the user's own ring menus show their label only.
fn job_icon(job: &ButtonJob) -> Option<&'static str> {
    match job {
        ButtonJob::Command(id) => command_icon(id),
        ButtonJob::Settings => Some("prefs_mouse3d"),
        ButtonJob::View(view) if view == "fit" => Some("fit"),
        ButtonJob::View(view) if view == "home" => Some("home"),
        ButtonJob::View(view) if view == "iso" => command_icon("view.isometric"),
        ButtonJob::View(view) => command_icon(&format!("view.{view}")),
        ButtonJob::Key(_) | ButtonJob::Ring(_) => None,
    }
}

/// Command `id`'s icon, none for an unknown command or one without an icon.
fn command_icon(id: &str) -> Option<&'static str> {
    solidcraft_engine::find_command(id).map(|command| command.icon).filter(|icon| !icon.is_empty())
}

/// The SVG master of icon `name`, the small variant when there is one (the display draws icons at
/// about 24 px); none for a name the set only has a placeholder for.
fn icon_svg(name: &str) -> Option<&'static str> {
    let resolved = solidcraft_look::icons::SET.resolve(name);
    if resolved.placeholder {
        return None;
    }
    let mut found = None;
    for (master, family, svg) in solidcraft_look::icons::DATA.masters {
        if *master != resolved.master {
            continue;
        }
        if *family == "small" {
            return Some(svg);
        }
        found = Some(*svg);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_ui_egui::space_mouse::ButtonKey;

    fn label(job: &ButtonJob) -> String {
        format!("{job:?}")
    }

    /// A page of short jobs only, where every job runs.
    fn page_of_short(jobs: &BTreeMap<u8, ButtonJob>, label: fn(&ButtonJob) -> String, name: String) -> Page {
        page_of(jobs, &BTreeMap::new(), label, |_| true, name)
    }

    /// Jobs by the key printed on the device ("1", "menu"), as button numbers.
    fn jobs(list: &[(&str, ButtonJob)]) -> BTreeMap<u8, ButtonJob> {
        list.iter().map(|(key, job)| (smed_client::key_id(key).unwrap(), job.clone())).collect()
    }

    #[test]
    fn a_page_has_the_keys_1_to_12_with_a_job_in_order() {
        solidcraft_engine_app::install();
        let page = page_of_short(
            &jobs(&[
                ("menu", ButtonJob::View("top".into())),
                ("2", ButtonJob::Key(ButtonKey::Esc)),
                ("1", ButtonJob::Settings),
                ("12", ButtonJob::View("fit".into())),
                ("11", ButtonJob::View("home".into())),
                ("10", ButtonJob::View("front".into())),
                ("t", ButtonJob::View("bottom".into())),
            ]),
            label,
            "Buttons".into(),
        );
        let keys: Vec<u8> = page.tiles.iter().map(|tile| tile.key).collect();
        assert_eq!(keys, [1, 2, 10, 11, 12], "the Menu and T keys have no tile, 3 to 9 have no job");
        assert_eq!(page.name, "Buttons");
        assert_eq!(page.tiles[1].command, "key.esc");
        assert_eq!(page.tiles[1].label, "Key(Esc)");
        assert_eq!(page.tiles[1].icon, None, "keys show their label only");
        assert_eq!(page.tiles[0].icon, Some("prefs_mouse3d"));
        let icons: Vec<Option<&str>> = page.tiles.iter().map(|tile| tile.icon).collect();
        assert_eq!(
            icons,
            [Some("prefs_mouse3d"), None, Some("view_front"), Some("home"), Some("fit")],
            "a standard view shows its view command's icon"
        );
    }

    /// Every standard view a key can show has an icon of its own on its tile: the one its view
    /// command shows in menus and Search commands (the isometric view's has its three faces blue).
    #[test]
    fn each_standard_view_shows_its_view_commands_icon() {
        solidcraft_engine_app::install();
        let views = [
            ("front", "view_front"),
            ("back", "view_back"),
            ("left", "view_left"),
            ("right", "view_right"),
            ("top", "view_top"),
            ("bottom", "view_bottom"),
            ("iso", "view_iso"),
            ("home", "home"),
            ("fit", "fit"),
        ];
        for (view, icon) in views {
            assert_eq!(job_icon(&ButtonJob::View(view.into())), Some(icon), "{view}");
        }
        assert_eq!(job_icon(&ButtonJob::View("sideways".into())), None, "an unknown view has none");
        for view in solidcraft_ui_egui::space_mouse::BRIDGE_VIEWS {
            assert!(job_icon(&ButtonJob::View(view.into())).is_some(), "{view} has no icon");
        }
    }

    #[test]
    fn a_command_shows_its_own_icon() {
        let command = solidcraft_engine_app::find_command("sketch.line").expect("the line command");
        let page = page_of_short(&jobs(&[("5", ButtonJob::Command(command.id.into()))]), label, String::new());
        assert_eq!(page.tiles[0].command, "sketch.line");
        assert_eq!(page.tiles[0].icon, Some(command.icon).filter(|icon| !icon.is_empty()));
    }

    #[test]
    fn the_messages_send_each_icon_and_command_once_before_the_environment() {
        solidcraft_engine_app::install();
        let page = page_of_short(
            &jobs(&[("1", ButtonJob::Settings), ("2", ButtonJob::Settings), ("3", ButtonJob::View("front".into()))]),
            label,
            "Buttons".into(),
        );
        let lines: Vec<String> = messages(&page).iter().map(smed_client::to_line).collect();
        let types: Vec<&str> = lines.iter().map(|line| line.split('"').nth(3).unwrap_or_default()).collect();
        assert_eq!(types, ["set_icon", "set_icon", "set_icon", "set_commands", "set_environments", "set_environment"]);
        assert!(lines[0].contains(r#""id":"solidcraft""#) && lines[0].contains("<svg"), "{}", lines[0]);
        assert!(lines[1].contains(r#""id":"prefs_mouse3d""#) && lines[1].contains("<svg"), "{}", lines[1]);
        assert!(lines[2].contains(r#""id":"view_front""#) && lines[2].contains("<svg"), "{}", lines[2]);
        assert_eq!(
            lines[3].trim_end(),
            r#"{"type":"set_commands","app":{"name":"SolidCraft","icon":"solidcraft"},"commands":[{"id":"settings","label":"Settings","icon":"prefs_mouse3d"},{"id":"view.front","label":"View(\"front\")","icon":"view_front"}]}"#
        );
        assert_eq!(
            lines[4].trim_end(),
            r#"{"type":"set_environments","environments":[{"id":"buttons","name":"Buttons","keys":{"1":"settings","2":"settings","3":"view.front"}}]}"#
        );
        assert_eq!(lines[5].trim_end(), r#"{"type":"set_environment","id":"buttons"}"#);
    }

    #[test]
    fn a_long_job_marks_its_key_and_joins_the_catalogue() {
        let line = solidcraft_engine_app::find_command("sketch.line").expect("the line command");
        let page = page_of(
            &jobs(&[("1", ButtonJob::Settings), ("2", ButtonJob::View("front".into()))]),
            &jobs(&[
                ("1", ButtonJob::View("top".into())),
                ("2", ButtonJob::View("front".into())),
                ("3", ButtonJob::Command(line.id.into())),
                ("t", ButtonJob::View("bottom".into())),
            ]),
            label,
            |_| true,
            "Buttons".into(),
        );
        let keys: Vec<u8> = page.long.iter().map(|tile| tile.key).collect();
        assert_eq!(keys, [1, 3], "only keys 1 to 12, also one without a short job, not one that repeats its short job");
        assert_eq!(page.long[1].icon, Some(line.icon).filter(|icon| !icon.is_empty()));
        let lines: Vec<String> = messages(&page).iter().map(smed_client::to_line).collect();
        let commands = lines.iter().find(|line| line.contains(r#""type":"set_commands""#)).expect("the catalogue");
        assert!(
            commands.contains(r#"{"id":"view.top","label":"View(\"top\")","icon":"view_top"}"#) && commands.contains(r#""id":"sketch.line""#),
            "{commands}"
        );
        assert!(!commands.contains("view.bottom"), "the T key has no tile: {commands}");
        assert_eq!(
            smed_client::to_line(&environments(&page)).trim_end(),
            r#"{"type":"set_environments","environments":[{"id":"buttons","name":"Buttons","keys":{"1":"settings","2":"view.front"},"long_keys":{"1":"view.top","3":"sketch.line"}}]}"#
        );
    }

    #[test]
    fn what_would_not_run_is_unavailable_once_and_sorted() {
        solidcraft_engine_app::install();
        let command = |id: &str| ButtonJob::Command(id.into());
        let page = page_of(
            &jobs(&[("1", command("sketch.line")), ("2", command("sketch.arc")), ("3", ButtonJob::Settings), ("4", command("edit.undo"))]),
            &jobs(&[("5", command("sketch.arc")), ("6", ButtonJob::View("top".into()))]),
            label,
            |job| matches!(job, ButtonJob::Command(id) if id == "edit.undo") || !matches!(job, ButtonJob::Command(_)),
            String::new(),
        );
        assert_eq!(page.unavailable, ["sketch.arc", "sketch.line"], "short and long, each once");
        assert_eq!(smed_client::to_line(&unavailable(&page)).trim_end(), r#"{"type":"set_unavailable","commands":["sketch.arc","sketch.line"]}"#);
        assert!(!messages(&page).iter().any(|message| matches!(message, ClientMessage::SetUnavailable { .. })), "sent on its own");
    }

    fn app() -> solidcraft_ui_egui::SolveApp {
        solidcraft_ui_egui::SolveApp::new(solidcraft_engine::Session::default(), solidcraft_ui_egui::Services::default())
    }

    #[test]
    fn a_paused_page_says_so_after_the_sections_name() {
        let app = app();
        assert_eq!(name(&app, false), "Buttons");
        assert_eq!(name(&app, true), "Buttons · paused");
    }

    #[test]
    fn the_environment_alone_carries_the_name_and_the_keys() {
        let page = page_of_short(&jobs(&[("1", ButtonJob::Settings), ("3", ButtonJob::View("front".into()))]), label, name(&app(), true));
        assert_eq!(
            smed_client::to_line(&environments(&page)).trim_end(),
            r#"{"type":"set_environments","environments":[{"id":"buttons","name":"Buttons · paused","keys":{"1":"settings","3":"view.front"}}]}"#
        );
    }

    #[test]
    fn every_icon_a_tile_names_has_an_svg_without_text_or_pictures() {
        for name in ["prefs_mouse3d", "fit", "home", "view_front", "view_back", "view_left", "view_right", "view_top", "view_bottom", "view_iso"] {
            let svg = icon_svg(name).unwrap_or_else(|| panic!("no SVG for {name}"));
            assert!(svg.contains("<svg") && !svg.contains("<text") && !svg.contains("<image"), "{name}");
        }
        assert!(APP_SVG.contains("<svg") && !APP_SVG.contains("<text") && !APP_SVG.contains("<image"));
        assert_eq!(icon_svg("no such icon"), None);
        // The display draws icons small: the small master where the set has one, also when a larger
        // one comes after it.
        let masters = solidcraft_look::icons::DATA.masters;
        let (name, small) = masters
            .iter()
            .enumerate()
            .find_map(|(at, (master, family, svg))| {
                let later = masters.get(at + 1..)?.iter().any(|(other, family, _)| other == master && *family != "small");
                (*family == "small" && later).then_some((*master, *svg))
            })
            .expect("an icon with a small master and a larger one after it");
        assert_eq!(icon_svg(name), Some(small), "{name}: the small master");
    }
}
