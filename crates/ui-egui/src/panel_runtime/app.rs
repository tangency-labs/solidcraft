use solidcraft_engine::Session;
use solidcraft_engine::panels::*;
use solidcraft_ui_text::Locale;

use super::*;

pub(crate) struct CatalogueLayoutStore<'a>(pub(crate) &'a mut dyn commands::LayoutCatalogue);

/// The refusal of a panel command while a saved layout waits to be restored. It names the one
/// command that ends the wait (#32618).
const RESTORE_PENDING: &str =
    "the saved panel layout could not be restored yet, so panels cannot be changed; run Reset Layout to go back to the default layout";

/// What a refused layout change was about, as the status line names it.
#[derive(Clone, Copy)]
pub(crate) enum PanelSubject<'a> {
    /// A panel the user asked to see or place, by its title. When its place is refused the
    /// panel stays out of reach, so the message also offers Reset Layout (#31020).
    Panel(&'a str),
    /// A panel or layout command, by its label. A place it refuses is an answer to that one
    /// request: the layout is as it was, and resetting it would not help.
    Command(&'a str),
}

/// A refused layout change as the window says it: the panel or command, then what failed, in
/// `language`. The structured error ([`commands::error_text`]) stays what commands answer, for
/// scripts and MCP; only the status line reads this (#31020).
pub(crate) fn panel_error_message(language: Locale, subject: PanelSubject<'_>, reason: &PanelError) -> String {
    let (PanelSubject::Panel(name) | PanelSubject::Command(name)) = subject;
    match (reason.rule, subject) {
        (Rule::Availability, _) if reason.detail == RESTORE_PENDING => {
            tr!(language, "ui.panel_host.restore_pending", subject = name, reset = tr!(language, "cmd.layout.reset"))
        }
        (Rule::Placement, PanelSubject::Panel(_)) => {
            tr!(language, "ui.panel_host.placement_failed", subject = name, reset = tr!(language, "cmd.layout.reset"))
        }
        (rule, _) => tr!(language, "ui.panel_host.refusal", subject = name, reason = language.text(super::rule_key(rule))),
    }
}

/// [`panel_error_message`] for the error text of the command `id`, in this thread's language.
/// `None` when `id` is no command that answers with a layout error, or `text` is not one: the
/// caller then shows the text as any command's error.
pub(crate) fn panel_command_message(id: &str, text: &str) -> Option<String> {
    // The size limit of `commands::structured_error`. Only the commands that answer with a
    // layout error are read as one: another command's output or a user's text never is.
    if text.len() > 4096 || !text.starts_with('{') {
        return None;
    }
    let language = solidcraft_ui_text::locale();
    let subject = match id {
        "view.timeline" | "view.history_layout" => PanelSubject::Panel(tr!(language, "ui.history_title")),
        _ if id == "view.render_dock" || commands::is_command(id) => PanelSubject::Command(language.command(id, crate::command_label(id))),
        _ => return None,
    };
    let reason = serde_json::from_str::<PanelError>(text).ok()?;
    Some(panel_error_message(language, subject, &reason))
}

impl PanelLayoutStore for CatalogueLayoutStore<'_> {
    fn remembered_key(&self, workspace: &WorkspaceId) -> Option<&[u8]> {
        self.0.state().remembered(workspace).map(commands::StoredEnvelope::bytes)
    }

    fn current_envelope(&self, state: &LayoutReply, registry: &PanelRegistry) -> PanelResult<LayoutEnvelope> {
        commands::current_envelope_snapshot(self.0, state, registry)
    }

    fn execute_action(&mut self, action: LayoutAction, sink: &mut dyn ActionSink, registry: &PanelRegistry) -> PanelResult<LayoutReply> {
        commands::execute_layout_action(
            action,
            &mut commands::PanelCommandContext { sink, registry, catalogue: self.0, web: cfg!(target_arch = "wasm32") },
        )
    }
}

pub(crate) struct CatalogueLayoutStoreRef<'a>(pub(crate) &'a dyn commands::LayoutCatalogue);

impl PanelLayoutStore for CatalogueLayoutStoreRef<'_> {
    fn remembered_key(&self, workspace: &WorkspaceId) -> Option<&[u8]> {
        self.0.state().remembered(workspace).map(commands::StoredEnvelope::bytes)
    }

    fn current_envelope(&self, state: &LayoutReply, registry: &PanelRegistry) -> PanelResult<LayoutEnvelope> {
        commands::current_envelope_snapshot(self.0, state, registry)
    }

    fn execute_action(&mut self, _action: LayoutAction, _sink: &mut dyn ActionSink, _registry: &PanelRegistry) -> PanelResult<LayoutReply> {
        Err(error(Rule::Capability, "read-only catalogue layout store"))
    }
}

/// Later content adapters supply their own services. The app integration exposes
/// only an immutable Session during refresh; a layout tick cannot run a document
/// command. Explicit content commands stay on the separate supplied sink.
pub trait AppPanelServices {
    fn refresh_workspace(&mut self, _workspace: &WorkspaceId) -> PanelResult<()> {
        Ok(())
    }
    fn refresh_read_only(&mut self, session: &Session) -> PanelResult<()>;
    #[cfg(not(target_arch = "wasm32"))]
    fn set_presentation_viewport(&mut self, _native: Option<&HostId>) {}
    fn services(&mut self) -> ContentServices<'_>;
}

pub struct AppPanelRuntime {
    pub(super) plugins: super::plugin::PluginState,
    pub(super) production: Option<super::production::ProductionState>,
    pub(super) runtime: PanelRuntime,
    services: Box<dyn AppPanelServices>,
    native: Box<dyn NativeHostAdapter>,
    #[cfg(not(target_arch = "wasm32"))]
    desktop: Option<super::DesktopNativeAdapter>,
    /// The drag's window has its height before its panel measured its content.
    #[cfg(not(target_arch = "wasm32"))]
    drop_fit: bool,
    /// A dropped window that fits its content once its panel has measured it.
    #[cfg(not(target_arch = "wasm32"))]
    fit_window: Option<(InstanceId, std::time::Instant)>,
    host: Option<WorkspacePanelHost>,
    last_tick_frame: Option<u64>,
    /// The `timeline_2d` preference as the last tick saw it: a change asks the bottom History to rise or lower.
    pub(super) timeline_2d_seen: Option<bool>,
    detached_content: crate::semantic_content::Detached,
    last_error: Option<PanelError>,
    sync_error: Option<PanelError>,
    catalogue: Box<dyn commands::LayoutCatalogue>,
    adapters_set: bool,
    pub(super) preferences: Option<super::preferences::PreferenceSession>,
}
impl AppPanelRuntime {
    pub fn new(runtime: PanelRuntime, services: Box<dyn AppPanelServices>) -> PanelResult<Self> {
        runtime.require_live()?;
        if runtime.layout().layout().sections.iter().any(|section| section.location.zone() == Zone::Window) {
            return Err(error(Rule::Lifecycle, "install the app adapter before creating or restoring native placement"));
        }
        Ok(Self {
            plugins: Default::default(),
            production: None,
            runtime,
            services,
            native: Box::<InAppNativeAdapter>::default(),
            #[cfg(not(target_arch = "wasm32"))]
            desktop: None,
            #[cfg(not(target_arch = "wasm32"))]
            drop_fit: false,
            #[cfg(not(target_arch = "wasm32"))]
            fit_window: None,
            host: None,
            last_tick_frame: None,
            timeline_2d_seen: None,
            detached_content: Default::default(),
            last_error: None,
            sync_error: None,
            catalogue: Box::<commands::InMemoryCatalogue>::default(),
            adapters_set: false,
            preferences: None,
        })
    }
    /// Native composition supplies preferences; standalone runtimes keep their explicit direction.
    fn sync_native_direction(&mut self, direction: Direction) -> PanelResult<()> {
        if self.runtime.environment().direction == direction {
            return Ok(());
        }
        let mut environment = self.runtime.environment().clone();
        environment.direction = direction;
        self.with_adapters(|runtime, _native, services| runtime.set_environment(environment, services.local))?;
        if let Some(host) = &mut self.host {
            host.invalidate_geometry();
            host.reconcile_scope(&self.runtime);
        }
        Ok(())
    }

    pub(super) fn set_motion(&mut self, motion: Motion) -> PanelResult<()> {
        let mut environment = self.runtime.environment().clone();
        environment.motion = motion;
        self.with_adapters(|runtime, _native, services| runtime.set_environment(environment, services.local))
    }

    /// The Browser rows of a view window's own panels holding the keyboard in window `viewport`.
    pub(crate) fn pop_out_keyboard(&self, viewport: egui::ViewportId) -> Option<&crate::ui_kit::browser::BrowserState> {
        self.detached_content.keyboard_in(viewport)
    }

    pub(crate) fn set_keyboard_shortcuts(&mut self, shortcuts: Vec<(ContextualPanelAction, egui::KeyboardShortcut)>) {
        if let Some(host) = &mut self.host {
            host.set_keyboard_shortcuts(shortcuts);
        }
    }

    fn contextual_availability(&self, session: &Session, action: ContextualPanelAction) -> PanelResult<()> {
        self.runtime.require_live()?;
        if self.preferences.as_ref().is_some_and(|state| state.pending.is_some())
            || self.runtime.environment().document.as_ref().map(|document| document.0.as_str()) != Some(session.document_id.as_str())
        {
            return Err(error(Rule::Availability, "panel command context is not reconciled"));
        }
        self.host
            .as_ref()
            .ok_or_else(|| error(Rule::Availability, "shared panel host unavailable"))?
            .contextual_action(&self.runtime, action)
            .map(|_| ())
    }

    /// Only the designs `open` (by document id) are still open: the panel content of every other
    /// one is released (#25366).
    pub(crate) fn release_closed_documents(&mut self, open: &[String]) -> PanelResult<()> {
        let open = open.iter().map(|id| DocumentId::new(id.clone())).collect::<PanelResult<std::collections::BTreeSet<_>>>()?;
        self.with_adapters(|runtime, _native, services| runtime.release_closed_documents(&open, services.local))
    }

    pub fn last_error(&self) -> Option<&PanelError> {
        self.sync_error.as_ref().or(self.last_error.as_ref())
    }
    pub fn runtime(&self) -> &PanelRuntime {
        &self.runtime
    }
    pub(super) fn install_preference_catalogue(
        &mut self,
        catalogue: super::preferences::PreferenceCatalogue,
        state: super::preferences::PreferenceSession,
    ) -> PanelResult<()> {
        self.runtime.require_live()?;
        if self.preferences.is_some() || self.adapters_set {
            return Err(error(Rule::Lifecycle, "application panel catalogue is already installed"));
        }
        self.catalogue = Box::new(catalogue);
        self.preferences = Some(state);
        Ok(())
    }
    pub(super) fn preference_record(&self) -> PanelResult<super::preferences::PreferenceRecord> {
        let state = self.preferences.as_ref().ok_or_else(|| error(Rule::Lifecycle, "panel preferences are not enabled"))?;
        if let Some(record) = &state.pending {
            return Ok(record.clone());
        }
        Ok(super::preferences::PreferenceRecord {
            version: 1,
            selected: self.runtime.layout().layout().workspace.clone(),
            catalogue: self.catalogue.state().export()?,
            rejected: state.rejected.clone(),
            legacy: state.legacy.clone(),
            unread: state.unread.clone(),
        })
    }
    pub(super) fn preference_preset_names(&self) -> Vec<String> {
        self.catalogue.state().builtin_presets().chain(self.catalogue.state().user_presets()).map(|(name, _)| name.to_string()).collect()
    }
    pub(super) fn preference_catalogue_state(&self) -> &commands::CatalogueState {
        self.catalogue.state()
    }
    pub(super) fn current_preference_envelope(&self) -> PanelResult<LayoutEnvelope> {
        commands::current_envelope_snapshot(self.catalogue.as_ref(), &self.runtime.layout().inspect(), self.runtime.layout().registry())
    }
    pub(super) fn preference_user_preset_names(&self) -> Vec<String> {
        self.catalogue.state().user_presets().map(|(name, _)| name.to_string()).collect()
    }
    /// First paint restore that keeps what it can. Without native windows, Window
    /// placements fall back to their portable ones; if the selected layout still
    /// cannot be placed it is reset to its default. Other saved layouts are kept.
    fn restore_preference_record_resilient(&mut self, session: &Session, record: super::preferences::PreferenceRecord) -> PanelResult<()> {
        let first = match self.restore_preference_record(session, record.clone()) {
            Ok(()) => return Ok(()),
            Err(reason) => reason,
        };
        let mut reset = self.preferences.as_ref().map(|state| state.reset.clone()).unwrap_or_default();
        let saved = record.value();
        let mut current = record;
        let mut changed = Vec::new();
        let mut originals = Vec::new();
        let mut keep_saved = false;
        if !self.native.capabilities().native_windows
            && let Ok((redocked, names, kept)) = super::preferences::redock_native_record(&current, self.runtime.layout().registry())
            && !names.is_empty()
        {
            let (rejected, mut unread) = (current.rejected.clone(), current.unread.clone());
            if super::preferences::merge_unread(&mut unread, kept.clone()).is_none() {
                keep_saved = true;
            }
            current = redocked;
            current.rejected = rejected;
            current.unread = unread;
            changed = names;
            originals = kept;
        }
        if !changed.is_empty() {
            if self.restore_preference_record(session, current.clone()).is_ok() {
                reset.extend(changed);
                if let Some(state) = &mut self.preferences {
                    state.reset = reset;
                    if keep_saved && state.preserve.is_none() {
                        state.preserve = Some(saved);
                    }
                }
                return Ok(());
            }
            reset.extend(changed);
        }
        // The selected layout still cannot be placed: its default stands in and its
        // saved bytes are kept as an unread entry. The recovery copy is left as it was.
        let selected = current.selected.clone();
        if let Ok(state) = current.catalogue(self.runtime.layout().registry())
            && let Some(stored) = state.remembered(&selected)
        {
            let raw = commands::RawRecord { bytes: stored.bytes().to_vec(), rejected: stored.rejected().map(<[u8]>::to_vec) };
            originals.push(super::preferences::UnreadEntry::from_raw("remembered", &selected.0, &raw));
        }
        if super::preferences::merge_unread(&mut current.unread, originals).is_none() {
            keep_saved = true;
        }
        let prior_rejected = current.rejected.clone();
        if self.reset_pending_preferences(session, current).is_err() {
            return Err(first);
        }
        reset.push(selected.0);
        if let Some(state) = &mut self.preferences {
            state.rejected = prior_rejected;
            state.reset = reset;
            if keep_saved && state.preserve.is_none() {
                state.preserve = Some(saved);
            }
        }
        Ok(())
    }
    pub(super) fn restore_preference_record(&mut self, session: &Session, record: super::preferences::PreferenceRecord) -> PanelResult<()> {
        let next = record.catalogue(self.runtime.layout().registry())?;
        let stored = next.remembered(&record.selected).ok_or_else(|| error(Rule::MissingTarget, "saved selected workspace has no layout"))?;
        let mut envelope = stored.project_envelope(self.runtime.layout().registry(), &record.selected)?;
        restore_quarantine(&mut envelope, self.runtime.layout().registry())?;
        self.restore_preference_catalogue(session, next, envelope)?;
        if let Some(state) = &mut self.preferences {
            state.pending = None;
            state.failed = false;
            state.failed_environment = None;
            state.rejected = record.rejected;
            state.legacy = record.legacy;
            state.unread = record.unread;
        }
        Ok(())
    }
    pub(super) fn restore_profile_layouts(&mut self, session: &Session, profile: super::preferences::ProfileLayouts) -> PanelResult<()> {
        if self.preferences.as_ref().is_some_and(|state| state.pending.is_some()) {
            return Err(error(Rule::Availability, "restore the saved panel layout before applying a profile"));
        }
        let registry = self.runtime.layout().registry();
        let mut next = commands::InMemoryCatalogue::from_snapshot(&self.catalogue.state().export()?, registry)?;
        use commands::LayoutCatalogue as _;
        let current_workspace = self.runtime.layout().layout().workspace.clone();
        let selected = profile.selected.clone().unwrap_or_else(|| current_workspace.clone());
        let descriptors = next.state().summaries();
        let mut incoming = None;
        for (workspace, record) in profile.workspaces {
            if record.layout.instances.iter().any(|instance| registry.get(&instance.kind).is_err()) {
                return Err(error(Rule::Availability, "profile panel kind is not registered; keep the saved profile for retry"));
            }
            let target = if profile.selected.is_none() { current_workspace.clone() } else { workspace };
            let descriptor = descriptors
                .iter()
                .find(|descriptor| descriptor.id == target)
                .ok_or_else(|| error(Rule::MissingTarget, "profile layout workspace is not registered"))?;
            let current = if target == current_workspace {
                commands::current_envelope_snapshot(self.catalogue.as_ref(), &self.runtime.layout().inspect(), registry)?
            } else {
                let stored = next.state().remembered(&target).map(Ok).unwrap_or_else(|| next.state().preset(&descriptor.default_preset))?;
                let raw = decode_retained_record(stored.bytes(), registry)?;
                let mut envelope = stored.project_envelope(registry, &raw.layout.workspace)?;
                envelope.layout.workspace = target.clone();
                envelope
            };
            let mut projected = record.layout;
            projected.workspace = target.clone();
            let envelope = with_live_layout(&current, projected, registry)?;
            let rejected = self.catalogue.state().remembered(&target).and_then(|stored| stored.rejected());
            next.remember(&envelope, rejected, registry)?;
            if target == selected {
                incoming = Some(envelope);
            }
        }
        self.restore_preference_catalogue(
            session,
            next.state().clone(),
            incoming.ok_or_else(|| error(Rule::MissingTarget, "selected profile workspace has no arrangement"))?,
        )
    }
    fn reset_pending_preferences(&mut self, session: &Session, record: super::preferences::PreferenceRecord) -> PanelResult<serde_json::Value> {
        let registry = self.runtime.layout().registry();
        let mut catalogue = commands::InMemoryCatalogue::from_snapshot(&record.catalogue, registry)?;
        use commands::LayoutCatalogue as _;
        let descriptor = catalogue
            .state()
            .summaries()
            .into_iter()
            .find(|item| item.id == record.selected)
            .ok_or_else(|| error(Rule::MissingTarget, "saved workspace has no default"))?;
        let stored = catalogue.state().preset(&descriptor.default_preset)?;
        let raw = decode_retained_record(stored.bytes(), registry)?;
        let mut envelope = stored.project_envelope(registry, &raw.layout.workspace)?;
        envelope.layout.workspace = record.selected.clone();
        catalogue.remember(&envelope, None, registry)?;
        self.restore_preference_catalogue(session, catalogue.state().clone(), envelope)?;
        if let Some(state) = &mut self.preferences {
            // The record that waited is not kept beside the reset layouts (#32618): the next
            // start would read it there, restore it over whatever was saved since, and wait
            // again where it still cannot be placed. Its named layouts and other workspaces are
            // in the catalogue above; only the arrangement the reset replaces is let go.
            state.rejected = record.rejected;
            state.legacy = record.legacy;
            state.unread = record.unread;
            state.pending = None;
            state.failed = false;
            state.failed_environment = None;
        }
        serde_json::to_value(self.runtime.layout().inspect()).map_err(|_| error(Rule::Schema, "cannot encode layout reset reply"))
    }
    pub(super) fn preference_identity_reservations(&self) -> PanelResult<std::collections::BTreeSet<SectionId>> {
        Ok(self.placement_reservations()?.sections)
    }

    pub(super) fn placement_reservations(&self) -> PanelResult<LayoutPreparationContext> {
        let envelope =
            commands::current_envelope_snapshot(self.catalogue.as_ref(), &self.runtime.layout().inspect(), self.runtime.layout().registry())?;
        preparation_context(&envelope)
    }
    pub(super) fn apply_legacy_preferences(
        &mut self,
        session: &Session,
        mut mutations: Vec<Mutation>,
        weights: Vec<(InstanceId, f32)>,
        widths: Vec<(InstanceId, f32)>,
        legacy: super::preferences::LegacyPanelPlacements,
    ) -> PanelResult<()> {
        self.reconcile(session)?;
        self.refresh_metrics()?;
        self.refresh_reservations()?;
        self.with_command_context(|context| {
            let current = context.sink.inspect();
            let source_catalogue = context.catalogue.state().clone();
            let source = commands::current_envelope_snapshot(context.catalogue, &current, context.registry)?;
            let preparation = preparation_context(&source)?;
            let action = LayoutAction::Apply { expected_revision: Some(current.revision), mutations: mutations.clone() };
            let mut projected = context.sink.project_in_context(action, &preparation)?;
            if !widths.is_empty() {
                // Resolve reused/new columns after moves, then let the shared
                // reducer apply their widths and update every member together.
                for (instance, width) in widths {
                    let column =
                        projected.containing(&instance)?.column.clone().ok_or_else(|| error(Rule::Placement, "legacy side column disappeared"))?;
                    mutations.push(Mutation::SetColumnWidth { column, width });
                }
                let action = LayoutAction::Apply { expected_revision: Some(current.revision), mutations };
                projected = context.sink.project_in_context(action, &preparation)?;
            }
            for (instance, weight) in weights {
                let id = projected.containing(&instance)?.id.clone();
                let section = projected
                    .sections
                    .iter_mut()
                    .find(|section| section.id == id)
                    .ok_or_else(|| error(Rule::MissingTarget, "legacy section disappeared"))?;
                section.weight = weight;
            }
            let envelope = with_live_layout(&source, projected, context.registry)?;
            let incoming = preparation_context(&envelope)?;
            let action = LayoutAction::Replace { expected_revision: Some(current.revision), layout: envelope.layout.clone() };
            let mut catalogue = commands::InMemoryCatalogue::from_snapshot(&context.catalogue.state().export()?, context.registry)?;
            let rejected = context.catalogue.state().remembered(&envelope.layout.workspace).and_then(|record| record.rejected());
            catalogue.remember(&envelope, rejected, context.registry)?;
            use commands::LayoutCatalogue as _;
            let prepared = context.catalogue.prepare(catalogue.state().clone())?;
            check_preference_source(context, &source_catalogue, current.revision, &preparation)?;
            context.sink.project_in_context(action.clone(), &incoming)?;
            context.sink.dispatch_in_context(action, &incoming)?;
            context.catalogue.publish(prepared);
            Ok(())
        })?;
        if let Some(state) = &mut self.preferences {
            state.legacy = Some(legacy);
        }
        Ok(())
    }
    fn restore_preference_catalogue(&mut self, session: &Session, next: commands::CatalogueState, envelope: LayoutEnvelope) -> PanelResult<()> {
        if let Some(host) = &mut self.host {
            host.cancel_gesture();
        }
        self.reconcile(session)?;
        self.refresh_metrics()?;
        self.refresh_reservations()?;
        let preparation = preparation_context(&envelope)?;
        self.with_command_context(|context| {
            let current = context.sink.inspect();
            let revision = current.revision;
            let source_catalogue = context.catalogue.state().clone();
            let source = commands::current_envelope_snapshot(context.catalogue, &current, context.registry)?;
            let source_context = preparation_context(&source)?;
            let action = LayoutAction::Replace { expected_revision: Some(revision), layout: envelope.layout };
            // Both catalogue staging and the exact incoming-context host proposal
            // complete before either committed owner changes.
            let prepared = context.catalogue.prepare(next)?;
            check_preference_source(context, &source_catalogue, revision, &source_context)?;
            context.sink.project_in_context(action.clone(), &preparation)?;
            context.sink.dispatch_in_context(action, &preparation)?;
            context.catalogue.publish(prepared);
            Ok(())
        })
    }
    /// Internal capability injection. Production preferences/native realization
    /// remain peer work. Installation is once-only and precedes native hosts.
    pub fn set_command_adapters(&mut self, catalogue: Box<dyn commands::LayoutCatalogue>, native: Box<dyn NativeHostAdapter>) -> PanelResult<()> {
        if self.preferences.is_some() {
            return Err(error(Rule::Lifecycle, "application panel preferences already own the catalogue"));
        }
        self.set_native_adapter(native)?;
        self.catalogue = catalogue;
        self.adapters_set = true;
        Ok(())
    }
    pub fn command(&mut self, session: &Session, id: &str, params: &serde_json::Value) -> PanelResult<serde_json::Value> {
        if !matches!(id, "panel.list" | "layout.get")
            && let Some(host) = &mut self.host
        {
            host.cancel_gesture();
        }
        let command = commands::parse_command(id, params)?;
        if !matches!(id, "panel.list" | "layout.get" | "layout.reset") && self.preferences.as_ref().is_some_and(|state| state.pending.is_some()) {
            return Err(error(Rule::Availability, RESTORE_PENDING));
        }
        self.reconcile(session)?;
        if !matches!(&command, commands::PanelCommand::HeaderAction(_)) {
            self.refresh_metrics()?;
            self.refresh_reservations()?;
        }
        if id == "layout.reset"
            && let Some(record) = self.preferences.as_ref().and_then(|state| state.pending.clone())
        {
            if let commands::PanelCommand::Reset(params) = &command
                && params.expected_revision.is_some_and(|revision| revision != self.runtime.layout().inspect().revision)
            {
                return Err(error(Rule::Revision, "layout changed before reset"));
            }
            return self.reset_pending_preferences(session, record);
        }
        self.with_command_context(|context| commands::execute_command(command, context))
    }
    pub fn command_batch(&mut self, session: &Session, steps: &[serde_json::Value]) -> PanelResult<serde_json::Value> {
        if self.preferences.as_ref().is_some_and(|state| state.pending.is_some()) {
            return Err(error(Rule::Availability, RESTORE_PENDING));
        }
        if let Some(host) = &mut self.host {
            host.cancel_gesture();
        }
        // Unsupported intent mixtures refuse before even context lifecycle or
        // availability publication; supported calls then read current context.
        commands::preflight_batch(steps, &self.runtime.layout().layout().workspace)?;
        self.reconcile(session)?;
        if !matches!(steps, [step] if step.get("command").or_else(|| step.get("id")).and_then(serde_json::Value::as_str) == Some("panel.action")) {
            self.refresh_metrics()?;
            self.refresh_reservations()?;
        }
        self.with_command_context(|context| commands::execute_batch(steps, context))
    }
    /// Commands borrow the same adapter, provider and local overlay ledger as
    /// host gestures. Forward committed focus effects without parsing JSON.
    fn with_command_context<R>(&mut self, execute: impl FnOnce(&mut commands::PanelCommandContext<'_>) -> PanelResult<R>) -> PanelResult<R> {
        let Self { runtime, services, native, catalogue, host, .. } = self;
        let registry = runtime.layout().registry().clone();
        let scope = runtime_scope(runtime);
        let mut services = services.services();
        let mut committed = None;
        let run = |host: Option<&mut WorkspacePanelHost>, services: &mut ContentServices<'_>| {
            let mut live = RuntimeActionSink { runtime: &mut *runtime, native: native.as_mut(), services };
            let mut admitted = AdmittedActionSink { live: &mut live, host, proposal: std::cell::RefCell::new(None) };
            let mut sink = CommandActionSink { live: &mut admitted, committed: &mut committed };
            execute(&mut commands::PanelCommandContext {
                sink: &mut sink,
                registry: &registry,
                catalogue: catalogue.as_mut(),
                web: cfg!(target_arch = "wasm32"),
            })
        };
        let result = if let Some(host) = host.as_mut() {
            host.with_command_services(&scope, &mut services, |host, services| run(Some(host), services))
        } else {
            run(None, &mut services)
        };
        if let Some(host) = host {
            host.reconcile_scope(runtime);
            if let Some(reply) = committed {
                host.note_reply(&reply);
            }
        }
        result
    }
    /// Inspection borrows the exact injected provider. A read-only runtime keeps
    /// callers from bypassing the app's single stored native resource owner.
    pub fn with_services<R>(&mut self, use_services: impl FnOnce(&PanelRuntime, &mut ContentServices<'_>) -> PanelResult<R>) -> PanelResult<R> {
        self.with_adapters(|runtime, _native, services| use_services(runtime, services))
    }
    fn with_adapters<R>(
        &mut self,
        use_services: impl FnOnce(&mut PanelRuntime, &mut dyn NativeHostAdapter, &mut ContentServices<'_>) -> PanelResult<R>,
    ) -> PanelResult<R> {
        let Self { runtime, services, native, host, .. } = self;
        let scope = runtime_scope(runtime);
        let mut services = services.services();
        if let Some(host) = host {
            host.with_local_services(&scope, &mut services, |services| use_services(runtime, native.as_mut(), services))
        } else {
            use_services(runtime, native.as_mut(), &mut services)
        }
    }
    pub fn dispatch(&mut self, session: &Session, action: LayoutAction) -> PanelResult<LayoutReply> {
        if action != LayoutAction::Inspect && self.preferences.as_ref().is_some_and(|state| state.pending.is_some()) {
            return Err(error(Rule::Availability, RESTORE_PENDING));
        }
        if let Some(host) = &mut self.host {
            host.cancel_gesture();
        }
        self.reconcile(session)?;
        if !standalone_header_action(&action) {
            self.refresh_metrics()?;
            self.refresh_reservations()?;
        }
        self.with_command_context(|context| commands::execute_layout_action(action, context))
    }
    /// All host actions use one retained native adapter and the injected provider.
    pub fn dispatch_host(&mut self, session: &Session, action: LayoutAction) -> PanelResult<LayoutReply> {
        self.dispatch(session, action)
    }
    /// Install before native placement exists. Replacing an adapter while it owns
    /// resources would orphan those resources and is rejected atomically.
    pub fn set_native_adapter(&mut self, native: Box<dyn NativeHostAdapter>) -> PanelResult<()> {
        self.runtime.require_live()?;
        if self.adapters_set {
            return Err(error(Rule::Lifecycle, "application panel adapters are already installed"));
        }
        if self.runtime.layout().layout().sections.iter().any(|section| section.location.zone() == Zone::Window) {
            return Err(error(Rule::Lifecycle, "redock native hosts before replacing their adapter"));
        }
        let capabilities = native.capabilities();
        if capabilities.max_native_hosts > MAX_SECTIONS || !capabilities.native_windows && capabilities.max_native_hosts != 0 {
            return Err(error(Rule::Capability, "invalid native adapter capacity"));
        }
        self.native = native;
        Ok(())
    }
    /// `title_bar`: what the panel windows show from the first one on, so the first paint of
    /// the windows does not open anew a window that exists by then.
    #[cfg(not(target_arch = "wasm32"))]
    fn enable_desktop_windows(&mut self, ctx: &egui::Context, title_bar: Option<crate::window_chrome::TitleBar>) -> PanelResult<()> {
        if self.production.is_some() && self.desktop.is_none() && !ctx.embed_viewports() {
            let desktop = super::DesktopNativeAdapter::default();
            desktop.set_title_bar(title_bar);
            self.set_native_adapter(Box::new(desktop.clone()))?;
            self.desktop = Some(desktop);
        }
        Ok(())
    }
    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(super) fn desktop_adapter(&self) -> Option<super::DesktopNativeAdapter> {
        self.desktop.clone()
    }

    /// `drawn`: the windows that drew the open menu (#19364).
    #[cfg(not(target_arch = "wasm32"))]
    fn show_desktop_windows(
        &mut self,
        app: &mut crate::SolveApp,
        ctx: &egui::Context,
        enabled: bool,
        drawn: &mut Vec<egui::ViewportId>,
    ) -> PanelResult<()> {
        use super::NativeWindowAction as WindowAction;

        let (Some(desktop), Some(state)) = (self.desktop.clone(), self.production.clone()) else { return Ok(()) };
        desktop.set_title_bar(app_window_title_bar(app));
        // A card of the bottom strip keeps its shape in its window, with either title bar.
        if let Some(host) = self.host.as_mut() {
            host.set_window_keeps_card(true);
        }
        self.show_drop_window(ctx, &desktop);
        if !self.runtime.layout().layout().sections.iter().any(|section| section.location.zone() == Zone::Window) {
            return Ok(());
        }
        self.reconcile(&app.session)?;
        let card = card_window(&desktop, self.host.as_ref().and_then(|host| host.frame()));
        let measure = self.host.as_ref().and_then(|host| host.frame()).and_then(|frame| frame.layout.geometry_policy.measure.clone());
        let windows: Vec<_> = self
            .runtime
            .layout()
            .layout()
            .sections
            .iter()
            .filter_map(|section| {
                let SectionLocation::Window { host, .. } = &section.location else { return None };
                Some((host.clone(), section.clone()))
            })
            .collect();
        let mut failure = None;
        for (host, section) in windows {
            let drawn = &mut *drawn;
            let paint = (|| -> PanelResult<()> {
                let layout = self.runtime.layout();
                let available = section.tabs.iter().map(|id| (id.clone(), layout.availability(id))).collect();
                let active = (!app.home.open).then(|| presented_tab(&section, &available)).flatten();
                let Some(active) = active else {
                    desktop.suspend(&host);
                    self.mount_native(&app.session, &host, &ResolvedLayout::default(), &mut EmptyPanelHost)?;
                    return Ok(());
                };
                let (min, max) = tab_bounds(layout.layout(), layout.registry(), &section)?;
                if !desktop.owns(&host, &section.id) {
                    return Err(error(Rule::Lifecycle, "native window lost its layout registration"));
                }
                let title = self.runtime.instance_presentation(active)?.title;
                let preferred = window_size(section.size, (min, max));
                // A card popped out of the bottom strip (higher than a strip of one row: History
                // at its 2D height) opens in its docked shape, as wide as the app's dock area, with
                // the window's chrome in place of its header: it lays out as it did docked.
                let preferred = match &section.location {
                    SectionLocation::Window { return_to, .. } if return_to.zone == Zone::Bottom && !return_to.collapsed => {
                        let frame = self.host.as_ref().and_then(|host| host.frame());
                        let metrics = card.map(|card| card.metrics).or_else(|| frame.map(|frame| frame.layout.metrics)).unwrap_or_default();
                        if return_to.size.height > metrics.inline_max_height {
                            let actions = layout
                                .layout()
                                .instance(active)
                                .ok()
                                .and_then(|panel| layout.registry().get(&panel.kind).ok())
                                .is_some_and(|spec| !spec.header_actions.is_empty());
                            let chrome = super::native_drop_chrome(ctx, card, actions, false);
                            let docked = Size { width: frame.map_or(preferred.width, |frame| frame.layout.capacity.size.width), ..return_to.size };
                            let shape = card_window_size(docked, metrics.header_height, chrome);
                            Size { width: shape.width.clamp(min.width, max.width), height: shape.height.clamp(min.height, max.height) }
                        } else {
                            preferred
                        }
                    }
                    _ => preferred,
                };
                // In the app's own look, the window opens wide enough for its title bar to
                // hold the panel's actions.
                let preferred = card
                    .and_then(|card| super::native_width_for_actions(ctx, &self.runtime, self.host.as_ref(), card, active))
                    .map_or(preferred, |width| Size { width: preferred.width.max(width.min(max.width)), ..preferred });
                let Some(builder) = desktop.builder(ctx, &host, active, title, preferred, (min, max)) else { return Ok(()) };
                let Some(viewport) = desktop.viewport_id(&host) else { return Ok(()) };
                let action = match desktop.ready(ctx, &host, &builder) {
                    Ok(false) => return Ok(()),
                    Err(reason) => {
                        self.recover_unopened_window(&app.session, host, &section)?;
                        app.set_status(solidcraft_ui_text::tr_by_id(super::rule_key(reason.rule)).to_owned(), true);
                        return Err(reason);
                    }
                    Ok(true) => {
                        self.services.set_presentation_viewport(Some(&host));
                        let mut services = self.services.services();
                        let mut content = super::production::ProductionFrame { app, state: state.clone() };
                        let result = ctx.show_viewport_immediate(viewport, builder, |ui, class| {
                            if class == egui::ViewportClass::EmbeddedWindow {
                                return Err(error(Rule::Capability, "desktop viewport became unavailable"));
                            }
                            desktop.observe(ui.ctx(), &host, active);
                            let _blur = content.app.blur.begin(ui.ctx());
                            let before = crate::semantic_content::presented_owners(content.app);
                            // The app's host has what the panel's docked header has: its menu,
                            // its own content in the title's place and its hidden actions.
                            let root = self.host.as_ref();
                            let painted = solidcraft_ui_registry::isolated(|| {
                                let action = super::paint_native_window(
                                    &mut self.runtime,
                                    &mut services,
                                    &mut content,
                                    &host,
                                    &section,
                                    ui,
                                    enabled,
                                    root,
                                    card,
                                )?;
                                if enabled
                                    && !matches!(action, Some(WindowAction::Redock))
                                    && ui.input(|input| input.viewport().visible() != Some(false))
                                {
                                    // Draw outside the panel body so its modal also works for a collapsed card.
                                    content.finish_native_window(active, action.as_ref(), ui.ctx());
                                }
                                Ok(action)
                            });
                            // A window dropped before its panel measured its content fits
                            // it once measured, as the app's side cards do.
                            if self.fit_window.as_ref().is_some_and(|(fit, _)| fit == active) {
                                let actions = self
                                    .runtime
                                    .layout()
                                    .layout()
                                    .instance(active)
                                    .ok()
                                    .and_then(|panel| self.runtime.layout().registry().get(&panel.kind).ok())
                                    .is_some_and(|spec| !spec.header_actions.is_empty());
                                let inner = ui.input(|input| input.viewport().inner_rect);
                                let needed = inner.and_then(|inner| {
                                    // In the app's own look, a title bar with room for the panel's
                                    // actions holds them: they take no row then.
                                    let actions = card.map_or(actions, |card| {
                                        let place = super::native_action_place(ui.ctx(), &self.runtime, root, card, active, inner.width());
                                        place == super::NativeActionPlace::Row
                                    });
                                    let chrome = super::native_window_chrome(ui.ctx(), card, actions);
                                    Some((inner, content_height(measure.as_deref(), active, inner.width(), chrome)?))
                                });
                                if let Some((inner, needed)) = needed {
                                    let fitted = portrait(Size { width: inner.width(), height: needed }).height;
                                    if fitted + 0.5 < inner.height() {
                                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(inner.width(), fitted)));
                                    }
                                    self.fit_window = None;
                                } else if self.fit_window.as_ref().is_some_and(|(_, since)| since.elapsed() > UNMEASURED_FIT_WAIT) {
                                    // Its panel has nothing to measure (an empty History): the
                                    // window does not keep the dock's height it started at.
                                    if let Some(inner) = inner {
                                        let least = unmeasured_window_height(inner.width(), (min, max));
                                        if least + 0.5 < inner.height() {
                                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(inner.width(), least)));
                                        }
                                    }
                                    self.fit_window = None;
                                } else {
                                    ui.ctx().request_repaint();
                                }
                            }
                            // This window is drawn after the frame's rows opened their menus: it
                            // opens and draws its own rows' menu (#19364).
                            if let Some((at, target)) = crate::semantic_content::take_late_menu(content.app, &before) {
                                crate::context_menu::open_in_window(content.app, ui.ctx().viewport_id(), at, target);
                            }
                            if crate::context_menu::show_in_window(content.app, ui.ctx()) {
                                drawn.push(ui.ctx().viewport_id());
                            }
                            painted
                        });
                        self.services.set_presentation_viewport(None);
                        result?
                    }
                };
                let Some(action) = action else { return Ok(()) };
                let close = matches!(action, WindowAction::Redock);
                let mutation = match action {
                    WindowAction::Activate(instance) => Mutation::Activate { instance },
                    WindowAction::Expand(section) => Mutation::Collapse { section, collapsed: false },
                    WindowAction::Content(instance, action) => Mutation::HeaderAction { instance, action },
                    WindowAction::Redock => Mutation::NativeClose { host },
                    WindowAction::Layout(action) => {
                        self.dispatch(&app.session, action)?;
                        ctx.request_repaint_of(egui::ViewportId::ROOT);
                        return Ok(());
                    }
                    WindowAction::Drag(event) => {
                        // The app's host shows the drop place and commits the drop.
                        if let Some(root) = self.host.as_mut() {
                            root.queue_window_drag(event);
                        }
                        ctx.request_repaint_of(egui::ViewportId::ROOT);
                        return Ok(());
                    }
                };
                if let Err(reason) = self.dispatch(&app.session, LayoutAction::Apply { expected_revision: None, mutations: vec![mutation] }) {
                    if close {
                        ctx.send_viewport_cmd_to(viewport, egui::ViewportCommand::CancelClose);
                    }
                    return Err(reason);
                }
                ctx.request_repaint();
                Ok(())
            })();
            if let Err(reason) = paint {
                failure.get_or_insert(reason);
            }
        }
        failure.map_or(Ok(()), Err)
    }

    /// While a drag would pop a panel out, show the window it would open in, at
    /// that screen place, with the panel's own paint: release opens it only where
    /// this showed it. The panel's window then keeps that same window.
    #[cfg(not(target_arch = "wasm32"))]
    fn show_drop_window(&mut self, ctx: &egui::Context, desktop: &super::DesktopNativeAdapter) {
        let Some(host) = self.host.as_mut() else { return };
        if let Some((instance, outer)) = host.take_window_landing() {
            desktop.place(ctx, &instance, super::egui_rect(outer));
            self.fit_window = self.drop_fit.then(|| (instance.clone(), std::time::Instant::now()));
            let opened = self.runtime.layout().layout().containing(&instance).ok().and_then(|section| match &section.location {
                SectionLocation::Window { host, .. } => Some(host.clone()),
                _ => None,
            });
            if let Some(viewport) = opened.and_then(|opened| desktop.adopt(&opened, &instance)) {
                ctx.send_viewport_cmd_to(viewport, egui::ViewportCommand::Focus);
            }
        }
        let card = card_window(desktop, host.frame());
        let Some((instance, corner)) = host.window_landing_preview() else {
            desktop.end_drop();
            return;
        };
        // From the bottom strip, the panel is painted as the side card docking it
        // at a side would make; its window takes that card's shape.
        let action_row = |card: &super::HostSection| card.action_bar.map_or(0.0, |row| row.size.height);
        let side = host
            .leaving_side_card()
            .filter(|card| card.instance == instance)
            .map(|card| (card.outer.size, card.header.size.height, action_row(card)));
        let in_app = host.frame().and_then(|frame| {
            let card = frame.layout.sections.iter().find(|card| card.instance == instance)?;
            let measure = frame.layout.geometry_policy.measure.clone();
            Some((card.zone, card.outer.size, card.header.size.height, action_row(card), frame.layout.capacity.size.height, measure))
        });
        // A card of the bottom strip that has a body under its header (History at its 2D height)
        // keeps its shape in its window, with either title bar, so it lays out there as it
        // does docked. A strip of one row has no body: it becomes a side card, as below.
        let keeps_shape = host.frame().is_some_and(|frame| {
            let mut cards = frame.layout.sections.iter().filter(|section| section.instance == instance);
            cards.any(|section| section.zone == Zone::Bottom && !section.collapsed && !section.inline)
        });
        let mut bootstrap = false;
        let mut chrome = 0.0;
        // In the app's own look, the window's title bar holds the panel's actions
        // where they fit, as the panel's window will after release.
        use super::NativeActionPlace as ActionPlace;
        let shown = super::native_window_actions(&self.runtime, &instance, Some(&*host)).unwrap_or_default();
        let place = |width: f32| card.map(|card| super::native_action_place(ctx, &self.runtime, Some(&*host), card, &instance, width));
        let layout = self.runtime.layout();
        let landing = layout.layout().containing(&instance).ok().zip(layout.layout().instance(&instance).ok()).and_then(|(section, panel)| {
            let spec = layout.registry().get(&panel.kind).ok()?;
            let bounds = spec.size_bounds(Zone::Window);
            let actions = !spec.header_actions.is_empty();
            chrome = super::native_drop_chrome(ctx, card, actions, side.is_some());
            let size = match in_app {
                None => window_size(section.size, bounds),
                Some((zone, size, header, row, column, measure)) => {
                    let width = spec.default_size.width;
                    // From the bottom strip, the window is as long as the panel's measured
                    // content needs; unmeasured, it starts at the dock's height and fits
                    // once measured, as a side card does.
                    let fitted = (zone == Zone::Bottom && !keeps_shape)
                        .then(|| {
                            let actions = place(width).map_or(actions, |place| place == ActionPlace::Row);
                            content_height(measure.as_deref(), &instance, width, super::native_window_chrome(ctx, card, actions))
                        })
                        .flatten();
                    bootstrap = zone == Zone::Bottom && !keeps_shape && fitted.is_none();
                    // With the actions in the window's title bar, the card's row of them
                    // goes with its header: the body keeps its size.
                    let above =
                        |size: Size, header: f32, row: f32| if place(size.width) == Some(ActionPlace::TitleBar) { header + row } else { header };
                    match (side, keeps_shape) {
                        (_, true) => {
                            // In the app's own look, at least as wide as its title bar needs
                            // to hold the actions, as the panel's window opens.
                            let needed = card.and_then(|look| super::native_width_for_actions(ctx, &self.runtime, Some(&*host), look, &instance));
                            let size = Size { width: needed.map_or(size.width, |needed| size.width.max(needed)), ..size };
                            card_window_size(size, above(size, header, row), chrome)
                        }
                        (Some((size, header, row)), false) => {
                            let size = drop_window_size(Zone::Left, size, above(size, header, row), chrome, width, column);
                            if zone == Zone::Bottom { portrait(size) } else { size }
                        }
                        (None, false) => {
                            let column = fitted.map_or(column, |needed| needed.min(column));
                            let size = drop_window_size(zone, size, above(size, header, row), chrome, width, column);
                            if zone == Zone::Bottom { portrait(size) } else { size }
                        }
                    }
                }
            };
            desktop.landing(ctx, &instance, egui::pos2(corner.x, corner.y), size, bounds)
        });
        self.drop_fit = bootstrap;
        let Some(outer) = landing else { return };
        let title = self.runtime.instance_presentation(&instance).map(|presentation| presentation.title).unwrap_or_default();
        let rtl = self.runtime.environment().direction == Direction::Rtl;
        let (viewport, builder) = desktop.drop_window(ctx, &instance, title.clone(), outer);
        // Drawing needs the OS window: until it exists, nothing is shown.
        if !desktop.drop_ready(ctx, &builder).unwrap_or(false) {
            return;
        }
        // The panel's own content in the title's place: its window's bar keeps that place.
        let title_content = host.header_content(&instance);
        let shown = ctx.show_viewport_immediate(viewport, builder, |ui, class| {
            super::paint_native_drop(ui, host.window_card(), chrome, card, &instance, &title, rtl, title_content, &shown);
            class != egui::ViewportClass::EmbeddedWindow && ui.input(|input| input.viewport().native_pixels_per_point.is_some())
        });
        // The OS reports the window where it was before this frame's move, so
        // release keeps the rectangle requested for it: where it is now shown.
        if shown {
            host.confirm_window_shown(corner, super::logical_rect(outer));
        } else {
            ctx.request_repaint();
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn recover_unopened_window(&mut self, session: &Session, host: HostId, section: &Section) -> PanelResult<()> {
        let close = LayoutAction::Apply { expected_revision: None, mutations: vec![Mutation::NativeClose { host }] };
        match self.dispatch(session, close.clone()) {
            Ok(_) => return Ok(()),
            // A failed OS window must not strand an open panel. Recovery may use
            // the shared host's bounded overflow extent when the dock fills meanwhile.
            Err(reason) if reason.rule == Rule::NoSpace => {
                self.with_adapters(|runtime, native, services| runtime.dispatch(close, native, services))?;
                return Ok(());
            }
            Err(_) => {}
        }
        // The former tab group may have filled or become incompatible during
        // creation. Restore the whole cohort as one floating section.
        let layout = self.runtime.layout().layout();
        let id = next_section_id_with_reservations(layout, &self.preference_identity_reservations()?)?;
        let mut mutations = Vec::new();
        for (index, instance) in section.tabs.iter().enumerate() {
            let destination = if index == 0 {
                Destination::NewSection {
                    section: id.clone(),
                    index: layout.sections.len(),
                    location: SectionLocation::Floating { origin: Point { x: 0.0, y: 0.0 } },
                    size: section.size,
                }
            } else {
                Destination::JoinTab { section: id.clone(), index }
            };
            mutations.push(Mutation::Move { instance: instance.clone(), destination });
        }
        mutations.push(Mutation::Activate { instance: section.active.clone() });
        if section.collapsed {
            mutations.push(Mutation::Collapse { section: id, collapsed: true });
        }
        self.with_adapters(|runtime, native, services| {
            runtime.dispatch(LayoutAction::Apply { expected_revision: None, mutations }, native, services)
        })?;
        Ok(())
    }

    pub fn native_capabilities(&self) -> HostCapabilities {
        self.native.capabilities()
    }
    pub fn host(&self) -> Option<&WorkspacePanelHost> {
        self.host.as_ref()
    }
    #[cfg(test)]
    pub(crate) fn host_mut(&mut self) -> Option<&mut WorkspacePanelHost> {
        self.host.as_mut()
    }
    pub fn enable_host(&mut self, options: HostOptions) -> PanelResult<()> {
        self.runtime.require_live()?;
        if self.host.is_some() {
            return Err(error(Rule::Lifecycle, "universal panel host already enabled"));
        }
        if !self.native.capabilities().native_windows
            && self.runtime.layout().layout().sections.iter().any(|section| section.location.zone() == Zone::Window)
        {
            return Err(error(Rule::Capability, "redock existing native placements through their adapter before enabling the in-app host"));
        }
        self.host = Some(WorkspacePanelHost::new(options)?);
        Ok(())
    }
    pub fn set_requested_opacity(&mut self, opacity: Option<f32>) -> PanelResult<()> {
        self.host.as_mut().ok_or_else(|| error(Rule::Lifecycle, "universal panel host disabled"))?.set_requested_opacity(opacity)
    }
    pub fn disable_host(&mut self) -> PanelResult<()> {
        if self.host.is_some() {
            self.with_adapters(|runtime, _native, services| runtime.mount_in_app(&ResolvedLayout::default(), &mut EmptyPanelHost, services))?;
        }
        self.host = None;
        Ok(())
    }
    /// Hiding the application workspace is an input/presentation transition,
    /// independent of layout revision. Retained owners keep their live services.
    fn hide_in_app(&mut self) -> PanelResult<()> {
        if let Some(host) = &mut self.host {
            host.invalidate_context();
        }
        self.with_adapters(|runtime, _native, services| runtime.mount_in_app(&ResolvedLayout::default(), &mut EmptyPanelHost, services))
    }
    pub fn prepare_host(&mut self, session: &Session, capacity: LogicalRect) -> PanelResult<()> {
        self.prepare_host_in_domain(session, capacity, capacity, &[])
    }

    pub fn prepare_host_in_domain(
        &mut self,
        session: &Session,
        render_domain: LogicalRect,
        capacity: LogicalRect,
        chrome: &[LogicalRect],
    ) -> PanelResult<()> {
        self.reconcile(session)?;
        self.refresh_metrics()?;
        if let Some(host) = &mut self.host {
            host.capture_reservations(&self.runtime, &CatalogueLayoutStoreRef(self.catalogue.as_ref()))?;
            host.note_native_capabilities(self.native.capabilities());
        }
        let result = self.host.as_mut().ok_or_else(|| error(Rule::Lifecycle, "universal panel host disabled"))?.prepare_in_domain(
            &self.runtime,
            render_domain,
            capacity,
            chrome,
        );
        let environment = if result.is_ok() && self.preferences.as_ref().is_some_and(|state| state.pending.is_some()) {
            let reference =
                self.host.as_ref().ok_or_else(|| error(Rule::Lifecycle, "universal panel host disabled"))?.command_reference(&self.runtime)?;
            Some((
                reference.render_domain,
                reference.allocation_environment,
                reference.geometry_policy.content_revision,
                self.runtime.environment().clone(),
                reference.chrome_obstacles,
                self.native.capabilities(),
            ))
        } else {
            None
        };
        if let Some(state) = &mut self.preferences
            && state.failed
            && state.failed_environment != environment
        {
            state.failed = false;
        }
        if result.is_ok()
            && let Some(record) = self.preferences.as_ref().filter(|state| !state.failed).and_then(|state| state.pending.clone())
        {
            match self.restore_preference_record_resilient(session, record) {
                Ok(()) => {
                    self.refresh_metrics()?;
                    self.refresh_reservations()?;
                    self.host.as_mut().ok_or_else(|| error(Rule::Lifecycle, "universal panel host disabled"))?.prepare_in_domain(
                        &self.runtime,
                        render_domain,
                        capacity,
                        chrome,
                    )?;
                }
                Err(reason) => {
                    if reason.rule != Rule::NoSpace {
                        log::warn!("saved panel layouts could not be placed ({:?}: {}); they are kept as they were", reason.rule, reason.detail);
                    }
                    if let Some(state) = &mut self.preferences {
                        state.failed = true;
                        state.failed_environment = environment;
                    }
                    self.last_error = Some(reason);
                }
            }
        }
        if result.is_err() {
            self.with_adapters(|runtime, _native, services| runtime.mount_in_app(&ResolvedLayout::default(), &mut EmptyPanelHost, services))?;
        }
        result
    }
    pub fn show_host(&mut self, session: &Session, ui: &mut egui::Ui) -> PanelResult<()> {
        self.show_host_impl(session, ui, false)
    }
    pub fn show_host_deferred(&mut self, session: &Session, ui: &mut egui::Ui) -> PanelResult<()> {
        self.show_host_impl(session, ui, true)
    }
    fn show_production_host(&mut self, app: &mut crate::SolveApp, ui: &mut egui::Ui) -> PanelResult<()> {
        self.prepare_host_paint(&app.session, ui)?;
        app.panel_content_frame = self.host.as_ref().and_then(WorkspacePanelHost::frame).cloned();
        if let Some(frame) = &app.panel_content_frame {
            for section in &frame.layout.sections {
                let rect = super::egui_rect(section.outer);
                match section.instance.0.as_str() {
                    "browser" | "render-browser" => {
                        app.shell.browser = Some(rect);
                        crate::scenario::publish_rect("browser:card", rect);
                    }
                    "history" | "timeline-2d" => {
                        app.shell.history = Some(rect);
                        crate::scenario::publish_rect("history:card", rect);
                        crate::scenario::publish_rect(if section.zone == Zone::Bottom { "history:strip" } else { "history:vertical" }, rect);
                    }
                    crate::sketch_palette::INSTANCE_ID => {
                        app.viewport.palette_rect = Some(rect);
                        crate::scenario::publish_rect("sketch_palette:outer", rect);
                    }
                    _ => {}
                }
            }
        }
        let mut services = self.services.services();
        let host = self.host.as_mut().ok_or_else(|| error(Rule::Lifecycle, "universal panel host disabled"))?;
        let pending = self.preferences.as_ref().is_some_and(|state| state.pending.is_some());
        if pending {
            host.cancel_gesture();
        }
        let state = self.production.clone().ok_or_else(|| error(Rule::Lifecycle, "production content binding unavailable"))?;
        let mut content = super::production::ProductionFrame { app, state };
        let result = ui
            .add_enabled_ui(!pending, |ui| host.show_deferred_with_content(ui, &mut self.runtime, self.native.as_mut(), &mut services, &mut content))
            .inner;
        if pending {
            host.cancel_gesture();
        }
        result
    }
    fn show_host_impl(&mut self, session: &Session, ui: &mut egui::Ui, deferred: bool) -> PanelResult<()> {
        self.prepare_host_paint(session, ui)?;
        let mut services = self.services.services();
        let host = self.host.as_mut().ok_or_else(|| error(Rule::Lifecycle, "universal panel host disabled"))?;
        if self.preferences.as_ref().is_some_and(|state| state.pending.is_some()) {
            host.cancel_gesture();
            // A fallback frame is observable while recovery is pending, but no
            // body/header gesture may commit into an unpublished catalogue.
            let result = ui.add_enabled_ui(false, |ui| host.show_deferred(ui, &mut self.runtime, self.native.as_mut(), &mut services)).inner;
            host.cancel_gesture();
            return result;
        }
        if deferred {
            host.show_deferred(ui, &mut self.runtime, self.native.as_mut(), &mut services)
        } else {
            host.show(ui, &mut self.runtime, self.native.as_mut(), &mut services, &mut CatalogueLayoutStore(self.catalogue.as_mut()))
        }
    }
    fn prepare_host_paint(&mut self, session: &Session, ui: &egui::Ui) -> PanelResult<()> {
        let geometry = self.host.as_ref().and_then(WorkspacePanelHost::prepared_geometry);
        self.reconcile(session)?;
        self.refresh_metrics()?;
        if let Some(host) = &mut self.host
            && host.frame().is_none()
            && let Some((domain, capacity, chrome)) = geometry
        {
            host.prepare_in_domain(&self.runtime, domain, capacity, &chrome)?;
            ui.ctx().request_repaint();
        }
        Ok(())
    }
    /// Finish after every window/modal has registered its current layer. Refresh
    /// current Session again before dispatch, without a background update.
    pub fn finish_host(&mut self, session: &Session, ui: &mut egui::Ui) -> PanelResult<()> {
        if self.preferences.as_ref().is_some_and(|state| state.pending.is_some()) {
            if let Some(host) = &mut self.host {
                host.cancel_gesture();
            }
            return Ok(());
        }
        if !self.host.as_ref().is_some_and(WorkspacePanelHost::has_pending) {
            return Ok(());
        }
        self.reconcile(session)?;
        self.refresh_metrics()?;
        let mut services = self.services.services();
        if let Some(host) = &mut self.host {
            let mut finish =
                || host.finish(ui, &mut self.runtime, self.native.as_mut(), &mut services, &mut CatalogueLayoutStore(self.catalogue.as_mut()));
            if let Some(state) = &self.production { state.with_widget_actions(finish) } else { finish() }
        } else {
            Ok(())
        }
    }
    /// Complete root/in-app cohort only. Native peers always use mount_native,
    /// even while the shared root renderer is disabled.
    pub fn mount(&mut self, session: &Session, resolved: &ResolvedLayout, host: &mut dyn PanelHost) -> PanelResult<()> {
        self.reconcile(session)?;
        if self.host.is_some() {
            return Err(error(Rule::Lifecycle, "universal host owns the complete in-app presentation frame"));
        }
        self.with_adapters(|runtime, _native, services| runtime.mount_in_app(resolved, host, services))
    }
    pub fn mount_native(&mut self, session: &Session, native_host: &HostId, resolved: &ResolvedLayout, host: &mut dyn PanelHost) -> PanelResult<()> {
        self.reconcile(session)?;
        self.with_adapters(|runtime, _native, services| runtime.mount_native(native_host, resolved, host, services))
    }
    pub fn content_action(&mut self, session: &Session, instance: &InstanceId, action: &ControlId) -> PanelResult<()> {
        self.reconcile(session)?;
        self.with_adapters(|runtime, _native, services| runtime.content_action(instance, action, services))
    }
    fn refresh_reservations(&mut self) -> PanelResult<()> {
        if let Some(host) = &mut self.host {
            host.capture_reservations(&self.runtime, &CatalogueLayoutStoreRef(self.catalogue.as_ref()))?;
        }
        Ok(())
    }
    fn refresh_metrics(&mut self) -> PanelResult<()> {
        if let Some(host) = &mut self.host {
            let services = self.services.services();
            if let Err(reason) = host.capture_metrics(&self.runtime, services.models) {
                host.invalidate_context();
                self.runtime.suspend_presentations(services.local);
                return Err(reason);
            }
        }
        Ok(())
    }
    /// Current Session is refreshed at every presentation/action boundary, even
    /// after this egui frame's one background tick. No controller update runs.
    pub fn reconcile(&mut self, session: &Session) -> PanelResult<()> {
        let before = self.runtime.environment().clone();
        let revision = self.runtime.layout().inspect().revision;
        let result = (|| {
            self.services.refresh_workspace(&self.runtime.layout().layout().workspace)?;
            self.services.refresh_read_only(session)?;
            let mut environment = self.runtime.environment().clone();
            environment.document = Some(DocumentId::new(session.document_id.clone())?);
            self.with_adapters(|runtime, _native, services| runtime.reconcile_context(environment, services))
        })();
        match &result {
            Ok(()) => {
                if self.runtime.update_errors().is_empty() && !self.preferences.as_ref().is_some_and(|state| state.failed) {
                    self.last_error = None;
                }
                if (self.runtime.environment() != &before || self.runtime.layout().inspect().revision != revision)
                    && let Some(host) = &mut self.host
                {
                    // Presentation metadata can revise an unrelated panel.
                    // Scope and focused-owner checks decide input ownership.
                    host.invalidate_geometry();
                    host.reconcile_scope(&self.runtime);
                }
            }
            Err(reason) => {
                self.last_error = Some(reason.clone());
                if let Some(host) = &mut self.host {
                    host.invalidate_context();
                }
                let services = self.services.services();
                self.runtime.suspend_presentations(services.local);
            }
        }
        result
    }
    pub fn tick(&mut self, session: &Session) -> PanelResult<()> {
        let refreshed =
            self.services.refresh_workspace(&self.runtime.layout().layout().workspace).and_then(|()| self.services.refresh_read_only(session));
        let result = match refreshed {
            Ok(()) => (|| {
                let mut environment = self.runtime.environment().clone();
                environment.document = Some(DocumentId::new(session.document_id.clone())?);
                self.with_adapters(|runtime, _native, services| {
                    runtime.set_environment(environment, services.local)?;
                    runtime.update(services)
                })
            })(),
            Err(reason) => {
                // The provider still represents the previous context. Never
                // admit the incoming Session owner against those stale models.
                if let Some(host) = &mut self.host {
                    host.invalidate_context();
                }
                // Retained background owners still receive this tick's one
                // service attempt. Bounded failures remain in update_errors;
                // the caller receives the original refresh failure.
                let _update = self.with_adapters(|runtime, _native, services| runtime.update(services));
                let services = self.services.services();
                self.runtime.suspend_presentations(services.local);
                Err(reason)
            }
        };
        // A successful service tick does not resolve a failed preference restore.
        if result.is_err() || !self.preferences.as_ref().is_some_and(|state| state.failed) {
            self.last_error = result.as_ref().err().cloned();
        }
        result
    }
    /// Explicit teardown preflights all owners before any controller is destroyed.
    pub fn shutdown(&mut self) -> PanelResult<()> {
        self.with_adapters(|runtime, native, services| runtime.shutdown_with_native(native, services.local))
    }
}

/// Observe typed replies from the authoritative command sink, including repeated
/// Focus requests whose persistent focused instance has not changed.
struct CommandActionSink<'a> {
    live: &'a mut dyn ActionSink,
    committed: &'a mut Option<LayoutReply>,
}

/// The app has a real captured placement environment. Structural commands may
/// not bypass its allocator merely because they arrived over a control channel.
pub(super) struct AdmittedActionSink<'a, 'runtime, 'services> {
    pub(super) live: &'a mut RuntimeActionSink<'runtime, 'services>,
    pub(super) host: Option<&'a mut WorkspacePanelHost>,
    pub(super) proposal: std::cell::RefCell<Option<super::RuntimeHostProposal>>,
}
impl AdmittedActionSink<'_, '_, '_> {
    fn project_owned(&self, action: LayoutAction, context: Option<&LayoutPreparationContext>) -> PanelResult<Layout> {
        if standalone_header_action(&action) {
            return match context {
                Some(context) => self.live.project_in_context(action, context),
                None => self.live.project(action),
            };
        }
        let host = self.host.as_ref().ok_or_else(|| error(Rule::Availability, "panel host environment is unavailable"))?;
        let reference = host.command_reference(self.live.runtime)?;
        let mut cached = self.proposal.try_borrow_mut().map_err(|_| error(Rule::Lifecycle, "panel proposal already borrowed"))?;
        if let Some(proposal) = cached.as_ref().filter(|proposal| proposal.action() == &action) {
            let freshness = (|| {
                if let Some(context) = context {
                    proposal.validate_preparation_context(context)?;
                }
                proposal.validate(self.live.runtime, &reference, self.live.services.models)
            })();
            if let Err(reason) = freshness {
                cached.take();
                return Err(reason);
            }
            return Ok(proposal.layout().clone());
        }
        let proposal = match cached.take() {
            Some(previous) => self.live.runtime.revise_host_proposal(previous, reference, action, context, self.live.services.models)?,
            None => match context {
                Some(context) => self.live.runtime.prepare_host_proposal_in_context(reference, action, context, self.live.services.models)?,
                None => self.live.runtime.prepare_host_proposal(reference, action, self.live.services.models)?,
            },
        };
        let layout = proposal.layout().clone();
        *cached = Some(proposal);
        Ok(layout)
    }
    fn dispatch_owned(&mut self, action: LayoutAction, context: Option<&LayoutPreparationContext>) -> PanelResult<LayoutReply> {
        if action == LayoutAction::Inspect {
            return Ok(self.inspect());
        }
        if standalone_header_action(&action) {
            return match context {
                Some(context) => self.live.dispatch_in_context(action, context),
                None => self.live.dispatch(action),
            };
        }
        self.project_owned(action.clone(), context)?;
        let proposal = self.proposal.get_mut().take().ok_or_else(|| error(Rule::Lifecycle, "panel proposal missing"))?;
        if proposal.action() != &action {
            return Err(error(Rule::Revision, "panel dispatch intent changed"));
        }
        let reply = self.live.runtime.commit_host_proposal(proposal, self.live.native, self.live.services)?;
        Ok(super::normalize_native_reply(reply, &self.live.native.capabilities()))
    }
}
impl ActionSink for AdmittedActionSink<'_, '_, '_> {
    fn resolve_contextual(&self, action: ContextualPanelAction) -> PanelResult<LayoutAction> {
        self.host.as_ref().ok_or_else(|| error(Rule::Availability, "shared panel host unavailable"))?.contextual_action(self.live.runtime, action)
    }
    fn project(&self, action: LayoutAction) -> PanelResult<Layout> {
        self.project_owned(action, None)
    }
    fn project_in_context(&self, action: LayoutAction, context: &LayoutPreparationContext) -> PanelResult<Layout> {
        self.project_owned(action, Some(context))
    }
    fn inspect(&self) -> LayoutReply {
        self.live.inspect()
    }
    fn dispatch(&mut self, action: LayoutAction) -> PanelResult<LayoutReply> {
        self.dispatch_owned(action, None)
    }
    fn dispatch_in_context(&mut self, action: LayoutAction, context: &LayoutPreparationContext) -> PanelResult<LayoutReply> {
        self.dispatch_owned(action, Some(context))
    }
}
impl ActionSink for CommandActionSink<'_> {
    fn resolve_contextual(&self, action: ContextualPanelAction) -> PanelResult<LayoutAction> {
        self.live.resolve_contextual(action)
    }
    fn project_in_context(&self, action: LayoutAction, context: &LayoutPreparationContext) -> PanelResult<Layout> {
        self.live.project_in_context(action, context)
    }
    fn dispatch_in_context(&mut self, action: LayoutAction, context: &LayoutPreparationContext) -> PanelResult<LayoutReply> {
        let reply = self.live.dispatch_in_context(action, context)?;
        *self.committed = Some(reply.clone());
        Ok(reply)
    }
    fn project(&self, action: LayoutAction) -> PanelResult<Layout> {
        self.live.project(action)
    }
    fn inspect(&self) -> LayoutReply {
        self.live.inspect()
    }
    fn dispatch(&mut self, action: LayoutAction) -> PanelResult<LayoutReply> {
        let reply = self.live.dispatch(action)?;
        *self.committed = Some(reply.clone());
        Ok(reply)
    }
}

impl crate::SolveApp {
    /// The status line for a panel or layout command that failed where `finish_command` does not
    /// follow it: Preferences › Layout, the workspace menu, and one started by its key or from
    /// the command search.
    pub(crate) fn report_layout_error(&mut self, id: &str, text: &str) {
        let _language = solidcraft_ui_text::scope(&self.preferences.language);
        self.set_status(crate::friendly_error(id, text), true);
    }

    /// Read-only command metadata uses the exact host eligibility used at execution.
    pub(crate) fn panel_contextual_disabled_reason(&self, action: ContextualPanelAction) -> Option<String> {
        let eligibility = self
            .panel_runtime
            .as_ref()
            .ok_or_else(|| error(Rule::Availability, "shared panel host unavailable"))
            .and_then(|integration| integration.contextual_availability(&self.session, action));
        eligibility
            .err()
            .map(|reason| solidcraft_ui_text::Locale::for_language(&self.preferences.language).text(super::rule_key(reason.rule)).to_owned())
    }

    /// Collapse existing docked side sections once, leaving their usual reopen controls available.
    /// Hosts may use this at startup when the initial viewport cannot accommodate side panels.
    pub fn collapse_docked_side_panels(&mut self) -> PanelResult<()> {
        if self.panel_runtime.is_some() {
            return Err(error(Rule::Lifecycle, "startup panel layout already initialised"));
        }
        super::production::enable_collapsed_production(self)
    }

    pub fn run_panel_command(&mut self, id: &str, params: &serde_json::Value) -> PanelResult<serde_json::Value> {
        super::production::refresh_production(self)?;
        // Parse even without a runtime: hostile/unknown fields never become a
        // misleading capability success or reach the document command path.
        let reply = match self.panel_runtime.as_mut() {
            Some(integration) => integration.command(&self.session, id, params),
            None => {
                commands::parse_command(id, params)?;
                Err(error(Rule::Capability, "application panel runtime is not enabled"))
            }
        }?;
        if matches!(id, "layout.reset" | "layout.apply") {
            super::production::after_layout_replace(self, id == "layout.reset")?;
        }
        Ok(reply)
    }
    pub fn run_panel_batch(&mut self, steps: &[serde_json::Value]) -> PanelResult<serde_json::Value> {
        let reply = self
            .panel_runtime
            .as_mut()
            .ok_or_else(|| error(Rule::Capability, "application panel runtime is not enabled"))?
            .command_batch(&self.session, steps)?;
        let reset =
            steps.iter().any(|step| step.get("command").or_else(|| step.get("id")).and_then(serde_json::Value::as_str) == Some("layout.reset"));
        let applied = reset
            || steps.iter().any(|step| step.get("command").or_else(|| step.get("id")).and_then(serde_json::Value::as_str) == Some("layout.apply"));
        if applied {
            super::production::after_layout_replace(self, reset)?;
        }
        Ok(reply)
    }
    pub fn enable_universal_panel_host(&mut self, options: HostOptions) -> PanelResult<()> {
        self.panel_runtime.as_mut().ok_or_else(|| error(Rule::Lifecycle, "enable a panel runtime before its host"))?.enable_host(options)
    }
    pub fn disable_universal_panel_host(&mut self) -> PanelResult<()> {
        if let Some(integration) = &mut self.panel_runtime {
            integration.disable_host()?;
        }
        Ok(())
    }
    pub fn universal_panel_host_enabled(&self) -> bool {
        (!self.view_windows.is_child() || self.view_windows.painting_panels)
            && (self.panel_content_frame.is_some() || self.panel_runtime.as_ref().is_some_and(|integration| integration.host.is_some()))
    }
    pub fn universal_panel_frame(&self) -> Option<&HostFrame> {
        if self.view_windows.is_child() && !self.view_windows.painting_panels {
            return None;
        }
        self.panel_runtime
            .as_ref()
            .and_then(|integration| integration.host.as_ref())
            .and_then(WorkspacePanelHost::frame)
            .or(self.panel_content_frame.as_ref())
    }
    /// Internal opt-in only: no preference, control method, command or default change.
    pub fn enable_panel_runtime(&mut self, runtime: PanelRuntime, services: Box<dyn AppPanelServices>) -> PanelResult<()> {
        if self.panel_runtime.is_some() {
            return Err(error(Rule::Lifecycle, "panel runtime already enabled"));
        }
        let mut integration = AppPanelRuntime::new(runtime, services)?;
        integration.tick(&self.session)?;
        self.panel_runtime = Some(integration);
        Ok(())
    }
    pub fn panel_runtime(&self) -> Option<&PanelRuntime> {
        self.panel_runtime.as_ref().map(|integration| &integration.runtime)
    }
    pub fn panel_runtime_mut(&mut self) -> Option<&mut AppPanelRuntime> {
        self.panel_runtime.as_mut()
    }
    pub fn set_panel_native_adapter(&mut self, native: Box<dyn NativeHostAdapter>) -> PanelResult<()> {
        self.panel_runtime.as_mut().ok_or_else(|| error(Rule::Lifecycle, "panel runtime disabled"))?.set_native_adapter(native)
    }
    pub fn dispatch_panel_layout(&mut self, action: LayoutAction) -> PanelResult<LayoutReply> {
        super::production::refresh_production(self)?;
        self.panel_runtime.as_mut().ok_or_else(|| error(Rule::Lifecycle, "panel runtime disabled"))?.dispatch(&self.session, action)
    }
    pub fn mount_panels(&mut self, resolved: &ResolvedLayout, host: &mut dyn PanelHost) -> PanelResult<()> {
        self.panel_runtime.as_mut().ok_or_else(|| error(Rule::Lifecycle, "panel runtime disabled"))?.mount(&self.session, resolved, host)
    }
    /// A complete set for one native host; empty unmounts just that viewport.
    pub fn mount_native_panels(&mut self, native_host: &HostId, resolved: &ResolvedLayout, host: &mut dyn PanelHost) -> PanelResult<()> {
        self.panel_runtime.as_mut().ok_or_else(|| error(Rule::Lifecycle, "panel runtime disabled"))?.mount_native(
            &self.session,
            native_host,
            resolved,
            host,
        )
    }
    pub fn panel_content_action(&mut self, instance: &InstanceId, action: &ControlId) -> PanelResult<()> {
        super::production::refresh_production(self)?;
        self.panel_runtime.as_mut().ok_or_else(|| error(Rule::Lifecycle, "panel runtime disabled"))?.content_action(&self.session, instance, action)
    }
    pub fn tick_panel_runtime(&mut self) -> PanelResult<()> {
        self.panel_runtime.as_mut().ok_or_else(|| error(Rule::Lifecycle, "panel runtime disabled"))?.tick(&self.session)
    }
    pub fn disable_panel_runtime(&mut self) -> PanelResult<()> {
        let saved = super::preferences::preferences_value(self);
        if let Some(integration) = &mut self.panel_runtime {
            integration.shutdown()?;
        }
        self.panel_runtime = None;
        self.panel_layout_preferences.record = saved;
        Ok(())
    }
}

pub(crate) fn ensure_production(app: &mut crate::SolveApp) -> PanelResult<()> {
    if app.panel_runtime.is_none() {
        super::production::enable_production(app)?;
    }
    Ok(())
}

/// The title bar panel windows show: the app's own (`title_bar`), which brings
/// the panel's grip and menu and the docked card's layout with it, unless the
/// preference keeps the system's window.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn window_title_bar(
    preferences: &crate::prefs::Prefs,
    title_bar: crate::window_chrome::TitleBar,
) -> Option<crate::window_chrome::TitleBar> {
    preferences.panel_window_title_bar.then_some(title_bar)
}

/// The title bar the app's panel windows show now: the app's own, as its main window has
/// it, unless the preference keeps the system's.
#[cfg(not(target_arch = "wasm32"))]
fn app_window_title_bar(app: &crate::SolveApp) -> Option<crate::window_chrome::TitleBar> {
    // In the app's own look, a panel window's title bar holds the grip that drags the panel back.
    let title_bar = crate::window_chrome::TitleBar {
        traffic_lights: app.integrated_titlebar,
        caption_buttons: app.custom_titlebar,
        hide_caption_buttons: !app.preferences.show_window_controls,
    };
    window_title_bar(&app.preferences, title_bar)
}

/// The app's own look for panel windows, where the desktop adapter gives them
/// the app's title bar (`frame` holds the metrics of the app's panel cards).
/// `None` leaves them the system's windows.
#[cfg(not(target_arch = "wasm32"))]
fn card_window(desktop: &super::DesktopNativeAdapter, frame: Option<&super::HostFrame>) -> Option<super::NativeCardWindow> {
    desktop.title_bar().map(|title_bar| super::NativeCardWindow::of(title_bar, frame))
}

/// A window from the bottom strip stays taller than wide (at least 4:3), so its
/// panel keeps the vertical layout a side card has: a window at least as wide
/// as tall lays its panel out wide.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn portrait(size: Size) -> Size {
    Size { height: size.height.max(size.width * 4.0 / 3.0), ..size }
}

/// How long a dropped window waits for its panel to measure its content. A panel
/// with content measures it in its first frames there.
#[cfg(not(target_arch = "wasm32"))]
const UNMEASURED_FIT_WAIT: std::time::Duration = std::time::Duration::from_millis(500);

/// The height of a window dropped from the bottom strip whose panel has nothing
/// to measure (an empty History): the least that keeps the vertical layout
/// (`portrait`), within the panel's bounds, in place of the dock's height.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn unmeasured_window_height(width: f32, (min, max): (Size, Size)) -> f32 {
    portrait(Size { width, height: 0.0 }).height.clamp(min.height, max.height.max(min.height))
}

/// The height a panel window needs at `width` around `chrome`, when its panel
/// sizes to its content and has measured it.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn content_height(measure: Option<&dyn super::HostContentMetrics>, instance: &InstanceId, width: f32, chrome: f32) -> Option<f32> {
    let request = ContentMeasureRequest { instance: instance.clone(), width, chrome_height: chrome };
    let measure = measure?.measure(&request).ok()?;
    (measure.policy == SideHeightPolicy::Content && measure.needed_height.is_finite() && measure.needed_height < MAX_LOGICAL)
        .then_some(measure.needed_height)
}

/// The content size of a dragged-out panel's window: its card's size in the
/// app, with the window's own `chrome` in place of the card's header (`header`
/// high), so the body keeps its size. A panel in the bottom strip, whose strip
/// is too low for a window, takes the shape of a new side column instead (as
/// docking it at a side would): its kind's default width and the height of the
/// app's dock area.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn drop_window_size(zone: Zone, card: Size, header: f32, chrome: f32, side_width: f32, column_height: f32) -> Size {
    if zone == Zone::Bottom { Size { width: side_width, height: column_height } } else { card_window_size(card, header, chrome) }
}

/// The content size of the window of a card that keeps its shape: its size in
/// the app (`card`), with the window's own `chrome` in place of the card's header
/// (`header` high), so the body keeps its size.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn card_window_size(card: Size, header: f32, chrome: f32) -> Size {
    Size { width: card.width, height: card.height - header.clamp(0.0, card.height) + chrome }
}

/// A panel window's first inner size: its dock size, at least a usable window.
#[cfg(not(target_arch = "wasm32"))]
fn window_size(size: Size, (min, max): (Size, Size)) -> Size {
    Size { width: size.width.max(360.0).clamp(min.width, max.width), height: size.height.max(440.0).clamp(min.height, max.height) }
}

pub(crate) fn tick_app(app: &mut crate::SolveApp, ctx: &egui::Context) {
    if let Err(reason) = ensure_production(app) {
        app.set_status(solidcraft_ui_text::tr_by_id(super::rule_key(reason.rule)).to_owned(), true);
        if let Some(integration) = &mut app.panel_runtime {
            integration.last_error = Some(reason);
        }
    }
    if app.panel_runtime.as_ref().is_some_and(|integration| integration.last_tick_frame == Some(ctx.cumulative_frame_nr())) {
        return;
    }
    crate::plugin_workspaces::tick(app, ctx);
    let plugin_error = super::plugin::sync(app).err();
    let production_error = super::production::drain_production_actions(app)
        .and_then(|()| super::production::sync_production_visibility(app))
        .and_then(|()| super::production::sync_timeline_view(app))
        .and_then(|()| super::production::refresh_production(app))
        .err();
    if let Some(integration) = &mut app.panel_runtime {
        // Context reconciliation and painting cannot resolve an earlier sync failure.
        integration.sync_error = plugin_error.or(production_error);
    }
    let direction = crate::i18n::panel_direction(&app.preferences.language);
    // The Browser's search field takes its title's place while it is open (#1634).
    let browser_header = crate::browser_search::bar_shown(app).then(crate::browser_search::header_min_width);
    let history_row = app.panel_runtime.as_ref().map_or((false, false), super::production::history_row);
    #[cfg(not(target_arch = "wasm32"))]
    let panel_title_bar = app_window_title_bar(app);
    if let Some(integration) = &mut app.panel_runtime {
        let frame = ctx.cumulative_frame_nr();
        if integration.last_tick_frame == Some(frame) {
            return;
        }
        integration.last_tick_frame = Some(frame);
        // Errors remain inspectable without inventing untranslated production UI.
        if integration.production.is_some()
            && let Some(host) = &mut integration.host
        {
            host.set_header_action_visible(InstanceId("history".into()), ControlId("play".into()), app.preferences.history_play_button);
            // The chevron raises the bottom row to the 2D Timeline and lowers it again; a History in a side column has neither.
            let history = InstanceId("history".into());
            for (action, shown) in [
                (super::production::TIMELINE_EXPAND, history_row.0 && !history_row.1),
                (super::production::TIMELINE_COLLAPSE, history_row.0 && history_row.1),
                (super::production::TIMELINE_SETTINGS, history_row.0 && history_row.1),
            ] {
                let action = ControlId(action.into());
                host.set_header_action_visible(history.clone(), action.clone(), shown);
                host.set_header_action_trailing(history.clone(), action);
            }
            // Only the vertical list centres its buttons; a narrow 2D Timeline keeps them at the end.
            host.set_action_row_centred(history.clone(), !history_row.0);
            host.set_header_content(InstanceId("browser".into()), browser_header);
            // The open search box holds the magnifier.
            host.set_header_action_visible(InstanceId("browser".into()), ControlId("magnifier".into()), browser_header.is_none());
            // Deleting the design's notes is a row of the Assistant's menu, not a button beside New chat.
            host.set_header_action_visible(InstanceId("assistant".into()), ControlId(super::production::DELETE_NOTES.into()), false);
            host.set_live_drag(app.preferences.live_panel_drag_preview);
            host.set_float_on_empty_drop(true);
            // #19054 and #19115 shipped with this on; 5921596eae dropped its preference and its default.
            host.set_wide_grab(true);
        }
        let result = (|| {
            #[cfg(not(target_arch = "wasm32"))]
            if !app.embedded && !app.embed_editor {
                integration.enable_desktop_windows(ctx, panel_title_bar)?;
            }
            integration.sync_native_direction(direction)?;
            integration.tick(&app.session)
        })();
        if result.is_err() || !integration.preferences.as_ref().is_some_and(|state| state.failed) {
            integration.last_error = result.err();
        }
    }
    if app.panel_runtime.as_ref().is_some_and(|integration| {
        integration.preferences.as_ref().is_some_and(|state| {
            // Startup bounds can change. A pending restore that needs more space will retry;
            // it does not mean that the saved layout is unreadable.
            let waiting_for_space = state.pending.is_some() && integration.last_error.as_ref().is_some_and(|reason| reason.rule == Rule::NoSpace);
            (state.failed && !waiting_for_space) || state.rejected.is_some() || !state.reset.is_empty()
        })
    }) {
        super::preferences::report_notice(app);
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn show_desktop_windows(app: &mut crate::SolveApp, ctx: &egui::Context) {
    if super::production::document_stale(app)
        && let Err(reason) = super::production::refresh_production(app)
        && let Some(integration) = &mut app.panel_runtime
    {
        integration.last_error = Some(reason);
    }
    if let Err(reason) = super::plugin::refresh_document_if_stale(app)
        && let Some(integration) = &mut app.panel_runtime
    {
        integration.last_error = Some(reason);
    }
    let Some(mut integration) = app.panel_runtime.take() else { return };
    let enabled = !crate::ui_kit::Container::modal_input_blocked(ctx);
    let mut drawn = Vec::new();
    let shown = integration.show_desktop_windows(app, ctx, enabled, &mut drawn);
    crate::context_menu::close_unshown_window(app, &drawn);
    if let Err(reason) = shown {
        app.set_status(solidcraft_ui_text::tr_by_id(super::rule_key(reason.rule)).to_owned(), true);
        integration.last_error = Some(reason);
    }
    app.panel_runtime = Some(integration);
    crate::context_menu::run_deferred(app);
}

#[cfg(not(target_arch = "wasm32"))]
impl crate::SolveApp {
    pub fn refresh_panel_monitors(&mut self, monitors: impl FnOnce() -> Vec<super::NativeMonitor>) {
        if let Some(desktop) = self.panel_runtime.as_ref().and_then(|integration| integration.desktop.as_ref()) {
            desktop.update_monitors(monitors);
        }
    }
}

fn check_preference_source(
    context: &commands::PanelCommandContext<'_>,
    catalogue: &commands::CatalogueState,
    revision: u64,
    preparation: &LayoutPreparationContext,
) -> PanelResult<()> {
    let current = context.sink.inspect();
    let envelope = commands::current_envelope_snapshot(context.catalogue, &current, context.registry)?;
    if context.catalogue.state() != catalogue || current.revision != revision || preparation_context(&envelope)? != *preparation {
        return Err(error(Rule::Revision, "panel preference source changed during storage staging"));
    }
    Ok(())
}

/// Called on the actual hidden transition, including a control-channel Home
/// open/close interval between paints. No tick, destruction or owner rebind.
pub(crate) fn hide_app_host(app: &mut crate::SolveApp) {
    if let Some(integration) = &mut app.panel_runtime
        && let Err(reason) = integration.hide_in_app()
    {
        integration.last_error = Some(reason);
    }
}

pub(crate) fn reserve_host_input(app: &mut crate::SolveApp, ctx: &egui::Context) {
    let Some(integration) = &mut app.panel_runtime else {
        return;
    };
    let Some(host) = &mut integration.host else {
        return;
    };
    if host.wants_escape(&integration.runtime) && crate::ui_kit::Container::reserve_host_escape(ctx) {
        host.request_escape();
        app.esc_handled = true;
    }
}

/// State for one detached window. Swap it in only during that viewport's pass;
/// root paint, focus, layout commands and preference saves keep their own host.
#[derive(Default)]
pub(crate) struct PopOutPanels {
    runtime: Option<AppPanelRuntime>,
    frame: Option<HostFrame>,
    seen_layout: Option<u64>,
    record: Option<serde_json::Value>,
}

impl PopOutPanels {
    /// Whether one of these panels has the keyboard in window `viewport` (for tests).
    #[cfg(test)]
    pub(crate) fn browser_focused(&self, viewport: egui::ViewportId) -> bool {
        self.runtime.as_ref().is_some_and(|runtime| runtime.pop_out_keyboard(viewport).is_some())
    }

    pub(crate) fn load(&mut self, record: &Option<serde_json::Value>) {
        if &self.record != record {
            self.runtime = None;
            self.frame = None;
            self.seen_layout = None;
            self.record.clone_from(record);
        }
    }

    pub(crate) fn swap(&mut self, app: &mut crate::SolveApp) {
        std::mem::swap(&mut self.runtime, &mut app.panel_runtime);
        std::mem::swap(&mut self.frame, &mut app.panel_content_frame);
    }

    pub(crate) fn save(&mut self, app: &crate::SolveApp, remembered: &mut Option<serde_json::Value>) {
        let Some(integration) = &app.panel_runtime else { return };
        if integration.preferences.as_ref().is_some_and(|settings| settings.pending.is_some()) {
            return;
        }
        let revision = integration.runtime().layout().inspect().revision;
        if self.seen_layout == Some(revision) {
            return;
        }
        if let Ok(record) = integration.preference_record()
            && let Some(record) = solidcraft_views::ViewSet::read_panel_layout(&record.value())
        {
            *remembered = Some(record.clone());
            self.record = Some(record);
            self.seen_layout = Some(revision);
        }
    }
}

pub(crate) fn panel_workspace(app: &crate::SolveApp) -> Option<WorkspaceId> {
    app.panel_runtime.as_ref().map(|integration| integration.runtime().layout().layout().workspace.clone())
}

pub(crate) fn prepare_pop_out_panels(
    app: &mut crate::SolveApp,
    ui: &egui::Ui,
    domain: egui::Rect,
    workspace: Option<&WorkspaceId>,
    owner: &str,
    remembered: &Option<serde_json::Value>,
) -> bool {
    if !domain.is_finite() || !domain.is_positive() {
        return false;
    }
    let gap = crate::ui_kit::Container::new(ui.ctx(), crate::ui_kit::Surface::Panel).gap();
    let mut capacity = domain.shrink(gap.min(domain.width().min(domain.height()) / 4.0));
    let chrome: Vec<_> = app.shell.ribbon_overlay.into_iter().map(logical_rect).collect();
    if let Some(ribbon) = app.shell.ribbon_overlay {
        capacity.min.y = ribbon.bottom().clamp(capacity.min.y, capacity.max.y);
    }
    let force_opaque = app.services.reduce_transparency.as_ref().and_then(|read| read(true)) == Some(true);
    let language_direction = crate::i18n::panel_direction(&app.preferences.language);
    let shortcuts = crate::keymap::panel_shortcuts(app);
    let result: PanelResult<()> = (|| {
        if app.panel_runtime.is_none() {
            super::production::enable_pop_out_production(app, owner, remembered.clone())?;
        }
        super::production::sync_production_visibility(app)?;
        super::production::refresh_production(app)?;
        let runtime = app.panel_runtime.as_mut().ok_or_else(|| error(Rule::Lifecycle, "detached panel host unavailable"))?;
        runtime.sync_native_direction(language_direction)?;
        let frame = ui.ctx().cumulative_frame_nr();
        if runtime.last_tick_frame != Some(frame) {
            runtime.tick(&app.session)?;
            runtime.last_tick_frame = Some(frame);
        }
        runtime.set_keyboard_shortcuts(shortcuts);
        if let Some(host) = &mut runtime.host {
            host.note_egui_context(ui.ctx(), force_opaque);
            host.set_gap(gap)?;
            host.set_live_drag(app.preferences.live_panel_drag_preview);
            host.set_float_on_empty_drop(true);
            host.set_wide_grab(true);
        }
        runtime.prepare_host_in_domain(&app.session, logical_rect(domain), logical_rect(capacity), &chrome)?;
        if let Some(workspace) = workspace
            && &runtime.runtime().layout().layout().workspace != workspace
            && runtime.preferences.as_ref().is_some_and(|settings| settings.pending.is_none())
        {
            runtime.command(&app.session, "layout.workspace.select", &serde_json::json!({"workspace": workspace}))?;
            runtime.prepare_host_in_domain(&app.session, logical_rect(domain), logical_rect(capacity), &chrome)?;
        }
        Ok(())
    })();
    if let Err(reason) = &result
        && let Some(runtime) = &mut app.panel_runtime
    {
        runtime.last_error = Some(reason.clone());
    }
    result.is_ok()
}

/// A view window that draws no panels: none of its own keeps the keyboard.
pub(crate) fn release_pop_out_keyboard(app: &mut crate::SolveApp) {
    if let Some(integration) = &mut app.panel_runtime {
        integration.detached_content.release_keyboard();
    }
}

pub(crate) fn paint_pop_out_panels(app: &mut crate::SolveApp, ui: &mut egui::Ui) {
    if let Some(mut integration) = app.panel_runtime.take() {
        let mut content = std::mem::take(&mut integration.detached_content);
        content.show(app, ui, |app, ui| {
            if let Err(reason) = integration.show_production_host(app, ui) {
                integration.last_error = Some(reason);
            }
        });
        integration.detached_content = content;
        app.panel_content_frame = None;
        app.panel_runtime = Some(integration);
    }
}

pub(crate) fn finish_app_host(app: &mut crate::SolveApp, ui: &mut egui::Ui) {
    if let Err(reason) = super::production::sync_production_visibility(app).and_then(|()| super::production::refresh_production(app))
        && let Some(integration) = &mut app.panel_runtime
    {
        integration.last_error = Some(reason);
        return;
    }
    if let Some(integration) = &mut app.panel_runtime
        && let Err(reason) = integration.finish_host(&app.session, ui)
    {
        integration.last_error = Some(reason);
    }
    if let Err(reason) = super::production::drain_production_actions(app)
        .and_then(|()| super::production::sync_production_visibility(app))
        .and_then(|()| super::production::refresh_production(app))
        && let Some(integration) = &mut app.panel_runtime
    {
        integration.last_error = Some(reason);
    }
}

impl crate::SolveApp {
    pub(crate) fn prepare_workspace_panels(&mut self, ui: &egui::Ui, render_domain: egui::Rect, visible: bool) -> bool {
        let mut placement = render_domain;
        let status_bar = if crate::status_bar::shown(self) {
            let height = crate::status_bar::HEIGHT.min(placement.height().max(0.0));
            let bar = egui::Rect::from_min_max(egui::pos2(placement.left(), placement.bottom() - height), placement.max);
            placement.max.y = bar.top();
            Some(bar)
        } else {
            None
        };
        let cards = if !self.embedded {
            let cards = crate::toolbar::shell_cards(self, placement);
            placement.min.y = cards.bottom.min(placement.bottom()).max(placement.top());
            vec![cards.workspace, cards.ribbon]
        } else {
            Vec::new()
        };
        let gap = crate::ui_kit::Container::new(ui.ctx(), crate::ui_kit::Surface::Panel).gap();
        placement.min.x += gap.min(placement.width() / 2.0);
        placement.max.x -= gap.min(placement.width());
        placement.max.y -= gap.min(placement.height());
        if self.embedded {
            placement.min.y += gap.min(placement.height());
        }
        let chrome: Vec<_> = cards
            .iter()
            .copied()
            .chain(status_bar)
            .chain(self.shell.workspace_panels.values().copied())
            .map(|bounds| bounds.intersect(render_domain))
            .filter(|bounds| bounds.is_positive() && bounds.is_finite())
            .map(logical_rect)
            .collect();
        let force_opaque = self.services.reduce_transparency.as_ref().and_then(|read| read(true)) == Some(true);
        let direction = crate::i18n::panel_direction(&self.preferences.language);
        let shortcuts = crate::keymap::panel_shortcuts(self);
        let axis_home = crate::viewport::axis_home(self, ui.ctx(), render_domain, &chrome);
        if visible {
            self.shell.cards = cards;
            self.shell.status_bar = status_bar;
        }
        // Home can open a document, or the app bar can switch tabs, after the
        // services tick. Refresh the document snapshots before the host reconciles
        // so docked and popped-out panels stay available on the switch frame.
        let restoring = self.panel_runtime.as_ref().and_then(|runtime| runtime.preferences.as_ref()).is_some_and(|prefs| prefs.pending.is_some());
        let refresh = if restoring || super::production::document_stale(self) {
            super::production::refresh_production(self).and_then(|()| super::plugin::refresh_document_if_stale(self))
        } else {
            super::plugin::refresh_document_if_stale(self)
        };
        match &mut self.panel_runtime {
            Some(integration) => {
                let result = (|| {
                    refresh?;
                    integration.sync_native_direction(direction)?;
                    integration.set_keyboard_shortcuts(shortcuts);
                    if let Some(host) = &mut integration.host {
                        host.note_egui_context(ui.ctx(), force_opaque);
                        host.set_gap(gap)?;
                        host.set_keep_clear(axis_home.map(|home| home.0), axis_home.map(|home| home.1));
                    }
                    integration.prepare_host_in_domain(&self.session, logical_rect(render_domain), logical_rect(placement), &chrome)
                })();
                if let Err(reason) = &result {
                    integration.last_error = Some(reason.clone());
                }
                result.is_ok()
            }
            None => false,
        }
    }

    /// The caller keeps the app bar, ribbon, existing
    /// viewport/navigation and late feature/system overlays in their normal flow.
    pub(crate) fn universal_workspace_ui(&mut self, ui: &mut egui::Ui) {
        // The UI pass up to here (the prompts and questions shown over the design) is a step of
        // its own, apart from the workspace's steps below.
        crate::frame_watch::step(self, "before the workspace");
        // Capture before either ribbon or bottom chrome consumes root layout.
        // Rendering and picking always share this full domain below the app bar.
        let render_domain = ui.available_rect_before_wrap();
        self.viewport.host_confirm = None;
        crate::ui_kit::Container::begin_host_windows(ui.ctx());
        // Navigation runs before the editors repaint. Keep their last measured bounds
        // until this frame has replacements so orbit and fitting use the same room.
        self.viewport.host_windows.get_or_insert_with(Vec::new);
        self.viewport.palette_rect = None;
        // Clear stale Browser-owned metadata; the retained independent
        // redefine/feature editor publishes its actual paint later in this pass.
        if self.dialog.is_none() {
            self.viewport.dialog_rect = None;
        }
        // Unoccupied dock capacity and ribbon spacing are application backdrop,
        // not panel paint/input regions. Cover the native GPU clear through the
        // shared viewport surface without changing any declared panel geometry.
        let backdrop = crate::ui_kit::Container::new(ui.ctx(), crate::ui_kit::Surface::Viewport);
        crate::ui_kit::Container::paint_frame(
            ui.painter(),
            backdrop.edge_frame(solidcraft_theme::Tokens::get().panel),
            ui.available_rect_before_wrap(),
        );
        if crate::timeline::name_followed(self) {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
        crate::feature_dims::show_waiting(self);
        crate::timeline::follow_view_pick(self);
        // The timeline follows what the view picked, and may name the feature of a picked face:
        // a slow frame says whether it was there, in the panels' layout or in the view.
        crate::frame_watch::step(self, "view pick");
        crate::dialogs::sync_feature_edit(self);
        if cfg!(not(target_arch = "wasm32")) && self.preferences.agent_chat_popped {
            // Keep the previous embedded-window rect for hover shortcuts.
            // `show` owns geometry/lifecycle and also polls in this path.
            crate::agent_chat::show(self, ui);
        } else {
            // The root Assistant panel is suppressed. Forget only presentation
            // geometry and placement, so a later pop uses the saved window place.
            crate::agent_chat::poll(self, ui.ctx());
            if self.panel_runtime.as_ref().is_some_and(|integration| integration.production.is_some()) {
                crate::agent_chat::prepare_shared(self, ui.ctx());
            } else {
                self.agent_chat.panel_rect = None;
                self.agent_chat.drop_rect = None;
                self.agent_chat.window_placed = false;
            }
        }
        self.shell.browser = None;
        self.shell.history = None;
        self.shell.workspace_panels.clear();
        crate::review_pins::register(self);
        self.publish_tab_accent(ui.ctx());
        crate::browser::publish_row_prefs(self, ui.ctx());
        let prepared = self.prepare_workspace_panels(ui, render_domain, true);
        crate::frame_watch::step(self, "panel layout");
        self.shell.content = Some(render_domain);
        if render_domain.is_positive() && render_domain.is_finite() {
            crate::preview::update(self, ui.ctx());
            let mut scene = ui.new_child(egui::UiBuilder::new().id_salt("universal_panel_viewport").max_rect(render_domain));
            scene.set_clip_rect(scene.clip_rect().intersect(render_domain));
            self.show_workspace(&mut scene);
        } else {
            self.viewport.rect = None;
            self.viewport.layout = None;
        }
        // Chrome paints and receives input above the full-domain scene. Its
        // measured rectangles affect usable space, never the camera projection.
        crate::status_bar::show(self, ui);
        if !self.embedded {
            crate::toolbar::toolbar(self, ui);
        }
        crate::ui_kit::Container::new(ui.ctx(), crate::ui_kit::Surface::Viewport)
            .central()
            .frame(crate::ui_kit::Container::new(ui.ctx(), crate::ui_kit::Surface::Viewport).edge_frame(egui::Color32::TRANSPARENT))
            .show(ui, |ui| {
                if prepared && let Some(mut integration) = self.panel_runtime.take() {
                    let result = if integration.production.is_some() {
                        // Content commands still see the true full-domain geometry
                        // while the runtime and mutable content are borrowed apart.
                        let result = integration.show_production_host(self, ui);
                        self.panel_content_frame = None;
                        result
                    } else {
                        integration.show_host_deferred(&self.session, ui)
                    };
                    if let Err(reason) = result {
                        integration.last_error = Some(reason);
                    }
                    self.panel_runtime = Some(integration);
                }
            });
        crate::frame_watch::step(self, "panels");
        // Legacy drawing chrome needs the measured ribbon and Browser bounds.
        if crate::drawing_workspace::active(self)
            && self.preferences.drawing_sheets_visibility == "legacy"
            && render_domain.is_positive()
            && render_domain.is_finite()
        {
            let mut bounds = render_domain;
            if let Some(bottom) = self.shell.cards.iter().map(egui::Rect::bottom).max_by(f32::total_cmp) {
                bounds.min.y = bottom.clamp(bounds.top(), bounds.bottom());
            }
            if self.preferences.drawing_panel_side == "left"
                && let Some(browser) = self.shell.browser
            {
                bounds.min.x = browser.right().clamp(bounds.left(), bounds.right());
            }
            let mut legacy = ui.new_child(egui::UiBuilder::new().id_salt("legacy_drawing_inspector").max_rect(bounds));
            crate::drawing_workspace::panel(self, &mut legacy);
            crate::drawing_workspace::chrome(self, ui, render_domain);
        }
        crate::drawing_workspace::show_add_sheet(self, ui.ctx());
        crate::drawing_workspace::tool_card(self, ui.ctx());
        if self.panel_runtime.as_ref().is_some_and(|integration| integration.production.is_some()) && !self.preferences.agent_chat_popped {
            crate::agent_chat::finish_shared(self, ui.ctx());
        }
    }
}

impl AppPanelRuntime {
    /// Give a plugin workspace its immutable starting layout: the host panels it keeps, then the
    /// plugin's own declared panels where it places them. The panels are the ones the shared
    /// plugin-panel runtime draws, so a workspace adds placement, never a second widget set.
    pub(crate) fn register_plugin_workspace(&mut self, workspace: &crate::plugin_workspaces::Workspace, base: &Layout) -> PanelResult<()> {
        use commands::LayoutCatalogue as _;
        let id = WorkspaceId::new(&workspace.id)?;
        let registered = self.catalogue.state().summaries().iter().any(|entry| entry.id == id);
        let mut placed = Vec::new();
        for (dock, ids) in &workspace.spec.panels {
            for panel in ids {
                let declared = workspace
                    .plugin
                    .declarations
                    .panels
                    .iter()
                    .find(|declared| declared.id == *panel)
                    .ok_or_else(|| error(Rule::MissingTarget, "workspace places an undeclared panel"))?;
                let instance = plugin::instance_for(&workspace.plugin.id, declared)?;
                placed.push((crate::plugin_workspaces::zone(*dock), instance, declared.initially_visible, declared.default_height.is_some()));
            }
        }
        // Register all declared panels of this plugin so saved workspace layouts that opened an
        // unplaced panel via `show-panel` restore cleanly on restart.
        for declared in &workspace.plugin.declarations.panels {
            self.plugins.ensure_registered(&mut self.runtime, &workspace.plugin.id, declared)?;
        }
        if registered {
            return Ok(());
        }
        let registry = self.runtime.layout().registry().clone();
        let mut layout = base.clone();
        layout.workspace = id.clone();
        layout.extent_priority_context = ExtentPriorityContext::default();
        // A built-in panel the layout the user came from does not have (closed, or never part of
        // it) is left out: a manifest that validated never fails the switch.
        layout.instances.retain(|instance| workspace.spec.builtin_panels.contains(&instance.id.0));
        let retained = layout.instances.iter().map(|instance| instance.id.clone()).collect::<std::collections::BTreeSet<_>>();
        for section in &mut layout.sections {
            section.tabs.retain(|instance| retained.contains(instance));
            if !section.tabs.contains(&section.active)
                && let Some(first) = section.tabs.first()
            {
                section.active = first.clone();
            }
        }
        layout.sections.retain(|section| !section.tabs.is_empty());
        layout.columns.retain(|column| layout.sections.iter().any(|section| section.column.as_ref() == Some(&column.id)));
        for (zone, instance, shown, declared_height) in placed {
            let kind = PanelKind::new(&instance.0)?;
            let spec = registry.get(&kind)?;
            let size = spec.default_size;
            // A side column shares its height out evenly; a panel that declares its height asks for it.
            let preferred_extent = (zone.side() && declared_height).then_some(size.height);
            let section = SectionId::new(&instance.0)?;
            let location = SectionLocation::Dock { zone };
            let dock_key = format!("{}.{zone:?}", workspace.spec.id);
            // A panel declared hidden is remembered at its place, closed, until the plugin shows it.
            let column = (shown && zone.side()).then(|| ColumnId(crate::plugin_workspaces::identity(&workspace.plugin.id, &dock_key)));
            if let Some(column) = &column
                && !layout.columns.iter().any(|existing| existing.id == *column)
            {
                layout.columns.push(Column { id: column.clone(), zone, width: size.width });
            }
            let column_index = layout
                .columns
                .iter()
                .filter(|existing| existing.zone == zone)
                .position(|existing| Some(&existing.id) == column.as_ref())
                .unwrap_or(0);
            layout.instances.push(PanelInstance {
                id: instance.clone(),
                kind,
                requested_open: shown,
                memory: PlacementMemory {
                    section: section.clone(),
                    location: location.clone(),
                    section_index: layout.sections.len(),
                    tab_index: 0,
                    size,
                    collapsed: false,
                    column: column.clone(),
                    column_index,
                    column_width: column.as_ref().map(|_| size.width),
                    weight: 1.0,
                    // A panel declared hidden claims its height when the plugin opens it; a remembered
                    // extent here would block that claim.
                    preferred_extent: preferred_extent.filter(|_| shown),
                    extent_priority: 0,
                },
                // The declared height is the plugin's, not the user's: a later one may replace it.
                default_extent: preferred_extent.filter(|_| shown),
            });
            if !shown {
                continue;
            }
            layout.sections.push(Section {
                id: section,
                location,
                tabs: vec![instance.clone()],
                active: instance,
                size,
                collapsed: false,
                column,
                weight: 1.0,
                preferred_extent,
                extent_priority: 0,
            });
        }
        normalize_column_widths(&mut layout, &registry)?;
        validate(&layout, &registry)?;
        let mut catalogue = commands::InMemoryCatalogue::from_snapshot(&self.catalogue.state().export()?, &registry)?;
        let preset = crate::plugin_workspaces::identity(&workspace.plugin.id, &workspace.spec.id);
        catalogue.register_builtin(&preset, &LayoutEnvelope::new(layout), &registry)?;
        catalogue.register_workspace(commands::WorkspaceDescriptor { id, title_key: "ui.plugin_workspace.panel".into(), default_preset: preset })?;
        let staged = self.catalogue.prepare(catalogue.state().clone())?;
        self.catalogue.publish(staged);
        Ok(())
    }
}
