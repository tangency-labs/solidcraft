//! The input definitions of Linkage Layout and Fit Part to Link for `tools::REGISTRATIONS`. Each
//! takes down the window's own rows for a small linkage and says which command input a row sets.

use serde_json::{Value, json};
use solidcraft_engine::{Sel, Session};
use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::form::registration::{Input, Mode, Registration, Route, Visit};
use solidcraft_ui_intent::form::{Accessory, GeometryPick, PickOutcome};

use super::{LinkDraft, ToolBody, fit_start, layout_fields, layout_start, link_rows, motion_rows, sample_row, spacing_rows};
use crate::dialogs::tool_body::Picks;
use crate::selection::SelInput;
use crate::tool_form::Field;

const LENGTH: &str = "names the parameters behind a length the picked points already set; another length is refused";
const RANGE: &str = "one end of the motion compared, in the joint's own unit; not kept in the design";

/// What a part's pin gives for its frame.
const FRAME: &[&str] = &[
    "frames[]",
    "frames[].occurrence",
    "frames[].path[]",
    "frames[].circle",
    "frames[].circle[]",
    "frames[].face",
    "frames[].face[]",
    "frames[].edge[]",
    "frames[].on[]",
    "frames[].corner[]",
    "frames[].point",
    "frames[].point[]",
    "frames[].sketch",
    "frames[].plane",
    "frames[].axis",
    "frames[].z[]",
];

/// A host that only takes down the rows shown to it.
struct Rows(Result<Visit, String>);

impl ToolBody for Rows {
    fn picks(&mut self, _: Picks<'_>) {}
    fn fields(&mut self, fields: Vec<Field<'_>>) {
        self.0 = std::mem::replace(&mut self.0, Err(String::new())).and_then(|visit| visit.batch(&fields));
    }
}

impl Rows {
    /// The boxes for the window's picks, which the dialog shows above its rows.
    fn of(inputs: &[SelInput]) -> Result<Self, String> {
        let mut rows = Rows(Ok(Visit::new(node("linkage")?)));
        for (k, input) in inputs.iter().enumerate() {
            let pick = GeometryPick {
                label: input.label,
                prompt: "",
                help: "",
                active: false,
                filled: false,
                available: true,
                clearable: false,
                expanded: None,
                chain: None,
                listed: None,
                colour: None,
            };
            let mut outcome = PickOutcome::default();
            rows.show([Field::accessory(&format!("pick_{k}"), Accessory::GeometryPick(&pick, &mut outcome))]);
        }
        Ok(rows)
    }
}

fn node(id: &str) -> Result<NodeId, String> {
    NodeId::new(id).map_err(|e| e.to_string())
}

fn row(id: &str) -> Result<NodeId, String> {
    node(&format!("linkage/{id}"))
}

fn sets<'a>(parameter: &'a str, route: Route<'a>) -> Input<'a> {
    Input { parameter: Some(parameter), route }
}

/// A row of the draft alone.
fn draft(route: Route<'_>) -> Input<'_> {
    Input { parameter: None, route }
}

fn scripts<'a>(parameter: &'a str, reason: &'a str) -> Input<'a> {
    sets(parameter, Route::System { reason })
}

fn run(s: &mut Session, command: &str, p: &Value) -> Result<Value, String> {
    s.execute(command, p).map_err(|e| e.to_string())
}

/// An arm, a coupler on it and the line the coupler's other end slides on.
fn sketched() -> Result<(Session, u64), String> {
    let mut s = Session::default();
    let sketch = run(&mut s, "sketch.create", &json!({"plane": "XY"}))?;
    let sketch = sketch["sketch"].as_u64().ok_or("no sketch")?;
    run(&mut s, "sketch.line", &json!({"points": [[0, 0], [0, 20], [60, 20], [60, 0]], "infer": false}))?;
    run(&mut s, "sketch.finish", &json!({}))?;
    Ok((s, sketch))
}

pub fn layout() -> Result<Registration, String> {
    let (s, sketch) = sketched()?;
    let (mut f, mut inputs) = layout_start();
    f.links = vec![LinkDraft { points: ["l1.start", "l1.end"].map(String::from).to_vec(), ..LinkDraft::default() }];
    (f.sketch, f.inputs) = (Some(sketch), Some("1".into()));
    let point = |id: &str| Sel::SketchPoint { id: format!("{sketch}:{id}") };
    let line = Sel::ExternalSketchCurve { sketch, id: "l3".into() };
    for (input, items) in inputs.iter_mut().zip([vec![point("l1.start")], vec![point("l2.start"), point("l2.end")], vec![line]]) {
        input.items = items;
    }
    let mut rows = Rows::of(&inputs)?;
    layout_fields(&s, &mut rows, &mut f, &mut inputs, &mut 0);

    let (by_point, by_slide) = ("the window names a pin by its point and joins every link there", "goes with the point that slides");
    let modes = vec![rows.0?.finish(
        node("links")?,
        &[
            sets("ground[]", Route::Pick(row("pick_0")?)),
            draft(Route::PickGroup { field: row("pick_1")?, role: node("points")?, parameters: &["sketch", "links[].points[]"] }),
            sets("guides[].line", Route::Pick(row("pick_2")?)),
            sets("links[].name", Route::Panel(row("link_name")?)),
            sets("links[].length", Route::NonSpatial { field: row("link_length")?, reason: LENGTH }),
            draft(Route::Panel(row("link_0/link_name_0")?)),
            draft(Route::NonSpatial { field: row("link_0/link_length_0")?, reason: LENGTH }),
            draft(Route::Derived(row("link_0/link_points_0")?)),
            sets("pins[]", Route::Panel(row("pin_0")?)),
            draft(Route::Panel(row("pin_1")?)),
            sets("guides[].point", Route::Panel(row("guide_slides_0")?)),
            sets("guides[].on", Route::Panel(row("guide_on_0")?)),
            draft(Route::Derived(row("linkage_inputs")?)),
            scripts("pins[].point", by_point),
            scripts("pins[].links[]", by_point),
            scripts("pins[].name", "the window numbers the pins"),
            scripts("guides[].link", by_slide),
            scripts("guides[].name", "the window numbers the guides"),
        ],
        None,
    )?];
    Ok(Registration::Interactive { command: "linkage.layout", boundary: node("linkage")?, modes, inventory: None })
}

/// The window with a picked point compared, as a joint or as a study moves it. A kept trace shows
/// the same rows without the motion's.
fn fit_mode(s: &Session, by_study: bool) -> Result<Mode, String> {
    // A joint with two values shows the row that says which.
    let joint = s.doc.assembly.joints.iter().position(|j| j.kind.dofs().len() > 1).ok_or("no guide")?;
    let id = s.doc.assembly.joints.get(joint).map_or(0, |j| j.id);
    let (mut f, inputs) = fit_start(s, joint);
    f.motion.by_study = by_study;
    f.compare = usize::MAX;
    let mut rows = Rows::of(&inputs)?;
    if !link_rows(s, &mut rows, &mut f) {
        return Err("no link to replace".into());
    }
    spacing_rows(&mut rows, "60 mm, 59 mm", Some("1 mm"), &mut f.accept_length);
    motion_rows(s, &mut rows, &mut f);
    sample_row(&mut rows, &mut f.at, 2);

    let mut fields = vec![
        draft(Route::PickGroup { field: row("pick_0")?, role: node("frames")?, parameters: FRAME }),
        draft(Route::Pick(row("pick_1")?)),
        sets("link", Route::Panel(row("linkage_link")?)),
        draft(Route::Derived(row("linkage_order")?)),
        sets("swap", Route::Panel(row("linkage_swap")?)),
        sets("copy", Route::Panel(row("linkage_copy")?)),
        sets("reverse[]", Route::Panel(row("linkage_reverse_0")?)),
        draft(Route::Panel(row("linkage_reverse_1")?)),
        draft(Route::Derived(row("linkage_spacing")?)),
        sets("accept_length", Route::Panel(row("linkage_accept")?)),
        draft(Route::Panel(row("linkage_compare")?)),
        draft(Route::Panel(row("trace_source")?)),
        draft(Route::NonSpatial { field: row("samples")?, reason: "a count" }),
        draft(Route::Panel(row("linkage_at")?)),
        scripts("part", "the part the pins are picked on"),
        scripts("joints[]", "the window asks for the pins in the link's own order, or that order turned round"),
        scripts("keep_link", "the window deletes the link it replaces"),
    ];
    if by_study {
        fields.push(draft(Route::Panel(row("tr_study")?)));
    } else {
        fields.extend([
            draft(Route::Panel(row("tr_joint")?)),
            draft(Route::Panel(row("tr_index")?)),
            draft(Route::NonSpatial { field: row(&format!("trace_from_{id}_0"))?, reason: RANGE }),
            draft(Route::NonSpatial { field: row(&format!("trace_to_{id}_0"))?, reason: RANGE }),
        ]);
    }
    rows.0?.finish(node(if by_study { "study" } else { "joint" })?, &fields, None)
}

pub fn fit() -> Result<Registration, String> {
    let (mut s, sketch) = sketched()?;
    let layout = json!({
        "sketch": sketch, "ground": ["l1.start"], "pins": ["l1.start", "l1.end"],
        "links": [{"points": ["l1.start", "l1.end"]}, {"points": ["l2.start", "l2.end"]}],
        "guides": [{"line": "l3", "point": "l2.end"}],
    });
    run(&mut s, "linkage.layout", &layout)?;
    let pin = s.doc.assembly.joints.first().map(|j| j.id).ok_or("no pin")?;
    run(&mut s, "motion.study", &json!({"name": "Swing", "keys": [{"joint": pin, "points": [[0, 0], [60, 30]]}]}))?;
    let modes = [false, true].into_iter().map(|by_study| fit_mode(&s, by_study)).collect::<Result<_, _>>()?;
    Ok(Registration::Interactive { command: "linkage.fit_part", boundary: node("linkage")?, modes, inventory: None })
}
