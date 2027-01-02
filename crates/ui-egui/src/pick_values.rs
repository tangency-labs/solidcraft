//! Picks with a size of their own: a window's main row is every pick's size, and a folded section
//! holds a card per picked face. A card follows the main row, whose size shows grey in it, until a
//! size is typed there; emptied, it follows again.
//!
//! What a card holds is kept on its pick (the body and the point it was picked at, which is also
//! where the command finds it), so it stays with the pick whatever is added, taken away or put in
//! another order. Used by Surface Offset's Distance per Face (#34044).

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::doc::Expr;
use solidcraft_engine::{Sel, Session};
use solidcraft_ui_intent::form::{CardDelete, Quantity};

use crate::dialogs::tool_body::{ToolBody, render};
use crate::dialogs::{Dialog, Kind};
use crate::dialogs_surface::Surf;
use crate::selection::items;
use crate::tool_form::{Accessory, Field};

/// The section's height before it scrolls, in rows: a folded card takes a little more than one.
const SHOWN: usize = 10;

/// What a pick's card holds: a size of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct PickValue {
    pub body: String,
    pub point: Vec3,
    pub value: String,
}

impl PickValue {
    /// The card of the pick `x`, holding `value`; `None` for a pick that is no face.
    fn on(x: &Sel, value: String) -> Option<Self> {
        let Sel::Face { body, point, .. } = x else { return None };
        Some(Self { body: body.clone(), point: *point, value })
    }

    fn holds(&self, x: &Sel) -> bool {
        matches!(x, Sel::Face { body, point, .. } if *body == self.body && *point == self.point)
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

/// The pick's own size, where it has one.
fn own_size<'a>(own: &'a [PickValue], x: &Sel) -> Option<&'a str> {
    own.iter().find(|o| o.holds(x)).map(|o| o.value.as_str()).filter(|value| !value.trim().is_empty())
}

/// One size for each of `picks`, in their order.
fn each<'a>(main: &'a str, own: &'a [PickValue], picks: &[Sel]) -> Vec<&'a str> {
    picks.iter().map(|x| own_size(own, x).unwrap_or(main)).collect()
}

/// The size parameter: one size while every pick follows the main row, else a list with one per
/// pick. A feature opened with a list is always sent one (all its cards emptied, too), or its
/// saved sizes would come back; opened and left alone, it is sent the size that keeps them.
pub(crate) fn sent(main: &str, own: &[PickValue], saved: Option<&SavedValues>, picks: &[Sel]) -> Value {
    let list = each(main, own, picks);
    match saved {
        Some(s) if s.picks == picks && each(&s.main, &s.own, &s.picks) == list => json!(s.first),
        None if picks.iter().all(|x| own_size(own, x).is_none()) => json!(main),
        _ => json!(list),
    }
}

/// The main row, the cards and what to send back, from a feature's saved sizes: its own `first` and
/// `sizes`, one beside each of its picks (`None`: a pick that is gone). The main row shows the size
/// most picks have, the earlier of two as common, so a card that had its own when the feature was
/// made has it again. `None` where one size is every pick's.
pub(crate) fn restored(picks: &[Option<Sel>], first: &Expr, sizes: &[Expr]) -> Option<(String, Vec<PickValue>, SavedValues)> {
    let (main, _) = sizes
        .iter()
        .map(|size| (size, sizes.iter().filter(|other| *other == size).count()))
        .fold(None::<(&Expr, usize)>, |best, next| if best.is_none_or(|best| next.1 > best.1) { Some(next) } else { best })?;
    let own: Vec<PickValue> =
        picks.iter().zip(sizes).filter(|(_, size)| *size != main).filter_map(|(x, size)| PickValue::on(x.as_ref()?, size.to_string())).collect();
    let picks = picks.iter().flatten().cloned().collect();
    let saved = SavedValues { first: first.to_string(), main: main.to_string(), own: own.clone(), picks };
    Some((main.to_string(), own, saved))
}

/// The lengths `own` and `saved` hold, for a design in other units: an empty one stays empty.
pub(crate) fn lengths<'a>(own: &'a mut [PickValue], saved: &'a mut Option<Box<SavedValues>>) -> Vec<&'a mut String> {
    let mut all: Vec<&mut String> = own.iter_mut().map(|o| &mut o.value).collect();
    if let Some(saved) = saved {
        let SavedValues { first, main, own, .. } = &mut **saved;
        all.extend([first, main]);
        all.extend(own.iter_mut().map(|o| &mut o.value));
    }
    all.retain(|text| !text.trim().is_empty());
    all
}

/// What the pointer did on the cards drawn, for [`apply`].
#[derive(Default)]
pub(crate) struct Pointed {
    hovered: Option<Sel>,
    removed: Option<Sel>,
}

struct Draft<'a> {
    pick: &'a Sel,
    value: String,
    key: String,
    label: String,
    /// The handles of the card, its size and its remove action.
    targets: [String; 3],
    hovered: bool,
    removed: bool,
}

impl Draft<'_> {
    fn field<'a>(&'a mut self, main: &'a str) -> Field<'a> {
        let [card, value, remove] = &self.targets;
        let customized = !self.value.trim().is_empty();
        let size = Field::expr("value", "ui.face_distance", &mut self.value, main)
            .with_quantity(Quantity::Length)
            .with_help(tr!("ui.face_distance_tip"))
            .target(value);
        Field::reference(&self.key, &self.label, vec![size])
            .with_reference_icon("surface_offset")
            .with_reference_attention(customized)
            .with_card_hover(&mut self.hovered)
            .with_card_delete(CardDelete { tooltip: solidcraft_ui_text::tr_label("Remove"), target: remove, clicked: &mut self.removed })
            .target(card)
    }
}

/// Surface Offset's Distance per Face, under every other row of its window so that none in use
/// moves: shown with two faces or more, or with one that has a distance of its own. True when Enter
/// was pressed in a distance.
pub(crate) fn rows(host: &mut impl ToolBody, k: &mut Surf, picks: &[Sel], pointed: &mut Pointed) -> bool {
    let Surf::Offset { distance, own, show_own, .. } = k else { return false };
    // What is on no pick any more goes, so that a card never stands for a pick that is not there.
    own.retain(|o| picks.iter().any(|x| o.holds(x)));
    let mut drafts: Vec<Draft> = picks
        .iter()
        .enumerate()
        .filter_map(|(i, pick)| {
            let Sel::Face { body, index, .. } = pick else { return None };
            let n = i + 1;
            Some(Draft {
                pick,
                value: own.iter().find(|o| o.holds(pick)).map(|o| o.value.clone()).unwrap_or_default(),
                key: format!("offset_faces:{pick:?}"),
                label: format!("{body} · face {index}"),
                targets: [format!("dialog:offset_faces:{n}"), format!("dialog:Face {n} size"), format!("dialog:Face {n} remove")],
                hovered: false,
                removed: false,
            })
        })
        .collect();
    if drafts.len() < 2 && own.is_empty() {
        return false;
    }
    let main: &str = distance;
    let cards = drafts.iter_mut().map(|d| d.field(main)).collect();
    let scroll = Field::accessory("offset_faces_list", Accessory::Scroll { visible_rows: SHOWN, children: cards });
    let section = Field::section("offset_faces", "ui.distance_per_face", false, vec![scroll]).reveal(std::mem::take(show_own));
    let enter = render(host, [section]);
    own.clear();
    for d in drafts {
        if d.hovered {
            pointed.hovered = Some(d.pick.clone());
        }
        if d.removed {
            pointed.removed = Some(d.pick.clone());
        }
        if !d.value.trim().is_empty() && !own.iter().any(|o| o.holds(d.pick)) {
            own.extend(PickValue::on(d.pick, d.value));
        }
    }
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

/// The cards of a window that has them.
fn shown(kind: &Kind) -> &[PickValue] {
    match kind {
        Kind::Surface(Surf::Offset { own, .. }) => own,
        _ => &[],
    }
}

/// Whether the main row's size is that of any of `picks`; it is while nothing is picked.
pub(crate) fn uses_main(own: &[PickValue], picks: &[Sel]) -> bool {
    picks.is_empty() || picks.iter().any(|x| own_size(own, x).is_none())
}

/// [`uses_main`] of a window that may have cards; without them its main row always is.
pub(crate) fn main_moves(d: &Dialog) -> bool {
    uses_main(shown(&d.kind), items(&d.inputs, 0))
}

/// The first of `picks` that the main row moves, for the arrow that drags it; `None` where none has
/// a size of its own.
pub(crate) fn main_pick<'a>(kind: &Kind, picks: &'a [Sel]) -> Option<&'a Sel> {
    let own = shown(kind);
    if own.is_empty() { None } else { picks.iter().find(|x| own_size(own, x).is_none()) }
}
