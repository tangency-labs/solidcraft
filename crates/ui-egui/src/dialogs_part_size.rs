//! Change a placed standard part through the existing, undoable `parts.resize` command.

use crate::dialogs::tool_body::ToolBody;
use crate::tool_form::Field;
use std::sync::Arc;

use serde_json::{Value, json};
use solidcraft_engine::{Sel, cmd::part_diameter_mm, doc::Document};

use crate::SolveApp;
use crate::dialogs::Kind;
use crate::dialogs_parts::Family;
use crate::selection::SelInput;

/// The active catalogue configuration belongs to the shared part, not its placements.
pub(crate) fn configuration(app: &SolveApp, component: u64) -> Option<String> {
    let part = app.session.doc.parts.get(&component)?;
    let size = part.size.trim();
    if size.is_empty() {
        return None;
    }
    Some(configuration_name(&part.family, size, part.length))
}

/// An inch family's length is in fractional inches (`1/2-13 UNC×2 in`), a metric one's in mm.
fn configuration_name(family: &str, size: &str, length: Option<f64>) -> String {
    match length.filter(|length| length.is_finite() && *length > 0.0) {
        Some(length) => match solidcraft_engine::cmd::part_length_label(family, length) {
            Some(label) => format!("{size}×{label}"),
            None => format!("{size}×{length}"),
        },
        None => size.to_owned(),
    }
}

pub(crate) fn browser_label(app: &SolveApp, component: u64, name: &str) -> String {
    match configuration(app, component) {
        Some(configuration) => format!("{name} [{configuration}]"),
        None => name.to_owned(),
    }
}

#[derive(Clone)]
pub struct Resize {
    pub component: u64,
    pub size: usize,
    /// The thread's pitch, as `dialogs_parts::Pt` counts them: 0 the coarse one.
    pub pitch: usize,
    pub length: Option<f64>,
    /// The text of a length typed in, while the Length list stands on its entry for one (#46591):
    /// `length` is then what it reads as, none while it is no length.
    typed_length: Option<String>,
    original_size: usize,
    original_pitch: usize,
    /// The part's thread is cut into its body, not cosmetic.
    pub modeled: bool,
    original_modeled: bool,
    family: Family,
    source: Arc<Document>,
}

impl std::fmt::Debug for Resize {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Resize")
            .field("component", &self.component)
            .field("family", &self.family.id)
            .field("size", &self.size)
            .field("length", &self.length)
            .finish_non_exhaustive()
    }
}

/// Resolve a whole definition, including bodies displayed through an occurrence path.
pub fn component_for_bodies(app: &SolveApp, bodies: &[String]) -> Option<u64> {
    component_for_bodies_where(app, bodies, |doc, c| doc.parts.contains_key(&c))
}

pub(crate) fn component_for_bodies_where(app: &SolveApp, bodies: &[String], wanted: impl Fn(&Document, u64) -> bool) -> Option<u64> {
    let state = crate::open_meshing::session_world(&app.session);
    let mut component = None;
    for name in bodies {
        let body = state.bodies.iter().find(|b| b.name == *name)?;
        let id = app.session.doc.model_body_component(body);
        if !wanted(&app.session.doc, id) || component.is_some_and(|c| c != id) {
            return None;
        }
        component = Some(id);
    }
    component
}

pub fn selected_component(app: &SolveApp) -> Option<u64> {
    selected_component_where(app, |doc, c| doc.parts.contains_key(&c))
}

/// The one component the selection stands for, if `wanted` accepts it.
pub fn selected_component_where(app: &SolveApp, wanted: impl Fn(&Document, u64) -> bool) -> Option<u64> {
    if !app.session.has_selection() {
        let [id] = app.tree.picked_components.as_slice() else { return None };
        return wanted(&app.session.doc, *id).then_some(*id);
    }
    let mut bodies = Vec::new();
    let mut component = None;
    for sel in &app.session.selected_items().unwrap_or_default() {
        match sel {
            Sel::Body { name } => bodies.push(name.clone()),
            Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. } => bodies.push(body.clone()),
            Sel::Occurrence { path } => {
                let id = app.session.occurrence_placement(path).ok()?.component;
                if !wanted(&app.session.doc, id) || component.is_some_and(|c| c != id) {
                    return None;
                }
                component = Some(id);
            }
            _ => return None,
        }
    }
    if !bodies.is_empty() {
        let id = component_for_bodies_where(app, &bodies, &wanted)?;
        if component.is_some_and(|c| c != id) {
            return None;
        }
        component = Some(id);
    }
    component
}

impl Resize {
    fn new(app: &SolveApp, component: u64) -> Option<Self> {
        let part = app.session.doc.parts.get(&component)?;
        let response = app.session.scratch().execute("parts.library", &json!({})).ok()?;
        let mut family = crate::dialogs_parts::families(&response).into_iter().find(|f| f.id == part.family)?;
        for (label, row) in &mut family.sizes {
            if let Some(diameter) = row.get("size").and_then(Value::as_f64) {
                *label = diameter.to_string();
            }
        }
        let fine = (0..family.sizes.len()).find_map(|size| {
            let count = crate::dialogs_parts::fine_pitches(&family, size).len();
            let named =
                |pitch: &usize| crate::dialogs_parts::pitched_size(&family, size, *pitch).is_some_and(|s| s.eq_ignore_ascii_case(part.size.trim()));
            (1..=count).find(named).map(|pitch| (size, pitch))
        });
        let coarse = || {
            family.sizes.iter().position(|(s, _)| match family.id.as_str() {
                "dowel_pin" | "dowel_pin_gost" | "shoulder_screw" | "wood_screw" => {
                    part_diameter_mm(&part.size).is_some_and(|v| part_diameter_mm(s) == Some(v))
                }
                "bearing" => s == part.size.trim(),
                _ => s.eq_ignore_ascii_case(&part.size),
            })
        };
        let (size, pitch) = fine.or_else(|| coarse().map(|size| (size, 0)))?;
        let modeled = part.thread.as_deref() == Some("modeled");
        Some(Self {
            component,
            size,
            pitch,
            original_size: size,
            original_pitch: pitch,
            length: part.length,
            typed_length: None,
            modeled,
            original_modeled: modeled,
            family,
            source: app.session.doc.clone(),
        })
    }

    fn current(&self, app: &SolveApp) -> Result<(), String> {
        if !Arc::ptr_eq(&self.source, &app.session.doc) || !app.session.doc.parts.contains_key(&self.component) {
            return Err("The design changed. Reopen Change Part Size for the component.".into());
        }
        Ok(())
    }

    fn lengths(&self) -> Option<Vec<f64>> {
        // A future library family may give each size its own lengths.
        let row = &self.family.sizes.get(self.size)?.1;
        let own = row.get("lengths").and_then(Value::as_array);
        let mut lengths: Vec<f64> = match own {
            Some(values) => values.iter().filter_map(|v| v.as_f64().or_else(|| v.get("length").and_then(Value::as_f64))).collect(),
            None => self.family.lengths.clone()?,
        };
        // A size with its own lengths takes only those: a length carried over from another size
        // (an M6 tee nut's 13.3 for an M8) is not one of them, and the list falls back to its first.
        // While a length is typed in, the part's own stays listed, not each one typed on the way.
        let current = if self.typed_length.is_some() { self.source.parts.get(&self.component).and_then(|part| part.length) } else { self.length };
        if let Some(current) = current.filter(|_| own.is_none() || self.size == self.original_size) {
            lengths.push(current);
        }
        lengths.retain(|l| l.is_finite() && *l > 0.0 && *l <= 2000.0);
        lengths.sort_by(f64::total_cmp);
        lengths.dedup();
        Some(lengths)
    }
}

pub fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    if !matches!(id, "parts.resize" | "weld.part.edit") {
        return None;
    }
    let component = selected_component(app)?;
    // (a weld-on part is changed together with its weld, in its own panel)
    crate::dialogs_weld_part::for_component(app, component)
        .or_else(|| Some((Kind::PartSize(Resize::new(app, component).filter(|_| id == "parts.resize")?), vec![])))
}

/// Change Part Size has no standard part to work on: say what it takes, not the command's
/// "`component` must be an id or a name" (#8735).
pub(crate) fn needs_a_part(app: &mut SolveApp) {
    let hint = tr!(app, "ui.part_size_needs_a_part").to_owned();
    app.set_status(hint, true);
}

/// Select the context menu's exact target before using the normal command-start lifecycle.
pub fn open(app: &mut SolveApp, component: u64) {
    if Resize::new(app, component).is_none() && crate::dialogs_weld_part::for_component(app, component).is_none() {
        needs_a_part(app);
        return;
    }
    app.session.clear_selection();
    app.tree.picked_components = vec![component];
    app.start("parts.resize");
}

/// A face of the body `body` double-clicked in the view: a weld-on part's panel opens, as from its row in the tree.
/// Whether it did.
pub(crate) fn double_click_weld_part(app: &mut SolveApp, body: &str) -> bool {
    let Some(component) = component_for_bodies_where(app, &[body.to_owned()], |doc, c| doc.weld_parts.contains_key(&c)) else { return false };
    // (the one double-clicked: all its places are changed from the history)
    let frames = app.session.doc.body_frames(&app.session.model.state());
    match frames.into_iter().find(|(name, ..)| name == body).and_then(|(_, _, path, _)| path.last().copied()) {
        Some(occurrence) => crate::dialogs_weld_part::open_one(app, component, occurrence),
        None => {
            open(app, component);
            true
        }
    }
}

pub fn rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut Resize) -> bool {
    let family = format!("{} ({})", crate::dialogs_parts::family_name(&k.family), k.family.standard);
    host.show([Field::value("family", "Type", &family)]);
    let sizes: Vec<&str> = k.family.sizes.iter().map(|s| s.0.as_str()).collect();
    let shown = k.size;
    host.show([Field::choice("part_resize_size", "Size", &mut k.size, &sizes)]);
    if k.size != shown {
        k.pitch = 0;
    }
    let pitches = crate::dialogs_parts::pitch_labels(&k.family, k.size);
    if !pitches.is_empty() {
        let pitches: Vec<&str> = pitches.iter().map(String::as_str).collect();
        host.show([Field::choice("part_resize_pitch", tr!("parts.dimension.pitch"), &mut k.pitch, &pitches)]);
    }
    if let Some(lengths) = k.lengths() {
        // After the listed lengths comes one more entry, for a length typed in, as in Insert Part (#46591).
        let other = crate::dialogs_parts::takes_typed_length(&k.family, k.size).then(|| tr!("parts.length_other"));
        let listed = || k.length.and_then(|l| lengths.iter().position(|x| *x == l)).unwrap_or(0);
        let mut index = if k.typed_length.is_some() && other.is_some() { lengths.len() } else { listed() };
        let labels: Vec<String> = lengths.iter().map(|l| crate::dialogs_parts::length_label(app, &k.family.id, *l)).collect();
        let labels: Vec<&str> = labels.iter().map(String::as_str).chain(other).collect();
        host.show([Field::choice("part_resize_length", "Length", &mut index, &labels)]);
        if other.is_some() && index == lengths.len() {
            let scale = crate::prefs::unit_scale(&app.session.doc.units).0;
            let hint = if k.family.system == "inch" { "10 in" } else { "150 mm" };
            let text = k.typed_length.get_or_insert_default();
            host.show([Field::text("part_resize_length_typed", tr!("parts.length_typed"), text, hint)]);
            k.length = crate::dialogs_parts::typed_length_mm(&k.family, text, scale);
            if k.length.is_none() && !text.trim().is_empty() {
                host.show([Field::error_status("part_resize_length_unread", tr!("parts.length_unread"))]);
            }
        } else {
            k.typed_length = None;
            k.length = lengths.get(index).copied();
        }
    }
    host.show(crate::dialogs_parts::thread_fields(&k.family, &mut k.modeled));
    if let Some(size) = crate::dialogs_parts::pitched_size(&k.family, k.size, k.pitch) {
        host.show([Field::value("configuration", "Configuration", &configuration_name(&k.family.id, &size, k.length))]);
    }
    host.show([Field::hint("part_size_shared", tr!("ui.part_size_shared"))]);
    false
}

/// The live preview's commands: a modelled thread takes seconds to cut, so a resize that would
/// cut one, asked for or kept from the part as it is, shows a cosmetic thread; OK cuts it.
pub(crate) fn preview(k: &Resize, cmds: &mut [(String, Value)]) {
    for (id, p) in cmds {
        let modeled = match p.get("thread") {
            Some(thread) => thread.as_str() == Some("modeled"),
            None => k.original_modeled,
        };
        if id == "parts.resize"
            && modeled
            && let Value::Object(m) = p
        {
            m.insert("thread".into(), json!("cosmetic"));
        }
    }
}

pub fn commands(app: &SolveApp, k: &Resize) -> Result<Vec<(String, Value)>, String> {
    k.current(app)?;
    let size = crate::dialogs_parts::pitched_size(&k.family, k.size, k.pitch).ok_or("Pick a part size")?;
    if k.typed_length.is_some() && k.length.is_none() {
        return Err(tr!("parts.length_unread").to_string());
    }
    let mut params = json!({"component":k.component,"size":size});
    if let Some(length) = k.length {
        if !length.is_finite() || length <= 0.0 || length > 2000.0 {
            return Err("Part length must be greater than zero and at most 2000 mm".into());
        }
        params["length"] = json!(length);
    }
    if k.modeled != k.original_modeled {
        params["thread"] = json!(if k.modeled { "modeled" } else { "cosmetic" });
    } else if k.size == k.original_size && k.pitch == k.original_pitch && k.source.parts.get(&k.component).is_some_and(|part| part.length == k.length)
    {
        return Ok(Vec::new());
    }
    Ok(vec![("parts.resize".into(), params)])
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::context_menu::{self, Target};
    use cad_values::Vec3;
    use solidcraft_engine::Session;
    use solidcraft_engine::geom::MeshGeom;

    /// The placements as they are after a resize (#24143): the ones named `{from}:{n}` follow the part's
    /// default name to `{to}:{n}`; everything else about them is as it was.
    fn renamed(occurrences: &[solidcraft_engine::doc::Occurrence], from: &str, to: &str) -> Vec<solidcraft_engine::doc::Occurrence> {
        let mut out = occurrences.to_vec();
        for o in &mut out {
            let n = o.name.strip_prefix(from).and_then(|r| r.strip_prefix(':')).filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
            if let Some(n) = n.map(str::to_string) {
                o.name = format!("{to}:{n}");
            }
        }
        out
    }

    fn part(family: &str, size: &str, length: Option<f64>) -> (SolveApp, u64) {
        let mut app = SolveApp::new(Session::default(), crate::Services::default());
        let mut p = json!({"family":family,"size":size,"point":[10,20,30]});
        if let Some(length) = length {
            p["length"] = json!(length);
        }
        let id = app.run("parts.insert", p).unwrap()["component"].as_u64().unwrap();
        (app, id)
    }

    fn menu(app: &mut SolveApp, target: Target) {
        let items = context_menu::items(app, &target);
        let item = items.iter().find(|i| i.id == "parts.resize").expect("Change Part Size in context menu");
        context_menu::run_item(app, item, egui::Pos2::ZERO);
    }

    /// A weld-on part is changed in its own panel, with its weld: from its menu, by a double click on it in the view and
    /// from the command search; the ribbon opens the same panel for a new one.
    #[test]
    fn a_weld_on_part_opens_its_own_panel_w913() {
        let mut app = SolveApp::new(Session::default(), crate::Services::default());
        app.run("solid.box", json!({"length": 80, "width": 40, "height": 8, "corner": [-40, -20, -8], "body_name": "Plate"})).unwrap();
        let placed = app.run("weld.part.place", json!({"kind": "stud_pt", "size": "M8", "length": 20, "at": [[0, 0, 0]]})).unwrap();
        let id = placed["component"].as_u64().unwrap();
        let editing = |app: &SolveApp| match app.dialog.as_ref().map(|d| &d.kind) {
            Some(Kind::WeldPart(k)) => k.editing,
            _ => panic!("not the panel of weld-on parts"),
        };
        menu(&mut app, Target::Component { id });
        assert_eq!(editing(&app), Some(id));
        crate::dialogs::cancel(&mut app);

        let body = app.session.world_state().unwrap().bodies.iter().find(|b| app.session.doc.model_body_component(b) == id).unwrap().name.clone();
        assert!(!double_click_weld_part(&mut app, "Plate") && app.dialog.is_none());
        assert!(double_click_weld_part(&mut app, &body));
        assert_eq!(editing(&app), Some(id));
        crate::dialogs::cancel(&mut app);

        app.start("weld.part.edit");
        assert_eq!(editing(&app), Some(id), "the part still selected");
        crate::dialogs::cancel(&mut app);
        app.session.clear_selection();
        app.tree.picked_components.clear();
        app.start("weld.part.edit");
        assert!(app.dialog.is_none(), "no part selected");
        app.start("weld.part.place");
        assert_eq!(editing(&app), None);
    }

    fn editor(app: &SolveApp) -> &Resize {
        let Kind::PartSize(k) = &app.dialog.as_ref().unwrap().kind else { panic!("not a part-size dialog") };
        k
    }

    fn change(app: &mut SolveApp, size: &str, length: Option<f64>) {
        let Kind::PartSize(k) = &mut app.dialog.as_mut().unwrap().kind else { panic!("not a part-size dialog") };
        k.size = k.family.sizes.iter().position(|(s, _)| s == size).unwrap();
        k.length = length;
    }

    fn apply(app: &mut SolveApp) {
        let commands = crate::dialogs::apply_commands(app, app.dialog.as_ref().unwrap()).unwrap();
        for (id, params) in commands {
            app.run(&id, params).unwrap();
        }
        crate::dialogs::cancel(app);
    }

    /// The Modeled thread checkbox starts on how the part was made, and a change of it alone
    /// reaches `parts.resize`; leaving everything as it was runs nothing.
    #[test]
    fn the_modeled_thread_checkbox_changes_a_placed_part() {
        let (mut app, id) = part("hex_nut", "M6", None);
        open(&mut app, id);
        assert!(!editor(&app).modeled);
        assert!(crate::dialogs::apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap().is_empty());
        let Kind::PartSize(k) = &mut app.dialog.as_mut().unwrap().kind else { panic!("not a part-size dialog") };
        k.modeled = true;
        let commands = crate::dialogs::apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
        assert_eq!(commands[0].1["thread"], "modeled", "{commands:?}");
        apply(&mut app);
        assert_eq!(app.session.doc.parts.get(&id).and_then(|p| p.thread.clone()).as_deref(), Some("modeled"));
        open(&mut app, id);
        assert!(editor(&app).modeled, "it reopens on the thread the part has");
        let Kind::PartSize(k) = &mut app.dialog.as_mut().unwrap().kind else { panic!("not a part-size dialog") };
        k.modeled = false;
        let commands = crate::dialogs::apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
        assert_eq!(commands[0].1["thread"], "cosmetic", "{commands:?}");
    }

    /// #42212: Change Part Size opens on the pitch a part has and changes it alone, keeping the length.
    #[test]
    fn change_part_size_shows_and_changes_the_pitch() {
        let (mut app, id) = part("hex_bolt", "M10x1", Some(40.0));
        assert_eq!(configuration(&app, id).as_deref(), Some("M10x1×40"));
        open(&mut app, id);
        let k = editor(&app);
        assert_eq!((k.family.sizes[k.size].0.as_str(), k.pitch, k.length), ("M10", 2, Some(40.0)));
        assert!(crate::dialogs::apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap().is_empty(), "nothing changed yet");
        let Kind::PartSize(k) = &mut app.dialog.as_mut().unwrap().kind else { panic!("not a part-size dialog") };
        k.pitch = 0;
        apply(&mut app);
        let saved = &app.session.doc.parts[&id];
        assert_eq!((saved.size.as_str(), saved.length), ("M10", Some(40.0)));
    }

    /// Choose `option` in the Length list as a person would. The list opens where its chosen entry is, and
    /// the entry for a typed length is below the view while a short length is chosen (and the other way
    /// round), so the mouse wheel turns the list to that end first.
    fn choose_length(h: &mut crate::scenario::Harness, option: &str) {
        let other = tr!("parts.length_other");
        let first = editor(&h.app).lengths().unwrap()[0];
        let first = crate::dialogs_parts::length_label(&h.app, "socket_head_cap_screw", first);
        let (shown, delta) = if editor(&h.app).typed_length.is_some() { (other, 10000.0) } else { (first.as_str(), -10000.0) };
        h.step(&json!({"click": {"handle": "dialog:Length"}})).unwrap();
        h.frames(2);
        if (option == other) != (shown == other) {
            let over = crate::scenario::handle_at(&format!("dialog:Length:{shown}")).expect("an entry in the open list");
            h.call("ui.scroll", json!({"x": over.x, "y": over.y, "delta": delta}));
            h.frames(60);
        }
        h.step(&json!({"click": {"handle": format!("dialog:Length:{option}")}})).unwrap();
        h.frames(3);
    }

    /// #46591: the Length list ends with an entry for a typed length, as in Insert Part. Nothing is applied
    /// while the text is no length, and a listed length picked afterwards puts the typed one aside.
    #[test]
    fn change_part_size_takes_a_typed_length() {
        let (app, id) = part("socket_head_cap_screw", "M6", Some(20.0));
        let mut h = crate::scenario::Harness::new();
        *h.app = app;
        h.app.home.open = false;
        open(&mut h.app, id);
        h.frames(3);
        let length = |h: &crate::scenario::Harness| {
            let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap())?;
            Ok::<_, String>(commands.first().map(|(_, p)| p["length"].clone()))
        };
        let write = |h: &mut crate::scenario::Harness, text: &str| {
            let Kind::PartSize(k) = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("not a part-size dialog") };
            *k.typed_length.as_mut().expect("the field for a typed length") = text.into();
            h.frames(3);
        };
        assert_eq!(length(&h), Ok(None), "nothing changed yet");
        choose_length(&mut h, tr!("parts.length_other"));
        for text in ["", "long", "0 mm", "2001 mm"] {
            write(&mut h, text);
            assert_eq!(length(&h), Err(tr!("parts.length_unread").to_string()), "{text:?}");
        }
        for (text, mm) in [("37", 37.0), ("2 in", 50.8), ("33.5 mm", 33.5)] {
            write(&mut h, text);
            assert_eq!(length(&h), Ok(Some(json!(mm))), "{text:?}");
        }
        let listed = editor(&h.app).lengths().unwrap();
        assert!(listed.contains(&20.0) && !listed.contains(&33.5), "the part's own length stays listed: {listed:?}");
        let label = crate::dialogs_parts::length_label(&h.app, "socket_head_cap_screw", 25.0);
        choose_length(&mut h, &label);
        assert_eq!(length(&h), Ok(Some(json!(25.0))));
        assert!(editor(&h.app).typed_length.is_none());
        choose_length(&mut h, tr!("parts.length_other"));
        write(&mut h, "33.5");
        apply(&mut h.app);
        assert_eq!(configuration(&h.app, id).as_deref(), Some("M6×33.5"));
        // It opens again on that length, which the list has.
        open(&mut h.app, id);
        h.frames(3);
        assert_eq!(length(&h), Ok(None));
        // A tee nut comes in its own heights only.
        let (app, id) = part("tee_nut", "M6", None);
        let k = Resize::new(&app, id).unwrap();
        assert!(!crate::dialogs_parts::takes_typed_length(&k.family, k.size));
    }

    /// A part with a modelled thread previews a new size with a cosmetic thread, though the
    /// command leaves `thread` out; OK's command still leaves it out, so the thread stays modelled.
    #[test]
    fn a_resize_preview_of_a_modeled_part_stays_cosmetic() {
        let (mut app, id) = part("hex_nut", "M6", None);
        app.run("parts.resize", json!({"component": id, "thread": "modeled"})).unwrap();
        open(&mut app, id);
        let Kind::PartSize(k) = &mut app.dialog.as_mut().unwrap().kind else { panic!("not a part-size dialog") };
        k.size += 1;
        let preview = crate::dialogs::preview_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
        assert_eq!(preview[0].1["thread"], "cosmetic", "{preview:?}");
        let commands = crate::dialogs::apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
        assert!(commands[0].1.get("thread").is_none(), "{commands:?}");
    }

    #[test]
    fn part_size_browser_configuration_edits_the_same_part_and_follows_history_and_reopen() {
        let (mut app, component) = part("socket_head_cap_screw", "M6", Some(20.0));
        let first = app.session.doc.occurrence_of(component).unwrap().id;
        let second = app.run("occurrence.copy", json!({"occurrence":first,"translate":[40,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
        app.run("joint.create", json!({"name":"Seat","type":"rigid","a":{"occurrence":0,"point":[0,0,0]},"b":{"occurrence":first,"point":[0,0,0]}}))
            .unwrap();
        let occurrences = app.session.doc.occurrences.clone();
        let joints = app.session.doc.assembly.joints.clone();
        let before = app.session.doc.clone();
        let undo = app.session.undo.len();
        let mut h = crate::scenario::Harness::new();
        *h.app = app;
        h.app.home.open = false;
        for id in [first, second] {
            h.app.tree.collapsed.insert(format!("o:{id}"));
        }
        h.frames(3);
        assert_eq!(crate::browser::drawn_rows().iter().filter(|(label, _, _, _)| label.ends_with("[M6×20]")).count(), 2);
        let at = h.call("ui.at", json!({"handle":format!("row:occurrence:{second}")}));
        let at = at["result"].as_array().unwrap();
        h.call("ui.click", json!({"x":at[0],"y":at[1],"double":true}));
        assert_eq!(editor(&h.app).component, component);
        assert_eq!(h.app.session.doc, before, "opening configuration is not a model edit");
        assert_eq!(h.app.session.undo.len(), undo);
        crate::dialogs::cancel(&mut h.app);
        h.frames(2);
        let at = h.call("ui.at", json!({"handle":format!("activate:occurrence:{second}")}));
        let at = at["result"].as_array().unwrap();
        h.call("ui.click", json!({"x":at[0],"y":at[1]}));
        assert!(h.app.dialog.is_none());
        assert_eq!(h.app.session.active_occurrence_path, Some(vec![second]));
        let items = context_menu::items(&h.app, &Target::Occurrence { path: vec![second] });
        let edit = items.iter().find(|item| item.id == "parts.resize").unwrap();
        assert_eq!(edit.label, "Edit");
        context_menu::run_item(&mut h.app, edit, egui::Pos2::ZERO);
        change(&mut h.app, "M8", Some(25.0));
        apply(&mut h.app);
        h.frames(3);
        assert_eq!(crate::browser::drawn_rows().iter().filter(|(label, _, _, _)| label.ends_with("[M8×25]")).count(), 2);
        assert_eq!(h.app.session.doc.occurrences, renamed(&occurrences, "SHCS M6x20", "SHCS M8x25"));
        assert_eq!(h.app.session.doc.assembly.joints, joints);
        assert_eq!(h.app.session.undo.len(), undo + 1);
        assert_eq!(h.app.session.active_occurrence_path, Some(vec![second]));
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(3);
        assert_eq!(crate::browser::drawn_rows().iter().filter(|(label, _, _, _)| label.ends_with("[M6×20]")).count(), 2);
        h.app.run("edit.redo", json!({})).unwrap();
        assert_eq!(configuration(&h.app, component).as_deref(), Some("M8×25"));
        let file = std::env::temp_dir().join(format!("solidcraft-part-configuration-{}.solidcraft", std::process::id()));
        h.app.run("file.save", json!({"path":file})).unwrap();
        let mut reopened = Session::default();
        reopened.execute("doc.open", &json!({"path":file})).unwrap();
        let reopened = SolveApp::new(reopened, Default::default());
        assert_eq!(configuration(&reopened, component).as_deref(), Some("M8×25"));
        assert_eq!(reopened.session.doc.occurrences, renamed(&occurrences, "SHCS M6x20", "SHCS M8x25"));
        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_file(file.with_extension("solidcraft.bak"));
    }

    #[test]
    fn part_size_configuration_names_use_catalogue_dimensions_and_keep_ordinary_labels() {
        for (family, size, length, expected) in
            [("socket_head_cap_screw", "M6", Some(20.5), "M6×20.5"), ("hex_nut", "M8", None, "M8"), ("bearing", "608", None, "608")]
        {
            let (mut app, component) = part(family, size, length);
            app.run("document.units", json!({"units":"in"})).unwrap();
            assert_eq!(configuration(&app, component).as_deref(), Some(expected));
            assert_eq!(browser_label(&app, component, "Named placement"), format!("Named placement [{expected}]"));
            assert_eq!(browser_label(&app, 0, "Assembly"), "Assembly");
        }
    }

    #[test]
    fn part_size_prefills_actual_values_and_resizes_shared_occurrences_in_one_undo() {
        let (mut app, id) = part("socket_head_cap_screw", "M5", Some(20.5));
        app.run("occurrence.copy", json!({"component":id,"translate":[40,0,0]})).unwrap();
        let before = app.session.doc.clone();
        let undo = app.session.undo.len();
        let occurrences = before.occurrences.clone();
        menu(&mut app, Target::Component { id });
        let k = editor(&app);
        assert_eq!(k.family.sizes[k.size].0, "M5");
        assert_eq!(k.length, Some(20.5));
        assert!(k.lengths().unwrap().contains(&20.5), "keep non-catalogue lengths on opening");
        assert_eq!(app.session.undo.len(), undo);
        change(&mut app, "M6", Some(30.0));
        apply(&mut app);
        assert_eq!(app.session.doc.occurrences, renamed(&occurrences, "SHCS M5x20.5", "SHCS M6x30"));
        assert_eq!(app.session.doc.parts[&id].size, "M6");
        assert_eq!(app.session.doc.parts[&id].length, Some(30.0));
        assert_eq!(app.session.undo.len(), undo + 1);
        let after = app.session.doc.clone();
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(app.session.doc, before);
        app.run("edit.redo", json!({})).unwrap();
        assert_eq!(app.session.doc, after);
    }

    #[test]
    fn part_size_keeps_the_joint_and_placement_of_a_seated_screw() {
        let mut app = SolveApp::new(Session::default(), crate::Services::default());
        app.run("solid.box", json!({"length":40,"width":30,"height":10,"body_name":"Plate"})).unwrap();
        app.run("solid.hole", json!({"position":[20,15,10],"diameter":6.4})).unwrap();
        let out = app.run("parts.insert", json!({"family":"socket_head_cap_screw","size":"M6","length":20,"at":[23.2,15,10]})).unwrap();
        assert!(out["joint"].is_number());
        let id = out["component"].as_u64().unwrap();
        let joints = app.session.doc.assembly.joints.clone();
        let occurrences = app.session.doc.occurrences.clone();
        menu(&mut app, Target::Component { id });
        change(&mut app, "M8", Some(25.0));
        apply(&mut app);
        assert_eq!(app.session.doc.assembly.joints, joints);
        assert_eq!(app.session.doc.occurrences, renamed(&occurrences, "SHCS M6x20", "SHCS M8x25"));
        let state = app.session.world_state().unwrap();
        let body = state.bodies.iter().find(|b| app.session.doc.model_body_component(b) == id).unwrap();
        let bounds = body.mesh().bounds();
        assert!((bounds.max.z - 18.0).abs() < 1e-6 && (bounds.min.z + 15.0).abs() < 1e-6);
    }

    #[test]
    fn part_size_resolves_body_face_and_occurrence_contexts_and_rejects_mixed_targets() {
        let (mut app, id) = part("hex_nut", "M5", None);
        let body = app.session.world_state().unwrap().bodies.iter().find(|b| app.session.doc.model_body_component(b) == id).unwrap().name.clone();
        menu(&mut app, Target::Body { name: body.clone() });
        assert_eq!(editor(&app).component, id);
        crate::dialogs::cancel(&mut app);
        app.session.selection = vec![Sel::Face { body: body.clone(), index: 0, point: Vec3::ZERO }];
        menu(&mut app, Target::Viewport);
        assert_eq!(editor(&app).component, id);
        crate::dialogs::cancel(&mut app);
        let occurrence = app.session.doc.occurrence_of(id).unwrap().id;
        menu(&mut app, Target::Occurrence { path: vec![occurrence] });
        assert_eq!(editor(&app).component, id);
        assert!(component_for_bodies(&app, &["missing".into()]).is_none());
        app.session.selection = vec![Sel::Body { name: body }, Sel::Plane { name: "XY".into(), feature: None }];
        assert!(selected_component(&app).is_none());
        assert!(!context_menu::items(&app, &Target::Component { id: 0 }).iter().any(|i| i.id == "parts.resize"));
    }

    /// Change Part Size started with no standard part selected (nothing, or a plain body), as
    /// the command search starts it, says what it works on instead of the command's
    /// "`component` must be an id or a name"; Standard Parts opens the Insert Part dialog instead
    /// of doing nothing (#8735).
    #[test]
    fn part_size_without_a_part_explains_itself_and_standard_parts_opens_the_library() {
        let mut app = SolveApp::new(Session::default(), crate::Services::default());
        app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let body = crate::open_meshing::session_world(&app.session).bodies.first().map(|b| b.name.clone()).unwrap();
        for selection in [vec![], vec![Sel::Body { name: body }]] {
            app.session.selection = selection;
            app.status = None;
            let (doc, undo) = (app.session.doc.clone(), app.session.undo.len());
            app.start("parts.resize");
            assert!(app.dialog.is_none());
            let (text, _, error) = app.status.clone().expect("a status message");
            assert!(error);
            assert_eq!(text, tr!(app, "ui.part_size_needs_a_part"));
            // Nothing ran: the design and its history are as they were, and no message carries
            // the command's own error.
            assert_eq!(app.session.doc, doc);
            assert_eq!(app.session.undo.len(), undo);
            assert!(app.messages.iter().all(|m| !m.text.contains("must be an id or a name")));
        }
        app.session.selection.clear();
        // Standard Parts looks the library over first, and Insert Part opens on the part picked
        // there (`parts_gallery`).
        app.start("parts.library");
        assert!(app.parts_gallery.open, "the gallery, not the dialog, comes first");
        app.parts_gallery.open = false;
        app.parts_pick = Some(crate::parts_gallery::Pick { family: "hex_nut".into(), size: None, grade: None });
        app.start("parts.library");
        assert!(matches!(app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Part(_))));

        let (mut app, id) = part("hex_nut", "M5", None);
        // Run as a command (a script, an agent), Standard Parts still only lists the library.
        let listing = app.run("parts.library", json!({})).unwrap();
        assert!(listing.get("families").is_some() && app.dialog.is_none());
        // With a standard part picked, Change Part Size opens on it rather than saying it needs one.
        app.tree.picked_components = vec![id];
        app.start("parts.resize");
        assert_eq!(editor(&app).component, id);
    }

    #[test]
    fn part_size_cancel_and_preview_do_not_change_the_design_or_history() {
        let (mut app, id) = part("hex_bolt", "M6", Some(20.0));
        let before = app.session.doc.clone();
        let undo = app.session.undo.len();
        menu(&mut app, Target::Component { id });
        change(&mut app, "M8", Some(30.0));
        let commands = crate::dialogs::apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
        let mut scratch = app.session.scratch();
        scratch.execute(&commands[0].0, &commands[0].1).unwrap();
        assert_eq!(scratch.doc.parts[&id].size, "M8");
        crate::dialogs::cancel(&mut app);
        assert_eq!(app.session.doc, before);
        assert_eq!(app.session.undo.len(), undo);
    }

    #[test]
    fn part_size_refuses_stale_documents_and_invalid_values() {
        let (mut app, id) = part("socket_head_cap_screw", "M5", Some(20.0));
        let mut k = Resize::new(&app, id).unwrap();
        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY, 2001.0] {
            k.length = Some(bad);
            assert!(commands(&app, &k).is_err());
        }
        k.length = Some(20.0);
        k.size = usize::MAX;
        assert!(commands(&app, &k).is_err());
        let k = Resize::new(&app, id).unwrap();
        let (other, other_id) = part("hex_bolt", "M6", Some(20.0));
        assert_eq!(id, other_id, "same numeric id in another document");
        assert!(commands(&other, &k).is_err());
        app.run("document.units", json!({"units":"in"})).unwrap();
        assert!(commands(&app, &k).is_err());
    }

    #[test]
    fn part_size_round_trips_all_builtin_families_without_adding_a_length_to_rings() {
        for (family, size, length) in [
            ("socket_head_cap_screw", "M5", Some(20.0)),
            ("button_head_cap_screw", "M5", Some(20.0)),
            ("countersunk_socket_screw", "M5", Some(20.0)),
            ("socket_head_cap_screw_hexalobular", "M5", Some(20.0)),
            ("pan_head_screw_hexalobular", "M5", Some(20.0)),
            ("countersunk_screw_hexalobular", "M5", Some(20.0)),
            ("hex_bolt", "M5", Some(20.0)),
            ("hex_nut", "M5", None),
            ("washer", "M5", None),
            ("set_screw", "M5", Some(10.0)),
            ("dowel_pin", "6", Some(20.0)),
            ("bearing", "608", None),
            ("hex_bolt_gost", "M6", Some(20.0)),
            ("socket_head_cap_screw_gost", "M6", Some(20.0)),
            ("set_screw_gost", "M6", Some(10.0)),
            ("hex_nut_gost", "M6", None),
            ("hex_nut_thin_gost", "M6", None),
            ("washer_gost", "M6", None),
            ("washer_large_gost", "M6", None),
            ("dowel_pin_gost", "6", Some(20.0)),
            ("hex_nut_thin", "M6", None),
            ("coupling_nut", "M6", None),
            ("washer_large", "M6", None),
            ("washer_extra_large", "M6", None),
            ("hex_nut_flange", "M6", None),
            ("parallel_pin_unhardened", "2", Some(10.0)),
            ("hex_cap_screw_inch", "1/2-13 UNC", Some(2.0 * 25.4)),
            ("socket_head_cap_screw_inch", "#10-32 UNF", Some(0.5 * 25.4)),
            ("button_head_cap_screw_inch", "#10-32 UNF", Some(0.5 * 25.4)),
            ("countersunk_socket_screw_inch", "#10-32 UNF", Some(0.5 * 25.4)),
            ("set_screw_cup_inch", "#10-32 UNF", Some(0.25 * 25.4)),
            ("hex_nut_inch", "1/2-13 UNC", None),
            ("machine_screw_nut_inch", "#10-32 UNF", None),
            ("washer_sae", "1/2", None),
            ("washer_uss", "1/2", None),
            ("lock_washer_inch", "#10", None),
            ("wood_screw", "4", Some(30.0)),
            ("tee_nut", "M6", Some(13.3)),
        ] {
            let (app, id) = part(family, size, length);
            let k = Resize::new(&app, id).unwrap();
            assert_eq!(k.component, id);
            assert_eq!(k.family.sizes[k.size].0, size);
            assert_eq!(k.length, length);
            assert!(commands(&app, &k).unwrap().is_empty(), "confirming unchanged values does not rebuild");
        }
    }

    /// A tee nut's heights are its size's own: an M6's 13.3 is not offered for an M8, whose
    /// list falls back to its first height, which the engine takes.
    #[test]
    fn part_size_drops_a_height_the_new_tee_nut_size_does_not_have() {
        let (mut app, id) = part("tee_nut", "M6", Some(13.3));
        let mut k = Resize::new(&app, id).unwrap();
        assert!(k.lengths().unwrap().contains(&13.3));
        k.size = k.family.sizes.iter().position(|(s, _)| s == "M8").unwrap();
        assert_eq!(k.lengths().unwrap(), [12.75, 16.75]);
        k.length = k.lengths().unwrap().first().copied();
        let commands = commands(&app, &k).unwrap();
        assert_eq!((commands[0].1["size"].as_str(), commands[0].1["length"].as_f64()), (Some("M8"), Some(12.75)));
        for (id, params) in commands {
            app.run(&id, params).unwrap();
        }
        assert_eq!(app.session.doc.parts[&id].length, Some(12.75));
    }

    #[test]
    fn part_size_unchanged_ok_keeps_added_features_and_has_no_undo_step() {
        let (mut app, id) = part("hex_bolt", "M6", Some(20.0));
        app.run("component.activate", json!({"component":id})).unwrap();
        app.run("solid.box", json!({"length":2,"width":3,"height":4,"body_name":"Added lug"})).unwrap();
        let before = app.session.doc.clone();
        let undo = app.session.undo.len();
        menu(&mut app, Target::Component { id });
        apply(&mut app);
        assert_eq!(app.session.doc, before);
        assert_eq!(app.session.undo.len(), undo);
    }

    #[test]
    fn part_size_opens_accepted_size_aliases_without_rebuilding_unchanged_parts() {
        for (family, size, canonical, length) in [
            ("dowel_pin", "D6", "6", Some(20.0)),
            ("dowel_pin", "Ø6", "6", Some(20.0)),
            ("dowel_pin", "⌀6", "6", Some(20.0)),
            ("dowel_pin", "6.0", "6", Some(20.0)),
            ("dowel_pin_gost", "Ø6", "6", Some(40.0)),
            ("shoulder_screw", "D6", "6", Some(40.0)),
            ("bearing", " 608 ", "608", None),
            ("wood_screw", "4.0", "4", Some(30.0)),
        ] {
            let (mut app, id) = part(family, size, length);
            let before = app.session.doc.clone();
            let undo = app.session.undo.len();
            menu(&mut app, Target::Component { id });
            let k = editor(&app);
            assert_eq!(k.family.sizes[k.size].0, canonical);
            assert!(commands(&app, k).unwrap().is_empty());
            apply(&mut app);
            assert_eq!(app.session.doc, before);
            assert_eq!(app.session.undo.len(), undo);
            // Copied diameters and wood screws save the catalogue spelling.
            let saved = if family == "wood_screw" || size.starts_with('⌀') { canonical } else { size.trim() };
            assert_eq!(app.session.doc.parts[&id].size, saved);
        }
    }

    #[test]
    fn part_size_length_labels_use_design_units_without_rescaling_the_command() {
        let (mut app, id) = part("socket_head_cap_screw", "M5", Some(20.5));
        app.run("document.units", json!({"units":"in"})).unwrap();
        let mut h = crate::scenario::Harness::new();
        *h.app = app;
        h.app.home.open = false;
        menu(&mut h.app, Target::Component { id });
        h.frames(3);
        let label = crate::prefs::show_mm(&h.app, 20.5, 1);
        assert!(label.contains("in"), "a length in inches: {label}");
        assert!(h.widget_near(&label, "Length").is_some());
        change(&mut h.app, "M6", Some(20.5));
        let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        assert_eq!(commands[0].1["length"], 20.5);
    }

    /// #10316: an inch part's lengths are fractional inches in a millimetre design too, and the
    /// command still takes millimetres.
    #[test]
    fn part_size_shows_an_inch_part_in_fractional_inches() {
        let (app, id) = part("hex_cap_screw_inch", "1/2-13 UNC", Some(1.5 * 25.4));
        assert_eq!(configuration(&app, id).as_deref(), Some("1/2-13 UNC×1-1/2 in"));
        let mut h = crate::scenario::Harness::new();
        *h.app = app;
        h.app.home.open = false;
        menu(&mut h.app, Target::Component { id });
        h.frames(3);
        assert!(h.widget_near("1-1/2 in", "Length").is_some());
        change(&mut h.app, "5/8-11 UNC", Some(2.0 * 25.4));
        let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        assert_eq!((commands[0].1["size"].as_str(), commands[0].1["length"].as_f64()), (Some("5/8-11 UNC"), Some(50.8)));
    }

    #[test]
    fn part_size_real_widgets_change_size_length_and_confirm_once() {
        let (app, id) = part("socket_head_cap_screw", "M5", Some(20.5));
        let mut h = crate::scenario::Harness::new();
        *h.app = app;
        h.app.home.open = false;
        h.frames(3);
        let undo = h.app.session.undo.len();
        menu(&mut h.app, Target::Component { id });
        h.frames(3);
        h.step(&json!({"widget":"M5","near":"Size"})).unwrap();
        h.step(&json!({"widget":"M6"})).unwrap();
        let current = crate::prefs::show_mm(&h.app, 20.5, 1);
        let shorter = crate::prefs::show_mm(&h.app, 10.0, 1);
        h.step(&json!({"widget":current,"near":"Length"})).unwrap();
        h.step(&json!({"widget":shorter})).unwrap();
        assert_eq!(editor(&h.app).length, Some(10.0));
        h.step(&json!({"widget":"OK"})).unwrap();
        for _ in 0..200 {
            h.frames(1);
            if h.app.dialog.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(h.app.dialog.is_none(), "the operation completed: {:?}", h.app.status);
        assert_eq!(h.app.session.doc.parts[&id].size, "M6");
        assert_eq!(h.app.session.doc.parts[&id].length, Some(10.0));
        assert_eq!(h.app.session.undo.len(), undo + 1);
    }
}
