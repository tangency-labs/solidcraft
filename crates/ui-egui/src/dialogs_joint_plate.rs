//! Joint Plate (`frame.joint_plate`, #21885): plates over frame members meeting at joints. Picking
//! a face lists the joints in its plane (`frame.joint_plate.joints`), the nearest ticked; joints of
//! picked members are added by hand. The preview's checks (`dialogs_frame::joint_plate_checks`)
//! show under the settings. A rule set (`joint_rules`: Eurocode, AISC or AS, built in or a company
//! set from preferences, `joint_rule_sets`) fills the spacings from its presets and, under Enforce,
//! moves them up to a bigger bolt's or a stricter set's minimums. Edges and Weld sets the edge
//! preparation, chamfers and welds; under Enforce a set change moves the fillet leg up to the set's
//! least, and P3 the top edge chamfer up to 2 mm where the set has P3's radius.
use crate::{
    SolveApp,
    dialogs::{Dialog, Kind, input_rows_range, shown_expr},
    dialogs_fabrication_rules::{BUILT_IN, Shown},
    selection::{BODIES, PLANAR_FACES, SelInput, items},
    ui_kit::{
        self, BackingTooltipExt as _, Button, Count, StatusTone, action_row, choice_row, choice_row_enabled, count_row, expr_row, hint_row, row,
        section, status_line, value_row,
    },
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
        joint_rules::{
            self, BOLTS, BoltGrade, BoltRow, Company, Confidence, EdgeCut, MAX_NAME_CHARS, PlateMaterial, Preset, SCREWS, Set, Snapshot, SteelGrade,
        },
        series_sizes, tapped_thread,
        thread_forms::ThreadItem,
    },
};

const COMMAND: &str = "frame.joint_plate";
const EDGES: [&str; 2] = ["straight", "arc"];
const SIDES: [&str; 2] = ["one", "both"];
const LINES: [&str; 3] = ["none", "one", "two"];
const PATTERNS: [&str; 2] = ["opposite", "staggered"];
// The rule set's choices as the command takes them, in the dialog's order.
const MODES: [&str; 2] = ["enforce", "warn"];
const PRESETS: [&str; 3] = ["minimum", "typical", "custom"];
const EDGE_CUTS: [EdgeCut; 3] = [EdgeCut::Sheared, EdgeCut::Machine, EdgeCut::Rolled];
const EXCS: [&str; 4] = ["exc1", "exc2", "exc3", "exc4"];
const EDGE_GRADES: [&str; 3] = ["p1", "p2", "p3"];
const HOLE_MAKING: [&str; 2] = ["drilled", "punched"];
const CUSTOM: usize = 2;
// What goes through the holes, as the command takes it; a rivet and a plug weld take no bolt. Timber
// takes bolts and wood screws only, and a wood screw only timber (ruling 2).
const FIXINGS: [&str; 5] = ["bolt", "rivet", "setscrew", "plug_weld", "wood_screw"];
const BOLT: usize = 0;
const RIVET: usize = 1;
const SETSCREW: usize = 2;
const PLUG_WELD: usize = 3;
const WOOD_SCREW: usize = 4;
// What the plate is made of, which the Timber set's checks read.
const PLATES: [PlateMaterial; 2] = [PlateMaterial::Steel, PlateMaterial::Plywood];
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
    pub sharp_corner_angle: String,
    pub sharp_corner_cutback: String,
    pub lines: usize,
    pub pattern: usize,
    pub hole_diameter: String,
    pub member_hole_diameter: String,
    pub edge_distance: String,
    pub pitch: String,
    pub gauge: String,
    pub end_clearance: String,
    /// An index into [`FIXINGS`].
    pub fixing: usize,
    /// A setscrew's thread without a rule set, an index into [`threads`].
    pub thread: usize,
    /// A wood screw's pilot depth; empty: the hint, from the timber's depth ([`pilot_hint`]).
    pub pilot_depth: String,
    /// A wood screw's pilot diameter without a rule set (under Timber, the screw's 0.7 d).
    pub pilot_diameter: String,
    /// The edge preparation, an index into [`PREPS`].
    pub prep: usize,
    /// The fillet leg; empty: the set's default ([`joint_plate::default_leg`]), left out of the
    /// command.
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
    /// Editing: the step's id, which finding the joints leaves out as `timeline.redefine` does.
    pub step: Option<u64>,
    /// Transient UI hover: index into `joints` of the ticked joint row currently under the pointer.
    pub(crate) hover_joint: Option<usize>,
    /// Transient UI hover: `(joint_index, member_body_name)` of the Member Reach row currently
    /// under the pointer.
    pub(crate) hover_reach: Option<(usize, String)>,
}

/// The rule set and its choices, each an index into its list (`set` into [`BUILT_IN`], `mode` into
/// `MODES`…; `bolt` into [`joint_rules::bolt_names`], `bolt_grade` into [`BoltGrade::ALL`] and
/// `steel` into [`SteelGrade::ALL`], every set's, as each row shows only the chosen set's).
#[derive(Clone, Debug, PartialEq)]
pub struct Rules {
    pub set: usize,
    /// The company set chosen, as its definition (`set` is then its base): copied from preferences
    /// when picked, or the one an edited plate stores.
    pub company: Option<Company>,
    pub mode: usize,
    pub bolt: usize,
    pub preset: usize,
    pub bolt_grade: usize,
    pub exc: usize,
    pub edge_grade: usize,
    pub holes: usize,
    pub exposed: bool,
    pub steel: usize,
    /// How the plate's edges are cut (AS 4100 9.5.2), an index into `EDGE_CUTS`.
    pub edge_cut: usize,
    /// A wood screw under Timber, an index into [`SCREWS`]: the command's `rules.bolt` then.
    pub screw: usize,
    /// What the plate is made of under Timber, an index into `PLATES`.
    pub plate: usize,
    /// The company set was picked from preferences in this dialog, so it follows the Fabrication
    /// Rules window's saves; an edited plate's own stored set doesn't.
    pub from_library: bool,
}

impl Default for Rules {
    /// None; once a set is chosen, Enforce, M20, Typical, 8.8, EXC2, P1, drilled, exposed, S355 and
    /// sheared, as the command defaults them under Eurocode.
    fn default() -> Self {
        Rules {
            set: 0,
            company: None,
            mode: 0,
            bolt: bolt_index("M20").unwrap_or_default(),
            preset: 1,
            bolt_grade: grade_index(BoltGrade::G8_8),
            exc: 1,
            edge_grade: 0,
            holes: 0,
            exposed: true,
            steel: steel_index(SteelGrade::S355),
            edge_cut: 0,
            screw: screw_index("6 mm").unwrap_or_default(),
            plate: 0,
            from_library: false,
        }
    }
}

/// The built-in set `r` follows: the one chosen, or a company set's base.
fn set_of(r: &Rules) -> Set {
    BUILT_IN.get(r.set).map_or(Set::None, |b| b.0)
}

/// Bolt `i` of [`joint_rules::bolt_names`]; empty past its end.
fn bolt_name(i: usize) -> &'static str {
    joint_rules::bolt_names().get(i).copied().unwrap_or_default()
}

fn bolt_index(name: &str) -> Option<usize> {
    joint_rules::bolt_names().iter().position(|n| *n == name)
}

/// The wood screws' names as the Timber set takes them ("6 mm").
fn screw_names() -> Vec<String> {
    SCREWS.iter().map(|d| format!("{d} mm")).collect()
}

fn screw_index(name: &str) -> Option<usize> {
    screw_names().iter().position(|n| n == name)
}

/// The fastener `fixing` takes under `r`: the wood screw, or the bolt (empty past either list).
fn fastener(r: &Rules, fixing: usize) -> String {
    if fixing == WOOD_SCREW { screw_names().get(r.screw).cloned().unwrap_or_default() } else { bolt_name(r.bolt).to_string() }
}

fn grade_index(g: BoltGrade) -> usize {
    BoltGrade::ALL.iter().position(|x| *x == g).unwrap_or_default()
}

fn steel_index(s: SteelGrade) -> usize {
    SteelGrade::ALL.iter().position(|x| *x == s).unwrap_or_default()
}

/// How the edges of `r` are cut.
fn edge_cut(r: &Rules) -> EdgeCut {
    EDGE_CUTS.get(r.edge_cut).copied().unwrap_or_default()
}

/// What the plate of `r` is made of.
fn plate(r: &Rules) -> PlateMaterial {
    PLATES.get(r.plate).copied().unwrap_or_default()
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
    /// Whether each member's end is loaded (a timber member's end distance follows it).
    pub loaded: Vec<bool>,
}

impl Default for JointPlate {
    fn default() -> Self {
        Self {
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
            sharp_corner_angle: joint_plate::NO_SHARP_ANGLE.into(),
            sharp_corner_cutback: joint_plate::NO_CHAMFER.into(),
            // A joint plate is usually bolted; None is one click away.
            lines: 1,
            pattern: 0,
            hole_diameter: "22 mm".into(),
            member_hole_diameter: String::new(),
            edge_distance: "30 mm".into(),
            pitch: "60 mm".into(),
            gauge: "55 mm".into(),
            end_clearance: "30 mm".into(),
            fixing: 0,
            // M20 fits the default 22 mm clearance hole, as the default bolt does.
            thread: threads().iter().position(|t| t == "M20").unwrap_or_default(),
            pilot_depth: String::new(),
            // 0.7 d of the Timber set's default 6 mm screw (ruling 4).
            pilot_diameter: "4.2 mm".into(),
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
            step: None,
            hover_joint: None,
            hover_reach: None,
        }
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
        sharp_corner_angle,
        sharp_corner_cutback,
        lines,
        pattern,
        hole_diameter,
        member_hole_diameter,
        edge_distance,
        pitch,
        gauge,
        end_clearance,
        fixing,
        thread,
        pilot_depth,
        pilot_diameter,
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
        let loaded = joint.members.iter().take(MAX_MEMBERS + 1).map(|m| m.loaded).collect();
        rows.push(JointRow { face: face.unwrap_or(Value::Null), members, reach, on: true, found: false, missing, loaded });
    }
    if let Some(input) = inputs.first_mut() {
        input.items = first.into_iter().collect();
    }
    let dropped = joints.len().saturating_sub(MAX_JOINTS);
    let k = JointPlate {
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
        sharp_corner_angle: shown_expr(sharp_corner_angle, ValueKind::Angle),
        sharp_corner_cutback: length(sharp_corner_cutback),
        lines: match lines {
            Lines::None => 0,
            Lines::One => 1,
            Lines::Two => 2,
        },
        pattern: usize::from(*pattern == Pattern::Staggered),
        hole_diameter: length(hole_diameter),
        member_hole_diameter: member_hole_diameter.as_ref().map(length).unwrap_or_default(),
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
        pilot_depth: pilot_depth.as_ref().map(length).unwrap_or_default(),
        pilot_diameter: pilot_diameter.as_ref().map_or_else(|| JointPlate::default().pilot_diameter, length),
        rules: rules.as_ref().map_or_else(Rules::default, |r| {
            let d = Rules::default();
            Rules {
                set: BUILT_IN.iter().position(|b| b.0 == r.snapshot.set).unwrap_or(d.set),
                company: r.snapshot.company.clone(),
                mode: at(&MODES, &r.mode, d.mode),
                bolt: bolt_index(&r.bolt).unwrap_or(d.bolt),
                // A wood screw's size is stored as `bolt`.
                screw: screw_index(&r.bolt).unwrap_or(d.screw),
                plate: PLATES.iter().position(|p| *p == r.plate).unwrap_or(d.plate),
                preset: at(&PRESETS, &r.preset, d.preset),
                bolt_grade: grade_index(r.bolt_grade),
                exc: at(&EXCS, &r.exc, d.exc),
                edge_grade: at(&EDGE_GRADES, &r.edge_grade, d.edge_grade),
                holes: at(&HOLE_MAKING, &r.holes, d.holes),
                exposed: r.exposed,
                steel: steel_index(r.steel),
                edge_cut: EDGE_CUTS.iter().position(|c| *c == r.edge_cut).unwrap_or(d.edge_cut),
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
    Some((Kind::JointPlate(Box::new(k)), inputs, Map::new()))
}

/// The form: its picks among the joints, the rule set, then the outline, holes and the preview's
/// checks. True when Enter was pressed in a field.
pub fn rows(app: &SolveApp, ui: &mut egui::Ui, d: &mut Dialog) -> bool {
    if d.reset_scroll {
        // A dialog opened afresh doesn't bring back the last one's Fabrication Rules window.
        crate::dialogs_fabrication_rules::close(ui.ctx());
    }
    let prev_hover = if let Kind::JointPlate(k) = &mut d.kind {
        let prev = (k.hover_joint, k.hover_reach.clone());
        k.hover_joint = None;
        k.hover_reach = None;
        sync(app, k, &d.inputs);
        Some(prev)
    } else {
        None
    };
    section(ui, "joint_plate_joints", "ui.joint_plate.joint_section", true, |ui| {
        input_rows_range(d, ui, &app.session, app.preferences.origin_plane_names, 0..2);
        if let Kind::JointPlate(k) = &mut d.kind {
            joint_rows(app, ui, k, &mut d.inputs);
        }
    });
    let Kind::JointPlate(k) = &mut d.kind else { return false };
    let mut enter = false;
    let timber = on_timber(app, k);
    let laid = if timber || (k.lines != 0 && k.fixing == WOOD_SCREW) { timber_joints(app, k) } else { Vec::new() };
    if timber {
        lines_on_timber(app, k);
    }
    // Rules section hidden while standards are disabled; Rule Set defaults to None.
    let fixing = k.fixing;
    if !fitting(k) {
        let shared = &k.reach;
        let view_hovered_tube = app.viewport.hover_joint_plate_tube.as_deref();
        let joints = &mut k.joints;
        let mut reach_hover: Option<(usize, String)> = None;
        let mut reach_joint_hover: Option<usize> = None;
        enter |= section(ui, "joint_plate_reach", "ui.joint_plate.reach_section", false, |ui| {
            let mut enter = false;
            let several = joints.iter().filter(|j| j.on).count() > 1;
            for (i, j) in joints.iter_mut().enumerate().filter(|(_, j)| j.on) {
                ui.push_id(("joint_plate_reach", i), |ui| {
                    if several {
                        let bg = ui.painter().add(egui::Shape::Noop);
                        let hdr = ui.scope(|ui| status_line(ui, &j.members.join(", "), StatusTone::Dim)).response;
                        let hovered = ui.rect_contains_pointer(hdr.rect);
                        if hovered {
                            reach_joint_hover = Some(i);
                        }
                        paint_row_highlight(ui, bg, hdr.rect, false, hovered);
                    }
                    j.reach.resize(j.members.len(), String::new());
                    for (member, reach) in j.members.iter().zip(&mut j.reach) {
                        let bg = ui.painter().add(egui::Shape::Noop);
                        let inner = ui.scope(|ui| hint_row(ui, member, reach, shared));
                        enter |= inner.inner;
                        let rect = inner.response.rect;
                        let hovered = ui.rect_contains_pointer(rect);
                        if hovered {
                            reach_hover = Some((i, member.clone()));
                        }
                        let lit = view_hovered_tube == Some(member.as_str());
                        paint_row_highlight(ui, bg, rect, lit, hovered);
                    }
                });
            }
            enter
        })
        .unwrap_or(false);
        if reach_hover.is_some() {
            k.hover_reach = reach_hover;
        }
        if k.hover_joint.is_none() {
            k.hover_joint = reach_joint_hover;
        }
    }
    if timber {
        let joints = &mut k.joints;
        section(ui, "joint_plate_loaded", "ui.joint_plate.loaded_ends", true, |ui| {
            status_line(ui, tr!(app, "ui.joint_plate.loaded_hint"), StatusTone::Dim);
            let several = joints.iter().filter(|j| j.on).count() > 1;
            for (i, j) in joints.iter_mut().enumerate().filter(|(_, j)| j.on) {
                // A member running through the joint has no end here, so no tick.
                let through = |m: usize| laid.iter().find(|(at, _)| *at == i).and_then(|(_, l)| l.get(m)).is_some_and(|l| l.1);
                ui.push_id(("joint_plate_loaded", i), |ui| {
                    if several {
                        status_line(ui, &j.members.join(", "), StatusTone::Dim);
                    }
                    j.loaded.resize(j.members.len(), true);
                    for (_, (member, loaded)) in j.members.iter().zip(&mut j.loaded).enumerate().filter(|(m, _)| !through(*m)) {
                        row(ui, member, |ui| {
                            ui_kit::checkbox(ui, "", loaded);
                        });
                    }
                });
            }
        });
    }
    enter |= section(ui, "joint_plate_outline", "ui.joint_plate.outline", true, |ui| {
        choice_row(
            ui,
            tr!(app, "ui.joint_plate.edges"),
            "joint_plate_edges",
            &mut k.edges,
            &[tr!(app, "ui.joint_plate.straight"), tr!(app, "ui.joint_plate.arc")],
        );
        // Reaches are fitted to holes only when there are hole lines; the choice is kept for them.
        if k.lines != 0 {
            let mut by = usize::from(k.fit);
            choice_row(
                ui,
                tr!(app, "ui.joint_plate.reach_by"),
                "joint_plate_reach_by",
                &mut by,
                &[tr!(app, "ui.joint_plate.typed"), tr!(app, "ui.joint_plate.fit")],
            );
            k.fit = by == 1;
        }
        let mut enter = if fitting(k) {
            let count = |text: &str| text.trim().parse::<f64>().ok();
            let limits = Count { min: 1, max: i64::from(solidcraft_engine::doc::joint_plate::MAX_HOLES_PER_RUN), eval: &count };
            count_row(ui, tr!(app, "ui.joint_plate.fit_holes"), &mut k.fit_holes, &limits)
        } else {
            expr_row(ui, tr!(app, "ui.joint_plate.reach"), &mut k.reach)
        };
        enter |= expr_row(ui, tr!(app, "ui.thickness"), &mut k.thickness);
        choice_row(
            ui,
            tr!(app, "ui.joint_plate.sides"),
            "joint_plate_sides",
            &mut k.sides,
            &[tr!(app, "ui.joint_plate.one_side"), tr!(app, "ui.joint_plate.both_sides")],
        );
        enter |= expr_row(ui, tr!(app, "ui.joint_plate.cutback"), &mut k.cutback);
        enter |= expr_row(ui, tr!(app, "ui.joint_plate.setback"), &mut k.setback);
        enter |= expr_row(ui, tr!(app, "ui.joint_plate.sharp_corner_angle"), &mut k.sharp_corner_angle);
        let sharp_active = sharp_angle_active(app, &k.sharp_corner_angle);
        enter |=
            ui.add_enabled_ui(sharp_active, |ui| expr_row(ui, tr!(app, "ui.joint_plate.sharp_corner_cutback"), &mut k.sharp_corner_cutback)).inner;
        enter
    })
    .unwrap_or(false);
    let (typed, pattern, hole) = (spacings(k), k.pattern, hole_text(k));
    enter |= section(ui, "joint_plate_holes", "ui.joint_plate.holes", true, |ui| {
        let lines = [tr!(app, "ui.joint_plate.no_lines"), tr!(app, "ui.joint_plate.one_line"), tr!(app, "ui.joint_plate.two_lines")];
        // Timber takes no welds, so its plate needs hole lines.
        subset_row(ui, tr!(app, "ui.joint_plate.lines"), "joint_plate_lines", &mut k.lines, &lines, |i| i != 0 || !timber);
        let mut enter = false;
        if k.lines != 0 {
            let fixings = [
                tr!(app, "ui.joint_plate.bolt"),
                tr!(app, "ui.joint_plate.rivet"),
                tr!(app, "ui.joint_plate.setscrew"),
                tr!(app, "ui.joint_plate.plug_weld"),
                tr!(app, "ui.joint_plate.wood_screw"),
            ];
            // Ruling 2: timber takes bolts and wood screws, and a wood screw only timber.
            let listed = |i: usize| if timber { matches!(i, BOLT | WOOD_SCREW) } else { i != WOOD_SCREW };
            subset_row(ui, tr!(app, "ui.joint_plate.fixing"), "joint_plate_fixing", &mut k.fixing, &fixings, listed);
            // A rivet's hole and a plug's diameter are typed; under a rule set a bolt's or setscrew's
            // hole is the bolt's, and without one a setscrew's thread is chosen.
            match (k.fixing, &hole) {
                (RIVET, _) => enter |= expr_row(ui, tr!(app, "ui.joint_plate.rivet_hole"), &mut k.hole_diameter),
                (PLUG_WELD, _) => enter |= expr_row(ui, tr!(app, "ui.joint_plate.plug_diameter"), &mut k.hole_diameter),
                (_, Some(text)) => {
                    value_row(ui, tr!(app, "ui.joint_plate.hole_diameter"), text);
                }
                (fixing, None) => {
                    if fixing == SETSCREW {
                        let threads = threads();
                        let names: Vec<&str> = threads.iter().map(String::as_str).collect();
                        choice_row(ui, tr!(app, "ui.joint_plate.thread"), "joint_plate_thread", &mut k.thread, &names);
                    }
                    enter |= expr_row(ui, tr!(app, "ui.joint_plate.hole_diameter"), &mut k.hole_diameter);
                }
            }
            if matches!(k.fixing, BOLT | RIVET) {
                let hint = rule_bolt(&k.rules, k.fixing).map(|(_, b)| mm(b.hole.value)).unwrap_or_else(|| k.hole_diameter.clone());
                let warn = member_hole_warning(app, k);
                enter |=
                    ui_kit::checked_row(ui, tr!(app, "ui.joint_plate.member_hole_diameter"), &mut k.member_hole_diameter, &hint, warn.as_deref()).0;
            }
            // Ruling 5: the pilot's depth is typed (empty: the hint); its diameter too without a
            // rule set, and under Timber it comes from the screw.
            if k.fixing == WOOD_SCREW {
                let hint = pilot_hint(k, &laid).map(mm).unwrap_or_default();
                enter |= hint_row(ui, tr!(app, "ui.joint_plate.pilot_depth"), &mut k.pilot_depth, &hint);
                if set_of(&k.rules) == Set::None {
                    enter |= expr_row(ui, tr!(app, "ui.joint_plate.pilot_diameter"), &mut k.pilot_diameter);
                }
            }
            enter |= expr_row(ui, tr!(app, "ui.joint_plate.edge_distance"), &mut k.edge_distance);
            enter |= expr_row(ui, tr!(app, "ui.joint_plate.pitch"), &mut k.pitch);
            enter |= expr_row(ui, tr!(app, "ui.joint_plate.end_clearance"), &mut k.end_clearance);
            if k.fixing != PLUG_WELD {
                enter |= expr_row(ui, tr!(app, "ui.joint_plate.hole_chamfer"), &mut k.hole_chamfer);
            }
        }
        if k.lines == 2 {
            let patterns = [tr!(app, "ui.joint_plate.opposite"), tr!(app, "ui.joint_plate.staggered")];
            choice_row(ui, tr!(app, "ui.joint_plate.pattern"), "joint_plate_pattern", &mut k.pattern, &patterns);
            enter |= expr_row(ui, tr!(app, "ui.joint_plate.gauge"), &mut k.gauge);
        }
        for note in &k.moved {
            status_line(ui, note, StatusTone::Dim);
        }
        enter
    })
    .unwrap_or(false);
    spacings_changed(k, &typed, pattern);
    if k.fixing != fixing {
        fixing_changed(app, k);
    }
    let typed = [k.leg.clone(), k.top_chamfer.clone()];
    enter |= section(ui, "joint_plate_weld", "ui.joint_plate.edges_weld", true, |ui| weld_rows(app, ui, k, timber)).unwrap_or(false);
    // A leg or chamfer typed clears the bump's notes.
    if typed != [k.leg.as_str(), k.top_chamfer.as_str()] {
        k.weld_moved.clear();
    }
    section(ui, "joint_plate_checks", "ui.joint_plate.checks", true, |ui| {
        for (text, tone) in check_lines(app) {
            status_line(ui, &text, tone);
        }
    });
    if prev_hover.is_some_and(|(prev_j, prev_r)| prev_j != k.hover_joint || prev_r != k.hover_reach) {
        ui.ctx().request_repaint();
    }
    enter
}

/// The Edges and Weld rows: the preparation, then a square edge's fillet leg or a bevel's angle and
/// land, the top edge chamfer, the overhang's weld (its process only for a flare) and the finish.
/// A setting that doesn't apply is kept while hidden, as the command keeps it. On `timber`, which
/// takes no welds (ruling 3), only the top edge chamfer.
fn weld_rows(app: &SolveApp, ui: &mut egui::Ui, k: &mut JointPlate, timber: bool) -> bool {
    if timber {
        return expr_row(ui, tr!(app, "ui.joint_plate.top_chamfer"), &mut k.top_chamfer);
    }
    let preps = [tr!(app, "ui.joint_plate.square"), tr!(app, "ui.joint_plate.bevel_top"), tr!(app, "ui.joint_plate.bevel_under")];
    choice_row(ui, tr!(app, "ui.joint_plate.prep"), "joint_plate_prep", &mut k.prep, &preps);
    // Ruling 6: named from each plate's outer face, not world up.
    status_line(ui, tr!(app, "ui.joint_plate.prep_hint"), StatusTone::Dim);
    let mut enter = if k.prep == SQUARE {
        hint_row(ui, tr!(app, "ui.joint_plate.leg"), &mut k.leg, app.tr(leg_hint(&k.rules)))
    } else {
        expr_row(ui, tr!(app, "ui.joint_plate.bevel_angle"), &mut k.angle) | expr_row(ui, tr!(app, "ui.joint_plate.land"), &mut k.land)
    };
    enter |= expr_row(ui, tr!(app, "ui.joint_plate.top_chamfer"), &mut k.top_chamfer);
    let overhangs = [tr!(app, "ui.joint_plate.flare"), tr!(app, "ui.joint_plate.not_welded")];
    choice_row(ui, tr!(app, "ui.joint_plate.overhang"), "joint_plate_overhang", &mut k.overhang, &overhangs);
    if k.overhang == FLARE {
        let processes = [tr!(app, "ui.joint_plate.gmaw"), tr!(app, "ui.joint_plate.smaw")];
        choice_row(ui, tr!(app, "ui.joint_plate.process"), "joint_plate_process", &mut k.process, &processes);
    }
    let finishes = [tr!(app, "ui.joint_plate.paint"), tr!(app, "ui.joint_plate.galvanized")];
    choice_row(ui, tr!(app, "ui.joint_plate.finish"), "joint_plate_finish", &mut k.finish, &finishes);
    for note in &k.weld_moved {
        status_line(ui, note, StatusTone::Dim);
    }
    enter
}

/// Whether some ticked joint's members are all timber, as the command then takes the plate as one
/// on timber (ruling 1).
pub(crate) fn on_timber(app: &SolveApp, k: &JointPlate) -> bool {
    let doc = &app.session.doc;
    let st = k.step.map_or_else(|| app.session.model.state(), |id| app.session.model.state_before(id));
    let vals = doc.evaluation_values();
    let timber = |j: &JointRow| !j.members.is_empty() && j.members.iter().all(|m| joint_plate::is_timber(doc, &vals, &st, m));
    k.joints.iter().filter(|j| j.on).any(timber)
}

/// Each ticked timber joint, by its place in the list, as the plate lays it out on its picked face
/// ([`joint_plate::timber_joint`]): each member's depth under the plate and whether it runs through
/// the joint. A steel joint, or one whose face is lost, isn't listed.
fn timber_joints(app: &SolveApp, k: &JointPlate) -> Vec<(usize, Vec<(f64, bool)>)> {
    let doc = &app.session.doc;
    let st = k.step.map_or_else(|| app.session.model.state(), |id| app.session.model.state_before(id));
    let component = k.step.and_then(|id| doc.feature(id)).map_or(app.session.active_component, |f| f.component);
    let vals = doc.evaluation_values();
    let laid = |(i, j): (usize, &JointRow)| {
        let (body, index) = (j.face["body"].as_str()?, usize::try_from(j.face["index"].as_u64()?).ok()?);
        Some((i, joint_plate::timber_joint(doc, &vals, &st, component, body, index, &j.members)?))
    };
    k.joints.iter().enumerate().filter(|(_, j)| j.on).filter_map(laid).collect()
}

/// On timber Hole Lines None (refused there: timber takes no welds) becomes One, noted.
fn lines_on_timber(app: &SolveApp, k: &mut JointPlate) {
    if k.lines == 0 {
        k.lines = 1;
        k.moved.push(tr!(app, "ui.joint_plate.lines_on_timber").to_string());
    }
}

/// An empty Pilot Depth's value, worked out from the timber joints `laid` when shown and sent: half
/// the least depth under the plate with one plate, 0.4 of it with plates on both sides (whose
/// pilots would meet at half).
fn pilot_hint(k: &JointPlate, laid: &[(usize, Vec<(f64, bool)>)]) -> Option<f64> {
    let depth = laid.iter().flat_map(|(_, l)| l.iter().map(|m| m.0)).reduce(f64::min)?;
    Some(depth * if k.sides == 1 { 0.4 } else { 0.5 })
}

/// The empty leg's hint, the set's default: AISC J2.2b can hold it under 6 mm along a plate's edge.
pub(crate) fn leg_hint(r: &Rules) -> &'static str {
    if set_of(r) == Set::Aisc { "ui.joint_plate.leg_hint_aisc" } else { "ui.joint_plate.leg_hint" }
}

/// The Checks section: the previewed plate's checks or the preview's error; "…" while the preview
/// computes (what it shows is for other inputs) or before it has made a plate.
pub(crate) fn check_lines(app: &SolveApp) -> Vec<(String, StatusTone)> {
    if app.preview.busy {
        return vec![("…".into(), StatusTone::Dim)];
    }
    if let Some(checks) = app.preview.joint_plate_checks.as_deref().filter(|c| !c.is_empty()) {
        let tone = |l: Level| match l {
            Level::Ok | Level::Info => StatusTone::Dim,
            Level::Warn => StatusTone::Warning,
            Level::Error => StatusTone::Error,
        };
        // A rule's check, then where it comes from: "clause · edition · checked".
        let source = |c: &joint_plate::Check| {
            let clause = c.clause.clone()?;
            let word = |m| if m == Confidence::Checked { "ui.joint_plate.checked" } else { "ui.joint_plate.unconfirmed" };
            let mark = c.confidence.map(|m| app.tr(word(m)).to_string());
            let parts: Vec<String> = std::iter::once(clause).chain(c.edition.clone()).chain(mark).filter(|p| !p.is_empty()).collect();
            Some((parts.join(" · "), StatusTone::Dim))
        };
        return checks.iter().flat_map(|c| std::iter::once((c.text.clone(), tone(c.level))).chain(source(c))).collect();
    }
    if let Some(error) = &app.preview.error {
        return vec![(error.clone(), StatusTone::Error)];
    }
    let made = app.preview.active && app.preview.joint_plate_checks.is_some();
    vec![(if made { tr!(app, "ui.joint_plate.no_checks").to_string() } else { "…".into() }, StatusTone::Dim)]
}

/// The Rules section's rows: the set, and with one its mode, bolt, preset, fabrication choices and
/// steel, the bolts, grades and steels the set's own. The bolt list is the company set's when it
/// has one; a rivet or plug weld (`fixing`) has no bolt, bolt grade or preset (the command takes
/// them as Custom). Execution Class shows under Eurocode only (ruling 12), Edge Cutting under AS
/// only. Timber checks no bolt grade or steel, so their rows hide under it, and Plate Material
/// shows under it only.
#[allow(dead_code)]
fn rule_rows(app: &SolveApp, ui: &mut egui::Ui, r: &mut Rules, editing: bool, fixing: usize) {
    let (sets, mut pick) = set_choices(app, r, editing);
    let was = pick;
    let sets: Vec<&str> = sets.iter().map(String::as_str).collect();
    // Only "None" (index 0) is active; all other rule sets are shown greyed out.
    let enabled: Vec<bool> = (0..sets.len()).map(|i| i == 0).collect();
    choice_row_enabled(ui, tr!(app, "ui.joint_plate.rule_set"), "joint_plate_rule_set", &mut pick, &sets, &enabled);
    if pick != was {
        choose_set(app, r, pick);
    }
    if action_row(ui, "joint_plate_manage_rules", "ui.joint_rules.manage") {
        let library = &app.preferences.joint_rule_sets;
        let shown = match &r.company {
            Some(c) if library.get(&c.name) == Some(c) => Shown::Company(c.name.clone()),
            _ => Shown::Builtin(set_of(r)),
        };
        crate::dialogs_fabrication_rules::open(ui.ctx(), library, shown);
    }
    if r.set == 0 {
        return;
    }
    let modes = [tr!(app, "ui.joint_plate.enforce"), tr!(app, "ui.joint_plate.warn_only")];
    choice_row(ui, tr!(app, "ui.joint_plate.mode"), "joint_plate_mode", &mut r.mode, &modes);
    let set = set_of(r);
    let timber = set == Set::Timber;
    if takes_bolt(fixing) {
        bolt_rows(app, ui, r, fixing);
        if !timber {
            let grades = BoltGrade::ALL.iter().map(|g| g.name()).collect::<Vec<_>>();
            let listed = |i: usize| BoltGrade::ALL.get(i).is_some_and(|g| g.set() == set);
            subset_row(ui, tr!(app, "ui.joint_plate.bolt_grade"), "joint_plate_bolt_grade", &mut r.bolt_grade, &grades, listed);
        }
    }
    if timber {
        let plates = [tr!(app, "ui.joint_plate.plate_steel"), tr!(app, "ui.joint_plate.plate_plywood")];
        choice_row(ui, tr!(app, "ui.joint_plate.plate_material"), "joint_plate_plate_material", &mut r.plate, &plates);
    } else {
        let steels = SteelGrade::ALL.iter().map(|s| s.name()).collect::<Vec<_>>();
        let listed = |i: usize| SteelGrade::ALL.get(i).is_some_and(|s| s.set() == set);
        subset_row(ui, tr!(app, "ui.joint_plate.steel"), "joint_plate_steel", &mut r.steel, &steels, listed);
    }
    if set == Set::Eurocode {
        let excs =
            [tr!(app, "ui.joint_plate.exc1"), tr!(app, "ui.joint_plate.exc2"), tr!(app, "ui.joint_plate.exc3"), tr!(app, "ui.joint_plate.exc4")];
        choice_row(ui, tr!(app, "ui.joint_plate.exc"), "joint_plate_exc", &mut r.exc, &excs);
    }
    let grades = [tr!(app, "ui.joint_plate.p1"), tr!(app, "ui.joint_plate.p2"), tr!(app, "ui.joint_plate.p3")];
    choice_row(ui, tr!(app, "ui.joint_plate.edge_grade"), "joint_plate_edge_grade", &mut r.edge_grade, &grades);
    let making = [tr!(app, "ui.joint_plate.drilled"), tr!(app, "ui.joint_plate.punched")];
    choice_row(ui, tr!(app, "ui.joint_plate.hole_making"), "joint_plate_hole_making", &mut r.holes, &making);
    if set == Set::As {
        let cuts = [tr!(app, "ui.joint_plate.sheared"), tr!(app, "ui.joint_plate.machine_cut"), tr!(app, "ui.joint_plate.rolled")];
        choice_row(ui, tr!(app, "ui.joint_plate.edge_cut"), "joint_plate_edge_cut", &mut r.edge_cut, &cuts);
    }
    // Exposed changes only a set whose greatest edge distance holds for exposed plates alone
    // (Eurocode); the command keeps it under the others.
    if joint_rules::snapshot(set).is_some_and(|s| s.edge_max_exposed_only) {
        row(ui, tr!(app, "ui.joint_plate.exposed"), |ui| {
            ui_kit::checkbox(ui, "", &mut r.exposed);
        });
    }
}

/// A choice row over the entries of `names` that `listed` takes, `i` the one chosen (an index into
/// `names`). The one chosen shows even when it isn't listed (a stored value from another set), so
/// the row never reads as another entry.
fn subset_row(ui: &mut egui::Ui, label: &str, id: &str, i: &mut usize, names: &[&str], listed: impl Fn(usize) -> bool) {
    let shown: Vec<usize> = (0..names.len()).filter(|&j| j == *i || listed(j)).collect();
    let labels: Vec<&str> = shown.iter().filter_map(|&j| names.get(j).copied()).collect();
    let mut pick = shown.iter().position(|&j| j == *i).unwrap_or_default();
    choice_row(ui, label, id, &mut pick, &labels);
    if let Some(&j) = shown.get(pick) {
        *i = j;
    }
}

/// The Rules rows of a fixing with a bolt: the bolt, from the set's list (a setscrew's metric only,
/// ruling 11), or a wood screw from the set's screws; and the preset.
fn bolt_rows(app: &SolveApp, ui: &mut egui::Ui, r: &mut Rules, fixing: usize) {
    let s = rule_set(r);
    if fixing == WOOD_SCREW {
        let screws = screw_names();
        let names: Vec<&str> = screws.iter().map(String::as_str).collect();
        let listed = |i: usize| names.get(i).is_some_and(|n| s.as_ref().is_none_or(|s| s.bolt(n).is_some() && s.bolt_allowed(n)));
        subset_row(ui, tr!(app, "ui.joint_plate.screw"), "joint_plate_screw", &mut r.screw, &names, listed);
    } else {
        let names = joint_rules::bolt_names();
        let listed = |i: usize| bolt_in(s.as_ref(), i) && (fixing != SETSCREW || i < BOLTS.len());
        subset_row(ui, tr!(app, "ui.joint_plate.bolt"), "joint_plate_bolt", &mut r.bolt, &names, listed);
    }
    let presets = [tr!(app, "ui.joint_plate.minimum"), tr!(app, "ui.joint_plate.typical"), tr!(app, "ui.joint_plate.custom")];
    choice_row(ui, tr!(app, "ui.joint_plate.preset"), "joint_plate_preset", &mut r.preset, &presets);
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
/// under Custom and Enforce the bump to the bolt's minimums. A wood screw without a set takes the
/// default 6 mm screw's ISO 273 medium hole (6.6 mm) in place of the bolt's default hole.
pub(crate) fn fixing_changed(app: &SolveApp, k: &mut JointPlate) {
    if k.fixing == WOOD_SCREW
        && k.rules.set == 0
        && k.hole_diameter == JointPlate::default().hole_diameter
        && let Some(hole) = solidcraft_engine::cmd::clearance_diameter("M6", "medium")
    {
        k.hole_diameter = mm(hole);
    }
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

/// The set picker's choices: the built-in sets ([`BUILT_IN`]), the company sets in preferences,
/// then the company set the plate stores when preferences don't have it as stored (Review Focus 2:
/// deleted or changed since), marked as saved in the plate when `editing` one; and the one chosen.
pub(crate) fn set_choices(app: &SolveApp, r: &Rules, editing: bool) -> (Vec<String>, usize) {
    let library = app.preferences.joint_rule_sets.sets();
    let mut sets: Vec<String> = BUILT_IN.iter().map(|(_, key)| app.tr(*key).to_string()).collect();
    sets.extend(library.iter().map(|c| c.name.clone()));
    let chosen = match &r.company {
        None => r.set.min(BUILT_IN.len() - 1),
        Some(c) => match library.iter().position(|s| s == c) {
            Some(i) => i + BUILT_IN.len(),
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

/// Choosing entry `i` of [`set_choices`]: a company set's definition is copied in, its base the
/// set; the stored one, listed after the preferences' sets, is kept.
pub(crate) fn choose_set(app: &SolveApp, r: &mut Rules, i: usize) {
    let library = app.preferences.joint_rule_sets.sets();
    r.from_library = i.checked_sub(BUILT_IN.len()).is_some_and(|i| library.get(i).is_some());
    (r.set, r.company) = match i.checked_sub(BUILT_IN.len()) {
        None => (i, None),
        Some(i) => {
            let company = library.get(i).cloned().or_else(|| r.company.clone());
            let base = company.as_ref().and_then(|c| BUILT_IN.iter().position(|b| b.0 == c.base));
            (base.unwrap_or(1), company)
        }
    };
}

/// The Fabrication Rules window saved, renamed (`new`) or deleted (none) company set `old`. A dialog
/// that has `old` chosen follows it, as a set change: Ruling 7's bolt move, then the preset or the
/// bump. Deleted, a new plate falls back to the set's base (Eurocode, AISC or AS), named in a note;
/// a plate being edited keeps the copy it stores, and follows a save only of a set picked from
/// preferences in the edit, not of one that merely equals the set it stores.
pub(crate) fn company_changed(app: &SolveApp, k: &mut JointPlate, old: &Company, new: Option<&Company>) {
    if k.rules.company.as_ref() != Some(old) || (k.step.is_some() && (new.is_none() || !k.rules.from_library)) {
        return;
    }
    let was = k.rules.clone();
    k.rules.company = new.cloned();
    rules_changed(app, k, &was);
    if new.is_none() {
        let base = set_label(set_of(&k.rules));
        k.moved.push(solidcraft_ui_text::format("ui.joint_plate.set_deleted", &[("name", &old.name), ("set", base)]));
    }
}

/// Built-in set `set`'s name as the set picker shows it ("AISC (draft)").
fn set_label(set: Set) -> &'static str {
    BUILT_IN.iter().find(|b| b.0 == set).map_or("", |b| solidcraft_ui_text::tr(b.1))
}

/// After the Rules rows changed from `was`. Another built-in set takes its own grade and steel
/// (ruling 13) and moves a bolt it doesn't list into its list (rulings 13 and 7). Then choosing a
/// set, a preset or, under a preset, a bolt or edge cutting fills the spacings from the preset; a
/// bolt, set or edge cutting changed under Custom and Enforce moves each spacing under its new
/// minimum up to it, with a note per value moved; Warn only keeps them.
pub fn rules_changed(app: &SolveApp, k: &mut JointPlate, was: &Rules) {
    let set = set_of(&k.rules);
    if set != set_of(was) && set != Set::None {
        let r = &mut k.rules;
        if BoltGrade::ALL.get(r.bolt_grade).is_none_or(|g| g.set() != set) {
            r.bolt_grade = grade_index(BoltGrade::default_for(set));
        }
        if SteelGrade::ALL.get(r.steel).is_none_or(|s| s.set() != set) {
            r.steel = steel_index(SteelGrade::default_for(set));
        }
    }
    weld_bump(app, k, was);
    // A rivet's or plug weld's spacings are typed: no bolt to move, no preset to fill.
    if !takes_bolt(k.fixing) {
        return;
    }
    let r = &k.rules;
    let set_changed = (r.set, &r.company) != (was.set, &was.company);
    if !set_changed && (r.bolt, r.screw, r.preset, r.edge_cut, r.plate) == (was.bolt, was.screw, was.preset, was.edge_cut, was.plate) {
        return;
    }
    k.moved.clear();
    if set_changed {
        bolt_into_set(k);
    }
    let r = &k.rules;
    if r.preset != CUSTOM {
        fill(k);
    } else if (set_changed || r.bolt != was.bolt || r.edge_cut != was.edge_cut) && r.mode == 0 {
        bump(app, k);
    }
}

/// Whether set `s` (with a company set's restrictions) takes bolt `i` of
/// [`joint_rules::bolt_names`]; any without a set.
fn bolt_in(s: Option<&Snapshot>, i: usize) -> bool {
    let name = bolt_name(i);
    !name.is_empty() && s.is_none_or(|s| s.bolt(name).is_some() && s.bolt_allowed(name))
}

/// A bolt the built-in set doesn't take becomes M20 (ruling 13); then one a company set doesn't
/// list moves to the next size up it lists, or its largest when none is bigger (Ruling 7). Each
/// move is noted.
fn bolt_into_set(k: &mut JointPlate) {
    let note = |from: &str, to: &str, set: &str| solidcraft_ui_text::format("ui.joint_plate.moved_bolt", &[("from", from), ("to", to), ("set", set)]);
    let set = set_of(&k.rules);
    let from = bolt_name(k.rules.bolt);
    if let Some(base) = joint_rules::snapshot(set)
        && base.bolt(from).is_none()
        && let Some(m20) = bolt_index("M20")
    {
        k.moved.push(note(from, "M20", set_label(set)));
        k.rules.bolt = m20;
    }
    let Some(s) = rule_set(&k.rules) else { return };
    let from = bolt_name(k.rules.bolt);
    let Some(d) = s.bolt(from).map(|b| b.d).filter(|_| !s.bolt_allowed(from)) else { return };
    let listed = || s.bolts.iter().filter(|b| s.bolt_allowed(&b.name));
    let bigger = listed().filter(|b| b.d >= d).min_by(|a, b| a.d.total_cmp(&b.d));
    let Some(to) = bigger.or_else(|| listed().max_by(|a, b| a.d.total_cmp(&b.d))).and_then(|b| bolt_index(&b.name)) else { return };
    let company = s.company.as_ref().map_or("", |c| c.name.as_str());
    k.moved.push(note(from, bolt_name(to), company));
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

/// The rule set's numbers, a company set's tightened; none without a set or with a company set
/// that isn't valid (the command refuses it).
fn rule_set(r: &Rules) -> Option<Snapshot> {
    match (&r.company, set_of(r)) {
        (_, Set::None) => None,
        (Some(c), _) => joint_rules::resolve(c).ok(),
        (None, set) => joint_rules::snapshot(set),
    }
}

/// [`rule_set`] and the bolt (or wood screw) `fixing` takes, when the set takes it.
fn rule_bolt(r: &Rules, fixing: usize) -> Option<(Snapshot, BoltRow)> {
    let s = rule_set(r)?;
    let bolt = s.bolt(&fastener(r, fixing))?.clone();
    Some((s, bolt))
}

fn mm(v: f64) -> String {
    format!("{} mm", short(v))
}

/// The spacings of the chosen preset; Custom keeps them.
fn fill(k: &mut JointPlate) {
    if !takes_bolt(k.fixing) {
        return;
    }
    let Some((s, b)) = rule_bolt(&k.rules, k.fixing) else { return };
    let preset = match k.rules.preset {
        0 => Preset::Minimum,
        1 => Preset::Typical,
        _ => return,
    };
    // Timber's presets depend on the plate (and can leave no room on a narrow face: the preview
    // says so).
    let v = match s.timber {
        Some(_) => joint_rules::timber_preset(&s, &b, preset, plate(&k.rules)),
        None => joint_rules::preset(&s, &b, preset, k.pattern == 1, edge_cut(&k.rules)),
    };
    if let Some(v) = v {
        [k.edge_distance, k.pitch, k.gauge, k.end_clearance] = [v.edge, v.pitch, v.gauge, v.end].map(mm);
    }
}

/// The Enforce bump (spec 6.6): each spacing under the bolt's minimum as the checks hold it moves
/// up to it rounded up to 0.1 mm, noted, as the Minimum preset gives it (ruling 4: AISC M20's 2⅔ d
/// = 53.33 → 53.4, 1/2 in's 19.05 mm edge → 19.1). The gauge only with two lines (its row is hidden
/// otherwise), and a staggered one's least is for the pitch as moved.
fn bump(app: &SolveApp, k: &mut JointPlate) {
    let Some((s, b)) = rule_bolt(&k.rules, k.fixing) else { return };
    let (d, d0, cut) = (b.d, b.hole.value, edge_cut(&k.rules));
    let bolt = fastener(&k.rules, k.fixing);
    let bolt = bolt.as_str();
    // A value that doesn't read is the preview's to refuse; a bare number is in the design's units,
    // as OK reads it.
    let read = |value: &str| crate::length_input::eval(&app.session.doc, value, ValueKind::Length).ok().filter(|v| v.is_finite());
    let moved = &mut k.moved;
    let mut raise = |value: &mut String, min: f64, key: &str| {
        // A value the check passes stays; one it breaks moves to the preset's rounding.
        if let Some(v) = read(value).filter(|v| *v < joint_rules::least_to_type(min) - 1e-9) {
            let min = joint_rules::round_up(min, 0.1);
            moved.push(solidcraft_ui_text::format(key, &[("from", &short(v)), ("to", &short(min)), ("bolt", bolt)]));
            *value = mm(min);
        }
    };
    raise(&mut k.edge_distance, s.edge_min(&b, d0, cut), "ui.joint_plate.moved_edge");
    raise(&mut k.pitch, s.line_pitch_min(d, d0, k.lines == 2 && k.pattern == 1), "ui.joint_plate.moved_pitch");
    if k.lines == 2 {
        let min = if k.pattern == 1 { read(&k.pitch).map(|p| s.stagger_gauge_min(d, d0, p)) } else { Some(s.gauge_min(d, d0, false)) };
        if let Some(min) = min {
            raise(&mut k.gauge, min, "ui.joint_plate.moved_gauge");
        }
    }
    raise(&mut k.end_clearance, s.end_min(&b, d0, cut), "ui.joint_plate.moved_end");
}

/// Ruling 11's bump for the welds, after the Rules rows changed from `was`: once a set's Enforce
/// applies (the set or mode changed to it), a square edge's fillet leg under the set's least moves
/// up to it; under Enforce with edge grade P3 (newly so) where the set has P3's radius, a top edge
/// chamfer under P3's 2 mm moves up to it. Neither goes past its hard limit (the leg the plate's
/// thickness, the chamfer a third of it): on a plate too thin to reach the minimum it stops there,
/// and the note says the minimum needs a thicker plate. Each value moved is noted; Warn only keeps
/// them. AS has no weld limits (ruling 8), so no leg moves under it.
fn weld_bump(app: &SolveApp, k: &mut JointPlate, was: &Rules) {
    let enforce = |r: &Rules| set_of(r) != Set::None && r.mode == 0;
    let p3 = |r: &Rules| EDGE_GRADES.get(r.edge_grade) == Some(&"p3") && joint_rules::snapshot(set_of(r)).is_some_and(|s| s.p3_radius.is_some());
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
    let set = set_of(&k.rules);
    if became
        && k.prep == SQUARE
        && let Some(w) = joint_rules::weld_limits(set)
    {
        let leg = if k.leg.trim().is_empty() { thickness.map(|t| joint_plate::default_leg(t, set)) } else { read(&k.leg) };
        // Eurocode's least leg doesn't depend on the thickness. AISC's (Table J2.4) is by the thinner
        // of the plate and the member walls, which the dialog doesn't see: the plate stands for it,
        // and the checks read the walls too.
        let min = w.leg_min(thickness.unwrap_or(0.0));
        let clause = w.leg_min_limit(thickness.unwrap_or(0.0)).map_or("", |l| l.clause.as_str());
        // The most the leg can be along the plate's edge: its thickness, or AISC J2.2b's t − 2 mm.
        let most = thickness.map(|t| (t, w.leg_max(t).unwrap_or(t)));
        match (leg.filter(|v| *v < min - 1e-9), most) {
            // A plate thinner than the minimum: the leg goes up to its thickness, an empty leg's
            // default (the set's default is t here).
            (Some(v), Some((t, most))) if most < min - 1e-9 && most >= t - 1e-9 => {
                let (from, to, need) = (short(v), short(t), short(min));
                let args: [(&str, &str); 4] = [("from", &from), ("to", &to), ("clause", clause), ("need", &need)];
                k.weld_moved.push(solidcraft_ui_text::format("ui.joint_plate.moved_leg_short", &args));
                k.leg.clear();
            }
            // J2.2b holds the leg under J2.4's least along this plate's edge: nothing to move to;
            // the checks show the clash.
            (Some(_), Some((_, most))) if most < min - 1e-9 => {}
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
    let (_, b) = rule_bolt(&k.rules, k.fixing)?;
    let (d, d0) = (b.d, b.hole.value);
    Some(format!("{} mm ({} + {})", short(d0), b.name, short(d0 - d)))
}

/// Whether `haystack` contains `token` as a whole identifier (not as a prefix of a longer id like
/// `l2` inside `l26`).
fn contains_token(haystack: &str, token: &str) -> bool {
    if token.is_empty() {
        return false;
    }
    let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let bytes = haystack.as_bytes();
    let mut from = 0;
    while let Some(pos) = haystack.get(from..).and_then(|s| s.find(token)) {
        let start = from + pos;
        let end = start + token.len();
        let left_ok = start == 0 || bytes.get(start - 1).is_none_or(|&b| !is_word(b));
        let right_ok = bytes.get(end).is_none_or(|&b| !is_word(b));
        if left_ok && right_ok {
            return true;
        }
        from = end;
    }
    false
}

/// The sketch line id of frame member body `body` in `st`, if it comes from a `FrameMember`.
pub(crate) fn member_line_id(app: &SolveApp, st: &solidcraft_engine::doc::ModelState, body: &str) -> Option<String> {
    let mb = st.body(body)?;
    let f = app.session.doc.feature(mb.feature)?;
    let FeatureKind::FrameMember { names, .. } = &f.kind else { return None };
    if let Some((line, _)) = names.iter().find(|(_, name)| name.as_str() == body) {
        return Some(line.clone());
    }
    let before = app.session.model.state_before(f.id);
    solidcraft_engine::doc::frame::member_line_ids(&before, &f.kind)
        .ok()?
        .into_iter()
        .find(|line| joint_plate::line_body(st, f.id, line).is_some_and(|found| found.name == body))
}

/// Whether the preview currently carries an error or any warning/error check that could flag a joint.
fn has_preview_warnings(app: &SolveApp) -> bool {
    app.preview.error.is_some()
        || app.preview.joint_plate_checks.as_deref().is_some_and(|cs| cs.iter().any(|c| matches!(c.level, Level::Warn | Level::Error)))
}

/// Preview refusal or check warning/error messages that apply to ticked joint row `j`.
#[cfg(test)]
pub(crate) fn joint_warning(app: &SolveApp, k: &JointPlate, j: &JointRow) -> Option<String> {
    if !j.on || app.preview.busy || !has_preview_warnings(app) {
        return None;
    }
    let st = k.step.map(|id| app.session.model.state_before(id)).unwrap_or_else(|| app.session.model.state());
    joint_warning_in(app, &st, j)
}

/// [`joint_warning`] using an already-resolved `ModelState`.
fn joint_warning_in(app: &SolveApp, st: &solidcraft_engine::doc::ModelState, j: &JointRow) -> Option<String> {
    if !j.on {
        return None;
    }
    let lines: Vec<String> = j.members.iter().filter_map(|body| member_line_id(app, st, body)).collect();
    let joint_tag = (lines.len() == j.members.len() && !lines.is_empty()).then(|| format!("joint of {}", lines.join(", ")));
    let matches_joint = |text: &str| {
        if text.contains("joint of ") {
            // A message naming a specific joint must not flag neighbouring joints sharing a member
            // (nor a 2-member prefix of a 3-member joint: require `:` or space, never `,`, after `tag`).
            joint_tag.as_deref().is_some_and(|tag| text.contains(&format!("{tag}:")) || text.contains(&format!("{tag} ")))
        } else {
            j.members.iter().any(|body| text.contains(&format!("`{body}`")) || contains_token(text, body))
                || lines.iter().any(|line| contains_token(text, line))
        }
    };
    let mut msgs = Vec::new();
    if let Some(err) = &app.preview.error {
        let shown = err.strip_prefix("invalid parameters for `").and_then(|rest| rest.split_once("`: ")).map_or(err.as_str(), |(_, msg)| msg);
        if matches_joint(shown) {
            msgs.push(shown.to_string());
        }
    }
    if let Some(checks) = app.preview.joint_plate_checks.as_deref() {
        for c in checks.iter().filter(|c| matches!(c.level, Level::Warn | Level::Error)) {
            if matches_joint(&c.text) && !msgs.contains(&c.text) {
                msgs.push(c.text.clone());
            }
        }
    }
    (!msgs.is_empty()).then(|| msgs.join("\n"))
}

/// Paint a highlight background behind a dialog row when lit from the 3D viewport (`lit`, with
/// an accent fill + left accent bar matching the Browser tree) or hovered directly (`hovered`).
fn paint_row_highlight(ui: &egui::Ui, bg: egui::layers::ShapeIdx, rect: egui::Rect, lit: bool, hovered: bool) {
    if !lit && !hovered {
        return;
    }
    let t = solidcraft_theme::Tokens::get();
    let frame = rect.expand2(egui::vec2(t.space_4, 1.0));
    let fill = if lit { t.accent.gamma_multiply(0.16) } else { t.hover };
    let fill_shape = egui::Shape::rect_filled(frame, t.radius_sm, fill);
    if lit {
        let bar = egui::Rect::from_min_size(frame.left_top() + egui::vec2(0.0, 2.0), egui::vec2(3.0, (frame.height() - 4.0).max(0.0)));
        ui.painter().set(bg, egui::Shape::Vec(vec![fill_shape, egui::Shape::rect_filled(bar, t.radius_sm / 4, t.accent)]));
    } else {
        ui.painter().set(bg, fill_shape);
    }
}

/// The preview plate (and packer) body names to light in the 3D viewport for the open Joint Plate
/// dialog: from hovering a ticked row in JOINTS, a row in MEMBER REACH, or a plate in the view.
pub(crate) fn hovered_plates(app: &SolveApp) -> Vec<&str> {
    let Some(d) = app.dialog.as_ref().filter(|_| !app.preview.busy) else {
        return Vec::new();
    };
    let Kind::JointPlate(k) = &d.kind else {
        return Vec::new();
    };
    let joint_idx = k
        .hover_joint
        .or_else(|| k.hover_reach.as_ref().map(|(i, _)| *i))
        .or_else(|| app.viewport.hover_preview_body.as_deref().and_then(|b| joint_of_plate(app, b)));
    let Some(i) = joint_idx else {
        return Vec::new();
    };
    let Some(ticked) = ticked_index(&k.joints, i) else {
        return Vec::new();
    };
    app.preview
        .joint_plate_groups
        .iter()
        .find(|(idx, _)| *idx == ticked)
        .map(|(_, names)| names.iter().map(String::as_str).collect())
        .unwrap_or_default()
}

/// The member tube body name to light in the 3D viewport when hovering a row in MEMBER REACH or
/// hovering a listed member tube directly in the view.
pub(crate) fn hovered_tube(app: &SolveApp) -> Option<&str> {
    let d = app.dialog.as_ref()?;
    let Kind::JointPlate(k) = &d.kind else {
        return None;
    };
    k.hover_reach.as_ref().map(|(_, member)| member.as_str()).or(app.viewport.hover_joint_plate_tube.as_deref())
}

/// The index in `joints` whose previewed Joint Plate includes body `body` (works even while
/// `app.dialog` is temporarily `take()`n during dialog rendering).
pub(crate) fn joint_of_plate_in(app: &SolveApp, joints: &[JointRow], body: &str) -> Option<usize> {
    if app.preview.busy {
        return None;
    }
    let (ticked, _) = app.preview.joint_plate_groups.iter().find(|(_, names)| names.iter().any(|n| n == body))?;
    joints.iter().enumerate().filter(|(_, j)| j.on).nth(*ticked).map(|(i, _)| i)
}

/// The index in `k.joints` whose previewed Joint Plate includes body `body`.
pub(crate) fn joint_of_plate(app: &SolveApp, body: &str) -> Option<usize> {
    let d = app.dialog.as_ref()?;
    let Kind::JointPlate(k) = &d.kind else {
        return None;
    };
    joint_of_plate_in(app, &k.joints, body)
}

/// Whether `body` is a member of any ticked joint in the open Joint Plate dialog (so hovering it
/// in the 3D viewport highlights its Member Reach row(s)).
pub(crate) fn has_member_tube(app: &SolveApp, body: &str) -> bool {
    let Some(d) = app.dialog.as_ref() else {
        return false;
    };
    let Kind::JointPlate(k) = &d.kind else {
        return false;
    };
    k.joints.iter().filter(|j| j.on).any(|j| j.members.iter().any(|m| m == body))
}

/// Convert an index `i` in `joints` into its ordinal among ticked joints (`None` if unticked).
fn ticked_index(joints: &[JointRow], i: usize) -> Option<usize> {
    if !joints.get(i)?.on {
        return None;
    }
    Some(joints.get(..i)?.iter().filter(|j| j.on).count())
}

/// Whether the typed `Sharp corner < Angle` expression evaluates to a positive finite angle
/// (enabling the `Sharp corner Cut-back` row).
pub(crate) fn sharp_angle_active(app: &SolveApp, text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    app.session.doc.eval(&Expr::from(trimmed), ValueKind::Angle).ok().is_some_and(|v| v.is_finite() && v > 0.0)
}

/// Non-blocking inline warning when a typed `Member hole diameter` is smaller than the effective
/// `Plate hole diameter`.
pub(crate) fn member_hole_warning(app: &SolveApp, k: &JointPlate) -> Option<String> {
    let typed = k.member_hole_diameter.trim();
    if typed.is_empty() {
        return None;
    }
    let md = app.session.doc.eval(&Expr::from(typed), ValueKind::Length).ok()?;
    let pd = match rule_bolt(&k.rules, k.fixing) {
        Some((_, b)) => b.hole.value,
        None => app.session.doc.eval(&Expr::from(k.hole_diameter.trim()), ValueKind::Length).ok()?,
    };
    (md.is_finite() && pd.is_finite() && md < pd - 1e-9).then(|| tr!(app, "ui.joint_plate.member_hole_smaller").to_string())
}

/// Whether `text` is empty or evaluates to exactly zero angle (so the default sharp-corner keys
/// can be omitted from the command parameters).
fn sharp_angle_is_zero(app: &SolveApp, text: &str) -> bool {
    let trimmed = text.trim();
    trimmed.is_empty() || app.session.doc.eval(&Expr::from(trimmed), ValueKind::Angle).ok() == Some(0.0)
}

/// The joints found and added, each ticked or not and removable, with Add Joint under them.
fn joint_rows(app: &SolveApp, ui: &mut egui::Ui, k: &mut JointPlate, inputs: &mut [SelInput]) {
    if let Some((text, tone)) = find_status(app, k) {
        status_line(ui, &text, tone);
    }
    let view_hovered_joint = app.viewport.hover_preview_body.as_deref().and_then(|b| joint_of_plate_in(app, &k.joints, b));
    let warnings: Vec<Option<String>> = if app.preview.busy || !has_preview_warnings(app) {
        vec![None; k.joints.len()]
    } else {
        let st = k.step.map(|id| app.session.model.state_before(id)).unwrap_or_else(|| app.session.model.state());
        k.joints.iter().map(|j| joint_warning_in(app, &st, j)).collect()
    };
    let mut remove = None;
    for (i, (j, warning)) in k.joints.iter_mut().zip(warnings).enumerate() {
        ui.push_id(("joint_plate_joint", i), |ui| {
            let bg = ui.painter().add(egui::Shape::Noop);
            let row_resp = ui
                .horizontal(|ui| {
                    // Long member names wrap inside the panel instead of widening it past the window.
                    let t = solidcraft_theme::Tokens::get();
                    let icon_space = if warning.is_some() { t.space_16 + t.space_4 } else { 0.0 };
                    let width = (ui.available_width() - t.space_24 - t.space_4 - icon_space).max(0.0);
                    ui.allocate_ui_with_layout(egui::vec2(width, t.space_24), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                        ui_kit::checkbox(ui, &j.members.join(", "), &mut j.on);
                    });
                    if let Some(warn) = &warning {
                        let (rect, response) = ui.allocate_exact_size(egui::vec2(t.space_16, t.space_16), egui::Sense::hover());
                        crate::icons::paint_icon(ui.painter(), rect, "warning", 1.0);
                        response.backing_on_hover_text(warn);
                    }
                    if ui_kit::button(ui, "×", Button::Small).backing_on_hover_text(tr!(app, "ui.joint_plate.remove_joint")).clicked() {
                        remove = Some(i);
                    }
                })
                .response;
            let row_hovered = j.on && ui.rect_contains_pointer(row_resp.rect);
            if row_hovered {
                k.hover_joint = Some(i);
            }
            let lit = view_hovered_joint == Some(i);
            paint_row_highlight(ui, bg, row_resp.rect, lit, row_hovered);
            if let Some(e) = row_error(j) {
                status_line(ui, &e, StatusTone::Error);
            }
        });
    }
    if let Some(i) = remove.filter(|i| *i < k.joints.len()) {
        k.joints.remove(i);
    }
    if action_row(ui, "joint_plate_add", "ui.joint_plate.add_joint") {
        add_joint(app, k, inputs);
    }
    if let Some(note) = &k.note {
        status_line(ui, note, StatusTone::Warning);
    }
}

/// What finding the joints said: why it failed, or that the face's plane has none.
pub(crate) fn find_status(app: &SolveApp, k: &JointPlate) -> Option<(String, StatusTone)> {
    if let Some(e) = &k.find_error {
        return Some((e.clone(), StatusTone::Error));
    }
    k.found_none.then(|| (tr!(app, "ui.joint_plate.no_joints").to_string(), StatusTone::Dim))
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
        let loaded = |old: &JointRow| {
            let own = |m: &String| old.members.iter().position(|o| o == m).and_then(|p| old.loaded.get(p)).copied().unwrap_or(true);
            members.iter().map(own).collect::<Vec<bool>>()
        };
        let (on, reach) = old.map_or_else(|| (i == 0, vec![String::new(); members.len()]), |o| (o.on, reach(o)));
        let loaded = old.map_or_else(|| vec![true; members.len()], loaded);
        joints.push(JointRow { face: face.clone(), members, reach, on, found: true, missing: Vec::new(), loaded });
    }
    // The joints kept win over the farthest found ones.
    joints.truncate(MAX_JOINTS.saturating_sub(kept.len()));
    joints.extend(kept);
    joints.truncate(MAX_JOINTS);
    k.joints = joints;
    fit_on_timber(app, k);
}

/// A new plate's timber joint fits its reach to the holes: a typed reach seldom leaves them room
/// past timber's end distances.
fn fit_on_timber(app: &SolveApp, k: &mut JointPlate) {
    if k.step.is_none() && on_timber(app, k) {
        k.fit = true;
    }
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
    let (reach, loaded) = (vec![String::new(); members.len()], vec![true; members.len()]);
    k.joints.push(JointRow { face, reach, loaded, members, on: true, found: false, missing: Vec::new() });
    fit_on_timber(app, k);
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
/// goes as its default, so a draft left in it is neither checked nor kept.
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
            // Loaded is the command's default.
            if j.loaded.get(i) == Some(&false) {
                m["loaded"] = json!(false);
            }
            m
        };
        joints.push(json!({"face": j.face, "members": j.members.iter().enumerate().map(member).collect::<Vec<_>>()}));
    }
    if joints.is_empty() {
        return Err(tr!(app, "error.joint_plate_none").into());
    }
    let word = |words: &[&'static str], i: usize| words.get(i).or(words.first()).copied().unwrap_or_default();
    let default = JointPlate::default();
    let shown = |on: bool, typed: &String, default: &String| if on { typed.clone() } else { default.clone() };
    let holes = k.lines != 0;
    let mut args = json!({
        "joints": joints,
        "reach": shown(!fitting(k), &k.reach, &default.reach),
        "edges": word(&EDGES, k.edges),
        "thickness": k.thickness,
        "sides": word(&SIDES, k.sides),
        "cutback": k.cutback,
        "setback": k.setback,
        "lines": word(&LINES, k.lines),
        "pattern": word(&PATTERNS, k.pattern),
        "hole_diameter": shown(holes, &k.hole_diameter, &default.hole_diameter),
        "edge_distance": shown(holes, &k.edge_distance, &default.edge_distance),
        "pitch": shown(holes, &k.pitch, &default.pitch),
        "gauge": shown(k.lines == 2, &k.gauge, &default.gauge),
        "end_clearance": shown(holes, &k.end_clearance, &default.end_clearance),
        "fixing": word(&FIXINGS, k.fixing),
    });
    if k.lines != 0 && matches!(k.fixing, BOLT | RIVET) && !k.member_hole_diameter.trim().is_empty() {
        args["member_hole_diameter"] = json!(k.member_hole_diameter);
    }
    if !sharp_angle_is_zero(app, &k.sharp_corner_angle) {
        args["sharp_corner_angle"] = json!(k.sharp_corner_angle);
        if sharp_angle_active(app, &k.sharp_corner_angle) {
            args["sharp_corner_cutback"] = json!(k.sharp_corner_cutback);
        }
    }
    let bolted = takes_bolt(k.fixing);
    if set_of(&k.rules) != Set::None {
        let r = &k.rules;
        let set = set_of(r);
        args["rules"] = json!({
            "set": set,
            "mode": word(&MODES, r.mode),
            "preset": word(&PRESETS, r.preset),
            "bolt": fastener(r, k.fixing),
            "bolt_grade": BoltGrade::ALL.get(r.bolt_grade).copied().unwrap_or(BoltGrade::default_for(set)),
            "exc": word(&EXCS, r.exc),
            "edge_grade": word(&EDGE_GRADES, r.edge_grade),
            "holes": word(&HOLE_MAKING, r.holes),
            "exposed": r.exposed,
            "steel": SteelGrade::ALL.get(r.steel).copied().unwrap_or(SteelGrade::default_for(set)),
        });
        // The command's default when left out; kept under the other sets, as the command keeps it.
        if edge_cut(r) != EdgeCut::Sheared {
            args["rules"]["edge_cut"] = json!(edge_cut(r));
        }
        if let Some(c) = &r.company {
            args["rules"]["company"] = serde_json::to_value(c).map_err(|e| e.to_string())?;
        }
        // Plywood is refused under the steel sets: only Timber's plate goes.
        if set == Set::Timber {
            args["rules"]["plate"] = json!(plate(r));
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
    } else if k.fixing == WOOD_SCREW {
        args["pilot_diameter"] = json!(k.pilot_diameter);
    }
    if k.fixing == WOOD_SCREW {
        let typed = Some(k.pilot_depth.clone()).filter(|p| !p.trim().is_empty());
        if let Some(depth) = typed.or_else(|| pilot_hint(k, &timber_joints(app, k)).map(mm)) {
            args["pilot_depth"] = json!(depth);
        }
    }
    // Timber takes square edges only (ruling 3): its hidden preparation isn't sent.
    let prep = if on_timber(app, k) { SQUARE } else { k.prep };
    // The whole weld every time: one left out stores the defaults.
    let mut weld = json!({
        "prep": word(&PREPS, prep),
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
