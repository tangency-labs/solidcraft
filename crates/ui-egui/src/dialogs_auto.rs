//! Plane, Axis and Point (`construct.plane`, `construct.axis`, `construct.point`) have no
//! dialog of their own. With references picked, the window is the dialog of the first method of
//! the tool's family (`construct_methods`, in the engine's order) that takes every pick in its
//! inputs and builds from them, with that method's rows, preview and canvas handles. A pick goes
//! to the tool, which chooses the method again. A method added to a family is chosen as well,
//! with its own dialog, and nothing here changes.
//!
//! The window's Type row names that method and changes it there, rather than cancelling the
//! window and running another command (#17274). A method asked for that way holds the window:
//! later picks fill its rows instead of choosing again, until Type asks for another method, or
//! for Automatic, which hands the choice back to the picks.

use super::{
    AXES, Accept, CURVES, Dialog, EDGES, FACES, Kind, PLANES, SelInput, apply_commands, axis_input_takes, finished_sketch_pick, fits,
    one_line_angle_plane, planar_face, selection,
};
use crate::SolveApp;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::tool_form::Field;
use crate::viewport::Hit;
use serde_json::Value;
use solidcraft_engine::cmd::CommandSpec;
use solidcraft_engine::{Sel, Session};

/// Whatever a method builds from.
pub(super) const PICKS: Accept = PLANES | FACES | EDGES | AXES | CURVES | selection::VERTICES | selection::POINTS | selection::CONSTRUCTION_POINTS;
/// The most references a method takes.
const MAX: usize = 3;
const REFERENCES: &str = "ui.construct_auto.refs";

/// The tool a dialog stands in for, and what was picked for it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Auto {
    tool: &'static str,
    /// Every reference picked, in pick order.
    picks: Vec<Sel>,
    /// What the dialog's inputs held when it was made: a change there (a pick taken out in its
    /// row, a box selection) is a change of picks.
    placed: Vec<Sel>,
    /// Picked since the method was chosen.
    dirty: bool,
    /// The method asked for in the window's Type row (#17274), which stands until another is
    /// asked for: more picks choose again within that method, never away from it.
    asked: Option<&'static str>,
    /// An Edit Feature form's saved references, each with the pick that shows it (#30164): a
    /// pick keeps its reference in whichever method's row takes it, so a component origin or a
    /// named vertex stays what it was rather than becoming the point under its chip.
    saved: Vec<(Sel, Value)>,
    /// The values of each method the window was and left (owner, 2026-12-17: a mode switch
    /// keeps what was typed): Offset -> Angle -> Offset finds the Offset distance typed.
    kept: KeptMethods,
}

/// Each method's window values, by its command, as it was left for another.
#[derive(Clone, Debug, Default)]
pub(crate) struct KeptMethods(Vec<(&'static str, Kind, serde_json::Map<String, Value>)>);

impl KeptMethods {
    fn get(&self, method: &str) -> Option<(&Kind, &serde_json::Map<String, Value>)> {
        self.0.iter().find(|(id, ..)| *id == method).map(|(_, kind, extra)| (kind, extra))
    }

    /// `w`'s values, kept for its method when the window leaves it. A saved reference that a pick
    /// shows goes with that pick (`Auto::saved`), so it is not kept here; a fixed one goes with none.
    fn keep(&mut self, w: &Dialog) {
        let Some(method) = w.command() else { return };
        if !matches!(w.kind, Kind::ConstructAuto { .. }) {
            self.0.retain(|(id, ..)| *id != method);
            let mut extra = w.extra.clone();
            for (i, input) in w.inputs.iter().enumerate().filter(|(_, input)| w.editing.is_some() && !input.multi && !input.items.is_empty()) {
                if let Some(key) = super::stored_input_reference_key(w, i)
                    && !extra.get(key).is_some_and(fixed)
                {
                    extra.remove(key);
                }
            }
            self.0.push((method, w.kind.clone(), extra));
        }
    }
}

/// Kept values are what the methods were left with; which methods have some tells two apart
/// (the Kind itself has no equality).
impl PartialEq for KeptMethods {
    fn eq(&self, other: &Self) -> bool {
        self.0.len() == other.0.len() && self.0.iter().zip(&other.0).all(|(a, b)| a.0 == b.0 && a.2 == b.2)
    }
}

impl Auto {
    /// Whether a method was asked for in the Type row, rather than Automatic.
    pub(super) fn method_asked(&self) -> bool {
        self.asked.is_some()
    }

    /// A click: a new reference is added (the oldest goes past [`MAX`]); one picked already is
    /// taken out.
    pub(super) fn toggle(&mut self, sel: Sel) {
        if let Some(i) = self.picks.iter().position(|p| selection::same_item(p, &sel)) {
            self.picks.remove(i);
        } else {
            self.picks.push(sel);
            if self.picks.len() > MAX {
                self.picks.remove(0);
            }
        }
        self.dirty = true;
    }
}

/// The line over the form: that the method was chosen from the picks, or what to pick.
pub(super) fn hint(a: &Auto) -> String {
    // Asked for in the Type row: the picks no longer choose the method, so neither half of
    // `chosen` holds any more.
    if a.asked.is_some() {
        return tr!("ui.construct_auto.asked").to_owned();
    }
    (if a.picks.is_empty() { tr!("ui.construct_auto.pick") } else { tr!("ui.construct_auto.chosen") }).to_owned()
}

/// Why OK does nothing while no method takes the picks.
pub(super) fn refusal(d: &Dialog) -> String {
    let none = d.auto.as_ref().is_none_or(|a| a.picks.is_empty());
    (if none { tr!("ui.construct_auto.select") } else { tr!("ui.construct_auto.no_fit") }).to_owned()
}

/// Every method of the tool's family, in the engine's order, and which of them the window is
/// now. `None` where the window is not one of these tools'.
pub(super) fn methods(d: &Dialog) -> Option<(Vec<&'static CommandSpec>, Option<usize>)> {
    let a = d.auto.as_ref()?;
    let family = solidcraft_engine::cmd::construct_methods(a.tool);
    let now = d.command().and_then(|id| family.iter().position(|m| m.id == id));
    Some((family, now))
}

/// Make the window the method `id`'s own, keeping the picks its inputs take. Picks it cannot
/// take stay with the tool, so a method that takes them has them again.
pub(super) fn set_method(app: &SolveApp, d: &mut Dialog, id: &'static str) {
    ask(app, d, Some(id));
}

/// Let the picks choose the method again, as they did before any was asked for.
pub(super) fn set_automatic(app: &SolveApp, d: &mut Dialog) {
    ask(app, d, None);
}

/// Choose again for `asked`: `dirty` carries the picks over whole, as a click does.
fn ask(app: &SolveApp, d: &mut Dialog, asked: Option<&'static str>) {
    // An Edit Feature form's rows hold its picks: the method asked for takes them from there,
    // with their saved references.
    let rows = d.editing.is_some().then(|| carried(d));
    let Some(a) = &mut d.auto else { return };
    if let Some((picks, mut saved)) = rows {
        a.picks = picks;
        // Those of the methods before stay, for when a row holds their pick again.
        let before = std::mem::take(&mut a.saved);
        saved.extend(before.into_iter().filter(|(shown, _)| !a.picks.contains(shown)));
        a.saved = saved;
    }
    a.asked = asked;
    a.dirty = true;
    sync(app, d);
}

/// The Type row: the method the window stands in for, and the rest of its family to change to
/// without cancelling it (#17274). Automatic, the first, hands the choice back to the picks.
pub(super) fn type_row(app: &SolveApp, d: &mut Dialog, host: &mut impl ToolBody) {
    let Some((family, now)) = methods(d) else { return };
    let automatic = tr!("ui.construct_auto.automatic").to_owned();
    let mut labels: Vec<&str> = Vec::with_capacity(family.len() + 1);
    labels.push(&automatic);
    labels.extend(family.iter().map(|m| solidcraft_ui_text::tr_command(m.id, m.label)));
    // Automatic stands where the picks chose the method themselves.
    let shown = now.map_or(0, |i| i + 1);
    let mut chosen = shown;
    render(host, [Field::choice("construct_method", "Type", &mut chosen, &labels)]);
    if chosen != shown {
        match chosen.checked_sub(1).and_then(|i| family.get(i)) {
            Some(spec) => set_method(app, d, spec.id),
            None => set_automatic(app, d),
        }
    }
}

/// What a hit picks for the tool.
pub(super) fn candidate(s: &Session, h: &Hit) -> Option<Sel> {
    SelInput::new(REFERENCES, PICKS, true).accepts(h, s.active_sketch, |body, face| planar_face(s, body, face).is_some())
}

/// The tool's window, with the selection as its first picks.
pub(super) fn start(app: &SolveApp, tool: &str) -> Option<Dialog> {
    let tool = solidcraft_engine::find_command(tool)?.id;
    // No method of Axis takes a curve that isn't straight, so a selected circle is no pick for it.
    let sketch_picks = if tool == "construct.axis" { PICKS & !CURVES } else { PICKS };
    let selected = app.session.selected_items().unwrap_or_default();
    let picks: Vec<Sel> = selected
        .into_iter()
        .filter_map(|sel| if fits(PICKS, &sel) { Some(sel) } else { finished_sketch_pick(&app.session, sketch_picks, &sel) })
        .take(MAX)
        .collect();
    Some(choose(app, tool, picks, None))
}

/// A construction plane's, axis's or point's Edit Feature form gets its tool's Type row
/// (#30164): another method there makes the same feature that method's plane, axis or point, so
/// what is built on it stays. The form's own method is the one asked for, so picks changed in
/// its rows keep it. Any other feature's form is left as it is.
pub(super) fn for_edit(d: &mut Dialog) {
    let Some(method) = d.command() else { return };
    let Some((tool, _)) = method.rsplit_once('.') else { return };
    if !solidcraft_engine::cmd::is_construct_tool(tool) || !solidcraft_engine::cmd::construct_methods(tool).iter().any(|m| m.id == method) {
        return;
    }
    let picks = placed_picks(d);
    let saved = carried(d).1;
    d.auto = Some(Auto { tool, placed: picks.clone(), picks, dirty: false, asked: Some(method), saved, kept: KeptMethods::default() });
}

/// What an Edit Feature form's rows carry to another method: each pick, and the saved references
/// of those that have one. A fixed point or a fixed plane refers to nothing, so it is left
/// behind: another method's rows start without it (#30164).
fn carried(d: &Dialog) -> (Vec<Sel>, Vec<(Sel, Value)>) {
    let mut picks = Vec::new();
    let mut saved = Vec::new();
    for (i, input) in d.inputs.iter().take(d.support_count()).enumerate() {
        let key = super::stored_input_reference_key(d, i);
        let mut rows = match key {
            Some(key) if input.multi => super::saved_rows(d, key),
            _ => Vec::new(),
        };
        for sel in &input.items {
            let reference = if input.multi {
                rows.iter().position(|(shown, _)| shown == sel).map(|row| rows.remove(row).1)
            } else {
                key.and_then(|key| d.extra.get(key)).cloned()
            };
            if reference.as_ref().is_some_and(fixed) {
                continue;
            }
            // `{saved: id}` is the edited feature's own plane, which no other method has.
            let reference = reference.filter(|r| r.get("saved").is_none());
            picks.push(sel.clone());
            if let Some(reference) = reference {
                saved.push((sel.clone(), reference));
            }
        }
    }
    (picks, saved)
}

/// The picks of `d` that say what it is built on: all but those that only show a fixed point or plane.
fn placed_picks(d: &Dialog) -> Vec<Sel> {
    let shows_fixed = |i: usize| super::stored_input_reference_key(d, i).and_then(|key| d.extra.get(key)).is_some_and(fixed);
    let rows = d.inputs.iter().take(d.support_count()).enumerate();
    rows.filter(|(i, input)| input.multi || !shows_fixed(*i)).flat_map(|(_, input)| input.items.iter().cloned()).collect()
}

/// Whether a saved reference is a fixed point or plane: a place, not a reference to anything.
fn fixed(reference: &Value) -> bool {
    use solidcraft_engine::doc::{PlaneRef, construct::GeoRef};
    match serde_json::from_value::<GeoRef>(reference.clone()) {
        Ok(GeoRef::Point { .. } | GeoRef::Plane { plane: PlaneRef::Custom { .. } }) => true,
        Ok(_) => false,
        // A fixed plane saved as its frame (`refill_plane_input`).
        Err(_) => reference.get("x_dir").is_some(),
    }
}

/// Leave each one-pick row of `d` the saved reference of the pick it holds now, and no other: what
/// the window kept for a method can belong to a pick taken out or replaced since. A reference with
/// no pick to show it stays while its row is empty.
fn settle_saved(d: &mut Dialog, was: &Dialog, saved: &[(Sel, Value)]) {
    for i in 0..d.inputs.len() {
        let Some(key) = super::stored_input_reference_key(d, i) else { continue };
        let Some(input) = d.inputs.get(i).filter(|input| !input.multi) else { continue };
        let Some(item) = input.items.first() else {
            if d.extra.get(key).is_some_and(|kept| saved.iter().any(|(_, reference)| reference == kept)) {
                d.extra.remove(key);
            }
            continue;
        };
        if let Some((_, reference)) = saved.iter().find(|(shown, _)| shown == item) {
            // The base of an Offset Plane or a Plane at Angle is a plane, not the reference another
            // method saves: its pick is sent.
            let base = matches!(d.kind, Kind::OffsetPlane { .. } | Kind::AnglePlane { .. }) && key == "base";
            let other = base && d.extra.get(key) != Some(reference);
            if other {
                d.extra.remove(key);
            } else {
                d.extra.insert(key.into(), reference.clone());
            }
            continue;
        }
        let same = was.command() == d.command() && was.inputs.get(i).is_some_and(|w| w.items.first() == Some(item));
        if !same {
            d.extra.remove(key);
        }
    }
}

/// Give each row of several picks in `d` that holds one of `saved`'s that pick's saved reference, as
/// Edit Feature filled the rows of the method the feature was made with ([`settle_saved`] does the
/// rows of one pick).
fn keep_saved(d: &mut Dialog, saved: &[(Sel, Value)]) {
    for i in 0..d.inputs.len() {
        let Some(key) = super::stored_input_reference_key(d, i) else { continue };
        let Some(input) = d.inputs.get(i).filter(|input| input.multi) else { continue };
        for sel in input.items.clone() {
            let Some((_, reference)) = saved.iter().find(|(shown, _)| *shown == sel) else { continue };
            let Ok(shown) = serde_json::to_value(&sel) else { continue };
            for (k, value) in [(key.to_string(), reference.clone()), (super::saved_rows_key(key), shown)] {
                match d.extra.get_mut(&k) {
                    Some(Value::Array(list)) => list.push(value),
                    _ => {
                        d.extra.insert(k, Value::Array(vec![value]));
                    }
                }
            }
        }
    }
}

/// Choose again once the picks changed: a click, or the inputs edited in the form.
pub(super) fn sync(app: &SolveApp, d: &mut Dialog) {
    let Some(a) = &d.auto else { return };
    // An Edit Feature form with a method chosen keeps its rows, with what they saved, until its
    // Type row asks for another (#30164). With Automatic, the picks choose again.
    if d.editing.is_some() && a.asked.is_some() && !a.dirty {
        return;
    }
    // Local frame references never choose the plane construction method.
    let items = placed_picks(d);
    if !a.dirty && items == a.placed {
        return;
    }
    let mut picks = a.picks.clone();
    if !a.dirty {
        picks.retain(|p| items.iter().any(|x| selection::same_item(x, p)));
        for x in items {
            if !picks.iter().any(|p| selection::same_item(p, &x)) {
                picks.push(x);
            }
        }
    }
    let tool = a.tool;
    let mut was = std::mem::replace(d, Dialog::new(Kind::ConstructAuto { command: tool }, Vec::new()));
    let undo = std::mem::take(&mut was.drag_undo);
    *d = choose(app, tool, picks, Some(&was));
    let support = was.support_count();
    if let Some(form) = was.attachment {
        d.attachment = Some(form);
        d.inputs.extend(was.inputs.into_iter().skip(support));
    }
    // The same window, chosen again: its drags and picks still go back with Undo.
    d.drag_undo = undo;
}

/// Whether `inp` can hold `sel` too, as a pre-selection fills it.
fn takes(s: &Session, inp: &SelInput, sel: &Sel) -> bool {
    let planar_ok = match sel {
        Sel::Face { body, index, .. } => inp.accept & FACES != 0 || planar_face(s, body, *index).is_some(),
        _ => true,
    };
    (inp.multi || inp.items.is_empty())
        && fits(inp.accept, sel)
        && !inp.rejects(sel)
        && planar_ok
        && (!inp.is_axis() || axis_input_takes(s, inp, sel))
}

/// Put every one of `picks` in an input of `d` that takes it, the first way `good` accepts.
fn place(s: &Session, d: &mut Dialog, picks: &[Sel], good: &dyn Fn(&Dialog) -> bool) -> bool {
    let Some((sel, rest)) = picks.split_first() else { return good(d) };
    for k in 0..d.inputs.len() {
        if !d.inputs.get(k).is_some_and(|inp| takes(s, inp, sel)) {
            continue;
        }
        if let Some(inp) = d.inputs.get_mut(k) {
            inp.items.push(sel.clone());
        }
        if place(s, d, rest, good) {
            return true;
        }
        if let Some(inp) = d.inputs.get_mut(k) {
            inp.items.pop();
        }
    }
    false
}

/// One method's own window, carrying what it kept when the window was already its, with the
/// picks its inputs take; `None` where they cannot take them the way `good` accepts.
fn for_method(app: &SolveApp, spec: &CommandSpec, picks: &[Sel], was: Option<&Dialog>, good: &dyn Fn(&Dialog) -> bool) -> Option<Dialog> {
    let mut d = Dialog::for_command(app, spec.id)?;
    if let Some(w) = was
        && let Some(a) = &w.auto
    {
        if w.command() == Some(spec.id) {
            d.kind = w.kind.clone();
            d.extra = w.extra.clone();
        } else if let Some((kind, extra)) = a.kept.get(spec.id) {
            d.kind = kind.clone();
            d.extra = extra.clone();
        }
    }
    for inp in &mut d.inputs {
        inp.items.clear();
    }
    // An Edit Feature form's rows send the references saved for the picks they hold.
    let edited = was.filter(|w| w.editing.is_some()).and_then(|w| Some((w, w.auto.as_ref()?)));
    let settled = |d: &Dialog| {
        let mut d = d.clone();
        if let Some((w, a)) = edited {
            settle_saved(&mut d, w, &a.saved);
        }
        d
    };
    let fits = |d: &Dialog| if edited.is_some() { good(&settled(d)) } else { good(d) };
    // Asked again with the picks it has: its rows stay, with a fixed point or plane among them.
    if let Some((w, _)) = edited.filter(|(w, _)| w.command() == Some(spec.id) && w.support_count() == d.support_count()) {
        let is_fixed = |i: usize| super::stored_input_reference_key(w, i).and_then(|key| w.extra.get(key)).is_some_and(fixed);
        let rows = w.inputs.iter().take(w.support_count()).enumerate();
        let held: Vec<&Sel> = rows.filter(|(i, _)| !is_fixed(*i)).flat_map(|(_, input)| &input.items).collect();
        if held.len() == picks.len() && picks.iter().all(|pick| held.contains(&pick)) {
            let mut same = d.clone();
            for (input, row) in same.inputs.iter_mut().zip(w.inputs.iter().take(w.support_count())) {
                input.items = row.items.clone();
            }
            if fits(&same) {
                return Some(settled(&same));
            }
        }
    }
    place(&app.session, &mut d, picks, &fits).then(|| settled(&d))
}

/// The window of the method asked for in the Type row, where one was; else the first method's
/// dialog, in the family's order, whose inputs take `picks` and that builds from them; else the
/// first whose inputs take them (its error says why it doesn't build); else the tool's own
/// window, waiting for picks. A method chosen again by the picks keeps its values.
fn choose(app: &SolveApp, tool: &'static str, picks: Vec<Sel>, was: Option<&Dialog>) -> Dialog {
    let s = &app.session;
    let asked = was.and_then(|w| w.auto.as_ref()).and_then(|a| a.asked);
    let saved = was.and_then(|w| w.auto.as_ref()).map(|a| a.saved.clone()).unwrap_or_default();
    let methods = solidcraft_engine::cmd::construct_methods(tool);
    let mut chosen = None;
    // A method asked for in the Type row comes before the one the picks would choose, and keeps
    // the window whatever they are. Its rows take the newest picks they can hold, since those are
    // the ones picked for it; a pick it cannot hold stays with the tool, so a method that takes
    // it has it again.
    if let Some(&spec) = methods.iter().find(|m| Some(m.id) == asked) {
        let builds = |d: &Dialog| apply_commands(app, d).is_ok_and(|cmds| s.preview(&cmds).is_ok());
        let complete = |d: &Dialog| apply_commands(app, d).is_ok();
        let any = |_: &Dialog| true;
        'asked: for good in [&builds as &dyn Fn(&Dialog) -> bool, &complete, &any] {
            for n in (0..=picks.len()).rev() {
                if let Some(d) = for_method(app, spec, &picks[picks.len() - n..], was, good) {
                    chosen = Some(d);
                    break 'asked;
                }
            }
        }
    }
    if chosen.is_none() && !picks.is_empty() {
        // Plane at Angle builds from a sketch line alone at its default angle (#17274), but one sketch
        // line keeps choosing Plane Along Path, as it did: the engine's `construct.plane` takes Plane
        // at Angle only when an angle is given. A body edge alone is chosen as #20233 left it.
        let complete = |d: &Dialog| !one_line_angle_plane(s, d) && apply_commands(app, d).is_ok();
        let builds = |d: &Dialog| !one_line_angle_plane(s, d) && apply_commands(app, d).is_ok_and(|cmds| s.preview(&cmds).is_ok());
        'tries: for good in [&builds as &dyn Fn(&Dialog) -> bool, &complete] {
            for &spec in &methods {
                if let Some(d) = for_method(app, spec, &picks, was, good) {
                    chosen = Some(d);
                    break 'tries;
                }
            }
        }
    }
    let mut d = chosen.unwrap_or_else(|| {
        let mut refs = SelInput::new(REFERENCES, PICKS, true);
        refs.items = picks.clone();
        Dialog::new(Kind::ConstructAuto { command: tool }, vec![refs])
    });
    if let Some(w) = was {
        d.collapsed = w.collapsed;
        d.preselection = w.preselection.clone();
        d.preview_enabled = w.preview_enabled;
        // The same window, chosen again for its picks: it stays where it was dragged.
        d.opened = w.opened;
        // An Edit Feature form stays the edit of its feature, with its name, whatever method
        // it changes to (#30164).
        d.editing = w.editing;
        if let Some(name) = w.extra.get("feature_edit_name") {
            d.extra.insert("feature_edit_name".into(), name.clone());
        }
        // Reverse stays ticked whichever method the picks or the Type row choose.
        d.reverse = w.reverse;
    }
    // A method the window was not before: its rows that hold a saved pick send its reference.
    if was.is_some_and(|w| w.command() != d.command()) {
        keep_saved(&mut d, &saved);
    }
    d.advance();
    d.focus = true;
    let mut kept = was.and_then(|w| w.auto.as_ref()).map(|a| a.kept.clone()).unwrap_or_default();
    if let Some(w) = was.filter(|w| w.command() != d.command()) {
        kept.keep(w);
    }
    d.auto = Some(Auto { tool, placed: placed_picks(&d), picks, dirty: false, asked, saved, kept });
    d
}

#[cfg(test)]
#[path = "dialogs_auto_tests.rs"]
mod tests;
