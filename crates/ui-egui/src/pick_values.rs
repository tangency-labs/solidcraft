//! Picks with a size of their own: a window's main row is every pick's size, and a folded section
//! below it holds a card per picked edge or face. A card follows the main row, whose size shows
//! grey in it, until a size is typed there; emptied, it follows again. A size can also vary from
//! one end of an edge to the other: the card's switch adds the size at the end.
//!
//! What a card holds is kept on its pick (the body and the point it was picked at, which is also
//! where the command finds it), so it stays with the pick whatever is added, taken away or put in
//! another order. First used by Surface Extend's Distance per Edge.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use solidcraft_engine::doc::Expr;
use solidcraft_engine::{Sel, Session};
use solidcraft_theme::Tokens;
use solidcraft_ui_intent::form::{CardDelete, Quantity};

use crate::SolveApp;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::dialogs::{Dialog, Kind};
use crate::dialogs_surface::{Surf, Vec3};
use crate::selection::point_value;
use crate::tool_form::{Accessory, Field};

/// The section's height before it scrolls, in rows: a folded card takes a little more than one.
const SHOWN: usize = 10;

/// What a pick's card holds.
#[derive(Clone, Debug, PartialEq)]
pub struct PickValue {
    pub body: String,
    pub point: Vec3,
    /// The pick's own size (where it varies, the size at the first end); empty: the main row's.
    pub value: String,
    /// The two ends the size varies between; `None`: one size all along.
    pub ends: Option<[Vec3; 2]>,
    /// The size at the second end; empty: the main row's. Kept, unsent, while the switch is off.
    pub end: String,
}

impl PickValue {
    /// A card with nothing set, for the pick `x`; `None` for a pick that is no edge or face.
    fn on(x: &Sel) -> Option<Self> {
        let (Sel::Edge { body, point, .. } | Sel::Face { body, point, .. }) = x else { return None };
        Some(Self { body: body.clone(), point: *point, value: String::new(), ends: None, end: String::new() })
    }

    fn holds(&self, x: &Sel) -> bool {
        matches!(x, Sel::Edge { body, point, .. } | Sel::Face { body, point, .. } if *body == self.body && *point == self.point)
    }

    /// Whether the pick has the main row's size.
    pub(crate) fn follows(&self) -> bool {
        self.ends.is_none() && self.value.trim().is_empty()
    }

    /// Whether the main row's size is the pick's, or that of one of its ends.
    fn uses_main(&self) -> bool {
        self.value.trim().is_empty() || (self.ends.is_some() && self.end.trim().is_empty())
    }

    /// The size as a command takes it, `main` being the main row's.
    fn sent(&self, main: &str) -> Value {
        let or_main = |own: &str| if own.trim().is_empty() { main.to_string() } else { own.to_string() };
        match self.ends {
            None => json!(or_main(&self.value)),
            Some([start, end]) => json!({"sizes": [
                {"at": point_value(start), "size": or_main(&self.value)},
                {"at": point_value(end), "size": or_main(&self.end)},
            ]}),
        }
    }
}

/// The sizes a feature was opened with, where its picks don't all have one: what the window sends
/// back while neither the picks nor their sizes are changed.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedValues {
    /// The size the feature saves as its own, its first pick's: sent alone, it keeps every pick's
    /// size as it is saved (`timeline.redefine`).
    pub first: String,
    pub main: String,
    pub own: Vec<PickValue>,
    pub picks: Vec<Sel>,
}

/// One size for each of `picks`, in their order.
fn each(main: &str, own: &[PickValue], picks: &[Sel]) -> Vec<Value> {
    picks.iter().map(|x| own.iter().find(|o| o.holds(x)).map_or_else(|| json!(main), |o| o.sent(main))).collect()
}

/// The size parameter: one size while every pick follows the main row, else a list with one per
/// pick. A feature opened with a list is always sent one (all its cards emptied, too), or its
/// saved sizes would come back; opened and left alone, it is sent the size that keeps them.
pub(crate) fn sent(main: &str, own: &[PickValue], saved: Option<&SavedValues>, picks: &[Sel]) -> Value {
    let list = each(main, own, picks);
    match saved {
        Some(s) if s.picks == picks && each(&s.main, &s.own, &s.picks) == list => json!(s.first),
        Some(_) => Value::Array(list),
        None if picks.iter().any(|x| own.iter().any(|o| o.holds(x) && !o.follows())) => Value::Array(list),
        None => json!(main),
    }
}

/// A saved pick's size: the size, and for one that varies its two ends and the size at the second.
pub(crate) struct SavedSize {
    pub size: String,
    pub varies: Option<([Vec3; 2], String)>,
}

/// The main row, the cards and what to send back, from a feature's saved sizes, one beside each of
/// its picks (`None`: a pick that is gone). The main row shows the size most picks have, the
/// earlier of two as common, so a card that had its own when the feature was made has it again.
pub(crate) fn restored(picks: &[Option<Sel>], sizes: &[SavedSize]) -> Option<(String, Vec<PickValue>, SavedValues)> {
    let first = sizes.first()?.size.clone();
    let constant = || sizes.iter().filter(|s| s.varies.is_none()).map(|s| &s.size);
    let main = constant()
        .map(|size| (constant().filter(|other| *other == size).count(), size))
        .fold(None::<(usize, &String)>, |best, next| if best.is_none_or(|b| next.0 > b.0) { Some(next) } else { best })
        .map_or_else(|| first.clone(), |(_, size)| size.clone());
    let own: Vec<PickValue> = picks
        .iter()
        .zip(sizes)
        .filter_map(|(x, saved)| {
            let mut card = PickValue::on(x.as_ref()?)?;
            // Where it varies both ends are written out: neither moves with the main row.
            if saved.varies.is_some() || saved.size != main {
                card.value.clone_from(&saved.size);
            }
            if let Some((ends, end)) = &saved.varies {
                card.ends = Some(*ends);
                card.end.clone_from(end);
            }
            (!card.follows()).then_some(card)
        })
        .collect();
    let saved = SavedValues { first, main: main.clone(), own: own.clone(), picks: picks.iter().flatten().cloned().collect() };
    Some((main, own, saved))
}

/// Surface Extend's saved distances, one per picked edge; empty where one distance is every
/// edge's. `shown` places a saved point in the view.
pub(crate) fn saved_extend(
    edges: usize,
    distance: &Expr,
    others: &[Expr],
    varying: &[solidcraft_engine::doc::VaryingDistance],
    shown: impl Fn(Vec3) -> Vec3,
) -> Vec<SavedSize> {
    if others.is_empty() && varying.is_empty() {
        return Vec::new();
    }
    (0..edges)
        .map(|i| {
            let size = i.checked_sub(1).and_then(|k| others.get(k)).unwrap_or(distance).to_string();
            let varies = varying.iter().find(|v| v.edge == i).and_then(|v| {
                let then = v.places.then.first()?;
                Some(([shown(v.places.at.0), shown(then.at.0)], then.size.to_string()))
            });
            SavedSize { size, varies }
        })
        .collect()
}

/// The lengths `own` and `saved` hold, for a design in other units: an empty one stays empty.
pub(crate) fn lengths<'a>(own: &'a mut [PickValue], saved: &'a mut Option<Box<SavedValues>>) -> Vec<&'a mut String> {
    let cards = |own: &'a mut [PickValue]| own.iter_mut().flat_map(|o| [&mut o.value, &mut o.end]);
    let mut all: Vec<&mut String> = cards(own).collect();
    if let Some(saved) = saved {
        let SavedValues { first, main, own, .. } = &mut **saved;
        all.extend([first, main]);
        all.extend(cards(own));
    }
    all.retain(|text| !text.trim().is_empty());
    all
}

/// The ends of each edge of a flat sheet of one face whose edges are all straight, by the record's
/// edge index; `None` for any other body.
type Ends = Option<Arc<Vec<[Vec3; 2]>>>;

/// [`Ends`] by body, read from the exact curves once for each revision of the design: the cards ask
/// for them on every frame, for every pick.
#[derive(Clone, Debug, Default)]
pub(crate) struct SheetLines(Arc<Mutex<Option<ReadLines>>>);

#[derive(Debug)]
struct ReadLines {
    uid: u64,
    revision: u64,
    bodies: BTreeMap<String, Ends>,
}

impl SheetLines {
    /// The two ends of the edge `x`, where its distance can vary along it.
    fn ends(&self, s: &Session, x: &Sel) -> Option<[Vec3; 2]> {
        let Sel::Edge { body, index, .. } = x else { return None };
        let Ok(mut held) = self.0.lock() else { return straight_edges(s, body)?.get(*index).copied() };
        if held.as_ref().is_none_or(|read| (read.uid, read.revision) != (s.uid, s.revision)) {
            *held = None;
        }
        let read = held.get_or_insert_with(|| ReadLines { uid: s.uid, revision: s.revision, bodies: BTreeMap::new() });
        let lines = read.bodies.entry(body.clone()).or_insert_with(|| straight_edges(s, body));
        lines.as_ref()?.get(*index).copied()
    }
}

fn straight_edges(s: &Session, body: &str) -> Ends {
    let st = crate::open_meshing::session_world(s);
    let b = st.body(body).filter(|b| b.is_surface())?;
    if b.body.face_count() != 1 || b.body.planar_face(0).is_none() {
        return None;
    }
    let lines: Option<Vec<[Vec3; 2]>> = (0..b.body.edge_count()).map(|i| b.body.edge_line(i).map(|line| [line.start, line.end])).collect();
    lines.map(Arc::new)
}

/// The words of a section of cards.
pub(crate) struct Words<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub value: &'a str,
    pub value_tip: &'a str,
    /// What a card stands for, as the list of picks names it (`edge`), and as its handles do (`Edge`).
    pub noun: [&'a str; 2],
    pub icon: &'a str,
}

/// What the cards are drawn from, beside the window's own values, and what the pointer did on them.
pub(crate) struct Cards<'a> {
    s: &'a Session,
    lines: &'a SheetLines,
    /// Whether the edges beside the picked ones are lengthened too (Extend).
    neighbours: bool,
    /// Open the section as it is drawn: the feature being opened has sizes of its own in it.
    pub reveal: bool,
    pub pointed: Pointed,
}

impl<'a> Cards<'a> {
    pub(crate) fn new(s: &'a Session, lines: &'a SheetLines, neighbours: bool) -> Self {
        Self { s, lines, neighbours, reveal: false, pointed: Pointed::default() }
    }
}

/// What the pointer did on the cards drawn, for [`apply`].
#[derive(Default)]
pub(crate) struct Pointed {
    hovered: Option<Sel>,
    removed: Option<Sel>,
}

struct Draft<'a> {
    pick: &'a Sel,
    card: PickValue,
    /// The ends the switch would give it, or has given it; `None`: no switch.
    could: Option<[Vec3; 2]>,
    varies: bool,
    key: String,
    label: String,
    /// The handles of the card, its size, its switch, the size at the end, and its remove action.
    targets: [String; 5],
    hovered: bool,
    removed: bool,
}

impl Draft<'_> {
    fn field<'a>(&'a mut self, words: &Words<'a>, main: &'a str) -> Field<'a> {
        let [card, value, varies, end, remove] = &self.targets;
        let customized = !self.card.follows();
        // The size stays where it is as the switch turns: it becomes the one at the start.
        let label = if self.varies { "ui.size_at_start" } else { words.value };
        let mut children =
            vec![Field::expr("value", label, &mut self.card.value, main).with_quantity(Quantity::Length).with_help(words.value_tip).target(value)];
        let on = self.varies;
        if self.could.is_some() {
            children
                .push(Field::toggle("varies", "ui.varies_along_edge", &mut self.varies).with_help(tr!("ui.varies_along_edge_tip")).target(varies));
        }
        if on {
            children.push(
                Field::expr("end", "ui.size_at_end", &mut self.card.end, main).with_quantity(Quantity::Length).with_help(words.value_tip).target(end),
            );
        }
        Field::reference(&self.key, &self.label, children)
            .with_reference_icon(words.icon)
            .with_reference_attention(customized)
            .with_card_hover(&mut self.hovered)
            .with_card_delete(CardDelete { tooltip: solidcraft_ui_text::tr_label("Remove"), target: remove, clicked: &mut self.removed })
            .target(card)
    }
}

/// The section, for `picks`: shown with two picks or more, with one whose size can vary (`varies`:
/// the window's other values allow it), or with one that has a size of its own. True when Enter was
/// pressed in a size.
pub(crate) fn rows(
    host: &mut impl ToolBody,
    on: &mut Cards<'_>,
    words: &Words<'_>,
    main: &str,
    own: &mut Vec<PickValue>,
    picks: &[Sel],
    varies: bool,
) -> bool {
    let could = |x: &Sel| if varies && on.neighbours { on.lines.ends(on.s, x) } else { None };
    // What is on no pick any more goes, so that a card never stands for a pick that is not there.
    own.retain(|o| picks.iter().any(|x| o.holds(x)));
    let [noun, handle] = words.noun;
    let mut drafts: Vec<Draft> = picks
        .iter()
        .enumerate()
        .filter_map(|(i, pick)| {
            let (Sel::Edge { body, index, .. } | Sel::Face { body, index, .. }) = pick else { return None };
            let card = own.iter().find(|o| o.holds(pick)).cloned().or_else(|| PickValue::on(pick))?;
            let n = i + 1;
            Some(Draft {
                pick,
                could: card.ends.or_else(|| could(pick)),
                varies: card.ends.is_some(),
                card,
                key: format!("{}:{pick:?}", words.id),
                label: format!("{body} · {noun} {index}"),
                targets: [
                    format!("dialog:{}:{n}", words.id),
                    format!("dialog:{handle} {n} size"),
                    format!("dialog:{handle} {n} varies"),
                    format!("dialog:{handle} {n} end"),
                    format!("dialog:{handle} {n} remove"),
                ],
                hovered: false,
                removed: false,
            })
        })
        .collect();
    if drafts.len() < 2 && drafts.iter().all(|d| d.could.is_none() && d.card.follows()) {
        return false;
    }
    let cards = drafts.iter_mut().map(|d| d.field(words, main)).collect();
    let list = format!("{}_list", words.id);
    let scroll = Field::accessory(&list, Accessory::Scroll { visible_rows: SHOWN, children: cards });
    let enter = render(host, [Field::section(words.id, words.title, false, vec![scroll]).reveal(std::mem::take(&mut on.reveal))]);
    let mut pointed = Pointed::default();
    own.clear();
    for mut d in drafts {
        d.card.ends = d.could.filter(|_| d.varies);
        if d.hovered {
            pointed.hovered = Some(d.pick.clone());
        }
        if d.removed {
            pointed.removed = Some(d.pick.clone());
        }
        if !(d.card.follows() && d.card.end.trim().is_empty()) && !own.iter().any(|o| o.holds(d.pick)) {
            own.push(d.card);
        }
    }
    on.pointed = pointed;
    enter
}

/// Do what the pointer did on the cards of the first input's picks: the one under it lights its
/// pick in the view, and a card's remove action takes its pick out of the input.
pub(crate) fn apply(d: &mut Dialog, s: &Session, host: &mut impl ToolBody, pointed: Pointed) {
    if pointed.hovered.is_some() || d.card_hover {
        let hover = pointed.hovered.map(|x| (0, x));
        if d.list_hover != hover {
            host.request_repaint();
        }
        d.card_hover = hover.is_some();
        d.list_hover = hover;
    }
    if let Some(x) = pointed.removed {
        d.remove_listed(s, 0, 0, &x);
        d.card_hover = false;
        d.list_hover = None;
        host.request_repaint();
    }
}

/// The cards of a window that shows them now, with its main row.
fn shown(kind: &Kind) -> &[PickValue] {
    match kind {
        Kind::Surface(Surf::Extend { own, to_object: false, each_other: false, bounds: false, .. }) => own,
        _ => &[],
    }
}

/// Whether the main row's size is that of any of `picks`, or of one end of one; it is while nothing
/// is picked.
pub(crate) fn uses_main(own: &[PickValue], picks: &[Sel]) -> bool {
    picks.is_empty() || picks.iter().any(|x| own.iter().find(|o| o.holds(x)).is_none_or(PickValue::uses_main))
}

/// [`uses_main`] of a window that may have cards; without them its main row always is.
pub(crate) fn main_moves(kind: &Kind, picks: &[Sel]) -> bool {
    uses_main(shown(kind), picks)
}

/// The first of `picks` that the main row moves, for the arrow that drags it; `None` where none has
/// a size of its own.
pub(crate) fn main_pick<'a>(kind: &Kind, picks: &'a [Sel]) -> Option<&'a Sel> {
    let own = shown(kind);
    if own.is_empty() {
        return None;
    }
    picks.iter().find(|x| own.iter().find(|o| o.holds(x)).is_none_or(PickValue::uses_main))
}

/// Start and End beside the ends of each edge whose size varies, in the look of a Boundary
/// Surface's curve tags: which end is which can be told only on the model.
pub(crate) fn draw_tags(app: &SolveApp, painter: &egui::Painter, proj: &crate::viewport::Proj) {
    let Some(d) = app.dialog.as_ref() else { return };
    let picks = crate::selection::items(&d.inputs, 0);
    let t = Tokens::get();
    let font = egui::FontId::proportional(t.font_small);
    for (n, x) in picks.iter().enumerate() {
        let Some([start, end]) = shown(&d.kind).iter().find(|o| o.holds(x)).and_then(|o| o.ends) else { continue };
        // A little in from the end, so that two edges that meet there each keep a tag of their own.
        let inward = (end - start) * 0.1;
        for (word, handle, at) in [(tr!("ui.size_at_start"), "start", start + inward), (tr!("ui.size_at_end"), "end", end - inward)] {
            let Some(at) = proj.to_screen(at) else { continue };
            let galley = painter.layout_no_wrap(word.to_string(), font.clone(), t.accent);
            let rect = egui::Rect::from_center_size(at, galley.size() + egui::vec2(t.space_8, t.space_4));
            painter.rect_filled(rect, t.radius_sm, t.glyph_bg);
            painter.rect_stroke(rect, t.radius_sm, egui::Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
            painter.galley(rect.center() - galley.size() / 2.0, galley, t.accent);
            crate::scenario::publish_rect(&format!("viewport:edge_{}:{handle}", n + 1), rect);
        }
    }
}
