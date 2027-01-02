use super::command_catalog::CatalogCommand;
use crate::SolveApp;
use crate::shortcut_box::{self, DesignRow, DesignTarget, MAX_RESULTS};
use crate::ui_intent::*;
use serde_json::Value;
use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;

/// `text` as it is searched: lower case, and Latin and Greek letters without their accents, so
/// that "zmenit" finds "Změnit". Other scripts keep their marks, which make other letters.
pub(crate) fn fold(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    let mut out = String::with_capacity(text.len());
    // Whether a mark that follows sits on a Latin or Greek letter.
    let mut accented = false;
    // Composed first, so that a letter typed as two code points is the same letter.
    for c in text.chars().flat_map(char::to_lowercase).nfc() {
        match c {
            '\u{300}'..='\u{36f}' if accented => {}
            // Latin and Greek.
            '\0'..='\u{24f}' | '\u{370}'..='\u{3ff}' | '\u{1e00}'..='\u{1fff}' => {
                accented = c.is_alphabetic();
                for d in std::iter::once(c).nfd().filter(|d| !matches!(d, '\u{300}'..='\u{36f}')) {
                    match d {
                        // Letters with no accent to take off, typed like this on an English keyboard.
                        'ı' => out.push('i'),
                        'ł' => out.push('l'),
                        'ø' => out.push('o'),
                        'đ' => out.push('d'),
                        'ß' => out.push_str("ss"),
                        'œ' => out.push_str("oe"),
                        'æ' => out.push_str("ae"),
                        'ς' => out.push('σ'),
                        d => out.push(d),
                    }
                }
            }
            c => {
                accented = false;
                // Russian is commonly typed with е for ё.
                out.push(if c == 'ё' { 'е' } else { c });
            }
        }
    }
    out
}

/// How well `q` matches `s` (0 = not at all): a prefix beats a word start beats a substring
/// beats the letters in order with gaps. Case and accents don't count ([`fold`]).
pub fn score(q: &str, s: &str) -> u32 {
    if q.is_empty() {
        return 1;
    }
    let (q, s) = (fold(q), fold(s));
    let q = q.as_str();
    if s.starts_with(q) {
        return 1000 - s.len().min(500) as u32;
    }
    if s.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(q)) {
        return 800;
    }
    if s.contains(q) {
        return 600;
    }
    // Letters in order: fewer gaps score higher.
    let mut gaps = 0u32;
    let mut it = s.chars();
    let mut last_hit = true;
    for qc in q.chars() {
        let mut found = false;
        for c in it.by_ref() {
            if c == qc {
                found = true;
                break;
            }
            if last_hit {
                gaps += 1;
            }
            last_hit = false;
        }
        if !found {
            return 0;
        }
        last_hit = true;
    }
    300u32.saturating_sub(gaps * 20).max(10)
}

/// Words people look for a command by that its name doesn't hold (file formats, what it is for).
fn keywords(id: &str) -> &'static str {
    match id {
        "file.save_mesh" => "export stl 3mf mesh 3d print printing slicer",
        "file.export" => "export stl 3mf obj step urdf sdf gazebo mjcf mujoco mesh 3d print",
        "file.export_step" => "stp cad",
        "file.export_stl" | "file.export_3mf" => "mesh 3d print printing",
        "file.export_obj" => "mesh",
        "file.export_urdf" | "file.export_urdf_options" => "robot ros simulation",
        "file.export_sdf" => "gazebo model simulation world texture",
        "file.export_mjcf" => "mujoco robot simulation",
        "sketch.arc.tangent" => "tangentialbogen",
        "sketch.rectangle.rounded" => "abgerundetes rechteck",
        "sketch.constraint.tangent" => "g1 tangency continuity smooth",
        "sketch.constraint.curvature" => "g2 curvature continuity smooth",
        "sketch.blend_curve" => "g1 g2 g3 g4 continuity tangent curvature bridge",
        "solid.combine" => "boolean union unite merge join subtract difference cut intersect",
        "solid.fillet" => "g1 g2 continuity curvature blend round",
        "timeline.group" => "group features folder history timeline",
        "timeline.move_to_group" => "group features folder history timeline",
        "timeline.rename_group" | "timeline.ungroup" => "group features folder history timeline",
        "view.quick_measure" => "quickmeasure measure on selection edge length automatic measurements",
        _ => "",
    }
}

/// How well `q` matches a command's `keywords`: every word of the query starts a keyword.
fn keyword_score(q: &str, keywords: &str) -> u32 {
    if keywords.is_empty() || q.is_empty() {
        return 0;
    }
    let words = || keywords.split_whitespace();
    if q.split_whitespace().all(|w| words().any(|k| k.starts_with(w))) { 700 } else { 0 }
}

/// Longer queries need a contiguous match or a close spelling, not just scattered letters.
pub(crate) fn command_score(q: &str, label: &str) -> u32 {
    let (q, label) = (fold(q), fold(label));
    let (q, label) = (q.as_str(), label.as_str());
    let rank = score(q, label);
    let len = q.chars().count();
    if rank >= 500 || len <= 3 {
        return rank;
    }
    if len > 32 {
        return 0;
    }
    let q: Vec<_> = q.chars().collect();
    if label.split(|c: char| !c.is_alphanumeric()).any(|word| word.chars().count().abs_diff(len) <= 1 && edit_distance(&q, word) == 1) {
        450
    } else {
        0
    }
}

/// A row of the box: the command id, its label, its icon, and where it lives on the toolbar
/// (tab, panel; `None` off the toolbar), in the current language.
pub type SearchMatch = (&'static str, &'static str, &'static str, Option<(&'static str, &'static str)>);

fn available_in_workspace(app: &SolveApp, id: &str) -> bool {
    if crate::drawing_workspace::active(app) { crate::drawing_workspace::runs_on_sheet(id) } else { !id.starts_with("drawing.") }
}

/// Commands matching `q`, best first. With an empty query, recent commands come first, then
/// everything by name.
///
/// The query matches the label, tab and panel in the current language and in English, and the
/// id, so a name typed in either language, or an id, finds the command in every language.
fn ranked(app: &SolveApp, q: &str) -> Vec<(CatalogCommand, SearchMatch)> {
    let q = q.trim().to_lowercase();
    // The window refreshes the left-out commands once per revision (`refresh_hidden`); a caller
    // without it (a test, the control channel) works them out here.
    let hidden = match &app.sbox.hidden {
        Some((revision, hidden)) if *revision == app.session.revision => hidden.clone(),
        _ => crate::shortcut_box::hidden_now(app),
    };
    let drawing = crate::drawing_workspace::active(app);
    // A drawing tool with both a ribbon entry and a command is listed once; its exact id still
    // finds the other one.
    let listed_beside = |id: &str| {
        drawing
            && (crate::drawing_workspace::ribbon_entry(id).is_some()
                || crate::drawing_workspace::command_of_idle_entry(id).is_some_and(|command| !hidden.contains(command)))
    };
    let include = |c: &solidcraft_engine::CommandSpec| {
        !crate::workspace::AGENT_ONLY.contains(&c.id)
            && available_in_workspace(app, c.id)
            && (c.id == q || (!hidden.contains(c.id) && !listed_beside(c.id)))
    };
    // Whether a command can run is read live at every call; only the scoring and the sort are
    // reused, while everything they read is unchanged.
    let commands: Vec<_> = CatalogCommand::matching(app, include).collect();
    let ranking = match app.sbox.ranking.take() {
        Some(ranking) if ranking.fits(&q, &app.sbox.recent, &commands) => ranking,
        _ => Ranking::new(q, &app.sbox.recent, &commands),
    };
    let mut commands: Vec<_> = commands.into_iter().map(Some).collect();
    let rows = ranking.order.iter().filter_map(|&(at, row)| Some((commands.get_mut(at)?.take()?, row))).collect();
    *app.sbox.ranking.borrow_mut() = Some(ranking);
    rows
}

/// What the score and the row of a listed command read besides the query, the language and the
/// recent commands: its id, label and icon, and whether it can run now.
type RankedFacts = (&'static str, &'static str, &'static str, bool);

fn ranked_facts(command: &CatalogCommand) -> RankedFacts {
    let info = &command.info;
    (command.spec.id, info.label, info.icon, info.enabled)
}

/// The order of the listed commands for one query, and everything it was worked out from. The
/// open palette asks for it at every frame; scoring every command each time cost a few
/// milliseconds a frame, so it is worked out again only when one of these changes.
pub(crate) struct Ranking {
    query: String,
    /// The labels are translated in this language, or given back as they are when resolved.
    language: &'static str,
    resolved: bool,
    recent: Vec<String>,
    /// The listed commands, in catalog order: those left out, hidden or in another workspace
    /// are not in it, so a change to them shows here too.
    commands: Vec<RankedFacts>,
    /// Positions in `commands`, best first, with their rows.
    order: Vec<(usize, SearchMatch)>,
}

impl Ranking {
    fn new(q: String, recent: &[String], commands: &[CatalogCommand]) -> Self {
        #[cfg(test)]
        super::command_search_tests::RANKINGS.with(|n| n.set(n.get() + 1));
        let mut v: Vec<_> = commands
            .iter()
            .enumerate()
            .filter_map(|(at, command)| {
                let c = command.spec;
                let (home_tab, home_panel) = crate::workspace::destination(c).unwrap_or(("", ""));
                let info = &command.info;
                let (label, tab, panel) = (
                    solidcraft_ui_text::tr_command(c.id, info.label),
                    solidcraft_ui_text::tr_label(crate::workspace::tab_label(home_tab)),
                    solidcraft_ui_text::tr_label(home_panel),
                );
                let place = (!home_tab.is_empty()).then_some((tab, panel));
                let s = command_score(&q, label)
                    .max(command_score(&q, c.label))
                    .max(command_score(&q, info.label))
                    .max(command_score(&q, c.id) * 9 / 10)
                    .max(keyword_score(&q, keywords(c.id)))
                    .max(command_score(&q, tab).max(command_score(&q, home_tab)) / 3)
                    .max(command_score(&q, panel).max(command_score(&q, home_panel)) / 3);
                let recent = recent.iter().position(|r| r == c.id).map_or(0, |i| 2000u32.saturating_sub(i.min(2000) as u32));
                // Commands that can run now come before those that can't. A ribbon entry listed in
                // place of its command ranks as usable, as the command would.
                let stands_in = c.id.strip_suffix(".planned").is_some_and(|command| crate::drawing_workspace::ribbon_entry(command).is_some());
                let usable = if info.enabled || stands_in { 150 } else { 0 };
                let row = (c.id, label, info.icon, place);
                (s > 0).then_some((s + usable + if q.is_empty() { recent } else { recent / 20 }, row, at))
            })
            .collect();
        v.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.1.cmp(b.1.1)));
        Self {
            order: v.into_iter().map(|(_, row, at)| (at, row)).collect(),
            query: q,
            language: solidcraft_ui_text::language(),
            resolved: solidcraft_ui_text::labels_resolved(),
            recent: recent.to_vec(),
            commands: commands.iter().map(ranked_facts).collect(),
        }
    }

    fn fits(&self, q: &str, recent: &[String], commands: &[CatalogCommand]) -> bool {
        self.query == q
            && self.language == solidcraft_ui_text::language()
            && self.resolved == solidcraft_ui_text::labels_resolved()
            && self.recent == recent
            && self.commands.len() == commands.len()
            && self.commands.iter().zip(commands).all(|(facts, command)| *facts == ranked_facts(command))
    }
}

/// Bounded Levenshtein distance also handles transposed/missing letters in a no-match query.
pub(crate) fn edit_distance(q: &[char], label: &str) -> usize {
    let mut prev: Vec<_> = (0..=q.len()).collect();
    for (j, ch) in fold(label).chars().take(128).enumerate() {
        let mut next = vec![j + 1];
        for (i, qc) in q.iter().enumerate() {
            next.push(
                (prev.get(i).copied().unwrap_or(128) + usize::from(ch != *qc))
                    .min(prev.get(i + 1).copied().unwrap_or(128) + 1)
                    .min(next.last().copied().unwrap_or(128) + 1),
            );
        }
        prev = next;
    }
    prev.last().copied().unwrap_or(128)
}

pub fn search(app: &SolveApp, query: &str) -> Vec<SearchMatch> {
    ranked(app, query).into_iter().map(|(_, row)| row).collect()
}

#[derive(Default)]
pub(crate) struct SearchResults {
    pub(crate) commands: Vec<Row>,
    pub(crate) design: Vec<Row>,
    pub(crate) typed: Option<TypedResult>,
}

impl SearchResults {
    pub(crate) fn into_rows(self) -> Vec<Row> {
        let mut rows = self.commands;
        rows.extend(self.design);
        rows.extend(self.typed.map(|r| r.row));
        rows
    }
}

pub(crate) struct TypedResult {
    pub(crate) command: String,
    pub(crate) params: Result<Value, String>,
    pub(crate) row: Row,
}

pub(crate) struct CommandSearch {
    id: ModuleId,
    pub(crate) query: NodeId,
    results: NodeId,
}

impl CommandSearch {
    pub(crate) fn new() -> Result<Self, IdError> {
        let id = ModuleId::new("search")?;
        Ok(Self { query: id.as_node_id().child("query")?, results: id.as_node_id().child("results")?, id })
    }

    pub(crate) fn query_value(&self, app: &SolveApp) -> ValueNode {
        ValueNode {
            label: Some(message("Search commands")),
            ty: ValueType::Search,
            value: ValueData::Search(shortcut_box::bounded(&app.sbox.text)),
            revision: app.sbox.query_revision,
            availability: Availability::Enabled,
            commit: CommitPolicy::OnChange,
            help: None,
        }
    }

    pub(crate) fn tree(&self, field: ValueNode, rows: Vec<Row>) -> Node {
        let results = Collection {
            shape: CollectionShape::List,
            columns: Vec::new(),
            total_rows: rows.len() as u32,
            window: RowWindow { start: 0, rows },
            selection_actions: Vec::new(),
            reorder: None,
            drag: None,
        };
        Node {
            id: self.id.as_node_id().clone(),
            kind: NodeKind::Group {
                purpose: GroupPurpose::Section,
                label: None,
                children: vec![
                    Node { id: self.query.clone(), kind: NodeKind::Value(field), hints: Default::default() },
                    Node { id: self.results.clone(), kind: NodeKind::Collection(results), hints: Default::default() },
                ],
            },
            hints: Default::default(),
        }
    }

    fn row(&self, key: &str, action: Action, cells: Vec<Text>) -> Result<Row, IdError> {
        let row = self.results.child(key)?;
        let run = row.child("run")?;
        Ok(Row {
            id: row,
            depth: 0,
            label: action.label.clone(),
            icon: action.icon.clone(),
            expanded: None,
            selected: false,
            cells,
            badges: Vec::new(),
            availability: action.availability.clone(),
            actions: vec![Node { id: run, kind: NodeKind::Action(action), hints: Hints::default() }],
        })
    }

    pub(crate) fn results(&self, app: &SolveApp, query: &str) -> SearchResults {
        if let Some((id, params)) = shortcut_box::typed(query) {
            let typed = self.typed_row(query, id, &params).map(|row| TypedResult { command: id.into(), params, row });
            SearchResults { typed, ..Default::default() }
        } else {
            SearchResults { commands: self.command_rows(app, query), design: self.design_rows(app, query), typed: None }
        }
    }

    fn typed_row(&self, query: &str, command: &str, params: &Result<Value, String>) -> Option<Row> {
        let spec = solidcraft_engine::find_command(command);
        let canonical = spec.map_or("unknown", |c| c.id);
        let action = Action {
            label: message("search.run"),
            icon: spec.map(|c| IconRef(c.icon.into())),
            action: ActionRef::Command { id: canonical.into(), params: params.as_ref().ok().cloned() },
            availability: match params {
                Ok(_) => Availability::Enabled,
                Err(error) => Availability::Disabled(Text::User(error.clone())),
            },
            checked: None,
            pressed: false,
            busy: false,
            help: None,
            shortcut: None,
        };
        self.row(&typed_key(query, canonical), action, vec![Text::User(command.into())]).ok()
    }

    fn design_rows(&self, app: &SolveApp, query: &str) -> Vec<Row> {
        shortcut_box::design_rows(app, query)
            .into_iter()
            .filter_map(|row| {
                let key = design_key(app.session.uid, &row);
                let (panel, kind) = match &row.target {
                    DesignTarget::Feature(_) => ("feature-edit", "search.feature"),
                    DesignTarget::Parameter(_) => ("parameters", "search.parameter"),
                };
                let action = Action {
                    label: Text::User(row.label),
                    icon: Some(IconRef(row.icon.into())),
                    action: ActionRef::Ui(UiAction::OpenPanel { panel: panel.into() }),
                    availability: Availability::Enabled,
                    checked: None,
                    pressed: false,
                    busy: false,
                    help: None,
                    shortcut: None,
                };
                self.row(&key, action, vec![Text::User(row.detail), message(kind)]).ok()
            })
            .collect()
    }

    /// The desktop also describes the editor's live buffer, so pressing Enter in the
    /// same frame as the final keystroke selects the result for that keystroke.
    fn command_rows(&self, app: &SolveApp, query: &str) -> Vec<Row> {
        let empty = query.trim().is_empty();
        let saved = !app.sbox.recent.is_empty() || !app.sbox.pinned.is_empty();
        let limit = if !empty {
            56
        } else if saved {
            MAX_RESULTS
        } else {
            8
        };
        let overlay = crate::toolbar::state_overlay(app);
        ranked(app, query)
            .into_iter()
            .filter(|(_, row)| !empty || !saved || app.sbox.recent.iter().chain(&app.sbox.pinned).any(|id| id == row.0))
            .take(limit)
            .filter_map(|(command, (id, _, _, place))| {
                let cells = crate::workspace::destination(command.spec)
                    .zip(place)
                    .into_iter()
                    .flat_map(|((tab, panel), (shown_tab, shown_panel))| {
                        [
                            super::command_catalog::label(crate::workspace::tab_label(tab), shown_tab),
                            super::command_catalog::label(panel, shown_panel),
                        ]
                    })
                    .collect();
                self.row(&id.to_ascii_lowercase(), command.action(app, &overlay, false), cells).ok()
            })
            .collect()
    }
}

fn message(key: &str) -> Text {
    Text::Msg { id: MessageId(key.into()), args: Default::default() }
}

fn design_key(uid: u64, row: &DesignRow) -> String {
    match &row.target {
        DesignTarget::Feature(id) => format!("feature:{uid}:{id}"),
        DesignTarget::Parameter(name) => format!("parameter:{uid}:{:x}", Sha256::digest(name.as_bytes())),
    }
}

// Include the submitted text in the identity. A receipt for an earlier set of
// parameters must never submit a subsequently edited command line.
pub(crate) fn typed_key(query: &str, command: &str) -> String {
    format!("typed:{}:{:x}", command.to_ascii_lowercase(), Sha256::digest(query.as_bytes()))
}

/// A scoped batch can change the query before it activates a result. Its command
/// identity is fixed by the path even when that result is absent from the first tree.
pub(crate) fn result_command(path: &str) -> Option<&'static solidcraft_engine::CommandSpec> {
    let key = path.strip_prefix("search/results/")?.strip_suffix("/run")?;
    solidcraft_engine::find_command(key)
}

/// Recover a typed result's exact parameters from the current buffer or a query in
/// this request. A pending result with a different digest cannot execute that line.
pub(crate) fn typed_step<'a>(path: &str, mut queries: impl Iterator<Item = &'a str>) -> Option<Value> {
    let (key, _) = path.strip_prefix("search/results/typed:")?.strip_suffix("/run")?.split_once(':')?;
    let spec = solidcraft_engine::find_command(key)?;
    let params = queries.find_map(|text| {
        let q = shortcut_box::bounded(text);
        let (id, params) = shortcut_box::typed(&q)?;
        (solidcraft_engine::find_command(id)?.id == spec.id && path == format!("search/results/{}/run", typed_key(&q, spec.id)))
            .then(|| params.ok())
            .flatten()
    });
    // An earlier queued producer might supply this exact result. Treat an unknown
    // set of parameters as potentially opening a tab during scoped preflight, and say it is unknown.
    let unread = params.is_none();
    Some(serde_json::json!({"command":spec.id,"params":params.unwrap_or_else(|| serde_json::json!({"new_tab":true})),"unread":unread}))
}

impl Module<SolveApp> for CommandSearch {
    fn id(&self) -> &ModuleId {
        &self.id
    }
    fn role(&self) -> Role {
        Role::CommandSearch
    }
    fn instance(&self) -> InstanceEpoch {
        InstanceEpoch { module: self.id.to_string(), instance: 0 }
    }

    fn describe(&self, app: &SolveApp) -> Node {
        let _language = solidcraft_ui_text::scope(&app.preferences.language);
        let field = self.query_value(app);
        let rows = match &field.value {
            ValueData::Search(q) if app.ui.palette_open => self.results(app, q).into_rows(),
            _ => Vec::new(),
        };
        self.tree(field, rows)
    }

    fn handle(&mut self, app: &mut SolveApp, intent: Intent) -> Outcome {
        match intent.act {
            Act::Set(ValueData::Search(text)) if intent.node == self.query && intent.phase != Phase::Cancel => {
                if !app.ui.palette_open {
                    shortcut_box::open(app, None);
                }
                app.sbox.set_query(shortcut_box::bounded(&text));
            }
            Act::Focus if intent.node == self.query && intent.phase == Phase::Commit => {
                if app.ui.palette_open {
                    app.sbox.focus = true;
                } else {
                    app.start("ui.palette");
                }
            }
            Act::Dismiss if intent.node == *self.id.as_node_id() && intent.phase == Phase::Commit => shortcut_box::close(app),
            Act::Hover(true) if app.ui.palette_open && app.preferences.ribbon_reveal => {
                if let Some(command) = result_command(intent.node.as_str()).filter(|c| crate::workspace::destination(c).is_some()) {
                    shortcut_box::preview(app, app.now, Some(command.id));
                }
            }
            Act::Hover(false) if intent.node == *self.id.as_node_id() => shortcut_box::preview(app, app.now, None),
            Act::Activate if intent.phase == Phase::Commit && app.ui.palette_open => {
                // The runtime has just validated this result against the current query.
                let path = intent.node.as_str();
                if path.starts_with("search/results/typed:") {
                    let line = app.sbox.text.clone();
                    if let Some((id, Ok(_))) = shortcut_box::typed(&line)
                        && let Some(spec) = solidcraft_engine::find_command(id)
                        && path == format!("{}/{}/run", self.results, typed_key(&line, spec.id))
                    {
                        shortcut_box::run_typed(app, &line);
                    }
                } else if path.starts_with("search/results/feature:") || path.starts_with("search/results/parameter:") {
                    let target = shortcut_box::design_rows(app, &app.sbox.text)
                        .into_iter()
                        .find(|row| path == format!("{}/{}/run", self.results, design_key(app.session.uid, row)));
                    if let Some(row) = target {
                        shortcut_box::close(app);
                        match row.target {
                            DesignTarget::Feature(id) => app.edit_feature(id),
                            DesignTarget::Parameter(name) => {
                                app.start("parameters.change");
                                if let Some(dialog) = &mut app.params {
                                    dialog.filter = name;
                                }
                            }
                        }
                    }
                } else if let Some(command) = result_command(path) {
                    let info = crate::render_workspace::interactive_command_info(app, command);
                    if crate::toolbar::can_start(app, &info) {
                        shortcut_box::activate_command(app, command.id);
                    }
                }
            }
            _ => {}
        }
        Outcome::default()
    }
}
