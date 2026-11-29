//! What each design tab's Assistant is doing, for the tab strip and the application bar's overview.
//!
//! Pure state: nothing here draws. A tab is `None` (no mark) while its Assistant is idle, so a
//! quiet strip stays quiet. [`AgentChat::unread_done`] is what makes a finished turn a
//! [`TabStatus::Done`] until the user looks.
use super::{AgentChat, State, shown};
use crate::SolveApp;
use crate::i18n::LocaleNames as _;
use solidcraft_ui_text::{format as trf, tr};

/// What a tab's Assistant shows ([`tab_status_for`] says which wins when several apply).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TabStatus {
    /// This many requests wait for Allow or Deny.
    Waiting(usize),
    /// A turn runs (or the agent is starting).
    Working,
    /// The agent stopped, failed, or the turn was stopped or ended with an error.
    Error,
    /// The agent needs a sign-in.
    NeedsAuth,
    /// A turn ended normally and the user has not looked since.
    Done,
}

/// The status for these facts: Waiting, then Working, Error, NeedsAuth, Done; `None` for an idle
/// agent with nothing unseen. `failed`: the last turn ended with an error.
pub(crate) fn tab_status_for(state: State, waiting: usize, stopped: bool, failed: bool, unread_done: bool) -> Option<TabStatus> {
    if waiting > 0 {
        return Some(TabStatus::Waiting(waiting));
    }
    if matches!(state, State::Busy | State::Starting) {
        return Some(TabStatus::Working);
    }
    if matches!(state, State::Failed | State::Exited) || stopped || failed {
        return Some(TabStatus::Error);
    }
    if state == State::NeedsAuth {
        return Some(TabStatus::NeedsAuth);
    }
    unread_done.then_some(TabStatus::Done)
}

/// The status of `chat`'s tab. A turn that ended with an error keeps its task in `unfinished`
/// (`ended` is cleared once the turn's end is handled), so that counts as failed too.
pub(crate) fn tab_status(chat: &AgentChat) -> Option<TabStatus> {
    let failed = chat.ended.as_deref() == Some("error") || chat.unfinished.is_some();
    tab_status_for(chat.state(), chat.waiting(), chat.stopped, failed, chat.unread_done)
}

/// The status of each open tab, indexed like the tabs. All `None` with the Assistant off. With one
/// conversation shared across tabs (`agent_shared_session`) it belongs to the shown tab: the others
/// show nothing, so the mark is not repeated.
pub(crate) fn tab_statuses(app: &SolveApp) -> Vec<Option<TabStatus>> {
    let count = app.docs.count();
    if !shown(app) {
        return vec![None; count];
    }
    let shared = app.preferences.agent_shared_session;
    (0..count)
        .map(|index| {
            if index == app.docs.active {
                tab_status(&app.agent_chat)
            } else if shared {
                None
            } else {
                app.docs.slot(index).and_then(|slot| tab_status(&slot.agent_chat))
            }
        })
        .collect()
}

/// One tab in the [`AssistantOverview`].
pub(crate) struct OverviewEntry {
    /// The tab's place among the tabs.
    pub index: usize,
    /// The design's name, as the tab shows it.
    pub title: String,
    /// The tab is the shown one.
    pub active: bool,
    pub status: Option<TabStatus>,
    /// What the Assistant is doing now, while it works.
    pub stage: Option<String>,
}

/// The Assistants of all tabs at a glance.
#[derive(Default)]
pub(crate) struct AssistantOverview {
    /// The tabs with a status, and the shown tab, most urgent first (Waiting, Working, Error, NeedsAuth,
    /// Done, then the shown tab when it has none), in tab order within a kind.
    pub entries: Vec<OverviewEntry>,
    /// Tabs whose turn runs (waiting ones are counted in `waiting_total`).
    pub busy_tabs: usize,
    /// Requests waiting for Allow or Deny, in all tabs.
    pub waiting_total: usize,
    /// Tabs with a finished turn nobody has looked at.
    pub unread_done_tabs: usize,
    /// Tabs whose Assistant stopped, failed, or ended its turn with an error.
    pub error_tabs: usize,
    /// Tabs whose Assistant needs a sign-in.
    pub needs_auth_tabs: usize,
    /// A tab other than the shown one is working, waiting, failed or finished: worth a look.
    pub background_active: bool,
}

/// How urgent a status is: smaller first.
fn urgency(status: Option<TabStatus>) -> u8 {
    match status {
        Some(TabStatus::Waiting(_)) => 0,
        Some(TabStatus::Working) => 1,
        Some(TabStatus::Error) => 2,
        Some(TabStatus::NeedsAuth) => 3,
        Some(TabStatus::Done) => 4,
        None => 5,
    }
}

pub(crate) fn assistant_overview(app: &SolveApp) -> AssistantOverview {
    let mut overview = AssistantOverview::default();
    if !shown(app) {
        return overview;
    }
    let locale = solidcraft_ui_text::Locale::for_language(&app.preferences.language);
    for (index, status) in tab_statuses(app).into_iter().enumerate() {
        let active = index == app.docs.active;
        if status.is_none() && !active {
            continue;
        }
        let (session, chat) = if active {
            (&app.session, &app.agent_chat)
        } else if let Some(slot) = app.docs.slot(index) {
            (&slot.session, &slot.agent_chat)
        } else {
            continue;
        };
        match status {
            Some(TabStatus::Waiting(n)) => overview.waiting_total += n,
            Some(TabStatus::Working) => overview.busy_tabs += 1,
            Some(TabStatus::Done) => overview.unread_done_tabs += 1,
            Some(TabStatus::Error) => overview.error_tabs += 1,
            Some(TabStatus::NeedsAuth) => overview.needs_auth_tabs += 1,
            None => {}
        }
        if !active && matches!(status, Some(TabStatus::Waiting(_) | TabStatus::Working | TabStatus::Error | TabStatus::Done)) {
            overview.background_active = true;
        }
        overview.entries.push(OverviewEntry {
            index,
            // The name as the tab strip shows it, in every locale.
            title: locale.given_name(&crate::documents::tab_name(app, session)),
            active,
            status,
            stage: chat.current_stage().map(str::to_string),
        });
    }
    overview.entries.sort_by_key(|e| (urgency(e.status), e.index));
    overview
}

/// The status in words: the tab's tooltip names it, the overview lists it.
pub(crate) fn tab_status_text(status: TabStatus) -> String {
    match status {
        TabStatus::Waiting(count) => trf("ui.assistant_tab_waiting", &[("count", &count.to_string())]),
        TabStatus::Working => tr("ui.assistant_tab_working").to_string(),
        TabStatus::Error => tr("ui.assistant_tab_error").to_string(),
        TabStatus::NeedsAuth => tr("ui.assistant_tab_needs_auth").to_string(),
        TabStatus::Done => tr("ui.assistant_tab_done").to_string(),
    }
}

/// A tab's tooltip line: "Assistant: Working…".
pub(crate) fn tab_status_tip(status: TabStatus) -> String {
    trf("ui.assistant_tab_tip", &[("status", &tab_status_text(status))])
}

/// The overview's headline count: "2 Assistants working".
pub(crate) fn busy_text(count: usize) -> String {
    trf("ui.assistant_overview_busy", &[("count", &count.to_string())])
}
