//! Joint *rest* fields only. Picking references, naming the joint, finding
//! limits, driving its DOFs and committing commands remain separate actions.
use super::{Asm, Dialog, JOINT_OFFSETS, JointForm, Kind, SolveApp, ValueKind};
use cad_geom::{affine, vector};
use solidcraft_engine::{Sel, doc::expr};
use solidcraft_ui_intent::form::registration::{Input, Route, Visit};
use solidcraft_ui_intent::manipulation::{Binding, Datum, EditSession, Frame, ManipulationSet, Motion, Operation, TurnDomain};
use solidcraft_ui_intent::{
    Availability, CommitPolicy, GroupPurpose, HostInstance, InstanceEpoch, IntentQueue, IntentSink, Node, NodeId, NodeKind, Text, ValueData,
    ValueNode, ValueType,
};

#[derive(Default)]
pub(crate) struct State {
    queue: IntentQueue,
    revision: u64,
    transaction: Option<Box<Transaction>>,
}

struct Transaction {
    opened: u64,
    document: u64,
    editing: Option<u64>,
    kind: usize,
    picks: Vec<Vec<Sel>>,
    order: [usize; 2],
    reverse: [bool; 2],
    flip: bool,
    initial: [String; 4],
    last: [String; 4],
    edit: EditSession<Option<Dialog>>,
}

fn form(d: &Dialog) -> Option<&JointForm> {
    let Kind::Assembly(Asm::Joint(f)) = &d.kind else { return None };
    Some(f)
}

fn texts(f: &JointForm) -> [&str; 4] {
    [&f.offset[0], &f.offset[1], &f.offset[2], &f.angle]
}

impl Transaction {
    fn matches(&self, app: &SolveApp, d: &Dialog) -> bool {
        self.opened == d.opened
            && self.document == app.session.revision
            && form(d).is_some_and(|f| {
                f.editing == self.editing
                    && f.kind == self.kind
                    && f.primary_order == self.order
                    && f.reverse_alignment == self.reverse
                    && f.flip == self.flip
                    && texts(f) == self.last.each_ref().map(String::as_str)
            })
            && d.inputs.iter().map(|i| &i.items).eq(self.picks.iter())
    }
}

fn held(app: &SolveApp, occurrence: u64) -> bool {
    occurrence == 0 || app.session.doc.occurrences.iter().find(|o| o.id == occurrence).is_none_or(|o| o.grounded)
}

fn available(app: &SolveApp, d: &Dialog) -> Option<()> {
    let f = form(d)?;
    if f.as_built || f.keep_in_place || f.animate || f.joint_kind().is_relation() || app.applying.is_some() {
        return None;
    }
    if let Some(id) = f.editing {
        let j = app.session.doc.assembly.joints.iter().find(|j| j.id == id)?;
        if j.suppressed || !f.lateral_offsets(&app.session.doc) || (held(app, j.a.occurrence) && held(app, j.b.occurrence)) {
            return None;
        }
    } else if super::grounded_sides(app, f, &d.inputs).is_some() {
        return None;
    }
    Some(())
}

pub(crate) fn instance(app: &SolveApp) -> Option<InstanceEpoch> {
    let d = app.dialog.as_ref()?;
    available(app, d)?;
    if app.joint_session.transaction.as_ref().is_some_and(|t| !t.matches(app, d)) {
        return None;
    }
    Some(InstanceEpoch { module: "tool".into(), instance: d.opened })
}

const KEYS: [&str; 4] = ["tool/rest_x", "tool/rest_y", "tool/rest_z", "tool/rest_angle"];
const FIELDS: [&str; 4] =
    ["tool/joint_position/joint_offset_x", "tool/joint_position/joint_offset_y", "tool/joint_position/joint_offset_z", "tool/angle"];

fn linked(raw: &str) -> bool {
    !expr::references(raw).is_empty() || !expr::point_members(raw).is_empty()
}

fn authority(app: &SolveApp, d: &Dialog, f: &JointForm) -> Option<[bool; 4]> {
    let mut enabled = texts(f).map(|s| !linked(s));
    if super::alignment_params(&app.session, f, &d.inputs).ok()?.iter().any(Option::is_some) {
        enabled[0] = false;
        enabled[1] = false;
    }
    if let Some(id) = f.editing {
        let j = app.session.doc.assembly.joints.iter().find(|j| j.id == id)?;
        if f.offset_shown.is_none() {
            enabled[0] = false;
            enabled[1] = false;
        }
        // A mixed basis can show plain numbers for two stored expressions.
        // Rewriting either, or turning the basis, could sever their drivers.
        if [j.exprs.offset_x.as_deref(), j.exprs.offset_y.as_deref()].into_iter().flatten().any(linked) {
            enabled[3] = false;
            let a = app.session.doc.origin_world(&app.session.model.state(), &j.a).ok()?;
            if super::offset_swap(&super::offset_map(&a, 1.).ok()?).is_none() {
                enabled[0] = false;
                enabled[1] = false;
            }
        }
    }
    Some(enabled)
}

fn id(path: &str) -> Option<NodeId> {
    NodeId::new(path).ok()
}

type Offsets = (InstanceEpoch, Node, Vec<(NodeId, [f64; 3])>);

/// The command already converts displayed X/Y to the exact side-A frame.
/// Its cached, zero-lateral solve is independent of the two entered lengths.
/// Use the same projected axes for the grips. Neither a drive value nor a
/// drive limit participates in this rest-angle declaration.
pub(crate) fn offsets(app: &SolveApp) -> Option<Offsets> {
    let instance = instance(app)?;
    let d = app.dialog.as_ref()?;
    let f = form(d)?;
    let enabled = authority(app, d, f)?;
    let (cmd, p) = crate::dialogs::apply_commands(app, d).ok()?.into_iter().next()?;
    if !matches!(cmd.as_str(), "joint.create" | "joint.edit") {
        return None;
    }
    let solved = super::solved_support(&app.session, &cmd, &p, f.editing).ok()?;
    if solved.fixed == [true, true] {
        return None;
    }
    let [[xx, xy, xz, _], _, [nx, ny, nz, _], [ox, oy, oz, _]] = solved.a;
    let normal = [nx, ny, nz];
    let [u, v] = super::offset_axes(normal.into())?.map(<[f64; 3]>::from);
    let eval = |s: &str| crate::length_input::eval_or_zero(&app.session.doc, s, ValueKind::Length).ok().filter(|n| n.is_finite());
    let [x, y, z] = [eval(&f.offset[0])?, eval(&f.offset[1])?, eval(&f.offset[2])?];
    let a = [ox, oy, oz];
    let b = affine::translated_point(a, vector::scaled(normal, z));
    let lateral = if f.primary_order[0] == 0 { b } else { a };
    let (axis, centre, zero) = if solved.fixed[1] {
        let rotation = affine::rotation([0.; 3], normal, solved.angle).ok()?;
        (vector::scaled(normal, -1.), b, affine::apply_point(&rotation, [xx, xy, xz]))
    } else {
        let sign = if f.primary_order[0] == 0 { -1. } else { 1. };
        (normal, affine::parallelogram_point(a, u, v, sign * x, sign * y), [xx, xy, xz])
    };
    let reference = id("tool/joint_origin")?;
    let mut bindings = Vec::new();
    let mut operations = Vec::new();
    let mut turns = Vec::new();
    let mut children = Vec::new();
    let mut inputs = Vec::new();
    let mut visit = Visit::new(id("tool")?);
    for (i, (direction, origin, value)) in [(u, lateral, x), (v, lateral, y), (axis, centre, z), (axis, centre, solved.angle)].into_iter().enumerate()
    {
        if !enabled[i] {
            continue;
        }
        let field = id(FIELDS[i])?;
        let operation = id(KEYS[i])?;
        let datum = Datum { reference: reference.clone(), frame: Frame::Joint(reference.clone()), origin_mm: origin };
        let (binding, motion, ty, data, label) = if i == 3 {
            turns.push((operation.clone(), zero));
            (
                Binding::angle(field.clone()),
                Motion::Turn { angle: field.clone(), axis: direction, domain: TurnDomain::Accumulated },
                ValueType::Angle,
                ValueData::Angle(value),
                "Angle",
            )
        } else {
            (
                Binding::length(field.clone()),
                Motion::Span { length: field.clone(), direction },
                ValueType::Length,
                ValueData::Length(value),
                JOINT_OFFSETS[i].1,
            )
        };
        visit = visit.resolved_expression(field.clone(), texts(f)[i], true).ok()?.evaluate(binding.clone(), |_| Ok(value)).ok()?;
        operations.push(Operation { id: operation, datum, motion });
        bindings.push(binding);
        let value = ValueNode {
            label: Some(Text::User(solidcraft_ui_text::tr_label(label).to_owned())),
            ty,
            value: data,
            revision: app.joint_session.revision,
            availability: Availability::Enabled,
            commit: CommitPolicy::OnRelease,
            help: None,
        };
        inputs.push(Input { parameter: Some(["offset_x", "offset_y", "offset", "angle"][i]), route: Route::Driver(field.clone()) });
        children.push(Node { id: field, kind: NodeKind::Value(value), hints: Default::default() });
    }
    let fallback = Node {
        id: id("tool/rest_fields")?,
        kind: NodeKind::Group { purpose: GroupPurpose::Section, label: None, children },
        hints: Default::default(),
    };
    let kind = ManipulationSet::new(bindings, operations).canvas(fallback).ok()?;
    let canvas = Node { id: id("tool/rest_handles")?, kind, hints: Default::default() };
    visit.finish(id("joint_rest")?, &inputs, Some(&canvas)).ok()?;
    Some((instance, canvas, turns))
}

pub(crate) fn open(app: &mut SolveApp, canvas: &Node) -> Result<(), String> {
    if app.joint_session.transaction.as_ref().is_some_and(|t| t.edit.is_editing()) {
        return Err("joint already captured".into());
    }
    let (instance, current, _) = offsets(app).ok_or("joint support unavailable")?;
    if current != *canvas {
        return Err("stale joint offsets".into());
    }
    let d = app.dialog.as_ref().ok_or("missing joint dialog")?;
    let f = form(d).ok_or("missing joint form")?;
    let initial = texts(f).map(str::to_owned);
    let edit = EditSession::new(instance, canvas, None)?;
    let t = Transaction {
        opened: d.opened,
        document: app.session.revision,
        editing: f.editing,
        kind: f.kind,
        picks: d.inputs.iter().map(|i| i.items.clone()).collect(),
        order: f.primary_order,
        reverse: f.reverse_alignment,
        flip: f.flip,
        last: initial.clone(),
        initial,
        edit,
    };
    app.joint_session.transaction = Some(Box::new(t));
    app.joint_session.queue = IntentQueue::new();
    Ok(())
}

pub(crate) fn sink(app: &SolveApp) -> IntentSink {
    app.joint_session.queue.sink(HostInstance::default())
}

pub(crate) fn can_apply(app: &SolveApp, d: &Dialog) -> bool {
    app.joint_session.transaction.as_ref().is_none_or(|t| !t.matches(app, d) || t.edit.can_apply())
}

fn write(app: &SolveApp, d: &mut Dialog, field: &NodeId, value: &ValueData, initial: &[String; 4]) -> Result<(), String> {
    let i = FIELDS.iter().position(|key| *key == field.as_str()).ok_or("unknown joint offset")?;
    let Kind::Assembly(Asm::Joint(f)) = &mut d.kind else { return Err("missing joint draft".into()) };
    let (n, unit, text) = match (i, value) {
        (3, ValueData::Angle(a)) => (*a, ValueKind::Angle, format!("{} deg", a.to_degrees())),
        (0..=2, ValueData::Length(n)) => (*n, ValueKind::Length, crate::length_input::model(&app.session.doc, *n)),
        _ => return Err("incompatible joint offset".into()),
    };
    let old = crate::length_input::eval_or_zero(&app.session.doc, &initial[i], unit).ok();
    let target = if i == 3 { &mut f.angle } else { &mut f.offset[i] };
    *target = if old == Some(n) { initial[i].clone() } else { text };
    crate::dialogs::apply_commands(app, d)?;
    Ok(())
}

/// Only the dialog is borrowed by the reducer. Existing preview and OK
/// continue to own the scratch solve and the single document transaction.
pub(crate) fn flush(app: &mut SolveApp) -> Result<(), String> {
    if instance(app).is_none() {
        cancel(app);
        return Err("joint target changed".into());
    }
    let mut t = app.joint_session.transaction.take().ok_or("missing joint capture")?;
    let mut draft = app.dialog.take();
    let batch = app.joint_session.queue.drain();
    let initial = &t.initial;
    let result = t.edit.with_draft(&mut draft, |edit| {
        for post in batch {
            if edit
                .handle(post.host, post.intent, |draft, writes| {
                    let [(field, value)] = writes else { return Err("expected one joint driver".into()) };
                    write(app, draft.as_mut().ok_or("missing joint draft")?, field, value, initial)
                })
                .is_err()
            {
                let error = edit.error().unwrap_or("invalid joint update").to_owned();
                edit.disconnect(HostInstance::default());
                return Err(error);
            }
        }
        Ok(())
    });
    app.dialog = draft;
    app.joint_session.revision = t.edit.revision();
    if result.is_err()
        && let Some(d) = app.dialog.as_mut()
    {
        d.drag_undo.cancel_handle();
    }
    if t.edit.is_editing() {
        if let Some(f) = app.dialog.as_ref().and_then(form) {
            t.last = texts(f).map(str::to_owned);
        }
        app.joint_session.transaction = Some(t);
    } else {
        app.joint_session.queue = IntentQueue::new();
    }
    result
}

pub(crate) fn cancel(app: &mut SolveApp) {
    app.joint_session.queue = IntentQueue::new();
    let Some(mut t) = app.joint_session.transaction.take() else { return };
    let mut before = None;
    if !t.edit.with_draft(&mut before, |edit| edit.disconnect(HostInstance::default())) {
        return;
    }
    app.joint_session.revision = t.edit.revision();
    // A reference or Keep in Place may have changed during the grab. Only
    // restore values still owned by this attempt. Preserve the new picks.
    let Some(d) = app.dialog.as_mut().filter(|d| d.opened == t.opened) else { return };
    let Kind::Assembly(Asm::Joint(f)) = &mut d.kind else { return };
    if t.document != app.session.revision || f.editing != t.editing {
        return;
    }
    let Some(original) = before.as_ref().and_then(form) else { return };
    for (i, target) in f.offset.iter_mut().chain(std::iter::once(&mut f.angle)).enumerate() {
        if *target == t.last[i] && t.last[i] != t.initial[i] {
            *target = texts(original)[i].to_owned();
        }
    }
    d.drag_undo.cancel_handle();
}

pub(crate) fn focus(app: &mut SolveApp, operation: &NodeId) {
    let Some(i) = KEYS.iter().position(|key| *key == operation.as_str()) else { return };
    let Some(d) = app.dialog.as_mut() else { return };
    let Kind::Assembly(Asm::Joint(f)) = &mut d.kind else { return };
    f.rest_focus = Some(i);
    if i < 3 {
        f.show_position = true;
    }
}
