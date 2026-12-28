//! The settings of the last weld of each type, for the next weld of that type (#24180 W61): with
//! "Remember command dialog values" on, until SolidCraft closes.

use super::{WeldDialog, open_at_sheet, opened_with, thinnest_sheet, type_named};
use crate::SolveApp;
use crate::dialogs::Kind;
use crate::weld_panel::{PARTIAL_DEPTH, WeldPanelState, WeldType};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::weld::{WeldPath, WeldSettings};

/// `s` for a weld anywhere else: all that Weld Like This takes. A floating weld's angle and groove
/// sizes are read only with a path, so it keeps one that names nothing.
pub(super) fn placeless(s: &WeldSettings) -> WeldSettings {
    let path = s.path.as_ref().map(|_| WeldPath { sketch: 0, curves: Vec::new(), contours: Vec::new() });
    s.on_another_joint(Default::default(), path)
}

/// The sizes the panel proposes itself, by weld type: settings that give none leave them to it.
fn proposed_keys(weld_type: &str) -> &'static [&'static str] {
    match weld_type {
        "fillet" => &["a", "z", "z1", "z2", "s"],
        "butt" => &["s"],
        "spot" => &["d"],
        _ => &[],
    }
}

/// Give `s` some size where the panel has yet to propose it, for its check; whether one was missing.
pub(super) fn complete(s: &mut WeldSettings) -> bool {
    let has = |key: &str| s.size.contains_key(key);
    let missing = match s.weld_type.as_str() {
        "fillet" if !(has("a") || has("z") || (has("z1") && has("z2"))) => "a",
        "butt" if s.penetration == "partial" && !has("s") => "s",
        "spot" if !has("d") => "d",
        _ => return false,
    };
    s.size.insert(missing.into(), PARTIAL_DEPTH);
    true
}

/// Take out of `s`, the weld of the panel `p`, what the panel set itself from the joint picked, not the user
/// (check 4, 24 Dec 2026): it reads that afresh from the next joint. All around of a closed run, Both of
/// a groove cut from both faces, the fillet behind a T cut from one face, a stake weld's process, and the sizes
/// taken from sheets. `opening`: a size still as the panel opened with it too. A size left out is the one the
/// user gave last, `before`, or for the panel to propose.
pub(super) fn own_values(state: &WeldDialog, p: &WeldPanelState, s: &mut WeldSettings, opening: bool, before: Option<&WeldSettings>) {
    if type_named(&s.weld_type) != Some(p.weld_type) {
        return;
    }
    // (the dialog knows who set it for the one panel shown; of several rows, what each has read tells)
    let set = |known: bool, read: bool| if state.mixed.rows.is_empty() { known } else { read };
    if p.closed_run || (p.floating && p.path_closes) {
        s.all_around = false;
    }
    if p.weld_type == WeldType::Butt {
        let double = p.groove_read && p.other.is_none() && matches!(p.groove_name(), "x" | "k" | "uu" | "jj");
        if set(p.both_by_groove, double) {
            s.both_sides = false;
        }
        if set(state.fillet_behind, p.t_one_face) {
            (s.both_sides, s.other_side) = (false, None);
        }
        let unset = p.size.s.trim().is_empty() || p.size.s == p.shown(p.depth_opens);
        if p.partial_penetration && unset && (opening || p.depth_opens != PARTIAL_DEPTH) {
            s.size.remove("s");
        }
    }
    if p.weld_type == WeldType::Seam && set(state.beam_proposed, p.stake) && s.process.as_deref() == Some("52") {
        s.process = Some("22".into());
    }
    let from_sheets = p.stack_sheets.is_some() && p.spot_proposed.as_ref() == Some(&p.size.d);
    if p.weld_type == WeldType::Spot && (from_sheets || (opening && p.size.d == p.opening.d)) {
        s.size.remove("d");
    }
    if p.weld_type == WeldType::Fillet && (from_sheet(state, p) || (opening && throat_and_leg(p) == opened(p))) {
        s.size.remove("a");
        s.size.remove("z");
    }
    if let (Some(own), Some(other)) = (p.other.as_deref(), s.other_side.as_mut())
        && other.weld_type == "fillet"
        && from_sheet(state, own)
    {
        // (never left out: it would open at the arrow side's)
        let given = before.and_then(|b| b.other_side.as_ref()).filter(|b| b.weld_type == "fillet");
        if let Some(given) = given {
            (other.size, other.size_by_leg) = (given.size.clone(), given.size_by_leg);
        } else if let Some(a) = p.mm(&p.opening.a) {
            other.size.remove("z");
            other.size.insert("a".into(), a);
            other.size_by_leg = false;
        }
    }
    if let Some(before) = before
        && complete(&mut s.clone())
    {
        for key in proposed_keys(&s.weld_type) {
            if let Some(size) = before.size.get(*key) {
                s.size.entry((*key).to_owned()).or_insert(*size);
            }
        }
        if s.weld_type == "fillet" && !complete(&mut s.clone()) {
            s.size_by_leg = before.size_by_leg;
        }
    }
}

/// A fillet's two size boxes, as [`super::sheet_fillet_size`] tells its own by.
pub(super) fn throat_and_leg(p: &WeldPanelState) -> String {
    format!("{} {}", p.size.a, p.size.z)
}

fn opened(p: &WeldPanelState) -> String {
    format!("{} {}", p.opening.a, p.opening.z)
}

/// Whether the fillet `p`'s size is one the panel took from a sheet (W111).
fn from_sheet(state: &WeldDialog, p: &WeldPanelState) -> bool {
    if p.weld_type != WeldType::Fillet || p.legs_unequal() {
        return false;
    }
    let size = throat_and_leg(p);
    let set = p.auto_size.as_ref().is_some_and(|(_, last)| *last == size) && size != opened(p);
    let Some(sheet) = state.sheet_seen.as_ref().and_then(|(_, thickness)| *thickness) else { return set };
    let mut on_sheet = WeldPanelState { leg_per_throat: std::f64::consts::SQRT_2, ..p.clone() };
    open_at_sheet(&mut on_sheet, Some(sheet));
    set || size == throat_and_leg(&on_sheet)
}

/// Keep the settings of the welds the panel just placed, each as the last of its type, without what the panel
/// set from their joints ([`own_values`]); an edited weld is no new one.
pub(super) fn remember(app: &mut SolveApp, state: &WeldDialog) {
    if !app.preferences.remember_dialog_values || state.editing.is_some() {
        return;
    }
    for (k, id) in state.saved.iter().enumerate() {
        let Some(mut last) = app.session.doc.welds.iter().find(|w| w.id == *id).map(|w| placeless(&w.settings)) else { continue };
        // (the welds of several types come in the order of their rows)
        let panel = state.mixed.rows.get(k).map_or(&state.panel, |row| &row.1);
        let before = app.last_welds.iter().find(|kept| kept.weld_type == last.weld_type);
        own_values(state, panel, &mut last, true, before);
        app.last_welds.retain(|kept| kept.weld_type != last.weld_type);
        app.last_welds.push(last);
    }
}

/// Fill in the last weld's settings of each type the panel, or a row of its "Will create" list, shows for
/// the first time: the type it opens with, one the clicks mean, one chosen in it.
pub(super) fn follow_type(app: &SolveApp, state: &mut WeldDialog) {
    let Some(mut seen) = state.last_for.take() else { return };
    let last = |kind: WeldType, seen: &[WeldType]| {
        let wanted = app.preferences.remember_dialog_values && !seen.contains(&kind);
        app.last_welds.iter().find(|s| wanted && type_named(&s.weld_type) == Some(kind))
    };
    for row in &mut state.mixed.rows {
        if let Some(panel) = last(row.1.weld_type, &seen).and_then(|s| panel_of(app, s)) {
            row.1 = in_place_of(std::mem::take(&mut row.1), panel, false);
            state.last_sizes.extend(fillet_sizes(&row.1));
        }
    }
    let shown = state.panel.weld_type;
    if let Some(s) = last(shown, &seen) {
        put(app, state, s);
        state.last_sizes.extend(fillet_sizes(&state.panel));
    }
    for kind in state.mixed.rows.iter().map(|row| row.1.weld_type).chain([shown]) {
        if !seen.contains(&kind) {
            seen.push(kind);
        }
    }
    state.last_for = Some(seen);
}

/// The sizes of the fillets of a panel, its own and its other side's, each as its boxes read.
pub(super) fn fillet_sizes(p: &WeldPanelState) -> Vec<String> {
    let sides = [Some(p), p.other.as_deref()].into_iter().flatten();
    sides.filter(|side| side.weld_type == WeldType::Fillet).map(size_text).collect()
}

fn size_text(p: &WeldPanelState) -> String {
    let size = &p.size;
    format!("{:?}", [&size.a, &size.z, &size.z1, &size.z2, &size.s])
}

/// On sheet metal a new fillet opens at the sheet's thickness (W111), also where the last weld's size was
/// filled in (AlexanderMech, 24 Dec 2026): the panel's, its other side's and those of the "Will create" rows. A size
/// typed since stays, and so does the last one on parts that are no sheet. True while the parts are being read.
pub(super) fn sheet_size(app: &SolveApp, state: &mut WeldDialog, items: &[Sel]) -> bool {
    let filled_in = |p: &WeldPanelState| fillet_sizes(p).iter().any(|size| state.last_sizes.contains(size));
    if items.is_empty() || !(filled_in(&state.panel) || state.mixed.rows.iter().any(|row| filled_in(&row.1))) {
        return false;
    }
    let Some(sheet) = thinnest_sheet(app, state, items) else { return true };
    if sheet.is_none() {
        return false;
    }
    // (each once: in a wide corner the sheet's own size can come out as the last one again)
    let shown: Vec<String> = std::iter::once(&state.panel).chain(state.mixed.rows.iter().map(|row| &row.1)).flat_map(fillet_sizes).collect();
    let (last, waiting) = std::mem::take(&mut state.last_sizes).into_iter().partition::<Vec<_>, _>(|size| shown.contains(size));
    state.last_sizes = waiting;
    let key = format!("{items:?}");
    size_to_sheet(&mut state.panel, &last, sheet, &key);
    for row in &mut state.mixed.rows {
        size_to_sheet(&mut row.1, &last, sheet, &key);
    }
    false
}

/// The fillets of `p` whose size is one of `last` opened at the sheet's thickness, that of the picks `key`.
fn size_to_sheet(p: &mut WeldPanelState, last: &[String], sheet: Option<f64>, key: &str) {
    if let Some(other) = p.other.as_deref_mut() {
        size_to_sheet(other, last, sheet, key);
    }
    if p.weld_type != WeldType::Fillet || !last.contains(&size_text(p)) {
        return;
    }
    // equal legs, no depth of penetration: both belonged to the last size
    if p.legs_unequal() {
        p.unequal_legs = false;
        p.size.z1.clear();
        p.size.z2.clear();
    }
    p.size.s.clear();
    p.leg_per_throat = std::f64::consts::SQRT_2;
    open_at_sheet(p, sheet);
    // (from here on the size is one the panel set: it follows the corner's angle and the next picks, W111)
    p.auto_size = Some((key.to_owned(), throat_and_leg(p)));
}

/// The settings `s` put into the open panel, whose picks and place on their joint stay. The joint is read
/// again for them, as for new picks.
pub(super) fn put(app: &SolveApp, state: &mut WeldDialog, s: &WeldSettings) {
    let Some(panel) = panel_of(app, s) else { return };
    let editing = state.editing.is_some();
    state.panel = in_place_of(std::mem::take(&mut state.panel), panel, editing);
    let kind = state.panel.weld_type;
    state.told_type = Some(kind);
    if let Some(seen) = &mut state.last_for {
        seen.push(kind);
    }
    (state.size_from, state.side_lost, state.depth_for) = (None, None, None);
    (state.fillet_behind, state.beam_proposed) = (false, false);
    for read in [&mut state.previewed, &mut state.joint_read, &mut state.bead_read, &mut state.sheets_read] {
        read.clear();
    }
}

/// A new weld's panel with the settings `s`.
fn panel_of(app: &SolveApp, s: &WeldSettings) -> Option<WeldPanelState> {
    let mut d = opened_with(app, s)?;
    let Kind::Weld(state) = &mut d.kind else { return None };
    let mut panel = std::mem::take(&mut state.panel);
    // (nor does the size a spot takes from its sheets)
    panel.spot_proposed = s.size.contains_key("d").then(|| "copied".into());
    // a size given is not W111's to replace (a size box never reads "copied"), but [`sheet_size`]'s
    if panel.weld_type == WeldType::Fillet {
        let given = !complete(&mut s.clone());
        panel.auto_size = Some((String::new(), if given { "copied".into() } else { throat_and_leg(&panel) }));
    }
    Some(panel)
}

/// The settings of `new` in the place of `old`: its picks, its From/To, its depths along the joint, the corners
/// clicked, the sizes typed for other types and the sections open stay. An edited weld (`editing`) keeps the groove its plates are cut to.
fn in_place_of(mut old: WeldPanelState, mut new: WeldPanelState, editing: bool) -> WeldPanelState {
    old.pick_type(new.weld_type);
    if editing {
        (new.read_groove, new.both_by_groove) = (old.read_groove, old.both_by_groove);
    }
    if editing && old.groove_read {
        (new.groove, new.groove_read) = (old.groove, true);
    }
    WeldPanelState {
        number: old.number,
        // (a fillet's size belongs to the settings it came with)
        auto_size: if new.weld_type == WeldType::Fillet { new.auto_size.take() } else { old.auto_size },
        type_drafts: old.type_drafts,
        picks: old.picks,
        pick_roles: old.pick_roles,
        spot_points: old.spot_points,
        sketch_points: old.sketch_points,
        floating: old.floating,
        // (settings from elsewhere bring none. With a full penetration they wait, unused, until it is partial again)
        depths: old.depths,
        sketch_chain: old.sketch_chain,
        tangent_chain: old.tangent_chain,
        extent: old.extent,
        extent_start: old.extent_start,
        extent_length: old.extent_length,
        limits: old.limits,
        corners_at: old.corners_at,
        pieces: old.pieces,
        piece_off: old.piece_off,
        stud_picked: old.stud_picked,
        mitre_joint: old.mitre_joint,
        hollow_joint: old.hollow_joint,
        standard_bead: old.standard_bead,
        symbol_open: old.symbol_open,
        passes_open: old.passes_open,
        advanced_open: old.advanced_open,
        papers: old.papers,
        tolerances_open: old.tolerances_open,
        data_open: old.data_open,
        // (what an edited weld was saved with: the request says what is no longer the same)
        treatment_saved: old.treatment_saved,
        ..new
    }
}
