//! Bind the shared host to existing application content, without owning that content.
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;

use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_engine::panels::*;

use super::*;

const VIEWPORT: &str = "solidcraft.panels";
const MAX_ACTIONS: usize = 16;
const WORKSPACES: [(&str, &str, &str); 5] = [
    ("solidcraft.classic", "Classic", "classic"),
    ("solidcraft.modelling", "Modelling", "modelling"),
    ("solidcraft.sketch", "Sketch", "sketch"),
    ("solidcraft.render", "Render", "render"),
    ("solidcraft.review", "Review", "review"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Product {
    Browser,
    History,
    Assistant,
    RenderBrowser,
    RenderLibrary,
    RenderInspector,
    RenderShots,
    SketchOptions,
    Bom,
    DrawingSheets,
    DrawingInspector,
    Timeline2d,
    PartsLibrary,
    ScriptRecorder,
}
impl Product {
    const ALL: &[Self] = &[
        Self::Browser,
        Self::History,
        Self::Assistant,
        Self::RenderBrowser,
        Self::RenderLibrary,
        Self::RenderInspector,
        Self::RenderShots,
        Self::SketchOptions,
        Self::Bom,
        Self::DrawingSheets,
        Self::DrawingInspector,
        Self::Timeline2d,
        Self::PartsLibrary,
        Self::ScriptRecorder,
    ];
    const NEW_RENDER: [Self; 3] = [Self::RenderLibrary, Self::RenderInspector, Self::RenderShots];

    fn all_map<T>(f: impl FnMut(Self) -> T) -> [T; Self::ALL.len()] {
        let mut f = f;
        std::array::from_fn(|index| f(Self::ALL[index]))
    }

    fn index(self) -> usize {
        match self {
            Self::Browser => 0,
            Self::History => 1,
            Self::Assistant => 2,
            Self::RenderBrowser => 3,
            Self::RenderLibrary => 4,
            Self::RenderInspector => 5,
            Self::RenderShots => 6,
            Self::SketchOptions => 7,
            Self::Bom => 8,
            Self::DrawingSheets => 9,
            Self::DrawingInspector => 10,
            Self::Timeline2d => 11,
            Self::PartsLibrary => 12,
            Self::ScriptRecorder => 13,
        }
    }
    fn visible(self, app: &crate::SolveApp) -> bool {
        match self {
            Self::Browser => app.ui.show_browser,
            Self::RenderBrowser => app.render_workspace.view.browser_open,
            Self::History => app.ui.show_timeline,
            Self::Timeline2d => false,
            Self::Assistant => app.agent_chat.open,
            Self::RenderLibrary => true,
            Self::RenderInspector => crate::render_workspace::inspector_visible(app),
            Self::RenderShots => app.preferences.render_shots_strip,
            Self::SketchOptions => true,
            Self::Bom => crate::bom_panel::available(app),
            Self::DrawingSheets => crate::drawing_workspace::sheets_visible(app),
            Self::DrawingInspector => crate::drawing_workspace::inspector_visible(app),
            Self::PartsLibrary => app.preferences.library_open,
            Self::ScriptRecorder => crate::recorder_panel::available(app),
        }
    }
    fn set_visible(self, app: &mut crate::SolveApp, open: bool) {
        match self {
            Self::Browser => app.ui.show_browser = open,
            Self::RenderBrowser => app.render_workspace.view.browser_open = open,
            Self::History => app.ui.show_timeline = open,
            Self::Timeline2d => {}
            Self::Assistant => app.agent_chat.open = open,
            Self::RenderLibrary => {}
            Self::RenderInspector => crate::render_workspace::set_inspector_visible(app, open),
            Self::RenderShots => app.preferences.render_shots_strip = open,
            Self::DrawingSheets => crate::drawing_workspace::set_sheets_visible(app, open),
            Self::DrawingInspector if !open && crate::drawing_workspace::inspector_visible(app) => {
                crate::drawing_workspace::close_panel(app);
            }
            Self::DrawingInspector => {}
            Self::Bom if !open => app.bom = None,
            Self::ScriptRecorder if !open => crate::recorder_panel::close(app),
            Self::PartsLibrary => app.preferences.library_open = open,
            Self::Bom | Self::ScriptRecorder | Self::SketchOptions => {}
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Browser => "browser",
            Self::History => "history",
            Self::Assistant => "assistant",
            Self::RenderBrowser => "render-browser",
            Self::RenderLibrary => "render-library",
            Self::RenderInspector => "render-inspector",
            Self::RenderShots => "render-shots",
            Self::SketchOptions => crate::sketch_palette::INSTANCE_ID,
            Self::Bom => "bom",
            Self::DrawingSheets => "drawing-sheets",
            Self::DrawingInspector => "drawing-inspector",
            Self::Timeline2d => "timeline-2d",
            Self::PartsLibrary => "parts-library",
            Self::ScriptRecorder => "script-recorder",
        }
    }
    fn kind(self) -> &'static str {
        match self {
            Self::Browser => "solidcraft.browser",
            Self::History => "solidcraft.history",
            Self::Assistant => "solidcraft.assistant",
            Self::RenderBrowser => "solidcraft.render_browser",
            Self::RenderLibrary => "solidcraft.render_library",
            Self::RenderInspector => "solidcraft.render_inspector",
            Self::RenderShots => "solidcraft.render_shots",
            Self::SketchOptions => "solidcraft.sketch_options",
            Self::Bom => "solidcraft.bom",
            Self::DrawingSheets => "solidcraft.drawing_sheets",
            Self::DrawingInspector => "solidcraft.drawing_inspector",
            Self::Timeline2d => "solidcraft.timeline_2d",
            Self::PartsLibrary => "solidcraft.parts_library",
            Self::ScriptRecorder => "solidcraft.script_recorder",
        }
    }
    fn title_key(self) -> &'static str {
        match self {
            Self::Browser => "ui.browser_title",
            Self::History | Self::Timeline2d => "ui.history_title",
            Self::Assistant => "ui.assistant",
            Self::RenderBrowser => "render.page_scene",
            Self::RenderLibrary => "render.library_title",
            Self::RenderInspector => "render.inspector",
            Self::RenderShots => "render.ribbon_shots",
            Self::SketchOptions => "ui.palette_sketch_options",
            Self::Bom => crate::bom_panel::TITLE_KEY,
            Self::DrawingSheets => "ui.drawing_sheets.title",
            Self::DrawingInspector => "ui.drawing_sheets.settings",
            Self::PartsLibrary => "parts_library.title",
            Self::ScriptRecorder => crate::recorder_panel::TITLE_KEY,
        }
    }
    fn icon(self) -> &'static str {
        match self {
            Self::SketchOptions => "sketch",
            Self::Bom => "bom",
            Self::DrawingSheets => "ws_drawing",
            Self::DrawingInspector => "settings",
            Self::PartsLibrary => "folder",
            Self::ScriptRecorder => "timeline_play",
            _ => "list",
        }
    }

    fn from_instance(instance: &InstanceId) -> PanelResult<Self> {
        Self::ALL.iter().copied().find(|product| product.id() == instance.0).ok_or_else(|| error(Rule::MissingTarget, "unknown application panel"))
    }
    /// Offered in the current context and not hidden for the window's size.
    fn available(self, app: &crate::SolveApp) -> bool {
        self.offered(app) && !app.shell.small_window.hides(self.id())
    }
    /// Offered in the current context, whatever the window's size.
    fn offered(self, app: &crate::SolveApp) -> bool {
        if !crate::plugin_workspaces::builtin_available(app, self.id()) {
            return false;
        }
        let render = crate::render_workspace::active(app);
        match self {
            Self::Browser => !render && !crate::render_ui::focused(app),
            Self::History => !render && !crate::drawing_workspace::active(app) && !app.preferences.history_in_browser,
            Self::Timeline2d => false,
            Self::Assistant => crate::agent_chat::shown(app) && !app.preferences.agent_chat_popped,
            Self::RenderBrowser | Self::RenderLibrary | Self::RenderInspector | Self::RenderShots => render && !crate::render_ui::focused(app),
            Self::SketchOptions => {
                !render
                    && (crate::sketch_palette::editing(app)
                        || crate::sketch_palette::image_tool(app)
                        || crate::forms_prototype::card_shown(app)
                        || crate::assemble_snap::bar_shown(app))
            }
            Self::Bom => crate::bom_panel::available(app),
            Self::ScriptRecorder => crate::recorder_panel::available(app),
            Self::DrawingSheets => {
                crate::drawing_workspace::active(app)
                    && !matches!(app.preferences.drawing_sheets_visibility.as_str(), "legacy" | "off")
                    && app.session.drawing("drawing.inspect").is_ok()
            }
            Self::DrawingInspector => crate::drawing_workspace::inspector_visible(app),
            Self::PartsLibrary => !render && !crate::render_ui::focused(app),
        }
    }
    fn default_zone(self, placement: &crate::prefs::Prefs) -> Zone {
        match self {
            Self::History if !placement.timeline_left => Zone::Bottom,
            Self::Assistant if placement.agent_chat_side == "right" => Zone::Right,
            Self::RenderBrowser | Self::RenderLibrary if placement.render_browser_side == "right" => Zone::Right,
            Self::RenderShots | Self::Timeline2d => Zone::Bottom,
            Self::RenderInspector if placement.render_inspector_side != "left" => Zone::Right,
            Self::SketchOptions | Self::Bom | Self::ScriptRecorder => Zone::Right,
            Self::DrawingInspector if placement.drawing_panel_side != "left" => Zone::Right,
            _ => Zone::Left,
        }
    }

    fn column_owner(self, stack_history: bool) -> Self {
        match self {
            Self::History if stack_history => Self::Browser,
            Self::DrawingSheets => Self::Browser,
            Self::RenderLibrary => Self::RenderBrowser,
            _ => self,
        }
    }

    fn header_actions(self) -> Vec<HeaderActionSpec> {
        let entries: Vec<(&str, &str, &str)> = match self {
            Self::History | Self::Timeline2d => {
                let mut entries = vec![
                    ("first", "ui.history_first", "timeline_first"),
                    ("back", "ui.history_back", "timeline_back"),
                    ("play", "cmd.timeline_play", "timeline_play"),
                    ("forward", "ui.history_forward", "timeline_forward"),
                    ("last", "ui.history_last", "timeline_last"),
                ];
                // At the header's right end: the 2D options, then the view icon that raises the row to the 2D timeline or lowers it to the 1D strip.
                // The app shows the one that fits the height (`sync_timeline_header`).
                entries.extend([
                    (TIMELINE_SETTINGS, "ui.timeline_2d_settings", "display"),
                    (TIMELINE_EXPAND, "ui.timeline_2d_show", "timeline_2d"),
                    (TIMELINE_COLLAPSE, "ui.timeline_2d_hide", "timeline_1d"),
                ]);
                entries
            }
            Self::Assistant => vec![
                ("follow-opened-tabs", "ui.agent_follow_opened_tabs_tip", "eye"),
                ("new-chat", "ui.agent_chat_new", "new"),
                #[cfg(not(target_arch = "wasm32"))]
                ("export-chat", "ui.agent_chat_export", "export"),
                (DELETE_NOTES, "cmd.design_notes.clear", "delete"),
            ],
            Self::RenderBrowser => vec![
                ("by-object", "render.tree_by_object", "list"),
                ("by-look", "render.tree_by_look", "list"),
                ("search", "render.tree_search", "zoom"),
            ],
            Self::RenderLibrary => vec![
                ("grid", "render.library_grid", "grid"),
                ("list", "render.library_list", "list"),
                ("references", "render.stage_panels.surfaces_references", "library"),
            ],
            Self::RenderInspector => vec![("remove", "render.inspector_remove", "delete")],
            Self::DrawingSheets => vec![("add-sheet", "ui.drawing_sheets.add", "plus")],
            Self::Browser => vec![("magnifier", "ui.browser_search_hint", "zoom")],
            Self::PartsLibrary => vec![
                ("refresh", "parts_library.refresh", "update"),
                ("sort", "parts_library.sort", "sort_by"),
                ("choose-folder", "parts_library.choose_another", "folder"),
                ("design-folder", "parts_library.design_folder", "open"),
            ],
            Self::RenderShots | Self::SketchOptions | Self::Bom | Self::ScriptRecorder | Self::DrawingInspector => Vec::new(),
        };
        entries.into_iter().map(|(id, key, icon)| HeaderActionSpec { id: ControlId(id.into()), label_key: key.into(), icon: icon.into() }).collect()
    }
    pub(super) fn presentation(self, app: &crate::SolveApp) -> PanelPresentation {
        if self == Self::SketchOptions {
            return crate::sketch_palette::shared_presentation(app).unwrap_or_else(|| self.empty_presentation());
        }
        let mut presentation = self.empty_presentation();
        if self == Self::ScriptRecorder {
            match app.session.recorder.state {
                solidcraft_engine::recorder::RecorderState::Recording => {
                    presentation.status = Some(tr!("recorder.state_recording").into());
                    presentation.attention = true;
                }
                solidcraft_engine::recorder::RecorderState::Paused => {
                    presentation.status = Some(tr!("recorder.state_paused").into());
                }
                solidcraft_engine::recorder::RecorderState::Idle => {}
            }
        }
        if self == Self::Assistant {
            let waiting = app.agent_chat.waiting();
            let state = app.agent_chat.state();
            presentation.status = Some(if waiting > 0 { tr!("ui.assistant_waiting", count = &waiting.to_string()) } else { state.label().into() });
            presentation.attention = waiting > 0
                || matches!(state, crate::agent_chat::State::NeedsAuth | crate::agent_chat::State::Exited | crate::agent_chat::State::Failed);
        }
        if self == Self::DrawingInspector {
            presentation.title = crate::drawing_workspace::inspector_title(app).into();
        }
        if self == Self::Browser && crate::drawing_workspace::active(app) && app.session.drawing("drawing.inspect").is_ok() {
            presentation.status = Some(tr!(app, "ui.drawing_browser_one_drawing").into());
        }
        presentation.actions = match self {
            Self::History | Self::Timeline2d => crate::ui_kit::HistoryTransport::shown(app.preferences.history_play_button)
                .iter()
                .map(|control| {
                    let availability = crate::timeline::transport_availability(app, *control);
                    RuntimeAction {
                        id: ControlId(control.id().into()),
                        label: control.label(app.timeline_playback.is_some(), crate::timeline::play_labels(app)).into(),
                        enabled: availability.is_ok(),
                        disabled_reason: availability.err(),
                        pressed: (*control == crate::ui_kit::HistoryTransport::Play).then_some(app.timeline_playback.is_some()),
                    }
                })
                // No header button: a row of the History list's ⋯ menu (T-7454).
                .chain((self == Self::History && crate::timeline::history_is_list(app)).then(|| RuntimeAction {
                    id: ControlId(SKETCH_CONTENTS.into()),
                    label: tr!("prefs.history_sketch_contents").into(),
                    enabled: true,
                    disabled_reason: None,
                    pressed: Some(app.preferences.history_sketch_contents),
                }))
                // The view buttons and the 2D options work in the bottom row only: History at a side, floating or in its own window offers none.
                .chain(
                    self.header_actions()
                        .into_iter()
                        .filter(|_| !crate::timeline::history_is_list(app))
                        .filter(|spec| [TIMELINE_SETTINGS, TIMELINE_EXPAND, TIMELINE_COLLAPSE].contains(&spec.id.0.as_str()))
                        .map(|spec| RuntimeAction {
                            id: spec.id,
                            label: solidcraft_ui_text::tr_by_id(&spec.label_key).into(),
                            enabled: true,
                            disabled_reason: None,
                            pressed: None,
                        }),
                )
                .collect(),
            Self::Assistant => self
                .header_actions()
                .into_iter()
                // Only a design that keeps notes has any to delete.
                .filter(|action| action.id.0 != DELETE_NOTES || !app.session.doc.design_notes.entries.is_empty())
                .map(|action| {
                    let follow_action = action.id.0 == "follow-opened-tabs";
                    let label_key = if follow_action && !app.preferences.agent_follow_opened_tabs {
                        "ui.agent_follow_opened_tabs_off_tip"
                    } else {
                        action.label_key.as_str()
                    };
                    #[cfg(not(target_arch = "wasm32"))]
                    let enabled = action.id.0 != "export-chat" || app.agent_chat.can_export_conversation();
                    #[cfg(target_arch = "wasm32")]
                    let enabled = true;
                    RuntimeAction {
                        label: if action.id.0 == DELETE_NOTES {
                            crate::agent_chat::delete_notes_label(app.session.doc.design_notes.entries.len())
                        } else {
                            solidcraft_ui_text::tr_by_id(label_key).into()
                        },
                        id: action.id,
                        enabled,
                        disabled_reason: (!enabled).then(|| tr!("ui.agent_chat_export_empty").into()),
                        pressed: follow_action.then_some(app.preferences.agent_follow_opened_tabs),
                    }
                })
                .collect(),
            Self::RenderBrowser => [
                ("by-object", "render.tree_by_object", !app.render_workspace.view.by_look),
                ("by-look", "render.tree_by_look", app.render_workspace.view.by_look),
                ("search", "render.tree_search", app.render_workspace.view.search_objects),
            ]
            .into_iter()
            .map(|(id, key, pressed)| RuntimeAction {
                id: ControlId(id.into()),
                label: solidcraft_ui_text::tr_by_id(key).into(),
                enabled: true,
                disabled_reason: None,
                pressed: Some(pressed),
            })
            .collect(),
            Self::RenderLibrary => {
                presentation.title = crate::render_workspace::library::library_title(app);
                crate::render_workspace::library::library_mode(app).map_or_else(Vec::new, |mode| {
                    self.header_actions()
                        .into_iter()
                        .enumerate()
                        .map(|(index, action)| RuntimeAction {
                            id: action.id,
                            label: solidcraft_ui_text::tr_by_id(&action.label_key).into(),
                            enabled: true,
                            disabled_reason: None,
                            pressed: Some(mode == index),
                        })
                        .collect()
                })
            }
            Self::RenderInspector => {
                use crate::render_workspace::inspector_panel as inspector;
                let (title, icon) = inspector::shared_title(app);
                presentation.title = title;
                presentation.icon = icon.into();
                presentation.status = inspector::shared_status(app);
                inspector::shared_remove_available(app)
                    .then(|| RuntimeAction {
                        id: ControlId("remove".into()),
                        label: tr!("render.inspector_remove").into(),
                        enabled: true,
                        disabled_reason: None,
                        pressed: None,
                    })
                    .into_iter()
                    .collect()
            }
            Self::DrawingSheets => {
                presentation.status = app.session.drawing("drawing.inspect").ok().map(|drawing| drawing.sheets.len().to_string());
                self.header_actions()
                    .into_iter()
                    .map(|action| RuntimeAction {
                        id: action.id,
                        label: solidcraft_ui_text::tr_by_id(&action.label_key).into(),
                        enabled: true,
                        disabled_reason: None,
                        pressed: None,
                    })
                    .collect()
            }
            Self::Browser => {
                presentation.status = Some(crate::browser_search::body_count(app));
                let search = RuntimeAction {
                    id: ControlId("magnifier".into()),
                    label: tr!("ui.browser_search_hint").into(),
                    enabled: true,
                    disabled_reason: None,
                    pressed: Some(crate::browser_search::bar_shown(app)),
                };
                // The view options have no header button, so they are rows of the panel's ⋯ menu,
                // under a View heading.
                presentation.menu_heading = Some(tr!("ui.tab_view").into());
                let folds = crate::browser::MENU_FOLDS.map(|(id, label, _)| RuntimeAction {
                    id: ControlId(id.into()),
                    label: solidcraft_ui_text::tr_by_id(label).into(),
                    enabled: true,
                    disabled_reason: None,
                    pressed: None,
                });
                std::iter::once(search)
                    .chain(folds)
                    .chain(crate::browser::menu_toggles(app).into_iter().map(|(id, label, on)| RuntimeAction {
                        id: ControlId(id.into()),
                        label: solidcraft_ui_text::tr_by_id(label).into(),
                        enabled: true,
                        disabled_reason: None,
                        pressed: Some(on),
                    }))
                    .collect()
            }
            Self::PartsLibrary => {
                presentation.status = crate::parts_library::status(app);
                self.header_actions()
                    .into_iter()
                    .map(|action| {
                        let enabled = action.id.0 != "design-folder" || app.session.path.is_some();
                        RuntimeAction {
                            id: action.id,
                            label: solidcraft_ui_text::tr_by_id(&action.label_key).into(),
                            enabled,
                            disabled_reason: (!enabled).then(|| tr!("parts_library.design_folder").into()),
                            pressed: None,
                        }
                    })
                    .collect()
            }
            Self::RenderShots | Self::SketchOptions | Self::Bom | Self::ScriptRecorder | Self::DrawingInspector => Vec::new(),
        };
        presentation
    }
    fn empty_presentation(self) -> PanelPresentation {
        PanelPresentation {
            title: solidcraft_ui_text::tr_by_id(self.title_key()).into(),
            icon: self.icon().into(),
            status: None,
            attention: false,
            actions: Vec::new(),
            menu_heading: None,
        }
    }
}

#[derive(Clone)]
pub(crate) struct PanelVisibilitySnapshot([bool; Product::ALL.len()]);

impl PanelVisibilitySnapshot {
    pub(crate) fn capture(app: &crate::SolveApp) -> Self {
        Self(Product::all_map(|product| product.visible(app)))
    }

    pub(crate) fn restore(self, app: &mut crate::SolveApp) {
        for (product, visible) in Product::ALL.iter().copied().zip(self.0) {
            if !matches!(product, Product::Bom | Product::ScriptRecorder | Product::SketchOptions | Product::RenderLibrary) {
                product.set_visible(app, visible);
            }
        }
        app.render_workspace.view.inspector_visibility_request = None;
        if let Some(state) = app.panel_runtime.as_ref().and_then(|integration| integration.production.as_ref())
            && let Ok(mut state) = state.0.try_borrow_mut()
        {
            state.visibility = Default::default();
            state.visible = Product::all_map(|product| product.visible(app));
        }
    }
}

struct PanelSnapshot {
    product: Product,
    available: bool,
    /// Takes its column's whole height whatever it lists (the compact Browser holding the History, #14566).
    fills: bool,
    presentation: PanelPresentation,
    extent: Option<ContentExtent>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ContentExtent {
    width: f32,
    height: f32,
    width_independent: bool,
    flow: Flow,
    composer: Option<f32>,
}
struct ProductionSnapshot {
    document: DocumentId,
    sketch_owner: Option<(DocumentId, u64)>,
    sketch_placement_attempt: Option<(u64, LogicalRect, u64)>,
    /// Canvas or Decal has shown the Sketch panel since it started in a sketch: the panel opens
    /// and comes to the front once per run, so the tool's frame mode is in view (#18405), and
    /// once more when it offers "Use fixed plane" for a refused face: `Some(true)` then (#37893).
    image_tool_shown: Option<bool>,
    bom_focus_attempt: Option<(u64, LogicalRect)>,
    recorder_focus_attempt: Option<(u64, LogicalRect)>,
    panel_addition_attempts: [Option<(u64, LogicalRect)>; Product::ALL.len()],
    visible: [bool; Product::ALL.len()],
    visibility: [Option<VisibilityIntent>; Product::ALL.len()],
    panels: [PanelSnapshot; Product::ALL.len()],
    actions: VecDeque<QueuedAction>,
    dispatching_widget_actions: bool,
}
struct VisibilityIntent {
    document: DocumentId,
    open: bool,
}
struct QueuedAction {
    document: DocumentId,
    product: Product,
    action: ControlId,
}

/// Only bounded presentation metadata and explicit pending actions are shared.
/// Trees, drafts, chat services and selection remain on their existing owners.
#[derive(Clone)]
pub(super) struct ProductionState(Rc<RefCell<ProductionSnapshot>>);
impl ProductionState {
    fn new(app: &crate::SolveApp) -> PanelResult<Self> {
        Ok(Self(Rc::new(RefCell::new(ProductionSnapshot {
            document: DocumentId::new(app.session.document_id.clone())?,
            panel_addition_attempts: Default::default(),
            visible: Product::all_map(|product| product.visible(app)),
            sketch_owner: None,
            sketch_placement_attempt: None,
            image_tool_shown: None,
            bom_focus_attempt: None,
            recorder_focus_attempt: None,
            visibility: Default::default(),
            panels: Product::all_map(|product| PanelSnapshot {
                product,
                available: product.available(app),
                fills: panel_fills(app, product),
                presentation: product.presentation(app),
                extent: None,
            }),
            actions: VecDeque::new(),
            dispatching_widget_actions: false,
        }))))
    }

    pub(super) fn with_widget_actions(&self, dispatch: impl FnOnce() -> PanelResult<()>) -> PanelResult<()> {
        let previous = {
            let mut snapshot = self.0.try_borrow_mut().map_err(|_| error(Rule::Lifecycle, "application panel actions are borrowed"))?;
            std::mem::replace(&mut snapshot.dispatching_widget_actions, true)
        };
        let result = dispatch();
        self.0.try_borrow_mut().map_err(|_| error(Rule::Lifecycle, "application panel actions are borrowed"))?.dispatching_widget_actions = previous;
        result
    }
}

pub(crate) fn enable_production(app: &mut crate::SolveApp) -> PanelResult<()> {
    enable_production_for(app, VIEWPORT, None)
}

pub(super) fn enable_pop_out_production(app: &mut crate::SolveApp, window: &str, remembered: Option<Value>) -> PanelResult<()> {
    let mut preferences = PanelLayoutPreferences::default();
    preferences.record = remembered;
    enable_production_for(app, window, Some(&preferences))
}

fn enable_production_for(app: &mut crate::SolveApp, window: &str, pop_out: Option<&PanelLayoutPreferences>) -> PanelResult<()> {
    if app.panel_runtime.is_some() {
        return Err(error(Rule::Lifecycle, "application panel runtime is already enabled"));
    }
    // Register inert plugin declarations before decoding saved workspace layouts.
    // Otherwise their placements would be quarantined as unknown at every startup.
    crate::plugins::sync_policy(app);
    solidcraft_engine::plugin::sync_panels(&mut app.session);
    let plugins = super::plugin::PluginState::initial(&app.session)?;
    let state = ProductionState::new(app)?;
    let mut registry = registry()?;
    plugins.register_specs(&mut registry)?;
    let workspace = WorkspaceId::new(WORKSPACES[0].0)?;
    let defaults = crate::prefs::Prefs::default();
    let settings = pop_out.unwrap_or(&app.panel_layout_preferences);
    let placement = if settings.record.is_none() { &app.preferences } else { &defaults };
    let layout = default_layout(app, placement, workspace.clone(), &registry, false)?;
    let mut runtime = PanelRuntime::new(
        LayoutService::new(
            registry,
            layout,
            HostCapabilities {
                persistence: true,
                native_windows: pop_out.is_none() && cfg!(not(target_arch = "wasm32")),
                max_native_hosts: if pop_out.is_some() || cfg!(target_arch = "wasm32") { 0 } else { MAX_SECTIONS },
            },
        )?,
        RuntimeEnvironment {
            workspace: workspace.clone(),
            document: Some(DocumentId::new(app.session.document_id.clone())?),
            window: HostId::new(window)?,
            viewport: ViewportId::new(window)?,
            direction: crate::i18n::panel_direction(&app.preferences.language),
            motion: Motion::Animated,
        },
    )?;
    for product in Product::ALL.iter().copied() {
        let state = state.clone();
        runtime.register(
            PanelKind::new(product.kind())?,
            ControllerBinding {
                ownership: Ownership::Document,
                create: Box::new(move |_instance, owner| Ok(Box::new(ProductionController { product, owner: owner.clone(), state: state.clone() }))),
            },
        )?;
    }
    plugins.register_controllers(&mut runtime)?;
    let services = ProductionServices {
        models: ProductionModels,
        commands: ProductionCommands,
        local: ProductionLocal {
            workspace,
            document: DocumentId::new(app.session.document_id.clone())?,
            viewport: ViewportId(window.into()),
            keyboard: None,
        },
    };
    let mut integration = AppPanelRuntime::new(runtime, Box::new(services))?;
    integration.production = Some(state);
    integration.plugins = plugins;
    integration.tick(&app.session)?;
    let mut options = HostOptions { content_header_height: 0.0, ..Default::default() };
    options.geometry.default_opaque = false;
    options.metrics.footer_height = 0.0;
    integration.enable_host(options)?;
    let mut catalogue = commands::InMemoryCatalogue::default();
    for (id, name, suffix) in WORKSPACES {
        let workspace = WorkspaceId::new(id)?;
        let layout = default_layout(app, &defaults, workspace.clone(), integration.runtime().layout().registry(), true)?;
        catalogue.register_builtin(name, &LayoutEnvelope::new(layout), integration.runtime().layout().registry())?;
        catalogue.register_workspace(commands::WorkspaceDescriptor {
            id: workspace,
            title_key: format!("ui.panel_layout.workspace.{suffix}"),
            default_preset: name.into(),
        })?;
    }
    let repaired = super::preferences::configure_preferences(&mut integration, settings, &mut catalogue)?;
    app.panel_runtime = Some(integration);
    if pop_out.is_none() {
        crate::bom_panel::set_focus_pending(app, true);
        crate::recorder_panel::set_focus_pending(app, true);
    }
    if repaired && pop_out.is_none() {
        super::preferences::report_notice(app);
    }
    Ok(())
}

pub(crate) fn refresh_production(app: &crate::SolveApp) -> PanelResult<()> {
    let Some(state) = app.panel_runtime.as_ref().and_then(|integration| integration.production.clone()) else { return Ok(()) };
    let mut snapshot = state.0.try_borrow_mut().map_err(|_| error(Rule::Lifecycle, "application panel snapshot is borrowed"))?;
    let document = DocumentId::new(app.session.document_id.clone())?;
    if snapshot.document != document {
        snapshot.sketch_placement_attempt = None;
        snapshot.bom_focus_attempt = None;
        snapshot.recorder_focus_attempt = None;
        for panel in &mut snapshot.panels {
            panel.extent = None;
        }
    }
    snapshot.document = document;
    // Keep an explicit view-toggle edge pending while its content context is
    // unavailable. Ordinary workspace changes do not create a new toggle edge.
    for product in Product::ALL.iter().copied() {
        if matches!(product, Product::Bom | Product::ScriptRecorder) {
            continue;
        }
        let visible = product.visible(app);
        if app.panel_runtime.as_ref().is_some_and(|integration| {
            integration
                .runtime()
                .layout()
                .layout()
                .instances
                .iter()
                .any(|instance| instance.id.0 == product.id() && instance.requested_open == visible)
        }) {
            snapshot.visible[product.index()] = visible;
        }
    }
    for panel in &mut snapshot.panels {
        panel.available = panel.product.available(app);
        panel.fills = panel_fills(app, panel.product);
        panel.presentation = panel.product.presentation(app);
    }
    Ok(())
}

pub(super) fn document_stale(app: &crate::SolveApp) -> bool {
    app.panel_runtime
        .as_ref()
        .and_then(|integration| integration.production.as_ref())
        .is_some_and(|state| state.0.try_borrow().is_ok_and(|snapshot| snapshot.document.0 != app.session.document_id))
}

pub(crate) fn drain_production_actions(app: &mut crate::SolveApp) -> PanelResult<()> {
    let Some(state) = app.panel_runtime.as_ref().and_then(|integration| integration.production.clone()) else { return Ok(()) };
    let (actions, visibility) = {
        let mut snapshot = state.0.try_borrow_mut().map_err(|_| error(Rule::Lifecycle, "application panel actions are borrowed"))?;
        (std::mem::take(&mut snapshot.actions), std::mem::take(&mut snapshot.visibility))
    };
    for (product, intent) in Product::ALL.iter().copied().zip(visibility) {
        if let Some(intent) = intent
            && intent.document.0 == app.session.document_id
        {
            product.set_visible(app, intent.open);
        }
    }
    for action in actions {
        if action.document.0 != app.session.document_id || !action.product.available(app) {
            continue;
        }
        let presentation = action.product.presentation(app);
        if !presentation.actions.iter().any(|binding| binding.id == action.action && binding.enabled) {
            continue;
        }
        match action.product {
            Product::History | Product::Timeline2d => {
                if action.action.0 == SKETCH_CONTENTS {
                    let on = !app.preferences.history_sketch_contents;
                    crate::prefs::set(app, &json!({ "history_sketch_contents": on })).map_err(|reason| error(Rule::Availability, reason))?;
                } else if [TIMELINE_EXPAND, TIMELINE_COLLAPSE].contains(&action.action.0.as_str()) {
                    set_timeline_tall(app, action.action.0 == TIMELINE_EXPAND)?;
                } else if let Some(control) = crate::ui_kit::HistoryTransport::WITH_PLAY.into_iter().find(|control| control.id() == action.action.0) {
                    crate::timeline::run_transport(app, control);
                }
            }
            Product::Assistant => match action.action.0.as_str() {
                "follow-opened-tabs" => {
                    app.preferences.agent_follow_opened_tabs = !app.preferences.agent_follow_opened_tabs;
                }
                "new-chat" => crate::agent_chat::request_new_chat(app),
                DELETE_NOTES => crate::agent_chat::delete_saved_notes(app),
                #[cfg(not(target_arch = "wasm32"))]
                "export-chat" => crate::agent_chat::request_export(&mut app.agent_chat),
                _ => {}
            },
            Product::RenderBrowser => {
                let params = match action.action.0.as_str() {
                    "by-object" => json!({"by_look":false}),
                    "by-look" => json!({"by_look":true}),
                    "search" => json!({"search":!app.render_workspace.view.search_objects}),
                    _ => continue,
                };
                app.run("view.render_browser", params).map_err(|reason| error(Rule::Availability, reason))?;
            }
            Product::RenderLibrary => {
                let mode = match action.action.0.as_str() {
                    "grid" => 0,
                    "list" => 1,
                    "references" => 2,
                    _ => continue,
                };
                crate::render_workspace::library::set_library_mode(app, mode);
            }
            Product::RenderInspector => crate::render_workspace::inspector_panel::shared_remove(app),
            Product::DrawingSheets => {
                if action.action.0 == "add-sheet" {
                    crate::drawing_workspace::start(app, "drawing.sheet.add");
                }
            }
            Product::Browser => crate::browser::menu_action(app, &action.action.0).map_err(|reason| error(Rule::Availability, reason))?,
            Product::PartsLibrary => crate::parts_library::header_action(app, &action.action.0),
            Product::RenderShots | Product::SketchOptions | Product::Bom | Product::ScriptRecorder | Product::DrawingInspector => {}
        }
    }
    Ok(())
}

pub(super) fn shows_history_workspace(workspace: &str) -> bool {
    WORKSPACES.iter().any(|(id, _, _)| *id == workspace && *id != "solidcraft.render")
}

pub(crate) fn after_layout_replace(app: &mut crate::SolveApp, reset: bool) -> PanelResult<()> {
    let Some(integration) = app.panel_runtime.as_ref() else { return Ok(()) };
    if integration.production.is_none() {
        return Ok(());
    }
    let layout = integration.runtime().layout().layout();
    if reset && shows_history_workspace(&layout.workspace.0) {
        app.preferences.history_in_browser = false;
    }
    let browser_open = layout.instances.iter().find(|panel| panel.id.0 == Product::Browser.id()).map(|panel| panel.requested_open);
    let history_open = layout.instances.iter().find(|panel| panel.id.0 == Product::History.id()).map(|panel| panel.requested_open);
    if let Some(open) = browser_open {
        app.ui.show_browser = open;
    }
    if let Some(open) = history_open {
        app.ui.show_timeline = open;
    }
    refresh_production(app)
}

pub(crate) fn reopen_history_panel(app: &mut crate::SolveApp) -> PanelResult<()> {
    let was_combined = app.preferences.history_in_browser;
    let was_shown = app.ui.show_timeline;
    app.preferences.history_in_browser = false;
    app.ui.show_timeline = true;
    let result: PanelResult<()> = (|| {
        if app.panel_runtime.is_none() {
            return Ok(());
        }
        refresh_production(app)?;
        if let Some(integration) = app.panel_runtime.as_mut() {
            integration.tick(&app.session)?;
        }
        let Some((id, kind, requested_open)) = app.panel_runtime().and_then(|runtime| {
            runtime
                .layout()
                .layout()
                .instances
                .iter()
                .find(|panel| panel.id.0 == Product::History.id())
                .map(|panel| (panel.id.clone(), panel.kind.clone(), panel.requested_open))
        }) else {
            return Err(error(Rule::Availability, "History timeline panel is unavailable"));
        };
        if !requested_open {
            app.dispatch_panel_layout(LayoutAction::Apply {
                expected_revision: None,
                mutations: vec![Mutation::Open { kind, instance: id.clone(), destination: None }],
            })?;
        }
        if let Some(section) = app.panel_runtime().and_then(|runtime| runtime.layout().layout().containing(&id).ok()) {
            let mut mutations = Vec::new();
            if section.collapsed {
                mutations.push(Mutation::Collapse { section: section.id.clone(), collapsed: false });
            }
            if section.active != id {
                mutations.push(Mutation::Activate { instance: id });
            }
            if !mutations.is_empty() {
                app.dispatch_panel_layout(LayoutAction::Apply { expected_revision: None, mutations })?;
            }
        }
        if !crate::timeline::panel_open(app) {
            return Err(error(Rule::Availability, "History timeline panel could not be opened"));
        }
        Ok(())
    })();
    if result.is_err() {
        app.preferences.history_in_browser = was_combined;
        app.ui.show_timeline = was_shown;
        let _ = refresh_production(app);
    }
    result
}

pub(crate) fn apply_placement_command(app: &mut crate::SolveApp, command: &str, params: &serde_json::Value) -> PanelResult<()> {
    match command {
        "view.history_layout" => {
            let dock = params.get("dock").and_then(serde_json::Value::as_str);
            if dock == Some("browser") {
                app.preferences.history_in_browser = true;
                return Ok(());
            }
            let width = params.get("width").and_then(serde_json::Value::as_f64).map(|width| width as f32);
            let collapsed = params.get("collapsed").and_then(serde_json::Value::as_bool).or(dock.map(|_| false));
            let empty_request = dock.is_none() && width.is_none() && collapsed.is_none();
            let reopen = dock.is_some() || collapsed == Some(false) || (empty_request && !crate::timeline::panel_open(app));
            let was_combined = app.preferences.history_in_browser;
            if reopen {
                super::app::ensure_production(app)?;
                reopen_history_panel(app)?;
            } else if dock.is_some() {
                app.preferences.history_in_browser = false;
            }
            let zone = match dock {
                Some("bottom") => Some(Zone::Bottom),
                Some("left" | "under_browser") => Some(Zone::Left),
                _ => None,
            };
            let result = place_compatibly(app, &[(Product::History, zone)], dock == Some("under_browser"), width, collapsed);
            if result.is_err() {
                app.preferences.history_in_browser = was_combined;
            }
            result
        }
        "view.render_dock" => {
            let side = params.get("side").and_then(serde_json::Value::as_str);
            let Some(side) = side else { return Ok(()) };
            let zone = if side == "left" { Zone::Left } else { Zone::Right };
            let opposite = if zone == Zone::Left { Zone::Right } else { Zone::Left };
            let (browser, inspector) =
                if params.get("panel").and_then(serde_json::Value::as_str) == Some("inspector") { (opposite, zone) } else { (zone, opposite) };
            place_compatibly(
                app,
                &[(Product::RenderBrowser, Some(browser)), (Product::RenderLibrary, Some(browser)), (Product::RenderInspector, Some(inspector))],
                false,
                None,
                None,
            )
        }
        _ => Ok(()),
    }
}

pub(crate) fn place_assistant(app: &mut crate::SolveApp, zone: Option<Zone>, width: Option<f32>, collapsed: Option<bool>) -> PanelResult<()> {
    super::app::ensure_production(app)?;
    sync_production_visibility(app)?;
    place_compatibly(app, &[(Product::Assistant, zone)], false, width, collapsed)
}

fn place_compatibly(
    app: &mut crate::SolveApp,
    targets: &[(Product, Option<Zone>)],
    under_browser: bool,
    width: Option<f32>,
    collapsed: Option<bool>,
) -> PanelResult<()> {
    super::app::ensure_production(app)?;
    let integration = app.panel_runtime.as_ref().ok_or_else(|| error(Rule::Lifecycle, "application panel runtime unavailable"))?;
    let current = integration.runtime().layout().inspect();
    let layout = &current.layout;
    let mut reserved = integration.placement_reservations()?;
    let browser = layout.containing(&InstanceId::new(Product::Browser.id())?).ok();
    let mut mutations = Vec::new();
    for (product, zone) in targets {
        let instance = InstanceId::new(product.id())?;
        let Ok(source) = layout.containing(&instance) else { continue };
        let separate_history = *product == Product::History && *zone == Some(Zone::Left) && !under_browser;
        let zone = zone.unwrap_or(source.location.zone());
        let side_anchor = layout
            .sections
            .iter()
            .filter(|section| section.location.zone() == zone && section.id != source.id)
            .min_by_key(|section| section.column != source.column);
        let needs_column = separate_history && side_anchor.is_some_and(|anchor| source.location.zone() != zone || source.column == anchor.column);
        let below = browser.filter(|browser| under_browser && browser.location.zone() == Zone::Left);
        let needs_stack = below.is_some_and(|browser| {
            source.id == browser.id
                || source.column != browser.column
                || layout.sections.iter().position(|section| section.id == source.id)
                    < layout.sections.iter().position(|section| section.id == browser.id)
        });
        let section = if source.location.zone() != zone || needs_stack || needs_column {
            let section = next_section_id_with_reservations(layout, &reserved.sections)?;
            reserved.sections.insert(section.clone());
            let registry = integration.runtime().layout().registry();
            let min = registry.get(&layout.instance(&instance)?.kind)?.min_size.width;
            let (min, max) =
                below.and_then(|section| section.column.as_ref()).map_or(Ok((min, 1200.0)), |column| column_bounds(layout, registry, column))?;
            let size = Size { width: width.unwrap_or(source.size.width).clamp(min, max), height: source.size.height };
            let destination = if let Some(browser) = below {
                Destination::Relative {
                    section: browser.id.clone(),
                    placement: RelativePlacement::Below,
                    new_section: section.clone(),
                    new_column: None,
                    size,
                }
            } else if let Some(anchor) = side_anchor.filter(|_| needs_column) {
                Destination::Relative {
                    section: anchor.id.clone(),
                    placement: RelativePlacement::BeforeColumn,
                    new_section: section.clone(),
                    new_column: Some(next_column_id_with_reservations(layout, &reserved.columns)?),
                    size,
                }
            } else {
                Destination::NewSection { section: section.clone(), index: 0, location: SectionLocation::Dock { zone }, size }
            };
            mutations.push(Mutation::Move { instance, destination });
            if width.is_some() && zone.side() {
                mutations.push(Mutation::SetSize { section: section.clone(), size });
                // Compatibility placement supplies a width, so it must not pin an automatic height.
                if !source.location.zone().side() || source.preferred_extent.is_none() {
                    mutations.push(Mutation::ResetSideHeight { section: section.clone() });
                }
            }
            if zone == Zone::Bottom && source.collapsed {
                mutations.push(Mutation::Collapse { section: section.clone(), collapsed: false });
            }
            section
        } else {
            if let (Some(width), Some(column)) = (width, &source.column) {
                let (min, max) = column_bounds(layout, integration.runtime().layout().registry(), column)?;
                mutations.push(Mutation::SetColumnWidth { column: column.clone(), width: width.clamp(min, max) });
            }
            source.id.clone()
        };
        if let Some(collapsed) = collapsed.filter(|_| zone.side()) {
            mutations.push(Mutation::Collapse { section, collapsed });
        }
    }
    if !mutations.is_empty() {
        // The compatibility command reconciles the current view context before applying.
        app.dispatch_panel_layout(LayoutAction::Apply { expected_revision: None, mutations })?;
    }
    Ok(())
}

/// Existing view toggles update remembered placement only when their raw flag
/// changes. Context changes and hidden bodies never reopen closed panels.
pub(crate) fn sync_production_visibility(app: &mut crate::SolveApp) -> PanelResult<()> {
    let Some(integration) = app.panel_runtime.as_ref() else { return Ok(()) };
    let Some(state) = integration.production.as_ref() else { return Ok(()) };
    let snapshot = state.0.try_borrow().map_err(|_| error(Rule::Lifecycle, "application panel visibility is borrowed"))?;
    if snapshot.document.0 != app.session.document_id {
        return Ok(());
    }
    let layout = integration.runtime().layout().layout();
    let mut mutations = Vec::new();
    let reveal_library = app.render_workspace.view.library_focus_pending && Product::RenderLibrary.available(app);
    let inspector_visibility = app.render_workspace.view.inspector_visibility_request.filter(|_| Product::RenderInspector.available(app));
    let revision = integration.runtime().layout().inspect().revision;
    let addition = app.universal_panel_frame().map(|frame| (revision, frame.layout.capacity));
    let mut adding = None;
    for product in Product::ALL.iter().copied() {
        if matches!(product, Product::Bom | Product::ScriptRecorder) {
            continue;
        }
        let visible = product.visible(app);
        let id = InstanceId::new(product.id())?;
        let instance = layout.instance(&id).ok();
        if instance.is_none()
            && (Product::NEW_RENDER.contains(&product)
                || matches!(product, Product::DrawingSheets | Product::DrawingInspector | Product::Timeline2d | Product::PartsLibrary))
            && visible
            && product.available(app)
            && adding.is_none()
            && addition.is_some()
            && addition != snapshot.panel_addition_attempts[product.index()]
        {
            // Layouts saved before these registrations gain one panel at a time.
            // Reuse a compatible side column when possible.
            let zone = if matches!(product, Product::DrawingSheets | Product::DrawingInspector) {
                product.default_zone(&app.preferences)
            } else {
                product.default_zone(&crate::prefs::Prefs::default())
            };
            let kind = PanelKind::new(product.kind())?;
            let size = integration.runtime().layout().registry().get(&kind)?.default_size;
            let section = next_section_id_with_reservations(layout, &integration.preference_identity_reservations()?)?;
            let companion = product.column_owner(false);
            let anchor = layout
                .containing(&InstanceId::new(companion.id())?)
                .ok()
                .filter(|section| section.location.zone() == zone)
                .or_else(|| layout.sections.iter().find(|section| section.location.zone() == zone));
            // The parts library takes its own column at the window's outer edge, inside a pinned
            // Assistant.
            let outer = (product == Product::PartsLibrary)
                .then(|| {
                    layout.sections.iter().find(|section| {
                        section.location.zone() == zone
                            && section.column.is_some()
                            && !section.tabs.iter().any(|tab| tab.0 == Product::Assistant.id())
                    })
                })
                .flatten();
            let destination = if let Some(anchor) = outer {
                Destination::Relative {
                    section: anchor.id.clone(),
                    placement: RelativePlacement::BeforeColumn,
                    new_section: section,
                    new_column: Some(next_column_id_with_reservations(layout, &integration.placement_reservations()?.columns)?),
                    size,
                }
            } else if let Some(anchor) = anchor.filter(|_| zone.side() && product != Product::PartsLibrary) {
                Destination::Relative {
                    section: anchor.id.clone(),
                    placement: if product == Product::DrawingSheets { RelativePlacement::Above } else { RelativePlacement::Below },
                    new_section: section,
                    new_column: None,
                    size,
                }
            } else {
                Destination::NewSection { section, index: layout.sections.len(), location: SectionLocation::Dock { zone }, size }
            };
            mutations.push(Mutation::Open { kind, instance: id, destination: Some(destination) });
            adding = Some(product);
        } else if let Some(instance) = instance {
            let reveal =
                product == Product::RenderLibrary && reveal_library || product == Product::RenderInspector && inspector_visibility == Some(true);
            if reveal {
                if !layout.containing(&id).is_ok_and(|section| !section.collapsed && section.active == id) {
                    mutations.push(Mutation::Focus { instance: id });
                }
            } else if product == Product::RenderInspector {
                if inspector_visibility == Some(false) && instance.requested_open {
                    mutations.push(Mutation::Close { instance: id });
                }
            } else if product == Product::History
                && visible
                && !instance.requested_open
                && layout.instance(&InstanceId::new(Product::Timeline2d.id())?).is_ok_and(|panel| panel.requested_open)
            {
                // A layout saved when the 2D Timeline was its own panel: the History takes its place, taller (`sync_timeline_view`).
                mutations.push(Mutation::Close { instance: InstanceId::new(Product::Timeline2d.id())? });
                mutations.push(Mutation::Open { kind: instance.kind.clone(), instance: id, destination: None });
            } else if snapshot.visible.get(product.index()).copied() != Some(visible)
                && instance.requested_open != visible
                && (!visible || product.available(app))
            {
                mutations.push(if visible {
                    Mutation::Open { kind: instance.kind.clone(), instance: id, destination: None }
                } else {
                    Mutation::Close { instance: id }
                });
            }
        }
    }
    let library_present = layout.instance(&InstanceId::new(Product::RenderLibrary.id())?).is_ok();
    let inspector_present = layout.instance(&InstanceId::new(Product::RenderInspector.id())?).is_ok();
    drop(snapshot);
    if let Some(product) = adding {
        state.0.try_borrow_mut().map_err(|_| error(Rule::Lifecycle, "application panel visibility is borrowed"))?.panel_addition_attempts
            [product.index()] = addition;
    }
    if !mutations.is_empty() {
        // Closes first: History and the 2D Timeline swap places in the one bottom row.
        mutations.sort_by_key(|mutation| !matches!(mutation, Mutation::Close { .. }));
        refresh_production(app)?;
        app.dispatch_panel_layout(LayoutAction::Apply { expected_revision: Some(revision), mutations })?;
    }
    if reveal_library && library_present {
        app.render_workspace.view.library_focus_pending = false;
    }
    if inspector_visibility == Some(false) || (inspector_visibility == Some(true) && inspector_present) {
        app.render_workspace.view.inspector_visibility_request = None;
    }
    sync_sketch_options(app)?;
    sync_bom(app)?;
    sync_recorder(app)
}

fn sync_recorder(app: &mut crate::SolveApp) -> PanelResult<()> {
    if !crate::plugin_workspaces::builtin_available(app, Product::ScriptRecorder.id()) {
        return Ok(());
    }
    let Some(integration) = app.panel_runtime.as_ref() else { return Ok(()) };
    let Some(state) = integration.production.clone() else { return Ok(()) };
    let mut snapshot = state.0.try_borrow_mut().map_err(|_| error(Rule::Lifecycle, "Script Recorder focus is borrowed"))?;
    let layout = integration.runtime().layout().layout();
    let revision = integration.runtime().layout().inspect().revision;
    let mut mutations = Vec::new();
    let mut focused = false;
    let mut attempt_out = None;
    if crate::recorder_panel::focus_pending(app) {
        let id = InstanceId::new(Product::ScriptRecorder.id())?;
        if layout.containing(&id).is_ok_and(|section| !section.collapsed && section.active == id) {
            focused = true;
        } else if let Some(attempt) = app.universal_panel_frame().map(|frame| (revision, frame.layout.capacity))
            && Some(attempt) != snapshot.recorder_focus_attempt
        {
            let mutation = if layout.instance(&id).is_ok() {
                Mutation::Focus { instance: id }
            } else {
                open_product_panel(integration, layout, id, Product::ScriptRecorder)?
            };
            mutations.push(mutation);
            attempt_out = Some(attempt);
            focused = true;
        }
    }
    if let Some(attempt) = attempt_out {
        snapshot.recorder_focus_attempt = Some(attempt);
    }
    drop(snapshot);
    if !mutations.is_empty() {
        app.dispatch_panel_layout(LayoutAction::Apply { expected_revision: Some(revision), mutations })?;
    }
    if focused {
        crate::recorder_panel::set_focus_pending(app, false);
    }
    Ok(())
}

fn open_product_panel(integration: &AppPanelRuntime, layout: &Layout, instance: InstanceId, product: Product) -> PanelResult<Mutation> {
    let kind = PanelKind::new(product.kind())?;
    let spec = integration.runtime().layout().registry().get(&kind)?;
    let zone = spec.default_zone;
    let size = spec.default_size;
    let section = next_section_id_with_reservations(layout, &integration.preference_identity_reservations()?)?;
    let destination = if let Some(anchor) = layout.sections.iter().find(|section| section.location.zone() == zone) {
        Destination::Relative { section: anchor.id.clone(), placement: RelativePlacement::Below, new_section: section, new_column: None, size }
    } else {
        Destination::NewSection { section, index: layout.sections.len(), location: SectionLocation::Dock { zone }, size }
    };
    Ok(Mutation::Open { kind, instance, destination: Some(destination) })
}

fn sync_bom(app: &mut crate::SolveApp) -> PanelResult<()> {
    if !crate::plugin_workspaces::builtin_available(app, Product::Bom.id()) {
        return Ok(());
    }
    let Some(integration) = app.panel_runtime.as_ref() else { return Ok(()) };
    let Some(state) = integration.production.clone() else { return Ok(()) };
    let mut snapshot = state.0.try_borrow_mut().map_err(|_| error(Rule::Lifecycle, "BOM focus is borrowed"))?;
    let layout = integration.runtime().layout().layout();
    let revision = integration.runtime().layout().inspect().revision;
    let mut mutations = Vec::new();
    let mut bom_focused = false;
    let mut bom_attempt = None;
    if crate::bom_panel::focus_pending(app) {
        let id = InstanceId::new(Product::Bom.id())?;
        if layout.containing(&id).is_ok_and(|section| !section.collapsed && section.active == id) {
            bom_focused = true;
        } else if let Some(attempt) = app.universal_panel_frame().map(|frame| (revision, frame.layout.capacity))
            && Some(attempt) != snapshot.bom_focus_attempt
        {
            let mutation = if layout.instance(&id).is_ok() { Mutation::Focus { instance: id } } else { open_bom(integration, layout, id)? };
            mutations.push(mutation);
            bom_attempt = Some(attempt);
            bom_focused = true;
        }
    }
    if let Some(attempt) = bom_attempt {
        snapshot.bom_focus_attempt = Some(attempt);
    }
    drop(snapshot);
    if !mutations.is_empty() {
        app.dispatch_panel_layout(LayoutAction::Apply { expected_revision: Some(revision), mutations })?;
    }
    if bom_focused {
        crate::bom_panel::set_focus_pending(app, false);
    }
    Ok(())
}

fn open_bom(integration: &AppPanelRuntime, layout: &Layout, instance: InstanceId) -> PanelResult<Mutation> {
    let kind = PanelKind::new(Product::Bom.kind())?;
    let spec = integration.runtime().layout().registry().get(&kind)?;
    let zone = spec.default_zone;
    let size = spec.default_size;
    let section = next_section_id_with_reservations(layout, &integration.preference_identity_reservations()?)?;
    let destination = if let Some(anchor) = layout.sections.iter().find(|section| section.location.zone() == zone) {
        Destination::Relative { section: anchor.id.clone(), placement: RelativePlacement::Below, new_section: section, new_column: None, size }
    } else {
        Destination::NewSection { section, index: layout.sections.len(), location: SectionLocation::Dock { zone }, size }
    };
    Ok(Mutation::Open { kind, instance, destination: Some(destination) })
}

/// The owner key the panel opens once for while Assemble mode runs (no sketch has this id).
const ASSEMBLE_OWNER: u64 = u64::MAX;
/// The owner key the panel opens once for while a Form is edited (no sketch has this id).
const FORM_OWNER: u64 = u64::MAX - 1;
/// The owner key the panel opens once for while Canvas or Decal, with no sketch open, offers
/// "Use fixed plane" (no sketch has this id).
const FIXED_PLANE_OWNER: u64 = u64::MAX - 2;

fn sync_sketch_options(app: &mut crate::SolveApp) -> PanelResult<()> {
    if !crate::plugin_workspaces::builtin_available(app, Product::SketchOptions.id()) {
        return Ok(());
    }
    let Some(integration) = app.panel_runtime.as_ref() else { return Ok(()) };
    let Some(state) = integration.production.clone() else { return Ok(()) };
    let mut snapshot = state.0.try_borrow_mut().map_err(|_| error(Rule::Lifecycle, "application panel visibility is borrowed"))?;
    let offered = crate::sketch_tools::fixed_plane_offered(app);
    // Assemble mode shows its snap bar in the same panel, opened once per mode as for a sketch.
    // Form mode's rows too.
    let Some(sketch) = app
        .session
        .active_sketch
        .or_else(|| crate::forms_prototype::card_shown(app).then_some(FORM_OWNER))
        .or_else(|| crate::assemble_snap::bar_shown(app).then_some(ASSEMBLE_OWNER))
        .or_else(|| offered.then_some(FIXED_PLANE_OWNER))
    else {
        snapshot.image_tool_shown = None;
        snapshot.sketch_owner = None;
        snapshot.sketch_placement_attempt = None;
        return Ok(());
    };
    let owner = (snapshot.document.clone(), sketch);
    let product = Product::SketchOptions;
    if !product.available(app) {
        return Ok(());
    }
    let layout = integration.runtime().layout().layout();
    let instance = InstanceId::new(product.id())?;
    let existing = layout.instance(&instance).ok();
    // Canvas or Decal started in the sketch: open the panel and bring it to the front once, so the
    // tool's frame mode is in view even when the panel was closed, folded or behind another tab.
    // The same once more when a face was refused, for the "Use fixed plane" it offers.
    let image_tool = crate::sketch_palette::image_tool(app);
    if !image_tool {
        snapshot.image_tool_shown = None;
    } else if let Some(panel) = existing
        && snapshot.image_tool_shown.replace(offered).is_none_or(|for_offer| offered && !for_offer)
    {
        let in_front = panel.requested_open && layout.containing(&instance).is_ok_and(|section| !section.collapsed && section.active == instance);
        if !in_front {
            let mutation = if panel.requested_open {
                Mutation::Focus { instance }
            } else {
                Mutation::Open { kind: panel.kind.clone(), instance, destination: None }
            };
            let revision = integration.runtime().layout().inspect().revision;
            drop(snapshot);
            return match app.dispatch_panel_layout(LayoutAction::Apply { expected_revision: Some(revision), mutations: vec![mutation] }) {
                Ok(_) => Ok(()),
                Err(reason) if reason.rule == Rule::NoSpace => Ok(()),
                Err(reason) => Err(reason),
            };
        }
    }
    if existing.is_some_and(|panel| panel.requested_open) {
        snapshot.sketch_owner = Some(owner);
        snapshot.sketch_placement_attempt = None;
        return Ok(());
    }
    if existing.is_some() && snapshot.sketch_owner.as_ref() == Some(&owner) {
        return Ok(());
    }
    let revision = integration.runtime().layout().inspect().revision;
    let attempt = app.universal_panel_frame().map(|frame| (revision, frame.layout.capacity, sketch));
    if attempt.is_none() || snapshot.sketch_placement_attempt == attempt {
        return Ok(());
    }
    snapshot.sketch_placement_attempt = attempt;
    drop(snapshot);

    let kind = PanelKind::new(product.kind())?;
    let destination = if existing.is_none() {
        // Old presets lack the Sketch panel. Preserve their existing section identities and placements.
        let zone = Zone::Right;
        let spec = integration.runtime().layout().registry().get(&kind)?;
        let section = next_section_id_with_reservations(layout, &integration.preference_identity_reservations()?)?;
        let anchor = layout.sections.iter().find(|anchor| {
            anchor.location.zone() == zone
                && anchor.size.width >= spec.min_size.width
                && !anchor.tabs.iter().any(|id| id.0 == Product::Assistant.id())
        });
        Some(match anchor {
            Some(anchor) => Destination::Relative {
                section: anchor.id.clone(),
                placement: RelativePlacement::Below,
                new_section: section,
                new_column: None,
                size: spec.default_size,
            },
            None => {
                Destination::NewSection { section, index: layout.sections.len(), location: SectionLocation::Dock { zone }, size: spec.default_size }
            }
        })
    } else {
        None
    };
    match app.dispatch_panel_layout(LayoutAction::Apply {
        expected_revision: Some(revision),
        mutations: vec![Mutation::Open { kind, instance, destination }],
    }) {
        Ok(_) => Ok(()),
        Err(reason) if reason.rule == Rule::NoSpace => Ok(()),
        Err(reason) => Err(reason),
    }
}

/// A panel the window's size can hide: its instance id, icon and title, and whether it waits for
/// the person's answer (then it shows as its button would show it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SizedPanel {
    pub id: &'static str,
    pub icon: &'static str,
    pub title_key: &'static str,
    pub waits: bool,
}

/// The open panels the window's size bears on: each docked side column's panels with the
/// column's width, the left side's columns before the right side's, and the History with its
/// band's height while it is docked along the bottom.
pub(crate) struct SizedPanels {
    pub columns: Vec<(Vec<SizedPanel>, f32)>,
    pub history: Option<(SizedPanel, f32)>,
}

/// The panels the window's size bears on; none before the application's panels are in the
/// shared host.
pub(crate) fn sized_panels(app: &crate::SolveApp) -> Option<SizedPanels> {
    let integration = app.panel_runtime.as_ref()?;
    integration.production.as_ref()?;
    let layout = integration.runtime().layout().layout();
    let registry = integration.runtime().layout().registry();
    // The History's tab icon is the Browser's; its button shows the History bar's Play instead.
    let icon = |product: Product| if product == Product::History { "play" } else { product.icon() };
    let waits = |product: Product| product == Product::Assistant && app.agent_chat.awaits_answer();
    let sized = |product: Product| SizedPanel { id: product.id(), icon: icon(product), title_key: product.title_key(), waits: waits(product) };
    let open = |id: &InstanceId| {
        let product = Product::from_instance(id).ok()?;
        let instance = layout.instance(id).ok()?;
        (instance.requested_open && product.offered(app)).then_some(product)
    };
    let mut sides: Vec<&Column> = layout.columns.iter().filter(|column| column.zone.side()).collect();
    sides.sort_by_key(|column| column.zone);
    let columns = sides
        .into_iter()
        .filter_map(|column| {
            let panels: Vec<SizedPanel> = layout
                .sections
                .iter()
                .filter(|section| section.column.as_ref() == Some(&column.id) && section.location.zone() == column.zone)
                .flat_map(|section| section.tabs.iter())
                .filter_map(open)
                .map(sized)
                .collect();
            (!panels.is_empty()).then_some((panels, column.width))
        })
        .collect();
    let history_height = registry.get(&PanelKind::new(Product::History.kind()).ok()?).ok()?.fixed_bottom_height.unwrap_or_else(strip_height);
    let history_id = InstanceId::new(Product::History.id()).ok()?;
    let history = open(&history_id)
        .filter(|_| layout.containing(&history_id).is_ok_and(|section| section.location.zone() == Zone::Bottom))
        .map(|product| (sized(product), history_height));
    Some(SizedPanels { columns, history })
}

/// The History header's view icon that raises the bottom row to the 2D Timeline's standard height (the 2D icon).
pub(crate) const TIMELINE_EXPAND: &str = "timeline-expand";
/// The view icon that lowers the row back to the one-row strip (the 1D icon).
pub(crate) const TIMELINE_COLLAPSE: &str = "timeline-collapse";
/// The 2D Timeline's header button that opens its options.
pub(crate) const TIMELINE_SETTINGS: &str = "settings";
/// The side History's ⋯ menu row that lists sketches' projections under them (T-7454).
pub(crate) const SKETCH_CONTENTS: &str = "sketch-contents";
/// The Assistant's ⋯ menu row that deletes the notes the design keeps (#33142).
pub(crate) const DELETE_NOTES: &str = "delete-notes";

/// The height of a one-row strip docked along the bottom (the History, the Render shots): the
/// strip's 28-point chip with a six-point inset on each side, and the shared content slot's own
/// two-point inset, or a form header's height if that is more.
pub(crate) fn strip_height() -> f32 {
    let tokens = solidcraft_theme::Tokens::get();
    tokens.form_header_height.max(tokens.space_24 + tokens.space_4 + 2.0 * tokens.space_6 + 2.0 * tokens.space_2)
}

/// The 2D Timeline's grid heights plus the host's header and content inset above and below it.
fn chrome_2d() -> f32 {
    super::HostMetrics::default().header_height + 2.0 * solidcraft_theme::Tokens::get().space_2
}

/// The smallest bottom height that shows the 2D Timeline: History's own panel, tall.
pub(crate) fn tall_min_height() -> f32 {
    crate::timeline_2d::canvas::MIN_DOCK_HEIGHT + chrome_2d()
}

/// The height the 2D icon raises the bottom History to.
fn tall_standard_height() -> f32 {
    crate::timeline_2d::canvas::DOCK_TOTAL_HEIGHT + chrome_2d()
}

/// Whether a bottom row of this height shows the 2D Timeline. Heights between the strip and the 2D
/// minimum do not occur: the layout snaps a resize to the nearer side of that gap.
pub(crate) fn tall_height(height: f32) -> bool {
    height >= tall_min_height() - 0.5
}

/// Whether the History sits in the bottom row (where it can be raised), and whether that row is tall
/// enough to be the 2D Timeline. The layout decides, as it does for the side History's names and strip.
pub(super) fn history_row(integration: &AppPanelRuntime) -> (bool, bool) {
    integration.runtime().layout().layout().containing(&InstanceId(Product::History.id().into())).ok().map_or((false, false), |section| {
        let bottom = section.location.zone() == Zone::Bottom;
        (bottom, bottom && !section.collapsed && tall_height(section.size.height))
    })
}

/// Whether the History is open as a column at a side (at the left, or under the Browser), where
/// it can list sketches under their features. The bottom row never does.
pub(crate) fn history_at_side(app: &crate::SolveApp) -> bool {
    crate::timeline::panel_open(app)
        && app.panel_runtime.as_ref().is_some_and(|integration| {
            integration
                .runtime()
                .layout()
                .layout()
                .containing(&InstanceId(Product::History.id().into()))
                .is_ok_and(|section| section.location.zone() != Zone::Bottom)
        })
}

/// Whether the History is a bottom row tall enough to be the 2D Timeline.
#[cfg(test)]
pub(crate) fn timeline_tall(app: &crate::SolveApp) -> bool {
    app.panel_runtime.as_ref().is_some_and(|integration| history_row(integration).1)
}

/// Keep the `timeline_2d` preference and the bottom History's height in step. Setting the preference
/// (the control channel, a script) raises or lowers the row; a resize or the icon shows in the preference.
pub(crate) fn sync_timeline_view(app: &mut crate::SolveApp) -> PanelResult<()> {
    let Some(integration) = app.panel_runtime.as_ref() else { return Ok(()) };
    let (bottom, tall) = history_row(integration);
    if !bottom {
        return Ok(());
    }
    let wanted = app.preferences.timeline_2d;
    let asked = integration.timeline_2d_seen != Some(wanted) && wanted != tall;
    if let Some(integration) = app.panel_runtime.as_mut() {
        integration.timeline_2d_seen = Some(if asked { wanted } else { tall });
    }
    if asked {
        set_timeline_tall(app, wanted)
    } else {
        app.preferences.timeline_2d = tall;
        Ok(())
    }
}

/// Raise the bottom History to the 2D Timeline's standard height, or lower it to the strip.
pub(crate) fn set_timeline_tall(app: &mut crate::SolveApp, tall: bool) -> PanelResult<()> {
    let integration = app.panel_runtime.as_ref().ok_or_else(|| error(Rule::Lifecycle, "application panel runtime unavailable"))?;
    let section = integration.runtime().layout().layout().containing(&InstanceId::new(Product::History.id())?)?;
    if section.location.zone() != Zone::Bottom {
        return Ok(());
    }
    let section = section.id.clone();
    let height = if tall { tall_standard_height() } else { strip_height() };
    app.dispatch_panel_layout(LayoutAction::Apply { expected_revision: None, mutations: vec![Mutation::SetBottomHeight { section, height }] })
        .map(drop)
}

fn registry() -> PanelResult<PanelRegistry> {
    use crate::timeline_2d::canvas::{DOCK_TOTAL_HEIGHT, MIN_DOCK_HEIGHT};
    let mut registry = PanelRegistry::default();
    let tokens = solidcraft_theme::Tokens::get();
    let chrome_2d = chrome_2d();
    let bottom_height = strip_height();
    for product in Product::ALL.iter().copied() {
        let history = product == Product::History;
        let assistant = product == Product::Assistant;
        let sketch = product == Product::SketchOptions;
        let bom = product == Product::Bom;
        let library = product == Product::PartsLibrary;
        let mut allowed_zones = [Zone::Left, Zone::Right, Zone::Floating].into_iter().collect::<std::collections::BTreeSet<_>>();
        let shots = product == Product::RenderShots;
        let two_d = product == Product::Timeline2d;
        if history || shots || two_d {
            allowed_zones.insert(Zone::Bottom);
        }
        if two_d {
            // Its grid is a bottom strip of rows; a side column is too narrow for it.
            allowed_zones.retain(|zone| !zone.side());
        }
        allowed_zones.insert(Zone::Window);
        registry.register(PanelSpec {
            kind: PanelKind::new(product.kind())?,
            title_key: product.title_key().into(),
            icon: product.icon().into(),
            allowed_zones,
            default_zone: match product {
                Product::History | Product::RenderShots | Product::Timeline2d => Zone::Bottom,
                Product::RenderInspector | Product::SketchOptions | Product::Bom | Product::ScriptRecorder | Product::DrawingInspector => Zone::Right,
                _ => Zone::Left,
            },
            min_size: Size {
                width: if history { crate::ui_kit::history_width(false) } else { 240.0 },
                height: match product {
                    Product::RenderLibrary => 180.0,
                    Product::Bom => 200.0,
                    Product::ScriptRecorder => 240.0,
                    Product::PartsLibrary => 180.0,
                    Product::SketchOptions => 150.0,
                    Product::RenderInspector => 160.0,
                    Product::Assistant => 120.0,
                    Product::RenderShots => bottom_height,
                    Product::Timeline2d => MIN_DOCK_HEIGHT + chrome_2d,
                    _ => tokens.control_height,
                },
            },
            default_size: Size {
                width: match product {
                    Product::PartsLibrary => crate::parts_library::CARD_WIDTH,
                    Product::ScriptRecorder => crate::recorder_panel::DEFAULT_WIDTH,
                    _ => crate::prefs::DEFAULT_BROWSER_WIDTH,
                },
                height: if two_d {
                    DOCK_TOTAL_HEIGHT + chrome_2d
                } else if history || shots {
                    bottom_height
                } else if product == Product::ScriptRecorder {
                    crate::recorder_panel::DEFAULT_HEIGHT
                } else {
                    320.0
                },
            },
            max_size: Size { width: MAX_LOGICAL, height: MAX_LOGICAL },
            edge_rule: if assistant { EdgeRule::PinOuter } else { EdgeRule::None },
            surface: PanelSurface::Translucent,
            // The 2D Timeline needs the full width and its own height; a tab beside the Browser cramps it.
            features: PanelFeatures {
                popout: !library,
                hot_closable: assistant || bom || library || product == Product::DrawingInspector || product == Product::ScriptRecorder,
                closable: !sketch,
                tabbable: !two_d,
                collapse_keeps_bottom: two_d,
                ..Default::default()
            },
            side_height_policy: if assistant || product == Product::ScriptRecorder { SideHeightPolicy::Fill } else { SideHeightPolicy::Content },
            fixed_bottom_height: shots.then_some(bottom_height),
            bottom_always_open: history,
            header_actions: product.header_actions(),
            text_heavy: assistant || bom || sketch || product == Product::ScriptRecorder,
        })?;
        if history {
            let strip = crate::ui_kit::history_width(false);
            registry.set_side_widths(&PanelKind::new(product.kind())?, vec![(strip, strip), (crate::ui_kit::history_width(true), MAX_LOGICAL)])?;
            // At the bottom: the one-row strip, or from the 2D Timeline's minimum up; between is a deadzone.
            registry.set_bottom_heights(
                &PanelKind::new(product.kind())?,
                vec![(bottom_height, bottom_height), (MIN_DOCK_HEIGHT + chrome_2d, MAX_LOGICAL)],
            )?;
            // A drag across that deadzone runs the view icon's switch, and its preview says so.
            registry.set_bottom_height_actions(
                &PanelKind::new(product.kind())?,
                vec![ControlId(TIMELINE_COLLAPSE.into()), ControlId(TIMELINE_EXPAND.into())],
            )?;
        }
    }
    Ok(registry)
}

fn default_layout(
    app: &crate::SolveApp,
    placement: &crate::prefs::Prefs,
    workspace: WorkspaceId,
    registry: &PanelRegistry,
    builtin: bool,
) -> PanelResult<Layout> {
    let mut layout = Layout::empty(workspace);
    let vertical = (builtin || app.ui.show_timeline) && placement.timeline_left;
    let stacked = vertical && placement.timeline_under_browser;
    let share = placement.browser_share;
    let share = if (0.05..=0.95).contains(&share) { share } else { 0.5 };
    for product in Product::ALL.iter().copied() {
        let id = InstanceId::new(product.id())?;
        let requested_open = if builtin {
            match product {
                Product::Browser | Product::History => true,
                Product::Bom | Product::ScriptRecorder => false,
                _ => product.visible(app),
            }
        } else {
            !matches!(product, Product::Bom | Product::ScriptRecorder) && product.visible(app)
        };
        let kind = PanelKind::new(product.kind())?;
        let spec = registry.get(&kind)?;
        let zone = product.default_zone(placement);
        let width = match product {
            Product::Browser | Product::DrawingSheets => placement.browser_width,
            Product::DrawingInspector => placement.drawing_panel_width,
            Product::History if stacked => placement.browser_width,
            Product::History => placement.timeline_left_width,
            Product::Assistant => placement.agent_chat_width,
            Product::RenderBrowser | Product::RenderLibrary => placement.render_browser_width,
            Product::RenderInspector => placement.render_inspector_width,
            Product::RenderShots => spec.default_size.width,
            Product::PartsLibrary => crate::parts_library::CARD_WIDTH,
            _ => spec.default_size.width,
        };
        let width = if (1.0..=1200.0).contains(&width) { width.max(spec.min_size.width) } else { spec.default_size.width };
        let width = if product == Product::History && stacked {
            layout.columns.iter().find(|column| column.id.0 == "panel-column-browser").map_or(width, |column| column.width)
        } else {
            width
        };
        let size = Size { width, height: spec.default_size.height };
        let section = SectionId::new(format!("panel-{}", product.id()))?;
        let location = SectionLocation::Dock { zone };
        let column = zone.side().then(|| ColumnId(format!("panel-column-{}", product.column_owner(stacked).id())));
        if requested_open
            && let Some(column) = &column
            && !layout.columns.iter().any(|existing| existing.id == *column)
        {
            layout.columns.push(Column { id: column.clone(), zone, width });
        }
        let collapsed = spec.collapsible_in(zone)
            && match product {
                Product::Browser if vertical => placement.timeline_left_browser_collapsed,
                Product::Browser => placement.browser_collapsed,
                Product::History => placement.timeline_collapsed,
                Product::Assistant => placement.agent_chat_minimized,
                _ => false,
            };
        let weight = match product {
            Product::Browser if stacked => share,
            Product::History if stacked => 1.0 - share,
            _ => 1.0,
        };
        // The Assistant and the parts library return at the window's outer edge.
        let outer = matches!(product, Product::Assistant | Product::PartsLibrary);
        let section_index = if product == Product::DrawingSheets || (outer && !requested_open) { 0 } else { layout.sections.len() };
        if requested_open {
            layout.sections.push(Section {
                id: section.clone(),
                location: location.clone(),
                column: column.clone(),
                weight,
                preferred_extent: None,
                extent_priority: 0,
                tabs: vec![id.clone()],
                active: id.clone(),
                size,
                collapsed,
            });
        }
        let column_index = if outer && !requested_open {
            0
        } else {
            layout
                .columns
                .iter()
                .filter(|existing| existing.zone == zone)
                .position(|existing| Some(&existing.id) == column.as_ref())
                .unwrap_or_else(|| layout.columns.iter().filter(|existing| existing.zone == zone).count())
        };
        layout.instances.push(PanelInstance {
            id,
            kind,
            requested_open,
            memory: PlacementMemory {
                section,
                location,
                section_index,
                tab_index: 0,
                size,
                collapsed,
                column: column.clone(),
                column_index,
                column_width: column.map(|_| width),
                weight,
                preferred_extent: None,
                extent_priority: 0,
            },
            default_extent: None,
        });
    }
    // A pinned Assistant precedes ordinary columns on its chosen logical side; the parts library
    // comes next, at the window's edge outside the Browser.
    layout
        .columns
        .sort_by_key(|column| (column.zone != Zone::Left, column.id.0 != "panel-column-assistant", column.id.0 != "panel-column-parts-library"));
    layout.sections.sort_by_key(|section| {
        section.column.as_ref().and_then(|id| layout.columns.iter().position(|column| column.id == *id)).unwrap_or(MAX_SECTIONS)
    });
    for (section_index, section) in layout.sections.iter().enumerate() {
        let column_index = layout
            .columns
            .iter()
            .filter(|column| column.zone == section.location.zone())
            .position(|column| Some(&column.id) == section.column.as_ref())
            .unwrap_or(0);
        if let Some(instance) = layout.instances.iter_mut().find(|instance| instance.id == section.active) {
            instance.memory.section_index = section_index;
            instance.memory.column_index = column_index;
        }
    }
    normalize_column_widths(&mut layout, registry)?;
    validate(&layout, registry)?;
    Ok(layout)
}

struct ProductionController {
    product: Product,
    owner: ContentOwner,
    state: ProductionState,
}
impl PanelController for ProductionController {
    fn availability(&self, owner: &ContentOwner, _models: &dyn PanelModels) -> Availability {
        if self.state.0.try_borrow().is_ok_and(|snapshot| {
            *owner == self.owner
                && *owner == ContentOwner::Document(snapshot.document.clone())
                && snapshot.panels.iter().any(|panel| panel.product == self.product && panel.available)
        }) {
            Availability::Available
        } else {
            Availability::Unavailable { reason: tr!("ui.panel_host.rule.availability").into() }
        }
    }
    fn update(&mut self, _owner: &ContentOwner, _services: &mut ContentServices<'_>) -> PanelResult<()> {
        Ok(())
    }
    fn presentation(&self) -> PanelPresentation {
        self.state
            .0
            .try_borrow()
            .ok()
            .and_then(|snapshot| snapshot.panels.iter().find(|panel| panel.product == self.product).map(|panel| panel.presentation.clone()))
            .unwrap_or_else(|| self.product.empty_presentation())
    }
    fn measure(&self, _owner: &ContentOwner, _models: &dyn PanelModels, spec: &PanelSpec) -> PanelResult<Arc<dyn HostContentMetrics>> {
        let snapshot = self.state.0.try_borrow().map_err(|_| error(Rule::Lifecycle, "content measurement is borrowed"))?;
        let panel = snapshot.panels.iter().find(|panel| panel.product == self.product);
        Ok(Arc::new(ProductionMetrics {
            extent: panel.and_then(|panel| panel.extent),
            strip_width: (self.product == Product::History).then(|| crate::ui_kit::history_width(false)),
            inset: solidcraft_theme::Tokens::get().space_2 * 2.0,
            policy: if panel.is_some_and(|panel| panel.fills) { SideHeightPolicy::Fill } else { spec.side_height_policy },
        }))
    }
    fn prepare_lifecycle(&self, event: &LifecycleEvent) -> PanelResult<()> {
        if matches!(event, LifecycleEvent::Close | LifecycleEvent::Reopen) {
            let _snapshot = self.state.0.try_borrow_mut().map_err(|_| error(Rule::Lifecycle, "application panel visibility is borrowed"))?;
        }
        Ok(())
    }
    fn lifecycle(&mut self, event: &LifecycleEvent) {
        let open = match event {
            LifecycleEvent::Close => false,
            LifecycleEvent::Reopen => true,
            _ => return,
        };
        if let Ok(mut snapshot) = self.state.0.try_borrow_mut()
            && self.owner == ContentOwner::Document(snapshot.document.clone())
        {
            let document = snapshot.document.clone();
            snapshot.visibility[self.product.index()] = Some(VisibilityIntent { document, open });
        }
    }
    fn render(&mut self, _slot: ContentSlot, _ui: &mut egui::Ui, _context: &PanelContext, _services: &mut ContentServices<'_>) -> PanelResult<()> {
        Err(error(Rule::Lifecycle, "application panel content requires its current frame binding"))
    }
    fn action(&mut self, owner: &ContentOwner, action: &ControlId, services: &mut ContentServices<'_>) -> PanelResult<()> {
        self.availability(owner, services.models).require()?;
        self.prepare_action(owner, action, services.models)?;
        let mut snapshot = self.state.0.try_borrow_mut().map_err(|_| error(Rule::Lifecycle, "application panel actions are borrowed"))?;
        // The in-app host commits header and overflow clicks through the same action.
        // Programmatic calls must not open the export dialog.
        if self.product == Product::Assistant && action.0 == "export-chat" && !snapshot.dispatching_widget_actions {
            return Ok(());
        }
        if snapshot.actions.len() >= MAX_ACTIONS {
            return Err(error(Rule::CollectionLimit, "application panel action queue is full"));
        }
        let document = snapshot.document.clone();
        snapshot.actions.push_back(QueuedAction { document, product: self.product, action: action.clone() });
        Ok(())
    }
}

/// Whether a product's panel fills its side column: the Browser while it holds compact history, and,
/// while docked at the left or right, the Parts library and a mode's card that asks to
/// (`ContextualEnvironment::card_fills_column`). Floating or in a window, these two keep sizing to
/// their content.
fn panel_fills(app: &crate::SolveApp, product: Product) -> bool {
    match product {
        Product::Browser => crate::browser::holds_compact_history(app),
        Product::PartsLibrary => docked_at_side(app, product),
        Product::SketchOptions => crate::environment::card_env(app).is_some_and(|env| env.card_fills_column()) && docked_at_side(app, product),
        _ => false,
    }
}

/// Read from the runtime's committed layout, not the host frame being built, so a frame never depends on
/// itself. A move into a side column fills it from the next frame: one frame of content height.
fn docked_at_side(app: &crate::SolveApp, product: Product) -> bool {
    let Ok(instance) = solidcraft_engine::panels::InstanceId::new(product.id()) else { return false };
    app.panel_runtime().is_some_and(|runtime| runtime.layout().layout().containing(&instance).is_ok_and(|section| section.location.zone().side()))
}

#[derive(Debug)]
struct ProductionMetrics {
    extent: Option<ContentExtent>,
    strip_width: Option<f32>,
    inset: f32,
    policy: SideHeightPolicy,
}
impl HostContentMetrics for ProductionMetrics {
    fn measure(&self, request: &ContentMeasureRequest) -> PanelResult<SideContentMeasure> {
        // Bootstrap a newly visible width at capacity. Only actual content extent,
        // never the allocated viewport, can subsequently shorten the panel.
        let needed_height = self
            .extent
            .filter(|extent| extent.width_independent || (extent.flow == Flow::Tall && (extent.width - request.width).abs() < 0.5))
            .map_or(MAX_LOGICAL, |extent| (request.chrome_height + extent.height + self.inset).min(MAX_LOGICAL));
        let policy = if self.strip_width == Some(request.width) { SideHeightPolicy::Fill } else { self.policy };
        Ok(SideContentMeasure { request: request.clone(), needed_height, policy })
    }
    fn revision(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        self.extent
            .filter(|_| self.policy == SideHeightPolicy::Content)
            .map(|extent| {
                (
                    if extent.width_independent { 0 } else { extent.width.to_bits() },
                    extent.height.to_bits(),
                    extent.width_independent,
                    if extent.width_independent { 0 } else { extent.flow as u8 },
                )
            })
            .hash(&mut hash);
        self.inset.to_bits().hash(&mut hash);
        matches!(self.policy, SideHeightPolicy::Fill).hash(&mut hash);
        hash.finish()
    }
}

struct ProductionModels;
impl PanelModels for ProductionModels {
    fn read(&self, _owner: &ContentOwner, _key: &str) -> PanelResult<Value> {
        Err(error(Rule::MissingTarget, "application content reads its existing owner directly"))
    }
}
struct ProductionCommands;
impl ContentCommandSink for ProductionCommands {
    fn execute(&mut self, _owner: &ContentOwner, _command: &str, _input: Value) -> PanelResult<Value> {
        Err(error(Rule::Capability, "application content uses its existing command path"))
    }
}
struct ProductionServices {
    models: ProductionModels,
    commands: ProductionCommands,
    local: ProductionLocal,
}
impl AppPanelServices for ProductionServices {
    fn refresh_workspace(&mut self, workspace: &WorkspaceId) -> PanelResult<()> {
        if !WORKSPACES.iter().any(|(id, _, _)| *id == workspace.0) && !workspace.0.starts_with("plugin:") {
            return Err(error(Rule::Placement, "unregistered application layout workspace"));
        }
        self.local.workspace = workspace.clone();
        Ok(())
    }
    fn refresh_read_only(&mut self, session: &Session) -> PanelResult<()> {
        self.local.document = DocumentId::new(session.document_id.clone())?;
        Ok(())
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn set_presentation_viewport(&mut self, native: Option<&HostId>) {
        self.local.viewport = ViewportId(native.map_or(VIEWPORT, |host| host.0.as_str()).into());
    }
    fn services(&mut self) -> ContentServices<'_> {
        ContentServices { models: &self.models, commands: &mut self.commands, local: &mut self.local }
    }
}
struct ProductionLocal {
    workspace: WorkspaceId,
    document: DocumentId,
    viewport: ViewportId,
    keyboard: Option<(LocalScope, InstanceId)>,
}
impl ProductionLocal {
    fn validate(&self, scope: &LocalScope, instance: &InstanceId) -> PanelResult<()> {
        scope.validate()?;
        if Product::from_instance(instance).is_err() && !instance.0.starts_with("plugin.") {
            return Err(error(Rule::MissingTarget, "unknown application panel"));
        }
        if scope.workspace != self.workspace || scope.document.as_ref() != Some(&self.document) || scope.viewport != self.viewport {
            return Err(error(Rule::Placement, "application panel service has a different owner scope"));
        }
        Ok(())
    }
}
impl PanelLocalServices for ProductionLocal {
    fn request(&mut self, scope: &LocalScope, request: LocalRequest) -> PanelResult<()> {
        request.validate()?;
        self.validate(scope, request.instance())?;
        match request {
            LocalRequest::KeyboardOwner { instance, .. } => {
                if self.keyboard.as_ref().is_some_and(|(owner_scope, owner)| owner_scope == scope && *owner != instance) {
                    return Err(error(Rule::Lifecycle, "another application panel owns the keyboard"));
                }
                self.keyboard = Some((scope.clone(), instance));
            }
            LocalRequest::ReleaseKeyboard { instance } => self.release(scope, &instance),
            LocalRequest::Overlay { .. } | LocalRequest::ClearOverlays { .. } => {}
            LocalRequest::Focus { .. }
            | LocalRequest::FileDrop { .. }
            | LocalRequest::PointerDrop { .. }
            | LocalRequest::Clipboard { .. }
            | LocalRequest::Pick { .. } => {
                return Err(error(Rule::Capability, "application content uses its current viewport input service"));
            }
        }
        Ok(())
    }
    fn register_focus_response(&mut self, scope: &LocalScope, instance: &InstanceId, _response: &egui::Response) -> PanelResult<()> {
        self.validate(scope, instance)
    }
    fn release(&mut self, scope: &LocalScope, instance: &InstanceId) {
        if self.keyboard.as_ref().is_some_and(|(owner_scope, owner)| owner_scope == scope && owner == instance) {
            self.keyboard = None;
        }
    }
}

#[derive(Clone)]
struct FocusCapture {
    layer: egui::LayerId,
    responses: Vec<egui::Response>,
    top: f32,
    extent: Option<ContentExtent>,
    composer: Option<f32>,
}
fn focus_capture_id() -> egui::Id {
    egui::Id::unique("shared-panel-current-content-focus")
}

pub(crate) fn shared_content_measurement(ctx: &egui::Context) -> bool {
    ctx.data(|data| data.get_temp::<Option<FocusCapture>>(focus_capture_id()).flatten().is_some())
}

pub(crate) fn shared_content_composer_height(ctx: &egui::Context) -> Option<f32> {
    ctx.data(|data| data.get_temp::<Option<FocusCapture>>(focus_capture_id()).flatten().and_then(|capture| capture.composer))
}

pub(crate) fn report_content_composer_height(ctx: &egui::Context, height: f32) {
    if !height.is_finite() || height < 0.0 {
        return;
    }
    ctx.data_mut(|data| {
        if let Some(Some(mut capture)) = data.remove_temp::<Option<FocusCapture>>(focus_capture_id()) {
            capture.composer = Some(height.min(MAX_LOGICAL));
            data.insert_temp(focus_capture_id(), Some(capture));
        }
    });
}

/// Natural scroll content and fixed bands from the current visible body only.
pub(crate) fn report_content_extent(ui: &egui::Ui, top: f32, height: f32, width_independent: bool) {
    if !top.is_finite() || !height.is_finite() || height < 0.0 {
        return;
    }
    ui.ctx().data_mut(|data| {
        if let Some(Some(mut capture)) = data.remove_temp::<Option<FocusCapture>>(focus_capture_id()) {
            if capture.layer == ui.layer_id() {
                capture.extent = Some(ContentExtent {
                    width: 0.0,
                    flow: Flow::Tall,
                    composer: None,
                    height: ((top - capture.top).max(0.0) + height).min(MAX_LOGICAL),
                    width_independent,
                });
            }
            data.insert_temp(focus_capture_id(), Some(capture));
        }
    });
}

/// Report the actual editor response while its existing body is painting.
pub(crate) fn register_content_focus(ctx: &egui::Context, response: &egui::Response) {
    if !response.enabled() || !response.sense.is_focusable() {
        return;
    }
    ctx.data_mut(|data| {
        if let Some(Some(mut capture)) = data.remove_temp::<Option<FocusCapture>>(focus_capture_id()) {
            if response.layer_id == capture.layer && capture.responses.len() < 64 {
                capture.responses.push(response.clone());
            }
            data.insert_temp(focus_capture_id(), Some(capture));
        }
    });
}

pub(crate) struct ProductionFrame<'a> {
    pub app: &'a mut crate::SolveApp,
    pub(super) state: ProductionState,
}

#[cfg(not(target_arch = "wasm32"))]
impl ProductionFrame<'_> {
    pub(super) fn finish_native_window(&mut self, active: &InstanceId, action: Option<&super::NativeWindowAction>, ctx: &egui::Context) {
        if active.0 != Product::Assistant.id() {
            return;
        }
        if matches!(action, Some(super::NativeWindowAction::Content(_, action)) if action.0 == "export-chat") {
            crate::agent_chat::request_export(&mut self.app.agent_chat);
        }
        crate::agent_chat::finish_native_window(self.app, ctx);
    }
}

impl FramePanelContent for ProductionFrame<'_> {
    fn header_action_context_menu(&mut self, instance: &InstanceId, at: egui::Pos2) {
        if instance.0 == Product::History.id() {
            crate::context_menu::open_for(self.app, at, crate::context_menu::Target::HistoryControls);
        }
    }

    fn header_action_clicked(&mut self, instance: &InstanceId, action: &ControlId, button: egui::Rect) {
        if instance.0 == Product::History.id() && action.0 == TIMELINE_SETTINGS {
            crate::context_menu::open_for(self.app, button.left_bottom(), crate::context_menu::Target::Timeline2dOptions);
        }
        if instance.0 == Product::PartsLibrary.id() && action.0 == "sort" {
            crate::context_menu::toggle_for(self.app, button, button.left_bottom(), crate::context_menu::Target::PartsLibrarySort);
        }
    }

    fn render(
        &mut self,
        slot: ContentSlot,
        ui: &mut egui::Ui,
        context: &PanelContext,
        content: &mut dyn PanelController,
        services: &mut ContentServices<'_>,
    ) -> PanelResult<()> {
        if context.instance.0.starts_with(super::plugin::PREFIX) {
            return content.render(slot, ui, context, services);
        }
        if slot == ContentSlot::Title {
            // Only the Browser asks for the title's place (`set_header_content`): its search field.
            if Product::from_instance(&context.instance)? == Product::Browser && crate::browser_search::bar_shown(self.app) {
                crate::browser_search::header_field(self.app, ui);
            }
            return Ok(());
        }
        if !matches!(slot, ContentSlot::Body | ContentSlot::Inline) {
            return Ok(());
        }
        let _catalog_labels = solidcraft_ui_text::catalog_labels();
        context.validate()?;
        let product = Product::from_instance(&context.instance)?;
        let owner = ContentOwner::Document(DocumentId::new(self.app.session.document_id.clone())?);
        if context.owner != owner || !product.available(self.app) {
            return Err(error(Rule::Availability, "application panel content owner changed"));
        }
        match product {
            Product::RenderLibrary | Product::RenderInspector | Product::RenderShots if !context.preview_geometry => {
                let rect = super::egui_rect(context.outer);
                let id = match product {
                    Product::RenderLibrary => "render:appearances",
                    Product::RenderInspector => "render:inspector",
                    _ => "render:shots_strip",
                };
                crate::scenario::publish_rect(id, rect);
            }
            Product::PartsLibrary => {
                crate::scenario::publish_rect("library:card", super::egui_rect(context.outer));
            }
            _ => {}
        }
        let previous = self
            .state
            .0
            .try_borrow()
            .map_err(|_| error(Rule::Lifecycle, "content measurement is borrowed"))?
            .panels
            .iter()
            .find(|panel| panel.product == product)
            .and_then(|panel| panel.extent)
            .filter(|extent| extent.flow == context.flow && (extent.width - context.outer.size.width).abs() < 0.5);
        ui.ctx().data_mut(|data| {
            data.insert_temp(
                focus_capture_id(),
                Some(FocusCapture {
                    layer: ui.layer_id(),
                    responses: Vec::new(),
                    top: ui.cursor().top(),
                    extent: None,
                    composer: previous.and_then(|extent| extent.composer),
                }),
            )
        });
        match product {
            Product::Browser => crate::browser::panel_contents(self.app, ui),
            Product::DrawingSheets => crate::drawing_workspace::sheets_section(self.app, ui),
            Product::DrawingInspector => crate::drawing_workspace::inspector_contents(self.app, ui),
            Product::RenderBrowser => crate::browser::panel_contents(self.app, ui),
            // A bottom row tall enough for the 2D Timeline shows it in place of the strip.
            Product::History if context.flow == Flow::Wide && tall_height(context.outer.size.height) => {
                crate::timeline_2d::panel_contents(self.app, ui)
            }
            Product::History if context.flow == Flow::Wide => crate::timeline::panel_inline(self.app, ui),
            Product::History => crate::timeline_left::panel_contents(self.app, ui),
            Product::Timeline2d => crate::timeline_2d::panel_contents(self.app, ui),
            Product::Assistant => crate::agent_chat::shared_content(self.app, ui, context.flow),
            Product::SketchOptions => crate::sketch_palette::shared_body(self.app, ui),
            Product::Bom => crate::bom_panel::shared_content(self.app, ui),
            Product::ScriptRecorder => crate::recorder_panel::shared_content(self.app, ui),
            Product::PartsLibrary => crate::parts_library::shared_content(self.app, ui),
            Product::RenderLibrary => crate::render_workspace::library::shared_library(self.app, ui),
            Product::RenderInspector => crate::render_workspace::inspector_panel::shared_body(self.app, ui),
            Product::RenderShots => crate::render_workspace::shots::shared_shots(self.app, ui, context.flow, slot == ContentSlot::Inline),
        }
        let capture = ui.ctx().data_mut(|data| data.remove_temp::<Option<FocusCapture>>(focus_capture_id()).flatten());
        if context.document.as_ref().map(|document| document.0.as_str()) != Some(self.app.session.document_id.as_str()) {
            return Err(error(Rule::Availability, "application panel document changed while painting"));
        }
        let scope = LocalScope { workspace: context.workspace.clone(), document: context.document.clone(), viewport: context.viewport.clone() };
        if let Some(capture) = capture.filter(|_| !context.preview_geometry) {
            if let Some(mut extent) = capture.extent
                && !(product == Product::History && context.outer.size.width == crate::ui_kit::history_width(false))
            {
                extent.width = context.outer.size.width;
                extent.flow = context.flow;
                extent.composer = capture.composer;
                let mut snapshot = self.state.0.try_borrow_mut().map_err(|_| error(Rule::Lifecycle, "content measurement is borrowed"))?;
                if let Some(panel) = snapshot.panels.iter_mut().find(|panel| panel.product == product)
                    && panel.extent != Some(extent)
                {
                    panel.extent = Some(extent);
                    ui.ctx().request_repaint();
                }
            }
            for response in capture.responses {
                services.local.register_focus_response(&scope, &context.instance, &response)?;
            }
        }
        Ok(())
    }
}
