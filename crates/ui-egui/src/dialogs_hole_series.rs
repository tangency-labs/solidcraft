//! Hole Series (`solid.hole_series`): the same axes drilled once into each of several bodies, one
//! stage per body with its own size, depth, hole shape and thread. The axes come from sketch
//! points or from the walls of existing round holes. An empty depth goes through that body, and
//! an empty diameter next to a thread is the tap drill. The command checks the values.
use crate::{
    SolveApp,
    dialogs::{
        Kind,
        tool_body::{ToolBody, render},
    },
    dialogs_thread::Ease,
    selection::{FACES, POINTS, SelInput},
    tool_form::{Control, Field},
};
use serde_json::{Map, Value, json};
use solidcraft_engine::{
    Sel,
    doc::{FeatureKind, HoleKind, HoleSeriesSource, HoleSeriesStage, thread_forms::ThreadHand},
};

const CMD: &str = "solid.hole_series";
/// The command takes one to this many stages.
const MAX_STAGES: usize = 64;
/// The command's `type` of each Hole Type row choice.
const TYPES: [&str; 3] = ["simple", "counterbore", "countersink"];

#[derive(Clone, Debug, Default)]
pub struct HoleSeries {
    /// The axes come from the walls of existing round holes, not from sketch points.
    pub faces: bool,
    /// Drill the other way.
    pub flip: bool,
    /// The stages in drilling order, each on a body of its own.
    pub stages: Vec<Stage>,
}

/// Modelled threads run synchronously on wasm32 window frames, so skip live web previews when any stage uses one.
pub(crate) fn heavy_on_web(k: &HoleSeries) -> bool {
    k.stages.iter().any(|s| s.modeled)
}

/// One stage's rows. An empty depth is through its body; with a thread, an empty diameter is the
/// thread's tap drill.
#[derive(Clone, Debug, Default)]
pub struct Stage {
    pub body: String,
    /// Hole Type: 0 simple, 1 counterbore, 2 countersink.
    pub kind: usize,
    pub diameter: String,
    pub depth: String,
    pub cb_diameter: String,
    pub cb_depth: String,
    pub cs_diameter: String,
    pub cs_angle: String,
    pub thread: String,
    pub thread_depth: String,
    pub modeled: bool,
    // What a saved stage holds without a row of its own: Edit Feature sends it back as it was.
    tip_angle: String,
    bridge: String,
    hand: ThreadHand,
    thread_class: Option<String>,
    ease: Ease,
}

impl Stage {
    /// The stage of a saved Hole Series, as the rows show it.
    fn of(s: &HoleSeriesStage) -> Stage {
        let text = |e: &Option<solidcraft_engine::doc::Expr>| e.as_ref().map(ToString::to_string).unwrap_or_default();
        let mut stage = Stage {
            body: s.body.0.clone(),
            // A tap drill that follows the thread is not a typed diameter.
            diameter: if s.thread.is_some() && s.auto_thread_diameter { String::new() } else { s.diameter.to_string() },
            depth: text(&s.depth),
            thread: s.thread.clone().unwrap_or_default(),
            thread_depth: text(&s.thread_depth),
            modeled: s.modeled,
            hand: s.hand,
            thread_class: s.thread_class.clone(),
            ease: Ease::of(&s.ease_out),
            ..Stage::default()
        };
        match &s.hole {
            HoleKind::Counterbore { cb_diameter, cb_depth, tip_angle, bridge } => {
                stage.kind = 1;
                stage.cb_diameter = cb_diameter.to_string();
                stage.cb_depth = cb_depth.to_string();
                stage.tip_angle = text(tip_angle);
                stage.bridge = text(bridge);
            }
            HoleKind::Countersink { cs_diameter, cs_angle, tip_angle, .. } => {
                stage.kind = 2;
                stage.cs_diameter = cs_diameter.to_string();
                stage.cs_angle = cs_angle.to_string();
                stage.tip_angle = text(tip_angle);
            }
            HoleKind::Drilled { tip_angle } => stage.tip_angle = tip_angle.to_string(),
            HoleKind::Simple => {}
        }
        stage
    }

    /// The stage as the command takes it; an empty row is left out.
    fn params(&self) -> Value {
        let ty = TYPES.get(self.kind).copied().unwrap_or("simple");
        let mut p = json!({"body": self.body, "type": ty});
        crate::dialogs::put(&mut p, &[("diameter", self.diameter.trim()), ("depth", self.depth.trim()), ("tip_angle", self.tip_angle.trim())]);
        match self.kind {
            1 => crate::dialogs::put(
                &mut p,
                &[("cb_diameter", self.cb_diameter.trim()), ("cb_depth", self.cb_depth.trim()), ("bridge", self.bridge.trim())],
            ),
            2 => crate::dialogs::put(&mut p, &[("cs_diameter", self.cs_diameter.trim()), ("cs_angle", self.cs_angle.trim())]),
            _ => {}
        }
        let thread = self.thread.trim();
        if !thread.is_empty() {
            crate::dialogs::put(&mut p, &[("thread", thread), ("thread_depth", self.thread_depth.trim())]);
            if self.hand != ThreadHand::Right {
                p["hand"] = json!(self.hand);
            }
            if let Some(class) = &self.thread_class {
                p["thread_class"] = json!(class);
            }
            if self.modeled {
                p["modeled"] = json!(true);
                if let Some(ease_out) = self.ease.param() {
                    p["ease_out"] = ease_out;
                }
            }
        }
        p
    }

    /// The length rows in use that hold a value, for the design's unit (`length_input::fields`):
    /// an empty row stands for the command's default and stays empty.
    pub(crate) fn lengths(&mut self) -> Vec<&mut String> {
        let kind = self.kind;
        let Stage { diameter, depth, cb_diameter, cb_depth, cs_diameter, thread_depth, .. } = self;
        let mut lengths = vec![diameter, depth, thread_depth];
        match kind {
            1 => lengths.extend([cb_diameter, cb_depth]),
            2 => lengths.push(cs_diameter),
            _ => {}
        }
        lengths.into_iter().filter(|v| !v.trim().is_empty()).collect()
    }
}

/// A new stage on the first body no stage has: a plain hole of 6 mm in the design's unit, with
/// sizes ready for the counterbore and the countersink.
fn new_stage(app: &SolveApp, taken: &[Stage]) -> Stage {
    let doc = &app.session.doc;
    let world = crate::open_meshing::session_world(&app.session);
    let body = world.bodies.iter().map(|b| b.name.clone()).find(|name| !taken.iter().any(|s| &s.body == name)).unwrap_or_default();
    Stage {
        body,
        diameter: crate::length_input::shown(doc, 6.0),
        cb_diameter: crate::length_input::shown(doc, 11.0),
        cb_depth: crate::length_input::shown(doc, 6.0),
        cs_diameter: crate::length_input::shown(doc, 12.0),
        cs_angle: "90 deg".into(),
        ..Stage::default()
    }
}

/// The one pick input of a source: sketch points, or the walls of existing round holes.
fn source_inputs(faces: bool) -> Vec<SelInput> {
    vec![if faces {
        SelInput::new("ui.hole_series.faces", FACES, true).tip("ui.hole_series.faces_tip")
    } else {
        SelInput::new("ui.hole_series.points", POINTS, true).tip("ui.hole_series.points_tip")
    }]
}

pub fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    (id == CMD).then(|| (Kind::HoleSeries(HoleSeries { stages: vec![new_stage(app, &[])], ..HoleSeries::default() }), source_inputs(false)))
}

/// What a stage's buttons ask for.
#[derive(Clone, Copy)]
enum Op {
    Up,
    Down,
    Remove,
}

/// The source, the direction and the stages. Switching the source starts its picks over.
pub fn rows(app: &SolveApp, host: &mut impl ToolBody, h: &mut HoleSeries, inputs: &mut Vec<SelInput>, active: &mut usize) -> bool {
    let mut source = usize::from(h.faces);
    render(
        host,
        [
            Field::choice("hole_series_source", "ui.hole_series.source", &mut source, &["ui.hole_series.sketch_points", "ui.hole_series.hole_faces"]),
            Field::toggle("hole_series_flip", "ui.hole_series.flip", &mut h.flip),
        ],
    );
    if (source == 1) != h.faces {
        h.faces = source == 1;
        *inputs = source_inputs(h.faces);
        *active = 0;
    }
    let bodies: Vec<String> = crate::open_meshing::session_world(&app.session).bodies.iter().map(|b| b.name.clone()).collect();
    let count = h.stages.len();
    let mut enter = false;
    let mut op = None;
    for (i, stage) in h.stages.iter_mut().enumerate() {
        let title = format!("{} {}", solidcraft_ui_text::tr_by_id("ui.hole_series.stage"), i + 1);
        let key = format!("hole_series_stage_{i}");
        let (submitted, asked) = stage_rows(host, &key, &title, stage, &bodies, i, count);
        enter |= submitted;
        if let Some(asked) = asked {
            op = Some((i, asked));
        }
    }
    match op {
        Some((i, Op::Remove)) => {
            h.stages.remove(i);
        }
        Some((i, Op::Up)) if i > 0 => h.stages.swap(i, i - 1),
        Some((i, Op::Down)) if i + 1 < count => h.stages.swap(i, i + 1),
        _ => {}
    }
    let mut add = false;
    if count < MAX_STAGES {
        render(host, [Field::action("hole_series_add_stage", "ui.hole_series.add_stage", true, &mut add)]);
    }
    if add {
        let stage = new_stage(app, &h.stages);
        h.stages.push(stage);
    }
    enter
}

/// One stage's rows and buttons: whether Enter was accepted in a field, and the button pressed.
fn stage_rows(host: &mut impl ToolBody, key: &str, title: &str, s: &mut Stage, bodies: &[String], i: usize, count: usize) -> (bool, Option<Op>) {
    let mut labels: Vec<&str> = bodies.iter().map(String::as_str).collect();
    if !s.body.is_empty() && !labels.contains(&s.body.as_str()) {
        labels.push(s.body.as_str());
    }
    let mut selected = labels.iter().position(|b| *b == s.body).unwrap_or(0);
    let body_id = format!("hole_series_body_{i}");
    let type_id = format!("hole_series_type_{i}");
    let up_id = format!("hole_series_move_up_{i}");
    let down_id = format!("hole_series_move_down_{i}");
    let remove_id = format!("hole_series_remove_stage_{i}");
    let (mut up, mut down, mut remove) = (false, false, false);
    let tap_hint = if s.thread.trim().is_empty() { "" } else { solidcraft_ui_text::tr_by_id("ui.hole_series.tap_drill") };
    let has_thread = !s.thread.trim().is_empty();
    let (enter, chosen) = {
        let kind = s.kind;
        let mut fields = vec![
            Field::choice(&body_id, "ui.hole_series.body", &mut selected, &labels),
            Field::choice(
                &type_id,
                "ui.hole_series.hole_type",
                &mut s.kind,
                &["ui.hole_series.simple", "ui.hole_series.counterbore", "ui.hole_series.countersink"],
            ),
            Field::positive("diameter", "ui.hole_series.diameter", &mut s.diameter, tap_hint),
            Field::positive("depth", "ui.hole_series.depth", &mut s.depth, solidcraft_ui_text::tr_by_id("ui.hole_series.through"))
                .with_help(solidcraft_ui_text::tr_by_id("ui.hole_series.depth_tip")),
        ];
        match kind {
            1 => fields.extend([
                Field::positive("cb_diameter", "ui.hole_series.cb_diameter", &mut s.cb_diameter, ""),
                Field::positive("cb_depth", "ui.hole_series.cb_depth", &mut s.cb_depth, ""),
            ]),
            2 => fields.extend([
                Field::positive("cs_diameter", "ui.hole_series.cs_diameter", &mut s.cs_diameter, ""),
                Field::expr("cs_angle", "ui.hole_series.cs_angle", &mut s.cs_angle, ""),
            ]),
            _ => {}
        }
        fields.push(
            Field::text("thread", "ui.hole_series.thread", &mut s.thread, solidcraft_ui_text::tr_by_id("ui.hole_series.no_thread"))
                .with_help(solidcraft_ui_text::tr_by_id("ui.hole_series.thread_tip")),
        );
        if has_thread {
            fields.extend([
                Field::positive(
                    "thread_depth",
                    "ui.hole_series.thread_depth",
                    &mut s.thread_depth,
                    solidcraft_ui_text::tr_by_id("ui.hole_series.full_length"),
                ),
                Field::toggle("modeled", "ui.hole_series.modeled", &mut s.modeled),
            ]);
        }
        fields.push(Field::control(
            "stage_actions",
            Control::Actions {
                buttons: vec![
                    (&up_id, "ui.hole_series.move_up", i > 0, &mut up),
                    (&down_id, "ui.hole_series.move_down", i + 1 < count, &mut down),
                    (&remove_id, "ui.hole_series.remove_stage", true, &mut remove),
                ],
            },
        ));
        let enter = render(host, [Field::section(key, title, true, fields)]);
        (enter, labels.get(selected).map(|b| (*b).to_string()))
    };
    if let Some(body) = chosen {
        s.body = body;
    }
    let op = if up {
        Some(Op::Up)
    } else if down {
        Some(Op::Down)
    } else if remove {
        Some(Op::Remove)
    } else {
        None
    };
    (enter, op)
}

pub fn commands(app: &SolveApp, h: &HoleSeries, inputs: &[SelInput]) -> Result<Vec<(String, Value)>, String> {
    let picks = crate::selection::items(inputs, 0);
    let mut args = Map::new();
    if h.faces {
        let faces: Vec<Value> = picks
            .iter()
            .filter_map(|x| match x {
                Sel::Face { body, point, .. } => {
                    let mut face = json!({"point": crate::selection::point_value(*point)});
                    if !body.is_empty() {
                        face["body"] = json!(body);
                    }
                    Some(face)
                }
                _ => None,
            })
            .collect();
        if faces.is_empty() {
            return Err(app.tr("error.hole_series_source").into());
        }
        args.insert("faces".into(), Value::Array(faces));
    } else {
        // The points are `sketch:point` ids; one series follows the points of one sketch.
        let mut sketch = None;
        let mut ids = Vec::new();
        for x in picks {
            if let Sel::SketchPoint { id } = x
                && let Some((sk, point)) = id.split_once(':')
                && let Ok(sk) = sk.parse::<u64>()
            {
                if *sketch.get_or_insert(sk) != sk {
                    return Err(app.tr("error.hole_series_sketches").into());
                }
                ids.push(point.to_string());
            }
        }
        let Some(sketch) = sketch else { return Err(app.tr("error.hole_series_source").into()) };
        args.insert("sketch".into(), json!(sketch));
        args.insert("points".into(), json!(ids));
    }
    if h.stages.is_empty() || h.stages.iter().any(|s| s.body.is_empty()) {
        return Err(app.tr("error.hole_series_stages").into());
    }
    if h.flip {
        args.insert("flip".into(), json!(true));
    }
    args.insert("stages".into(), Value::Array(h.stages.iter().map(Stage::params).collect()));
    Ok(vec![(CMD.into(), Value::Object(args))])
}

/// Edit Feature: the dialog of a stored Hole Series, its source picked again and its stages as
/// saved. Sketch points gone from their sketch are left out, and a hole wall that no longer
/// lies on a face is left unpicked.
pub fn for_feature(app: &SolveApp, kind: &FeatureKind) -> Option<(Kind, Vec<SelInput>, Map<String, Value>)> {
    let FeatureKind::HoleSeries { source, stages } = kind else {
        return None;
    };
    let mut h = HoleSeries { stages: stages.iter().map(Stage::of).collect(), ..HoleSeries::default() };
    let world = crate::open_meshing::session_world(&app.session);
    let items: Vec<Sel> = match source {
        HoleSeriesSource::SketchPoints { points } => {
            h.flip = points.flip;
            let kept = |id: &&String| world.sketch(points.sketch.0).is_none_or(|ss| ss.sketch.points.iter().any(|p| &p.id == *id));
            points.ids.iter().filter(kept).map(|id| Sel::SketchPoint { id: format!("{}:{id}", points.sketch) }).collect()
        }
        HoleSeriesSource::CylinderFaces { faces, flip } => {
            h.faces = true;
            h.flip = *flip;
            faces
                .iter()
                .filter_map(|f| {
                    // A face is found on the body it names, when the model still has one so called.
                    let only = f.body.as_ref().map(|b| b.0.as_str()).filter(|name| world.body(name).is_some());
                    crate::dialogs::face_sel_on(&app.session, only, f.face.0)
                })
                .collect()
        }
    };
    let mut inputs = source_inputs(h.faces);
    if let Some(input) = inputs.first_mut() {
        input.items = items;
    }
    Some((Kind::HoleSeries(h), inputs, Map::new()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Services;
    use solidcraft_engine::Session;
    use solidcraft_kernel::api::Vec3;

    fn new_app() -> SolveApp {
        SolveApp::new(Session::default(), Services::default())
    }

    fn new_series(app: &SolveApp) -> (HoleSeries, Vec<SelInput>) {
        let Some((Kind::HoleSeries(h), inputs)) = start(app, CMD) else { panic!("not a hole series") };
        (h, inputs)
    }

    /// The source picks, the direction and each stage's filled rows become the command's
    /// arguments; empty rows are left out, and a thread brings its own rows.
    #[test]
    fn hole_series_dialog_builds_the_command_args() {
        let app = new_app();
        let (mut h, mut inputs) = new_series(&app);
        assert_eq!((h.stages.len(), h.stages[0].diameter.as_str()), (1, "6 mm"));
        assert!(commands(&app, &h, &inputs).is_err(), "no points picked");
        inputs[0].items = vec![Sel::SketchPoint { id: "3:a".into() }, Sel::SketchPoint { id: "3:b".into() }];
        assert!(commands(&app, &h, &inputs).is_err(), "no body for the stage");
        h.stages[0].body = "TopPlate".into();
        let cmds = commands(&app, &h, &inputs).unwrap();
        assert_eq!(cmds[0].0, CMD);
        assert_eq!(cmds[0].1, json!({"sketch": 3, "points": ["a", "b"], "stages": [{"body": "TopPlate", "type": "simple", "diameter": "6 mm"}]}));
        h.flip = true;
        h.stages.push(Stage {
            body: "MidSpacer".into(),
            kind: 1,
            depth: "8 mm".into(),
            cb_diameter: "11 mm".into(),
            cb_depth: "6 mm".into(),
            cs_diameter: "12 mm".into(),
            thread: "M6".into(),
            thread_depth: "5 mm".into(),
            modeled: true,
            ..Stage::default()
        });
        let args = &commands(&app, &h, &inputs).unwrap()[0].1;
        assert_eq!(args["flip"], json!(true), "{args}");
        assert_eq!(
            args["stages"][1],
            json!({"body": "MidSpacer", "type": "counterbore", "depth": "8 mm", "cb_diameter": "11 mm", "cb_depth": "6 mm",
                "thread": "M6", "thread_depth": "5 mm", "modeled": true}),
            "{args}"
        );
        h.stages[1].kind = 2;
        h.stages[1].cs_angle = "90 deg".into();
        let args = &commands(&app, &h, &inputs).unwrap()[0].1;
        assert_eq!(args["stages"][1]["cs_diameter"], json!("12 mm"), "{args}");
        assert!(args["stages"][1].get("cb_diameter").is_none(), "{args}");
        inputs[0].items.push(Sel::SketchPoint { id: "4:c".into() });
        assert!(commands(&app, &h, &inputs).is_err(), "points of two sketches");
    }

    /// Picked hole faces are sent as points on their walls, with the body each was picked on.
    #[test]
    fn hole_series_faces_become_points_with_their_body() {
        let app = new_app();
        let (mut h, _) = new_series(&app);
        h.faces = true;
        h.stages[0].body = "TopPlate".into();
        let mut inputs = source_inputs(true);
        assert!(commands(&app, &h, &inputs).is_err(), "no hole faces picked");
        inputs[0].items = vec![Sel::Face { body: "BaseBlock".into(), index: 2, point: Vec3::new(1.0, 2.0, 3.0) }];
        let args = &commands(&app, &h, &inputs).unwrap()[0].1;
        assert_eq!(args["faces"], json!([{"point": [1.0, 2.0, 3.0], "body": "BaseBlock"}]), "{args}");
        assert!(args.get("sketch").is_none() && args.get("points").is_none(), "{args}");
    }

    /// Edit Feature refills the source, the direction and every row of a saved series, and OK
    /// sends the same stages back, a tap drill that follows its thread still left to it.
    #[test]
    fn hole_series_for_feature_sends_the_saved_series_back() {
        let app = new_app();
        let kind: FeatureKind = serde_json::from_value(json!({
            "type": "hole_series",
            "source": {"type": "sketch_points", "points": {"sketch": 3, "ids": ["a", "b"], "flip": true}},
            "stages": [
                {"body": "TopPlate", "diameter": "6.6 mm"},
                {"body": "MidSpacer", "diameter": "5 mm", "depth": "8 mm",
                    "hole": {"type": "counterbore", "cb_diameter": "11 mm", "cb_depth": "6 mm"},
                    "thread": "M6", "auto_thread_diameter": true, "thread_depth": "5 mm", "thread_class": "6H", "modeled": true}
            ]
        }))
        .unwrap();
        let (Kind::HoleSeries(h), inputs, extra) = for_feature(&app, &kind).unwrap() else { panic!("not a hole series") };
        assert!(extra.is_empty());
        assert_eq!((h.faces, h.flip, h.stages.len()), (false, true, 2));
        assert_eq!((h.stages[1].kind, h.stages[1].diameter.as_str(), h.stages[1].thread.as_str()), (1, "", "M6"));
        assert_eq!(inputs[0].items, vec![Sel::SketchPoint { id: "3:a".into() }, Sel::SketchPoint { id: "3:b".into() }]);
        let args = &commands(&app, &h, &inputs).unwrap()[0].1;
        assert_eq!(
            *args,
            json!({"sketch": 3, "points": ["a", "b"], "flip": true, "stages": [
                {"body": "TopPlate", "type": "simple", "diameter": "6.6 mm"},
                {"body": "MidSpacer", "type": "counterbore", "depth": "8 mm", "cb_diameter": "11 mm", "cb_depth": "6 mm",
                    "thread": "M6", "thread_depth": "5 mm", "thread_class": "6H", "modeled": true}]})
        );
        assert_eq!(
            for_feature(&app, &FeatureKind::Remove { bodies: Vec::new(), body_features: Vec::new() }).map(|_| ()),
            None,
            "another feature is not a series"
        );
    }

    /// A series that follows a round hole refills the wall pick on the body that holds it.
    #[test]
    fn hole_series_for_feature_picks_the_hole_wall_again() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"corner": [0, 0, 0], "length": 40, "width": 40, "height": 10, "body_name": "BaseBlock", "operation": "new"}))
            .unwrap();
        s.execute("solid.hole", &json!({"position": [20, 20, 10], "diameter": 8, "depth": 6, "name": "Pilot"})).unwrap();
        let app = SolveApp::new(s, Services::default());
        let kind = FeatureKind::HoleSeries {
            source: HoleSeriesSource::CylinderFaces {
                faces: vec![solidcraft_engine::doc::HoleSeriesFace {
                    face: solidcraft_engine::doc::FacePick(Vec3::new(24.0, 20.0, 7.0)),
                    body: None,
                }],
                flip: true,
            },
            stages: vec![serde_json::from_value(json!({"body": "BaseBlock", "diameter": "6 mm"})).unwrap()],
        };
        let (Kind::HoleSeries(h), inputs, _) = for_feature(&app, &kind).unwrap() else { panic!("not a hole series") };
        assert_eq!((h.faces, h.flip), (true, true));
        assert!(matches!(inputs[0].items.as_slice(), [Sel::Face { body, .. }] if body == "BaseBlock"), "{:?}", inputs[0].items);
        let args = &commands(&app, &h, &inputs).unwrap()[0].1;
        assert_eq!(args["faces"][0]["body"], json!("BaseBlock"), "{args}");
        assert_eq!(args["flip"], json!(true), "{args}");
    }

    /// Only the length rows in use that hold a value go through the design's unit.
    #[test]
    fn hole_series_lengths_are_the_rows_in_use() {
        let mut stage =
            Stage { diameter: "6".into(), kind: 1, cb_diameter: "11".into(), cb_depth: "6".into(), cs_diameter: "12".into(), ..Stage::default() };
        assert_eq!(stage.lengths().len(), 3);
        stage.kind = 2;
        stage.thread_depth = "4".into();
        assert_eq!(stage.lengths().len(), 3);
    }

    /// The rows draw for every stage, whatever its hole type and thread, and leave a stage as it was.
    #[test]
    fn hole_series_rows_draw_every_stage() {
        crate::i18n::install();
        let app = new_app();
        let (mut h, mut inputs) = new_series(&app);
        h.stages[0].body = "TopPlate".into();
        h.stages.push(Stage { body: "MidSpacer".into(), kind: 2, thread: "M6".into(), ..Stage::default() });
        let ctx = crate::fonts::test_context();
        let mut active = 0;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            crate::dialogs::tool_body::desktop_fields(ui, |host| {
                rows(&app, host, &mut h, &mut inputs, &mut active);
            });
        });
        output.textures_delta.clear();
        assert_eq!(h.stages.iter().map(|s| s.body.as_str()).collect::<Vec<_>>(), ["TopPlate", "MidSpacer"]);
        assert_eq!(inputs.len(), 1);
    }

    #[test]
    fn heavy_on_web_tracks_modeled_stage_threads() {
        let app = new_app();
        let (mut h, _) = new_series(&app);
        assert!(!heavy_on_web(&h));
        h.stages.push(Stage { body: "MidSpacer".into(), thread: "M6".into(), modeled: true, ..Stage::default() });
        assert!(heavy_on_web(&h));
    }
}
