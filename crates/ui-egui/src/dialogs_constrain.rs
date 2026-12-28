//! The Constrain dialog (`assembly.constraint.create`, `assembly.constraint.edit`): a reference is
//! picked on each part first (a planar face, a round edge or face, a point), then the rules those
//! fit are offered (two faces: mate, flush, distance, parallel…; two round ones: concentric,
//! insert…). Apply adds the rule and keeps the dialog on the same two parts, for the next rule
//! between them. The rules already between the two parts are listed: each can be loaded to change
//! it (through `assembly.constraint.edit`), suppressed or deleted. Center adds a face pair
//! in place of a single reference. A line says how free the moving part is with the previewed rule.

use crate::dialogs::tool_body::ToolBody;
use crate::tool_form::{Accessory, Control, Field};
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::joints::{self, Constraint, RefShape};
use solidcraft_engine::doc::{Document, expr};

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::dialogs_assembly::{Asm, Hover, SNAPS, SnapKind, SnapPt, between_face_picks, neither_moves, picked_snap, side_pick, snap_in};
use crate::length_input;
use crate::selection::{PLANAR_FACES, SelInput, same_item};

#[derive(Clone, Debug, Default)]
pub struct ConstrainForm {
    /// The rule chosen, among those that fit the picks.
    pub rule: Option<Constraint>,
    /// Only a button click on these exact origins starts a quick placement.
    quick_picks: Option<[Value; 2]>,
    /// The Center mode: the first two references are the walls of one part, the third the
    /// part to center between them (`assembly.constraint.create`'s center rule).
    pub center: bool,
    /// Pick the moving reference from two faces, rather than a plane or axis.
    center_pair: bool,
    /// References retained separately for ordinary, center-by-snap, and center-by-face modes.
    mode_inputs: [Option<Vec<SelInput>>; 3],
    /// A mate's or flush's gap, a distance (a length or an expression).
    pub offset: String,
    /// The Offset a loaded constraint was shown with. While it is unchanged the constraint's own
    /// value is sent, as the text in the design's unit may round it.
    loaded_offset: Option<String>,
    /// An angle rule's angle.
    pub angle: String,
    /// Turn the moving part over.
    pub flip: bool,
    /// The Mate's own option, for a mate between two planar faces: bring the two faces' centres
    /// together, as a Planar joint does.
    pub center_faces: bool,
    /// Why the last Apply, Suppress, Delete or Edit was refused.
    pub error: Option<String>,
    /// The two parts (a's occurrence, b's) the last rule was applied to: their rules stay listed
    /// while the next references are picked.
    pub pair: Option<(u64, u64)>,
    /// The constraint being changed (loaded from the list), and the picks it was loaded with: picking
    /// something else makes a new rule instead.
    pub editing: Option<(u64, Vec<Option<Sel>>)>,
    /// The snap under the cursor, as the Joint dialog keeps it for its glyphs.
    pub hover: Hover,
    /// How free the moving part is in the saved design, worked out once per design (the line shown
    /// while nothing is previewed): the design it is for, the occurrence, the text, a warning.
    pub saved: Option<(std::sync::Weak<Document>, u64, String, bool)>,
    /// The last rule applied, offered first when it fits the next picks (Remember command dialog
    /// values).
    recalled: Option<Recalled>,
    /// The rule shown is only the likeliest for the picks (none chosen, loaded or recalled fitted
    /// them): new picks may still take the recalled rule.
    fallback: bool,
}

/// What a later Constrain reuses of an applied rule (#27345): the rule, and the gap or distance
/// or the angle it was made with. The picks, the two parts, Flip, Center and a mate's centre
/// option belong to the rule just made, so they are never reused.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Recalled {
    rule: Constraint,
    offset: Option<RecalledOffset>,
    // With rule buttons, another rule can follow Angle without replacing the last
    // accepted angle with a value typed during a preview.
    angle: Option<String>,
}

/// A recalled gap or distance, and what it takes to show it in a design with another unit.
#[derive(Clone, Debug, PartialEq)]
struct RecalledOffset {
    /// As it was typed.
    text: String,
    /// The unit of the design it was typed in.
    unit: String,
    /// Its length, unless it names a parameter.
    mm: Option<f64>,
}

impl RecalledOffset {
    fn new(doc: &Document, text: &str) -> Self {
        let mm = expr::references(text).is_empty().then(|| length_input::eval(doc, text, expr::Kind::Length).ok()).flatten();
        Self { text: text.into(), unit: length_input::unit(doc).into(), mm }
    }

    /// As typed while the unit is the same, otherwise the same length in the design's unit.
    fn shown(&self, doc: &Document) -> String {
        match self.mm {
            Some(mm) if self.unit != length_input::unit(doc) => length_input::model(doc, mm),
            _ => self.text.clone(),
        }
    }
}

fn start_form(doc: &Document) -> ConstrainForm {
    ConstrainForm { offset: length_input::in_design_unit(doc, "0"), angle: "90 deg".into(), ..Default::default() }
}

/// Whether rule `c` has a gap or a distance (the Offset row).
fn has_offset(c: Constraint) -> bool {
    matches!(c, Constraint::Mate | Constraint::Flush | Constraint::Distance | Constraint::Tangent)
}

/// With Remember command dialog values on, keep the rule `f` applies for the next Constrain, and
/// return it. A change to a listed rule and the Center mode keep nothing.
pub(crate) fn remember(app: &mut SolveApp, f: &ConstrainForm, inputs: &[SelInput]) -> Option<Recalled> {
    if !app.preferences.remember_dialog_values || f.center || editing(f, inputs).is_some() {
        return None;
    }
    let rule = f.rule?;
    let kept = Recalled {
        rule,
        offset: has_offset(rule).then(|| RecalledOffset::new(&app.session.doc, &f.offset)),
        angle: if rule == Constraint::Angle {
            Some(f.angle.clone())
        } else if f.quick_picks.is_some() {
            f.recalled.as_ref().and_then(|r| r.angle.clone())
        } else {
            None
        },
    };
    let form = ConstrainForm { recalled: Some(kept.clone()), ..start_form(&app.session.doc) };
    crate::dialogs::keep_applied(app, Kind::Assembly(Asm::Constrain(Box::new(form))), Default::default());
    Some(kept)
}

/// Before a rule is chosen for new picks, take the recalled one if it fits them; otherwise the
/// Type row starts on the likeliest rule, as it does with nothing recalled. A rule the Type row
/// only fell back to gives way when new picks fit the recalled one; a rule chosen in the Type row
/// stays.
fn offer_recalled(app: &SolveApp, f: &mut ConstrainForm, fit: &[Constraint]) {
    if (f.rule.is_some() && !f.fallback) || !app.preferences.remember_dialog_values {
        return;
    }
    let Some(r) = &f.recalled else { return };
    // The first pair may only fit Distance. Keep the accepted angle in the form
    // before that choice prevents another recall when a point is replaced by a face.
    if (app.preferences.constrain_quick_mates || (r.rule == Constraint::Angle && fit.contains(&r.rule)))
        && let Some(angle) = &r.angle
    {
        f.angle.clone_from(angle);
    }
    if !fit.contains(&r.rule) {
        return;
    }
    f.rule = Some(r.rule);
    f.fallback = false;
    if let Some(offset) = &r.offset {
        f.offset = offset.shown(&app.session.doc);
    }
}

pub fn start(app: &SolveApp) -> Option<(Asm, Vec<SelInput>)> {
    let f = start_form(&app.session.doc);
    Some((Asm::Constrain(Box::new(f)), vec![SelInput::new("Reference 1", SNAPS, false), SelInput::new("Reference 2", SNAPS, false)]))
}

/// The shape of a pick, as the engine sees the joint origin it becomes: a face centre or a datum
/// plane is a plane, a round edge or face its axis, a datum axis an axis (it is drawn as an edge's
/// middle, and its origin names the `axis`), any other edge (its middle, or a body's corner
/// between two edges) an edge, and a sketch or construction point a point.
pub(crate) fn shape(s: &SnapPt) -> RefShape {
    match s.kind {
        SnapKind::FaceCenter => RefShape::Plane,
        SnapKind::CircleCenter => RefShape::Round,
        SnapKind::EdgeMid | SnapKind::Vertex if s.param.get("axis").is_some() => RefShape::Axis,
        SnapKind::EdgeMid | SnapKind::Vertex if s.param.get("edge").is_some() => RefShape::Edge,
        SnapKind::EdgeMid | SnapKind::Vertex => RefShape::Point,
    }
}

/// Whether a pick is a planar face: the snap at the face's own centre. A datum plane is the same
/// shape with a `plane`, and has no face centre to meet.
fn planar_face(s: &SnapPt) -> bool {
    s.kind == SnapKind::FaceCenter && s.param.get("face").is_some()
}

/// A rule's name in the user's language.
pub(crate) fn label(c: Constraint) -> &'static str {
    solidcraft_ui_text::tr(match c {
        Constraint::Mate => msg!("constrain.rule_mate"),
        Constraint::Flush => msg!("constrain.rule_flush"),
        Constraint::Distance => msg!("constrain.rule_distance"),
        Constraint::Concentric => msg!("constrain.rule_concentric"),
        Constraint::Insert => msg!("constrain.rule_insert"),
        Constraint::Parallel => msg!("constrain.rule_parallel"),
        Constraint::Perpendicular => msg!("constrain.rule_perpendicular"),
        Constraint::Angle => msg!("constrain.rule_angle"),
        Constraint::Tangent => msg!("constrain.rule_tangent"),
        Constraint::PointOnAxis => msg!("constrain.rule_point_on_axis"),
        Constraint::Center => msg!("constrain.rule_center"),
    })
}

/// A rule's icon, where a constraint is listed (the browser's Joints folders).
pub(crate) fn rule_icon(c: Constraint) -> &'static str {
    match c {
        Constraint::Mate => "constraint_mate",
        Constraint::Flush => "constraint_flush",
        Constraint::Distance => "constraint_distance",
        Constraint::Concentric => "constraint_concentric",
        Constraint::Insert => "constraint_insert",
        Constraint::Parallel => "constraint_parallel",
        Constraint::Perpendicular => "constraint_perpendicular",
        Constraint::Angle => "constraint_angle",
        Constraint::Tangent => "constraint_tangent",
        Constraint::PointOnAxis => "constraint_point_on_axis",
        Constraint::Center => "plane_midplane",
    }
}

/// Constrain, open on constraint `id` to change it (a double-click on its row, its menu's Edit):
/// its references picked, its rule, gap and angle loaded, as the dialog's own list loads it.
/// `None` for a joint made as a joint.
pub fn edit_constraint(app: &SolveApp, id: u64) -> Option<Dialog> {
    app.session.doc.assembly.joints.iter().find(|j| j.id == id)?.constraint?;
    let (Asm::Constrain(mut f), mut inputs) = start(app)? else { return None };
    let mut active = 0;
    load(app, &mut f, &mut inputs, &mut active, id);
    let mut d = Dialog::new(Kind::Assembly(Asm::Constrain(f)), inputs);
    d.active = active;
    Some(d)
}

/// The two picks and their snaps.
fn picks(app: &SolveApp, inputs: &[SelInput]) -> Option<[(Sel, SnapPt); 2]> {
    let pick = |i: usize| -> Option<(Sel, SnapPt)> {
        let input = inputs.get(i)?;
        let sel = input.items.first()?.clone();
        let from_centre = input.from_face.iter().any(|(x, kind, _)| x == &sel && *kind == solidcraft_engine::snap::SnapKind::Centre);
        let snap = if from_centre { snap_in(app, input, &sel)? } else { picked_snap(app, &sel)? };
        Some((sel, snap))
    };
    Some([pick(0)?, pick(1)?])
}

/// The two references as the rules see them: their shapes, the parts they are on, and the origins a
/// new rule is made with (`None` for a loaded constraint, which keeps its own).
struct Refs {
    shapes: [RefShape; 2],
    /// Whether each reference is a pick of a planar face: only a mate between two of them has
    /// faces to centre.
    faces: [bool; 2],
    parts: [u64; 2],
    params: Option<[Value; 2]>,
}

impl Refs {
    /// Loaded rules keep their own origins and the usual Type menu.
    fn quick_picks(&self, app: &SolveApp) -> Option<&[Value; 2]> {
        // Two copies of one assembly share their children's occurrence IDs.
        self.params
            .as_ref()
            .filter(|p| app.preferences.constrain_quick_mates && (self.parts[0] != self.parts[1] || p[0].get("path") != p[1].get("path")))
    }
}

/// The references: the picks, or while a loaded constraint's picks are unchanged, its own saved
/// origins (as the Joint dialog edits a joint: a point side shows its part, which no snap can be
/// read back from, and keeps its origin).
fn refs(app: &SolveApp, f: &ConstrainForm, inputs: &[SelInput]) -> Option<Refs> {
    if let Some(id) = editing(f, inputs) {
        let j = app.session.doc.assembly.joints.iter().find(|j| j.id == id)?;
        let st = app.session.model.state();
        return Some(Refs {
            shapes: [RefShape::of_in(&st, &j.a.snap), RefShape::of_in(&st, &j.b.snap)],
            faces: [matches!(j.a.snap, joints::Snap::FaceCenter { .. }), matches!(j.b.snap, joints::Snap::FaceCenter { .. })],
            parts: [j.a.part(), j.b.part()],
            params: None,
        });
    }
    let [(_, a), (_, b)] = picks(app, inputs)?;
    Some(Refs {
        shapes: [shape(&a), shape(&b)],
        faces: [planar_face(&a), planar_face(&b)],
        parts: [part_of(&a), part_of(&b)],
        params: Some([a.param, b.param]),
    })
}

/// The part a snap is on: the placement it names (a datum plane's or axis's as well as a face's;
/// a part inside a copy of a sub-assembly is that copy's), 0 for the root design.
fn part_of(s: &SnapPt) -> u64 {
    s.param.get("occurrence").and_then(Value::as_u64).unwrap_or(0)
}

/// The two parts of `r` with rule `rule`: (the one held, the one that moves). The engine moves b,
/// which is the second reference unless the rule wants the plane or axis first (`Fit::swap`).
fn held_and_moving(r: &Refs, rule: Option<Constraint>) -> (u64, u64) {
    let swap = rule.and_then(|c| c.fit(r.shapes[0], r.shapes[1])).is_some_and(|fit| fit.swap);
    if swap { (r.parts[1], r.parts[0]) } else { (r.parts[0], r.parts[1]) }
}

/// The rules already between two parts, either way round: (id, name, rule, suppressed). A side's part
/// is the one its geometry is on (`JointOrigin::part`), as a pick names it.
fn between(doc: &Document, (a, b): (u64, u64)) -> Vec<(u64, String, Constraint, bool)> {
    doc.assembly
        .joints
        .iter()
        .filter(|j| (j.a.part(), j.b.part()) == (a, b) || (j.a.part(), j.b.part()) == (b, a))
        .filter_map(|j| Some((j.id, j.name.clone(), j.constraint?, j.suppressed)))
        .collect()
}

/// How free occurrence `occ` is by a solve's `dof` and `conflicts` (a joint command's reply), in the
/// sketch palette's words; true when it is a warning.
fn freedom(doc: &Document, reply: &Value, occ: u64) -> (String, bool) {
    let part = doc.occurrences.iter().find(|o| o.id == occ).map(|o| o.name.clone()).unwrap_or_default();
    let mine = |id: u64| doc.assembly.joints.iter().any(|j| j.id == id && (j.a.occurrence == occ || j.b.occurrence == occ));
    let conflict = reply["conflicts"].as_array().into_iter().flatten().find(|c| c["joint"].as_u64().is_some_and(mine));
    if let Some(c) = conflict {
        let other = c["name"].as_str().unwrap_or_default();
        return (tr!("constrain.conflicts", part = &part, other = other), true);
    }
    let dof = reply["dof"].as_array().into_iter().flatten().find(|d| d["occurrence"].as_u64() == Some(occ)).and_then(|d| d["dof"].as_u64());
    let text = match dof.unwrap_or(6) {
        0 => tr!("constrain.fixed", part = &part),
        1 => tr!("constrain.dof_one", part = &part),
        n => tr!("constrain.dof", part = &part, count = &n.to_string()),
    };
    (text, false)
}

/// The saved design's line for `occ`, solved once per design (not every frame).
fn saved_freedom(app: &SolveApp, f: &mut ConstrainForm, occ: u64) -> (String, bool) {
    let s = &app.session;
    if let Some((doc, at, text, warn)) = &f.saved
        && *at == occ
        && doc.upgrade().is_some_and(|d| std::sync::Arc::ptr_eq(&d, &s.doc))
    {
        return (text.clone(), *warn);
    }
    let sol = joints::solve_holding_with_analysis(&s.doc, &s.model.state(), &joints::Held::new(), joints::Analysis::DegreesOfFreedom);
    let conflicts: Vec<Value> = sol.conflicts.iter().map(|(id, name, _)| json!({"joint": id, "name": name})).collect();
    let dof: Vec<Value> = sol.dof.iter().map(|(o, d)| json!({"occurrence": o, "dof": d})).collect();
    let (text, warn) = freedom(&s.doc, &json!({"dof": dof, "conflicts": conflicts}), occ);
    f.saved = Some((std::sync::Arc::downgrade(&s.doc), occ, text.clone(), warn));
    (text, warn)
}

const WALL_LABELS: [&str; 2] = ["constrain.center_wall_1", "constrain.center_wall_2"];
const PART_FACE_1: &str = "constrain.center_part_face_1";
const PART_FACE_2: &str = "constrain.center_part_face_2";
const PART: &str = "constrain.center_part";

/// Center uses two planar wall inputs and either one joint snap or two planar part inputs.
fn sync_inputs(app: &SolveApp, f: &ConstrainForm, inputs: &mut Vec<SelInput>, active: &mut usize) {
    let planar = |sel: &Sel| match sel {
        Sel::Face { body, index, .. } => crate::dialogs::planar_face(&app.session, body, *index).is_some(),
        _ => false,
    };
    let refs = if f.center { WALL_LABELS } else { ["Reference 1", "Reference 2"] };
    for (input, label) in inputs.iter_mut().zip(refs) {
        input.label = label;
        input.accept = if f.center { PLANAR_FACES } else { SNAPS };
        if f.center {
            input.items.retain(planar);
            input.from_face.clear();
        }
    }
    // Adding an input normally focuses it. Here the first unfilled pick is the next step.
    let old_active = *active;
    // The single part pick can survive a switch to two faces if it was itself a planar face.
    if let Some(input) = inputs.get_mut(2) {
        input.label = PART;
    }
    crate::dialogs::set_object_accepting(inputs, active, PART, SNAPS, f.center);
    crate::dialogs::set_object_accepting(inputs, active, PART_FACE_2, PLANAR_FACES, f.center && f.center_pair);
    if let Some(input) = inputs.get_mut(2) {
        input.label = if f.center_pair { PART_FACE_1 } else { PART };
        input.accept = if f.center_pair { PLANAR_FACES } else { SNAPS };
        if f.center_pair {
            input.items.retain(planar);
            input.from_face.clear();
        }
    }
    let next = inputs.iter().position(|i| i.items.is_empty()).unwrap_or(old_active);
    *active = next.min(inputs.len().saturating_sub(1));
}

fn switch_inputs(app: &SolveApp, form: &mut ConstrainForm, inputs: &mut Vec<SelInput>, active: &mut usize, before: (bool, bool)) {
    let slot = |(center, pair)| if center { 1 + usize::from(pair) } else { 0 };
    let next = slot((form.center, form.center_pair));
    let before = slot(before);
    if before == next {
        return;
    }
    let previous = form.mode_inputs[next].take();
    if let Some(previous) = previous {
        form.mode_inputs[before] = Some(std::mem::replace(inputs, previous));
    } else {
        form.mode_inputs[before] = Some(inputs.clone());
    }
    sync_inputs(app, form, inputs, active);
}

/// Constraint `j`'s gap or distance as the Offset row shows it: an expression that names a parameter
/// as it was typed, a number in the design's unit. A tangent's number is kept as text in mm, as its
/// joint's own offset adds the radius.
fn offset_text(doc: &Document, j: &joints::Joint) -> String {
    let mm = match &j.exprs.offset {
        None => j.offset,
        Some(text) => match doc.eval(text, expr::Kind::Length) {
            Ok(mm) if expr::references(text).is_empty() => mm,
            _ => return text.clone(),
        },
    };
    length_input::model(doc, mm)
}

/// Load the stored origins as picks for highlighting; keep the saved references when unchanged.
fn load(app: &SolveApp, f: &mut ConstrainForm, inputs: &mut Vec<SelInput>, active: &mut usize, id: u64) {
    let Some(j) = app.session.doc.assembly.joints.iter().find(|j| j.id == id) else { return };
    f.quick_picks = None;
    f.rule = j.constraint;
    f.fallback = false;
    f.mode_inputs = Default::default();
    f.center = j.constraint == Some(Constraint::Center);
    f.center_pair = false;
    let sides = if f.center {
        let (first, second) = if matches!(j.a.snap, joints::Snap::BetweenFaces { .. }) { (&j.a, &j.b) } else { (&j.b, &j.a) };
        let mut sides = between_face_picks(app, first).into_iter().flatten().collect::<Vec<_>>();
        if let Some(pair) = between_face_picks(app, second) {
            f.center_pair = true;
            sides.extend(pair);
        } else {
            sides.push(side_pick(app, second));
        }
        sides
    } else {
        vec![side_pick(app, &j.a), side_pick(app, &j.b)]
    };
    sync_inputs(app, f, inputs, active);
    for (input, side) in inputs.iter_mut().zip(&sides) {
        input.items = side.iter().cloned().collect();
        input.from_face.clear();
    }
    *active = 0;
    f.offset = offset_text(&app.session.doc, j);
    f.loaded_offset = Some(f.offset.clone());
    f.angle = j.exprs.angle.clone().unwrap_or_else(|| format!("{} deg", crate::dialogs_coupling::trim(j.angle.to_degrees())));
    f.flip = false;
    f.center_faces = j.center_faces;
    f.error = None;
    f.editing = Some((id, sides));
}

/// Changing the mode or picks starts a new rule, as it does for ordinary constraints.
fn editing(f: &ConstrainForm, inputs: &[SelInput]) -> Option<u64> {
    let (id, sides) = f.editing.as_ref()?;
    inputs.iter().map(|i| i.items.first()).eq(sides.iter().map(Option::as_ref)).then_some(*id)
}

/// The rule the dialog is making: Center while Center is on, whatever Type was left at.
fn rule_shown(f: &ConstrainForm) -> Option<Constraint> {
    if f.center { Some(Constraint::Center) } else { f.rule }
}

/// A new rule between two parts that are both held moves neither, as the Joint dialog says it
/// (#12867): said under the picks, where it shows without scrolling, with a button to unground one,
/// so the preview shows the rule placing it.
fn grounded_note(app: &mut SolveApp, host: &mut impl ToolBody, f: &mut ConstrainForm, inputs: &[SelInput]) {
    let Some(rule) = rule_shown(f).filter(|_| editing(f, inputs).is_none()) else { return };
    let parts = command_and_parts(app, f, inputs).1;
    let Some(held) = parts.and_then(|pair| neither_moves(&app.session.doc, label(rule), pair)) else { return };
    let mut unground = false;
    let button = tr!("joint.unground_part", occurrence = &held.name);
    host.show([
        Field::warning("both_grounded", &held.why),
        Field::action("unground", &button, true, &mut unground).target("dialog:constrain_unground"),
    ]);
    if unground {
        f.error = app.run("occurrence.ground", json!({"occurrence": held.occurrence, "grounded": false})).err();
    }
}

/// A rule in the list of those between the two parts, and which of its buttons was clicked.
struct ListedRule {
    id: u64,
    /// The ids of its two lines in the dialog.
    lines: [String; 2],
    text: String,
    suppressed: bool,
    targets: [String; 3],
    clicked: [bool; 3],
}

impl ListedRule {
    fn new((id, name, rule, suppressed): (u64, String, Constraint, bool)) -> Self {
        let targets = ["edit", "suppress", "delete"].map(|action| format!("dialog:{action}:{name}"));
        let lines = ["label", "actions"].map(|line| format!("constraint_{id}_{line}"));
        Self { id, lines, text: format!("{name} ({})", label(rule)), suppressed, targets, clicked: [false; 3] }
    }

    /// Its name, then Edit, Suppress and Delete.
    fn fields(&mut self) -> [Field<'_>; 2] {
        let [edit, toggle, delete] = &mut self.clicked;
        let suppress = if self.suppressed { "Unsuppress" } else { "Suppress" };
        let buttons = vec![
            (self.targets[0].as_str(), solidcraft_ui_text::tr_label("Edit"), true, edit),
            (self.targets[1].as_str(), solidcraft_ui_text::tr_label(suppress), true, toggle),
            (self.targets[2].as_str(), solidcraft_ui_text::tr_label("Delete"), true, delete),
        ];
        [Field::hint(&self.lines[0], &self.text), Field::control(&self.lines[1], Control::Actions { buttons })]
    }
}

/// The dialog's rows; true when Enter was pressed in a value.
pub fn rows(app: &mut SolveApp, host: &mut impl ToolBody, f: &mut ConstrainForm, inputs: &mut Vec<SelInput>, active: &mut usize) -> bool {
    let mut enter = false;
    let was = (f.center, f.center_pair);
    let now = (!f.center).then(|| refs(app, f, inputs)).flatten();
    let fit = now.as_ref().map(|r| Constraint::fitting(r.shapes[0], r.shapes[1])).unwrap_or_default();
    // Keep the switch close to the references: the optional fields may extend below a short window.
    let enabled = app.preferences.constrain_quick_mates;
    if !f.center && editing(f, inputs).is_none() {
        host.show([
            Field::toggle("quick_mates", tr!("constrain.quick_mates"), &mut app.preferences.constrain_quick_mates).target("dialog:quick_mates")
        ]);
    }
    let quick = now.as_ref().and_then(|r| r.quick_picks(app));
    if quick != f.quick_picks.as_ref() || !f.rule.is_some_and(|c| fit.contains(&c)) {
        f.quick_picks = None;
    }
    if quick.is_none() || f.quick_picks.is_some() {
        grounded_note(app, host, f, inputs);
    }
    if !fit.is_empty() {
        offer_recalled(app, f, &fit);
        let kept = f.rule.and_then(|r| fit.iter().position(|c| *c == r));
        let mut pos = kept.unwrap_or(0);
        let mut chosen = None;
        if quick.is_some() {
            let selected = f.rule.filter(|_| f.quick_picks.is_some());
            let states: Vec<_> = fit.iter().map(|&c| selected == Some(c)).collect();
            let options = fit.iter().map(|&c| (label(c), rule_icon(c), label(c).into())).collect();
            let caption = selected.map(label).unwrap_or_default();
            host.show([Field::control(
                "constrain_type",
                Control::MixedIcons { label: tr!("constrain.type"), options, states: &states, caption, chosen: &mut chosen },
            )]);
        } else {
            let options = fit.iter().map(|&c| (label(c), rule_icon(c))).collect();
            host.show([Field::accessory("constrain_type", Accessory::IconChoice { label: tr!("constrain.type"), options, selected: &mut pos })]);
        }
        // A rule chosen in the Type row stays; one the row fell back to may give way to the
        // recalled rule when the picks change.
        if let (Some(picks), Some(i)) = (quick, chosen.filter(|&i| i < fit.len())) {
            pos = i;
            f.quick_picks = Some(picks.clone());
            f.fallback = false;
            f.error = None;
            host.request_repaint();
        } else if pos != kept.unwrap_or(0) {
            f.fallback = false;
        } else if kept.is_none() {
            f.fallback = true;
        }
        f.rule = fit.get(pos).copied();
        match f.rule.filter(|_| quick.is_none() || f.quick_picks.is_some()) {
            Some(Constraint::Angle) => enter |= host.show([Field::expr("f_angle", tr!("constrain.angle"), &mut f.angle, "")]),
            Some(Constraint::Mate | Constraint::Flush | Constraint::Distance | Constraint::Tangent) => {
                enter |= host.show([Field::expr("f_offset", tr!("constrain.offset"), &mut f.offset, "")])
            }
            _ => {}
        }
    }
    let flip = f.flip;
    if f.quick_picks.is_some() {
        host.show([Field::toggle("flip", tr!("constrain.flip"), &mut f.flip).target("dialog:quick_flip")]);
    }
    let center = f.center;
    let mut options = vec![Field::toggle("center", "constrain.center", &mut f.center).target("dialog:center_mode").reveals(&[PART, PART_FACE_1])];
    if center {
        options.push(Field::toggle("center_pair", "constrain.center_pair", &mut f.center_pair).target("dialog:center_pair").reveals(&[PART_FACE_2]));
    } else if !fit.is_empty() && (quick.is_none() || f.quick_picks.is_some()) {
        if quick.is_none() {
            options.push(Field::toggle("flip", "constrain.flip", &mut f.flip));
        }
        // The Mate's own option; only a mate between two planar faces has faces to centre.
        if f.rule == Some(Constraint::Mate) && now.as_ref().is_some_and(|r| r.faces == [true, true]) {
            options.push(Field::toggle("center_faces", tr!("constrain.center_faces"), &mut f.center_faces).target("dialog:center_faces"));
        }
    }
    host.show([Field::section("constrain_options", "Options", true, options)]);
    if enabled != app.preferences.constrain_quick_mates || (f.quick_picks.is_some() && flip != f.flip) {
        host.request_repaint();
    }
    if !app.preferences.constrain_quick_mates || f.center {
        f.quick_picks = None;
    }
    if was != (f.center, f.center_pair) {
        switch_inputs(app, f, inputs, active, was);
        f.editing = None;
        f.error = None;
    }
    let (cmds, parts) = command_and_parts(app, f, inputs);
    match cmds {
        // The normal live preview moves the part. Only OK commits the final orientation.
        Ok(_) if f.quick_picks.is_some() => {}
        Ok(cmds) => {
            let apply_label = if editing(f, inputs).is_some() { tr!("constrain.change") } else { tr!("constrain.apply") };
            let mut apply = false;
            host.show([Field::action("apply", apply_label, true, &mut apply).target("dialog:Apply")]);
            if apply {
                let (id, params) = cmds;
                f.error = app.run(&id, params).err();
                if f.error.is_none() {
                    // The next rule in this window starts from the one just applied, as a new
                    // window would; a change to a listed rule keeps what was recalled before.
                    let recalled = remember(app, f, inputs).or_else(|| f.recalled.take());
                    for input in inputs.iter_mut() {
                        input.items.clear();
                        input.from_face.clear();
                    }
                    *active = 0;
                    *f = ConstrainForm {
                        pair: parts.or(f.pair),
                        center: f.center,
                        center_pair: f.center_pair,
                        recalled,
                        ..start_form(&app.session.doc)
                    };
                    sync_inputs(app, f, inputs, active);
                }
            }
        }
        Err(message) => {
            let waiting = ["constrain.pick_hint", "constrain.pick_rule", "constrain.center_hint", "constrain.center_part_hint"]
                .into_iter()
                .any(|id| message == solidcraft_ui_text::tr_by_id(id));
            host.show([if waiting { Field::hint("waiting", &message) } else { Field::error_status("problem", &message) }]);
        }
    }
    // How free the moving part is, then the rules already between the two parts.
    if let Some((a, b)) = parts.or(f.pair) {
        // A root datum is held even when picked on the second side.
        let moving = if b == 0 { a } else { b };
        let (text, warn) = match app.preview.placed.as_ref().filter(|_| parts.is_some()) {
            Some(reply) => freedom(&app.session.doc, reply, moving),
            None => saved_freedom(app, f, moving),
        };
        host.show([if warn { Field::error_status("freedom", &text) } else { Field::hint("freedom", &text) }.target("dialog:constrain_status")]);
        let rules = between(&app.session.doc, (a, b));
        let mut listed: Vec<ListedRule> = rules.into_iter().map(ListedRule::new).collect();
        if !listed.is_empty() {
            let count = listed.len();
            // The name on its own line, its buttons under it: a long name keeps them in the panel.
            let children = listed.iter_mut().flat_map(ListedRule::fields).collect();
            host.show([Field::accessory(
                "constrain_between",
                Accessory::CountedSection { label: tr!("constrain.between"), expanded: true, count, children },
            )]);
        }
        let mut load_id = None;
        for ListedRule { id, suppressed, clicked: [edit, toggle, delete], .. } in listed {
            if edit {
                load_id = Some(id);
            }
            if toggle {
                f.error = app.run("assembly.constraint.edit", json!({"constraint":id,"suppressed":!suppressed})).err();
            }
            if delete {
                f.error = app.run("joint.delete", json!({"joint":id})).err();
            }
        }
        if let Some(id) = load_id {
            load(app, f, inputs, active, id);
        }
    }
    if let Some(e) = &f.error {
        host.show([Field::error_status("constraint_error", e)]);
    }
    enter
}

/// The command OK (and Apply) runs: a new rule, or a change to the one loaded from the list.
pub fn commands(app: &SolveApp, f: &ConstrainForm, inputs: &[SelInput]) -> Result<Vec<(String, Value)>, String> {
    command_and_parts(app, f, inputs).0.map(|(id, params)| vec![(id, params)])
}

type RuleCommand = (String, Value);

fn command_and_parts(app: &SolveApp, f: &ConstrainForm, inputs: &[SelInput]) -> (Result<RuleCommand, String>, Option<(u64, u64)>) {
    if f.center {
        return match center_command(app, f, inputs) {
            Ok((cmd, parts)) => (Ok(cmd), Some(parts)),
            Err(e) => (Err(e), None),
        };
    }
    let now = refs(app, f, inputs);
    let parts = now.as_ref().map(|r| held_and_moving(r, f.rule));
    (ordinary_command(app, f, inputs, now), parts)
}

/// The gap or distance the command gets: the Offset typed, where a bare number is in the design's
/// unit, or for a loaded constraint whose Offset is as it was shown, the value it has.
fn offset_value(app: &SolveApp, f: &ConstrainForm, inputs: &[SelInput]) -> Value {
    let doc = &app.session.doc;
    let unchanged = editing(f, inputs).filter(|_| f.loaded_offset.as_ref() == Some(&f.offset));
    match unchanged.and_then(|id| doc.assembly.joints.iter().find(|j| j.id == id)) {
        Some(j) => j.exprs.offset.as_ref().map_or_else(|| json!(j.offset), |text| json!(text)),
        None => json!(length_input::expression(doc, &f.offset, expr::Kind::Length)),
    }
}

fn ordinary_command(app: &SolveApp, f: &ConstrainForm, inputs: &[SelInput], refs: Option<Refs>) -> Result<RuleCommand, String> {
    let r = refs.ok_or_else(|| tr!("constrain.pick_hint").to_string())?;
    // The rule chosen, or the likeliest the picks fit (as the Type row shows before it is drawn).
    let fit = Constraint::fitting(r.shapes[0], r.shapes[1]);
    let rule = f.rule.filter(|c| fit.contains(c)).or(fit.first().copied());
    let rule = rule.ok_or_else(|| tr!("constrain.none_fit").to_string())?;
    // Preview and OK both ask here, including before the first frame with the new picks.
    if r.quick_picks(app).is_some_and(|picks| f.quick_picks.as_ref() != Some(picks) || f.rule != Some(rule)) {
        return Err(tr!("constrain.pick_rule").to_string());
    }
    let mut p = match (editing(f, inputs), r.params) {
        // A changed rule names its type; an unchanged one doesn't, as a new type sets the facing
        // again from the rule (a flipped mate whose gap is edited stays flipped).
        (Some(id), _) => {
            let was = app.session.doc.assembly.joints.iter().find(|j| j.id == id).and_then(|j| j.constraint);
            if was == Some(rule) { json!({"constraint": id}) } else { json!({"constraint": id, "type": rule.name()}) }
        }
        (None, Some([a, b])) => json!({"type": rule.name(), "a": a, "b": b}),
        (None, None) => return Err(tr!("constrain.pick_hint").to_string()),
    };
    if f.flip {
        p["flip"] = json!(true);
    }
    match rule {
        Constraint::Angle => p["angle"] = json!(f.angle.trim()),
        Constraint::Mate | Constraint::Flush | Constraint::Distance | Constraint::Tangent => p["offset"] = offset_value(app, f, inputs),
        _ => {}
    }
    if rule == Constraint::Mate && r.faces == [true, true] {
        p["center_faces"] = json!(f.center_faces);
    }
    let id = if editing(f, inputs).is_some() { "assembly.constraint.edit" } else { "assembly.constraint.create" };
    Ok((id.into(), p))
}

/// The Center mode builds two joint origins. The wall pair and optional part pair share
/// the same format and validation; a plane or axis on its own uses the ordinary snap.
fn center_command(app: &SolveApp, f: &ConstrainForm, inputs: &[SelInput]) -> Result<(RuleCommand, (u64, u64)), String> {
    let text = |id: &str| solidcraft_ui_text::tr_by_id(id).to_string();
    if let Some(id) = editing(f, inputs)
        && let Some(j) = app.session.doc.assembly.joints.iter().find(|j| j.id == id)
    {
        return Ok((("assembly.constraint.edit".into(), json!({"constraint": id})), (j.a.part(), j.b.part())));
    }
    let pick = |i: usize| inputs.get(i).and_then(|input| input.items.first().map(|sel| (input, sel)));
    let pair = |i: usize, hint: &str| -> Result<Value, String> {
        let (_, a) = pick(i).ok_or_else(|| text(hint))?;
        let (_, b) = pick(i + 1).ok_or_else(|| text(hint))?;
        let face = |sel: &Sel| {
            let snap = picked_snap(app, sel).ok_or_else(|| text("constrain.center_walls"))?;
            snap.param.get("face").is_some().then_some(snap.param).ok_or_else(|| text("constrain.center_walls"))
        };
        let (a_param, b_param) = (face(a)?, face(b)?);
        if a_param.get("path") != b_param.get("path") || a_param.get("occurrence") != b_param.get("occurrence") {
            return Err(text("constrain.center_two_walls"));
        }
        if same_item(a, b) {
            return Err(text("constrain.center_distinct"));
        }
        let mut side = json!({"faces": [a_param["face"], b_param["face"]]});
        for key in ["occurrence", "path"] {
            if let Some(value) = a_param.get(key) {
                side[key] = value.clone();
            }
        }
        Ok(side)
    };
    let a = pair(0, "constrain.center_hint")?;
    let (command, kind, b) = if f.center_pair {
        ("assembly.constraint.create", "center", pair(2, "constrain.center_part_hint")?)
    } else {
        let (input, sel) = pick(2).ok_or_else(|| text("constrain.center_part_hint"))?;
        let part = snap_in(app, input, sel).ok_or_else(|| text("constrain.center_reference"))?;
        match shape(&part) {
            RefShape::Plane => ("assembly.constraint.create", "center", part.param),
            RefShape::Round | RefShape::Axis => ("joint.create", "line_on_plane", part.param),
            RefShape::Point | RefShape::Edge => return Err(text("constrain.center_reference")),
        }
    };
    let occurrence = |p: &Value| p.get("occurrence").and_then(Value::as_u64).unwrap_or(0);
    let parts = (occurrence(&a), occurrence(&b));
    Ok(((command.into(), json!({"type": kind, "a": a, "b": b})), parts))
}

#[cfg(test)]
#[path = "dialogs_constrain_tests.rs"]
mod tests;
