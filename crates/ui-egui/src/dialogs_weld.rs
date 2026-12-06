//! Adapter from the local weld editor to saved, undoable weld graphic commands.
use crate::{
    SolveApp,
    dialogs::{Dialog, Kind},
    weld_panel::{Face, Picks, WeldPanelEvent, WeldPanelState},
};
use crate::weld_panel::WeldType;
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::kernel::Body;
use solidcraft_engine::doc::{ModelBody, ModelState};
use std::sync::{Arc, Mutex, Weak};

#[derive(Clone, Debug, Default)]
pub struct WeldDialog {
    pub panel: WeldPanelState,
    /// The weld this panel edits (Edit Weld): OK replaces it, keeping its id and number.
    pub editing: Option<u64>,
    /// The type was chosen in the panel (or is the edited weld's): clicks no longer choose it.
    pub type_chosen: bool,
    /// The type the clicks chose last, to see the panel choose another.
    told_type: Option<WeldType>,
    /// The picks the type was last told from.
    told_from: String,
    /// The request the preview was last built for.
    previewed: String,
    /// The bead the panel would place, drawn in the view while it is open.
    pub(crate) preview: Preview,
    /// Work on the clicks running off the window thread, so the panel never waits for it.
    jobs: Jobs,
    /// Why the preview has no bead: shown in red at the top of the panel (not as the dialog's
    /// refusal, which scrolls the panel down to itself each time it changes).
    pub(crate) why: Option<String>,
}

/// A result coming from another thread: empty until it is done.
type Slot<T> = Arc<Mutex<Option<T>>>;

/// The work running for the panel, each with the clicks or request it was started for: the type
/// the clicks mean, and the preview's beads.
#[derive(Clone, Default)]
struct Jobs {
    tell: Option<(String, Slot<Option<&'static str>>)>,
    build: Option<(String, Slot<Result<Vec<Body>, String>>)>,
}

impl std::fmt::Debug for Jobs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Jobs")
    }
}

/// `work` on its own thread (in place where there are none: the web build, tests).
fn off_thread<T: Send + 'static, F: FnOnce() -> T + Send + 'static>(work: F) -> Slot<T> {
    let slot: Slot<T> = Arc::new(Mutex::new(None));
    let held = Arc::new(Mutex::new(Some(work)));
    let run = |held: &Mutex<Option<F>>, slot: &Mutex<Option<T>>| {
        let work = held.lock().ok().and_then(|mut w| w.take());
        if let Some(work) = work {
            let out = work();
            if let Ok(mut s) = slot.lock() {
                *s = Some(out);
            }
        }
    };
    #[cfg(not(test))]
    {
        let (h, s) = (held.clone(), slot.clone());
        if std::thread::Builder::new().name("weld-preview".into()).spawn(move || run(&h, &s)).is_ok() {
            return slot;
        }
    }
    run(&held, &slot);
    slot
}

/// The result in `slot`, once there.
fn take<T>(slot: &Slot<T>) -> Option<T> {
    slot.lock().ok().and_then(|mut s| s.take())
}

/// The beads of the weld the panel would place, shared with the view.
#[derive(Clone, Default)]
pub(crate) struct Preview(Arc<Mutex<PreviewBeads>>);

#[derive(Default)]
struct PreviewBeads {
    beads: Vec<ModelBody>,
    /// A spot not clicked yet, under the pointer: a disc of its diameter, and where it is.
    ghost: Option<ModelBody>,
    ghost_at: String,
    /// Counts the changes of `beads` and `ghost`.
    generation: u64,
    /// The world last drawn with them: the world, the generation, the world with the beads.
    shown: Option<(Weak<ModelState>, u64, Arc<ModelState>)>,
}

impl std::fmt::Debug for Preview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Preview")
    }
}

/// The preview's colour: ghost white with a tint of weld blue (placed beads are weld blue).
const PREVIEW_WHITE: [f32; 3] = [0.72, 0.83, 1.0];

/// How much of the preview bead the view draws: a see-through ghost.
pub(crate) const PREVIEW_OPACITY: f64 = 0.5;

/// Whether the Weld panel is open (a double click on a placed bead then opens that weld instead).
pub(crate) fn is_open(app: &SolveApp) -> bool {
    matches!(app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Weld(_)))
}

/// Whether `name` is a bead of the open Weld panel's preview ("W1 preview 1").
pub(crate) fn is_preview(app: &SolveApp, name: &str) -> bool {
    name.contains(" preview ") && matches!(app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Weld(_)))
}

/// `world` with the bead the open Weld panel would place, if it has one.
pub(crate) fn with_preview(app: &SolveApp, world: Arc<ModelState>) -> Arc<ModelState> {
    let Some(Kind::Weld(state)) = app.dialog.as_ref().map(|d| &d.kind) else { return world };
    let Ok(mut held) = state.preview.0.lock() else { return world };
    if held.beads.is_empty() && held.ghost.is_none() {
        return world;
    }
    if let Some((w, generation, shown)) = &held.shown
        && *generation == held.generation
        && w.upgrade().is_some_and(|w| Arc::ptr_eq(&w, &world))
    {
        return shown.clone();
    }
    let mut st = (*world).clone();
    st.bodies.extend(held.beads.iter().cloned());
    st.bodies.extend(held.ghost.iter().cloned());
    let shown = Arc::new(st);
    held.shown = Some((Arc::downgrade(&world), held.generation, shown.clone()));
    shown
}

/// The weld type a name in weld.create stands for.
fn type_named(name: &str) -> Option<WeldType> {
    crate::weld_panel::TYPES.iter().find(|t| t.label.strip_prefix("ui.weld.type.") == Some(name)).map(|t| t.weld_type)
}

/// The weld type the clicks mean, told on another thread from the model `world`
/// ([`solidcraft_engine::doc::weld_build::weld_type_for`]): the joint the clicked faces or edges
/// name, a fillet round a rod, a plug from a hole's wall. Only points clicked: a spot weld.
fn start_telling(world: Arc<ModelState>, items: &[Sel]) -> Option<Slot<Option<&'static str>>> {
    let picks: Vec<(String, usize, bool, [f64; 3])> = items
        .iter()
        .filter_map(|sel| match sel {
            Sel::Face { body, index, point } => Some((body.clone(), *index, false, [point.x, point.y, point.z])),
            Sel::Edge { body, index, point } => Some((body.clone(), *index, true, [point.x, point.y, point.z])),
            _ => None,
        })
        .collect();
    if picks.is_empty() {
        let points = items.iter().any(|s| matches!(s, Sel::Vertex { .. }));
        return points.then(|| Arc::new(Mutex::new(Some(Some("spot")))));
    }
    Some(off_thread(move || {
        let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
        let picks: Vec<(&str, usize, bool, [f64; 3])> = picks.iter().map(|(n, i, e, p)| (n.as_str(), *i, *e, *p)).collect();
        solidcraft_engine::doc::weld_build::weld_type_for(&parts, &picks)
    }))
}

/// Show `built` as the preview: its beads ghost white in the view, or why the weld cannot be
/// placed in red under the panel.
fn show_preview(state: &mut WeldDialog, built: Result<Vec<Body>, String>) {
    let beads = match built {
        Ok(beads) => {
            state.why = None;
            beads
        }
        Err(why) => {
            state.why = Some(why);
            Vec::new()
        }
    };
    if let Ok(mut held) = state.preview.0.lock() {
        held.beads = beads
            .into_iter()
            .enumerate()
            .map(|(k, bead)| ModelBody::new(format!("{} preview {}", state.panel.number, k + 1), bead.with_color(Some(PREVIEW_WHITE)), 0))
            .collect();
        held.generation = held.generation.wrapping_add(1);
        held.shown = None;
    }
}

/// As the picks change: the type they mean, unless one was chosen in the panel (before or after
/// the clicks); then the bead the panel would place, drawn as its preview, or why it cannot be
/// placed, shown in red. Both are worked out off the window thread; true while they still run.
fn follow_picks(app: &mut SolveApp, d: &mut Dialog) -> bool {
    let items: Vec<Sel> = d.inputs.first().map(|i| i.items.clone()).unwrap_or_default();
    let Kind::Weld(state) = &mut d.kind else { return false };
    if state.editing.is_some() {
        state.type_chosen = true;
    }
    if state.told_type.is_some_and(|t| t != state.panel.weld_type) {
        state.type_chosen = true;
    }
    let from = format!("{items:?}");
    if !state.type_chosen && from != state.told_from {
        state.told_from = from.clone();
        state.jobs.tell = app.session.world_state().ok().and_then(|world| start_telling(world, &items)).map(|slot| (from, slot));
    }
    let told = state.jobs.tell.as_ref().and_then(|(key, slot)| take(slot).map(|t| (key.clone(), t)));
    if let Some((key, told)) = told {
        state.jobs.tell = None;
        if key == state.told_from
            && !state.type_chosen
            && let Some(kind) = told.and_then(type_named)
        {
            state.panel.pick_type(kind);
            state.told_type = Some(kind);
        }
    }
    if state.jobs.tell.is_some() {
        // the preview waits for the type
        return true;
    }
    let Ok(p) = request(d) else { return false };
    let shown = items.clone();
    // a spot follows the pointer before it is clicked: a ghost disc of its diameter on the face
    // under the pointer, made at once (no weld is built for it, so it never lags); the spots
    // already clicked are the built preview
    let hover = match (&d.kind, &app.viewport.hover) {
        (Kind::Weld(state), Some(crate::viewport::Hit::Face { body, index, point })) if state.panel.weld_type == WeldType::Spot => {
            let snap = |v: f64| (v * 4.0).round() / 4.0;
            let across = crate::ui_kit::parse_number(&state.panel.size.d).filter(|v| *v > 0.0).unwrap_or(5.0);
            // the snapped point only says when to redraw: the disc sits at the point on the face
            Some((body.clone(), *index, [snap(point.x), snap(point.y), snap(point.z)], across, [point.x, point.y, point.z]))
        }
        _ => None,
    };
    let hover_at = hover.as_ref().map(|(body, index, at, across, _)| format!("{body} {index} {at:?} {across}")).unwrap_or_default();
    if let Kind::Weld(state) = &d.kind
        && let Ok(mut held) = state.preview.0.lock()
        && held.ghost_at != hover_at
    {
        let ghost = hover.and_then(|(body, index, _, across, at)| {
            let world = app.session.world_state().ok()?;
            let part = world.body(&body)?;
            let normal = part.body.face_normal_at(index, at.into()).ok().flatten()?;
            let disc = solidcraft_engine::doc::kernel::cylinder(at.into(), normal, across / 2.0, 0.3).ok()?;
            Some(ModelBody::new(format!("{} preview spot", state.panel.number), disc.with_color(Some(PREVIEW_WHITE)), 0))
        });
        held.ghost = ghost;
        held.ghost_at = hover_at;
        held.generation = held.generation.wrapping_add(1);
        held.shown = None;
    }
    let key = p.to_string();
    let Kind::Weld(state) = &mut d.kind else { return false };
    // one preview is worked out at a time: a newer one starts when the one running is done
    let waiting = key != state.previewed && state.jobs.build.is_some();
    if key != state.previewed && state.jobs.build.is_none() {
        state.previewed = key.clone();
        let plan = if shown.is_empty() { Ok(None) } else { app.session.weld_preview_plan(&p) };
        match plan {
            Ok(Some((settings, world))) => {
                state.jobs.build = Some((key, off_thread(move || solidcraft_engine::weld_beads::build_weld_preview(&settings, &world))));
            }
            Ok(None) => show_preview(state, Ok(Vec::new())),
            Err(why) => show_preview(state, Err(why)),
        }
    }
    let built = state.jobs.build.as_ref().and_then(|(key, slot)| take(slot).map(|b| (key.clone(), b)));
    if let Some((key, built)) = built {
        state.jobs.build = None;
        if key == state.previewed {
            show_preview(state, built);
        }
    }
    state.jobs.build.is_some() || waiting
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
        // the type the panel opens with counts as told: choosing another before clicking keeps it
        state.told_type = Some(state.panel.weld_type);
        // The faces, edges, vertices and sketch points picked in the view are the weld's picks;
        // each click on a face is a place of its own (a seam's corners, spots on one sheet).
        use crate::selection::{EDGES, FACES, POINTS, SelInput, VERTICES};
        (Kind::Weld(Box::new(state)), vec![SelInput::new("Weld picks", FACES | EDGES | VERTICES | POINTS, true).places()])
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
    // blended toes with an overlap of 0 are the plain convex face
    let no_overlap = crate::ui_kit::parse_number(&p.overlap).is_some_and(|v| v <= 0.0);
    let face = if p.blend_toes && no_overlap { Face::Convex } else { p.face };
    let mut result = json!({
        "weld_type":weld_type, "picks":{}, "size":size,
        "symbol_standard":p.symbol_standard,
        "groove":solidcraft_engine::doc::weld::GROOVES.get(p.groove).copied().unwrap_or("v"),
        "penetration":if p.partial_penetration {"partial"} else {"full"},
        "root":root,
        "tack_mode":tack_mode,
        "root_gap":(!p.root_gap.trim().is_empty()).then_some(&p.root_gap),
        "add_fillet":p.add_fillet,
        "face":match face {Face::Standard=>"standard",Face::Flat=>"flat",Face::Convex=>"convex",Face::Concave=>"concave"},
        "size_by_leg":p.size_by_leg,
        "blend_toes":p.blend_toes && !no_overlap,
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
        "overlap":(!p.overlap.trim().is_empty() && !no_overlap).then_some(&p.overlap),
        "symbol":crate::weld_panel::symbol::record(p).ok()
    });
    if let Some(object) = result.as_object_mut() {
        object.retain(|key, value| key == "symbol" || !value.is_null());
    }
    Ok(result)
}

/// The pass layout as typed, root first: one number is that many layers of one pass each,
/// stacked up through the groove ("3"); a list is the passes in each layer ("1, 2, 3"). Empty:
/// none given (one pass).
fn passes(p: &WeldPanelState) -> Result<Option<Vec<u32>>, String> {
    if !p.passes_shown || p.passes_layout.trim().is_empty() {
        return Ok(None);
    }
    let typed = p
        .passes_layout
        .split([',', ' ', ';'])
        .filter(|t| !t.is_empty())
        .map(|t| t.parse::<u32>().ok().filter(|&n| n > 0))
        .collect::<Option<Vec<u32>>>()
        .ok_or_else(|| tr!("ui.weld.passes_layout.invalid").to_string())?;
    let layers = if let [layers] = typed[..] { Some(layers) } else { None };
    Ok(Some(match layers {
        Some(layers) => vec![1; layers.min(20) as usize],
        None => typed,
    }))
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
pub(crate) fn request(d: &Dialog) -> Result<Value, String> {
    let Kind::Weld(state) = &d.kind else { return Err(tr!("ui.weld.create.invalid_type").into()) };
    let mut p = params(state)?;
    // a size box left empty takes the type's basic size (as weld.create does for a weld with no
    // sizes at all), so a weld builds before any size is typed
    let basic: &[(&str, f64)] = match state.panel.weld_type {
        WeldType::Fillet => &[("a", 3.0)],
        WeldType::Butt => &[],
        WeldType::Edge | WeldType::Seam => &[("w", 6.0)],
        WeldType::Plug => &[],
        WeldType::Spot | WeldType::Stud => &[("d", 5.0)],
        WeldType::Surfacing => &[("t", 2.0)],
        WeldType::Tack => match state.panel.tack_mode {
            1 => &[("l", 5.0), ("n", 4.0)],
            2 => &[("l", 5.0)],
            _ => &[("l", 5.0), ("e", 40.0)],
        },
    };
    if let Some(size) = p.get_mut("size").and_then(Value::as_object_mut) {
        let sized = state.panel.weld_type == WeldType::Fillet && ["a", "z", "z1", "z2"].iter().any(|k| size.contains_key(*k));
        for (key, value) in basic {
            if !sized && !size.contains_key(*key) {
                size.insert((*key).into(), json!(value));
            }
        }
        // partial penetration with no depth typed yet: a basic depth, so the weld builds
        if state.panel.weld_type == WeldType::Butt && state.panel.partial_penetration && !size.contains_key("s") {
            size.insert("s".into(), json!(3.0));
        }
        // one unequal leg typed: the weld needs a or z for the other
        if state.panel.weld_type == WeldType::Fillet && !size.contains_key("a") && !size.contains_key("z") && size.contains_key("z1") != size.contains_key("z2") {
            size.insert("a".into(), json!(3.0));
        }
    }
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
        // a face clicked again is taken out, where the weld does not take places on one face
        let places = matches!(&d.kind, Kind::Weld(state) if matches!(state.panel.weld_type, WeldType::Spot | WeldType::Seam | WeldType::Surfacing));
        if !places
            && let Some(Sel::Face { body, index, .. }) = input.items.last().cloned()
            && let Some(earlier) = input.items[..input.items.len() - 1]
                .iter()
                .position(|s| matches!(s, Sel::Face { body: b, index: i, .. } if *b == body && *i == index))
        {
            input.items.pop();
            input.items.remove(earlier);
        }
        // a sketch point picked is a fixed point where its sketch puts it now
        for sel in &mut input.items {
            let Sel::SketchPoint { id } = sel else { continue };
            let at = id.split_once(':').and_then(|(sketch, point)| {
                let sketch = sketch.parse::<u64>().ok()?;
                crate::primitive_placement::world_point(&app.session, &Sel::ExternalSketchPoint { sketch, id: point.to_string() })
            });
            if let Some(point) = at {
                *sel = Sel::Vertex { body: String::new(), point };
            }
        }
    }
    chips(d, false);
    // a stud picked by its own part (its foot edge or its side) takes its size from that part
    let stud_picked = d.inputs.first().and_then(|input| input.items.iter().find(|sel| matches!(sel, Sel::Face { .. } | Sel::Edge { .. }))).is_some_and(
        |sel| match sel {
            Sel::Edge { .. } => true,
            Sel::Face { body, index, .. } => world.body(body).is_some_and(|part| part.body.planar_face(*index).is_none()),
            _ => false,
        },
    );
    if let Kind::Weld(state) = &mut d.kind {
        state.panel.stud_picked = stud_picked;
    }
    if follow_picks(app, d) {
        // look again for the type or the preview's beads worked out off the window thread
        host.request_frame_after(std::time::Duration::from_millis(30));
    }
    chips(d, false);
    if let Kind::Weld(state) = &mut d.kind {
        if state.editing.is_none() {
            state.panel.number = next_number(app);
        }
        // why the weld cannot be placed yet, in red above the fields (never scrolls the panel)
        if let Some(why) = &state.why {
            host.show([crate::tool_form::Field::warning("weld_why", why)]);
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
