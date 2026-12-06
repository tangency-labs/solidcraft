//! Shared tree content, independent of the panels which present it.
//!
//! A frame has one app-owned begin/finalize pair. Each presentation owns its row order, its
//! panel state (anchor, rename timing, drags, eye drag), geometry and transient input; the
//! document, selection, folds and row cache remain in `SolveApp`. Hosts and future adapters can render the same content through `show`.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};

use egui::{Rect, Ui};

use crate::SolveApp;

/// A presentation identity, independent of its placement or content composition.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub struct ContentOwner(pub u64);

impl ContentOwner {
    pub const BROWSER: Self = Self(0);
    pub const HISTORY: Self = Self(1);
}

/// Runtime identity of the document and presentation which produced an interaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ContentSource {
    pub(crate) session: u64,
    pub(crate) owner: ContentOwner,
}

#[derive(Clone)]
pub(crate) struct FeatureDrag {
    pub(crate) source: ContentSource,
    pub(crate) features: Vec<u64>,
    /// Where the drag started across the rows: at a folder's end, dragging right of it keeps the
    /// rows in the folder (#24336).
    pub(crate) origin_x: f32,
}

/// Existing row compositions. This interface deliberately contains no panel or host policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ContentRequest {
    Browser { shrink_height: bool },
    ActiveBodiesOrigin,
}

pub type DrawnRow = (String, Rect, Option<Rect>, Option<bool>);
pub type DrawnOccurrence = (Vec<u64>, String, Rect, bool);

/// Geometry belongs to one presentation and expires at the next semantic frame.
#[derive(Clone, Default)]
pub struct Output {
    pub rows: Vec<DrawnRow>,
    pub occurrences: Vec<DrawnOccurrence>,
    pointer_owned: bool,
}

thread_local! {
    // Compatibility/automation snapshots, published by the owner rather than by each row.
    static PUBLISHED: RefCell<BTreeMap<ContentOwner, Output>> = const { RefCell::new(BTreeMap::new()) };
}

pub fn output(owner: ContentOwner) -> Output {
    PUBLISHED.with(|outputs| outputs.borrow().get(&owner).cloned().unwrap_or_default())
}

#[derive(Default)]
pub(crate) struct OwnerState {
    pub(crate) order: Vec<String>,
    pub(crate) feature_drags: HashMap<egui::Id, FeatureDrag>,
    order_len: usize,
    /// The panel's own state for this presentation (anchor, rename timing, drags, eye drag).
    pub(crate) browser: crate::ui_kit::browser::BrowserState,
    output: Output,
    actions: Option<crate::browser::Actions>,
    presented: bool,
    /// The context of its own this presentation is drawn in, between the window's frames (the
    /// VR headset's Browser, [`show_detached`]); `None` for one the window draws. The window's
    /// frame never draws it, so it does not end its gestures as gone; whatever ends them does so
    /// through this context, which holds them.
    detached: Option<egui::Context>,
}

impl OwnerState {
    pub(crate) fn remember(&mut self, key: &str) {
        if let Some(slot) = self.order.get_mut(self.order_len) {
            if slot != key {
                slot.clear();
                slot.push_str(key);
            }
        } else {
            self.order.push(key.to_owned());
        }
        self.order_len += 1;
    }
}

impl Frame {
    /// The context the Browser's drags and captures are ended through (the window's).
    #[cfg(test)]
    pub(crate) fn context(&self) -> Option<&egui::Context> {
        self.context.as_ref()
    }
}

#[derive(Default)]
pub(crate) struct Frame {
    session: Option<u64>,
    context: Option<egui::Context>,
    owners: BTreeMap<ContentOwner, OwnerState>,
    active: Option<(ContentOwner, ContentRequest)>,
    last_bodies: Vec<String>,
    last_plane: Option<String>,
    /// The feature and joint a row lit last frame, cleared only while the viewport still shows
    /// them: the timeline sets `hover_feature` earlier in the frame.
    last_feature: Option<u64>,
    last_joint: Option<u64>,
    /// The Origin item a row named last frame (#15658), cleared as `last_joint` is.
    last_origin: Option<String>,
    plane_underlay: Option<String>,
    finalized: bool,
}

/// A pop-out Browser has its own frame and pointer captures while sharing the design tree.
#[derive(Default)]
pub(crate) struct Detached {
    frame: Frame,
    eye: Option<EyeCapture>,
    row: Option<RowCapture>,
}

impl Detached {
    pub(crate) fn show(&mut self, app: &mut SolveApp, ui: &mut Ui, draw: impl FnOnce(&mut SolveApp, &mut Ui)) {
        let ctx = ui.ctx().clone();
        let published = PUBLISHED.with(|outputs| std::mem::take(&mut *outputs.borrow_mut()));
        self.swap(app, &ctx);
        begin(app, &ctx);
        draw(app, ui);
        finalize(app, &ctx);
        self.swap(app, &ctx);
        PUBLISHED.with(|outputs| *outputs.borrow_mut() = published);
    }

    fn swap(&mut self, app: &mut SolveApp, ctx: &egui::Context) {
        std::mem::swap(&mut self.frame, &mut app.tree.content);
        ctx.data_mut(|data| {
            exchange_capture(data, capture_id(), &mut self.eye);
            exchange_capture(data, row_capture_id(), &mut self.row);
        });
    }
}

fn exchange_capture<T: Copy + Send + Sync + 'static>(data: &mut egui::util::IdTypeMap, id: egui::Id, retained: &mut Option<T>) {
    let current = data.get_temp::<T>(id);
    if let Some(retained) = std::mem::replace(retained, current) {
        data.insert_temp(id, retained);
    } else {
        data.remove::<T>(id);
    }
}

impl Frame {
    pub(crate) fn owner(&self, owner: ContentOwner) -> Option<&OwnerState> {
        self.owners.get(&owner)
    }

    pub(crate) fn current_mut(&mut self) -> &mut OwnerState {
        let owner = self.active.map_or(ContentOwner::BROWSER, |(owner, _)| owner);
        self.owners.entry(owner).or_default()
    }

    /// Whether the Browser panel holds the keyboard: its last click was on one of its rows (#17931).
    pub(crate) fn browser_focused(&self) -> bool {
        self.owners.get(&ContentOwner::BROWSER).is_some_and(|owner| owner.browser.focused())
    }

    /// The presentation being drawn (the Browser outside any).
    pub(crate) fn active_owner(&self) -> ContentOwner {
        self.active.map_or(ContentOwner::BROWSER, |(owner, _)| owner)
    }

    pub(crate) fn browser_presentation(&self) -> bool {
        matches!(self.active, Some((ContentOwner::BROWSER, ContentRequest::Browser { .. })))
    }
}

fn active_id() -> egui::Id {
    egui::Id::unique("sc_semantic_content_owner")
}

fn output_id(owner: ContentOwner) -> egui::Id {
    egui::Id::unique(("sc_semantic_content_output", owner))
}

fn capture_id() -> egui::Id {
    egui::Id::unique("sc_semantic_content_eye_owner")
}

/// The presentation an eye drag began in: only it lights the view until the drag ends.
#[derive(Clone, Copy)]
struct EyeCapture {
    source: ContentSource,
}

#[derive(Clone, Copy)]
struct RowCapture {
    source: ContentSource,
    widget: egui::Id,
}

#[derive(Clone, Default)]
struct InputClaims {
    frame: u64,
    actions: HashSet<egui::Id>,
}

/// Egui may repeat layout within an input frame. A consumed row action must not execute a
/// second time on that pass (in particular a Ctrl toggle or an eye visibility command).
pub(crate) fn claim_action(ui: &Ui, widget: egui::Id) -> bool {
    let frame = ui.ctx().cumulative_frame_nr();
    ui.ctx().data_mut(|data| {
        let claims = data.get_temp_mut_or_default::<InputClaims>(egui::Id::unique("sc_semantic_content_input_claims"));
        if claims.frame != frame {
            claims.frame = frame;
            claims.actions.clear();
        }
        claims.actions.insert(widget)
    })
}

fn row_capture_id() -> egui::Id {
    egui::Id::unique("sc_semantic_content_row_capture")
}

pub(crate) fn current_source(app: &SolveApp) -> Option<ContentSource> {
    let (owner, _) = app.tree.content.active?;
    (app.tree.content.session == Some(app.session.uid)).then_some(ContentSource { session: app.session.uid, owner })
}

pub(crate) fn source_present(app: &SolveApp, source: ContentSource) -> bool {
    app.tree.content.session == Some(source.session)
        && app.session.uid == source.session
        && app.tree.content.owner(source.owner).is_some_and(|state| state.presented)
}

/// Called while the outgoing session (and its undo stack) is still active. Context is retained
/// solely for cancelling owned egui capture when a tab changes outside the drawing callback.
pub(crate) fn leave_document(app: &mut SolveApp) {
    let context = app.tree.content.context.clone();
    if let (Some(ctx), Some(session)) = (&context, app.tree.content.session) {
        if ctx.data(|data| data.get_temp::<EyeCapture>(capture_id())).is_some_and(|capture| capture.source.session == session) {
            crate::browser::end_eye_drag(app, ctx);
        }
        if let Some(capture) = ctx.data(|data| data.get_temp::<RowCapture>(row_capture_id())).filter(|capture| capture.source.session == session) {
            if ctx.dragged_id() == Some(capture.widget) {
                ctx.stop_dragging();
            }
            ctx.data_mut(|data| data.remove::<RowCapture>(row_capture_id()));
        }
        let owners: Vec<ContentOwner> = app.tree.content.owners.keys().copied().collect();
        for owner in owners {
            end_panel_gestures(app, ctx, owner, session);
        }
        crate::browser::cancel_content_drag(ctx, session);
        ctx.data_mut(|data| {
            if data.get_temp::<ContentSource>(active_id()).is_some_and(|source| source.session == session) {
                data.remove::<ContentSource>(active_id());
            }
            for owner in app.tree.content.owners.keys() {
                data.remove::<Output>(output_id(*owner));
            }
        });
    }
    crate::browser::discard_eye_press(app);
    let _ = expire_hover(app);
    app.tree.content = Frame { context, ..Default::default() };
    PUBLISHED.with(|outputs| outputs.borrow_mut().clear());
}

/// Also protects callers which replace a Session without passing through Documents.
pub(crate) fn ensure_session(app: &mut SolveApp, ctx: &egui::Context) {
    crate::browser::sync_reveals(app);
    if app.tree.content.session != Some(app.session.uid) {
        leave_document(app);
        app.tree.content.session = Some(app.session.uid);
    }
    app.tree.content.context = Some(ctx.clone());
}

/// The timeline's own write of the hovered feature. A Browser row that lit the same feature a
/// frame earlier no longer owns it, so expiring the Browser's hover leaves the timeline's alone.
pub(crate) fn set_timeline_feature_hover(app: &mut SolveApp, feature: Option<u64>) {
    if feature.is_some() {
        app.tree.content.last_feature = None;
        app.viewport.hover_feature = feature;
    } else if app.tree.content.last_feature.is_none() {
        app.viewport.hover_feature = None;
    }
}

/// Expire previous hover contributions owned by browser or content trees before applying
/// new actions for the current frame, returning the previous bodies and construction plane.
fn expire_hover(app: &mut SolveApp) -> (Vec<String>, Option<String>) {
    let old_bodies = std::mem::take(&mut app.tree.content.last_bodies);
    let old_plane = app.tree.content.last_plane.take();
    for body in &old_bodies {
        if let Some(index) = app.viewport.hover_bodies.iter().position(|candidate| candidate == body) {
            app.viewport.hover_bodies.remove(index);
        }
    }
    let plane_underlay = app.tree.content.plane_underlay.take();
    if old_plane.is_some() && app.viewport.hover_plane == old_plane {
        app.viewport.hover_plane = plane_underlay;
    }
    if let Some(feature) = app.tree.content.last_feature.take()
        && app.viewport.hover_feature == Some(feature)
    {
        app.viewport.hover_feature = None;
    }
    if let Some(joint) = app.tree.content.last_joint.take()
        && app.viewport.hover_joint == Some(joint)
    {
        app.viewport.hover_joint = None;
    }
    if let Some(origin) = app.tree.content.last_origin.take()
        && app.viewport.hover_origin.as_ref() == Some(&origin)
    {
        app.viewport.hover_origin = None;
    }
    (old_bodies, old_plane)
}

pub(crate) fn begin(app: &mut SolveApp, ctx: &egui::Context) {
    ensure_session(app, ctx);
    let frame = &mut app.tree.content;
    frame.active = None;
    frame.finalized = false;
    for state in frame.owners.values_mut() {
        state.order_len = 0;
        state.output = Output::default();
        state.actions = None;
        state.presented = false;
    }
    PUBLISHED.with(|outputs| outputs.borrow_mut().clear());
    ctx.data_mut(|data| data.remove::<ContentSource>(active_id()));
    crate::browser::prune_reveals(app);
}

/// Render into an existing UI. Stable item IDs and command paths belong to the row renderers.
pub(crate) fn show(app: &mut SolveApp, ui: &mut Ui, owner: ContentOwner, request: ContentRequest) {
    render_scope(app, ui, owner, request, |app, ui| crate::browser::render_content(app, ui, request));
}

/// The Browser drawn into `ui` of a context of its own (the VR headset's window on the belt),
/// between the window's frames, as `owner`: its rows, folds, eyes and selecting work as in the
/// window. What its pointer lights goes into `lit` (as `vr_pick::light` keeps it); its context
/// menu and drops, which belong to the window, are not opened, and it only views the design: no
/// row is renamed, dragged or edited from it (a double click is a plain click).
pub(crate) fn show_detached(app: &mut SolveApp, ui: &mut Ui, owner: ContentOwner, lit: &mut Vec<String>) {
    let request = ContentRequest::Browser { shrink_height: false };
    app.tree.content.owners.entry(owner).or_default().detached = Some(ui.ctx().clone());
    // Only viewing: its rows select, fold, show, hide and activate; nothing renames or edits.
    ui.ctx().data_mut(|data| data.insert_temp(crate::browser::view_only_id(), true));
    // The rows' look follows Preferences there too (the eye's side), as the window's frame
    // publishes it into its own context.
    crate::browser::publish_row_prefs(app, ui.ctx());
    let active = app.tree.content.active.take();
    // The window's context stays the one its drags and captures are ended through.
    let context = app.tree.content.context.clone();
    if let Some(state) = app.tree.content.owners.get_mut(&owner) {
        state.order_len = 0;
        state.output = Output::default();
        state.actions = None;
        state.presented = false;
    }
    render_scope(app, ui, owner, request, |app, ui| crate::browser::render_content(app, ui, request));
    let actions = app.tree.content.owners.get_mut(&owner).and_then(|state| state.actions.take());
    let bodies = actions.filter(|a| a.session == Some(app.session.uid)).map(|a| a.hover_bodies).unwrap_or_default();
    crate::vr_pick::light(app, lit, bodies);
    app.tree.content.active = active;
    if context.is_some() {
        app.tree.content.context = context;
    }
}

/// The presentation `owner` drawn in a context of its own ([`show_detached`]) is closed: what it
/// held (an eye drag, a row drag) ends through its context, and the window's frame treats it as
/// any presentation not drawn from now on.
pub(crate) fn close_detached(app: &mut SolveApp, owner: ContentOwner) {
    if app.tree.content.owners.get(&owner).is_none_or(|state| state.detached.is_none()) {
        return;
    }
    let ctx = app.tree.content.context.clone().unwrap_or_default();
    end_panel_gestures(app, &ctx, owner, app.session.uid);
    if let Some(state) = app.tree.content.owners.get_mut(&owner) {
        state.detached = None;
    }
}

pub(crate) fn render_scope(
    app: &mut SolveApp,
    ui: &mut Ui,
    owner: ContentOwner,
    request: ContentRequest,
    render: impl FnOnce(&mut SolveApp, &mut Ui) -> crate::browser::Actions,
) {
    ensure_session(app, ui.ctx());
    if app.tree.content.owners.get(&owner).is_some_and(|state| state.presented) {
        return;
    }
    app.tree.content.active = Some((owner, request));
    app.tree.content.owners.entry(owner).or_default().presented = presented(ui);
    ui.ctx().data_mut(|data| {
        data.insert_temp(active_id(), ContentSource { session: app.session.uid, owner });
        data.insert_temp(output_id(owner), Output::default());
    });
    let session = app.session.uid;
    let actions = ui.push_id(("semantic_content", session, owner), |ui| render(app, ui)).inner;
    if session != app.session.uid {
        ensure_session(app, ui.ctx());
        return;
    }
    let output = ui.ctx().data_mut(|data| {
        data.remove::<ContentSource>(active_id());
        data.remove_temp::<Output>(output_id(owner)).unwrap_or_default()
    });
    PUBLISHED.with(|outputs| outputs.borrow_mut().insert(owner, output.clone()));
    let state = app.tree.content.owners.entry(owner).or_default();
    state.order.truncate(state.order_len);
    state.output = output;
    state.actions = Some(actions);
    app.tree.content.active = None;
}

/// The rows the panel drew for the presentation being drawn: its geometry for automation, and
/// whether the pointer is over them.
pub(crate) fn record_drawn(ui: &Ui, drawn: &crate::ui_kit::browser::Output) {
    if !presented(ui) {
        return;
    }
    let Some(source) = ui.ctx().data(|data| data.get_temp::<ContentSource>(active_id())) else { return };
    ui.ctx().data_mut(|data| {
        let output = data.get_temp_mut_or_default::<Output>(output_id(source.owner));
        output.rows.extend(drawn.drawn.iter().map(|row| (row.label.clone(), row.rect, row.fold, row.open)));
        output.pointer_owned |= drawn.pointer_owned;
    });
}

/// A presentation's rows dragged, as the panel names their source.
pub(crate) fn content_source(source: crate::ui_kit::browser::Source) -> ContentSource {
    ContentSource { session: source.scope, owner: ContentOwner(source.presentation) }
}

/// End what the panel holds for presentation `owner` (an eye drag, a row drag): it is gone, or
/// its document is. An eye drag it held becomes one undo step.
/// A presentation drawn in a context of its own ([`OwnerState::detached`]) has them ended through
/// that one, whatever `ctx` is.
fn end_panel_gestures(app: &mut SolveApp, ctx: &egui::Context, owner: ContentOwner, session: u64) {
    let source = crate::ui_kit::browser::Source { scope: session, presentation: owner.0 };
    let Some(state) = app.tree.content.owners.get_mut(&owner) else { return };
    let ctx = state.detached.clone().unwrap_or_else(|| ctx.clone());
    let ended = crate::ui_kit::browser::end_gestures(&ctx, &mut state.browser, source);
    if ended.contains(&crate::ui_kit::browser::Event::EyeGesture(crate::ui_kit::browser::Gesture::End)) {
        crate::browser::merge_eye_drag(app, true);
    }
}

pub(crate) fn record_capture(ui: &Ui, response: &egui::Response) {
    if response.drag_started()
        && let Some(source) = ui.ctx().data(|data| data.get_temp::<ContentSource>(active_id()))
    {
        ui.ctx().data_mut(|data| data.insert_temp(row_capture_id(), RowCapture { source, widget: response.id }));
    }
}

pub(crate) fn record_occurrence(ui: &Ui, row: DrawnOccurrence) {
    if !presented(ui) {
        return;
    }
    let Some(source) = ui.ctx().data(|data| data.get_temp::<ContentSource>(active_id())) else { return };
    let owner = source.owner;
    ui.ctx().data_mut(|data| data.get_temp_mut_or_default::<Output>(output_id(owner)).occurrences.push(row));
}

/// An eye drag began or ended in the presentation being drawn ([`crate::ui_kit::browser::Gesture`]).
pub(crate) fn eye_gesture(ui: &Ui, gesture: crate::ui_kit::browser::Gesture) {
    let Some(source) = ui.ctx().data(|data| data.get_temp::<ContentSource>(active_id())) else { return };
    ui.ctx().data_mut(|data| match gesture {
        crate::ui_kit::browser::Gesture::Begin => {
            data.insert_temp(capture_id(), EyeCapture { source });
        }
        crate::ui_kit::browser::Gesture::End => {
            data.remove::<EyeCapture>(capture_id());
        }
    });
}

/// The eye drag under way ends: the presentation it began in.
pub(crate) fn release_eye(ctx: &egui::Context) -> Option<ContentSource> {
    ctx.data_mut(|data| {
        let capture = data.get_temp::<EyeCapture>(capture_id());
        data.remove::<EyeCapture>(capture_id());
        capture
    })
    .map(|capture| capture.source)
}

/// A reveal is acknowledged only after its row is presented in the scroll viewport. An
/// offscreen target requests scrolling again on the next frame until that happens.
pub(crate) fn scroll_acknowledged(ui: &Ui, rect: Rect) -> bool {
    scroll_acknowledged_at(ui, rect, egui::Align::Center)
}

/// [`scroll_acknowledged`] placing `rect` at `align` in the viewport.
pub(crate) fn scroll_acknowledged_at(ui: &Ui, rect: Rect, align: egui::Align) -> bool {
    ui.scroll_to_rect(rect, Some(align));
    presented(ui) && ui.is_rect_visible(rect) && ui.clip_rect().contains(rect.center())
}

pub(crate) fn presented(ui: &Ui) -> bool {
    ui.is_visible() && ui.opacity() > 0.0
}

/// The presentations drawn so far this frame.
pub(crate) fn presented_owners(app: &SolveApp) -> Vec<ContentOwner> {
    app.tree.content.owners.iter().filter(|(_, state)| state.presented).map(|(owner, _)| *owner).collect()
}

/// The menu a row asked for in a presentation drawn after `before` was taken: a panel in its own
/// OS window, which is drawn after the frame's [`finalize`] has opened the other rows' menus
/// (#19364). The next frame's [`begin`] would drop the request, so its window opens it.
pub(crate) fn take_late_menu(app: &mut SolveApp, before: &[ContentOwner]) -> Option<(egui::Pos2, crate::context_menu::Target)> {
    let session = app.session.uid;
    app.tree
        .content
        .owners
        .iter_mut()
        .filter(|(owner, state)| state.presented && !before.contains(owner))
        .find_map(|(_, state)| state.actions.as_mut().filter(|actions| actions.session == Some(session))?.take_menu())
}

/// Finalize content tree hover state, pointer ownership, and drag interactions across panels
/// for the current frame, requesting a repaint if visible hover highlights changed.
pub(crate) fn finalize(app: &mut SolveApp, ctx: &egui::Context) {
    ensure_session(app, ctx);
    if app.tree.content.finalized {
        return;
    }
    app.tree.content.finalized = true;
    let mut capture = ctx.data(|data| data.get_temp::<EyeCapture>(capture_id())).map(|capture| capture.source);
    if capture.is_some_and(|source| !source_present(app, source)) {
        crate::browser::end_eye_drag(app, ctx);
        capture = None;
    }
    // A presentation in a context of its own is drawn between the window's frames, never in one.
    let gone: Vec<ContentOwner> =
        app.tree.content.owners.iter().filter(|(_, state)| !state.presented && state.detached.is_none()).map(|(owner, _)| *owner).collect();
    for owner in gone {
        end_panel_gestures(app, ctx, owner, app.session.uid);
    }
    if let Some(capture) = ctx.data(|data| data.get_temp::<RowCapture>(row_capture_id())) {
        if !source_present(app, capture.source) {
            crate::browser::cancel_content_drag(ctx, capture.source.session);
            if ctx.dragged_id() == Some(capture.widget) {
                ctx.stop_dragging();
            }
            ctx.data_mut(|data| data.remove::<RowCapture>(row_capture_id()));
        } else if !ctx.input(|input| input.pointer.primary_down()) {
            ctx.data_mut(|data| data.remove::<RowCapture>(row_capture_id()));
        }
    }
    // Keep the previous contribution until finalization: floating viewports paint before
    // their overlaid panels. Expire only our contribution, leaving other producers intact.
    let lit_before = (app.viewport.hover_feature, app.viewport.hover_joint, app.viewport.hover_origin.clone());
    let (old_bodies, old_plane) = expire_hover(app);
    // Egui's response hit testing supplies pointer ownership, including occlusion and capture.
    // Stable owner iteration only breaks ties; submission order never decides the winner.
    let winner = app.tree.content.owners.iter().find_map(|(owner, state)| {
        let actions = state.actions.as_ref()?;
        (state.presented
            && actions.session == Some(app.session.uid)
            && capture.is_none_or(|capture| capture.owner == *owner && capture.session == app.session.uid)
            && (state.output.pointer_owned || actions.hovered || actions.hover_plane.is_some() || actions.hover_origin.is_some()))
        .then_some(*owner)
    });
    let mut effect = None;
    for (owner, state) in &mut app.tree.content.owners {
        if !state.presented {
            state.order.clear();
            state.feature_drags.clear();
        }
        let actions = state.actions.take();
        if Some(*owner) == winner {
            effect = actions;
        }
    }
    if let Some(actions) = effect {
        for body in &actions.hover_bodies {
            if !app.viewport.hover_bodies.contains(body) {
                app.viewport.hover_bodies.push(body.clone());
                app.tree.content.last_bodies.push(body.clone());
            }
        }
        if actions.hover_plane.is_some() && actions.hover_plane != app.viewport.hover_plane {
            app.tree.content.plane_underlay = app.viewport.hover_plane.take();
            app.tree.content.last_plane.clone_from(&actions.hover_plane);
            app.viewport.hover_plane.clone_from(&actions.hover_plane);
        }
        if let Some(feature) = actions.hover_feature {
            app.viewport.hover_feature = Some(feature);
            app.tree.content.last_feature = Some(feature);
        }
        if let Some(joint) = actions.hover_joint {
            app.viewport.hover_joint = Some(joint);
            app.tree.content.last_joint = Some(joint);
        }
        if let Some(origin) = &actions.hover_origin {
            app.viewport.hover_origin = Some(origin.clone());
            app.tree.content.last_origin = Some(origin.clone());
        }
        crate::browser::apply_content_actions(app, actions);
    }
    if old_bodies != app.tree.content.last_bodies
        || old_plane != app.tree.content.last_plane
        || lit_before != (app.viewport.hover_feature, app.viewport.hover_joint, app.viewport.hover_origin.clone())
    {
        ctx.request_repaint();
    }
}
