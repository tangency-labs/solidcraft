//! The windows of the knot tools: Insert Knot (`surface.insert_knot`) and Remove Knots
//! (`surface.remove_knots`).
//!
//! A knot is a value on a face's own U or V parameter, which nobody knows by heart. So Insert Knot
//! reads it from the click: an empty Position is where the face was clicked, shown greyed in the
//! box, and a typed number takes its place. Remove Knots takes out every knot the tolerance
//! allows, or the ones listed, each a card ([`Field::reference_card`]) with the face's own knots to
//! choose from. The face's knots show as lines on it in the view, the ones the window is about
//! highlighted.
//!
//! A field changes its own value and nothing else, and Add Knot adds a card and nothing else. A
//! saved knot that is not on the face any more keeps its card, says so, and is sent as saved.
//!
//! [`crate::face_knots`] reads the face's knots and where the click is on them, and draws them.

use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_engine::doc::{KnotDirection, NetKnot};
use solidcraft_engine::kernel::nets::NetRefused;
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::dialogs::Kind;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::dialogs_surface::Surf;
use crate::face_knots::{DIRECTIONS, FaceKnots, NO_FORM, NO_KNOTS, NO_POSITION, clicked, knots_line, read, shown};
use crate::selection::{SelInput, items};
use crate::tool_form::{Accessory, Field, Numeric};

/// Remove Knots' Continuity: each choice's label and the command's word for it.
pub(crate) const CONTINUITY: [(&str, &str); 2] = [("ui.knot_keep", "keep"), ("ui.continuity_position", "g0")];

/// The tolerance a new Remove Knots window starts with (mm): the machining preset of
/// `inspect.control_net_check`.
pub(crate) const TOLERANCE: &str = "0.05";

/// How many times a knot can be put in or taken out at once, as the commands take it.
pub(crate) const TIMES: std::ops::RangeInclusive<u32> = 1..=16;

/// What to do for a cylinder, cone, sphere, ring or other turned face: its exact spline form is a
/// weighted one ([`WEIGHTED`]).
pub(crate) const ROUND: &str = "select a spline face, or use Convert to NURBS and then Rebuild Surface on this round one first";

/// What to do for a spline face with weights, as Convert to NURBS makes of a round one: the knot
/// tools take none, and Rebuild Surface gives one without.
pub(crate) const WEIGHTED: &str = "select another face, or use Rebuild Surface on this one first: the knots of an exactly round face can't be edited";

/// What to do when Chosen knots lists none.
pub(crate) const NO_CHOICE: &str = "select a knot to take out first";

/// The most knots `surface.remove_knots` takes by name.
const MOST_CHOSEN: usize = 64;

/// A knot Remove Knots takes out: one card.
#[derive(Clone, Debug, PartialEq)]
pub struct Chosen {
    /// An index into [`DIRECTIONS`].
    pub direction: usize,
    pub value: f64,
    /// How many times it is taken out.
    pub times: u32,
}

impl From<&NetKnot> for Chosen {
    fn from(saved: &NetKnot) -> Self {
        Chosen { direction: usize::from(matches!(saved.direction, KnotDirection::V)), value: saved.value, times: saved.times }
    }
}

/// Why the knot tools can't read a face, as what to do about it.
fn unread(why: &NetRefused) -> String {
    match why {
        NetRefused::NotSpline { kind: "plane" } => NO_KNOTS.into(),
        NetRefused::NotSpline { kind: "blend" | "sweep" } => NO_FORM.into(),
        NetRefused::NotSpline { .. } => ROUND.into(),
        why => why.to_string(),
    }
}

/// The new knot's value: the number typed in Position, or where the face was clicked while it is
/// empty.
pub(crate) fn position(s: &Session, inputs: &[SelInput], direction: usize, typed: &str) -> Result<f64, String> {
    if let Some(number) = crate::face_knots::typed(typed) {
        return number;
    }
    match read(s, items(inputs, 0).first()) {
        Some(Err(why)) => Err(unread(&why)),
        Some(Ok(knots)) if knots.net.rational => Err(WEIGHTED.into()),
        Some(Ok(knots)) => clicked(&knots, direction).ok_or_else(|| NO_POSITION.into()),
        None => Err(NO_POSITION.into()),
    }
}

/// Why the picked face can't be edited by its knots, as what to do about it; `None` for one that
/// can, and while no face is picked.
pub(crate) fn refused(s: &Session, inputs: &[SelInput]) -> Option<String> {
    match read(s, items(inputs, 0).first())? {
        Err(why) => Some(unread(&why)),
        Ok(knots) => knots.net.rational.then(|| WEIGHTED.into()),
    }
}

/// `surface.remove_knots`'s `knots`: the ones `listed`, or `None` for every knot the tolerance
/// allows. A face with no knots at all is said here, before the command is tried; one whose saved
/// knots are listed goes to the command, which says what is wrong with them.
///
/// The command takes a knot by its exact number, and an edit before the feature can move one by
/// rounding: a listed knot goes as the number the face has now.
pub(crate) fn chosen(s: &Session, inputs: &[SelInput], by_name: bool, listed: &[Chosen]) -> Result<Option<Value>, String> {
    let face = read(s, items(inputs, 0).first());
    if by_name && !listed.is_empty() {
        let face = face.and_then(Result::ok);
        let exact = |k: &Chosen| {
            let mut all = face.iter().flat_map(|f| f.all().filter(move |(direction, value, _)| f.is(k, *direction, *value)));
            all.next().map_or(k.value, |(_, value, _)| value)
        };
        let knot = |k: &Chosen| {
            let direction = DIRECTIONS.get(k.direction).map_or("u", |(_, word)| *word);
            json!({"direction": direction, "value": exact(k), "times": k.times})
        };
        return Ok(Some(listed.iter().map(knot).collect()));
    }
    match face {
        Some(Err(why @ NetRefused::NotSpline { .. })) => Err(unread(&why)),
        Some(Ok(knots)) if knots.net.rational => Err(WEIGHTED.into()),
        _ if by_name => Err(NO_CHOICE.into()),
        _ => Ok(None),
    }
}

impl FaceKnots {
    /// Whether the knot tools take the face: not one trimmed on its surface, nor one with weights.
    pub(crate) fn takes_edits(&self) -> bool {
        self.net.editable.is_ok() && !self.net.rational
    }

    /// Every knot between the ends, along U and then V: its direction, value and how many times it
    /// is there.
    fn all(&self) -> impl Iterator<Item = (usize, f64, u32)> + '_ {
        self.inside.iter().enumerate().flat_map(|(direction, inside)| inside.iter().map(move |(value, times)| (direction, *value, *times)))
    }

    /// The part of the face's whole length along `direction` that `a` and `b` are apart.
    fn apart(&self, direction: usize, a: f64, b: f64) -> f64 {
        self.ends(direction).map_or(f64::INFINITY, |[first, last]| (a - b).abs() / (last - first))
    }

    /// Whether the card `k` is the knot `value` along `direction`, to rounding.
    fn is(&self, k: &Chosen, direction: usize, value: f64) -> bool {
        k.direction == direction && self.apart(direction, k.value, value) <= 1e-9
    }

    /// The knot nearest where the face was clicked that has no card in `listed` yet.
    fn next(&self, listed: &[Chosen]) -> Option<Chosen> {
        let away = |direction: usize, value: f64| self.at.and_then(|at| at.get(direction).map(|at| self.apart(direction, *at, value))).unwrap_or(0.0);
        self.all()
            .filter(|(direction, value, _)| !listed.iter().any(|k| self.is(k, *direction, *value)))
            .min_by(|a, b| away(a.0, a.1).total_cmp(&away(b.0, b.1)))
            .map(|(direction, value, _)| Chosen { direction, value, times: 1 })
    }
}

/// A knot as its card and the list to choose from name it: `U 1.5`.
fn name(direction: usize, value: f64) -> String {
    format!("{} {}", DIRECTIONS.get(direction).map_or("", |(label, _)| *label), shown(value))
}

/// A card's own state while it is drawn.
struct Card {
    id: String,
    which_id: String,
    times_id: String,
    label: String,
    delete: String,
    /// The knots to choose from, its own among them, and their names.
    knots: Vec<(usize, f64)>,
    names: Vec<String>,
    selected: usize,
    /// Whether the knot is there more than once, so that how often it goes is a choice.
    repeated: bool,
    hovered: bool,
    removed: bool,
}

/// The card of `listed[i]`: it offers the face's knots that no other card has.
fn card(i: usize, listed: &[Chosen], knots: Option<&FaceKnots>) -> Option<Card> {
    let own = listed.get(i)?;
    let mut offered = Vec::new();
    let (mut selected, mut repeated) = (None, false);
    for (direction, value, times) in knots.into_iter().flat_map(FaceKnots::all) {
        let of = |k: &Chosen| knots.is_some_and(|f| f.is(k, direction, value));
        if of(own) {
            selected = Some(offered.len());
            repeated = times > 1;
        } else if listed.iter().any(of) {
            continue;
        }
        offered.push((direction, value));
    }
    let mut names: Vec<String> = offered.iter().map(|(direction, value)| name(*direction, *value)).collect();
    let mut label = name(own.direction, own.value);
    let selected = selected.unwrap_or_else(|| {
        // A saved knot that is not on the face: it stays the card's until another is chosen.
        if knots.is_some() {
            label = solidcraft_ui_text::format("ui.knot_not_there", &[("knot", &label)]);
        }
        offered.insert(0, (own.direction, own.value));
        names.insert(0, label.clone());
        0
    });
    Some(Card {
        id: format!("knot_{i}"),
        which_id: format!("knot_{i}_which"),
        times_id: format!("knot_{i}_times"),
        delete: format!("dialog:knot:{i}:remove"),
        label,
        knots: offered,
        names,
        selected,
        repeated: repeated || own.times != 1,
        hovered: false,
        removed: false,
    })
}

/// The cards of the knots to take out and Add Knot under them. Whether Enter was pressed in one.
fn chosen_rows(host: &mut impl ToolBody, knots: Option<&FaceKnots>, listed: &mut Vec<Chosen>, hover: &mut Option<usize>) -> bool {
    let mut cards: Vec<Card> = (0..listed.len()).filter_map(|i| card(i, listed, knots)).collect();
    let next = knots.and_then(|f| f.next(listed)).filter(|_| listed.len() < MOST_CHOSEN);
    let names: Vec<Vec<String>> = cards.iter_mut().map(|c| std::mem::take(&mut c.names)).collect();
    let names: Vec<Vec<&str>> = names.iter().map(|n| n.iter().map(String::as_str).collect()).collect();
    let mut add = false;
    let mut fields = Vec::new();
    for ((card, names), knot) in cards.iter_mut().zip(&names).zip(listed.iter_mut()) {
        let mut children = vec![Field::choice(&card.which_id, "ui.knot", &mut card.selected, names)];
        if card.repeated {
            children.push(
                Field::numeric(&card.times_id, Numeric::Unsigned("ui.knot_times", &mut knot.times, TIMES, 1.0, ""))
                    .with_help(solidcraft_ui_text::tr_by_id("ui.knot_remove_times_tip")),
            );
        }
        fields.push(
            Field::reference_card(&card.id, &card.label, "surface_remove_knots", true, children).with_card_hover(&mut card.hovered).with_card_delete(
                solidcraft_ui_intent::form::CardDelete {
                    tooltip: solidcraft_ui_text::tr_label("Remove"),
                    target: &card.delete,
                    clicked: &mut card.removed,
                },
            ),
        );
    }
    let enter = render(
        host,
        [
            Field::accessory("knots_chosen", Accessory::Scroll { visible_rows: 10, children: fields }),
            Field::action("add_knot", "ui.knot_add", next.is_some(), &mut add),
        ],
    );
    let over = cards.iter().position(|c| c.hovered);
    if *hover != over {
        *hover = over;
        host.request_repaint();
    }
    for (card, knot) in cards.iter().zip(listed.iter_mut()) {
        // The knot the card had is left as it was saved, to the last digit, unless another is chosen.
        if let Some((direction, value)) = card.knots.get(card.selected)
            && !(*direction == knot.direction && knots.is_none_or(|f| f.is(knot, *direction, *value)))
        {
            (knot.direction, knot.value) = (*direction, *value);
        }
    }
    if let Some(i) = cards.iter().position(|c| c.removed) {
        listed.remove(i);
        *hover = None;
    }
    if add {
        listed.extend(next);
    }
    enter
}

/// The rows of a knot tool's window. Whether Enter was pressed in one.
pub(crate) fn rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut Surf, inputs: &[SelInput]) -> bool {
    let face = read(&app.session, items(inputs, 0).first());
    let picked = face.is_some();
    // Of a face the tool will not take, nothing is offered: the message says what to do.
    let knots = face.and_then(Result::ok).filter(|f| f.takes_edits());
    match k {
        Surf::InsertKnot { direction, position, times, show_advanced } => {
            let clicked = knots.as_deref().and_then(|f| clicked(f, *direction)).map(shown).unwrap_or_default();
            let line = knots.as_deref().and_then(|f| knots_line(f, *direction));
            let labels = DIRECTIONS.map(|(label, _)| label);
            // Only a number already typed stays in view on a face the tool will not take.
            let positioned = !picked || knots.is_some() || !position.is_empty();
            let mut fields = vec![
                Field::segments("knot_direction", "Direction", direction, &labels, &[])
                    .with_help(solidcraft_ui_text::tr_by_id("ui.knot_direction_tip")),
            ];
            if positioned {
                fields.push(
                    Field::text("knot_position", "Position", position, &clicked).with_help(solidcraft_ui_text::tr_by_id("ui.knot_position_tip")),
                );
            }
            if let Some(line) = &line {
                fields.push(Field::hint("knot_already", line));
            }
            let times = Field::numeric("knot_times", Numeric::Unsigned("ui.knot_times", times, TIMES, 1.0, ""))
                .with_help(solidcraft_ui_text::tr_by_id("ui.knot_times_tip"));
            // The window remembers Advanced as it was left: a knot that goes in more than once opens it.
            fields.push(Field::advanced("knot_advanced", vec![times]).reveal(std::mem::take(show_advanced)));
            render(host, fields)
        }
        Surf::RemoveKnots { which, tolerance, continuity, knots: listed, hover } => {
            let continuities = CONTINUITY.map(|(label, _)| label);
            let mut fields = vec![
                Field::positive("tolerance", "Tolerance", tolerance, "").with_help(solidcraft_ui_text::tr_by_id("ui.knot_tolerance_tip")),
                Field::choice("knot_continuity", "Continuity", continuity, &continuities)
                    .with_help(solidcraft_ui_text::tr_by_id("ui.knot_continuity_tip")),
                Field::choice("knot_which", "ui.knot_which", which, &["ui.knot_which_all", "ui.knot_which_chosen"])
                    .with_help(solidcraft_ui_text::tr_by_id("ui.knot_which_tip")),
            ];
            if knots.as_deref().is_some_and(|f| f.all().next().is_none()) {
                fields.push(Field::hint("knot_none", solidcraft_ui_text::tr_by_id("ui.knot_none_here")));
            }
            let mut enter = render(host, fields);
            // The knots listed are kept while every knot is asked for, but not shown or sent.
            if *which == 1 {
                enter |= chosen_rows(host, knots.as_deref(), listed, hover);
            } else {
                *hover = None;
            }
            enter
        }
        _ => false,
    }
}

/// While a knot tool's window is open, the picked face's knots as lines on it, and the knot the
/// window is about highlighted.
pub(crate) fn draw_lines(app: &SolveApp, painter: &egui::Painter, proj: &crate::viewport::Proj) {
    let Some(d) = app.dialog.as_ref() else { return };
    let Kind::Surface(k @ (Surf::InsertKnot { .. } | Surf::RemoveKnots { .. })) = &d.kind else { return };
    let s = &app.session;
    let Some(sel) = items(&d.inputs, 0).first() else { return };
    // A face the tool will not take (a trimmed or a weighted one) shows none: its message says why.
    let Some(Ok(knots)) = read(s, Some(sel)) else { return };
    if !knots.takes_edits() {
        return;
    }
    let t = Tokens::get();
    let draw = |direction: usize, value: f64, stroke: egui::Stroke| {
        crate::face_knots::draw(s, (painter, proj), (sel, &*knots), (direction, value), stroke);
    };
    crate::face_knots::draw_all(s, (painter, proj), sel, &knots);
    match k {
        Surf::InsertKnot { direction, position: typed, .. } => {
            if let Ok(value) = position(s, &d.inputs, *direction, typed) {
                draw(*direction, value, egui::Stroke::new(2.5, t.sel_edge));
            }
        }
        Surf::RemoveKnots { which: 1, knots: listed, hover, .. } => {
            for (i, k) in listed.iter().enumerate() {
                let stroke = if *hover == Some(i) { egui::Stroke::new(3.0, t.hover_edge) } else { egui::Stroke::new(2.5, t.sel_edge) };
                draw(k.direction, k.value, stroke);
            }
        }
        _ => {}
    }
}

/// The commands whose windows these are.
pub(crate) const COMMANDS: [&str; 2] = ["surface.insert_knot", "surface.remove_knots"];

/// What a knot edit `feature` did to its face, for the preview's report: the control points along
/// U and V before and after, and how far the face can have moved.
pub(crate) fn report(state: &solidcraft_engine::doc::ModelState, feature: u64) -> Option<Value> {
    let face = state.net_edit_report(feature)?.faces.first()?;
    Some(json!({ (BEFORE): face.before.count, (AFTER): face.after.count, (WITHIN): face.bound }))
}

const BEFORE: &str = "points_before";
const AFTER: &str = "points_after";
/// The largest distance (mm) the kernel certifies between the edited face and the face it was: an
/// upper bound, not a measured distance.
const WITHIN: &str = "moved_within_mm";

/// Whether the preview's report is of the values the window `d` has now. The preview keeps its last
/// report while the next one computes, and it is polled before the window draws, so `busy` is not
/// set yet in the frame a value changes: only a preview that ran exactly the commands the window
/// gives now counts.
fn previewed(app: &SolveApp, d: &crate::dialogs::Dialog) -> bool {
    crate::dialogs::preview_commands(app, d).is_ok_and(|cmds| app.preview.evaluated_for(&cmds, app.session.revision).is_some())
}

/// A count of control points in `report` as the window writes it: along U, times along V.
fn points(report: &Value, key: &str) -> Option<String> {
    let [u, v] = report.get(key)?.as_array()?.as_slice() else { return None };
    Some(format!("{} × {}", u.as_u64()?, v.as_u64()?))
}

/// What a knot tool's window says of its preview, or `None` for another window and while the
/// preview is refused or not built for the window's values: how many control points the face has before and after.
pub(crate) fn note(app: &SolveApp, d: &crate::dialogs::Dialog) -> Option<String> {
    if !matches!(d.kind, Kind::Surface(Surf::InsertKnot { .. } | Surf::RemoveKnots { .. })) || d.error.is_some() || app.preview.error.is_some() {
        return None;
    }
    let report = app.preview.report.as_ref().filter(|_| previewed(app, d))?;
    Some(solidcraft_ui_text::format("ui.knot_points", &[("before", &points(report, BEFORE)?), ("after", &points(report, AFTER)?)]))
}

/// What a Remove Knots window says of its preview beside [`note`]: how far the face can have moved.
pub(crate) fn within_note(app: &SolveApp, d: &crate::dialogs::Dialog) -> Option<String> {
    if !matches!(d.kind, Kind::Surface(Surf::RemoveKnots { .. })) || d.error.is_some() || app.preview.error.is_some() {
        return None;
    }
    let moved = app.preview.report.as_ref().filter(|_| previewed(app, d))?.get(WITHIN)?.as_f64()?;
    Some(solidcraft_ui_text::format("ui.knot_within", &[("distance", &crate::length_input::shown_at_most(&app.session.doc, moved))]))
}

/// The status line after OK in a new or edited knot edit `feature`, made by the window `k`; `None`
/// for another window's, and when the feature was not built (it is past the history marker).
pub(crate) fn status(app: &SolveApp, k: &Surf, feature: u64) -> Option<String> {
    let id = match k {
        Surf::InsertKnot { .. } => "ui.knot_insert_done",
        Surf::RemoveKnots { .. } => "ui.knot_remove_done",
        _ => return None,
    };
    let report = report(&app.session.model.result(feature)?.state, feature)?;
    let moved = report.get(WITHIN)?.as_f64()?;
    let distance = crate::length_input::shown_at_most(&app.session.doc, moved);
    Some(solidcraft_ui_text::format(id, &[("before", &points(&report, BEFORE)?), ("after", &points(&report, AFTER)?), ("distance", &distance)]))
}

#[cfg(test)]
mod tests {
    use solidcraft_engine::kernel::nets::FaceNet;

    use super::*;

    /// A face whose U runs from 0 to 3 with knots at 1 and 2 (three times), and whose V has none,
    /// clicked at U 1.9.
    fn face() -> FaceKnots {
        let net = FaceNet {
            rational: false,
            trimmed: false,
            same_sense: Some(true),
            degree: [3, 1],
            count: [8, 2],
            knots: [vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0, 3.0, 3.0, 3.0, 3.0], vec![0.0, 0.0, 40.0, 40.0]],
            clamped: [true, true],
            periodic: [false, false],
            domain: [[0.0, 3.0], [0.0, 40.0]],
            points: Vec::new(),
            weights: None,
            ties: Vec::new(),
            editable: Ok(()),
        };
        FaceKnots { inside: [vec![(1.0, 1), (2.0, 3)], Vec::new()], at: Some([1.9, 20.0]), net }
    }

    /// A trimmed face and one with weights are not taken, so nothing is offered of them; each kind of
    /// face that is no spline says its own way on.
    #[test]
    fn a_face_the_tools_refuse_offers_nothing_and_says_the_way_on() {
        assert!(face().takes_edits());
        let mut weighted = face();
        weighted.net.rational = true;
        let mut trimmed = face();
        trimmed.net.editable = Err(NetRefused::Trimmed);
        assert!(!weighted.takes_edits() && !trimmed.takes_edits());
        for (kind, hint) in
            [("plane", NO_KNOTS), ("cylinder", ROUND), ("torus", ROUND), ("revolution", ROUND), ("blend", NO_FORM), ("sweep", NO_FORM)]
        {
            assert_eq!(unread(&NetRefused::NotSpline { kind }), hint, "{kind}");
        }
    }

    /// Add Knot takes the knot nearest the click that has no card yet, until none is left.
    #[test]
    fn add_knot_goes_outwards_from_the_click() {
        let face = face();
        let mut listed = Vec::new();
        while let Some(next) = face.next(&listed) {
            listed.push(next);
        }
        assert_eq!(listed, [2.0, 1.0].map(|value| Chosen { direction: 0, value, times: 1 }));
    }

    /// A card offers its own knot and those no other card has; how often is asked only where the
    /// knot is there more than once, or was saved so; a saved knot that is not on the face stays the
    /// card's choice.
    #[test]
    fn a_card_offers_the_knots_no_other_card_has() {
        let face = face();
        let knot = |value: f64, times: u32| Chosen { direction: 0, value, times };
        let two = [knot(1.0, 1), knot(2.0, 1)];
        let (first, second) = (card(0, &two, Some(&face)).unwrap(), card(1, &two, Some(&face)).unwrap());
        assert_eq!((first.knots, first.selected, first.repeated), (vec![(0, 1.0)], 0, false));
        assert_eq!((second.knots, second.selected, second.repeated), (vec![(0, 2.0)], 0, true));

        let one = card(0, &two[1..], Some(&face)).unwrap();
        assert_eq!((one.knots, one.selected), (vec![(0, 1.0), (0, 2.0)], 1));
        assert!(card(0, &[knot(1.0, 2)], Some(&face)).unwrap().repeated);

        let gone = card(0, &[knot(0.7, 1)], Some(&face)).unwrap();
        assert_eq!((gone.knots, gone.selected), (vec![(0, 0.7), (0, 1.0), (0, 2.0)], 0));
        assert_ne!(gone.label, "U 0.7", "it says the face has no such knot");
        // Nothing picked to compare with: the saved knot as it is.
        assert_eq!(card(0, &[knot(0.7, 1)], None).unwrap().label, "U 0.7");
    }
}
