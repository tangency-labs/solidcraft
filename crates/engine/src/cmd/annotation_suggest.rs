//! PMI suggested from what faces are for (#36625): `annotation.suggest` and
//! `annotation.suggest.accept`.
//!
//! Suggestions are worked out from the functions the person gave
//! ([`solidcraft_doc::face_roles`]) and the exact shape of their faces, again on every call. They
//! are never saved, and nothing is ever guessed that the faces don't say: a value, and a fit where
//! the load isn't known, stay open and are named as open.
//!
//! - **The datum order** ([`orders`]) is the one that holds the most of the six movements
//!   ([`cad_geom::held_moves`]) with the fewest datums, the more important function first. The
//!   others are listed with what they hold, so the person can take one of them.
//! - **Accepting** makes the picked suggestions with the commands a person would use
//!   (`annotation.plane.add`, `sketch.dimension`, `annotation.datum.add`, `annotation.frame.add`),
//!   as one undo step, and reads them back against the same rules as `annotation.check`. One that
//!   can't be made, or that doesn't fit, takes everything back, and the reply says which and why.
//! - **What the model has is never changed.** The same annotation is `present`, another one for the
//!   same thing is a `conflict`.
//! - A datum left out never shortens a tolerance's datums by itself: the tolerance is held back
//!   until the person takes the datum again, names another one or leaves the tolerance out.

use std::collections::{BTreeMap, BTreeSet};

use cad_geom::about_line::same_line;
use cad_geom::affine::{PARALLEL_ANGLE, directions_parallel, lines_angle_deg, on_body_tolerance};
use cad_geom::held_moves::{Contact as Held, Free, HeldMoves};
use cad_geom::label_columns::{Columns, label_columns, reach};
use serde_json::{Value, json};
use solidcraft_doc::annotations::{ModelControls, is_size_dimension};
use solidcraft_doc::display_units::{length_number, unit_scale};
use solidcraft_doc::drawing::dimension::ContactSurface;
use solidcraft_doc::drawing::gdt::{check_letters, next_letter};
use solidcraft_doc::face_roles::{self, FaceRole, Made, MadeOn, Role, RoleFace};
use solidcraft_geom::PlaneGeom;
use solidcraft_geom::gdt::{Characteristic, DatumReference};
use solidcraft_kernel::api::record::{Plane, Vec2, Vec3};
use solidcraft_sketch::{Constraint, ConstraintKind, DimensionTolerance, LinkSource};

use super::CommandSpec;
use super::annotation::{self, PlaneNow, dimension_links, json as reply, plane_now, standard_of, view_plane};
use super::annotation_role::{Contact, contact, faces_result, fit_result, keep, with};
use super::annotation_rules::{self as rules, Asked, Datum, Element, RULES, judge};
use crate::params::bad;
use crate::schema::annotation_suggest::{
    AcceptParam, Created, DraftParam, FreeResult, FreeTurnResult, Issue, IssueCode, MadeResult, OrderChoice, OrderStep, Remedy, RemedyAct,
    SuggestAcceptParams, SuggestAcceptResult, SuggestParams, SuggestResult, SuggestedCommand, SuggestedRole, Suggestion, SuggestionKind,
    SuggestionPlane, SuggestionState,
};
use crate::schema::drawing_gdt::{DatumRefParam, standard_word};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const SUGGEST: &str = "annotation.suggest";
const ACCEPT: &str = "annotation.suggest.accept";

const SUGGEST_CONTRACT: TypedContract<SuggestParams> = TypedContract::new();
const ACCEPT_CONTRACT: TypedContract<SuggestAcceptParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(SUGGEST, "List Suggested PMI", crate::checked!("annotation.suggest", suggest))
        .icon("drawing_gdt").noundo().read_only().contract(&SUGGEST_CONTRACT).output(output_schema_for::<SuggestResult>)
        .params("component? (default 0); roles?: [ids] (default all of the component, annotation.role.set); draft?: [{key?, role?: a saved one it changes, set}] functions that aren't saved; clear?: [ids] saved functions to leave out (accept takes them away); order?: [[function, ...], ...] the datum order (an id as text or a draft's key; two in one list are a common datum A-B); plane?: where annotations go that can lie on any; accept?: the suggestions picked so far, as annotation.suggest.accept takes them → order: each datum with how many of the six movements it adds and what stays free, alternatives, ambiguities, suggestions: [{id, role, kind (datum|frame|size|distance|finish), characteristic?, state (ready|needs_value|present|conflict|not_available), reason, remedy?, open, letters?, needs, datums, on_model?, plane, at, commands}], and issues: what stands in the way of each one picked, with remedies (restore|bind|omit|letters|value). A value is never suggested. Read-only."),
    CommandSpec::new(ACCEPT, "PMI from Faces", crate::checked!("annotation.suggest.accept", accept))
        .icon("drawing_gdt").contract(&ACCEPT_CONTRACT).output(output_schema_for::<SuggestAcceptResult>)
        .params("as annotation.suggest, and accept: [{id, value_mm? (a frame's tolerance, or ± of a size or distance), source?: chosen|required|supplier, letters? (a datum's, as shown), datums?: [{letters, material?, common?}] in place of the suggested ones, at?}]; dry_run? → applied, created: [{suggestion, kind, id, plane}], planes, roles, issues. Makes the picked suggestions and saves the draft functions in one undo step, or, with an issue that blocks, changes nothing and says which suggestion and why (applied: false). Annotations the model has are never changed."),
];

/// The most datums an order is looked for among: the more important functions first.
const MOST_CANDIDATES: usize = 8;
/// The most other orders a reply lists.
const MOST_ALTERNATIVES: usize = 4;
/// The places in a frame for datums.
const MOST_DATUMS: usize = 3;
/// Two contact areas this close to each other, as a part of the larger one, are equal.
const SAME_AREA: f64 = 1e-6;
/// Sums of tolerances closer than this part of a budget are the same.
const SAME_LENGTH: f64 = 1e-9;
/// Where labels go beside the part, in mm on their plane.
const LABELS: Columns = Columns { gap: 12.0, width: 45.0, step: 10.0 };

/// A function with its faces on the model.
struct Fact {
    /// What the caller calls it: its id, or the draft's key.
    key: String,
    saved: bool,
    role: FaceRole,
    found: std::result::Result<Contact, String>,
}

impl Fact {
    fn surface(&self) -> Option<ContactSurface> {
        self.found.as_ref().ok().map(|c| c.surface)
    }

    fn face(&self) -> Option<&RoleFace> {
        self.role.faces.first()
    }

    fn area(&self) -> Option<f64> {
        self.found.as_ref().ok().and_then(|c| c.area)
    }

    /// A round face's axis: a point and its direction.
    fn axis(&self) -> Option<(Vec3, Vec3)> {
        match self.surface()? {
            ContactSurface::Round { cylinder, .. } => Some((cylinder.origin, cylinder.axis)),
            _ => None,
        }
    }

    fn normal(&self) -> Option<Vec3> {
        match self.surface()? {
            ContactSurface::Flat { normal, .. } => Some(normal),
            _ => None,
        }
    }

    /// What it holds of a part in contact with it.
    fn contact(&self) -> Option<Held> {
        held(self.surface()?)
    }

    fn id(&self, kind: &str) -> String {
        format!("{kind}:{}", self.key)
    }
}

fn held(surface: ContactSurface) -> Option<Held> {
    match surface {
        ContactSurface::Flat { point, normal } => Some(Held::Flat { point: point.into(), normal: normal.into() }),
        ContactSurface::Round { cylinder, .. } => Some(Held::Round { point: cylinder.origin.into(), axis: cylinder.axis.into() }),
        ContactSurface::Other => None,
    }
}

/// How early a function is a datum: the lower the earlier. `None`: it never is one by itself.
fn importance(role: Role, common: bool) -> Option<u8> {
    Some(match role {
        Role::BearingSeat if common => 0,
        Role::Support => 1,
        Role::Centring => 2,
        Role::BearingSeat => 3,
        Role::SlidingGuide => 4,
        Role::LocatingPin => 5,
        Role::Stop => 6,
        Role::PressFit => 7,
        Role::Seal | Role::Thread | Role::Keyway | Role::RetainingGroove | Role::Free => return None,
    })
}

fn function(role: Role) -> &'static str {
    match role {
        Role::Support => "support",
        Role::Centring => "centring",
        Role::LocatingPin => "stops turning",
        Role::SlidingGuide => "sliding guide",
        Role::PressFit => "press fit",
        Role::Stop => "stop",
        Role::Seal => "seal",
        Role::Thread => "thread",
        Role::BearingSeat => "bearing seat",
        Role::Keyway => "keyway",
        Role::RetainingGroove => "retaining groove",
        Role::Free => "free surface",
    }
}

/// `n` to three decimals, without trailing zeros.
fn number(n: f64) -> String {
    let n = (n * 1000.0).round() / 1000.0;
    if n == 0.0 { "0".into() } else { n.to_string() }
}

/// The decimals a tolerance is said with at most: 0.0001 in is a tolerance.
const TOLERANCE_DECIMALS: u8 = 6;
/// The decimals a place is said with at most.
const PLACE_DECIMALS: u8 = 3;

/// The number of a length in `units`, without trailing zeros.
fn in_units(mm: f64, units: &str, decimals: u8) -> String {
    let text = length_number(mm, units, decimals);
    let text = if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.') } else { &text };
    if text == "-0" { "0".into() } else { text.into() }
}

/// A tolerance with its unit, as the design reads lengths.
fn tolerance(mm: f64, units: &str) -> String {
    format!("{} {}", in_units(mm, units, TOLERANCE_DECIMALS), unit_scale(units).1)
}

/// A direction in words: `Z`, or its three parts.
fn direction(d: Vec3) -> String {
    let named = [("X", Vec3::new(1.0, 0.0, 0.0)), ("Y", Vec3::new(0.0, 1.0, 0.0)), ("Z", Vec3::new(0.0, 0.0, 1.0))];
    match named.iter().find(|(_, axis)| directions_parallel(d.into(), (*axis).into(), PARALLEL_ANGLE)) {
        Some((name, _)) => (*name).into(),
        None => format!("({}, {}, {})", number(d.x), number(d.y), number(d.z)),
    }
}

/// What stays free in words, each coordinate written by `number` in `unit`.
pub fn free_words(free: &FreeResult, unit: &str, number: impl Fn(f64) -> String) -> String {
    let mut words: Vec<String> = free.slides.iter().map(|d| format!("slides along {}", direction((*d).into()))).collect();
    words.extend(free.turns.iter().map(|t| {
        let [x, y, z] = t.point.map(&number);
        format!("turns about {} through ({x}, {y}, {z}) {unit}", direction(t.axis.into()))
    }));
    if words.is_empty() { "nothing stays free".into() } else { words.join(", ") }
}

fn free_result(free: &Free, units: &str) -> FreeResult {
    let turns = free.turns.iter().map(|t| FreeTurnResult { axis: t.axis, point: t.point }).collect();
    let mut out = FreeResult { slides: free.slides.clone(), turns, text: String::new() };
    out.text = free_words(&out, unit_scale(units).1, |mm| in_units(mm, units, PLACE_DECIMALS));
    out
}

/// The functions `request` asks about, each with its faces on the model.
fn facts(s: &Session, request: &SuggestParams, cmd: &str) -> Result<Vec<Fact>> {
    let component = request.component;
    if component != 0 && !s.doc.components.iter().any(|c| c.id == component) {
        return Err(bad(cmd, format!("no component {component}")));
    }
    let mut out: Vec<Fact> = Vec::new();
    if let Some(id) = request.clear.iter().find(|id| !s.doc.face_roles.iter().any(|r| r.id == **id && r.component == component)) {
        return Err(bad(cmd, format!("component {component} has no function {id}")));
    }
    let cleared = |r: &FaceRole| request.clear.contains(&r.id);
    let mut wanted: Vec<&FaceRole> = s.doc.face_roles.iter().filter(|r| r.component == component && !cleared(r)).collect();
    if let Some(ids) = &request.roles {
        if let Some(id) = ids.iter().find(|id| !wanted.iter().any(|r| r.id == **id)) {
            return Err(bad(cmd, format!("component {component} has no function {id}")));
        }
        wanted.retain(|r| ids.contains(&r.id));
    }
    for role in wanted {
        if request.draft.iter().any(|d| d.role == Some(role.id)) {
            continue;
        }
        out.push(Fact { key: role.id.to_string(), saved: true, role: role.clone(), found: contact(s, role) });
    }
    for DraftParam { key, role, set } in &request.draft {
        let base = match role {
            Some(id) => Some(s.doc.face_roles.iter().find(|r| r.id == *id && !cleared(r)).ok_or_else(|| bad(cmd, format!("no function {id}")))?),
            None => None,
        };
        let key = match (key, role) {
            (_, Some(id)) => id.to_string(),
            (Some(key), None) => key.clone(),
            (None, None) => return Err(bad(cmd, "give a draft a `key`, or the `role` it changes")),
        };
        let plain = !key.is_empty() && key.len() <= 40 && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        if !plain || role.is_none() && key.chars().all(|c| c.is_ascii_digit()) {
            return Err(bad(cmd, "a draft's `key` is a short word of letters, digits, `-` and `_`, and not a number alone"));
        }
        if out.iter().any(|f| f.key == key) {
            return Err(bad(cmd, format!("two functions are called `{key}`")));
        }
        let mut set = set.clone();
        if base.is_none() {
            set.component = Some(set.component.unwrap_or(component));
            if set.faces.as_ref().is_none_or(Vec::is_empty) {
                return Err(bad(cmd, format!("pick the faces of `{key}`")));
            }
        }
        let (role, found) = with(s, base, role.unwrap_or(0), &set, cmd)?;
        if role.component != component {
            return Err(bad(cmd, format!("`{key}` belongs to component {}, not {component}", role.component)));
        }
        out.push(Fact { key, saved: base.is_some(), role, found: Ok(found) });
    }
    let mut all: Vec<FaceRole> = s.doc.face_roles.iter().filter(|r| !cleared(r) && !out.iter().any(|f| f.role.id == r.id)).cloned().collect();
    all.extend(out.iter().zip(1u64..).map(|(f, n)| FaceRole { id: if f.saved { f.role.id } else { u64::MAX - n }, ..f.role.clone() }));
    face_roles::validate(&all).map_err(|e| bad(cmd, e.to_string()))?;
    Ok(out)
}

/// A datum order and what it holds.
#[derive(Clone, Debug)]
struct Order {
    /// Each datum's functions, by their places in the facts.
    datums: Vec<Vec<usize>>,
    adds: Vec<usize>,
    holds: usize,
}

/// Nothing held yet of the part the functions are on.
fn nothing_held(facts: &[Fact]) -> Option<HeldMoves> {
    let points: Vec<[f64; 3]> = facts.iter().filter_map(Fact::face).map(|f| f.at.into()).collect();
    HeldMoves::about(&points)
}

fn add(held: &mut HeldMoves, facts: &[Fact], datum: &[usize]) -> usize {
    datum.iter().filter_map(|i| facts.get(*i)?.contact()).map(|c| held.add(&c)).sum()
}

/// Whether the round faces of two functions are on one axis.
fn coaxial(a: &Fact, b: &Fact) -> bool {
    let (Some(one), Some(other), Some(p), Some(q)) = (a.axis(), b.axis(), a.face(), b.face()) else { return false };
    let size = <[f64; 3]>::from(p.at).into_iter().chain(<[f64; 3]>::from(q.at)).fold(1.0, |most: f64, c| most.max(c.abs()));
    same_line(one, other, PARALLEL_ANGLE, on_body_tolerance(size))
}

/// What can be a datum: the bearing seats on one axis together, and every other function that
/// touches another part, the more important ones first.
fn candidates(facts: &[Fact]) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = Vec::new();
    let seats = facts.iter().enumerate().filter(|(_, f)| f.role.role == Role::BearingSeat && f.axis().is_some());
    for (i, seat) in seats {
        let same = |datum: &Vec<usize>| datum.first().and_then(|j| facts.get(*j)).is_some_and(|f| coaxial(f, seat));
        match out.iter_mut().find(|datum| same(datum)) {
            Some(datum) if datum.len() < solidcraft_geom::gdt::MAX_COMMON => datum.push(i),
            _ => out.push(vec![i]),
        }
    }
    let alone = |(_, f): &(usize, &Fact)| f.role.role != Role::BearingSeat && importance(f.role.role, false).is_some() && f.contact().is_some();
    out.extend(facts.iter().enumerate().filter(alone).map(|(i, _)| vec![i]));
    out.sort_by(|a, b| before(facts, a, b));
    out.truncate(MOST_CANDIDATES);
    out
}

fn rank(facts: &[Fact], datum: &[usize]) -> u8 {
    datum.first().and_then(|i| facts.get(*i)).and_then(|f| importance(f.role.role, datum.len() > 1)).unwrap_or(u8::MAX)
}

fn area(facts: &[Fact], datum: &[usize]) -> f64 {
    datum.iter().filter_map(|i| facts.get(*i)?.area()).sum()
}

/// Which of two datums goes first: the more important function, then the larger contact.
fn before(facts: &[Fact], a: &[usize], b: &[usize]) -> std::cmp::Ordering {
    let larger = || if equal(area(facts, a), area(facts, b)) { std::cmp::Ordering::Equal } else { area(facts, b).total_cmp(&area(facts, a)) };
    rank(facts, a).cmp(&rank(facts, b)).then_with(larger)
}

fn equal(a: f64, b: f64) -> bool {
    (a - b).abs() <= SAME_AREA * a.max(b)
}

/// Every order in which each datum holds something more, the best first: the most movements, then
/// the fewest datums, then the more important function and the larger contact first.
fn orders(facts: &[Fact]) -> Vec<Order> {
    let Some(nothing) = nothing_held(facts) else { return Vec::new() };
    let candidates = candidates(facts);
    let mut open = vec![(Order { datums: Vec::new(), adds: Vec::new(), holds: 0 }, nothing)];
    let mut out: Vec<Order> = Vec::new();
    while let Some((order, held)) = open.pop() {
        for datum in candidates.iter().filter(|d| order.datums.len() < MOST_DATUMS && !order.datums.contains(d)) {
            let mut held = held.clone();
            let adds = add(&mut held, facts, datum);
            if adds == 0 {
                continue;
            }
            let mut next = order.clone();
            next.datums.push(datum.clone());
            next.adds.push(adds);
            next.holds = held.count();
            open.push((next.clone(), held));
            out.push(next);
        }
    }
    let place = |datum: &Vec<usize>| candidates.iter().position(|c| c == datum);
    out.sort_by(|a, b| {
        let pairs = a.datums.iter().zip(&b.datums);
        b.holds.cmp(&a.holds).then(a.datums.len().cmp(&b.datums.len())).then_with(|| {
            pairs.map(|(x, y)| before(facts, x, y).then(place(x).cmp(&place(y)))).find(|o| o.is_ne()).unwrap_or(std::cmp::Ordering::Equal)
        })
    });
    out
}

/// The order `asked` for by the functions' names.
fn asked_order(facts: &[Fact], asked: &[Vec<String>], cmd: &str) -> Result<Order> {
    if asked.len() > MOST_DATUMS {
        return Err(bad(cmd, format!("a frame names at most {MOST_DATUMS} datums")));
    }
    let mut order = Order { datums: Vec::new(), adds: Vec::new(), holds: 0 };
    let mut held = nothing_held(facts);
    for names in asked {
        let mut datum = Vec::new();
        for name in names {
            let i = facts.iter().position(|f| f.key == *name).ok_or_else(|| bad(cmd, format!("`order`: no function `{name}`")))?;
            if order.datums.iter().flatten().chain(&datum).any(|j| *j == i) {
                return Err(bad(cmd, format!("`order` names `{name}` twice")));
            }
            if facts.get(i).and_then(Fact::contact).is_none() {
                return Err(bad(cmd, format!("`{name}` is on no flat or cylindrical face: it can't be a datum here")));
            }
            datum.push(i);
        }
        if datum.is_empty() || datum.len() > solidcraft_geom::gdt::MAX_COMMON {
            return Err(bad(cmd, format!("a datum in `order` has 1 to {} functions", solidcraft_geom::gdt::MAX_COMMON)));
        }
        let adds = held.as_mut().map_or(0, |held| add(held, facts, &datum));
        order.adds.push(adds);
        order.holds = held.as_ref().map_or(0, HeldMoves::count);
        order.datums.push(datum);
    }
    Ok(order)
}

fn keys(facts: &[Fact], datum: &[usize]) -> Vec<String> {
    datum.iter().filter_map(|i| facts.get(*i)).map(|f| f.key.clone()).collect()
}

fn order_choice(facts: &[Fact], order: &Order) -> OrderChoice {
    let words: Vec<String> = order
        .datums
        .iter()
        .zip(&order.adds)
        .map(|(datum, adds)| {
            let role = datum.first().and_then(|i| facts.get(*i)).map_or("", |f| function(f.role.role));
            format!("{role} holds {adds}")
        })
        .collect();
    OrderChoice {
        order: order.datums.iter().map(|d| keys(facts, d)).collect(),
        adds: order.adds.clone(),
        holds: order.holds,
        reason: format!("{}: {} of 6 movements", words.join(", "), order.holds),
    }
}

/// Where another order is as good as `order`: two datums of the same function and size.
fn ambiguities(facts: &[Fact], order: &Order, others: &[Order]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for other in others.iter().filter(|o| o.holds == order.holds && o.datums.len() == order.datums.len()) {
        let mut differ = order.datums.iter().zip(&other.datums).filter(|(a, b)| a != b);
        let Some((a, b)) = differ.next() else { continue };
        if before(facts, a, b).is_ne() {
            continue;
        }
        let name = |d: &[usize]| keys(facts, d).join("-");
        let role = a.first().and_then(|i| facts.get(*i)).map_or("", |f| function(f.role.role));
        let mut pair = [name(a), name(b)];
        pair.sort();
        let [one, two] = pair;
        let text = format!("{one} and {two} have the same function ({role}) and the same size: either can come first, so choose with `order`");
        if !out.contains(&text) {
            out.push(text);
        }
    }
    out
}

/// An annotation the component has, with what it is on.
struct OnModel {
    plane: u64,
    item: Item,
    on: Element,
}

enum Item {
    Datum { id: u64, letters: String },
    Frame { id: u64, characteristic: Characteristic, datums: Vec<DatumReference>, value_mm: f64 },
    Dimension { constraint: Box<Constraint>, links: Vec<(String, Vec<String>)> },
}

/// Every annotation of `component`.
fn on_model(s: &Session, component: u64) -> Vec<OnModel> {
    let mut out = Vec::new();
    for plane in s.doc.annotations.planes.iter().filter(|p| p.component == component) {
        let now: PlaneNow = plane_now(s, plane);
        let mut push = |item, controls: &ModelControls| out.push(OnModel { plane: plane.id, item, on: rules::element(s, plane, &now, controls) });
        for d in &plane.datums {
            push(Item::Datum { id: d.id, letters: d.letters.clone() }, &d.controls);
        }
        for f in &plane.frames {
            let item = Item::Frame { id: f.id, characteristic: f.characteristic, datums: f.datums.clone(), value_mm: f.zone.value_mm };
            push(item, &f.controls);
        }
        for c in plane.sketch.constraints.iter().filter(|c| is_size_dimension(&plane.sketch, &c.id) && !now.is_lost(&c.id)) {
            // What it is measured on, by the names of the faces there: an edge's name is its faces' names.
            let links = dimension_links(&plane.sketch, c)
                .into_iter()
                .filter_map(|l| match &l.source {
                    LinkSource::Edge { body, .. } => Some((body.clone(), l.edge_name.clone().or_else(|| l.curve_edges.first().cloned())?)),
                    LinkSource::Face { body, .. } => Some((body.clone(), l.face_name.clone()?)),
                    _ => None,
                })
                .map(|(body, name)| (body, name.split('~').next().unwrap_or_default().split('|').map(str::to_owned).collect()))
                .collect();
            push(Item::Dimension { constraint: Box::new(c.clone()), links }, &ModelControls::Dimension { constraint: c.id.clone() });
        }
    }
    out
}

impl OnModel {
    /// Whether it is on the faces of `fact`.
    fn is_on(&self, s: &Session, fact: &Fact) -> bool {
        let Ok(found) = &fact.found else { return false };
        self.on.parts().iter().any(|part| fact.role.faces.iter().zip(&found.faces).any(|(f, c)| s.doc.is_on_contact(&s.model, part, &f.face, c)))
    }

    /// Whether it is a diameter or radius.
    fn is_round_size(&self) -> bool {
        matches!(&self.item, Item::Dimension { constraint, .. }
            if matches!(constraint.kind, ConstraintKind::Diameter { .. } | ConstraintKind::Radius { .. } | ConstraintKind::LinearDiameter { .. }))
    }

    /// Whether it is a distance with one end on each of two flat faces.
    fn is_between(&self, a: &Fact, b: &Fact) -> bool {
        let Item::Dimension { links, .. } = &self.item else { return false };
        let on = |f: &Fact, (body, faces): &(String, Vec<String>)| f.role.faces.iter().any(|x| x.face.body == *body && faces.contains(&x.face.name));
        !self.is_round_size() && links.iter().enumerate().any(|(i, one)| on(a, one) && links.iter().enumerate().any(|(j, two)| i != j && on(b, two)))
    }

    fn made(&self) -> MadeResult {
        let (kind, id) = match &self.item {
            Item::Datum { id, .. } => ("datum", Value::from(*id)),
            Item::Frame { id, .. } => ("frame", Value::from(*id)),
            Item::Dimension { constraint, .. } => ("dimension", Value::from(constraint.id.clone())),
        };
        MadeResult { suggestion: String::new(), kind: kind.into(), id, plane: Some(self.plane), source: None }
    }
}

/// How far a dimension's tolerance reaches from end to end; `None` for a fit, whose width depends
/// on its class, and for none.
fn width_mm(tolerance: Option<&DimensionTolerance>) -> Option<f64> {
    match tolerance? {
        DimensionTolerance::PlusMinus { plus, minus } => Some((plus + minus).abs()),
        DimensionTolerance::Limits { upper, lower } => Some((upper - lower).abs()),
        DimensionTolerance::Fit { .. } => None,
    }
}

/// What a suggestion makes.
#[derive(Clone, Debug)]
enum Make {
    Datum,
    Size,
    Distance { from: usize },
    Frame { characteristic: Characteristic, on_size: bool },
    Nothing,
}

/// A suggestion with what it needs to be made.
struct Plan {
    shown: Suggestion,
    fact: usize,
    make: Make,
    /// The suggested datums: compartments of functions.
    datums: Vec<Vec<usize>>,
    /// Points on the edges a dimension is measured at.
    ends: Vec<Vec3>,
}

impl Plan {
    fn command(&self) -> &'static str {
        match self.make {
            Make::Datum => "annotation.datum.add",
            Make::Frame { .. } => "annotation.frame.add",
            Make::Size | Make::Distance { .. } | Make::Nothing => "sketch.dimension",
        }
    }
}

/// Everything worked out for a request.
struct Worked {
    component: u64,
    /// The design's length unit.
    units: String,
    facts: Vec<Fact>,
    model: Vec<OnModel>,
    order: Order,
    others: Vec<Order>,
    plans: Vec<Plan>,
    /// Each function's letters: its datum's on the model, or the ones suggested.
    letters: BTreeMap<usize, String>,
}

/// Where annotations can go: each plane of the component, and where it is.
fn planes(s: &Session, component: u64) -> Vec<(u64, Plane)> {
    let (values, state) = (s.doc.evaluation_values(), s.model.state());
    let mine = s.doc.annotations.planes.iter().filter(|p| p.component == component);
    mine.filter_map(|p| Some((p.id, s.doc.annotation_plane_frame(&values, &state, p).ok()?))).collect()
}

const VIEWS: [&str; 3] = ["front", "top", "right"];

/// The plane to look along `axis` on, or, `across`, to see it from the side: the one asked for, one
/// the component has, else a standard view.
fn plane_for(planes: &[(u64, Plane)], asked: Option<u64>, axis: Vec3, across: bool) -> Option<(SuggestionPlane, Plane)> {
    let fits = |plane: &Plane| {
        let angle = lines_angle_deg(plane.normal().into(), axis.into());
        angle.is_some_and(|a| (a - if across { 90.0 } else { 0.0 }).abs() <= PARALLEL_ANGLE.to_degrees())
    };
    let first = planes.iter().filter(|(id, _)| Some(*id) == asked).chain(planes);
    if let Some((id, plane)) = first.clone().find(|(_, plane)| fits(plane)) {
        return Some((SuggestionPlane::Plane(*id), *plane));
    }
    let view = VIEWS.iter().find_map(|view| view_plane(view).filter(|p| fits(p)).map(|p| (SuggestionPlane::View((*view).into()), p)));
    // A slanted face is still read from any side.
    view.or_else(|| if across { first.map(|(id, plane)| (SuggestionPlane::Plane(*id), *plane)).next() } else { None })
        .or_else(|| across.then(|| view_plane("front").map(|p| (SuggestionPlane::View("front".into()), p))).flatten())
}

fn word(characteristic: Characteristic) -> String {
    serde_json::to_value(characteristic).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
}

/// Builds the suggestions of a request.
struct Builder<'a> {
    s: &'a Session,
    facts: &'a [Fact],
    model: &'a [OnModel],
    order: &'a Order,
    letters: &'a BTreeMap<usize, String>,
    planes: Vec<(u64, Plane)>,
    asked: Option<u64>,
    plans: Vec<Plan>,
}

impl Builder<'_> {
    fn blank(&self, fact: &Fact, kind: SuggestionKind, name: &str, reason: String) -> Suggestion {
        Suggestion {
            id: fact.id(name),
            role: fact.key.clone(),
            kind,
            characteristic: None,
            state: SuggestionState::Ready,
            reason,
            remedy: None,
            open: Vec::new(),
            open_reason: None,
            fit: None,
            diameter: false,
            letters: None,
            needs: Vec::new(),
            datums: Vec::new(),
            on_model: None,
            plane: None,
            at: None,
            commands: Vec::new(),
        }
    }

    /// The plane of what lies on `fact`: square to a round face's axis, along a flat face's normal.
    fn plane(&self, fact: &Fact) -> Option<SuggestionPlane> {
        let found = match fact.surface()? {
            ContactSurface::Round { cylinder, .. } => plane_for(&self.planes, self.asked, cylinder.axis, false),
            ContactSurface::Flat { normal, .. } => plane_for(&self.planes, self.asked, normal, true),
            ContactSurface::Other => None,
        };
        found.map(|(plane, _)| plane)
    }

    fn push(&mut self, fact: usize, make: Make, datums: Vec<Vec<usize>>, shown: Suggestion) {
        self.plans.push(Plan { shown, fact, make, datums, ends: Vec::new() });
    }

    fn datum(&mut self, i: usize, reason: String) {
        let Some(fact) = self.facts.get(i) else { return };
        let mut shown = self.blank(fact, SuggestionKind::Datum, "datum", reason);
        shown.letters = self.letters.get(&i).cloned();
        shown.plane = self.plane(fact);
        if let Some(there) = self.model.iter().find(|m| matches!(m.item, Item::Datum { .. }) && m.is_on(self.s, fact)) {
            shown.state = SuggestionState::Present;
            shown.on_model = Some(there.made());
        }
        self.available(&mut shown, fact);
        self.push(i, Make::Datum, Vec::new(), shown);
    }

    /// Without a plane it can't be made.
    fn available(&self, shown: &mut Suggestion, fact: &Fact) {
        if shown.plane.is_none() && matches!(shown.state, SuggestionState::Ready | SuggestionState::NeedsValue) {
            shown.state = SuggestionState::NotAvailable;
            let axis = fact.axis().map_or_else(String::new, |(_, d)| format!(" ({})", direction(d)));
            shown.reason = format!("there is no annotation plane square to its axis{axis}");
            shown.remedy = Some("add one on a flat face square to it with annotation.plane.add {on: {face}}".into());
        }
    }

    fn size(&mut self, i: usize) {
        let Some(fact) = self.facts.get(i) else { return };
        let role = fact.role.role;
        let reason = match role {
            Role::Thread => "a thread: its callout gives the size, and this diameter carries its position".to_owned(),
            _ => format!("{}: its diameter decides how the parts go together", function(role)),
        };
        let mut shown = self.blank(fact, SuggestionKind::Size, "size", reason);
        shown.fit = fact.role.fit.as_ref().map(fit_result);
        shown.plane = self.plane(fact);
        if shown.fit.is_none() && role != Role::Thread {
            shown.open.push("fit".into());
            shown.open_reason = Some(match (role, fact.role.load) {
                (Role::BearingSeat, None) => {
                    "it isn't known whether the load turns against this seat or stays on one place, and that decides the fit: say it with `load`, or choose the fit".into()
                }
                _ => "no fit was chosen for it: SolidCraft doesn't suggest one".into(),
            });
        }
        if let Some(there) = self.size_of(fact) {
            shown.on_model = Some(there.made());
            shown.state = SuggestionState::Present;
            if let (Some(fit), Item::Dimension { constraint, .. }) = (&fact.role.fit, &there.item) {
                let has = match &constraint.tolerance {
                    Some(DimensionTolerance::Fit { fit }) => fit.clone(),
                    Some(_) => "another tolerance".into(),
                    None => "no tolerance".into(),
                };
                if has != fit.fit {
                    shown.state = SuggestionState::Conflict;
                    shown.reason =
                        format!("the function has the fit {}, and dimension {} on the model has {has}: it stays as it is", fit.fit, constraint.id);
                    shown.remedy = Some("change the dimension with sketch.dimension_tolerance, or the function's fit".into());
                }
            }
        }
        self.available(&mut shown, fact);
        let end = fact.face().and_then(|f| self.s.doc.round_end(&self.s.model, &f.face));
        if end.is_none() && shown.state == SuggestionState::Ready {
            shown.state = SuggestionState::NotAvailable;
            shown.reason = "the cylinder ends in no round edge a diameter can be measured at".into();
            shown.remedy = Some("dimension it yourself with sketch.dimension on an annotation plane".into());
        }
        self.push(i, Make::Size, Vec::new(), shown);
        if let Some(plan) = self.plans.last_mut() {
            plan.ends = end.into_iter().collect();
        }
    }

    fn size_of(&self, fact: &Fact) -> Option<&OnModel> {
        self.model.iter().find(|m| m.is_round_size() && m.is_on(self.s, fact))
    }

    fn frame(&mut self, i: usize, characteristic: Characteristic, on_size: bool, datums: Vec<Vec<usize>>, reason: String) {
        let Some(fact) = self.facts.get(i) else { return };
        let name = word(characteristic);
        let mut shown = self.blank(fact, SuggestionKind::Frame, &name, reason);
        shown.characteristic = Some(name);
        shown.state = SuggestionState::NeedsValue;
        shown.open.push("value".into());
        shown.diameter = on_size;
        shown.plane = self.plane(fact);
        shown.needs = datums.iter().flatten().filter_map(|j| self.facts.get(*j)).map(|f| f.id("datum")).collect();
        shown.datums = datums.iter().map(|d| d.iter().filter_map(|j| self.letters.get(j).cloned()).collect()).collect();
        if on_size {
            shown.needs.insert(0, fact.id("size"));
        }
        let same = |m: &&OnModel| matches!(&m.item, Item::Frame { characteristic: c, .. } if *c == characteristic) && m.is_on(self.s, fact);
        if let Some(there) = self.model.iter().find(same)
            && let Item::Frame { id, datums: has, value_mm, .. } = &there.item
        {
            let has: Vec<Vec<String>> = has.iter().map(|d| d.letters().map(str::to_owned).collect()).collect();
            shown.on_model = Some(there.made());
            shown.open.clear();
            if has == shown.datums {
                shown.state = SuggestionState::Present;
            } else {
                shown.state = SuggestionState::Conflict;
                let value = tolerance(*value_mm, &self.s.doc.units);
                shown.reason = format!("frame {id} on the model already asks for {value} to {}: it stays as it is", compartments(&has));
                shown.remedy = Some("leave the suggestion out, or change that frame with annotation.frame.edit".into());
            }
        }
        self.available(&mut shown, fact);
        self.push(i, Make::Frame { characteristic, on_size }, datums, shown);
    }

    fn distance(&mut self, i: usize, from: usize) {
        let (Some(fact), Some(datum)) = (self.facts.get(i), self.facts.get(from)) else { return };
        let letters = self.letters.get(&from).cloned().unwrap_or_default();
        let reason = format!("{}: its place along the part is measured from datum {letters}, the face it works from", function(fact.role.role));
        let mut shown = self.blank(fact, SuggestionKind::Distance, "distance", reason);
        shown.open.push("tolerance".into());
        shown.plane = self.plane(fact);
        if let Some(there) = self.model.iter().find(|m| m.is_between(fact, datum)) {
            shown.state = SuggestionState::Present;
            shown.on_model = Some(there.made());
        }
        let sight = plane_for(&self.planes, self.asked, fact.normal().unwrap_or(Vec3::new(0.0, 0.0, 1.0)), true).map(|(_, p)| p.normal());
        let edge = |f: &Fact| self.s.doc.edge_seen_along(&self.s.model, &f.face()?.face, sight?);
        let ends: Vec<Vec3> = [edge(fact), edge(datum)].into_iter().flatten().collect();
        if ends.len() < 2 && shown.state == SuggestionState::Ready {
            shown.state = SuggestionState::NotAvailable;
            shown.reason = "a face has no edge a distance can be measured to".into();
            shown.remedy = Some("dimension it yourself with sketch.dimension on an annotation plane".into());
        }
        self.push(i, Make::Distance { from }, Vec::new(), shown);
        if let Some(plan) = self.plans.last_mut() {
            plan.ends = ends;
        }
    }

    fn finish(&mut self, i: usize) {
        let Some(fact) = self.facts.get(i) else { return };
        let reason = format!("{}: its surface texture matters, and the model has no annotation for one yet", function(fact.role.role));
        let mut shown = self.blank(fact, SuggestionKind::Finish, "finish", reason);
        shown.state = SuggestionState::NotAvailable;
        shown.remedy = Some("put the surface texture symbol on the drawing".into());
        shown.open.push("value".into());
        self.push(i, Make::Nothing, Vec::new(), shown);
    }

    /// The suggestions for a function that is datum number `step` of the order, or none.
    fn function(&mut self, i: usize, step: Option<usize>) {
        use Characteristic as C;
        let Some(fact) = self.facts.get(i) else { return };
        let role = fact.role.role;
        let order = self.order.datums.clone();
        if role == Role::Free {
            return;
        }
        let first = order.first().cloned().unwrap_or_default();
        let base = first.first().and_then(|j| self.facts.get(*j));
        let base_name = compartments(std::slice::from_ref(&first.iter().filter_map(|j| self.letters.get(j).cloned()).collect::<Vec<_>>()));
        // What is held before it: a datum names those before it, everything else names all.
        let earlier: Vec<Vec<usize>> = order.iter().take(step.unwrap_or(order.len())).cloned().collect();
        match fact.surface() {
            Some(ContactSurface::Flat { normal, .. }) => {
                if step == Some(0) || matches!(role, Role::Support | Role::SlidingGuide | Role::Seal) {
                    self.frame(i, C::Flatness, false, Vec::new(), format!("{}: the other part lies on it", function(role)));
                }
                if step != Some(0)
                    && let Some(base) = base
                {
                    let axis = base.axis().map(|(_, d)| d);
                    let along = |d: Vec3| directions_parallel(normal.into(), d.into(), PARALLEL_ANGLE);
                    let square = |d: Vec3| lines_angle_deg(normal.into(), d.into()).is_some_and(|a| (a - 90.0).abs() <= PARALLEL_ANGLE.to_degrees());
                    let what = match (axis, base.normal()) {
                        (Some(axis), _) if along(axis) => Some((C::CircularRunout, format!("{}: it runs true about {base_name}", function(role)))),
                        (Some(axis), _) if square(axis) => Some((C::Parallelism, format!("parallel to {base_name}"))),
                        (None, Some(n)) if along(n) => Some((C::Parallelism, format!("parallel to {base_name}"))),
                        (None, Some(n)) if square(n) => Some((C::Perpendicularity, format!("square to {base_name}"))),
                        _ => None,
                    };
                    if let Some((characteristic, reason)) = what {
                        self.frame(i, characteristic, false, vec![first.clone()], reason);
                    }
                }
                let parallel = |j: &usize| {
                    let n = self.facts.get(*j).and_then(Fact::normal);
                    *j != i && n.is_some_and(|n| directions_parallel(n.into(), normal.into(), PARALLEL_ANGLE))
                };
                let from = order.iter().take(step.unwrap_or(order.len())).filter(|d| d.len() == 1).flatten().copied().find(parallel);
                if let Some(from) = from {
                    self.distance(i, from);
                }
            }
            Some(ContactSurface::Round { .. }) => {
                self.size(i);
                if matches!(role, Role::BearingSeat | Role::PressFit | Role::SlidingGuide) {
                    self.frame(i, C::Cylindricity, false, Vec::new(), format!("{}: the parts touch all round", function(role)));
                }
                let common = step == Some(0) && first.len() > 1;
                let round = base.is_some_and(|b| b.axis().is_some());
                if common || step != Some(0) && round && base.is_some_and(|b| coaxial(b, fact)) {
                    self.frame(i, C::CircularRunout, false, vec![first.clone()], format!("{}: it runs true about {base_name}", function(role)));
                } else if step == Some(1)
                    && let (Some(n), Some((_, axis))) = (base.and_then(Fact::normal), fact.axis())
                    && directions_parallel(n.into(), axis.into(), PARALLEL_ANGLE)
                {
                    self.frame(i, C::Perpendicularity, true, vec![first.clone()], format!("{}: square to {base_name}", function(role)));
                } else if !earlier.is_empty() {
                    self.frame(i, C::Position, true, earlier, format!("{}: it has to be where the other part expects it", function(role)));
                }
            }
            _ => {}
        }
        if matches!(role, Role::Seal | Role::BearingSeat | Role::SlidingGuide) {
            self.finish(i);
        }
        if role == Role::Keyway {
            let Some(fact) = self.facts.get(i) else { return };
            let mut shown = self.blank(fact, SuggestionKind::Size, "width", "keyway: its width decides how the key sits".into());
            shown.state = SuggestionState::NotAvailable;
            shown.remedy = Some("dimension the two sides on an annotation plane, then add a symmetry frame to that width".into());
            self.push(i, Make::Nothing, Vec::new(), shown);
        }
    }
}

/// Datums in words: `A, B-C`.
fn compartments(datums: &[Vec<String>]) -> String {
    if datums.is_empty() { "no datum".into() } else { datums.iter().map(|d| d.join("-")).collect::<Vec<_>>().join(", ") }
}

fn work(s: &Session, request: &SuggestParams, cmd: &str) -> Result<Worked> {
    let component = request.component;
    let facts = facts(s, request, cmd)?;
    let model = on_model(s, component);
    let mut found = orders(&facts);
    let order = match &request.order {
        Some(asked) => asked_order(&facts, asked, cmd)?,
        None if found.is_empty() => Order { datums: Vec::new(), adds: Vec::new(), holds: 0 },
        None => found.remove(0),
    };
    found.retain(|o| o.datums != order.datums);
    if request.plane.is_some_and(|id| s.doc.annotations.plane(id).is_none_or(|p| p.component != component)) {
        return Err(bad(cmd, format!("component {component} has no such annotation plane")));
    }

    let mut taken: BTreeSet<String> = s.doc.annotations.datums_of(component).map(|d| d.letters.clone()).collect();
    let mut letters = BTreeMap::new();
    for i in order.datums.iter().flatten() {
        let Some(fact) = facts.get(*i) else { continue };
        let there = model.iter().find_map(|m| match &m.item {
            Item::Datum { letters, .. } if m.is_on(s, fact) => Some(letters.clone()),
            _ => None,
        });
        let Some(name) = there.or_else(|| next_letter(taken.iter().map(String::as_str))) else { continue };
        taken.insert(name.clone());
        letters.insert(*i, name);
    }

    let largest = facts.iter().filter(|f| f.role.role == Role::Support).filter_map(Fact::area).fold(0.0, f64::max);
    let mut b = Builder {
        s,
        facts: &facts,
        model: &model,
        order: &order,
        letters: &letters,
        planes: planes(s, component),
        asked: request.plane,
        plans: Vec::new(),
    };
    let mut holds = 0;
    for (datum, adds) in order.datums.iter().zip(&order.adds) {
        holds += adds;
        for i in datum {
            let Some(fact) = facts.get(*i) else { continue };
            b.datum(*i, step_reason(fact, datum.len() > 1, *adds, holds, largest));
        }
    }
    for (step, datum) in order.datums.iter().enumerate() {
        for i in datum {
            b.function(*i, Some(step));
        }
    }
    for i in (0..facts.len()).filter(|i| !order.datums.iter().flatten().any(|j| j == i)) {
        b.function(i, None);
    }
    let mut plans = b.plans;
    place(s, component, &facts, &mut plans);
    let worked = Worked { component, units: s.doc.units.clone(), facts, model, order, others: found, plans: Vec::new(), letters };
    for plan in &mut plans {
        let shown = AcceptParam {
            id: plan.shown.id.clone(),
            value_mm: None,
            source: Default::default(),
            letters: plan.shown.letters.clone(),
            datums: None,
            at: None,
        };
        let ready = matches!(plan.shown.state, SuggestionState::Ready | SuggestionState::NeedsValue);
        plan.shown.commands = if ready { worked.commands(plan, &shown) } else { Vec::new() };
    }
    Ok(Worked { plans, ..worked })
}

/// Why a function is a datum, and what it holds.
fn step_reason(fact: &Fact, common: bool, adds: usize, holds: usize, largest: f64) -> String {
    let what = match fact.role.role {
        Role::Support if fact.area().is_some_and(|a| equal(a, largest)) => "largest support".to_owned(),
        Role::BearingSeat if common => "bearing seats on one axis, together".to_owned(),
        role => function(role).to_owned(),
    };
    let held = match (adds, holds) {
        (0, _) => "holds nothing more".to_owned(),
        (1, 6) => "holds the last movement".to_owned(),
        (n, h) if n == h => format!("holds {n} of 6 movements"),
        (n, _) => format!("holds {n} more"),
    };
    format!("{what}, {held}")
}

/// Puts the labels of each plane beside the part, none on another.
fn place(s: &Session, component: u64, facts: &[Fact], plans: &mut [Plan]) {
    let frames: BTreeMap<u64, Plane> = planes(s, component).into_iter().collect();
    let state = s.model.state();
    let path = facts.iter().find_map(Fact::face).map(|f| f.face.path.clone()).unwrap_or_default();
    let mut corners: Vec<Vec3> = Vec::new();
    for b in state.bodies.iter().filter(|b| s.doc.model_body_component(b) == component && !b.body.is_mesh()) {
        if let (Ok(bounds), Ok(frame)) = (b.body.exact_bounds(), s.doc.body_frame_at(b, &path)) {
            let (lo, hi) = (bounds.min, bounds.max);
            let xs = [lo.x, hi.x].into_iter().flat_map(|x| [(x, lo.y), (x, hi.y)]);
            corners.extend(xs.flat_map(|(x, y)| [lo.z, hi.z].map(|z| solidcraft_doc::apply_point(&frame, Vec3::new(x, y, z)))));
        }
    }
    let used: BTreeSet<SuggestionPlane> = plans.iter().filter_map(|p| p.shown.plane.clone()).collect();
    for on in used {
        let plane = match &on {
            SuggestionPlane::Plane(id) => frames.get(id).copied(),
            SuggestionPlane::View(view) => view_plane(view),
        };
        let Some(plane) = plane else { continue };
        let mut here: Vec<(&mut Plan, Vec2)> = plans
            .iter_mut()
            .filter(|p| p.shown.plane.as_ref() == Some(&on))
            .filter_map(|p| {
                let at = facts.get(p.fact).and_then(Fact::face)?.at;
                Some((p, plane.to_local(at)))
            })
            .collect();
        let anchors: Vec<Vec2> = here.iter().map(|(_, at)| *at).collect();
        let Some(part) = reach(corners.iter().map(|c| plane.to_local(*c)).chain(anchors.iter().copied())) else { continue };
        for ((plan, _), at) in here.iter_mut().zip(label_columns(&anchors, part, LABELS)) {
            plan.shown.at = Some([at.x, at.y]);
        }
    }
}

fn face_pick(f: &RoleFace) -> Value {
    json!({"point": <[f64; 3]>::from(f.at), "path": f.face.path})
}

impl Worked {
    fn plan(&self, id: &str) -> Option<&Plan> {
        self.plans.iter().find(|p| p.shown.id == id)
    }

    /// The datums `plan` names with the letters `letters` gives each function: `None` where one has none.
    fn datum_params(&self, plan: &Plan, letters: &BTreeMap<usize, String>) -> Option<Value> {
        let compartment = |datum: &Vec<usize>| {
            let mut names = datum.iter().map(|i| letters.get(i).cloned());
            let first = names.next()??;
            let rest = names.collect::<Option<Vec<_>>>()?;
            let common: Vec<Value> = rest.into_iter().map(|l| json!({"letters": l})).collect();
            Some(if common.is_empty() { json!({"letters": first}) } else { json!({"letters": first, "common": common}) })
        };
        plan.datums.iter().map(compartment).collect::<Option<Vec<_>>>().map(Value::Array)
    }

    /// The commands that make `plan` as `chosen`, on a plane given as `"plane"` for one that isn't
    /// there yet, and on the size it needs as `"size"`.
    fn commands(&self, plan: &Plan, chosen: &AcceptParam) -> Vec<SuggestedCommand> {
        let command = |command: &str, params: Value| SuggestedCommand { command: command.into(), params };
        let mut out = Vec::new();
        let plane = match &plan.shown.plane {
            Some(SuggestionPlane::Plane(id)) => json!(id),
            Some(SuggestionPlane::View(view)) => {
                out.push(command("annotation.plane.add", json!({"component": self.component, "on": {"view": view}})));
                json!("plane")
            }
            None => return out,
        };
        let at = chosen.at.or(plan.shown.at).unwrap_or_default();
        let letters = self.letters.clone();
        if let Some(params) = self.params(plan, chosen, &plane, at, &letters, None) {
            out.push(command(plan.command(), params));
        }
        out
    }

    /// What the command of `plan` takes; `size` is the dimension a frame on a size controls.
    fn params(
        &self,
        plan: &Plan,
        chosen: &AcceptParam,
        plane: &Value,
        at: [f64; 2],
        letters: &BTreeMap<usize, String>,
        size: Option<&str>,
    ) -> Option<Value> {
        let fact = self.facts.get(plan.fact)?;
        let face = fact.face()?;
        let edge = |f: &Fact, at: Option<Vec3>| Some(json!({"edge": <[f64; 3]>::from(at?), "body": f.face()?.face.body}));
        // `sketch.dimension` reads a tolerance in the design's unit.
        let deviation = chosen.value_mm.map(|mm| mm * unit_scale(&self.units).0).map(|v| json!({"plus": v, "minus": v}));
        Some(match &plan.make {
            Make::Datum => {
                let controls = match size {
                    Some(size) => json!({"dimension": size}),
                    None => json!({"face": face_pick(face)}),
                };
                json!({"plane": plane, "controls": controls, "at": at, "letters": chosen.letters})
            }
            Make::Size => {
                let mut params = json!({"sketch": plane, "entities": [edge(fact, plan.ends.first().copied())?], "type": "diameter", "text_at": at});
                let fit = fact.role.fit.as_ref().map(|f| json!({"fit": f.fit}));
                if let (Some(tolerance), Some(o)) = (deviation.or(fit), params.as_object_mut()) {
                    o.insert("tolerance".into(), tolerance);
                }
                params
            }
            Make::Distance { from } => {
                let ends = [edge(fact, plan.ends.first().copied())?, edge(self.facts.get(*from)?, plan.ends.get(1).copied())?];
                let mut params = json!({"sketch": plane, "entities": ends, "type": "distance", "text_at": at});
                if let (Some(tolerance), Some(o)) = (deviation, params.as_object_mut()) {
                    o.insert("tolerance".into(), tolerance);
                }
                params
            }
            Make::Frame { characteristic, on_size } => {
                let controls = if *on_size { json!({"dimension": size.unwrap_or("size")}) } else { json!({"face": face_pick(face)}) };
                let datums = match &chosen.datums {
                    Some(given) => Value::Array(given.iter().map(DatumRefParam::params).collect()),
                    None => self.datum_params(plan, letters)?,
                };
                let mut params = json!({"plane": plane, "controls": controls, "at": at, "characteristic": word(*characteristic),
                    "diameter": on_size, "datums": datums});
                if let (Some(value), Some(o)) = (chosen.value_mm, params.as_object_mut()) {
                    o.insert("tolerance_mm".into(), json!(value));
                }
                params
            }
            Make::Nothing => return None,
        })
    }
}

/// What stands in the way of the picked suggestions.
struct Judge<'a> {
    s: &'a Session,
    worked: &'a Worked,
    accept: &'a [AcceptParam],
    /// Each function's datum letters once the picked suggestions are made.
    letters: BTreeMap<usize, String>,
    issues: Vec<Issue>,
}

fn omit(id: &str) -> Remedy {
    Remedy { act: RemedyAct::Omit, suggestion: id.into(), letters: None, datums: None, text: "leave it out".into() }
}

impl Judge<'_> {
    fn issue(&mut self, suggestion: &str, code: IssueCode, reason: String, mut remedies: Vec<Remedy>) {
        remedies.push(omit(suggestion));
        self.issues.push(Issue { suggestion: suggestion.into(), code, blocks: true, reason, remedies });
    }

    fn picked(&self, id: &str) -> Option<&AcceptParam> {
        self.accept.iter().find(|a| a.id == id)
    }

    /// The next letters neither the component nor a picked datum has.
    fn next(&self) -> Option<String> {
        let model = self.s.doc.annotations.datums_of(self.worked.component).map(|d| d.letters.as_str());
        next_letter(model.chain(self.accept.iter().filter_map(|a| a.letters.as_deref())))
    }

    fn run(&mut self) {
        let worked = self.worked;
        for (i, fact) in worked.facts.iter().enumerate() {
            let there = worked.model.iter().find_map(|m| match &m.item {
                Item::Datum { letters, .. } if m.is_on(self.s, fact) => Some(letters.clone()),
                _ => None,
            });
            let new = || self.picked(&fact.id("datum")).and_then(|a| a.letters.clone());
            if let Some(letters) = there.or_else(new) {
                self.letters.insert(i, letters);
            }
        }
        let mut seen = BTreeSet::new();
        for chosen in self.accept {
            let id = chosen.id.as_str();
            if !seen.insert(id) {
                self.issue(id, IssueCode::Twice, format!("{id} is given twice"), Vec::new());
                continue;
            }
            match worked.plan(id) {
                None => self.issue(id, IssueCode::Unknown, format!("nothing is suggested as {id} now: ask annotation.suggest again"), Vec::new()),
                Some(plan) => self.one(plan, chosen),
            }
        }
        for plan in worked.plans.iter().filter(|p| p.shown.state == SuggestionState::Conflict && !seen.contains(p.shown.id.as_str())) {
            let issue = Issue {
                suggestion: plan.shown.id.clone(),
                code: IssueCode::Conflict,
                blocks: false,
                reason: plan.shown.reason.clone(),
                remedies: Vec::new(),
            };
            self.issues.push(issue);
        }
        self.budgets();
    }

    fn one(&mut self, plan: &Plan, chosen: &AcceptParam) {
        let id = plan.shown.id.as_str();
        let on_model = || plan.shown.on_model.as_ref().map_or_else(String::new, |m| format!("{} {}", m.kind, plain(&m.id)));
        match plan.shown.state {
            SuggestionState::Present => {
                let reason = format!("the model has it already ({}): it isn't made twice, and what needs it uses that one", on_model());
                return self.issue(id, IssueCode::Duplicate, reason, Vec::new());
            }
            SuggestionState::Conflict => return self.issue(id, IssueCode::Conflict, plan.shown.reason.clone(), Vec::new()),
            SuggestionState::NotAvailable => return self.issue(id, IssueCode::NotAvailable, plan.shown.reason.clone(), Vec::new()),
            SuggestionState::Ready | SuggestionState::NeedsValue => {}
        }
        if chosen.at.is_some_and(|at| at.iter().any(|c| !c.is_finite())) {
            self.issue(id, IssueCode::BadValue, "its place must be two finite numbers".into(), Vec::new());
        }
        let value = |text: &str| vec![Remedy { act: RemedyAct::Value, suggestion: id.into(), letters: None, datums: None, text: text.into() }];
        if chosen.value_mm.is_some_and(|v| !(v.is_finite() && v > 0.0)) {
            self.issue(id, IssueCode::BadValue, "its value must be a length above 0".into(), value("give a length above 0"));
        }
        match &plan.make {
            Make::Datum => self.datum(plan, chosen),
            Make::Size => {
                if chosen.value_mm.is_some() && plan.shown.fit.is_some() {
                    let reason = "the function has a fit, so the size takes no deviation too".to_owned();
                    self.issue(id, IssueCode::BadValue, reason, value("take the deviation away, or the function's fit"));
                }
            }
            Make::Frame { on_size, .. } => {
                if chosen.value_mm.is_none() {
                    let reason = "its tolerance is open: SolidCraft doesn't suggest a value".to_owned();
                    self.issue(id, IssueCode::NeedsValue, reason, value("give its tolerance in mm"));
                }
                if *on_size {
                    self.size(plan);
                }
                match &chosen.datums {
                    Some(given) => {
                        self.given_datums(id, given.iter().flat_map(|d| d.reference().letters().map(str::to_owned).collect::<Vec<_>>()).collect())
                    }
                    None => self.datums(plan),
                }
            }
            Make::Distance { .. } | Make::Nothing => {}
        }
    }

    fn datum(&mut self, plan: &Plan, chosen: &AcceptParam) {
        let id = plan.shown.id.as_str();
        let other = |judge: &Self| {
            let letters = judge.next()?;
            Some(Remedy {
                act: RemedyAct::Letters,
                suggestion: id.into(),
                text: format!("letter it {letters}"),
                letters: Some(letters),
                datums: None,
            })
        };
        let Some(letters) = chosen.letters.as_deref() else {
            let remedies = other(self).into_iter().collect();
            return self.issue(id, IssueCode::NeedsLetters, "give the datum's letters, as they were shown".into(), remedies);
        };
        if let Err(e) = check_letters(letters) {
            let remedies = other(self).into_iter().collect();
            return self.issue(id, IssueCode::BadValue, e.to_string(), remedies);
        }
        let there = self.s.doc.annotations.datum_lettered(self.worked.component, letters).map(|d| d.id);
        let twice = self.accept.iter().any(|a| a.id != plan.shown.id && a.letters.as_deref() == Some(letters));
        if there.is_none() && !twice {
            return;
        }
        let mut remedies: Vec<Remedy> = other(self).into_iter().collect();
        if there.is_some() {
            for frame in self.frames_with(plan.fact) {
                remedies.extend(self.bind(frame, plan.fact).into_iter().filter(|r| r.letters.as_deref() == Some(letters)));
            }
        }
        let reason = match there {
            Some(datum) => format!("{letters} is another datum on the model now (datum {datum}): say which one is meant"),
            None => format!("{letters} is given to two suggested datums"),
        };
        self.issue(id, IssueCode::LetterTaken, reason, remedies);
    }

    /// The picked frames that name the datum of function `fact`.
    fn frames_with(&self, fact: usize) -> Vec<&'_ Plan> {
        let names = |p: &&Plan| p.datums.iter().flatten().any(|i| *i == fact);
        self.worked.plans.iter().filter(|p| self.picked(&p.shown.id).is_some_and(|a| a.datums.is_none())).filter(names).collect()
    }

    fn size(&mut self, plan: &Plan) {
        let Some(fact) = self.worked.facts.get(plan.fact) else { return };
        let size = fact.id("size");
        let there = self.worked.plan(&size).is_some_and(|p| p.shown.on_model.is_some());
        if there || self.picked(&size).is_some() {
            return;
        }
        let restore =
            Remedy { act: RemedyAct::Restore, suggestion: size.clone(), letters: None, datums: None, text: "accept the diameter too".into() };
        let reason = "it is on the diameter, which isn't accepted and isn't on the model".to_owned();
        self.issue(&plan.shown.id, IssueCode::NeedsSize, reason, vec![restore]);
    }

    /// The datums a frame would name by itself: each has to be on the model or accepted with it.
    fn datums(&mut self, plan: &Plan) {
        for i in plan.datums.iter().flatten() {
            if self.letters.contains_key(i) {
                continue;
            }
            let Some(fact) = self.worked.facts.get(*i) else { continue };
            let id = fact.id("datum");
            if self.picked(&id).is_some() {
                // Without its letters: said there.
                continue;
            }
            let letters = self.worked.letters.get(i).cloned();
            let shown = letters.clone().unwrap_or_default();
            let restore =
                Remedy { act: RemedyAct::Restore, suggestion: id.clone(), letters, datums: None, text: format!("accept datum {shown} too") };
            let mut remedies = vec![restore];
            remedies.extend(self.bind(plan, *i));
            let reason =
                format!("it needs datum {shown}, which isn't accepted: its datums stay {} until you decide", compartments(&plan.shown.datums));
            self.issue(&plan.shown.id, IssueCode::NeedsDatum, reason, remedies);
        }
    }

    /// Datums of the model that can stand in for function `missing` in `plan`: each holds at least as
    /// much in its place, and fits what the frame asks for.
    fn bind(&self, plan: &Plan, missing: usize) -> Vec<Remedy> {
        let worked = self.worked;
        let Some(compartment) = plan.datums.iter().find(|d| d.contains(&missing)) else { return Vec::new() };
        // One of a common datum has no stand-in: the two make one axis.
        if compartment.len() > 1 {
            return Vec::new();
        }
        let named: Vec<&String> =
            plan.datums.iter().flatten().filter(|i| **i != missing).filter_map(|i| self.letters.get(i).or(worked.letters.get(i))).collect();
        let mut out = Vec::new();
        for (there, letters) in worked.model.iter().filter_map(|m| if let Item::Datum { letters, .. } = &m.item { Some((m, letters)) } else { None })
        {
            let own = worked.facts.get(plan.fact).is_some_and(|f| there.is_on(self.s, f));
            let twice = worked.model.iter().filter(|m| matches!(&m.item, Item::Datum { letters: l, .. } if l == letters)).count() > 1;
            if own || twice || named.contains(&letters) || !self.stands_in(there, &plan.datums, missing) {
                continue;
            }
            let mut all = self.letters.clone();
            for i in plan.datums.iter().flatten() {
                if let Some(l) = worked.letters.get(i) {
                    all.entry(*i).or_insert_with(|| l.clone());
                }
            }
            all.insert(missing, letters.clone());
            let Some(datums) = worked.datum_params(plan, &all) else { continue };
            out.push(Remedy {
                act: RemedyAct::Bind,
                suggestion: plan.shown.id.clone(),
                letters: Some(letters.clone()),
                datums: Some(datums),
                text: format!("name datum {letters} of the model in its place"),
            });
        }
        out
    }

    /// Whether datum `there` holds in the place of `missing` at least what that one holds.
    fn stands_in(&self, there: &OnModel, datums: &[Vec<usize>], missing: usize) -> bool {
        let Some(contact) = self.contact_of(there) else { return false };
        let Some(mut held) = nothing_held(&self.worked.facts) else { return false };
        for datum in datums {
            if datum.contains(&missing) {
                let mut with = held.clone();
                return held.add(&contact) >= add(&mut with, &self.worked.facts, datum);
            }
            add(&mut held, &self.worked.facts, datum);
        }
        false
    }

    /// What a datum of the model holds of a part, read off its face.
    fn contact_of(&self, there: &OnModel) -> Option<Held> {
        let Item::Datum { id, .. } = &there.item else { return None };
        let (plane, datum) = self.s.doc.annotations.datum(*id)?;
        if let ModelControls::Face { face, .. } = &datum.controls {
            return held(self.s.doc.contact_face(&self.s.model, face).ok()?.surface);
        }
        // On a size: the round face the size is measured on.
        let one = self.worked.facts.iter().find(|f| there.is_on(self.s, f));
        one.and_then(Fact::contact).or_else(|| {
            let now = plane_now(self.s, plane);
            let ModelControls::Dimension { constraint } = &datum.controls else { return None };
            let (sketch, c) = now.dimension(plane, constraint)?;
            let link = dimension_links(sketch, c).into_iter().next()?;
            let LinkSource::Edge { body, .. } = &link.source else { return None };
            let state = self.s.model.state();
            let b = state.body(body)?;
            let names = link.edge_name.as_deref()?.split('~').next()?.split('|');
            names
                .filter_map(|name| {
                    let face =
                        solidcraft_doc::model_ref::ModelFace { body: b.name.clone(), origin_feature: b.feature, name: name.into(), path: Vec::new() };
                    self.s.doc.contact_face(&self.s.model, &face).ok()
                })
                .find(|c| matches!(c.surface, ContactSurface::Round { .. }))
                .and_then(|c| held(c.surface))
        })
    }

    /// Datums the person named: each is on the model, or accepted in the same step.
    fn given_datums(&mut self, id: &str, letters: Vec<String>) {
        for name in letters {
            let there = self.s.doc.annotations.datum_lettered(self.worked.component, &name).is_some();
            if !there && !self.accept.iter().any(|a| a.letters.as_deref() == Some(name.as_str())) {
                let reason = format!("no datum is lettered {name}, on the model or among the accepted ones");
                self.issue(id, IssueCode::NeedsDatum, reason, Vec::new());
            }
        }
    }

    /// Says where the tolerances on a function, picked and on the model, take more than its budget.
    fn budgets(&mut self) {
        for (i, fact) in self.worked.facts.iter().enumerate() {
            let Some(budget) = fact.role.budget_mm else { continue };
            let mine = |p: &&Plan| p.fact == i && matches!(p.shown.state, SuggestionState::Ready | SuggestionState::NeedsValue);
            let mut parts: Vec<(String, f64)> = Vec::new();
            for plan in self.worked.plans.iter().filter(mine) {
                let Some(value) = self.picked(&plan.shown.id).and_then(|a| a.value_mm).filter(|v| v.is_finite() && *v > 0.0) else { continue };
                // A deviation counts both ways.
                let frame = matches!(plan.make, Make::Frame { .. });
                parts.push((plan.shown.id.clone(), if frame { value } else { value + value }));
            }
            for m in self.worked.model.iter().filter(|m| m.is_on(self.s, fact)) {
                match &m.item {
                    Item::Frame { id, value_mm, .. } => parts.push((format!("frame {id}"), *value_mm)),
                    Item::Dimension { constraint, .. } => {
                        parts.extend(width_mm(constraint.tolerance.as_ref()).map(|w| (format!("dimension {}", constraint.id), w)));
                    }
                    Item::Datum { .. } => {}
                }
            }
            let sum: f64 = parts.iter().map(|(_, v)| v).sum();
            // 0.1 and 0.2 take 0.3, not a hair more.
            if sum > budget + budget * SAME_LENGTH {
                let units = &self.s.doc.units;
                let list: Vec<String> = parts.iter().map(|(name, v)| format!("{name} {}", tolerance(*v, units))).collect();
                let reason = format!(
                    "the tolerances on it take {} together ({}), more than its budget of {}",
                    tolerance(sum, units),
                    list.join(", "),
                    tolerance(budget, units)
                );
                let last = parts.first().map_or_else(|| fact.key.clone(), |(name, _)| name.clone());
                self.issues.push(Issue { suggestion: last, code: IssueCode::OverBudget, blocks: false, reason, remedies: Vec::new() });
            }
        }
    }
}

/// An id as a reply says it, without quotes.
fn plain(id: &Value) -> String {
    id.as_str().map_or_else(|| id.to_string(), str::to_owned)
}

fn judged(s: &Session, worked: &Worked, accept: &[AcceptParam]) -> (Vec<Issue>, BTreeMap<usize, String>) {
    let mut judge = Judge { s, worked, accept, letters: BTreeMap::new(), issues: Vec::new() };
    judge.run();
    (judge.issues, judge.letters)
}

fn suggest(s: &mut Session, p: &Value) -> Result<Value> {
    let request: SuggestParams = crate::schema::read(SUGGEST, p)?;
    let s: &Session = s;
    let worked = work(s, &request, SUGGEST)?;
    let (issues, _) = judged(s, &worked, &request.accept);
    let Worked { component, facts, order, others, plans, letters, .. } = worked;
    let mut held = nothing_held(&facts);
    let mut steps = Vec::new();
    let largest = facts.iter().filter(|f| f.role.role == Role::Support).filter_map(Fact::area).fold(0.0, f64::max);
    for (datum, adds) in order.datums.iter().zip(&order.adds) {
        let Some(held) = held.as_mut() else { break };
        add(held, &facts, datum);
        let first = datum.first().and_then(|i| facts.get(*i));
        steps.push(OrderStep {
            roles: keys(&facts, datum),
            letters: datum.iter().filter_map(|i| letters.get(i).cloned()).collect(),
            suggestions: datum.iter().filter_map(|i| facts.get(*i)).map(|f| f.id("datum")).collect(),
            adds: *adds,
            holds: held.count(),
            free: free_result(&held.free(), &s.doc.units),
            reason: first.map(|f| step_reason(f, datum.len() > 1, *adds, held.count(), largest)).unwrap_or_default(),
        });
    }
    let free = free_result(&held.map(|h| h.free()).unwrap_or_default(), &s.doc.units);
    reply(SuggestResult {
        component,
        standard: standard_word(standard_of(s, component)).into(),
        ambiguities: ambiguities(&facts, &order, &others),
        alternatives: others.iter().take(MOST_ALTERNATIVES).map(|o| order_choice(&facts, o)).collect(),
        roles: facts.iter().map(shown_role).collect(),
        order: steps,
        holds: order.holds,
        free,
        suggestions: plans.into_iter().map(|p| p.shown).collect(),
        issues,
    })
}

fn shown_role(fact: &Fact) -> SuggestedRole {
    let found = fact.found.as_ref();
    SuggestedRole {
        key: fact.key.clone(),
        saved: fact.saved,
        function: fact.role.role.into(),
        status: if found.is_ok() { "ok" } else { "lost" }.into(),
        why: found.err().cloned(),
        shape: found.ok().map(Contact::word),
        faces: faces_result(&fact.role.faces),
        mates_with: fact.role.mates_with.as_ref().and_then(|m| faces_result(std::slice::from_ref(m)).pop()),
        compatible: found.map_or_else(|_| Vec::new(), |c| faces_result(&c.compatible)),
    }
}

fn accept(s: &mut Session, p: &Value) -> Result<Value> {
    let request: SuggestAcceptParams = crate::schema::read(ACCEPT, p)?;
    let dry_run = request.dry_run;
    let request = request.suggest();
    if request.accept.is_empty() && request.draft.is_empty() && request.clear.is_empty() {
        return Err(bad(ACCEPT, "pick at least one suggestion in `accept`"));
    }
    let worked = work(s, &request, ACCEPT)?;
    let (issues, letters) = judged(s, &worked, &request.accept);
    let refused = |issues: Vec<Issue>| {
        reply(SuggestAcceptResult { applied: false, dry_run, created: Vec::new(), planes: Vec::new(), roles: Vec::new(), issues })
    };
    if issues.iter().any(|i| i.blocks) {
        return refused(issues);
    }
    let before = s.doc.clone();
    let made = make(s, &worked, &request, &letters)?;
    if made.is_err() || dry_run {
        s.doc = before;
    }
    match made {
        Err(issue) => refused(issues.into_iter().chain([issue]).collect()),
        Ok(Applied { created, planes, roles }) => reply(SuggestAcceptResult { applied: !dry_run, dry_run, created, planes, roles, issues }),
    }
}

/// What accepting made.
struct Applied {
    created: Vec<Created>,
    planes: Vec<u64>,
    roles: Vec<u64>,
}

/// Makes the picked suggestions, or says which one stopped it. The caller takes back what a stop
/// leaves behind.
fn make(s: &mut Session, worked: &Worked, request: &SuggestParams, letters: &BTreeMap<usize, String>) -> Result<std::result::Result<Applied, Issue>> {
    let mut out = Applied { created: Vec::new(), planes: Vec::new(), roles: Vec::new() };
    let stopped = |id: &str, code: IssueCode, reason: String| Issue { suggestion: id.into(), code, blocks: true, reason, remedies: vec![omit(id)] };

    // Dimensions first, then the datums, then the frames that name them.
    let turn = |m: &Make| match m {
        Make::Size | Make::Distance { .. } => 0,
        Make::Datum => 1,
        Make::Frame { .. } | Make::Nothing => 2,
    };
    let mut picked: Vec<(&Plan, &AcceptParam)> = request.accept.iter().filter_map(|a| Some((worked.plan(&a.id)?, a))).collect();
    picked.sort_by_key(|(plan, _)| turn(&plan.make));

    let mut views: BTreeMap<String, u64> = BTreeMap::new();
    let mut sizes: BTreeMap<usize, (u64, String)> = BTreeMap::new();
    for plan in worked.plans.iter().filter(|p| matches!(p.make, Make::Size)) {
        if let Some((plane, id)) = plan.shown.on_model.as_ref().and_then(|m| Some((m.plane?, m.id.as_str()?))) {
            sizes.insert(plan.fact, (plane, id.to_owned()));
        }
    }
    let mut provenance: Vec<(usize, Made)> = Vec::new();
    for (plan, chosen) in picked {
        let id = plan.shown.id.as_str();
        let size = sizes.get(&plan.fact).cloned();
        // What is on a size goes on its plane.
        let on_size = match (&plan.make, &size) {
            (Make::Frame { on_size: true, .. } | Make::Datum, Some((plane, constraint))) => Some((*plane, constraint.as_str())),
            _ => None,
        };
        let plane = match (&plan.shown.plane, on_size) {
            (_, Some((plane, _))) => plane,
            (Some(SuggestionPlane::Plane(plane)), None) => *plane,
            (Some(SuggestionPlane::View(view)), None) => match views.get(view) {
                Some(plane) => *plane,
                None => {
                    let made = match annotation::plane_add(s, &json!({"component": worked.component, "on": {"view": view}})) {
                        Ok(made) => made,
                        Err(e) => return Ok(Err(stopped(id, IssueCode::Refused, e.to_string()))),
                    };
                    let plane = made.get("plane").and_then(Value::as_u64).ok_or_else(|| bad(ACCEPT, "the plane was not made"))?;
                    views.insert(view.clone(), plane);
                    out.planes.push(plane);
                    plane
                }
            },
            (None, None) => return Ok(Err(stopped(id, IssueCode::NotAvailable, plan.shown.reason.clone()))),
        };
        let at = chosen.at.or(plan.shown.at).unwrap_or_default();
        let Some(params) = worked.params(plan, chosen, &json!(plane), at, letters, on_size.map(|(_, c)| c)) else {
            return Ok(Err(stopped(id, IssueCode::NeedsDatum, "one of its datums has no letters".into())));
        };
        let dimensions = |s: &Session| -> BTreeSet<String> {
            s.doc
                .annotations
                .plane(plane)
                .into_iter()
                .flat_map(|p| &p.sketch.constraints)
                .filter(|c| c.kind.is_dimension())
                .map(|c| c.id.clone())
                .collect()
        };
        let had = dimensions(s);
        let done = match plan.make {
            Make::Datum => annotation::datum_add(s, &params),
            Make::Frame { .. } => annotation::frame_add(s, &params),
            Make::Size | Make::Distance { .. } => super::sketch::dimension(s, &params),
            Make::Nothing => return Ok(Err(stopped(id, IssueCode::NotAvailable, plan.shown.reason.clone()))),
        };
        let done = match done {
            Ok(done) => done,
            Err(e) => return Ok(Err(stopped(id, IssueCode::Refused, e.to_string()))),
        };
        let source = chosen.value_mm.map(|_| chosen.source.into());
        let (kind, made, on, source) = match plan.make {
            Make::Size | Make::Distance { .. } => {
                let Some(constraint) = dimensions(s).difference(&had).next().cloned() else {
                    return Ok(Err(stopped(id, IssueCode::Refused, "the dimension was not made".into())));
                };
                if matches!(plan.make, Make::Size) {
                    sizes.insert(plan.fact, (plane, constraint.clone()));
                }
                let fit = worked.facts.get(plan.fact).and_then(|f| f.role.fit.as_ref()).filter(|_| matches!(plan.make, Make::Size)).map(|f| f.source);
                ("dimension", Value::from(constraint.clone()), MadeOn::Dimension { plane, constraint }, source.or(fit))
            }
            _ => {
                let made = done.get("id").and_then(Value::as_u64).ok_or_else(|| bad(ACCEPT, "the annotation was not made"))?;
                let datum = matches!(plan.make, Make::Datum);
                (if datum { "datum" } else { "frame" }, Value::from(made), if datum { MadeOn::Datum(made) } else { MadeOn::Frame(made) }, source)
            }
        };
        let name = id.split(':').next().unwrap_or_default().to_owned();
        provenance.push((plan.fact, Made { suggestion: name, on, source }));
        out.created.push(Created { suggestion: id.into(), kind: kind.into(), id: made, plane });
    }
    if let Some(issue) = misfit(s, worked.component, &out.created) {
        return Ok(Err(issue));
    }

    // The functions, with where their annotations came from.
    let mut roles = s.doc.face_roles.clone();
    roles.retain(|r| !request.clear.contains(&r.id));
    for (i, fact) in worked.facts.iter().enumerate() {
        let mut role = fact.role.clone();
        role.made.extend(provenance.iter().filter(|(of, _)| *of == i).map(|(_, made)| made.clone()));
        if !fact.saved {
            role.id = s.doc_mut().allocate_id()?;
        }
        if roles.contains(&role) {
            continue;
        }
        out.roles.push(role.id);
        keep(&mut roles, role);
    }
    face_roles::validate(&roles).map_err(|e| bad(ACCEPT, e.to_string()))?;
    if s.doc.face_roles != roles {
        s.doc_mut().face_roles = roles;
    }
    Ok(Ok(out))
}

/// The first new frame that `annotation.check` would object to: what it asks for doesn't fit its
/// feature or its datums.
fn misfit(s: &Session, component: u64, created: &[Created]) -> Option<Issue> {
    let known: Vec<Datum> = rules::datums_of(s, component);
    let standard = standard_of(s, component);
    for made in created.iter().filter(|c| c.kind == "frame") {
        let Some((plane, frame)) = made.id.as_u64().and_then(|id| s.doc.annotations.frame(id)) else { continue };
        let on = rules::element(s, plane, &plane_now(s, plane), &frame.controls);
        let datums = rules::named(&known, &frame.datums);
        let asked = Asked { characteristic: frame.characteristic, zone: frame.zone.shape, on: &on, datums: &datums, named: true };
        if let Some((_, why)) = judge(RULES, standard, &asked).mismatches.into_iter().next() {
            let id = made.suggestion.as_str();
            return Some(Issue { suggestion: id.into(), code: IssueCode::DoesNotFit, blocks: true, reason: why, remedies: vec![omit(id)] });
        }
    }
    None
}

#[cfg(test)]
#[path = "annotation_suggest_tests.rs"]
mod tests;
