//! Joint Plate (`frame.joint_plate`, #21885): plates over frame members meeting at joints. Picking
//! a face lists the joints in its plane (`frame.joint_plate.joints`), the nearest ticked; joints of
//! picked members are added by hand. The preview's checks (`dialogs_frame::joint_plate_checks`)
//! show under the settings. A rule set (`joint_rules`), built in or a company set from preferences
//! (`joint_rule_sets`), fills the spacings from its presets and, under Enforce, moves them up to a
//! bigger bolt's or a stricter set's minimums. Edges and Weld sets the edge preparation, chamfers
//! and welds; under Enforce a set change moves the fillet leg up to EN's least, and P3 the top
//! edge chamfer up to 2 mm.
use crate::{
    SolveApp,
    dialogs::{Dialog, Kind, shown_expr, tool_body::ToolBody},
    dialogs_fabrication_rules::Shown,
    selection::{BODIES, PLANAR_FACES, SelInput, items},
    tool_form::{Content, Control, Field},
};
use serde_json::{Map, Value, json};
use solidcraft_engine::{
    Sel,
    doc::{
        Expr, FeatureKind, Mat, PlaneRef, apply_point,
        expr::Kind as ValueKind,
        face_anchor,
        frame::short,
        joint_plate::{self, Edges, Level, Lines, MAX_JOINTS, MAX_MEMBERS, Pattern, Sides},
        joint_rules::{self, BOLTS, Company, Confidence, MAX_NAME_CHARS, Preset, Set, Snapshot, SteelGrade},
        series_sizes, tapped_thread,
        thread_forms::ThreadItem,
    },
};
use solidcraft_ui_intent::form::{CardDelete, ResultSeverity};

const COMMAND: &str = "frame.joint_plate";
const EDGES: [&str; 2] = ["straight", "arc"];
const SIDES: [&str; 2] = ["one", "both"];
const LINES: [&str; 3] = ["none", "one", "two"];
const PATTERNS: [&str; 2] = ["opposite", "staggered"];
// The rule set's choices as the command takes them, in the dialog's order.
const SETS: [&str; 2] = ["none", "eurocode"];
const MODES: [&str; 2] = ["enforce", "warn"];
const PRESETS: [&str; 3] = ["minimum", "typical", "custom"];
const BOLT_GRADES: [&str; 4] = ["4.6", "5.6", "8.8", "10.9"];
const EXCS: [&str; 4] = ["exc1", "exc2", "exc3", "exc4"];
const EDGE_GRADES: [&str; 3] = ["p1", "p2", "p3"];
const HOLE_MAKING: [&str; 2] = ["drilled", "punched"];
const CUSTOM: usize = 2;
// What goes through the holes, as the command takes it; a rivet and a plug weld take no bolt.
const FIXINGS: [&str; 4] = ["bolt", "rivet", "setscrew", "plug_weld"];
const RIVET: usize = 1;
const SETSCREW: usize = 2;
const PLUG_WELD: usize = 3;
const STEELS: [SteelGrade; 5] = [SteelGrade::S235, SteelGrade::S275, SteelGrade::S355, SteelGrade::S420, SteelGrade::S460];
// The weld settings as the command takes them, in the dialog's order.
const PREPS: [&str; 3] = ["square", "bevel_top", "bevel_under"];
const SQUARE: usize = 0;
const OVERHANGS: [&str; 2] = ["flare", "none"];
const FLARE: usize = 0;
const PROCESSES: [&str; 2] = ["gmaw", "smaw"];
const FINISHES: [&str; 2] = ["paint", "galvanized"];

#[derive(Clone, Debug)]
pub struct JointPlate {
    pub joints: Vec<JointRow>,
    /// The face pick the joints were last found for.
    pub found_for: Option<Value>,
    /// Why finding the joints failed.
    pub find_error: Option<String>,
    /// Finding the joints listed none.
    pub found_none: bool,
    /// The last Add Joint refusal.
    pub note: Option<String>,
    /// The stored joints past [`MAX_JOINTS`] an edit couldn't list: OK refuses rather than drop them.
    pub dropped: usize,
    pub reach: String,
    pub fit: bool,
    pub fit_holes: String,
    pub edges: usize,
    pub thickness: String,
    pub sides: usize,
    pub cutback: String,
    pub setback: String,
    pub lines: usize,
    pub pattern: usize,
    pub hole_diameter: String,
    pub edge_distance: String,
    pub pitch: String,
    pub gauge: String,
    pub end_clearance: String,
    /// An index into [`FIXINGS`].
    pub fixing: usize,
    /// A setscrew's thread without a rule set, an index into [`threads`].
    pub thread: usize,
    /// The edge preparation, an index into [`PREPS`].
    pub prep: usize,
    /// The fillet leg; empty: min(6 mm, t), left out of the command.
    pub leg: String,
    pub angle: String,
    pub land: String,
    pub top_chamfer: String,
    /// Indices into [`OVERHANGS`], [`PROCESSES`] and [`FINISHES`].
    pub overhang: usize,
    pub process: usize,
    pub finish: usize,
    pub hole_chamfer: String,
    /// The leg or top edge chamfer the last rules change moved up under Enforce, one note each.
    pub weld_moved: Vec<String>,
    pub rules: Rules,
    /// The bolt the last set change moved into the set's list, and the spacings the last bolt or set
    /// change moved up under Enforce, one note each.
    pub moved: Vec<String>,
    /// The rule set Manage… asked the Fabrication Rules window for.
    pub(crate) manage: Option<Shown>,
    /// Just opened: the last dialog's Fabrication Rules window is still to close.
    pub(crate) fresh: bool,
    /// Editing: the step's id, which finding the joints leaves out as `timeline.redefine` does.
    pub step: Option<u64>,
    /// The values of the rows that can be hidden as the dialog opened with them: an edited plate's
    /// saved ones, a new plate's defaults. A hidden row sends this, so an edit keeps what was saved
    /// there (its expression too) and a draft typed into a row now hidden is neither checked nor kept.
    pub opened: Hidden,
}

/// The rows of a [`JointPlate`] that can be hidden: the reach (while fitted), the hole sizes
/// (without hole lines) and the gauge (without two lines).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hidden {
    pub reach: String,
    pub hole_diameter: String,
    pub edge_distance: String,
    pub pitch: String,
    pub gauge: String,
    pub end_clearance: String,
}

impl Hidden {
    fn of(k: &JointPlate) -> Self {
        Hidden {
            reach: k.reach.clone(),
            hole_diameter: k.hole_diameter.clone(),
            edge_distance: k.edge_distance.clone(),
            pitch: k.pitch.clone(),
            gauge: k.gauge.clone(),
            end_clearance: k.end_clearance.clone(),
        }
    }
}

/// The rule set and its choices, each an index into its word list (`SETS`, `MODES`…; `bolt` into
/// [`BOLTS`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Rules {
    pub set: usize,
    /// The company set chosen, as its definition (`set` is then its base, Eurocode): copied from
    /// preferences when picked, or the one an edited plate stores.
    pub company: Option<Company>,
    pub mode: usize,
    pub bolt: usize,
    pub preset: usize,
    pub bolt_grade: usize,
    pub exc: usize,
    pub edge_grade: usize,
    pub holes: usize,
    pub exposed: bool,
    /// The members' steel, an index into [`STEELS`].
    pub steel: usize,
    /// The company set was picked from preferences in this dialog, so it follows the Fabrication
    /// Rules window's saves; an edited plate's own stored set doesn't.
    pub from_library: bool,
}

impl Default for Rules {
    /// None; once a set is chosen, Enforce, M20, Typical, 8.8, EXC2, P1, drilled, exposed and S355,
    /// as the command defaults them.
    fn default() -> Self {
        let bolt = BOLTS.iter().position(|(n, _)| *n == "M20").unwrap_or_default();
        Rules {
            set: 0,
            company: None,
            mode: 0,
            bolt,
            preset: 1,
            bolt_grade: 2,
            exc: 1,
            edge_grade: 0,
            holes: 0,
            exposed: true,
            steel: 2,
            from_library: false,
        }
    }
}

/// One joint in the list.
#[derive(Clone, Debug, PartialEq)]
pub struct JointRow {
    /// The `{face, body, index, path?}` pick the command takes; null when an edit lost it.
    pub face: Value,
    pub members: Vec<String>,
    /// Each member's own reach; empty means the shared one.
    pub reach: Vec<String>,
    pub on: bool,
    /// Found by the last face pick: replaced by the next one unless ticked, then kept on its face.
    pub found: bool,
    /// Member lines an edit couldn't find.
    pub missing: Vec<String>,
}

impl Default for JointPlate {
    fn default() -> Self {
        let mut k = Self {
            joints: Vec::new(),
            found_for: None,
            find_error: None,
            found_none: false,
            note: None,
            dropped: 0,
            reach: "150 mm".into(),
            fit: false,
            fit_holes: "2".into(),
            edges: 0,
            thickness: "10 mm".into(),
            sides: 0,
            cutback: "0 mm".into(),
            setback: "0 mm".into(),
            // A joint plate is usually bolted; None is one click away.
            lines: 1,
            pattern: 0,
            hole_diameter: "22 mm".into(),
            edge_distance: "30 mm".into(),
            pitch: "60 mm".into(),
            gauge: "55 mm".into(),
            end_clearance: "30 mm".into(),
            fixing: 0,
            // M20 fits the default 22 mm clearance hole, as the default bolt does.
            thread: threads().iter().position(|t| t == "M20").unwrap_or_default(),
            // Ruling 5: square edges, no chamfers, the leg following the plate's thickness.
            prep: SQUARE,
            leg: String::new(),
            angle: "45 deg".into(),
            land: "2 mm".into(),
            top_chamfer: joint_plate::NO_CHAMFER.into(),
            overhang: FLARE,
            process: 0,
            finish: 0,
            hole_chamfer: joint_plate::NO_CHAMFER.into(),
            weld_moved: Vec::new(),
            rules: Rules::default(),
            moved: Vec::new(),
            manage: None,
            fresh: true,
            step: None,
            opened: Hidden::default(),
        };
        k.opened = Hidden::of(&k);
        k
    }
}

pub fn start(_: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    (id == COMMAND).then(|| {
        let inputs = vec![SelInput::new("ui.joint_plate.face", PLANAR_FACES, false), SelInput::new("ui.joint_plate.members", BODIES, true)];
        (Kind::JointPlate(Box::default()), inputs)
    })
}

/// The edit form of step `id`: the stored settings as shown, and each stored joint a ticked row
/// on its own face, a member whose body is gone kept by its line id in `missing`. Members and faces
/// are looked up in the state the step is built in, as its evaluation and `timeline.redefine` do.
/// The face input starts with the first joint's face, already found for, so opening doesn't
/// search again.
pub fn for_feature(app: &SolveApp, id: u64, kind: &FeatureKind, component: u64, frame: &Mat) -> Option<(Kind, Vec<SelInput>, Map<String, Value>)> {
    let FeatureKind::FrameJointPlate {
        joints,
        reach,
        fit_holes,
        edges,
        thickness,
        sides,
        cutback,
        setback,
        lines,
        pattern,
        hole_diameter,
        edge_distance,
        pitch,
        gauge,
        end_clearance,
        fixing,
        thread,
        rules,
        weld,
        hole_chamfer,
        ..
    } = kind
    else {
        return None;
    };
    let (_, mut inputs) = start(app, COMMAND)?;
    let length = |e: &Expr| shown_expr(e, ValueKind::Length);
    let doc = &app.session.doc;
    let state = app.session.model.state_before(id);
    // The pick on the stored plane, as Gusset's edit maps a support back.
    let face = |plane: &PlaneRef| {
        let PlaneRef::Face { at, .. } = plane else { return None };
        let anchor = face_anchor::plane_face_anchor(plane)?;
        let body = state.body(&anchor.target.body)?;
        let on = doc.resolve_face_anchor(anchor, component, &state).ok()?;
        let pick = solidcraft_feature_frames::frames_route::gusset_support_pick(&on, *at);
        // A face split since: the piece the plate was picked on, as its evaluation resolves it.
        let indices = doc.configuration_face_indices(body, &anchor.target).ok()?;
        let index = body.body.face_at(pick, 1e-3).filter(|i| indices.contains(i)).or_else(|| indices.first().copied())?;
        let point = apply_point(frame, pick);
        Some(Sel::Face { body: doc.world_body_name(&state, &body.name, anchor.component, &anchor.path), index, point })
    };
    let mut rows = Vec::new();
    let mut first = None;
    for joint in joints.iter().take(MAX_JOINTS) {
        let pick = face(&joint.plane);
        let face = pick.as_ref().and_then(face_json);
        if rows.is_empty() {
            first = pick;
        }
        let (mut members, mut missing) = (Vec::new(), Vec::new());
        // A design file's list is hostile: one past the most a joint takes makes OK refuse it.
        for m in joint.members.iter().take(MAX_MEMBERS + 1) {
            // By the body's own name, as `frame.joint_plate.joints` lists it.
            match joint_plate::line_body(&state, m.member.feature.0, &m.member.line) {
                Some(body) => members.push(body.name.clone()),
                None => {
                    members.push(m.member.line.clone());
                    missing.push(m.member.line.clone());
                }
            }
        }
        let reach = joint.members.iter().take(MAX_MEMBERS + 1).map(|m| m.reach.as_ref().map(length).unwrap_or_default()).collect();
        rows.push(JointRow { face: face.unwrap_or(Value::Null), members, reach, on: true, found: false, missing });
    }
    if let Some(input) = inputs.first_mut() {
        input.items = first.into_iter().collect();
    }
    let dropped = joints.len().saturating_sub(MAX_JOINTS);
    let mut k = JointPlate {
        joints: rows,
        note: (dropped > 0).then(|| too_many(joints.len())),
        dropped,
        found_for: face_pick(&inputs),
        reach: length(reach),
        fit: fit_holes.is_some(),
        fit_holes: fit_holes.map_or_else(|| JointPlate::default().fit_holes, |n| n.to_string()),
        edges: usize::from(*edges == Edges::Arc),
        thickness: length(thickness),
        sides: usize::from(*sides == Sides::Both),
        cutback: length(cutback),
        setback: length(setback),
        lines: match lines {
            Lines::None => 0,
            Lines::One => 1,
            Lines::Two => 2,
        },
        pattern: usize::from(*pattern == Pattern::Staggered),
        hole_diameter: length(hole_diameter),
        edge_distance: length(edge_distance),
        pitch: length(pitch),
        gauge: length(gauge),
        end_clearance: length(end_clearance),
        fixing: at(&FIXINGS, fixing, 0),
        // By the thread's own name, so another spelling of it ("M20x2.5") is still M20; a thread
        // the list doesn't have (a hostile file) shows as the default.
        thread: thread
            .as_deref()
            .and_then(|s| tapped_thread(s).ok())
            .and_then(|t| threads().iter().position(|x| *x == t.designation))
            .unwrap_or(JointPlate::default().thread),
        rules: rules.as_ref().map_or_else(Rules::default, |r| {
            let d = Rules::default();
            Rules {
                set: at(&SETS, &r.snapshot.set, d.set),
                company: r.snapshot.company.clone(),
                mode: at(&MODES, &r.mode, d.mode),
                bolt: BOLTS.iter().position(|(n, _)| *n == r.bolt).unwrap_or(d.bolt),
                preset: at(&PRESETS, &r.preset, d.preset),
                bolt_grade: at(&BOLT_GRADES, &r.bolt_grade, d.bolt_grade),
                exc: at(&EXCS, &r.exc, d.exc),
                edge_grade: at(&EDGE_GRADES, &r.edge_grade, d.edge_grade),
                holes: at(&HOLE_MAKING, &r.holes, d.holes),
                exposed: r.exposed,
                steel: STEELS.iter().position(|s| *s == r.steel).unwrap_or(d.steel),
                from_library: false,
            }
        }),
        prep: at(&PREPS, &weld.prep, SQUARE),
        leg: weld.leg.as_ref().map(length).unwrap_or_default(),
        angle: shown_expr(&weld.angle, ValueKind::Angle),
        land: length(&weld.land),
        top_chamfer: length(&weld.top_chamfer),
        overhang: at(&OVERHANGS, &weld.overhang, FLARE),
        process: at(&PROCESSES, &weld.process, 0),
        finish: at(&FINISHES, &weld.finish, 0),
        hole_chamfer: length(hole_chamfer),
        step: Some(id),
        ..JointPlate::default()
    };
    k.opened = Hidden::of(&k);
    Some((Kind::JointPlate(Box::new(k)), inputs, Map::new()))
}

/// The form: the joints found on the picked face, the rule set, then the outline, holes, weld and
/// the preview's checks. True when Enter was pressed in a field.
pub fn rows(app: &SolveApp, host: &mut impl ToolBody, d: &mut Dialog) -> bool {
    let Kind::JointPlate(k) = &mut d.kind else { return false };
    sync(app, k, &d.inputs);
    let mut enter = joint_rows(app, host, k, &mut d.inputs);
    let was = k.rules.clone();
    rule_rows(app, host, k);
    rules_changed(app, k, &was);
    let fixing = k.fixing;
    enter |= outline_rows(app, host, k);
    let (typed, pattern) = (spacings(k), k.pattern);
    enter |= hole_rows(app, host, k);
    spacings_changed(k, &typed, pattern);
    if k.fixing != fixing {
        fixing_changed(app, k);
    }
    let typed = [k.leg.clone(), k.top_chamfer.clone()];
    enter |= weld_rows(app, host, k);
    // A leg or chamfer typed clears the bump's notes.
    if typed != [k.leg.as_str(), k.top_chamfer.as_str()] {
        k.weld_moved.clear();
    }
    let checks = check_lines(app);
    let ids: Vec<String> = (0..checks.len()).map(|i| format!("check:{i}")).collect();
    let lines = ids.iter().zip(&checks).map(|(id, (text, tone))| status(id, text, *tone)).collect();
    enter | host.show([Field::section("joint_plate_checks", "ui.joint_plate.checks", true, lines)])
}

/// The Fabrication Rules window over the dialog: opened by Manage…, not brought back by a dialog
/// opened afresh; the dialog follows the set it saves, renames or deletes. Whether it was open.
pub(crate) fn rules_window(ctx: &egui::Context, app: &mut SolveApp, k: &mut JointPlate) -> bool {
    if std::mem::take(&mut k.fresh) {
        crate::dialogs_fabrication_rules::close(ctx);
    }
    if let Some(shown) = k.manage.take() {
        crate::dialogs_fabrication_rules::open(ctx, &app.preferences.joint_rule_sets, shown);
    }
    let (open, changed) = crate::dialogs_fabrication_rules::show(ctx, app);
    if let Some((old, new)) = changed {
        company_changed(app, k, &old, new.as_ref());
    }
    open
}

/// A line of text in `severity`'s colour.
fn status<'a>(id: &'a str, text: &'a str, severity: ResultSeverity) -> Field<'a> {
    match severity {
        ResultSeverity::Normal => Field::status(id, text),
        ResultSeverity::Warning => Field::warning(id, text),
        ResultSeverity::Error => Field::error_status(id, text),
    }
}

/// The plate's outline, reach, thickness and sides.
fn outline_rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut JointPlate) -> bool {
    let edges = [tr!(app, "ui.joint_plate.straight"), tr!(app, "ui.joint_plate.arc")];
    let reach_by = [tr!(app, "ui.joint_plate.typed"), tr!(app, "ui.joint_plate.fit")];
    let sides = [tr!(app, "ui.joint_plate.one_side"), tr!(app, "ui.joint_plate.both_sides")];
    let count = |text: &str| text.trim().parse::<f64>().ok();
    let fit = fitting(k);
    let mut by = usize::from(k.fit);
    let mut fields = vec![Field::choice("joint_plate_edges", tr!(app, "ui.joint_plate.edges"), &mut k.edges, &edges)];
    // Reaches are fitted to holes only when there are hole lines; the choice is kept for them.
    if k.lines != 0 {
        fields.push(Field::choice("joint_plate_reach_by", tr!(app, "ui.joint_plate.reach_by"), &mut by, &reach_by));
    }
    fields.push(if fit {
        let range = 1..=i64::from(joint_plate::MAX_HOLES_PER_RUN);
        let control = Control::Count { label: tr!(app, "ui.joint_plate.fit_holes"), value: &mut k.fit_holes, range, evaluate: &count };
        Field::control("joint_plate_fit_holes", control)
    } else {
        Field::expr("joint_plate_reach", tr!(app, "ui.joint_plate.reach"), &mut k.reach, "")
    });
    fields.extend([
        Field::expr("joint_plate_thickness", tr!(app, "ui.thickness"), &mut k.thickness, ""),
        Field::choice("joint_plate_sides", tr!(app, "ui.joint_plate.sides"), &mut k.sides, &sides),
        Field::expr("joint_plate_cutback", tr!(app, "ui.joint_plate.cutback"), &mut k.cutback, ""),
        Field::expr("joint_plate_setback", tr!(app, "ui.joint_plate.setback"), &mut k.setback, ""),
    ]);
    let enter = host.show([Field::section("joint_plate_outline", "ui.joint_plate.outline", true, fields)]);
    k.fit = by == 1;
    enter
}

/// The hole lines and, with some, their sizes and spacings, then what a bolt or set change moved.
fn hole_rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut JointPlate) -> bool {
    let lines = [tr!(app, "ui.joint_plate.no_lines"), tr!(app, "ui.joint_plate.one_line"), tr!(app, "ui.joint_plate.two_lines")];
    let patterns = [tr!(app, "ui.joint_plate.opposite"), tr!(app, "ui.joint_plate.staggered")];
    let fixings = [
        tr!(app, "ui.joint_plate.bolt"),
        tr!(app, "ui.joint_plate.rivet"),
        tr!(app, "ui.joint_plate.setscrew"),
        tr!(app, "ui.joint_plate.plug_weld"),
    ];
    let threads = threads();
    let threads: Vec<&str> = threads.iter().map(String::as_str).collect();
    let (shown, fixing, hole) = (k.lines, k.fixing, hole_text(k));
    let mut fields = vec![Field::choice("joint_plate_lines", tr!(app, "ui.joint_plate.lines"), &mut k.lines, &lines)];
    if shown != 0 {
        fields.push(Field::choice("joint_plate_fixing", tr!(app, "ui.joint_plate.fixing"), &mut k.fixing, &fixings));
        // Without a rule set a setscrew's thread is chosen.
        if fixing == SETSCREW && hole.is_none() {
            fields.push(Field::choice("joint_plate_thread", tr!(app, "ui.joint_plate.thread"), &mut k.thread, &threads));
        }
        // A rivet's hole and a plug's diameter are typed; under a rule set a bolt's or setscrew's
        // hole is the bolt's.
        let label = match fixing {
            RIVET => tr!(app, "ui.joint_plate.rivet_hole"),
            PLUG_WELD => tr!(app, "ui.joint_plate.plug_diameter"),
            _ => tr!(app, "ui.joint_plate.hole_diameter"),
        };
        fields.extend([
            match hole.as_deref().filter(|_| takes_bolt(fixing)) {
                Some(text) => Field::value("joint_plate_hole_diameter", label, text),
                None => Field::expr("joint_plate_hole_diameter", label, &mut k.hole_diameter, ""),
            },
            Field::expr("joint_plate_edge_distance", tr!(app, "ui.joint_plate.edge_distance"), &mut k.edge_distance, ""),
            Field::expr("joint_plate_pitch", tr!(app, "ui.joint_plate.pitch"), &mut k.pitch, ""),
            Field::expr("joint_plate_end_clearance", tr!(app, "ui.joint_plate.end_clearance"), &mut k.end_clearance, ""),
        ]);
        if fixing != PLUG_WELD {
            fields.push(Field::expr("joint_plate_hole_chamfer", tr!(app, "ui.joint_plate.hole_chamfer"), &mut k.hole_chamfer, ""));
        }
    }
    if shown == 2 {
        fields.extend([
            Field::choice("joint_plate_pattern", tr!(app, "ui.joint_plate.pattern"), &mut k.pattern, &patterns),
            Field::expr("joint_plate_gauge", tr!(app, "ui.joint_plate.gauge"), &mut k.gauge, ""),
        ]);
    }
    let ids: Vec<String> = (0..k.moved.len()).map(|i| format!("moved:{i}")).collect();
    fields.extend(ids.iter().zip(&k.moved).map(|(id, note)| Field::status(id, note)));
    host.show([Field::section("joint_plate_holes", "ui.joint_plate.holes", true, fields)])
}

/// The entries of a list a choice offers: those `listed`, and the one chosen even when it isn't
/// (a stored value from another set), so the row never reads as another entry.
struct Offered {
    shown: Vec<usize>,
    pick: usize,
}

impl Offered {
    fn new(chosen: usize, count: usize, listed: impl Fn(usize) -> bool) -> Self {
        let shown: Vec<usize> = (0..count).filter(|&i| i == chosen || listed(i)).collect();
        let pick = shown.iter().position(|&i| i == chosen).unwrap_or_default();
        Offered { shown, pick }
    }

    fn names<'a>(&self, all: &[&'a str]) -> Vec<&'a str> {
        self.shown.iter().filter_map(|&i| all.get(i).copied()).collect()
    }

    /// The entry chosen now, `was` the one before.
    fn chosen(&self, was: usize) -> usize {
        self.shown.get(self.pick).copied().unwrap_or(was)
    }
}

/// The Edges and Weld section: the preparation, then a square edge's fillet leg or a bevel's angle
/// and land, the top edge chamfer, the overhang's weld (its process only for a flare) and the
/// finish. A setting that doesn't apply is kept while hidden, as the command keeps it.
fn weld_rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut JointPlate) -> bool {
    let preps = [tr!(app, "ui.joint_plate.square"), tr!(app, "ui.joint_plate.bevel_top"), tr!(app, "ui.joint_plate.bevel_under")];
    let overhangs = [tr!(app, "ui.joint_plate.flare"), tr!(app, "ui.joint_plate.not_welded")];
    let processes = [tr!(app, "ui.joint_plate.gmaw"), tr!(app, "ui.joint_plate.smaw")];
    let finishes = [tr!(app, "ui.joint_plate.paint"), tr!(app, "ui.joint_plate.galvanized")];
    let (prep, overhang) = (k.prep, k.overhang);
    let mut fields = vec![
        Field::choice("joint_plate_prep", tr!(app, "ui.joint_plate.prep"), &mut k.prep, &preps),
        // Ruling 6: named from each plate's outer face, not world up.
        Field::status("joint_plate_prep_hint", tr!(app, "ui.joint_plate.prep_hint")),
    ];
    if prep == SQUARE {
        fields.push(Field::expr("joint_plate_leg", tr!(app, "ui.joint_plate.leg"), &mut k.leg, tr!(app, "ui.joint_plate.leg_hint")));
    } else {
        fields.extend([
            Field::expr("joint_plate_bevel_angle", tr!(app, "ui.joint_plate.bevel_angle"), &mut k.angle, ""),
            Field::expr("joint_plate_land", tr!(app, "ui.joint_plate.land"), &mut k.land, ""),
        ]);
    }
    fields.extend([
        Field::expr("joint_plate_top_chamfer", tr!(app, "ui.joint_plate.top_chamfer"), &mut k.top_chamfer, ""),
        Field::choice("joint_plate_overhang", tr!(app, "ui.joint_plate.overhang"), &mut k.overhang, &overhangs),
    ]);
    if overhang == FLARE {
        fields.push(Field::choice("joint_plate_process", tr!(app, "ui.joint_plate.process"), &mut k.process, &processes));
    }
    fields.push(Field::choice("joint_plate_finish", tr!(app, "ui.joint_plate.finish"), &mut k.finish, &finishes));
    let ids: Vec<String> = (0..k.weld_moved.len()).map(|i| format!("moved:{i}")).collect();
    fields.extend(ids.iter().zip(&k.weld_moved).map(|(id, note)| Field::status(id, note)));
    host.show([Field::section("joint_plate_weld", "ui.joint_plate.edges_weld", true, fields)])
}

/// The Checks section: the previewed plate's checks or the preview's error; "…" while the preview
/// computes (what it shows is for other inputs) or before it has made a plate.
pub(crate) fn check_lines(app: &SolveApp) -> Vec<(String, ResultSeverity)> {
    if app.preview.busy {
        return vec![("…".into(), ResultSeverity::Normal)];
    }
    if let Some(checks) = app.preview.joint_plate_checks.as_deref().filter(|c| !c.is_empty()) {
        let tone = |l: Level| match l {
            Level::Ok | Level::Info => ResultSeverity::Normal,
            Level::Warn => ResultSeverity::Warning,
            Level::Error => ResultSeverity::Error,
        };
        // A rule's check, then where it comes from: "clause · edition · checked".
        let source = |c: &joint_plate::Check| {
            let clause = c.clause.clone()?;
            let word = |m| if m == Confidence::Checked { "ui.joint_plate.checked" } else { "ui.joint_plate.unconfirmed" };
            let mark = c.confidence.map(|m| app.tr(word(m)).to_string());
            let parts: Vec<String> = std::iter::once(clause).chain(c.edition.clone()).chain(mark).filter(|p| !p.is_empty()).collect();
            Some((parts.join(" · "), ResultSeverity::Normal))
        };
        return checks.iter().flat_map(|c| std::iter::once((c.text.clone(), tone(c.level))).chain(source(c))).collect();
    }
    if let Some(error) = &app.preview.error {
        return vec![(error.clone(), ResultSeverity::Error)];
    }
    let made = app.preview.active && app.preview.joint_plate_checks.is_some();
    vec![(if made { tr!(app, "ui.joint_plate.no_checks").to_string() } else { "…".into() }, ResultSeverity::Normal)]
}

/// The Rules section: the set, and with one its mode, bolt, preset, fabrication choices and steel.
/// The bolt list is the company set's when it has one; a rivet or plug weld has no bolt, bolt grade
/// or preset (the command takes them as Custom).
fn rule_rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut JointPlate) {
    let editing = k.step.is_some();
    let bolted = takes_bolt(k.fixing);
    let r = &mut k.rules;
    let (sets, mut pick) = set_choices(app, r, editing);
    let was = pick;
    let sets: Vec<&str> = sets.iter().map(String::as_str).collect();
    let modes = [tr!(app, "ui.joint_plate.enforce"), tr!(app, "ui.joint_plate.warn_only")];
    let snapshot = rule_bolt(r).map(|(s, _)| s);
    let mut bolts = Offered::new(r.bolt, BOLTS.len(), |i| bolt_in(snapshot.as_ref(), i));
    let bolt_names = bolts.names(&BOLTS.iter().map(|b| b.0).collect::<Vec<_>>());
    let presets = [tr!(app, "ui.joint_plate.minimum"), tr!(app, "ui.joint_plate.typical"), tr!(app, "ui.joint_plate.custom")];
    let excs = [tr!(app, "ui.joint_plate.exc1"), tr!(app, "ui.joint_plate.exc2"), tr!(app, "ui.joint_plate.exc3"), tr!(app, "ui.joint_plate.exc4")];
    let grades = [tr!(app, "ui.joint_plate.p1"), tr!(app, "ui.joint_plate.p2"), tr!(app, "ui.joint_plate.p3")];
    let making = [tr!(app, "ui.joint_plate.drilled"), tr!(app, "ui.joint_plate.punched")];
    let steels = STEELS.map(SteelGrade::name);
    let mut manage = false;
    let mut fields = vec![
        Field::choice("joint_plate_rule_set", tr!(app, "ui.joint_plate.rule_set"), &mut pick, &sets),
        Field::action("joint_plate_manage_rules", tr!(app, "ui.joint_rules.manage"), true, &mut manage),
    ];
    if r.set != 0 {
        fields.push(Field::choice("joint_plate_mode", tr!(app, "ui.joint_plate.mode"), &mut r.mode, &modes));
        if bolted {
            fields.extend([
                Field::choice("joint_plate_bolt", tr!(app, "ui.joint_plate.bolt"), &mut bolts.pick, &bolt_names),
                Field::choice("joint_plate_preset", tr!(app, "ui.joint_plate.preset"), &mut r.preset, &presets),
                Field::choice("joint_plate_bolt_grade", tr!(app, "ui.joint_plate.bolt_grade"), &mut r.bolt_grade, &BOLT_GRADES),
            ]);
        }
        fields.extend([
            Field::choice("joint_plate_steel", tr!(app, "ui.joint_plate.steel"), &mut r.steel, &steels),
            Field::choice("joint_plate_exc", tr!(app, "ui.joint_plate.exc"), &mut r.exc, &excs),
            Field::choice("joint_plate_edge_grade", tr!(app, "ui.joint_plate.edge_grade"), &mut r.edge_grade, &grades),
            Field::choice("joint_plate_hole_making", tr!(app, "ui.joint_plate.hole_making"), &mut r.holes, &making),
            Field::toggle("joint_plate_exposed", tr!(app, "ui.joint_plate.exposed"), &mut r.exposed),
        ]);
    }
    host.show([Field::section("joint_plate_rules", "ui.joint_plate.rules", true, fields)]);
    r.bolt = bolts.chosen(r.bolt);
    if pick != was {
        choose_set(app, r, pick);
    }
    if manage {
        let library = &app.preferences.joint_rule_sets;
        k.manage = Some(match &r.company {
            Some(c) if library.get(&c.name) == Some(c) => Shown::Company(c.name.clone()),
            _ => Shown::Builtin(if r.set == 0 { Set::None } else { Set::Eurocode }),
        });
    }
}

/// Whether fixing `i` of [`FIXINGS`] takes a bolt (a bolt or a setscrew), and so a preset.
fn takes_bolt(i: usize) -> bool {
    !matches!(i, RIVET | PLUG_WELD)
}

/// The ISO metric coarse threads M3–M36 a setscrew takes without a rule set, as the command takes
/// them ("M12").
pub(crate) fn threads() -> Vec<String> {
    series_sizes(ThreadItem::IsoMetricCoarse)
        .into_iter()
        .filter(|name| tapped_thread(name).is_ok_and(|t| (3.0..=36.0).contains(&t.major_diameter)))
        .collect()
}

/// After the Fixing row changed: a bolt or setscrew again takes the set's bolt and its preset, or
/// under Custom and Enforce the bump to the bolt's minimums.
pub(crate) fn fixing_changed(app: &SolveApp, k: &mut JointPlate) {
    if takes_bolt(k.fixing) {
        k.moved.clear();
        bolt_into_set(k);
        if k.rules.preset != CUSTOM {
            fill(k);
        } else if k.rules.mode == 0 {
            bump(app, k);
        }
    }
}

/// The set picker's choices: None, Eurocode, the company sets in preferences, then the company set
/// the plate stores when preferences don't have it as stored (Review Focus 2: deleted or changed
/// since), marked as saved in the plate when `editing` one; and the one chosen.
pub(crate) fn set_choices(app: &SolveApp, r: &Rules, editing: bool) -> (Vec<String>, usize) {
    let library = app.preferences.joint_rule_sets.sets();
    let mut sets = vec![tr!(app, "ui.joint_plate.set_none").to_string(), tr!(app, "ui.joint_plate.set_eurocode").to_string()];
    sets.extend(library.iter().map(|c| c.name.clone()));
    let chosen = match &r.company {
        None => r.set.min(1),
        Some(c) => match library.iter().position(|s| s == c) {
            Some(i) => i + 2,
            None => {
                // A design file's name is hostile: shown cut to the longest a set takes.
                let name: String = c.name.chars().take(MAX_NAME_CHARS).collect();
                sets.push(if editing { solidcraft_ui_text::format("ui.joint_plate.set_saved", &[("name", &name)]) } else { name });
                sets.len() - 1
            }
        },
    };
    (sets, chosen)
}

/// Choosing entry `i` of [`set_choices`]: a company set's definition is copied in; the stored one,
/// listed after the preferences' sets, is kept.
pub(crate) fn choose_set(app: &SolveApp, r: &mut Rules, i: usize) {
    let library = app.preferences.joint_rule_sets.sets();
    r.from_library = i >= 2 && library.get(i - 2).is_some();
    (r.set, r.company) = match i {
        0 => (0, None),
        1 => (1, None),
        i => (1, library.get(i - 2).cloned().or_else(|| r.company.clone())),
    };
}

/// The Fabrication Rules window saved, renamed (`new`) or deleted (none) company set `old`. A dialog
/// that has `old` chosen follows it, as a set change: Ruling 7's bolt move, then the preset or the
/// bump. Deleted, a new plate falls back to Eurocode with a note; a plate being edited keeps the
/// copy it stores, and follows a save only of a set picked from preferences in the edit, not of
/// one that merely equals the set it stores.
pub(crate) fn company_changed(app: &SolveApp, k: &mut JointPlate, old: &Company, new: Option<&Company>) {
    if k.rules.company.as_ref() != Some(old) || (k.step.is_some() && (new.is_none() || !k.rules.from_library)) {
        return;
    }
    let was = k.rules.clone();
    k.rules.company = new.cloned();
    rules_changed(app, k, &was);
    if new.is_none() {
        k.moved.push(solidcraft_ui_text::format("ui.joint_plate.set_deleted", &[("name", &old.name)]));
    }
}

/// After the Rules rows changed from `was`. Another set first moves a bolt it doesn't list into its
/// list (Ruling 7). Then choosing a set, a preset or, under a preset, a bolt fills the spacings from
/// the preset; a bolt or set changed under Custom and Enforce moves each spacing under its new
/// minimum up to it, with a note per value moved; Warn only keeps them.
pub fn rules_changed(app: &SolveApp, k: &mut JointPlate, was: &Rules) {
    weld_bump(app, k, was);
    // A rivet's or plug weld's spacings are typed: no bolt to move, no preset to fill.
    if !takes_bolt(k.fixing) {
        return;
    }
    let r = &k.rules;
    let set_changed = (r.set, &r.company) != (was.set, &was.company);
    if !set_changed && (r.bolt, r.preset) == (was.bolt, was.preset) {
        return;
    }
    k.moved.clear();
    if set_changed {
        bolt_into_set(k);
    }
    let r = &k.rules;
    if r.preset != CUSTOM {
        fill(k);
    } else if (set_changed || r.bolt != was.bolt) && r.mode == 0 {
        bump(app, k);
    }
}

/// Whether set `s` takes bolt `i` of [`BOLTS`] (any without a set).
fn bolt_in(s: Option<&Snapshot>, i: usize) -> bool {
    BOLTS.get(i).is_some_and(|b| s.is_none_or(|s| s.bolt_allowed(b.0)))
}

/// Ruling 7: a bolt the set doesn't list moves to the next size up it lists, or its largest when
/// none is bigger, noted.
fn bolt_into_set(k: &mut JointPlate) {
    let Some((s, _)) = rule_bolt(&k.rules) else { return };
    let from = k.rules.bolt;
    let listed = |i: &usize| bolt_in(Some(&s), *i);
    if listed(&from) {
        return;
    }
    let Some(to) = (from..BOLTS.len()).find(listed).or_else(|| (0..BOLTS.len()).rev().find(listed)) else { return };
    let name = |i: usize| BOLTS.get(i).map_or("", |b| b.0);
    let set = s.company.as_ref().map_or("", |c| c.name.as_str());
    k.moved.push(solidcraft_ui_text::format("ui.joint_plate.moved_bolt", &[("from", name(from)), ("to", name(to)), ("set", set)]));
    k.rules.bolt = to;
}

/// After the Holes rows: a spacing typed under a preset makes it Custom, and any typed spacing
/// clears the bump's notes; another pattern refills the preset's gauge.
pub(crate) fn spacings_changed(k: &mut JointPlate, typed: &[String; 4], pattern: usize) {
    if k.rules.set == 0 {
        return;
    }
    if *typed != spacings(k) {
        k.rules.preset = CUSTOM;
        k.moved.clear();
    }
    if k.pattern != pattern {
        fill(k);
    }
}

fn spacings(k: &JointPlate) -> [String; 4] {
    [k.edge_distance.clone(), k.pitch.clone(), k.gauge.clone(), k.end_clearance.clone()]
}

/// The rule set's numbers, a company set's tightened, and the bolt's diameter; none without a set
/// or with a company set that isn't valid (the command refuses it).
fn rule_bolt(r: &Rules) -> Option<(Snapshot, f64)> {
    if SETS.get(r.set) != Some(&"eurocode") {
        return None;
    }
    let s = match &r.company {
        Some(c) => joint_rules::resolve(c).ok()?,
        None => joint_rules::snapshot(Set::Eurocode)?,
    };
    Some((s, BOLTS.get(r.bolt)?.1))
}

fn mm(v: f64) -> String {
    format!("{} mm", short(v))
}

/// The spacings of the chosen preset; Custom keeps them.
fn fill(k: &mut JointPlate) {
    if !takes_bolt(k.fixing) {
        return;
    }
    let Some((s, d)) = rule_bolt(&k.rules) else { return };
    let preset = match k.rules.preset {
        0 => Preset::Minimum,
        1 => Preset::Typical,
        _ => return,
    };
    if let Some(v) = joint_rules::preset(&s, d, preset, k.pattern == 1) {
        [k.edge_distance, k.pitch, k.gauge, k.end_clearance] = [v.edge, v.pitch, v.gauge, v.end].map(mm);
    }
}

/// The Enforce bump (spec 6.6): each spacing under the bolt's minimum moves up to it, noted. The
/// gauge only with two lines (its row is hidden otherwise), and a staggered one's least is for the
/// pitch as moved.
fn bump(app: &SolveApp, k: &mut JointPlate) {
    let Some((s, d)) = rule_bolt(&k.rules) else { return };
    let d0 = s.hole(d);
    let bolt = BOLTS.get(k.rules.bolt).map_or("", |b| b.0);
    // A value that doesn't read is the preview's to refuse; a bare number is in the design's units,
    // as OK reads it.
    let read = |value: &str| crate::length_input::eval(&app.session.doc, value, ValueKind::Length).ok().filter(|v| v.is_finite());
    let moved = &mut k.moved;
    let mut raise = |value: &mut String, min: f64, key: &str| {
        if let Some(v) = read(value).filter(|v| *v < min - 1e-9) {
            moved.push(solidcraft_ui_text::format(key, &[("from", &short(v)), ("to", &short(min)), ("bolt", bolt)]));
            *value = mm(min);
        }
    };
    raise(&mut k.edge_distance, s.edge_min(d0), "ui.joint_plate.moved_edge");
    raise(&mut k.pitch, s.line_pitch_min(d0, k.lines == 2 && k.pattern == 1), "ui.joint_plate.moved_pitch");
    if k.lines == 2 {
        let min = if k.pattern == 1 { read(&k.pitch).map(|p| s.stagger_gauge_min(d0, p)) } else { Some(s.gauge_min(d0, false)) };
        if let Some(min) = min {
            raise(&mut k.gauge, min, "ui.joint_plate.moved_gauge");
        }
    }
    raise(&mut k.end_clearance, s.end_min(d0), "ui.joint_plate.moved_end");
}

/// Ruling 11's bump for the welds, after the Rules rows changed from `was`: once Eurocode's Enforce
/// applies (the set or mode changed to it), a square edge's fillet leg under EN's least moves up
/// to it; under Enforce with edge grade P3 (newly so), a top edge chamfer under P3's 2 mm moves up
/// to it. Neither goes past its hard limit (the leg the plate's thickness, the chamfer a third of
/// it): on a plate too thin to reach the minimum it stops there, and the note says the minimum
/// needs a thicker plate. Each value moved is noted; Warn only keeps them.
fn weld_bump(app: &SolveApp, k: &mut JointPlate, was: &Rules) {
    let enforce = |r: &Rules| SETS.get(r.set) == Some(&"eurocode") && r.mode == 0;
    let p3 = |r: &Rules| EDGE_GRADES.get(r.edge_grade) == Some(&"p3");
    let r = &k.rules;
    let became = enforce(r) && (!enforce(was) || (r.set, &r.company) != (was.set, &was.company));
    let graded = enforce(r) && p3(r) && (became || !p3(was));
    if !became && !graded {
        return;
    }
    k.weld_moved.clear();
    // A value that doesn't read is the preview's to refuse.
    let read = |value: &str| app.session.doc.eval(value, ValueKind::Length).ok().filter(|v| v.is_finite());
    let thickness = read(&k.thickness);
    if became
        && k.prep == SQUARE
        && let Some(w) = joint_rules::weld_limits(Set::Eurocode)
    {
        let leg = if k.leg.trim().is_empty() { thickness.map(joint_plate::default_leg) } else { read(&k.leg) };
        let min = w.leg_min();
        let clause = w.throat_min.clause.as_str();
        match (leg.filter(|v| *v < min - 1e-9), thickness) {
            // A plate thinner than the minimum: the leg goes up to its thickness, an empty leg's
            // default (min(6 mm, t) = t here).
            (Some(v), Some(t)) if t < min - 1e-9 => {
                let (from, to, need) = (short(v), short(t), short(min));
                let args: [(&str, &str); 4] = [("from", &from), ("to", &to), ("clause", clause), ("need", &need)];
                k.weld_moved.push(solidcraft_ui_text::format("ui.joint_plate.moved_leg_short", &args));
                k.leg.clear();
            }
            (Some(v), _) => {
                k.weld_moved
                    .push(solidcraft_ui_text::format("ui.joint_plate.moved_leg", &[("from", &short(v)), ("to", &short(min)), ("clause", clause)]));
                k.leg = mm(min);
            }
            (None, _) => {}
        }
    }
    let edge = joint_plate::P3_EDGE;
    if graded && let Some(v) = read(&k.top_chamfer).filter(|v| *v < edge - 1e-9) {
        match thickness {
            // A third of the plate, down to 0.01 mm so it never passes it.
            Some(t) if t / 3.0 < edge - 1e-9 => {
                let most = (t / 3.0 * 100.0).floor() / 100.0;
                let (from, to, need) = (short(v), short(most), short(3.0 * edge));
                let args: [(&str, &str); 3] = [("from", &from), ("to", &to), ("need", &need)];
                k.weld_moved.push(solidcraft_ui_text::format("ui.joint_plate.moved_top_chamfer_short", &args));
                k.top_chamfer = mm(most);
            }
            _ => {
                k.weld_moved.push(solidcraft_ui_text::format("ui.joint_plate.moved_top_chamfer", &[("from", &short(v)), ("to", &short(edge))]));
                k.top_chamfer = mm(edge);
            }
        }
    }
}

/// Under a rule set, the bolt's hole as its row shows it: "22 mm (M20 + 2)".
fn hole_text(k: &JointPlate) -> Option<String> {
    let (s, d) = rule_bolt(&k.rules)?;
    let d0 = s.hole(d);
    Some(format!("{} mm ({} + {})", short(d0), BOLTS.get(k.rules.bolt)?.0, short(d0 - d)))
}

/// The joints found and added, a card each: whether it gets a plate, its members' own reaches and
/// what is wrong with it. Add Joint under them.
fn joint_rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut JointPlate, inputs: &mut [SelInput]) -> bool {
    host.show([Field::content("joint_plate_joints", Content::Heading(tr!(app, "ui.joint_plate.joint_section")))]);
    if let Some((text, tone)) = find_status(app, k) {
        host.show([status("joint_plate_found", &text, tone)]);
    }
    let typed = !fitting(k);
    let (mut enter, mut remove) = (false, None);
    for (i, j) in k.joints.iter_mut().enumerate() {
        let id = format!("joint_plate_joint:{i}");
        let title = j.members.join(", ");
        let target = format!("dialog:button:{title}:×");
        let problem = row_error(j);
        let own_reach = j.on && typed;
        let mut gone = false;
        let mut fields = vec![Field::toggle("on", tr!(app, "ui.joint_plate.include"), &mut j.on)];
        if let Some(problem) = &problem {
            fields.push(Field::error_status("problem", problem));
        }
        j.reach.resize(j.members.len(), String::new());
        let ids: Vec<String> = (0..j.members.len()).map(|m| format!("reach:{m}")).collect();
        if own_reach {
            let reaches = ids.iter().zip(&j.members).zip(&mut j.reach).map(|((id, member), reach)| Field::expr(id, member, reach, &k.reach));
            fields.push(Field::section("reach", "ui.joint_plate.reach_section", false, reaches.collect()));
        }
        let delete = CardDelete { tooltip: tr!(app, "ui.joint_plate.remove_joint"), target: &target, clicked: &mut gone };
        enter |= host.show([Field::reference_card(&id, &title, "joint_plate", true, fields).with_card_delete(delete)]);
        if gone {
            remove = Some(i);
        }
    }
    if let Some(i) = remove.filter(|i| *i < k.joints.len()) {
        k.joints.remove(i);
    }
    let mut add = false;
    host.show([Field::action("joint_plate_add", tr!(app, "ui.joint_plate.add_joint"), true, &mut add)]);
    if add {
        add_joint(app, k, inputs);
    }
    if let Some(note) = &k.note {
        host.show([Field::warning("joint_plate_note", note)]);
    }
    enter
}

/// What finding the joints said: why it failed, or that the face's plane has none.
pub(crate) fn find_status(app: &SolveApp, k: &JointPlate) -> Option<(String, ResultSeverity)> {
    if let Some(e) = &k.find_error {
        return Some((e.clone(), ResultSeverity::Error));
    }
    k.found_none.then(|| (tr!(app, "ui.joint_plate.no_joints").to_string(), ResultSeverity::Normal))
}

/// Finds the joints in the picked face's plane when the pick changed: they replace the unticked
/// joints found before (keeping the tick and reaches of the same joint); only the nearest new one
/// is ticked. Every ticked joint and every joint added from members or by an edit stays, on its
/// own face; a joint found again among them isn't listed twice.
pub fn sync(app: &SolveApp, k: &mut JointPlate, inputs: &[SelInput]) {
    let face = face_pick(inputs);
    if face == k.found_for {
        return;
    }
    k.found_for = face.clone();
    k.find_error = None;
    k.found_none = false;
    let Some(face) = face else {
        // No face, no joints found on it: only the ticked and added ones stay.
        k.joints.retain(|j| !j.found || j.on);
        return;
    };
    let mut s = crate::dialogs_rotate_member::design(app, k.step);
    let found: Vec<Vec<String>> = match s.execute("frame.joint_plate.joints", &json!({ "face": face })) {
        Ok(r) => {
            let names = |j: &Value| j["members"].as_array().map(|m| m.iter().filter_map(Value::as_str).map(str::to_string).collect());
            r["joints"].as_array().map(|js| js.iter().filter_map(names).collect()).unwrap_or_default()
        }
        Err(e) => {
            k.find_error = Some(e.to_string());
            Vec::new()
        }
    };
    k.found_none = k.find_error.is_none() && found.is_empty();
    // Unticked found joints go; the rest stay as they are, no longer replaced by the next search.
    let (before, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut k.joints).into_iter().partition(|j| j.found && !j.on);
    let kept: Vec<JointRow> = kept.into_iter().map(|j| JointRow { found: false, ..j }).collect();
    let mut joints = Vec::new();
    for (i, members) in found.into_iter().take(MAX_JOINTS).enumerate() {
        if kept.iter().any(|j| same_members(&j.members, &members)) {
            continue;
        }
        let old = before.iter().find(|j| same_members(&j.members, &members));
        let reach = |old: &JointRow| {
            let own = |m: &String| old.members.iter().position(|o| o == m).and_then(|p| old.reach.get(p)).cloned().unwrap_or_default();
            members.iter().map(own).collect()
        };
        let (on, reach) = old.map_or_else(|| (i == 0, vec![String::new(); members.len()]), |o| (o.on, reach(o)));
        joints.push(JointRow { face: face.clone(), members, reach, on, found: true, missing: Vec::new() });
    }
    // The joints kept win over the farthest found ones.
    joints.truncate(MAX_JOINTS.saturating_sub(kept.len()));
    joints.extend(kept);
    joints.truncate(MAX_JOINTS);
    k.joints = joints;
}

/// Add Joint: the picked members, on the picked face, as a new ticked joint; the members pick is
/// cleared for the next. Refused into `note` with the reason.
pub fn add_joint(app: &SolveApp, k: &mut JointPlate, inputs: &mut [SelInput]) {
    let members: Vec<String> = items(inputs, 1)
        .iter()
        .filter_map(|s| match s {
            Sel::Body { name } => Some(name.clone()),
            _ => None,
        })
        .collect();
    let refusal = match face_pick(inputs) {
        None => Some("error.joint_plate_face"),
        Some(_) if !(2..=MAX_MEMBERS).contains(&members.len()) => Some("error.joint_plate_members"),
        Some(_) if k.joints.iter().any(|j| same_members(&j.members, &members)) => Some("error.joint_plate_listed"),
        Some(_) if k.joints.len() >= MAX_JOINTS => Some("error.joint_plate_full"),
        Some(_) => None,
    };
    k.note = refusal.map(|key| app.tr(key).to_string());
    if refusal.is_some() {
        return;
    }
    let face = face_pick(inputs).unwrap_or_default();
    k.joints.push(JointRow { face, reach: vec![String::new(); members.len()], members, on: true, found: false, missing: Vec::new() });
    if let Some(input) = inputs.get_mut(1) {
        input.items.clear();
    }
}

/// Why a joint can't be sent: a member an edit couldn't find, or its face lost.
fn row_error(j: &JointRow) -> Option<String> {
    let joint = j.members.join(", ");
    if !j.missing.is_empty() {
        return Some(solidcraft_ui_text::format("error.joint_plate_missing", &[("joint", &joint), ("missing", &j.missing.join(", "))]));
    }
    j.face.is_null().then(|| solidcraft_ui_text::format("error.joint_plate_no_face", &[("joint", &joint)]))
}

/// Whether the reaches are fitted to the holes: asked for, with hole lines to fit.
fn fitting(k: &JointPlate) -> bool {
    k.fit && k.lines != 0
}

/// Why an edit of a plate with `count` joints, more than the dialog lists, can't be sent.
fn too_many(count: usize) -> String {
    solidcraft_ui_text::format("error.joint_plate_too_many", &[("count", &count.to_string()), ("max", &MAX_JOINTS.to_string())])
}

/// `frame.joint_plate` with the ticked joints, in list order, and the values as typed. With a rule
/// set, its choices go as `rules` (a company set in full as `rules.company`, `set` its base) and a
/// bolt's or setscrew's hole, which comes from the bolt, is left out; a rivet or plug weld sends
/// its typed hole, no bolt and Custom. A setscrew without a set sends its thread. A value whose
/// row is hidden (the reach when fitted, the gauge without two lines, the hole sizes without lines)
/// goes as the dialog opened with it ([`JointPlate::opened`]): an edited plate's saved value, a new
/// plate's default. A draft left in it is neither checked nor kept.
pub fn commands(app: &SolveApp, k: &JointPlate, _inputs: &[SelInput], extra: &Map<String, Value>) -> Result<Vec<(String, Value)>, String> {
    if k.dropped > 0 {
        return Err(too_many(k.joints.len().saturating_add(k.dropped)));
    }
    let mut joints = Vec::new();
    for j in k.joints.iter().filter(|j| j.on) {
        if let Some(e) = row_error(j) {
            return Err(e);
        }
        let member = |(i, body): (usize, &String)| {
            let mut m = json!({ "body": body });
            // Kept while fitted: the fit wins, and the member's own reach is there for typed again.
            if let Some(reach) = j.reach.get(i).filter(|r| !r.trim().is_empty()) {
                m["reach"] = json!(reach);
            }
            m
        };
        joints.push(json!({"face": j.face, "members": j.members.iter().enumerate().map(member).collect::<Vec<_>>()}));
    }
    if joints.is_empty() {
        return Err(tr!(app, "error.joint_plate_none").into());
    }
    let word = |words: &[&'static str], i: usize| words.get(i).or(words.first()).copied().unwrap_or_default();
    let opened = &k.opened;
    let shown = |on: bool, typed: &String, opened: &String| if on { typed.clone() } else { opened.clone() };
    let holes = k.lines != 0;
    let mut args = json!({
        "joints": joints,
        "reach": shown(!fitting(k), &k.reach, &opened.reach),
        "edges": word(&EDGES, k.edges),
        "thickness": k.thickness,
        "sides": word(&SIDES, k.sides),
        "cutback": k.cutback,
        "setback": k.setback,
        "lines": word(&LINES, k.lines),
        "pattern": word(&PATTERNS, k.pattern),
        "hole_diameter": shown(holes, &k.hole_diameter, &opened.hole_diameter),
        "edge_distance": shown(holes, &k.edge_distance, &opened.edge_distance),
        "pitch": shown(holes, &k.pitch, &opened.pitch),
        "gauge": shown(k.lines == 2, &k.gauge, &opened.gauge),
        "end_clearance": shown(holes, &k.end_clearance, &opened.end_clearance),
        "fixing": word(&FIXINGS, k.fixing),
    });
    let bolted = takes_bolt(k.fixing);
    if k.rules.set != 0 {
        let r = &k.rules;
        let steel = STEELS.get(r.steel).copied().unwrap_or_default();
        args["rules"] = json!({
            "set": word(&SETS, r.set),
            "mode": word(&MODES, r.mode),
            "preset": word(&PRESETS, r.preset),
            "bolt": BOLTS.get(r.bolt).or(BOLTS.first()).map_or("", |b| b.0),
            "bolt_grade": word(&BOLT_GRADES, r.bolt_grade),
            "exc": word(&EXCS, r.exc),
            "edge_grade": word(&EDGE_GRADES, r.edge_grade),
            "holes": word(&HOLE_MAKING, r.holes),
            "exposed": r.exposed,
            "steel": steel,
        });
        if let Some(c) = &r.company {
            args["rules"]["company"] = serde_json::to_value(c).map_err(|e| e.to_string())?;
        }
        if bolted {
            if let Value::Object(a) = &mut args {
                a.remove("hole_diameter");
            }
        } else {
            args["rules"]["preset"] = json!(word(&PRESETS, CUSTOM));
            if let Value::Object(r) = &mut args["rules"] {
                r.remove("bolt");
            }
        }
    } else if k.fixing == SETSCREW {
        let threads = threads();
        args["thread"] = json!(threads.get(k.thread).or(threads.first()));
    }
    // The whole weld every time: one left out stores the defaults.
    let mut weld = json!({
        "prep": word(&PREPS, k.prep),
        "angle": k.angle,
        "land": k.land,
        "top_chamfer": k.top_chamfer,
        "overhang": word(&OVERHANGS, k.overhang),
        "process": word(&PROCESSES, k.process),
        "finish": word(&FINISHES, k.finish),
    });
    if !k.leg.trim().is_empty() {
        weld["leg"] = json!(k.leg);
    }
    args["weld"] = weld;
    // The command refuses a hole chamfer with no holes or for a plug weld, where its row is hidden.
    if k.lines != 0 && k.fixing != PLUG_WELD {
        args["hole_chamfer"] = json!(k.hole_chamfer);
    }
    if fitting(k) {
        // A whole number as the count field steps it ("2" or "2.0"), within the counts fitted.
        let n = k.fit_holes.trim().parse::<f64>().ok().filter(|n| n.fract() == 0.0 && (1.0..=f64::from(joint_plate::MAX_HOLES_PER_RUN)).contains(n));
        let n = n.ok_or_else(|| tr!(app, "error.joint_plate_fit_holes").to_string())?;
        args["fit_holes"] = json!(n as u32);
    }
    if let Value::Object(args) = &mut args {
        for (key, v) in extra {
            args.entry(key.clone()).or_insert_with(|| v.clone());
        }
    }
    Ok(vec![(COMMAND.into(), args)])
}

/// Where stored value `v`'s name is in `words`; `default` for a name the list doesn't have.
fn at<T: serde::Serialize>(words: &[&str], v: &T, default: usize) -> usize {
    let name = serde_json::to_value(v).ok();
    name.as_ref().and_then(Value::as_str).and_then(|w| words.iter().position(|x| *x == w)).unwrap_or(default)
}

/// The face picked, as the command takes it.
pub(crate) fn face_pick(inputs: &[SelInput]) -> Option<Value> {
    match items(inputs, 0) {
        [face] => face_json(face),
        _ => None,
    }
}

fn face_json(sel: &Sel) -> Option<Value> {
    match sel {
        Sel::Face { body, index, point } => Some(json!({"face": point, "body": body, "index": index})),
        _ => None,
    }
}

/// Whether two joints have the same members, in any order.
fn same_members(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a.iter().all(|m| b.contains(m))
}
