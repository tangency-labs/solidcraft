//! Files a design names on another computer: a linked design or a point cloud's file on
//! `\\host\share`, named so or reached through a link on this one. On Windows, reading such a
//! file, or only asking whether it exists, connects to that computer and may send it the user's
//! Windows sign-in, so the engine refuses those paths until the server is allowed
//! (`vfs::design_path_refusal`). Update Links, Open Linked Design and Reload from file ask first,
//! naming the server: Allow once, Always allow this server (Preferences › Design), or Cancel.
//!
//! Only these user actions ask. Commands run programmatically or by an agent never prompt: they
//! get the engine's error, and `component.links` reports such a link's `found` as unknown.

use serde_json::Value;
use solidcraft_engine::io::vfs::{PathScope, Remote, current_scope, design_path_refusal, scoped};

use crate::SolveApp;
use crate::ui_kit;

/// What runs once the servers are allowed.
#[derive(Clone, Debug, PartialEq)]
pub enum Then {
    /// Update Links (`component.update_links`, off the window thread).
    UpdateLinks(Option<Vec<u64>>),
    /// Open Linked Design: open this file.
    OpenLinked(String),
    /// Change Configuration: read the current source of this placement.
    ChangeConfiguration { path: String, component: u64, occurrence: u64, tab: u64, document: std::sync::Arc<solidcraft_engine::doc::Document> },
    /// Reload from file: read this point cloud's file again (`pointcloud.reload`, off the window
    /// thread).
    ReloadCloud(solidcraft_engine::doc::ids::ObjectId),
}

/// A user action waiting for its network servers to be allowed.
#[derive(Clone, Debug, PartialEq)]
pub struct NetworkPrompt {
    /// The servers, as the design names them.
    pub hosts: Vec<String>,
    pub then: Then,
    /// The design it was asked for (its session's uid): an answer acts on that design only, so a
    /// question left waiting while another design takes the window (a tab switch, closing the last
    /// design, an open that replaces a blank one) does nothing.
    pub design: u64,
    /// The folders of the caller that asked for it, which hold for the action after the answer too.
    pub scope: Option<PathScope>,
}

/// The answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Once,
    Always,
    Cancel,
}

/// The servers a design's links lead to that are not allowed yet (each once, in link order),
/// judged from the stored paths and, on Windows, the folder links on the way to them.
pub(crate) fn blocked_hosts<'a>(paths: impl IntoIterator<Item = &'a str>, design: Option<&str>) -> Vec<String> {
    let mut hosts: Vec<String> = Vec::new();
    for path in paths.into_iter().filter(|p| !p.is_empty()) {
        if let Some(Remote::Network(host)) = design_path_refusal(path, design)
            && !hosts.iter().any(|h| h.eq_ignore_ascii_case(&host))
        {
            hosts.push(host);
        }
    }
    hosts
}

/// The look for the servers an action needs, on a thread of its own.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
pub(crate) struct Look {
    /// The window, which a look that is done wakes.
    window: Option<egui::Context>,
    running: Option<Looking>,
}

#[cfg(not(target_arch = "wasm32"))]
struct Looking {
    worker: crate::starting::Worker<Vec<String>>,
    then: Then,
    design: u64,
    /// The folders of the caller, which hold for the action after the look too.
    scope: Option<PathScope>,
}

/// Run `then` when every server `paths` lead to is allowed; ask first when one is not.
fn ask_or_run(app: &mut SolveApp, paths: Vec<String>, then: Then) {
    let own = app.session.path.clone();
    let hosts = move || blocked_hosts(paths.iter().map(String::as_str), own.as_deref());
    // Windows reads the folders on the way to each file. A mapped drive whose server is gone can
    // hold that up for seconds, so the window waits only a moment for the answer.
    #[cfg(not(target_arch = "wasm32"))]
    if cfg!(windows) {
        let context = solidcraft_engine::io::vfs::ThreadContext::current();
        let look = hosts.clone();
        if start_look(app, move || context.run(look), then.clone()) {
            return;
        }
    }
    let found = hosts();
    found_hosts(app, found, then);
}

/// Look for the servers on a thread and go on with `then` once they are known: at once when that
/// takes a moment, else in [`take_look`]. The last look counts. False when no thread started.
#[cfg(not(target_arch = "wasm32"))]
fn start_look(app: &mut SolveApp, look: impl FnOnce() -> Vec<String> + Send + 'static, then: Then) -> bool {
    use crate::starting::{Poll, Worker};
    const MOMENT: std::time::Duration = std::time::Duration::from_millis(100);
    app.network_look.running = None;
    let window = app.network_look.window.clone();
    let wake = move || {
        if let Some(window) = window {
            window.request_repaint();
        }
    };
    let Ok(worker) = Worker::spawn_with_wake("network look", wake, look) else { return false };
    match worker.wait_for(MOMENT) {
        Poll::Done(found) => found_hosts(app, found, then),
        Poll::Running => {
            app.set_localized_status(tr!(app, "network.looking").into(), false);
            app.network_look.running = Some(Looking { worker, then, design: app.session.uid, scope: current_scope() });
        }
        Poll::Failed => app.set_localized_status(tr!(app, "network.look_failed").into(), true),
    }
    true
}

fn found_hosts(app: &mut SolveApp, hosts: Vec<String>, then: Then) {
    if hosts.is_empty() {
        run(app, Vec::new(), then);
    } else {
        app.network_prompt = Some(NetworkPrompt { hosts, then, design: app.session.uid, scope: current_scope() });
    }
}

/// Do `f` with file access confined to the folders of the caller an action waited for.
fn within<T>(scope: Option<PathScope>, f: impl FnOnce() -> T) -> T {
    if scope.is_some() { scoped(scope, f) } else { f() }
}

/// Each frame, clean view or not: go on with what waited for a look.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    app.network_look.window.get_or_insert_with(|| ctx.clone());
    take_look(app);
}

/// Go on with an action once the servers it needs are known. It waits behind a question that is
/// open, so an answer is always about the server the user read; one of another design is dropped.
#[cfg(not(target_arch = "wasm32"))]
fn take_look(app: &mut SolveApp) {
    use crate::starting::Poll;
    if app.network_prompt.is_some() {
        return;
    }
    let Some(look) = app.network_look.running.take().filter(|look| look.design == app.session.uid) else { return };
    match look.worker.poll() {
        Poll::Done(found) => within(look.scope, || found_hosts(app, found, look.then)),
        Poll::Running => app.network_look.running = Some(look),
        Poll::Failed => app.set_localized_status(tr!(app, "network.look_failed").into(), true),
    }
}

/// Update Links from the toolbar: ask first when a link is on a server not allowed yet.
pub(crate) fn update_links(app: &mut SolveApp) {
    update_links_for(app, None);
}

/// Update only these components, or all links when no subset is given.
pub(crate) fn update_links_for(app: &mut SolveApp, components: Option<Vec<u64>>) {
    let wanted = |id: &u64| components.as_ref().is_none_or(|ids| ids.contains(id));
    let paths = app.session.doc.links.iter().filter(|(id, _)| wanted(id)).map(|(_, l)| l.path.clone()).collect();
    ask_or_run(app, paths, Then::UpdateLinks(components));
}

/// Open Linked Design for a link `component.links` reported (`link`).
pub(crate) fn open_linked(app: &mut SolveApp, link: &Value) {
    let Some(file) = link["file"].as_str() else {
        app.set_status(tr!(app, "link.no_path"), true);
        return;
    };
    if link["found"].is_null() {
        match link["host"].as_str() {
            Some(host) => {
                app.network_prompt = Some(NetworkPrompt {
                    hosts: vec![host.to_string()],
                    then: Then::OpenLinked(file.to_string()),
                    design: app.session.uid,
                    scope: current_scope(),
                })
            }
            None => {
                app.set_localized_status(format!("{file}: {}", crate::i18n::tr_diagnostic(link["reason"].as_str().unwrap_or("not a file"))), true)
            }
        }
        return;
    }
    if link["found"] != true {
        app.set_localized_status(tr!(app, "link.not_found", file = file), true);
        return;
    }
    app.open_path_async(file);
}

/// Reload from file on the Edit Point Cloud card: ask first when the cloud's file (`source`) is on
/// a server not allowed yet. A path that is refused for good says so through the command's error.
pub(crate) fn reload_cloud(app: &mut SolveApp, cloud: solidcraft_engine::doc::ids::ObjectId, source: &str) {
    ask_or_run(app, vec![source.to_owned()], Then::ReloadCloud(cloud));
}

/// Change Configuration uses the same consent as other actions on a linked source.
pub(crate) fn change_configuration(app: &mut SolveApp, path: String, component: u64, occurrence: u64) {
    let then = Then::ChangeConfiguration { path: path.clone(), component, occurrence, tab: app.docs.active_tab(), document: app.session.doc.clone() };
    ask_or_run(app, vec![path], then);
}

/// Run the action with `hosts` allowed for it alone.
fn run(app: &mut SolveApp, hosts: Vec<String>, then: Then) {
    match then {
        Then::UpdateLinks(components) => {
            let mut request = crate::file_load::Request::new("", crate::file_load::Kind::UpdateLinks);
            if let Some(components) = components {
                request.options.insert("components".into(), serde_json::json!(components));
            }
            request.allow_hosts = hosts;
            let _ = crate::file_load::begin_request(app, request);
        }
        // Opening a file reads only it, as File › Open does; the design it opens is checked anew.
        Then::OpenLinked(file) => app.open_path_async(&file),
        Then::ChangeConfiguration { path, component, occurrence, tab, document } => {
            if tab != app.docs.current_tab() || !std::sync::Arc::ptr_eq(&document, &app.session.doc) {
                app.set_status(app.tr("insert_design.configuration_target_changed").to_string(), true);
                return;
            }
            let mut request = crate::file_load::Request::new(&path, crate::file_load::Kind::ChangeConfiguration);
            request.options.insert("component".into(), serde_json::json!(component));
            request.options.insert("occurrence".into(), serde_json::json!(occurrence));
            request.allow_hosts = hosts;
            request.tab = Some(tab);
            request.configuration_document = Some(document);
            request.choose_configuration = true;
            let _ = crate::file_load::begin_request(app, request);
        }
        Then::ReloadCloud(cloud) => {
            let mut request = crate::file_load::Request::new("", crate::file_load::Kind::ReloadCloud);
            request.options.insert("cloud".into(), serde_json::json!(cloud));
            request.allow_hosts = hosts;
            // An error is said in the status line, as for any file operation.
            let _ = crate::file_load::begin_request(app, request);
        }
    }
}

/// Act on the answer to the waiting question.
pub fn answer(app: &mut SolveApp, answer: Answer) {
    let Some(NetworkPrompt { hosts, then, design, scope }) = app.network_prompt.take() else { return };
    if design != app.session.uid {
        return;
    }
    match answer {
        Answer::Cancel => {}
        Answer::Once => within(scope, || run(app, hosts, then)),
        Answer::Always => {
            for host in &hosts {
                if !app.preferences.network_hosts.iter().any(|h| h.eq_ignore_ascii_case(host)) {
                    app.preferences.network_hosts.push(host.clone());
                }
            }
            crate::prefs::apply_network(&app.preferences);
            within(scope, || run(app, hosts, then))
        }
    }
}

/// The question, when one is waiting.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(prompt) = app.network_prompt.as_ref() else { return };
    if prompt.design != app.session.uid {
        app.network_prompt = None;
        // A look may have waited behind it.
        ctx.request_repaint();
        return;
    }
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    let hosts = prompt.hosts.iter().map(|h| format!("\\\\{h}")).collect::<Vec<_>>().join(", ");
    let detail = tr!("network.prompt_detail", host = &hosts);
    let (closed, action) = ui_kit::Confirm::new(egui::Id::unique("sc_network_prompt"), "status_warning", tr!("network.prompt_title"))
        .tone(ui_kit::Tone::Warning)
        .actions(tr!("network.allow_once"), tr!("ui.cancel"), Some(tr!("network.always_allow")))
        .selected(ui_kit::Action::Cancel)
        .show(ctx, true, |ui| {
            ui_kit::text(ui, &detail, ui_kit::Text::Report("network_prompt", false));
        });
    let mut chosen = match action {
        ui_kit::Action::Ok => Some(Answer::Once),
        ui_kit::Action::Apply => Some(Answer::Always),
        ui_kit::Action::Cancel => Some(Answer::Cancel),
        ui_kit::Action::None if closed => Some(Answer::Cancel),
        ui_kit::Action::None => None,
    };
    if ctx.input(|x| x.key_pressed(egui::Key::Escape)) {
        chosen = Some(Answer::Cancel);
        app.esc_handled = true;
    }
    if let Some(a) = chosen {
        answer(app, a);
        ctx.request_repaint();
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use serde_json::json;
    use solidcraft_engine::Session;
    use solidcraft_engine::doc::DesignLink;
    use solidcraft_engine::io::vfs::{allowing_hosts, file_calls};

    #[test]
    fn blocked_hosts_matches_component_links_without_disk_io() {
        let dir = std::env::temp_dir().join(format!("solidcraft-net-prompt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("part.sc");
        let mut src = solidcraft_engine_app::session();
        src.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        src.execute("file.save", &json!({"path": &part})).unwrap();

        let mut app = SolveApp::new(Session::default(), Default::default());
        let c1 = app.run("component.insert_design", json!({"path": &part, "name": "Local"})).unwrap()["component"].as_u64().unwrap();
        let c2 = app.run("component.insert_design", json!({"path": &part, "name": "NetA1", "translate": [20, 0, 0]})).unwrap()["component"]
            .as_u64()
            .unwrap();
        let c3 = app.run("component.insert_design", json!({"path": &part, "name": "NetA2", "translate": [40, 0, 0]})).unwrap()["component"]
            .as_u64()
            .unwrap();
        let c4 = app.run("component.insert_design", json!({"path": &part, "name": "Dev", "translate": [60, 0, 0]})).unwrap()["component"]
            .as_u64()
            .unwrap();
        let c5 = app.run("component.insert_design", json!({"path": &part, "name": "NetB", "translate": [80, 0, 0]})).unwrap()["component"]
            .as_u64()
            .unwrap();
        let c6 = app.run("component.insert_design", json!({"path": &part, "name": "Empty", "translate": [100, 0, 0]})).unwrap()["component"]
            .as_u64()
            .unwrap();

        let set_link = |app: &mut SolveApp, comp: u64, path: &str| {
            let feature = app.session.doc.links[&comp].feature;
            app.session.doc_mut().links.insert(comp, DesignLink { path: path.into(), feature, ..Default::default() });
        };
        assert!(app.session.doc.links.contains_key(&c1));
        set_link(&mut app, c2, r"\\Alpha.Example\share\p1.sc");
        set_link(&mut app, c3, r"//alpha.example/share/p2.sc");
        set_link(&mut app, c4, r"\\.\pipe\not_a_host");
        set_link(&mut app, c5, r"\\?\UNC\Beta.Example\share\p3.sc");
        set_link(&mut app, c6, "");

        let listed = app.session.execute("component.links", &json!({})).unwrap();
        let mut from_command: Vec<String> = Vec::new();
        for host in listed["links"].as_array().into_iter().flatten().filter(|l| l["found"].is_null()).filter_map(|l| l["host"].as_str()) {
            if !from_command.iter().any(|h| h.eq_ignore_ascii_case(host)) {
                from_command.push(host.to_string());
            }
        }
        assert_eq!(from_command, vec!["Alpha.Example".to_string(), "Beta.Example".to_string()]);

        let link_queries = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = std::sync::Arc::clone(&link_queries);
        app.session.set_command_check(Some(std::sync::Arc::new(move |id, _, _| {
            if id == "component.links" {
                counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            Ok(())
        })));
        let calls_before = file_calls();
        update_links(&mut app);
        assert_eq!(link_queries.load(std::sync::atomic::Ordering::Relaxed), 0, "update_links must not execute component.links");
        assert_eq!(file_calls(), calls_before, "update_links must make zero VFS calls");
        assert_eq!(
            app.network_prompt,
            Some(NetworkPrompt { hosts: from_command, then: Then::UpdateLinks(None), design: app.session.uid, scope: None })
        );

        // Allowing one host removes only that host, case-insensitively, and a design opened from
        // a host allows links on its own host without prompting.
        allowing_hosts(&["alpha.example".to_string()], || {
            let hosts = blocked_hosts(app.session.doc.links.values().map(|l| l.path.as_str()), app.session.path.as_deref());
            assert_eq!(hosts, vec!["Beta.Example".to_string()]);
        });
        let same_host = blocked_hosts(app.session.doc.links.values().map(|l| l.path.as_str()), Some(r"\\ALPHA.EXAMPLE\share\asm.sc"));
        assert_eq!(same_host, vec!["Beta.Example".to_string()]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A look that takes longer says so and wakes the window when it is done. It waits behind a
    /// question that is open, whose answer allows only the server it names, and is dropped with
    /// its design.
    #[test]
    fn a_long_look_wakes_the_window_and_waits_behind_an_open_question() {
        let mut app = SolveApp::new(Session::default(), Default::default());
        let window = egui::Context::default();
        let (woken, wakes) = std::sync::mpsc::channel();
        window.set_request_repaint_callback(move |_| {
            let _ = woken.send(());
        });
        app.network_look.window = Some(window);
        let slow = |app: &mut SolveApp| {
            let (go_on, held) = std::sync::mpsc::channel::<()>();
            let look = move || {
                let _ = held.recv();
                vec!["second.example".to_string()]
            };
            assert!(start_look(app, look, Then::UpdateLinks(None)));
            assert!(app.network_look.running.is_some(), "still looking");
            go_on
        };

        let go_on = slow(&mut app);
        assert_eq!(app.status.as_ref().map(|s| s.0.clone()), Some(tr!(app, "network.looking").to_string()));
        let first =
            NetworkPrompt { hosts: vec!["first.example".into()], then: Then::OpenLinked("x.sc".into()), design: app.session.uid, scope: None };
        app.network_prompt = Some(first.clone());
        while wakes.try_recv().is_ok() {}
        go_on.send(()).unwrap();
        wakes.recv_timeout(std::time::Duration::from_secs(60)).expect("the window is woken");
        take_look(&mut app);
        assert_eq!(app.network_prompt, Some(first), "the open question stays");
        answer(&mut app, Answer::Cancel);
        take_look(&mut app);
        let second = NetworkPrompt { hosts: vec!["second.example".into()], then: Then::UpdateLinks(None), design: app.session.uid, scope: None };
        assert_eq!(app.network_prompt.take(), Some(second), "then the other server is asked about");

        let _go_on = slow(&mut app);
        app.session = Session::default();
        take_look(&mut app);
        assert!(app.network_prompt.is_none() && app.network_look.running.is_none(), "another design: dropped");
    }

    /// Folders a caller is held to hold for its action too when that waits, for a look or for the
    /// answer to a question.
    #[test]
    fn an_action_that_waits_keeps_its_callers_folders() {
        let dir = solidcraft_engine::io::vfs::temp_dir();
        let scope = PathScope::new([dir]);
        for found in [Vec::new(), vec!["server.example".to_string()]] {
            let mut app = SolveApp::new(Session::default(), Default::default());
            let (go_on, held) = std::sync::mpsc::channel::<()>();
            let (asks, look) = (!found.is_empty(), move || {
                let _ = held.recv();
                found
            });
            scoped(Some(scope.clone()), || assert!(start_look(&mut app, look, Then::UpdateLinks(None))));
            assert!(app.network_look.running.is_some() && app.file_load.idle(), "still looking");
            go_on.send(()).unwrap();
            let began = std::time::Instant::now();
            while app.network_look.running.is_some() {
                assert!(began.elapsed() < std::time::Duration::from_secs(60), "the look for servers went on");
                take_look(&mut app);
            }
            assert_eq!(app.network_prompt.is_some(), asks);
            if asks {
                answer(&mut app, Answer::Once);
            }
            assert_eq!(app.file_load.current_request().expect("the links are read").scope, Some(scope.clone()), "asked: {asks}");
            assert!(current_scope().is_none());
            app.file_load.cancel();
        }
    }

    /// Clean view goes on after a look too, and shows its question.
    #[test]
    fn a_look_goes_on_in_clean_view() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("tab.window.clean", json!({"window": 0, "on": true})).unwrap();
        let (go_on, held) = std::sync::mpsc::channel::<()>();
        let look = move || {
            let _ = held.recv();
            vec!["server.example".to_string()]
        };
        assert!(start_look(&mut h.app, look, Then::UpdateLinks(None)));
        h.frames(2);
        assert!(h.app.network_prompt.is_none() && h.app.network_look.running.is_some(), "still looking");
        go_on.send(()).unwrap();
        let began = std::time::Instant::now();
        while h.app.network_look.running.is_some() {
            assert!(began.elapsed() < std::time::Duration::from_secs(60), "the look for servers went on");
            h.frame();
        }
        h.frames(2);
        assert!(crate::view_windows::is_clean(&h.app));
        assert!(h.widget("Allow once").is_some(), "the question is shown");
        h.step(&json!({"key": "Escape"})).unwrap();
        assert!(h.app.network_prompt.is_none() && crate::view_windows::is_clean(&h.app), "Escape answers the question only");
    }

    /// Two files behind one link to a server, and one named on it, are one question; a design
    /// opened through that link asks nothing.
    #[cfg(windows)]
    #[test]
    fn update_links_asks_once_for_a_server_behind_a_link() {
        let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-net-linked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Links need rights this account may lack (Windows without Developer Mode).
        if std::os::windows::fs::symlink_dir(r"\\files.invalid\cad", dir.join("far")).is_err() {
            eprintln!("skipped: this account may not make symbolic links");
            return;
        }
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.session.path = Some(dir.join("host.sc").to_string_lossy().into_owned());
        let far = |name: &str| dir.join("far").join(name).to_string_lossy().into_owned();
        for path in [far("a.sc"), far("b.sc"), r"\\FILES.invalid\cad\c.sc".to_string()] {
            let id = app.run("component.create", json!({})).unwrap()["component"].as_u64().unwrap();
            app.session.doc_mut().links.insert(id, DesignLink { path, ..Default::default() });
        }
        let began = std::time::Instant::now();
        update_links(&mut app);
        while app.network_look.running.is_some() {
            assert!(began.elapsed() < std::time::Duration::from_secs(60), "the look for servers went on");
            take_look(&mut app);
        }
        let asked = NetworkPrompt { hosts: vec!["files.invalid".into()], then: Then::UpdateLinks(None), design: app.session.uid, scope: None };
        assert_eq!(app.network_prompt, Some(asked));
        assert!(app.file_load.idle(), "nothing is read while it asks");
        let paths: Vec<String> = app.session.doc.links.values().map(|l| l.path.clone()).collect();
        let own = far("host.sc");
        assert!(blocked_hosts(paths.iter().map(String::as_str), Some(&own)).is_empty(), "the design's own place");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
