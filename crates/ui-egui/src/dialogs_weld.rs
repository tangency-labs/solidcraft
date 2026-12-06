//! Adapter from the local weld editor to saved, undoable weld graphic commands.
use crate::{
    SolveApp,
    dialogs::{Dialog, Kind},
    weld_panel::{Face, Picks, WeldPanelEvent, WeldPanelState},
};
use serde_json::{Value, json};
use solidcraft_engine::Sel;

#[derive(Clone, Debug, Default)]
pub struct WeldDialog {
    pub panel: WeldPanelState,
    /// The weld this panel edits (Edit Weld): OK replaces it, keeping its id and number.
    pub editing: Option<u64>,
}

pub fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<crate::selection::SelInput>)> {
    (id == "weld.create").then(|| {
        let mut state = WeldDialog::default();
        state.panel.number = next_number(app);
        state.panel.symbol_standard = if solidcraft_engine::doc::weld::SYMBOL_STANDARDS.contains(&app.preferences.weld_symbol_standard.as_str()) {
            app.preferences.weld_symbol_standard.clone()
        } else {
            "iso2553_2019_a".into()
        };
        // The faces, edges and vertices picked in the view are the weld's picks.
        use crate::selection::{EDGES, FACES, SelInput, VERTICES};
        (Kind::Weld(Box::new(state)), vec![SelInput::new("Weld picks", FACES | EDGES | VERTICES, true)])
    })
}
fn next_number(app: &SolveApp) -> String {
    format!("W{}", app.session.doc.welds.iter().map(|w| w.number).max().unwrap_or(0).saturating_add(1))
}

/// The weld's settings without its picks: chip strings are display labels, never references
/// ([`request`] adds the picks from the dialog's selection).
pub fn params(state: &WeldDialog) -> Result<Value, String> {
    let p = &state.panel;
    let weld_type = p.weld_type.info().label.strip_prefix("ui.weld.type.").ok_or_else(|| tr!("ui.weld.create.invalid_type").to_string())?;
    let mut size = serde_json::Map::new();
    for (key, value) in [
        ("a", &p.size.a),
        ("z", &p.size.z),
        ("z1", &p.size.z1),
        ("z2", &p.size.z2),
        ("h", &p.size.h),
        ("s", &p.size.s),
        ("d", &p.size.d),
        ("n", &p.size.n),
        ("l", &p.size.l),
        ("e", &p.size.e),
        ("t", &p.size.t),
        ("w", &p.size.w),
    ] {
        use crate::weld_panel::WeldType;
        let visible = match p.weld_type {
            WeldType::Fillet => {
                key == if p.size_by_leg { "z" } else { "a" } || matches!(key, "z1" | "z2" | "s") || (key == "h" && matches!(p.face, Face::Convex | Face::Concave))
            }
            WeldType::Butt => key != "s" || p.partial_penetration,
            WeldType::Tack => key == "l" || (key == "e" && p.tack_mode == 0) || (key == "n" && p.tack_mode == 1),
            WeldType::Seam | WeldType::Surfacing | WeldType::Plug | WeldType::Stud | WeldType::Spot | WeldType::Edge => true,
        };
        if visible && solidcraft_engine::doc::weld::size_keys(weld_type).contains(&key) && !value.trim().is_empty() {
            size.insert(key.into(), json!(value));
        }
    }
    let ends = ["square", "tapered", "rounded"].get(p.ends).copied();
    let spot_look = ["marks", "ball", "marks_ball", "marks_pin", "pin", "dent"].get(p.spot_look).copied();
    let root = solidcraft_engine::doc::weld::ROOTS.get(p.root).copied().unwrap_or("as_welded");
    let tack_mode = ["pitch", "count", "points"].get(p.tack_mode).copied().unwrap_or("pitch");
    let mut result = json!({
        "weld_type":weld_type, "picks":{}, "size":size,
        "symbol_standard":p.symbol_standard,
        "groove":solidcraft_engine::doc::weld::GROOVES.get(p.groove).copied().unwrap_or("v"),
        "penetration":if p.partial_penetration {"partial"} else {"full"},
        "root":root,
        "tack_mode":tack_mode,
        "root_gap":(!p.root_gap.trim().is_empty()).then_some(&p.root_gap),
        "add_fillet":p.add_fillet,
        "face":match p.face {Face::Standard=>"standard",Face::Flat=>"flat",Face::Convex=>"convex",Face::Concave=>"concave"},
        "size_by_leg":p.size_by_leg,
        "blend_toes":p.blend_toes,
        "sheet_picked":p.sheet_picked,
        "tangent_chain":p.tangent_chain,
        "spans":if p.spans {
            let count = p.span_count.trim().parse::<u32>().map_err(|_| tr!("ui.weld.create.invalid_spans").to_string())?;
            Some(json!({"count":count,"length_mm":p.span_length,"pitch_mm":p.span_pitch}))
        } else {None},
        "both_sides":p.both_sides,
        "staggered":p.staggered,
        "sharp_mitre":p.sharp_mitre,
        "merge_crossing":p.merge_crossing,
        "different_halves":p.different_halves,
        "field_weld":p.field_weld,
        "all_around":p.all_around,
        "passes_shown":p.passes_shown,
        "passes":passes(p)?,
        "penetration_shown":p.penetration_shown,
        "side":if p.side == 1 {"other"} else {"arrow"},
        "ends":ends,
        "process":p.process,
        "spot_look":spot_look,
        "reference_plane":"sketch",
        "density":(!p.density.trim().is_empty()).then_some(&p.density),
        "overlap":(!p.overlap.trim().is_empty()).then_some(&p.overlap),
        "symbol":crate::weld_panel::symbol::record(p).ok()
    });
    if let Some(object) = result.as_object_mut() {
        object.retain(|key, value| key == "symbol" || !value.is_null());
    }
    Ok(result)
}

/// Passes per layer as typed ("1, 2, 3", root first); empty: none given (one pass).
fn passes(p: &WeldPanelState) -> Result<Option<Vec<u32>>, String> {
    if !p.passes_shown || p.passes_layout.trim().is_empty() {
        return Ok(None);
    }
    p.passes_layout
        .split([',', ' ', ';'])
        .filter(|t| !t.is_empty())
        .map(|t| t.parse::<u32>().ok().filter(|&n| n > 0))
        .collect::<Option<Vec<u32>>>()
        .map(Some)
        .ok_or_else(|| tr!("ui.weld.passes_layout.invalid").to_string())
}

/// The group of weld.create's picks a weld type reads.
fn group_of(state: &WeldDialog) -> &'static str {
    use crate::weld_panel::{WeldType, WhereKind};
    if state.panel.weld_type == WeldType::Butt {
        return "groove";
    }
    match state.panel.weld_type.info().kind {
        WhereKind::Line => "line",
        WhereKind::Point => "point",
        WhereKind::Hole => "hole",
        WhereKind::Ring => "ring",
        WhereKind::Area => "area",
    }
}

/// A pick as weld.create takes it: an edge or face with its body, record index and the point
/// clicked; a vertex as a fixed point.
fn pick_of(sel: &Sel) -> Option<Value> {
    match sel {
        Sel::Edge { body, index, point } => Some(json!({"edge": [point.x, point.y, point.z], "body": body, "index": index})),
        Sel::Face { body, index, point } => Some(json!({"face": [point.x, point.y, point.z], "body": body, "index": index})),
        Sel::Vertex { point, .. } => Some(json!({"point": [point.x, point.y, point.z]})),
        _ => None,
    }
}

/// The picks in the view, each in the group the weld's builder reads it from: a vertex is a fixed
/// point; a stud's first pick is its stud (`ring`), later picks the face it stands on (`area`);
/// a butt weld on a backing strip takes a third part's pick as the strip (`backing`).
fn grouped(state: &WeldDialog, items: &[Sel]) -> serde_json::Map<String, Value> {
    use crate::weld_panel::WeldType;
    let backing = solidcraft_engine::doc::weld::ROOTS
        .get(state.panel.root)
        .is_some_and(|root| solidcraft_engine::doc::weld::BACKING_ROOTS.contains(root));
    let mut plates: Vec<&str> = Vec::new();
    let mut out = serde_json::Map::new();
    let mut ring_taken = false;
    for sel in items {
        let Some(pick) = pick_of(sel) else { continue };
        let body = match sel {
            Sel::Face { body, .. } | Sel::Edge { body, .. } => Some(body.as_str()),
            _ => None,
        };
        let group = match (state.panel.weld_type, body) {
            (_, None) => "point",
            (WeldType::Stud, Some(_)) if ring_taken => "area",
            (WeldType::Stud, Some(_)) => {
                ring_taken = true;
                "ring"
            }
            (WeldType::Butt, Some(b)) if backing && !plates.contains(&b) && plates.len() == 2 => "backing",
            (WeldType::Butt, Some(b)) => {
                if !plates.contains(&b) {
                    plates.push(b);
                }
                "groove"
            }
            _ => group_of(state),
        };
        if let Some(list) = out.entry(group).or_insert_with(|| json!([])).as_array_mut() {
            list.push(pick);
        }
    }
    out
}

/// The weld.create request the panel stands for: its settings, the picks in the view in the
/// groups its type reads, and the weld it replaces when editing.
fn request(d: &Dialog) -> Result<Value, String> {
    let Kind::Weld(state) = &d.kind else { return Err(tr!("ui.weld.create.invalid_type").into()) };
    let mut p = params(state)?;
    let picks = d.inputs.first().map(|i| grouped(state, &i.items)).unwrap_or_default();
    if !picks.is_empty() {
        p["picks"] = Value::Object(picks);
    }
    if let Some(id) = state.editing {
        p["replace"] = json!(id);
    }
    Ok(p)
}

/// A pick as its chip in the panel.
fn chip(sel: &Sel) -> Option<String> {
    match sel {
        Sel::Face { body, index, .. } => Some(tr!("ui.weld.pick.face", body = body, index = &index.to_string()).to_string()),
        Sel::Edge { body, index, .. } => Some(tr!("ui.weld.pick.edge", body = body, index = &index.to_string()).to_string()),
        Sel::Vertex { point, .. } => Some(format!("{:.1}, {:.1}, {:.1}", point.x, point.y, point.z)),
        _ => None,
    }
}

/// Show the dialog's picks as the panel's chips, in pick order, in the list the weld type shows;
/// `removed`: a chip was removed in the panel, so its pick is dropped.
fn chips(d: &mut Dialog, removed: bool) {
    let Kind::Weld(state) = &mut d.kind else { return };
    let Some(input) = d.inputs.first_mut() else { return };
    if removed {
        let kept = state.panel.pick_list().clone();
        input.items.retain(|sel| chip(sel).is_some_and(|c| kept.contains(&c)));
    }
    let shown: Vec<String> = input.items.iter().filter_map(chip).collect();
    state.panel.picks = Picks::default();
    *state.panel.pick_list() = shown;
}

/// Edit Weld: the Weld panel opened on weld `id` with its type, sizes, face, groove, side and
/// process, and its picks picked. OK replaces the weld (same id and number).
pub(crate) fn edit(app: &mut SolveApp, id: u64) {
    use crate::weld_panel::TYPES;
    let Some(w) = app.session.doc.welds.iter().find(|w| w.id == id).cloned() else { return };
    if app.dialog.is_some() {
        crate::dialogs::cancel(app);
    }
    let Some(mut d) = Dialog::for_command(app, "weld.create") else { return };
    let Kind::Weld(state) = &mut d.kind else { return };
    let (s, p) = (&w.settings, &mut state.panel);
    p.number = w.name();
    if let Some(info) = TYPES.iter().find(|t| t.label.strip_prefix("ui.weld.type.") == Some(s.weld_type.as_str())) {
        p.pick_type(info.weld_type);
    }
    for (key, value) in &s.size {
        let field = match key.as_str() {
            "a" => &mut p.size.a,
            "z" => &mut p.size.z,
            "z1" => &mut p.size.z1,
            "z2" => &mut p.size.z2,
            "h" => &mut p.size.h,
            "s" => &mut p.size.s,
            "d" => &mut p.size.d,
            "n" => &mut p.size.n,
            "l" => &mut p.size.l,
            "e" => &mut p.size.e,
            "t" => &mut p.size.t,
            "w" => &mut p.size.w,
            _ => continue,
        };
        *field = value.to_string();
    }
    p.size_by_leg = s.size_by_leg;
    p.face = match s.face.as_str() {
        "standard" => Face::Standard,
        "flat" => Face::Flat,
        "concave" => Face::Concave,
        _ => Face::Convex,
    };
    p.groove = solidcraft_engine::doc::weld::GROOVES.iter().position(|g| *g == s.groove).unwrap_or(p.groove);
    p.root = solidcraft_engine::doc::weld::ROOTS.iter().position(|r| *r == s.root).unwrap_or(p.root);
    p.partial_penetration = s.penetration == "partial";
    p.side = usize::from(s.side == "other");
    if let Some(process) = &s.process {
        p.process = process.clone();
    }
    state.editing = Some(id);
    // the groups in the order the builder reads them, so a stud's stud and a butt's plates come first
    let order = ["ring", "groove", "line", "hole", "point", "area", "backing"];
    let mut groups: Vec<_> = s.picks.iter().collect();
    groups.sort_by_key(|(g, _)| order.iter().position(|o| *o == g.as_str()).unwrap_or(order.len()));
    let items: Vec<Sel> = groups
        .into_iter()
        .flat_map(|(_, list)| list)
        .filter_map(|k| match (k.edge, k.face, k.point, k.body.clone(), k.index) {
            (Some(at), _, _, Some(body), Some(index)) => Some(Sel::Edge { body, index, point: at.into() }),
            (_, Some(at), _, Some(body), Some(index)) => Some(Sel::Face { body, index, point: at.into() }),
            (_, _, Some(at), ..) => Some(Sel::Vertex { body: String::new(), point: at.into() }),
            _ => None,
        })
        .collect();
    if let Some(input) = d.inputs.first_mut() {
        input.items = items;
    }
    chips(&mut d, false);
    app.dialog = Some(d);
}

/// Handle the same events for the live host and headless lifecycle tests.
pub(crate) fn event(app: &mut SolveApp, d: &mut Dialog, event: WeldPanelEvent) -> bool {
    match event {
        WeldPanelEvent::Cancel => return false,
        WeldPanelEvent::Done | WeldPanelEvent::NewBead => {
            let result = request(d).and_then(|p| app.run("weld.create", p));
            match result {
                Ok(_) if event == WeldPanelEvent::Done => return false,
                Ok(_) => {
                    if let Kind::Weld(state) = &mut d.kind {
                        state.editing = None;
                        applied_again(app, state);
                    }
                    if let Some(input) = d.inputs.first_mut() {
                        input.items.clear();
                    }
                    d.error = None;
                }
                Err(error) => d.refuse(app, error),
            }
        }
        WeldPanelEvent::DefineSymbol => d.refuse(app, tr!(app, "ui.weld.create.symbol_unavailable").into()),
        WeldPanelEvent::Pick(_) | WeldPanelEvent::PickAgain(_) => app.set_status(tr!(app, "ui.weld.pick_in_view").to_string(), false),
        WeldPanelEvent::PicksChanged => chips(d, true),
        _ => {}
    }
    true
}

/// The shared tool host owns placement, keyboard routing, validation and actions.
pub(crate) fn rows(app: &mut SolveApp, d: &mut Dialog, host: &mut impl crate::dialogs::tool_body::ToolBody) {
    // A bead is drawn like a body but is none: a pick on a bead is dropped.
    let world = app.session.world_state().unwrap_or_default();
    if let Some(input) = d.inputs.first_mut() {
        input.items.retain(|sel| match sel {
            Sel::Face { body, .. } | Sel::Edge { body, .. } => world.body(body).is_some(),
            _ => true,
        });
    }
    chips(d, false);
    if let Kind::Weld(state) = &mut d.kind {
        if state.editing.is_none() {
            state.panel.number = next_number(app);
        }
        let requested = crate::weld_panel::show_body(host, &mut state.panel);
        event(app, d, requested);
    }
}

pub(crate) fn applied_again(app: &SolveApp, state: &mut WeldDialog) {
    state.panel.picks = Picks::default();
    state.panel.notices.clear();
    state.panel.number = next_number(app);
}

#[cfg(test)]
#[path = "dialogs_weld_tests.rs"]
mod tests;
