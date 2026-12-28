//! A manipulation describes the fields reached by one grip in the current
//! Move mode. Form IDs and expression spelling belong to the existing dialog.
use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::dialogs_move::{self, MoveConstraint};
use crate::gizmo::{Handle, Triad};
use cad_values::Vec3;
use solidcraft_engine::doc::expr::Kind as Quantity;
use solidcraft_ui_intent::form::registration::{Input, Route, Visit};
use solidcraft_ui_intent::manipulation::{Binding, Candidate, Datum, Frame, ManipulationSet, Motion, Operation, PairEdit, TurnDomain};
use solidcraft_ui_intent::{
    Action, ActionRef, Availability, CommitPolicy, GroupPurpose, Node, NodeId, NodeKind, Text, ValueData, ValueNode, ValueType,
};

pub(super) type Control = (ManipulationSet, NodeId, Candidate);

fn id(path: &str) -> Option<NodeId> {
    NodeId::new(path).ok()
}

struct Field<'a> {
    key: &'static str,
    label: &'static str,
    raw: &'a str,
    value: f64,
    binding: Binding,
}

impl<'a> Field<'a> {
    fn new(app: &SolveApp, key: &'static str, label: &'static str, raw: &'a str, angle: bool) -> Option<Self> {
        let field = id(&format!("tool/{key}"))?;
        let (unit, binding) = if angle { (Quantity::Angle, Binding::angle(field)) } else { (Quantity::Length, Binding::length(field)) };
        // A grip starts at zero while its expression is incomplete.
        // The dialog keeps the exact spelling for a click or cancellation.
        let value = crate::length_input::eval_or_zero(&app.session.doc, raw, unit).unwrap_or(0.);
        value.is_finite().then_some(Self { key, label, raw, value, binding })
    }
}

pub(super) struct Declaration<'a> {
    fields: Vec<Field<'a>>,
    operation: Operation,
    pub initial: Candidate,
}

impl Declaration<'_> {
    fn set(&self) -> ManipulationSet {
        ManipulationSet::new(self.fields.iter().map(|field| field.binding.clone()).collect(), vec![self.operation.clone()])
    }

    pub fn control(&self) -> Control {
        (self.set(), self.operation.id.clone(), self.initial.clone())
    }

    pub(super) fn pair(&self) -> Option<PairEdit> {
        let Candidate::Translate(current) = self.initial else { return None };
        let operation = self.operation.id.clone();
        Some(PairEdit { accept: operation.child("accept").ok()?, cancel: operation.child("cancel").ok()?, operation, current })
    }

    /// The exact fallback and resolver start use the same evaluated mm/rad.
    pub fn canvas(&self, revision: u64) -> Result<Node, String> {
        let node_id = |path| id(path).ok_or("invalid Move field ID");
        let mut visit = Visit::new(node_id("tool")?);
        let mut children = Vec::new();
        let mut inputs = Vec::new();
        for field in &self.fields {
            let field_id = field.binding.field.clone();
            visit = visit.resolved_expression(field_id.clone(), field.raw, true)?.evaluate(field.binding.clone(), |_| Ok(field.value))?;
            let (ty, value) = match self.initial {
                Candidate::Turn(_) => (ValueType::Angle, ValueData::Angle(field.value)),
                _ => (ValueType::Length, ValueData::Length(field.value)),
            };
            let node = ValueNode {
                label: Some(Text::User(solidcraft_ui_text::tr_label(field.label).to_owned())),
                ty,
                value,
                revision,
                availability: Availability::Enabled,
                commit: CommitPolicy::OnRelease,
                help: None,
            };
            inputs.push(Input { parameter: None, route: Route::Driver(field_id.clone()) });
            children.push(Node { id: field_id, kind: NodeKind::Value(node), hints: Default::default() });
        }
        if matches!(self.initial, Candidate::Translate(_)) {
            let pair = self.pair().ok_or("invalid pair operation")?;
            let [accept, cancel] = pair.actions(revision).map_err(|_| "invalid pair actions")?;
            for (id, target, label) in [(accept, pair.accept, "Apply"), (cancel, pair.cancel, "Cancel")] {
                children.push(Node {
                    id,
                    kind: NodeKind::Action(Action {
                        label: Text::User(solidcraft_ui_text::tr_label(label).to_owned()),
                        action: ActionRef::Command { id: target.as_str().to_owned(), params: None },
                        availability: Availability::Enabled,
                        icon: None,
                        checked: None,
                        pressed: false,
                        busy: false,
                        help: None,
                        shortcut: None,
                    }),
                    hints: Default::default(),
                });
            }
        }
        let fallback = Node {
            id: node_id("tool/move_fields")?,
            kind: NodeKind::Group { purpose: GroupPurpose::Section, label: None, children },
            hints: Default::default(),
        };
        let canvas = Node { id: node_id("tool/move_handles")?, kind: self.set().canvas(fallback)?, hints: Default::default() };
        visit.finish(self.operation.id.clone(), &inputs, Some(&canvas))?;
        Ok(canvas)
    }
}

fn turn<'a>(datum: Datum, axis: Vec3, field: Field<'a>) -> Option<Declaration<'a>> {
    let motion = Motion::Turn { angle: field.binding.field.clone(), axis: axis.into(), domain: TurnDomain::Accumulated };
    let operation = Operation { id: id(&format!("tool/turn_{}", field.key))?, datum, motion };
    Some(Declaration { initial: Candidate::Turn(field.value), fields: vec![field], operation })
}

pub(super) fn dial<'a>(app: &SolveApp, d: &'a Dialog, centre: Vec3, axis: Vec3) -> Option<Declaration<'a>> {
    let (angle, support) = match &d.kind {
        Kind::Move { mode: dialogs_move::ROTATE, angle, .. } if dialogs_move::can_edit_values(app, d) => (angle, "tool/rotation_axis"),
        Kind::RotateMember(c) => (&c.angle, "tool/member_line"),
        _ => return None,
    };
    let reference = id(support)?;
    let datum = Datum { reference: reference.clone(), frame: Frame::Support(reference), origin_mm: centre.into() };
    turn(datum, axis, Field::new(app, "angle", "Angle", angle, true)?)
}

pub(super) fn triad<'a>(app: &SolveApp, d: &'a Dialog, t: &Triad, handle: Handle, basis: [Vec3; 2]) -> Option<Declaration<'a>> {
    let Kind::Move { mode, x, y, z, rx, ry, rz, .. } = &d.kind else { return None };
    if !matches!(*mode, dialogs_move::FREE | dialogs_move::TRANSLATE) {
        return None;
    }
    let constraint = dialogs_move::constraint(app, d);
    let frame = match &constraint {
        MoveConstraint::Free => Frame::World,
        MoveConstraint::SingleJoint(j) => Frame::Joint(id(&format!("tool/joint_{}", j.joint_id))?),
        _ => return None,
    };
    let mut datum = Datum { reference: id("tool/pivot")?, frame, origin_mm: t.center.into() };
    let field = |i: usize, angle: bool| {
        let (key, label, raw) = if angle {
            if *mode != dialogs_move::FREE || !t.rotate || !*t.rings.get(i)? {
                return None;
            }
            [("x_angle", "X Angle", rx), ("y_angle", "Y Angle", ry), ("z_angle", "Z Angle", rz)][i]
        } else {
            if !t.translate || !*t.axes.get(i)? {
                return None;
            }
            [("x_distance", "X Distance", x), ("y_distance", "Y Distance", y), ("z_distance", "Z Distance", z)][i]
        };
        let mut field = Field::new(app, key, label, raw, angle)?;
        if let MoveConstraint::SingleJoint(j) = &constraint {
            let dof = if angle { j.free_rotate[i]? } else { j.free_translate[i]? };
            if let Some((lo, hi)) = j.limits.get(dof).copied().flatten() {
                let base = *j.base_values.get(dof)?;
                let delta = |n: f64| if j.as_b { n - base } else { base - n };
                let (a, b) = (delta(lo), delta(hi));
                if !a.is_finite() || !b.is_finite() {
                    return None;
                }
                let (min, max) = (a.min(b), a.max(b));
                field.binding.min = Some(min);
                field.binding.max = Some(max);
                field.value = field.value.clamp(min, max);
            }
        }
        Some(field)
    };
    let (fields, motion, initial, key) = match handle {
        Handle::Axis(i) => {
            let f = field(i, false)?;
            let motion = Motion::Span { length: f.binding.field.clone(), direction: basis[0].into() };
            let initial = Candidate::Span(f.value);
            let key = format!("tool/slide_{}", f.key);
            (vec![f], motion, initial, key)
        }
        Handle::Ring(i) => return turn(datum, basis[0], field(i, true)?),
        Handle::Plane(_) | Handle::Ball => {
            let (u, v) = match handle {
                Handle::Plane(i @ 0..=2) => {
                    let (u, v) = Triad::plane_axes(i);
                    (field(u, false)?, field(v, false)?)
                }
                Handle::Ball if matches!(constraint, MoveConstraint::SingleJoint(_)) && t.ball_plane().is_some() => {
                    let (u, v) = Triad::plane_axes(t.ball_plane()?);
                    if basis != [t.frame[u], t.frame[v]] {
                        return None;
                    }
                    (field(u, false)?, field(v, false)?)
                }
                Handle::Ball if t.translate && t.axes.into_iter().all(|on| on) => {
                    // UV is measured from the grabbed point, never from a
                    // projected model coordinate. Validate all three targets.
                    for i in 0..3 {
                        field(i, false)?;
                    }
                    datum.frame = Frame::View;
                    (Field::new(app, "view_u", "Horizontal", "0 mm", false)?, Field::new(app, "view_v", "Vertical", "0 mm", false)?)
                }
                _ => return None,
            };
            let motion = Motion::Translate { offsets: [u.binding.field.clone(), v.binding.field.clone()], directions: basis.map(Into::into) };
            let initial = Candidate::Translate([u.value, v.value]);
            let key = format!("tool/slide_{}_{}", u.key, v.key);
            (vec![u, v], motion, initial, key)
        }
    };
    let operation = Operation { id: id(&key)?, datum, motion };
    Some(Declaration { fields, operation, initial })
}
