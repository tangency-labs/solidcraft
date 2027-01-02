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
//! The face's knots, and where the click is on them, are read from its control net
//! (`kernel::nets::face_net`) and kept until the design or the face changes.

use std::cell::RefCell;
use std::rc::Rc;

use cad_geom::det::DetMath as _;
use serde_json::{Value, json};
use solidcraft_engine::doc::{KnotDirection, NetKnot, NetMadeOn};
use solidcraft_engine::kernel::nets::{FaceNet, MAX_NET_POINTS, NetRefused, face_net};
use solidcraft_engine::kernel::query::Query;
use solidcraft_engine::{Sel, Session};
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::dialogs::Kind;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::dialogs_surface::{Surf, Vec3};
use crate::selection::{SelInput, items};
use crate::tool_form::{Accessory, Field, Numeric};

/// The two directions of a face's net: as the windows show them, and the commands' words.
pub(crate) const DIRECTIONS: [(&str, &str); 2] = [("U", "u"), ("V", "v")];

/// Remove Knots' Continuity: each choice's label and the command's word for it.
pub(crate) const CONTINUITY: [(&str, &str); 2] = [("ui.knot_keep", "keep"), ("ui.continuity_position", "g0")];

/// The tolerance a new Remove Knots window starts with (mm): the machining preset of
/// `inspect.control_net_check`.
pub(crate) const TOLERANCE: &str = "0.05";

/// How many times a knot can be put in or taken out at once, as the commands take it.
pub(crate) const TIMES: std::ops::RangeInclusive<u32> = 1..=16;

/// How many of a face's knots the window's line of them names, and how many the view draws, each
/// way.
const NAMED: usize = 8;
const DRAWN: usize = 200;

/// How many straight pieces a knot's line is drawn with.
const PIECES: usize = 48;

/// What to do when the picked face is flat, so it has no knots at all. It and the next three start
/// as the other hints on what is left to pick do, so the window shows them as such.
pub(crate) const NO_KNOTS: &str = "select a spline face, or use Convert to NURBS on this one first: it has no knots yet";

/// What to do for a cylinder, cone, sphere, ring or other turned face: its exact spline form is a
/// weighted one ([`WEIGHTED`]).
pub(crate) const ROUND: &str = "select a spline face, or use Convert to NURBS and then Rebuild Surface on this round one first";

/// What to do for a spline face with weights, as Convert to NURBS makes of a round one: the knot
/// tools take none, and Rebuild Surface gives one without.
pub(crate) const WEIGHTED: &str = "select another face, or use Rebuild Surface on this one first: the knots of an exactly round face can't be edited";

/// What to do for a blend or a sweep, which Convert to NURBS does not take either.
pub(crate) const NO_FORM: &str = "select another face: this blend or sweep has no knots, and Convert to NURBS can't give it any";

/// What to do when Position holds no number.
pub(crate) const NO_POSITION: &str = "select a position first: type a number, such as 0.5";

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

/// The knots of a picked face.
#[derive(Debug)]
pub(crate) struct FaceKnots {
    /// The first and last value along U and V.
    pub ends: [[f64; 2]; 2],
    /// The knots between them along U and V, each once: its value and how many times it is there.
    pub inside: [Vec<(f64, u32)>; 2],
    /// Where the pick is, along U and V.
    pub at: Option<[f64; 2]>,
    /// The net, as a saved knot edit keeps it.
    net: FaceNet,
}

/// The picked face the knots were last read for: the session and its revision, and the pick.
type Key = (u64, u64, Sel);

/// The knots of a picked face, or why it has none to read.
type Read = Result<Rc<FaceKnots>, NetRefused>;

/// The points of a face's knot lines, by direction and value.
type Lines = std::collections::HashMap<(usize, u64), Rc<Vec<Vec3>>>;

thread_local! {
    /// The knots last read, and the lines last drawn on that face by direction and value.
    static READ: RefCell<Option<(Key, Read)>> = const { RefCell::new(None) };
    static LINES: RefCell<Option<(Key, Lines)>> = const { RefCell::new(None) };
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

/// `value` as the window writes it: at most six decimals, none that are zero.
pub(crate) fn shown(value: f64) -> String {
    let text = format!("{value:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0".into() } else { text.into() }
}

/// The knots of the face `sel` picks: `None` while no face of a body is picked.
pub(crate) fn read(s: &Session, sel: Option<&Sel>) -> Option<Read> {
    let sel = sel?;
    let Sel::Face { body, index, point } = sel else { return None };
    let key = (s.uid, s.revision, sel.clone());
    let kept = READ.with_borrow(|read| read.as_ref().filter(|(k, _)| *k == key).map(|(_, knots)| knots.clone()));
    if kept.is_some() {
        return kept;
    }
    let state = crate::open_meshing::session_world(s);
    let b = state.body(body)?;
    let knots = face_net(&b.body, *index, MAX_NET_POINTS).map(|net| {
        let along = |k: usize| net.knots.get(k).zip(net.domain.get(k)).map_or_else(Vec::new, |(knots, ends)| between(knots, *ends));
        let near = solidcraft_engine::doc::appearance::pick_tolerance(b);
        Rc::new(FaceKnots { ends: net.domain, inside: [along(0), along(1)], at: Query::of(&b.body).face_uv(*index, *point, near), net })
    });
    READ.set(Some((key, knots.clone())));
    Some(knots)
}

/// The knots of the vector `knots` between the ends of the face, each once with how many times it
/// is there. Knots closer than rounding are one.
fn between(knots: &[f64], [first, last]: [f64; 2]) -> Vec<(f64, u32)> {
    let slack = (last - first) * 1e-9;
    let mut out: Vec<(f64, u32)> = Vec::new();
    for &k in knots.iter().filter(|k| **k > first + slack && **k < last - slack) {
        match out.last_mut() {
            Some((value, times)) if k - *value <= slack => *times += 1,
            _ => out.push((k, 1)),
        }
    }
    out
}

/// `at` as a short number between `ends`: to about a thousandth of the way from one to the other,
/// so a click gives a value that can be read and typed.
pub(crate) fn rounded(at: f64, [first, last]: [f64; 2]) -> f64 {
    let span = last - first;
    if !(span > 0.0) || !span.is_finite() {
        return at;
    }
    let decimals = (3.0 - span.det_log10().floor()).clamp(0.0, 15.0) as usize;
    let near = |x: f64| format!("{x:.decimals$}").parse::<f64>().unwrap_or(x);
    let value = near(at);
    if value > first && value < last {
        return value;
    }
    // A click on the face's edge: a knot goes strictly inside.
    let step = span / 1000.0;
    if at - first < last - at { first + step } else { last - step }
}

/// Where the picked face was clicked along `direction` (0: U, 1: V), as a short number.
fn clicked(knots: &FaceKnots, direction: usize) -> Option<f64> {
    Some(rounded(*knots.at?.get(direction)?, *knots.ends.get(direction)?))
}

/// The new knot's value: the number typed in Position, or where the face was clicked while it is
/// empty.
pub(crate) fn position(s: &Session, inputs: &[SelInput], direction: usize, typed: &str) -> Result<f64, String> {
    let typed = typed.trim();
    if !typed.is_empty() {
        return typed.replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite()).ok_or_else(|| NO_POSITION.into());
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
        self.ends.get(direction).map_or(f64::INFINITY, |[first, last]| (a - b).abs() / (last - first))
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

/// Where the face's knots along `direction` run from and to, and those already on it.
fn knots_line(knots: &FaceKnots, direction: usize) -> Option<String> {
    let ([first, last], inside) = (knots.ends.get(direction)?, knots.inside.get(direction)?);
    let ends = [("first", shown(*first)), ("last", shown(*last))];
    let mut args: Vec<(&str, &str)> = ends.iter().map(|(k, v)| (*k, v.as_str())).collect();
    if inside.is_empty() {
        return Some(solidcraft_ui_text::format("ui.knot_none_yet", &args));
    }
    let mut named: Vec<String> = inside.iter().take(NAMED).map(|(value, _)| shown(*value)).collect();
    if inside.len() > NAMED {
        named.push("…".into());
    }
    let named = named.join("; ");
    args.push(("knots", &named));
    Some(solidcraft_ui_text::format("ui.knot_already", &args))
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

/// The line of the knot `value` along `direction` on the face `sel` picks.
fn line(s: &Session, sel: &Sel, knots: &FaceKnots, direction: usize, value: f64) -> Option<Rc<Vec<Vec3>>> {
    let Sel::Face { body, index, .. } = sel else { return None };
    let [first, last] = *knots.ends.get(direction)?;
    let across = *knots.ends.get(1 - direction.min(1))?;
    if !(value > first && value < last) {
        return None;
    }
    let (key, at) = ((s.uid, s.revision, sel.clone()), (direction, value.to_bits()));
    let kept = LINES.with_borrow(|lines| lines.as_ref().filter(|(k, _)| *k == key).and_then(|(_, lines)| lines.get(&at).cloned()));
    if kept.is_some() {
        return kept;
    }
    let state = crate::open_meshing::session_world(s);
    let query = Query::of(&state.body(body)?.body);
    let points: Vec<Vec3> = (0..=PIECES)
        .filter_map(|i| {
            let t = i as f64 / PIECES as f64;
            let other = across[0] * (1.0 - t) + across[1] * t;
            query.face_point(*index, if direction == 0 { [value, other] } else { [other, value] })
        })
        .collect();
    let points = Rc::new(points);
    LINES.with_borrow_mut(|lines| {
        // The new knot's line moves as its position is typed: the lines gone by are not kept for good.
        if !matches!(lines, Some((k, held)) if *k == key && held.len() < 4 * DRAWN) {
            *lines = Some((key, Lines::new()));
        }
        if let Some((_, held)) = lines {
            held.insert(at, points.clone());
        }
    });
    Some(points)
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
        let Some(line) = line(s, sel, &knots, direction, value) else { return };
        for w in line.windows(2) {
            if let [a, b] = w
                && let (Some(a), Some(b)) = (proj.to_screen(*a), proj.to_screen(*b))
            {
                painter.line_segment([a, b], stroke);
            }
        }
    };
    for (direction, inside) in knots.inside.iter().enumerate() {
        for (value, _) in inside.iter().take(DRAWN) {
            draw(direction, *value, egui::Stroke::new(1.5, t.construction_geom));
        }
    }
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

/// Whether the saved face `name` on `body`, picked at `at`, has its U and V swapped since the knot
/// edit was made: an edit before the feature can hand the face on so, and the saved knots go with
/// it, as the feature's evaluation takes them.
pub(crate) fn swapped(s: &Session, body: &str, name: Option<&String>, at: Vec3, made_on: &NetMadeOn) -> bool {
    use solidcraft_engine::doc::{appearance, naming};
    // The model's own body: the directions are saved in its frame, not where the part is placed.
    let st = s.model.state();
    let Some(b) = st.body(body) else { return false };
    let found = match name.filter(|n| !n.is_empty()) {
        Some(name) => naming::sole_face_pick_on_body(&st, body, name, at),
        None => appearance::one_face_at(b, at).ok().map(|face| (face, at)),
    };
    let Some((face, at)) = found else { return false };
    face_net(&b.body, face, usize::MAX).is_ok_and(|net| made_on.is_swapped_on(&NetMadeOn::of(b, face, at, &net)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A click gives a short number about a thousandth of the face apart, always strictly between
    /// the ends.
    #[test]
    fn a_clicked_position_is_short_and_inside() {
        for (at, ends, expected) in [
            (1.234_567, [0.0, 4.0], 1.235),
            (0.333_333_3, [0.0, 1.0], 0.333),
            (12.345_678, [0.0, 60.0], 12.35),
            (4321.9, [0.0, 9000.0], 4322.0),
            (-0.25, [-1.0, 1.0], -0.25),
        ] {
            assert_eq!(rounded(at, ends), expected, "{at} in {ends:?}");
        }
        for at in [0.0, 1e-9, 4.0, 4.0 - 1e-9] {
            let value = rounded(at, [0.0, 4.0]);
            assert!(value > 0.0 && value < 4.0, "{at}: {value}");
        }
    }

    /// The ends are not knots to work with, a repeated knot is one with its count, and rounding
    /// does not make two of one.
    #[test]
    fn the_knots_between_the_ends_are_listed_once() {
        let knots = [0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 2.0 + 1e-12, 3.0, 4.0, 4.0, 4.0, 4.0];
        assert_eq!(between(&knots, [0.0, 4.0]), vec![(1.0, 1), (2.0, 2), (3.0, 1)]);
        assert_eq!(between(&[0.0, 0.0, 1.0, 1.0], [0.0, 1.0]), vec![]);
    }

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
        FaceKnots { ends: net.domain, inside: [vec![(1.0, 1), (2.0, 3)], Vec::new()], at: Some([1.9, 20.0]), net }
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

    #[test]
    fn a_value_is_written_without_trailing_zeros() {
        for (value, text) in [(0.5, "0.5"), (4.0, "4"), (1.0 / 3.0, "0.333333"), (-0.000_000_01, "0"), (100.0, "100")] {
            assert_eq!(shown(value), text);
        }
    }
}
