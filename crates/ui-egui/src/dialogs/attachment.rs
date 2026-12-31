//! Optional local frame shared by Create Sketch, Redefine Sketch Plane and construction planes.
//! A direction pick identifies the command's input: along a line or towards a point.
use super::tool_body::{PickLayout, ToolBody, picks_range, render};
use super::*;
use crate::tool_form::Field;
use solidcraft_engine::doc::construct::{AttachmentDirection, GeoRef, PlaneAttachment};
use solidcraft_engine::doc::{Document, Mat};
use solidcraft_ui_intent::form::Quantity;

/// What an attachment's Direction takes: a point to turn to, or a line or curve to run along.
const TOWARD: Accept =
    selection::VERTICES | selection::POINTS | selection::CONSTRUCTION_POINTS | selection::SNAP_POINTS | EDGES | AXES | selection::CURVES;
const LABELS: [&str; 2] = ["ui.origin", "ui.direction"];

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Reference {
    pub(crate) item: Sel,
    key: &'static str,
    value: Value,
}

impl Reference {
    pub(crate) fn pick(app: &SolveApp, index: usize, item: &Sel) -> Result<Self, String> {
        let key = if index == 0 {
            "origin"
        } else if selection::is_point(item) {
            "toward"
        } else {
            "along"
        };
        Ok(Self { item: item.clone(), key, value: construct_ref(app, item)? })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Form {
    // Keep saved references (including named topology, snaps and fixed points) intact
    // when the user changes only the support or one of the expressions.
    pub(crate) refs: [Option<Reference>; 2],
    axis: usize,
    offset: [String; 3],
    rotation: [String; 3],
}

impl Form {
    pub(crate) fn from_saved(s: &Session, saved: &PlaneAttachment, frame: &Mat) -> Self {
        let mut world = saved.clone();
        world.transform_geometry(frame);
        let reference = |g: &GeoRef, key| Reference { item: saved_pick(s, g).unwrap_or_else(|| point_pick(s, g)), key, value: json!(g) };
        let origin = world.origin.as_ref().map(|g| reference(g, "origin"));
        let direction = world.direction.as_ref().map(|d| match d {
            AttachmentDirection::Along(g) => reference(g, "along"),
            AttachmentDirection::Toward(g) => reference(g, "toward"),
        });
        Self {
            refs: [origin, direction],
            axis: usize::from(saved.align_y),
            offset: world.offset.map(|xyz| xyz.map(|e| crate::length_input::stored(&s.doc, e.as_str()))).unwrap_or_default(),
            rotation: world.rotation.map(|xyz| xyz.map(|e| e.to_string())).unwrap_or_default(),
        }
    }

    fn has_transform(&self) -> bool {
        self.offset.iter().chain(&self.rotation).any(|e| !e.trim().is_empty())
    }

    pub(crate) fn value(&self, doc: &Document) -> Value {
        let mut value = json!({});
        for reference in self.refs.iter().flatten() {
            value[reference.key] = reference.value.clone();
        }
        if self.refs[1].is_some() && self.axis == 1 {
            value["axis"] = json!("y");
        }
        for (key, xyz, kind) in [("offset", &self.offset, ValueKind::Length), ("rotation", &self.rotation, ValueKind::Angle)] {
            if xyz.iter().any(|e| !e.trim().is_empty()) {
                value[key] = json!(xyz.each_ref().map(|e| {
                    let text = if e.trim().is_empty() { "0" } else { e.trim() };
                    crate::length_input::expression(doc, text, kind)
                }));
            }
        }
        if value.as_object().is_some_and(Map::is_empty) { Value::Null } else { value }
    }

    pub(crate) fn placement(&mut self, host: &mut impl ToolBody, doc: &Document, directed: bool) -> bool {
        render(
            host,
            [Field::segments(
                "attachment_axis",
                tr!("attachment.align"),
                &mut self.axis,
                &["X", "Y"],
                &["dialog:attachment_x", "dialog:attachment_y"],
            )
            .enabled(directed)],
        );
        let mut enter = false;
        let zero = crate::length_input::default(doc, "0");
        for (id, label, values, fields, hint, unit) in [
            (
                "attachment_offset",
                tr!("attachment.offset"),
                &mut self.offset,
                ["attach_dx", "attach_dy", "attach_dz"],
                zero.as_str(),
                Quantity::Length,
            ),
            ("attachment_rotation", tr!("attachment.rotation"), &mut self.rotation, ["attach_rx", "attach_ry", "attach_rz"], "0°", Quantity::Angle),
        ] {
            if host.expanded(id, label, values.iter().any(|e| !e.is_empty())) {
                for ((name, value), axis) in fields.into_iter().zip(values).zip(["X", "Y", "Z"]) {
                    enter |= render(host, [Field::expr(name, axis, value, hint).with_quantity(unit).target(&format!("dialog:{name}"))]);
                }
            }
        }
        enter
    }
}

pub(crate) fn enabled(host: &mut impl ToolBody, was: bool) -> bool {
    let mut on = was;
    render(host, [Field::toggle("attachment_enabled", tr!("attachment.enable"), &mut on).target("dialog:attachment_enabled")]);
    if on {
        render(host, [Field::hint("attachment_help", tr!("attachment.help"))]);
    }
    on
}

pub(super) fn support(plane: &PlaneRef) -> &PlaneRef {
    plane.support()
}

impl Dialog {
    pub(super) fn support_count(&self) -> usize {
        self.inputs.len().saturating_sub(if self.attachment.is_some() { 2 } else { 0 })
    }

    pub(super) fn attachment_pick(&self, index: usize) -> bool {
        self.attachment.is_some() && index >= self.support_count()
    }

    pub(super) fn add_attachment(&mut self, form: Form) {
        for (index, label) in LABELS.into_iter().enumerate() {
            let mut input = if index == 0 { SelInput::point(label) } else { SelInput::new(label, TOWARD, false) };
            if let Some(r) = &form.refs[index] {
                input.items.push(r.item.clone());
            }
            self.inputs.push(input);
        }
        self.attachment = Some(Box::new(form));
    }

    pub(super) fn attachment_value(&self, app: &SolveApp) -> Result<Option<Value>, String> {
        if let Some(form) = &self.attachment {
            let mut current = form.as_ref().clone();
            for (index, slot) in current.refs.iter_mut().enumerate() {
                let item = sels(self, self.support_count() + index).first();
                if item != slot.as_ref().map(|r| &r.item) {
                    *slot = item.map(|sel| Reference::pick(app, index, sel)).transpose()?;
                }
            }
            let value = current.value(&app.session.doc);
            if value.is_null() {
                return Err(tr!("attachment.empty").to_string());
            }
            return Ok(Some(value));
        }
        let clear = self.editing.is_some_and(|(id, _)| {
            matches!(app.session.doc.feature(id).map(|f| &f.kind), Some(FeatureKind::ConstructionPlane { plane: PlaneRef::Attached { .. } }))
        });
        Ok(clear.then_some(Value::Null))
    }
}

pub(super) fn rows(app: &SolveApp, d: &mut Dialog, host: &mut impl ToolBody) -> bool {
    if !matches!(d.kind, Kind::Sketch) && !d.command().is_some_and(|cmd| cmd == "construct.plane" || cmd.starts_with("construct.plane.")) {
        return false;
    }
    let start = d.support_count();
    let on = enabled(host, d.attachment.is_some());
    if on != d.attachment.is_some() {
        d.error = None;
        if on {
            d.add_attachment(Form::default());
            if !sels(d, 0).is_empty() {
                d.advance();
            }
        } else {
            d.inputs.truncate(start);
            d.active = d.active.min(start.saturating_sub(1));
            d.attachment = None;
        }
    }
    if !on {
        return false;
    }
    picks_range(host, d, &app.session, start..start + 2, PickLayout::Inline);
    let directed = !sels(d, start + 1).is_empty();
    let enter = d.attachment.as_mut().is_some_and(|form| form.placement(host, &app.session.doc, directed));
    if !directed && sels(d, start).is_empty() && d.attachment.as_ref().is_some_and(|form| !form.has_transform()) {
        render(host, [Field::hint("attachment_empty", tr!("attachment.empty"))]);
    }
    enter
}
