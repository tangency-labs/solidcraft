//! A part read as steps in Rebuild as Timeline (#37827): a card for each with its dimensions, what
//! it stands on and what else it can be, the faces it explains lit while the pointer is on it or
//! it is shown, and the edges of what it made drawn over them.

use solidcraft_engine::schema::timeline_rebuild::{
    DimensionKind, DirectionChoice, EndChoice, NeutralChoice, NeutralFace, PlanStep, ProposedTimeline, StepKind, StepStatus, TimelineChoices,
    TimelineEnd, TimelineRepeats, TimelineStock, TriedEdit,
};
use solidcraft_theme::Tokens;

use super::{Answer, RebuildForm, Row, RowTexts, length};
use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::tool_form::Field;
use cad_values::Vec3;
use egui::Stroke;

/// The step that makes the blank.
pub(super) const STOCK: &str = "stock";
/// What a trial's kept dimensions call the box about the part.
pub(super) const ENVELOPE: &str = "envelope";
/// The most reasons listed for faces that were not read.
const MAX_REASONS: usize = 6;

/// A step's name: its sort and its number, from its id.
pub(super) fn title(id: &str) -> String {
    let (sort, n) = id.rsplit_once('_').unwrap_or((id, ""));
    match sort {
        STOCK => tr!("rebuild_timeline.step_stock").to_string(),
        "base" => tr!("rebuild_timeline.step_base").to_string(),
        "existing" => tr!("rebuild_timeline.step_existing").to_string(),
        "pocket" => tr!("rebuild_timeline.step_pocket", n = n),
        "opening" => tr!("rebuild_timeline.step_opening", n = n),
        "step" => tr!("rebuild_timeline.step_open", n = n),
        "boss" => tr!("rebuild_timeline.step_boss", n = n),
        "hole" => tr!("rebuild_timeline.step_hole", n = n),
        "fillet" => tr!("rebuild_timeline.step_fillet", n = n),
        "chamfer" => tr!("rebuild_timeline.step_chamfer", n = n),
        "pattern" => tr!("rebuild_timeline.step_pattern", n = n),
        "mirror" => tr!("rebuild_timeline.step_mirror", n = n),
        "draft" => tr!("rebuild_timeline.step_draft", n = n),
        "shell" => tr!("rebuild_timeline.step_shell", n = n),
        "rib" => tr!("rebuild_timeline.step_rib", n = n),
        "web" => tr!("rebuild_timeline.step_web", n = n),
        _ => id.to_owned(),
    }
}

/// The name of a step's dimension, with a number where the step has more of its kind.
pub(super) fn own_label(row: &Row) -> String {
    let own = row.step.as_ref().and_then(|s| row.id.strip_prefix(s.as_str())).unwrap_or_default();
    let n = own.rsplit('_').next().filter(|n| n.parse::<usize>().is_ok());
    let name = match row.kind {
        DimensionKind::Bore | DimensionKind::Diameter => tr!("rebuild_timeline.own_diameter"),
        DimensionKind::Width => tr!("rebuild_timeline.own_width"),
        DimensionKind::Height | DimensionKind::BossHeight => tr!("rebuild_timeline.own_height"),
        DimensionKind::Corner | DimensionKind::Fillet => tr!("rebuild_timeline.own_radius"),
        DimensionKind::CutX | DimensionKind::BossX | DimensionKind::HoleX | DimensionKind::CornerX | DimensionKind::PointX | DimensionKind::RibX => {
            tr!("rebuild_timeline.own_x")
        }
        DimensionKind::CutY | DimensionKind::BossY | DimensionKind::HoleY | DimensionKind::CornerY | DimensionKind::PointY | DimensionKind::RibY => {
            tr!("rebuild_timeline.own_y")
        }
        DimensionKind::Depth | DimensionKind::CutDepth | DimensionKind::HoleDepth => tr!("rebuild_timeline.depth"),
        DimensionKind::CutLevel | DimensionKind::RibLevel => tr!("rebuild_timeline.own_level"),
        DimensionKind::DraftAngle => tr!("ui.angle"),
        DimensionKind::RibDraft => tr!("ui.rib.draft_angle"),
        DimensionKind::ShellThickness | DimensionKind::RibThickness => tr!("ui.thickness"),
        DimensionKind::RibEnd => tr!("rebuild_timeline.own_end"),
        DimensionKind::SeatDiameter => tr!("rebuild_timeline.own_seat"),
        DimensionKind::SeatDepth => tr!("rebuild_timeline.own_seat_depth"),
        DimensionKind::Chamfer => tr!("rebuild_timeline.own_setback"),
        DimensionKind::Spacing => tr!("rebuild_timeline.own_spacing"),
        DimensionKind::CircleDiameter => tr!("rebuild_timeline.own_circle"),
        DimensionKind::Wall => tr!("rebuild_timeline.own_wall"),
        _ => tr!("rebuild_timeline.own_value"),
    };
    n.map_or_else(|| name.to_string(), |n| format!("{name} {n}"))
}

/// Whether the plan goes on from features of the design.
pub(super) fn kept(steps: &[PlanStep]) -> bool {
    steps.iter().any(|s| s.status == StepStatus::Read)
}

/// A side by the axis it looks along, else by its direction.
fn side(out: [f64; 3]) -> String {
    let axis = out.iter().zip(["X", "Y", "Z"]).find(|(v, _)| v.abs() > 1.0 - 1e-6);
    axis.map_or_else(|| out.map(|v| format!("{v:.2}")).join(", "), |(v, name)| format!("{}{name}", if *v > 0.0 { "+" } else { "-" }))
}

/// Every side a step can be cut from, in the same order whichever it is cut from now.
fn sides(step: &PlanStep) -> Vec<[f64; 3]> {
    let mut all: Vec<[f64; 3]> = step.out.into_iter().chain(step.directions.iter().copied()).collect();
    all.sort_by(|a, b| b.iter().zip(a).map(|(b, a)| b.total_cmp(a)).find(|o| o.is_ne()).unwrap_or(std::cmp::Ordering::Equal));
    all
}

fn of<'a>(list: Option<&'a Vec<usize>>, step: &PlanStep) -> Option<&'a usize> {
    list.into_iter().flatten().find(|f| step.faces.contains(f))
}

/// `choice` for `step` in place of what was chosen for it before.
fn chosen<T>(list: &mut Option<Vec<T>>, step: &PlanStep, face: impl Fn(&T) -> usize, choice: Option<T>) {
    let all = list.get_or_insert_default();
    all.retain(|c| !step.faces.contains(&face(c)));
    all.extend(choice);
    if all.is_empty() {
        *list = None;
    }
}

/// A step's card while it is shown.
pub(super) struct Card {
    id: String,
    title: String,
    /// What makes it, or that nothing does.
    made: String,
    needs: Option<String>,
    problem: Option<String>,
    sides: Vec<String>,
    /// Which way the walls of a draft lean.
    pub(super) leans: Option<String>,
    /// Where they can keep their sizes, or do where that is one place.
    pub(super) neutrals: Vec<String>,
    /// How many faces a shell is open at.
    pub(super) open: Option<String>,
    /// The fields' ids: the card, what makes it, what it stands on, what is wrong with it, Show in
    /// the view, Ends, From, Early, Leave, Direction, Neutral plane and Open faces.
    ids: [String; 12],
    over: bool,
    shown: bool,
    end: usize,
    side: usize,
    pub(super) neutral: usize,
    early: bool,
    leave: bool,
}

impl Card {
    pub(super) fn of(app: &SolveApp, form: &RebuildForm, answer: Option<&Answer>, step: &PlanStep) -> Card {
        let made = match step.status {
            StepStatus::Base => tr!("rebuild_timeline.status_base").to_string(),
            StepStatus::Read => tr!("rebuild_timeline.status_read").to_string(),
            StepStatus::Inferred => {
                let names = step.commands.iter().filter(|c| c.command == "sketch.create" || !c.command.starts_with("sketch."));
                names.map(|c| crate::command_label(&c.command)).collect::<Vec<_>>().join(", ")
            }
        };
        let needs = (!step.needs.is_empty()).then(|| step.needs.iter().map(|n| title(n)).collect::<Vec<_>>().join(", "));
        let ways = sides(step);
        let may_be = if step.neutrals.is_empty() { step.neutral.as_slice() } else { &step.neutrals };
        Card {
            id: step.id.clone(),
            title: title(&step.id),
            made,
            needs,
            problem: answer.and_then(|a| problem(a, step)),
            side: step.out.and_then(|out| ways.iter().position(|w| *w == out)).unwrap_or(0),
            sides: ways.into_iter().map(side).collect(),
            leans: step.out.filter(|_| step.kind == StepKind::Draft).map(side),
            neutral: may_be.iter().position(|n| step.neutral.as_ref() == Some(n)).unwrap_or(0),
            neutrals: may_be.iter().map(|n| length(app, n.at_mm)).collect(),
            open: (!step.open.is_empty()).then(|| step.open.len().to_string()),
            ids: ["", "_made", "_needs", "_problem", "_show", "_ends", "_from", "_early", "_leave", "_direction", "_neutral", "_open"]
                .map(|what| format!("rebuild_step{what}_{}", step.id)),
            over: false,
            shown: form.step.as_ref() == Some(&step.id),
            end: usize::from(step.end == Some(TimelineEnd::Distance)),
            early: of(form.choices.first.as_ref(), step).is_some(),
            leave: false,
        }
    }

    fn show(&mut self, host: &mut impl ToolBody, app: &SolveApp, step: &PlanStep, rows: &mut [&mut Row]) -> bool {
        let texts: Vec<RowTexts> = rows.iter().map(|r| RowTexts::of(app, r)).collect();
        let ends = [tr!("rebuild_timeline.end_through"), tr!("rebuild_timeline.end_distance")];
        let sides: Vec<&str> = self.sides.iter().map(String::as_str).collect();
        let places: Vec<&str> = self.neutrals.iter().map(String::as_str).collect();
        let [card, made, needs, wrong, show, end, from, early, leave, leans, neutral, open] = &self.ids;
        let icon = match step.kind {
            StepKind::Hole => "hole",
            StepKind::Fillet => "fillet",
            StepKind::Chamfer => "chamfer",
            StepKind::Mirror => "mirror",
            StepKind::Pattern if step.commands.iter().any(|c| c.command == "solid.pattern.circular") => "pattern_circ",
            StepKind::Pattern => "pattern_rect",
            StepKind::Draft => "draft",
            StepKind::Shell => "shell",
            StepKind::Rib => "rib",
            StepKind::Web => "web",
            StepKind::Base | StepKind::Other => "component",
            StepKind::Stock | StepKind::Pocket | StepKind::Step | StepKind::Opening | StepKind::Boss => "extrude",
        };
        let mut children = Vec::new();
        children.extend(self.problem.as_ref().map(|p| Field::warning(wrong, p)));
        children.push(Field::value(made, tr!("rebuild_timeline.made_with"), &self.made));
        children.extend(self.needs.as_ref().map(|n| Field::value(needs, tr!("rebuild_timeline.needs"), n)));
        children.push(Field::toggle(show, tr!("rebuild_timeline.show_step"), &mut self.shown).with_help(tr!("rebuild_timeline.show_step_help")));
        for (row, text) in rows.iter_mut().zip(&texts) {
            children.extend(text.fields(row));
        }
        children.extend(self.leans.as_ref().map(|way| Field::value(leans, tr!("ui.direction"), way)));
        let help = tr!("rebuild_timeline.neutral_help");
        match places.as_slice() {
            [] => {}
            [only] => children.push(Field::value(neutral, tr!("Neutral plane"), only).with_help(help)),
            _ => children.push(Field::segments(neutral, tr!("Neutral plane"), &mut self.neutral, &places, &[]).with_help(help)),
        }
        children.extend(self.open.as_ref().map(|n| Field::value(open, tr!("rebuild_timeline.open_faces"), n)));
        if step.ends.len() > 1 {
            let field = Field::segments(end, tr!("rebuild_timeline.ends"), &mut self.end, &ends, &[]);
            children.push(field.with_help(tr!("rebuild_timeline.ends_help")));
        }
        if sides.len() > 1 {
            let field = Field::choice(from, tr!("rebuild_timeline.cut_from"), &mut self.side, &sides);
            children.push(field.with_help(tr!("rebuild_timeline.cut_from_help")));
        }
        // What a pattern or mirror makes is there or not with that choice.
        if step.status == StepStatus::Inferred && !matches!(step.kind, StepKind::Stock | StepKind::Pattern | StepKind::Mirror) {
            children.push(Field::toggle(early, tr!("rebuild_timeline.early"), &mut self.early).with_help(tr!("rebuild_timeline.early_help")));
            children.push(Field::toggle(leave, tr!("rebuild_timeline.leave"), &mut self.leave).with_help(tr!("rebuild_timeline.leave_help")));
        }
        let wrong = self.problem.is_some();
        let enter = host.show([Field::reference_card(card, &self.title, icon, wrong, children).with_card_hover(&mut self.over)]);
        for (row, text) in rows.iter_mut().zip(&texts) {
            text.settle(app, row);
        }
        enter
    }

    /// What was changed on it, in `form`.
    fn settle(&self, was: &Card, step: &PlanStep, form: &mut RebuildForm) {
        if self.shown != was.shown {
            form.step = self.shown.then(|| self.id.clone());
        }
        let Some(&face) = step.faces.first() else { return };
        let choices = &mut form.choices;
        if self.end != was.end {
            let end = if self.end == 0 { TimelineEnd::ThroughAll } else { TimelineEnd::Distance };
            chosen(&mut choices.ends, step, |c: &EndChoice| c.face, Some(EndChoice { face, end }));
        }
        if self.side != was.side
            && let Some(&out) = sides(step).get(self.side)
        {
            chosen(&mut choices.directions, step, |c: &DirectionChoice| c.face, Some(DirectionChoice { face, out }));
        }
        if self.neutral != was.neutral
            && let Some(NeutralFace { face: at, .. }) = step.neutrals.get(self.neutral)
        {
            chosen(&mut choices.neutral, step, |c: &NeutralChoice| c.face, Some(NeutralChoice { face, at: *at }));
        }
        if self.early != was.early {
            chosen(&mut choices.first, step, |f| *f, self.early.then_some(face));
        }
        if self.leave {
            chosen(&mut choices.leave, step, |f| *f, Some(face));
        }
    }
}

/// What is wrong with a step: it could not be made, or its faces are not the body's.
fn problem(answer: &Answer, step: &PlanStep) -> Option<String> {
    let check = &answer.check;
    if check.failed_step.as_ref() == Some(&step.id) {
        return Some(tr!("rebuild_timeline.step_failed", why = check.why.as_deref().unwrap_or_default()));
    }
    let off = check.differs.iter().filter(|d| d.step.as_ref() == Some(&step.id)).count();
    (off > 0).then(|| tr!("rebuild_timeline.step_differs", count = &off.to_string()))
}

/// The cards, and what goes for all of them.
pub(super) fn cards(host: &mut impl ToolBody, app: &SolveApp, form: &mut RebuildForm) -> bool {
    form.over = None;
    let Some(answer) = form.shown.as_ref().and_then(|s| s.answer.clone().ok()) else { return false };
    let proposal = &answer.check.proposal;
    let Some(plan) = &proposal.plan else { return false };
    let mut enter = false;
    if proposal.stocks.len() > 1 {
        let options = [tr!("rebuild_timeline.stock_outline"), tr!("rebuild_timeline.stock_box")];
        let was = usize::from(form.choices.stock == Some(TimelineStock::Box));
        let mut now = was;
        host.show([Field::segments("rebuild_stock", tr!("rebuild_timeline.step_stock"), &mut now, &options, &[])
            .with_help(tr!("rebuild_timeline.stock_help"))]);
        if now != was {
            form.choices.stock = (now == 1).then_some(TimelineStock::Box);
        }
    }
    if plan.steps.iter().any(|s| s.repeats.len() > 1) {
        let options = [tr!("rebuild_timeline.repeats_separate"), tr!("rebuild_timeline.repeats_pattern")];
        let was = usize::from(form.choices.repeats == Some(TimelineRepeats::Pattern));
        let mut now = was;
        host.show([Field::segments("rebuild_repeats", tr!("rebuild_timeline.repeats"), &mut now, &options, &[])
            .with_help(tr!("rebuild_timeline.repeats_help"))]);
        if now != was {
            form.choices.repeats = (now == 1).then_some(TimelineRepeats::Pattern);
        }
    }
    host.show([Field::hint("rebuild_inferred", tr!("rebuild_timeline.inferred"))]);
    let mut rows = std::mem::take(&mut form.rows);
    for step in &plan.steps {
        let mut card = Card::of(app, form, Some(&answer), step);
        let mut own: Vec<&mut Row> = rows.iter_mut().filter(|r| r.step.as_ref() == Some(&step.id)).collect();
        enter |= card.show(host, app, step, &mut own);
        if card.over {
            form.over = Some(step.id.clone());
        }
        card.settle(&Card::of(app, form, None, step), step, form);
    }
    form.rows = rows;
    if form.choices != TimelineChoices::default() {
        let mut clicked = false;
        host.show([Field::action("rebuild_as_proposed", tr!("rebuild_timeline.as_proposed"), true, &mut clicked)
            .with_help(tr!("rebuild_timeline.as_proposed_help"))]);
        if clicked {
            form.choices = TimelineChoices::default();
        }
    }
    if form.partial || form.choices.leave.is_some() || !proposal.unresolved.is_empty() {
        host.show([
            Field::toggle("rebuild_partial", tr!("rebuild_timeline.partial"), &mut form.partial).with_help(tr!("rebuild_timeline.partial_help"))
        ]);
    }
    enter
}

/// Why faces are not read, each reason once.
pub(super) fn left(host: &mut impl ToolBody, proposal: &ProposedTimeline) {
    for (k, u) in proposal.plan.iter().flat_map(|p| &p.unresolved).take(MAX_REASONS).enumerate() {
        let text = tr!("rebuild_timeline.unread", count = &u.faces.len().to_string(), why = &u.reason);
        host.show([Field::hint(&format!("rebuild_unread_{k}"), &text)]);
    }
}

/// What an edit does to the whole part: features it breaks, its box and its volume.
pub(super) fn outcome(host: &mut impl ToolBody, app: &SolveApp, edit: &TriedEdit) {
    if !edit.failed.is_empty() {
        let text = tr!("rebuild_timeline.try_failed", names = &edit.failed.join(", "));
        host.show([Field::warning("rebuild_try_features", &text)]);
    }
    if !edit.gone.is_empty() {
        let mut steps: Vec<String> = edit.gone.iter().filter_map(|g| g.step.as_deref()).map(title).collect();
        steps.dedup();
        let count = edit.gone.iter().map(|g| g.faces.len()).sum::<usize>().to_string();
        let text = tr!("rebuild_timeline.try_gone", count = &count, names = &steps.join(", "));
        host.show([Field::warning("rebuild_try_gone", &text)]);
    }
    if edit.broken.iter().any(|b| b == ENVELOPE) {
        host.show([Field::warning("rebuild_try_box", tr!("rebuild_timeline.try_box"))]);
    }
    // One value where the edit leaves it.
    let to = |before: String, after: String| {
        if before == after { after } else { tr!("rebuild_timeline.try_change", before = &before, after = &after) }
    };
    if let Some(e) = &edit.envelope {
        let size = |[a, b]: [[f64; 3]; 2]| [b[0] - a[0], b[1] - a[1], b[2] - a[2]].map(|v| length(app, v)).join(" × ");
        let change = to(size(e.before), size(e.after));
        host.show([Field::value("rebuild_try_size", tr!("rebuild_timeline.size"), &change)]);
    }
    if let Some(change) = edit.volume_mm3 {
        let [before, after] = change.map(|v| crate::prefs::show_mm(app, v, 3));
        let change = to(before, after);
        host.show([Field::value("rebuild_try_volume", tr!("rebuild_timeline.volume"), &change)]);
    }
}

/// The faces lit for a part read as steps: the step's shown, else what an edit moves, else every
/// face that is explained. `None` for one read otherwise.
pub(super) fn evidence(form: &RebuildForm) -> Option<Vec<usize>> {
    let plan = form.proposal()?.plan.as_ref()?;
    if let Some(step) = form.lit() {
        return Some(step.faces.clone());
    }
    if let Some(edit) = form.edit() {
        return Some(edit.moved.iter().chain(&edit.gone).flat_map(|m| m.faces.iter().copied()).collect());
    }
    Some(plan.steps.iter().filter(|s| s.status == StepStatus::Inferred).flat_map(|s| s.faces.iter().copied()).collect())
}

/// The edges of what the step shown made.
pub(super) fn overlay(form: &RebuildForm, painter: &egui::Painter, line: &impl Fn(Vec3, Vec3) -> Option<[egui::Pos2; 2]>, t: &Tokens) {
    let Some(step) = form.lit() else { return };
    let answer = form.shown.as_ref().and_then(|s| s.answer.as_ref().ok());
    for edge in answer.and_then(|a| a.regions.get(&step.id)).into_iter().flatten() {
        for (a, b) in edge.iter().zip(edge.iter().skip(1)) {
            if let Some(l) = line(*a, *b) {
                painter.line_segment(l, Stroke::new(3.0, t.preview_new));
            }
        }
    }
}
