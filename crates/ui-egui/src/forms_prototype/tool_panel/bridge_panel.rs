//! Bridge: the rows of faces across the gap, the turn of the pairing and how far the rings follow
//! the faces, for the shared modal preview.
use super::*;
use solidcraft_engine::doc::expr::Kind;
use solidcraft_feature_forms::topology_tools::MAX_BRIDGE_SEGMENTS;

/// The most points Twist turns the pairing by, either way: an opening Bridge takes has at most 256.
const MAX_TWIST: f64 = 256.0;

pub(super) struct Inputs {
    /// Join only the picked edges instead of the whole openings they lie on.
    picked: bool,
    segments: String,
    twist: String,
    blend: String,
}
impl Inputs {
    /// One row of faces between the nearest points, as Bridge was before it had fields; further
    /// rows follow the faces at both openings.
    ///
    /// It joins whole openings, but where all of several picked edges lie on one of `openings`, which
    /// leaves no second one to join, it joins the edges. On a `refined` Form it joins whole openings only.
    pub(super) fn new(openings: &[Vec<usize>], edges: &[[usize; 2]], refined: bool) -> Self {
        let picked = !refined && edges.len() > 1 && openings.iter().any(|ring| edges.iter().flatten().all(|point| ring.contains(point)));
        Self { picked, segments: "1".into(), twist: "0".into(), blend: "1".into() }
    }
}
/// Whether the panel joins only the picked edges.
pub(super) fn picked(state: &State) -> bool {
    state.bridge.as_ref().is_some_and(|inputs| inputs.picked)
}
/// Bridge's own fields of its `form.prototype.topology` request: `segments`, `offset` and `blend`. The
/// pairing of picked edges is given, so there Twist is not read.
pub(super) fn fields(app: &SolveApp, state: &State) -> Result<(usize, i64, f64), String> {
    let inputs = state.bridge.as_ref().ok_or_else(|| tr!(app, "forms.prototype.invalid_number").to_owned())?;
    let number = |text: &str| controls::number(app, text, Kind::Unitless).ok_or_else(|| tr!(app, "forms.prototype.invalid_number").to_owned());
    let segments = number(&inputs.segments)?;
    if !(1.0..=MAX_BRIDGE_SEGMENTS as f64).contains(&segments) || segments.fract() != 0.0 {
        return Err(tr!(app, "forms.bridge.segments_range").to_owned());
    }
    let twist = if inputs.picked { 0.0 } else { number(&inputs.twist)? };
    if !(-MAX_TWIST..=MAX_TWIST).contains(&twist) || twist.fract() != 0.0 {
        return Err(tr!(app, "forms.bridge.twist_range").to_owned());
    }
    let blend = number(&inputs.blend)?;
    if !(0.0..=1.0).contains(&blend) {
        return Err(tr!(app, "forms.bridge.blend_range").to_owned());
    }
    Ok((segments as usize, twist as i64, blend))
}
pub(super) fn show(app: &SolveApp, ui: &mut egui::Ui, state: &mut State) {
    let Some(inputs) = state.bridge.as_mut() else {
        return;
    };
    if !state.local_bridge {
        let mut join = usize::from(inputs.picked);
        let joins = [tr!(app, "forms.bridge.whole_openings"), tr!(app, "forms.bridge.picked_edges")];
        let r = crate::ui_kit::choice_row(ui, tr!(app, "forms.bridge.join"), "forms_bridge_join", &mut join, &joins);
        crate::scenario::publish_handle("forms_bridge_join", r.rect.center());
        inputs.picked = join == 1;
    }
    for (label, handle, value) in [
        (tr!(app, "forms.prototype.segments"), "forms_bridge_segments", &mut inputs.segments),
        (tr!(app, "ui.twist"), "forms_bridge_twist", &mut inputs.twist),
        (tr!(app, "forms.bridge.blend"), "forms_bridge_blend", &mut inputs.blend),
    ] {
        if !(inputs.picked && handle == "forms_bridge_twist") {
            crate::ui_kit::expr_row_as(ui, label, handle, value);
        }
    }
    // The shared error line comes after these rows. It takes the help's place, so that in a
    // small window a refusal shows under the fields and not below what the tool's body shows.
    let refused = state.error.is_some() || app.forms_prototype.live.error.is_some() || app.forms_prototype.context.error.is_some();
    if !refused {
        let help = if inputs.picked { tr!(app, "forms.bridge.picked_help") } else { tr!(app, "forms.bridge.help") };
        ui.add(egui::Label::new(help).wrap());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box of 40 by 40 by 60 mm with three rows of faces along Z, without the middle row: two
    /// cups whose openings of four points face each other at z = -10 and z = 10. Returns a
    /// point on each opening.
    fn cups() -> (SolveApp, [usize; 2]) {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"box","dimensions":[40,40,60],"segments":[1,1,3],"levels":0})).unwrap();
        let cage = app.session.forms_prototype.as_ref().unwrap().cage.clone();
        let middle: Vec<_> = (0..cage.faces.len()).filter(|&id| cage.faces[id].iter().all(|&v| cage.points[v].z.abs() < 11.0)).collect();
        assert_eq!(middle.len(), 4);
        app.run("form.prototype.topology", json!({"tool":"delete_faces","faces":middle})).unwrap();
        let cage = &app.session.forms_prototype.as_ref().unwrap().cage;
        let at = |z: f64| cage.points.iter().position(|p| (p.z - z).abs() < 1e-9).unwrap();
        // In the order the panel lists the selection.
        let mut picked = [at(-10.0), at(10.0)];
        picked.sort_unstable();
        (app, picked)
    }
    fn request(vertices: &[usize], segments: usize, offset: i64, blend: f64) -> serde_json::Value {
        json!({"topology":{"tool":"bridge","distance":0.0,"sharp":true,"fill_mode":"automatic","vertices":vertices,
            "faces":Vec::<usize>::new(),"edges":Vec::<[usize; 2]>::new(),"segments":segments,"offset":offset,"blend":blend}})
    }
    fn inputs(segments: &str, twist: &str, blend: &str) -> Inputs {
        Inputs { picked: false, segments: segments.into(), twist: twist.into(), blend: blend.into() }
    }

    #[test]
    fn the_panel_requests_segments_twist_and_blend_refuses_bad_numbers_and_applies_one_edit() {
        let (mut app, picked) = cups();
        let (points, faces) = {
            let cage = &app.session.forms_prototype.as_ref().unwrap().cage;
            (cage.points.len(), cage.faces.len())
        };
        assert_eq!((points, faces), (16, 10));
        app.forms_prototype.selected.extend(picked);
        start(&mut app, Mode::Bridge);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        // The panel opens with one row of faces, no twist and full blend.
        assert_eq!(params(&app, &state).unwrap(), request(&picked, 1, 0, 1.0));
        for (segments, twist, blend, refusal) in [
            ("0", "0", "1", "forms.bridge.segments_range"),
            ("65", "0", "1", "forms.bridge.segments_range"),
            ("2.5", "0", "1", "forms.bridge.segments_range"),
            ("-1", "0", "1", "forms.bridge.segments_range"),
            ("many", "0", "1", "forms.prototype.invalid_number"),
            ("2", "0.5", "1", "forms.bridge.twist_range"),
            ("2", "257", "1", "forms.bridge.twist_range"),
            ("2", "-257", "1", "forms.bridge.twist_range"),
            ("2", "turn", "1", "forms.prototype.invalid_number"),
            ("2", "0", "-0.1", "forms.bridge.blend_range"),
            ("2", "0", "1.1", "forms.bridge.blend_range"),
            ("2", "0", "full", "forms.prototype.invalid_number"),
        ] {
            *state.bridge.as_mut().unwrap() = inputs(segments, twist, blend);
            assert_eq!(params(&app, &state).unwrap_err(), app.tr_by_id(refusal), "{segments} {twist} {blend}");
        }
        *state.bridge.as_mut().unwrap() = inputs(" 64 ", "-256", "0.25");
        assert_eq!(params(&app, &state).unwrap(), request(&picked, 64, -256, 0.25));
        // Three rows of faces put two rings of four points between the cups: 8 points and 12 faces.
        *state.bridge.as_mut().unwrap() = inputs("3", "0", "0");
        let given = params(&app, &state).unwrap();
        assert_eq!(given, request(&picked, 3, 0, 0.0));
        compute_sync(&mut app, &mut state, given.clone());
        update_request(&mut state, Ok(given), 0.0);
        assert_eq!(state.error, None);
        assert!(can_apply(&state));
        let cage = app.session.forms_prototype.as_ref().unwrap().cage.clone();
        assert_eq!((cage.points.len(), cage.faces.len()), (points + 8, faces + 12));
        assert!(cage.boundary_loops().unwrap().is_empty());
        app.forms_prototype.tool_panel = Some(state);
        assert!(run(&mut app, "form.prototype.tool.apply", json!({})));
        // Delete Faces and Bridge: two undo steps.
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], 2);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().cage, cage);
    }

    #[test]
    fn picked_edges_of_one_opening_are_joined_without_a_twist() {
        // A sheet of 3 by 2 faces of 10 mm without its upper middle one: the two sides of the notch.
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"plane","dimensions":[30,20,1],"segments":[3,2,1],"levels":0})).unwrap();
        let form = |app: &SolveApp| app.session.forms_prototype.as_ref().unwrap().cage.clone();
        let cage = form(&app);
        let notch =
            (0..cage.faces.len()).find(|&id| cage.faces[id].iter().all(|&v| cage.points[v].x.abs() < 6.0 && cage.points[v].y > -1.0)).unwrap();
        app.run("form.prototype.topology", json!({"tool":"delete_faces","faces":[notch]})).unwrap();
        let cage = form(&app);
        let at = |x: f64, y: f64| cage.points.iter().position(|p| (p.x - x).abs() < 1e-9 && (p.y - y).abs() < 1e-9).unwrap();
        let side = |x: f64| [at(x, 0.0).min(at(x, 10.0)), at(x, 0.0).max(at(x, 10.0))];
        app.forms_prototype.elements = [side(-5.0), side(5.0)].map(Element::Edge).into();
        start(&mut app, Mode::Bridge);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        // One opening has no other to be joined to, so the tool starts with the picked edges. A
        // Twist left over from whole openings is not read.
        state.bridge.as_mut().unwrap().twist = "turn".into();
        let given = params(&app, &state).unwrap();
        assert_eq!(given, json!({"topology":{"tool":"bridge","picked":true,"edges":state.edges,"segments":1,"blend":1.0}}));
        compute_sync(&mut app, &mut state, given);
        assert_eq!(state.error, None);
        assert_eq!((form(&app).points.len(), form(&app).faces.len()), (12, 6));
        app.forms_prototype.tool_panel = Some(state);
        cancel(&mut app);
        // Edges on two openings start with those, as before.
        assert!(!Inputs::new(&[vec![0, 1, 2], vec![3, 4, 5]], &[[0, 1], [3, 4]], false).picked);
        assert!(!Inputs::new(&[vec![0, 1, 2]], &[], false).picked);
        // A refined Form has no such bridge, so there the tool never starts with it.
        assert!(Inputs::new(&[vec![0, 1, 2, 3]], &[[0, 1], [2, 3]], false).picked);
        assert!(!Inputs::new(&[vec![0, 1, 2, 3]], &[[0, 1], [2, 3]], true).picked);
    }

    #[test]
    fn the_other_topology_tools_request_no_bridge_fields() {
        let (mut app, picked) = cups();
        app.forms_prototype.selected.extend(picked);
        start(&mut app, Mode::Fill);
        let state = app.forms_prototype.tool_panel.take().unwrap();
        assert!(state.bridge.is_none());
        let given = params(&app, &state).unwrap();
        for field in ["segments", "offset", "blend"] {
            assert!(given["topology"].get(field).is_none(), "{field} {given}");
        }
        assert_eq!(given["topology"]["tool"], "fill_hole");
    }
}
