//! Assistant content for the shared panel and the standalone desktop window.

use crate::ui_kit::BackingTooltipExt as _;
use crate::ui_kit::type_face::RichTextExt as _;
use crate::ui_kit::{Container, Edge, Surface};
use egui::{Align, Align2, Color32, Id, Layout, Rect, RichText, Sense, Stroke, pos2, vec2};
use solidcraft_engine::panels::Flow;

#[cfg(not(target_arch = "wasm32"))]
use super::export::export_dialog;
use super::*;
use crate::ui_kit;
use solidcraft_theme::Tokens;
use solidcraft_ui_text::format as trf;
use solidcraft_ui_text::tr;

const MIN_WIDTH: f32 = 280.0;

/// Standalone window placement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AgentPanelPrefs {
    pub popped: bool,
    pub window: Option<[f32; 4]>,
}

impl AgentPanelPrefs {
    pub fn read(p: &crate::prefs::Prefs) -> Self {
        Self { popped: p.agent_chat_popped, window: p.agent_chat_window }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn write(&self, p: &mut crate::prefs::Prefs) {
        p.agent_chat_popped = self.popped;
        p.agent_chat_window = self.window;
    }
}

/// What the person asked of the chat while the panel was drawn. The panel only records these;
/// the host runs them after the frame's panel ([`run`]).
#[derive(Clone, Debug, PartialEq)]
pub enum PanelAction {
    /// New chat, asking first when something would be lost.
    RequestNewChat,
    /// New chat, confirmed.
    NewChat,
    /// Save a snapshot of the retained conversation.
    #[cfg(not(target_arch = "wasm32"))]
    ExportConversation {
        include_tools: bool,
    },
    /// Look for installed agents again (desktop only, as discovery and agents are).
    #[cfg(not(target_arch = "wasm32"))]
    Refresh,
    #[cfg(not(target_arch = "wasm32"))]
    Connect,
    Disconnect,
    /// Talk to another agent (the current one is disconnected).
    SwitchAgent(String),
    /// Send a message; `steer` stops the agent first and sends the queue with it.
    Send {
        text: String,
        steer: bool,
    },
    /// Stop the agent and send the queued messages now.
    SendNow,
    Cancel,
    RemovePending(usize),
    /// Undo the changes of the message at this index.
    UndoChanges(usize),
    /// Toggle the model highlight for this message's changes.
    ShowModelChanges(usize),
    SetMode(String),
    SetModel(String),
    SetCustomModel(String),
    #[cfg(not(target_arch = "wasm32"))]
    SetServiceTier(agents::ServiceTier),
    SetConfigOption {
        id: String,
        value: String,
    },
    /// Choose a model (and optionally thinking effort) from the composer quick selector,
    /// switching harnesses automatically when needed.
    SelectComposerModel {
        agent_id: String,
        model_id: String,
        effort: Option<(String, String)>,
    },
    /// Toggle an Anthropic binary option (Fast mode, Ultracode) from the composer model popover.
    SetComposerConfigToggle {
        agent_id: String,
        option_id: String,
        value: String,
    },
    /// Queue background model/config probes for configured harnesses missing cached metadata.
    #[cfg(not(target_arch = "wasm32"))]
    ProbeMissingAgents,
    /// Open the picker for a pill in the message, which goes at this character of the message box
    /// (its end when not given).
    StartPick {
        at: Option<usize>,
    },
    AttachDropped(Vec<std::path::PathBuf>),
    /// Choose files to attach, one or several: for an endpoint, those the chat can send or import;
    /// for a coding agent, any type.
    ChooseAttachment,
    /// Choose folders to attach, one or several, for a coding agent: it is told where each is.
    ChooseFolder,
    /// Choose files and folders in one dialog, for a coding agent, where the host's dialog can
    /// (macOS).
    ChooseAny,
    /// Attach the clipboard's picture (desktop only, as the clipboard reader is).
    #[cfg(not(target_arch = "wasm32"))]
    PastePicture,
    /// Answer the permission request at this index with an option (none: cancel).
    AnswerPermission(usize, Option<String>),
    /// Allow (or refuse) a held request once.
    Approve(u64, bool),
    /// Allow a held request and its kind from now on.
    ApproveAlways(u64),
    /// What the agent (none: every agent without its own choice) may do without asking.
    SetPermission {
        agent: Option<String>,
        mode: agents::Mode,
    },
    /// Attach a picture pasted into the text box (desktop only).
    #[cfg(not(target_arch = "wasm32"))]
    AttachPicture(super::paste::Picture),
    /// Continue the task the agent could not finish (the provider's usage limit, or any other
    /// error): it goes again with a note that it was cut short (#16318).
    Continue,
    /// The assistant's page in Preferences.
    OpenSettings,
    /// Preferences, adding an agent.
    AddAgent,
    /// Switch back to the design tab (`index`) where a shared Assistant turn is running.
    SwitchTab(usize),
    /// Select, reveal, and frame a model entity (or switch to an open tab) linked from a reply.
    NavigateEntity(super::entity_links::EntityRef),
    /// Toggle whether Assistant-opened tabs automatically become the active tab.
    SetFollowOpenedTabs(bool),
    /// Insert a quoted excerpt from an Assistant reply into the composer.
    QuoteSelection {
        text: String,
    },
}

/// Run one thing the panel recorded.
pub fn run(app: &mut SolveApp, ctx: &egui::Context, action: PanelAction) {
    match action {
        PanelAction::RequestNewChat => request_new_chat(app),
        PanelAction::NewChat => new_chat(app),
        #[cfg(not(target_arch = "wasm32"))]
        PanelAction::ExportConversation { include_tools } => save_conversation(app, ctx, include_tools),
        #[cfg(not(target_arch = "wasm32"))]
        PanelAction::Refresh => refresh(app, ctx),
        #[cfg(not(target_arch = "wasm32"))]
        PanelAction::Connect => connect(app, ctx),
        PanelAction::Disconnect => disconnect(app),
        PanelAction::SwitchAgent(id) => {
            disconnect(app);
            app.agent_chat.agent_id = Some(id);
        }
        PanelAction::Send { text, steer } => {
            send(app, ctx, text);
            if steer {
                send_now(app, ctx);
            }
        }
        PanelAction::SendNow => send_now(app, ctx),
        PanelAction::Continue => super::continue_task(app),
        PanelAction::Cancel => cancel(app),
        PanelAction::RemovePending(n) => remove_pending(app, n),
        PanelAction::UndoChanges(n) => undo_changes(app, n),
        PanelAction::ShowModelChanges(n) => {
            super::toggle_model_changes(app, n);
            ctx.request_repaint();
        }
        PanelAction::SetMode(m) => set_mode(app, &m),
        PanelAction::SetModel(m) => set_model(app, &m),
        PanelAction::SetCustomModel(m) => {
            set_custom_model(app, &m);
        }
        #[cfg(not(target_arch = "wasm32"))]
        PanelAction::SetServiceTier(tier) => super::set_service_tier(app, tier),
        PanelAction::SetConfigOption { id, value } => set_config_option(app, &id, &value),
        PanelAction::SelectComposerModel { agent_id, model_id, effort } => {
            let eff = effort.as_ref().map(|(id, val)| (id.as_str(), val.as_str()));
            super::select_composer_model(app, ctx, &agent_id, &model_id, eff);
        }
        PanelAction::SetComposerConfigToggle { agent_id, option_id, value } => {
            super::set_composer_config_toggle(app, &agent_id, &option_id, &value);
        }
        #[cfg(not(target_arch = "wasm32"))]
        PanelAction::ProbeMissingAgents => super::probe_missing_agents(app),
        PanelAction::StartPick { at } => start_pick(app, at),
        PanelAction::AttachDropped(paths) => attach_dropped(app, paths.into_iter()),
        PanelAction::ChooseAttachment => {
            // A coding agent reads any file itself; an endpoint gets what the chat can send or import.
            let exts = if takes_paths(app) { Vec::new() } else { attach::extensions() };
            app.pick_files(tr!("ui.agent_chat_attachable"), &exts, |app, paths| attach_dropped(app, paths.into_iter().map(std::path::PathBuf::from)))
        }
        PanelAction::ChooseFolder => app.pick_folders(|app, paths| attach_dropped(app, paths.into_iter().map(std::path::PathBuf::from))),
        PanelAction::ChooseAny => app.pick_files_or_folders(|app, paths| attach_dropped(app, paths.into_iter().map(std::path::PathBuf::from))),
        #[cfg(not(target_arch = "wasm32"))]
        PanelAction::PastePicture => {
            if let Err(e) = paste_picture(app) {
                app.agent_chat.notice(e, true);
            }
        }
        PanelAction::AnswerPermission(n, option) => answer_permission(app, n, option.as_deref()),
        PanelAction::Approve(id, allow) => approve(app, id, allow),
        PanelAction::ApproveAlways(id) => approve_always(app, id),
        PanelAction::SetPermission { agent: Some(id), mode } => {
            app.preferences.agent_permissions.insert(id, mode);
        }
        PanelAction::SetPermission { agent: None, mode } => app.preferences.ai_permissions = mode,
        #[cfg(not(target_arch = "wasm32"))]
        PanelAction::AttachPicture(p) => {
            if let Err(e) = attach_rgba(app, p.width, p.height, &p.rgba) {
                app.agent_chat.notice(e, true);
            }
        }
        PanelAction::OpenSettings => crate::prefs::open_at(app, crate::prefs::PAGE_ASSISTANT),
        PanelAction::AddAgent => super::settings::open_add(app),
        PanelAction::SwitchTab(index) => crate::documents::switch(app, index),
        PanelAction::NavigateEntity(entity) => super::entity_links::navigate(app, ctx, &entity),
        PanelAction::SetFollowOpenedTabs(follow) => app.preferences.agent_follow_opened_tabs = follow,
        PanelAction::QuoteSelection { text } => super::quote_selection(app, ctx, &text),
    }
}

/// What the pointer is on in the chat, to light its target in the model: the panel says which pill
/// or chip, the host looks up what it stands for after the draw ([`light_hovered`]). View state, not
/// something asked: it lasts the frame.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hovered {
    /// A pill in the message box, by its number.
    Pill(u32),
    /// A pill (a numbered group) in a sent (`sent`) or queued message at `at`.
    Group { sent: bool, at: usize, group: u32 },
    /// A chip of a sent or queued message: the item's place in that message's context.
    Item { sent: bool, at: usize, item: usize },
    /// A part or entity link in an assistant reply.
    Entity(super::entity_links::EntityRef),
}

/// Run what the panel recorded, in the order it was asked.
fn run_actions(app: &mut SolveApp, ctx: &egui::Context) {
    for action in std::mem::take(&mut app.agent_chat.actions) {
        run(app, ctx, action);
    }
}

/// What the panel shows of the app that hosts it, read when the panel is about to be drawn.
/// Everything the panel changes in the app goes back as a [`PanelAction`].
#[derive(Clone)]
pub struct PanelView {
    /// AI features are on: otherwise nothing of the chat is drawn.
    pub shown: bool,
    /// The app's layout (floating panels, and the frame a feature panel gets).
    /// The history bar when it is on the right: the floating panel stops above it.
    /// The open design's name, for the chat window's title.
    pub document: String,
    /// The open design's revision: a message's changes can be undone from the chat while they
    /// left this very design.
    pub revision: super::Revision,
    /// The undo history as a message's changes left it, while it still is: their Undo is offered
    /// only then, so it never takes a step made after them.
    pub undo_history: Option<super::Revision>,
    /// Whether the Hole in the review card is shown for the currently entered parameters.
    hole_review: Option<Result<bool, String>>,
    /// Whether the current view can show a feature highlight, and which card is showing one.
    model_view_visible: bool,
    model_changes: Option<usize>,
    /// Length units and decimals for the summaries of what the agent did.
    pub units: String,
    pub decimals: u8,
    /// The agents to choose from, and the one this conversation uses.
    pub agents: Vec<agents::Entry>,
    pub current: Option<agents::Entry>,
    /// The agent the permissions picker sets (the running one, else the chosen one; none: the
    /// default), and what it may do.
    pub permission_agent: Option<String>,
    pub permission: agents::Mode,
    /// How many things are selected in the model.
    pub selected: usize,
    /// A tool or dialog is open (picking context waits for it).
    pub dialog_open: bool,
    /// Changes allowed in one turn (0: no limit).
    pub turn_limit: u32,
    /// Each reply's thinking starts folded (`agent_thinking_folded`, #17072).
    pub thinking_folded: bool,
    /// Why the chosen model may not work, if it may not.
    pub model_warning: Option<String>,
    /// The chat buttons' tooltip: name and shortcut.
    /// The keys that show or hide the chat, and whether the keymap editor is taking keys.
    pub toggle_keys: Vec<String>,
    pub capturing_keys: bool,
    /// The interface reads right to left: a wide shared panel puts the conversation on the right.
    pub rtl: bool,
    /// The shared panel host is drawing and measuring this content: the agent controls scroll with
    /// the agent list, above a composer of the measured height.
    pub shared: bool,
    /// The composer's height the shared host measured last time, if it has.
    pub composer_height: Option<f32>,
    /// The host's file dialog chooses files and folders together (macOS): the + menu offers a
    /// coding agent one Choose files or folders… instead of Choose files… and Choose folders….
    pub mixed_picker: bool,
    /// In shared-session mode, when a turn is busy on another tab, that working tab's `(index, name)`.
    pub busy_other_tab: Option<(usize, String)>,
    /// Linkable entities in the active design and background tabs.
    pub(super) entity_index: Arc<super::entity_links::EntityIndex>,
    /// Switch to design tabs opened by the Assistant (`agent_follow_opened_tabs`).
    pub follow_opened_tabs: bool,
    /// Show the classic top-of-panel harness/model/config dropdown strip (`agent_legacy_header_controls`).
    pub legacy_header_controls: bool,
    /// Cross-harness models and thinking effort choices for the composer quick selector.
    pub composer_models: super::ComposerModelCatalog,
}

impl PanelView {
    /// The view of SolidCraft's state the panel draws from now.
    pub fn of(app: &mut SolveApp, ctx: &egui::Context) -> Self {
        let current = agents::current(app);
        let permission_agent =
            if app.agent_chat.state().running() { Some(app.agent_chat.running_id.clone()) } else { current.as_ref().map(|e| e.id.clone()) };
        let permission = permission_agent.as_deref().map_or(app.preferences.ai_permissions, |id| agents::mode_in_force(app, id));
        let entity_index = super::entity_links::cached_index(app);
        PanelView {
            shown: shown(app),
            document: app.session.doc.name.clone(),
            revision: super::Revision::of(&app.session.doc),
            undo_history: super::UndoMark::current(&app.agent_chat.items, &app.session.undo),
            hole_review: super::hole_review_state(app),
            model_view_visible: super::model_changes_view_visible(app),
            model_changes: super::model_changes_index(app),
            units: app.session.doc.units.clone(),
            decimals: app.preferences.length_decimals,
            agents: agents::entries(app),
            current,
            permission_agent,
            permission,
            selected: selected_count(app),
            dialog_open: app.dialog.is_some(),
            turn_limit: app.preferences.agent_chat_turn_limit,
            thinking_folded: app.preferences.agent_thinking_folded,
            model_warning: settings::model_warning(app),
            toggle_keys: crate::keymap::keys(app, "ui.assistant"),
            capturing_keys: crate::keymap::capturing(app),
            rtl: crate::i18n::panel_direction(&app.preferences.language) == solidcraft_engine::panels::Direction::Rtl,
            shared: crate::panel_runtime::shared_content_measurement(ctx),
            composer_height: crate::panel_runtime::shared_content_composer_height(ctx),
            mixed_picker: app.services.pick_files_or_folders.is_some(),
            busy_other_tab: super::busy_other_tab(app),
            entity_index,
            follow_opened_tabs: app.preferences.agent_follow_opened_tabs,
            legacy_header_controls: app.preferences.agent_legacy_header_controls,
            composer_models: super::composer_model_catalog(app),
        }
    }
}

/// What the content tells the shared panel host it is drawn in: kept while the panel draws and
/// handed to the host after ([`hand_over`]).
#[derive(Clone, Default)]
pub struct ContentReport {
    /// The composer's height this frame.
    pub composer_height: Option<f32>,
    /// The layer the content was drawn on, the top of its body and the height it needs.
    pub extent: Option<(egui::LayerId, f32, f32)>,
    /// The text fields that take the keyboard, in the order they were drawn.
    pub focus: Vec<egui::Response>,
}

/// Give the shared panel host what the content reported while it was drawn in `ui` (nothing
/// happens outside the shared host's body).
fn hand_over(app: &mut SolveApp, ui: &egui::Ui) {
    let report = std::mem::take(&mut app.agent_chat.report);
    for response in &report.focus {
        crate::panel_runtime::register_content_focus(ui.ctx(), response);
    }
    if let Some(height) = report.composer_height {
        crate::panel_runtime::report_content_composer_height(ui.ctx(), height);
    }
    if let Some((layer, top, height)) = report.extent
        && layer == ui.layer_id()
    {
        crate::panel_runtime::report_content_extent(ui, top, height, false);
    }
}

/// Consume the configured toggle before CAD shortcuts, including in the chat's own window.
/// Bare character keys remain text while a field owns the keyboard; chords still hide chat.
pub fn toggle_shortcut(app: &mut SolveApp, ctx: &egui::Context) {
    if !shown(app) || crate::keymap::capturing(app) {
        return;
    }
    let keys = crate::keymap::keys(app, "ui.assistant");
    if toggle_pressed(ctx, &keys) {
        toggle(app);
    }
}

/// Take a press of the toggle's keys out of this frame's input.
fn toggle_pressed(ctx: &egui::Context, keys: &[String]) -> bool {
    toggle_pressed_on(ctx, keys, cfg!(target_os = "windows"))
}

/// `windows`: a held AltGr is Ctrl+Alt ([`crate::keymap::with_altgr`]).
fn toggle_pressed_on(ctx: &egui::Context, keys: &[String], windows: bool) -> bool {
    let typing = ctx.egui_wants_keyboard_input();
    ctx.input_mut(|input| {
        // One per key event, in order: AltGr held on Windows is Ctrl+Alt (#23867).
        let mut chords = crate::keymap::chord_keys_on(input, windows).into_iter();
        let mut pressed = false;
        // A right Alt press taken here takes its release too: left alone, the release would read
        // as AltGr held from the frame's start in the later shortcut pass.
        let mut take_altgr_release = false;
        input.events.retain_mut(|event| {
            let egui::Event::Key { modifiers, .. } = event else { return true };
            let Some(chord) = chords.next() else { return true };
            if chord.key == egui::Key::AltRight && !chord.pressed && take_altgr_release {
                take_altgr_release = false;
                return false;
            }
            // Between a right Alt press and release taken here, the later pass can't see that
            // AltGr is held: a key there keeps the chord it has now (AltGr+T stays Ctrl+Alt+T).
            if take_altgr_release {
                *modifiers = chord.modifiers;
            }
            if chord.pressed {
                // In a text field AltGr types (AltGr+Q is `@`): judge that by egui's own modifiers.
                let raw = chord.raw;
                if typing && !raw.command && !raw.ctrl && !raw.alt {
                    return true;
                }
                if keys.contains(&crate::keymap::key_name(chord.key, chord.modifiers)) {
                    pressed |= !chord.repeat;
                    take_altgr_release |= chord.key == egui::Key::AltRight;
                    return false;
                }
            }
            true
        });
        pressed
    })
}

#[cfg(not(target_arch = "wasm32"))]
const THUMB_MAX: (f32, f32) = (150.0, 56.0);
#[cfg(not(target_arch = "wasm32"))]
const PREVIEW_MAX: (f32, f32) = (560.0, 380.0);

/// Show or hide the panel (a folded panel unfolds first).
pub fn toggle(app: &mut SolveApp) {
    toggle_or_reveal(app, false);
}

/// Show the panel: open, unfolded and the active one in its section. Does nothing when it shows.
pub fn reveal(app: &mut SolveApp) {
    toggle_or_reveal(app, true);
}

/// [`toggle`], or with `only_show` [`reveal`]: what the button does, but never hiding the panel.
fn toggle_or_reveal(app: &mut SolveApp, only_show: bool) {
    use solidcraft_engine::panels::{LayoutAction, Mutation};

    let shared = app.panel_runtime().filter(|_| !app.preferences.agent_chat_popped).and_then(|runtime| {
        let layout = runtime.layout().layout();
        let panel = layout.instances.iter().find(|panel| panel.kind.0 == "solidcraft.assistant")?;
        let section = layout.containing(&panel.id).ok();
        let reveal = !app.agent_chat.open || !panel.requested_open || section.is_some_and(|section| section.collapsed || section.active != panel.id);
        let mutations = if reveal {
            let section = section.map_or_else(|| panel.memory.section.clone(), |section| section.id.clone());
            let mut mutations = Vec::new();
            if !panel.requested_open {
                mutations.push(Mutation::Open { kind: panel.kind.clone(), instance: panel.id.clone(), destination: None });
            }
            mutations.push(Mutation::Collapse { section, collapsed: false });
            mutations.push(Mutation::Activate { instance: panel.id.clone() });
            mutations
        } else {
            vec![Mutation::Close { instance: panel.id.clone() }]
        };
        Some((reveal, LayoutAction::Apply { expected_revision: None, mutations }))
    });
    if let Some((reveal, action)) = shared {
        if only_show && !reveal {
            return;
        }
        let was_open = app.agent_chat.open;
        if reveal {
            app.agent_chat.open = true;
        }
        if let Err(reason) = app.dispatch_panel_layout(action) {
            app.agent_chat.open = was_open;
            let _ = crate::panel_runtime::refresh_production(app);
            app.set_status(solidcraft_engine::panels::commands::error_text(reason), true);
        }
        return;
    }
    app.agent_chat.open = only_show || !app.agent_chat.open;
}

/// The tooltip of the chat's buttons: its name and shortcut.
pub fn tip(app: &SolveApp) -> String {
    match crate::keymap::display_for(app, "ui.assistant") {
        Some(key) => format!("{} ({key})", tr!("ui.agent_chat")),
        None => tr!("ui.agent_chat").to_string(),
    }
}

/// Selectable transcript labels do not take egui keyboard focus. Keep their keys out of
/// CAD until a pointer press outside the chat, not merely a move of the pointer. Use the
/// panel in this window, never label selections belonging to another native viewport.
/// Called before layout so even a click and a shortcut in the same frame are routed here.
pub(crate) fn owns_keyboard_input(app: &mut SolveApp, ctx: &egui::Context) -> bool {
    let visible =
        shown(app) && app.agent_chat.open && (app.preferences.agent_chat_popped || shared_section(app).is_some_and(|section| !section.collapsed));
    let rect = app.agent_chat.panel_rect.filter(|_| visible);
    let Some(rect) = rect else {
        app.agent_chat.keyboard_owned = false;
        return false;
    };
    ctx.input(|input| {
        for event in &input.events {
            if let egui::Event::PointerButton { pos, pressed: true, .. } = event {
                app.agent_chat.keyboard_owned = rect.contains(*pos);
            }
        }
    });
    app.agent_chat.keyboard_owned
}

fn update_hover(
    app: &mut SolveApp,
    ctx: &egui::Context,
    before_links: &super::entity_links::LinkViewportHover,
    before_chips: &[solidcraft_engine::Sel],
) {
    light_hovered(app);
    if before_links != &app.agent_chat.link_hover || before_chips != app.agent_chat.hover.as_slice() {
        ctx.request_repaint();
    }
}

/// Draw the Assistant's standalone desktop window.
pub fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    poll(app, &ctx);
    let visible = shown(app) && app.agent_chat.open && app.preferences.agent_chat_popped;
    let before_links = app.agent_chat.link_hover.clone();
    let before_chips = app.agent_chat.hover.clone();
    app.agent_chat.drop_rect = None;
    app.agent_chat.hovered = None;
    app.agent_chat.hover.clear();
    if !shown(app) || !app.agent_chat.open || !super::model_changes_view_visible(app) {
        app.agent_chat.clear_model_changes();
    }
    if !visible {
        app.agent_chat.panel_rect = None;
        app.agent_chat.window_placed = false;
        if super::entity_links::expire_hover(app) {
            ctx.request_repaint();
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    if visible {
        new_chat_shortcut(&mut app.agent_chat, &ctx);
        if app.agent_chat.detection.is_none() && app.agent_chat.detecting.is_none() {
            refresh(app, &ctx);
        }
        refresh_gone(app);
        let view = PanelView::of(app, &ctx);
        let mut prefs = AgentPanelPrefs::read(&app.preferences);
        window(&mut app.agent_chat, &view, &ctx, &mut prefs, &mut app.blur);
        prefs.write(&mut app.preferences);
        hand_over(app, ui);
        update_hover(app, &ctx, &before_links, &before_chips);
        show_drop_hint(&app.agent_chat, &ctx);
    }
    run_actions(app, &ctx);
}

/// Prepare the shared docked presentation without polling its retained service.
/// Read the previous visible rectangle before clearing this frame's geometry.
pub(crate) fn prepare_shared(app: &mut SolveApp, ctx: &egui::Context) {
    // The pill or chip the pointer is on is found again when the content is drawn. What it lit
    // stays until then: the shared host draws the model before its panels, so the model shows
    // what the content found last frame (`finish_shared` puts it out when the content is not drawn).
    app.agent_chat.hovered = None;
    if shown(app) {
        new_chat_shortcut(&mut app.agent_chat, ctx);
        run_actions(app, ctx);
        #[cfg(not(target_arch = "wasm32"))]
        if app.agent_chat.open && app.agent_chat.detection.is_none() && app.agent_chat.detecting.is_none() {
            refresh(app, ctx);
        }
    }
    app.agent_chat.panel_rect = None;
    app.agent_chat.drop_rect = None;
    app.agent_chat.window_placed = false;
}

/// Independent viewers and drop feedback keep their existing window policy.
pub(crate) fn finish_shared(app: &mut SolveApp, ctx: &egui::Context) {
    if !super::model_changes_view_visible(app) {
        app.agent_chat.clear_model_changes();
    }
    if !shown(app) || !app.agent_chat.open {
        app.agent_chat.keyboard_owned = false;
        #[cfg(not(target_arch = "wasm32"))]
        app.agent_chat.quote_anchor.clear();
        app.agent_chat.hover.clear();
        if super::entity_links::expire_hover(app) {
            ctx.request_repaint();
        }
        app.agent_chat.model_changes_shown = None;
        return;
    }
    if app.agent_chat.panel_rect.is_none() {
        app.agent_chat.keyboard_owned = false;
        #[cfg(not(target_arch = "wasm32"))]
        app.agent_chat.quote_anchor.clear();
        // Not drawn this frame: nothing in it is under the pointer.
        app.agent_chat.hover.clear();
        if super::entity_links::expire_hover(app) {
            ctx.request_repaint();
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    if !shared_section(app).is_some_and(|section| section.location.zone() == solidcraft_engine::panels::Zone::Window) {
        gallery_window(&mut app.agent_chat, ctx);
        export_dialog(&mut app.agent_chat, ctx);
    }
    show_drop_hint(&app.agent_chat, ctx);
}

/// Existing Assistant controls and conversation, inside the shared host's body.
pub(crate) fn shared_content(app: &mut SolveApp, ui: &mut egui::Ui, flow: Flow) {
    if !shown(app) || !app.agent_chat.open {
        return;
    }
    refresh_gone(app);
    let view = PanelView::of(app, ui.ctx());
    let before_links = app.agent_chat.link_hover.clone();
    let before_chips = app.agent_chat.hover.clone();

    let prefs = AgentPanelPrefs::read(&app.preferences);
    draw_content(&mut app.agent_chat, &view, &prefs, ui, flow);
    hand_over(app, ui);
    let ctx = ui.ctx().clone();
    #[cfg(not(target_arch = "wasm32"))]
    if ctx.viewport_id() != egui::ViewportId::ROOT {
        if ui.is_enabled() {
            window_input(&mut app.agent_chat, &ctx, ui.max_rect());
            gallery_window(&mut app.agent_chat, &ctx);
        }
        app.agent_chat.panel_rect = None;
        app.agent_chat.drop_rect = None;
        app.agent_chat.hovered = None;
        super::entity_links::expire_hover(app);
        run_actions(app, &ctx);
        return;
    }
    update_hover(app, &ctx, &before_links, &before_chips);
    run_actions(app, &ctx);
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn finish_native_window(app: &mut SolveApp, ctx: &egui::Context) {
    export_dialog(&mut app.agent_chat, ctx);
    run_actions(app, ctx);
}

/// The controls and conversation alone, filling `ui` (the shared host's body, which has its own
/// header); what was asked is left in `chat.actions`, what the host measures in `chat.report`.
pub fn draw_content(chat: &mut AgentChat, view: &PanelView, prefs: &AgentPanelPrefs, ui: &mut egui::Ui, flow: Flow) {
    let rect = ui.max_rect().intersect(ui.clip_rect());
    if !view.shown || !chat.open || !rect.is_finite() || !rect.is_positive() {
        return;
    }
    chat.panel_rect = Some(rect);
    chat.drop_rect = Some(rect);
    solidcraft_ui_registry::publish_rect("agent_chat:panel", rect);
    ui_kit::scope(ui, |ui| content(chat, view, ui, flow, prefs));
}

fn shared_section(app: &SolveApp) -> Option<&solidcraft_engine::panels::Section> {
    let layout = app.panel_runtime()?.layout().layout();
    let instance = layout.instances.iter().find(|instance| instance.kind.0 == "solidcraft.assistant")?;
    let section = layout.containing(&instance.id).ok()?;
    (section.active == instance.id).then_some(section)
}

/// Keep feature editors clear of the Assistant when it occupies an outer side.
pub(crate) fn tool_space(app: &SolveApp, mut available: Rect) -> Rect {
    use solidcraft_engine::panels::{SectionLocation, Zone};

    let Some(section) = shared_section(app) else { return available };
    if !shown(app) || !app.agent_chat.open || app.preferences.agent_chat_popped || section.collapsed {
        return available;
    }
    let Some(chat) = app.agent_chat.panel_rect.filter(|r| r.is_finite() && r.is_positive()) else { return available };
    let gap = crate::ui_kit::SHELL_GAP;
    match section.location {
        SectionLocation::Dock { zone: Zone::Left } => {
            available.min.x = crate::ui_kit::within(chat.right() + gap, available.left(), available.right());
        }
        SectionLocation::Dock { zone: Zone::Right } => {
            available.max.x = crate::ui_kit::within(chat.left() - gap, available.left(), available.right());
        }
        _ => {}
    }
    available
}

/// The most chips one group shows before "+N more".
const MAX_CHIPS: usize = 6;
/// A chip's longest label (characters), and what its frame adds to the text's width.
const CHIP_CHARS: usize = 26;
const CHIP_PAD: f32 = 13.0;

/// One thing in a group's rows: its heading, a chip for an item, or the "+N more" note.
#[cfg(not(target_arch = "wasm32"))]
enum ChipPart<'a> {
    Heading(String),
    /// An item and its place among all of the context's items.
    Chip(usize, &'a context::Entry),
    More(String),
}

/// What was selected when a message was sent, grouped (elements, features, bodies) with a count
/// each and a chip per item; hovering a chip tells what is known about it and lights it in the
/// model. `gone` flags the items that have left the design (struck through); each chip is
/// published as `{handle}:chip:{place}`. The rows are filled by hand: egui wraps plain widgets,
/// not framed ones, and one row wider than the chat would widen the whole panel.
#[cfg(not(target_arch = "wasm32"))]
fn context_chips(ui: &mut egui::Ui, context: &Context, gone: &[bool], handle: &str) -> ChipEvents {
    let mut events = ChipEvents::default();
    if context.is_empty() {
        return events;
    }
    let t = Tokens::get();
    let font = egui::FontId::proportional(t.font_small);
    let (avail, gap) = (ui.available_width(), ui.spacing().item_spacing.x);
    let text_width = |ui: &egui::Ui, text: &str| ui.painter().layout_no_wrap(text.to_string(), font.clone(), t.text).size().x;
    let more = |n: usize| tr!("ui.agent_chat_ctx_more", n = &n.to_string());
    for kind in context::Kind::ALL {
        let items: Vec<(usize, &context::Entry)> = context.items.iter().enumerate().filter(|(_, i)| i.kind == kind).collect();
        if items.is_empty() {
            continue;
        }
        let mut parts = vec![ChipPart::Heading(format!("{} {}", tr_by_id(kind.heading()), items.len()))];
        parts.extend(items.iter().take(MAX_CHIPS).map(|(n, i)| ChipPart::Chip(*n, i)));
        if items.len() > MAX_CHIPS {
            parts.push(ChipPart::More(more(items.len() - MAX_CHIPS)));
        }
        let widths: Vec<f32> = parts
            .iter()
            .map(|p| match p {
                ChipPart::Heading(s) | ChipPart::More(s) => text_width(ui, s),
                ChipPart::Chip(_, i) => text_width(ui, &shorten(&i.label, CHIP_CHARS)) + CHIP_PAD,
            })
            .collect();
        let mut rows: Vec<Vec<usize>> = vec![Vec::new()];
        let mut used = 0.0_f32;
        for (n, w) in widths.iter().enumerate() {
            let fits = used + if used > 0.0 { gap } else { 0.0 } + w <= avail;
            if !fits && used > 0.0 {
                rows.push(Vec::new());
                used = 0.0;
            }
            used += if used > 0.0 { gap } else { 0.0 } + w;
            if let Some(row) = rows.last_mut() {
                row.push(n);
            }
        }
        for row in rows {
            ui.horizontal(|ui| {
                for n in row {
                    match &parts[n] {
                        ChipPart::Heading(s) | ChipPart::More(s) => {
                            ui.label(RichText::new(s).color(t.text_dim).size(t.font_small));
                        }
                        ChipPart::Chip(place, item) => {
                            let is_gone = gone.get(*place).copied().unwrap_or(false);
                            let chip = egui::Frame::NONE
                                .stroke(Stroke::new(1.0, t.text_dim.gamma_multiply(0.5)))
                                .corner_radius(8.0)
                                .inner_margin(egui::Margin::symmetric(5, 1))
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.x = 3.0;
                                    ui.horizontal(|ui| {
                                        let mut text = RichText::new(shorten(&item.label, CHIP_CHARS)).color(t.text).size(t.font_small);
                                        if is_gone {
                                            text = text.color(t.text_dim).strikethrough();
                                        }
                                        ui.add(egui::Label::new(text).wrap_mode(egui::TextWrapMode::Extend))
                                    })
                                    .inner
                                })
                                .response;
                            solidcraft_ui_registry::publish_handle(&format!("{handle}:chip:{place}"), chip.rect.center());
                            // Hovering a chip lights its target in the model.
                            if chip.hovered() {
                                events.hovered = Some(*place);
                            }
                            let tip = match (is_gone, item.detail.is_empty()) {
                                (true, true) => tr!("ui.agent_chat_ctx_gone").to_string(),
                                (true, false) => format!("{}\n{}", tr!("ui.agent_chat_ctx_gone"), item.detail),
                                (false, _) => item.detail.clone(),
                            };
                            if !tip.is_empty() {
                                chip.backing_on_hover_text(tip);
                            }
                        }
                    }
                }
            });
        }
    }
    if context.omitted > 0 {
        ui.label(RichText::new(more(context.omitted)).color(t.text_dim).size(t.font_small));
    }
    events
}

/// What happened to a row of chips this frame: the pointer is on one (its place in the context).
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct ChipEvents {
    hovered: Option<usize>,
}

/// `s` cut to `max` characters, with an ellipsis.
#[cfg(not(target_arch = "wasm32"))]
fn shorten(s: &str, max: usize) -> String {
    if s.chars().count() <= max { s.to_string() } else { format!("{}…", s.chars().take(max.saturating_sub(1)).collect::<String>()) }
}

/// The pictures of a message as small thumbnails in a row. Hovering one shows it bigger for as long
/// as the pointer stays; a click returns its place in the row, to open the viewer there.
#[cfg(not(target_arch = "wasm32"))]
fn picture_strip(ui: &mut egui::Ui, n: usize, pictures: &[Picture]) -> Option<usize> {
    let t = Tokens::get();
    let mut clicked = None;
    ui.horizontal_wrapped(|ui| {
        for (i, picture) in pictures.iter().enumerate() {
            let texture = match picture.texture(ui.ctx()) {
                Shown::Ready(texture) => texture,
                // Being decoded: a spinner the size of a thumbnail's corner, until it is in.
                Shown::Loading => {
                    ui.add(egui::Spinner::new().size(t.space_24));
                    continue;
                }
                // Not a readable picture: its name, or the plain caption.
                Shown::Failed => {
                    let caption = if picture.note.is_empty() { tr!("ui.agent_chat_view_attached").to_string() } else { picture.note.clone() };
                    ui.label(RichText::new(caption).color(t.text_dim).size(t.font_small));
                    continue;
                }
            };
            let size = fit(texture.size_vec2(), vec2(THUMB_MAX.0, THUMB_MAX.1));
            let thumb = ui.add(egui::Image::new((texture.id(), size)).corner_radius(t.radius_sm).sense(Sense::click()));
            solidcraft_ui_registry::publish_handle(&format!("agent_chat:picture:{n}:{i}"), thumb.rect.center());
            let hover_max = (ui.ctx().content_rect().size() * 0.5).min(vec2(PREVIEW_MAX.0, PREVIEW_MAX.1));
            let thumb = thumb.on_hover_cursor(egui::CursorIcon::PointingHand).backing_on_hover_ui(|ui| {
                ui.add(egui::Image::new((texture.id(), fit(texture.size_vec2(), hover_max))).corner_radius(t.radius_sm));
                if !picture.note.is_empty() {
                    ui.label(&picture.note);
                }
            });
            if thumb.clicked() {
                clicked = Some(i);
            }
        }
    });
    clicked
}

/// `size` scaled to fit in `max`, keeping its shape (never below one point).
#[cfg(not(target_arch = "wasm32"))]
fn fit(size: egui::Vec2, max: egui::Vec2) -> egui::Vec2 {
    let scale = (max.x / size.x.max(1.0)).min(max.y / size.y.max(1.0)).min(2.0);
    vec2((size.x * scale).max(1.0), (size.y * scale).max(1.0))
}

/// The viewer: a message's pictures over the app, one at a time with a counter, Previous and Next
/// (also the arrow keys), closed with the button, Esc or a click outside.
#[cfg(not(target_arch = "wasm32"))]
fn gallery_window(chat: &mut AgentChat, ctx: &egui::Context) {
    let Some(mut gallery) = chat.gallery.take() else { return };
    let count = gallery.pictures.len();
    gallery.at = gallery.at.min(count.saturating_sub(1));
    let (left, right) =
        ctx.input_mut(|i| (i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft), i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight)));
    let mut step: isize = if left { -1 } else { isize::from(right) };
    let t = Tokens::get();
    let max = ctx.content_rect().size() * vec2(0.8, 0.7);
    let modal = ui_kit::Container::new(ctx, ui_kit::Surface::Window).modal(Id::unique("sc_agent_chat_gallery")).show(ctx, |ui| {
        ui.set_max_width(max.x);
        ui.horizontal(|ui| {
            let prev = ui_kit::button(ui, tr!("ui.agent_chat_previous_picture"), ui_kit::Button::Enabled(count > 1));
            solidcraft_ui_registry::publish_handle("agent_chat:gallery_prev", prev.rect.center());
            let next = ui_kit::button(ui, tr!("ui.agent_chat_next_picture"), ui_kit::Button::Enabled(count > 1));
            solidcraft_ui_registry::publish_handle("agent_chat:gallery_next", next.rect.center());
            if prev.clicked() {
                step = -1;
            }
            if next.clicked() {
                step = 1;
            }
            ui.label(RichText::new(format!("{} / {}", gallery.at + 1, count)).color(t.text_dim));
        });
        if let Some(picture) = gallery.pictures.get(gallery.at) {
            match picture.texture(ui.ctx()) {
                Shown::Ready(texture) => {
                    let resp = ui.add(egui::Image::new((texture.id(), fit(texture.size_vec2(), max))).corner_radius(t.radius_sm));
                    solidcraft_ui_registry::publish_rect("agent_chat:gallery_picture", resp.rect);
                }
                Shown::Loading => {
                    ui.add(egui::Spinner::new().size(t.space_24));
                }
                Shown::Failed => {
                    ui.label(RichText::new(tr!("ui.agent_chat_view_attached")).color(t.text_dim));
                }
            }
            if !picture.note.is_empty() {
                ui.add(egui::Label::new(&picture.note).wrap());
            }
        }
    });
    if count > 0 && step != 0 {
        gallery.at = (gallery.at as isize + step).rem_euclid(count as isize) as usize;
    }
    if !modal.should_close() {
        chat.gallery = Some(gallery);
    }
}

/// While files are dragged over the window: if they would drop on the chat, say so over it.
fn show_drop_hint(chat: &AgentChat, ctx: &egui::Context) {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(rect) = chat.drop_rect
        && ctx.input(|i| !i.raw.hovered_files.is_empty())
        && drop_is_ours(chat, ctx)
    {
        drop_hint(ctx, rect);
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (chat, ctx);
}

/// Where dragged files will go: a tinted zone over the chat with a line of text.
#[cfg(not(target_arch = "wasm32"))]
fn drop_hint(ctx: &egui::Context, area: Rect) {
    let t = Tokens::get();
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::unique("sc_agent_chat_drop_hint")));
    let zone = area.shrink(6.0);
    painter.rect(zone, t.radius_xl, t.accent.gamma_multiply(0.16), Stroke::new(2.0, t.accent), egui::StrokeKind::Inside);
    let font = egui::FontId::proportional(Tokens::get().font_heading);
    let text = painter.layout(tr!("ui.agent_chat_drop_hint").to_string(), font, t.text, (zone.width() - 24.0).max(40.0));
    let at = zone.center() - text.size() / 2.0;
    painter.galley(at, text, t.text);
    solidcraft_ui_registry::publish_rect("agent_chat:drop_hint", zone);
}

/// New chat (when the chat has focus).
pub const NEW_CHAT_SHORTCUT: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT), egui::Key::L);

/// Clear the chat, asking first when something would be lost.
pub(crate) fn request_new_chat(app: &mut SolveApp) {
    if new_chat_needs_confirm(app) {
        app.agent_chat.confirm_new = true;
    } else {
        new_chat(app);
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl AgentChat {
    pub(crate) fn can_export_conversation(&self) -> bool {
        self.items.iter().any(|item| matches!(item, Item::User { .. } | Item::Agent { thought: false, .. }))
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn request_export(chat: &mut AgentChat) {
    if chat.can_export_conversation() {
        chat.export_tools = Some(false);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn save_conversation(app: &mut SolveApp, ctx: &egui::Context, include_tools: bool) {
    use crate::starting::{Poll, Worker};

    if app.file_picker_busy() || !app.agent_chat.can_export_conversation() {
        return;
    }
    // Capture before the picker opens so new reply text cannot change this export.
    let markdown = super::export::markdown_snapshot(&app.agent_chat.items, include_tools);
    let wake = ctx.clone();
    app.pick_save("assistant-conversation.md", &["md"], move |app, path| {
        let Some(path) = path else { return };
        let worker = Worker::spawn("assistant-export", wake, move || {
            solidcraft_engine::io::write_atomic(std::path::Path::new(&path), markdown.as_bytes(), false)
        });
        let worker = match worker {
            Ok(worker) => worker,
            Err(error) => return report_conversation_save(app, Err(error)),
        };
        let result = std::future::poll_fn(move |_| match worker.poll() {
            Poll::Running => std::task::Poll::Pending,
            Poll::Done(result) => std::task::Poll::Ready(result),
            Poll::Failed => std::task::Poll::Ready(Err(std::io::Error::other("the export ended without a result"))),
        });
        app.begin_file_task(result, report_conversation_save);
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn report_conversation_save(app: &mut SolveApp, result: std::io::Result<()>) {
    match result {
        Ok(()) => app.set_status(tr!("ui.agent_chat_export_saved"), false),
        Err(error) => app.set_status(tr!("ui.agent_chat_export_failed", error = &error.to_string()), true),
    }
}

fn new_chat_shortcut(chat: &mut AgentChat, ctx: &egui::Context) {
    let in_chat = ctx.memory(|m| m.has_focus(Id::unique("sc_agent_chat_input")))
        || ctx.pointer_hover_pos().is_some_and(|p| chat.panel_rect.is_some_and(|r| r.contains(p)));
    if chat.open && in_chat && ctx.input_mut(|i| i.consume_shortcut(&NEW_CHAT_SHORTCUT)) {
        chat.actions.push(PanelAction::RequestNewChat);
    }
}

/// A saved window place (`[x, y, width, height]`) that can be used: finite, a usable size, and
/// not absurdly far away. `x` and `y` may be negative: a screen left of or above the main one.
pub fn window_place(saved: Option<[f32; 4]>) -> Option<([f32; 2], [f32; 2])> {
    let [x, y, w, h] = saved?;
    let usable = [x, y, w, h].iter().all(|v| v.is_finite())
        && (MIN_WIDTH..=10_000.0).contains(&w)
        && (200.0..=10_000.0).contains(&h)
        && x.abs() <= 100_000.0
        && y.abs() <= 100_000.0;
    usable.then_some(([x, y], [w, h]))
}

/// The chat window's settings. The saved place and size go only to a window that is opening:
/// egui turns a changed place into a move, and the system rounds what it is given, so giving it
/// every frame made the window chase its own rounding (it shook a pixel up and down).
pub fn window_builder(document: &str, placed: bool, prefs: &AgentPanelPrefs, owner: egui::ViewportId) -> egui::ViewportBuilder {
    let title = format!("{document} — {}", tr!("ui.agent_chat"));
    let builder =
        crate::window_chrome::popout_viewport(egui::ViewportBuilder::default(), owner).with_title(title).with_min_inner_size([MIN_WIDTH, 320.0]);
    if placed {
        return builder;
    }
    match window_place(prefs.window) {
        Some((pos, size)) => builder.with_position(pos).with_inner_size(size),
        None => builder.with_inner_size([380.0, 720.0]),
    }
}

/// The chat in its own window, named after the design: a native window on the desktop, which can
/// go to another screen, or a window floating inside the app where the system can't open one.
/// The system's close button closes the chat (it opens there again); Dock puts it back.
#[cfg(not(target_arch = "wasm32"))]
fn window(chat: &mut AgentChat, view: &PanelView, ctx: &egui::Context, prefs: &mut AgentPanelPrefs, blur: &mut crate::blur::State) {
    let builder = window_builder(&view.document, chat.window_placed, prefs, ctx.viewport_id());
    chat.window_placed = true;
    // The side panel isn't drawn: its place no longer counts as "in the chat".
    chat.panel_rect = None;
    ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("sc_agent_chat_window"), builder, |ui, class| {
        // A window drawn inside the main one shares its frame; a native one begins its own.
        let _blur = (class != egui::ViewportClass::EmbeddedWindow).then(|| blur.begin(ui.ctx()));
        // Root/embedded inputs are handled by SolveApp::logic. A native chat window owns
        // its input and must see the toggle before its text editor can consume the chord.
        // The window holds the panel, not the shared host, so the toggle works on the panel's
        // own state (the copy being drawn from).
        if class != egui::ViewportClass::EmbeddedWindow && view.shown && !view.capturing_keys && toggle_pressed(ui.ctx(), &view.toggle_keys) {
            chat.open = !chat.open;
        }
        let t = Tokens::get();
        let frame = Container::new(ui.ctx(), Surface::Panel).edge_frame(t.dialog_body);
        let panel = Container::new(ui.ctx(), Surface::Viewport).central();
        let r = Container::show_central(ui, panel, frame, |ui| ui_kit::scope(ui, |ui| body(chat, view, ui, prefs)));
        // The picture viewer opens over this window, where the click was, not over the main one.
        gallery_window(chat, ui.ctx());
        if class == egui::ViewportClass::EmbeddedWindow {
            // Floating inside the app: its handles are the main window's, as the panel's are. The
            // app's own drop handling sees the drops, so the window counts as the chat's place
            // (the hint is drawn by the caller).
            solidcraft_ui_registry::publish_rect("agent_chat:window", r.response.rect);
            chat.panel_rect = Some(r.response.rect);
            chat.drop_rect = Some(r.response.rect);
            return;
        }
        let ctx = ui.ctx().clone();
        window_input(chat, &ctx, r.response.rect);
        let (outer, inner, close) = ctx.input(|i| (i.viewport().outer_rect, i.viewport().inner_rect, i.viewport().close_requested()));
        if let (Some(o), Some(n)) = (outer, inner) {
            prefs.window = Some([o.min.x, o.min.y, n.width(), n.height()]);
        }
        if close {
            chat.open = false;
        }
    });
}

/// A detached Assistant owns its file drops and keyboard input in that viewport.
#[cfg(not(target_arch = "wasm32"))]
fn window_input(chat: &mut AgentChat, ctx: &egui::Context, area: Rect) {
    let dropped = ctx.input_mut(|input| std::mem::take(&mut input.raw.dropped_files));
    if !dropped.is_empty() {
        chat.actions.push(PanelAction::AttachDropped(dropped.iter().map(|file| file.path().to_path_buf()).collect()));
    }
    if ctx.input(|input| !input.raw.hovered_files.is_empty()) {
        drop_hint(ctx, area);
    }
    if ctx.input_mut(|input| input.consume_shortcut(&NEW_CHAT_SHORTCUT)) {
        chat.actions.push(PanelAction::RequestNewChat);
    }
}

/// Whether the chat's own window should become active because the pointer is over its text box:
/// only when it is in a window of its own that isn't active and the app's main window is (never
/// taking the focus from another app).
pub fn take_focus_for_text(popped: bool, over_text: bool, chat_active: Option<bool>, main_active: Option<bool>) -> bool {
    popped && over_text && chat_active == Some(false) && main_active == Some(true)
}

/// A small drawn button for the standalone window.
#[cfg(not(target_arch = "wasm32"))]
fn glyph_button(ui: &mut egui::Ui, kind: &str, tip: &str) -> egui::Response {
    let t = Tokens::get();
    let (r, resp) = ui.allocate_exact_size(vec2(t.form_close_size, t.form_close_size), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, t.radius_sm, t.hover);
    }
    let c = r.center();
    let s = Stroke::new(1.4, t.text);
    let p = ui.painter();
    match kind {
        "close" => {
            p.line_segment([c + vec2(-4.5, -4.5), c + vec2(4.5, 4.5)], s);
            p.line_segment([c + vec2(-4.5, 4.5), c + vec2(4.5, -4.5)], s);
        }
        // A window with its right side filled: the panel docked.
        "dock" => {
            p.rect_stroke(Rect::from_center_size(c, vec2(11.0, 10.0)), 1.0, s, egui::StrokeKind::Middle);
            p.rect_filled(Rect::from_min_max(c + vec2(1.5, -5.0), c + vec2(5.5, 5.0)), 0.0, t.text);
        }
        "newchat" => {
            // A speech bubble with a plus.
            ui.painter().rect_stroke(Rect::from_center_size(c, vec2(14.0, 11.0)), 2.5, s, egui::StrokeKind::Inside);
            ui.painter().line_segment([c + vec2(-2.5, 0.0), c + vec2(2.5, 0.0)], Stroke::new(1.2, t.text));
            ui.painter().line_segment([c + vec2(0.0, -2.5), c + vec2(0.0, 2.5)], Stroke::new(1.2, t.text));
        }
        _ => {}
    }
    solidcraft_ui_registry::publish_rect(&format!("agent_chat:{kind}"), r);
    solidcraft_ui_registry::publish_handle(&format!("agent_chat:{kind}"), r.center());
    resp.backing_on_hover_text(tip)
}

/// The standalone Assistant window title and actions.
#[cfg(not(target_arch = "wasm32"))]
fn header(chat: &mut AgentChat, view: &PanelView, ui: &mut egui::Ui, prefs: &mut AgentPanelPrefs) {
    let t = Tokens::get();
    let state = chat.state();
    ui_kit::assistant_header(ui, |ui| {
        ui.horizontal(|ui| {
            ui.allocate_exact_size(vec2(0.0, t.space_16 + t.space_2), Sense::hover());
            ui.label(RichText::new(tr!("ui.assistant")).semibold().color(t.text).size(t.font_heading));
            let waiting = chat.waiting();
            // Ready without SolidCraft's tools can't reach the design: say so, and how to fix it (#12283).
            let without_design = waiting == 0 && chat.without_design();
            let s = if waiting > 0 {
                tr!("ui.agent_chat_waiting").to_string()
            } else if without_design {
                tr!("ui.agent_chat_state_no_design").to_string()
            } else {
                state.label().to_string()
            };
            if ui.available_width() > t.space_24 * 9.0 {
                let badge = ui_kit::assistant_badge(
                    ui,
                    &s,
                    if waiting > 0 || without_design {
                        ui_kit::AssistantTone::Warning
                    } else {
                        match state {
                            State::Ready => ui_kit::AssistantTone::Success,
                            State::Busy => ui_kit::AssistantTone::Working,
                            State::NeedsAuth => ui_kit::AssistantTone::Warning,
                            State::Exited | State::Failed => ui_kit::AssistantTone::Error,
                            _ => ui_kit::AssistantTone::Neutral,
                        }
                    },
                );
                if without_design {
                    badge.backing_on_hover_text(chat.no_design_hint());
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if glyph_button(ui, "close", tr!("ui.agent_chat_close")).clicked() {
                    chat.open = false;
                }
                if glyph_button(
                    ui,
                    "newchat",
                    &format!("{} ({})", tr!("ui.agent_chat_new"), if cfg!(target_os = "macos") { "Cmd+Shift+L" } else { "Ctrl+Shift+L" }),
                )
                .clicked()
                {
                    chat.actions.push(PanelAction::RequestNewChat);
                }
                if glyph_button(ui, "dock", tr!("ui.agent_chat_dock")).clicked() {
                    prefs.popped = false;
                }
                let (rect, _) = ui.allocate_exact_size(vec2(t.form_close_size, t.form_close_size), Sense::hover());
                let enabled = chat.can_export_conversation();
                let button = ui.add_enabled_ui(enabled, |ui| ui_kit::icon_button_at(ui, rect, "export", tr!("ui.agent_chat_export"))).inner;
                solidcraft_ui_registry::publish_target("agent_chat:export-chat", button.rect);
                if button.clicked() {
                    request_export(chat);
                } else if !enabled {
                    button.backing_on_disabled_hover_text(tr!("ui.agent_chat_export_empty"));
                }
                let (rect, _) = ui.allocate_exact_size(vec2(t.form_close_size, t.form_close_size), Sense::hover());
                if view.follow_opened_tabs {
                    ui.painter().rect_filled(rect.shrink(t.space_2), t.radius_sm, t.selected_bg);
                }
                let tip = if view.follow_opened_tabs { tr!("ui.agent_follow_opened_tabs_tip") } else { tr!("ui.agent_follow_opened_tabs_off_tip") };
                let follow = ui_kit::icon_button_at(ui, rect, "eye", tip);
                solidcraft_ui_registry::publish_target("agent_chat:follow-opened-tabs", follow.rect);
                solidcraft_ui_registry::publish_handle("agent_chat:follow-opened-tabs", follow.rect.center());
                if follow.clicked() {
                    chat.actions.push(PanelAction::SetFollowOpenedTabs(!view.follow_opened_tabs));
                }
            });
        });
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn body(chat: &mut AgentChat, view: &PanelView, ui: &mut egui::Ui, prefs: &mut AgentPanelPrefs) {
    header(chat, view, ui, prefs);
    content(chat, view, ui, Flow::Tall, prefs);
    export_dialog(chat, ui.ctx());
}

fn content(chat: &mut AgentChat, view: &PanelView, ui: &mut egui::Ui, flow: Flow, prefs: &AgentPanelPrefs) {
    #[cfg(target_arch = "wasm32")]
    let _ = (chat, view, flow, prefs);
    #[cfg(not(target_arch = "wasm32"))]
    if !view.shared {
        if view.legacy_header_controls {
            ui_kit::assistant_controls(ui, |ui| switcher(chat, view, ui));
        } else if has_top_status_controls(chat, view) {
            ui_kit::assistant_controls(ui, |ui| top_status_controls(chat, view, ui));
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        ui.label(tr!("ui.agent_chat_desktop_only"));
    }
    #[cfg(not(target_arch = "wasm32"))]
    desktop_body(chat, view, ui, flow, prefs);
}

#[cfg(not(target_arch = "wasm32"))]
fn desktop_body(chat: &mut AgentChat, view: &PanelView, ui: &mut egui::Ui, flow: Flow, prefs: &AgentPanelPrefs) {
    let top = ui.cursor().top();
    let shared = view.shared;

    let state = chat.state();
    let bounds = ui.available_rect_before_wrap();
    let gap = Tokens::get().space_8;
    // Compact wide cards keep the existing stack until both regions fit.
    let wide = shared && flow == Flow::Wide && bounds.width() >= MIN_WIDTH * 2.0 + gap;
    let (interaction_bounds, transcript_bounds) = if wide {
        let width = (bounds.width() - gap) / 2.0;
        let left = Rect::from_min_size(bounds.min, vec2(width, bounds.height()));
        let right = Rect::from_min_max(pos2(bounds.right() - width, bounds.top()), bounds.max);
        if view.rtl { (left, Some(right)) } else { (right, Some(left)) }
    } else {
        (bounds, None)
    };
    let root = ui.scope_id();
    // Orientation changes rectangles, never the retained region identities.
    let mut interaction = shared.then(|| {
        let mut child = ui.new_child(egui::UiBuilder::new().scope_id(root.with("assistant-interaction")).max_rect(interaction_bounds));
        child.set_clip_rect(ui.clip_rect().intersect(interaction_bounds));
        child
    });
    let (top_height, outcome, remaining) = {
        let column = interaction.as_mut().unwrap_or(&mut *ui);
        // Side by side, the conversation has a column of its own and needs no room from above.
        let card = if wide { None } else { waiting_card_height(column.ctx()) };
        let top_height = top_controls(chat, view, column, state, shared, card);
        let outcome = composer(chat, view, column, state, prefs);
        (top_height, outcome, column.available_rect_before_wrap())
    };
    let mut transcript = shared.then(|| {
        let bounds = transcript_bounds.unwrap_or(remaining);
        let mut child = ui.new_child(egui::UiBuilder::new().scope_id(root.with("assistant-transcript")).max_rect(bounds));
        child.set_clip_rect(ui.clip_rect().intersect(bounds));
        child
    });
    let transcript_height = transcript_body(chat, view, transcript.as_mut().unwrap_or(&mut *ui));
    let interaction_height = top_height + outcome.height;
    let height = if wide { interaction_height.max(transcript_height) } else { interaction_height + transcript_height };
    chat.report.extent = Some((ui.layer_id(), top, height));
    finish_composer(chat, outcome);
}

#[cfg(not(target_arch = "wasm32"))]
fn new_chat_confirmation(chat: &mut AgentChat, ui: &mut egui::Ui) {
    if chat.confirm_new {
        ui_kit::scope(ui, |ui| {
            inset(ui, |ui| {
                ui.set_width(ui.available_width());
                ui_kit::text(ui, tr!("ui.agent_chat_new_confirm"), ui_kit::Text::Report("new_chat", false));
                ui.horizontal(|ui| {
                    let yes = ui_kit::button(ui, tr!("ui.agent_chat_new"), ui_kit::Button::Normal);
                    solidcraft_ui_registry::publish_target("agent_chat:new_confirm", yes.rect);
                    if yes.clicked() {
                        chat.actions.push(PanelAction::NewChat);
                    }
                    if ui_kit::button(ui, tr!("ui.agent_chat_cancel"), ui_kit::Button::Normal).clicked() {
                        chat.confirm_new = false;
                    }
                });
            });
        });
    }
}

/// Where the conversation keeps the height of its waiting Allow / Deny cards between frames.
#[cfg(not(target_arch = "wasm32"))]
fn waiting_card_id() -> Id {
    Id::unique("sc_agent_chat_waiting_card")
}

/// The height from the first card that waits for an answer to the end of the conversation, as
/// last drawn; `None` when no card waits.
#[cfg(not(target_arch = "wasm32"))]
fn waiting_card_height(ctx: &egui::Context) -> Option<f32> {
    ctx.data(|d| d.get_temp::<f32>(waiting_card_id())).filter(|h| h.is_finite() && *h > 0.0)
}

#[cfg(not(target_arch = "wasm32"))]
fn set_waiting_card_height(ctx: &egui::Context, height: Option<f32>) {
    ctx.data_mut(|d| {
        if let Some(h) = height {
            d.insert_temp(waiting_card_id(), h);
        } else {
            d.remove::<f32>(waiting_card_id());
        }
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn top_controls(chat: &mut AgentChat, view: &PanelView, ui: &mut egui::Ui, state: State, shared: bool, card: Option<f32>) -> f32 {
    let top = ui.cursor().top();
    let reveal_confirmation = shared && {
        let id = ui.scope_id().with("assistant-confirm-visible");
        let visible = chat.confirm_new;
        ui.data_mut(|data| {
            let previous = data.get_temp::<bool>(id).unwrap_or(false);
            data.insert_temp(id, visible);
            visible && !previous
        })
    };
    if !shared {
        new_chat_confirmation(chat, ui);
    }
    // Shared top controls must yield scroll space to the pinned composer, including
    // when discovery lists several agents or a long message grows the editor. The
    // sign-in box scrolls in the same place in either layout (#15087), and may use
    // everything above the composer: there is no conversation to show until it is done.
    let needs_auth = state == State::NeedsAuth;
    let t = Tokens::get();
    let composer = view.composer_height.unwrap_or(48.0 + t.control_height * 4.0 + t.space_8 * 2.0 + t.space_6 * 3.0);
    let picker_max =
        if shared || needs_auth { (ui.available_height() - composer - ui.spacing().item_spacing.y).max(0.0) } else { ui.available_height() / 3.0 };
    // A card that waits for Allow or Deny is the last item of the conversation: the area above
    // gives up height first, so the conversation keeps the card in view above the composer (#21643).
    let picker_max = match card {
        Some(card) => {
            let keep = card + 2.0 * t.space_12 + ui.spacing().item_spacing.y * 2.0 + 1.0;
            picker_max.min((ui.available_height() - composer - keep).max(0.0))
        }
        None => picker_max,
    };
    let provider_scroll = egui::ScrollArea::vertical()
        .id_salt("sc_agent_chat_picker_scroll")
        .min_scrolled_height(0.0)
        .max_height(picker_max)
        .auto_shrink([false, true]);
    let provider_scroll = if reveal_confirmation { provider_scroll.vertical_scroll_offset(0.0) } else { provider_scroll };
    let picker = provider_scroll.show(ui, |ui| {
        solidcraft_ui_registry::publish_rect("agent_chat:providers", ui.clip_rect());
        if shared {
            new_chat_confirmation(chat, ui);
            if view.legacy_header_controls {
                ui_kit::assistant_controls(ui, |ui| switcher(chat, view, ui));
            } else if has_top_status_controls(chat, view) {
                ui_kit::assistant_controls(ui, |ui| top_status_controls(chat, view, ui));
            }
        }
        picker(chat, view, ui);
        if needs_auth {
            inset(ui, |ui| auth_box(chat, ui));
        }
    });
    ui.cursor().top() - top - picker.inner_rect.height().min(picker.content_size.y) + picker.content_size.y
}

#[cfg(not(target_arch = "wasm32"))]
struct ComposerOutcome {
    height: f32,
    send_clicked: bool,
    stop_clicked: bool,
    enter: bool,
    steer: bool,
    esc: bool,
    no_agent: bool,
    locked: bool,
}

#[cfg(not(target_arch = "wasm32"))]
fn composer(chat: &mut AgentChat, view: &PanelView, ui: &mut egui::Ui, state: State, prefs: &AgentPanelPrefs) -> ComposerOutcome {
    // The input sits at the bottom of the panel and grows upwards: a long message makes its box
    // taller up to `edit_max`, then it scrolls, and the conversation takes what is left above. It
    // is a panel of its own at the bottom, as high as its content this frame, so the buttons under
    // the box are always in view.
    let edit_max = (ui.available_height() * 0.4).clamp(48.0, 160.0);
    let busy = state == State::Busy;
    let busy_other = view.busy_other_tab.as_ref();
    let input_enabled = busy_other.is_none();
    // An empty agent list cannot take a message. Keep typing available while setup opens, but
    // refuse Send and Enter until an agent is found (#18763).
    let no_agent = view.agents.is_empty() && chat.detecting.is_none() && !state.running();
    // A short shared panel has room for its message and footer only if setup lives in the
    // existing action row, instead of adding a whole line above it (#18763).
    let compact_setup = no_agent && ui.available_height() < 400.0;
    // Enter sends (queues while the agent works); Ctrl/Cmd+Enter sends now; Esc stops. They are
    // read before the field sees them so no newline is typed.
    let model_popup_open = composer_model_popup_open(ui.ctx());
    let focused = ui.memory(|m| m.has_focus(input_id()));
    let (steer, esc) = if focused {
        ui.input_mut(|i| {
            (
                input_enabled && i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter),
                !model_popup_open && busy && i.consume_key(egui::Modifiers::NONE, egui::Key::Escape),
            )
        })
    } else {
        (false, false)
    };
    let (mut send_clicked, mut stop_clicked, mut enter, mut pick_clicked) = (false, false, false, false);
    let frame = Container::new(ui.ctx(), Surface::Viewport).edge_frame(egui::Color32::TRANSPARENT);
    let composer = Container::new(ui.ctx(), Surface::Viewport).edge("sc_agent_chat_composer", Edge::Bottom);
    let composer = composer.resizable(false).show_separator_line(false).frame(frame).show(ui, |ui| {
        let footer = ui_kit::assistant_composer_footer(ui, |ui| {
            if let Some((tab_index, tab_name)) = busy_other {
                let banner = ui_kit::assistant_banner(ui, ui_kit::AssistantTone::Working, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(tr!("ui.agent_chat_working_other_tab", tab = tab_name))
                                .color(Tokens::get().text)
                                .size(Tokens::get().font_small),
                        );
                        let jump = ui_kit::button(ui, tr!("ui.agent_chat_switch_to_tab"), ui_kit::Button::Small);
                        solidcraft_ui_registry::publish_handle("agent_chat:switch_to_tab", jump.rect.center());
                        if jump.clicked() {
                            chat.actions.push(PanelAction::SwitchTab(*tab_index));
                        }
                    });
                });
                solidcraft_ui_registry::publish_rect("agent_chat:other_tab_banner", banner.response.rect);
            }
            let boxed = ui_kit::assistant_composer(ui, focused && input_enabled, |ui| {
                // The files for the next message (#1744), as chips of their own. Only create the
                // child scope when files are attached so an empty scope does not add phantom top spacing.
                if chat.files() > 0 {
                    ui.add_enabled_ui(input_enabled, |ui| attachment_chips(chat, ui));
                } else {
                    chat.thumbs.clear();
                }
                // Ctrl/Cmd+V: files and pictures on the clipboard attach; text goes to the box below.
                #[cfg(not(target_arch = "wasm32"))]
                if input_enabled
                    && focused
                    && let Some(action) = super::paste::handle(chat, ui)
                {
                    chat.actions.push(action);
                }
                // A message waits for files still being read.
                let reading = !chat.loading.is_empty();
                let min_row_h = Tokens::get().control_height + Tokens::get().space_2;
                let row_gap = Tokens::get().space_4;
                let gap = ui.spacing().item_spacing.x;
                let avail_w = ui.available_width().max(0.0);
                let row_top = ui.cursor().min;
                // Two-row composer layout: full-width growing text editor on the top row,
                // with `+`, the inline cross-harness model/effort selector, and Send/Stop
                // anchored cleanly along the bottom row.
                let text_rect = egui::Rect::from_min_size(row_top, vec2(avail_w.max(40.0), edit_max));
                let text_child = ui.scope_builder(egui::UiBuilder::new().max_rect(text_rect).layout(Layout::top_down(Align::LEFT)), |ui| {
                    let r = ui
                        .add_enabled_ui(input_enabled, |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt("sc_agent_chat_input_scroll")
                                .max_height(edit_max)
                                .min_scrolled_height(0.0)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    pill_input(
                                        chat,
                                        view,
                                        ui,
                                        focused && input_enabled,
                                        tr_by_id(if busy { "ui.agent_chat_placeholder_busy" } else { "ui.agent_chat_placeholder" }),
                                    )
                                })
                                .inner
                        })
                        .inner;
                    solidcraft_ui_registry::publish_rect("agent_chat:input", r.rect);
                    chat.report.focus.push(r.clone());
                    // macOS shows a window's cursors only while it is the active window: over the text box of a
                    // chat window that isn't, the pointer stays an arrow. Coming from the main window, the chat
                    // window becomes active, so the text cursor shows and the first click places the caret.
                    let (chat_active, main_active) =
                        (ui.ctx().input(|i| i.viewport().focused), ui.ctx().input_for(egui::ViewportId::ROOT, |i| i.viewport().focused));
                    if input_enabled && take_focus_for_text(prefs.popped, r.hovered(), chat_active, main_active) {
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Focus);
                    }
                    enter = input_enabled && r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift);
                });
                let text_h = text_child.response.rect.height().clamp(min_row_h, edit_max);
                let btn_y = row_top.y + text_h + row_gap;
                let left_rect = egui::Rect::from_min_size(egui::pos2(row_top.x, btn_y), vec2(min_row_h, min_row_h));
                ui.scope_builder(egui::UiBuilder::new().max_rect(left_rect).layout(Layout::left_to_right(Align::Center)), |ui| {
                    ui.add_enabled_ui(input_enabled, |ui| add_menu(chat, view, ui));
                });
                let right_rect =
                    egui::Rect::from_min_max(egui::pos2(row_top.x + min_row_h + gap, btn_y), egui::pos2(row_top.x + avail_w, btn_y + min_row_h));
                let right_child = ui.scope_builder(egui::UiBuilder::new().max_rect(right_rect).layout(Layout::right_to_left(Align::Center)), |ui| {
                    let action = ui_kit::assistant_send(
                        ui,
                        busy || (!reading && !no_agent && input_enabled),
                        busy,
                        tr_by_id(if busy { "ui.agent_chat_stop_turn_tip" } else { "ui.agent_chat_send" }),
                    );
                    if busy {
                        solidcraft_ui_registry::publish_handle("agent_chat:stopturn", action.rect.center());
                        stop_clicked = action.clicked();
                        let queued = ui_kit::button(ui, tr!("ui.agent_chat_queue"), ui_kit::Button::Enabled(input_enabled && !reading));
                        solidcraft_ui_registry::publish_rect("agent_chat:send", queued.rect);
                        solidcraft_ui_registry::publish_handle("agent_chat:send", queued.rect.center());
                        send_clicked = input_enabled && queued.clicked();
                    } else {
                        solidcraft_ui_registry::publish_rect("agent_chat:send", action.rect);
                        solidcraft_ui_registry::publish_handle("agent_chat:send", action.rect.center());
                        send_clicked = input_enabled && action.clicked();
                    }
                    if compact_setup {
                        let setup = ui_kit::button(ui, tr!("ui.ai_add_agent"), ui_kit::Button::Small)
                            .backing_on_hover_text(tr!("ui.agent_chat_setup_to_send"));
                        solidcraft_ui_registry::publish_rect("agent_chat:setup_hint", setup.rect);
                        solidcraft_ui_registry::publish_handle("agent_chat:setup", setup.rect.center());
                        if setup.clicked() {
                            chat.actions.push(PanelAction::AddAgent);
                        }
                    }
                });
                let right_used = right_child.response.rect.width().max(min_row_h);
                let model_x = row_top.x + min_row_h + gap;
                let model_max_w = (avail_w - min_row_h - right_used - 2.0 * gap).max(0.0);
                let show_model_picker = !view.agents.is_empty() || !view.composer_models.entries.is_empty();
                if show_model_picker && model_max_w >= 48.0 {
                    let model_rect = egui::Rect::from_min_size(egui::pos2(model_x, btn_y), vec2(model_max_w, min_row_h));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(model_rect).layout(Layout::left_to_right(Align::Center)), |ui| {
                        composer_model_button(chat, view, ui, model_max_w, input_enabled);
                    });
                }
                ui.advance_cursor_after_rect(egui::Rect::from_min_size(row_top, vec2(avail_w, text_h + row_gap + min_row_h)));
                if no_agent && !compact_setup {
                    ui.horizontal_wrapped(|ui| {
                        let hint = ui_kit::text(ui, tr!("ui.agent_chat_setup_to_send"), ui_kit::Text::Hint("setup_to_send"));
                        solidcraft_ui_registry::publish_rect("agent_chat:setup_hint", hint.rect);
                        let setup = ui_kit::button(ui, tr!("ui.ai_add_agent"), ui_kit::Button::Small);
                        solidcraft_ui_registry::publish_handle("agent_chat:setup", setup.rect.center());
                        if setup.clicked() {
                            chat.actions.push(PanelAction::AddAgent);
                        }
                    });
                }
            });
            solidcraft_ui_registry::publish_rect("agent_chat:composer_box", boxed.response.rect);
            ui.allocate_ui_with_layout(
                vec2(ui.available_width().max(0.0), Tokens::get().control_height),
                Layout::left_to_right(Align::Center).with_main_wrap(true),
                |ui| {
                    ui.set_min_height(Tokens::get().control_height);
                    // A picture of the view goes with the message to agents that take pictures.
                    let images = chat.images || !state.running();
                    let attach = ui
                        .add_enabled_ui(input_enabled && images, |ui| ui_kit::checkbox(ui, tr!("ui.agent_chat_attach_view"), &mut chat.attach_view))
                        .inner
                        .backing_on_hover_text(tr!("ui.agent_chat_attach_view_tip"))
                        .backing_on_disabled_hover_text(tr!("ui.agent_chat_no_images"));
                    solidcraft_ui_registry::publish_handle("agent_chat:attach", attach.rect.center());
                    // What is selected in the model goes with the message: text for the agent,
                    // chips in the conversation.
                    let selected = view.selected;
                    let label = if selected > 0 {
                        format!("{} ({selected})", tr!("ui.agent_chat_attach_selection"))
                    } else {
                        tr!("ui.agent_chat_attach_selection").to_string()
                    };
                    let pick = ui
                        .add_enabled_ui(input_enabled, |ui| ui_kit::checkbox(ui, &label, &mut chat.attach_selection))
                        .inner
                        .backing_on_hover_text(tr!("ui.agent_chat_attach_selection_tip"));
                    solidcraft_ui_registry::publish_handle("agent_chat:attach_selection", pick.rect.center());
                    // Choose faces, edges, features and bodies on purpose, then OK.
                    let picker = ui_kit::button(ui, tr!("ui.agent_chat_pick_context"), ui_kit::Button::Enabled(input_enabled && !view.dialog_open))
                        .backing_on_hover_text(tr!("ui.agent_chat_pick_context_tip"));
                    solidcraft_ui_registry::publish_handle("agent_chat:pick_context", picker.rect.center());
                    pick_clicked = input_enabled && picker.clicked();
                    let mode = view.permission;
                    let permissions = ui
                        .allocate_ui(vec2(Tokens::get().space_24 * 4.0, Tokens::get().control_height), |ui| {
                            ui_kit::dropdown_menu(
                                ui,
                                "sc_agent_permissions",
                                tr_by_id(match mode {
                                    agents::Mode::Ask => "ui.agent_chat_mode_ask",
                                    agents::Mode::Edits => "ui.agent_chat_mode_edits",
                                    agents::Mode::All => "ui.agent_chat_mode_all",
                                }),
                                |ui| {
                                    for choice in agents::Mode::ALL {
                                        if ui_kit::list_picker(ui, choice.id(), choice.label(), mode == choice).clicked() {
                                            chat.actions.push(PanelAction::SetPermission { agent: view.permission_agent.clone(), mode: choice });
                                        }
                                    }
                                },
                            )
                        })
                        .inner;
                    let permissions = permissions.backing_on_hover_text(mode.label());
                    solidcraft_ui_registry::publish_rect("agent_chat:permissions", permissions.rect);
                    solidcraft_ui_registry::publish_handle("agent_chat:permissions", permissions.rect.center());
                    if let Some(turn) = &chat.turn {
                        let n = turn.changes.to_string();
                        let count = match view.turn_limit {
                            0 => tr!("ui.agent_chat_changes_n", n = &n),
                            limit => tr!("ui.agent_chat_changes_of", n = &n, limit = &limit.to_string()),
                        };
                        ui.label(RichText::new(count).color(Tokens::get().text_dim).size(Tokens::get().font_small));
                    }
                    if let Some(usage) = chat.usage.filter(|u| !u.is_empty()) {
                        let (short, tip) = format_usage(usage);
                        let readout =
                            ui.label(RichText::new(short).color(Tokens::get().text_dim).size(Tokens::get().font_small)).backing_on_hover_text(tip);
                        solidcraft_ui_registry::publish_rect("agent_chat:usage", readout.rect);
                    }
                },
            );
        });
        solidcraft_ui_registry::publish_rect("agent_chat:composer_footer", footer.response.rect);
        // The enclosing bottom panel can clamp its response to the remaining
        // viewport. Reserve the actual footer content on the next frame.
        footer.response.rect.height()
    });
    chat.report.composer_height = Some(composer.inner);
    if pick_clicked {
        // The pill goes where the caret is in the box.
        chat.actions.push(PanelAction::StartPick { at: caret(ui.ctx()) });
    }
    ComposerOutcome { height: composer.inner, send_clicked, stop_clicked, enter, steer, esc, no_agent, locked: !input_enabled }
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug, PartialEq, Eq)]
enum ComposerSubmenuTarget {
    ModelEffort(usize),
    HarnessOptions(String),
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Default)]
struct ComposerModelPopupState {
    open: bool,
    opened_frame: u64,
    submenu: Option<ComposerSubmenuTarget>,
    last_main_rect: Option<Rect>,
    last_sub_rect: Option<Rect>,
}

#[cfg(not(target_arch = "wasm32"))]
fn composer_model_popup_id(ctx: &egui::Context) -> Id {
    Id::unique(("sc_composer_model_popup", ctx.viewport_id()))
}

#[cfg(not(target_arch = "wasm32"))]
fn composer_model_popup_open(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<ComposerModelPopupState>(composer_model_popup_id(ctx)).is_some_and(|s| s.open))
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, PartialEq, Eq)]
enum ProviderGlyph {
    Claude,
    Gemini,
    OpenAi,
    Generic,
}

#[cfg(not(target_arch = "wasm32"))]
fn classify_provider_glyph(agent_id: &str, agent_name: &str, model_id: &str, model_label: &str) -> ProviderGlyph {
    let any_contains = |needle: &str| {
        agent_id.to_ascii_lowercase().contains(needle)
            || agent_name.to_ascii_lowercase().contains(needle)
            || model_id.to_ascii_lowercase().contains(needle)
            || model_label.to_ascii_lowercase().contains(needle)
    };
    if any_contains("claude") || any_contains("anthropic") {
        ProviderGlyph::Claude
    } else if any_contains("gemini") || any_contains("google") || any_contains("antigravity") {
        ProviderGlyph::Gemini
    } else if any_contains("codex")
        || any_contains("openai")
        || any_contains("gpt")
        || model_id.to_ascii_lowercase().starts_with("o1")
        || model_id.to_ascii_lowercase().starts_with("o3")
        || model_id.to_ascii_lowercase().starts_with("o4")
    {
        ProviderGlyph::OpenAi
    } else {
        ProviderGlyph::Generic
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn paint_provider_glyph(painter: &egui::Painter, rect: Rect, glyph: ProviderGlyph, t: &Tokens) {
    let c = rect.center();
    let r = (rect.width().min(rect.height()) * 0.46).max(3.5);
    match glyph {
        ProviderGlyph::Claude => {
            // Warm terracotta 8-ray starburst (Anthropic / Claude).
            let color = Color32::from_rgb(217, 119, 87);
            const DIRS: [(f32, f32); 8] = [
                (1.0, 0.0),
                (0.707_106_77, 0.707_106_77),
                (0.0, 1.0),
                (-0.707_106_77, 0.707_106_77),
                (-1.0, 0.0),
                (-0.707_106_77, -0.707_106_77),
                (0.0, -1.0),
                (0.707_106_77, -0.707_106_77),
            ];
            let inner = r * 0.22;
            for (dx, dy) in DIRS {
                let a = pos2(c.x + dx * inner, c.y + dy * inner);
                let b = pos2(c.x + dx * r, c.y + dy * r);
                painter.line_segment([a, b], Stroke::new(1.5, color));
            }
            painter.circle_filled(c, inner * 0.9, color);
        }
        ProviderGlyph::Gemini => {
            // Crisp 4-point diamond star (Gemini / Antigravity).
            let color = Color32::from_rgb(78, 155, 255);
            let k = r * 0.30;
            let pts = vec![
                pos2(c.x, c.y - r),
                pos2(c.x + k, c.y - k),
                pos2(c.x + r, c.y),
                pos2(c.x + k, c.y + k),
                pos2(c.x, c.y + r),
                pos2(c.x - k, c.y + k),
                pos2(c.x - r, c.y),
                pos2(c.x - k, c.y - k),
            ];
            painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
        }
        ProviderGlyph::OpenAi => {
            // Clean hexagonal emblem (OpenAI / Codex).
            let color = Color32::from_rgb(16, 163, 127);
            const HEX: [(f32, f32); 6] =
                [(1.0, 0.0), (0.5, 0.866_025_4), (-0.5, 0.866_025_4), (-1.0, 0.0), (-0.5, -0.866_025_4), (0.5, -0.866_025_4)];
            let pts: Vec<egui::Pos2> = HEX.iter().map(|(dx, dy)| pos2(c.x + dx * r * 0.9, c.y + dy * r * 0.9)).collect();
            painter.add(egui::Shape::closed_line(pts, Stroke::new(1.5, color)));
            painter.circle_filled(c, r * 0.28, color);
        }
        ProviderGlyph::Generic => {
            painter.circle_stroke(c, r * 0.72, Stroke::new(1.4, t.text_dim));
            painter.circle_filled(c, r * 0.24, t.text_dim);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn paint_chevron_down(painter: &egui::Painter, center: egui::Pos2, color: Color32) {
    let w = 3.5;
    let h = 2.0;
    painter.line_segment([pos2(center.x - w, center.y - h), pos2(center.x, center.y + h)], Stroke::new(1.3, color));
    painter.line_segment([pos2(center.x, center.y + h), pos2(center.x + w, center.y - h)], Stroke::new(1.3, color));
}

#[cfg(not(target_arch = "wasm32"))]
fn paint_chevron_right(painter: &egui::Painter, center: egui::Pos2, color: Color32) {
    let w = 2.2;
    let h = 3.6;
    painter.line_segment([pos2(center.x - w, center.y - h), pos2(center.x + w, center.y)], Stroke::new(1.3, color));
    painter.line_segment([pos2(center.x + w, center.y), pos2(center.x - w, center.y + h)], Stroke::new(1.3, color));
}

#[cfg(not(target_arch = "wasm32"))]
fn paint_check_mark(painter: &egui::Painter, center: egui::Pos2, color: Color32) {
    let p0 = pos2(center.x - 4.2, center.y + 0.2);
    let p1 = pos2(center.x - 1.2, center.y + 3.2);
    let p2 = pos2(center.x + 4.4, center.y - 3.0);
    painter.line_segment([p0, p1], Stroke::new(1.5, color));
    painter.line_segment([p1, p2], Stroke::new(1.5, color));
}

#[cfg(not(target_arch = "wasm32"))]
fn paint_fast_bolt(painter: &egui::Painter, rect: Rect, enabled: bool, t: &Tokens) {
    let c = rect.center();
    let r = (rect.width().min(rect.height()) * 0.46).max(3.5);
    let color = if enabled { Color32::from_rgb(217, 119, 87) } else { t.text_dim };
    let pts = vec![
        pos2(c.x + r * 0.14, c.y - r * 0.96),
        pos2(c.x - r * 0.62, c.y + r * 0.12),
        pos2(c.x + r * 0.04, c.y + r * 0.12),
        pos2(c.x - r * 0.16, c.y + r * 0.96),
        pos2(c.x + r * 0.62, c.y - r * 0.12),
        pos2(c.x - r * 0.04, c.y - r * 0.12),
    ];
    painter.add(egui::Shape::closed_line(pts, Stroke::new(1.35, color)));
}

#[cfg(not(target_arch = "wasm32"))]
fn paint_ultracode_glyph(painter: &egui::Painter, rect: Rect, enabled: bool, t: &Tokens) {
    let c = rect.center();
    let r = (rect.width().min(rect.height()) * 0.46).max(3.5);
    let color = if enabled { Color32::from_rgb(217, 119, 87) } else { t.text_dim };
    // Crisp nested diamond spark for Ultracode workflows.
    let outer = vec![pos2(c.x, c.y - r * 0.95), pos2(c.x + r * 0.95, c.y), pos2(c.x, c.y + r * 0.95), pos2(c.x - r * 0.95, c.y)];
    painter.add(egui::Shape::closed_line(outer, Stroke::new(1.35, color)));
    painter.circle_filled(c, r * 0.28, color);
}

#[cfg(not(target_arch = "wasm32"))]
fn paint_sliders_glyph(painter: &egui::Painter, rect: Rect, active: bool, t: &Tokens) {
    let c = rect.center();
    let r = (rect.width().min(rect.height()) * 0.44).max(3.5);
    let color = if active { Color32::from_rgb(217, 119, 87) } else { t.text_dim };
    let stroke = Stroke::new(1.3, color);
    let ys = [c.y - r * 0.62, c.y, c.y + r * 0.62];
    let knobs = [c.x - r * 0.30, c.x + r * 0.36, c.x - r * 0.10];
    for (y, kx) in ys.into_iter().zip(knobs) {
        painter.line_segment([pos2(c.x - r * 0.9, y), pos2(c.x + r * 0.9, y)], stroke);
        painter.circle_filled(pos2(kx, y), 1.9, color);
    }
}

/// Compact inline Model + Effort button placed immediately to the right of `+` in the composer.
#[cfg(not(target_arch = "wasm32"))]
fn composer_model_button(chat: &mut AgentChat, view: &PanelView, ui: &mut egui::Ui, max_w: f32, enabled: bool) {
    let t = Tokens::get();
    let catalog = &view.composer_models;
    let model_text = if catalog.current_model_label.is_empty() { tr!("ui.ai_model").to_string() } else { catalog.current_model_label.clone() };
    let effort_text = catalog.current_effort_label.as_deref().unwrap_or("");
    let font = egui::FontId::proportional(t.font_label);
    let pad_x = 8.0;
    let icon_w = 14.0;
    let icon_gap = 6.0;
    let effort_gap = if effort_text.is_empty() { 0.0 } else { 5.0 };
    let chev_gap = 6.0;
    let chev_w = 10.0;
    let fixed_w = pad_x * 2.0 + icon_w + icon_gap + chev_gap + chev_w;

    let effort_galley =
        if effort_text.is_empty() { None } else { Some(ui.painter().layout_no_wrap(effort_text.to_owned(), font.clone(), t.text_dim)) };
    let raw_model_w = ui.painter().layout_no_wrap(model_text.clone(), font.clone(), t.text).size().x;
    let effort_w = effort_galley.as_ref().map_or(0.0, |g| g.size().x);
    let show_effort = !effort_text.is_empty() && fixed_w + effort_gap + effort_w + 48.0 <= max_w;
    let reserved_effort_w = if show_effort { effort_gap + effort_w } else { 0.0 };
    let avail_model_w = (max_w - fixed_w - reserved_effort_w).max(20.0);

    let mut model_job = egui::text::LayoutJob::simple_singleline(model_text.clone(), font, t.text);
    model_job.wrap = egui::text::TextWrapping { max_width: avail_model_w, max_rows: 1, break_anywhere: true, overflow_character: Some('\u{2026}') };
    let model_galley = ui.fonts_mut(|f| f.layout_job(model_job));
    let desired_w = (fixed_w + raw_model_w.min(avail_model_w) + reserved_effort_w).clamp(48.0, max_w);
    let btn_h = (t.control_height - 2.0).max(24.0);

    let popup_id = composer_model_popup_id(ui.ctx());
    let mut state = ui.ctx().data(|d| d.get_temp::<ComposerModelPopupState>(popup_id)).unwrap_or_default();

    let response = ui
        .add_enabled_ui(enabled, |ui| {
            let (rect, response) = ui.allocate_exact_size(vec2(desired_w, btn_h), Sense::click());
            let fill = if state.open || response.hovered() {
                if t.hover == t.control_fill { t.hover.lerp_to_gamma(t.form_ink, 0.12) } else { t.hover }
            } else {
                Color32::TRANSPARENT
            };
            if fill != Color32::TRANSPARENT {
                ui.painter().rect_filled(rect, egui::CornerRadius::same(t.radius_md), fill);
            }
            let glyph = classify_provider_glyph(
                &catalog.current_agent_id,
                &catalog.current_agent_name,
                &catalog.current_model_id,
                &catalog.current_model_label,
            );
            let mut x = rect.left() + pad_x;
            let icon_rect = Rect::from_center_size(pos2(x + icon_w * 0.5, rect.center().y), vec2(icon_w, icon_w));
            paint_provider_glyph(ui.painter(), icon_rect, glyph, &t);
            x += icon_w + icon_gap;
            let text_y = rect.center().y - model_galley.size().y * 0.5;
            ui.painter().galley(pos2(x, text_y), model_galley.clone(), t.text);
            x += model_galley.size().x;
            if show_effort && let Some(eg) = effort_galley {
                x += effort_gap;
                ui.painter().galley(pos2(x, rect.center().y - eg.size().y * 0.5), eg, t.text_dim);
            }
            let chev_center = pos2(rect.right() - pad_x - chev_w * 0.5, rect.center().y);
            paint_chevron_down(ui.painter(), chev_center, t.text_dim);
            if response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            let tip = if catalog.current_agent_name.is_empty() {
                tr!("ui.agent_chat_model_tip").to_string()
            } else if effort_text.is_empty() {
                format!("{} · {}\n{}", catalog.current_agent_name, model_text, tr!("ui.agent_chat_model_tip"))
            } else {
                format!("{} · {} ({})\n{}", catalog.current_agent_name, model_text, effort_text, tr!("ui.agent_chat_model_tip"))
            };
            response.widget_info(|| {
                let mut info = egui::WidgetInfo::labeled(egui::Role::ComboBox, ui.is_enabled(), tr!("ui.ai_model"));
                info.current_text_value = Some(if effort_text.is_empty() { model_text.clone() } else { format!("{model_text} {effort_text}") });
                info
            });
            response.backing_on_hover_text(tip)
        })
        .inner;

    solidcraft_ui_registry::publish_rect("agent_chat:composer_model", response.rect);
    solidcraft_ui_registry::publish_handle("agent_chat:composer_model", response.rect.center());

    if response.clicked() && enabled {
        state.open = !state.open;
        state.submenu = None;
        state.opened_frame = ui.ctx().cumulative_frame_nr();
        if state.open && catalog.has_missing_metadata && !catalog.probing {
            chat.actions.push(PanelAction::ProbeMissingAgents);
        }
    }
    if !enabled {
        state.open = false;
    }

    if state.open {
        composer_model_popover(chat, view, ui.ctx(), response.rect, &mut state);
    } else {
        state.last_main_rect = None;
        state.last_sub_rect = None;
    }

    ui.ctx().data_mut(|d| d.insert_temp(popup_id, state));
}

/// Floating cross-harness Model + Thinking effort popover anchored above the composer button.
#[cfg(not(target_arch = "wasm32"))]
fn composer_model_popover(chat: &mut AgentChat, view: &PanelView, ctx: &egui::Context, anchor: Rect, state: &mut ComposerModelPopupState) {
    let t = Tokens::get();
    let catalog = &view.composer_models;
    let screen = ctx.input(|i| i.viewport_rect());
    let margin = 8.0;
    let popup_w = 304.0_f32.min((screen.width() - 2.0 * margin).max(200.0));
    let distinct_harnesses = {
        let mut count = 0usize;
        let mut last: Option<&str> = None;
        for entry in &catalog.entries {
            if last != Some(entry.agent_id.as_str()) {
                count += 1;
                last = Some(entry.agent_id.as_str());
            }
        }
        count
    };
    let total_rows = catalog.entries.len() + catalog.harness_options.len();
    let est_seps = distinct_harnesses.saturating_sub(1) as f32;
    let natural_est_h = 26.0 + (total_rows.max(1) as f32) * 32.0 + est_seps * (t.space_10 + 3.0) + 18.0;
    let max_popup_h = (screen.height() - 2.0 * margin).max(160.0);
    let est_h = state.last_main_rect.map_or(natural_est_h.min(max_popup_h), |r| r.height());
    let mut pos_x = anchor.left();
    if pos_x + popup_w > screen.right() - margin {
        pos_x = (screen.right() - margin - popup_w).max(screen.left() + margin);
    }
    let mut pos_y = anchor.top() - est_h - 6.0;
    if pos_y < screen.top() + margin {
        pos_y = screen.top() + margin;
    }

    let style = ctx.global_style();
    let card_frame = || {
        Container::popup_frame(&style)
            .fill(t.dialog_body)
            .stroke(Stroke::new(1.0, t.control_border))
            .corner_radius(egui::CornerRadius::same(t.radius_lg))
            .inner_margin(egui::Margin::symmetric(6, 8))
    };

    // Count duplicate labels across different harnesses so identical model names remain unambiguous.
    let mut label_counts: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for entry in &catalog.entries {
        *label_counts.entry(entry.model_label.as_str()).or_insert(0) += 1;
    }

    let mut hovered_target_now: Option<(ComposerSubmenuTarget, Rect)> = None;
    let mut hovered_model_without_sub = false;
    let mut active_sub_row_rect: Option<Rect> = None;
    let mut close_now = false;
    let mut picked: Option<(String, String, Option<(String, String)>)> = None;
    let mut toggled_option: Option<(String, String, String)> = None;

    let main_area = Container::new(ctx, Surface::Popup)
        .area(Id::unique(("sc_composer_model_area", ctx.viewport_id())))
        .order(egui::Order::Foreground)
        .fixed_pos(pos2(pos_x, pos_y))
        .constrain_to(screen.shrink(margin))
        .show(ctx, |ui| {
            Container::show_backing(ui, card_frame(), |ui| {
                ui.set_width(popup_w - 12.0);
                ui.spacing_mut().item_spacing.y = 2.0;

                // Header: "Model" / "Modèle" (no "View Usage" footer).
                ui.horizontal(|ui| {
                    ui.add_space(6.0);
                    ui.label(RichText::new(tr!("ui.ai_model")).color(t.text_dim).size(t.font_small));
                    if catalog.probing {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add_space(6.0);
                            ui.label(RichText::new("…").color(t.text_dim).size(t.font_small));
                        });
                    }
                });
                ui.add_space(2.0);

                if catalog.entries.is_empty() {
                    let note = if catalog.probing { tr!("ui.agent_chat_models_listing") } else { tr!("ui.ai_visible_models_empty") };
                    ui.horizontal(|ui| {
                        ui.add_space(6.0);
                        ui.label(RichText::new(note).color(t.text_dim).size(t.font_small));
                    });
                } else {
                    let mut render_rows = |ui: &mut egui::Ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let row_w = ui.available_width().max(160.0);
                        let font = egui::FontId::proportional(t.font_label);
                        let render_options_category = |ui: &mut egui::Ui,
                                                       opts: &super::ComposerHarnessOptions,
                                                       current_sub: &Option<ComposerSubmenuTarget>,
                                                       hovered_target_now: &mut Option<(ComposerSubmenuTarget, Rect)>,
                                                       active_sub_row_rect: &mut Option<Rect>| {
                            let target = ComposerSubmenuTarget::HarnessOptions(opts.agent_id.clone());
                            let is_sub_target = current_sub.as_ref() == Some(&target);
                            let (rect, resp) = ui.allocate_exact_size(vec2(row_w, 30.0), Sense::click());
                            if resp.hovered() || is_sub_target {
                                ui.painter().rect_filled(rect, egui::CornerRadius::same(t.radius_md), t.hover);
                            }
                            let pad_x = 8.0;
                            let icon_w = 14.0;
                            let right_w = 18.0;
                            let any_toggle_on = opts.toggles.iter().any(|tg| tg.enabled);
                            let icon_rect = Rect::from_center_size(pos2(rect.left() + pad_x + icon_w * 0.5, rect.center().y), vec2(icon_w, icon_w));
                            paint_sliders_glyph(ui.painter(), icon_rect, any_toggle_on, &t);

                            let mut summary_parts: Vec<&str> = Vec::new();
                            if let Some(mode) = opts.selects.iter().find(|s| s.is_mode)
                                && !mode.current_label.is_empty()
                            {
                                summary_parts.push(mode.current_label.as_str());
                            }
                            for tg in &opts.toggles {
                                if tg.enabled {
                                    let short = match tg.kind {
                                        super::ComposerToggleKind::FastMode => "Fast",
                                        super::ComposerToggleKind::Ultracode => "Ultra",
                                        super::ComposerToggleKind::Generic => tg.label.as_str(),
                                    };
                                    summary_parts.push(short);
                                }
                            }
                            for sel in opts.selects.iter().filter(|s| !s.is_mode) {
                                if !sel.current_label.is_empty()
                                    && !sel.current_value.trim().eq_ignore_ascii_case("default")
                                    && !sel.current_label.trim().eq_ignore_ascii_case("default")
                                {
                                    summary_parts.push(sel.current_label.as_str());
                                }
                            }
                            let summary = summary_parts.join(" · ");

                            let text_left = rect.left() + pad_x + icon_w + 8.0;
                            let text_right = rect.right() - pad_x - right_w;
                            let avail_text_w = (text_right - text_left).max(40.0);
                            let mut job = egui::text::LayoutJob {
                                wrap: egui::text::TextWrapping {
                                    max_width: avail_text_w,
                                    max_rows: 1,
                                    break_anywhere: true,
                                    overflow_character: Some('\u{2026}'),
                                },
                                ..Default::default()
                            };
                            job.append(&opts.label, 0.0, egui::TextFormat::simple(font.clone(), t.text));
                            if !summary.is_empty() {
                                job.append(&format!("  {summary}"), 0.0, egui::TextFormat::simple(font.clone(), t.text_dim));
                            }
                            let galley = ui.fonts_mut(|f| f.layout_job(job));
                            ui.painter().galley(pos2(text_left, rect.center().y - galley.size().y * 0.5), galley, t.text);

                            let indicator_center = pos2(rect.right() - pad_x - 6.0, rect.center().y);
                            paint_chevron_right(ui.painter(), indicator_center, t.text_dim);

                            if resp.hovered() || resp.clicked() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                *hovered_target_now = Some((target.clone(), rect));
                            }
                            if is_sub_target {
                                *active_sub_row_rect = Some(rect);
                            }
                            solidcraft_ui_registry::publish_handle(&format!("agent_chat:composer_options_row:{}", opts.agent_id), rect.center());
                        };

                        let mut prev_agent_id: Option<&str> = None;
                        for (idx, entry) in catalog.entries.iter().enumerate() {
                            if let Some(prev) = prev_agent_id
                                && prev != entry.agent_id
                            {
                                if let Some(opts) = catalog.harness_options.iter().find(|o| o.agent_id == prev) {
                                    render_options_category(ui, opts, &state.submenu, &mut hovered_target_now, &mut active_sub_row_rect);
                                }
                                ui_kit::Menu::separator(ui);
                            }
                            prev_agent_id = Some(entry.agent_id.as_str());

                            let is_sub_target = state.submenu == Some(ComposerSubmenuTarget::ModelEffort(idx));
                            let (rect, resp) = ui.allocate_exact_size(vec2(row_w, 30.0), Sense::click());
                            let highlight = resp.hovered() || is_sub_target;
                            if highlight {
                                ui.painter().rect_filled(rect, egui::CornerRadius::same(t.radius_md), t.hover);
                            }
                            let glyph = classify_provider_glyph(&entry.agent_id, &entry.agent_name, &entry.model_id, &entry.model_label);
                            let pad_x = 8.0;
                            let icon_w = 14.0;
                            let right_w = 18.0;
                            let icon_rect = Rect::from_center_size(pos2(rect.left() + pad_x + icon_w * 0.5, rect.center().y), vec2(icon_w, icon_w));
                            paint_provider_glyph(ui.painter(), icon_rect, glyph, &t);

                            let text_left = rect.left() + pad_x + icon_w + 8.0;
                            let text_right = rect.right() - pad_x - right_w;
                            let avail_text_w = (text_right - text_left).max(40.0);

                            let duplicate = label_counts.get(entry.model_label.as_str()).copied().unwrap_or(0) > 1;
                            let suffix = match (entry.current_effort_label.as_deref(), duplicate) {
                                (Some(eff), true) => format!("{eff} · {}", entry.agent_name),
                                (Some(eff), false) => eff.to_string(),
                                (None, true) => entry.agent_name.clone(),
                                (None, false) => String::new(),
                            };

                            let mut job = egui::text::LayoutJob {
                                wrap: egui::text::TextWrapping {
                                    max_width: avail_text_w,
                                    max_rows: 1,
                                    break_anywhere: true,
                                    overflow_character: Some('\u{2026}'),
                                },
                                ..Default::default()
                            };
                            let model_font = if entry.active { crate::ui_kit::type_face::semibold(t.font_label) } else { font.clone() };
                            job.append(&entry.model_label, 0.0, egui::TextFormat::simple(model_font, t.text));
                            if !suffix.is_empty() {
                                job.append(&format!("  {suffix}"), 0.0, egui::TextFormat::simple(font.clone(), t.text_dim));
                            }
                            let galley = ui.fonts_mut(|f| f.layout_job(job));
                            ui.painter().galley(pos2(text_left, rect.center().y - galley.size().y * 0.5), galley, t.text);

                            let indicator_center = pos2(rect.right() - pad_x - 6.0, rect.center().y);
                            if entry.active {
                                paint_check_mark(ui.painter(), indicator_center, t.text);
                            } else if !entry.effort_choices.is_empty() {
                                paint_chevron_right(ui.painter(), indicator_center, t.text_dim);
                            }

                            if resp.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                if !entry.effort_choices.is_empty() {
                                    hovered_target_now = Some((ComposerSubmenuTarget::ModelEffort(idx), rect));
                                } else {
                                    hovered_model_without_sub = true;
                                }
                            }
                            if is_sub_target {
                                active_sub_row_rect = Some(rect);
                            }

                            solidcraft_ui_registry::publish_handle(&format!("agent_chat:composer_model_row:{idx}"), rect.center());

                            let resp = if entry.effort_choices.is_empty() {
                                let mut tip_parts = vec![format!("{} · {}", entry.agent_name, entry.model_id)];
                                if !entry.description.is_empty() {
                                    tip_parts.push(entry.description.clone());
                                }
                                resp.backing_on_hover_text(tip_parts.join("\n"))
                            } else {
                                resp
                            };
                            if resp.clicked() {
                                picked = Some((entry.agent_id.clone(), entry.model_id.clone(), None));
                                close_now = true;
                            }
                        }
                        if let Some(last) = prev_agent_id
                            && let Some(opts) = catalog.harness_options.iter().find(|o| o.agent_id == last)
                        {
                            render_options_category(ui, opts, &state.submenu, &mut hovered_target_now, &mut active_sub_row_rect);
                        }
                    };
                    if natural_est_h > max_popup_h {
                        egui::ScrollArea::vertical()
                            .id_salt("sc_composer_model_scroll")
                            .max_height((max_popup_h - 44.0).max(120.0))
                            .auto_shrink([false, true])
                            .show(ui, render_rows);
                    } else {
                        render_rows(ui);
                    }
                }
            });
        });

    let main_rect = main_area.response.rect;
    solidcraft_ui_registry::publish_rect("agent_chat:composer_model_popover", main_rect);
    state.last_main_rect = Some(main_rect);

    // Keep the active side submenu open while moving across the card padding, inter-row spacing,
    // or gap into the submenu; switch immediately when hovering another row with a submenu.
    if let Some((target, row_rect)) = hovered_target_now {
        state.submenu = Some(target);
        active_sub_row_rect = Some(row_rect);
    } else if hovered_model_without_sub {
        state.submenu = None;
        active_sub_row_rect = None;
    } else if let Some(target) = &state.submenu {
        let valid = match target {
            ComposerSubmenuTarget::ModelEffort(idx) => catalog.entries.get(*idx).is_some_and(|e| !e.effort_choices.is_empty()),
            ComposerSubmenuTarget::HarnessOptions(id) => catalog.harness_options.iter().any(|o| &o.agent_id == id),
        };
        if !valid {
            state.submenu = None;
            active_sub_row_rect = None;
        }
    }

    // Side submenu: either Thinking effort (for a model row) or Claude Code options
    // (Fast mode, Ultracode, Mode) for the Anthropic options category row.
    let mut sub_rect_now: Option<Rect> = None;
    match state.submenu.clone() {
        Some(ComposerSubmenuTarget::ModelEffort(idx)) => {
            if let Some(entry) = catalog.entries.get(idx)
                && !entry.effort_choices.is_empty()
                && let Some(effort_opt_id) = entry.effort_option_id.as_ref()
            {
                let sub_w = 176.0_f32;
                let gap = 4.0;
                let space_right = (screen.right() - margin) - (main_rect.right() + gap);
                let space_left = (main_rect.left() - gap) - (screen.left() + margin);
                let sub_x = if space_right >= sub_w {
                    main_rect.right() + gap
                } else if space_left >= sub_w {
                    main_rect.left() - gap - sub_w
                } else if space_right >= space_left {
                    (screen.right() - margin - sub_w).max(screen.left() + margin)
                } else {
                    screen.left() + margin
                };
                let row_top = active_sub_row_rect.map_or(main_rect.top() + 24.0, |r| r.top());
                let est_sub_h = state.last_sub_rect.map_or(32.0 + entry.effort_choices.len() as f32 * 28.0 + 16.0, |r| r.height());
                let sub_y = (row_top - 8.0).clamp(screen.top() + margin, (screen.bottom() - margin - est_sub_h).max(screen.top() + margin));

                let sub_area = Container::new(ctx, Surface::Popup)
                    .area(Id::unique(("sc_composer_effort_area", ctx.viewport_id())))
                    .order(egui::Order::Foreground)
                    .fixed_pos(pos2(sub_x, sub_y))
                    .constrain_to(screen.shrink(margin))
                    .show(ctx, |ui| {
                        Container::show_backing(ui, card_frame(), |ui| {
                            ui.set_width(sub_w - 12.0);
                            ui.spacing_mut().item_spacing.y = 2.0;

                            ui.horizontal(|ui| {
                                ui.add_space(6.0);
                                ui.label(RichText::new(tr!("ui.ai_reasoning_effort")).color(t.text_dim).size(t.font_small));
                            });
                            ui.add_space(2.0);

                            let row_w = ui.available_width().max(120.0);
                            let font = egui::FontId::proportional(t.font_label);
                            for choice in &entry.effort_choices {
                                let selected = entry.current_effort_value.as_deref() == Some(choice.value.as_str());
                                let (rect, resp) = ui.allocate_exact_size(vec2(row_w, 28.0), Sense::click());
                                if resp.hovered() {
                                    ui.painter().rect_filled(rect, egui::CornerRadius::same(t.radius_md), t.hover);
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                                let choice_font = if selected { crate::ui_kit::type_face::semibold(t.font_label) } else { font.clone() };
                                let galley = ui.painter().layout_no_wrap(choice.label.clone(), choice_font, t.text);
                                ui.painter().galley(pos2(rect.left() + 8.0, rect.center().y - galley.size().y * 0.5), galley, t.text);
                                if selected {
                                    paint_check_mark(ui.painter(), pos2(rect.right() - 14.0, rect.center().y), t.text);
                                }
                                solidcraft_ui_registry::publish_handle(&format!("agent_chat:composer_effort:{}", choice.value), rect.center());
                                if resp.clicked() {
                                    picked =
                                        Some((entry.agent_id.clone(), entry.model_id.clone(), Some((effort_opt_id.clone(), choice.value.clone()))));
                                    close_now = true;
                                }
                            }
                        });
                    });
                let rect = sub_area.response.rect;
                solidcraft_ui_registry::publish_rect("agent_chat:composer_effort_popover", rect);
                sub_rect_now = Some(rect);
            }
        }
        Some(ComposerSubmenuTarget::HarnessOptions(agent_id)) => {
            if let Some(opts) = catalog.harness_options.iter().find(|o| o.agent_id == agent_id) {
                let sub_w = 232.0_f32;
                let gap = 4.0;
                let space_right = (screen.right() - margin) - (main_rect.right() + gap);
                let space_left = (main_rect.left() - gap) - (screen.left() + margin);
                let sub_x = if space_right >= sub_w {
                    main_rect.right() + gap
                } else if space_left >= sub_w {
                    main_rect.left() - gap - sub_w
                } else if space_right >= space_left {
                    (screen.right() - margin - sub_w).max(screen.left() + margin)
                } else {
                    screen.left() + margin
                };
                let row_top = active_sub_row_rect.map_or(main_rect.top() + 24.0, |r| r.top());
                let select_rows: usize = opts.selects.iter().map(|s| s.choices.len() + 1).sum();
                let sep_count = opts.selects.len().saturating_sub(usize::from(opts.toggles.is_empty()));
                let natural_sub_h =
                    30.0 + (opts.toggles.len() as f32) * 32.0 + (select_rows as f32) * 28.0 + (sep_count as f32) * (t.space_10 + 3.0) + 20.0;
                let max_sub_h = (screen.height() - 2.0 * margin).max(160.0);
                let est_sub_h = state.last_sub_rect.map_or(natural_sub_h.min(max_sub_h), |r| r.height());
                let sub_y = (row_top - 8.0).clamp(screen.top() + margin, (screen.bottom() - margin - est_sub_h).max(screen.top() + margin));

                let sub_area = Container::new(ctx, Surface::Popup)
                    .area(Id::unique(("sc_composer_options_area", ctx.viewport_id())))
                    .order(egui::Order::Foreground)
                    .fixed_pos(pos2(sub_x, sub_y))
                    .constrain_to(screen.shrink(margin))
                    .show(ctx, |ui| {
                        Container::show_backing(ui, card_frame(), |ui| {
                            ui.set_width(sub_w - 12.0);
                            ui.spacing_mut().item_spacing.y = 2.0;

                            ui.horizontal(|ui| {
                                ui.add_space(6.0);
                                ui.label(RichText::new(&opts.label).color(t.text_dim).size(t.font_small));
                            });
                            ui.add_space(2.0);

                            let mut render_sub_rows = |ui: &mut egui::Ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                let row_w = ui.available_width().max(150.0);
                                let font = egui::FontId::proportional(t.font_label);

                                for toggle in &opts.toggles {
                                    ui.push_id((&toggle.agent_id, &toggle.option_id), |ui| {
                                        let (rect, row_resp) = ui.allocate_exact_size(vec2(row_w, 30.0), Sense::click());
                                        let hovered = row_resp.hovered() || ui.rect_contains_pointer(rect);
                                        if hovered {
                                            ui.painter().rect_filled(rect, egui::CornerRadius::same(t.radius_md), t.hover);
                                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                        }
                                        let pad_x = 8.0;
                                        let icon_w = 14.0;
                                        let icon_rect =
                                            Rect::from_center_size(pos2(rect.left() + pad_x + icon_w * 0.5, rect.center().y), vec2(icon_w, icon_w));
                                        match toggle.kind {
                                            super::ComposerToggleKind::FastMode => paint_fast_bolt(ui.painter(), icon_rect, toggle.enabled, &t),
                                            super::ComposerToggleKind::Ultracode => {
                                                paint_ultracode_glyph(ui.painter(), icon_rect, toggle.enabled, &t)
                                            }
                                            super::ComposerToggleKind::Generic => paint_sliders_glyph(ui.painter(), icon_rect, toggle.enabled, &t),
                                        }
                                        let switch_sz = ui_kit::switch_size();
                                        let switch_rect =
                                            Rect::from_center_size(pos2(rect.right() - pad_x - switch_sz.x * 0.5, rect.center().y), switch_sz);
                                        let text_left = rect.left() + pad_x + icon_w + 8.0;
                                        let avail_text_w = (switch_rect.left() - 8.0 - text_left).max(40.0);
                                        let label_font = if toggle.enabled { crate::ui_kit::type_face::semibold(t.font_label) } else { font.clone() };
                                        let mut job = egui::text::LayoutJob::simple_singleline(toggle.label.clone(), label_font, t.text);
                                        job.wrap = egui::text::TextWrapping {
                                            max_width: avail_text_w,
                                            max_rows: 1,
                                            break_anywhere: true,
                                            overflow_character: Some('\u{2026}'),
                                        };
                                        let galley = ui.fonts_mut(|f| f.layout_job(job));
                                        ui.painter().galley(pos2(text_left, rect.center().y - galley.size().y * 0.5), galley, t.text);

                                        let mut checked = toggle.enabled;
                                        let switch_resp = ui_kit::switch_at(ui, switch_rect, &toggle.label, &mut checked);
                                        if row_resp.clicked() && !switch_resp.clicked() {
                                            checked = !checked;
                                        }
                                        if !toggle.description.is_empty() {
                                            let _ = row_resp.backing_on_hover_text(compact_text(&toggle.description, 240));
                                        }
                                        solidcraft_ui_registry::publish_handle(
                                            &format!("agent_chat:composer_toggle:{}:{}", toggle.agent_id, toggle.option_id),
                                            rect.center(),
                                        );
                                        if checked != toggle.enabled {
                                            let next_val = if checked { toggle.on_value.clone() } else { toggle.off_value.clone() };
                                            toggled_option = Some((toggle.agent_id.clone(), toggle.option_id.clone(), next_val));
                                        }
                                    });
                                }

                                let mut had_above = !opts.toggles.is_empty();
                                for select in &opts.selects {
                                    if had_above {
                                        ui_kit::Menu::separator(ui);
                                    }
                                    had_above = true;
                                    ui.horizontal(|ui| {
                                        ui.add_space(6.0);
                                        ui.label(RichText::new(&select.label).color(t.text_dim).size(t.font_small));
                                    });
                                    ui.add_space(2.0);
                                    let mut prev_group: Option<&str> = None;
                                    for choice in &select.choices {
                                        if let Some(group) = choice.group.as_deref()
                                            && prev_group != Some(group)
                                        {
                                            ui.horizontal(|ui| {
                                                ui.add_space(8.0);
                                                ui.label(RichText::new(group).color(t.text_dim).size(t.font_small));
                                            });
                                            prev_group = Some(group);
                                        }
                                        let selected = select.current_value == choice.value;
                                        let (rect, resp) = ui.allocate_exact_size(vec2(row_w, 28.0), Sense::click());
                                        if resp.hovered() {
                                            ui.painter().rect_filled(rect, egui::CornerRadius::same(t.radius_md), t.hover);
                                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                        }
                                        let choice_font = if selected { crate::ui_kit::type_face::semibold(t.font_label) } else { font.clone() };
                                        let avail_w = (rect.width() - 32.0).max(40.0);
                                        let mut job = egui::text::LayoutJob::simple_singleline(choice.label.clone(), choice_font, t.text);
                                        job.wrap = egui::text::TextWrapping {
                                            max_width: avail_w,
                                            max_rows: 1,
                                            break_anywhere: true,
                                            overflow_character: Some('\u{2026}'),
                                        };
                                        let galley = ui.fonts_mut(|f| f.layout_job(job));
                                        ui.painter().galley(pos2(rect.left() + 8.0, rect.center().y - galley.size().y * 0.5), galley, t.text);
                                        if selected {
                                            paint_check_mark(ui.painter(), pos2(rect.right() - 14.0, rect.center().y), t.text);
                                        }
                                        solidcraft_ui_registry::publish_handle(
                                            &format!("agent_chat:composer_option:{}:{}:{}", opts.agent_id, select.option_id, choice.value),
                                            rect.center(),
                                        );
                                        if select.is_mode {
                                            solidcraft_ui_registry::publish_handle(
                                                &format!("agent_chat:composer_mode:{}:{}", opts.agent_id, choice.value),
                                                rect.center(),
                                            );
                                        }
                                        let resp = if choice.description.is_empty() {
                                            resp
                                        } else {
                                            resp.backing_on_hover_text(compact_text(&choice.description, 240))
                                        };
                                        if resp.clicked() {
                                            toggled_option = Some((opts.agent_id.clone(), select.option_id.clone(), choice.value.clone()));
                                        }
                                    }
                                }
                            };

                            if natural_sub_h > max_sub_h {
                                egui::ScrollArea::vertical()
                                    .id_salt(("sc_composer_options_scroll", &opts.agent_id))
                                    .max_height((max_sub_h - 44.0).max(120.0))
                                    .auto_shrink([false, true])
                                    .show(ui, render_sub_rows);
                            } else {
                                render_sub_rows(ui);
                            }
                        });
                    });
                let rect = sub_area.response.rect;
                solidcraft_ui_registry::publish_rect("agent_chat:composer_options_popover", rect);
                sub_rect_now = Some(rect);
            }
        }
        None => {}
    }
    state.last_sub_rect = sub_rect_now;

    if let Some((agent_id, model_id, effort)) = picked {
        chat.actions.push(PanelAction::SelectComposerModel { agent_id, model_id, effort });
    }
    if let Some((agent_id, option_id, value)) = toggled_option {
        chat.actions.push(PanelAction::SetComposerConfigToggle { agent_id, option_id, value });
    }

    // Close on Escape or primary click outside the trigger + popovers (ignoring the opening frame).
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        close_now = true;
    }
    if ctx.cumulative_frame_nr() > state.opened_frame
        && ctx.input(|i| i.pointer.primary_clicked())
        && let Some(pos) = ctx.input(|i| i.pointer.interact_pos())
    {
        let inside = anchor.contains(pos) || main_rect.contains(pos) || sub_rect_now.is_some_and(|r| r.contains(pos));
        if !inside {
            close_now = true;
        }
    }
    if close_now {
        state.open = false;
        state.submenu = None;
    }
}

/// Compact human-readable token count (`850`, `12.4k`, `200k`, `1.2M`).
#[cfg(not(target_arch = "wasm32"))]
fn format_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        let m = n as f64 / 1_000_000.0;
        if n.is_multiple_of(1_000_000) || m >= 100.0 { format!("{m:.0}M") } else { format!("{m:.1}M") }
    } else if n >= 1_000 {
        let k = n as f64 / 1_000.0;
        if n.is_multiple_of(1_000) || k >= 100.0 { format!("{k:.0}k") } else { format!("{k:.1}k") }
    } else {
        n.to_string()
    }
}

/// Compact token/context readout and detailed hover tooltip for the composer footer.
#[cfg(not(target_arch = "wasm32"))]
fn format_usage(usage: backend::Usage) -> (String, String) {
    let short = match (usage.input_tokens, usage.output_tokens, usage.context_window) {
        (Some(inp), Some(out), Some(win)) if win > 0 => {
            format!("{} / {} ({} out)", format_tokens(inp), format_tokens(win), format_tokens(out))
        }
        (Some(inp), None, Some(win)) if win > 0 => {
            let pct = (inp.saturating_mul(100) / win).min(100);
            format!("{} / {} ({pct}%)", format_tokens(inp), format_tokens(win))
        }
        (Some(inp), Some(out), _) => format!("{} in · {} out", format_tokens(inp), format_tokens(out)),
        (Some(inp), None, _) => format!("{} in", format_tokens(inp)),
        (None, Some(out), _) => format!("{} out", format_tokens(out)),
        (None, None, Some(win)) => format!("{} ctx", format_tokens(win)),
        (None, None, None) => String::new(),
    };
    let mut lines = Vec::new();
    if let Some(inp) = usage.input_tokens {
        lines.push(format!("Input tokens: {inp}"));
    }
    if let Some(out) = usage.output_tokens {
        lines.push(format!("Output tokens: {out}"));
    }
    if let Some(win) = usage.context_window {
        lines.push(format!("Context window: {win}"));
    }
    (short, lines.join("\n"))
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
pub(crate) struct QuoteAnchor {
    selecting: bool,
    just_released: bool,
    pressing_button: bool,
    pos: Option<egui::Pos2>,
    button_rect: Option<Rect>,
    button_size: Option<egui::Vec2>,
    latched_text: Option<String>,
}

#[cfg(not(target_arch = "wasm32"))]
impl QuoteAnchor {
    pub(crate) fn clear(&mut self) {
        self.selecting = false;
        self.just_released = false;
        self.pressing_button = false;
        self.pos = None;
        self.button_rect = None;
        self.latched_text = None;
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn quote_selection_overlay(chat: &mut AgentChat, ui: &egui::Ui, prose_rects: &[Rect]) {
    let ctx = ui.ctx();
    let (primary_pressed, primary_down, primary_released, press_origin, latest_pos) = ctx.input(|i| {
        (
            i.pointer.primary_pressed(),
            i.pointer.primary_down(),
            i.pointer.primary_released(),
            i.pointer.press_origin(),
            i.pointer.latest_pos().or_else(|| i.pointer.interact_pos()),
        )
    });
    let in_reply = |p: egui::Pos2| prose_rects.iter().any(|r| r.contains(p));
    if primary_pressed {
        let hit_pos = press_origin.or(latest_pos);
        if chat.quote_anchor.button_rect.is_some_and(|r| hit_pos.is_some_and(|p| r.contains(p))) {
            chat.quote_anchor.pressing_button = true;
        } else {
            chat.quote_anchor.clear();
            if hit_pos.is_some_and(in_reply) {
                chat.quote_anchor.selecting = true;
                chat.quote_anchor.pos = hit_pos;
            }
        }
    } else if primary_down
        && !chat.quote_anchor.pressing_button
        && let Some(p) = latest_pos
    {
        if !chat.quote_anchor.selecting && (press_origin.is_some_and(in_reply) || in_reply(p)) {
            chat.quote_anchor.selecting = true;
        }
        if chat.quote_anchor.selecting {
            chat.quote_anchor.pos = Some(p);
        }
    }
    if primary_released && !chat.quote_anchor.pressing_button {
        if !chat.quote_anchor.selecting && (press_origin.is_some_and(in_reply) || latest_pos.is_some_and(in_reply)) {
            chat.quote_anchor.selecting = true;
        }
        if chat.quote_anchor.selecting {
            if let Some(p) = latest_pos {
                chat.quote_anchor.pos = Some(p);
            }
            chat.quote_anchor.just_released = true;
            ctx.request_repaint();
        }
    }
    if ui_kit::Menu::any_open(ctx) {
        chat.quote_anchor.button_rect = None;
        return;
    }
    let has_selection = ctx.plugin::<egui::text_selection::LabelSelectionState>().lock().has_selection();
    let quote_text = if chat.quote_anchor.pressing_button {
        chat.quote_anchor.latched_text.clone()
    } else if !primary_down && chat.quote_anchor.selecting {
        if let Some(selected) = ui_kit::selected_label_text(ctx).filter(|s| !s.trim().is_empty()) {
            chat.quote_anchor.just_released = false;
            chat.quote_anchor.latched_text = Some(selected.clone());
            Some(selected)
        } else if chat.quote_anchor.just_released || has_selection {
            chat.quote_anchor.just_released = false;
            ctx.request_repaint();
            None
        } else {
            chat.quote_anchor.clear();
            None
        }
    } else if !primary_down && has_selection && (press_origin.is_some_and(in_reply) || latest_pos.is_some_and(in_reply)) {
        if let Some(selected) = ui_kit::selected_label_text(ctx).filter(|s| !s.trim().is_empty()) {
            chat.quote_anchor.selecting = true;
            chat.quote_anchor.latched_text = Some(selected.clone());
            if chat.quote_anchor.pos.is_none() {
                chat.quote_anchor.pos = latest_pos.or(press_origin);
            }
            Some(selected)
        } else {
            None
        }
    } else {
        None
    };
    let Some(quote_text) = quote_text else {
        if !chat.quote_anchor.pressing_button {
            chat.quote_anchor.button_rect = None;
        }
        return;
    };
    let t = Tokens::get();
    let bounds = chat.panel_rect.unwrap_or_else(|| ctx.content_rect()).shrink(4.0);
    let size = chat.quote_anchor.button_size.unwrap_or(vec2(104.0, 32.0));
    let anchor = chat.quote_anchor.pos.unwrap_or(bounds.center());
    let x = (anchor.x - size.x * 0.5).clamp(bounds.left(), (bounds.right() - size.x).max(bounds.left()));
    let above = anchor.y - size.y - 8.0;
    let y = if above >= bounds.top() { above } else { (anchor.y + 8.0).clamp(bounds.top(), (bounds.bottom() - size.y).max(bounds.top())) };
    let pos = pos2(x, y);
    let area = ui_kit::Container::new(ctx, Surface::Viewport)
        .area(Id::unique("sc_agent_chat_quote_popup"))
        .movable(false)
        .default_size(size)
        .constrain_to(bounds)
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            ui_kit::scope(ui, |ui| {
                ui.spacing_mut().button_padding = vec2(14.0, 7.0);
                ui_kit::button(ui, RichText::new(format!("“ {}", tr!("ui.agent_chat_quote"))).size(t.font_heading).semibold(), ui_kit::Button::Normal)
            })
        });
    let resp = area.inner;
    chat.quote_anchor.button_rect = Some(resp.rect);
    chat.quote_anchor.button_size = Some(resp.rect.size());
    solidcraft_ui_registry::publish_rect("agent_chat:quote_selection", resp.rect);
    solidcraft_ui_registry::publish_handle("agent_chat:quote_selection", resp.rect.center());
    if resp.clicked() {
        ctx.plugin::<egui::text_selection::LabelSelectionState>().lock().clear_selection();
        chat.quote_anchor.clear();
        chat.actions.push(PanelAction::QuoteSelection { text: quote_text });
    } else if !primary_down && chat.quote_anchor.pressing_button {
        chat.quote_anchor.clear();
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn transcript_body(chat: &mut AgentChat, view: &PanelView, ui: &mut egui::Ui) -> f32 {
    // Select All and Copy of the whole conversation, read before its labels see the keys.
    super::select_all::handle(chat, ui.ctx());
    let top = ui.cursor().top();
    if let Some(stage) = chat.current_stage() {
        let t = Tokens::get();
        let label = tr!("ui.agent_chat_current_stage", step = stage);
        inset(ui, |ui| {
            let line = ui
                .add(egui::Label::new(RichText::new(&label).color(t.text_dim).size(t.font_small)).truncate().selectable(false))
                .backing_on_hover_text(&label);
            solidcraft_ui_registry::publish_rect("agent_chat:current_stage", line.rect);
        });
    }
    let stage_height = ui.cursor().top() - top;
    let margin = Tokens::get().space_12 as i8;
    let height = ui.available_height();
    // The height inside the margins, less a point so rounding never shows a scroll bar.
    let room = (height - 2.0 * f32::from(margin) - 1.0).max(0.0);
    let mut prose_rects = Vec::new();
    let conversation = egui::ScrollArea::vertical()
        .id_salt("sc_agent_chat_scroll")
        .min_scrolled_height(0.0)
        .max_height(height)
        .auto_shrink([false, false])
        .stick_to_bottom(true)
        .show(ui, |ui| {
            egui::Frame::NONE.inner_margin(egui::Margin::same(margin)).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = Tokens::get().space_10;
                prose_rects = conversation(chat, view, ui, room);
            });
            // Last, so the scroll goes to this area and not to one nested in the conversation.
            scroll_while_selecting(ui);
        });
    solidcraft_ui_registry::publish_rect("agent_chat:conversation", conversation.inner_rect);
    quote_selection_overlay(chat, ui, &prose_rects);
    stage_height + conversation.content_size.y
}

#[cfg(not(target_arch = "wasm32"))]
fn finish_composer(chat: &mut AgentChat, outcome: ComposerOutcome) {
    let ComposerOutcome { send_clicked, stop_clicked, enter, steer, esc, no_agent, locked, .. } = outcome;
    if esc || stop_clicked {
        chat.actions.push(PanelAction::Cancel);
    }
    if no_agent || locked {
        // Preserve the draft: setup can finish without the composer sending or losing words.
        return;
    }
    // A message waits for files still being read, and files alone make a message.
    let reading = !chat.loading.is_empty();
    let something = !chat.input.trim().is_empty() || !chat.attachments.is_empty();
    if reading {
        // Enter waits with the button.
    } else if (send_clicked || enter || steer) && something {
        let text = std::mem::take(&mut chat.input).trim_end_matches('\n').to_string();
        chat.actions.push(PanelAction::Send { text, steer });
    } else if steer {
        // Nothing typed: Ctrl+Enter sends what is already queued.
        chat.actions.push(PanelAction::SendNow);
    }
}

/// Whether any connection / warning / auth status control needs to appear above the transcript.
/// Harness, model, effort, mode, and harness-specific options live in the composer model selector.
#[cfg(not(target_arch = "wasm32"))]
fn has_top_status_controls(chat: &AgentChat, view: &PanelView) -> bool {
    let starting = chat.state() == State::Starting;
    view.model_warning.is_some() || starting || !chat.state().running() || (chat.state().shows_auth_status() && chat.auth_status.is_some())
}

/// Compact top-of-panel status controls shown only when disconnected, connecting, warning, or authenticating.
#[cfg(not(target_arch = "wasm32"))]
fn top_status_controls(chat: &mut AgentChat, view: &PanelView, ui: &mut egui::Ui) {
    let t = Tokens::get();
    if let Some(warning) = &view.model_warning {
        ui.add(egui::Label::new(RichText::new(warning).color(t.warning).size(t.font_small)).wrap());
    }
    let starting = chat.state() == State::Starting;
    if starting || !chat.state().running() {
        ui.horizontal(|ui| {
            let b = if starting {
                ui_kit::button(ui, tr!("ui.agent_chat_stop"), ui_kit::Button::Normal).backing_on_hover_text(tr!("ui.agent_chat_stop_tip"))
            } else {
                let label = if chat.state() == State::Failed { "ui.agent_chat_retry" } else { "ui.agent_chat_connect" };
                ui_kit::button(ui, tr_by_id(label), ui_kit::Button::Normal)
            };
            solidcraft_ui_registry::publish_handle("agent_chat:connect", b.rect.center());
            if b.clicked() {
                chat.actions.push(if starting { PanelAction::Disconnect } else { PanelAction::Connect });
            }
        });
    }
    if chat.state().shows_auth_status()
        && let Some(a) = &chat.auth_status
    {
        ui.label(RichText::new(a).color(t.text_dim).size(solidcraft_theme::Tokens::get().font_small));
    }
}

/// Classic top switcher strip kept behind `agent_legacy_header_controls` (`false` by default).
#[cfg(not(target_arch = "wasm32"))]
fn switcher(chat: &mut AgentChat, view: &PanelView, ui: &mut egui::Ui) {
    let t = Tokens::get();
    let all = &view.agents;
    let current = view.current.clone();
    // An advertised (even empty) config list replaces the older ACP model/mode pickers.
    let modern = chat.config_options.is_some();
    ui.horizontal_wrapped(|ui| {
        let label = current.as_ref().map_or_else(
            || tr_by_id(if chat.detecting.is_some() { "ui.agent_chat_detecting" } else { "ui.agent_chat_none_found_short" }).to_string(),
            |e| e.name.clone(),
        );
        let models = !modern && chat.models_shown();
        let providers = if models { chat.model_providers() } else { Vec::new() };
        let mode_name = (!modern && !chat.modes.is_empty())
            .then(|| chat.modes.iter().find(|(id, _)| *id == chat.mode).map_or_else(|| chat.mode.clone(), |(_, n)| n.clone()));
        let mode_width = mode_name.as_deref().map(|name| picker_width(ui, name));
        let w = (ui.available_width() - mode_width.map_or(4.0, |m| m + 46.0) - if models { 146.0 } else { 0.0 }).clamp(90.0, 260.0);
        let mut picked: Option<String> = None;
        let mut add = false;
        let combo = ui
            .allocate_ui(vec2(w, t.control_height), |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                ui_kit::dropdown_menu(ui, "sc_agent_switch", &label, |ui| {
                    for e in all {
                        let sel = current.as_ref().is_some_and(|c| c.id == e.id);
                        let r = ui_kit::list_picker(ui, &e.id, &e.name, sel).backing_on_hover_text(format!("{} {}", e.detail(), e.login));
                        solidcraft_ui_registry::publish_handle(&format!("agent_chat:agent:{}", e.id), r.rect.center());
                        if r.clicked() {
                            picked = Some(e.id.clone());
                        }
                    }
                    ui.separator();
                    if ui_kit::list_picker(ui, "add", tr!("ui.ai_add_agent"), false).clicked() {
                        add = true;
                    }
                    if ui_kit::list_picker(ui, "settings", tr!("ui.ai_settings"), false).clicked() {
                        chat.actions.push(PanelAction::OpenSettings);
                    }
                })
            })
            .inner;
        solidcraft_ui_registry::publish_rect("agent_chat:switcher", combo.rect);
        solidcraft_ui_registry::publish_handle("agent_chat:switcher", combo.rect.center());
        combo.backing_on_hover_text(tr!("ui.ai_switch_tip"));
        if add {
            chat.actions.push(PanelAction::AddAgent);
        }
        if let Some(id) = picked
            && current.as_ref().is_none_or(|c| c.id != id)
        {
            chat.actions.push(PanelAction::SwitchAgent(id));
        }
        // The agent's own modes (ACP `modes`): its own tools follow them.
        if let (Some(cur), Some(width)) = (mode_name, mode_width) {
            let modes = chat.modes.clone();
            let mut pick: Option<String> = None;
            let r = ui
                .allocate_ui(vec2(width, t.control_height), |ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                    ui_kit::dropdown_menu(ui, "sc_agent_mode", &cur, |ui| {
                        for (id, name) in &modes {
                            if ui_kit::list_picker(ui, id, name, *id == chat.mode).clicked() {
                                pick = Some(id.clone());
                            }
                        }
                    })
                })
                .inner;
            solidcraft_ui_registry::publish_rect("agent_chat:mode", r.rect);
            solidcraft_ui_registry::publish_handle("agent_chat:mode", r.rect.center());
            r.backing_on_hover_text(tr!("ui.ai_agent_mode_tip"));
            if let Some(m) = pick {
                chat.actions.push(PanelAction::SetMode(m));
            }
        }
        // The agent's models (ACP `models`, or an endpoint's list): shown only when it reports some.
        if models {
            // Models from several providers fold under their providers inside the picker, the
            // current model's provider open.
            let list = chat.grouped_models();
            let open = chat.shown_provider().filter(|_| !providers.is_empty());
            let cur = list.iter().find(|(m, _, _, _)| m.id == chat.model).map_or_else(|| chat.model.clone(), |(_, name, _, _)| name.clone());
            let width = picker_width(ui, &cur);
            let choices: Vec<ui_kit::SearchChoice<'_>> = list
                .iter()
                .map(|(m, name, group, tip)| ui_kit::SearchChoice { value: &m.id, label: name, tip, group: group.as_deref(), ..Default::default() })
                .collect();
            let custom = chat.custom_models_accepted();
            let picker = ui
                .allocate_ui(vec2(width, t.control_height), |ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                    ui_kit::search_picker(
                        ui,
                        ui_kit::SearchPicker {
                            id: "sc_agent_model",
                            handles: "agent_chat:model",
                            current: &cur,
                            current_value: &chat.model,
                            hint: super::model_search_hint(custom),
                            choices: &choices,
                            custom,
                            note: chat.models_note.as_deref(),
                            open_group: open.as_deref(),
                            enabled: true,
                            ..Default::default()
                        },
                    )
                })
                .inner;
            picker.response.backing_on_hover_text(tr!("ui.agent_chat_model_tip"));
            match picker.inner {
                Some(ui_kit::Picked::Listed(m)) => chat.actions.push(PanelAction::SetModel(m)),
                Some(ui_kit::Picked::Custom(m)) => chat.actions.push(PanelAction::SetCustomModel(m)),
                None => {}
            }
        }
    });
    if let Some(warning) = &view.model_warning {
        ui.add(egui::Label::new(RichText::new(warning).color(t.warning).size(t.font_small)).wrap());
    }
    if let Some(options) = chat.config_options.clone() {
        config_selects(chat, ui, &options);
    } else if let Some(entry) = current.as_ref() {
        service_tier_picker(chat, ui, entry);
    }
    let starting = chat.state() == State::Starting;
    if starting || !chat.state().running() {
        ui.horizontal(|ui| {
            let b = if starting {
                ui_kit::button(ui, tr!("ui.agent_chat_stop"), ui_kit::Button::Normal).backing_on_hover_text(tr!("ui.agent_chat_stop_tip"))
            } else {
                let label = if chat.state() == State::Failed { "ui.agent_chat_retry" } else { "ui.agent_chat_connect" };
                ui_kit::button(ui, tr_by_id(label), ui_kit::Button::Normal)
            };
            solidcraft_ui_registry::publish_handle("agent_chat:connect", b.rect.center());
            if b.clicked() {
                chat.actions.push(if starting { PanelAction::Disconnect } else { PanelAction::Connect });
            }
        });
    }
    if chat.state().shows_auth_status()
        && let Some(a) = &chat.auth_status
    {
        ui.label(RichText::new(a).color(t.text_dim).size(solidcraft_theme::Tokens::get().font_small));
    }
}

#[cfg(not(target_arch = "wasm32"))]
const FLATPAK_OVERRIDE: &str = "flatpak override --user io.tangencylabs.solidcraft --filesystem=~/.nvm:ro --filesystem=~/.local/bin:ro --filesystem=~/.local/share/claude:ro --filesystem=~/.claude --filesystem=~/.claude.json --share=network";

/// The strictly confined Snap can neither see nor start the agents installed on the computer, and
/// no permission the user can grant changes that (#1458).
#[cfg(not(target_arch = "wasm32"))]
fn snap() -> bool {
    crate::update::is_snap(&|k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty()))
}

/// A sandbox hides the agents installed on the computer, so an empty list says why.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn sandboxed() -> bool {
    std::env::var_os("FLATPAK_ID").is_some() || snap()
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn no_agents_message() -> String {
    if std::env::var_os("FLATPAK_ID").is_some() {
        tr!("ui.agent_chat_flatpak_none_found")
    } else if snap() {
        tr!("ui.agent_chat_snap_none_found")
    } else {
        tr!("ui.agent_chat_none_found")
    }
    .to_string()
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn no_agents(ui: &mut egui::Ui) {
    let flatpak = std::env::var_os("FLATPAK_ID").is_some();
    let style = if sandboxed() { ui_kit::Text::Report("none", false) } else { ui_kit::Text::Note("none") };
    ui_kit::text(ui, &no_agents_message(), style);
    if flatpak {
        // The Copy button comes before the long command so it shows without scrolling.
        let copy = ui_kit::button(ui, tr!("ui.agent_chat_copy"), ui_kit::Button::Small);
        solidcraft_ui_registry::publish_handle("agent_chat:flatpak_override", copy.rect.center());
        if copy.clicked() {
            ui.ctx().copy_text(FLATPAK_OVERRIDE.to_string());
        }
        ui_kit::text(ui, FLATPAK_OVERRIDE, ui_kit::Text::Report("flatpak_override", false));
    }
}

/// The width of a provider or model picker: its label's, from the usual picker width up to 200
/// points and never wider than the panel, so a short name is read whole and a long one truncates.
#[cfg(not(target_arch = "wasm32"))]
fn picker_width(ui: &egui::Ui, label: &str) -> f32 {
    let t = Tokens::get();
    let label: String = label.chars().take(64).collect();
    let text = ui.painter().layout_no_wrap(label, egui::FontId::proportional(t.font_label), t.text).size().x + 34.0;
    let most = ui.max_rect().width().clamp(t.form_label_width, 200.0);
    text.clamp(t.form_label_width, most)
}

#[cfg(not(target_arch = "wasm32"))]
fn service_tier_picker(chat: &mut AgentChat, ui: &mut egui::Ui, entry: &agents::Entry) {
    let tiers = entry.service_tiers();
    if tiers.is_empty() {
        return;
    }
    let current = chat.service_tier(entry);
    let label = tr!("ui.agent_chat_service_tier_value", tier = current.label());
    let width = picker_width(ui, &label).min(ui.available_width());
    let response = ui_kit::bounded_dropdown_menu(ui, "sc_agent_service_tier", &label, width, |ui| {
        for &tier in tiers {
            let choice = ui_kit::list_picker(ui, tier.id(), tier.label(), tier == current);
            solidcraft_ui_registry::publish_handle(&format!("agent_chat:service_tier:{}", tier.id()), choice.rect.center());
            if choice.clicked() && tier != current {
                chat.actions.push(PanelAction::SetServiceTier(tier));
            }
        }
    });
    solidcraft_ui_registry::publish_target("agent_chat:service_tier", response.rect);
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(egui::Role::ComboBox, ui.is_enabled(), tr!("ui.agent_chat_service_tier"));
        info.current_text_value = Some(current.label().to_owned());
        info
    });
    response.backing_on_hover_text(format!("{label}\n{}", tr!("ui.agent_chat_service_tier_tip")));
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn is_service_tier_option(option: &acp::ConfigOption) -> bool {
    matches!(option.category.as_str(), "speed" | "service_tier" | "service-tier")
        || (option.category.is_empty() && matches!(option.id.as_str(), "service_tier" | "service-tier"))
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn config_choice_name<'a>(option: &acp::ConfigOption, choice: &'a acp::ConfigChoice) -> &'a str {
    // Codex ACP's fast-mode select advertises On and Off but expects those choices by ID.
    match (option.category.as_str(), option.id.as_str(), choice.value.as_str()) {
        ("speed", "fast-mode", "off") => tr!("ui.standard"),
        ("speed", "fast-mode", "on") => agents::ServiceTier::Fast.label(),
        _ => &choice.name,
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn config_value<'a>(option: &'a acp::ConfigOption, current: Option<&'a acp::ConfigChoice>) -> &'a str {
    current.map_or(option.current_value.as_str(), |choice| config_choice_name(option, choice))
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn config_name(option: &acp::ConfigOption) -> &str {
    if option.name.is_empty() { &option.id } else { &option.name }
}

/// "Name · value", so each picker says what it sets.
#[cfg(not(target_arch = "wasm32"))]
fn config_button_label(option: &acp::ConfigOption, current: Option<&acp::ConfigChoice>) -> String {
    let selected = config_value(option, current);
    if is_service_tier_option(option) {
        tr!("ui.agent_chat_service_tier_value", tier = selected)
    } else {
        format!("{} · {selected}", config_name(option))
    }
}

/// The most characters of a picker's label that are shown.
#[cfg(not(target_arch = "wasm32"))]
const CONFIG_LABEL_CHARS: usize = 64;

/// An agent's select options are authoritative. Compact value pickers share a strip below the
/// agent switcher; only a narrow chat wraps them, rather than spending two full rows per option.
#[cfg(not(target_arch = "wasm32"))]
fn config_selects(chat: &mut AgentChat, ui: &mut egui::Ui, options: &[acp::ConfigOption]) {
    let t = Tokens::get();
    let pending = chat.config_pending;
    let strip_width = ui.available_width().min(ui.max_rect().width()).max(0.0);
    let mut row = Vec::new();
    let mut used = 0.0;
    for option in options {
        let current = option.options.iter().find(|choice| choice.value == option.current_value);
        let label = config_button_label(option, current);
        let preview = compact_text(&label, CONFIG_LABEL_CHARS);
        let preferred = ui.painter().layout_no_wrap(preview, egui::FontId::proportional(t.font_label), t.text).size().x + 34.0;
        // A long label takes a row to itself before its value is cut.
        let width = preferred.clamp(76.0, strip_width.max(76.0));
        let spacing = if row.is_empty() { 0.0 } else { ui.spacing().item_spacing.x };
        if !row.is_empty() && used + spacing + width > strip_width {
            ui.horizontal(|ui| {
                for (option, width) in row.drain(..) {
                    config_select(chat, ui, option, width, pending);
                }
            });
            used = 0.0;
        }
        used += if used == 0.0 { width } else { spacing + width };
        row.push((option, width));
    }
    if !row.is_empty() {
        ui.horizontal(|ui| {
            for (option, width) in row {
                config_select(chat, ui, option, width, pending);
            }
        });
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn config_select(chat: &mut AgentChat, ui: &mut egui::Ui, option: &acp::ConfigOption, width: f32, pending: bool) {
    let t = Tokens::get();
    let current = option.options.iter().find(|choice| choice.value == option.current_value);
    let label = config_button_label(option, current);
    // Bound both the measurement and the visible label: agent-provided text may be huge.
    // Width follows the current value, leaving short choices room to sit on one line.
    let font = egui::FontId::proportional(t.font_label);
    let mut chars = CONFIG_LABEL_CHARS;
    let displayed = loop {
        let text = compact_text(&label, chars);
        if chars == 1 || ui.painter().layout_no_wrap(text.clone(), font.clone(), t.text).size().x <= width - 36.0 {
            break text;
        }
        chars -= 1;
    };
    let name = config_name(option);
    let service_tier = is_service_tier_option(option);
    let tip = [label.as_str(), option.description.as_str(), current.map_or("", |choice| choice.description.as_str())]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let mut picked = None;
    let enabled = !pending && !option.options.is_empty();
    let handles = format!("agent_chat:config:{}", option.id);
    let response = if option.category == "model" {
        let choices: Vec<ui_kit::SearchChoice<'_>> = option
            .options
            .iter()
            .map(|choice| ui_kit::SearchChoice {
                value: &choice.value,
                label: &choice.name,
                tip: &choice.description,
                group: choice.group.as_deref(),
                ..Default::default()
            })
            .collect();
        let id = format!("sc_agent_config:{}", option.id);
        let picker = ui
            .allocate_ui(vec2(width, t.control_height), |ui| {
                ui_kit::search_picker(
                    ui,
                    ui_kit::SearchPicker {
                        id: &id,
                        handles: &handles,
                        current: &displayed,
                        current_value: &option.current_value,
                        hint: super::model_search_hint(true),
                        choices: &choices,
                        custom: true,
                        note: None,
                        open_group: None,
                        enabled,
                        ..Default::default()
                    },
                )
            })
            .inner;
        picked = picker.inner;
        // Under the names every kind of agent's model picker goes by.
        let rows = format!("{handles}:");
        for (name, at) in solidcraft_ui_registry::handles(&rows) {
            if let Some(row) = name.strip_prefix(&rows) {
                solidcraft_ui_registry::publish_handle(&format!("agent_chat:model:{row}"), at);
            }
        }
        solidcraft_ui_registry::publish_target("agent_chat:model", picker.response.rect);
        picker.response
    } else {
        let response = ui
            .add_enabled_ui(enabled, |ui| {
                ui.allocate_ui(vec2(width, t.control_height), |ui| {
                    ui_kit::dropdown_menu(ui, ("sc_agent_config", &option.id), &displayed, |ui| {
                        let mut previous_group: Option<&str> = None;
                        for choice in &option.options {
                            let group = choice.group.as_deref().filter(|g| !g.is_empty());
                            if let Some(group) = group
                                && previous_group != Some(group)
                            {
                                ui.label(RichText::new(compact_text(group, 32)).color(t.text_dim).size(t.font_small)).backing_on_hover_text(group);
                            }
                            previous_group = group;
                            let name = config_choice_name(option, choice);
                            let row = ui_kit::list_picker(ui, &choice.value, &compact_text(name, 32), choice.value == option.current_value);
                            let row = row.backing_on_hover_text(
                                [name, choice.description.as_str()].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n"),
                            );
                            solidcraft_ui_registry::publish_handle(&format!("{handles}:{}", choice.value), row.rect.center());
                            if row.clicked() {
                                picked = Some(ui_kit::Picked::Listed(choice.value.clone()));
                            }
                        }
                    })
                })
                .inner
            })
            .inner;
        solidcraft_ui_registry::publish_target(&handles, response.rect);
        if option.category == "mode" {
            solidcraft_ui_registry::publish_handle("agent_chat:mode", response.rect.center());
        }
        response
    };
    response.widget_info(|| {
        if service_tier {
            egui::WidgetInfo::labeled(egui::Role::ComboBox, enabled, label.as_str())
        } else {
            egui::WidgetInfo::labeled(egui::Role::ComboBox, enabled, format!("{name}: {}", config_value(option, current)))
        }
    });
    response.backing_on_hover_text(tip);
    match picked {
        Some(ui_kit::Picked::Listed(value)) => chat.actions.push(PanelAction::SetConfigOption { id: option.id.clone(), value }),
        Some(ui_kit::Picked::Custom(value)) => chat.actions.push(PanelAction::SetCustomModel(value)),
        None => {}
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn compact_text(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let short: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() { format!("{short}…") } else { short }
}

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod config_ui_tests {
    use super::*;

    fn option(id: &str, category: &str, choices: &[(&str, &str, Option<&str>)]) -> acp::ConfigOption {
        acp::ConfigOption {
            id: id.into(),
            name: id.into(),
            description: format!("Choose {id}"),
            category: category.into(),
            current_value: choices.first().map_or("", |choice| choice.0).into(),
            options: choices
                .iter()
                .map(|(value, name, group)| acp::ConfigChoice {
                    value: (*value).into(),
                    name: (*name).into(),
                    description: format!("Description for {name}"),
                    group: group.map(str::to_owned),
                })
                .collect(),
        }
    }

    fn draw_switcher(app: &mut SolveApp, ctx: &egui::Context, width: f32) {
        draw_switcher_with_events(app, ctx, width, vec![]);
    }

    fn draw_switcher_with_events(app: &mut SolveApp, ctx: &egui::Context, width: f32, events: Vec<egui::Event>) {
        solidcraft_ui_registry::clear_handles();
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 700.0));
        let view = PanelView::of(app, ctx);
        ctx.run_ui(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |ui| {
            ui.allocate_ui(vec2(width - 16.0, 600.0), |ui| {
                ui_kit::scope(ui, |ui| switcher(&mut app.agent_chat, &view, ui));
            });
        })
        .textures_delta
        .clear();
    }

    fn click_switcher_control(app: &mut SolveApp, ctx: &egui::Context, width: f32, handle: &str) {
        let pos = solidcraft_ui_registry::handle_at(handle).expect(handle);
        for pressed in [true, false] {
            let events = vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE },
            ];
            draw_switcher_with_events(app, ctx, width, events);
        }
        draw_switcher(app, ctx, width);
    }

    #[test]
    fn service_tier_picker_offers_endpoint_choices_and_dispatches_the_selection() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        app.preferences.agents.push(agents::AgentConfig {
            id: "api".into(),
            kind: agents::Kind::Api,
            base_url: "https://api.openai.com/v1".into(),
            openai_responses: true,
            ..Default::default()
        });
        let ctx = crate::fonts::test_context();
        for _ in 0..3 {
            draw_switcher(&mut app, &ctx, 280.0);
        }
        let rect = solidcraft_ui_registry::rect_of("agent_chat:service_tier").expect("endpoint tier control");
        assert!(rect.left() >= 0.0 && rect.right() <= 280.0);
        click_switcher_control(&mut app, &ctx, 280.0, "agent_chat:service_tier");
        assert!(solidcraft_ui_registry::handle_at("agent_chat:service_tier:default").is_some());
        assert!(solidcraft_ui_registry::handle_at("agent_chat:service_tier:fast").is_some());
        click_switcher_control(&mut app, &ctx, 280.0, "agent_chat:service_tier:ultrafast");
        let actions = std::mem::take(&mut app.agent_chat.actions);
        assert_eq!(actions, [PanelAction::SetServiceTier(agents::ServiceTier::Ultrafast)]);
        for action in actions {
            run(&mut app, &ctx, action);
        }
        let entry = agents::current(&app).expect("configured API endpoint");
        assert_eq!(app.agent_chat.service_tier(&entry), agents::ServiceTier::Ultrafast);

        app.preferences.agents[0].openai_responses = false;
        draw_switcher(&mut app, &ctx, 280.0);
        click_switcher_control(&mut app, &ctx, 280.0, "agent_chat:service_tier");
        assert!(solidcraft_ui_registry::handle_at("agent_chat:service_tier:fast").is_some());
        assert!(solidcraft_ui_registry::handle_at("agent_chat:service_tier:ultrafast").is_none());
    }

    #[test]
    fn acp_speed_picker_keeps_the_advertised_wire_ids() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        let fast_mode = option("fast-mode", "speed", &[("off", "Off", None), ("on", "On", None)]);
        assert_eq!(config_choice_name(&fast_mode, &fast_mode.options[0]), tr!("ui.standard"));
        assert_eq!(config_choice_name(&fast_mode, &fast_mode.options[1]), agents::ServiceTier::Fast.label());
        app.agent_chat.config_options = Some(vec![fast_mode]);
        let ctx = crate::fonts::test_context();
        for _ in 0..3 {
            draw_switcher(&mut app, &ctx, 280.0);
        }
        assert!(solidcraft_ui_registry::handle_at("agent_chat:service_tier").is_none());
        click_switcher_control(&mut app, &ctx, 280.0, "agent_chat:config:fast-mode");
        click_switcher_control(&mut app, &ctx, 280.0, "agent_chat:config:fast-mode:on");
        assert_eq!(app.agent_chat.actions, [PanelAction::SetConfigOption { id: "fast-mode".into(), value: "on".into() }]);
    }

    #[test]
    fn config_pickers_say_what_they_set() {
        let mut effort = option("effort", "thought_level", &[("medium", "Medium", None)]);
        effort.name = "Effort".into();
        assert_eq!(config_button_label(&effort, effort.options.first()), "Effort · Medium");
        // An agent that sends no name, or a value it does not list.
        effort.name.clear();
        effort.current_value = "turbo".into();
        assert_eq!(config_button_label(&effort, None), "effort · turbo");
        let tier = option("service_tier", "service_tier", &[("fast", "Fast", None)]);
        assert_eq!(config_button_label(&tier, tier.options.first()), tr!("ui.agent_chat_service_tier_value", tier = "Fast"));
    }

    #[test]
    fn config_options_share_one_row_when_they_fit_and_wrap_without_legacy_duplicates() {
        assert_eq!(compact_text("Énergie très élevée", 7), "Énergie…");
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        // Make legacy provider/model pickers eligible so their absence is meaningful.
        app.agent_chat.state = Some(State::Ready);
        app.agent_chat.modes = vec![("legacy".into(), "Legacy mode".into())];
        app.agent_chat.models = vec![
            acp::ModelInfo { id: "old".into(), name: "North · Old model".into(), description: String::new() },
            acp::ModelInfo { id: "other".into(), name: "South · Other model".into(), description: String::new() },
        ];
        assert!(models_shown(&app));
        assert_eq!(model_providers(&app).len(), 2);
        app.agent_chat.config_options = Some(vec![
            option(
                "engine",
                "model",
                &[("fast", "Énergie très élevée pour une conception détaillée", Some("Standard")), ("large", "Large", Some("Advanced"))],
            ),
            option("thought", "thought_level", &[("low", "Max", None), ("high", "High", None)]),
            option("workflow", "mode", &[("plan", "Build", None)]),
        ]);
        let ctx = crate::fonts::test_context();
        draw_switcher(&mut app, &ctx, 760.0);
        let at = |name| solidcraft_ui_registry::handle_at(name).expect("config picker handle");
        let agent = at("agent_chat:switcher");
        let model = at("agent_chat:config:engine");
        let effort = at("agent_chat:config:thought");
        let mode = at("agent_chat:config:workflow");
        assert!(agent.y < model.y && (model.y - effort.y).abs() < 2.0 && (effort.y - mode.y).abs() < 2.0);
        assert!(model.x < effort.x && effort.x < mode.x && mode.x < 760.0);
        assert_eq!(at("agent_chat:model"), model);
        assert_eq!(at("agent_chat:mode"), mode);
        assert_eq!(solidcraft_ui_registry::handles("agent_chat:mode").iter().filter(|(name, _)| name == "agent_chat:mode").count(), 1);
        assert_eq!(solidcraft_ui_registry::handles("agent_chat:model").iter().filter(|(name, _)| name == "agent_chat:model").count(), 1);
        assert!(solidcraft_ui_registry::handle_at("agent_chat:provider").is_none());
        assert!(solidcraft_ui_registry::handle_at("agent_chat:model:old").is_none());
        assert!(solidcraft_ui_registry::handle_at("agent_chat:model:other").is_none());

        draw_switcher(&mut app, &ctx, 280.0);
        let model = at("agent_chat:config:engine");
        let effort = at("agent_chat:config:thought");
        let mode = at("agent_chat:config:workflow");
        assert!(model.y < effort.y && (effort.y - mode.y).abs() < 2.0, "only the long model needs its own line: {model:?}, {effort:?}, {mode:?}");
        for id in ["engine", "thought", "workflow"] {
            let rect = solidcraft_ui_registry::rect_of(&format!("agent_chat:config:{id}")).expect("config control bounds");
            assert!(rect.left() >= 0.0 && rect.right() <= 280.0, "{id} exceeds the narrow panel: {rect:?}");
        }

        app.agent_chat.config_options = Some(vec![option("engine", "model", &[("fast", "Fast", None)])]);
        app.agent_chat.config_pending = true;
        draw_switcher(&mut app, &ctx, 280.0);
        assert!(solidcraft_ui_registry::handle_at("agent_chat:config:engine").is_some());
        assert!(solidcraft_ui_registry::handle_at("agent_chat:config:thought").is_none());
        assert!(solidcraft_ui_registry::handle_at("agent_chat:config:workflow").is_none());
        assert!(solidcraft_ui_registry::handle_at("agent_chat:switcher").is_some());

        app.agent_chat.config_options = Some(vec![]);
        draw_switcher(&mut app, &ctx, 280.0);
        assert!(solidcraft_ui_registry::handle_at("agent_chat:switcher").is_some());
        assert!(solidcraft_ui_registry::handle_at("agent_chat:config:engine").is_none());
        assert!(solidcraft_ui_registry::handle_at("agent_chat:mode").is_none());
        assert!(solidcraft_ui_registry::handle_at("agent_chat:provider").is_none());
        assert!(solidcraft_ui_registry::handle_at("agent_chat:model").is_none());
    }

    #[test]
    fn composer_model_catalog_aggregates_harnesses_and_respects_visible_models() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        app.preferences.agents.push(agents::AgentConfig {
            id: "claude".into(),
            name: "Claude Code".into(),
            kind: agents::Kind::Acp,
            command: "claude --acp".into(),
            ..Default::default()
        });
        app.preferences.agents.push(agents::AgentConfig {
            id: "codex".into(),
            name: "Codex".into(),
            kind: agents::Kind::Acp,
            command: "codex --acp".into(),
            ..Default::default()
        });
        app.preferences.agent_model_cache.insert(
            "claude".into(),
            vec![
                agents::CachedAgentModel { id: "claude-opus-4-6".into(), name: "Claude Opus 4.6".into(), description: String::new() },
                agents::CachedAgentModel { id: "claude-sonnet-4-6".into(), name: "Claude Sonnet 4.6".into(), description: String::new() },
            ],
        );
        app.preferences.agent_config_cache.insert(
            "claude".into(),
            vec![
                acp::ConfigOption {
                    id: "mode".into(),
                    name: "Mode".into(),
                    description: "Session permission mode".into(),
                    category: "mode".into(),
                    current_value: "auto".into(),
                    options: vec![
                        acp::ConfigChoice { value: "default".into(), name: "Manual".into(), description: String::new(), group: None },
                        acp::ConfigChoice { value: "acceptEdits".into(), name: "Accept edits".into(), description: String::new(), group: None },
                        acp::ConfigChoice { value: "plan".into(), name: "Plan".into(), description: String::new(), group: None },
                        acp::ConfigChoice { value: "auto".into(), name: "Auto".into(), description: String::new(), group: None },
                    ],
                },
                option("effort", "thought_level", &[("default", "Default", None), ("low", "Low", None), ("high", "High", None)]),
                acp::ConfigOption {
                    id: "fast".into(),
                    name: "Fast mode".into(),
                    description: "Faster responses on supported models".into(),
                    category: "model_config".into(),
                    current_value: "off".into(),
                    options: vec![
                        acp::ConfigChoice { value: "on".into(), name: "On".into(), description: String::new(), group: None },
                        acp::ConfigChoice { value: "off".into(), name: "Off".into(), description: String::new(), group: None },
                    ],
                },
                acp::ConfigOption {
                    id: "ultracode".into(),
                    name: "Ultracode".into(),
                    description: "Dynamic workflows on every task, at any effort level".into(),
                    category: "model_config".into(),
                    current_value: "off".into(),
                    options: vec![
                        acp::ConfigChoice { value: "on".into(), name: "On".into(), description: String::new(), group: None },
                        acp::ConfigChoice { value: "off".into(), name: "Off".into(), description: String::new(), group: None },
                    ],
                },
            ],
        );
        app.preferences.agent_model_cache.insert(
            "codex".into(),
            vec![
                agents::CachedAgentModel { id: "gpt-5.4".into(), name: "GPT-5.4".into(), description: String::new() },
                agents::CachedAgentModel { id: "gpt-5.4-mini".into(), name: "GPT-5.4 Mini".into(), description: String::new() },
            ],
        );
        app.preferences.agent_config_cache.insert(
            "codex".into(),
            vec![
                option("reasoning_effort", "thought_level", &[("medium", "Medium", None), ("xhigh", "Extra High", None)]),
                acp::ConfigOption {
                    id: "fast-mode".into(),
                    name: "Fast mode".into(),
                    description: "Priority speed".into(),
                    category: "speed".into(),
                    current_value: "off".into(),
                    options: vec![
                        acp::ConfigChoice { value: "off".into(), name: "Off".into(), description: String::new(), group: None },
                        acp::ConfigChoice { value: "on".into(), name: "On".into(), description: String::new(), group: None },
                    ],
                },
                acp::ConfigOption {
                    id: "mode".into(),
                    name: "Mode".into(),
                    description: String::new(),
                    category: "mode".into(),
                    current_value: "auto".into(),
                    options: vec![
                        acp::ConfigChoice { value: "read-only".into(), name: "Read Only".into(), description: String::new(), group: None },
                        acp::ConfigChoice { value: "auto".into(), name: "Auto".into(), description: String::new(), group: None },
                    ],
                },
            ],
        );
        app.preferences.agents.push(agents::AgentConfig {
            id: "openai".into(),
            name: "OpenAI".into(),
            kind: agents::Kind::Api,
            base_url: "https://api.openai.com/v1".into(),
            model: "gpt-5.4".into(),
            openai_responses: true,
            ..Default::default()
        });
        app.preferences.agents.push(agents::AgentConfig {
            id: "opencode".into(),
            name: "OpenCode".into(),
            kind: agents::Kind::Acp,
            command: "opencode acp".into(),
            ..Default::default()
        });
        app.preferences.agent_visible_models.insert("codex".into(), vec!["gpt-5.4".into()]);
        app.agent_chat.state = Some(State::Ready);
        app.agent_chat.running_id = "claude".into();
        app.agent_chat.model = "claude-opus-4-6".into();
        app.agent_chat.models = vec![
            acp::ModelInfo { id: "claude-opus-4-6".into(), name: "Claude Opus 4.6".into(), description: String::new() },
            acp::ModelInfo { id: "claude-sonnet-4-6".into(), name: "Claude Sonnet 4.6".into(), description: String::new() },
        ];
        app.agent_chat.config_options = Some(vec![
            acp::ConfigOption {
                id: "mode".into(),
                name: "Mode".into(),
                description: "Session permission mode".into(),
                category: "mode".into(),
                current_value: "auto".into(),
                options: vec![
                    acp::ConfigChoice { value: "default".into(), name: "Manual".into(), description: String::new(), group: None },
                    acp::ConfigChoice { value: "acceptEdits".into(), name: "Accept edits".into(), description: String::new(), group: None },
                    acp::ConfigChoice { value: "plan".into(), name: "Plan".into(), description: String::new(), group: None },
                    acp::ConfigChoice { value: "auto".into(), name: "Auto".into(), description: String::new(), group: None },
                ],
            },
            acp::ConfigOption {
                id: "effort".into(),
                name: "Effort".into(),
                description: String::new(),
                category: "thought_level".into(),
                current_value: "high".into(),
                options: vec![
                    acp::ConfigChoice { value: "default".into(), name: "Default".into(), description: String::new(), group: None },
                    acp::ConfigChoice { value: "low".into(), name: "Low".into(), description: String::new(), group: None },
                    acp::ConfigChoice { value: "high".into(), name: "High".into(), description: String::new(), group: None },
                ],
            },
            acp::ConfigOption {
                id: "fast".into(),
                name: "Fast mode".into(),
                description: "Faster responses on supported models".into(),
                category: "model_config".into(),
                current_value: "off".into(),
                options: vec![
                    acp::ConfigChoice { value: "on".into(), name: "On".into(), description: String::new(), group: None },
                    acp::ConfigChoice { value: "off".into(), name: "Off".into(), description: String::new(), group: None },
                ],
            },
            acp::ConfigOption {
                id: "ultracode".into(),
                name: "Ultracode".into(),
                description: "Dynamic workflows on every task, at any effort level".into(),
                category: "model_config".into(),
                current_value: "off".into(),
                options: vec![
                    acp::ConfigChoice { value: "on".into(), name: "On".into(), description: String::new(), group: None },
                    acp::ConfigChoice { value: "off".into(), name: "Off".into(), description: String::new(), group: None },
                ],
            },
            acp::ConfigOption {
                id: "agent".into(),
                name: "Agent".into(),
                description: "Sub-agent preset".into(),
                category: "model_config".into(),
                current_value: "default".into(),
                options: vec![
                    acp::ConfigChoice { value: "default".into(), name: "Default".into(), description: String::new(), group: None },
                    acp::ConfigChoice { value: "reviewer".into(), name: "CAD Reviewer".into(), description: String::new(), group: None },
                ],
            },
        ]);

        let catalog = super::composer_model_catalog(&app);
        assert_eq!(catalog.current_agent_id, "claude");
        assert_eq!(catalog.current_model_label, "Claude Opus 4.6");
        assert_eq!(catalog.current_effort_label.as_deref(), Some("High"));
        // "Default" is hidden from ACP effort choices when explicit levels exist.
        assert_eq!(catalog.entries[0].effort_choices.iter().map(|c| c.value.as_str()).collect::<Vec<_>>(), ["low", "high"]);
        // Claude (2) + Codex filtered (1) + OpenAI API (1) + OpenCode fallback (1) = 5 entries.
        assert_eq!(catalog.entries.len(), 5);
        assert!(catalog.entries[0].active);
        assert_eq!(catalog.entries[2].agent_id, "codex");
        assert_eq!(catalog.entries[2].model_id, "gpt-5.4");
        assert_eq!(catalog.entries[2].effort_choices.len(), 2);
        assert_eq!(catalog.entries[4].agent_id, "opencode");
        assert_eq!(catalog.entries[4].model_id, "");
        assert_eq!(catalog.entries[4].model_label, "OpenCode");
        // Options submenus are generated for ALL harnesses that expose non-model/non-effort options.
        assert_eq!(catalog.harness_options.iter().map(|o| o.agent_id.as_str()).collect::<Vec<_>>(), ["claude", "codex", "openai"]);
        let claude_opts = &catalog.harness_options[0];
        assert_eq!(claude_opts.toggles.iter().map(|t| t.option_id.as_str()).collect::<Vec<_>>(), ["fast", "ultracode"]);
        assert_eq!(claude_opts.selects.iter().map(|s| s.option_id.as_str()).collect::<Vec<_>>(), ["mode", "agent"]);
        assert_eq!(claude_opts.selects[0].current_label, "Auto");
        assert_eq!(claude_opts.selects[0].choices.len(), 4);
        let codex_opts = &catalog.harness_options[1];
        assert_eq!(codex_opts.toggles.iter().map(|t| t.option_id.as_str()).collect::<Vec<_>>(), ["fast-mode"]);
        assert_eq!(codex_opts.selects.iter().map(|s| s.option_id.as_str()).collect::<Vec<_>>(), ["mode"]);
        let openai_opts = &catalog.harness_options[2];
        assert!(openai_opts.toggles.is_empty());
        assert_eq!(openai_opts.selects.len(), 1);
        assert_eq!(openai_opts.selects[0].option_id, super::API_SERVICE_TIER_OPTION_ID);
        assert_eq!(openai_opts.selects[0].choices.len(), 3);
    }

    #[test]
    fn composer_two_row_layout_and_model_effort_popover_dispatch() {
        let ctx = crate::fonts::test_context();
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        app.agent_chat.detection = Some(discover::Detection::default());
        app.agent_chat.picking = Some(false);
        app.agent_chat.state = Some(State::Ready);
        app.preferences.agents.push(agents::AgentConfig {
            id: "claude".into(),
            name: "Claude Code".into(),
            kind: agents::Kind::Acp,
            command: "claude --acp".into(),
            ..Default::default()
        });
        app.preferences.agent_model_cache.insert(
            "claude".into(),
            vec![agents::CachedAgentModel { id: "claude-opus-4-6".into(), name: "Claude Opus 4.6".into(), description: String::new() }],
        );
        app.preferences.agent_config_cache.insert(
            "claude".into(),
            vec![
                acp::ConfigOption {
                    id: "mode".into(),
                    name: "Mode".into(),
                    description: "Session permission mode".into(),
                    category: "mode".into(),
                    current_value: "auto".into(),
                    options: vec![
                        acp::ConfigChoice { value: "default".into(), name: "Manual".into(), description: String::new(), group: None },
                        acp::ConfigChoice { value: "acceptEdits".into(), name: "Accept edits".into(), description: String::new(), group: None },
                        acp::ConfigChoice { value: "plan".into(), name: "Plan".into(), description: String::new(), group: None },
                        acp::ConfigChoice { value: "auto".into(), name: "Auto".into(), description: String::new(), group: None },
                    ],
                },
                option("effort", "thought_level", &[("default", "Default", None), ("low", "Low", None), ("high", "High", None)]),
                acp::ConfigOption {
                    id: "fast".into(),
                    name: "Fast mode".into(),
                    description: "Faster responses on supported models".into(),
                    category: "model_config".into(),
                    current_value: "off".into(),
                    options: vec![
                        acp::ConfigChoice { value: "on".into(), name: "On".into(), description: String::new(), group: None },
                        acp::ConfigChoice { value: "off".into(), name: "Off".into(), description: String::new(), group: None },
                    ],
                },
                acp::ConfigOption {
                    id: "ultracode".into(),
                    name: "Ultracode".into(),
                    description: "Dynamic workflows on every task, at any effort level".into(),
                    category: "model_config".into(),
                    current_value: "off".into(),
                    options: vec![
                        acp::ConfigChoice { value: "on".into(), name: "On".into(), description: String::new(), group: None },
                        acp::ConfigChoice { value: "off".into(), name: "Off".into(), description: String::new(), group: None },
                    ],
                },
            ],
        );
        app.agent_chat.running_id = "claude".into();
        app.agent_chat.model = "claude-opus-4-6".into();
        app.agent_chat.models = vec![acp::ModelInfo { id: "claude-opus-4-6".into(), name: "Claude Opus 4.6".into(), description: String::new() }];

        let view = PanelView::of(&mut app, &ctx);
        assert!(!has_top_status_controls(&app.agent_chat, &view), "connected healthy panel hides top dropdown strip");

        let prefs = AgentPanelPrefs { popped: false, window: None };
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 720.0));
        let run_frame = |app: &mut SolveApp, events: Vec<egui::Event>| {
            solidcraft_ui_registry::clear_handles();
            let view = PanelView::of(app, &ctx);
            let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |ui| {
                ui.set_width(420.0);
                ui_kit::scope(ui, |ui| composer(&mut app.agent_chat, &view, ui, State::Ready, &prefs));
            });
            out.textures_delta.clear();
        };

        for _ in 0..2 {
            run_frame(&mut app, vec![]);
        }
        let input_rect = solidcraft_ui_registry::rect_of("agent_chat:input").expect("composer input");
        let model_rect = solidcraft_ui_registry::rect_of("agent_chat:composer_model").expect("composer model button");
        let send_rect = solidcraft_ui_registry::rect_of("agent_chat:send").expect("composer send button");
        let box_rect = solidcraft_ui_registry::rect_of("agent_chat:composer_box").expect("composer box");
        let min_row_h = Tokens::get().control_height + Tokens::get().space_2;
        assert!(box_rect.height() >= min_row_h * 2.0, "two-row composer box must be at least 2x row height: {box_rect:?}");
        assert!(model_rect.top() >= input_rect.bottom(), "model button sits on bottom row below text input");
        assert!((model_rect.center().y - send_rect.center().y).abs() < 4.0, "model button aligns with send button on bottom row");
        assert!(!model_rect.intersects(send_rect), "model button never overlaps send");

        // Open the model popover by clicking the inline button.
        let btn_pos = model_rect.center();
        for pressed in [true, false] {
            run_frame(
                &mut app,
                vec![
                    egui::Event::PointerMoved(btn_pos),
                    egui::Event::PointerButton { pos: btn_pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE },
                ],
            );
        }
        run_frame(&mut app, vec![]);
        let row_pos = solidcraft_ui_registry::handle_at("agent_chat:composer_model_row:0").expect("model row in popover");
        let opts_pos = solidcraft_ui_registry::handle_at("agent_chat:composer_options_row:claude").expect("claude options category row");
        assert!(opts_pos.y > row_pos.y, "Claude Code options category sits below Anthropic models");

        // Hover the Claude Code category row to open its side submenu (Fast mode, Ultracode, Mode).
        run_frame(&mut app, vec![egui::Event::PointerMoved(opts_pos)]);
        run_frame(&mut app, vec![egui::Event::PointerMoved(opts_pos)]);
        let fast_pos = solidcraft_ui_registry::handle_at("agent_chat:composer_toggle:claude:fast").expect("fast mode toggle in options submenu");
        let ultra_pos =
            solidcraft_ui_registry::handle_at("agent_chat:composer_toggle:claude:ultracode").expect("ultracode toggle in options submenu");
        let plan_pos = solidcraft_ui_registry::handle_at("agent_chat:composer_mode:claude:plan").expect("Plan mode choice in options submenu");
        assert!(ultra_pos.y > fast_pos.y, "ultracode toggle sits directly below fast mode");
        assert!(plan_pos.y > ultra_pos.y, "mode choices sit below fast mode and ultracode");

        // Toggle Fast mode, Ultracode, and pick Plan mode without closing the popover.
        for (pos, opt_id, expected_val) in [(fast_pos, "fast", "on"), (ultra_pos, "ultracode", "on"), (plan_pos, "mode", "plan")] {
            for pressed in [true, false] {
                run_frame(
                    &mut app,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE },
                    ],
                );
            }
            assert_eq!(
                app.agent_chat.actions,
                [PanelAction::SetComposerConfigToggle { agent_id: "claude".into(), option_id: opt_id.into(), value: expected_val.into() }]
            );
            app.agent_chat.actions.clear();
        }
        assert!(composer_model_popup_open(&ctx), "toggling Claude Code options keeps the popover open");

        // Hover the model row to open the Thinking effort side submenu, then traverse the
        // main card's inner margin and the gap into the submenu — it must stay open.
        run_frame(&mut app, vec![egui::Event::PointerMoved(row_pos)]);
        run_frame(&mut app, vec![egui::Event::PointerMoved(row_pos)]);
        let main_rect = solidcraft_ui_registry::rect_of("agent_chat:composer_model_popover").expect("model popover rect");
        let sub_rect = solidcraft_ui_registry::rect_of("agent_chat:composer_effort_popover").expect("effort popover rect");
        let margin_pos =
            if sub_rect.left() >= main_rect.right() { pos2(main_rect.right() - 3.0, row_pos.y) } else { pos2(main_rect.left() + 3.0, row_pos.y) };
        let gap_pos = pos2((main_rect.center().x.min(sub_rect.center().x) + main_rect.center().x.max(sub_rect.center().x)) * 0.5, row_pos.y);
        run_frame(&mut app, vec![egui::Event::PointerMoved(margin_pos)]);
        assert!(solidcraft_ui_registry::rect_of("agent_chat:composer_effort_popover").is_some(), "submenu stays open over card padding");
        run_frame(&mut app, vec![egui::Event::PointerMoved(gap_pos)]);
        assert!(solidcraft_ui_registry::rect_of("agent_chat:composer_effort_popover").is_some(), "submenu stays open over popover gap");
        let effort_pos = solidcraft_ui_registry::handle_at("agent_chat:composer_effort:high").expect("high effort choice in submenu");
        for pressed in [true, false] {
            run_frame(
                &mut app,
                vec![
                    egui::Event::PointerMoved(effort_pos),
                    egui::Event::PointerButton { pos: effort_pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE },
                ],
            );
        }
        assert_eq!(
            app.agent_chat.actions,
            [PanelAction::SelectComposerModel {
                agent_id: "claude".into(),
                model_id: "claude-opus-4-6".into(),
                effort: Some(("effort".into(), "high".into())),
            }]
        );
    }
}

/// What is drawn under the agent switcher keeps the switcher's side margin (#10172): it starts
/// where the switcher's fields start, not at the panel's edge.
#[cfg(not(target_arch = "wasm32"))]
fn inset<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::NONE.inner_margin(egui::Margin::symmetric(Tokens::get().space_12 as i8, 0)).show(ui, add).inner
}

/// Before the first connection: what's installed, how to install the rest, and Add agent.
#[cfg(not(target_arch = "wasm32"))]
fn picker(chat: &mut AgentChat, view: &PanelView, ui: &mut egui::Ui) {
    let open = chat.picking.unwrap_or(!chat.state().running() && chat.items.is_empty());
    if !open {
        return;
    }
    inset(ui, |ui| agent_list(chat, view, ui));
}

/// [`picker`]'s content: the agents found, Refresh and Add agent, and what isn't installed.
#[cfg(not(target_arch = "wasm32"))]
fn agent_list(chat: &mut AgentChat, view: &PanelView, ui: &mut egui::Ui) {
    let all = &view.agents;
    let current = view.current.clone();
    ui.horizontal(|ui| {
        ui_kit::text(ui, tr!("ui.agent_chat_pick"), ui_kit::Text::Inline);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let refreshing = chat.detecting.is_some();
            if ui_kit::button(ui, tr!("ui.agent_chat_refresh"), ui_kit::Button::Enabled(!refreshing)).clicked() {
                chat.actions.push(PanelAction::Refresh);
            }
            if ui_kit::button(ui, tr!("ui.ai_add_agent"), ui_kit::Button::Enabled(true)).clicked() {
                chat.actions.push(PanelAction::AddAgent);
            }
        });
    });
    if chat.detecting.is_some() {
        ui_kit::text(ui, tr!("ui.agent_chat_detecting"), ui_kit::Text::Note("detecting"));
    }
    for e in all {
        let selected = current.as_ref().is_some_and(|c| c.id == e.id);
        let resp = ui_kit::list_picker(ui, &e.id, &e.name, selected).backing_on_hover_text(format!("{} {}", e.detail(), e.login));
        solidcraft_ui_registry::publish_handle(&format!("agent_chat:pick:{}", e.id), resp.rect.center());
        if resp.clicked() {
            chat.agent_id = Some(e.id.clone());
        }
    }
    // In a sandbox the hint already says nothing was found, so the install list below is
    // headed "Not installed" instead of repeating it. The Snap can't start what the list
    // installs, so it has no list.
    let sandbox_hint = all.is_empty() && chat.detecting.is_none() && sandboxed();
    if sandbox_hint {
        no_agents(ui);
    }
    let heading = if all.is_empty() && !sandbox_hint { tr!("ui.agent_chat_none_found") } else { tr!("ui.agent_chat_not_installed") };
    missing_agents(ui, "sc_agent_missing", heading, all.is_empty(), chat.detection.as_ref());
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn missing_agents(ui: &mut egui::Ui, id: &str, heading: &str, default_open: bool, detection: Option<&discover::Detection>) {
    let Some(detection) = detection else { return };
    if snap() || detection.missing.is_empty() {
        return;
    }
    ui_kit::section(ui, id, heading, default_open, |ui| {
        for agent in &detection.missing {
            ui.horizontal(|ui| {
                ui_kit::text(ui, agent.name, ui_kit::Text::Inline);
                let copy = ui_kit::button(ui, tr!("ui.agent_chat_copy"), ui_kit::Button::Small).backing_on_hover_text(agent.install);
                solidcraft_ui_registry::publish_handle(&format!("{id}:copy:{}", agent.id), copy.rect.center());
                if copy.clicked() {
                    ui.ctx().copy_text(agent.install.to_string());
                }
            });
            ui_kit::text(ui, agent.install, ui_kit::Text::Report(agent.name, false));
        }
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn auth_box(chat: &mut AgentChat, ui: &mut egui::Ui) {
    ui_kit::section(ui, "authentication", tr!("ui.agent_chat_auth_title"), true, |ui| {
        ui.set_width(ui.available_width());
        ui_kit::text(ui, tr!("ui.agent_chat_auth_needed"), ui_kit::Text::Note("auth_needed"));
        let methods = chat.auth.clone();
        let base = chat.argv.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ");
        if methods.is_empty() {
            ui_kit::text(ui, tr!("ui.agent_chat_auth_none"), ui_kit::Text::Note("auth_none"));
        }
        for m in methods {
            ui.add_space(solidcraft_theme::Tokens::get().space_4);
            let desc = m.description.trim();
            ui_kit::text(
                ui,
                &if desc.is_empty() || desc == m.name { m.name.clone() } else { format!("{} — {desc}", m.name) },
                ui_kit::Text::Report(&m.id, false),
            );
            match &m.kind {
                acp::AuthKind::Terminal { args, .. } => {
                    ui_kit::text(ui, tr!("ui.agent_chat_auth_terminal"), ui_kit::Text::Note("terminal"));
                    let cmd = format!("{base} {}", args.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" "));
                    ui.horizontal_wrapped(|ui| {
                        ui_kit::text(ui, &cmd, ui_kit::Text::Report("auth_command", false));
                        if ui_kit::button(ui, tr!("ui.agent_chat_copy"), ui_kit::Button::Small).clicked() {
                            ui.ctx().copy_text(cmd.clone());
                        }
                    });
                }
                acp::AuthKind::Agent => {
                    let b = ui_kit::button(ui, tr!("ui.agent_chat_auth_agent", name = &m.name), ui_kit::Button::Normal);
                    solidcraft_ui_registry::publish_handle(&format!("agent_chat:auth:{}", m.id), b.rect.center());
                    if b.clicked() {
                        chat.authenticate(&m.id);
                    }
                }
                acp::AuthKind::EnvVar { vars } => {
                    ui_kit::text(ui, &tr!("ui.agent_chat_auth_env", vars = &vars.join(", ")), ui_kit::Text::Report("auth_environment", false));
                }
            }
        }
        ui.add_space(solidcraft_theme::Tokens::get().space_4);
        let retry = ui_kit::button(ui, tr!("ui.agent_chat_auth_retry"), ui_kit::Button::Normal);
        solidcraft_ui_registry::publish_handle("agent_chat:auth_retry", retry.rect.center());
        if retry.clicked() {
            chat.actions.push(PanelAction::Connect);
        }
    });
}

/// The visible **Copy message** button of one transcript message (#10675): copies the whole
/// message — the prompt as entered, or the assistant's original Markdown — and nothing else.
/// A streaming reply copies the stable text received so far, which is what `text` holds.
#[cfg(not(target_arch = "wasm32"))]
fn copy_message_button(ui: &mut egui::Ui, n: usize, text: &str) {
    let b = ui_kit::button(ui, tr!("ui.agent_chat_copy_message"), ui_kit::Button::Small);
    solidcraft_ui_registry::publish_handle(&format!("agent_chat:copy:{n}"), b.rect.center());
    if b.clicked() {
        ui.ctx().copy_text(text.to_owned());
    }
}

/// When a message or tool call came in, small and dim ("3 min ago"); its exact time on hover.
#[cfg(not(target_arch = "wasm32"))]
fn time_label(ui: &mut egui::Ui, n: usize, stamp: &times::Stamp, now: f64) {
    let (Some(ago), Some(exact)) = (times::ago(stamp, now), times::exact(stamp)) else { return };
    let t = Tokens::get();
    let r = ui.add(egui::Label::new(RichText::new(ago).size(t.font_small).color(t.text_dim)).selectable(false)).backing_on_hover_text(exact);
    crate::scenario::publish_rect(&format!("agent_chat:time:{n}"), r.rect);
}

/// After the last item of an answer: how long it took ("Answered in 23 min").
#[cfg(not(target_arch = "wasm32"))]
fn took_line(ui: &mut egui::Ui, stamp: &times::Stamp) {
    if let Some(text) = times::took(stamp) {
        let t = Tokens::get();
        ui.label(RichText::new(text).size(t.font_small).color(t.text_dim));
    }
}

/// The right-click menu of one transcript message (#10675): the same single action as the
/// visible button, on the whole message area, beside the composer's own text menu.
/// The area stays hover-only so partial text selection keeps working, so the menu opens on a
/// right-click released over it rather than on a click the response itself would report.
/// With text selected, the menu first offers Copy for just that text (#10882): the right-click
/// keeps the selection, and the menu holds the text it opened with, since the press on its row
/// ends the selection before the click is reported.
#[cfg(not(target_arch = "wasm32"))]
fn copy_message_menu(ui: &egui::Ui, response: &egui::Response, n: usize, text: &str, allow_quote: bool) -> Option<String> {
    solidcraft_ui_registry::publish_rect(&format!("agent_chat:msg:{n}"), response.rect);
    ui_kit::keep_selection_on_right_click(response);
    let selection_id = response.id.with("selection");
    let opening = !ui_kit::Menu::response_is_open(response);
    if !ui_kit::Menu::context_active(response) {
        return None;
    }
    if opening {
        let selected = ui_kit::selected_label_text(ui.ctx());
        ui.data_mut(|d| d.insert_temp(selection_id, selected));
    }
    let selected = ui.data(|d| d.get_temp::<Option<String>>(selection_id)).flatten();
    let has_quote = allow_quote && selected.as_deref().is_some_and(|s| !s.trim().is_empty());
    let mut items = Vec::with_capacity(3);
    if has_quote {
        let mut item = ui_kit::Item::action("quote_selection", tr!("ui.agent_chat_quote"), "");
        item.aliases.push(format!("agent_chat:quote_selection_menu:{n}"));
        items.push(item);
    }
    if selected.is_some() {
        let mut item = ui_kit::Item::action("copy_selection", tr!("ui.agent_chat_copy"), "copy");
        item.aliases.push(format!("agent_chat:copy_selection_menu:{n}"));
        items.push(item);
    }
    let mut item = ui_kit::Item::action("copy_message", tr!("ui.agent_chat_copy_message"), "copy");
    item.aliases.push(format!("agent_chat:copy_menu:{n}"));
    items.push(item);
    match ui_kit::Menu::context_items(response, &items) {
        Some(picked) if picked.id == "quote_selection" => {
            ui.ctx().plugin::<egui::text_selection::LabelSelectionState>().lock().clear_selection();
            selected.filter(|s| !s.trim().is_empty())
        }
        Some(picked) if picked.id == "copy_selection" => {
            if let Some(copy) = selected {
                ui.ctx().copy_text(copy);
            }
            None
        }
        Some(_) => {
            ui.ctx().copy_text(text.to_owned());
            None
        }
        None => None,
    }
}

/// A text selection dragged near or past the top or bottom of the conversation scrolls it, faster
/// the further out, so a long answer can be selected in one drag (#11527). Only a drag towards
/// that edge does: a click, a double click or a held press on a line by the edge, or a drag from
/// there into the conversation, scrolls nothing. `ui`: the conversation's scroll area, once its
/// content is drawn.
#[cfg(not(target_arch = "wasm32"))]
fn scroll_while_selecting(ui: &egui::Ui) {
    // Scrolling starts this far inside the edge, and goes this many points a second for each
    // point further out, up to four times as far out; once the pointer has moved more than
    // `TOWARDS` that way since the press.
    const EDGE: f32 = 32.0;
    const SPEED: f32 = 16.0;
    const TOWARDS: f32 = 8.0;
    let view = ui.clip_rect();
    let pointer = ui.input(|i| i.pointer.press_origin().filter(|p| i.pointer.primary_down() && view.contains(*p)).zip(i.pointer.latest_pos()));
    let Some((from, at)) = pointer else {
        return;
    };
    if !ui.ctx().plugin::<egui::text_selection::LabelSelectionState>().lock().has_selection() {
        return;
    }
    let content = ui.min_rect();
    let out = if at.y < view.top() + EDGE && from.y - at.y > TOWARDS && content.top() < view.top() - 0.5 {
        at.y - (view.top() + EDGE)
    } else if at.y > view.bottom() - EDGE && at.y - from.y > TOWARDS && content.bottom() > view.bottom() + 0.5 {
        at.y - (view.bottom() - EDGE)
    } else {
        return;
    };
    let step = out.clamp(-4.0 * EDGE, 4.0 * EDGE) * SPEED * ui.input(|i| i.stable_dt).min(0.1);
    // A positive delta moves the content down, showing what is above.
    ui.scroll_with_delta_animation(vec2(0.0, -step), egui::style::ScrollAnimation::none());
}

/// The conversation, in `room` points of height before it scrolls. Returns the visible prose
/// rectangles of Assistant replies (`Item::Agent { thought: false, .. }`).
#[cfg(not(target_arch = "wasm32"))]
fn conversation(chat: &mut AgentChat, view: &PanelView, ui: &mut egui::Ui, room: f32) -> Vec<Rect> {
    let t = Tokens::get();
    let mut prose_rects = Vec::new();
    let mut answer: Option<(usize, Option<String>)> = None;
    // Allow (true), Deny (false), Always allow (None).
    let mut approval: Option<(u64, Option<bool>)> = None;
    let mut undo: Option<usize> = None;
    let mut toggle_model_changes: Option<usize> = None;
    let mut open_gallery: Option<Gallery> = None;
    // The pill or chip under the pointer, for the host to light.
    let mut hovered: Option<Hovered> = None;
    let current = &view.revision;
    let units = summary::Units { units: &view.units, decimals: view.decimals };
    let all_selected = chat.all_selected;
    let now = crate::now_ms();
    let busy = chat.state() == State::Busy;
    // The top of the first card still waiting for an answer: the next frame keeps room from
    // there to the end of the conversation (#21643).
    let mut waiting: Option<f32> = None;
    for (n, item) in chat.items.iter().enumerate() {
        let stamp = chat.stamp(n);
        match item {
            Item::User { text, image, pictures, context, files, quotes } => {
                // A picture-only prompt has no text to copy: no action rather than an empty copy (#10675).
                let copyable = !text.is_empty();
                let before = ui.cursor();
                let bubble = ui_kit::assistant_bubble(ui, |ui| {
                    let gone = chat.gone.sent.get(&n).map_or(&[][..], Vec::as_slice);
                    if !text.is_empty()
                        && let Some(group) = user_text(ui, text, context, quotes, gone, &format!("agent_chat:sent:{n}"), all_selected, true)
                    {
                        hovered = Some(Hovered::Group { sent: true, at: n, group });
                    }
                    if !pictures.is_empty() {
                        if let Some(at) = picture_strip(ui, n, pictures) {
                            open_gallery = Some(Gallery { pictures: pictures.clone(), at });
                        }
                    } else if *image {
                        // Taken when the agent starts on the message: nothing to show yet.
                        ui.label(RichText::new(tr!("ui.agent_chat_view_attached")).color(t.text_dim).size(t.font_small));
                    }
                    // The picks that are pills in the text light up from there; chips are for the rest.
                    let (rest, rest_flags, places) = unplaced(context, gone);
                    if let Some(place) = context_chips(ui, &rest, &rest_flags, &format!("agent_chat:sent:{n}")).hovered
                        && let Some(item) = places.get(place)
                    {
                        hovered = Some(Hovered::Item { sent: true, at: n, item: *item });
                    }
                    files_line(ui, files.iter().map(String::as_str));
                    if copyable || stamp.known() {
                        // Top-aligned: a row centred across its height takes all the height left in
                        // the conversation's view, which stretched a prompt near the top. Through the
                        // bubble's footer, so the row's own width counts, not the room it spans (#14738).
                        ui_kit::assistant_bubble_footer(ui, |ui| {
                            if copyable {
                                copy_message_button(ui, n, text);
                            }
                            time_label(ui, n, &stamp, now);
                        });
                    }
                });
                crate::scenario::publish_rect(&format!("agent_chat:bubble:{n}"), bubble.response.rect);
                if copyable {
                    let drawn = egui::Rect::from_x_y_ranges(before.x_range(), before.min.y..=ui.cursor().min.y);
                    let resp = ui.interact(drawn, Id::unique(("agent_chat_msg", n)), Sense::hover());
                    copy_message_menu(ui, &resp, n, text, false);
                }
            }
            Item::Agent { thought, text } => {
                if *thought {
                    // The model's thinking folds open and shut per reply; it starts as the
                    // preference says (#17072). Its header and arrow both toggle it.
                    let id = Id::unique(("agent_chat_thought", n));
                    let mut open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(!view.thinking_folded);
                    let header = ui.push_id(id, |ui| {
                        ui.horizontal(|ui| {
                            let (rect, _) = ui.allocate_exact_size(vec2(t.control_height, t.control_height), Sense::hover());
                            let label = tr_by_id(if open { "ui.agent_chat_thinking_hide" } else { "ui.agent_chat_thinking_show" });
                            let arrow = ui_kit::disclosure_button_at(ui, rect, open, label).backing_on_hover_text(label);
                            solidcraft_ui_registry::publish_handle(&format!("agent_chat:thought:{n}"), arrow.rect.center());
                            let title = RichText::new(tr!("ui.agent_chat_thinking")).italics().color(t.text_dim).size(t.font_small);
                            let title = ui.add(egui::Label::new(title).sense(Sense::click()));
                            arrow.clicked() || title.clicked()
                        })
                        .inner
                    });
                    if header.inner {
                        open = !open;
                        ui.data_mut(|d| d.insert_temp(id, open));
                    }
                    if open {
                        super::markdown_view::selectable(ui, egui::Label::new(RichText::new(text).italics().color(t.text_dim)).wrap(), false);
                    }
                } else {
                    let before = ui.cursor();
                    let link = ui_kit::assistant_prose(ui, |ui| {
                        super::markdown_view::show_with_entities(ui, n, text, all_selected, Some(&view.entity_index))
                    });
                    if let Some(entity) = link.hovered {
                        hovered = Some(Hovered::Entity(entity));
                    }
                    if let Some(entity) = link.clicked {
                        chat.actions.push(PanelAction::NavigateEntity(entity));
                    }
                    let prose_rect = egui::Rect::from_x_y_ranges(ui.clip_rect().x_range(), (before.min.y - 6.0)..=(ui.cursor().min.y + 6.0));
                    if !text.is_empty() {
                        let visible_prose = prose_rect.intersect(ui.clip_rect());
                        if visible_prose.is_positive() {
                            prose_rects.push(visible_prose);
                        }
                        ui.horizontal(|ui| {
                            copy_message_button(ui, n, text);
                            time_label(ui, n, &stamp, now);
                        });
                        let drawn = egui::Rect::from_x_y_ranges(before.x_range(), before.min.y..=ui.cursor().min.y);
                        let resp = ui.interact(drawn, Id::unique(("agent_chat_msg", n)), Sense::hover());
                        if let Some(quote) = copy_message_menu(ui, &resp, n, text, true) {
                            chat.quote_anchor.clear();
                            chat.actions.push(PanelAction::QuoteSelection { text: quote });
                        }
                    }
                }
            }
            Item::Tool { .. } => {
                if n > 0 && is_tool_run_item(&chat.items[n - 1]) {
                    continue;
                }
                let run_len = chat.items.iter().skip(n).take_while(|next| is_tool_run_item(next)).count();
                let run = &chat.items[n..n + run_len];
                ui_kit::assistant_tool_frame(ui, false, |ui| {
                    ui.spacing_mut().item_spacing.y = Tokens::get().space_2;
                    let has_collapsible = run.iter().any(|item| !tool_pinned_visible(item));
                    let mut open = true;
                    if run.len() >= 2 && has_collapsible {
                        let id = Id::unique(("agent_chat_tools", n));
                        open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
                        if tool_group_header(ui, n, id, open, run, units) {
                            open = !open;
                            ui.data_mut(|d| d.insert_temp(id, open));
                        }
                    }
                    for (offset, next) in run.iter().enumerate() {
                        if !open && !tool_pinned_visible(next) {
                            continue;
                        }
                        if let Item::Tool { title, kind, status, input, output, .. } = next {
                            let words = summary::summary(title, input.as_ref(), output.as_deref(), *status == Some(ToolStatus::Completed), units);
                            let call = ToolCall {
                                title,
                                summary: words.as_deref(),
                                kind,
                                status: *status,
                                input: input.as_ref(),
                                output: output.as_deref(),
                                stamp: chat.stamp(n + offset),
                                now,
                                live: busy,
                            };
                            tool_card(ui, n + offset, &call);
                        }
                    }
                });
                // The answer's time goes after the cards when they end it.
                for k in n..n + run.len() {
                    took_line(ui, &chat.stamp(k));
                }
                continue;
            }
            Item::Plan(entries) => {
                for (c, s) in entries {
                    let (color, filled) = match s.as_str() {
                        "completed" => (t.accent, true),
                        "in_progress" => (t.warning, true),
                        _ => (t.text_dim, false),
                    };
                    ui.horizontal(|ui| {
                        status_dot(ui, color, filled);
                        ui.label(RichText::new(c).color(t.text_dim));
                    });
                }
            }
            Item::Permission { title, options, answer: given, plan, .. } => {
                let card = ui_kit::assistant_approval(
                    ui,
                    &tr!("ui.agent_chat_permission", title = &crate::agent_label::card_title(solidcraft_ui_text::locale(), title)),
                    |ui| {
                        // The plan the question asks to approve, in full (#19571).
                        if let Some(plan) = plan {
                            let shown = ui_kit::assistant_tool_detail(ui, |ui| {
                                ui.set_min_width(ui.available_width().max(0.0));
                                ui_kit::assistant_prose(ui, |ui| {
                                    super::markdown_view::show_with_entities(ui, n, plan, all_selected, Some(&view.entity_index))
                                })
                            });
                            if let Some(entity) = shown.inner.hovered {
                                hovered = Some(Hovered::Entity(entity));
                            }
                            if let Some(entity) = shown.inner.clicked {
                                chat.actions.push(PanelAction::NavigateEntity(entity));
                            }
                            solidcraft_ui_registry::publish_rect("agent_chat:plan", shown.response.rect);
                        }
                        match given {
                            Some(a) => {
                                ui.label(RichText::new(tr!("ui.agent_chat_answered", option = a)).color(t.text_dim));
                            }
                            None => {
                                ui_kit::assistant_actions(ui, |ui| {
                                    for o in
                                        options.iter().filter(|o| o.kind == "allow_once").chain(options.iter().filter(|o| o.kind == "allow_always"))
                                    {
                                        let r = if o.kind == "allow_once" {
                                            ui_kit::primary_button(ui, &o.name)
                                        } else {
                                            ui_kit::button(ui, &o.name, ui_kit::Button::Normal)
                                        };
                                        solidcraft_ui_registry::publish_handle(&format!("agent_chat:permission:{}", o.id), r.rect.center());
                                        if r.clicked() {
                                            answer = Some((n, Some(o.id.clone())));
                                        }
                                    }
                                    ui.with_layout(Layout::left_to_right(Align::Center).with_main_wrap(true), |ui| {
                                        for o in options.iter().filter(|o| !matches!(o.kind.as_str(), "allow_once" | "allow_always")) {
                                            let r = ui_kit::button(ui, &o.name, ui_kit::Button::Normal);
                                            solidcraft_ui_registry::publish_handle(&format!("agent_chat:permission:{}", o.id), r.rect.center());
                                            if r.clicked() {
                                                answer = Some((n, Some(o.id.clone())));
                                            }
                                        }
                                    });
                                });
                            }
                        }
                    },
                );
                if given.is_none() {
                    waiting = waiting.or(Some(card.response.rect.top()));
                }
            }
            Item::Approval { id, title, tool, answer: given } => {
                let review = chat.held.iter_mut().find(|held| held.id == *id).and_then(|held| held.review.as_mut());
                if let Some(review) = review {
                    let card = ui_kit::assistant_approval(ui, tr("ui.agent_hole_review_title"), |ui| {
                        ui.label(trf("ui.agent_hole_review_target", &[("name", &review.target)]));
                        let before = review.params();
                        review.fields(ui);
                        let current = review.params();
                        let ready = current.is_some() && current == before && matches!(view.hole_review, Some(Ok(true)));
                        let error = if current.is_none() {
                            Some(tr("ui.agent_hole_review_invalid"))
                        } else if current == before {
                            view.hole_review.as_ref().and_then(|status| status.as_ref().err()).map(String::as_str)
                        } else {
                            None
                        };
                        if let Some(error) = error {
                            ui.label(RichText::new(error).color(t.error));
                        } else if !ready {
                            ui.label(RichText::new(tr("ui.agent_hole_review_checking")).color(t.text_dim));
                        }
                        ui_kit::assistant_actions(ui, |ui| {
                            let apply = ui.add_enabled_ui(ready, |ui| ui_kit::primary_button(ui, tr("ui.apply"))).inner;
                            let cancel = ui_kit::button(ui, tr("ui.cancel"), ui_kit::Button::Normal);
                            solidcraft_ui_registry::publish_handle("agent_chat:hole_review:apply", apply.rect.center());
                            solidcraft_ui_registry::publish_handle("agent_chat:hole_review:cancel", cancel.rect.center());
                            if apply.clicked() {
                                approval = Some((*id, Some(true)));
                            }
                            if cancel.clicked() {
                                approval = Some((*id, Some(false)));
                            }
                        });
                    });
                    waiting = waiting.or(Some(card.response.rect.top()));
                    continue;
                }
                let card = ui_kit::assistant_approval(ui, tr!("ui.agent_chat_approval"), |ui| {
                    ui_kit::assistant_tool_detail(ui, |ui| {
                        super::markdown_view::selectable(
                            ui,
                            egui::Label::new(RichText::new(crate::agent_label::card_title(solidcraft_ui_text::locale(), title)).size(t.font_caption))
                                .wrap(),
                            false,
                        );
                    });
                    match given {
                        Some(true) => {
                            ui.label(RichText::new(tr!("ui.agent_chat_allowed")).color(t.text_dim));
                        }
                        Some(false) => {
                            ui.label(RichText::new(tr!("ui.agent_chat_denied")).color(t.text_dim));
                        }
                        None => {
                            ui_kit::assistant_actions(ui, |ui| {
                                let allow = ui_kit::primary_button(ui, tr!("ui.agent_chat_allow_once"));
                                let always = ui_kit::button(ui, tr!("ui.ai_always_allow"), ui_kit::Button::Normal)
                                    .backing_on_hover_text(tr!("ui.ai_always_allow_tip", tool = tool));
                                let deny = ui
                                    .with_layout(Layout::left_to_right(Align::Center), |ui| {
                                        ui_kit::button(ui, tr!("ui.agent_chat_deny"), ui_kit::Button::Normal)
                                    })
                                    .inner;
                                solidcraft_ui_registry::publish_handle("agent_chat:allow", allow.rect.center());
                                solidcraft_ui_registry::publish_handle("agent_chat:always", always.rect.center());
                                solidcraft_ui_registry::publish_handle("agent_chat:deny", deny.rect.center());
                                if allow.clicked() {
                                    approval = Some((*id, Some(true)));
                                }
                                if always.clicked() {
                                    approval = Some((*id, None));
                                }
                                if deny.clicked() {
                                    approval = Some((*id, Some(false)));
                                }
                            });
                        }
                    }
                });
                if given.is_none() {
                    waiting = waiting.or(Some(card.response.rect.top()));
                }
            }
            Item::Changes { steps, summary, features, revision, history, undone } => {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = t.space_6;
                    if !summary.is_empty() {
                        ui_kit::assistant_tool_detail(ui, |ui| {
                            ui.set_min_width(ui.available_width().max(0.0));
                            ui.spacing_mut().item_spacing.y = t.space_2;
                            for line in summary {
                                let mut text = RichText::new(line.as_str()).color(t.text_dim).size(t.font_small);
                                if *undone {
                                    text = text.strikethrough();
                                }
                                ui.add(egui::Label::new(text).truncate()).backing_on_hover_text(line.as_str());
                            }
                        });
                    }
                    ui.horizontal_wrapped(|ui| {
                        let text = if features.is_empty() {
                            tr!("ui.agent_chat_changes", n = &steps.to_string())
                        } else {
                            tr!("ui.agent_chat_model_changes", n = &features.len().to_string())
                        };
                        ui.label(RichText::new(text).color(t.text_dim).size(t.font_caption));
                        if *undone {
                            ui.label(RichText::new(tr!("ui.agent_chat_undone")).color(t.text_dim).size(t.font_caption));
                        } else if revision.same(current) && view.undo_history.as_ref().is_some_and(|h| history.same(h)) {
                            if !features.is_empty() && view.model_view_visible {
                                let label = if view.model_changes == Some(n) {
                                    tr!("ui.agent_chat_hide_model_changes")
                                } else {
                                    tr!("ui.agent_chat_show_model_changes")
                                };
                                let b = ui_kit::button(ui, label, ui_kit::Button::Normal);
                                solidcraft_ui_registry::publish_handle("agent_chat:model_changes", b.rect.center());
                                if b.clicked() {
                                    toggle_model_changes = Some(n);
                                }
                            }
                            let b = ui_kit::button(ui, tr!("ui.agent_chat_undo_changes"), ui_kit::Button::Normal)
                                .backing_on_hover_text(tr!("ui.ai_undo_tip"));
                            solidcraft_ui_registry::publish_handle("agent_chat:undo", b.rect.center());
                            if b.clicked() {
                                undo = Some(n);
                            }
                        }
                    });
                });
            }
            Item::Notice { text, error, .. } => {
                ui_kit::assistant_banner(ui, if *error { ui_kit::AssistantTone::Error } else { ui_kit::AssistantTone::Neutral }, |ui| {
                    ui.add(egui::Label::new(RichText::new(text).color(if *error { t.error } else { t.text_dim })).wrap());
                });
            }
        }
        took_line(ui, &stamp);
    }
    // A task the agent could not finish (the provider's usage limit, or any other error) waits
    // to be continued (#16318).
    if chat.unfinished.is_some() && chat.state() == State::Ready {
        ui.horizontal(|ui| {
            ui.label(RichText::new(tr!("ui.agent_chat_interrupted")).color(t.text_dim).size(t.font_small));
            let b =
                ui_kit::button(ui, tr!("ui.agent_chat_continue"), ui_kit::Button::Normal).backing_on_hover_text(tr!("ui.agent_chat_continue_tip"));
            solidcraft_ui_registry::publish_handle("agent_chat:continue", b.rect.center());
            if b.clicked() {
                chat.actions.push(PanelAction::Continue);
            }
        });
    }
    // While the agent works with no tool running, how long since it last said or did something
    // (a running tool's card counts for itself).
    if let Some(heard) = chat.heard_at()
        && chat.waiting() == 0
        && !matches!(chat.items.last(), Some(Item::Tool { status: Some(ToolStatus::InProgress), .. }))
    {
        let line = ui.label(RichText::new(times::thinking(heard, now)).color(t.text_dim).size(t.font_small));
        crate::scenario::publish_rect("agent_chat:thinking", line.rect);
    }
    // "3 min ago" moves on: by the second for the first minute, then by the minute.
    if !busy && let Some(last) = chat.times.iter().rev().find(|s| s.known()) {
        let young = now - last.at < 60_000.0;
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(if young { 1 } else { 30 }));
    }
    let (mut send_now_clicked, mut send_queue_clicked) = (false, false);
    let mut remove: Option<usize> = None;
    let mut edit_done: Option<(usize, Option<String>)> = None;
    let stopped = chat.stopped;
    let editing = chat.pending_edit.clone();
    let mut start_edit: Option<(usize, String)> = None;
    let mut edit_buf = editing.as_ref().map(|(_, b)| b.clone());
    for (n, p) in chat.pending.iter().enumerate() {
        ui.add_space(6.0);
        let frame = Container::new(ui.ctx(), Surface::Panel)
            .edge_frame(t.panel)
            .stroke(Stroke::new(1.0, t.accent))
            .corner_radius(t.control_radius)
            .inner_margin(egui::Margin::same(6));
        Container::show_backing(ui, frame, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let tag = if stopped && !busy { "ui.agent_chat_queued_stopped" } else { "ui.agent_chat_queued" };
                ui.label(RichText::new(tr_by_id(tag)).color(t.accent).semibold().size(solidcraft_theme::Tokens::get().font_small));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let x = ui_kit::button(ui, "×", ui_kit::Button::Small).backing_on_hover_text(tr!("ui.agent_chat_remove"));
                    solidcraft_ui_registry::publish_handle(&format!("agent_chat:pending_remove:{n}"), x.rect.center());
                    if x.clicked() {
                        remove = Some(n);
                    }
                    if editing.as_ref().is_none_or(|(i, _)| *i != n) {
                        let e = ui_kit::button(ui, tr!("ui.agent_chat_edit"), ui_kit::Button::Small);
                        solidcraft_ui_registry::publish_handle(&format!("agent_chat:pending_edit:{n}"), e.rect.center());
                        if e.clicked() {
                            start_edit = Some((n, p.text.clone()));
                        }
                    }
                });
            });
            match (&editing, edit_buf.as_mut()) {
                (Some((i, _)), Some(buf)) if *i == n => {
                    let te = ui_kit::message_field(ui, Id::unique(("sc_agent_pending_input", n)), buf, "");
                    solidcraft_ui_registry::publish_rect("agent_chat:pending_input", te.rect);
                    chat.report.focus.push(te.clone());
                    ui.horizontal(|ui| {
                        if ui_kit::button(ui, tr!("ui.agent_chat_save"), ui_kit::Button::Normal).clicked() {
                            edit_done = Some((n, Some(buf.clone())));
                        }
                        if ui_kit::button(ui, tr!("ui.agent_chat_cancel"), ui_kit::Button::Normal).clicked() {
                            edit_done = Some((n, None));
                        }
                    });
                }
                _ => {
                    if !p.text.is_empty()
                        && let Some(group) = user_text(ui, &p.text, &p.context, &p.quotes, &[], &format!("agent_chat:queued:{n}"), false, false)
                    {
                        hovered = Some(Hovered::Group { sent: false, at: n, group });
                    }
                    if p.image {
                        ui.label(
                            RichText::new(tr!("ui.agent_chat_view_attached")).color(t.text_dim).size(solidcraft_theme::Tokens::get().font_small),
                        );
                    }
                    let (rest, rest_flags, places) = unplaced(&p.context, &[]);
                    if let Some(place) = context_chips(ui, &rest, &rest_flags, &format!("agent_chat:queued:{n}")).hovered
                        && let Some(item) = places.get(place)
                    {
                        hovered = Some(Hovered::Item { sent: false, at: n, item: *item });
                    }
                    files_line(ui, p.files.iter().map(|f| f.name.as_str()));
                }
            }
        });
    }
    if !chat.pending.is_empty() && editing.is_none() {
        let can_send = view.busy_other_tab.is_none();
        ui.add_enabled_ui(can_send, |ui| {
            ui.horizontal(|ui| {
                if busy {
                    let b = ui_kit::button(ui, tr!("ui.agent_chat_send_now"), ui_kit::Button::Normal)
                        .backing_on_hover_text(tr!("ui.agent_chat_send_now_tip"));
                    solidcraft_ui_registry::publish_handle("agent_chat:send_now", b.rect.center());
                    send_now_clicked = can_send && b.clicked();
                } else {
                    let b = ui_kit::primary_button(ui, tr!("ui.agent_chat_send"));
                    solidcraft_ui_registry::publish_handle("agent_chat:send_queue", b.rect.center());
                    send_queue_clicked = can_send && b.clicked();
                }
            });
        });
    }
    if let Some(start) = start_edit {
        chat.pending_edit = Some(start);
    } else if let (Some(buf), Some(slot)) = (edit_buf, chat.pending_edit.as_mut()) {
        slot.1 = buf;
    }
    if chat.items.is_empty() && chat.pending.is_empty() {
        if view.agents.is_empty() && chat.detecting.is_none() {
            ui_kit::assistant_empty(ui, tr!("ui.agent_chat_setup_title"), tr!("ui.agent_chat_setup_body"), |ui| {
                if ui_kit::primary_button(ui, tr!("ui.agent_chat_open_settings")).clicked() {
                    chat.actions.push(PanelAction::OpenSettings);
                }
            });
        } else {
            new_chat_intro(ui, room);
        }
    }
    if let Some((n, text)) = edit_done {
        if let (Some(text), Some(p)) = (text.filter(|t| !t.trim().is_empty()), chat.pending.get_mut(n)) {
            p.text = text;
            p.regroup();
        }
        chat.pending_edit = None;
    }
    if let Some(n) = remove {
        chat.actions.push(PanelAction::RemovePending(n));
    }
    if send_now_clicked {
        chat.actions.push(PanelAction::SendNow);
    }
    if send_queue_clicked {
        chat.actions.push(PanelAction::SendNow);
    }
    if open_gallery.is_some() {
        chat.gallery = open_gallery;
    }
    if hovered.is_some() {
        chat.hovered = hovered;
    }
    set_waiting_card_height(ui.ctx(), waiting.map(|top| ui.min_rect().bottom() - top));
    if let Some((n, o)) = answer {
        chat.actions.push(PanelAction::AnswerPermission(n, o));
    }
    match approval {
        Some((id, Some(allow))) => chat.actions.push(PanelAction::Approve(id, allow)),
        Some((id, None)) => chat.actions.push(PanelAction::ApproveAlways(id)),
        None => {}
    }
    if let Some(n) = undo {
        chat.actions.push(PanelAction::UndoChanges(n));
    }
    if let Some(n) = toggle_model_changes {
        chat.actions.push(PanelAction::ShowModelChanges(n));
    }
    prose_rects
}

/// A new chat's short introduction and the hint to type in the message box, at the bottom of the
/// conversation's `room` so they sit just above the message box (#11256). The space above them
/// comes from their height the frame before; a frame that measures a new height is laid out
/// again, so they never show in the wrong place. Taller than the room, the conversation keeps its
/// bottom in view, so the hint stays just above the message box and the start scrolls up.
#[cfg(not(target_arch = "wasm32"))]
fn new_chat_intro(ui: &mut egui::Ui, room: f32) {
    let t = Tokens::get();
    let id = ui.scope_id().with("sc_agent_chat_intro_height");
    let known = ui.data(|data| data.get_temp::<f32>(id));
    ui.add_space(known.map_or(0.0, |height| (room - height).max(0.0)));
    let intro = ui_kit::assistant_prose(ui, |ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new(tr!("ui.agent_chat_intro_short")).color(t.text_dim));
            ui.label(RichText::new(tr!("ui.agent_chat_privacy")).color(t.text_dim).size(t.font_small));
            ui.label(tr!("ui.agent_chat_hint"));
        })
        .response
        .rect
    });
    solidcraft_ui_registry::publish_rect("agent_chat:intro", intro);
    if known.is_none_or(|height| (height - intro.height()).abs() > 0.5) {
        ui.data_mut(|data| data.insert_temp(id, intro.height()));
        ui.ctx().request_discard("Assistant intro measured");
    }
}

/// The files that went (or will go) with a message, by name.
#[cfg(not(target_arch = "wasm32"))]
fn files_line<'a>(ui: &mut egui::Ui, names: impl Iterator<Item = &'a str>) {
    let list = names.collect::<Vec<_>>().join(", ");
    if !list.is_empty() {
        let t = Tokens::get();
        ui.add(egui::Label::new(RichText::new(tr!("ui.agent_chat_files", files = &list)).color(t.text_dim).size(t.font_small)).wrap());
    }
}

/// The widest a file chip gets; a narrower chat makes them narrower.
const CHIP_W: f32 = 170.0;
/// The tallest the file chips get past eight files, about three and a half rows: more scroll, and
/// the half row shows that there are more. A message to a coding agent holds up to 200 files,
/// which would otherwise push the conversation out of the panel; eight or fewer show whole.
pub(super) const CHIPS_MAX_HEIGHT: f32 = 112.0;

/// The items of a message that are not pills in its text (those of Attach selection, or all of them
/// when the message has no pills), with their "gone" flags and each one's place among all of the
/// message's items: the chips below the message.
#[cfg(not(target_arch = "wasm32"))]
fn unplaced<'a>(context: &'a Context, gone: &'a [bool]) -> (std::borrow::Cow<'a, Context>, std::borrow::Cow<'a, [bool]>, Vec<usize>) {
    use std::borrow::Cow;
    if context.groups.is_empty() {
        return (Cow::Borrowed(context), Cow::Borrowed(gone), (0..context.items.len()).collect());
    }
    let mut rest = Context { omitted: context.omitted, ..Context::default() };
    let mut flags = Vec::new();
    let mut places = Vec::new();
    for (at, item) in context.items.iter().enumerate().filter(|(_, i)| i.group == 0) {
        rest.items.push(item.clone());
        flags.push(gone.get(at).copied().unwrap_or(false));
        places.push(at);
    }
    (Cow::Owned(rest), Cow::Owned(flags), places)
}

/// A sent message's text, its pills drawn as pills: `gone` flags the context's items that have left
/// the design, which strikes through the pills they are in; `selected`: the whole transcript is
/// selected (#10676). Returns the number of the pill under the pointer (its group), for the host to
/// light what it stands for.
#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::too_many_arguments)]
fn user_text(
    ui: &mut egui::Ui,
    text: &str,
    context: &Context,
    quotes: &[QuotePill],
    gone: &[bool],
    handle: &str,
    selected: bool,
    in_bubble: bool,
) -> Option<u32> {
    let t = Tokens::get();
    if context.groups.is_empty() && quotes.is_empty() {
        super::markdown_view::selectable(ui, egui::Label::new(RichText::new(text).color(t.text)).wrap(), selected);
        return None;
    }
    let look = |id: u32| {
        context.groups.iter().any(|(n, _)| *n == id).then(|| {
            let gone = context.items.iter().enumerate().any(|(at, item)| item.group == id && gone.get(at).copied().unwrap_or(false));
            // The bubble is the accent colour itself: a pill in it takes the filled chip's colour
            // so it stands apart from the bubble.
            pills::Look { background: t.chip, text: if gone { t.text_dim } else { t.text }, gone }
        })
    };
    let quote_look = |id: u32| {
        quotes.iter().any(|q| q.id == id).then_some(pills::Look {
            background: if in_bubble { t.chip } else { t.accent_soft },
            text: if in_bubble { t.on_accent } else { t.selected_ink },
            gone: false,
        })
    };
    let font = egui::FontId::proportional(ui.style().text_styles.get(&egui::TextStyle::Body).map_or(t.font_label, |f| f.size));
    let galley = ui.fonts_mut(|f| f.layout_job(pills::job_with_quotes(text, &font, t.text, ui.available_width(), &look, &quote_look)));
    // Through the conversation's selectable label, so it stays in a selection scrolled out of view.
    let response = super::markdown_view::selectable(ui, egui::Label::new(egui::WidgetText::Galley(Arc::clone(&galley))), selected);
    // Where each pill is, for tests and scripts.
    for span in pills::spans(text) {
        let row = galley.pos_from_cursor(egui::text::CCursor::new(span.start + 2));
        solidcraft_ui_registry::publish_handle(&format!("{handle}:pill:{}", span.id), response.rect.min + row.center().to_vec2());
    }
    for span in pills::quote_spans(text) {
        if quotes.iter().any(|q| q.id == span.id) {
            let row = galley.pos_from_cursor(egui::text::CCursor::new(span.start + 2));
            solidcraft_ui_registry::publish_handle(&format!("{handle}:quote:{}", span.id), response.rect.min + row.center().to_vec2());
        }
    }
    // The pointer on a pill: which one is read from the text layout, which starts at the label's corner.
    let pos = response.hover_pos()?;
    let at = galley.cursor_from_pos(pos - response.rect.min).index.0;
    if let Some(quote) = pills::quote_spans(text).into_iter().find(|s| s.start <= at && at < s.end).and_then(|s| quotes.iter().find(|q| q.id == s.id))
    {
        let _ = response.backing_on_hover_text(&quote.full_text);
        return None;
    }
    pills::spans(text).into_iter().find(|s| s.start <= at && at < s.end).map(|s| s.id)
}

/// The id of the message box.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn input_id() -> Id {
    Id::unique("sc_agent_chat_input")
}

/// Where the caret is in the message box (a character), if it has been in it.
#[cfg(not(target_arch = "wasm32"))]
fn caret(ctx: &egui::Context) -> Option<usize> {
    egui::TextEdit::load_state(ctx, input_id()).and_then(|s| s.cursor.char_range()).map(|r| r.primary.index.0)
}

/// Put the caret of the message box at a character, and focus the box.
#[cfg(not(target_arch = "wasm32"))]
fn place_caret(ctx: &egui::Context, at: usize) {
    let mut state = egui::TextEdit::load_state(ctx, input_id()).unwrap_or_default();
    state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(at))));
    egui::TextEdit::store_state(ctx, input_id(), state);
    ctx.memory_mut(|m| m.request_focus(input_id()));
}

/// The message box, with the pills of its picks and quotes drawn as pills. A pill is text (see
/// [`pills`]), so the box edits, selects and pastes as always; what is added here: the caret goes
/// after a pill just made, Backspace and Delete take a pill whole, typing `@` asks the host to open
/// the picker where the `@` was, and the pointer on a pill shows what it stands for.
#[cfg(not(target_arch = "wasm32"))]
fn pill_input(chat: &mut AgentChat, view: &PanelView, ui: &mut egui::Ui, focused: bool, hint: &str) -> egui::Response {
    let ctx = ui.ctx().clone();
    let t = Tokens::get();
    if let Some(at) = chat.caret_to.take() {
        place_caret(&ctx, at);
    }
    // Backspace right after a pill, Delete right before one: the whole pill goes.
    if focused
        && let Some(r) = egui::TextEdit::load_state(&ctx, input_id()).and_then(|s| s.cursor.char_range())
        && r.primary == r.secondary
    {
        let at = r.primary.index.0;
        let known_pick = |id: u32| chat.pills.iter().any(|p| p.id == id);
        let known_quote = |id: u32| chat.quotes.iter().any(|q| q.id == id);
        let pick_spans = pills::spans(&chat.input);
        let quote_spans = pills::quote_spans(&chat.input);
        let all_known =
            pick_spans.into_iter().filter(|s| known_pick(s.id)).chain(quote_spans.into_iter().filter(|s| known_quote(s.id))).collect::<Vec<_>>();
        let back = all_known.iter().find(|s| s.end == at).cloned();
        let forward = all_known.iter().find(|s| s.start == at).cloned();
        // Plain, and with the word-delete modifiers (Ctrl, Alt): a word would take only part of a mark.
        let modifiers = |k: egui::Key, ui: &egui::Ui| {
            [egui::Modifiers::NONE, egui::Modifiers::CTRL, egui::Modifiers::ALT]
                .into_iter()
                .find(|m| ui.input(|i| i.key_pressed(k) && i.modifiers.matches_exact(*m)))
        };
        let hit = match (back, forward) {
            (Some(span), _) if let Some(m) = modifiers(egui::Key::Backspace, ui) => Some((span, egui::Key::Backspace, m)),
            (_, Some(span)) if let Some(m) = modifiers(egui::Key::Delete, ui) => Some((span, egui::Key::Delete, m)),
            _ => None,
        };
        if let Some((span, key, m)) = hit {
            ui.input_mut(|i| i.consume_key(m, key));
            chat.input = pills::remove(&chat.input, span.start, span.end);
            place_caret(&ctx, span.start);
        }
    }
    let before = chat.input_chars;
    let font = egui::FontId::proportional(t.font_label);
    let look = {
        let ids: Vec<(u32, bool)> = chat.pills.iter().enumerate().map(|(n, p)| (p.id, chat.gone.pills.get(n).copied().unwrap_or(false))).collect();
        move |id: u32| {
            ids.iter().find(|(pill, _)| *pill == id).map(|(_, gone)| pills::Look {
                background: t.accent_soft,
                text: if *gone { t.text_dim } else { t.text },
                gone: *gone,
            })
        }
    };
    let quote_look = {
        let quote_ids: Vec<u32> = chat.quotes.iter().map(|q| q.id).collect();
        move |id: u32| quote_ids.contains(&id).then_some(pills::Look { background: t.accent_soft, text: t.selected_ink, gone: false })
    };
    let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, wrap: f32| {
        ui.fonts_mut(|f| f.layout_job(pills::job_with_quotes(text.as_str(), &font, t.text, wrap, &look, &quote_look)))
    };
    let out = ui_kit::assistant_input_laid_out(ui, input_id(), &mut chat.input, hint, &mut layouter);
    let chars = chat.input.chars().count();
    chat.input_chars = chars;
    for span in pills::quote_spans(&chat.input) {
        if chat.quotes.iter().any(|q| q.id == span.id) {
            let row = out.galley.pos_from_cursor(egui::text::CCursor::new(span.start + 2));
            solidcraft_ui_registry::publish_handle(&format!("agent_chat:input:quote:{}", span.id), out.galley_pos + row.center().to_vec2());
        }
    }
    // `@` typed as a new word opens the picker (the host opens it after the frame), and is not
    // left in the text.
    if out.response.changed()
        && chars == before + 1
        && let Some(at) = out.cursor_range.map(|r| r.primary.index.0).filter(|at| *at > 0)
    {
        let typed: Vec<char> = chat.input.chars().skip(at.saturating_sub(2)).take(2).collect();
        let (prev, last) = if at >= 2 { (typed.first().copied(), typed.get(1).copied()) } else { (None, typed.first().copied()) };
        // Not while another tool or dialog is open (the picker would not open and the @ would be lost),
        // and not in the middle of an input method's composition.
        let composing = ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Ime(_))));
        if last == Some('@') && prev.is_none_or(char::is_whitespace) && !view.dialog_open && !composing {
            chat.input = pills::remove(&chat.input, at - 1, at);
            chat.input_chars = chars - 1;
            place_caret(&ctx, at - 1);
            chat.actions.push(PanelAction::StartPick { at: Some(at - 1) });
        }
    }
    // The pointer on a pill lights what it stands for in the model, or shows the full quoted text.
    if out.response.hovered()
        && let Some(pos) = ui.input(|i| i.pointer.hover_pos())
    {
        let at = out.galley.cursor_from_pos(pos - out.galley_pos).index.0;
        let over_pick = pills::spans(&chat.input).into_iter().find(|s| s.start <= at && at < s.end);
        if let Some(pill) = over_pick.and_then(|s| chat.pills.iter().find(|p| p.id == s.id)) {
            chat.hovered = Some(Hovered::Pill(pill.id));
            let tip = pill.context.items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>().join("\n");
            return out.response.response.backing_on_hover_text(tip);
        }
        let over_quote = pills::quote_spans(&chat.input).into_iter().find(|s| s.start <= at && at < s.end);
        if let Some(quote) = over_quote.and_then(|s| chat.quotes.iter().find(|q| q.id == s.id)) {
            return out.response.response.backing_on_hover_text(&quote.full_text);
        }
    }
    out.response.response
}

/// The files for the next message, as chips in rows that fit the chat: a picture's thumbnail (or
/// a file mark), the name cut to fit, and a × that takes the file off. Laid out by hand: egui
/// wraps plain widgets, not framed groups, and one row wider than the chat widens all below it.
/// Past eight files and [`CHIPS_MAX_HEIGHT`], the rows scroll.
#[cfg(not(target_arch = "wasm32"))]
fn attachment_chips(chat: &mut AgentChat, ui: &mut egui::Ui) {
    // Thumbnails of files no longer on the message are let go.
    let keep: Vec<u64> = chat.attachments.iter().filter(|f| f.thumb.is_some()).map(|f| f.id).collect();
    chat.thumbs.retain(|k, _| keep.contains(k));
    if chat.files() == 0 {
        return;
    }
    let (mut remove, mut stop) = (None, None);
    // The files read, then those still being read (each takes its place once it is done).
    let read = chat.attachments.len();
    let indices: Vec<usize> = (0..chat.files()).collect();
    let most = if chat.files() > attach::MAX_FILES { CHIPS_MAX_HEIGHT } else { f32::INFINITY };
    egui::ScrollArea::vertical().id_salt("sc_agent_chat_chips").max_height(most).auto_shrink([false, true]).show(ui, |ui| {
        let gap = ui.spacing().item_spacing.x;
        let avail = ui.available_width().max(1.0);
        let w = CHIP_W.min(avail);
        let per_row = (((avail + gap) / (w + gap)).floor() as usize).max(1);
        for row in indices.chunks(per_row) {
            ui.horizontal(|ui| {
                for &i in row {
                    if let Some(f) = chat.attachments.get(i) {
                        if chip(ui, &mut chat.thumbs, f, i, w) {
                            remove = Some(i);
                        }
                    } else if let Some(l) = chat.loading.get(i - read)
                        && loading_chip(ui, &l.name, l.importing(), i - read, w)
                    {
                        stop = Some(i - read);
                    }
                }
            });
        }
    });
    if let Some(i) = remove
        && i < chat.attachments.len()
    {
        chat.attachments.remove(i);
    }
    // Taken off while it is read: its reader's answer is dropped with it.
    if let Some(i) = stop
        && i < chat.loading.len()
    {
        chat.loading.remove(i);
    }
}

/// What a chip says when the pointer rests on it: the file's name; for one that goes by its path,
/// that place (and for a folder, what the agent does with it).
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn chip_tip(f: &attach::Attachment) -> String {
    match &f.content {
        attach::Content::Reference { path, .. } => path.display().to_string(),
        attach::Content::Folder { path, .. } => format!("{}\n{}", path.display(), tr!("ui.agent_chat_folder_tip")),
        _ => f.name.clone(),
    }
}

/// What a chip's × says: an imported part stays in the design when it comes off the message.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn remove_tip(f: &attach::Attachment) -> &'static str {
    tr_by_id(if matches!(f.content, attach::Content::Imported) { "ui.agent_chat_remove_imported" } else { "ui.agent_chat_remove_file" })
}

/// The chip of a file still being read or imported: a spinner, the name, and a × that takes it
/// off (an import goes on: its part lands in the design).
#[cfg(not(target_arch = "wasm32"))]
fn loading_chip(ui: &mut egui::Ui, name: &str, importing: bool, i: usize, w: f32) -> bool {
    let t = Tokens::get();
    let mut clicked = false;
    let r = crate::ui_kit::Container::show_backing(
        ui,
        egui::Frame::NONE
            .fill(t.toolbar)
            .stroke(t.control_border_stroke(t.border))
            .corner_radius(t.control_radius)
            .inner_margin(egui::Margin::symmetric(4, 3)),
        |ui| {
            let inner = (w - 10.0).max(40.0);
            ui.set_width(inner);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let doing = tr_by_id(if importing { "ui.agent_chat_file_importing" } else { "ui.agent_chat_file_loading" });
                let mark = ui.add(egui::Spinner::new().size(t.form_icon_size)).backing_on_hover_text(doing).rect.width();
                let name_w = (inner - mark - 18.0 - 8.0).max(8.0);
                ui.allocate_ui(vec2(name_w, 20.0), |ui| {
                    ui.set_width(name_w);
                    ui.add(egui::Label::new(RichText::new(name).size(t.font_small).color(t.text_dim)).truncate())
                })
                .inner
                .backing_on_hover_text(name);
                let (r, x) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
                let c = r.center();
                let s = Stroke::new(1.3, if x.hovered() { t.text } else { t.text_dim });
                ui.painter().line_segment([c + vec2(-3.5, -3.5), c + vec2(3.5, 3.5)], s);
                ui.painter().line_segment([c + vec2(-3.5, 3.5), c + vec2(3.5, -3.5)], s);
                solidcraft_ui_registry::publish_handle(&format!("agent_chat:file_loading_remove:{i}"), c);
                clicked = x
                    .backing_on_hover_text(tr_by_id(if importing { "ui.agent_chat_remove_imported" } else { "ui.agent_chat_remove_file" }))
                    .clicked();
            });
        },
    );
    solidcraft_ui_registry::publish_handle(&format!("agent_chat:file_loading:{i}"), r.response.rect.center());
    clicked
}

/// One file chip, `w` wide in all; true when its × was clicked.
#[cfg(not(target_arch = "wasm32"))]
fn chip(ui: &mut egui::Ui, thumbs: &mut std::collections::HashMap<u64, egui::TextureHandle>, f: &attach::Attachment, i: usize, w: f32) -> bool {
    let t = Tokens::get();
    let mut clicked = false;
    let r = crate::ui_kit::Container::show_backing(
        ui,
        egui::Frame::NONE
            .fill(t.toolbar)
            .stroke(t.control_border_stroke(t.border))
            .corner_radius(t.control_radius)
            .inner_margin(egui::Margin::symmetric(4, 3)),
        |ui| {
            let inner = (w - 10.0).max(40.0);
            ui.set_width(inner);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let mark = match &f.thumb {
                    Some(img) => {
                        let tex = thumbs
                            .entry(f.id)
                            .or_insert_with(|| ui.ctx().load_texture(format!("sc_attach_{}", f.id), (**img).clone(), egui::TextureOptions::LINEAR));
                        let size = tex.size_vec2();
                        ui.image((tex.id(), size * (22.0 / size.x.max(size.y).max(1.0)))).rect.width()
                    }
                    None if matches!(f.content, attach::Content::Folder { .. }) => {
                        // A folder: a body with a tab on its top left.
                        let (r, _) = ui.allocate_exact_size(vec2(28.0, 20.0), Sense::hover());
                        let s = Stroke::new(1.2, t.text_dim);
                        let body = Rect::from_min_max(pos2(r.left() + 3.0, r.top() + 5.0), pos2(r.right() - 3.0, r.bottom() - 2.0));
                        let tab = Rect::from_min_max(pos2(body.left(), r.top() + 2.0), pos2(body.left() + 9.0, body.top()));
                        ui.painter().rect_stroke(body, 1.5, s, egui::StrokeKind::Inside);
                        ui.painter().rect_filled(tab, 1.0, t.text_dim);
                        r.width()
                    }
                    None => {
                        // A page marked with the file's type.
                        let (r, _) = ui.allocate_exact_size(vec2(28.0, 20.0), Sense::hover());
                        let color = if matches!(f.content, attach::Content::Pdf { .. }) { t.error } else { t.text_dim };
                        ui.painter().rect_stroke(r.shrink2(vec2(1.0, 1.0)), 2.0, Stroke::new(1.2, color), egui::StrokeKind::Inside);
                        ui.painter().text(
                            r.center(),
                            Align2::CENTER_CENTER,
                            f.mark(),
                            egui::FontId::proportional(solidcraft_theme::Tokens::get().font_micro),
                            color,
                        );
                        r.width()
                    }
                };
                let name_w = (inner - mark - 18.0 - 8.0).max(8.0);
                ui.allocate_ui(vec2(name_w, 20.0), |ui| {
                    ui.set_width(name_w);
                    ui.add(egui::Label::new(RichText::new(&f.name).size(t.font_small)).truncate())
                })
                .inner
                .backing_on_hover_text(chip_tip(f));
                let (r, x) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
                let c = r.center();
                let s = Stroke::new(1.3, if x.hovered() { t.text } else { t.text_dim });
                ui.painter().line_segment([c + vec2(-3.5, -3.5), c + vec2(3.5, 3.5)], s);
                ui.painter().line_segment([c + vec2(-3.5, 3.5), c + vec2(3.5, -3.5)], s);
                solidcraft_ui_registry::publish_handle(&format!("agent_chat:file_remove:{i}"), c);
                clicked = x.backing_on_hover_text(remove_tip(f)).clicked();
            });
        },
    );
    solidcraft_ui_registry::publish_target(&format!("agent_chat:file:{i}"), r.response.rect);
    clicked
}

/// The + button: choose files, several at once, or paste the clipboard's picture. For a coding
/// agent, folders too, and files of any type (in one dialog where the host's dialog mixes them;
/// else one item for each).
#[cfg(not(target_arch = "wasm32"))]
fn add_menu(chat: &mut AgentChat, view: &PanelView, ui: &mut egui::Ui) {
    let takes_paths = view.current.as_ref().is_some_and(|e| !e.kind.is_api());
    let entry = |id: &str, label: &'static str, handle: &str, tip: Option<&'static str>| {
        let mut item = ui_kit::Item::action(id, solidcraft_ui_text::tr_by_id(label), if id == "paste_picture" { "paste" } else { "open" });
        item.aliases.push(handle.into());
        item.tip = tip.map(|key| solidcraft_ui_text::tr_by_id(key).to_string());
        item
    };
    let mut items = if !takes_paths {
        vec![entry("add_file", "ui.agent_chat_add_file", "agent_chat:add_file", None)]
    } else if view.mixed_picker {
        vec![entry("add_any", "ui.agent_chat_add_any", "agent_chat:add_any", Some("ui.agent_chat_add_folder_tip"))]
    } else {
        vec![
            entry("add_file", "ui.agent_chat_add_file", "agent_chat:add_file", None),
            entry("add_folder", "ui.agent_chat_add_folder", "agent_chat:add_folder", Some("ui.agent_chat_add_folder_tip")),
        ]
    };
    items.push(entry("paste_picture", "ui.agent_chat_paste_picture", "agent_chat:paste_picture", None));
    let response = ui_kit::assistant_add(ui, ui.is_enabled(), tr!("ui.agent_chat_add"));
    solidcraft_ui_registry::publish_handle("agent_chat:add", response.rect.center());
    let picked = ui_kit::Menu::button_items(&response, &items);
    if let Some(item) = picked {
        match item.id.as_str() {
            "add_file" => chat.actions.push(PanelAction::ChooseAttachment),
            "add_any" => chat.actions.push(PanelAction::ChooseAny),
            "add_folder" => chat.actions.push(PanelAction::ChooseFolder),
            "paste_picture" => chat.actions.push(PanelAction::PastePicture),
            _ => {}
        }
    }
}

/// A tool call as its card shows it.
#[cfg(not(target_arch = "wasm32"))]
struct ToolCall<'a> {
    /// The agent's title, shown when there are no words for the call.
    title: &'a str,
    /// What it did in words (#1457).
    summary: Option<&'a str>,
    kind: &'a str,
    status: Option<ToolStatus>,
    input: Option<&'a Value>,
    output: Option<&'a str>,
    /// When the call came in, the time now (ms), and whether the agent is still at it.
    stamp: times::Stamp,
    now: f64,
    live: bool,
}

/// Longest raw text shown under a card's Details (characters).
#[cfg(not(target_arch = "wasm32"))]
const MAX_DETAIL: usize = 8000;

/// Display text for a tool call and whether it should use monospace.
#[cfg(not(target_arch = "wasm32"))]
fn tool_label(title: &str, words: Option<&str>) -> (String, bool) {
    if let Some(words) = words {
        return (words.to_owned(), false);
    }
    let head = title.split_whitespace().next().unwrap_or_default();
    if crate::agent_label::is_mcp_id(head) {
        return (crate::agent_label::name(head), false);
    }
    (summary::plain_title(title), true)
}

/// Summary of the currently active command in a collapsed tool run, preferring `InProgress`.
#[cfg(not(target_arch = "wasm32"))]
fn active_tool_label(items: &[Item], units: summary::Units<'_>) -> Option<String> {
    let active = items.iter().find(|item| matches!(item, Item::Tool { status: Some(ToolStatus::InProgress), .. })).or_else(|| {
        items.iter().find(|item| matches!(item, Item::Tool { status, .. } if !matches!(status, Some(ToolStatus::Completed | ToolStatus::Failed))))
    });
    let Some(Item::Tool { title, input, output, .. }) = active else {
        return None;
    };
    let words = summary::summary(title, input.as_ref(), output.as_deref(), false, units);
    let (label, _) = tool_label(title, words.as_deref());
    let compact = compact_text(label.trim(), 60);
    (!compact.is_empty()).then_some(compact)
}

#[cfg(not(target_arch = "wasm32"))]
fn header_click_label(ui: &mut egui::Ui, text: RichText, truncate: bool) -> egui::Response {
    let mut label = egui::Label::new(text).sense(Sense::click()).selectable(false);
    if truncate {
        label = label.truncate();
    }
    ui.add(label).on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Whether a transcript item belongs inside a collapsible tool-call run.
#[cfg(not(target_arch = "wasm32"))]
fn is_tool_run_item(item: &Item) -> bool {
    matches!(item, Item::Tool { .. })
}

/// Failed tool calls and tool calls waiting for approval stay visible even when their run is collapsed.
#[cfg(not(target_arch = "wasm32"))]
fn tool_pinned_visible(item: &Item) -> bool {
    matches!(item, Item::Tool { status: Some(ToolStatus::Failed | ToolStatus::Pending), .. })
}

/// Single-click header for a run of two or more consecutive tool calls; returns whether it toggled.
#[cfg(not(target_arch = "wasm32"))]
fn tool_group_header(ui: &mut egui::Ui, n: usize, id: Id, open: bool, items: &[Item], units: summary::Units<'_>) -> bool {
    let t = Tokens::get();
    let count = items.iter().filter(|item| matches!(item, Item::Tool { .. })).count();
    let failed = items.iter().filter(|item| matches!(item, Item::Tool { status: Some(ToolStatus::Failed), .. })).count();
    let active = (!open).then(|| active_tool_label(items, units)).flatten();
    ui.push_id(id, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = t.space_4;
            let (rect, _) = ui.allocate_exact_size(vec2(t.control_height, t.control_height), Sense::hover());
            let tip = if open { tr!("ui.agent_chat_tools_hide") } else { tr!("ui.agent_chat_tools_show") };
            let arrow = ui_kit::disclosure_button_at(ui, rect, open, tip);
            solidcraft_ui_registry::publish_handle(&format!("agent_chat:tools:{n}"), arrow.rect.center());
            let count_str = count.to_string();
            let count_text = if count == 1 {
                tr!("ui.agent_chat_tools_count_one", count = &count_str)
            } else {
                tr!("ui.agent_chat_tools_count_other", count = &count_str)
            };
            let mut toggled = arrow.clicked();
            toggled |= header_click_label(ui, RichText::new(count_text).semibold().color(t.text).size(t.font_caption), false).clicked();
            if failed > 0 {
                let failed_str = failed.to_string();
                let failed_text = if failed == 1 {
                    tr!("ui.agent_chat_tools_failed_one", count = &failed_str)
                } else {
                    tr!("ui.agent_chat_tools_failed_other", count = &failed_str)
                };
                toggled |= header_click_label(ui, RichText::new("·").color(t.text_dim).size(t.font_small), false).clicked();
                toggled |= header_click_label(ui, RichText::new(failed_text).color(t.error).size(t.font_small), false).clicked();
            }
            if let Some(active_name) = active {
                toggled |= header_click_label(ui, RichText::new("·").color(t.text_dim).size(t.font_small), false).clicked();
                toggled |= header_click_label(ui, RichText::new(&active_name).color(t.text_dim).size(t.font_small), true)
                    .backing_on_hover_text(&active_name)
                    .clicked();
            }
            toggled
        })
        .inner
    })
    .inner
}

/// A tool call as a card: its state and what it did in words on one line (the agent's own title
/// when there are none); a click on the line unfolds Details, the raw arguments and what it
/// returned.
#[cfg(not(target_arch = "wasm32"))]
fn tool_card(ui: &mut egui::Ui, n: usize, call: &ToolCall) {
    let t = Tokens::get();
    let status = call.status;
    let (color, mark, state) = match status {
        Some(ToolStatus::Completed) => (t.form_success, ui_kit::AssistantToolState::Done, "ui.ai_tool_done"),
        Some(ToolStatus::Failed) => (t.error, ui_kit::AssistantToolState::Failed, "ui.ai_tool_failed"),
        Some(ToolStatus::InProgress) => (t.accent, ui_kit::AssistantToolState::Running, "ui.ai_tool_running"),
        _ => (t.text_dim, ui_kit::AssistantToolState::Pending, "ui.ai_tool_waiting"),
    };
    let details = call.input.is_some() || call.output.is_some();
    ui_kit::assistant_tool_row(ui, status == Some(ToolStatus::Failed), |ui| {
        ui.set_width(ui.available_width());
        let id = ui.make_persistent_id(("sc_agent_tool", n));
        let mut state_ = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
        let head = ui.allocate_ui_with_layout(vec2(ui.available_width(), t.control_height + t.space_2), Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = t.space_8;
            ui_kit::assistant_tool_status(ui, mark);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if details {
                    let (rect, _) = ui.allocate_exact_size(vec2(t.space_14, t.space_14), Sense::hover());
                    ui_kit::disclosure(ui.painter(), rect.center(), state_.is_open(), t.text_dim);
                    ui.label(RichText::new(tr!("ui.ai_tool_details")).size(t.font_small).color(t.text_dim));
                }
                // A running call counts how long it has run ("running for 30 s").
                let running = (call.live && status == Some(ToolStatus::InProgress)).then(|| times::running(&call.stamp, call.now)).flatten();
                ui.label(RichText::new(running.as_deref().unwrap_or(tr_by_id(state))).size(t.font_small).color(color));
                if !call.kind.is_empty() && call.kind != "other" {
                    ui.label(RichText::new(call.kind).size(t.font_small).color(t.text_dim));
                }
                if running.is_none() {
                    time_label(ui, n, &call.stamp, call.now);
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let (label, monospace) = tool_label(call.title, call.summary);
                    let mut text = RichText::new(label).size(t.font_caption).color(t.text);
                    if monospace {
                        text = text.monospace();
                    }
                    ui.add(egui::Label::new(text).truncate().selectable(false)).backing_on_hover_text(call.title);
                });
            });
        });
        let click = ui.interact(head.response.rect, id.with("head"), Sense::click());
        solidcraft_ui_registry::publish_handle(&format!("agent_chat:tool:{n}"), head.response.rect.center());
        if details && click.clicked() {
            state_.toggle(ui);
        }
        if details {
            click.backing_on_hover_text(tr!("ui.ai_tool_unfold"));
        }
        state_.show_body_unindented(ui, |ui| {
            ui.indent(id.with("detail"), |ui| {
                if let Some(input) = call.input {
                    let text = serde_json::to_string_pretty(input).unwrap_or_default();
                    let copy = tool_detail(ui, tr!("ui.ai_tool_arguments"), &text, id.with("in"));
                    solidcraft_ui_registry::publish_handle(&format!("agent_chat:tool:{n}:copy:arguments"), copy.rect.center());
                }
                if let Some(o) = call.output {
                    let copy = tool_detail(ui, tr!("ui.ai_tool_result"), o, id.with("out"));
                    solidcraft_ui_registry::publish_handle(&format!("agent_chat:tool:{n}:copy:result"), copy.rect.center());
                }
            });
        });
    });
}

/// One part of a card's Details: a bounded, scrolling preview and a Copy action for the full text.
#[cfg(not(target_arch = "wasm32"))]
fn tool_detail(ui: &mut egui::Ui, heading: &str, text: &str, id: Id) -> egui::Response {
    let t = Tokens::get();
    let copy = ui
        .horizontal(|ui| {
            ui.label(RichText::new(heading).size(t.font_small).color(t.text_dim));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui_kit::button(ui, tr!("ui.agent_chat_copy"), ui_kit::Button::Small)).inner
        })
        .inner;
    if copy.clicked() {
        ui.ctx().copy_text(text.to_owned());
    }
    let shown: String =
        if text.chars().count() > MAX_DETAIL { text.chars().take(MAX_DETAIL).chain(std::iter::once('…')).collect() } else { text.to_string() };
    ui_kit::assistant_tool_detail(ui, |ui| {
        ui.set_min_width(ui.available_width());
        egui::ScrollArea::vertical().id_salt(id).max_height(180.0).show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(shown).monospace().size(t.font_small)).selectable(true).wrap());
        });
    });
    copy
}

/// A small status mark drawn as a shape (no glyph a system font might lack): filled when the
/// step is running or done, hollow while it waits.
#[cfg(not(target_arch = "wasm32"))]
fn status_dot(ui: &mut egui::Ui, color: Color32, filled: bool) {
    let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
    if filled {
        ui.painter().circle_filled(r.center(), 4.0, color);
    } else {
        ui.painter().circle_stroke(r.center(), 3.5, Stroke::new(1.2, color));
    }
}

/// A custom command as the picker shows it: the program's file name and its arguments, cut short.
pub(super) fn short_command(line: &str) -> String {
    let argv = acp::split_command(line);
    let mut parts: Vec<String> = argv.iter().map(|a| a.rsplit(['/', '\\']).next().unwrap_or(a).to_string()).collect();
    if parts.is_empty() {
        parts.push(line.to_string());
    }
    let s = parts.join(" ");
    if s.chars().count() > 40 { format!("{}…", s.chars().take(40).collect::<String>()) } else { s }
}

/// Quote an argument for the command field when it holds spaces.
pub(super) fn quote(a: &str) -> String {
    if a.is_empty() || a.contains(char::is_whitespace) || a.contains('"') { format!("\"{}\"", a.replace('"', "\\\"")) } else { a.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_discovery_explains_the_sandbox() {
        const CHILD: &str = "SOLIDCRAFT_TEST_SANDBOX_MESSAGE";
        if let Ok(case) = std::env::var(CHILD) {
            let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
            app.agent_chat.detection = Some(discover::Detection::default());
            assert!(agents::entries(&app).is_empty());
            let message = no_agents_message();
            if case == "flatpak" {
                assert!(message.contains("sandbox"), "{message}");
                assert!(message.contains("restart"), "{message}");
                let ctx = crate::fonts::test_context();
                let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(300.0, 900.0))), ..Default::default() };
                let view = PanelView::of(&mut app, &ctx);
                for _ in 0..2 {
                    let mut output = ctx.run_ui(input.clone(), |ui| picker(&mut app.agent_chat, &view, ui));
                    assert!(crate::test_support::text_shapes(&output).any(|text| text.galley.text() == message));
                    assert!(crate::test_support::text_shapes(&output).any(|text| text.galley.text() == FLATPAK_OVERRIDE));
                    output.textures_delta.clear();
                }
                let at = solidcraft_ui_registry::handle_at("agent_chat:flatpak_override").expect("copy override");
                let mut copied = false;
                for pressed in [true, false] {
                    let mut output = ctx.run_ui(egui::RawInput { events: crate::test_support::pointer(at, pressed), ..input.clone() }, |ui| {
                        picker(&mut app.agent_chat, &view, ui)
                    });
                    copied |= output
                        .platform_output
                        .commands
                        .iter()
                        .any(|command| matches!(command, egui::OutputCommand::CopyText(text) if text == FLATPAK_OVERRIDE));
                    output.textures_delta.clear();
                }
                assert!(copied, "Copy preserves the complete override command");
            } else {
                // #1458: the Snap can't start what the install list installs, so it says why instead.
                let snap = case == "snap";
                assert_eq!(message, tr_by_id(if snap { "ui.agent_chat_snap_none_found" } else { "ui.agent_chat_none_found" }));
                const INSTALL: &str = "npm install -g @example/agent";
                let missing = discover::Missing { id: "example", name: "Example agent", install: INSTALL };
                app.agent_chat.detection = Some(discover::Detection { missing: vec![missing], ..Default::default() });
                let ctx = crate::fonts::test_context();
                let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(300.0, 900.0))), ..Default::default() };
                let view = PanelView::of(&mut app, &ctx);
                for _ in 0..2 {
                    let mut output = ctx.run_ui(input.clone(), |ui| picker(&mut app.agent_chat, &view, ui));
                    if snap {
                        assert!(crate::test_support::text_shapes(&output).any(|text| text.galley.text() == message));
                    }
                    assert_eq!(crate::test_support::text_shapes(&output).any(|text| text.galley.text() == INSTALL), !snap, "{case}");
                    output.textures_delta.clear();
                }
            }
            return;
        }
        // Another snap's variables (SolidCraft started from a confined editor's terminal) are not the Snap.
        let cases: [(&str, &[(&str, &str)]); 4] = [
            ("flatpak", &[("FLATPAK_ID", "io.tangencylabs.solidcraft")]),
            ("snap", &[("SNAP", "/snap/solidcraft/12"), ("SNAP_NAME", "solidcraft")]),
            ("another snap", &[("SNAP", "/snap/code/200"), ("SNAP_NAME", "code")]),
            ("native", &[]),
        ];
        for (case, env) in cases {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child.args(["--exact", "agent_chat::panel::tests::empty_discovery_explains_the_sandbox", "--nocapture"]);
            child.env(CHILD, case);
            for name in ["FLATPAK_ID", "SNAP", "SNAP_NAME"] {
                child.env_remove(name);
            }
            child.envs(env.iter().copied());
            assert!(child.status().unwrap().success(), "{case}");
        }
    }

    #[test]
    fn custom_commands_show_short_in_the_picker() {
        assert_eq!(short_command("python3 -I /very/long/path/to/mock_agent.py"), "python3 -I mock_agent.py");
        assert!(short_command(&"x".repeat(100)).ends_with('…'));
    }

    /// The panel records what was asked and sends nothing itself: the host runs it after the frame.
    #[test]
    fn the_send_button_records_the_message_for_the_host_to_send() {
        let ctx = crate::fonts::test_context();
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        app.agent_chat.detection = Some(discover::Detection::default());
        app.agent_chat.picking = Some(false);
        app.agent_chat.state = Some(State::Ready);
        app.agent_chat.input = "Make a plate".to_string();
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(440.0, 720.0));
        let frame = |app: &mut SolveApp, events: Vec<egui::Event>| {
            solidcraft_ui_registry::clear_handles();
            let input = egui::RawInput { screen_rect: Some(screen), focused: true, events, ..Default::default() };
            let mut output = ctx.run_ui(input, |ui| {
                let prefs = AgentPanelPrefs::read(&app.preferences);
                let view = PanelView::of(app, ui.ctx());
                ui_kit::scope(ui, |ui| desktop_body(&mut app.agent_chat, &view, ui, Flow::Tall, &prefs));
            });
            output.textures_delta.clear();
        };
        // The composer settles its height over the first frames.
        for _ in 0..3 {
            frame(&mut app, Vec::new());
        }
        let at = solidcraft_ui_registry::handle_at("agent_chat:send").expect("the send button is drawn");
        for pressed in [true, false] {
            frame(&mut app, crate::test_support::pointer(at, pressed));
        }
        assert_eq!(app.agent_chat.actions, [PanelAction::Send { text: "Make a plate".into(), steer: false }]);
        assert!(app.agent_chat.items.is_empty(), "the panel itself sends nothing");
    }

    /// An empty installation says what to do next beside the composer. The disabled Send
    /// button and Enter cannot discard the draft or start a failed connection (#18763).
    #[test]
    fn no_agent_composer_disables_send_and_offers_setup() {
        let ctx = crate::fonts::test_context();
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        app.agent_chat.detection = Some(discover::Detection::default());
        app.agent_chat.picking = Some(false);
        app.agent_chat.input = "Make a plate".into();
        assert!(agents::entries(&app).is_empty());
        for _ in 0..4 {
            composer_frame(&ctx, &mut app, Vec::new());
        }
        assert!(solidcraft_ui_registry::rect_of("agent_chat:setup_hint").is_some(), "the explanation is beside the composer");
        assert!(solidcraft_ui_registry::handle_at("agent_chat:setup").is_some(), "Add agent is one click away");
        let send = solidcraft_ui_registry::handle_at("agent_chat:send").expect("the Send button");
        for pressed in [true, false] {
            composer_frame(&ctx, &mut app, crate::test_support::pointer(send, pressed));
        }
        assert!(app.agent_chat.actions.is_empty(), "the disabled button starts no send");
        finish_composer(
            &mut app.agent_chat,
            ComposerOutcome {
                height: 0.0,
                send_clicked: false,
                stop_clicked: false,
                enter: true,
                steer: true,
                esc: false,
                no_agent: true,
                locked: false,
            },
        );
        assert!(app.agent_chat.actions.is_empty(), "Enter and Ctrl+Enter also cannot send");
        assert_eq!(app.agent_chat.input, "Make a plate", "the draft stays until setup is complete");

        let setup = solidcraft_ui_registry::handle_at("agent_chat:setup").unwrap();
        for pressed in [true, false] {
            composer_frame(&ctx, &mut app, crate::test_support::pointer(setup, pressed));
        }
        assert_eq!(app.agent_chat.actions, [PanelAction::AddAgent], "the setup button opens Add agent");
        assert_eq!(app.agent_chat.input, "Make a plate");
    }

    /// The button that continues a task the agent could not finish asks the host to continue it
    /// (#16318); the panel itself continues nothing.
    #[test]
    fn the_continue_button_records_the_task_to_continue() {
        let ctx = crate::fonts::test_context();
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        app.agent_chat.state = Some(State::Ready);
        app.agent_chat.unfinished = Some(("make a gearbox".into(), false, None, Vec::new()));
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(440.0, 720.0));
        let frame = |app: &mut SolveApp, events: Vec<egui::Event>| {
            solidcraft_ui_registry::clear_handles();
            let input = egui::RawInput { screen_rect: Some(screen), focused: true, events, ..Default::default() };
            let view = PanelView::of(app, &ctx);
            // The conversation is drawn in the room it has before it scrolls (#17355).
            let mut output = ctx.run_ui(input, |ui| {
                let room = ui.available_height();
                ui_kit::scope(ui, |ui| {
                    conversation(&mut app.agent_chat, &view, ui, room);
                })
            });
            output.textures_delta.clear();
        };
        frame(&mut app, Vec::new());
        let at = solidcraft_ui_registry::handle_at("agent_chat:continue").expect("the continue button is drawn");
        for pressed in [true, false] {
            frame(&mut app, crate::test_support::pointer(at, pressed));
        }
        assert_eq!(app.agent_chat.actions, [PanelAction::Continue]);
        assert!(app.agent_chat.unfinished.is_some(), "the panel itself continues nothing");
    }

    /// The composer of `app` drawn once with `events`, as the host draws it, its actions left unrun.
    fn composer_frame(ctx: &egui::Context, app: &mut SolveApp, events: Vec<egui::Event>) {
        solidcraft_ui_registry::clear_handles();
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(440.0, 720.0));
        let input = egui::RawInput { screen_rect: Some(screen), focused: true, events, ..Default::default() };
        let mut output = ctx.run_ui(input, |ui| {
            let prefs = AgentPanelPrefs::read(&app.preferences);
            let view = PanelView::of(app, ui.ctx());
            ui_kit::scope(ui, |ui| desktop_body(&mut app.agent_chat, &view, ui, Flow::Tall, &prefs));
        });
        output.textures_delta.clear();
    }

    /// A chat ready to take a message, with "Make a plate" in the box.
    fn ready_app() -> SolveApp {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        app.agent_chat.detection = Some(discover::Detection::default());
        app.agent_chat.picking = Some(false);
        app.agent_chat.state = Some(State::Ready);
        app.agent_chat.input = "Make a plate".to_string();
        app
    }

    /// Pick context records where its pill goes (the caret in the box) for the host to open the
    /// picker; the panel opens no dialog itself.
    #[test]
    fn the_pick_context_button_records_the_pick_for_the_host() {
        let ctx = crate::fonts::test_context();
        let mut app = ready_app();
        // The caret is after "Make".
        app.agent_chat.caret_to = Some(4);
        for _ in 0..3 {
            composer_frame(&ctx, &mut app, Vec::new());
        }
        let at = solidcraft_ui_registry::handle_at("agent_chat:pick_context").expect("the button is drawn");
        for pressed in [true, false] {
            composer_frame(&ctx, &mut app, crate::test_support::pointer(at, pressed));
        }
        assert_eq!(app.agent_chat.actions, [PanelAction::StartPick { at: Some(4) }]);
        assert!(app.dialog.is_none(), "the panel opens no picker itself");
    }

    /// `@` typed where a word starts leaves the text and records a pick at its place for the host;
    /// the panel opens no dialog itself.
    #[test]
    fn an_at_sign_records_a_pick_where_it_was_typed() {
        let ctx = crate::fonts::test_context();
        let mut app = ready_app();
        app.agent_chat.input = "match ".into();
        app.agent_chat.caret_to = Some(6);
        for _ in 0..3 {
            composer_frame(&ctx, &mut app, Vec::new());
        }
        composer_frame(&ctx, &mut app, vec![egui::Event::Text("@".into())]);
        assert_eq!(app.agent_chat.input, "match ", "the @ is not left in the text");
        assert_eq!(app.agent_chat.actions, [PanelAction::StartPick { at: Some(6) }]);
        assert!(app.dialog.is_none(), "the panel opens no picker itself");
    }

    /// What a host with no agents, no selection and nothing open shows the panel.
    fn plain_view(shared: bool) -> PanelView {
        PanelView {
            shown: true,
            document: "Plate".into(),
            revision: Revision::of(&solidcraft_engine::Session::default().doc),
            undo_history: None,
            hole_review: None,
            model_view_visible: true,
            model_changes: None,
            units: "mm".into(),
            decimals: 2,
            agents: Vec::new(),
            current: None,
            permission_agent: None,
            permission: agents::Mode::default(),
            selected: 0,
            dialog_open: false,
            turn_limit: 0,
            thinking_folded: true,
            model_warning: None,
            toggle_keys: Vec::new(),
            capturing_keys: false,
            rtl: false,
            shared,
            composer_height: None,
            mixed_picker: false,
            busy_other_tab: None,
            entity_index: Default::default(),
            follow_opened_tabs: true,
            legacy_header_controls: false,
            composer_models: Default::default(),
        }
    }

    /// A conversation ready to send "Make a plate", with no app.
    fn plain_chat() -> AgentChat {
        let mut chat = AgentChat::default();
        chat.open = true;
        chat.input = "Make a plate".into();
        chat.detection = Some(discover::Detection::default());
        chat.picking = Some(false);
        chat.state = Some(State::Ready);
        chat
    }

    /// The panel draws from the chat's state and plain host data, with no app, and returns what
    /// was asked.
    #[test]
    fn the_panel_draws_from_plain_state_and_returns_the_message_to_send() {
        let ctx = crate::fonts::test_context();
        let mut chat = plain_chat();
        let view = plain_view(false);
        let mut prefs = AgentPanelPrefs { popped: false, window: None };
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 800.0));
        let frame = |chat: &mut AgentChat, prefs: &mut AgentPanelPrefs, events: Vec<egui::Event>| {
            solidcraft_ui_registry::clear_handles();
            let input = egui::RawInput { screen_rect: Some(screen), focused: true, events, ..Default::default() };
            let mut output = ctx.run_ui(input, |ui| draw_content(chat, &view, prefs, ui, Flow::Tall));
            output.textures_delta.clear();
        };
        for _ in 0..3 {
            frame(&mut chat, &mut prefs, Vec::new());
        }
        let at = solidcraft_ui_registry::handle_at("agent_chat:send").expect("the send button is drawn");
        for pressed in [true, false] {
            frame(&mut chat, &mut prefs, crate::test_support::pointer(at, pressed));
        }
        assert_eq!(chat.actions, [PanelAction::Send { text: "Make a plate".into(), steer: false }]);
        assert!(chat.items.is_empty(), "the panel itself sends nothing");
    }

    /// In the shared host's body the content keeps what the host measures (the composer's
    /// height, the height it needs, the text box that takes the keyboard) for the host to take
    /// after drawing, rather than handing it over itself.
    #[test]
    fn shared_content_reports_its_measures_for_the_host_to_take() {
        let ctx = crate::fonts::test_context();
        let mut chat = plain_chat();
        let view = plain_view(true);
        let prefs = AgentPanelPrefs { popped: false, window: None };
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(440.0, 720.0));
        let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
        let mut layer = None;
        let mut output = ctx.run_ui(input, |ui| {
            layer = Some(ui.layer_id());
            draw_content(&mut chat, &view, &prefs, ui, Flow::Tall);
        });
        output.textures_delta.clear();
        let report = std::mem::take(&mut chat.report);
        assert!(report.composer_height.is_some_and(|h| h > 0.0), "the composer's height is kept");
        let (drawn_on, _, height) = report.extent.expect("the height the content needs is kept");
        assert_eq!(Some(drawn_on), layer);
        assert!(height > 0.0);
        let input = solidcraft_ui_registry::rect_of("agent_chat:input").expect("the text box is drawn");
        assert_eq!(report.focus.iter().map(|r| r.rect).collect::<Vec<_>>(), [input], "the text box takes the keyboard");
        assert!(chat.actions.is_empty());
    }

    /// The first frame after the chat opens already looks for agents, so it says it is looking
    /// rather than that none were found.
    #[test]
    fn the_first_frame_after_opening_shows_the_agents_being_detected() {
        let ctx = crate::fonts::test_context();
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        toggle(&mut app);
        assert!(app.agent_chat.open && app.agent_chat.detection.is_none() && app.agent_chat.detecting.is_none());
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 800.0))), ..Default::default() };
        let mut output = ctx.run_ui(input, |ui| {
            prepare_shared(&mut app, ui.ctx());
            shared_content(&mut app, ui, Flow::Tall);
        });
        let detecting = tr_by_id("ui.agent_chat_detecting");
        let shown = crate::test_support::text_shapes(&output).any(|text| text.galley.text() == detecting);
        output.textures_delta.clear();
        assert!(shown, "the first frame says it is detecting");
    }

    #[test]
    fn assistant_header_and_composer_keep_actions_inside_each_panel_width() {
        for dark in [false, true] {
            solidcraft_theme::set_dark(dark);
            for width in [280.0, 440.0, 760.0] {
                let ctx = crate::fonts::test_context();
                solidcraft_theme::apply(&ctx);
                let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
                app.agent_chat.detection = Some(discover::Detection::default());
                app.agent_chat.picking = Some(false);
                app.agent_chat.state = Some(State::Ready);
                app.agent_chat.input = "Make a plate".to_string();
                let input =
                    egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width + 16.0, 720.0))), ..Default::default() };
                for _ in 0..2 {
                    solidcraft_ui_registry::clear_handles();
                    let mut output = ctx.run_ui(input.clone(), |ui| {
                        ui.set_width(width);
                        ui_kit::scope(ui, |ui| {
                            let mut prefs = AgentPanelPrefs::read(&app.preferences);
                            let view = PanelView::of(&mut app, ui.ctx());
                            header(&mut app.agent_chat, &view, ui, &mut prefs);
                            desktop_body(&mut app.agent_chat, &view, ui, Flow::Tall, &prefs);
                        });
                    });
                    output.textures_delta.clear();
                }
                let controls: Vec<_> = ["close", "newchat", "dock", "permissions", "send"]
                    .into_iter()
                    .map(|name| {
                        let key = format!("agent_chat:{name}");
                        let rect = solidcraft_ui_registry::rect_of(&key).unwrap_or_else(|| panic!("missing {key}"));
                        assert!(rect.left() >= 0.0 && rect.right() <= width + 16.0, "{key} outside {width}: {rect:?}");
                        rect
                    })
                    .collect();
                for (i, a) in controls.iter().enumerate() {
                    for b in controls.iter().skip(i + 1) {
                        assert!(!a.shrink(0.5).intersects(b.shrink(0.5)), "overlapping Assistant controls at {width}: {a:?} {b:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn assistant_permissions_keep_provider_choices_and_responsive_approval_actions() {
        for width in [280.0, 440.0, 760.0] {
            let ctx = crate::fonts::test_context();
            let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
            app.agent_chat.items.push(Item::Permission {
                key: 4,
                title: "Run solid.fillet".into(),
                answer: None,
                plan: None,
                options: vec![
                    PermissionOption { id: "reject".into(), name: "Deny".into(), kind: "reject_once".into() },
                    PermissionOption { id: "remember".into(), name: "Always allow".into(), kind: "allow_always".into() },
                    PermissionOption { id: "once".into(), name: "Allow once".into(), kind: "allow_once".into() },
                    PermissionOption { id: "custom".into(), name: "Review details".into(), kind: "provider_specific".into() },
                ],
            });
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width + 16.0, 720.0))), ..Default::default() };
            solidcraft_ui_registry::clear_handles();
            let view = PanelView::of(&mut app, &ctx);
            let mut output = ctx.run_ui(input, |ui| {
                ui.set_width(width);
                ui_kit::scope(ui, |ui| conversation(&mut app.agent_chat, &view, ui, 720.0));
            });
            output.textures_delta.clear();
            for id in ["reject", "remember", "once", "custom"] {
                let at = solidcraft_ui_registry::handle_at(&format!("agent_chat:permission:{id}")).expect("provider option retained");
                assert!(at.x > 0.0 && at.x < width + 16.0, "choice outside {width}: {id} {at:?}");
            }
            let once = solidcraft_ui_registry::handle_at("agent_chat:permission:once").expect("once");
            let always = solidcraft_ui_registry::handle_at("agent_chat:permission:remember").expect("always");
            assert!(once.x > always.x, "primary once choice remains on the right");
            assert_eq!(app.agent_chat.waiting(), 1, "drawing never answers an approval");
        }
    }

    /// The plan a question asks the user to approve is drawn in it, inside the panel and above its
    /// answers, at every width (#19571).
    #[test]
    fn the_plan_a_question_asks_to_approve_is_shown_above_its_answers() {
        for width in [280.0, 440.0, 760.0] {
            let ctx = crate::fonts::test_context();
            let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
            app.agent_chat.items.push(Item::Permission {
                key: 9,
                title: "Ready to code?".into(),
                answer: None,
                plan: Some("# Plan: a block with a hole\n\n1. `solid.box` 40 x 20 x 10 mm, named Block.\n2. A 5 mm hole through its centre.".into()),
                options: vec![
                    PermissionOption { id: "exit-plan-default".into(), name: "Yes, manually approve edits".into(), kind: "allow_once".into() },
                    PermissionOption { id: "reject".into(), name: "No, keep planning".into(), kind: "reject_once".into() },
                ],
            });
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width + 16.0, 720.0))), ..Default::default() };
            solidcraft_ui_registry::clear_handles();
            let view = PanelView::of(&mut app, &ctx);
            let mut output = ctx.run_ui(input, |ui| {
                ui.set_width(width);
                ui_kit::scope(ui, |ui| conversation(&mut app.agent_chat, &view, ui, 720.0));
            });
            output.textures_delta.clear();
            let plan = solidcraft_ui_registry::rect_of("agent_chat:plan").expect("the plan is drawn");
            assert!(plan.left() >= 0.0 && plan.right() <= width + 16.0, "plan outside {width}: {plan:?}");
            assert!(plan.height() > 40.0, "a heading and two steps: {plan:?}");
            for id in ["exit-plan-default", "reject"] {
                let at = solidcraft_ui_registry::handle_at(&format!("agent_chat:permission:{id}")).expect("answer drawn");
                assert!(at.y > plan.bottom(), "{id} below the plan at {width}: {at:?} {plan:?}");
            }
        }
    }

    /// The closed mode picker is as wide as the agent's mode name, not cut down to 70 points.
    #[test]
    fn assistant_mode_picker_shows_the_mode_name_whole() {
        let ctx = crate::fonts::test_context();
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        app.agent_chat.state = Some(State::Ready);
        app.agent_chat.detection = Some(discover::Detection::default());
        app.agent_chat.agent_id = Some("fixture".into());
        app.preferences.agents.push(agents::AgentConfig {
            id: "fixture".into(),
            name: "Agent".into(),
            command: "fixture".into(),
            ..Default::default()
        });
        app.agent_chat.modes = vec![("acceptEdits".into(), "Accept Edits".into()), ("plan".into(), "Plan Mode".into())];
        app.agent_chat.mode = "acceptEdits".into();
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(456.0, 720.0))), ..Default::default() };
        solidcraft_ui_registry::clear_handles();
        let view = PanelView::of(&mut app, &ctx);
        let mut name = 0.0;
        let mut output = ctx.run_ui(input, |ui| {
            ui.set_width(440.0);
            let t = Tokens::get();
            name = ui.painter().layout_no_wrap("Accept Edits".into(), egui::FontId::proportional(t.font_label), t.text).size().x;
            ui_kit::scope(ui, |ui| switcher(&mut app.agent_chat, &view, ui));
        });
        output.textures_delta.clear();
        let mode = solidcraft_ui_registry::rect_of("agent_chat:mode").expect("mode picker drawn");
        assert!(mode.width() >= name + 20.0, "the picker ({:.1}) holds the name ({name:.1}) and its arrow: {mode:?}", mode.width());
        assert!(mode.right() <= 456.0, "inside the panel: {mode:?}");
    }

    #[test]
    fn assistant_agent_mode_and_model_wrap_without_escaping_narrow_width() {
        let ctx = crate::fonts::test_context();
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        app.agent_chat.state = Some(State::Ready);
        app.agent_chat.detection = Some(discover::Detection::default());
        app.agent_chat.agent_id = Some("fixture".into());
        app.preferences.agents.push(agents::AgentConfig {
            id: "fixture".into(),
            name: "A coding agent with a long descriptive name".into(),
            command: "fixture".into(),
            ..Default::default()
        });
        app.agent_chat.modes = vec![("edit".into(), "A provider mode with a long descriptive label".into())];
        app.agent_chat.mode = "edit".into();
        app.agent_chat.models = vec![
            acp::ModelInfo {
                id: "model".into(),
                name: "A provider with a long name · A model with a long descriptive label".into(),
                description: String::new(),
            },
            acp::ModelInfo { id: "other".into(), name: "Another provider · model".into(), description: String::new() },
        ];
        app.agent_chat.model = "model".into();
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(296.0, 720.0))), ..Default::default() };
        solidcraft_ui_registry::clear_handles();
        let view = PanelView::of(&mut app, &ctx);
        let mut output = ctx.run_ui(input, |ui| {
            ui.set_width(280.0);
            ui_kit::scope(ui, |ui| switcher(&mut app.agent_chat, &view, ui));
        });
        output.textures_delta.clear();
        let rects: Vec<_> = ["switcher", "mode", "model"]
            .into_iter()
            .map(|name| {
                let rect = solidcraft_ui_registry::rect_of(&format!("agent_chat:{name}")).expect("picker retained");
                assert!(rect.left() >= 0.0 && rect.right() <= 296.0, "{name} outside narrow panel: {rect:?}");
                rect
            })
            .collect();
        for (n, a) in rects.iter().enumerate() {
            for b in rects.iter().skip(n + 1) {
                assert!(!a.shrink(0.5).intersects(b.shrink(0.5)), "picker overlap: {a:?} {b:?}");
            }
        }
    }

    /// Models from one provider: the closed model picker is as wide as the current model's name,
    /// not cut down to `gpt-` (#11265).
    #[test]
    fn assistant_model_picker_shows_a_single_provider_model_name_whole() {
        let ctx = crate::fonts::test_context();
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        app.agent_chat.state = Some(State::Ready);
        app.agent_chat.detection = Some(discover::Detection::default());
        app.agent_chat.agent_id = Some("fixture".into());
        app.preferences.agents.push(agents::AgentConfig {
            id: "fixture".into(),
            name: "Endpoint".into(),
            command: "fixture".into(),
            ..Default::default()
        });
        app.agent_chat.models =
            ["gpt-5.4-mini", "gpt-5.4"].into_iter().map(|id| acp::ModelInfo { id: id.into(), name: id.into(), description: String::new() }).collect();
        app.agent_chat.model = "gpt-5.4-mini".into();
        assert!(app.agent_chat.model_providers().is_empty(), "one provider");
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(456.0, 720.0))), ..Default::default() };
        solidcraft_ui_registry::clear_handles();
        let view = PanelView::of(&mut app, &ctx);
        let mut name = 0.0;
        let mut output = ctx.run_ui(input, |ui| {
            ui.set_width(440.0);
            let t = Tokens::get();
            name = ui.painter().layout_no_wrap("gpt-5.4-mini".into(), egui::FontId::proportional(t.font_label), t.text).size().x;
            ui_kit::scope(ui, |ui| switcher(&mut app.agent_chat, &view, ui));
        });
        output.textures_delta.clear();
        let model = solidcraft_ui_registry::rect_of("agent_chat:model").expect("model picker drawn");
        assert!(model.width() >= name + 20.0, "the picker ({:.1}) holds the name ({name:.1}) and its arrow: {model:?}", model.width());
        assert!(model.right() <= 456.0, "inside the panel: {model:?}");
    }

    /// Draws a new chat with one agent in a panel of `size`, a few frames as the app does, and
    /// returns the texts drawn in the last one.
    fn new_chat_texts(size: egui::Vec2) -> Vec<String> {
        let ctx = crate::fonts::test_context();
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        app.preferences.agents.push(agents::AgentConfig { id: "plate".into(), name: "Plate agent".into(), ..Default::default() });
        app.agent_chat.detection = Some(discover::Detection::default());
        app.agent_chat.picking = Some(false);
        app.agent_chat.state = Some(State::Ready);
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)), ..Default::default() };
        let mut texts = Vec::new();
        for _ in 0..3 {
            solidcraft_ui_registry::clear_handles();
            let mut output = ctx.run_ui(input.clone(), |ui| {
                let mut prefs = AgentPanelPrefs::read(&app.preferences);
                let view = PanelView::of(&mut app, ui.ctx());
                header(&mut app.agent_chat, &view, ui, &mut prefs);
                desktop_body(&mut app.agent_chat, &view, ui, Flow::Tall, &prefs);
            });
            texts = crate::test_support::text_shapes(&output).map(|text| text.galley.text().to_string()).collect();
            output.textures_delta.clear();
        }
        texts
    }

    /// A new chat's short introduction and the hint to type sit just above the message box, not
    /// at the top of an empty panel (#11256).
    #[test]
    fn a_new_chat_introduces_itself_just_above_the_message_box() {
        let texts = new_chat_texts(vec2(440.0, 720.0));
        for id in ["ui.agent_chat_intro_short", "ui.agent_chat_privacy", "ui.agent_chat_hint"] {
            assert!(texts.iter().any(|text| text == tr_by_id(id)), "{id} is drawn: {texts:?}");
        }
        assert!(!texts.iter().any(|text| text == tr!("ui.agent_chat_intro")), "the long introduction is not");
        let intro = solidcraft_ui_registry::rect_of("agent_chat:intro").expect("the introduction is drawn");
        let conversation = solidcraft_ui_registry::rect_of("agent_chat:conversation").expect("the conversation is drawn");
        let composer = solidcraft_ui_registry::rect_of("agent_chat:composer_box").expect("the message box is drawn");
        let t = Tokens::get();
        assert!(intro.top() > conversation.top() + 100.0, "the introduction is not at the top: {intro:?} in {conversation:?}");
        assert!(intro.bottom() <= conversation.bottom(), "the introduction is not cut off: {intro:?} in {conversation:?}");
        let gap = composer.top() - intro.bottom();
        assert!((0.0..=t.space_12 * 3.0).contains(&gap), "the hint sits just above the message box: {gap} between {intro:?} and {composer:?}");
    }

    /// In a panel too short for the short introduction, the hint to type stays in view just above
    /// the message box and the start of the introduction scrolls up.
    #[test]
    fn a_new_chat_introduction_taller_than_the_panel_keeps_the_hint_in_view() {
        new_chat_texts(vec2(300.0, 260.0));
        let intro = solidcraft_ui_registry::rect_of("agent_chat:intro").expect("the introduction is drawn");
        let conversation = solidcraft_ui_registry::rect_of("agent_chat:conversation").expect("the conversation is drawn");
        assert!(intro.height() > conversation.height(), "the introduction is taller than the conversation: {intro:?} in {conversation:?}");
        assert!(intro.bottom() <= conversation.bottom(), "the hint is not cut off: {intro:?} in {conversation:?}");
        assert!(intro.bottom() > conversation.top(), "the hint is not scrolled out of view: {intro:?} in {conversation:?}");
    }

    /// #23867: the assistant on bare Alt takes a right Alt press and its release, and a key the
    /// later shortcut pass reads keeps the chord it had: Ctrl+Alt+T while AltGr was held, T before
    /// it was pressed, in one frame or across two.
    #[test]
    fn the_assistant_on_alt_leaves_other_keys_their_altgr_chord() {
        use egui::{Key, Modifiers};
        let key = |key, pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
        let ctx = crate::fonts::test_context();
        let keys = ["Alt".to_string()];
        for (frames, expected) in [
            (
                vec![vec![key(Key::AltRight, true), key(Key::T, true), key(Key::T, false), key(Key::AltRight, false)]],
                vec![(true, vec!["Ctrl+Alt+T"])],
            ),
            (vec![vec![key(Key::T, true), key(Key::AltRight, true), key(Key::AltRight, false)]], vec![(true, vec!["T"])]),
            (
                vec![
                    vec![key(Key::AltRight, true), key(Key::T, true)],
                    vec![key(Key::T, false), key(Key::T, true), key(Key::AltRight, false), key(Key::T, true)],
                ],
                vec![(true, vec!["Ctrl+Alt+T"]), (false, vec!["Ctrl+Alt+T", "T"])],
            ),
        ] {
            let mut seen = Vec::new();
            for events in frames {
                let raw = egui::RawInput { events, ..Default::default() };
                let mut out = ctx.run_ui(raw, |ui| {
                    let toggled = toggle_pressed_on(ui.ctx(), &keys, true);
                    let names: Vec<String> = ui.input(|input| {
                        crate::keymap::chord_keys_on(input, true)
                            .into_iter()
                            .filter(|c| c.pressed)
                            .map(|c| crate::keymap::key_name(c.key, c.modifiers))
                            .collect()
                    });
                    seen.push((toggled, names));
                });
                out.textures_delta.clear();
            }
            let expected: Vec<(bool, Vec<String>)> = expected.into_iter().map(|(t, n)| (t, n.into_iter().map(String::from).collect())).collect();
            assert_eq!(seen, expected);
        }
    }
}
