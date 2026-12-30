//! "Update linked designs?": with Ask before updating them on (Preferences › Design,
//! `ask_changed_links`), an assembly that opens, or whose tab comes back, asks before it reads
//! again the linked designs whose files changed (#19299). Each has a tick: Update reads the
//! ticked ones, and the others keep the version the assembly holds. Not now reads none. What
//! was not read is asked about again the next time the tab comes back, and Update Links reads it
//! at any time.
//!
//! A design opened through the control channel or by the assistant asks nothing and reads
//! nothing: `component.links` says which links changed.

use crate::SolveApp;
use crate::ui_kit;

/// The question waiting for its answer.
#[derive(Clone, Debug, PartialEq)]
pub struct ChangedLinksPrompt {
    /// The design it is about ([`solidcraft_engine::Session::uid`]).
    pub session: u64,
    /// The links whose files changed, each with whether it is to be updated.
    pub links: Vec<(u64, bool)>,
}

/// Ask about the shown design's `changed` links, in place of an earlier question about it. Ticks
/// taken out of that one stay out; with nothing changed any more the question goes.
pub(crate) fn ask(app: &mut SolveApp, changed: &[u64]) {
    let session = app.session.uid;
    // Questions for designs closed unanswered go too.
    let open: Vec<u64> = crate::documents::open_sessions(app).iter().map(|s| s.uid).collect();
    app.changed_links_prompt.retain(|p| open.contains(&p.session));
    let before = app.changed_links_prompt.iter().position(|p| p.session == session).map(|at| app.changed_links_prompt.remove(at));
    if changed.is_empty() {
        return;
    }
    let left_out = |c: u64| before.as_ref().is_some_and(|p| p.links.contains(&(c, false)));
    let links = changed.iter().map(|&c| (c, !left_out(c))).collect();
    app.changed_links_prompt.push(ChangedLinksPrompt { session, links });
}

/// Act on the answer to the shown design's question: `update` reads the ticked links again.
pub fn answer(app: &mut SolveApp, update: bool) {
    let shown = app.session.uid;
    let Some(at) = app.changed_links_prompt.iter().position(|p| p.session == shown) else { return };
    let mut prompt = app.changed_links_prompt.remove(at);
    // One link deleted meanwhile would have the whole read refused.
    prompt.links.retain(|(c, _)| app.session.doc.links.contains_key(c));
    let ticked: Vec<u64> = prompt.links.iter().filter(|(_, on)| *on).map(|(c, _)| *c).collect();
    if update && !ticked.is_empty() {
        let left = crate::linked_source::read_unasked(app, ticked);
        // Too many files are waiting already: the question stays, for what was not read.
        if !left.is_empty() && !app.changed_links_prompt.iter().any(|p| p.session == shown) {
            prompt.links.retain(|(c, on)| !*on || left.contains(c));
            app.changed_links_prompt.push(prompt);
        }
    }
}

/// The questions about the shown design's linked files, one at a time, so that Escape answers only
/// the one on screen: first the folders to load them from, then the files that changed.
pub(crate) fn show_next(app: &mut SolveApp, ctx: &egui::Context) {
    if app.link_folders_prompt.iter().any(|p| p.session == app.session.uid) {
        crate::link_folders_prompt::show(app, ctx);
    } else {
        show(app, ctx);
    }
}

/// What the list calls a link: the file it is read from, after its component's name where that
/// is another one.
fn label(app: &SolveApp, component: u64) -> String {
    let doc = &app.session.doc;
    let name = doc.components.iter().find(|c| c.id == component).map(|c| c.name.clone()).unwrap_or_default();
    let file = doc.links.get(&component).map(|l| l.path.rsplit(['/', '\\']).next().unwrap_or_default().to_string()).unwrap_or_default();
    let stem = file.rsplit_once('.').map_or(file.as_str(), |(stem, _)| stem);
    if name.is_empty() || name == stem { file } else { format!("{name} ({file})") }
}

/// The question, when one is waiting for the design shown (one for a design in another tab waits
/// for its tab to come back).
fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let shown = app.session.uid;
    // A link deleted, or no longer linked, while the question waited is not listed any more.
    let doc = app.session.doc.clone();
    app.changed_links_prompt.iter_mut().filter(|p| p.session == shown).for_each(|p| p.links.retain(|(c, _)| doc.links.contains_key(c)));
    app.changed_links_prompt.retain(|p| p.session != shown || !p.links.is_empty());
    let Some(prompt) = app.changed_links_prompt.iter().find(|p| p.session == shown) else { return };
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    let mut rows: Vec<(String, bool)> = prompt.links.iter().map(|(c, on)| (label(app, *c), *on)).collect();
    let any = rows.iter().any(|(_, on)| *on);
    let t = solidcraft_theme::Tokens::get();
    // The list scrolls, so that the buttons stay on screen however many links there are.
    let most = ctx.content_rect().height() * 0.4;
    let mut confirm = ui_kit::Confirm::new(egui::Id::unique("sc_changed_links_prompt"), "help", tr!("changed_links.title"))
        .actions(tr!("changed_links.update"), tr!("linked_files.other_folders_not_now"), None)
        .selected(ui_kit::Action::Ok);
    confirm.window = confirm.window.cards(1.5);
    let (closed, action) = confirm.show(ctx, any, |ui| {
        ui_kit::text(ui, tr!("changed_links.detail"), ui_kit::Text::Report("changed_links_prompt", false));
        ui.add_space(t.space_8);
        egui::ScrollArea::vertical().id_salt("changed_links").auto_shrink([false, true]).max_height(most).show(ui, |ui| {
            for (i, (name, on)) in rows.iter_mut().enumerate() {
                let response = ui.push_id(i, |ui| ui_kit::checkbox(ui, name, on)).inner;
                crate::scenario::publish_target(&format!("dialog:changed_link:{i}"), response.rect);
            }
        });
    });
    if let Some(prompt) = app.changed_links_prompt.iter_mut().find(|p| p.session == shown) {
        for ((_, on), (_, ticked)) in prompt.links.iter_mut().zip(rows) {
            *on = ticked;
        }
    }
    let mut chosen = match action {
        ui_kit::Action::Ok => Some(true),
        ui_kit::Action::Cancel => Some(false),
        _ if closed => Some(false),
        _ => None,
    };
    if ctx.input(|x| x.key_pressed(egui::Key::Escape)) {
        chosen = Some(false);
        app.esc_handled = true;
    }
    if let Some(update) = chosen {
        answer(app, update);
    }
}
