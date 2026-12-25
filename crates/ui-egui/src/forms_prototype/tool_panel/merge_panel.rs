//! Merge Edge: the rims come from the selection. Open edges in two runs merge within the Form.
//! Edges in one run merge with another Form, at that Form's nearest stretch or at its matched
//! opening. A run around the tip of a notch can also merge with its own other half, which zips the
//! notch; the user chooses that.
use super::*;

const KEEP: [&str; 3] = ["middle", "first", "second"];

/// What one selected run merges with, as the list under Merge with offers it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum With {
    /// Nothing yet.
    NotChosen,
    /// The other Form at this place among the tool's other Forms.
    Other(usize),
    /// The run's own other half.
    Half,
}
/// The list for a run: the other Forms, then the run's own other half where it has one. The list
/// never starts on the other half: with no other Form to start on, it starts on nothing chosen.
fn choices(others: usize, zips: bool) -> Vec<With> {
    let mut list: Vec<With> = (0..others).map(With::Other).collect();
    if zips {
        if list.is_empty() {
            list.push(With::NotChosen);
        }
        list.push(With::Half);
    }
    list
}

pub(super) struct Inputs {
    /// The selected open edges along the first rim.
    first: Vec<[usize; 2]>,
    /// Those along the second rim; none when one run is selected.
    second: Option<Vec<[usize; 2]>>,
    /// Whether the one run can merge with its own other half: its two halves meet at the tip of
    /// a notch (`Cage::zip_halves`).
    fold: bool,
    keep: usize,
}
impl Inputs {
    /// The rims of the selected edges, or the message that says what to select.
    pub(super) fn new(app: &SolveApp) -> Result<Self, &'static str> {
        let refusal = "forms.merge_edge.select_rims";
        let form = app.session.forms_prototype.as_ref().ok_or(refusal)?;
        let edges: Vec<_> =
            app.forms_prototype.elements.iter().filter_map(|element| if let Element::Edge(edge) = element { Some(*edge) } else { None }).collect();
        let mut runs = form.cage.rim_runs(&edges).map_err(|_| refusal)?;
        // Every selected edge is open, and they are one run or two.
        if runs.iter().map(Vec::len).sum::<usize>() != edges.len() || !(1..=2).contains(&runs.len()) {
            return Err(refusal);
        }
        let second = (runs.len() == 2).then(|| runs.remove(1));
        let first = runs.remove(0);
        let fold = second.is_none() && form.cage.zip_halves(&first).is_some();
        Ok(Self { first, second, fold, keep: 0 })
    }
    /// Whether one run is selected, which can merge with another Form.
    pub(super) fn one_run(&self) -> bool {
        self.second.is_none()
    }
    /// How many edges the first rim has when it is a whole opening: as many as points.
    pub(super) fn whole_opening(&self) -> Option<usize> {
        let points: BTreeSet<usize> = self.first.iter().flatten().copied().collect();
        (points.len() == self.first.len()).then_some(points.len())
    }
    /// Whether the one run can merge with its own other half.
    pub(super) fn folds(&self) -> bool {
        self.fold
    }
}
pub(super) fn params(app: &SolveApp, state: &State) -> Result<serde_json::Value, String> {
    let inputs = state.merge.as_ref().ok_or_else(|| tr!(app, "forms.merge_edge.select_rims").to_owned())?;
    let mut given = json!({"first":inputs.first,"keep":KEEP.get(inputs.keep)});
    if let Some(second) = &inputs.second {
        given["second"] = json!(second);
        return Ok(json!({"merge_edge":given}));
    }
    let required = || tr!(app, "forms.merge_edge.other_required").to_owned();
    match choices(state.other_forms.len(), inputs.fold).get(state.other) {
        Some(&With::Other(at)) => {
            let other = state.other_forms.get(at).ok_or_else(required)?;
            given["other"] = other.object();
            // The nearest rim could be another opening, which would leave the matched one open.
            if let Some(ring) = other.openings.first().filter(|_| other.matched) {
                let edges: Vec<[usize; 2]> = ring.iter().copied().zip(ring.iter().copied().cycle().skip(1)).map(|(a, b)| [a, b]).collect();
                given["second"] = json!(edges);
            }
        }
        Some(With::Half) => {
            // The run is in order along the opening: its halves meet at the middle point.
            let (first, second) = inputs.first.split_at(inputs.first.len() / 2);
            given["first"] = json!(first);
            given["second"] = json!(second);
        }
        Some(With::NotChosen) => return Err(tr!(app, "forms.merge_edge.choose").to_owned()),
        None => return Err(required()),
    }
    Ok(json!({"merge_edge":given}))
}
pub(super) fn show(app: &mut SolveApp, ui: &mut egui::Ui, state: &mut State) {
    let Some(mut inputs) = state.merge.take() else {
        return;
    };
    let count = |edges: &[[usize; 2]]| edges.len().to_string();
    const WITHIN: [&str; 3] = ["forms.merge_edge.keep_middle", "forms.merge_edge.keep_first", "forms.merge_edge.keep_second"];
    let mut across = false;
    if let Some(second) = &inputs.second {
        ui.add(egui::Label::new(tr!(app, "forms.merge_edge.selected_two", first = &count(&inputs.first), second = &count(second))).wrap());
    } else {
        let list = choices(state.other_forms.len(), inputs.fold);
        let labels: Vec<String> = list
            .iter()
            .map(|choice| match *choice {
                With::NotChosen => tr!(app, "forms.merge_edge.not_chosen").to_owned(),
                With::Other(at) => state.other_forms.get(at).map(|form| form.label.clone()).unwrap_or_default(),
                With::Half => tr!(app, "forms.merge_edge.other_half").to_owned(),
            })
            .collect();
        let r = crate::ui_kit::choice_row(
            ui,
            tr!(app, "forms.merge_edge.with"),
            "forms_merge_with",
            &mut state.other,
            &labels.iter().map(String::as_str).collect::<Vec<_>>(),
        );
        crate::scenario::publish_handle("forms_merge_with", r.rect.center());
        let other = match list.get(state.other) {
            Some(&With::Other(at)) => state.other_forms.get(at),
            _ => None,
        };
        across = other.is_some();
        app.forms_prototype.other_preview = other.and_then(OtherForm::feature);
        ui.add(egui::Label::new(tr!(app, "forms.merge_edge.selected_one", count = &count(&inputs.first))).wrap());
    }
    let places = if across { ["forms.merge_edge.keep_middle", "forms.merge_edge.keep_this", "forms.merge_edge.keep_other"] } else { WITHIN };
    let places = places.map(|key| app.tr_by_id(key).to_owned());
    let r = crate::ui_kit::choice_row(
        ui,
        tr!(app, "forms.merge_edge.keep"),
        "forms_merge_keep",
        &mut inputs.keep,
        &places.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    crate::scenario::publish_handle("forms_merge_keep", r.rect.center());
    // What the preview did comes before the help, which is what scrolls away in a low window.
    if let Some(report) = pull_panel::shown(state) {
        for line in lines(app, report) {
            ui.add(egui::Label::new(line).wrap());
        }
    }
    let help = if across { tr!(app, "forms.merge_edge.help_other") } else { tr!(app, "forms.merge_edge.help_two") };
    ui.add(egui::Label::new(help).wrap());
    state.merge = Some(inputs);
}
/// What the preview merged, in words.
pub(super) fn lines(app: &SolveApp, report: &serde_json::Value) -> Vec<String> {
    let number = |value: &serde_json::Value| value.as_u64().map_or_else(|| "?".to_owned(), |n| n.to_string());
    let gap = report["gap"].as_f64().map_or_else(|| "?".to_owned(), |mm| format!("{mm:.3}"));
    let mut out = vec![tr!(app, "forms.merge_edge.result", count = &number(&report["merged"]), gap = &gap)];
    if report["flipped"] == true {
        out.push(tr!(app, "forms.merge_edge.result_flipped").to_owned());
    }
    if report["copies"].as_u64().is_some_and(|copies| copies > 1) {
        out.push(tr!(app, "forms.merge_edge.result_copies", count = &number(&report["copies"])));
    }
    out
}

#[cfg(test)]
mod tests {
    //! Expected numbers are worked out by hand. A plane numbers its points as its faces first use
    //! them, the faces row by row from (-x, -y) and each face counterclockwise from its own
    //! (-x, -y) corner (`box_grid` in solidcore-forms). Its open rim runs counterclockwise too.
    use super::*;

    fn english() -> SolveApp {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.preferences.language = "en".into();
        app
    }
    /// A plane of 2 by 2 faces of 10 mm without its last face. The faces are 0 1 2 3, 1 4 5 2,
    /// 3 2 6 7 and 2 5 8 6, with point 2 at the origin, 5 at (10, 0), 6 at (0, 10) and 8 at
    /// (10, 10): point 8 goes with the last face, and the edges 5-2 and 2-6 are open and follow
    /// one another along the rim 0 1 4 5 2 6 7 3.
    fn notched() -> SolveApp {
        let mut app = english();
        app.run("form.prototype.create", json!({"primitive":"plane","dimensions":[20,20,1],"segments":[2,2,1],"levels":1})).unwrap();
        app.run("form.prototype.topology", json!({"tool":"delete_faces","faces":[3]})).unwrap();
        app
    }
    fn select(app: &mut SolveApp, edges: &[[usize; 2]]) {
        app.forms_prototype.elements = edges.iter().map(|&edge| Element::Edge(edge)).collect();
    }
    fn points(app: &SolveApp) -> Vec<[f64; 3]> {
        app.session.forms_prototype.as_ref().unwrap().control_positions().iter().map(|p| [p.x, p.y, p.z]).collect()
    }
    fn status(app: &SolveApp) -> Option<&str> {
        app.status.as_ref().map(|(text, ..)| text.as_str())
    }
    /// Preview the panel's request as the panel does, and say whether Apply is ready.
    fn preview(app: &mut SolveApp, state: &mut State) -> bool {
        let given = params(app, state).unwrap();
        compute_sync(app, state, given.clone());
        update_request(state, Ok(given), 0.0);
        can_apply(state)
    }

    #[test]
    fn two_selected_runs_merge_within_the_form_as_one_edit() {
        // A strip of four faces along x: 0 1 2 3, 1 4 5 2, 4 6 7 5 and 6 8 9 7. Its five columns
        // of two points are 0 3, 1 2, 4 5, 6 7 and 8 9, the first of each at y = -5. Bent to three
        // sides of a tube around y, with a slit of 11 mm between its end edges 0-3 and 8-9.
        let mut app = english();
        app.run("form.prototype.create", json!({"primitive":"plane","dimensions":[40,10,1],"segments":[4,1,1],"levels":1})).unwrap();
        let (low, high) = (-5.0, 5.0);
        let bent = [
            [1.0, low, 0.0],
            [10.0, low, 0.0],
            [10.0, high, 0.0],
            [1.0, high, 0.0],
            [10.0, low, 10.0],
            [10.0, high, 10.0],
            [-10.0, low, 10.0],
            [-10.0, high, 10.0],
            [-10.0, low, 0.0],
            [-10.0, high, 0.0],
        ];
        app.run("form.prototype.set_vertices", json!({"vertices":(0..10).collect::<Vec<_>>(),"positions":bent})).unwrap();
        assert_eq!(points(&app), bent);
        select(&mut app, &[[0, 3], [8, 9]]);
        assert_eq!(unavailable(&app, Mode::MergeEdge), None);
        start(&mut app, Mode::MergeEdge);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        let inputs = state.merge.as_ref().unwrap();
        assert!(!inputs.one_run() && !inputs.folds() && state.other_forms.is_empty());
        assert_eq!(params(&app, &state).unwrap(), json!({"merge_edge":{"first":[[0,3]],"second":[[8,9]],"keep":"middle"}}));
        // Onto the second rim: points 0 and 3 go to x = -10, where 8 and 9 were, and those two,
        // the last ones, are gone.
        state.merge.as_mut().unwrap().keep = 2;
        assert_eq!(params(&app, &state).unwrap(), json!({"merge_edge":{"first":[[0,3]],"second":[[8,9]],"keep":"second"}}));
        assert!(preview(&mut app, &mut state), "{:?}", state.error);
        let mut merged = bent[..8].to_vec();
        (merged[0], merged[3]) = ([-10.0, low, 0.0], [-10.0, high, 0.0]);
        assert_eq!(points(&app), merged);
        // Midway: (1 - 10) / 2 = -4.5.
        state.merge.as_mut().unwrap().keep = 0;
        assert!(preview(&mut app, &mut state), "{:?}", state.error);
        (merged[0], merged[3]) = ([-4.5, low, 0.0], [-4.5, high, 0.0]);
        assert_eq!(points(&app), merged);
        assert_eq!(lines(&app, pull_panel::shown(&state).unwrap()), ["Points merged: 2. Largest gap closed: 11.000 mm."]);
        app.forms_prototype.tool_panel = Some(state);
        assert!(run(&mut app, "form.prototype.tool.apply", json!({})));
        // Moving the points was the first undo step.
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], 2);
        assert_eq!(points(&app), merged);
    }

    #[test]
    fn the_list_offers_the_other_half_last_and_never_starts_on_it() {
        assert_eq!(choices(2, true), [With::Other(0), With::Other(1), With::Half]);
        assert_eq!(choices(1, false), [With::Other(0)]);
        assert_eq!(choices(0, true), [With::NotChosen, With::Half]);
        assert!(choices(0, false).is_empty());
    }

    #[test]
    fn one_run_around_the_tip_of_a_notch_zips_it_once_that_is_chosen() {
        let mut app = notched();
        assert_eq!(points(&app)[4..], [[10.0, -10.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0], [-10.0, 10.0, 0.0]]);
        // Point 2 between the two edges has the three faces that are left around it.
        select(&mut app, &[[2, 5], [2, 6]]);
        start(&mut app, Mode::MergeEdge);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        let inputs = state.merge.as_ref().unwrap();
        assert!(inputs.one_run() && inputs.folds() && state.other_forms.is_empty());
        // With no other Form the list starts on nothing chosen, and nothing is previewed.
        assert_eq!(state.other, 0);
        let request = params(&app, &state);
        assert_eq!(request, Err("Choose what to merge with.".to_owned()));
        update_request(&mut state, request, 0.0);
        assert!(!can_apply(&state));
        assert_eq!(points(&app).len(), 8);
        // The other half, chosen. The rim runs from 5 by 2 to 6: the halves are the two edges.
        state.other = 1;
        assert_eq!(params(&app, &state).unwrap(), json!({"merge_edge":{"first":[[2,5]],"second":[[2,6]],"keep":"middle"}}));
        // Points 5 and 6 are 200^0.5 = 14.142 mm apart and meet at (5, 5) as point 5; point 7
        // moves up to 6.
        assert!(preview(&mut app, &mut state), "{:?}", state.error);
        assert_eq!(points(&app)[4..], [[10.0, -10.0, 0.0], [5.0, 5.0, 0.0], [-10.0, 10.0, 0.0]]);
        assert_eq!(lines(&app, pull_panel::shown(&state).unwrap()), ["Points merged: 1. Largest gap closed: 14.142 mm."]);
    }

    #[test]
    fn the_report_names_a_turned_piece_and_symmetry_copies() {
        let app = english();
        assert_eq!(
            lines(&app, &json!({"merged":4,"gap":0.25,"flipped":true,"second":[],"copies":2})),
            [
                "Points merged: 4. Largest gap closed: 0.250 mm.",
                "The second piece faced the other way and was turned over.",
                "Symmetry repeated the merge: 2 merges in all.",
            ]
        );
    }

    #[test]
    fn a_selection_that_is_not_one_or_two_runs_of_open_edges_does_not_start_the_tool() {
        let mut app = notched();
        assert_eq!(unavailable(&app, Mode::MergeEdge), Some("forms.merge_edge.select_rims"));
        let refusal = app.tr_by_id("forms.merge_edge.select_rims").to_owned();
        // The edge 2-3 has a face on both sides: alone, or with open ones. Then open edges in
        // three runs: 0-1 and 3-7 lie on the outline, apart from each other and from the notch.
        for edges in [&[[2, 3]][..], &[[2, 3], [2, 5], [2, 6]], &[[0, 1], [3, 7], [2, 5]]] {
            select(&mut app, edges);
            app.status = None;
            start(&mut app, Mode::MergeEdge);
            assert!(!active(&app), "{edges:?}");
            assert_eq!(status(&app), Some(refusal.as_str()), "{edges:?}");
        }
        // One run of one edge has no other half, and there is no other Form to merge it with.
        select(&mut app, &[[2, 5]]);
        start(&mut app, Mode::MergeEdge);
        assert!(!active(&app));
        assert_eq!(status(&app), Some(app.tr_by_id("forms.merge_edge.other_required")));
        // Nor have two edges of the outline: point 1 between 0-1 and 1-4 has two faces, so the
        // two edges are one straight rim and no notch.
        select(&mut app, &[[0, 1], [1, 4]]);
        app.status = None;
        start(&mut app, Mode::MergeEdge);
        assert!(!active(&app));
        assert_eq!(status(&app), Some(app.tr_by_id("forms.merge_edge.other_required")));
        // Nor has a whole opening, though it has an even number of edges: the four edges of the
        // one face 0 1 2 3 have no middle point to fold at.
        let mut app = english();
        app.run("form.prototype.create", json!({"primitive":"plane","dimensions":[10,10,1],"segments":[1,1,1],"levels":1})).unwrap();
        select(&mut app, &[[0, 1], [1, 2], [2, 3], [0, 3]]);
        start(&mut app, Mode::MergeEdge);
        assert!(!active(&app));
        assert_eq!(status(&app), Some(app.tr_by_id("forms.merge_edge.other_required")));
    }

    #[test]
    fn one_selected_run_merges_with_the_nearest_rim_of_another_form() {
        let mut app = english();
        // Two saved planes of 20 x 10 mm with two faces along x, 0 1 2 3 and 1 4 5 2: the points
        // 3, 2 and 5 are the row at y = 5, the rim runs 0 1 4 5 2 3. The second plane lies 12 mm
        // further in y: its row 0, 1, 4 at y = 7 lies 2 mm beyond the first one's row at y = 5.
        let plane = json!({"primitive":"plane","dimensions":[20,10,1],"segments":[2,1,1],"levels":1});
        app.run("form.prototype.create", plane.clone()).unwrap();
        let first = app.run("form.prototype.commit", json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        app.run("form.prototype.create", plane).unwrap();
        app.run("form.prototype.transform", json!({"matrix":[[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 12, 0, 1]]})).unwrap();
        let other = app.run("form.prototype.commit", json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        app.run("form.edit", json!({"feature":first})).unwrap();
        let before = [[-10.0, -5.0, 0.0], [0.0, -5.0, 0.0], [0.0, 5.0, 0.0], [-10.0, 5.0, 0.0], [10.0, -5.0, 0.0], [10.0, 5.0, 0.0]];
        assert_eq!(points(&app), before);
        select(&mut app, &[[2, 3], [2, 5]]);
        start(&mut app, Mode::MergeEdge);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        let inputs = state.merge.as_ref().unwrap();
        // Point 2 between the two edges has two faces: they are one straight rim with no other
        // half to offer, and the other Form is the one choice.
        assert!(inputs.one_run() && !inputs.folds());
        assert_eq!((state.other_forms.len(), state.other), (1, 0));
        // The run in order along the rim: from 5 by 2 to 3.
        let across = json!({"merge_edge":{"first":[[2,5],[2,3]],"keep":"middle","other":{"kind":"feature","feature":other}}});
        assert_eq!(params(&app, &state).unwrap(), across);
        state.other = 1;
        assert_eq!(params(&app, &state), Err(app.tr_by_id("forms.merge_edge.other_required").to_owned()));
        state.other = 0;
        assert!(preview(&mut app, &mut state), "{:?}", state.error);
        // The rows at y = 5 and y = 7 meet at y = 6 under this Form's numbers. Of the other plane
        // the points 2, 3 and 5 are left, its row at y = 17, and come after as 6, 7 and 8.
        let mut merged = before.to_vec();
        for id in [2, 3, 5] {
            merged[id][1] = 6.0;
        }
        merged.extend([[0.0, 17.0, 0.0], [-10.0, 17.0, 0.0], [10.0, 17.0, 0.0]]);
        assert_eq!(points(&app), merged);
        assert_eq!(lines(&app, pull_panel::shown(&state).unwrap()), ["Points merged: 3. Largest gap closed: 2.000 mm."]);
    }

    #[test]
    fn a_form_with_a_matched_opening_is_offered_where_that_opening_is_closed() {
        let mut app = english();
        // A box of 4 x 6 x 8 mm and a saved Form of four sides on it, 5 mm high: the lower one of
        // its two openings is matched to the rim of the top face.
        app.run("solid.box", json!({"length":4,"width":6,"height":8,"corner":[-2,-3,0],"operation":"new","body_name":"Support"})).unwrap();
        let support = app.session.model.state().body("Support").unwrap().body.clone();
        let top = (0..support.face_count()).find(|&i| support.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        app.run("form.prototype.create", json!({"primitive":"box","dimensions":[4,6,5],"segments":[1,1,1],"levels":0})).unwrap();
        let cage = app.session.forms_prototype.as_ref().unwrap().cage.clone();
        let level = |points: &[usize], z: f64| points.iter().all(|&v| cage.points[v].z == z);
        let ends: Vec<usize> = (0..cage.faces.len()).filter(|&f| level(&cage.faces[f], -2.5) || level(&cage.faces[f], 2.5)).collect();
        app.run("form.prototype.topology", json!({"tool":"delete_faces","faces":ends})).unwrap();
        app.run("form.prototype.topology", json!({"tool":"crease","edges":cage.edges().unwrap(),"distance":10})).unwrap();
        app.run("form.prototype.transform", json!({"matrix":[[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 10.5, 1]]})).unwrap();
        let lower = cage_opening(&app, -2.5);
        app.run("form.prototype.match", json!({"body":"Support","face":top,"edge":[lower[0],lower[1]],"order":0})).unwrap();
        app.run("form.prototype.commit", json!({"operation":"new","tolerance":0.05})).unwrap();

        // One face 1 mm above the free opening at z = 13, points 0 1 2 3: a rim of four edges.
        app.run("form.prototype.create", json!({"primitive":"plane","dimensions":[4,6,1],"segments":[1,1,1],"levels":0})).unwrap();
        app.run("form.prototype.transform", json!({"matrix":[[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 14, 1]]})).unwrap();
        // Weld offers the matched opening and not the free one, whose Weld the command refuses.
        start(&mut app, Mode::Weld);
        let offered = |app: &SolveApp| app.forms_prototype.tool_panel.as_ref().unwrap().other_forms[0].openings.clone();
        assert_eq!(offered(&app), std::slice::from_ref(&lower));
        cancel(&mut app);
        // Merge Edge with the whole rim takes the matched opening too, though the free one is
        // nearer: the pairs are 14 - 8 apart and meet at 11, and the free opening stays at 13.
        select(&mut app, &[[0, 1], [1, 2], [2, 3], [0, 3]]);
        start(&mut app, Mode::MergeEdge);
        assert_eq!(offered(&app), [lower]);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        assert!(preview(&mut app, &mut state), "{:?}", state.error);
        assert_eq!(lines(&app, pull_panel::shown(&state).unwrap())[0], "Points merged: 4. Largest gap closed: 6.000 mm.");
        app.run("form.prototype.tool.apply", json!({})).unwrap();
        let mut heights: Vec<i64> = points(&app).iter().map(|p| (p[2] * 1000.0).round() as i64).collect();
        heights.sort_unstable();
        assert_eq!(heights, [11_000, 11_000, 11_000, 11_000, 13_000, 13_000, 13_000, 13_000]);

        // A stretch would leave the matched opening open. Four edges of a rim of ten are one too,
        // though the matched opening has four: the points at y = -5 are 0 1 4 6 8.
        app.run("form.prototype.close", json!({})).unwrap();
        app.run("form.prototype.create", json!({"primitive":"plane","dimensions":[40,10,1],"segments":[4,1,1],"levels":0})).unwrap();
        select(&mut app, &[[0, 1], [1, 4], [4, 6], [6, 8]]);
        start(&mut app, Mode::MergeEdge);
        assert!(!active(&app));
        assert_eq!(status(&app), Some(app.tr_by_id("forms.merge_edge.other_required")));
    }
    /// The opening of the edited Form at height `z` of its cage.
    fn cage_opening(app: &SolveApp, z: f64) -> Vec<usize> {
        let cage = &app.session.forms_prototype.as_ref().unwrap().cage;
        cage.boundary_loops().unwrap().into_iter().find(|ring| ring.iter().all(|&v| cage.points[v].z == z)).unwrap()
    }
}
