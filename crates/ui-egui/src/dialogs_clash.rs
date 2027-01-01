//! Deciding on what the Interference window lists (#39281): the pair selected in the list, what
//! was decided about it and what changed since, the buttons that accept it, mark it to fix or
//! leave it open, and Save check. In a design that keeps decisions or a saved check, the list is
//! grouped by what needs attention ([`groups`]). The check itself, and the list of a design that
//! keeps neither, are in `dialogs_assembly.rs`.

use serde_json::{Value, json};
use solidcraft_ui_intent::form::{ResultGroup, ResultRow, ResultSeverity};

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::tool_form::{Control, Field};

/// What the window keeps for its decisions beside the check's reply.
#[derive(Clone, Debug, Default)]
pub struct Decide {
    /// The pair selected, by its bodies' names: a decision runs the check again, which can list
    /// the pair in another place. With it, how many pairs of the same names are before it: a body
    /// that took the name of a deleted one is listed beside the pair of that one.
    pair: Option<(String, String, usize)>,
    /// Why, as typed for the next decision.
    reason: String,
    /// The list is to scroll to the pair: a decision selected it.
    pub reveal: bool,
    /// The clearance the check listed ran with (mm): a decision and a saved check take the same.
    pub clearance: f64,
}

/// What the list says of a pair, in the order of the groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    New,
    Changed,
    Open,
    ToFix,
    Accepted,
    Fixed,
    NotChecked,
}

impl State {
    const ALL: [State; 7] = [State::New, State::Changed, State::Open, State::ToFix, State::Accepted, State::Fixed, State::NotChecked];

    /// The state as `inspect.clearance` names it.
    fn id(self) -> &'static str {
        match self {
            State::New => "new",
            State::Changed => "changed",
            State::Open => "open",
            State::ToFix => "to_fix",
            State::Accepted => "accepted",
            State::Fixed => "fixed",
            State::NotChecked => "not_checked",
        }
    }

    fn of(id: &Value) -> Option<State> {
        State::ALL.into_iter().find(|s| id.as_str() == Some(s.id()))
    }

    fn label(self) -> &'static str {
        match self {
            State::New => tr!("dialog.clash_new"),
            State::Changed => tr!("dialog.clash_changed"),
            State::Open => tr!("dialog.clash_open"),
            State::ToFix => tr!("dialog.clash_to_fix"),
            State::Accepted => tr!("dialog.clash_accepted"),
            State::Fixed => tr!("dialog.clash_fixed"),
            State::NotChecked => tr!("dialog.clash_not_checked"),
        }
    }
}

/// A pair in an `inspect.clearance` reply.
#[derive(Clone, Copy, Debug)]
pub struct Pair<'r> {
    pub a: &'r str,
    pub b: &'r str,
    state: State,
    /// Its row in the reply.
    row: &'r Value,
    /// The list of the reply that has it.
    key: &'static str,
}

/// The pairs a reply lists: the overlaps, the ones too close and the ones meant to meet, then in a
/// design that keeps decisions ([`kept`]) the ones fixed and not checked. A pair's place here is
/// what its row picks.
pub fn pairs(r: &Value, kept: bool) -> Vec<Pair<'_>> {
    fn rows<'r>(from: &'r Value, key: &'static str) -> impl Iterator<Item = (&'static str, &'r Value)> {
        from[key].as_array().into_iter().flatten().map(move |row| (key, row))
    }
    let review = if kept { &r["review"] } else { &Value::Null };
    // A mesh body has no second one, and is in the check's own list only.
    let alone = rows(r, "unchecked").filter(|(_, row)| kept && row["b"].is_null());
    rows(r, "overlaps")
        .chain(rows(r, "near"))
        .chain(rows(r, "intended"))
        .chain(rows(review, "fixed"))
        .chain(rows(review, "not_checked"))
        .chain(alone)
        .map(|(key, row)| {
            let session = for_session_only(row);
            let state = match (key, State::of(&row["review"]["state"])) {
                ("fixed", _) => State::Fixed,
                ("not_checked" | "unchecked", _) => State::NotChecked,
                // The design has no decision on it to compare with, or to change here.
                ("intended", _) if session => State::Accepted,
                ("intended", None) => State::Accepted,
                (_, state) => state.unwrap_or(State::New),
            };
            let name = |k: &str| row[k].as_str().unwrap_or_default();
            Pair { a: name("a"), b: name("b"), state, row, key }
        })
        .collect()
}

/// Whether the pair of a row is meant to meet for this session only: the design holds no decision
/// on it.
pub fn for_session_only(row: &Value) -> bool {
    row["session"].as_bool() == Some(true) && row["saved"].is_null() && row["review"]["decision"].is_null()
}

impl Pair<'_> {
    /// Whether its bodies are called `a` and `b`, in either order.
    fn is_named(&self, a: &str, b: &str) -> bool {
        [(self.a, self.b), (self.b, self.a)].contains(&(a, b))
    }

    pub fn label(&self) -> String {
        if self.b.is_empty() { self.a.to_owned() } else { format!("{} · {}", self.a, self.b) }
    }

    /// Whether it is another clash than the one decided on or saved.
    pub fn changed(&self) -> bool {
        self.state == State::Changed
    }

    /// Whether it waits for a decision: nobody made one on it as it is now.
    fn undecided(&self) -> bool {
        let new = matches!(self.state, State::New | State::Changed) || (self.state == State::Open && self.decision().is_none());
        new && self.decidable()
    }

    /// Whether the pair clashes or is too close now, so that something can be decided about it.
    /// One meant to meet for this session only has nothing saved to decide on.
    fn decidable(&self) -> bool {
        match self.key {
            "overlaps" | "near" => true,
            "intended" => !self.row["saved"].is_null() || self.decision().is_some(),
            _ => false,
        }
    }

    /// The overlap or gap it had when it was decided on or saved.
    fn was(&self) -> &Value {
        if matches!(self.key, "fixed" | "not_checked") { &self.row["was"] } else { &self.row["review"]["was"] }
    }

    /// What was decided about the pair, and why.
    fn decision(&self) -> Option<(State, &str)> {
        let from = if matches!(self.key, "fixed" | "not_checked") { self.row } else { &self.row["review"] };
        Some((State::of(&from["decision"])?, from["reason"].as_str().map(str::trim).unwrap_or_default()))
    }

    /// What became of the pair since it was decided on or saved, and what it was then.
    fn change(&self, app: &SolveApp) -> Option<String> {
        let was = measure(app, self.was());
        let (became, was) = match self.state {
            State::Changed => {
                let moved =
                    self.row["review"]["moved_mm"].as_f64().map(|by| tr!("dialog.clash_moved", distance = &crate::prefs::show_mm(app, by, 1)));
                // The same volume at another place says nothing more.
                let was = was.filter(|was| moved.is_none() || measure(app, self.row).as_ref() != Some(was));
                (moved, was)
            }
            State::Fixed => {
                let gone: Vec<&str> = self.row["gone"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                ((!gone.is_empty()).then(|| tr!("dialog.clash_gone", bodies = &gone.join(", "))), was)
            }
            State::NotChecked => (self.row["why"].as_str().or_else(|| self.row["reason"].as_str()).map(str::to_owned), was),
            _ => return None,
        };
        let parts: Vec<String> = became.into_iter().chain(was.map(|was| tr!("dialog.clash_was", value = &was))).collect();
        (!parts.is_empty()).then(|| parts.join(" · "))
    }

    /// The line under the pair's row: what changed, then what was decided and why.
    fn note(&self, app: &SolveApp) -> Option<String> {
        let decided = self.decision().and_then(|(decision, why)| match (decision == self.state, why.is_empty()) {
            // The group says what was decided.
            (true, true) => None,
            (true, false) => Some(why.to_owned()),
            (false, _) => Some(decided(decision, why)),
        });
        let session = (self.key == "intended" && decided.is_none()).then(|| self.row["reason"].as_str().unwrap_or_default().to_owned());
        let parts: Vec<String> = self.change(app).into_iter().chain(decided).chain(session).filter(|s| !s.is_empty()).collect();
        (!parts.is_empty()).then(|| parts.join(" · "))
    }

    fn row(&self, app: &SolveApp, pick: usize) -> ResultRow {
        // A pair that is clear or was not measured has none; its note says what it was.
        let value = measure(app, self.row).unwrap_or_default();
        let severity = match (self.state, self.row["volume_mm3"].is_number()) {
            (State::Accepted | State::Fixed, _) => ResultSeverity::Normal,
            (State::NotChecked, _) | (_, false) => ResultSeverity::Warning,
            (_, true) => ResultSeverity::Error,
        };
        ResultRow { label: self.label(), help: value.clone(), value, note: self.note(app), severity: Some(severity), pick: Some(pick) }
    }
}

/// A decision and why, as text.
fn decided(decision: State, why: &str) -> String {
    if why.is_empty() { decision.label().to_owned() } else { tr!("dialog.clash_decided", state = decision.label(), text = why) }
}

/// The volume two bodies share or the gap between them, in the design's unit.
fn measure(app: &SolveApp, v: &Value) -> Option<String> {
    let volume = v["volume_mm3"].as_f64().map(|n| crate::prefs::show_mm(app, n, 3));
    volume.or_else(|| v["distance_mm"].as_f64().map(|n| crate::prefs::show_mm(app, n, 1)))
}

/// Whether the design keeps decisions on clashes or a saved check, so that the list says what
/// became of each pair.
pub fn kept(app: &SolveApp) -> bool {
    let assembly = &app.session.doc.assembly;
    !assembly.intended_contacts.is_empty() || !assembly.clash_review.is_empty()
}

/// The clearance the window starts with: the saved check's, so that Compute compares like with like.
pub fn first_clearance(doc: &solidcraft_engine::doc::Document) -> String {
    match &doc.assembly.clash_review.check {
        Some(check) if check.clearance.is_finite() && check.clearance > 0.0 => crate::length_input::model(doc, check.clearance),
        _ => "0".into(),
    }
}

/// The list of a design that keeps decisions: a group for each state that has pairs, the accepted
/// ones closed.
pub fn groups(app: &SolveApp, pairs: &[Pair<'_>]) -> Vec<ResultGroup> {
    let group = |state: State| {
        let rows: Vec<ResultRow> = pairs.iter().enumerate().filter(|(_, p)| p.state == state).map(|(i, p)| p.row(app, i)).collect();
        let (key, label) = (format!("clash_{}", state.id()), state.label().to_owned());
        ResultGroup { key, label, rows, folded: state == State::Accepted, severity: ResultSeverity::Normal }
    };
    State::ALL.into_iter().map(group).filter(|g| !g.rows.is_empty()).collect()
}

/// What the check was compared with, above the list.
pub fn compared_with(app: &SolveApp, host: &mut impl ToolBody, r: &Value) {
    let text = match r["review"]["compared_with"]["clearance"].as_f64() {
        Some(clearance) => tr!("dialog.clash_compared", clearance = &crate::prefs::show_mm(app, clearance, 1)),
        None => tr!("dialog.clash_no_saved_check").to_owned(),
    };
    host.show([Field::hint("clash_compared", &text)]);
    // A check saved with these leaves clashes out of its list, so the window's says so as well.
    let saved = &r["review"]["compared_with"];
    let skip = saved["skip_within"].as_str().map(|within| format!("skip_within: {within}"));
    let threads = (saved["ignore_thread_engagement"] == true).then(|| "ignore_thread_engagement".to_owned());
    let least = saved["min_volume"].as_f64().filter(|v| *v > 0.01).map(|v| format!("min_volume: {}", crate::prefs::show_mm(app, v, 3)));
    let settings: Vec<String> = skip.into_iter().chain(threads).chain(least).collect();
    if !settings.is_empty() {
        host.show([Field::hint("clash_left_out", &tr!("dialog.clash_left_out", settings = &settings.join(", ")))]);
    }
}

/// The places of `pairs` in the order the list has them.
fn in_order<'p>(pairs: &'p [Pair<'_>]) -> impl Iterator<Item = usize> + 'p {
    State::ALL.into_iter().flat_map(move |state| pairs.iter().enumerate().filter(move |(_, p)| p.state == state).map(|(i, _)| i))
}

impl Decide {
    /// The place of the selected pair in `pairs`: the first of the list until one is picked, not one
    /// of the closed group while another is shown.
    pub fn picked(&self, pairs: &[Pair<'_>]) -> Option<usize> {
        let shown = |i: &usize| pairs.get(*i).is_some_and(|p| p.state != State::Accepted);
        self.found(pairs).or_else(|| in_order(pairs).find(shown)).or_else(|| in_order(pairs).next())
    }

    /// The place of the pair picked, while the list has it.
    fn found(&self, pairs: &[Pair<'_>]) -> Option<usize> {
        let (a, b, nth) = self.pair.as_ref()?;
        pairs.iter().enumerate().filter(|(_, p)| p.is_named(a, b)).nth(*nth).map(|(i, _)| i)
    }

    /// Drops the pair picked when a new check does not list it, and what was typed about it: the
    /// first of the list is selected then, and the reason is not one for that.
    pub fn forget_gone(&mut self, pairs: &[Pair<'_>]) {
        if self.pair.is_some() && self.found(pairs).is_none() {
            self.pair = None;
            self.reason.clear();
        }
    }

    /// Select the next pair nobody decided on after the one at `done`, from the top again behind the
    /// last one; without one, that one stays selected.
    fn advance(&mut self, pairs: &[Pair<'_>], done: usize) {
        let listed: Vec<usize> = in_order(pairs).collect();
        let (before, after) = listed.split_at(listed.iter().position(|i| *i == done).unwrap_or(0));
        let next = after.iter().chain(before).copied().find(|&i| i != done && pairs.get(i).is_some_and(Pair::undecided));
        self.pick(pairs, next.unwrap_or(done));
    }

    /// Select the pair at `at`.
    pub fn pick(&mut self, pairs: &[Pair<'_>], at: usize) {
        self.pair = pairs.get(at).map(|p| {
            let before = pairs.iter().take(at).filter(|q| q.is_named(p.a, p.b)).count();
            (p.a.to_owned(), p.b.to_owned(), before)
        });
    }

    /// The controls under the list: what is known of the selected pair, the decision on it, and
    /// Save check (`whole`: the check was of every body). Each is a command and one undo step.
    /// True when one ran: the check is then out of date.
    pub fn show(&mut self, app: &mut SolveApp, host: &mut impl ToolBody, pairs: &[Pair<'_>], whole: bool) -> bool {
        let mut ran = self.picked(pairs).is_some_and(|at| self.decide(app, host, pairs, at));
        let mut save = false;
        host.show([Field::action("clash_save_check", tr!("dialog.clash_save_check"), whole, &mut save)]);
        if !whole {
            host.show([Field::hint("clash_save_check_whole", tr!("dialog.clash_save_check_whole"))]);
        }
        if save {
            ran |= self.save_check(app);
        }
        ran
    }

    fn save_check(&self, app: &mut SolveApp) -> bool {
        match app.run("assembly.clash_review.save_check", json!({ "clearance": self.clearance })) {
            Ok(r) => {
                app.set_status(tr!("dialog.clash_check_saved", count = &r["check"]["findings"].as_u64().unwrap_or(0).to_string()), false);
                true
            }
            Err(e) => {
                app.set_status(e.to_string(), true);
                false
            }
        }
    }

    /// The selected pair, at `at`: what changed, what was decided, and the buttons that decide on
    /// it. After a decision the next undecided pair is selected.
    fn decide(&mut self, app: &mut SolveApp, host: &mut impl ToolBody, pairs: &[Pair<'_>], at: usize) -> bool {
        let Some(pair) = pairs.get(at) else { return false };
        let label = pair.label();
        host.show([Field::value("intended_pair", tr!("dialog.intended_pair"), &label)]);
        if let Some(change) = pair.change(app) {
            host.show([if pair.state == State::Fixed { Field::status("clash_change", &change) } else { Field::warning("clash_change", &change) }]);
        }
        let decision = pair.decision();
        if let Some((state, why)) = decision {
            host.show([Field::value("clash_decision", tr!("dialog.clash_decision"), &decided(state, why))]);
        }
        let saved = &pair.row["saved"];
        let session = pair.row["session"].as_bool() == Some(true);
        if session {
            // The reason given for the session. A contact saved too has its own, in the decision above.
            let why = pair.row["reason"].as_str().unwrap_or_default();
            host.show([Field::value("intended_saved_reason", tr!("dialog.intended_reason"), why)]);
            // Meant to meet for this session (`inspect.interference`): when a contact is saved too,
            // Unmark removes that one only.
            let (id, text) = if saved.is_null() {
                ("intended_session", tr!("dialog.intended_session"))
            } else {
                ("intended_session_too", tr!("dialog.intended_session_too"))
            };
            host.show([Field::hint(id, text)]);
        }
        if !pair.decidable() {
            return false;
        }
        let mut run: Option<(&str, Value, String)> = None;
        if let Some((a, b)) = side(&saved["a"]).zip(side(&saved["b"])) {
            // A side that is an occurrence means every body under it, and Unmark removes the whole
            // contact: say which, before it is pressed.
            if a.is_u64() || b.is_u64() {
                let contact = format!("{} · {}", name(app, a), name(app, b));
                host.show([Field::hint("intended_unmark_scope", &tr!("dialog.intended_unmark_scope", contact = &contact))]);
            }
            let mut unmark = false;
            host.show([Field::action("intended_unmark", tr!("dialog.intended_unmark"), true, &mut unmark)]);
            if unmark {
                run = Some(("assembly.intended_contact.remove", json!({ "a": a, "b": b }), String::new()));
            }
        }
        host.show([Field::text("clash_reason", tr!("dialog.clash_reason"), &mut self.reason, tr!("dialog.clash_reason_hint"))]);
        if self.pair.is_none() && !self.reason.is_empty() {
            // Typed about this pair, also when a new check lists another one first.
            self.pick(pairs, at);
        }
        let typed = self.reason.trim();
        // The same decision again needs no new reason; it takes over the values the pair has now.
        let reason = |to: State| match decision {
            Some((state, why)) if state == to && typed.is_empty() => why,
            _ => typed,
        };
        let mut choices = [State::Accepted, State::ToFix, State::Open].map(|to| {
            let news = !typed.is_empty() || pair.state == State::Changed || decision.is_none_or(|(state, _)| state != to);
            (to, news && (to != State::Accepted || !reason(to).is_empty()), false)
        });
        let buttons = choices.iter_mut().map(|(to, ready, clicked)| match to {
            State::Accepted => ("dialog:button:clash_accept", tr!("dialog.clash_accept"), *ready, clicked),
            State::ToFix => ("dialog:button:clash_to_fix", tr!("dialog.clash_to_fix"), *ready, clicked),
            _ => ("dialog:button:clash_open", tr!("dialog.clash_open"), *ready, clicked),
        });
        host.show([Field::control("clash_decide", Control::Actions { buttons: buttons.collect() })]);
        if let Some((to, ..)) = choices.into_iter().find(|(.., clicked)| *clicked) {
            let mut p = json!({ "a": pair.a, "b": pair.b, "state": to.id(), "clearance": self.clearance });
            if !reason(to).is_empty() {
                p["reason"] = json!(reason(to));
            }
            run = Some(("assembly.clash_review.set", p, tr!("dialog.clash_decided", state = to.label(), text = &label)));
        }
        let Some((command, p, done)) = run else { return false };
        match app.run(command, p) {
            Ok(_) => {
                if done.is_empty() {
                    self.pick(pairs, at);
                } else {
                    app.set_status(done, false);
                    self.advance(pairs, at);
                }
                self.reason.clear();
                self.reveal = true;
                true
            }
            Err(e) => {
                app.set_status(e.to_string(), true);
                false
            }
        }
    }
}

/// A saved side as `assembly.intended_contact.remove` takes it: the body's name or the occurrence's id.
fn side(v: &Value) -> Option<&Value> {
    v.get("body").or_else(|| v.get("occurrence")).or_else(|| v.get("gone_body"))
}

/// A saved side's name.
fn name(app: &SolveApp, side: &Value) -> String {
    match side.as_u64() {
        Some(id) => app.session.doc.occurrences.iter().find(|o| o.id == id).map_or_else(|| id.to_string(), |o| o.name.clone()),
        None => side.as_str().unwrap_or_default().to_owned(),
    }
}
